//! The smallest end-to-end purview + gpui integration: a counter window that a
//! human can drive with buttons and an AI agent can drive over MCP — both stay
//! in sync through the same purview projection.
//!
//! The integration hinges on one idea: purview posts a `FnOnce(&mut App)` onto
//! the gpui main thread, so `on_ui` handlers receive `&mut App` and can update
//! the real `Entity`. The bridge (`Cx = App`) is `Send` even though `App` is
//! not, so the MCP server runs on a background thread via `spawn_http` while
//! the app stays on the main thread.

use gpui::*;
use gpui_component::{
    Root,
    button::{Button, ButtonVariants as _},
    h_flex, v_flex,
};
use purview::{ActionError, FieldsHandle, GuiBridge, Outcome, Window as UiWindow, on_ui};

/// The real gpui view. It owns the count and a handle to the purview `fields`
/// block that mirrors it — every mutation goes through [`Counter::bump`], which
/// updates both at once.
struct Counter {
    count: i64,
    field: FieldsHandle<App>,
}

impl Counter {
    fn bump(&mut self, delta: i64, cx: &mut Context<Self>) {
        self.count += delta;
        self.field.set("Count", self.count); // keep the projection in sync
        cx.notify(); // repaint the real UI
    }
}

impl Render for Counter {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        v_flex()
            .gap_4()
            .size_full()
            .items_center()
            .justify_center()
            .child(format!("Count: {}", self.count))
            .child(
                h_flex()
                    .gap_2()
                    .child(
                        Button::new("dec")
                            .label("-1")
                            .on_click(cx.listener(|this, _, _, cx| this.bump(-1, cx))),
                    )
                    .child(
                        Button::new("inc")
                            .primary()
                            .label("+1")
                            .on_click(cx.listener(|this, _, _, cx| this.bump(1, cx))),
                    ),
            )
    }
}

/// Register the agent-facing actions. Each becomes an MCP tool `{winId}__…`.
/// The `on_ui(|p, app|)` form runs on the main thread with `&mut App`, so it can
/// drive the real entity exactly like a button click does.
fn register_actions(win: &UiWindow<App>, counter: &Entity<Counter>) {
    let c = counter.clone();
    win.actions()
        .add("increment", "Increment")
        .on(on_ui(move |app: &mut App| {
            let n = c.update(app, |c, cx| {
                c.bump(1, cx);
                c.count
            });
            Ok::<_, ActionError>(Outcome::message(format!("count = {n}")))
        }));

    let c = counter.clone();
    win.actions()
        .add("decrement", "Decrement")
        .on(on_ui(move |app: &mut App| {
            let n = c.update(app, |c, cx| {
                c.bump(-1, cx);
                c.count
            });
            Ok::<_, ActionError>(Outcome::message(format!("count = {n}")))
        }));
}

fn main() {
    // Everything the bridge needs is built *inside* `run`, where the live `App`
    // (`cx`) is already in hand. Nothing has to be moved in from `main`'s stack.
    Application::new()
        .with_assets(gpui_component_assets::Assets)
        .run(|cx: &mut App| {
            gpui_component::init(cx);

            // The bridge posts main-thread work over this channel; the drain
            // loop below applies each closure to the live `App`. The `tx` half
            // is `Send`, so it rides inside the poster onto the background MCP
            // thread; `rx` stays here on the main thread. This split is the
            // whole reason the channel exists: gpui's `AsyncApp` is `!Send`, so
            // it can't cross to the MCP thread — a `Send` channel is the bridge.
            let (tx, mut rx) =
                tokio::sync::mpsc::unbounded_channel::<Box<dyn FnOnce(&mut App) + Send>>();

            let (bridge, papp) =
                GuiBridge::builder(move |task: Box<dyn FnOnce(&mut App) + Send>| {
                    let _ = tx.send(task);
                })
                .instructions_append("A single-window counter. Use increment/decrement.")
                .build();

            // Read side: describe the window and its mirrored content up front.
            let win = papp.open("Counter");
            win.set_summary("A counter you can drive from the UI or an agent");
            let field = win.blocks().fields([("Count", 0)]);

            // Open the window synchronously — `App::open_window` builds the root
            // view right here on the main thread, so it needs no async context.
            let options = WindowOptions {
                window_bounds: Some(WindowBounds::centered(size(px(300.), px(180.)), cx)),
                ..Default::default()
            };
            cx.open_window(options, move |window, cx| {
                window.set_window_title("Counter");
                let counter = cx.new(|_| Counter { count: 0, field });

                // Write side: wire the agent actions to the live entity.
                register_actions(&win, &counter);

                cx.new(|cx| Root::new(counter, window, cx))
            })
            .expect("failed to open window");

            // Serve MCP over Streamable HTTP on a background thread. The handle
            // must outlive the app; since `run`'s closure returns immediately,
            // it rides into the detached drain task below (dropping it stops the
            // server) rather than sitting on this closure's stack.
            let running = bridge.spawn_http("127.0.0.1:8931");

            // The only thing that genuinely needs an async context is draining
            // purview's posted closures on the main thread — one generic loop
            // that replaces any per-action plumbing. The server handle rides
            // along, kept alive for the whole task lifetime.
            cx.spawn(async move |cx| {
                let _running = running;
                while let Some(task) = rx.recv().await {
                    let _ = cx.update(|app| task(app));
                }
            })
            .detach();
        });
}
