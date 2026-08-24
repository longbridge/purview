# Purview

*A desktop app's UI, brought within an AI agent's purview — to read and to act on.*

A Rust framework for exposing a multi-window GUI to AI agents over the
[Model Context Protocol](https://modelcontextprotocol.io), implementing the
**MCP GUI Bridge Protocol v0.1.0** (see [the specification](../website/spec/index.md)).

Built on the official Rust SDK [`rmcp`](https://crates.io/crates/rmcp) 3.1.

## What it does

The protocol turns a desktop app's UI into something an agent can read and
operate: it reads **all** windows and operates the **currently operable** ones
(the top of each modal chain). This crate owns the error-prone protocol
plumbing so you only describe your UI:

- The single `app://windows` resource — one read returns a full, self-contained
  snapshot (topology + operability + inlined window content).
- Dynamic `tools/list` — only the actions of currently operable windows appear,
  named `{winId}__{action}`, with `tools/list_changed` on any change.
- Operability computation — modal chains and app-level modal collapse, exposed
  as the single authoritative `operableWindowIds`.
- Optimistic concurrency — `version` / `expectedVersion` / `stale_state`,
  checked automatically before your handler runs.
- The fixed error-code set, sensitive-value redaction, `outputSchema`
  synthesis, and multi-session notification broadcasting.

## Design

- **You map two things**: real GUI **state → blocks**, and **actions → your own
  operations**. Everything else is the library's job.
- **Framework-agnostic**: no GUI toolkit is linked. Works with gpui, egui,
  iced, Slint, GTK, Qt, a webview, or headless. Cross-thread UI work goes onto
  the main thread through one registered hop (the `GuiBridge::builder(...)`
  closure + `on_ui` /
  `Ui::run`).
- **Projection model**: `blocks` are a read-model of the real GUI. `app.open`
  returns a `Window`; keep it current either by describing it from your state
  (`win.set_projection(..)`, wherever your host can signal a change) or through
  typed block handles on UI changes (wherever it cannot). Action handlers
  trigger real operations — they don't poke the projection directly.

## Quick start

The bridge is a projection of your real GUI, so you drive it from your GUI's own
window events. The snippet below is pseudocode for the GUI side (`gui.*`,
`real_window.*`) around the real `purview` calls.

```rust,ignore
use purview::{ActionError, GuiBridge, Severity, on_ui};

// 1. At startup: build the bridge and start serving.
//    The closure is how the library posts work onto YOUR UI main thread
//    (pass `|task| task()` for a headless build to run inline).
let (bridge, app) = GuiBridge::builder(|task| gui.run_on_main_thread(task))
    .instructions_append("This is an order management app.")
    .build();
tokio::spawn(bridge.serve_stdio()); // or bridge.http().bind(addr)?.serve()

// 2. When YOUR real window opens: create the bridge window, fill its initial
//    state, and register its actions. `open` returns a `Window` handle you
//    mutate directly; keep it and the block handles on your GUI component.
gui.on_window_open(move |real_window| {
    let win = app.open("Order");
    win.set_summary("Editing order #12345, recipient empty");
    let form = win.blocks().fields([("Recipient", ""), ("Amount", "$100.00")]);
    let err = win.blocks().notice(Severity::Error, "Recipient is required");

    // An action maps to a real operation. Trigger business logic here;
    // don't poke the projection directly from the handler.
    win.actions().add("submit", "Submit order")
        .destructive()
        .on(on_ui(move |_p| {
            real_window.click_submit_button();
            Ok::<_, ActionError>("submitted")
        }));

    // 3. While open: mirror real UI changes into the projection.
    real_window.on_field_change(move |label, value| form.set(label, value));
    real_window.on_status_change({ let win = win.clone(); move |s| win.set_summary(s) });
    real_window.on_error(move |msg| err.set(Severity::Error, msg));

    // 4. When YOUR real window closes: close the bridge window. Idempotent;
    //    also removes any modal descendants and recomputes operability.
    real_window.on_close(move || win.close());
});
```

`close` is not a special protocol action. To let the agent close a window,
define an ordinary action whose handler calls `win.close()` — the same method
your GUI's window-closed event calls. A "bring to front" action is the same
pattern: an ordinary action that raises the real window.

## Window lifecycle

A bridge `Window` mirrors one real GUI window. Drive its lifecycle from your
GUI's own window events so the projection always matches what's on screen:

- **On real window open** — call `app.open(...)` (or `win.open_modal(...)` /
  `app.open_app_modal(...)` for modals) to create the bridge window. It returns
  a `Window`; fill the **initial state** with `win.set_summary(...)` and the
  `win.blocks().*(...)` methods, and **register actions** with
  `win.actions().add(...)`. Keep the `Window` and the block handles alongside
  your GUI component.
- **While open** — keep the projection in sync from your UI's change events:
  `form.set(...)` / `win.set_summary(...)` on value changes, and
  `action.set_available(...)` as actions enable/disable.
- **Or describe it instead.** Where your host can tell you that state changed at
  all — a notify, an observer, any change signal — build a `Projection` from
  your state and hand the whole thing to `win.set_projection(...)`. It lands as
  one write (one lock, one `version` bump, one notification), an equal
  description costs nothing, and there is no per-block handle to forget. That is
  what [`purview-gpui`](../purview-gpui) does for you, on `cx.notify()`.
- **On real window close** — call `Window::close()`. It removes the window and
  its modal descendants, recomputes operability, and notifies clients. It's
  idempotent, so calling it once from your window-closed event is enough.

## Transports

- `bridge.serve_stdio()` — a single local client (e.g. an agent that spawns the
  process).
- `bridge.http()` — the door to Streamable HTTP: multiple concurrent clients share
  one window state, with notifications broadcast to every session. `.bind(addr)`
  returns a `BoundHttp`, the only type that knows an address; bind port `0` and the
  OS picks a free one.
- `bridge.serve(transport)` — any rmcp transport.

`BoundHttp` then serves either way: `.serve().await` if you own a runtime,
`.spawn()` if a GUI owns your main thread (like `spawn_stdio()`, but with an
address you kept):

```rust,ignore
let bound = bridge.http().token(secret).bind("127.0.0.1:0")?;
let addr = bound.local_addr();   // show this, or write it out for a client
let running = bound.spawn();     // keep it alive; dropping it stops the server
```

`.token(t)` requires `Authorization: Bearer <t>` on every request, and lives on the
HTTP builder because stdio has no header to carry it. Loopback is not a permission
boundary: every process on the machine can reach the port, and so can any page in
the user's browser. See
[Serving](https://longbridge.github.io/purview/guide/serving) for how clients are
meant to find and authorize against a running app.

## Handler forms

Actions and hooks take one of two explicit forms:

- `on_ui(|p| { ... })` — runs entirely on the UI main thread (pure-UI work).
- `|p| async move { ... }` (tokio) — for async business logic; reach the UI
  thread inside it with `app.ui().run(|| ...).await`.

## Development

```sh
cargo build
cargo test          # unit + conformance + in-process client<->server e2e
cargo +nightly fmt
cargo clippy --all-targets -- -D warnings
```

See [`docs/code-style.md`](../docs/code-style.md) for conventions.
