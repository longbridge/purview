# 完整範例

一個完整的計數器——真實的 gpui 視圖、投影視窗，兩個驅動方保持同步。這就是 `examples/gpui/counter`，去掉了註解。

```rust
use gpui::*;
use gpui_component::{Root, button::{Button, ButtonVariants as _}, h_flex, v_flex};
use purview_gpui::prelude::*;

struct Counter {
    count: i64,   // the whole state; nothing projected is stored here
}

impl Counter {
    fn bump(&mut self, delta: i64, cx: &mut Context<Self>) {
        self.count += delta;
        cx.notify();   // repaints the window and re-describes the projection
    }
}

impl Render for Counter {
    fn render(&mut self, _w: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        v_flex().gap_4().size_full().items_center().justify_center()
            .child(format!("Count: {}", self.count))
            .child(h_flex().gap_2()
                .child(Button::new("dec").label("-1")
                    .on_click(cx.listener(|this, _, _, cx| this.bump(-1, cx))))
                .child(Button::new("inc").primary().label("+1")
                    .on_click(cx.listener(|this, _, _, cx| this.bump(1, cx)))))
    }
}

// What the agent sees — the counterpart of `render`, and pure like it.
impl Project for Counter {
    fn project(&self, _cx: &App) -> Projection {
        Projection::new()
            .summary("A counter you can drive from the UI or an agent")
            .block(Block::fields([("Count", self.count)]))
    }
}

fn register_actions(win: &PvWindow, counter: &Entity<Counter>) {
    win.actions().add("increment", "Increment").on(on_entity(counter, |c, cx| {
        c.bump(1, cx);
        Ok(Outcome::message(format!("count = {}", c.count)))
    }));
    win.actions().add("decrement", "Decrement").on(on_entity(counter, |c, cx| {
        c.bump(-1, cx);
        Ok(Outcome::message(format!("count = {}", c.count)))
    }));
}

fn main() {
    Application::new()
        .with_assets(gpui_component_assets::Assets)
        .run(|cx: &mut App| {
            gpui_component::init(cx);

            let papp = Bridge::new()
                .instructions_append("A counter. Use increment/decrement.")
                .http()
                .bind("127.0.0.1:8931")
                .expect("bind the MCP port")
                .install(cx);

            let win = papp.open("Counter");

            let options = WindowOptions {
                window_bounds: Some(WindowBounds::centered(size(px(300.), px(180.)), cx)),
                ..Default::default()
            };
            cx.open_window(options, move |window, cx| {
                let counter = cx.new(|_| Counter { count: 0 });
                register_actions(&win, &counter);
                win.attach(&counter, window, cx);
                cx.new(|cx| Root::new(counter, window, cx))
            })
            .expect("failed to open window");
        });
}
```

請留意這裡**沒有**的東西：沒有 channel、沒有排空迴圈、沒有需要你維持存活的伺服器控制柄，視圖上也沒有任何投影控制柄。`Counter` 就是 `{ count: i64 }`，`bump` 只有兩行，因為投影是這份狀態的函式，而不是它的第二份副本。按下按鈕與呼叫 `{winId}__increment` 走的是同一條路，而且都終於同一個 `cx.notify()`。
