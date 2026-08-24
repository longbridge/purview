//! Type aliases fixing `Cx = gpui::App`, plus re-exports of purview's
//! non-generic types, so gpui hosts avoid spelling `<App>` everywhere.
//!
//! The two handles a gpui app actually holds — [`PvApp`](crate::PvApp) and
//! [`PvWindow`](crate::PvWindow) — are newtypes rather than aliases; see
//! [`crate::window`] for why.

use gpui::App;

/// [`purview::Actions`] over gpui's `App`.
pub type PvActions<'a> = purview::Actions<'a, App>;
/// [`purview::ActionHandle`] over gpui's `App`.
pub type PvAction = purview::ActionHandle<App>;
/// [`purview::Ui`] over gpui's `App` — the main-thread proxy an `async` handler
/// captures to hop back with `ui.run(|app| …).await`.
pub type PvUi = purview::Ui<App>;

// Non-generic purview types + the `on_ui` entry point — no name clash with
// gpui, so `use purview_gpui::*` is safe alongside `use gpui::*`.
pub use purview::{
    ActionError, Block, Field, NoArgs, Outcome, Projection, Severity, WindowsSnapshot, on_ui,
};
