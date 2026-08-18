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

// Manual `Clone`: deriving would spuriously require `Cx: Clone`, but `post` is
// an `Arc` and cloning is always a refcount bump.
impl<Cx> Clone for Ui<Cx> {
    fn clone(&self) -> Self {
        Ui {
            post: self.post.clone(),
        }
    }
}

impl<Cx> Ui<Cx> {
    pub(crate) fn new(post: UiPost<Cx>) -> Self {
        Ui { post }
    }

    /// A dangling runner used once the bridge core has been dropped: posted
    /// work is discarded (the main loop it targeted is gone).
    /// [`run`](Self::run) then resolves by panicking, matching the "main
    /// loop gone" contract.
    pub(crate) fn dangling() -> Self {
        Ui {
            post: Arc::new(|_task| { /* core gone: drop the task */ }),
        }
    }

    /// Run `f` on the main thread (handing it the host context `&mut Cx`) and
    /// return its value.
    ///
    /// # Panics
    ///
    /// Panics if the registered main-thread queue drops the task without
    /// running it (e.g. the main loop has already exited).
    pub async fn run<R, F>(&self, f: F) -> R
    where
        F: FnOnce(&mut Cx) -> R + Send + 'static,
        R: Send + 'static,
    {
        let (tx, rx) = oneshot::channel();
        (self.post)(Box::new(move |cx: &mut Cx| {
            let _ = tx.send(f(cx));
        }));
        rx.await
            .expect("ui_thread task was dropped (main loop gone?)")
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
