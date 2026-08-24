//! Everything a gpui app needs, in one import.
//!
//! ```ignore
//! use gpui::*;
//! use purview_gpui::prelude::*;
//! ```
//!
//! Nothing here clashes with `gpui`'s own prelude: the two handles that would
//! have (`Window`, `App`) are [`PvWindow`] and [`PvApp`].

pub use crate::{
    ActionError, Block, Bridge, Field, NoArgs, Outcome, Project, Projection, PurviewAppExt,
    PvAction, PvActions, PvApp, PvUi, PvWindow, Severity, WindowsSnapshot, in_window, on_entity,
    on_entity_with, on_ui,
};
