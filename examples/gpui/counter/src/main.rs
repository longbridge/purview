//! The smallest end-to-end purview + gpui integration: a counter window that a
//! human can drive with buttons and an AI agent can drive over MCP — both stay
//! in sync through the same purview projection.
//!
//! `purview-gpui` hides the bridge glue: [`Bridge::http`], `bind` and `install`
//! wire the channel, poster, background MCP server, main-thread drain loop, and
//! keep-alive in one chain; [`on_entity`] turns a gpui `Entity` into an action
//! handler that runs on the main thread exactly like a button click.

use gpui::*;
use gpui_component::{
    Root,
    button::{Button, ButtonVariants as _},
    h_flex, v_flex,
};
use purview_gpui::{ActionError, Bridge, Outcome, PvFields, PvWindow, on_entity};

/// The real gpui view. It owns the count and a handle to the purview `fields`
/// block that mirrors it — every mutation goes through [`Counter::bump`], which
/// updates both at once.
struct Counter {
    count: i64,
    field: PvFields,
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
/// [`on_entity`] drives the real `Counter` entity on the main thread — no
/// per-action channel or `entity.update` plumbing.
fn register_actions(win: &PvWindow, counter: &Entity<Counter>) {
    win.actions()
        .add("increment", "Increment")
        .on(on_entity(counter, |c, cx| {
            c.bump(1, cx);
            Ok::<_, ActionError>(Outcome::message(format!("count = {}", c.count)))
        }));

    win.actions()
        .add("decrement", "Decrement")
        .on(on_entity(counter, |c, cx| {
            c.bump(-1, cx);
            Ok::<_, ActionError>(Outcome::message(format!("count = {}", c.count)))
        }));
}

fn main() {
    Application::new()
        .with_assets(gpui_component_assets::Assets)
        .run(|cx: &mut App| {
            gpui_component::init(cx);

            // One chain wires the whole bridge: Send channel + poster + build +
            // background HTTP server + main-thread drain loop + keep-alive (the
            // server stops when the App tears down). Returns a purview AppHandle.
            // `http()` is where HTTP-only settings live — a bearer token, say.
            //
            // Binding is its own step because that is where the address becomes
            // knowable: pass port 0 and the OS picks one, and `local_addr()` is
            // then what to print, show in the UI, or hand to a client.
            let bound = Bridge::new()
                .instructions_append("A single-window counter. Use increment/decrement.")
                .http()
                .bind("127.0.0.1:8931")
                .expect("bind the MCP port");
            println!("MCP endpoint: http://{}", bound.local_addr());
            let papp = bound.install(cx);

            // Read side: describe the window and its mirrored content up front.
            let win = papp.open("Counter");
            win.set_summary("A counter you can drive from the UI or an agent");
            let field = win.blocks().fields([("Count", 0)]);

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
        });
}
