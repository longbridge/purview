# Purview

Expose a multi-window desktop GUI to AI agents over MCP: an agent reads every
window's structured state and operates the ones it is allowed to — while your
users keep clicking buttons, in sync, on the same projection.

**[Documentation](https://longbridge.github.io/purview/)** ·
[Guide](https://longbridge.github.io/purview/guide/) ·
[Protocol specification](https://longbridge.github.io/purview/spec/)

The site publishes from [`website/`](website) once GitHub Pages is enabled
(Settings → Pages → Source: GitHub Actions); until then, read the sources there
or run `cd website && npm run dev`.

## Layout

| Path | What |
| --- | --- |
| [`purview/`](Purview) | The core crate. Framework-agnostic: it links no GUI toolkit. |
| [`purview-gpui/`](purview-gpui) | [gpui](https://www.gpui.rs/) integration — one-call setup, entity handlers, `Cx = App` aliases. |
| [`examples/`](examples) | Runnable gpui examples, in their own workspace. |
| [`website/`](website) | The VitePress documentation site (en / zh-CN / zh-HK). |
| [`docs/code-style.md`](docs/code-style.md) | Conventions for this codebase. |

## Quick look

```rust
// A counter a human and an agent can both drive. The projection is a function
// of the view's state, so the two can never disagree.
impl Project for Counter {
    fn project(&self, _cx: &App) -> Projection {
        Projection::new().block(Block::fields([("Count", self.count)]))
    }
}

let papp = Bridge::new()
    .instructions_append("A counter. Use increment/decrement.")
    .http()
    .bind("127.0.0.1:8931")
    .expect("bind the MCP port")
    .install(cx);

let win = papp.open("Counter");

win.actions().add("increment", "Increment").on(on_entity(&counter, |c, cx| {
    c.bump(1, cx);            // bump() ends in cx.notify(), which redescribes
    Ok(Outcome::message(format!("count = {}", c.count)))
}));

// Title, projection and teardown, tied to the real window in one call.
win.attach(&counter, window, cx);
```

## Development

```sh
cargo build --workspace        # purview + purview-gpui
cargo test -p purview
(cd examples && cargo build)   # the examples workspace (pulls in gpui)
(cd website && npm run dev)    # the docs site
```

Examples and the website live in separate workspaces so that building or
testing Purview itself never compiles a GUI toolkit.
