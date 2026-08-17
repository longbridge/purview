//! Main-thread dispatch proxy (framework-agnostic).
//!
//! The only way onto the main thread is [`Ui::run`] (or its declarative sugar
//! [`on_ui`]). The developer registers once, at build time, how to post a
//! closure onto the main-thread queue via `.ui_thread(|task| ...)`; the library
//! uses that to run closures that touch real widgets and `await` their result.

use std::sync::Arc;

use tokio::sync::oneshot;

/// Type of the registered main-thread post closure: it only enqueues `task`
/// onto the main-thread queue and returns `()`.
pub(crate) type UiPost = Arc<dyn Fn(Box<dyn FnOnce() + Send>) + Send + Sync>;

/// Main-thread proxy handle (`Clone + Send + Sync`). Obtained via
/// `AppHandle::ui()`; how it posts is fixed by
/// [`GuiBridge::builder`](crate::GuiBridge::builder).
#[derive(Clone)]
pub struct Ui {
    post: UiPost,
}

impl Ui {
    pub(crate) fn new(post: UiPost) -> Self {
        Ui { post }
    }

    /// An inline runner: posted work runs on the current thread. Used as a
    /// fallback once the bridge has been dropped; for a headless build, pass
    /// `|task| task()` to the builder to get the same behaviour.
    pub(crate) fn inline() -> Self {
        Ui {
            post: Arc::new(|task| task()),
        }
    }

    /// Run `f` on the main thread and return its value.
    ///
    /// # Panics
    ///
    /// Panics if the registered main-thread queue drops the task without
    /// running it (e.g. the main loop has already exited).
    pub async fn run<R, F>(&self, f: F) -> R
    where
        F: FnOnce() -> R + Send + 'static,
        R: Send + 'static,
    {
        let (tx, rx) = oneshot::channel();
        (self.post)(Box::new(move || {
            let _ = tx.send(f());
        }));
        rx.await
            .expect("ui_thread task was dropped (main loop gone?)")
    }
}

/// Declarative sugar marking a synchronous closure to run entirely on the main
/// thread.
///
/// Used as `w.on_close(on_ui(|| real.destroy()))` or `.on(on_ui(|p| { ... }))`.
/// The library treats it as `ui.run(f).await`, removing the
/// `async |ui| ui.run(..).await` triple wrapping.
pub struct OnUi<G>(pub(crate) G);

/// Wrap a synchronous closure to run on the UI main thread. Use it for pure-UI
/// actions.
///
/// # Examples
///
/// ```
/// use mcp_gui_bridge::{ActionError, GuiBridge, on_ui};
///
/// let (_bridge, app) = GuiBridge::builder(|task| task()).build();
/// app.open("Panel", |w| {
///     let win = w.window();
///     // A pure-UI action, run entirely on the main thread.
///     w.action("refresh", "Refresh")
///         .on(on_ui(|_p| Ok::<_, ActionError>("refreshed")));
///     // close/focus are ordinary actions you define yourself:
///     w.action("close", "Close").on(on_ui(move |_p| {
///         win.close(); // projection bookkeeping
///         Ok::<_, ActionError>("closed")
///     }));
/// });
/// ```
pub fn on_ui<G>(g: G) -> OnUi<G> {
    OnUi(g)
}
