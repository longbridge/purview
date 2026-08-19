//! A todo list driven from both sides: a human clicks buttons, an agent calls
//! MCP tools, and a purview `table` block keeps them in sync.
//!
//! Where `gpui/counter` shows the smallest possible bridge, this example covers
//! the parts a real app needs:
//!
//! - a **`table` block** mirroring a collection (rebuilt through one
//!   [`Todos::sync`], so the projection can never drift from the real state);
//! - **parameterized actions** — `.params::<T>()` turns a `JsonSchema` type
//!   into the tool's `inputSchema`, `.returns::<R>()` into its `outputSchema`,
//!   and [`on_entity_with`] hands the deserialized value to the handler;
//! - **field-level validation** via [`ActionError::field`], which the agent
//!   sees as a structured error rather than a string;
//! - **dynamic availability** — [`PvAction::set_available`] hides `clear_done`
//!   from `tools/list` when nothing is done, so the agent only ever sees tools
//!   it can actually use.

use gpui::*;
use gpui_component::{
    Root,
    button::{Button, ButtonVariants as _},
    h_flex, v_flex,
};
use purview_gpui::{
    ActionError, Bridge, Outcome, PvAction, PvTable, PvWindow, on_entity, on_entity_with,
};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

/// Parameters for the `add` tool. `JsonSchema` generates the `inputSchema` the
/// agent reads; `Deserialize` decodes the incoming arguments.
#[derive(Deserialize, JsonSchema)]
struct Add {
    /// What to do.
    text: String,
}

/// Parameters for `toggle` / `remove`: which row to act on.
#[derive(Deserialize, JsonSchema)]
struct ByIndex {
    /// 1-based row number as shown in the table.
    index: usize,
}

/// The structured result the tools return (`outputSchema` via `.returns()`), so
/// the agent gets machine-readable state back, not just prose.
#[derive(Serialize, JsonSchema)]
struct Stats {
    total: usize,
    done: usize,
}

struct Todo {
    text: String,
    done: bool,
}

/// The gpui view. It owns the real list plus the handles that mirror it: the
/// `table` block and the `clear_done` action (whose availability tracks state).
struct Todos {
    items: Vec<Todo>,
    table: PvTable,
    clear_done: Option<PvAction>,
}

impl Todos {
    /// Push the whole list into the projection. Every mutation funnels through
    /// here, so the mirrored table and the real state cannot diverge.
    fn sync(&self) {
        self.table.clear_rows();
        for (i, t) in self.items.iter().enumerate() {
            self.table.push_row([
                (i + 1).to_string(),
                t.text.clone(),
                if t.done { "done" } else { "open" }.to_string(),
            ]);
        }
        // Only offer `clear_done` when it would do something.
        if let Some(action) = &self.clear_done {
            action.set_available(self.items.iter().any(|t| t.done));
        }
    }

    fn stats(&self) -> Stats {
        Stats {
            total: self.items.len(),
            done: self.items.iter().filter(|t| t.done).count(),
        }
    }

    /// Apply a mutation, then sync the projection and repaint — the one path
    /// both buttons and agent actions take.
    fn mutate(&mut self, cx: &mut Context<Self>, f: impl FnOnce(&mut Self)) {
        f(self);
        self.sync();
        cx.notify();
    }

    /// Resolve a 1-based index from the agent into a real slot, reporting a
    /// field-level error the agent can act on.
    fn slot(&self, index: usize) -> Result<usize, ActionError> {
        if index == 0 || index > self.items.len() {
            return Err(ActionError::field(
                "index",
                format!("must be between 1 and {}", self.items.len()),
            ));
        }
        Ok(index - 1)
    }
}

impl Render for Todos {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let rows: Vec<_> = self
            .items
            .iter()
            .enumerate()
            .map(|(i, t)| {
                let label = if t.done {
                    format!("[x] {}", t.text)
                } else {
                    format!("[ ] {}", t.text)
                };
                h_flex()
                    .gap_2()
                    .child(
                        Button::new(("toggle", i))
                            .label(label)
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.mutate(cx, |s| s.items[i].done = !s.items[i].done)
                            })),
                    )
                    .child(Button::new(("remove", i)).label("x").on_click(cx.listener(
                        move |this, _, _, cx| {
                            this.mutate(cx, |s| {
                                s.items.remove(i);
                            })
                        },
                    )))
            })
            .collect();

        v_flex()
            .gap_2()
            .p_4()
            .size_full()
            .child(format!(
                "{} open / {} total",
                self.items.len() - self.stats().done,
                self.items.len()
            ))
            .children(rows)
            .child(
                Button::new("add")
                    .primary()
                    .label("+ sample task")
                    .on_click(cx.listener(|this, _, _, cx| {
                        let n = this.items.len() + 1;
                        this.mutate(cx, move |s| {
                            s.items.push(Todo {
                                text: format!("task {n}"),
                                done: false,
                            })
                        })
                    })),
            )
    }
}

/// Register the agent-facing tools. Each becomes `{winId}__{name}`.
///
/// Note the two handler shapes: [`on_entity_with`] for tools that take
/// arguments (the `P` type drives the schema) and [`on_entity`] for those that
/// do not.
fn register_actions(win: &PvWindow, todos: &Entity<Todos>, cx: &mut App) {
    win.actions()
        .add("add", "Add a todo")
        .description("Append a new open item to the list.")
        .params::<Add>()
        .returns::<Stats>()
        .on(on_entity_with(todos, |p: Add, this, cx| {
            let text = p.text.trim().to_string();
            if text.is_empty() {
                return Err(ActionError::field("text", "must not be empty"));
            }
            this.mutate(cx, |s| s.items.push(Todo { text, done: false }));
            Ok(Outcome::message("added").with(this.stats()))
        }));

    win.actions()
        .add("toggle", "Toggle a todo")
        .description("Flip one item between open and done.")
        .params::<ByIndex>()
        .returns::<Stats>()
        .on(on_entity_with(todos, |p: ByIndex, this, cx| {
            let i = this.slot(p.index)?;
            this.mutate(cx, |s| s.items[i].done = !s.items[i].done);
            Ok(Outcome::message("toggled").with(this.stats()))
        }));

    win.actions()
        .add("remove", "Remove a todo")
        .description("Delete one item by its row number.")
        .destructive()
        .params::<ByIndex>()
        .returns::<Stats>()
        .on(on_entity_with(todos, |p: ByIndex, this, cx| {
            let i = this.slot(p.index)?;
            this.mutate(cx, |s| {
                s.items.remove(i);
            });
            Ok(Outcome::message("removed").with(this.stats()))
        }));

    // Parameterless, and hidden from `tools/list` until something is done.
    let clear = win
        .actions()
        .add("clear_done", "Clear completed")
        .description("Drop every item already marked done.")
        .destructive()
        .returns::<Stats>()
        .available(false)
        .on(on_entity(todos, |this, cx| {
            this.mutate(cx, |s| s.items.retain(|t| !t.done));
            Ok(Outcome::message("cleared").with(this.stats()))
        }));

    // Hand the handle to the view so `sync` can keep its availability current.
    todos.update(cx, |this, _| this.clear_done = Some(clear));
}

fn main() {
    Application::new()
        .with_assets(gpui_component_assets::Assets)
        .run(|cx: &mut App| {
            gpui_component::init(cx);

            let papp = Bridge::new()
                .instructions_append(
                    "A todo list. Read app://windows for the current rows, then use \
                     add/toggle/remove/clear_done. Row numbers in the table are 1-based.",
                )
                .http()
                .bind("127.0.0.1:8932")
                .expect("bind the MCP port")
                .install(cx);

            let win = papp.open("Todos");
            win.set_summary("A todo list you can drive from the UI or an agent");
            let table = win
                .blocks()
                .table(["#", "Task", "State"], Vec::<Vec<String>>::new());

            let options = WindowOptions {
                window_bounds: Some(WindowBounds::centered(size(px(360.), px(320.)), cx)),
                ..Default::default()
            };
            cx.open_window(options, move |window, cx| {
                window.set_window_title("Todos");
                let todos = cx.new(|_| Todos {
                    items: Vec::new(),
                    table,
                    clear_done: None,
                });

                register_actions(&win, &todos, cx);

                cx.new(|cx| Root::new(todos, window, cx))
            })
            .expect("failed to open window");
        });
}
