//! The [`GuiBridge`] facade: builder, and the `serve_stdio` / `serve_http`
//! entry points.

use std::{
    future::Future,
    sync::{Arc, Mutex},
    thread,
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
    net::{TcpListener, ToSocketAddrs},
    sync::{
        mpsc::{self, UnboundedReceiver},
        oneshot,
    },
};
use tokio_util::sync::CancellationToken;

use crate::{
    error::ServeError,
    handle::{AppHandle, Inner},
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
    inner: Arc<Inner<Cx>>,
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

    /// Serve over Streamable HTTP: multiple concurrent clients share one window
    /// state (§10.1). Each session gets its own handler over the same core, and
    /// notifications broadcast to all sessions. Runs until the process ends.
    ///
    /// The MCP endpoint is served at every path on `addr` (accepts anything
    /// [`ToSocketAddrs`](tokio::net::ToSocketAddrs) — a `"host:port"` string, a
    /// `SocketAddr`, …). By default only loopback `Host` headers are accepted
    /// (DNS-rebinding protection); expose it to a LAN via a reverse proxy.
    ///
    /// # Errors
    ///
    /// Returns an error if the address cannot be bound or the server exits
    /// abnormally.
    pub async fn serve_http<A>(mut self, addr: A) -> Result<(), ServeError>
    where
        A: ToSocketAddrs,
    {
        self.start_notifier();
        let router = Self::http_router(self.inner.clone());
        let listener = TcpListener::bind(addr).await?;
        axum::serve(listener, router).await?;
        Ok(())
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

    /// Like [`spawn_stdio`](Self::spawn_stdio), but over Streamable HTTP
    /// (multiple concurrent clients sharing one window state).
    pub fn spawn_http<A>(self, addr: A) -> RunningBridge
    where
        A: ToSocketAddrs + Send + 'static,
    {
        RunningBridge::spawn(move |shutdown| async move {
            self.serve_http_with_shutdown(addr, shutdown).await
        })
    }

    fn start_notifier(&mut self) {
        let rx = self.dirty_rx.take().expect("dirty receiver already taken");
        tokio::spawn(run_notifier(self.inner.clone(), rx));
    }

    fn http_router(inner: Arc<Inner<Cx>>) -> axum::Router {
        let service = StreamableHttpService::new(
            move || {
                Ok(GuiBridgeServer {
                    inner: inner.clone(),
                })
            },
            Arc::new(LocalSessionManager::default()),
            StreamableHttpServerConfig::default(),
        );
        axum::Router::new().fallback_service(service)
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

    async fn serve_http_with_shutdown<A>(
        mut self,
        addr: A,
        shutdown: oneshot::Receiver<()>,
    ) -> Result<(), ServeError>
    where
        A: ToSocketAddrs,
    {
        self.start_notifier();
        let router = Self::http_router(self.inner.clone());
        let listener = TcpListener::bind(addr).await?;
        axum::serve(listener, router)
            .with_graceful_shutdown(async move {
                let _ = shutdown.await;
            })
            .await?;
        Ok(())
    }
}

/// A handle to a bridge running on its own background thread (see
/// [`GuiBridge::spawn_stdio`] / [`GuiBridge::spawn_http`]). The server is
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
    pub fn instructions_append(mut self, extra: impl Into<String>) -> Self {
        self.instructions_extra = Some(extra.into());
        self
    }

    /// Build the bridge and its [`AppHandle`].
    pub fn build(self) -> (GuiBridge<Cx>, AppHandle<Cx>) {
        let instructions = match self.instructions_extra {
            Some(extra) => format!("{DEFAULT_INSTRUCTIONS}\n\n{extra}"),
            None => DEFAULT_INSTRUCTIONS.to_string(),
        };
        let (dirty_tx, dirty_rx) = mpsc::unbounded_channel();
        let inner = Arc::new(Inner {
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
