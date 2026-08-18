# Examples

All examples live in **this** workspace (`examples/Cargo.toml`), separate from the
root one, so building or testing purview itself never compiles a GUI toolkit.
They integrate via [`purview-gpui`](../purview-gpui), which hides the bridge
glue: `Bridge::install_http` wires the channel, poster, background MCP server,
main-thread drain loop, and keep-alive in one call.

| Example | Demonstrates |
| --- | --- |
| [`gpui/counter`](gpui/counter) | The smallest end-to-end integration |
| [`gpui/todo`](gpui/todo) | Collections, parameterized tools, validation, dynamic availability |

## `gpui/counter`

A counter window a human drives with buttons and an agent drives over MCP — both
stay in sync through the same purview projection.

- One-call setup with `Bridge::install_http`, returning a `purview::AppHandle<App>`.
- A `fields` block mirroring the count, updated through a single `bump()` that
  both the button listener and the agent action go through.
- `on_entity` handlers driving the real gpui `Entity` on the main thread, exactly
  like a button click.

```sh
cargo run -p gpui-counter    # serves MCP at http://127.0.0.1:8931
```

Point an MCP client at that endpoint, read `app://windows`, then call
`{winId}__increment` / `{winId}__decrement`. The window updates live, and button
clicks show up in the next snapshot the same way.

## `gpui/todo`

A todo list — what a real app needs beyond the minimal case.

- A **`table` block** mirroring a collection, rebuilt through one `sync()` so the
  projection can never drift from the real state.
- **Parameterized tools**: `.params::<T>()` turns a `JsonSchema` type into the
  tool's `inputSchema`, `.returns::<R>()` into its `outputSchema`, and
  `on_entity_with` hands the deserialized value to the handler.
- **Field-level validation** with `ActionError::field`, which the agent receives
  as a structured error instead of a string.
- **Dynamic availability**: `clear_done` is hidden from `tools/list` until
  something is actually done, so the agent only sees tools it can use.

```sh
cargo run -p gpui-todo       # serves MCP at http://127.0.0.1:8932
```

Try `{winId}__add {"text": "buy milk"}`, then `{winId}__toggle {"index": 1}`.
Passing an out-of-range `index`, or an empty `text`, returns a field-level error.

## Notes

- `gpui` must resolve to a **single** copy in the graph. Each example pins
  `gpui` to the version `gpui-component` builds against; keep them aligned when
  upgrading (`cargo tree -i gpui` should list exactly one version).
- Because this is its own workspace, examples cannot use the root's
  `[workspace.dependencies]` — that is the intended trade-off for keeping gpui
  out of purview's dependency graph.
