//! The [`GuiBridge`] facade: builder, and the `serve_stdio` / `serve_http`
//! entry points.

use std::{
    net::SocketAddr,
    sync::{Arc, Mutex},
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
    sync::mpsc::{self, UnboundedReceiver},
};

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

/// The server facade. Hold it until you call one of the `serve_*` methods.
pub struct GuiBridge {
    inner: Arc<Inner>,
    dirty_rx: Option<UnboundedReceiver<()>>,
}

impl GuiBridge {
    /// Start building a bridge. You must supply how to post a closure onto the
    /// UI main thread: the closure only enqueues `task` (returns `()`); results
    /// flow back via [`Ui::run`]'s oneshot. For a headless build (no real UI),
    /// pass `|task| task()` to run posted work inline on the caller's thread.
    ///
    /// # Examples
    ///
    /// ```
    /// use mcp_gui_bridge::GuiBridge;
    /// // Headless / tests: run posted UI work inline.
    /// let (_bridge, _app) = GuiBridge::builder(|task| task()).build();
    /// ```
    pub fn builder<F>(ui_thread: F) -> GuiBridgeBuilder
    where
        F: Fn(Box<dyn FnOnce() + Send>) + Send + Sync + 'static,
    {
        GuiBridgeBuilder {
            instructions_extra: None,
            ui_post: Arc::new(ui_thread),
        }
    }

    /// Serve over stdio (a single client). Runs until the connection closes.
    ///
    /// # Examples
    ///
    /// ```no_run
    /// # async fn run() -> Result<(), mcp_gui_bridge::ServeError> {
    /// use mcp_gui_bridge::GuiBridge;
    ///
    /// let (bridge, app) = GuiBridge::builder(|task| task())
    ///     .instructions_append("This is an order management app.")
    ///     .build();
    /// app.open("Main", |_w| { /* declare windows/actions */ });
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
        let rx = self.dirty_rx.take().expect("dirty receiver already taken");
        tokio::spawn(run_notifier(self.inner.clone(), rx));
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
    /// The MCP endpoint is served at every path on `addr`. By default only
    /// loopback `Host` headers are accepted (DNS-rebinding protection); expose
    /// it to a LAN by fronting it with a reverse proxy or extending the config.
    ///
    /// # Errors
    ///
    /// Returns an error if the address cannot be bound or the server exits
    /// abnormally.
    pub async fn serve_http(mut self, addr: SocketAddr) -> Result<(), ServeError> {
        let rx = self.dirty_rx.take().expect("dirty receiver already taken");
        tokio::spawn(run_notifier(self.inner.clone(), rx));

        let inner = self.inner.clone();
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
        let listener = TcpListener::bind(addr).await?;
        axum::serve(listener, router).await?;
        Ok(())
    }
}

/// Builder for [`GuiBridge`].
pub struct GuiBridgeBuilder {
    instructions_extra: Option<String>,
    ui_post: UiPost,
}

impl GuiBridgeBuilder {
    /// Append application-specific text after the recommended instructions.
    pub fn instructions_append(mut self, extra: impl Into<String>) -> Self {
        self.instructions_extra = Some(extra.into());
        self
    }

    /// Build the bridge and its [`AppHandle`].
    pub fn build(self) -> (GuiBridge, AppHandle) {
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
