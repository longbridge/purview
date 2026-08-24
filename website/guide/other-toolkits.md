# Other toolkits

There is no gpui in the core crate. Binding any toolkit means answering one question: *how do I post a closure onto the main thread?* Register that once and everything else in this guide applies unchanged.

```rust
// Cx is whatever your toolkit hands out on the main thread; it need not be Send.
let (bridge, app) = GuiBridge::builder(move |task: Box<dyn FnOnce(&mut MyCx) + Send>| {
    my_toolkit::post_to_main_thread(move || {
        let cx = /* obtain &mut MyCx here */;
        task(cx);
    });
})
.build();
```

| Toolkit | The hop |
| --- | --- |
| gpui | Channel + a `cx.spawn` drain loop calling `cx.update` — packaged as [`purview-gpui`](./gpui-setup) |
| Slint | `slint::invoke_from_event_loop`; reach widgets via a weak handle |
| GTK | `glib::idle_add` |
| egui | Enqueue, drain on repaint |

::: tip One more question worth asking
Does your toolkit tell you when state changed? If it does — a signal, an observer, a repaint hook — describe the window from state with `win.set_projection(..)` rather than patching block handles: one write, and nothing to remember. `purview-gpui` is that idea wired to `cx.notify()`; see [Windows & blocks](./windows#two-ways-to-keep-a-window-current).
:::

::: tip The `Send` trick
`Cx` is carried only inside the poster's boxed closure, so `GuiBridge<Cx>` and every handle stay `Send + Sync` even when `Cx` is not. That is what lets the server run on a background thread while your context never leaves the main one.
:::

## Reaching the main thread yourself

Outside an `on_ui` handler — from an `async` handler, or any background task — hop explicitly:

```rust
let ui = app.ui();                        // Ui<Cx>, cheap to clone, Send + Sync
let value = ui.run(|cx| read_widget(cx)).await?;   // Err(UiGone) once the loop is gone
```

`Ui::run` posts your closure and awaits its return value. If the main loop has already exited it returns `UiGone` — there is no context left to run against — and inside a handler `?` turns that into `action_timeout`, the protocol's code for an operation that did not take effect. A tool call still in flight while your app tears down is the ordinary way to meet it, and it is the agent's business, not a panic on a worker thread.
