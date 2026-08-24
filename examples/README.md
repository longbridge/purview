# Examples

All examples live in **this** workspace (`examples/Cargo.toml`), separate from the
root one, so building or testing Purview itself never compiles a GUI toolkit.
They integrate via [`purview-gpui`](../purview-gpui), which hides the bridge
glue: `Bridge::http().install(..)` wires the channel, poster, background MCP server,
main-thread drain loop, and keep-alive in one chain.

Every example serves MCP over Streamable HTTP at the **same** address —
`http://127.0.0.1:8931` — and prints it to stdout on startup:

```
MCP endpoint: http://127.0.0.1:8931
```

So one MCP client config reaches whichever example is running; run them one at a
time, since the second to start fails to bind the port. Point a client at the
endpoint, read `app://windows`, then call the tools — every window's actions are
exposed as `{winId}__{action}`.

| Example | Demonstrates |
| --- | --- |
| [`gpui/counter`](gpui/counter) | The smallest end-to-end integration |
| [`gpui/todo`](gpui/todo) | Collections, parameterized tools, validation, dynamic availability |
| [`gpui/form`](gpui/form) | Modal chains collapsing the operable set, redaction |
| [`gpui/dashboard`](gpui/dashboard) | Self-updating state, truncation, `async` handlers |
| [`gpui/multi-window`](gpui/multi-window) | Windows created at runtime, each with its own tools |

## `gpui/counter`

A counter a human drives with buttons and an agent drives over MCP — both stay in
sync through the same projection.

- One-chain setup with `Bridge::http().install(..)`, returning a `PvApp`.
- A `Project` impl describing the window, run by `win.attach(..)` on the same
  `cx.notify()` that repaints it — so the view is `{ count: i64 }` and nothing
  projected is stored on it.
- `on_entity` handlers driving the real gpui `Entity` on the main thread.

**Tools** — all on the `Counter` window:

| Tool | Params | Notes |
| --- | --- | --- |
| `increment` | — | Adds 1; returns `count = N` |
| `decrement` | — | Subtracts 1; returns `count = N` |

```sh
cargo run -p gpui-counter
```

## `gpui/todo`

What a real app needs beyond the minimal case.

- A **`table` block** mirroring a collection, described from `items` on every
  notify so the projection cannot drift from the real state.
- **Parameterized tools**: `.params::<T>()` turns a `JsonSchema` type into the
  tool's `inputSchema`, `.returns::<R>()` into its `outputSchema`, and
  `on_entity_with` hands the deserialized value to the handler.
- **Field-level validation** with `ActionError::field`.
- **Dynamic availability**: one `Projection::enable` line keeps `clear_done` out
  of `tools/list` until something is actually done — no handle kept for it.

**Tools** — all on the `Todos` window:

| Tool | Params | Notes |
| --- | --- | --- |
| `add` | `{ text: string }` | Rejects empty text per-field; returns `{ total, done }` |
| `toggle` | `{ index: number }` | 1-based row; out-of-range is a field error |
| `remove` | `{ index: number }` | `destructive` |
| `clear_done` | — | `destructive`; **absent from `tools/list`** until something is done |

```sh
cargo run -p gpui-todo
# {winId}__add {"text": "buy milk"} then {winId}__toggle {"index": 1}
```

## `gpui/form`

Purview's most protocol-specific behaviour, made visible.

- **Modal chains collapse the operable set.** Submitting opens a confirmation
  modal, and the form's own tools *disappear from `tools/list`* until it is
  dismissed — the bridge telling the agent "this window is blocked" in the only
  way an agent reliably understands. Nothing implements this; the library derives
  it from `open_app_modal`.
- **Multi-field errors** via `ActionError::validation`, so an agent gets every
  problem at once.
- **Redaction**: the account number is described as `Field::masked`, so what
  reaches `app://windows` is its last four digits and never the number itself.
- **`in_window`**: an agent-driven action arrives with no window at all, and
  this is how it reaches the real inputs and the real dialog — replacing the
  stored `AnyWindowHandle` and `cx.defer` such an app used to need.

**Tools** — note which window each belongs to, since the modal changes what is offered:

| Window | Tool | Params | Notes |
| --- | --- | --- | --- |
| `Transfer` | `fill` | `{ recipient?, amount?, account? }` | Every field optional, so an agent can patch one at a time |
| `Transfer` | `submit` | — | `destructive`; validates, then opens the modal. Returns `{ recipient, amount }` |
| `Confirm transfer` | `confirm` | — | Completes the transfer and closes the modal |
| `Confirm transfer` | `cancel` | — | Dismisses the modal, leaving the form untouched |

While the modal is open, `fill` and `submit` **disappear** from `tools/list` and only
`confirm`/`cancel` remain — that is the operability rule, not example code.

```sh
cargo run -p gpui-form
# {winId}__submit → then confirm/cancel on the modal window
```

## `gpui/dashboard`

The read side: data that changes on its own, with the projection following.

- **A background timer** appending events, i.e. state that moves with no tool
  call involved.
- **`table_truncated`** — thousands of rows, one projected page plus
  `offset`/`total`, which is how a large collection stays agent-readable.
- **An `async` handler** (`|| async move { … }`) that runs on tokio and therefore
  gets no `&mut App`; it captures a `PvUi` and hops back with
  `ui.run(|app| …).await?` — the `?` reports `action_timeout` if the app tore
  down while the handler was off-thread.
- `text` and `media` blocks, described alongside the table in one `Projection`.

**Tools** — all on the `Dashboard` window:

| Tool | Params | Notes |
| --- | --- | --- |
| `page` | `{ offset: number }` | `read_only`; moves the projected window of rows |
| `pause` | — | Stops or restarts the feed |
| `report` | — | `read_only`; **`async`** — does off-thread work, then hops back for `{ events, offset }` |

```sh
cargo run -p gpui-dashboard
# {winId}__page {"offset": 10}, {winId}__pause, {winId}__report
```

## `gpui/multi-window`

The case Purview is built for: many windows projected at once.

- **Windows created at runtime**, each with its own `Project` impl and tools, so
  the agent's tool list grows and shrinks with the workspace.
- **Teardown**: `win.attach(..)` retires the projection when the real window
  closes, so the only teardown left in the example is the library's own list.
- **`cx.purview()`** (from `PurviewAppExt`) reaches the bridge inside a view, so
  no handle has to be threaded through constructors.
- **Optimistic concurrency, for free**: tool calls may carry `expectedVersion`,
  and Purview rejects a stale one with `stale_state` *before* the handler runs.
  There is no code for it in the example — that is the point.

**Tools** — the set grows as documents open:

| Window | Tool | Params | Notes |
| --- | --- | --- | --- |
| `Library` | `open` | `{ title: string }` | Creates a document window; its id comes back in `openedWindowIds` |
| each document | `append` | `{ line: string }` | Rejects empty lines per-field |
| each document | `clear` | — | `destructive` |

Every document window contributes its own `append`/`clear`, so `tools/list` reflects
how many are open.

```sh
cargo run -p gpui-multi-window
# {winId}__open {"title": "Notes"} → the new window's tools appear in tools/list
```

## Notes

- `gpui` must resolve to a **single** copy in the graph. Each example pins
  `gpui` to the version `gpui-component` builds against; keep them aligned when
  upgrading (`cargo tree -i gpui` should list exactly one version).
- Because this is its own workspace, examples cannot use the root's
  `[workspace.dependencies]` — that is the intended trade-off for keeping gpui
  out of Purview's dependency graph.
