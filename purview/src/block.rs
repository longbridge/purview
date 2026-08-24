//! Semantic blocks (`Block`) and their field types — protocol §4.4 / Appendix
//! B.
//!
//! `block.id` is a pure internal detail: the developer never names blocks. The
//! library assigns a window-unique, monotonic, never-reused id (`b{n}`) when a
//! block is inserted, and serializes it as `block.id` on the wire so the agent
//! can reference blocks (conforms to §4.4 / §10.3).

use serde::Serialize;
use serde_json::Value;

/// Convert any `Serialize` value into the protocol `any` value (internal; a
/// conversion failure falls back to `Null` rather than panicking).
pub(crate) fn to_value<T>(v: T) -> Value
where
    T: Serialize,
{
    serde_json::to_value(v).unwrap_or(Value::Null)
}

/// Severity level of a `notice` block (§4.4).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Severity {
    /// Informational.
    Info,
    /// Warning.
    Warn,
    /// Error.
    Error,
    /// Success.
    Success,
}

/// A single key/value item inside a `fields` block.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Field {
    /// Human-readable field label.
    pub label: String,
    /// Current value (any JSON).
    pub value: Value,
    /// `true` when the value has been redacted (§4.5).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub sensitive: Option<bool>,
}

impl Field {
    /// Plain field; the value accepts any `Serialize`.
    pub fn new(label: impl Into<String>, value: impl Serialize) -> Self {
        Field {
            label: label.into(),
            value: to_value(value),
            sensitive: None,
        }
    }

    /// Sensitive field: the value is fixed to `••••••` and marked
    /// `sensitive: true` (plaintext never reaches the agent context, §4.5).
    pub fn sensitive(label: impl Into<String>) -> Self {
        Field {
            label: label.into(),
            value: Value::String("••••••".into()),
            sensitive: Some(true),
        }
    }

    /// Custom redacted display (e.g. `••1234`), still marked `sensitive: true`.
    pub fn masked(label: impl Into<String>, shown: impl Into<String>) -> Self {
        Field {
            label: label.into(),
            value: Value::String(shown.into()),
            sensitive: Some(true),
        }
    }
}

/// A `(label, value)` tuple can be used directly as a field; the value accepts
/// any `Serialize`.
impl<L, V> From<(L, V)> for Field
where
    L: Into<String>,
    V: Serialize,
{
    fn from((label, value): (L, V)) -> Self {
        Field::new(label, value)
    }
}

/// One semantic block. The `id` is assigned by the library (constructors leave
/// it empty; it is filled in when the block is inserted into a window).
///
/// Note: this enum **deliberately** uses internal tagging
/// `#[serde(tag = "type")]` — this is the wire format mandated by MCP GUI
/// Bridge protocol §4.4 (`{"type":"text","id":...,"text":...}`). It cannot use
/// serde's default external tagging without violating the protocol and breaking
/// agent interop. This is the single documented exception to the
/// the repo's `docs/code-style.md` "no tag=\"type\"" rule (that rule targets
/// WASM binary size and does not apply to this server crate).
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(
    tag = "type",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub enum Block {
    /// A paragraph of text.
    Text {
        /// Block id (library-assigned).
        id: String,
        /// The text content.
        text: String,
    },
    /// A group of key/value fields.
    Fields {
        /// Block id (library-assigned).
        id: String,
        /// The field items.
        items: Vec<Field>,
    },
    /// A table.
    Table {
        /// Block id (library-assigned).
        id: String,
        /// Column headers, left to right.
        columns: Vec<String>,
        /// Row data; `rows[i][j]` aligns with `columns[j]`.
        rows: Vec<Vec<Value>>,
        /// Offset of the first row when truncated (§9); defaults to absent (0).
        #[serde(skip_serializing_if = "Option::is_none")]
        offset: Option<u64>,
        /// Total row count when truncated (§9).
        #[serde(skip_serializing_if = "Option::is_none")]
        total: Option<u64>,
    },
    /// A list.
    List {
        /// Block id (library-assigned).
        id: String,
        /// List items.
        items: Vec<Value>,
        /// `true` for an ordered list.
        #[serde(skip_serializing_if = "Option::is_none")]
        ordered: Option<bool>,
        /// Offset of the first item when truncated (§9).
        #[serde(skip_serializing_if = "Option::is_none")]
        offset: Option<u64>,
        /// Total item count when truncated (§9).
        #[serde(skip_serializing_if = "Option::is_none")]
        total: Option<u64>,
    },
    /// A fallback block carrying an arbitrary structured payload.
    Custom {
        /// Block id (library-assigned).
        id: String,
        /// Arbitrary payload.
        payload: Value,
    },
    /// A status / notice block.
    Notice {
        /// Block id (library-assigned).
        id: String,
        /// Severity level.
        severity: Severity,
        /// Notice text.
        text: String,
    },
    /// Read-side rich media: an image / screenshot / chart.
    Media {
        /// Block id (library-assigned).
        id: String,
        /// MIME type, e.g. `image/png`.
        mime_type: String,
        /// Where to fetch it: an `https://`, `file://`, or inline
        /// `data:<mime>;base64,…` URL.
        url: String,
        /// Text description — the semantic fallback for the agent.
        #[serde(skip_serializing_if = "Option::is_none")]
        alt: Option<String>,
    },
}

impl Block {
    /// Build a `text` block.
    pub fn text(text: impl Into<String>) -> Block {
        Block::Text {
            id: String::new(),
            text: text.into(),
        }
    }

    /// Build a `fields` block from any iterable of items convertible to
    /// `Field`.
    pub fn fields<I, F>(items: I) -> Block
    where
        I: IntoIterator<Item = F>,
        F: Into<Field>,
    {
        Block::Fields {
            id: String::new(),
            items: items.into_iter().map(Into::into).collect(),
        }
    }

    /// Build a `table` block. Cells accept any `Serialize`.
    pub fn table<C, R, Row, Cell>(columns: C, rows: R) -> Block
    where
        C: IntoIterator<Item = Cell>,
        Cell: Into<String>,
        R: IntoIterator<Item = Row>,
        Row: IntoIterator,
        <Row as IntoIterator>::Item: Serialize,
    {
        Block::Table {
            id: String::new(),
            columns: columns.into_iter().map(Into::into).collect(),
            rows: rows
                .into_iter()
                .map(|row| row.into_iter().map(to_value).collect())
                .collect(),
            offset: None,
            total: None,
        }
    }

    /// Build a truncated `table` block (§9): `rows` is the shown window,
    /// starting at `offset`, out of `total` rows overall.
    pub fn table_truncated<C, R, Row, Cell>(columns: C, rows: R, offset: u64, total: u64) -> Block
    where
        C: IntoIterator<Item = Cell>,
        Cell: Into<String>,
        R: IntoIterator<Item = Row>,
        Row: IntoIterator,
        <Row as IntoIterator>::Item: Serialize,
    {
        let mut block = Block::table(columns, rows);
        if let Block::Table {
            offset: o,
            total: t,
            ..
        } = &mut block
        {
            *o = Some(offset);
            *t = Some(total);
        }
        block
    }

    /// Build an unordered `list` block. Items accept any `Serialize`.
    pub fn list<I, T>(items: I) -> Block
    where
        I: IntoIterator<Item = T>,
        T: Serialize,
    {
        Block::List {
            id: String::new(),
            items: items.into_iter().map(to_value).collect(),
            ordered: None,
            offset: None,
            total: None,
        }
    }

    /// Build an ordered `list` block. Items accept any `Serialize`.
    pub fn ordered_list<I, T>(items: I) -> Block
    where
        I: IntoIterator<Item = T>,
        T: Serialize,
    {
        Block::List {
            id: String::new(),
            items: items.into_iter().map(to_value).collect(),
            ordered: Some(true),
            offset: None,
            total: None,
        }
    }

    /// Build a truncated `list` block (§9): `items` is the shown window,
    /// starting at `offset`, out of `total` items overall. `ordered` selects an
    /// ordered (`1. 2. 3.`) or unordered list.
    pub fn list_truncated<I, T>(items: I, ordered: bool, offset: u64, total: u64) -> Block
    where
        I: IntoIterator<Item = T>,
        T: Serialize,
    {
        Block::List {
            id: String::new(),
            items: items.into_iter().map(to_value).collect(),
            ordered: ordered.then_some(true),
            offset: Some(offset),
            total: Some(total),
        }
    }

    /// Build a `notice` block.
    pub fn notice(severity: Severity, text: impl Into<String>) -> Block {
        Block::Notice {
            id: String::new(),
            severity,
            text: text.into(),
        }
    }

    /// Build a `custom` block. The payload accepts any `Serialize`.
    pub fn custom(payload: impl Serialize) -> Block {
        Block::Custom {
            id: String::new(),
            payload: to_value(payload),
        }
    }

    /// Build a `media` block (read-side rich media: image / screenshot /
    /// chart). `url` may be `https://`, `file://`, or an inline
    /// `data:<mime>;base64,…` URL; `alt` starts empty — see
    /// [`with_alt`](Self::with_alt).
    pub fn media(mime_type: impl Into<String>, url: impl Into<String>) -> Block {
        Block::Media {
            id: String::new(),
            mime_type: mime_type.into(),
            url: url.into(),
            alt: None,
        }
    }

    /// Attach a text description to a `media` block — the semantic fallback for
    /// an agent that cannot see the image.
    ///
    /// A no-op on any other kind of block, like every other operation the crate
    /// offers against the wrong type. It exists as a builder step so that a
    /// whole [`Projection`](crate::Projection) can be described in one
    /// expression, alt text and all.
    pub fn with_alt(mut self, alt: impl Into<String>) -> Block {
        if let Block::Media { alt: slot, .. } = &mut self {
            *slot = Some(alt.into());
        }
        self
    }

    /// The block's current id.
    pub(crate) fn id(&self) -> &str {
        match self {
            Block::Text { id, .. }
            | Block::Fields { id, .. }
            | Block::Table { id, .. }
            | Block::List { id, .. }
            | Block::Custom { id, .. }
            | Block::Notice { id, .. }
            | Block::Media { id, .. } => id,
        }
    }

    /// Set the block's id (internal: called on insert or replace).
    pub(crate) fn set_id(&mut self, new_id: String) {
        match self {
            Block::Text { id, .. }
            | Block::Fields { id, .. }
            | Block::Table { id, .. }
            | Block::List { id, .. }
            | Block::Custom { id, .. }
            | Block::Notice { id, .. }
            | Block::Media { id, .. } => *id = new_id,
        }
    }
}
