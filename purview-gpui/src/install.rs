//! One-call bridge setup: [`Bridge`] wires the `Send` channel, poster, build,
//! background server, main-thread drain loop, and keep-alive, returning a
//! ready [`AppHandle`].

use gpui::{App, Global};
use purview::{AppHandle, GuiBridge, RunningBridge};
use tokio::net::ToSocketAddrs;

/// Builder that installs a purview bridge onto a live gpui [`App`].
///
/// Call one of the `install_*` methods inside `Application::run`'s
/// `|cx: &mut App|` closure; it returns a [`purview::AppHandle`] on which you
/// declare windows and actions exactly as with the core crate. The channel,
/// drain loop, and server-handle lifetime are all handled internally (the
/// server stops when the `App` tears down).
#[derive(Default)]
pub struct Bridge {
    instructions: Option<String>,
}

impl Bridge {
    /// Start a new bridge builder.
    pub fn new() -> Self {
        Bridge::default()
    }

    /// Append to the MCP `instructions` (mirrors
    /// [`GuiBridgeBuilder::instructions_append`](purview::GuiBridgeBuilder::instructions_append)).
    pub fn instructions_append(mut self, extra: impl Into<String>) -> Self {
        let extra = extra.into();
        self.instructions = Some(match self.instructions.take() {
            Some(s) => format!("{s}\n\n{extra}"),
            None => extra,
        });
        self
    }

    /// Serve MCP over Streamable HTTP on a background thread and return the
    /// [`AppHandle`]. Wires channel + poster + build + spawn + drain +
    /// keep-alive.
    pub fn install_http(
        self,
        cx: &mut App,
        addr: impl ToSocketAddrs + Send + 'static,
    ) -> AppHandle<App> {
        self.install(cx, move |bridge| bridge.spawn_http(addr))
    }

    /// Serve MCP over stdio on a background thread and return the
    /// [`AppHandle`].
    pub fn install_stdio(self, cx: &mut App) -> AppHandle<App> {
        self.install(cx, |bridge| bridge.spawn_stdio())
    }

    fn install(
        self,
        cx: &mut App,
        spawn: impl FnOnce(GuiBridge<App>) -> RunningBridge,
    ) -> AppHandle<App> {
        debug_assert!(
            cx.try_global::<Installed>().is_none(),
            "purview-gpui: install a bridge only once per App"
        );

        // The poster (running on the background MCP thread) sends each
        // `FnOnce(&mut App)` over this `Send` channel; the drain loop below
        // applies them on the main thread. `AsyncApp` is `!Send`, so a `Send`
        // channel is the necessary bridge.
        let (tx, mut rx) =
            tokio::sync::mpsc::unbounded_channel::<Box<dyn FnOnce(&mut App) + Send>>();

        let builder = GuiBridge::builder(move |task: Box<dyn FnOnce(&mut App) + Send>| {
            let _ = tx.send(task);
        });
        let builder = match self.instructions {
            Some(s) => builder.instructions_append(s),
            None => builder,
        };
        let (bridge, app) = builder.build();

        // Serve on a dedicated background thread; stash the handle in a gpui
        // Global so it lives exactly as long as the `App` (drop = graceful stop).
        let running = spawn(bridge);
        cx.set_global(Installed {
            app: app.clone(),
            _running: running,
        });

        // Drain posted closures on the main thread for the App's lifetime.
        cx.spawn(async move |cx| {
            while let Some(task) = rx.recv().await {
                let _ = cx.update(|app| task(app));
            }
        })
        .detach();

        app
    }
}

/// gpui global holding the running server (keep-alive tied to the `App`) and
/// the [`AppHandle`] read back by [`PurviewAppExt`](crate::PurviewAppExt).
pub(crate) struct Installed {
    pub(crate) app: AppHandle<App>,
    _running: RunningBridge,
}

impl Global for Installed {}
