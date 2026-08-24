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
//! same `InputEvent::Change` drives the projection, so there is no second path
//! that could disagree — and the human is never less able than the agent.
//!
//! Also covered:
//!
//! - **`notice` blocks** as live validation feedback in the projection,
//!   mirrored on screen by an `Alert`;
//! - **multi-field errors** via [`ActionError::validation`], so an agent gets
//!   every problem at once instead of one at a time;
//! - **redaction** with [`PvFields::set_sensitive`] — the account number is
//!   mirrored but never exposed in `app://windows`, and masked on screen too;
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
use purview_gpui::{
    ActionError, Bridge, Outcome, PurviewAppExt, PvFields, PvNotice, PvWindow, Severity, on_entity,
    on_entity_with,
};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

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
    /// Destination account number (mirrored but redacted).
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
    /// The real window this form lives in. An `on_entity` handler gets no
    /// `&mut Window`, so this is how an agent-driven action reaches the real
    /// dialog and the inputs — see [`Form::with_window`].
    window: AnyWindowHandle,
    fields: PvFields,
    notice: PvNotice,
    /// Dropping these would stop the projection following the inputs.
    _subs: Vec<Subscription>,
}

impl Form {
    fn new(
        window: &mut Window,
        cx: &mut Context<Self>,
        fields: PvFields,
        notice: PvNotice,
    ) -> Self {
        let recipient =
            cx.new(|cx| InputState::new(window, cx).placeholder("Who receives the money"));
        let amount = cx.new(|cx| InputState::new(window, cx).default_value("0"));
        let account = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("Destination account number")
                // Redacted in the projection; no reason to leave it in the open
                // on screen either.
                .masked(true)
        });

        let mut subs = Vec::new();

        // The one funnel. A keystroke and a `fill` both end in `Change`, so the
        // projection follows either without a second path to keep honest.
        for input in [&recipient, &amount, &account] {
            subs.push(cx.subscribe(input, |this, _, _: &InputEvent, cx| {
                this.sync(cx);
                cx.notify();
            }));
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

        let form = Self {
            recipient,
            amount,
            account,
            modal: None,
            window: window.window_handle(),
            fields,
            notice,
            _subs: subs,
        };
        form.sync(cx);
        form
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

    /// Mirror the inputs into the projection. `account` is written like any
    /// other field — it was marked sensitive once, and purview redacts it
    /// on the way out.
    fn sync(&self, cx: &App) {
        self.fields.set("Recipient", self.recipient(cx).as_ref());
        self.fields.set("Amount", format!("${}", self.amount(cx)));
        self.fields.set("Account", self.account(cx).as_ref());

        let (severity, text) = self.status(cx);
        self.notice.set(severity, text);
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
    /// `InputState::set_value` needs a `&mut Window`, hence
    /// [`with_window`](Self::with_window); and it emits `Change`, so the
    /// projection updates itself rather than being poked from here.
    fn set_fields(
        &self,
        cx: &mut Context<Self>,
        recipient: Option<String>,
        amount: Option<i64>,
        account: Option<String>,
    ) {
        let writes = [
            (self.recipient.clone(), recipient),
            (self.amount.clone(), amount.map(|a| a.to_string())),
            (self.account.clone(), account),
        ];
        self.with_window(cx, move |window, cx| {
            for (input, value) in writes {
                if let Some(value) = value {
                    input.update(cx, |state, cx| state.set_value(value, window, cx));
                }
            }
        });
    }

    /// Complete the transfer and clear the form. Reached from the dialog's OK
    /// button and from the modal's `confirm` tool — one path, so the human and
    /// the agent cannot make the two sides disagree.
    fn complete(&mut self, cx: &mut Context<Self>) {
        self.close_confirmation(cx);
        self.set_fields(cx, Some(String::new()), Some(0), Some(String::new()));
    }

    /// Retire *both* halves of the confirmation: the projected modal (which
    /// restores the agent's operable set) and the real dialog. The only place
    /// either is closed, whichever side asked.
    fn close_confirmation(&mut self, cx: &mut Context<Self>) {
        self.with_window(cx, |window, cx| window.close_dialog(cx));
        if let Some(modal) = self.modal.take() {
            modal.close();
        }
        self.sync(cx);
        cx.notify();
    }

    /// Run something against this form's real window — the only way to reach a
    /// `Dialog`, or to write into an `InputState`.
    ///
    /// Deferred, and that is the whole point. A click already holds its
    /// window's update, and gpui will not re-enter one:
    /// `AnyWindowHandle::update` takes the window out of its slot, finds it
    /// already taken, and returns an error — silently, if you discard it.
    /// An agent-driven action has the opposite problem: it runs with a bare
    /// `&mut App` and no window at all. Deferring until the current update
    /// flushes is the one shape that works from both, so there is a single
    /// path rather than two that can rot apart.
    fn with_window(&self, cx: &mut Context<Self>, f: impl FnOnce(&mut Window, &mut App) + 'static) {
        let handle = self.window;
        cx.defer(move |cx| {
            // Fails only if the window is gone, and then there is nothing to do.
            let _ = handle.update(cx, |_, window, cx| f(window, cx));
        });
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
                            .description("Mirrored to the agent, but redacted")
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
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.set_fields(
                                    cx,
                                    Some("Alice".into()),
                                    Some(100),
                                    Some("12345678".into()),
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
                                    open_confirmation(this, cx);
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

/// Register the agent-facing tools.
fn register_actions(win: &PvWindow, form: &Entity<Form>) {
    win.actions()
        .add("fill", "Fill fields")
        .description("Set any subset of the form's fields.")
        .params::<Fill>()
        .on(on_entity_with(form, |p: Fill, this, cx| {
            // Straight into the inputs the human uses; the projection follows
            // from their `Change` event, exactly as it does for typing.
            this.set_fields(cx, p.recipient, p.amount, p.account);
            Ok::<_, ActionError>(Outcome::message("updated"))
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
            open_confirmation(this, cx);
            Ok(Outcome::message("confirmation opened").with(result))
        }));
}

/// Open the confirmation on both sides at once: a projected modal window for
/// the agent, and a real dialog for the human. Both the submit button and the
/// `submit` tool go through here, so a modal can never exist without the tools
/// needed to dismiss it — while it is open these are the only tools the agent
/// is offered, which is exactly the point.
///
/// It takes `&mut Form` rather than an `Entity<Form>` because both callers are
/// already *inside* that entity's lease — a `cx.listener` and an `on_entity`
/// handler both hand you `&mut Form`. Calling `entity.update()` again from
/// there is a double lease, which gpui aborts the process over.
fn open_confirmation(form: &mut Form, cx: &mut Context<Form>) {
    // A handle for the handlers below: every one of them runs later, in its own
    // lease, so they take the entity rather than a `&mut Form`.
    let entity = cx.entity();

    // --- the agent's half: a modal window. Its mere existence is what collapses
    // `operableWindowIds` and pulls the form's tools out of `tools/list`.
    let modal = cx.purview().open_app_modal("Confirm transfer");
    modal.set_summary("Confirm or cancel the pending transfer");

    modal
        .actions()
        .add("confirm", "Confirm")
        .description("Complete the transfer and close the confirmation.")
        .on(on_entity(&entity, |this, cx| {
            this.complete(cx);
            Ok::<_, ActionError>(Outcome::message("transfer completed"))
        }));

    modal
        .actions()
        .add("cancel", "Cancel")
        .description("Dismiss the confirmation, leaving the form untouched.")
        .on(on_entity(&entity, |this, cx| {
            this.close_confirmation(cx);
            Ok::<_, ActionError>(Outcome::message("cancelled"))
        }));

    // --- the human's half: a real dialog, reached through the stored window
    // handle so that an agent-driven `submit` raises it too.
    let question = format!(
        "Send ${} to {}?",
        form.amount(cx),
        form.recipient(cx).trim()
    );
    form.with_window(cx, move |window, cx| {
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
                .on_ok(move |_, _, cx| {
                    ok.update(cx, |form, cx| form.complete(cx));
                    false
                })
                .on_cancel(move |_, _, cx| {
                    cancel.update(cx, |form, cx| form.close_confirmation(cx));
                    false
                })
        })
    });

    // Straight through the lease we already hold, no second `update`.
    form.modal = Some(modal);
    form.sync(cx);
    cx.notify();
}

fn main() {
    Application::new()
        .with_assets(gpui_component_assets::Assets)
        .run(|cx: &mut App| {
            gpui_component::init(cx);

            let papp = Bridge::new()
                .instructions_append(
                    "A money-transfer form. Use fill to set fields and submit to validate. \
                     Submitting opens a confirmation modal; while it is open the form's own \
                     tools are not offered — call confirm or cancel on the modal window.",
                )
                .http()
                .bind("127.0.0.1:8933")
                .expect("bind the MCP port")
                .install(cx);

            let win = papp.open("Transfer");
            win.set_summary("Fill in a transfer, then submit for confirmation");
            let fields =
                win.blocks()
                    .fields([("Recipient", ""), ("Amount", "$0"), ("Account", "")]);
            // Redaction is a one-time declaration: from here on the value is
            // mirrored normally but never leaves in `app://windows`.
            fields.set_sensitive("Account", true);
            let notice = win
                .blocks()
                .notice(Severity::Error, "Recipient is required");

            let options = WindowOptions {
                // Roomier than the other examples: a `Dialog` is 480px wide by
                // default, and a window that cannot show its own confirmation
                // would defeat the point of this one.
                window_bounds: Some(WindowBounds::centered(size(px(560.), px(420.)), cx)),
                ..Default::default()
            };
            cx.open_window(options, move |window, cx| {
                window.set_window_title("Transfer");
                let form = cx.new(|cx| Form::new(window, cx, fields, notice));

                register_actions(&win, &form);

                cx.new(|cx| Root::new(form, window, cx))
            })
            .expect("failed to open window");
        });
}
