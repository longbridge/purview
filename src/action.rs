//! Actions (tools): handler storage, `on_ui`/async bridging, annotations, and
//! schema synthesis.

use std::{future::Future, pin::Pin, sync::Arc};

use schemars::JsonSchema;
use serde::{Deserialize, de::IgnoredAny};
use serde_json::{Map, Value};

use crate::{
    error::ActionError,
    model::Outcome,
    ui::{OnUi, Ui},
};

/// Placeholder parameter type for actions with no parameters: deserializes from
/// any JSON (including `{}` / absent) and ignores the content.
#[derive(Debug, Default, Clone, Copy)]
pub struct NoArgs;

impl<'de> Deserialize<'de> for NoArgs {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        IgnoredAny::deserialize(deserializer)?;
        Ok(NoArgs)
    }
}

/// MCP tool annotations (§5.6); all opt-in, emitted only when explicitly set.
#[derive(Debug, Clone, Default)]
pub(crate) struct Annotations {
    pub read_only: Option<bool>,
    pub destructive: Option<bool>,
    pub idempotent: Option<bool>,
    pub open_world: Option<bool>,
}

impl Annotations {
    pub(crate) fn is_empty(&self) -> bool {
        self.read_only.is_none()
            && self.destructive.is_none()
            && self.idempotent.is_none()
            && self.open_world.is_none()
    }
}

pub(crate) type HandlerFuture = Pin<Box<dyn Future<Output = Result<Outcome, ActionError>> + Send>>;
pub(crate) type BoxedHandler = Box<dyn Fn(Value) -> HandlerFuture + Send + Sync>;

pub(crate) type HookFuture = Pin<Box<dyn Future<Output = ()> + Send>>;
pub(crate) type BoxedHook = Box<dyn Fn() -> HookFuture + Send + Sync>;

/// A fully registered action definition (stored on a window).
pub(crate) struct ActionSpec {
    pub name: String,
    pub title: String,
    pub description: Option<String>,
    pub annotations: Annotations,
    pub input_schema: Map<String, Value>,
    pub output_schema: Map<String, Value>,
    pub available: bool,
    pub handler: BoxedHandler,
}

fn deserialize_params<P>(params: Value) -> Result<P, ActionError>
where
    P: for<'de> Deserialize<'de>,
{
    serde_json::from_value(params).map_err(|e| ActionError::field("_params", e.to_string()))
}

/// An opaque, stored action handler produced by [`IntoActionHandler`].
pub struct RegisteredHandler(pub(crate) BoxedHandler);

/// An opaque, stored lifecycle hook produced by [`IntoHook`].
pub struct RegisteredHook(pub(crate) BoxedHook);

/// `.on(...)` accepts one of two forms: an `async` closure (tokio) or
/// `on_ui(sync closure)` (main thread). `Marker` disambiguates the two blanket
/// impls; `P` is fixed by the builder's parameter type.
pub trait IntoActionHandler<Marker, P> {
    /// Box the closure into a stored handler, capturing `ui` for the on_ui
    /// form.
    fn into_handler(self, ui: Ui) -> RegisteredHandler;
}

/// Marker for the async-closure form.
pub struct AsyncMarker;

/// Marker for the `on_ui` form.
pub struct UiMarker;

impl<P, F, Fut, O> IntoActionHandler<AsyncMarker, P> for F
where
    P: for<'de> Deserialize<'de> + Send + 'static,
    O: Into<Outcome> + Send + 'static,
    F: Fn(P) -> Fut + Send + Sync + 'static,
    Fut: Future<Output = Result<O, ActionError>> + Send + 'static,
{
    fn into_handler(self, _ui: Ui) -> RegisteredHandler {
        let f = Arc::new(self);
        RegisteredHandler(Box::new(move |params| {
            let f = f.clone();
            Box::pin(async move {
                let p = deserialize_params::<P>(params)?;
                f(p).await.map(Into::into)
            })
        }))
    }
}

impl<P, G, O> IntoActionHandler<UiMarker, P> for OnUi<G>
where
    P: for<'de> Deserialize<'de> + Send + 'static,
    O: Into<Outcome> + Send + 'static,
    G: Fn(P) -> Result<O, ActionError> + Send + Sync + 'static,
{
    fn into_handler(self, ui: Ui) -> RegisteredHandler {
        let g = Arc::new(self.0);
        RegisteredHandler(Box::new(move |params| {
            let g = g.clone();
            let ui = ui.clone();
            Box::pin(async move {
                let p = deserialize_params::<P>(params)?;
                ui.run(move || g(p)).await.map(Into::into)
            })
        }))
    }
}

/// Lifecycle hooks (`on_focus` / `on_close`) accept one of two forms:
/// `on_ui(sync closure)` or an `async` closure taking `Ui`.
pub trait IntoHook<Marker> {
    /// Box the hook, capturing `ui`.
    fn into_hook(self, ui: Ui) -> RegisteredHook;
}

impl<G> IntoHook<UiMarker> for OnUi<G>
where
    G: Fn() + Send + Sync + 'static,
{
    fn into_hook(self, ui: Ui) -> RegisteredHook {
        let g = Arc::new(self.0);
        RegisteredHook(Box::new(move || {
            let g = g.clone();
            let ui = ui.clone();
            Box::pin(async move {
                ui.run(move || g()).await;
            })
        }))
    }
}

impl<F, Fut> IntoHook<AsyncMarker> for F
where
    F: Fn(Ui) -> Fut + Send + Sync + 'static,
    Fut: Future<Output = ()> + Send + 'static,
{
    fn into_hook(self, ui: Ui) -> RegisteredHook {
        let f = Arc::new(self);
        RegisteredHook(Box::new(move || {
            let f = f.clone();
            let ui = ui.clone();
            Box::pin(async move {
                f(ui).await;
            })
        }))
    }
}

/// Generate a JSON Schema object from a schemars type.
pub(crate) fn schema_object<T>() -> Map<String, Value>
where
    T: JsonSchema,
{
    match serde_json::to_value(schemars::schema_for!(T)) {
        Ok(Value::Object(m)) => m,
        _ => empty_object_schema(),
    }
}

pub(crate) fn empty_object_schema() -> Map<String, Value> {
    let mut m = Map::new();
    m.insert("type".into(), Value::String("object".into()));
    m
}

/// Inject the optional `expectedVersion` property into an input schema (§5.5).
pub(crate) fn inject_expected_version(schema: &mut Map<String, Value>) {
    let props = schema
        .entry("properties")
        .or_insert_with(|| Value::Object(Map::new()));
    if let Value::Object(props) = props {
        props.insert(
            "expectedVersion".into(),
            serde_json::json!({
                "type": "integer",
                "description": "the window.version this write is based on (optimistic concurrency, §7.1)"
            }),
        );
    }
    schema
        .entry("type")
        .or_insert_with(|| Value::String("object".into()));
}

/// Synthesize an output schema: protocol base fields plus an optional `result`
/// sub-schema (§12.3).
pub(crate) fn build_output_schema(result_schema: Option<Map<String, Value>>) -> Map<String, Value> {
    let mut props = Map::new();
    props.insert("message".into(), serde_json::json!({ "type": "string" }));
    props.insert(
        "openedWindowIds".into(),
        serde_json::json!({ "type": "array", "items": { "type": "string" } }),
    );
    if let Some(rs) = result_schema {
        props.insert("result".into(), Value::Object(rs));
    }
    let mut schema = Map::new();
    schema.insert("type".into(), Value::String("object".into()));
    schema.insert("properties".into(), Value::Object(props));
    schema
}
