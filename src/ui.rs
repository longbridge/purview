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
/// `AppHandle::ui()`.
#[derive(Clone)]
pub struct Ui {
    post: Option<UiPost>,
}

impl Ui {
    pub(crate) fn new(post: Option<UiPost>) -> Self {
        Ui { post }
    }

    /// Run `f` on the main thread and return its value. When `.ui_thread` was
    /// not registered, runs inline (headless / tests).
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
        match &self.post {
            None => f(),
            Some(post) => {
                let (tx, rx) = oneshot::channel();
                post(Box::new(move || {
                    let _ = tx.send(f());
                }));
                rx.await
                    .expect("ui_thread task was dropped (main loop gone?)")
            }
        }
    }
}

/// Declarative sugar marking a synchronous closure to run entirely on the main
/// thread.
///
/// Used as `w.on_close(on_ui(|| real.destroy()))` or `.on(on_ui(|p| { ... }))`.
/// The library treats it as `ui.run(f).await`, removing the
/// `async |ui| ui.run(..).await` triple wrapping.
pub struct OnUi<G>(pub G);

/// See [`OnUi`].
pub fn on_ui<G>(g: G) -> OnUi<G> {
    OnUi(g)
}
