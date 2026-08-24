# Using purview-gpui

The core crate links no toolkit, so binding it to gpui means writing the same block of glue in every app. `purview-gpui` is that block, written once.

## The problem it solves

gpui's `App` and `AsyncApp` are `!Send`: they may only be touched on the main thread. The MCP server runs on a background thread. So a handler that wants `&mut App` needs a `Send` path from that thread back to the main one — and gpui offers no public, channel-free way to post a closure there.

By hand, that is five moving parts:

1. **A typed `Send` channel** carrying `Box<dyn FnOnce(&mut App) + Send>`.
2. **A poster closure** handed to `GuiBridge::builder`, moving the sender onto the MCP thread.
3. **Build and spawn** the bridge and its background server.
4. **A drain loop** on the main thread, applying each posted closure via `cx.update`.
5. **Keeping `RunningBridge` alive** past the end of setup — the trap from [Serving](./serving#you-have-a-gui-event-loop).

::: tip With the crate
One statement. The channel still exists — it is the necessary `Send` bridge — but you never see it.
:::

## Installing

```toml
[dependencies]
purview-gpui = "0.1"
gpui = "0.2.2"          # must be the same gpui your UI crates use
schemars = "1"          # only if you use .params()/.returns()
serde = { version = "1", features = ["derive"] }
```

::: warning Version alignment
`gpui` must resolve to a **single** copy in the graph — every crate in your project has to agree on the version, or the `App` types will not unify and the errors will be cryptic. Check with `cargo tree -i gpui`.
:::

## One-call setup

Call `Bridge` inside `Application::run`, where the live `App` is in hand. It returns a `PvApp`, from which you open windows.

```rust
use gpui::*;
use purview_gpui::Bridge;

fn main() {
    Application::new().run(|cx: &mut App| {
        let papp = Bridge::new()
            .instructions_append("A counter. Use increment/decrement.")
            .http()
            .bind("127.0.0.1:8931")
            .expect("bind the MCP port")
            .install(cx);

        // `papp` is a PvApp; a window's content is described, not assembled.
        let win = papp.open("Counter");
    });
}
```

| On `Bridge` | Does |
| --- | --- |
| `Bridge::new()` | Starts the builder |
| `.instructions_append(s)` | Same as the core builder's |
| `.install_stdio(cx)` | Serves stdio on a background thread |
| `.http()` | Switches to `HttpBridge` — everything HTTP-only lives there |

| On `HttpBridge` | Does |
| --- | --- |
| `.token(token)` | Requires `Authorization: Bearer <token>` — see [Authorization](./serving#authorization) |
| `.bind(addr)` | Builds and binds, returning `io::Result<BoundBridge>`. The one part of setup that can fail — and a socket bind is all it can fail at |

| On `BoundBridge` | Does |
| --- | --- |
| `.local_addr()` | The address bound — a `SocketAddr`, not an `Option`. Pass port `0` and this is how you learn what the OS chose |
| `.install(cx)` | Serves on a background thread and returns the `PvApp`. Cannot fail |
| `.app()` | The `PvApp` *before* the server starts, if you want to declare windows first |

::: tip Why it is two steps
`bind` is separate so that `local_addr()` exists before anything is serving — that is what makes port `0` usable. It also collects the only failure into one place, which is why `install` has no `Result` and no panicking twin.

The same reasoning puts `token` on `HttpBridge` rather than on `Bridge`: it is meaningless over stdio, which has no header to carry it. The core crate splits identically, at `GuiBridge::http()`.
:::

Declaring windows through `.app()` and installing afterwards means the projection is complete before any client can read it. `install` returns the same handle, so skip `.app()` unless you want that ordering.

## What it wires for you

The `Send` channel, the poster, `build()`, the background server, and the main-thread drain loop. The `RunningBridge` is stashed in a gpui **global**, so its lifetime is exactly the `App`'s: the server stops gracefully when your app tears down, and there is no handle for you to accidentally drop.

::: tip Install once per App
A second install would replace the first and stop its server, leaving its windows projected by nothing while their handles still look alive. It panics instead, in every build.
:::

## Describing a window

`Project` is to an agent what `Render` is to a person: a pure function from the view's state to what the other side sees. `attach` runs it on the very signal that repaints the window.

```rust
impl Project for Todos {
    fn project(&self, _cx: &App) -> Projection {
        Projection::new()
            .summary(format!("{} open", self.open()))
            .block(Block::table(["#", "Task", "State"], self.rows()))
            .enable("clear_done", self.items.iter().any(|t| t.done))
    }
}

cx.open_window(options, move |window, cx| {
    let todos = cx.new(|cx| Todos::new(window, cx));
    register_actions(&win, &todos);          // actions first — see below
    win.attach(&todos, window, cx);
    cx.new(|cx| Root::new(todos, window, cx))
})
```

`attach` ties the projected window to the real one, which is four things because they are one thing:

| It does | So that |
| --- | --- |
| Gives the real window the projection's title | The title is stated once, not given twice and left to drift |
| Describes the projection now, and after every `cx.notify()` | What the person sees and what the agent reads are one description produced at one moment |
| Retires the projection when the real window closes | The agent stops being offered tools for a window nobody can see |
| Records the pairing | An agent-driven handler can reach a real `&mut Window` — see [`in_window`](#reaching-the-real-window) |

::: tip Register actions before attaching
`attach` describes the first projection, so a `.enable("name", …)` naming an action that has not been registered yet is a no-op, like any other unknown name.
:::

Nothing is returned. gpui's observe APIs hand back a `Subscription` because gpui cannot know who should own it; here it is known — it belongs to this window — and handing it over would offer a choice with one right answer plus a trap, since dropping a `Subscription` unsubscribes. Attaching the same window twice replaces the first attachment.

::: warning What this replaces
Without `Project`, a view keeps a handle per projected block and a `sync` method it must remember to call. See [Windows & blocks](./windows#two-ways-to-keep-a-window-current) for why that layer still exists, and when it is the right one.
:::

## Entity handlers

By hand, every action that drives a view repeats the same two moves — clone the entity, then `entity.update(app, …)`:

```rust
// Without the helper:
let c = counter.clone();
win.actions().add("increment", "Increment").on(on_ui(move |app: &mut App| {
    let n = c.update(app, |c, cx| { c.bump(1, cx); c.count });
    Ok::<_, ActionError>(Outcome::message(format!("count = {n}")))
}));
```

`on_entity` collapses that. The closure receives `&mut V` and `&mut Context<V>` — the same pair a `cx.listener` gets, so an agent action and a button click are written the same way:

```rust
use purview_gpui::{on_entity, on_entity_with};

// No parameters. The error type is fixed, so `Ok(..)` needs no turbofish:
win.actions().add("increment", "Increment").on(on_entity(&counter, |c, cx| {
    c.bump(1, cx);
    Ok(Outcome::message(format!("count = {}", c.count)))
}));

// With parameters — pair it with .params::<T>() so the schema matches:
win.actions().add("add", "Add a todo")
    .params::<Add>()
    .on(on_entity_with(&todos, |p: Add, this, cx| {
        this.items.push(Todo::new(p.text));
        cx.notify();                       // the projection follows from here
        Ok(Outcome::message("added"))
    }));
```

::: tip When to skip it
`on_entity` targets exactly one entity. A handler that touches several, or reads a global first, should use plain `on_ui(|cx: &mut App| …)` — always available.
:::

## Reaching the real window

An agent-driven action arrives with a bare `&mut App` and no window, so anything that touches a real widget — writing into an `InputState`, raising a dialog, pushing a notification — needs one from somewhere. `attach` recorded which real window shows which view, and `in_window` is that lookup plus the update:

```rust
win.actions().add("fill", "Fill fields").params::<Fill>()
    .on(on_entity_with(&form, |p: Fill, this, cx| {
        let me = cx.entity();
        in_window(&me, cx, |window, cx| this.write(p, window, cx))?;
        Ok(Outcome::message("updated"))
    }));
```

It is keyed on the **entity**, not on the window the action belongs to, which is what the awkward case needs: a confirmation modal's `confirm` tool acts on the form behind it and wants the form's window — the modal has no real window at all.

::: warning Where to call it
Call it where you have no window. A click already holds one, and gpui will not re-enter a window that is already checked out; from a click, pass the `&mut Window` you were given. If the view was never attached, or its window is gone, you get `window_not_found`.
:::

## Type aliases

Every Purview handle is generic over `Cx`. For gpui that is always `App`, so the crate fixes it — and resolves the clash between `purview::Window` and `gpui::Window`:

| Name | Is |
| --- | --- |
| `PvApp` | A newtype over `AppHandle<App>` |
| `PvWindow` | A newtype over `Window<App>` — no clash with `gpui::Window` |
| `PvActions<'a>`, `PvAction` | Aliases for `Actions<'a, App>` and `ActionHandle<App>` |
| `PvUi` | `Ui<App>` — what an `async` handler captures to hop back |

`PvApp` and `PvWindow` wrap rather than alias, on purpose. The core crate carries two ways to keep a window current, and gpui only wants one of them (see [Windows & blocks](./windows#two-ways-to-keep-a-window-current)); an alias could not deliver that, because `Window::blocks` is an inherent method and stays callable however carefully the handle types are hidden. The imperative layer is one deliberate `into_core()` away when you mean it.

The crate also re-exports Purview's non-generic types (`Projection`, `Block`, `Field`, `Severity`, `ActionError`, `Outcome`, `NoArgs`, `on_ui`), none of which clash with gpui. `purview_gpui::prelude::*` is all of the above in one line:

```rust
use gpui::*;
use purview_gpui::prelude::*;
```

## `cx.purview()`

`PurviewAppExt` reads the installed handle back out of the global. Because `Context<V>` derefs to `App`, it works inside any view or handler — so a window can open another without anyone threading a handle through constructors:

```rust
use purview_gpui::PurviewAppExt;

// Inside a cx.listener, or any handler with &mut App:
let detail = cx.purview().open("Detail");
detail.set_projection(Projection::new().summary("Opened on demand"));

// Non-panicking variant when a bridge may not be installed:
if let Some(app) = cx.try_purview() { /* … */ }

// The served address, from anywhere. `None` for stdio, or if no bridge was
// installed — from here the transport is genuinely unknown, which is why this
// one is an Option and `BoundBridge::local_addr()` is not.
if let Some(addr) = cx.purview_addr() {
    // Render it, or put "copy the connect command" behind a button.
}
```

At setup you already know the transport, so take the address from `BoundBridge::local_addr()` instead. See [Where the client connects](./serving#where-the-client-connects) for what to do with it.
