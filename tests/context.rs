//! The `Cx` (host main-thread context) binding: a non-`Send` context still
//! yields a `Send` bridge, and both `on_ui` handler forms compile against it.
//! This mirrors the gpui integration, where `Cx = App` and `App: !Send`.

use std::rc::Rc;

use purview::{ActionError, GuiBridge, NoArgs, on_ui};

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
fn non_send_context_yields_send_bridge_and_both_handler_forms() {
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

    // Context-taking handler: reaches `&mut Cx` to drive real widgets.
    let f = field.clone();
    win.actions()
        .add("inc", "Increment")
        .on(on_ui(move |_p: NoArgs, cx: &mut NotSend| {
            cx.counter += 1;
            f.set("Count", cx.counter);
            Ok::<_, ActionError>("incremented")
        }));

    // Context-free shorthand still compiles on the same window.
    win.actions()
        .add("noop", "No-op")
        .on(on_ui(|_p: NoArgs| Ok::<_, ActionError>("ok")));

    // Async handlers remain context-free (they hop via `app.ui().run`).
    win.actions()
        .add("load", "Load")
        .on(|_p: NoArgs| async move { Ok::<_, ActionError>("loaded") });
}
