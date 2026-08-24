//! Bridge setup: [`Bridge`] wires the `Send` channel, poster, build, background
//! server, main-thread drain loop, and keep-alive, returning a ready
//! [`AppHandle`].

use std::{
    collections::HashMap,
    io,
    net::{SocketAddr, ToSocketAddrs},
};

use gpui::{AnyWindowHandle, App, EntityId, Global, Subscription};
use purview::{AppHandle, BoundHttp, GuiBridge, RunningBridge};
use tokio::sync::mpsc::{UnboundedReceiver, unbounded_channel};

use crate::PvApp;

/// A closure posted from the MCP thread, to run on gpui's main thread.
type Posted = Box<dyn FnOnce(&mut App) + Send>;

/// Builder that installs a purview bridge onto a live gpui [`App`].
///
/// Call it inside `Application::run`'s `|cx: &mut App|` closure; installing
/// returns a [`purview::AppHandle`] on which you declare windows and actions
/// exactly as with the core crate. The channel, drain loop, and server-handle
/// lifetime are all handled internally (the server stops when the `App` tears
/// down).
///
/// Pick a transport with [`http`](Self::http) or
/// [`install_stdio`](Self::install_stdio). The two shapes differ because HTTP
/// has an address to report and a bind that can fail, and stdio has neither —
/// the same split the core crate makes.
#[derive(Default)]
pub struct Bridge {
    instructions: Vec<String>,
}

impl Bridge {
    /// Start a new bridge builder.
    pub fn new() -> Self {
        Bridge::default()
    }

    /// Append to the MCP `instructions` (mirrors
    /// [`GuiBridgeBuilder::instructions_append`](purview::GuiBridgeBuilder::instructions_append)).
    pub fn instructions_append(mut self, extra: impl Into<String>) -> Self {
        self.instructions.push(extra.into());
        self
    }

    /// Switch to the Streamable HTTP builder — the door to a token and to the
    /// served address.
    ///
    /// ```ignore
    /// let papp = Bridge::new()
    ///     .instructions_append("A single-window counter.")
    ///     .http()
    ///     .bind("127.0.0.1:8931")
    ///     .expect("bind the MCP port")
    ///     .install(cx);
    /// ```
    pub fn http(self) -> HttpBridge {
        HttpBridge {
            instructions: self.instructions,
            token: None,
        }
    }

    /// Serve MCP over stdio on a background thread and return the [`PvApp`].
    ///
    /// One call, unlike the HTTP path: there is no address to hand back, and
    /// nothing here that can fail.
    pub fn install_stdio(self, cx: &mut App) -> PvApp {
        let (bridge, app, rx) = build(self.instructions);
        install(cx, app, bridge.spawn_stdio(), None, rx)
    }
}

/// The Streamable HTTP half of [`Bridge`], from [`Bridge::http`].
///
/// It exists so that HTTP-only settings do not sit on a builder a stdio app
/// also uses: a token is meaningless without a header to carry it.
pub struct HttpBridge {
    instructions: Vec<String>,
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

    /// Build the bridge and bind the listener, without installing anything on
    /// the `App` yet.
    ///
    /// Binding is its own step so that [`BoundBridge::local_addr`] is readable
    /// before the server runs — pass port `0`, let the OS choose, and you still
    /// know what to tell a client. It also puts the one fallible part of setup
    /// here, which leaves [`BoundBridge::install`] unable to fail.
    ///
    /// # Errors
    ///
    /// [`io::Error`](std::io::Error): binding a socket is the only thing here
    /// that touches the outside world. Usually the port is already in use.
    pub fn bind(self, addr: impl ToSocketAddrs) -> io::Result<BoundBridge> {
        let (bridge, app, rx) = build(self.instructions);
        let mut http = bridge.http();
        if let Some(token) = self.token {
            http = http.token(token);
        }
        Ok(BoundBridge {
            app,
            bound: http.bind(addr)?,
            rx,
        })
    }
}

/// A bridge that is built and bound but not yet installed on an `App`, from
/// [`HttpBridge::bind`].
///
/// Holding this is what lets you learn the address, and declare your windows,
/// before a single client can read anything.
pub struct BoundBridge {
    app: AppHandle<App>,
    bound: BoundHttp<App>,
    rx: UnboundedReceiver<Posted>,
}

impl BoundBridge {
    /// The address the server will listen on — the port the OS chose, when `0`
    /// was asked for.
    ///
    /// This is what to render in the UI, put behind a "copy the connect
    /// command" button, or write wherever a client will look for it. Unlike
    /// [`PurviewAppExt::purview_addr`](crate::PurviewAppExt::purview_addr) it
    /// is no `Option`: here the transport is known.
    pub fn local_addr(&self) -> SocketAddr {
        self.bound.local_addr()
    }

    /// The [`PvApp`] handle, before the server starts.
    ///
    /// Declaring windows through this and *then* calling [`install`] means the
    /// projection is complete before the first client can read it — the same
    /// order the core crate's `build()` / `serve()` pair gives you. `install`
    /// returns the same handle, so ignore this unless you want that ordering.
    ///
    /// [`install`]: Self::install
    pub fn app(&self) -> PvApp {
        PvApp::new(self.app.clone())
    }

    /// Serve on a background thread, tie its lifetime to the `App`, and return
    /// the [`PvApp`].
    ///
    /// Infallible: the bind already happened.
    pub fn install(self, cx: &mut App) -> PvApp {
        let addr = self.local_addr();
        let BoundBridge { app, bound, rx } = self;
        install(cx, app, bound.spawn(), Some(addr), rx)
    }
}

/// Build the bridge, its [`AppHandle`], and the channel the poster writes to.
///
/// The poster (running on the background MCP thread) sends each
/// `FnOnce(&mut App)` over that `Send` channel; [`install`] drains it on the
/// main thread. `AsyncApp` is `!Send`, so a `Send` channel is the necessary
/// bridge.
fn build(instructions: Vec<String>) -> (GuiBridge<App>, AppHandle<App>, UnboundedReceiver<Posted>) {
    let (tx, rx) = unbounded_channel::<Posted>();
    let mut builder = GuiBridge::builder(move |task: Posted| {
        let _ = tx.send(task);
    });
    for extra in instructions {
        builder = builder.instructions_append(extra);
    }
    let (bridge, app) = builder.build();
    (bridge, app, rx)
}

/// Stash the running server on the `App` and start draining posted closures.
fn install(
    cx: &mut App,
    app: AppHandle<App>,
    running: RunningBridge,
    addr: Option<SocketAddr>,
    mut rx: UnboundedReceiver<Posted>,
) -> PvApp {
    // Not a debug assertion: in release a second install would quietly replace
    // the global, stopping the first bridge and leaving its windows projected
    // by nothing while their handles still look alive.
    assert!(
        cx.try_global::<Installed>().is_none(),
        "purview-gpui: a bridge is already installed on this App — install one per App"
    );

    // The handle lives in a gpui Global, so its lifetime is exactly the `App`'s
    // (drop = graceful stop).
    let app = PvApp::new(app);
    cx.set_global(Installed {
        app: app.clone(),
        addr,
        attached: HashMap::new(),
        _running: running,
    });

    // Drain posted closures on the main thread for the App's lifetime. Once the
    // `App` is gone `cx.update` fails and the closure is dropped — which drops
    // the channel the caller is awaiting, so `Ui::run` resolves to `UiGone` and
    // the in-flight tool call is answered instead of dying here.
    cx.spawn(async move |cx| {
        while let Some(task) = rx.recv().await {
            let _ = cx.update(|app| task(app));
        }
    })
    .detach();

    app
}

/// gpui global holding the running server (keep-alive tied to the `App`) and
/// the [`PvApp`] read back by [`PurviewAppExt`](crate::PurviewAppExt).
pub(crate) struct Installed {
    pub(crate) app: PvApp,
    /// The served address, for an HTTP bridge; `None` for stdio.
    pub(crate) addr: Option<SocketAddr>,
    /// One record per attached window, keyed by `winId`.
    pub(crate) attached: HashMap<String, Attached>,
    _running: RunningBridge,
}

/// What ties one projected window to the real gpui window showing it, from
/// [`PvWindow::attach`](crate::PvWindow::attach).
///
/// Dropping a record unsubscribes both halves, so replacing it re-attaches
/// cleanly and removing it on close leaves nothing behind.
pub(crate) struct Attached {
    /// The view whose projection this is — what
    /// [`in_window`](crate::in_window) looks up.
    pub(crate) entity: EntityId,
    /// The real window showing it.
    pub(crate) window: AnyWindowHandle,
    /// Re-describes the projection after every `cx.notify()`.
    pub(crate) _projection: Subscription,
    /// Retires the projection when the real window goes away.
    pub(crate) _closed: Subscription,
}

impl Global for Installed {}
