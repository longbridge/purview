# Windows & blocks

`app.open(title)` returns a `Window`. What that window shows an agent is its **projection**: a summary, a list of blocks, and which of its registered actions are on offer.

## Block types

| Constructor | Use for |
| --- | --- |
| `Block::fields([(label, value), …])` | Labelled key/value state — forms, detail panes |
| `Block::table(columns, rows)` | Uniform records |
| `Block::list(items)` / `ordered_list` | Sequences |
| `Block::text(s)` | Prose, summaries |
| `Block::notice(severity, text)` | Validation and status messages |
| `Block::media(mime, url)` | Images, charts, screenshots — `.with_alt(s)` for the fallback |
| `Block::custom(payload)` | Anything `Serialize` that fits no other kind |

## Two ways to keep a window current

A projection has to follow the state it mirrors, and how you do that depends on one thing: **does your host tell you when state changed?**

| Your host | Use |
| --- | --- |
| Signals a change — gpui's `cx.notify()`, or any observer you can hook | **Describe** the window: build a `Projection` from state and hand it over |
| Does not — a headless bridge, a toolkit with no change events | **Patch** the window: keep a handle per block and write through it |

### Describing it

```rust
win.set_projection(
    Projection::new()
        .summary("12 unread")
        .block(Block::fields([("Unread", 12), ("Total", 340)]))
        .block(Block::notice(Severity::Info, "Syncing…")),
);
```

A `Projection` is the whole description, so there is no partial state to reason about: an unmentioned summary is gone, and the blocks are exactly the ones listed. It lands as **one write** — one lock, one `version` bump, one notification — so an agent cannot read half of it. And because every write underneath is compared, describing an unchanged window costs nothing at all, which is what makes it safe to do on every repaint.

Blocks are matched **positionally**, so a block of the same kind in the same slot keeps its `block.id` when its content changes. Describe the same sequence of blocks every time and ids stay stable for an agent that referenced one; omit a block conditionally and it will come back with a new id, since ids are never reused. That is a good reason to always emit the notice and say `Severity::Success` when there is nothing wrong.

Action availability is the one part that is switched rather than replaced:

```rust
Projection::new()
    .block(Block::table(["#", "Task"], rows))
    .enable("clear_done", any_done)   // unmentioned actions keep what they registered with
```

Blocks are anonymous and positional, so one value can describe them all. Actions are not: they carry schemas and handlers that no projection could re-declare. So **what exists is settled at registration, and what is offered right now is settled by the projection.**

::: tip On gpui, do not call this yourself
Implement `Project` and let `attach` call it on the notify that already repaints the window — see [Describing a window](./gpui-setup#describing-a-window).
:::

### Patching it

The other layer, for a host with no change signal to hook. `win.blocks()` appends a block and returns a typed handle you keep for later writes:

```rust
let win = app.open("Inbox");
win.set_summary("12 unread");

let stats  = win.blocks().fields([("Unread", 12), ("Total", 340)]);
let banner = win.blocks().notice(Severity::Info, "Syncing…");

// Later, from wherever your state changes:
stats.set("Unread", 11);
banner.set(Severity::Success, "Up to date");
```

Every handle method is a projection update: version bumps and client notifications are automatic.

For anything more than a single scalar, write **one** method that mirrors current state and call it after every mutation:

```rust
impl Todos {
    /// The only place the projection is written.
    fn sync(&self) {
        self.table.set_rows(self.items.iter().enumerate().map(|(i, t)| {
            [
                (i + 1).to_string(),
                t.text.clone(),
                if t.done { "done" } else { "open" }.to_string(),
            ]
        }));
    }

    /// Mutate, then sync — the one path buttons and agent actions share.
    fn mutate(&mut self, f: impl FnOnce(&mut Self)) {
        f(self);
        self.sync();
    }
}
```

`set_rows` (and `ListHandle::set_all`) replaces a whole collection in one step, and it is the *only* way to write one: a cell-at-a-time API would take the state lock per cell, bump `version` per cell, and leave an agent reading `app://windows` mid-sync a half-rebuilt block. `set_projection` is that same argument applied to the whole window — which is why the discipline above is only needed where nothing can call it for you.

::: warning Not reachable from gpui
`PvWindow` deliberately does not expose `blocks()`, so none of this compiles on gpui — there, a window is described. If you have a reason to reach this layer anyway, `into_core()` is the door; see [Type aliases](./gpui-setup#type-aliases) for why it is a door rather than an open plain.
:::

::: warning Fields upsert
`FieldsHandle::set` appends a field when the label is unknown, rather than erroring. That lets a projection grow fields dynamically — but it also means a typo silently adds a field instead of failing.
:::

## Large collections

Do not project thousands of rows. Mirror one page and say so, with `table_truncated` / `list_truncated`, so the agent knows it is seeing a slice:

```rust
// Describing: the page and its place in the whole, restated together.
Projection::new().block(Block::table_truncated(
    ["Seq", "Kind"],
    events[start..end].iter().map(row),
    start as u64,
    events.len() as u64,
))
```

::: warning Patching a truncated block
`set_rows` does *not* adjust `total`. On a truncated block, restate it with `set_truncation` whenever the real count changes — two calls, and forgetting the second leaves the agent a wrong idea of how much it is not seeing. Describing the window has no such trap: offset and total are part of the same description as the rows.
:::

## Sensitive values

A redacted field is mirrored but never leaves in full (§4.5).

```rust
// Describing: redaction is part of what the field is.
Block::fields([
    Field::new("Recipient", "Alice"),
    Field::sensitive("Password"),                 // shown as ••••••
    Field::masked("Account", "••5678"),           // custom redacted display
])

// Patching: mark the label once, then write it like any other field.
let f = win.blocks().fields([("Account", "")]);
f.set_sensitive("Account", true);
f.set("Account", "12345678");   // mirrored, but never exposed in app://windows
```

::: warning Two different guarantees
`set_sensitive` refuses to store the plaintext afterwards, so the flag protects the field even if you write to it carelessly. A description has no flag to protect you: whatever you put in a `Field` is what the agent sees, so redact as you build it — pass the masked display, never the real value.
:::
