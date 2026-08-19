//! [`PurviewAppExt`]: reach the installed [`AppHandle`] from any gpui context.

use std::net::SocketAddr;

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

    /// The address the MCP server is listening on — the port the OS picked,
    /// when the requested one was `0`.
    ///
    /// `None` if no bridge was installed, or if it serves over stdio (which has
    /// no address). Use it to reach the address from a view or a handler, long
    /// after setup — to render it, or to put "copy the connect command" behind
    /// a button.
    ///
    /// The `Option` is honest here in a way it would not be at the setup site:
    /// an `App` may carry either transport, so this caller genuinely cannot
    /// know. Where the transport *is* known the address comes without one,
    /// from [`BoundBridge::local_addr`](crate::BoundBridge::local_addr).
    fn purview_addr(&self) -> Option<SocketAddr>;
}

impl PurviewAppExt for App {
    fn purview(&self) -> AppHandle<App> {
        self.global::<Installed>().app.clone()
    }

    fn try_purview(&self) -> Option<AppHandle<App>> {
        self.try_global::<Installed>().map(|i| i.app.clone())
    }

    fn purview_addr(&self) -> Option<SocketAddr> {
        self.try_global::<Installed>().and_then(|i| i.addr)
    }
}
