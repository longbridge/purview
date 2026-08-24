# What Purview is

Purview implements the [MCP GUI Bridge Protocol v0.1.0](/spec/). It sits between your real GUI and an MCP client, serving a **projection** of your application: a set of windows, each carrying semantic blocks (fields, tables, lists, notices, media…) and actions.

You never build protocol messages. You describe windows and keep them current; the library serves them.

## Why "Purview"

A *purview* is the range of what someone is allowed to see and to decide — as in "within the purview of". That is precisely what a projection is: the agent's purview over your application. What you put in it, the agent can read; the actions you expose, the agent may invoke. Everything else is not hidden behind a permission check — it never reaches the wire at all.

The word also carries `view` inside it, which is the other half of the story: what the agent holds is a *view* of your GUI, never the GUI itself. It cannot click your buttons or reach past the projection into your widgets; it can only ask, through an action you defined, for something to happen.

## The three ideas

**Framework-agnostic core.** The `purview` crate links no GUI toolkit. It reaches your main thread through one closure you register at startup.

**Semantic, not pixels.** An agent reads structured blocks — labelled fields, typed rows — not a screenshot it has to interpret.

**The library owns the protocol.** Dynamic `tools/list`, modal chains, optimistic concurrency, redaction, notifications: all derived from the projection you maintain.

## Which crate do I use?

| Crate | Use when |
| --- | --- |
| `purview` | Always. It is the core: projection, protocol, server. |
| `purview-gpui` | Your UI is [gpui](https://www.gpui.rs/). It removes the thread-marshaling boilerplate — see [Using purview-gpui](./gpui-setup). |

::: tip On gpui, know where you are heading
The shape you want is a [`Project`](./gpui-setup#describing-a-window) impl plus one `attach` call. The pages before that one are the vocabulary — blocks, actions, errors — and worth reading first; just read their block-handle snippets as the *other* of [two ways to keep a window current](./windows#two-ways-to-keep-a-window-current), and not the one you will write.
:::

## Mental model

Two flows, and keeping them separate is the single most important habit:

**Read side (GUI → library).** The projection follows your state: describe the window from it where your host signals a change, or push values through the block handles where it does not. *This is the only place blocks change.*

**Write side (agent → GUI).** Each action becomes an MCP tool. Its handler triggers real business logic or GUI operations; it does **not** edit the projection directly — the change flows back through the read side.

::: tip Why it matters
If a handler wrote to the projection directly, an agent-driven change and a human-driven change would take different paths and eventually disagree. Keep one path: on gpui, make the projection a function of your state ([`Project`](./gpui-setup#describing-a-window)) and both changes end at the same `cx.notify()`; elsewhere, funnel every mutation through a single `sync()` method.
:::

## What you hold

| Handle | From | For |
| --- | --- | --- |
| `AppHandle<Cx>` | `build()` | Opening windows; reading the snapshot |
| `Window<Cx>` | `app.open(title)` | Describing the window, registering actions, modals, close |
| Block handles | `win.blocks().fields(..)` etc. | Updating one block later — only if you patch instead of describing |

The first two you always hold. The third you hold only where nothing can tell you that state changed; where something can, a window is described in one call and there is no per-block handle at all.

All of them are cheap to clone, `Send + Sync`, and hold a weak reference to the shared core — so you can store them in GUI components and call them from any thread. Once the core is dropped, their operations become safe no-ops.
