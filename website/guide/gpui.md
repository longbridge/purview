# Why purview-gpui

The core crate links no toolkit, so binding it to gpui means writing the same block of glue in every app. `purview-gpui` is that block, written once.

## The problem it solves

gpui's `App` and `AsyncApp` are `!Send`: they may only be touched on the main thread. The MCP server runs on a background thread. So a handler that wants `&mut App` needs a `Send` path from that thread back to the main one — and gpui offers no public, channel-free way to post a closure there.

By hand, that is five moving parts:

1. **A typed `Send` channel** carrying `Box<dyn FnOnce(&mut App) + Send>`.
2. **A poster closure** handed to `GuiBridge::builder`, moving the sender onto the MCP thread.
3. **Build and spawn** the bridge and its background server.
4. **A drain loop** on the main thread, applying each posted closure via `cx.update`.
5. **Keeping `RunningBridge` alive** past the end of setup — the trap from [Serving](./serving#the-one-lifetime-trap).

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
`gpui` must resolve to a **single** copy in the graph. If you also use `gpui-component`, keep it on a release pinning the same gpui, or the `App` types will not unify and the errors will be cryptic. Check with `cargo tree -i gpui`.
:::
