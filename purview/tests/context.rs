//! The `Cx` (host main-thread context) binding: a non-`Send` context still
//! yields a `Send` bridge, and every `on_ui` / async handler form compiles
//! against it. This mirrors the gpui integration, where `Cx = App` and
//! `App: !Send`.

use std::rc::Rc;

use purview::{ActionError, ErrorCode, GuiBridge, NoArgs, UiGone, on_ui};

/// A deliberately `!Send` context (the `Rc` makes it so), standing in for
/// gpui's `App`.
struct NotSend {
    counter: i32,
    _not_send: Rc<()>,
}

fn assert_send<T>(_: &T)
where
    T: Send,
{
}

#[test]
fn non_send_context_yields_send_bridge_and_all_handler_forms() {
    let (bridge, app) = GuiBridge::builder(|task: Box<dyn FnOnce(&mut NotSend) + Send>| {
        // A real host enqueues `task` onto its main loop, where it is later run
        // with the live context. Here we run it inline with a throwaway context
        // so the flow type-checks end to end.
        let mut cx = NotSend {
            counter: 0,
            _not_send: Rc::new(()),
        };
        task(&mut cx);
    })
    .build();

    // The core guarantee: although `NotSend: !Send`, the bridge and handles are
    // `Send` (the context is carried only inside the posting closure's type),
    // so the server can run on a background thread while the context stays on
    // the main thread.
    assert_send(&bridge);
    assert_send(&app);

    let win = app.open("Counter");
    let field = win.blocks().fields([("Count", 0)]);
    assert_send(&win);
    assert_send(&field);

    // All four `on_ui` forms and both async forms must resolve on the same
    // window, exercising every `IntoActionHandler` impl and its marker.

    // on_ui: params + cx (reaches `&mut Cx` to drive real widgets).
    let f = field.clone();
    win.actions()
        .add("inc", "Increment")
        .on(on_ui(move |_p: NoArgs, cx: &mut NotSend| {
            cx.counter += 1;
            f.set("Count", cx.counter);
            Ok::<_, ActionError>("incremented")
        }));

    // on_ui: params, no cx.
    win.actions()
        .add("noop", "No-op")
        .on(on_ui(|_p: NoArgs| Ok::<_, ActionError>("ok")));

    // on_ui: no params, cx only.
    let f = field.clone();
    win.actions()
        .add("bump", "Bump")
        .on(on_ui(move |cx: &mut NotSend| {
            cx.counter += 1;
            f.set("Count", cx.counter);
            Ok::<_, ActionError>("bumped")
        }));

    // on_ui: no params, no cx.
    win.actions()
        .add("ping", "Ping")
        .on(on_ui(|| Ok::<_, ActionError>("pong")));

    // Async: params (context-free — async hops via `app.ui().run`).
    win.actions()
        .add("load", "Load")
        .on(|_p: NoArgs| async move { Ok::<_, ActionError>("loaded") });

    // Async: no params.
    win.actions()
        .add("tick", "Tick")
        .on(|| async move { Ok::<_, ActionError>("ticked") });
}

/// What a host that has torn down looks like from the other side of the bridge:
/// the poster is still there, but whatever it posts to no longer runs anything.
#[tokio::test]
async fn a_vanished_main_loop_is_an_error_not_a_panic() {
    let (_bridge, app) = GuiBridge::builder(|task: Box<dyn FnOnce(&mut NotSend) + Send>| {
        // Dropping the task is exactly what the gpui drain loop does once its
        // `App` is gone: `cx.update` fails and the closure goes nowhere.
        drop(task);
    })
    .build();

    let hop = app.ui().run(|cx: &mut NotSend| cx.counter).await;
    assert_eq!(hop, Err(UiGone));

    // A handler propagating it with `?` tells the agent the operation did not
    // take effect, rather than dying on a tokio worker.
    let reported = ActionError::from(UiGone);
    assert_eq!(reported.code, ErrorCode::ActionTimeout);
}
