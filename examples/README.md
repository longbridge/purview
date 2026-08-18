# Examples

## `gpui-counter`

The smallest end-to-end **purview + [gpui](https://www.gpui.rs/)** integration: a
counter window a human drives with buttons and an AI agent drives over MCP —
both stay in sync through the same purview projection.

What it demonstrates:

- Binding the bridge to a real toolkit via `GuiBridge::builder::<App>(poster)`,
  where `Cx = App`. The bridge is `Send` even though gpui's `App` is not, so
  `spawn_http` runs the MCP server on a background thread while the app stays
  on the main thread.
- The one-line main-thread hop: purview posts `FnOnce(&mut App)` over a channel;
  a single `cx.spawn` loop drains it with `cx.update(|app| …)`.
- `on_ui(|app: &mut App|)` handlers driving the real `Entity` exactly like a
  button click, and both paths writing back to the projection via one `bump()`.

### Run

```sh
cargo run --manifest-path examples/gpui-counter/Cargo.toml
```

It opens a window and serves MCP over **Streamable HTTP** at
`http://127.0.0.1:8931`. Point an MCP client at that endpoint to read
`app://windows` and call the `{winId}__increment` / `{winId}__decrement` tools;
you'll see the window's count update live, and button clicks show up in the
snapshot the same way.

### Notes

- It's a **standalone crate** (its own `[workspace]`): purview itself must not
  depend on a GUI toolkit.
- `gpui` is pinned to the exact commit `gpui-component` builds against. Using
  plain gpui (no component library) keeps a **single** `gpui` in the graph — a
  `path` dependency on `gpui-component` would pull in a second, incompatible
  `gpui` because it lives in its own workspace.
