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
//! - **Windows created at runtime**, each with its own blocks and actions;
//! - **[`PurviewAppExt`]** — `cx.purview()` reaches the bridge from inside a
//!   view, so a window can open another without anyone threading an `AppHandle`
//!   through constructors;
//! - **Teardown**: [`PvWindow::close`] retires the projection when the real
//!   window goes away, keeping the two in step;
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
use purview_gpui::{
    ActionError, Bridge, Outcome, PurviewAppExt, PvList, PvText, PvWindow, on_entity,
    on_entity_with,
};
use schemars::JsonSchema;
use serde::Deserialize;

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

/// One open document: a real entity plus the projected window mirroring it.
struct Doc {
    title: String,
    lines: Vec<String>,
    win: PvWindow,
    body: PvText,
}

impl Doc {
    fn sync(&self) {
        self.body.set(if self.lines.is_empty() {
            "(empty)".to_string()
        } else {
            self.lines.join("\n")
        });
        self.win
            .set_summary(format!("{} — {} line(s)", self.title, self.lines.len()));
    }

    fn mutate(&mut self, cx: &mut Context<Self>, f: impl FnOnce(&mut Self)) {
        f(self);
        self.sync();
        cx.notify();
    }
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
                        this.mutate(cx, move |s| s.lines.push(format!("line {n}")))
                    })),
            )
    }
}

/// The library window: the one window that exists at startup.
struct Library {
    /// Titles of documents currently open.
    open: Vec<String>,
    list: PvList,
}

impl Library {
    fn sync(&self) {
        self.list.clear_items();
        for t in &self.open {
            self.list.push(t.clone());
        }
    }

    fn mutate(&mut self, cx: &mut Context<Self>, f: impl FnOnce(&mut Self)) {
        f(self);
        self.sync();
        cx.notify();
    }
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

/// Create a real window *and* its projected counterpart, wiring the document's
/// own tools. Both the button and the library's `open` tool go through here.
///
/// It takes `&mut Library` rather than an `Entity<Library>` because both
/// callers are already inside that entity's lease — a `cx.listener` and an
/// `on_entity` handler both hand you `&mut Library`. Calling `entity.update()`
/// again from there is a double lease, which gpui aborts the process over.
fn open_document(title: String, lib: &mut Library, cx: &mut Context<Library>) {
    // A projected window for this document, obtained through `cx.purview()` —
    // no `AppHandle` had to be threaded into the view.
    let win = cx.purview().open(title.clone());
    let body = win.blocks().text("(empty)");
    // For the teardown hook below, which runs long after this call returns.
    let library = cx.entity();

    let options = WindowOptions {
        window_bounds: Some(WindowBounds::centered(size(px(300.), px(240.)), cx)),
        ..Default::default()
    };
    let doc_win = win.clone();
    let retire = win.clone();
    let opened = cx.open_window(options, move |window, cx| {
        window.set_window_title(&title);
        let doc = cx.new(|_| Doc {
            title: title.clone(),
            lines: Vec::new(),
            win: doc_win,
            body,
        });
        doc.read(cx).sync();

        // Tools scoped to this document window.
        doc.read(cx)
            .win
            .actions()
            .add("append", "Append a line")
            .description("Add one line to this document.")
            .params::<Append>()
            .on(on_entity_with(&doc, |p: Append, this, cx| {
                let line = p.line.trim().to_string();
                if line.is_empty() {
                    return Err(ActionError::field("line", "must not be empty"));
                }
                this.mutate(cx, |s| s.lines.push(line));
                Ok(Outcome::message(format!("{} line(s)", this.lines.len())))
            }));

        doc.read(cx)
            .win
            .actions()
            .add("clear", "Clear the document")
            .description("Remove every line.")
            .destructive()
            .on(on_entity(&doc, |this, cx| {
                this.mutate(cx, |s| s.lines.clear());
                Ok::<_, ActionError>(Outcome::message("cleared"))
            }));

        let root = cx.new(|cx| Root::new(doc, window, cx));

        // Teardown: when the real window goes away its root view is released, and
        // that is the signal to retire the projection with it — otherwise the
        // agent keeps being offered this document's tools forever.
        //
        // The `Root` is what we watch, not the `Doc`: purview's action handlers
        // hold clones of `Entity<Doc>`, so the document entity outlives its
        // window and observing *it* would never fire. Worse, the tools would
        // still "work", quietly editing a document nobody can see.
        cx.observe_release(&root, move |_, cx| {
            retire.close();
            library.update(cx, |l, cx| {
                l.mutate(cx, |s| s.open.retain(|id| id.as_str() != retire.id()))
            });
        })
        .detach();

        root
    });

    match opened {
        // Straight through the lease we already hold, no second `update`.
        Ok(_) => lib.mutate(cx, |s| s.open.push(win.id().to_string())),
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

            let papp = Bridge::new()
                .instructions_append(
                    "A document workspace. The library window opens documents; each becomes its \
                     own window with its own append/clear tools. Read app://windows to see every \
                     open document and which windows are operable.",
                )
                .http()
                .bind("127.0.0.1:8935")
                .expect("bind the MCP port")
                .install(cx);

            let win = papp.open("Library");
            win.set_summary("Open documents; each gets its own projected window");
            let list = win.blocks().list(Vec::<String>::new());

            let options = WindowOptions {
                window_bounds: Some(WindowBounds::centered(size(px(320.), px(240.)), cx)),
                ..Default::default()
            };
            cx.open_window(options, move |window, cx| {
                window.set_window_title("Library");
                let lib = cx.new(|_| Library {
                    open: Vec::new(),
                    list,
                });

                register_library_actions(&win, &lib);

                cx.new(|cx| Root::new(lib, window, cx))
            })
            .expect("failed to open window");
        });
}
