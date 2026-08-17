//! Tool error object — protocol §7.4 / the `ToolError` in Appendix B.
//!
//! Failures are always returned via the MCP tool result's `isError: true` plus
//! a `structuredContent` object. `stale_state` / `blocked_by_modal` /
//! `window_not_found` / `action_not_available` are produced automatically by
//! the library's pre-checks; a handler typically only constructs
//! `validation_failed`.

use serde_json::Value;

/// Error returned by the `serve_*` entry points.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum ServeError {
    /// The MCP session failed to initialize.
    #[error("failed to initialize MCP session: {0}")]
    Initialize(Box<rmcp::service::ServerInitializeError>),
    /// The server task failed to join.
    #[error("server task join error: {0}")]
    Join(#[from] tokio::task::JoinError),
    /// A transport / I/O error.
    #[error("i/o error: {0}")]
    Io(#[from] std::io::Error),
}

impl From<rmcp::service::ServerInitializeError> for ServeError {
    fn from(e: rmcp::service::ServerInitializeError) -> Self {
        ServeError::Initialize(Box::new(e))
    }
}

/// Protocol error codes (§7.4).
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ErrorCode {
    /// `expectedVersion` did not match the current version.
    StaleState,
    /// Input validation failed.
    ValidationFailed,
    /// The target window is blocked by a modal.
    BlockedByModal,
    /// The window has been closed or does not exist.
    WindowNotFound,
    /// The window-level action is currently unavailable.
    ActionNotAvailable,
    /// The operation timed out before landing.
    ActionTimeout,
}

impl ErrorCode {
    /// The wire string for this code.
    pub fn as_str(self) -> &'static str {
        match self {
            ErrorCode::StaleState => "stale_state",
            ErrorCode::ValidationFailed => "validation_failed",
            ErrorCode::BlockedByModal => "blocked_by_modal",
            ErrorCode::WindowNotFound => "window_not_found",
            ErrorCode::ActionNotAvailable => "action_not_available",
            ErrorCode::ActionTimeout => "action_timeout",
        }
    }
}

/// A single field-level validation error (§7.3).
#[derive(Debug, Clone, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FieldError {
    /// The offending tool parameter name.
    pub field: String,
    /// The error message for that field.
    pub error: String,
}

/// A tool error object.
#[derive(Debug, Clone, thiserror::Error, serde::Serialize)]
#[error("{message}")]
#[non_exhaustive]
#[serde(rename_all = "camelCase")]
pub struct ActionError {
    /// The error code.
    pub code: ErrorCode,
    /// Human-readable message.
    pub message: String,
    /// Present when `code == StaleState`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub current_version: Option<i64>,
    /// Present when `code == ValidationFailed`.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub fields: Vec<FieldError>,
}

impl ActionError {
    /// Single-field validation failure (§7.3).
    pub fn field(field: impl Into<String>, error: impl Into<String>) -> Self {
        let f = FieldError {
            field: field.into(),
            error: error.into(),
        };
        ActionError {
            code: ErrorCode::ValidationFailed,
            message: "input validation failed".into(),
            current_version: None,
            fields: vec![f],
        }
    }

    /// Multi-field validation failure (§7.3).
    pub fn validation<I, F, E>(fields: I) -> Self
    where
        I: IntoIterator<Item = (F, E)>,
        F: Into<String>,
        E: Into<String>,
    {
        let fields: Vec<FieldError> = fields
            .into_iter()
            .map(|(f, e)| FieldError {
                field: f.into(),
                error: e.into(),
            })
            .collect();
        ActionError {
            code: ErrorCode::ValidationFailed,
            message: format!("submission rejected: {} field(s) invalid", fields.len()),
            current_version: None,
            fields,
        }
    }

    /// The target window is blocked by a modal.
    pub fn blocked_by_modal() -> Self {
        Self::simple(
            ErrorCode::BlockedByModal,
            "target window is blocked by a modal",
        )
    }

    /// The window has been closed or does not exist.
    pub fn window_not_found() -> Self {
        Self::simple(
            ErrorCode::WindowNotFound,
            "window has been closed or does not exist",
        )
    }

    /// The window-level action is currently unavailable.
    pub fn action_not_available() -> Self {
        Self::simple(
            ErrorCode::ActionNotAvailable,
            "window action is currently unavailable",
        )
    }

    /// The operation timed out before landing.
    pub fn action_timeout() -> Self {
        Self::simple(
            ErrorCode::ActionTimeout,
            "operation timed out before landing",
        )
    }

    /// Version conflict (usually produced by the library; `current_version` is
    /// the window's current version).
    pub fn stale_state(current_version: i64) -> Self {
        ActionError {
            code: ErrorCode::StaleState,
            message: "expectedVersion mismatch: the view has changed".into(),
            current_version: Some(current_version),
            fields: Vec::new(),
        }
    }

    /// Custom error code plus message.
    pub fn custom(code: ErrorCode, message: impl Into<String>) -> Self {
        ActionError {
            code,
            message: message.into(),
            current_version: None,
            fields: Vec::new(),
        }
    }

    fn simple(code: ErrorCode, message: impl Into<String>) -> Self {
        ActionError {
            code,
            message: message.into(),
            current_version: None,
            fields: Vec::new(),
        }
    }

    /// Convert into the JSON placed in `structuredContent` (§7.4).
    pub(crate) fn to_structured(&self) -> Value {
        serde_json::to_value(self).unwrap_or(Value::Null)
    }
}
