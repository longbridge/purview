//! [`PurviewAppExt`]: reach the installed [`AppHandle`] from any gpui context.

use gpui::App;
use purview::AppHandle;

use crate::install::Installed;

/// Extension on gpui's [`App`] (and thus any `Context<V>`, which derefs to it)
/// to reach the bridge's [`AppHandle`] — e.g. `cx.purview().open("Detail")` to
/// open another projected window from inside a view or handler.
pub trait PurviewAppExt {
    /// The installed bridge's [`AppHandle`].
    ///
    /// # Panics
    ///
    /// Panics if no bridge was installed on this `App` (see
    /// [`Bridge`](crate::Bridge)).
    fn purview(&self) -> AppHandle<App>;

    /// The installed bridge's [`AppHandle`], or `None` if none was installed.
    fn try_purview(&self) -> Option<AppHandle<App>>;
}

impl PurviewAppExt for App {
    fn purview(&self) -> AppHandle<App> {
        self.global::<Installed>().app.clone()
    }

    fn try_purview(&self) -> Option<AppHandle<App>> {
        self.try_global::<Installed>().map(|i| i.app.clone())
    }
}
