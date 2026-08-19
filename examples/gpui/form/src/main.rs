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
    Root,
    button::{Button, ButtonVariants as _},
    h_flex, v_flex,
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
}

impl Render for Form {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let blocked = self.modal.is_some();
        v_flex()
            .gap_2()
            .p_4()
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
                    .child(if blocked {
                        Button::new("close")
                            .primary()
                            .label("close confirmation")
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.mutate(cx, |s| {
                                    // Closing the modal restores operability.
                                    if let Some(m) = s.modal.take() {
                                        m.close();
                                    }
                                })
                            }))
                    } else {
                        Button::new("submit")
                            .primary()
                            .label("submit")
                            .on_click(cx.listener(|this, _, _, cx| {
                                if this.problems().is_empty() {
                                    let form = cx.entity();
                                    open_confirmation(&form, cx);
                                }
                            }))
                    }),
            )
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
            let form = cx.entity();
            open_confirmation(&form, cx);
            Ok(Outcome::message("confirmation opened").with(result))
        }));
}

/// Open the confirmation modal *and* register its tools, then record it on the
/// view. Both the button and the `submit` tool go through here, so a modal can
/// never exist without the tools needed to dismiss it — while it is open these
/// are the only tools the agent is offered, which is exactly the point.
fn open_confirmation(form: &Entity<Form>, cx: &mut App) {
    let modal = cx.purview().open_app_modal("Confirm transfer");
    modal.set_summary("Confirm or cancel the pending transfer");

    modal
        .actions()
        .add("confirm", "Confirm")
        .description("Complete the transfer and close the confirmation.")
        .on(on_entity(form, |this, cx| {
            this.mutate(cx, |s| {
                if let Some(m) = s.modal.take() {
                    m.close();
                }
                s.recipient.clear();
                s.amount = 0;
                s.account.clear();
            });
            Ok::<_, ActionError>(Outcome::message("transfer completed"))
        }));

    modal
        .actions()
        .add("cancel", "Cancel")
        .description("Dismiss the confirmation, leaving the form untouched.")
        .on(on_entity(form, |this, cx| {
            this.mutate(cx, |s| {
                if let Some(m) = s.modal.take() {
                    m.close();
                }
            });
            Ok::<_, ActionError>(Outcome::message("cancelled"))
        }));

    form.update(cx, |this, cx| this.mutate(cx, |s| s.modal = Some(modal)));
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
                window_bounds: Some(WindowBounds::centered(size(px(360.), px(260.)), cx)),
                ..Default::default()
            };
            cx.open_window(options, move |window, cx| {
                window.set_window_title("Transfer");
                let form = cx.new(|_| Form {
                    recipient: String::new(),
                    amount: 0,
                    account: String::new(),
                    modal: None,
                    fields,
                    notice,
                });

                register_actions(&win, &form);

                cx.new(|cx| Root::new(form, window, cx))
            })
            .expect("failed to open window");
        });
}
