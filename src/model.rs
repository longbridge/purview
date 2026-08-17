//! Wire data for the protocol (§4.2 snapshot) and the action success result
//! (§5.4 `Outcome`).

use serde::Serialize;
use serde_json::Value;

use crate::block::{Block, to_value};

/// The `app://windows` snapshot (§4.2). Field names are camelCase on the wire.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct WindowsSnapshot {
    /// The sole authoritative set of currently operable window ids.
    pub operable_window_ids: Vec<String>,
    /// The currently foreground window id, if any.
    pub focused_window_id: Option<String>,
    /// All windows, each inlining its content.
    pub windows: Vec<WindowOut>,
}

/// A single window inside the snapshot.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct WindowOut {
    /// Globally unique, never-reused window id.
    pub id: String,
    /// Window title (human-readable).
    pub title: String,
    /// Whether the window is modal.
    pub modal: bool,
    /// Parent window id; `null` for a top-level or app-level modal window.
    pub owner_id: Option<String>,
    /// Optimistic-concurrency version (§7.1).
    pub version: i64,
    /// One-line summary of what the window currently shows.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub summary: Option<String>,
    /// Window content as a flat sequence of semantic blocks.
    pub blocks: Vec<Block>,
}

/// Action success result (§5.4). `openedWindowIds` is normally filled by the
/// library; set it explicitly with [`Outcome::opened`] only when the auto
/// tracking cannot see the open (e.g. a window opened from a spawned task).
#[derive(Debug, Clone, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Outcome {
    /// Human-readable result message.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub message: Option<String>,
    /// Ids of windows opened during the action (auto-tracked by the library).
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub opened_window_ids: Vec<String>,
    /// Tool-specific structured business result (shape declared by
    /// `.returns::<R>()`).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub result: Option<Value>,
}

impl Outcome {
    /// Build an outcome carrying just a message.
    pub fn message(msg: impl Into<String>) -> Self {
        Outcome {
            message: Some(msg.into()),
            opened_window_ids: Vec::new(),
            result: None,
        }
    }

    /// Explicitly set the ids of windows opened by this action. Overrides the
    /// library's automatic tracking for this outcome.
    pub fn opened<I, S>(mut self, ids: I) -> Self
    where
        I: IntoIterator<Item = S>,
        S: Into<String>,
    {
        self.opened_window_ids = ids.into_iter().map(Into::into).collect();
        self
    }

    /// Attach a tool-specific structured business result (its shape is
    /// described by the tool's `outputSchema` from `.returns::<R>()`).
    pub fn with(mut self, result: impl Serialize) -> Self {
        self.result = Some(to_value(result));
        self
    }

    /// Convert into the JSON placed in `structuredContent` (§5.4 / §12.3).
    pub(crate) fn to_structured(&self) -> Value {
        to_value(self)
    }

    /// Human-readable text mirror placed in `content` (§12.3).
    pub(crate) fn text_mirror(&self) -> String {
        self.message.clone().unwrap_or_default()
    }
}

impl From<&str> for Outcome {
    fn from(s: &str) -> Self {
        Outcome::message(s)
    }
}

impl From<String> for Outcome {
    fn from(s: String) -> Self {
        Outcome::message(s)
    }
}

impl From<()> for Outcome {
    fn from(_: ()) -> Self {
        Outcome::default()
    }
}
