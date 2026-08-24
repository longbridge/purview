//! Ergonomic glue for embedding a [`purview`] MCP bridge in a [`gpui`] app.
//!
//! `purview` is framework-agnostic: to bind it to gpui a host must wire up a
//! `Send` channel, a poster closure, the background server, a main-thread drain
//! loop, and keep the server handle alive for the app's lifetime. This crate
//! collapses all of that into one call:
//!
//! ```ignore
//! use gpui::Application;
//! use purview_gpui::Bridge;
//!
//! Application::new().run(|cx| {
//!     let app = Bridge::new()
//!         .instructions_append("A single-window counter.")
//!         .http()
//!         .bind("127.0.0.1:8931")
//!         .expect("bind the MCP port")
//!         .install(cx);
//!     // `app` is a `PvApp`; open windows and describe them from there.
//!     let _ = app;
//! });
//! ```
//!
//! It also provides [`on_entity`] / [`on_entity_with`] (drive a gpui `Entity`
//! from an action with no per-action boilerplate), a [`PurviewAppExt`]
//! extension (`cx.purview()` to reach the [`PvApp`] from any view), and
//! [`PvApp`] / [`PvWindow`] newtypes that fix `Cx = gpui::App` and leave a gpui
//! app one way to describe a window: they wrap rather than alias because
//! `Window::blocks` is an inherent method, so an alias would leave the
//! imperative layer callable however carefully its handles were hidden. It
//! stays reachable through [`PvWindow::into_core`] for anyone who means it.
//!
//! # gpui version alignment
//!
//! This crate depends on `gpui = "0.2.2"`. Every crate in the graph must agree
//! on that version, or two incompatible gpui copies land in it and the `App`
//! types will not unify (the errors are cryptic). Installing the bridge once
//! per `App` is required.

#![warn(missing_docs)]

mod aliases;
mod ext;
mod handler;
mod install;
pub mod prelude;
mod project;
mod window;

pub use aliases::*;
pub use ext::PurviewAppExt;
pub use handler::{in_window, on_entity, on_entity_with};
pub use install::{BoundBridge, Bridge, HttpBridge};
pub use project::Project;
pub use window::{PvApp, PvWindow};
