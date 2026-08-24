//! Actions (tools): handler storage, `on_ui`/async bridging, annotations, and
//! schema synthesis.

use std::{future::Future, pin::Pin, sync::Arc};

use schemars::JsonSchema;
use serde::{Deserialize, de::IgnoredAny};
use serde_json::{Map, Value};

use crate::{
    error::ActionError,
    snapshot::Outcome,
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

/// A fully registered action definition (stored on a window). The action name
/// is the key in the window's action map, so it is not duplicated here. Schemas
/// are `Arc` so `tools/list` clones a pointer, not the map, and
/// `expectedVersion` is injected once at registration.
pub(crate) struct ActionSpec {
    pub title: String,
    pub description: Option<String>,
    pub annotations: Annotations,
    pub input_schema: Arc<Map<String, Value>>,
    pub output_schema: Arc<Map<String, Value>>,
    pub available: bool,
    pub handler: BoxedHandler,
}

fn deserialize_params<P>(params: Value) -> Result<P, ActionError>
where
    P: for<'de> Deserialize<'de>,
{
    serde_json::from_value(params).map_err(|e| ActionError::field("_params", e.to_string()))
}

/// An opaque, stored action handler produced by [`IntoActionHandler`]. An
/// implementation detail of the `.on(...)` bridge; not constructed by users.
#[doc(hidden)]
pub struct RegisteredHandler(pub(crate) BoxedHandler);

/// Bound satisfied by the closures accepted by `.on(...)`: an `async` closure
/// (tokio), with or without params; or a synchronous `on_ui(…)` closure run on
/// the main thread in any of four shapes — `|p|`, `|p, cx|`, `|cx|`, `||` —
/// mixing params and the host context `&mut Cx`. Sealed — users do not
/// implement it. `Marker` disambiguates the blanket impls; `P` is the parameter
/// type; `Cx` is the host main-thread context (defaults to `()`).
pub trait IntoActionHandler<Marker, P, Cx> {
    /// Box the closure into a stored handler (internal). `Cx` is erased once
    /// the closure captures the typed [`Ui<Cx>`].
    #[doc(hidden)]
    fn into_handler(self, ui: Ui<Cx>) -> RegisteredHandler;
}

/// Disambiguating marker for the async-closure `.on(...)` form (internal).
#[doc(hidden)]
pub struct AsyncMarker;

/// Disambiguating marker for the parameterless async-closure `.on(|| async …)`
/// form (internal).
#[doc(hidden)]
pub struct AsyncBareMarker;

/// Disambiguating marker for the context-free `on_ui(...)` `.on(...)` form
/// (internal).
#[doc(hidden)]
pub struct UiMarker;

/// Disambiguating marker for the `on_ui(|p, &mut Cx|)` `.on(...)` form
/// (internal).
#[doc(hidden)]
pub struct UiCtxMarker;

/// Disambiguating marker for the `on_ui(|&mut Cx|)` `.on(...)` form — host
/// context only, no parameter (internal).
#[doc(hidden)]
pub struct UiCtxOnlyMarker;

/// Disambiguating marker for the `on_ui(|| …)` `.on(...)` form — neither
/// parameter nor host context (internal).
#[doc(hidden)]
pub struct UiBareMarker;

impl<P, Cx, F, Fut, O> IntoActionHandler<AsyncMarker, P, Cx> for F
where
    P: for<'de> Deserialize<'de> + Send + 'static,
    O: Into<Outcome> + Send + 'static,
    F: Fn(P) -> Fut + Send + Sync + 'static,
    Fut: Future<Output = Result<O, ActionError>> + Send + 'static,
{
    fn into_handler(self, _ui: Ui<Cx>) -> RegisteredHandler {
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

// Parameterless async form: `|| async { … }`. `P` is fixed to `NoArgs`, so it
// only matches parameterless actions; the incoming params are ignored.
impl<Cx, F, Fut, O> IntoActionHandler<AsyncBareMarker, NoArgs, Cx> for F
where
    O: Into<Outcome> + Send + 'static,
    F: Fn() -> Fut + Send + Sync + 'static,
    Fut: Future<Output = Result<O, ActionError>> + Send + 'static,
{
    fn into_handler(self, _ui: Ui<Cx>) -> RegisteredHandler {
        let f = Arc::new(self);
        RegisteredHandler(Box::new(move |_params| {
            let f = f.clone();
            Box::pin(async move { f().await.map(Into::into) })
        }))
    }
}

impl<P, Cx, G, O> IntoActionHandler<UiMarker, P, Cx> for OnUi<G>
where
    P: for<'de> Deserialize<'de> + Send + 'static,
    Cx: 'static,
    O: Into<Outcome> + Send + 'static,
    G: Fn(P) -> Result<O, ActionError> + Send + Sync + 'static,
{
    fn into_handler(self, ui: Ui<Cx>) -> RegisteredHandler {
        let g = Arc::new(self.0);
        RegisteredHandler(Box::new(move |params| {
            let g = g.clone();
            let ui = ui.clone();
            Box::pin(async move {
                let p = deserialize_params::<P>(params)?;
                ui.run(move |_cx| g(p)).await?.map(Into::into)
            })
        }))
    }
}

impl<P, Cx, G, O> IntoActionHandler<UiCtxMarker, P, Cx> for OnUi<G>
where
    P: for<'de> Deserialize<'de> + Send + 'static,
    Cx: 'static,
    O: Into<Outcome> + Send + 'static,
    G: Fn(P, &mut Cx) -> Result<O, ActionError> + Send + Sync + 'static,
{
    fn into_handler(self, ui: Ui<Cx>) -> RegisteredHandler {
        let g = Arc::new(self.0);
        RegisteredHandler(Box::new(move |params| {
            let g = g.clone();
            let ui = ui.clone();
            Box::pin(async move {
                let p = deserialize_params::<P>(params)?;
                ui.run(move |cx: &mut Cx| g(p, cx)).await?.map(Into::into)
            })
        }))
    }
}

// Context-only form: `on_ui(|&mut Cx|)`. `P` is fixed to `NoArgs`, so this only
// matches parameterless actions (the default `ActionBuilder<NoArgs, _>`); the
// incoming params are ignored, matching `NoArgs`'s "accept and drop" contract.
impl<Cx, G, O> IntoActionHandler<UiCtxOnlyMarker, NoArgs, Cx> for OnUi<G>
where
    Cx: 'static,
    O: Into<Outcome> + Send + 'static,
    G: Fn(&mut Cx) -> Result<O, ActionError> + Send + Sync + 'static,
{
    fn into_handler(self, ui: Ui<Cx>) -> RegisteredHandler {
        let g = Arc::new(self.0);
        RegisteredHandler(Box::new(move |_params| {
            let g = g.clone();
            let ui = ui.clone();
            Box::pin(async move { ui.run(move |cx: &mut Cx| g(cx)).await?.map(Into::into) })
        }))
    }
}

// Bare form: `on_ui(|| …)`. Neither a parameter nor the host context. `P` is
// fixed to `NoArgs`, so it only matches parameterless actions; the closure
// still runs on the main thread (via `ui.run`), just without touching `Cx`.
impl<Cx, G, O> IntoActionHandler<UiBareMarker, NoArgs, Cx> for OnUi<G>
where
    Cx: 'static,
    O: Into<Outcome> + Send + 'static,
    G: Fn() -> Result<O, ActionError> + Send + Sync + 'static,
{
    fn into_handler(self, ui: Ui<Cx>) -> RegisteredHandler {
        let g = Arc::new(self.0);
        RegisteredHandler(Box::new(move |_params| {
            let g = g.clone();
            let ui = ui.clone();
            Box::pin(async move { ui.run(move |_cx: &mut Cx| g()).await?.map(Into::into) })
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
