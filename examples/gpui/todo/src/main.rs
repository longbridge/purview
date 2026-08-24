//! A todo list driven from both sides: a human clicks buttons, an agent calls
//! MCP tools, and one [`Project`] impl describes the result to the agent.
//!
//! Where `gpui/counter` shows the smallest possible bridge, this example covers
//! the parts a real app needs:
//!
//! - a **`table` block** mirroring a collection — described from `items` on
//!   every notify, so the projection cannot drift from the real state;
//! - **parameterized actions** — `.params::<T>()` turns a `JsonSchema` type
//!   into the tool's `inputSchema`, `.returns::<R>()` into its `outputSchema`,
//!   and [`on_entity_with`] hands the deserialized value to the handler;
//! - **field-level validation** via [`ActionError::field`], which the agent
//!   sees as a structured error rather than a string;
//! - **dynamic availability** — [`Projection::enable`] keeps `clear_done` out
//!   of `tools/list` until something is done, so the agent is only ever offered
//!   tools it can actually use. Note what that costs: one line in `project`,
//!   and no handle kept on the view for it.
//!
//! The list itself is `ListItem` + `Checkbox` rather than hand-drawn `[x]`
//! markers, and the new-task box is a real input — a person can add any task
//! the agent's `add` tool could.

use gpui::*;
use gpui_component::{
    Disableable as _, IconName, Root, Sizable as _,
    button::{Button, ButtonVariants as _},
    checkbox::Checkbox,
    h_flex,
    input::{Input, InputEvent, InputState},
    list::ListItem,
    v_flex,
};
use purview_gpui::prelude::*;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

/// Every example binds this same address, so one MCP client config reaches
/// whichever one is running. Pass port 0 instead and the OS picks a free one;
/// `local_addr()` is then what to print.
const MCP_ADDR: &str = "127.0.0.1:8931";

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

/// The gpui view. It owns the real list and the draft box — that is all. What
/// the agent sees is derived from them below, not stored alongside them.
struct Todos {
    items: Vec<Todo>,
    /// The new-task box. Its contents are a draft, not list state.
    draft: Entity<InputState>,
    /// Dropping these would stop Enter adding and the button greying out.
    _subs: Vec<Subscription>,
}

impl Todos {
    fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let draft = cx.new(|cx| InputState::new(window, cx).placeholder("What to do"));
        let subs =
            vec![
                cx.subscribe_in(&draft, window, |this, _, event: &InputEvent, window, cx| {
                    match event {
                        // Enter is the fast path; the button below does the same thing.
                        InputEvent::PressEnter { .. } => this.add_draft(window, cx),
                        // Re-render so the add button's disabled state tracks the box,
                        // which is why an empty box needs no error message.
                        InputEvent::Change => cx.notify(),
                        _ => {}
                    }
                }),
            ];

        Self {
            items: Vec::new(),
            draft,
            _subs: subs,
        }
    }

    /// Add whatever is in the box, then clear it.
    fn add_draft(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let text = self.draft.read(cx).value().trim().to_string();
        if text.is_empty() {
            return;
        }
        self.items.push(Todo { text, done: false });
        cx.notify();
        self.draft
            .update(cx, |state, cx| state.set_value("", window, cx));
    }

    fn stats(&self) -> Stats {
        Stats {
            total: self.items.len(),
            done: self.items.iter().filter(|t| t.done).count(),
        }
    }

    fn any_done(&self) -> bool {
        self.items.iter().any(|t| t.done)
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
        let stats = self.stats();
        let can_add = !self.draft.read(cx).value().trim().is_empty();

        let rows: Vec<_> = self
            .items
            .iter()
            .enumerate()
            .map(|(i, t)| {
                // The remove button is built inside `suffix`, which is a `Fn` and
                // may run on every render, so it takes the entity and makes a
                // fresh handler each time rather than moving one in.
                let entity = cx.entity();
                ListItem::new(("todo", i))
                    .child(
                        Checkbox::new(("done", i))
                            .checked(t.done)
                            .label(t.text.clone())
                            .on_click(cx.listener(move |this, _: &bool, _, cx| {
                                this.items[i].done = !this.items[i].done;
                                cx.notify();
                            })),
                    )
                    .suffix(move |_, _| {
                        let entity = entity.clone();
                        Button::new(("remove", i))
                            .icon(IconName::Close)
                            .ghost()
                            .xsmall()
                            .on_click(move |_, _, cx| {
                                entity.update(cx, |this, cx| {
                                    this.items.remove(i);
                                    cx.notify();
                                });
                            })
                    })
            })
            .collect();

        v_flex()
            .gap_2()
            .p_4()
            .size_full()
            .child(format!(
                "{} open / {} total",
                stats.total - stats.done,
                stats.total
            ))
            .children(rows)
            .child(
                h_flex()
                    .gap_2()
                    .child(div().flex_1().child(Input::new(&self.draft)))
                    // Disabled on an empty box, so there is nothing to explain
                    // when a click does nothing.
                    .child(
                        Button::new("add")
                            .primary()
                            .label("add")
                            .disabled(!can_add)
                            .on_click(
                                cx.listener(|this, _, window, cx| this.add_draft(window, cx)),
                            ),
                    ),
            )
    }
}

/// The same list, described for an agent. Rows are rebuilt from `items` every
/// time, so there is no second copy to fall behind — and `enable` keeps
/// `clear_done` out of `tools/list` while it would do nothing.
impl Project for Todos {
    fn project(&self, _cx: &App) -> Projection {
        let stats = self.stats();
        Projection::new()
            .summary(format!(
                "{} open / {} total",
                stats.total - stats.done,
                stats.total
            ))
            .block(Block::table(
                ["#", "Task", "State"],
                self.items.iter().enumerate().map(|(i, t)| {
                    [
                        (i + 1).to_string(),
                        t.text.clone(),
                        if t.done { "done" } else { "open" }.to_string(),
                    ]
                }),
            ))
            .enable("clear_done", self.any_done())
    }
}

/// Register the agent-facing tools. Each becomes `{winId}__{name}`.
///
/// Note the two handler shapes: [`on_entity_with`] for tools that take
/// arguments (the `P` type drives the schema) and [`on_entity`] for those that
/// do not.
fn register_actions(win: &PvWindow, todos: &Entity<Todos>) {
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
            this.items.push(Todo { text, done: false });
            cx.notify();
            Ok(Outcome::message("added").with(this.stats()))
        }));

    win.actions()
        .add("toggle", "Toggle a todo")
        .description("Flip one item between open and done.")
        .params::<ByIndex>()
        .returns::<Stats>()
        .on(on_entity_with(todos, |p: ByIndex, this, cx| {
            let i = this.slot(p.index)?;
            this.items[i].done = !this.items[i].done;
            cx.notify();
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
            this.items.remove(i);
            cx.notify();
            Ok(Outcome::message("removed").with(this.stats()))
        }));

    // Parameterless, and hidden from `tools/list` by `project` until something
    // is done — no handle kept anywhere to make that happen.
    win.actions()
        .add("clear_done", "Clear completed")
        .description("Drop every item already marked done.")
        .destructive()
        .returns::<Stats>()
        .on(on_entity(todos, |this, cx| {
            this.items.retain(|t| !t.done);
            cx.notify();
            Ok(Outcome::message("cleared").with(this.stats()))
        }));
}

fn main() {
    Application::new()
        .with_assets(gpui_component_assets::Assets)
        .run(|cx: &mut App| {
            gpui_component::init(cx);

            let bound = Bridge::new()
                .instructions_append(
                    "A todo list. Read app://windows for the current rows, then use \
                     add/toggle/remove/clear_done. Row numbers in the table are 1-based.",
                )
                .http()
                .bind(MCP_ADDR)
                .expect("bind the MCP port");
            // Every example binds the same address, so one client config
            // reaches whichever one is running.
            println!("MCP endpoint: http://{}", bound.local_addr());
            let papp = bound.install(cx);

            let win = papp.open("Todos");

            let options = WindowOptions {
                window_bounds: Some(WindowBounds::centered(size(px(360.), px(320.)), cx)),
                ..Default::default()
            };
            cx.open_window(options, move |window, cx| {
                let todos = cx.new(|cx| Todos::new(window, cx));

                // Actions first: the first projection switches `clear_done`, and
                // a switch for an action that does not exist yet is a no-op.
                register_actions(&win, &todos);
                win.attach(&todos, window, cx);

                cx.new(|cx| Root::new(todos, window, cx))
            })
            .expect("failed to open window");
        });
}
