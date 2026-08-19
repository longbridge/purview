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
//! Also covered:
//!
//! - **`notice` blocks** as live validation feedback in the projection;
//! - **multi-field errors** via [`ActionError::validation`], so an agent gets
//!   every problem at once instead of one at a time;
//! - **redaction** with [`PvFields::set_sensitive`] — the account number is
//!   mirrored but never exposed in `app://windows`;
//! - opening a projected window from inside a view with [`PurviewAppExt`].

use gpui::*;
use gpui_component::{
    Disableable as _, Root, WindowExt as _,
    button::{Button, ButtonVariants as _},
    h_flex,
    notification::Notification,
    v_flex,
};
use purview_gpui::{
    ActionError, Bridge, Outcome, PurviewAppExt, PvFields, PvNotice, PvWindow, Severity, on_entity,
    on_entity_with,
};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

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
    recipient: String,
    amount: i64,
    account: String,
    /// The confirmation modal, while one is open. Its presence is what makes
    /// this window non-operable.
    modal: Option<PvWindow>,
    /// The real window this form lives in. An `on_entity` handler gets no
    /// `&mut Window`, so this is how an agent-driven action reaches the real
    /// dialog — see [`Form::close_confirmation`].
    window: AnyWindowHandle,
    fields: PvFields,
    notice: PvNotice,
}

impl Form {
    /// Mirror the real state into the projection. `account` is written like any
    /// other field — [`Form::new_projection`] marked it sensitive once, and
    /// purview redacts it on the way out.
    fn sync(&self) {
        self.fields.set("Recipient", &self.recipient);
        self.fields.set("Amount", format!("${}", self.amount));
        self.fields.set("Account", &self.account);
        let problems = self.problems();
        if problems.is_empty() {
            self.notice.set(Severity::Success, "Ready to submit");
        } else {
            let joined = problems
                .iter()
                .map(|(_, e)| *e)
                .collect::<Vec<_>>()
                .join("; ");
            self.notice.set(Severity::Error, joined);
        }
    }

    /// Every current validation problem, as `(field, message)` pairs — shared
    /// by the notice block and by `submit`'s error path so they never
    /// disagree.
    fn problems(&self) -> Vec<(&'static str, &'static str)> {
        let mut out = Vec::new();
        if self.recipient.trim().is_empty() {
            out.push(("recipient", "recipient is required"));
        }
        if self.amount <= 0 {
            out.push(("amount", "amount must be positive"));
        }
        if self.account.len() < 4 {
            out.push(("account", "account must be at least 4 characters"));
        }
        out
    }

    fn mutate(&mut self, cx: &mut Context<Self>, f: impl FnOnce(&mut Self)) {
        f(self);
        self.sync();
        cx.notify();
    }

    /// Complete the transfer and clear the form. Reached from the dialog's OK
    /// button and from the modal's `confirm` tool — one path, so the human and
    /// the agent cannot make the two sides disagree.
    fn complete(&mut self, cx: &mut Context<Self>) {
        self.close_confirmation(cx);
        self.mutate(cx, |s| {
            s.recipient.clear();
            s.amount = 0;
            s.account.clear();
        });
    }

    /// Dismiss the confirmation, leaving the form as it was.
    fn dismiss(&mut self, cx: &mut Context<Self>) {
        self.close_confirmation(cx);
    }

    /// Retire *both* halves of the confirmation: the projected modal (which
    /// restores the agent's operable set) and the real dialog. The only place
    /// either is closed, whichever side asked.
    fn close_confirmation(&mut self, cx: &mut Context<Self>) {
        self.with_window(cx, |window, cx| window.close_dialog(cx));
        self.mutate(cx, |s| {
            if let Some(modal) = s.modal.take() {
                modal.close();
            }
        });
    }

    /// Run something against this form's real window — the only way to reach a
    /// `Dialog`, which lives on the window's [`Root`].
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
            // Fails only if the window is gone, and then there is nothing to show.
            let _ = handle.update(cx, |_, window, cx| f(window, cx));
        });
    }
}

impl Render for Form {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let blocked = self.modal.is_some();
        v_flex()
            .gap_2()
            .p_4()
            .relative()
            .size_full()
            .child(format!("To: {}", self.recipient))
            .child(format!("Amount: ${}", self.amount))
            .child(format!("Account: {}", self.account))
            .child(if blocked {
                "— confirmation open: this window is not operable —".to_string()
            } else {
                match self.problems().len() {
                    0 => "ready".to_string(),
                    n => format!("{n} problem(s)"),
                }
            })
            .child(
                h_flex()
                    .gap_2()
                    .child(Button::new("plus").label("+$10").on_click(
                        cx.listener(|this, _, _, cx| this.mutate(cx, |s| s.amount += 10)),
                    ))
                    .child(Button::new("fill").label("sample").on_click(cx.listener(
                        |this, _, _, cx| {
                            this.mutate(cx, |s| {
                                s.recipient = "Alice".into();
                                s.account = "12345678".into();
                                s.amount = 100;
                            })
                        },
                    )))
                    // Disabled while the confirmation is up: the dialog's own
                    // overlay is what actually blocks input, but a live-looking
                    // button behind it would lie about that.
                    .child(
                        Button::new("submit")
                            .primary()
                            .label("submit")
                            .disabled(blocked)
                            .on_click(cx.listener(|this, _, window, cx| {
                                let problems = this.problems();
                                if problems.is_empty() {
                                    open_confirmation(this, cx);
                                } else {
                                    // The agent gets `validation_failed` from
                                    // `submit`; without this the human got
                                    // nothing at all.
                                    let text = problems
                                        .iter()
                                        .map(|(_, e)| *e)
                                        .collect::<Vec<_>>()
                                        .join("; ");
                                    window.push_notification(Notification::error(text), cx);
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
            this.mutate(cx, |s| {
                if let Some(r) = p.recipient {
                    s.recipient = r;
                }
                if let Some(a) = p.amount {
                    s.amount = a;
                }
                if let Some(a) = p.account {
                    s.account = a;
                }
            });
            Ok::<_, ActionError>(Outcome::message("updated"))
        }));

    win.actions()
        .add("submit", "Submit transfer")
        .description("Validate and open a confirmation modal.")
        .destructive()
        .returns::<Submitted>()
        .on(on_entity(form, |this, cx| {
            // Report *all* problems at once, each tied to its field.
            let problems = this.problems();
            if !problems.is_empty() {
                return Err(ActionError::validation(problems));
            }
            let result = Submitted {
                recipient: this.recipient.clone(),
                amount: this.amount,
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
            this.dismiss(cx);
            Ok::<_, ActionError>(Outcome::message("cancelled"))
        }));

    // --- the human's half: a real dialog, reached through the stored window
    // handle so that an agent-driven `submit` raises it too.
    let question = format!("Send ${} to {}?", form.amount, form.recipient);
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
                    cancel.update(cx, |form, cx| form.dismiss(cx));
                    false
                })
        })
    });

    // Straight through the lease we already hold, no second `update`.
    form.mutate(cx, |s| s.modal = Some(modal));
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
                let form = cx.new(|_| Form {
                    recipient: String::new(),
                    amount: 0,
                    account: String::new(),
                    modal: None,
                    // The handler side has no `&mut Window`; this is its way in.
                    window: window.window_handle(),
                    fields,
                    notice,
                });

                register_actions(&win, &form);

                cx.new(|cx| Root::new(form, window, cx))
            })
            .expect("failed to open window");
        });
}
