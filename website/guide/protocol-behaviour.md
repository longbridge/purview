# Free protocol behaviour

These are derived from the projection. There is no code to write for any of them — which is exactly why they are easy to forget.

## Operability and modal chains

Opening a modal changes which windows an agent may operate. purview recomputes `operableWindowIds` and **removes the blocked windows' tools from `tools/list`**: the clearest possible signal that a window is unavailable.

```rust
let confirm = win.open_modal("Confirm");   // window-modal: blocks its owner
let alert   = app.open_app_modal("Alert"); // app-modal: collapses to its own tree
confirm.close();                           // operability is restored
```

| Opened with | Effect on the operable set |
| --- | --- |
| `app.open(..)` | A normal top-level window |
| `win.open_modal(..)` | Its owner becomes non-operable while the modal is open |
| `app.open_app_modal(..)` | Only the modal's own tree stays operable |

::: danger Design rule
A modal must carry the tools needed to dismiss it. If the parent's tools vanish and the modal offers none, the agent is stuck.
:::

## Optimistic concurrency

Every window carries a `version`. A tool call may include `expectedVersion`; if it no longer matches, purview rejects the call with `stale_state` (and the current version) **before your handler runs**. Two agents cannot silently clobber each other, and you write nothing to get it.

## And the rest

**openedWindowIds.** Windows opened during a handler are tracked and reported in that call's result, so the agent immediately learns their ids.

**Notifications.** Version bumps trigger resource-updated notifications, coalesced, and broadcast to every session.

**Redaction.** Fields marked sensitive never leave in `app://windows`.

**Dynamic tools/list.** Only currently operable windows contribute tools, recomputed on every change.
