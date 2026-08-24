//! The [`GuiBridge`] facade: its builder, the stdio entry points, and the
//! [`http`](GuiBridge::http) door to the Streamable HTTP ones.

use std::{
    future::Future,
    io,
    net::{SocketAddr, ToSocketAddrs},
    sync::{Arc, Mutex},
    thread,
};

use axum::{
    extract::Request,
    http::{StatusCode, header},
    middleware::{self, Next},
    response::{IntoResponse, Response},
};
use rmcp::{
    ServiceExt,
    service::RoleServer,
    transport::{
        IntoTransport, StreamableHttpServerConfig, StreamableHttpService, stdio,
        streamable_http_server::session::local::LocalSessionManager,
    },
};
use tokio::{
    net::TcpListener,
    sync::{
        mpsc::{self, UnboundedReceiver},
        oneshot,
    },
};
use tokio_util::sync::CancellationToken;

use crate::{
    error::ServeError,
    handle::{AppHandle, Core},
    notify::{Broadcaster, run_notifier},
    server::GuiBridgeServer,
    ui::{Ui, UiPost},
};

/// The recommended `instructions` preamble (§8.1). Application-specific text is
/// appended via [`GuiBridgeBuilder::instructions_append`].
const DEFAULT_INSTRUCTIONS: &str = include_str!("instructions.txt");

/// The server facade. Hold it until you call one of the `serve_*` methods. `Cx`
/// is the host main-thread context (defaults to `()`); it is carried only
/// inside the posting closure's type, so `GuiBridge<Cx>` is `Send` even when
/// `Cx` is not (e.g. gpui's `App`), which is what lets [`spawn_stdio`] run the
/// server on a background thread while `Cx` stays on the main thread.
///
/// [`spawn_stdio`]: GuiBridge::spawn_stdio
pub struct GuiBridge<Cx = ()> {
    inner: Arc<Core<Cx>>,
    dirty_rx: Option<UnboundedReceiver<()>>,
}

impl GuiBridge<()> {
    /// Build a headless bridge: posted UI work runs inline on the caller's
    /// thread (there is no real main-thread context, so `Cx = ()`). This is the
    /// entry point for tests and non-GUI servers.
    ///
    /// # Examples
    ///
    /// ```
    /// use purview::GuiBridge;
    /// let (_bridge, _app) = GuiBridge::headless().build();
    /// ```
    pub fn headless() -> GuiBridgeBuilder<()> {
        GuiBridgeBuilder {
            instructions_extra: None,
            ui_post: Arc::new(|task| task(&mut ())),
        }
    }

    /// Start building a bridge bound to a host UI context `Cx`. You must supply
    /// how to post a closure onto the UI main thread: the closure enqueues
    /// `task`, which is later handed the host context `&mut Cx` when it runs on
    /// the main thread (e.g. gpui's `&mut App`); results flow back via
    /// [`Ui::run`](crate::Ui::run)'s oneshot.
    ///
    /// # Examples
    ///
    /// ```
    /// use purview::GuiBridge;
    /// // A host context that the poster hands to main-thread work.
    /// struct MyApp;
    /// let (_bridge, _app) = GuiBridge::builder(|task: Box<dyn FnOnce(&mut MyApp) + Send>| {
    ///     // Real integration: enqueue `task` onto the framework's main loop,
    ///     // which later calls `task(&mut app)`. Here we just run it inline.
    ///     task(&mut MyApp);
    /// })
    /// .build();
    /// ```
    pub fn builder<Cx, F>(ui_thread: F) -> GuiBridgeBuilder<Cx>
    where
        Cx: 'static,
        F: Fn(Box<dyn FnOnce(&mut Cx) + Send>) + Send + Sync + 'static,
    {
        GuiBridgeBuilder {
            instructions_extra: None,
            ui_post: Arc::new(ui_thread),
        }
    }
}

impl<Cx> GuiBridge<Cx>
where
    Cx: 'static,
{
    /// Serve over stdio (a single client). Runs until the connection closes.
    ///
    /// # Examples
    ///
    /// ```no_run
    /// # async fn run() -> Result<(), purview::ServeError> {
    /// use purview::GuiBridge;
    ///
    /// let (bridge, app) = GuiBridge::headless()
    ///     .instructions_append("This is an order management app.")
    ///     .build();
    /// let _main = app.open("Main"); // then declare its blocks/actions
    /// bridge.serve_stdio().await
    /// # }
    /// ```
    ///
    /// # Errors
    ///
    /// Returns an error if the transport fails to start or the connection ends
    /// abnormally.
    pub async fn serve_stdio(self) -> Result<(), ServeError> {
        self.serve(stdio()).await
    }

    /// Serve a single client over any rmcp transport (a bidirectional
    /// `(AsyncRead, AsyncWrite)` pair, a duplex stream, etc.). Runs until the
    /// connection closes. `serve_stdio` is a thin wrapper over this.
    ///
    /// # Errors
    ///
    /// Returns an error if the session fails to initialize or the connection
    /// ends abnormally.
    pub async fn serve<T, E, A>(mut self, transport: T) -> Result<(), ServeError>
    where
        T: IntoTransport<RoleServer, E, A>,
        E: std::error::Error + Send + Sync + 'static,
    {
        self.start_notifier();
        let server = GuiBridgeServer {
            inner: self.inner.clone(),
        };
        let running = server.serve(transport).await?;
        running.waiting().await?;
        Ok(())
    }

    /// Enter the Streamable HTTP world: multiple concurrent clients share one
    /// window state (§10.1), each session getting its own handler over the same
    /// core, with notifications broadcast to all sessions.
    ///
    /// This is the only door to HTTP, and the reason it exists is that HTTP has
    /// options stdio cannot use — a bearer token today, more later. Put them on
    /// [`HttpBuilder`] and they stay out of the types a stdio app touches.
    ///
    /// ```no_run
    /// # fn main() -> Result<(), purview::ServeError> {
    /// # let (bridge, _app) = purview::GuiBridge::headless().build();
    /// let bound = bridge.http().bind("127.0.0.1:8931")?;
    /// let _running = bound.spawn(); // or `bound.serve().await` on your runtime
    /// //
    /// # Ok(())
    /// # }
    /// ```
    pub fn http(self) -> HttpBuilder<Cx> {
        HttpBuilder {
            bridge: self,
            token: None,
        }
    }

    /// Run the server on a dedicated background thread with its own tokio
    /// runtime, serving over stdio; returns immediately with a handle. Stops
    /// when the handle is dropped or [`RunningBridge::stop`] is called. This is
    /// the entry point for embedding the bridge in a GUI app that has no tokio
    /// runtime of its own.
    ///
    /// ```no_run
    /// # use purview::GuiBridge;
    /// let (bridge, app) = GuiBridge::headless().build();
    /// // ... declare windows on `app` ...
    /// let running = bridge.spawn_stdio(); // background; GUI thread is free
    /// // keep `running` alive for as long as the server should run.
    /// # let _ = (app, running);
    /// ```
    pub fn spawn_stdio(self) -> RunningBridge {
        RunningBridge::spawn(move |shutdown| async move {
            self.serve_with_shutdown(stdio(), shutdown).await
        })
    }

    fn start_notifier(&mut self) {
        let rx = self.dirty_rx.take().expect("dirty receiver already taken");
        tokio::spawn(run_notifier(self.inner.clone(), rx));
    }

    fn http_router(inner: Arc<Core<Cx>>, token: Option<Arc<str>>) -> axum::Router {
        let service = StreamableHttpService::new(
            move || {
                Ok(GuiBridgeServer {
                    inner: inner.clone(),
                })
            },
            Arc::new(LocalSessionManager::default()),
            StreamableHttpServerConfig::default(),
        );
        let router = axum::Router::new().fallback_service(service);
        match token {
            None => router,
            Some(token) => router.layer(middleware::from_fn(move |req: Request, next: Next| {
                let token = token.clone();
                async move { require_bearer(&token, req, next).await }
            })),
        }
    }

    async fn serve_with_shutdown<T, E, A>(
        mut self,
        transport: T,
        shutdown: oneshot::Receiver<()>,
    ) -> Result<(), ServeError>
    where
        T: IntoTransport<RoleServer, E, A>,
        E: std::error::Error + Send + Sync + 'static,
    {
        self.start_notifier();
        let ct = CancellationToken::new();
        let watcher = ct.clone();
        tokio::spawn(async move {
            let _ = shutdown.await;
            watcher.cancel();
        });
        let server = GuiBridgeServer {
            inner: self.inner.clone(),
        };
        let running = server.serve_with_ct(transport, ct).await?;
        running.waiting().await?;
        Ok(())
    }
}

/// Configuration for the Streamable HTTP server, from [`GuiBridge::http`].
///
/// Everything here is HTTP-only, which is the point of the type: a stdio app
/// never sees a token it cannot present or a header it cannot set. Terminates
/// in [`bind`](Self::bind).
pub struct HttpBuilder<Cx = ()> {
    bridge: GuiBridge<Cx>,
    token: Option<Arc<str>>,
}

impl<Cx> HttpBuilder<Cx>
where
    Cx: 'static,
{
    /// Require every request to carry `Authorization: Bearer <token>`; anything
    /// else gets a `401`.
    ///
    /// Loopback is not a permission boundary: every process on the machine can
    /// reach the port, and so can any page in the user's browser (the `Host`
    /// check that ships by default stops DNS rebinding, not a direct `POST` to
    /// `127.0.0.1`). A token the caller must present is what turns "on this
    /// machine" into "authorized".
    ///
    /// Generate a fresh one per run and hand it to the client alongside the
    /// address.
    pub fn token(mut self, token: impl Into<String>) -> Self {
        self.token = Some(Arc::from(token.into()));
        self
    }

    /// Bind the listener *without* serving yet, so the caller can read
    /// [`BoundHttp::local_addr`] first.
    ///
    /// This is what makes port `0` usable: the OS picks a free port, and you
    /// can show it in the UI or write it somewhere a client will find
    /// before the first request arrives.
    ///
    /// The MCP endpoint is served at every path on `addr` (which accepts
    /// anything [`ToSocketAddrs`](std::net::ToSocketAddrs) — a
    /// `"host:port"` string, a `SocketAddr`, …). By default only loopback
    /// `Host` headers are accepted (DNS-rebinding protection); expose it to
    /// a LAN via a reverse proxy.
    ///
    /// Binding is synchronous and needs no runtime, so a GUI thread can call
    /// this as readily as a tokio task can. An address that is already a
    /// literal (`"127.0.0.1:8931"`, a `SocketAddr`) never touches a
    /// resolver; only a real hostname does, and then on the calling thread.
    ///
    /// # Errors
    ///
    /// [`io::Error`](std::io::Error), and only that: binding a socket is all
    /// this does, so a [`ServeError`]'s other failures cannot arise here.
    /// Usually the port is already in use. `?` still lifts it into a
    /// `ServeError` where the caller returns one.
    pub fn bind<A>(self, addr: A) -> io::Result<BoundHttp<Cx>>
    where
        A: ToSocketAddrs,
    {
        let listener = std::net::TcpListener::bind(addr)?;
        let local_addr = listener.local_addr()?;
        // tokio requires a non-blocking listener; doing it here keeps the only
        // fallible steps on the caller's side of the handoff.
        listener.set_nonblocking(true)?;
        Ok(BoundHttp {
            bridge: self.bridge,
            token: self.token,
            listener,
            local_addr,
        })
    }
}

/// A Streamable HTTP listener that is bound but not yet serving, returned by
/// [`HttpBuilder::bind`].
///
/// This is the one place the served address is real, so it is the one type with
/// a [`local_addr`](Self::local_addr): readable before the first request, which
/// is what makes binding port `0` and *then* telling somebody where to connect
/// possible. From here, [`serve`](Self::serve) if you own a runtime and
/// [`spawn`](Self::spawn) if a GUI owns your main thread.
pub struct BoundHttp<Cx = ()> {
    bridge: GuiBridge<Cx>,
    token: Option<Arc<str>>,
    /// Kept as a `std` listener: converting it needs the runtime that will
    /// serve it, which does not exist yet (and for `spawn` lives on another
    /// thread).
    listener: std::net::TcpListener,
    local_addr: SocketAddr,
}

impl<Cx> BoundHttp<Cx>
where
    Cx: 'static,
{
    /// The address actually bound — the port the OS chose, when `0` was asked
    /// for.
    ///
    /// This is what to render in the UI, put behind a "copy the connect
    /// command" button, or write wherever a client will look for it.
    pub fn local_addr(&self) -> SocketAddr {
        self.local_addr
    }

    /// Serve on the already-bound listener until the process ends. For a caller
    /// that owns a tokio runtime.
    ///
    /// # Errors
    ///
    /// Returns an error if the server exits abnormally.
    pub async fn serve(self) -> Result<(), ServeError> {
        let (listener, router) = self.into_parts()?;
        axum::serve(listener, router).await?;
        Ok(())
    }

    /// Serve on a dedicated background thread with its own runtime, returning
    /// immediately. For a caller whose main thread belongs to a GUI.
    ///
    /// Infallible: the bind — the part that realistically fails — already
    /// happened. Stops when the returned handle is dropped or
    /// [`RunningBridge::stop`] is called.
    pub fn spawn(self) -> RunningBridge {
        RunningBridge::spawn(move |shutdown| async move {
            let (listener, router) = self.into_parts()?;
            axum::serve(listener, router)
                .with_graceful_shutdown(async move {
                    let _ = shutdown.await;
                })
                .await?;
            Ok(())
        })
    }

    /// Adopt the listener onto the current runtime, start the notifier, build
    /// the router. All deferred to here rather than to
    /// [`HttpBuilder::bind`]: the runtime that serves is the one that must
    /// register the listener, and binding then dropping without serving
    /// should leak no tokio task.
    fn into_parts(self) -> Result<(TcpListener, axum::Router), ServeError> {
        let BoundHttp {
            mut bridge,
            token,
            listener,
            ..
        } = self;
        let listener = TcpListener::from_std(listener)?;
        bridge.start_notifier();
        let router = GuiBridge::http_router(bridge.inner.clone(), token);
        Ok((listener, router))
    }
}

/// Gate one request on `Authorization: Bearer <token>`.
///
/// A static token is not MCP's OAuth flow; it is a local-transport measure, and
/// the reason it matters is that a loopback port is reachable from any process
/// on the machine *and* from any page in the user's browser. A header the
/// attacker cannot guess is what closes both.
async fn require_bearer(token: &str, req: Request, next: Next) -> Response {
    let presented = req
        .headers()
        .get(header::AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.split_once(' '))
        // RFC 7235: the scheme is case-insensitive.
        .filter(|(scheme, _)| scheme.eq_ignore_ascii_case("bearer"))
        .map(|(_, value)| value.trim());

    match presented {
        Some(p) if constant_time_eq(p.as_bytes(), token.as_bytes()) => next.run(req).await,
        _ => (
            StatusCode::UNAUTHORIZED,
            [(header::WWW_AUTHENTICATE, "Bearer")],
            "unauthorized
",
        )
            .into_response(),
    }
}

/// Compare two byte strings without leaking *where* they differ through timing.
/// The length is not hidden, which is fine: it is not the secret.
fn constant_time_eq(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    a.iter().zip(b).fold(0u8, |acc, (x, y)| acc | (x ^ y)) == 0
}

/// A handle to a bridge running on its own background thread (see
/// [`GuiBridge::spawn_stdio`] / [`BoundHttp::spawn`]). The server is
/// stopped gracefully when this handle is dropped or [`RunningBridge::stop`] is
/// called.
pub struct RunningBridge {
    shutdown: Option<oneshot::Sender<()>>,
    thread: Option<thread::JoinHandle<()>>,
}

impl RunningBridge {
    fn spawn<F, Fut>(body: F) -> RunningBridge
    where
        F: FnOnce(oneshot::Receiver<()>) -> Fut + Send + 'static,
        Fut: Future<Output = Result<(), ServeError>>,
    {
        let (tx, rx) = oneshot::channel();
        let thread = thread::Builder::new()
            .name("purview".into())
            .spawn(move || {
                let rt = tokio::runtime::Builder::new_multi_thread()
                    .enable_all()
                    .build()
                    .expect("build tokio runtime for purview");
                if let Err(e) = rt.block_on(body(rx)) {
                    eprintln!("purview: server stopped with error: {e}");
                }
            })
            .expect("spawn purview thread");
        RunningBridge {
            shutdown: Some(tx),
            thread: Some(thread),
        }
    }

    /// Stop the server and wait for the background thread to finish.
    pub fn stop(mut self) {
        self.shutdown();
    }

    fn shutdown(&mut self) {
        if let Some(tx) = self.shutdown.take() {
            let _ = tx.send(());
        }
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

impl Drop for RunningBridge {
    fn drop(&mut self) {
        self.shutdown();
    }
}

/// Builder for [`GuiBridge`]. `Cx` is the host main-thread context (defaults to
/// `()`), fixed by [`GuiBridge::builder`] / [`GuiBridge::headless`].
pub struct GuiBridgeBuilder<Cx = ()> {
    instructions_extra: Option<String>,
    ui_post: UiPost<Cx>,
}

impl<Cx> GuiBridgeBuilder<Cx> {
    /// Append application-specific text after the recommended instructions.
    ///
    /// Calling it more than once appends each time, blank-line separated — the
    /// name is meant literally, so a second call cannot silently discard the
    /// first.
    pub fn instructions_append(mut self, extra: impl Into<String>) -> Self {
        let extra = extra.into();
        self.instructions_extra = Some(match self.instructions_extra.take() {
            Some(existing) => format!("{existing}\n\n{extra}"),
            None => extra,
        });
        self
    }

    /// Build the bridge and its [`AppHandle`].
    pub fn build(self) -> (GuiBridge<Cx>, AppHandle<Cx>) {
        let instructions = match self.instructions_extra {
            Some(extra) => format!("{DEFAULT_INSTRUCTIONS}\n\n{extra}"),
            None => DEFAULT_INSTRUCTIONS.to_string(),
        };
        let (dirty_tx, dirty_rx) = mpsc::unbounded_channel();
        let inner = Arc::new(Core {
            state: Mutex::new(crate::state::AppState::new()),
            op_lock: tokio::sync::Mutex::new(()),
            dirty_tx,
            ui: Ui::new(self.ui_post),
            broadcaster: Broadcaster::new(),
            instructions,
        });
        let app = AppHandle::new(&inner);
        (
            GuiBridge {
                inner,
                dirty_rx: Some(dirty_rx),
            },
            app,
        )
    }
}
