#![deny(private_interfaces, unreachable_pub)]
#![warn(missing_docs)]

//! A framework for exposing a multi-window GUI to AI agents over MCP, per the
//! **MCP GUI Bridge Protocol v1.0** (see `docs/mcp-gui-bridge-spec.html`).
//!
//! The library owns all the protocol plumbing — the single `app://windows`
//! resource, dynamic `tools/list`, operability computation, versioning,
//! optimistic-concurrency checks, error codes, sensitive redaction, and
//! multi-session notifications. The developer only maps their real GUI to two
//! things: **state → blocks** and **actions → their own operations**.
//!
//! It is framework-agnostic: no GUI toolkit is linked. Cross-thread work goes
//! onto the UI main thread via a single registered hop
//! ([`GuiBridgeBuilder::ui_thread`] plus [`Ui::run`] / [`on_ui`]).
//!
//! ```no_run
//! use mcp_gui_bridge::{ActionError, GuiBridge, ServeError, on_ui};
//!
//! # async fn demo() -> Result<(), ServeError> {
//! let (bridge, app) = GuiBridge::builder().build();
//! let _win = app.open("Order", |w| {
//!     w.summary("Editing order #12345");
//!     let _form = w.fields([("Recipient", ""), ("Amount", "$100.00")]);
//!     w.action("submit", "Submit order")
//!         .destructive()
//!         .on(on_ui(|_p| Ok::<_, ActionError>("submitted")));
//! });
//! bridge.serve_stdio().await
//! # }
//! ```

mod action;
mod block;
mod builder;
mod error;
mod handle;
mod model;
mod notify;
mod server;
mod state;
mod ui;

pub use crate::{
    action::{
        AsyncMarker, IntoActionHandler, IntoHook, NoArgs, RegisteredHandler, RegisteredHook,
        UiMarker,
    },
    block::{Block, Field, Severity},
    builder::{GuiBridge, GuiBridgeBuilder},
    error::{ActionError, ErrorCode, FieldError, ServeError},
    handle::{
        ActionBuilder, ActionHandle, AppHandle, BlockHandle, FieldsHandle, ListHandle,
        NoticeHandle, TableHandle, TextHandle, Window, WindowBuilder,
    },
    model::{Outcome, WindowOut, WindowsSnapshot},
    ui::{OnUi, Ui, on_ui},
};
