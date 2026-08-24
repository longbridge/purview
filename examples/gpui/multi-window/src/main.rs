//! Several windows projected at once — the case purview is actually built for.
//!
//! A library window lists documents; opening one creates **both** a real gpui
//! window and its own projected purview window, with its own tools named
//! `{winId}__…`. Closing it removes both. So the agent's tool list grows and
//! shrinks as the workspace does, and `app://windows` describes every open
//! document, not just one.
//!
//! What it covers:
//!
//! - **Windows created at runtime**, each with its own [`Project`] impl and its
//!   own actions;
//! - **[`PurviewAppExt`]** — `cx.purview()` reaches the bridge from inside a
//!   view, so a window can open another without anyone threading a handle
//!   through constructors;
//! - **Teardown**: [`PvWindow::attach`] retires the projection when the real
//!   window goes away, so the only teardown left here is the library's own
//!   bookkeeping;
//! - **Optimistic concurrency, for free**: every tool call may carry
//!   `expectedVersion`, and purview rejects a stale one with `stale_state`
//!   *before* the handler runs. There is no code for it here — that is the
//!   point. Two agents editing the same document cannot silently clobber each
//!   other.

use gpui::*;
use gpui_component::{
    Root,
    button::{Button, ButtonVariants as _},
    h_flex, v_flex,
};
use purview_gpui::prelude::*;
use schemars::JsonSchema;
use serde::Deserialize;

/// Every example binds this same address, so one MCP client config reaches
/// whichever one is running. Pass port 0 instead and the OS picks a free one;
/// `local_addr()` is then what to print.
const MCP_ADDR: &str = "127.0.0.1:8931";

/// Arguments for the library's `open` tool.
#[derive(Deserialize, JsonSchema)]
struct Open {
    /// Title of the document to open.
    title: String,
}

/// Arguments for a document's `append` tool.
#[derive(Deserialize, JsonSchema)]
struct Append {
    /// Line of text to add.
    line: String,
}

/// One open document. Nothing projected is stored here — the window's whole
/// description is derived from these two fields.
struct Doc {
    title: String,
    lines: Vec<String>,
}

impl Render for Doc {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        v_flex()
            .gap_1()
            .p_4()
            .size_full()
            .child(format!("# {}", self.title))
            .children(self.lines.clone())
            .child(
                Button::new("add")
                    .primary()
                    .label("+ line")
                    .on_click(cx.listener(|this, _, _, cx| {
                        let n = this.lines.len() + 1;
                        this.lines.push(format!("line {n}"));
                        cx.notify();
                    })),
            )
    }
}

impl Project for Doc {
    fn project(&self, _cx: &App) -> Projection {
        Projection::new()
            .summary(format!("{} — {} line(s)", self.title, self.lines.len()))
            .block(Block::text(if self.lines.is_empty() {
                "(empty)".to_string()
            } else {
                self.lines.join("\n")
            }))
    }
}

/// The library window: the one window that exists at startup.
struct Library {
    /// Ids of the document windows currently open.
    open: Vec<String>,
}

impl Render for Library {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        v_flex()
            .gap_2()
            .p_4()
            .size_full()
            .child(format!("{} document(s) open", self.open.len()))
            .children(self.open.clone())
            .child(
                h_flex().gap_2().child(
                    Button::new("new")
                        .primary()
                        .label("open a document")
                        .on_click(cx.listener(|this, _, _, cx| {
                            let title = format!("Doc {}", this.open.len() + 1);
                            open_document(title, this, cx);
                        })),
                ),
            )
    }
}

impl Project for Library {
    fn project(&self, _cx: &App) -> Projection {
        Projection::new()
            .summary("Open documents; each gets its own projected window")
            .block(Block::list(self.open.clone()))
    }
}

/// Create a real window *and* its projected counterpart, wiring the document's
/// own tools. Both the button and the library's `open` tool go through here.
///
/// It takes `&mut Library` rather than an `Entity<Library>` because both
/// callers are already inside that entity's lease — a `cx.listener` and an
/// `on_entity` handler both hand you `&mut Library`. Calling `entity.update()`
/// again from there is a double lease, which gpui aborts the process over.
fn open_document(title: String, lib: &mut Library, cx: &mut Context<Library>) {
    // A projected window for this document, obtained through `cx.purview()` —
    // no app handle had to be threaded into the view.
    let win = cx.purview().open(title.clone());
    // For the bookkeeping hook below, which runs long after this call returns.
    let library = cx.entity();

    let options = WindowOptions {
        window_bounds: Some(WindowBounds::centered(size(px(300.), px(240.)), cx)),
        ..Default::default()
    };
    let doc_win = win.clone();
    let opened = cx.open_window(options, move |window, cx| {
        let doc = cx.new(|_| Doc {
            title: title.clone(),
            lines: Vec::new(),
        });

        // Tools scoped to this document window.
        doc_win
            .actions()
            .add("append", "Append a line")
            .description("Add one line to this document.")
            .params::<Append>()
            .on(on_entity_with(&doc, |p: Append, this, cx| {
                let line = p.line.trim().to_string();
                if line.is_empty() {
                    return Err(ActionError::field("line", "must not be empty"));
                }
                this.lines.push(line);
                cx.notify();
                Ok(Outcome::message(format!("{} line(s)", this.lines.len())))
            }));

        doc_win
            .actions()
            .add("clear", "Clear the document")
            .description("Remove every line.")
            .destructive()
            .on(on_entity(&doc, |this, cx| {
                this.lines.clear();
                cx.notify();
                Ok(Outcome::message("cleared"))
            }));

        // Title, projection and teardown in one call: when this window closes,
        // the document stops being projected and its tools leave `tools/list`.
        doc_win.attach(&doc, window, cx);

        // The library's own list is not purview's business, so it keeps its own
        // hook. Watch the *window*, not the view: action handlers hold clones of
        // the entity, so a `Doc` routinely outlives the window showing it.
        let handle = window.window_handle();
        let win_id = doc_win.id().to_string();
        cx.on_window_closed(move |cx| {
            if cx.windows().contains(&handle) {
                return;
            }
            // Inert once the list no longer holds this id, so letting the
            // subscription outlive the window costs nothing.
            library.update(cx, |l, cx| {
                l.open.retain(|id| *id != win_id);
                cx.notify();
            });
        })
        .detach();

        cx.new(|cx| Root::new(doc, window, cx))
    });

    match opened {
        // Straight through the lease we already hold, no second `update`.
        Ok(_) => {
            lib.open.push(win.id().to_string());
            cx.notify();
        }
        Err(_) => win.close(), // real window failed: retire the projection too
    }
}

fn register_library_actions(win: &PvWindow, lib: &Entity<Library>) {
    win.actions()
        .add("open", "Open a document")
        .description("Create a new document window with its own tools.")
        .params::<Open>()
        .on(on_entity_with(lib, |p: Open, this, cx| {
            let title = p.title.trim().to_string();
            if title.is_empty() {
                return Err(ActionError::field("title", "must not be empty"));
            }
            // `openedWindowIds` is filled by purview automatically, so the agent
            // learns the new window's id from this very call's result.
            open_document(title, this, cx);
            Ok(Outcome::message(format!(
                "{} document(s) open",
                this.open.len()
            )))
        }));
}

fn main() {
    Application::new()
        .with_assets(gpui_component_assets::Assets)
        .run(|cx: &mut App| {
            gpui_component::init(cx);

            let bound = Bridge::new()
                .instructions_append(
                    "A document workspace. The library window opens documents; each becomes its \
                     own window with its own append/clear tools. Read app://windows to see every \
                     open document and which windows are operable.",
                )
                .http()
                .bind(MCP_ADDR)
                .expect("bind the MCP port");
            // Every example binds the same address, so one client config
            // reaches whichever one is running.
            println!("MCP endpoint: http://{}", bound.local_addr());
            let papp = bound.install(cx);

            let win = papp.open("Library");

            let options = WindowOptions {
                window_bounds: Some(WindowBounds::centered(size(px(320.), px(240.)), cx)),
                ..Default::default()
            };
            cx.open_window(options, move |window, cx| {
                let lib = cx.new(|_| Library { open: Vec::new() });

                register_library_actions(&win, &lib);
                win.attach(&lib, window, cx);

                cx.new(|cx| Root::new(lib, window, cx))
            })
            .expect("failed to open window");
        });
}
