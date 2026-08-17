# mcp-gui-bridge

A Rust framework for exposing a multi-window GUI to AI agents over the
[Model Context Protocol](https://modelcontextprotocol.io), implementing the
**MCP GUI Bridge Protocol v1.0** (see [`docs/mcp-gui-bridge-spec.html`](docs/mcp-gui-bridge-spec.html)).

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
- **Projection model**: `blocks` are a read-model of the real GUI. You fill
  initial values at `open`, maintain them via typed block handles on UI changes,
  and your action handlers trigger real operations (they don't poke the
  projection directly).

## Quick start

```rust
use mcp_gui_bridge::{ActionError, GuiBridge, Severity, on_ui};

#[tokio::main]
async fn main() -> Result<(), mcp_gui_bridge::ServeError> {
    // Required: how to post work onto the UI main thread.
    // For a headless build, pass `|task| task()` to run inline.
    let (bridge, app) = GuiBridge::builder(|task| my_main_loop.post(task))
        .instructions_append("This is an order management app.")
        .build();

    // Declare a window: initial content + a window-level action.
    let win = app.open("Order", |w| {
        let win = w.window(); // capture for the handler
        w.summary("Editing order #12345, recipient empty");
        let form = w.fields([("Recipient", ""), ("Amount", "$100.00")]);
        let err = w.notice(Severity::Error, "Recipient is required");

        w.action("submit", "Submit order")
            .destructive()
            .on(on_ui(move |_p| {
                // Trigger real business logic here; on success, open a modal.
                win.open_modal("Confirm", |_d| {});
                let _ = (&form, &err);
                Ok::<_, ActionError>("submitted, confirmation opened")
            }));
        // close/focus are not special: define them as ordinary actions if you
        // want them (the handler calls win.close() / win.focus()).
    });
    let _ = win;

    bridge.serve_stdio().await
}
```

Maintain the projection from your UI's change events:

```rust,ignore
// When the real UI value changes (human input, background load, ...):
form.set("Recipient", "Alice");
win.set_summary("Order #12345 ready to submit");
```

## Transports

- `bridge.serve_stdio()` — a single local client (e.g. an agent that spawns the
  process).
- `bridge.serve_http(addr)` — Streamable HTTP: multiple concurrent clients share
  one window state, with notifications broadcast to every session.
- `bridge.serve(transport)` — any rmcp transport.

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

See [`docs/code-style.md`](docs/code-style.md) for conventions.
