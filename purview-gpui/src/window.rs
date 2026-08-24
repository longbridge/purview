//! [`PvApp`] and [`PvWindow`]: `Cx = gpui::App` fixed, and with it one way in.
//!
//! These are newtypes, not aliases, and that is the point. purview's core
//! carries two layers: an imperative one (keep a handle per block, poke it when
//! something changes) for hosts that get no notification when state moves, and
//! a declarative one ([`Projection`]) for hosts that do. gpui is firmly in the
//! second camp — `cx.notify()` *is* that signal — so a gpui app should have one
//! way to describe a window, not two.
//!
//! An alias could not deliver that: `Window::blocks` is an inherent method, so
//! it stays callable however carefully the handle types are hidden. Wrapping is
//! what actually settles it. The imperative layer is still reachable through
//! [`PvWindow::into_core`] for anyone who means it.

use gpui::App;
use purview::{Actions, AppHandle, Projection, WindowsSnapshot};

use crate::aliases::PvUi;

/// [`purview::AppHandle`] over gpui's `App`: open windows, read the snapshot.
///
/// Cheap to clone, safe to keep anywhere.
pub struct PvApp(AppHandle<App>);

impl Clone for PvApp {
    fn clone(&self) -> Self {
        PvApp(self.0.clone())
    }
}

impl PvApp {
    pub(crate) fn new(app: AppHandle<App>) -> Self {
        PvApp(app)
    }

    /// Open a normal top-level window.
    ///
    /// The window starts empty; give it content by describing it — see
    /// [`PvWindow::set_projection`] and [`crate::Project`].
    pub fn open(&self, title: impl Into<String>) -> PvWindow {
        PvWindow(self.0.open(title))
    }

    /// Open an app-level modal window (`modal: true`, no owner).
    pub fn open_app_modal(&self, title: impl Into<String>) -> PvWindow {
        PvWindow(self.0.open_app_modal(title))
    }

    /// Current `app://windows` snapshot (§4.2).
    pub fn snapshot(&self) -> WindowsSnapshot {
        self.0.snapshot()
    }

    /// The main-thread proxy an `async` handler captures to hop back with
    /// `ui.run(|app| …).await`.
    pub fn ui(&self) -> PvUi {
        self.0.ui()
    }

    /// The core handle, imperative layer and all — the escape hatch, for when
    /// you mean to reach past the declarative API.
    pub fn into_core(self) -> AppHandle<App> {
        self.0
    }
}

/// [`purview::Window`] over gpui's `App` (also avoiding the `gpui::Window` name
/// clash).
///
/// Cheap to clone, safe to store in a view or a handler. Operations on a window
/// that has been closed are no-ops.
pub struct PvWindow(purview::Window<App>);

impl Clone for PvWindow {
    fn clone(&self) -> Self {
        PvWindow(self.0.clone())
    }
}

impl PvWindow {
    /// This window's `winId` — the prefix of every tool it offers.
    pub fn id(&self) -> &str {
        self.0.id()
    }

    /// This window's title, or `None` once it has been closed.
    pub fn title(&self) -> Option<String> {
        self.0.title()
    }

    /// Whether an agent may operate this window right now (§4.3): false while a
    /// modal it owns is open.
    pub fn is_operable(&self) -> bool {
        self.0.is_operable()
    }

    /// Open a modal owned by this window. While it lives, this window's tools
    /// leave `tools/list`.
    pub fn open_modal(&self, title: impl Into<String>) -> PvWindow {
        PvWindow(self.0.open_modal(title))
    }

    /// Retire the projection. [`attach`](Self::attach) does this for you when
    /// the real window closes.
    pub fn close(&self) {
        self.0.close();
    }

    /// The app handle this window belongs to.
    pub fn app(&self) -> PvApp {
        PvApp(self.0.app())
    }

    /// This window's actions: register the tools an agent may call.
    pub fn actions(&self) -> Actions<'_, App> {
        self.0.actions()
    }

    /// Replace this window's whole projection in one write.
    ///
    /// Reach for [`attach`](Self::attach) instead wherever a view owns the
    /// state: it keeps this current for you. Call this directly for a window
    /// with no view behind it — a confirmation modal that is only a summary and
    /// two tools, say.
    ///
    /// [`attach`]: Self::attach
    pub fn set_projection(&self, projection: Projection) {
        self.0.set_projection(projection);
    }

    /// The core handle, imperative layer and all — the escape hatch, for when
    /// you mean to reach past the declarative API.
    pub fn into_core(self) -> purview::Window<App> {
        self.0
    }
}
