//! Public handles and builders: [`AppHandle`], [`Window`], [`WindowBuilder`],
//! typed block handles, [`ActionBuilder`], and [`ActionHandle`].
//!
//! All handles are cheap, `Clone + Send + Sync`, and hold a `Weak` reference to
//! the shared core, so they can be stored in GUI components and used from any
//! thread. When the core has been dropped, handle operations become safe
//! no-ops.

use std::{
    cell::RefCell,
    marker::PhantomData,
    sync::{Arc, Mutex, Weak},
};

use schemars::JsonSchema;
use serde::{Serialize, de::DeserializeOwned};
use serde_json::{Map, Value};
use tokio::sync::mpsc::UnboundedSender;

use crate::{
    action::{
        ActionSpec, Annotations, IntoActionHandler, NoArgs, build_output_schema,
        empty_object_schema, inject_expected_version, schema_object,
    },
    block::{Block, Severity, to_value},
    model::WindowsSnapshot,
    notify::Broadcaster,
    state::{AppState, WindowInner},
    ui::Ui,
};

tokio::task_local! {
    /// Collects window ids opened during a single tool handler invocation, so
    /// the library can fill `openedWindowIds` automatically (§5.4).
    pub(crate) static OPENED: RefCell<Vec<String>>;
}

/// The shared core: window state plus the machinery around it.
pub(crate) struct Inner {
    pub state: Mutex<AppState>,
    pub op_lock: tokio::sync::Mutex<()>,
    pub dirty_tx: UnboundedSender<()>,
    pub ui: Ui,
    pub broadcaster: Broadcaster,
    pub instructions: String,
}

impl Inner {
    pub(crate) fn signal_dirty(&self) {
        // Unbounded send from any thread; the notifier task coalesces.
        let _ = self.dirty_tx.send(());
    }

    /// Lock the state, run `f`, and if it reports a change, signal the
    /// notifier.
    fn mutate<R>(&self, f: impl FnOnce(&mut AppState) -> (R, bool)) -> R {
        let (r, changed) = {
            let mut st = self.state.lock().expect("state mutex poisoned");
            f(&mut st)
        };
        if changed {
            self.signal_dirty();
        }
        r
    }
}

/// Application handle for opening windows and reading the snapshot. Cheap to
/// clone; safe to keep on any thread.
#[derive(Clone)]
pub struct AppHandle {
    inner: Weak<Inner>,
}

impl AppHandle {
    pub(crate) fn new(inner: &Arc<Inner>) -> Self {
        AppHandle {
            inner: Arc::downgrade(inner),
        }
    }

    /// Upgrade to a strong core reference (used by tests).
    #[cfg(test)]
    pub(crate) fn inner_arc(&self) -> Option<Arc<Inner>> {
        self.inner.upgrade()
    }

    /// The main-thread proxy (see [`Ui`]).
    pub fn ui(&self) -> Ui {
        match self.inner.upgrade() {
            Some(inner) => inner.ui.clone(),
            None => Ui::inline(),
        }
    }

    /// Open a normal top-level window and decorate it.
    ///
    /// The decorate closure fills the window's initial content and actions.
    /// Blocks return typed handles you keep to maintain the projection later;
    /// `w.window()` gives the window handle for capturing into action handlers.
    ///
    /// # Examples
    ///
    /// ```
    /// use mcp_gui_bridge::{ActionError, GuiBridge, Severity, on_ui};
    ///
    /// let (_bridge, app) = GuiBridge::builder(|task| task()).build();
    /// let win = app.open("Order", |w| {
    ///     w.summary("Editing order #12345");
    ///     let form = w.fields([("Recipient", ""), ("Amount", "$100.00")]);
    ///     w.notice(Severity::Error, "Recipient is required");
    ///     w.action("submit", "Submit order")
    ///         .destructive()
    ///         .on(on_ui(move |_p| {
    ///             form.set("Recipient", "Alice");
    ///             Ok::<_, ActionError>("submitted")
    ///         }));
    /// });
    /// assert!(win.is_operable());
    /// ```
    pub fn open<F>(&self, title: impl Into<String>, decorate: F) -> Window
    where
        F: FnOnce(&mut WindowBuilder),
    {
        self.open_inner(title.into(), false, None, decorate)
    }

    /// Open an app-level modal window (`modal: true`, no owner) and decorate
    /// it.
    pub fn open_app_modal<F>(&self, title: impl Into<String>, decorate: F) -> Window
    where
        F: FnOnce(&mut WindowBuilder),
    {
        self.open_inner(title.into(), true, None, decorate)
    }

    /// Current `app://windows` snapshot (§4.2).
    pub fn snapshot(&self) -> WindowsSnapshot {
        match self.inner.upgrade() {
            Some(inner) => inner.state.lock().expect("state mutex poisoned").snapshot(),
            None => WindowsSnapshot {
                operable_window_ids: Vec::new(),
                focused_window_id: None,
                windows: Vec::new(),
            },
        }
    }

    fn open_inner<F>(
        &self,
        title: String,
        modal: bool,
        owner: Option<String>,
        decorate: F,
    ) -> Window
    where
        F: FnOnce(&mut WindowBuilder),
    {
        let Some(inner) = self.inner.upgrade() else {
            return Window::dangling();
        };
        open_with_inner(&inner, title, modal, owner, decorate)
    }
}

/// Shared open path used by both [`AppHandle`] and [`Window::open_modal`].
pub(crate) fn open_with_inner<F>(
    inner: &Arc<Inner>,
    title: String,
    modal: bool,
    owner: Option<String>,
    decorate: F,
) -> Window
where
    F: FnOnce(&mut WindowBuilder),
{
    // Allocate the id up front (short lock) so `w.window()` is usable inside the
    // decorate closure, which runs WITHOUT holding the state lock.
    let win_id = {
        let mut st = inner.state.lock().expect("state mutex poisoned");
        st.alloc_win_id()
    };
    let win = Window {
        id: Arc::from(win_id.as_str()),
        inner: Arc::downgrade(inner),
    };
    let mut builder = WindowBuilder {
        win: win.clone(),
        ui: inner.ui.clone(),
        inner: WindowInner::new(title, modal, owner),
    };
    decorate(&mut builder);
    let window_inner = builder.inner;
    {
        let mut st = inner.state.lock().expect("state mutex poisoned");
        st.insert_window(win_id.clone(), window_inner);
    }
    // Record for automatic openedWindowIds if we are inside a handler.
    let _ = OPENED.try_with(|c| c.borrow_mut().push(win_id));
    inner.signal_dirty();
    win
}

/// A window handle. Holds only the window id (an `Arc<str>`, so cloning is a
/// refcount bump — no allocation) and a weak core reference.
#[derive(Clone)]
pub struct Window {
    id: Arc<str>,
    inner: Weak<Inner>,
}

impl Window {
    /// The window's `winId` (name-safe; consistent across every interface).
    pub fn id(&self) -> &str {
        self.id.as_ref()
    }

    /// An [`AppHandle`] backed by the same core (for opening top-level windows
    /// from a handler).
    pub fn app(&self) -> AppHandle {
        AppHandle {
            inner: self.inner.clone(),
        }
    }

    /// Whether this window is currently in the operable set (§2 / §10.2).
    pub fn is_operable(&self) -> bool {
        match self.inner.upgrade() {
            Some(inner) => inner
                .state
                .lock()
                .expect("state mutex poisoned")
                .operable()
                .iter()
                .any(|id| id.as_str() == self.id.as_ref()),
            None => false,
        }
    }

    /// Whether this window is currently the focused window.
    pub fn is_focused(&self) -> bool {
        match self.inner.upgrade() {
            Some(inner) => {
                inner
                    .state
                    .lock()
                    .expect("state mutex poisoned")
                    .focused
                    .as_deref()
                    == Some(self.id.as_ref())
            }
            None => false,
        }
    }

    /// Open a window-level modal owned by this window and decorate it.
    pub fn open_modal<F>(&self, title: impl Into<String>, decorate: F) -> Window
    where
        F: FnOnce(&mut WindowBuilder),
    {
        match self.inner.upgrade() {
            Some(inner) => open_with_inner(
                &inner,
                title.into(),
                true,
                Some(self.id.to_string()),
                decorate,
            ),
            None => Window::dangling(),
        }
    }

    /// Remove this window (and its modal descendants), recompute operability,
    /// and notify. Idempotent. Call it from your own `close` action handler
    /// after the real window is destroyed, and from your GUI's window-closed
    /// event to keep the projection in sync.
    pub fn close(&self) {
        if let Some(inner) = self.inner.upgrade() {
            inner.mutate(|st| {
                let changed = st.remove_window(&self.id);
                ((), changed)
            });
        }
    }

    /// Set this window as focused and notify. Idempotent. Call it from your own
    /// `focus` action handler and from your GUI's focus-change event to keep
    /// the projection in sync.
    pub fn focus(&self) {
        if let Some(inner) = self.inner.upgrade() {
            inner.mutate(|st| {
                if st.focused.as_deref() == Some(self.id.as_ref())
                    || !st.windows.contains_key(&*self.id)
                {
                    ((), false)
                } else {
                    st.focused = Some(self.id.to_string());
                    ((), true)
                }
            });
        }
    }

    /// Update the window's summary (projection maintenance).
    pub fn set_summary(&self, summary: impl Into<String>) {
        let summary = summary.into();
        if let Some(inner) = self.inner.upgrade() {
            inner.mutate(|st| match st.windows.get_mut(&*self.id) {
                Some(w) => {
                    let changed = w.set_summary(Some(summary));
                    ((), changed)
                }
                None => ((), false),
            });
        }
    }

    fn dangling() -> Window {
        Window {
            id: Arc::from(""),
            inner: Weak::new(),
        }
    }
}

/// Builder passed to the `open`/`open_modal`/`open_app_modal` decorate closure.
pub struct WindowBuilder {
    win: Window,
    ui: Ui,
    inner: WindowInner,
}

impl WindowBuilder {
    /// The window handle (ready during decoration; capture it for handlers).
    pub fn window(&self) -> Window {
        self.win.clone()
    }

    /// Set the initial summary.
    pub fn summary(&mut self, summary: impl Into<String>) -> &mut Self {
        self.inner.summary = Some(summary.into());
        self
    }

    /// Add a `fields` block (initial values); returns its handle.
    pub fn fields<I, F>(&mut self, items: I) -> FieldsHandle
    where
        I: IntoIterator<Item = F>,
        F: Into<crate::block::Field>,
    {
        FieldsHandle(self.add(Block::fields(items)))
    }

    /// Add a `notice` block; returns its handle.
    pub fn notice(&mut self, severity: Severity, text: impl Into<String>) -> NoticeHandle {
        NoticeHandle(self.add(Block::notice(severity, text)))
    }

    /// Add a `table` block; returns its handle.
    pub fn table<C, R, Row, Cell>(&mut self, columns: C, rows: R) -> TableHandle
    where
        C: IntoIterator<Item = Cell>,
        Cell: Into<String>,
        R: IntoIterator<Item = Row>,
        Row: IntoIterator,
        <Row as IntoIterator>::Item: Serialize,
    {
        TableHandle(self.add(Block::table(columns, rows)))
    }

    /// Add a `list` block; returns its handle.
    pub fn list<I, T>(&mut self, items: I) -> ListHandle
    where
        I: IntoIterator<Item = T>,
        T: Serialize,
    {
        ListHandle(self.add(Block::list(items)))
    }

    /// Add a `text` block; returns its handle.
    pub fn text(&mut self, text: impl Into<String>) -> TextHandle {
        TextHandle(self.add(Block::text(text)))
    }

    /// Add a `custom` block; returns its (generic) handle.
    pub fn custom(&mut self, payload: impl Serialize) -> BlockHandle {
        BlockHandle(self.add(Block::custom(payload)))
    }

    /// Start defining a window-level action.
    pub fn action(
        &mut self,
        name: impl Into<String>,
        title: impl Into<String>,
    ) -> ActionBuilder<'_> {
        ActionBuilder {
            builder: self,
            name: name.into(),
            title: title.into(),
            description: None,
            annotations: Annotations::default(),
            available: true,
            input_schema: None,
            result_schema: None,
            _p: PhantomData,
        }
    }

    fn add(&mut self, block: Block) -> BlockRef {
        let id = self.inner.push_block(block);
        BlockRef {
            window: self.win.clone(),
            block: Arc::from(id.as_str()),
        }
    }

    pub(crate) fn push_action(&mut self, name: String, spec: ActionSpec) {
        self.inner.actions.insert(name, spec);
    }
}

/// A fluent builder for one window-level action.
///
/// `P` is the tool parameter type, fixed by [`ActionBuilder::params`]; it
/// defaults to [`NoArgs`] for actions with no parameters.
pub struct ActionBuilder<'a, P = NoArgs> {
    builder: &'a mut WindowBuilder,
    name: String,
    title: String,
    description: Option<String>,
    annotations: Annotations,
    available: bool,
    input_schema: Option<Map<String, Value>>,
    result_schema: Option<Map<String, Value>>,
    _p: PhantomData<fn() -> P>,
}

impl<'a, P> ActionBuilder<'a, P> {
    /// Human-readable description.
    pub fn description(mut self, d: impl Into<String>) -> Self {
        self.description = Some(d.into());
        self
    }

    /// Declare the tool parameter type; generates the `inputSchema`.
    pub fn params<T>(self) -> ActionBuilder<'a, T>
    where
        T: JsonSchema + DeserializeOwned,
    {
        ActionBuilder {
            builder: self.builder,
            name: self.name,
            title: self.title,
            description: self.description,
            annotations: self.annotations,
            available: self.available,
            input_schema: Some(schema_object::<T>()),
            result_schema: self.result_schema,
            _p: PhantomData,
        }
    }

    /// Declare the business result type; contributes the `result` sub-schema of
    /// `outputSchema`.
    pub fn returns<R>(mut self) -> Self
    where
        R: Serialize + JsonSchema,
    {
        self.result_schema = Some(schema_object::<R>());
        self
    }

    /// Set `readOnlyHint`.
    pub fn read_only(mut self) -> Self {
        self.annotations.read_only = Some(true);
        self
    }

    /// Set `destructiveHint`.
    pub fn destructive(mut self) -> Self {
        self.annotations.destructive = Some(true);
        self
    }

    /// Set `idempotentHint`.
    pub fn idempotent(mut self) -> Self {
        self.annotations.idempotent = Some(true);
        self
    }

    /// Set `openWorldHint`.
    pub fn open_world(mut self) -> Self {
        self.annotations.open_world = Some(true);
        self
    }

    /// Set the initial availability (whether the action appears in
    /// `tools/list`).
    pub fn available(mut self, available: bool) -> Self {
        self.available = available;
        self
    }

    /// Finalize with a handler. Accepts an `async` closure (tokio) or
    /// `on_ui(sync closure)` (main thread). Returns an [`ActionHandle`].
    pub fn on<H, M>(self, handler: H) -> ActionHandle
    where
        H: IntoActionHandler<M, P>,
    {
        let mut input_schema = self.input_schema.unwrap_or_else(empty_object_schema);
        inject_expected_version(&mut input_schema);
        let output_schema = build_output_schema(self.result_schema);
        let spec = ActionSpec {
            title: self.title,
            description: self.description,
            annotations: self.annotations,
            input_schema: Arc::new(input_schema),
            output_schema: Arc::new(output_schema),
            available: self.available,
            handler: handler.into_handler(self.builder.ui.clone()).0,
        };
        let win = self.builder.win.clone();
        self.builder.push_action(self.name.clone(), spec);
        ActionHandle {
            win: win.id,
            name: self.name,
            inner: win.inner,
        }
    }
}

/// Handle to a registered action; toggle availability or remove it.
#[derive(Clone)]
pub struct ActionHandle {
    win: Arc<str>,
    name: String,
    inner: Weak<Inner>,
}

impl ActionHandle {
    /// Show or hide this action in `tools/list` (triggers
    /// `tools/list_changed`).
    pub fn set_available(&self, available: bool) {
        if let Some(inner) = self.inner.upgrade() {
            inner.mutate(|st| {
                let changed = st
                    .windows
                    .get_mut(&*self.win)
                    .and_then(|w| w.actions.get_mut(&self.name))
                    .map(|a| {
                        let changed = a.available != available;
                        a.available = available;
                        changed
                    })
                    .unwrap_or(false);
                ((), changed)
            });
        }
    }

    /// Remove the action entirely.
    pub fn remove(&self) {
        if let Some(inner) = self.inner.upgrade() {
            inner.mutate(|st| {
                let changed = st
                    .windows
                    .get_mut(&*self.win)
                    .map(|w| w.actions.shift_remove(&self.name).is_some())
                    .unwrap_or(false);
                ((), changed)
            });
        }
    }
}

/// Internal block reference shared by all typed block handles. Reuses the
/// window handle (id + core) and adds only the block id; every field is an
/// `Arc`/`Weak`, so cloning is refcount bumps with no allocation.
#[derive(Clone)]
pub(crate) struct BlockRef {
    window: Window,
    block: Arc<str>,
}

impl BlockRef {
    /// Run `f` against this block's window, passing the block id (borrowed, no
    /// clone). Runs synchronously under the state lock.
    fn mutate(&self, f: impl FnOnce(&mut WindowInner, &str) -> bool) {
        if let Some(inner) = self.window.inner.upgrade() {
            inner.mutate(|st| match st.windows.get_mut(self.window.id.as_ref()) {
                Some(w) => {
                    let changed = f(w, &self.block);
                    ((), changed)
                }
                None => ((), false),
            });
        }
    }

    fn remove(&self) {
        self.mutate(|w, id| w.remove_block(id));
    }
}

/// Handle to a `fields` block.
#[derive(Clone)]
pub struct FieldsHandle(BlockRef);

impl FieldsHandle {
    /// Set a field's value by label. The value accepts any `Serialize`. Call
    /// this from your UI's change events to keep the projection in sync.
    ///
    /// # Examples
    ///
    /// ```
    /// use mcp_gui_bridge::GuiBridge;
    ///
    /// let (_bridge, app) = GuiBridge::builder(|task| task()).build();
    /// let mut form = None;
    /// app.open("A", |w| form = Some(w.fields([("Name", "")])));
    /// let form = form.unwrap();
    /// // Later, when the real UI changes:
    /// form.set("Name", "Alice");
    /// form.set("Age", 30); // any Serialize value
    /// ```
    pub fn set(&self, label: &str, value: impl Serialize) {
        let value = to_value(value);
        self.0.mutate(move |w, id| w.set_field(id, label, value));
    }

    /// Remove this block.
    pub fn remove(&self) {
        self.0.remove();
    }
}

/// Handle to a `notice` block.
#[derive(Clone)]
pub struct NoticeHandle(BlockRef);

impl NoticeHandle {
    /// Set the severity and text.
    pub fn set(&self, severity: Severity, text: impl Into<String>) {
        let text = text.into();
        self.0.mutate(move |w, id| w.set_notice(id, severity, text));
    }

    /// Remove this block.
    pub fn remove(&self) {
        self.0.remove();
    }
}

/// Handle to a `table` block.
#[derive(Clone)]
pub struct TableHandle(BlockRef);

impl TableHandle {
    /// Append a row. Cells accept any `Serialize`.
    pub fn push_row<R, Cell>(&self, cells: R)
    where
        R: IntoIterator<Item = Cell>,
        Cell: Serialize,
    {
        let cells: Vec<Value> = cells.into_iter().map(to_value).collect();
        self.0.mutate(move |w, id| w.push_row(id, cells));
    }

    /// Remove this block.
    pub fn remove(&self) {
        self.0.remove();
    }
}

/// Handle to a `list` block.
#[derive(Clone)]
pub struct ListHandle(BlockRef);

impl ListHandle {
    /// Append an item. Items accept any `Serialize`.
    pub fn push(&self, item: impl Serialize) {
        let item = to_value(item);
        self.0.mutate(move |w, id| w.push_item(id, item));
    }

    /// Remove this block.
    pub fn remove(&self) {
        self.0.remove();
    }
}

/// Handle to a `text` block.
#[derive(Clone)]
pub struct TextHandle(BlockRef);

impl TextHandle {
    /// Replace the text.
    pub fn set(&self, text: impl Into<String>) {
        let new = Block::text(text);
        self.0.mutate(move |w, id| w.replace_block(id, new));
    }

    /// Remove this block.
    pub fn remove(&self) {
        self.0.remove();
    }
}

/// Generic block handle (for `custom`/dynamic blocks).
#[derive(Clone)]
pub struct BlockHandle(BlockRef);

impl BlockHandle {
    /// Replace the entire block, keeping its id.
    pub fn replace(&self, block: Block) {
        self.0.mutate(move |w, id| w.replace_block(id, block));
    }

    /// Remove this block.
    pub fn remove(&self) {
        self.0.remove();
    }
}
