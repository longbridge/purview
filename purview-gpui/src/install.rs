//! One-call bridge setup: [`Bridge`] wires the `Send` channel, poster, build,
//! background server, main-thread drain loop, and keep-alive, returning a
//! ready [`AppHandle`].

use std::net::{SocketAddr, ToSocketAddrs};

use gpui::{App, Global};
use purview::{AppHandle, GuiBridge, RunningBridge, ServeError};

/// Builder that installs a purview bridge onto a live gpui [`App`].
///
/// Call it inside `Application::run`'s `|cx: &mut App|` closure; installing
/// returns a [`purview::AppHandle`] on which you declare windows and actions
/// exactly as with the core crate. The channel, drain loop, and server-handle
/// lifetime are all handled internally (the server stops when the `App` tears
/// down).
///
/// Pick a transport by calling [`http`](Self::http) or
/// [`install_stdio`](Self::install_stdio); anything HTTP-specific lives on
/// [`HttpBridge`], so a stdio app never sees it.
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

    /// Switch to the Streamable HTTP builder — the door to a token, the served
    /// address, and whatever else only HTTP has.
    ///
    /// ```ignore
    /// let papp = Bridge::new()
    ///     .instructions_append("A single-window counter.")
    ///     .http()
    ///     .install(cx, "127.0.0.1:8931");
    /// ```
    pub fn http(self) -> HttpBridge {
        HttpBridge {
            instructions: self.instructions,
            token: None,
        }
    }

    /// Serve MCP over stdio on a background thread and return the
    /// [`AppHandle`].
    pub fn install_stdio(self, cx: &mut App) -> AppHandle<App> {
        install(cx, self.instructions, |bridge| {
            Ok((bridge.spawn_stdio(), None))
        })
        .expect("spawn_stdio cannot fail")
    }
}

/// The Streamable HTTP half of [`Bridge`], from [`Bridge::http`].
///
/// It exists so that HTTP-only settings do not sit on a builder a stdio app
/// also uses: a token is meaningless without a header to carry it, and an
/// address is meaningless without a port.
pub struct HttpBridge {
    instructions: Option<String>,
    token: Option<String>,
}

impl HttpBridge {
    /// Require every request to carry `Authorization: Bearer <token>` (mirrors
    /// [`HttpBuilder::token`](purview::HttpBuilder::token)).
    ///
    /// Every process on the machine can reach a loopback port, browser pages
    /// included; a token is what makes "on this machine" mean "authorized".
    pub fn token(mut self, token: impl Into<String>) -> Self {
        self.token = Some(token.into());
        self
    }

    /// Bind, serve on a background thread, and return the [`AppHandle`]. Wires
    /// channel + poster + build + spawn + drain + keep-alive.
    ///
    /// Pass port `0` to let the OS pick a free one, then read it back with
    /// [`PurviewAppExt::purview_addr`](crate::PurviewAppExt::purview_addr) —
    /// that is what to show the user or write out for the client.
    ///
    /// # Panics
    ///
    /// Panics if the address cannot be bound (typically: the port is already in
    /// use). Use [`try_install`](Self::try_install) to handle that yourself —
    /// an app on a fixed port usually wants to, since the alternative is
    /// starting up with no bridge at all.
    pub fn install(self, cx: &mut App, addr: impl ToSocketAddrs) -> AppHandle<App> {
        self.try_install(cx, addr)
            .unwrap_or_else(|e| panic!("purview-gpui: could not serve MCP over HTTP: {e}"))
    }

    /// [`install`](Self::install), reporting a bind failure instead of
    /// panicking.
    ///
    /// # Errors
    ///
    /// Returns an error if the address cannot be bound.
    pub fn try_install(
        self,
        cx: &mut App,
        addr: impl ToSocketAddrs,
    ) -> Result<AppHandle<App>, ServeError> {
        let token = self.token;
        install(cx, self.instructions, move |bridge| {
            let mut http = bridge.http();
            if let Some(token) = token {
                http = http.token(token);
            }
            // Two steps rather than one: the address exists on `BoundHttp` and
            // nowhere else, and keeping it is the whole point.
            let bound = http.bind(addr)?;
            let addr = bound.local_addr();
            Ok((bound.spawn(), Some(addr)))
        })
    }
}

/// The shared plumbing behind every `install*`: build the bridge, hand it to
/// `spawn`, and stash what comes back on the `App`.
///
/// `spawn` picks the transport and returns the running server plus its address,
/// which only an HTTP bridge has.
fn install(
    cx: &mut App,
    instructions: Option<String>,
    spawn: impl FnOnce(GuiBridge<App>) -> Result<(RunningBridge, Option<SocketAddr>), ServeError>,
) -> Result<AppHandle<App>, ServeError> {
    debug_assert!(
        cx.try_global::<Installed>().is_none(),
        "purview-gpui: install a bridge only once per App"
    );

    // The poster (running on the background MCP thread) sends each
    // `FnOnce(&mut App)` over this `Send` channel; the drain loop below
    // applies them on the main thread. `AsyncApp` is `!Send`, so a `Send`
    // channel is the necessary bridge.
    let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel::<Box<dyn FnOnce(&mut App) + Send>>();

    let builder = GuiBridge::builder(move |task: Box<dyn FnOnce(&mut App) + Send>| {
        let _ = tx.send(task);
    });
    let builder = match instructions {
        Some(s) => builder.instructions_append(s),
        None => builder,
    };
    let (bridge, app) = builder.build();

    // Serve on a dedicated background thread; stash the handle in a gpui
    // Global so it lives exactly as long as the `App` (drop = graceful stop).
    let (running, addr) = spawn(bridge)?;
    cx.set_global(Installed {
        app: app.clone(),
        addr,
        _running: running,
    });

    // Drain posted closures on the main thread for the App's lifetime.
    cx.spawn(async move |cx| {
        while let Some(task) = rx.recv().await {
            let _ = cx.update(|app| task(app));
        }
    })
    .detach();

    Ok(app)
}

/// gpui global holding the running server (keep-alive tied to the `App`) and
/// the [`AppHandle`] read back by [`PurviewAppExt`](crate::PurviewAppExt).
pub(crate) struct Installed {
    pub(crate) app: AppHandle<App>,
    /// The served address, for an HTTP bridge; `None` for stdio.
    pub(crate) addr: Option<SocketAddr>,
    _running: RunningBridge,
}

impl Global for Installed {}
