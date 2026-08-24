//! Action handlers that drive a gpui [`Entity`] on the main thread, removing
//! the per-action `entity.clone()` + `entity.update(app, …)` boilerplate.

use gpui::{App, Context, Entity, Window};
use purview::{ActionError, OnUi, Outcome, on_ui};

use crate::install::Installed;

/// Build a parameterless action that mutates a gpui [`Entity`] on the main
/// thread, exactly like a button's `cx.listener`.
///
/// The returned value is what [`ActionBuilder::on`](purview::ActionBuilder::on)
/// accepts (it builds on `on_ui(|cx|)`).
///
/// ```ignore
/// win.actions().add("increment", "Increment").on(on_entity(&counter, |c, cx| {
///     c.bump(1, cx);
///     Ok::<_, ActionError>(Outcome::message(format!("count = {}", c.count)))
/// }));
/// ```
pub fn on_entity<V, O, F>(
    entity: &Entity<V>,
    f: F,
) -> OnUi<impl Fn(&mut App) -> Result<O, ActionError> + Send + Sync + 'static>
where
    V: 'static,
    O: Into<Outcome> + Send + 'static,
    F: Fn(&mut V, &mut Context<V>) -> Result<O, ActionError> + Send + Sync + 'static,
{
    let entity = entity.clone();
    on_ui(move |cx: &mut App| entity.update(cx, |v, c| f(v, c)))
}

/// Like [`on_entity`], but the action takes a typed parameter `P` (builds on
/// `on_ui(|p, cx|)`). Declare the schema with
/// [`ActionBuilder::params`](purview::ActionBuilder::params).
pub fn on_entity_with<V, P, O, F>(
    entity: &Entity<V>,
    f: F,
) -> OnUi<impl Fn(P, &mut App) -> Result<O, ActionError> + Send + Sync + 'static>
where
    V: 'static,
    P: for<'de> serde::Deserialize<'de> + Send + 'static,
    O: Into<Outcome> + Send + 'static,
    F: Fn(P, &mut V, &mut Context<V>) -> Result<O, ActionError> + Send + Sync + 'static,
{
    let entity = entity.clone();
    on_ui(move |p: P, cx: &mut App| entity.update(cx, |v, c| f(p, v, c)))
}

/// Run `f` against the real gpui window showing `entity`'s projection.
///
/// This is what an action handler reaches for when it must touch a real widget:
/// write into an `InputState`, raise a dialog, push a notification. A click
/// already holds its window, but an agent-driven action runs with a bare
/// `&mut App` and no window at all — and [`PvWindow::attach`] already recorded
/// which window belongs to this view, so there is one call here instead of a
/// stored `AnyWindowHandle` and a `cx.defer` in every app that has a form.
///
/// Call it where you have no window. From inside a click you already have one,
/// and gpui will not re-enter a window that is already checked out.
///
/// ```ignore
/// win.actions().add("fill", "Fill fields").params::<Fill>().on(on_entity_with(
///     &form,
///     |p: Fill, this, cx| {
///         let me = cx.entity();
///         in_window(&me, cx, |window, cx| this.write(p, window, cx))?;
///         Ok::<_, ActionError>(Outcome::message("updated"))
///     },
/// ));
/// ```
///
/// [`PvWindow::attach`]: crate::PvWindow::attach
///
/// # Errors
///
/// [`ActionError::window_not_found`] if this view was never attached to a real
/// window, or that window has since gone away.
pub fn in_window<V, R>(
    entity: &Entity<V>,
    cx: &mut App,
    f: impl FnOnce(&mut Window, &mut App) -> R,
) -> Result<R, ActionError>
where
    V: 'static,
{
    let id = entity.entity_id();
    let window = cx
        .try_global::<Installed>()
        .and_then(|installed| {
            installed
                .attached
                .values()
                .find(|attached| attached.entity == id)
        })
        .map(|attached| attached.window)
        .ok_or_else(ActionError::window_not_found)?;
    window
        .update(cx, |_, window, cx| f(window, cx))
        .map_err(|_| ActionError::window_not_found())
}
