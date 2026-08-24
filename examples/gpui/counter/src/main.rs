//! The smallest end-to-end purview + gpui integration: a counter window that a
//! human can drive with buttons and an AI agent can drive over MCP — both stay
//! in sync because they read the same description.
//!
//! `purview-gpui` hides the bridge glue: [`Bridge::http`], `bind` and `install`
//! wire the channel, poster, background MCP server, main-thread drain loop, and
//! keep-alive in one chain. [`Project`] is the other half: it is to an agent
//! what [`Render`] is to a person, and [`PvWindow::attach`] runs it on the same
//! `cx.notify()` that repaints the window.

use gpui::*;
use gpui_component::{
    Root,
    button::{Button, ButtonVariants as _},
    h_flex, v_flex,
};
use purview_gpui::prelude::*;

/// Every example binds this same address, so one MCP client config reaches
/// whichever one is running. Pass port 0 instead and the OS picks a free one;
/// `local_addr()` is then what to print.
const MCP_ADDR: &str = "127.0.0.1:8931";

/// The real gpui view — and nothing else. There is no handle to a projected
/// block on it, because the projection is a function of this state rather than
/// a second copy of it that has to be kept in step.
struct Counter {
    count: i64,
}

impl Counter {
    fn bump(&mut self, delta: i64, cx: &mut Context<Self>) {
        self.count += delta;
        // One signal: repaint the real UI, re-describe the projection.
        cx.notify();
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

/// What the agent sees — the counterpart of `render` above, and pure like it:
/// `&self`, so describing the window cannot change it.
impl Project for Counter {
    fn project(&self, _cx: &App) -> Projection {
        Projection::new()
            .summary("A counter you can drive from the UI or an agent")
            .block(Block::fields([("Count", self.count)]))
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
            Ok(Outcome::message(format!("count = {}", c.count)))
        }));

    win.actions()
        .add("decrement", "Decrement")
        .on(on_entity(counter, |c, cx| {
            c.bump(-1, cx);
            Ok(Outcome::message(format!("count = {}", c.count)))
        }));
}

fn main() {
    Application::new()
        .with_assets(gpui_component_assets::Assets)
        .run(|cx: &mut App| {
            gpui_component::init(cx);

            // One chain wires the whole bridge: Send channel + poster + build +
            // background HTTP server + main-thread drain loop + keep-alive (the
            // server stops when the App tears down). Returns a purview PvApp.
            // `http()` is where HTTP-only settings live — a bearer token, say.
            //
            // Binding is its own step because that is where the address becomes
            // knowable, and `local_addr()` is then what to print, show in the
            // UI, or hand to a client.
            let bound = Bridge::new()
                .instructions_append("A single-window counter. Use increment/decrement.")
                .http()
                .bind(MCP_ADDR)
                .expect("bind the MCP port");
            println!("MCP endpoint: http://{}", bound.local_addr());
            let papp = bound.install(cx);

            let win = papp.open("Counter");

            let options = WindowOptions {
                window_bounds: Some(WindowBounds::centered(size(px(300.), px(180.)), cx)),
                ..Default::default()
            };
            cx.open_window(options, move |window, cx| {
                let counter = cx.new(|_| Counter { count: 0 });

                // Write side: wire the agent actions to the live entity.
                register_actions(&win, &counter);

                // Ties the two windows together: the real one takes its title
                // from the projection, the projection follows every notify, and
                // closing the window retires it. After the actions, so the
                // first projection can switch them.
                win.attach(&counter, window, cx);

                cx.new(|cx| Root::new(counter, window, cx))
            })
            .expect("failed to open window");
        });
}
