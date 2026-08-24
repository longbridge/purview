//! A live event log: data changes **on its own**, and the projection follows.
//!
//! counter and todo are agent-driven — the agent pushes, the UI reacts. This
//! one is the read side: a gpui timer appends events on its own schedule, and
//! every append updates the projection, so an agent polling `app://windows`
//! always sees current state without asking for it.
//!
//! What it covers:
//!
//! - **A background timer** feeding the projection (`cx.spawn` + a repeating
//!   `Timer`), i.e. state that moves without any tool call;
//! - **`table_truncated`** — the log keeps thousands of rows but the projection
//!   exposes one page plus `offset`/`total`, which is how purview keeps a large
//!   collection agent-readable (§9);
//! - **An `async` handler** (`|| async move { … }`), which runs on tokio and so
//!   receives **no** `&mut App`. To touch the UI it captures a [`PvUi`] and
//!   hops back with `ui.run(|app| …).await` — the escape hatch for handlers
//!   that must do real async work first;
//! - **`text` and `media` blocks** for a summary line and a status badge.

use std::{
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    },
    time::Duration,
};

use gpui::*;
use gpui_component::{
    Root,
    button::{Button, ButtonVariants as _},
    h_flex, v_flex,
};
use purview_gpui::{
    ActionError, Bridge, Outcome, PvTable, PvText, PvUi, PvWindow, on_entity, on_entity_with,
};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

/// How many rows the projection exposes at a time.
const PAGE: usize = 10;

/// Arguments for `page`: which slice of the log to project.
#[derive(Deserialize, JsonSchema)]
struct Page {
    /// 0-based row offset to start the projected window at.
    offset: usize,
}

/// Structured result for the async `snapshot` tool.
#[derive(Serialize, JsonSchema)]
struct Report {
    events: usize,
    offset: usize,
}

struct Event {
    seq: usize,
    kind: &'static str,
}

struct Dashboard {
    events: Vec<Event>,
    /// First row currently mirrored into the projection.
    offset: usize,
    running: bool,
    table: PvTable,
    summary: PvText,
}

impl Dashboard {
    /// Mirror one page of the log. The projection stays small no matter how big
    /// `events` grows; `set_truncation` tells the agent what it is looking at.
    fn sync(&self) {
        let end = (self.offset + PAGE).min(self.events.len());
        let start = self.offset.min(end);

        self.table.set_rows(
            self.events[start..end]
                .iter()
                .map(|e| [e.seq.to_string(), e.kind.to_string()]),
        );
        // Replacing the rows does not adjust `total`, so restate it here.
        self.table
            .set_truncation(start as u64, self.events.len() as u64);

        self.summary.set(format!(
            "{} events, showing {}–{}{}",
            self.events.len(),
            start,
            end,
            if self.running { "" } else { " (paused)" }
        ));
    }

    fn mutate(&mut self, cx: &mut Context<Self>, f: impl FnOnce(&mut Self)) {
        f(self);
        self.sync();
        cx.notify();
    }

    fn push_event(&mut self, cx: &mut Context<Self>) {
        let seq = self.events.len();
        let kind = match seq % 4 {
            0 => "login",
            1 => "query",
            2 => "write",
            _ => "logout",
        };
        self.mutate(cx, |s| s.events.push(Event { seq, kind }));
    }
}

impl Render for Dashboard {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let end = (self.offset + PAGE).min(self.events.len());
        let rows: Vec<_> = self.events[self.offset.min(end)..end]
            .iter()
            .map(|e| format!("{:>4}  {}", e.seq, e.kind))
            .collect();

        v_flex()
            .gap_1()
            .p_4()
            .size_full()
            .child(format!(
                "{} events{}",
                self.events.len(),
                if self.running {
                    " — live"
                } else {
                    " — paused"
                }
            ))
            .children(rows)
            .child(
                h_flex()
                    .gap_2()
                    .child(
                        Button::new("toggle")
                            .primary()
                            .label(if self.running { "pause" } else { "resume" })
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.mutate(cx, |s| s.running = !s.running)
                            })),
                    )
                    .child(Button::new("prev").label("<").on_click(cx.listener(
                        |this, _, _, cx| {
                            this.mutate(cx, |s| s.offset = s.offset.saturating_sub(PAGE))
                        },
                    )))
                    .child(Button::new("next").label(">").on_click(cx.listener(
                        |this, _, _, cx| {
                            this.mutate(cx, |s| {
                                if s.offset + PAGE < s.events.len() {
                                    s.offset += PAGE;
                                }
                            })
                        },
                    ))),
            )
    }
}

fn register_actions(win: &PvWindow, dash: &Entity<Dashboard>, ui: PvUi) {
    win.actions()
        .add("page", "Show a page")
        .description("Move the projected window of rows to start at `offset`.")
        .params::<Page>()
        .read_only()
        .on(on_entity_with(dash, |p: Page, this, cx| {
            if p.offset > this.events.len() {
                return Err(ActionError::field(
                    "offset",
                    format!("must be <= {}", this.events.len()),
                ));
            }
            this.mutate(cx, |s| s.offset = p.offset);
            Ok(Outcome::message(format!("showing from {}", p.offset)))
        }));

    win.actions()
        .add("pause", "Pause or resume")
        .description("Stop or restart the event feed.")
        .on(on_entity(dash, |this, cx| {
            this.mutate(cx, |s| s.running = !s.running);
            Ok::<_, ActionError>(Outcome::message(if this.running {
                "resumed"
            } else {
                "paused"
            }))
        }));

    // An async tool: it runs on tokio, so it gets no `&mut App`. Real async work
    // would go here (an HTTP call, a DB query); to read or touch the UI it hops
    // back to the main thread through the captured `Ui<App>`.
    let counter = Arc::new(AtomicUsize::new(0));
    // The async closure is `'static`, so it owns its captures rather than
    // borrowing the caller's `&Entity`.
    let dash_for_report = dash.clone();
    win.actions()
        .add("report", "Build a report")
        .description("Async: does off-thread work, then reads the live UI state.")
        .returns::<Report>()
        .read_only()
        .on(move || {
            let ui = ui.clone();
            let dash = dash_for_report.clone();
            let counter = counter.clone();
            async move {
                // Pretend this is a slow off-thread call.
                let nth = counter.fetch_add(1, Ordering::Relaxed) + 1;

                // Hop to the main thread to read the real entity.
                let report = ui
                    .run(move |app: &mut App| {
                        let d = dash.read(app);
                        Report {
                            events: d.events.len(),
                            offset: d.offset,
                        }
                    })
                    .await;

                Ok::<_, ActionError>(Outcome::message(format!("report #{nth}")).with(report))
            }
        });
}

fn main() {
    Application::new()
        .with_assets(gpui_component_assets::Assets)
        .run(|cx: &mut App| {
            gpui_component::init(cx);

            let papp = Bridge::new()
                .instructions_append(
                    "A live event log. The feed appends rows on its own; app://windows always \
                     shows the current page (see the table's offset/total). Use page to move \
                     the window, pause to stop the feed, report for an async summary.",
                )
                .http()
                .bind("127.0.0.1:8934")
                .expect("bind the MCP port")
                .install(cx);

            let win = papp.open("Dashboard");
            win.set_summary("A live event feed with a paged table");
            let summary = win.blocks().text("starting up");
            let table =
                win.blocks()
                    .table_truncated(["Seq", "Kind"], Vec::<Vec<String>>::new(), 0, 0);
            // A `media` block carries an image for the agent; a `data:` URL keeps
            // the example self-contained (1x1 transparent GIF).
            let badge = win.blocks().media(
                "image/gif",
                "data:image/gif;base64,R0lGODlhAQABAIAAAAAAAP///ywAAAAAAQABAAACAUwAOw==",
            );
            badge.set_alt("Status badge: feed is live");

            let ui = papp.ui();

            let options = WindowOptions {
                window_bounds: Some(WindowBounds::centered(size(px(340.), px(360.)), cx)),
                ..Default::default()
            };
            cx.open_window(options, move |window, cx| {
                window.set_window_title("Dashboard");
                let dash = cx.new(|_| Dashboard {
                    events: Vec::new(),
                    offset: 0,
                    running: true,
                    table,
                    summary,
                });

                register_actions(&win, &dash, ui);

                // The feed: data that moves without any agent involvement. Each
                // tick updates the real state and the projection together.
                let ticker = dash.clone();
                cx.spawn(async move |cx| {
                    loop {
                        cx.background_executor().timer(Duration::from_secs(2)).await;
                        let alive = ticker
                            .update(cx, |d, cx| {
                                if d.running {
                                    d.push_event(cx);
                                }
                            })
                            .is_ok();
                        if !alive {
                            break; // window gone
                        }
                    }
                })
                .detach();

                cx.new(|cx| Root::new(dash, window, cx))
            })
            .expect("failed to open window");
        });
}
