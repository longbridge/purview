//! Public handles and builders: [`AppHandle`], [`Window`], typed block handles
//! (plus the type-erased [`BlockRef`]), [`ActionBuilder`], and
//! [`ActionHandle`].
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
    block::{Block, Field, Severity, to_value},
    macros::{clone_by_field, copy_view},
    notify::Broadcaster,
    projection::Projection,
    snapshot::WindowsSnapshot,
    state::{AppState, WindowState, replace_if_new},
    ui::Ui,
};

tokio::task_local! {
    /// Collects window ids opened during a single tool handler invocation, so
    /// the library can fill `openedWindowIds` automatically (§5.4).
    pub(crate) static OPENED: RefCell<Vec<String>>;
}

/// The shared core: window state plus the machinery around it. `Cx` is the host
/// main-thread context (defaults to `()`); it is carried solely by `ui`, so
/// `Core<Cx>` is `Send + Sync` regardless of whether `Cx` is.
pub(crate) struct Core<Cx = ()> {
    pub state: Mutex<AppState>,
    pub op_lock: tokio::sync::Mutex<()>,
    pub dirty_tx: UnboundedSender<()>,
    pub ui: Ui<Cx>,
    pub broadcaster: Broadcaster,
    pub instructions: String,
}

impl<Cx> Core<Cx> {
    pub(crate) fn signal_dirty(&self) {
        // Unbounded send from any thread; the notifier task coalesces.
        let _ = self.dirty_tx.send(());
    }

    /// Lock the state and run `f`, which returns `(value, changed)`: `value` is
    /// passed through as this call's result, and `changed == true` signals the
    /// notifier (a state change clients must be told about). Returning `false`
    /// for `changed` skips the notification (e.g. a no-op write).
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
/// clone; safe to keep on any thread. `Cx` is the host main-thread context
/// (defaults to `()`).
pub struct AppHandle<Cx = ()> {
    inner: Weak<Core<Cx>>,
}

clone_by_field!(AppHandle { inner });

impl<Cx> AppHandle<Cx> {
    pub(crate) fn new(inner: &Arc<Core<Cx>>) -> Self {
        AppHandle {
            inner: Arc::downgrade(inner),
        }
    }

    /// Upgrade to a strong core reference (used by tests).
    #[cfg(test)]
    pub(crate) fn inner_arc(&self) -> Option<Arc<Core<Cx>>> {
        self.inner.upgrade()
    }

    /// The main-thread proxy (see [`Ui`]).
    pub fn ui(&self) -> Ui<Cx> {
        match self.inner.upgrade() {
            Some(inner) => inner.ui.clone(),
            None => Ui::dangling(),
        }
    }

    /// Open a normal top-level window; returns its [`Window`] handle.
    ///
    /// The window starts empty. Fill its initial content via [`Window::blocks`]
    /// and its actions via [`Window::actions`]; keep the handles they return to
    /// maintain the projection later.
    ///
    /// # Examples
    ///
    /// ```
    /// use purview::{ActionError, GuiBridge, Severity, on_ui};
    ///
    /// let (_bridge, app) = GuiBridge::headless().build();
    /// let win = app.open("Order");
    /// win.set_summary("Editing order #12345");
    /// let form = win
    ///     .blocks()
    ///     .fields([("Recipient", ""), ("Amount", "$100.00")]);
    /// win.blocks()
    ///     .notice(Severity::Error, "Recipient is required");
    /// win.actions()
    ///     .add("submit", "Submit order")
    ///     .destructive()
    ///     .on(on_ui(move |_p| {
    ///         form.set("Recipient", "Alice");
    ///         Ok::<_, ActionError>("submitted")
    ///     }));
    /// assert!(win.is_operable());
    /// ```
    pub fn open(&self, title: impl Into<String>) -> Window<Cx> {
        self.open_inner(title.into(), false, None)
    }

    /// Open an app-level modal window (`modal: true`, no owner); returns its
    /// [`Window`] handle.
    pub fn open_app_modal(&self, title: impl Into<String>) -> Window<Cx> {
        self.open_inner(title.into(), true, None)
    }

    /// Current `app://windows` snapshot (§4.2).
    pub fn snapshot(&self) -> WindowsSnapshot {
        match self.inner.upgrade() {
            Some(inner) => inner.state.lock().expect("state mutex poisoned").snapshot(),
            None => WindowsSnapshot {
                operable_window_ids: Vec::new(),
                windows: Vec::new(),
            },
        }
    }

    fn open_inner(&self, title: String, modal: bool, owner: Option<String>) -> Window<Cx> {
        let Some(inner) = self.inner.upgrade() else {
            return Window::dangling();
        };
        open_with_inner(&inner, title, modal, owner)
    }
}

/// Shared open path used by both [`AppHandle`] and [`Window::open_modal`].
pub(crate) fn open_with_inner<Cx>(
    inner: &Arc<Core<Cx>>,
    title: String,
    modal: bool,
    owner: Option<String>,
) -> Window<Cx> {
    // Allocate the id and insert the (empty) window in one short lock, so the
    // window becomes visible atomically; content is added afterwards through
    // the returned handle.
    let win_id = {
        let mut st = inner.state.lock().expect("state mutex poisoned");
        let id = st.alloc_win_id();
        st.insert_window(id.clone(), WindowState::new(title, modal, owner));
        id
    };
    // Record for automatic openedWindowIds if we are inside a handler.
    let _ = OPENED.try_with(|c| c.borrow_mut().push(win_id.clone()));
    inner.signal_dirty();
    Window {
        id: Arc::from(win_id.as_str()),
        inner: Arc::downgrade(inner),
    }
}

/// A window handle. Holds only the window id (an `Arc<str>`, so cloning is a
/// refcount bump — no allocation) and a weak core reference. `Cx` is the host
/// main-thread context (defaults to `()`).
pub struct Window<Cx = ()> {
    id: Arc<str>,
    inner: Weak<Core<Cx>>,
}

clone_by_field!(Window { id, inner });

impl<Cx> Window<Cx> {
    /// The window's `winId` (name-safe; consistent across every interface).
    pub fn id(&self) -> &str {
        self.id.as_ref()
    }

    /// An [`AppHandle`] backed by the same core (for opening top-level windows
    /// from a handler).
    pub fn app(&self) -> AppHandle<Cx> {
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

    /// Open a window-level modal owned by this window; returns its [`Window`]
    /// handle.
    pub fn open_modal(&self, title: impl Into<String>) -> Window<Cx> {
        match self.inner.upgrade() {
            Some(inner) => open_with_inner(&inner, title.into(), true, Some(self.id.to_string())),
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

    /// This window's title, or `None` once it has been closed.
    ///
    /// A host that mirrors the projection onto a real window reads it from
    /// here, so the two titles cannot be given separately and drift.
    pub fn title(&self) -> Option<String> {
        let inner = self.inner.upgrade()?;
        let st = inner.state.lock().expect("state mutex poisoned");
        st.windows.get(&*self.id).map(|w| w.title.clone())
    }

    /// Replace this window's whole projection (§4.4): one lock, one `version`
    /// bump, one notification.
    ///
    /// This is the declarative half of the API, and the one to reach for
    /// wherever the host can tell you that state changed: build a
    /// [`Projection`] from your state and hand it over, rather than patching
    /// blocks one handle at a time. Because it lands as a single write, an
    /// agent can never read a half-updated window — and because every write
    /// through it is compared, describing an unchanged window costs nothing.
    ///
    /// # Examples
    ///
    /// ```
    /// use purview::{Block, GuiBridge, Projection};
    ///
    /// let (_bridge, app) = GuiBridge::headless().build();
    /// let win = app.open("Counter");
    /// win.set_projection(Projection::new().block(Block::fields([("Count", 1)])));
    /// // Describing the same window again is a no-op, not a version bump.
    /// win.set_projection(Projection::new().block(Block::fields([("Count", 1)])));
    /// assert_eq!(app.snapshot().windows[0].version, 2);
    /// ```
    pub fn set_projection(&self, projection: Projection) {
        let Some(inner) = self.inner.upgrade() else {
            return;
        };
        inner.mutate(|st| {
            let Some(w) = st.windows.get_mut(&*self.id) else {
                return ((), false);
            };
            let Projection {
                summary,
                blocks,
                switches,
            } = projection;
            // Each mutator bumps `version` for itself; one description is one
            // change, so the bumps are normalised to a single step at the end.
            let before = w.version;
            let mut changed = w.set_summary(summary);
            changed |= w.set_blocks(blocks);
            for (action, enabled) in switches {
                changed |= w.set_action_available(&action, enabled);
            }
            if w.version != before {
                w.version = before + 1;
            }
            ((), changed)
        });
    }

    /// Push a block into this window's live state and return its [`BlockRef`].
    fn add_block(&self, block: Block) -> BlockRef<Cx> {
        let block_id = match self.inner.upgrade() {
            Some(inner) => inner.mutate(|st| match st.windows.get_mut(&*self.id) {
                Some(w) => (w.push_block(block), true),
                None => (String::new(), false),
            }),
            None => String::new(),
        };
        BlockRef {
            window: self.clone(),
            block: Arc::from(block_id.as_str()),
        }
    }

    /// Access this window's blocks: add new ones (each returns a typed handle
    /// you keep to update it later) or clear them all. See [`Blocks`].
    pub fn blocks(&self) -> Blocks<'_, Cx> {
        Blocks { win: self }
    }

    /// Access this window's actions: register new ones or clear them all. See
    /// [`Actions`].
    pub fn actions(&self) -> Actions<'_, Cx> {
        Actions { win: self }
    }

    fn dangling() -> Window<Cx> {
        Window {
            id: Arc::from(""),
            inner: Weak::new(),
        }
    }
}

/// A window's blocks, obtained from [`Window::blocks`]. A transient borrowing
/// view: each method appends a block and returns its typed handle (keep it to
/// update the block later); [`clear`](Self::clear) removes them all.
pub struct Blocks<'a, Cx = ()> {
    win: &'a Window<Cx>,
}

copy_view!(Blocks);

impl<Cx> Blocks<'_, Cx> {
    /// Add a `fields` block; returns its handle.
    pub fn fields<I, F>(&self, items: I) -> FieldsHandle<Cx>
    where
        I: IntoIterator<Item = F>,
        F: Into<Field>,
    {
        FieldsHandle(self.win.add_block(Block::fields(items)))
    }

    /// Add a `notice` block; returns its handle.
    pub fn notice(&self, severity: Severity, text: impl Into<String>) -> NoticeHandle<Cx> {
        NoticeHandle(self.win.add_block(Block::notice(severity, text)))
    }

    /// Add a `table` block; returns its handle.
    pub fn table<C, R, Row, Cell>(&self, columns: C, rows: R) -> TableHandle<Cx>
    where
        C: IntoIterator<Item = Cell>,
        Cell: Into<String>,
        R: IntoIterator<Item = Row>,
        Row: IntoIterator,
        <Row as IntoIterator>::Item: Serialize,
    {
        TableHandle(self.win.add_block(Block::table(columns, rows)))
    }

    /// Add a truncated `table` block (§9): `rows` is the shown window starting
    /// at `offset`, out of `total` rows overall. Returns its handle.
    pub fn table_truncated<C, R, Row, Cell>(
        &self,
        columns: C,
        rows: R,
        offset: u64,
        total: u64,
    ) -> TableHandle<Cx>
    where
        C: IntoIterator<Item = Cell>,
        Cell: Into<String>,
        R: IntoIterator<Item = Row>,
        Row: IntoIterator,
        <Row as IntoIterator>::Item: Serialize,
    {
        TableHandle(
            self.win
                .add_block(Block::table_truncated(columns, rows, offset, total)),
        )
    }

    /// Add an unordered `list` block; returns its handle.
    pub fn list<I, T>(&self, items: I) -> ListHandle<Cx>
    where
        I: IntoIterator<Item = T>,
        T: Serialize,
    {
        ListHandle(self.win.add_block(Block::list(items)))
    }

    /// Add an ordered `list` block (`ordered: true`); returns its handle.
    pub fn ordered_list<I, T>(&self, items: I) -> ListHandle<Cx>
    where
        I: IntoIterator<Item = T>,
        T: Serialize,
    {
        ListHandle(self.win.add_block(Block::ordered_list(items)))
    }

    /// Add a truncated `list` block (§9): `items` is the shown window starting
    /// at `offset`, out of `total` items overall; `ordered` selects an ordered
    /// or unordered list. Returns its handle.
    pub fn list_truncated<I, T>(
        &self,
        items: I,
        ordered: bool,
        offset: u64,
        total: u64,
    ) -> ListHandle<Cx>
    where
        I: IntoIterator<Item = T>,
        T: Serialize,
    {
        ListHandle(
            self.win
                .add_block(Block::list_truncated(items, ordered, offset, total)),
        )
    }

    /// Add a `text` block; returns its handle.
    pub fn text(&self, text: impl Into<String>) -> TextHandle<Cx> {
        TextHandle(self.win.add_block(Block::text(text)))
    }

    /// Add a `custom` block; returns its (generic) handle.
    pub fn custom(&self, payload: impl Serialize) -> BlockHandle<Cx> {
        BlockHandle(self.win.add_block(Block::custom(payload)))
    }

    /// Add a `media` block (image / screenshot / chart); returns its handle.
    /// `url` may be `https://`, `file://`, or an inline `data:…;base64,…` URL.
    /// Set a text description via [`MediaHandle::set_alt`].
    pub fn media(&self, mime_type: impl Into<String>, url: impl Into<String>) -> MediaHandle<Cx> {
        MediaHandle(self.win.add_block(Block::media(mime_type, url)))
    }

    /// Remove every block (block ids are never reused). Idempotent. Combine
    /// with the add methods to rebuild the window's content wholesale.
    pub fn clear(&self) {
        if let Some(inner) = self.win.inner.upgrade() {
            inner.mutate(|st| match st.windows.get_mut(&*self.win.id) {
                Some(w) => ((), w.clear_blocks()),
                None => ((), false),
            });
        }
    }
}

/// A window's actions, obtained from [`Window::actions`]. A transient borrowing
/// view: [`add`](Self::add) registers one (finish with [`ActionBuilder::on`]);
/// [`clear`](Self::clear) removes them all.
pub struct Actions<'a, Cx = ()> {
    win: &'a Window<Cx>,
}

copy_view!(Actions);

impl<Cx> Actions<'_, Cx> {
    /// Start defining a window-level action. Finish with [`ActionBuilder::on`].
    pub fn add(
        &self,
        name: impl Into<String>,
        title: impl Into<String>,
    ) -> ActionBuilder<NoArgs, Cx> {
        ActionBuilder {
            win: self.win.clone(),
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

    /// Remove every action (triggers `tools/list_changed`). Idempotent.
    pub fn clear(&self) {
        if let Some(inner) = self.win.inner.upgrade() {
            inner.mutate(|st| match st.windows.get_mut(&*self.win.id) {
                Some(w) => ((), w.clear_actions()),
                None => ((), false),
            });
        }
    }
}

/// A fluent builder for one window-level action, created by [`Actions::add`].
///
/// `P` is the tool parameter type, fixed by [`ActionBuilder::params`]; it
/// defaults to [`NoArgs`] for actions with no parameters. `Cx` is the host
/// main-thread context (defaults to `()`), carried by the window handle.
pub struct ActionBuilder<P = NoArgs, Cx = ()> {
    win: Window<Cx>,
    name: String,
    title: String,
    description: Option<String>,
    annotations: Annotations,
    available: bool,
    input_schema: Option<Map<String, Value>>,
    result_schema: Option<Map<String, Value>>,
    _p: PhantomData<fn() -> P>,
}

impl<P, Cx> ActionBuilder<P, Cx> {
    /// Human-readable description.
    pub fn description(mut self, d: impl Into<String>) -> Self {
        self.description = Some(d.into());
        self
    }

    /// Declare the tool parameter type; generates the `inputSchema`.
    pub fn params<T>(self) -> ActionBuilder<T, Cx>
    where
        T: JsonSchema + DeserializeOwned,
    {
        ActionBuilder {
            win: self.win,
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

    /// Finalize with a handler. Accepts an `async` closure (tokio) — with
    /// params (`|p| async …`) or without (`|| async …`) — or an `on_ui(…)`
    /// closure that runs on the main thread in one of four shapes: `|p|`,
    /// `|p, cx|`, `|cx|`, or `||` (any combination of params and the host
    /// context `&mut Cx`). Returns an [`ActionHandle`].
    pub fn on<H, M>(self, handler: H) -> ActionHandle<Cx>
    where
        H: IntoActionHandler<M, P, Cx>,
    {
        let mut input_schema = self.input_schema.unwrap_or_else(empty_object_schema);
        inject_expected_version(&mut input_schema);
        let output_schema = build_output_schema(self.result_schema);
        let win = self.win;
        let name = self.name;
        if let Some(inner) = win.inner.upgrade() {
            let spec = ActionSpec {
                title: self.title,
                description: self.description,
                annotations: self.annotations,
                input_schema: Arc::new(input_schema),
                output_schema: Arc::new(output_schema),
                available: self.available,
                handler: handler.into_handler(inner.ui.clone()).0,
            };
            let insert_name = name.clone();
            inner.mutate(|st| match st.windows.get_mut(&*win.id) {
                Some(w) => {
                    w.actions.insert(insert_name, spec);
                    ((), true)
                }
                None => ((), false),
            });
        }
        ActionHandle {
            win: win.id,
            name,
            inner: win.inner,
        }
    }
}

/// Handle to a registered action; toggle availability or remove it. `Cx` is the
/// host main-thread context (defaults to `()`).
pub struct ActionHandle<Cx = ()> {
    win: Arc<str>,
    name: String,
    inner: Weak<Core<Cx>>,
}

clone_by_field!(ActionHandle { win, name, inner });

impl<Cx> ActionHandle<Cx> {
    /// Run `f` against this action's spec, notifying when it reports a change.
    /// A window or action that is gone is a no-op.
    fn edit(&self, f: impl FnOnce(&mut ActionSpec) -> bool) {
        if let Some(inner) = self.inner.upgrade() {
            inner.mutate(|st| {
                let changed = st
                    .windows
                    .get_mut(&*self.win)
                    .and_then(|w| w.actions.get_mut(&self.name))
                    .is_some_and(f);
                ((), changed)
            });
        }
    }

    /// Show or hide this action in `tools/list` (triggers
    /// `tools/list_changed`).
    pub fn set_available(&self, available: bool) {
        self.edit(|a| replace_if_new(&mut a.available, available));
    }

    /// Update this action's human-readable `title` (triggers
    /// `tools/list_changed`).
    pub fn set_title(&self, title: impl Into<String>) {
        let title = title.into();
        self.edit(|a| replace_if_new(&mut a.title, title));
    }

    /// Update this action's `description` (triggers `tools/list_changed`).
    pub fn set_description(&self, description: impl Into<String>) {
        let description = Some(description.into());
        self.edit(|a| replace_if_new(&mut a.description, description));
    }

    /// Remove the action entirely.
    pub fn remove(&self) {
        if let Some(inner) = self.inner.upgrade() {
            inner.mutate(|st| {
                let changed = st
                    .windows
                    .get_mut(&*self.win)
                    .is_some_and(|w| w.actions.shift_remove(&self.name).is_some());
                ((), changed)
            });
        }
    }
}

/// Define one typed block handle: the newtype over [`BlockRef`], its `Clone`,
/// and the two methods every block handle shares. Its block-specific methods
/// are written out in an ordinary `impl` below each invocation.
macro_rules! block_handle {
    ($(#[$attr:meta])* $name:ident) => {
        $(#[$attr])*
        pub struct $name<Cx = ()>(BlockRef<Cx>);

        impl<Cx> Clone for $name<Cx> {
            fn clone(&self) -> Self {
                $name(self.0.clone())
            }
        }

        impl<Cx> $name<Cx> {
            /// Convert into the type-erased [`BlockRef`].
            pub fn into_block_ref(self) -> BlockRef<Cx> {
                self.0
            }

            /// Remove this block.
            pub fn remove(&self) {
                self.0.remove();
            }
        }
    };
}

/// A type-erased handle to one block, shared by every typed block handle. Holds
/// the window handle (id + core) plus the block id; every field is an
/// `Arc`/`Weak`, so cloning is refcount bumps with no allocation. Obtain one
/// from any typed handle via `into_block_ref` to store blocks of different
/// kinds uniformly and `replace`/`remove` them.
pub struct BlockRef<Cx = ()> {
    window: Window<Cx>,
    block: Arc<str>,
}

clone_by_field!(BlockRef { window, block });

impl<Cx> BlockRef<Cx> {
    /// Run `f` against this block's window, passing the block id (borrowed, no
    /// clone). Runs synchronously under the state lock.
    fn mutate(&self, f: impl FnOnce(&mut WindowState, &str) -> bool) {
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

    /// Replace the underlying block with a new one, keeping its id. The
    /// replacement may be a different block type.
    pub fn replace(&self, block: Block) {
        self.mutate(move |w, id| w.replace_block(id, block));
    }

    /// Remove the underlying block. Idempotent.
    pub fn remove(&self) {
        self.mutate(|w, id| w.remove_block(id));
    }
}

block_handle! {
    /// Handle to a `fields` block. `Cx` is the host main-thread context (`()` by
    /// default).
    FieldsHandle
}

impl<Cx> FieldsHandle<Cx> {
    /// Set a field's value by label. The value accepts any `Serialize`. Call
    /// this from your UI's change events to keep the projection in sync.
    ///
    /// **Upsert:** if no field has this label, a new one is *appended* (so a
    /// mistyped label silently adds a field rather than erroring — this is what
    /// lets a projection grow fields dynamically). Sensitive fields (§4.5) are
    /// left unchanged; reset them via [`set_sensitive`](Self::set_sensitive).
    ///
    /// # Examples
    ///
    /// ```
    /// use purview::GuiBridge;
    ///
    /// let (_bridge, app) = GuiBridge::headless().build();
    /// let win = app.open("A");
    /// let form = win.blocks().fields([("Name", "")]);
    /// // Later, when the real UI changes:
    /// form.set("Name", "Alice");
    /// form.set("Age", 30); // "Age" is new → appended (any Serialize value)
    /// ```
    pub fn set(&self, label: &str, value: impl Serialize) {
        let value = to_value(value);
        self.0.mutate(move |w, id| w.set_field(id, label, value));
    }

    /// Remove a single field by label.
    pub fn remove_field(&self, label: &str) {
        self.0.mutate(move |w, id| w.remove_field(id, label));
    }

    /// Mark a field sensitive (redacting its value, §4.5) or clear the flag.
    /// Redaction is one-way: clearing it does not restore the plaintext, so set
    /// a fresh value with [`set`](Self::set) afterwards.
    pub fn set_sensitive(&self, label: &str, sensitive: bool) {
        self.0
            .mutate(move |w, id| w.set_field_sensitive(id, label, sensitive));
    }
}

block_handle! {
    /// Handle to a `notice` block. `Cx` is the host main-thread context (`()` by
    /// default).
    NoticeHandle
}

impl<Cx> NoticeHandle<Cx> {
    /// Set the severity and text.
    pub fn set(&self, severity: Severity, text: impl Into<String>) {
        let text = text.into();
        self.0.mutate(move |w, id| w.set_notice(id, severity, text));
    }
}

block_handle! {
    /// Handle to a `table` block. `Cx` is the host main-thread context (`()` by
    /// default).
    TableHandle
}

impl<Cx> TableHandle<Cx> {
    /// Append a row. Cells accept any `Serialize`.
    pub fn push_row<R, Cell>(&self, cells: R)
    where
        R: IntoIterator<Item = Cell>,
        Cell: Serialize,
    {
        let cells: Vec<Value> = cells.into_iter().map(to_value).collect();
        self.0.mutate(move |w, id| w.push_row(id, cells));
    }

    /// Replace every row at once (the columns are kept).
    ///
    /// Prefer this over [`clear_rows`](Self::clear_rows) plus a loop of
    /// [`push_row`](Self::push_row) when mirroring a collection: it takes the
    /// state lock once and bumps `version` once, so no reader can observe the
    /// table between the clear and its refill.
    ///
    /// # Examples
    ///
    /// ```
    /// use purview::GuiBridge;
    ///
    /// let (_bridge, app) = GuiBridge::headless().build();
    /// let win = app.open("Todos");
    /// let table = win.blocks().table(["#", "Task"], [["1", "write docs"]]);
    /// // Later, from your UI's change event — one call, one version bump:
    /// table.set_rows([["1", "write docs"], ["2", "read them"]]);
    /// ```
    pub fn set_rows<R, Row, Cell>(&self, rows: R)
    where
        R: IntoIterator<Item = Row>,
        Row: IntoIterator<Item = Cell>,
        Cell: Serialize,
    {
        let rows: Vec<Vec<Value>> = rows
            .into_iter()
            .map(|row| row.into_iter().map(to_value).collect())
            .collect();
        self.0.mutate(move |w, id| w.set_rows(id, rows));
    }

    /// Replace a whole row by index (out-of-range is a no-op).
    pub fn set_row<R, Cell>(&self, index: usize, cells: R)
    where
        R: IntoIterator<Item = Cell>,
        Cell: Serialize,
    {
        let cells: Vec<Value> = cells.into_iter().map(to_value).collect();
        self.0
            .mutate(move |w, id| w.set_table_row(id, index, cells));
    }

    /// Set a single cell by row/column index (out-of-range is a no-op).
    pub fn set_cell(&self, row: usize, col: usize, value: impl Serialize) {
        let value = to_value(value);
        self.0
            .mutate(move |w, id| w.set_table_cell(id, row, col, value));
    }

    /// Remove a row by index (out-of-range is a no-op).
    pub fn remove_row(&self, index: usize) {
        self.0.mutate(move |w, id| w.remove_table_row(id, index));
    }

    /// Remove every row (keeps the columns).
    pub fn clear_rows(&self) {
        self.0.mutate(|w, id| w.clear_table_rows(id));
    }

    /// Set the truncation window (§9): the rows shown start at `offset`, out of
    /// `total` rows overall.
    ///
    /// Note: a later [`push_row`](Self::push_row) does *not* adjust `total` —
    /// on a truncated table, keep `total` correct by calling this again
    /// after the underlying row count changes.
    pub fn set_truncation(&self, offset: u64, total: u64) {
        self.0
            .mutate(move |w, id| w.set_table_truncation(id, offset, total));
    }
}

block_handle! {
    /// Handle to a `list` block. `Cx` is the host main-thread context (`()` by
    /// default).
    ListHandle
}

impl<Cx> ListHandle<Cx> {
    /// Append an item. Items accept any `Serialize`.
    pub fn push(&self, item: impl Serialize) {
        let item = to_value(item);
        self.0.mutate(move |w, id| w.push_item(id, item));
    }

    /// Replace every item at once.
    ///
    /// Prefer this over [`clear_items`](Self::clear_items) plus a loop of
    /// [`push`](Self::push) when mirroring a collection: it takes the state
    /// lock once and bumps `version` once, so no reader can observe the list
    /// between the clear and its refill.
    pub fn set_all<I, T>(&self, items: I)
    where
        I: IntoIterator<Item = T>,
        T: Serialize,
    {
        let items: Vec<Value> = items.into_iter().map(to_value).collect();
        self.0.mutate(move |w, id| w.set_items(id, items));
    }

    /// Replace a single item by index (out-of-range is a no-op).
    pub fn set_item(&self, index: usize, item: impl Serialize) {
        let item = to_value(item);
        self.0.mutate(move |w, id| w.set_list_item(id, index, item));
    }

    /// Remove an item by index (out-of-range is a no-op).
    pub fn remove_item(&self, index: usize) {
        self.0.mutate(move |w, id| w.remove_list_item(id, index));
    }

    /// Remove every item.
    pub fn clear_items(&self) {
        self.0.mutate(|w, id| w.clear_list_items(id));
    }

    /// Set the truncation window (§9): the items shown start at `offset`, out
    /// of `total` items overall.
    ///
    /// Note: a later [`push`](Self::push) does *not* adjust `total` — on a
    /// truncated list, keep `total` correct by calling this again after the
    /// underlying item count changes.
    pub fn set_truncation(&self, offset: u64, total: u64) {
        self.0
            .mutate(move |w, id| w.set_list_truncation(id, offset, total));
    }
}

block_handle! {
    /// Handle to a `text` block. `Cx` is the host main-thread context (`()` by
    /// default).
    TextHandle
}

impl<Cx> TextHandle<Cx> {
    /// Replace the text.
    pub fn set(&self, text: impl Into<String>) {
        let new = Block::text(text);
        self.0.mutate(move |w, id| w.replace_block(id, new));
    }
}

block_handle! {
    /// Generic block handle (for `custom`/dynamic blocks). `Cx` is the host
    /// main-thread context (`()` by default).
    BlockHandle
}

impl<Cx> BlockHandle<Cx> {
    /// Replace the entire block, keeping its id.
    pub fn replace(&self, block: Block) {
        self.0.replace(block);
    }
}

block_handle! {
    /// Handle to a `media` block. `Cx` is the host main-thread context (`()` by
    /// default).
    MediaHandle
}

impl<Cx> MediaHandle<Cx> {
    /// Replace the source (MIME type and URL), keeping the `alt` description.
    pub fn set(&self, mime_type: impl Into<String>, url: impl Into<String>) {
        let (mime_type, url) = (mime_type.into(), url.into());
        self.0.mutate(move |w, id| w.set_media(id, mime_type, url));
    }

    /// Set the `alt` text description (the semantic fallback for the agent).
    pub fn set_alt(&self, alt: impl Into<String>) {
        let alt = alt.into();
        self.0.mutate(move |w, id| w.set_media_alt(id, Some(alt)));
    }

    /// Clear the `alt` description.
    pub fn clear_alt(&self) {
        self.0.mutate(|w, id| w.set_media_alt(id, None));
    }
}
