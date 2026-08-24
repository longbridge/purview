//! [`Project`]: a view's projection, alongside its render.

use gpui::{App, Entity, Window};
use purview::Projection;

use crate::{
    PvWindow,
    install::{Attached, Installed},
};

/// What a view looks like to an agent — the counterpart of [`gpui::Render`].
///
/// `render` turns state into an element tree for a person; `project` turns the
/// same state into a block tree for an agent. Both are pure functions of the
/// view, and [`PvWindow::attach`] re-runs this one on the very signal that
/// repaints the other, so the two can never describe different moments.
///
/// Taking `&self` rather than `&mut self` is deliberate: a render may mutate
/// the view on its way through, a projection may not.
///
/// ```ignore
/// impl Project for Counter {
///     fn project(&self, _cx: &App) -> Projection {
///         Projection::new()
///             .summary("A counter")
///             .block(Block::fields([("Count", self.count)]))
///     }
/// }
/// ```
pub trait Project: 'static {
    /// This view's whole agent-facing surface, as of right now.
    fn project(&self, cx: &App) -> Projection;
}

/// Read a view and hand the result to its window — the one place that says how
/// a view becomes a projection.
fn describe<V>(win: &PvWindow, entity: &Entity<V>, cx: &App)
where
    V: Project,
{
    win.set_projection(entity.read(cx).project(cx));
}

impl PvWindow {
    /// Tie this projected window to the real gpui window showing it, and to the
    /// view that owns its state.
    ///
    /// Four things, because they are one thing — a projected window and the
    /// real window are the same window, and this is where that is stated:
    ///
    /// 1. the real window takes its title from the projection, rather than
    ///    being told separately and left to drift;
    /// 2. the projection is described now, and again after every `cx.notify()`;
    /// 3. when the real window closes, the projection is retired;
    /// 4. the pairing is recorded, so a handler can reach the real window with
    ///    [`in_window`](crate::in_window).
    ///
    /// Nothing is returned. gpui's observe APIs hand back a [`Subscription`]
    /// because gpui cannot know who should own it; here it is known — the
    /// subscription belongs to this window — and handing it over would only
    /// offer a choice with one right answer, plus a trap: dropping it
    /// unsubscribes, so `let _ = win.attach(..)` would silently stop the
    /// projection from ever updating again. Attaching the same window twice
    /// replaces the first attachment.
    ///
    /// Register this window's actions before attaching: the first projection is
    /// described here, and a switch naming an action that does not exist yet is
    /// a no-op like any other unknown name.
    ///
    /// [`Subscription`]: gpui::Subscription
    ///
    /// # Panics
    ///
    /// Panics if no bridge was installed on this `App` (see
    /// [`Bridge`](crate::Bridge)).
    ///
    /// Panics if `entity` is currently leased — describing a view means reading
    /// it, and gpui will not hand out a view that is already checked out. The
    /// natural call site has no lease: inside `cx.open_window`'s closure, where
    /// you have just created the entity and hold `&mut Window` and `&mut App`.
    /// Calling it from a typed `WindowHandle::update` whose root view *is* the
    /// projected view would lease it, and panic.
    pub fn attach<V>(&self, entity: &Entity<V>, window: &mut Window, cx: &mut App)
    where
        V: Project,
    {
        if let Some(title) = self.title() {
            window.set_window_title(&title);
        }

        // Describe it once now, so the projection is complete before any client
        // can read it...
        describe(self, entity, cx);

        // ...and again on every `cx.notify()` — the same signal that repaints
        // the real window. What the person sees and what the agent reads are
        // then one description, produced at one moment.
        let win = self.clone();
        let projection = cx.observe(entity, move |entity, cx| describe(&win, &entity, cx));

        // When the real window goes, the projection goes with it; otherwise the
        // agent keeps being offered tools for a window nobody can see. This
        // watches the app rather than the view on purpose: action handlers hold
        // clones of the entity, so a view routinely outlives its window.
        let handle = window.window_handle();
        let win = self.clone();
        let win_id = self.id().to_string();
        let closed = cx.on_window_closed(move |cx| {
            if cx.windows().contains(&handle) {
                return;
            }
            win.close();
            // Deferred: this drops the very subscription being invoked.
            let win_id = win_id.clone();
            cx.defer(move |cx| {
                cx.global_mut::<Installed>().attached.remove(&win_id);
            });
        });

        cx.global_mut::<Installed>().attached.insert(
            self.id().to_string(),
            Attached {
                entity: entity.entity_id(),
                window: handle,
                _projection: projection,
                _closed: closed,
            },
        );
    }
}
