#![deny(private_interfaces, unreachable_pub)]
#![warn(missing_docs)]

//! Expose a multi-window GUI to AI agents over MCP, implementing the
//! **MCP GUI Bridge Protocol v0.1.0** (the specification lives in
//! `website/spec/`).
//! Built on [`rmcp`](https://crates.io/crates/rmcp) 3.1.
//!
//! # Mental model
//!
//! The library keeps a **projection** of your real GUI: a set of windows, each
//! carrying semantic `blocks` (text / fields / tables / lists / notices / media
//! / custom). You never build protocol messages; you describe windows and their
//! content, and the library serves them. Two flows:
//!
//! - **Read side (GUI → library).** [`AppHandle::open`] returns a [`Window`];
//!   fill its initial content via [`Window::blocks`] ([`Blocks::fields`],
//!   [`Blocks::table`], …), then keep it current through the typed handles they
//!   return ([`FieldsHandle::set`], [`TableHandle::push_row`], …) and
//!   [`Window::set_summary`] from your UI's change events. **This is the only
//!   place blocks change.**
//! - **Write side (agent → GUI).** Each window-level action becomes an MCP tool
//!   named `{winId}__{action}`. Its handler triggers real business logic / GUI
//!   operations; it does **not** edit the projection directly — the change
//!   flows back through the read side.
//!
//! The library owns every protocol detail: the single `app://windows` resource,
//! dynamic `tools/list` (only currently operable windows appear), operability
//! (modal chains + app-modal collapse → `operableWindowIds`), optimistic
//! concurrency (`version` / `expectedVersion` / `stale_state`, checked before
//! your handler runs), the fixed error-code set, sensitive redaction,
//! automatic `openedWindowIds` tracking, and multi-session notifications.
//!
//! # Integrating in four steps
//!
//! ## 1. Build the bridge
//!
//! For a headless build (no real UI) use [`GuiBridge::headless`]. To bind the
//! bridge to a real toolkit, use [`GuiBridge::builder`] and say how to post a
//! closure onto your UI's main thread; that closure is later handed the host
//! context `&mut Cx` (e.g. gpui's `&mut App`) so main-thread work can reach
//! real widgets (see [Threading](#threading)).
//!
//! ```
//! use purview::GuiBridge;
//!
//! let (bridge, app) = GuiBridge::headless()
//!     .instructions_append("This is an order-management app.")
//!     .build();
//! # let _ = (bridge, app);
//! ```
//!
//! ## 2. Declare windows: initial state + actions
//!
//! `app.open(title)` returns a [`Window`] handle. Fill it via
//! [`Window::blocks`] (each block method returns a typed handle you keep for
//! step 3) and register actions via [`Window::actions`]. Clone the handle to
//! capture it into an action handler.
//!
//! ```
//! # use purview::{ActionError, GuiBridge, Severity, on_ui};
//! # let (bridge, app) = GuiBridge::headless().build();
//! let win = app.open("Order");
//! win.set_summary("Editing order #12345");
//! let form = win
//!     .blocks()
//!     .fields([("Recipient", ""), ("Amount", "$100.00")]);
//! win.blocks()
//!     .notice(Severity::Error, "Recipient is required");
//!
//! let opener = win.clone();
//! win.actions()
//!     .add("submit", "Submit order")
//!     .destructive() // → destructiveHint
//!     .on(on_ui(move |_p| {
//!         // pure-UI action, main thread
//!         let _d1 = opener.open_modal("Confirm"); // openedWindowIds auto
//!         Ok::<_, ActionError>("submitted, confirmation opened")
//!     }));
//!
//! // `close` is not special — define it as an ordinary action:
//! let closer = win.clone();
//! win.actions().add("close", "Close").on(on_ui(move |_p| {
//!     closer.close(); // projection bookkeeping
//!     Ok::<_, ActionError>("closed")
//! }));
//! # let _ = (win, form, bridge);
//! ```
//!
//! ## 3. Maintain the projection from your UI events
//!
//! Whenever a real value changes (human input, background load, an agent action
//! taking effect), push it into the projection through the handles you kept.
//! Version bumps and notifications are automatic.
//!
//! ```
//! # use purview::{FieldsHandle, Window};
//! fn on_recipient_changed(form: &FieldsHandle, win: &Window, value: &str) {
//!     form.set("Recipient", value); // any Serialize value; auto version++ + notify
//!     win.set_summary(if value.is_empty() {
//!         "…recipient empty"
//!     } else {
//!         "…ready"
//!     });
//! }
//! ```
//!
//! ## 4. Serve
//!
//! **Embedded in a GUI** (no tokio runtime of your own): start the server on a
//! dedicated background thread and keep the returned handle. The GUI thread is
//! never blocked; dropping the handle (or calling `.stop()`) shuts it down.
//!
//! ```no_run
//! # fn main() -> Result<(), purview::ServeError> {
//! # let (bridge, app) = purview::GuiBridge::headless().build();
//! let bound = bridge.http().bind("127.0.0.1:0")?; // 0: the OS picks a port
//! println!("MCP endpoint: http://{}", bound.local_addr());
//! let running = bound.spawn();
//! // run your GUI event loop here; keep `running` alive for its lifetime.
//! # let _ = (app, running);
//! # Ok(())
//! # }
//! ```
//!
//! `spawn_stdio()` is the shape for stdio, which has no address to report.
//! Binding on this thread is what makes a port already in use an error you can
//! act on rather than a running app behind an unreachable server — and
//! [`BoundHttp`] is the one type that knows an address, which is what to show
//! the user or hand to a client.
//!
//! [`GuiBridge::http`] is also where HTTP-only settings live, so stdio never
//! sees them. Chief among them is [`HttpBuilder::token`]: loopback is not a
//! permission boundary, since every process on the machine — and every page in
//! the user's browser — can reach the port.
//!
//! **Headless / server main** (you already run on tokio): await the blocking
//! form until the connection closes.
//!
//! ```no_run
//! # async fn run(bridge: purview::GuiBridge) -> Result<(), purview::ServeError> {
//! bridge.serve_stdio().await // or bridge.http().bind(addr)?.serve().await
//! //
//! # }
//! ```
//!
//! # Threading
//!
//! The MCP server runs on tokio; real GUI widgets are usually main-thread-only.
//! The rules:
//!
//! - **State updates are thread-safe.** [`AppHandle`], [`Window`], and the
//!   block handles are `Send + Sync + Clone` and may be called from any thread;
//!   they never block on the runtime.
//! - **Callbacks run on tokio.** To touch real widgets, hop to the main thread
//!   with `app.ui().`[`run`](Ui::run)`(|cx| { … }).await`, or write the whole
//!   action as `on_ui(|p, cx| { … })`. Both hand your closure the host context
//!   `&mut Cx`.
//! - **Register the hop once** as the [`GuiBridge::builder`] argument: it
//!   marshals a `Box<dyn FnOnce(&mut Cx) + Send>` onto your framework's main
//!   loop, where it is later run with the host context. The context type `Cx`
//!   is whatever your toolkit hands out on the main thread and need not be
//!   `Send` (e.g. gpui's `App`, which is `!Send`):
//!   - **gpui** — post over a channel; a `cx.spawn` loop drains it and runs
//!     each closure via `AsyncApp::update(|app| …)`, so `Cx = App`.
//!   - **Slint** — `slint::invoke_from_event_loop`; reach widgets via a weak
//!     handle inside the closure.
//!   - **GTK** — `glib::idle_add`; **egui** — enqueue and drain on repaint.
//!
//!   No GUI toolkit is linked by this crate.
//!
//! # Handler forms
//!
//! [`ActionBuilder::on`] takes one of these explicit forms:
//!
//! - [`on_ui`]`(|p| { … })` / [`on_ui`]`(|| { … })` — run on the main thread;
//!   pure-UI logic that does not need the host context (with or without
//!   params).
//! - [`on_ui`]`(|p, cx| { … })` / [`on_ui`]`(|cx| { … })` — run on the main
//!   thread and receive the host context `&mut Cx` (e.g. gpui's `&mut App`) to
//!   drive real widgets (with or without params).
//! - `|p| async move { … }` / `|| async move { … }` — run on tokio for async
//!   business logic; reach the UI thread inside with `app.ui().run(|cx|
//!   …).await`.
//!
//! The parameter `p` is the tool's arguments, typed via
//! [`ActionBuilder::params`] (defaulting to [`NoArgs`] when there are none);
//! the parameterless forms fix it to [`NoArgs`].
//! Return `&str` / `String` / [`Outcome`] on success (e.g.
//! `Outcome::message("done").with(result)`), or `Err(`[`ActionError`]`)` on
//! failure (e.g. [`ActionError::field`] for a field-level validation error).

mod action;
mod block;
mod builder;
mod error;
mod handle;
mod macros;
mod notify;
mod projection;
mod server;
mod snapshot;
mod state;
mod ui;

pub use crate::{
    action::{IntoActionHandler, NoArgs, RegisteredHandler},
    block::{Block, Field, Severity},
    builder::{BoundHttp, GuiBridge, GuiBridgeBuilder, HttpBuilder, RunningBridge},
    error::{ActionError, ErrorCode, FieldError, ServeError},
    handle::{
        ActionBuilder, ActionHandle, Actions, AppHandle, BlockHandle, BlockRef, Blocks,
        FieldsHandle, ListHandle, MediaHandle, NoticeHandle, TableHandle, TextHandle, Window,
    },
    projection::Projection,
    snapshot::{Outcome, WindowOut, WindowsSnapshot},
    ui::{OnUi, Ui, on_ui},
};
