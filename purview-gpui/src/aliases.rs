//! Type aliases fixing `Cx = gpui::App`, plus re-exports of purview's
//! non-generic types, so gpui hosts avoid spelling `<App>` everywhere.

use gpui::App;

/// [`purview::AppHandle`] over gpui's `App`.
pub type PvApp = purview::AppHandle<App>;
/// [`purview::Window`] over gpui's `App` (avoids the `gpui::Window` name
/// clash).
pub type PvWindow = purview::Window<App>;
/// [`purview::Blocks`] over gpui's `App`.
pub type PvBlocks<'a> = purview::Blocks<'a, App>;
/// [`purview::Actions`] over gpui's `App`.
pub type PvActions<'a> = purview::Actions<'a, App>;
/// [`purview::FieldsHandle`] over gpui's `App`.
pub type PvFields = purview::FieldsHandle<App>;
/// [`purview::TableHandle`] over gpui's `App`.
pub type PvTable = purview::TableHandle<App>;
/// [`purview::ListHandle`] over gpui's `App`.
pub type PvList = purview::ListHandle<App>;
/// [`purview::TextHandle`] over gpui's `App`.
pub type PvText = purview::TextHandle<App>;
/// [`purview::NoticeHandle`] over gpui's `App`.
pub type PvNotice = purview::NoticeHandle<App>;
/// [`purview::MediaHandle`] over gpui's `App`.
pub type PvMedia = purview::MediaHandle<App>;
/// [`purview::BlockHandle`] over gpui's `App`.
pub type PvBlock = purview::BlockHandle<App>;
/// [`purview::ActionHandle`] over gpui's `App`.
pub type PvAction = purview::ActionHandle<App>;
/// [`purview::BlockRef`] over gpui's `App`.
pub type PvBlockRef = purview::BlockRef<App>;
/// [`purview::Ui`] over gpui's `App` — the main-thread proxy an `async` handler
/// captures to hop back with `ui.run(|app| …).await`.
pub type PvUi = purview::Ui<App>;

// Non-generic purview types + the `on_ui` entry point — no name clash with
// gpui, so `use purview_gpui::*` is safe alongside `use gpui::*`.
pub use purview::{ActionError, Block, Field, NoArgs, Outcome, Severity, on_ui};
