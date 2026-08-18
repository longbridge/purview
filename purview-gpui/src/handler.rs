//! Action handlers that drive a gpui [`Entity`] on the main thread, removing
//! the per-action `entity.clone()` + `entity.update(app, …)` boilerplate.

use gpui::{App, Context, Entity};
use purview::{ActionError, OnUi, Outcome, on_ui};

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
