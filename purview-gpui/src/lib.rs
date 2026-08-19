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
//!     // `app` is a `purview::AppHandle<App>`; declare windows/actions as usual.
//!     let _ = app;
//! });
//! ```
//!
//! It also provides [`on_entity`] / [`on_entity_with`] (drive a gpui `Entity`
//! from an action with no per-action boilerplate), a [`PurviewAppExt`]
//! extension (`cx.purview()` to reach the [`AppHandle`](purview::AppHandle)
//! from any view), and `Pv*` type aliases fixing `Cx = gpui::App`.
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

pub use aliases::*;
pub use ext::PurviewAppExt;
pub use handler::{on_entity, on_entity_with};
pub use install::{BoundBridge, Bridge, HttpBridge};
