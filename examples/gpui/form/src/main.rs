//! A transfer form that shows purview's most protocol-specific behaviour:
//! **modal chains collapsing the operable set**.
//!
//! When `submit` opens a confirmation modal, purview recomputes
//! `operableWindowIds` and the form's own tools **disappear from `tools/list`**
//! until the modal closes. That is the bridge telling the agent "this window is
//! blocked right now" in the only way an agent reliably understands: the tools
//! are simply not offered. Nothing here implements that — the library derives
//! it from `open_app_modal`.
//!
//! The confirmation is opened on **both** sides at once: a projected modal
//! window for the agent, and a real [`Dialog`](gpui_component::dialog::Dialog)
//! for the human. Whichever side dismisses it, one method closes both, so the
//! projection can never claim a modal the user cannot see.
//!
//! The three fields are real inputs, and they are the *only* copy of the form's
//! state. A person types into them and `fill` writes into them; either way the
//! same `InputEvent::Change` notifies the view, and one [`Project`] impl
//! describes the result — so there is no second path that could disagree, and
//! the human is never less able than the agent.
//!
//! Also covered:
//!
//! - **`notice` blocks** as live validation feedback in the projection,
//!   mirrored on screen by an `Alert` — both rendered from the same `status()`;
//! - **multi-field errors** via [`ActionError::validation`], so an agent gets
//!   every problem at once instead of one at a time;
//! - **redaction** with [`Field::masked`] — the account number is described to
//!   the agent as its last four digits and never leaves in full;
//! - **[`in_window`]** — an agent-driven action arrives with no window at all,
//!   and this is how it reaches the real inputs and the real dialog;
//! - opening a projected window from inside a view with [`PurviewAppExt`].

use gpui::*;
use gpui_component::{
    Disableable as _, Root, WindowExt as _,
    alert::Alert,
    button::{Button, ButtonVariants as _},
    form::{field, v_form},
    h_flex,
    input::{Input, InputEvent, InputState, NumberInput, NumberInputEvent, StepAction},
    notification::Notification,
    v_flex,
};
use purview_gpui::prelude::*;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

/// Every example binds this same address, so one MCP client config reaches
/// whichever one is running. Pass port 0 instead and the OS picks a free one;
/// `local_addr()` is then what to print.
const MCP_ADDR: &str = "127.0.0.1:8931";

/// How far the amount's stepper buttons move per click.
const STEP: i64 = 10;

/// Arguments for `fill`. Every field is optional so an agent can patch one at a
/// time; validation happens on `submit`.
#[derive(Deserialize, JsonSchema)]
struct Fill {
    /// Who receives the money.
    recipient: Option<String>,
    /// Amount in whole dollars.
    amount: Option<i64>,
    /// Destination account number (described only as its last four digits).
    account: Option<String>,
}

/// Structured result of a submit.
#[derive(Serialize, JsonSchema)]
struct Submitted {
    recipient: String,
    amount: i64,
}

struct Form {
    /// The inputs hold the form's state — there is no shadow copy on this
    /// struct to drift out of step with what is on screen.
    recipient: Entity<InputState>,
    amount: Entity<InputState>,
    account: Entity<InputState>,
    /// The confirmation modal, while one is open. Its presence is what makes
    /// this window non-operable.
    modal: Option<PvWindow>,
    /// Dropping these would stop the projection following the inputs.
    _subs: Vec<Subscription>,
}

impl Form {
    fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let recipient =
            cx.new(|cx| InputState::new(window, cx).placeholder("Who receives the money"));
        let amount = cx.new(|cx| InputState::new(window, cx).default_value("0"));
        let account = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("Destination account number")
                // Described to the agent as its last four digits; no reason to
                // leave it in the open on screen either.
                .masked(true)
        });

        let mut subs = Vec::new();

        // The one funnel. A keystroke and a `fill` both end in `Change`, so the
        // projection follows either without a second path to keep honest.
        for input in [&recipient, &amount, &account] {
            subs.push(cx.subscribe(input, |_, _, _: &InputEvent, cx| cx.notify()));
        }

        // A `NumberInput`'s stepper buttons only report intent; applying the step
        // is the app's job.
        subs.push(cx.subscribe_in(
            &amount,
            window,
            |this, state, event: &NumberInputEvent, window, cx| {
                let NumberInputEvent::Step(step) = event;
                let delta = match step {
                    StepAction::Increment => STEP,
                    StepAction::Decrement => -STEP,
                };
                let next = (this.amount(cx) + delta).max(0);
                state.update(cx, |state, cx| {
                    state.set_value(next.to_string(), window, cx)
                });
            },
        ));

        Self {
            recipient,
            amount,
            account,
            modal: None,
            _subs: subs,
        }
    }

    fn recipient(&self, cx: &App) -> SharedString {
        self.recipient.read(cx).value()
    }

    fn account(&self, cx: &App) -> SharedString {
        self.account.read(cx).value()
    }

    /// The amount, or `0` for anything that is not a number — `problems` then
    /// reports it, rather than the input silently swallowing the keystroke.
    fn amount(&self, cx: &App) -> i64 {
        self.amount.read(cx).value().trim().parse().unwrap_or(0)
    }

    /// The form's one conclusion about itself. The `notice` block and the
    /// on-screen `Alert` both render *this*, so the agent and the person are
    /// never told different things — including "blocked", which is exactly the
    /// state in which this window's tools have left `tools/list`.
    fn status(&self, cx: &App) -> (Severity, String) {
        if self.modal.is_some() {
            return (
                Severity::Info,
                "Confirmation open — this window is not operable".into(),
            );
        }
        let problems = self.problems(cx);
        if problems.is_empty() {
            (Severity::Success, "Ready to submit".into())
        } else {
            (Severity::Error, joined(&problems))
        }
    }

    /// Every current validation problem, as `(field, message)` pairs — shared
    /// by the notice block, the on-screen `Alert`, and `submit`'s error
    /// path, so none of the three can disagree.
    fn problems(&self, cx: &App) -> Vec<(&'static str, &'static str)> {
        let mut out = Vec::new();
        if self.recipient(cx).trim().is_empty() {
            out.push(("recipient", "recipient is required"));
        }
        if self.amount(cx) <= 0 {
            out.push(("amount", "amount must be positive"));
        }
        if self.account(cx).len() < 4 {
            out.push(("account", "account must be at least 4 characters"));
        }
        out
    }

    /// Write into the inputs — what `fill` does, and what completing a transfer
    /// does to clear them.
    ///
    /// `InputState::set_value` needs a `&mut Window`, so every caller brings
    /// one: a click already holds its window, and an agent-driven action gets
    /// one from [`in_window`]. Writing emits `Change`, so the projection
    /// updates itself rather than being poked from here.
    fn write(
        &self,
        recipient: Option<String>,
        amount: Option<i64>,
        account: Option<String>,
        window: &mut Window,
        cx: &mut App,
    ) {
        let writes = [
            (&self.recipient, recipient),
            (&self.amount, amount.map(|a| a.to_string())),
            (&self.account, account),
        ];
        for (input, value) in writes {
            if let Some(value) = value {
                input.update(cx, |state, cx| state.set_value(value, window, cx));
            }
        }
    }

    /// Complete the transfer and clear the form. Reached from the dialog's OK
    /// button and from the modal's `confirm` tool — one path, so the human and
    /// the agent cannot make the two sides disagree.
    fn complete(&mut self, window: &mut Window, cx: &mut App) {
        self.close_confirmation(window, cx);
        self.write(
            Some(String::new()),
            Some(0),
            Some(String::new()),
            window,
            cx,
        );
    }

    /// Retire *both* halves of the confirmation: the projected modal (which
    /// restores the agent's operable set) and the real dialog. The only place
    /// either is closed, whichever side asked.
    fn close_confirmation(&mut self, window: &mut Window, cx: &mut App) {
        window.close_dialog(cx);
        if let Some(modal) = self.modal.take() {
            modal.close();
        }
    }
}

/// The problems as one line, for the places that show prose rather than fields.
fn joined(problems: &[(&'static str, &'static str)]) -> String {
    problems
        .iter()
        .map(|(_, message)| *message)
        .collect::<Vec<_>>()
        .join("; ")
}

/// The account number as the agent may see it — never the digits themselves.
fn masked(account: &str) -> String {
    let tail: String = account.chars().rev().take(4).collect();
    if tail.is_empty() {
        "(not set)".to_string()
    } else {
        format!("••{}", tail.chars().rev().collect::<String>())
    }
}

impl Render for Form {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let blocked = self.modal.is_some();

        v_flex()
            .gap_4()
            .p_4()
            .relative()
            .size_full()
            .child(
                v_form()
                    .child(
                        field()
                            .label("To")
                            .required(true)
                            .child(Input::new(&self.recipient)),
                    )
                    .child(
                        field()
                            .label("Amount")
                            .required(true)
                            .child(NumberInput::new(&self.amount)),
                    )
                    .child(
                        field()
                            .label("Account")
                            .required(true)
                            .description("Described to the agent as its last four digits")
                            .child(Input::new(&self.account)),
                    ),
            )
            // Literally the same conclusion the `notice` block carries.
            .child(match self.status(cx) {
                (Severity::Success, text) => Alert::success("state", text),
                (Severity::Error, text) => Alert::error("state", text),
                (_, text) => Alert::info("state", text),
            })
            .child(
                h_flex()
                    .gap_2()
                    .child(
                        Button::new("sample")
                            .label("sample")
                            .disabled(blocked)
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.write(
                                    Some("Alice".into()),
                                    Some(100),
                                    Some("12345678".into()),
                                    window,
                                    cx,
                                );
                            })),
                    )
                    // Disabled while the confirmation is up: the dialog's own
                    // overlay is what actually blocks input, but a live-looking
                    // button behind it would lie about that.
                    .child(
                        Button::new("submit")
                            .primary()
                            .label("submit")
                            .disabled(blocked)
                            .on_click(cx.listener(|this, _, window, cx| {
                                let problems = this.problems(cx);
                                if problems.is_empty() {
                                    let me = cx.entity();
                                    open_confirmation(this, me, window, cx);
                                    cx.notify();
                                } else {
                                    // The agent gets `validation_failed` from
                                    // `submit`; without this the human got
                                    // nothing at all.
                                    window.push_notification(
                                        Notification::error(joined(&problems)),
                                        cx,
                                    );
                                }
                            })),
                    ),
            )
            // `Root` owns the dialog and notification state, but its own render
            // draws only our view — placing these layers is the app's job, and
            // without them `open_dialog` / `push_notification` change state that
            // nothing ever paints.
            .children(Root::render_dialog_layer(window, cx))
            .children(Root::render_notification_layer(window, cx))
    }
}

/// The same form, described for an agent. The account is redacted here rather
/// than flagged once at setup: redaction is part of what this window *is*, so
/// it belongs in the description.
impl Project for Form {
    fn project(&self, cx: &App) -> Projection {
        let (severity, text) = self.status(cx);
        Projection::new()
            .summary("Fill in a transfer, then submit for confirmation")
            .block(Block::fields([
                Field::new("Recipient", self.recipient(cx).as_ref()),
                Field::new("Amount", format!("${}", self.amount(cx))),
                Field::masked("Account", masked(self.account(cx).as_ref())),
            ]))
            .block(Block::notice(severity, text))
    }
}

/// Register the agent-facing tools.
fn register_actions(win: &PvWindow, form: &Entity<Form>) {
    win.actions()
        .add("fill", "Fill fields")
        .description("Set any subset of the form's fields.")
        .params::<Fill>()
        .on(on_entity_with(form, |p: Fill, this, cx| {
            // Straight into the inputs the human uses; the projection follows
            // from their `Change` event, exactly as it does for typing. The
            // window comes from `in_window` — an agent-driven action has none.
            let me = cx.entity();
            in_window(&me, cx, |window, cx| {
                this.write(p.recipient, p.amount, p.account, window, cx)
            })?;
            Ok(Outcome::message("updated"))
        }));

    win.actions()
        .add("submit", "Submit transfer")
        .description("Validate and open a confirmation modal.")
        .destructive()
        .returns::<Submitted>()
        .on(on_entity(form, |this, cx| {
            // Report *all* problems at once, each tied to its field.
            let problems = this.problems(cx);
            if !problems.is_empty() {
                return Err(ActionError::validation(problems));
            }
            let result = Submitted {
                recipient: this.recipient(cx).to_string(),
                amount: this.amount(cx),
            };
            // Opening a modal is what collapses the operable set: until it is
            // closed, this window's tools vanish from `tools/list`. purview also
            // fills `openedWindowIds` automatically.
            let me = cx.entity();
            let for_dialog = me.clone();
            in_window(&me, cx, move |window, cx| {
                open_confirmation(this, for_dialog, window, cx)
            })?;
            cx.notify();
            Ok(Outcome::message("confirmation opened").with(result))
        }));
}

/// Open the confirmation on both sides at once: a projected modal window for
/// the agent, and a real dialog for the human. Both the submit button and the
/// `submit` tool go through here, so a modal can never exist without the tools
/// needed to dismiss it — while it is open these are the only tools the agent
/// is offered, which is exactly the point.
///
/// It takes `&mut Form` *and* the entity: both callers are already inside that
/// entity's lease — a `cx.listener` and an `on_entity` handler both hand you
/// `&mut Form` — so it cannot look the entity up again, and the handlers it
/// registers run later, in their own lease, and need one.
fn open_confirmation(form: &mut Form, entity: Entity<Form>, window: &mut Window, cx: &mut App) {
    // --- the agent's half: a modal window. Its mere existence is what collapses
    // `operableWindowIds` and pulls the form's tools out of `tools/list`.
    let modal = cx.purview().open_app_modal("Confirm transfer");
    modal.set_projection(Projection::new().summary("Confirm or cancel the pending transfer"));

    modal
        .actions()
        .add("confirm", "Confirm")
        .description("Complete the transfer and close the confirmation.")
        .on(on_entity(&entity, |this, cx| {
            // Keyed on the entity, so this finds the *form's* window: the modal
            // itself has no real window of its own.
            let me = cx.entity();
            in_window(&me, cx, |window, cx| this.complete(window, cx))?;
            cx.notify();
            Ok(Outcome::message("transfer completed"))
        }));

    modal
        .actions()
        .add("cancel", "Cancel")
        .description("Dismiss the confirmation, leaving the form untouched.")
        .on(on_entity(&entity, |this, cx| {
            let me = cx.entity();
            in_window(&me, cx, |window, cx| this.close_confirmation(window, cx))?;
            cx.notify();
            Ok(Outcome::message("cancelled"))
        }));

    // --- the human's half: a real dialog in the window we were handed, so that
    // an agent-driven `submit` raises it too.
    let question = format!(
        "Send ${} to {}?",
        form.amount(cx),
        form.recipient(cx).trim()
    );
    window.open_dialog(cx, move |dialog, _, _| {
        // `Fn`, not `FnOnce`: the dialog is rebuilt on every render, so
        // everything it captures is cloned per call.
        let (ok, cancel) = (entity.clone(), entity.clone());
        dialog
            .title("Confirm transfer")
            .confirm()
            .child(question.clone())
            // Both return `false` — "do not close it yourself". Closing runs
            // through `Form::close_confirmation`, which retires the projected
            // modal in the same move, so the two sides cannot drift apart.
            .on_ok(move |_, window, cx| {
                ok.update(cx, |form, cx| {
                    form.complete(window, cx);
                    cx.notify();
                });
                false
            })
            .on_cancel(move |_, window, cx| {
                cancel.update(cx, |form, cx| {
                    form.close_confirmation(window, cx);
                    cx.notify();
                });
                false
            })
    });

    // Straight through the lease we already hold, no second `update`.
    form.modal = Some(modal);
}

fn main() {
    Application::new()
        .with_assets(gpui_component_assets::Assets)
        .run(|cx: &mut App| {
            gpui_component::init(cx);

            let bound = Bridge::new()
                .instructions_append(
                    "A money-transfer form. Use fill to set fields and submit to validate. \
                     Submitting opens a confirmation modal; while it is open the form's own \
                     tools are not offered — call confirm or cancel on the modal window.",
                )
                .http()
                .bind(MCP_ADDR)
                .expect("bind the MCP port");
            // Every example binds the same address, so one client config
            // reaches whichever one is running.
            println!("MCP endpoint: http://{}", bound.local_addr());
            let papp = bound.install(cx);

            let win = papp.open("Transfer");

            let options = WindowOptions {
                // Roomier than the other examples: a `Dialog` is 480px wide by
                // default, and a window that cannot show its own confirmation
                // would defeat the point of this one.
                window_bounds: Some(WindowBounds::centered(size(px(560.), px(420.)), cx)),
                ..Default::default()
            };
            cx.open_window(options, move |window, cx| {
                let form = cx.new(|cx| Form::new(window, cx));

                register_actions(&win, &form);
                win.attach(&form, window, cx);

                cx.new(|cx| Root::new(form, window, cx))
            })
            .expect("failed to open window");
        });
}
