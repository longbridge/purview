//! What `attach` actually promises, driven through gpui's own test context: a
//! real entity graph and a real window lifecycle, without a display.

use std::{
    ops::Deref,
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    },
};

use gpui::{App, AppContext as _, Context, IntoElement, Render, TestAppContext, Window, div};
use purview_gpui::prelude::*;

/// A view that counts how many times it has been asked to describe itself, so a
/// test can tell "described once" from "described twice with the same result" —
/// which an equal write would otherwise hide.
struct Counter {
    count: i64,
    describes: Arc<AtomicUsize>,
}

impl Render for Counter {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        div()
    }
}

impl Project for Counter {
    fn project(&self, _cx: &App) -> Projection {
        self.describes.fetch_add(1, Ordering::Relaxed);
        Projection::new()
            .summary(format!("{} so far", self.count))
            .block(Block::fields([("Count", self.count)]))
    }
}

/// Install a bridge on an ephemeral port. The server thread is real; nothing
/// connects to it.
fn install(cx: &mut TestAppContext) -> PvApp {
    cx.update(|app| {
        Bridge::new()
            .http()
            .bind("127.0.0.1:0")
            .expect("bind an ephemeral port")
            .install(app)
    })
}

/// The projected window's summary and version, as an agent would read them.
fn seen(papp: &PvApp) -> Option<(String, i64)> {
    let snapshot = papp.snapshot();
    let win = snapshot.windows.first()?;
    Some((win.summary.clone()?, win.version))
}

#[gpui::test]
fn attach_describes_the_view_and_then_follows_it(cx: &mut TestAppContext) {
    let papp = install(cx);
    let win = papp.open("Counter");
    let describes = Arc::new(AtomicUsize::new(0));

    let window = cx.add_window({
        let describes = describes.clone();
        |_window, _cx| Counter {
            count: 0,
            describes,
        }
    });
    let counter = window.root(cx).expect("root view");
    window
        .deref()
        .update(cx, |_, window, cx| win.attach(&counter, window, cx))
        .expect("attach");

    // Described up front, before any client could read it.
    assert_eq!(seen(&papp), Some(("0 so far".into(), 2)));
    assert_eq!(describes.load(Ordering::Relaxed), 1);

    // A notify re-describes it, and one description is one version bump even
    // though the summary and the fields block both changed.
    cx.update(|app| {
        counter.update(app, |c, cx| {
            c.count = 7;
            cx.notify();
        })
    });
    assert_eq!(seen(&papp), Some(("7 so far".into(), 3)));
    assert_eq!(describes.load(Ordering::Relaxed), 2);

    // Several notifies inside one update coalesce into a single describe.
    cx.update(|app| {
        counter.update(app, |c, cx| {
            c.count = 8;
            cx.notify();
            cx.notify();
            cx.notify();
        })
    });
    assert_eq!(seen(&papp), Some(("8 so far".into(), 4)));
    assert_eq!(describes.load(Ordering::Relaxed), 3);

    // A notify that changes nothing still re-describes — and the description
    // being equal is what makes that free.
    cx.update(|app| counter.update(app, |_, cx| cx.notify()));
    assert_eq!(seen(&papp), Some(("8 so far".into(), 4)));
    assert_eq!(describes.load(Ordering::Relaxed), 4);
}

#[gpui::test]
fn attaching_twice_replaces_the_first_attachment(cx: &mut TestAppContext) {
    let papp = install(cx);
    let win = papp.open("Counter");
    let describes = Arc::new(AtomicUsize::new(0));

    let window = cx.add_window({
        let describes = describes.clone();
        |_window, _cx| Counter {
            count: 0,
            describes,
        }
    });
    let counter = window.root(cx).expect("root view");
    for _ in 0..2 {
        window
            .deref()
            .update(cx, |_, window, cx| win.attach(&counter, window, cx))
            .expect("attach");
    }
    // Two attachments, two up-front describes.
    assert_eq!(describes.load(Ordering::Relaxed), 2);

    // But only one live subscription, so a notify describes once — not once per
    // attachment. Two would each write the same description, and the second
    // being a no-op would have hidden the leak.
    cx.update(|app| {
        counter.update(app, |c, cx| {
            c.count += 1;
            cx.notify();
        })
    });
    assert_eq!(describes.load(Ordering::Relaxed), 3);
}

#[gpui::test]
fn closing_the_real_window_retires_the_projection(cx: &mut TestAppContext) {
    let papp = install(cx);
    let win = papp.open("Counter");
    let describes = Arc::new(AtomicUsize::new(0));

    let window = cx.add_window(|_window, _cx| Counter {
        count: 0,
        describes,
    });
    let counter = window.root(cx).expect("root view");
    window
        .deref()
        .update(cx, |_, window, cx| win.attach(&counter, window, cx))
        .expect("attach");
    assert_eq!(papp.snapshot().windows.len(), 1);

    // `counter` is still held here on purpose: action handlers hold clones of
    // the entity, so a view routinely outlives its window. Watching the view
    // would never fire; watching the window does.
    window
        .deref()
        .update(cx, |_, window, _| window.remove_window())
        .expect("remove the window");
    cx.run_until_parked();

    assert!(
        papp.snapshot().windows.is_empty(),
        "the projection should go when the window does"
    );
    assert!(!win.is_operable());
}

#[gpui::test]
fn in_window_reaches_the_window_the_view_was_attached_to(cx: &mut TestAppContext) {
    let papp = install(cx);
    let win = papp.open("Counter");
    let describes = Arc::new(AtomicUsize::new(0));

    let window = cx.add_window({
        let describes = describes.clone();
        |_window, _cx| Counter {
            count: 0,
            describes,
        }
    });
    let counter = window.root(cx).expect("root view");
    window
        .deref()
        .update(cx, |_, window, cx| win.attach(&counter, window, cx))
        .expect("attach");

    // An attached view resolves to its own window.
    let reached = cx
        .update(|app| in_window(&counter, app, |window, _| window.window_handle()))
        .expect("the attached window");
    assert!(cx.update(|app| app.windows().contains(&reached)));

    // A view that was never attached has no window to reach, and says so
    // rather than doing nothing.
    let orphan = cx.update(|app| {
        app.new(|_| Counter {
            count: 0,
            describes: Arc::new(AtomicUsize::new(0)),
        })
    });
    assert!(cx.update(|app| in_window(&orphan, app, |_, _| ())).is_err());
}
