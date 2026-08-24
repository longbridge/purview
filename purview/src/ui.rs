//! Main-thread dispatch proxy (framework-agnostic).
//!
//! The only way onto the main thread is [`Ui::run`] (or its declarative sugar
//! [`on_ui`]). The developer registers once, at build time, how to post a
//! closure onto the main-thread queue via [`GuiBridge::builder`]; the library
//! uses that to run closures that touch real widgets and `await` their result.
//!
//! Each posted closure receives `&mut Cx`, the host framework's main-thread
//! context (e.g. gpui's `&mut App`), so main-thread work can reach real
//! widgets. For a headless build there is no context, so `Cx = ()` and
//! [`GuiBridge::headless`](crate::GuiBridge::headless) runs posted work inline.

use std::sync::Arc;

use tokio::sync::oneshot;

use crate::{
    error::{ActionError, ErrorCode},
    macros::clone_by_field,
};

/// The host main loop is gone: it dropped the posted closure without running
/// it, so the work never landed anywhere.
///
/// Every [`Ui::run`] fails this way once the host has torn down, and a tool
/// call still in flight during shutdown is the ordinary way to meet it. It
/// converts into an [`ActionError`] carrying `action_timeout` — the protocol's
/// code for an operation that did not take effect (§7.4) — so a handler can
/// propagate it with `?` and the agent is told the truth instead of the call
/// dying on the server.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[error("the host main loop has exited; the closure never ran")]
pub struct UiGone;

impl From<UiGone> for ActionError {
    fn from(_: UiGone) -> Self {
        ActionError::custom(ErrorCode::ActionTimeout, "the host UI is no longer running")
    }
}

/// Type of the registered main-thread post closure: it enqueues `task` onto the
/// main-thread queue (returning `()`). `task` is handed the host context
/// `&mut Cx` when it runs on the main thread.
pub(crate) type UiPost<Cx> = Arc<dyn Fn(Box<dyn FnOnce(&mut Cx) + Send>) + Send + Sync>;

/// Main-thread proxy handle (`Clone + Send + Sync`, regardless of whether `Cx`
/// is `Send`). Obtained via `AppHandle::ui()`; how it posts is fixed by
/// [`GuiBridge::builder`](crate::GuiBridge::builder). `Cx` is carried solely by
/// the `post` closure's type (a `dyn … + Send + Sync`), so this handle imposes
/// no `Send`/`Sync` requirement on `Cx` itself.
pub struct Ui<Cx = ()> {
    post: UiPost<Cx>,
}

clone_by_field!(Ui { post });

impl<Cx> Ui<Cx> {
    pub(crate) fn new(post: UiPost<Cx>) -> Self {
        Ui { post }
    }

    /// A dangling runner used once the bridge core has been dropped: posted
    /// work is discarded (the main loop it targeted is gone), so
    /// [`run`](Self::run) resolves to [`UiGone`].
    pub(crate) fn dangling() -> Self {
        Ui {
            post: Arc::new(|_task| { /* core gone: drop the task */ }),
        }
    }

    /// Run `f` on the main thread (handing it the host context `&mut Cx`) and
    /// return its value.
    ///
    /// # Errors
    ///
    /// [`UiGone`] if the registered main-thread queue drops the task without
    /// running it — which is what a host tearing down looks like from here.
    /// Inside a handler, `?` turns that into an `action_timeout` for the agent.
    pub async fn run<R, F>(&self, f: F) -> Result<R, UiGone>
    where
        F: FnOnce(&mut Cx) -> R + Send + 'static,
        R: Send + 'static,
    {
        let (tx, rx) = oneshot::channel();
        (self.post)(Box::new(move |cx: &mut Cx| {
            let _ = tx.send(f(cx));
        }));
        rx.await.map_err(|_| UiGone)
    }
}

/// Declarative sugar marking a synchronous closure to run entirely on the main
/// thread.
///
/// Used in one of four shapes — `.on(on_ui(|p| …))` (pure logic),
/// `.on(on_ui(|p, cx| …))` (touching the host context `&mut Cx`),
/// `.on(on_ui(|cx| …))` (cx only), or `.on(on_ui(|| …))` (neither) — the last
/// two for parameterless actions. The library treats it as `ui.run(f).await`,
/// removing the `async |ui| ui.run(..).await` triple wrapping.
pub struct OnUi<G>(pub(crate) G);

/// Wrap a synchronous closure to run on the UI main thread. Use it for pure-UI
/// actions. The closure may take the params (`|p|`), the host context `&mut Cx`
/// to reach real widgets (e.g. gpui's `&mut App`), both (`|p, cx|`), or neither
/// (`||`); the `|cx|` and `||` forms are for parameterless actions.
///
/// # Examples
///
/// ```
/// use purview::{ActionError, GuiBridge, on_ui};
///
/// let (_bridge, app) = GuiBridge::headless().build();
/// let win = app.open("Panel");
/// // A pure-UI action, run entirely on the main thread.
/// win.actions()
///     .add("refresh", "Refresh")
///     .on(on_ui(|_p| Ok::<_, ActionError>("refreshed")));
/// // `close` is an ordinary action you define yourself:
/// let closer = win.clone();
/// win.actions().add("close", "Close").on(on_ui(move |_p| {
///     closer.close(); // projection bookkeeping
///     Ok::<_, ActionError>("closed")
/// }));
/// ```
pub fn on_ui<G>(g: G) -> OnUi<G> {
    OnUi(g)
}
