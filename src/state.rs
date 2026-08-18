//! Global window state, operability computation, versioning, and the snapshot
//! serializer. Pure data and logic — locking, notifications, and thread
//! marshaling live in [`crate::handle`] and [`crate::notify`].

use std::collections::HashSet;

use indexmap::IndexMap;
use serde_json::Value;

use crate::{
    action::ActionSpec,
    block::{Block, Field, Severity},
    snapshot::{WindowOut, WindowsSnapshot},
};

/// One available action's listed metadata, compared to detect
/// `tools/list_changed` (name, title, and description all appear in
/// `tools/list`).
#[derive(PartialEq, Eq, PartialOrd, Ord)]
pub(crate) struct ActionSignature {
    name: String,
    title: String,
    description: String,
}

/// One operable window's tool surface: its id and its available actions' sigs.
#[derive(PartialEq, Eq, PartialOrd, Ord)]
pub(crate) struct WindowToolSignature {
    win_id: String,
    actions: Vec<ActionSignature>,
}

/// One window's internal state.
pub(crate) struct WindowState {
    pub title: String,
    pub modal: bool,
    pub owner_id: Option<String>,
    pub version: i64,
    pub summary: Option<String>,
    pub blocks: Vec<Block>,
    pub actions: IndexMap<String, ActionSpec>,
    block_seq: u64,
}

impl WindowState {
    pub(crate) fn new(title: String, modal: bool, owner_id: Option<String>) -> Self {
        WindowState {
            title,
            modal,
            owner_id,
            version: 1,
            summary: None,
            blocks: Vec::new(),
            actions: IndexMap::new(),
            block_seq: 0,
        }
    }

    pub(crate) fn alloc_block_id(&mut self) -> String {
        self.block_seq += 1;
        format!("b{}", self.block_seq)
    }

    /// Push a block with a freshly allocated id; returns that id.
    pub(crate) fn push_block(&mut self, mut block: Block) -> String {
        let id = self.alloc_block_id();
        block.set_id(id.clone());
        self.blocks.push(block);
        self.version += 1;
        id
    }

    pub(crate) fn block_index(&self, id: &str) -> Option<usize> {
        self.blocks.iter().position(|b| b.id() == id)
    }

    /// Remove a block by id; returns whether it existed (bumps version).
    pub(crate) fn remove_block(&mut self, id: &str) -> bool {
        if let Some(i) = self.block_index(id) {
            self.blocks.remove(i);
            self.version += 1;
            true
        } else {
            false
        }
    }

    /// Set a single field's value inside a `fields` block, addressed by label.
    /// Returns whether anything changed (skips version bump when equal).
    pub(crate) fn set_field(&mut self, block_id: &str, label: &str, value: Value) -> bool {
        let Some(i) = self.block_index(block_id) else {
            return false;
        };
        if let Block::Fields { items, .. } = &mut self.blocks[i] {
            if let Some(field) = items.iter_mut().find(|f| f.label == label) {
                if field.sensitive == Some(true) {
                    // Sensitive fields keep their redacted display; never store
                    // the plaintext.
                    return false;
                }
                if field.value == value {
                    return false;
                }
                field.value = value;
                self.version += 1;
                return true;
            }
            // Label not present: append a new field.
            items.push(Field {
                label: label.to_string(),
                value,
                sensitive: None,
            });
            self.version += 1;
            return true;
        }
        false
    }

    /// Set a `notice` block's severity and text.
    pub(crate) fn set_notice(&mut self, block_id: &str, severity: Severity, text: String) -> bool {
        let Some(i) = self.block_index(block_id) else {
            return false;
        };
        if let Block::Notice {
            severity: s,
            text: t,
            ..
        } = &mut self.blocks[i]
        {
            if *s == severity && *t == text {
                return false;
            }
            *s = severity;
            *t = text;
            self.version += 1;
            return true;
        }
        false
    }

    /// Append a row to a `table` block.
    pub(crate) fn push_row(&mut self, block_id: &str, cells: Vec<Value>) -> bool {
        let Some(i) = self.block_index(block_id) else {
            return false;
        };
        if let Block::Table { rows, .. } = &mut self.blocks[i] {
            rows.push(cells);
            self.version += 1;
            return true;
        }
        false
    }

    /// Push an item onto a `list` block.
    pub(crate) fn push_item(&mut self, block_id: &str, item: Value) -> bool {
        let Some(i) = self.block_index(block_id) else {
            return false;
        };
        if let Block::List { items, .. } = &mut self.blocks[i] {
            items.push(item);
            self.version += 1;
            return true;
        }
        false
    }

    /// Replace a whole row of a `table` block (out-of-range is a no-op).
    pub(crate) fn set_table_row(
        &mut self,
        block_id: &str,
        index: usize,
        cells: Vec<Value>,
    ) -> bool {
        let Some(i) = self.block_index(block_id) else {
            return false;
        };
        if let Block::Table { rows, .. } = &mut self.blocks[i]
            && let Some(row) = rows.get_mut(index)
        {
            if *row == cells {
                return false;
            }
            *row = cells;
            self.version += 1;
            return true;
        }
        false
    }

    /// Set a single cell of a `table` block (out-of-range is a no-op).
    pub(crate) fn set_table_cell(
        &mut self,
        block_id: &str,
        row: usize,
        col: usize,
        value: Value,
    ) -> bool {
        let Some(i) = self.block_index(block_id) else {
            return false;
        };
        if let Block::Table { rows, .. } = &mut self.blocks[i]
            && let Some(cell) = rows.get_mut(row).and_then(|r| r.get_mut(col))
        {
            if *cell == value {
                return false;
            }
            *cell = value;
            self.version += 1;
            return true;
        }
        false
    }

    /// Remove a row of a `table` block by index (out-of-range is a no-op).
    pub(crate) fn remove_table_row(&mut self, block_id: &str, index: usize) -> bool {
        let Some(i) = self.block_index(block_id) else {
            return false;
        };
        if let Block::Table { rows, .. } = &mut self.blocks[i]
            && index < rows.len()
        {
            rows.remove(index);
            self.version += 1;
            return true;
        }
        false
    }

    /// Remove every row of a `table` block (keeps its columns).
    pub(crate) fn clear_table_rows(&mut self, block_id: &str) -> bool {
        let Some(i) = self.block_index(block_id) else {
            return false;
        };
        if let Block::Table { rows, .. } = &mut self.blocks[i]
            && !rows.is_empty()
        {
            rows.clear();
            self.version += 1;
            return true;
        }
        false
    }

    /// Set the truncation window (§9) of a `table` block.
    pub(crate) fn set_table_truncation(&mut self, block_id: &str, offset: u64, total: u64) -> bool {
        let Some(i) = self.block_index(block_id) else {
            return false;
        };
        if let Block::Table {
            offset: o,
            total: t,
            ..
        } = &mut self.blocks[i]
        {
            if *o == Some(offset) && *t == Some(total) {
                return false;
            }
            *o = Some(offset);
            *t = Some(total);
            self.version += 1;
            return true;
        }
        false
    }

    /// Replace a single item of a `list` block (out-of-range is a no-op).
    pub(crate) fn set_list_item(&mut self, block_id: &str, index: usize, item: Value) -> bool {
        let Some(i) = self.block_index(block_id) else {
            return false;
        };
        if let Block::List { items, .. } = &mut self.blocks[i]
            && let Some(slot) = items.get_mut(index)
        {
            if *slot == item {
                return false;
            }
            *slot = item;
            self.version += 1;
            return true;
        }
        false
    }

    /// Remove an item of a `list` block by index (out-of-range is a no-op).
    pub(crate) fn remove_list_item(&mut self, block_id: &str, index: usize) -> bool {
        let Some(i) = self.block_index(block_id) else {
            return false;
        };
        if let Block::List { items, .. } = &mut self.blocks[i]
            && index < items.len()
        {
            items.remove(index);
            self.version += 1;
            return true;
        }
        false
    }

    /// Remove every item of a `list` block.
    pub(crate) fn clear_list_items(&mut self, block_id: &str) -> bool {
        let Some(i) = self.block_index(block_id) else {
            return false;
        };
        if let Block::List { items, .. } = &mut self.blocks[i]
            && !items.is_empty()
        {
            items.clear();
            self.version += 1;
            return true;
        }
        false
    }

    /// Set the truncation window (§9) of a `list` block.
    pub(crate) fn set_list_truncation(&mut self, block_id: &str, offset: u64, total: u64) -> bool {
        let Some(i) = self.block_index(block_id) else {
            return false;
        };
        if let Block::List {
            offset: o,
            total: t,
            ..
        } = &mut self.blocks[i]
        {
            if *o == Some(offset) && *t == Some(total) {
                return false;
            }
            *o = Some(offset);
            *t = Some(total);
            self.version += 1;
            return true;
        }
        false
    }

    /// Remove a single field of a `fields` block by label.
    pub(crate) fn remove_field(&mut self, block_id: &str, label: &str) -> bool {
        let Some(i) = self.block_index(block_id) else {
            return false;
        };
        if let Block::Fields { items, .. } = &mut self.blocks[i]
            && let Some(pos) = items.iter().position(|f| f.label == label)
        {
            items.remove(pos);
            self.version += 1;
            return true;
        }
        false
    }

    /// Mark a field sensitive (redacting its value, §4.5) or clear the flag.
    /// Redaction is one-way: turning it off does not restore the plaintext.
    pub(crate) fn set_field_sensitive(
        &mut self,
        block_id: &str,
        label: &str,
        sensitive: bool,
    ) -> bool {
        let Some(i) = self.block_index(block_id) else {
            return false;
        };
        if let Block::Fields { items, .. } = &mut self.blocks[i]
            && let Some(field) = items.iter_mut().find(|f| f.label == label)
        {
            if sensitive {
                let masked = Value::String("••••••".into());
                if field.sensitive == Some(true) && field.value == masked {
                    return false;
                }
                field.sensitive = Some(true);
                field.value = masked;
                self.version += 1;
                return true;
            }
            if field.sensitive.is_none() {
                return false;
            }
            field.sensitive = None;
            self.version += 1;
            return true;
        }
        false
    }

    /// Update a `media` block's source (MIME type and URL), keeping its `alt`.
    pub(crate) fn set_media(&mut self, block_id: &str, mime_type: String, url: String) -> bool {
        let Some(i) = self.block_index(block_id) else {
            return false;
        };
        if let Block::Media {
            mime_type: m,
            url: u,
            ..
        } = &mut self.blocks[i]
        {
            if *m == mime_type && *u == url {
                return false;
            }
            *m = mime_type;
            *u = url;
            self.version += 1;
            return true;
        }
        false
    }

    /// Set (or clear) a `media` block's `alt` description.
    pub(crate) fn set_media_alt(&mut self, block_id: &str, alt: Option<String>) -> bool {
        let Some(i) = self.block_index(block_id) else {
            return false;
        };
        if let Block::Media { alt: a, .. } = &mut self.blocks[i] {
            if *a == alt {
                return false;
            }
            *a = alt;
            self.version += 1;
            return true;
        }
        false
    }

    /// Replace an existing block in place, keeping its id.
    pub(crate) fn replace_block(&mut self, block_id: &str, mut block: Block) -> bool {
        let Some(i) = self.block_index(block_id) else {
            return false;
        };
        block.set_id(block_id.to_string());
        self.blocks[i] = block;
        self.version += 1;
        true
    }

    pub(crate) fn set_summary(&mut self, summary: Option<String>) -> bool {
        if self.summary == summary {
            return false;
        }
        self.summary = summary;
        self.version += 1;
        true
    }

    /// Remove every block. Block ids are still never reused (the sequence
    /// counter is not reset). Returns whether anything changed.
    pub(crate) fn clear_blocks(&mut self) -> bool {
        if self.blocks.is_empty() {
            return false;
        }
        self.blocks.clear();
        self.version += 1;
        true
    }

    /// Remove every action. Returns whether anything changed.
    pub(crate) fn clear_actions(&mut self) -> bool {
        if self.actions.is_empty() {
            return false;
        }
        self.actions.clear();
        self.version += 1;
        true
    }

    fn to_out(&self, id: &str) -> WindowOut {
        WindowOut {
            id: id.to_string(),
            title: self.title.clone(),
            modal: self.modal,
            owner_id: self.owner_id.clone(),
            version: self.version,
            summary: self.summary.clone(),
            blocks: self.blocks.clone(),
        }
    }
}

/// The whole application's window state.
pub(crate) struct AppState {
    pub windows: IndexMap<String, WindowState>,
    win_seq: u64,
}

impl AppState {
    pub(crate) fn new() -> Self {
        AppState {
            windows: IndexMap::new(),
            win_seq: 0,
        }
    }

    pub(crate) fn alloc_win_id(&mut self) -> String {
        self.win_seq += 1;
        format!("w{}", self.win_seq)
    }

    pub(crate) fn insert_window(&mut self, id: String, window: WindowState) {
        self.windows.insert(id, window);
    }

    /// Remove a window and every window transitively owned by it; returns
    /// whether the target existed.
    pub(crate) fn remove_window(&mut self, id: &str) -> bool {
        if !self.windows.contains_key(id) {
            return false;
        }
        let mut to_remove: Vec<String> = vec![id.to_string()];
        let mut i = 0;
        while i < to_remove.len() {
            let parent = to_remove[i].clone();
            for (child_id, w) in &self.windows {
                if w.owner_id.as_deref() == Some(parent.as_str())
                    && !to_remove.iter().any(|r| r == child_id)
                {
                    to_remove.push(child_id.clone());
                }
            }
            i += 1;
        }
        for rid in &to_remove {
            self.windows.shift_remove(rid);
        }
        true
    }

    /// The authoritative operable window id set (§2 / §10.2).
    pub(crate) fn operable(&self) -> Vec<String> {
        let owners_with_modal: HashSet<&str> = self
            .windows
            .values()
            .filter(|w| w.modal)
            .filter_map(|w| w.owner_id.as_deref())
            .collect();

        let candidates: Vec<&String> = self
            .windows
            .keys()
            .filter(|id| !owners_with_modal.contains(id.as_str()))
            .collect();

        let app_modal_exists = self
            .windows
            .values()
            .any(|w| w.modal && w.owner_id.is_none());

        if app_modal_exists {
            candidates
                .into_iter()
                .filter(|id| self.root_is_app_modal(id))
                .cloned()
                .collect()
        } else {
            candidates.into_iter().cloned().collect()
        }
    }

    /// Climb `owner_id` to the root and report whether the root is an app-level
    /// modal (`modal == true && owner_id == None`).
    fn root_is_app_modal(&self, id: &str) -> bool {
        let mut cur = id;
        loop {
            let Some(w) = self.windows.get(cur) else {
                return false;
            };
            match &w.owner_id {
                Some(parent) if self.windows.contains_key(parent) => cur = parent,
                _ => return w.modal && w.owner_id.is_none(),
            }
        }
    }

    /// A stable signature of the tool surface: operable windows plus each
    /// window's available actions and their listed metadata (name, title,
    /// description). Used to decide `tools/list_changed`, so editing an
    /// action's title/description also flips it.
    pub(crate) fn tools_signature(&self) -> Vec<WindowToolSignature> {
        let mut sig: Vec<WindowToolSignature> = self
            .operable()
            .into_iter()
            .map(|win_id| {
                let mut actions: Vec<ActionSignature> = self
                    .windows
                    .get(&win_id)
                    .map(|w| {
                        w.actions
                            .iter()
                            .filter(|(_, a)| a.available)
                            .map(|(name, a)| ActionSignature {
                                name: name.clone(),
                                title: a.title.clone(),
                                description: a.description.clone().unwrap_or_default(),
                            })
                            .collect()
                    })
                    .unwrap_or_default();
                actions.sort();
                WindowToolSignature { win_id, actions }
            })
            .collect();
        sig.sort();
        sig
    }

    /// Build the full `app://windows` snapshot (§4.2).
    pub(crate) fn snapshot(&self) -> WindowsSnapshot {
        WindowsSnapshot {
            operable_window_ids: self.operable(),
            windows: self.windows.iter().map(|(id, w)| w.to_out(id)).collect(),
        }
    }
}
