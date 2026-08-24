//! Global window state, operability computation, versioning, and the snapshot
//! serializer. Pure data and logic — locking, notifications, and thread
//! marshaling live in [`crate::handle`] and [`crate::notify`].

use std::{collections::HashSet, mem::discriminant};

use indexmap::IndexMap;
use serde_json::Value;

use crate::{
    action::ActionSpec,
    block::{Block, Field, Severity},
    snapshot::{WindowOut, WindowsSnapshot},
};

/// Assign `value` to `slot`, reporting whether that was an actual change.
///
/// The block mutators are built from this: it is what makes "an equal write is
/// a no-op" (and so bumps no version, and notifies nobody) a property of one
/// function rather than a rule each mutator restates.
pub(crate) fn replace_if_new<T>(slot: &mut T, value: T) -> bool
where
    T: PartialEq,
{
    if *slot == value {
        return false;
    }
    *slot = value;
    true
}

/// Whether two blocks are the same kind, whatever their content — the test for
/// "the same logical block" when a window's blocks are replaced positionally.
fn same_kind(a: &Block, b: &Block) -> bool {
    discriminant(a) == discriminant(b)
}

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

    /// Run `f` against the block with this id, bumping `version` when it
    /// reports a change.
    ///
    /// Every block mutator goes through here, so "an unknown id is a no-op, a
    /// real change bumps the version, an equal write does not" is stated once
    /// rather than once per mutator. `f` returns whether it changed anything;
    /// it reports `false` for a block of the wrong type, which is how a handle
    /// whose block has since been replaced by another kind stays harmless.
    fn edit(&mut self, block_id: &str, f: impl FnOnce(&mut Block) -> bool) -> bool {
        let Some(i) = self.block_index(block_id) else {
            return false;
        };
        let changed = f(&mut self.blocks[i]);
        if changed {
            self.version += 1;
        }
        changed
    }

    /// Remove a block by id; returns whether it existed (bumps version).
    pub(crate) fn remove_block(&mut self, id: &str) -> bool {
        let Some(i) = self.block_index(id) else {
            return false;
        };
        self.blocks.remove(i);
        self.version += 1;
        true
    }

    /// Set a single field's value inside a `fields` block, addressed by label.
    /// Returns whether anything changed (skips version bump when equal).
    pub(crate) fn set_field(&mut self, block_id: &str, label: &str, value: Value) -> bool {
        self.edit(block_id, |b| {
            let Block::Fields { items, .. } = b else {
                return false;
            };
            match items.iter_mut().find(|f| f.label == label) {
                // Sensitive fields keep their redacted display; never store the
                // plaintext.
                Some(field) if field.sensitive == Some(true) => false,
                Some(field) => replace_if_new(&mut field.value, value),
                // Label not present: append a new field.
                None => {
                    items.push(Field {
                        label: label.to_string(),
                        value,
                        sensitive: None,
                    });
                    true
                }
            }
        })
    }

    /// Set a `notice` block's severity and text.
    pub(crate) fn set_notice(&mut self, block_id: &str, severity: Severity, text: String) -> bool {
        self.edit(block_id, |b| {
            let Block::Notice {
                severity: s,
                text: t,
                ..
            } = b
            else {
                return false;
            };
            // Non-short-circuiting `|`: both writes must land.
            replace_if_new(s, severity) | replace_if_new(t, text)
        })
    }

    /// Append a row to a `table` block.
    pub(crate) fn push_row(&mut self, block_id: &str, cells: Vec<Value>) -> bool {
        self.edit(block_id, |b| {
            let Block::Table { rows, .. } = b else {
                return false;
            };
            rows.push(cells);
            true
        })
    }

    /// Replace every row of a `table` block at once (keeps its columns).
    pub(crate) fn set_rows(&mut self, block_id: &str, new_rows: Vec<Vec<Value>>) -> bool {
        self.edit(block_id, |b| {
            let Block::Table { rows, .. } = b else {
                return false;
            };
            replace_if_new(rows, new_rows)
        })
    }

    /// Push an item onto a `list` block.
    pub(crate) fn push_item(&mut self, block_id: &str, item: Value) -> bool {
        self.edit(block_id, |b| {
            let Block::List { items, .. } = b else {
                return false;
            };
            items.push(item);
            true
        })
    }

    /// Replace every item of a `list` block at once.
    pub(crate) fn set_items(&mut self, block_id: &str, new_items: Vec<Value>) -> bool {
        self.edit(block_id, |b| {
            let Block::List { items, .. } = b else {
                return false;
            };
            replace_if_new(items, new_items)
        })
    }

    /// Replace a whole row of a `table` block (out-of-range is a no-op).
    pub(crate) fn set_table_row(
        &mut self,
        block_id: &str,
        index: usize,
        cells: Vec<Value>,
    ) -> bool {
        self.edit(block_id, |b| {
            let Block::Table { rows, .. } = b else {
                return false;
            };
            rows.get_mut(index)
                .is_some_and(|row| replace_if_new(row, cells))
        })
    }

    /// Set a single cell of a `table` block (out-of-range is a no-op).
    pub(crate) fn set_table_cell(
        &mut self,
        block_id: &str,
        row: usize,
        col: usize,
        value: Value,
    ) -> bool {
        self.edit(block_id, |b| {
            let Block::Table { rows, .. } = b else {
                return false;
            };
            rows.get_mut(row)
                .and_then(|r| r.get_mut(col))
                .is_some_and(|cell| replace_if_new(cell, value))
        })
    }

    /// Remove a row of a `table` block by index (out-of-range is a no-op).
    pub(crate) fn remove_table_row(&mut self, block_id: &str, index: usize) -> bool {
        self.edit(block_id, |b| {
            let Block::Table { rows, .. } = b else {
                return false;
            };
            if index >= rows.len() {
                return false;
            }
            rows.remove(index);
            true
        })
    }

    /// Remove every row of a `table` block (keeps its columns).
    pub(crate) fn clear_table_rows(&mut self, block_id: &str) -> bool {
        self.set_rows(block_id, Vec::new())
    }

    /// Set the truncation window (§9) of a `table` block.
    pub(crate) fn set_table_truncation(&mut self, block_id: &str, offset: u64, total: u64) -> bool {
        self.edit(block_id, |b| {
            let Block::Table {
                offset: o,
                total: t,
                ..
            } = b
            else {
                return false;
            };
            replace_if_new(o, Some(offset)) | replace_if_new(t, Some(total))
        })
    }

    /// Replace a single item of a `list` block (out-of-range is a no-op).
    pub(crate) fn set_list_item(&mut self, block_id: &str, index: usize, item: Value) -> bool {
        self.edit(block_id, |b| {
            let Block::List { items, .. } = b else {
                return false;
            };
            items
                .get_mut(index)
                .is_some_and(|slot| replace_if_new(slot, item))
        })
    }

    /// Remove an item of a `list` block by index (out-of-range is a no-op).
    pub(crate) fn remove_list_item(&mut self, block_id: &str, index: usize) -> bool {
        self.edit(block_id, |b| {
            let Block::List { items, .. } = b else {
                return false;
            };
            if index >= items.len() {
                return false;
            }
            items.remove(index);
            true
        })
    }

    /// Remove every item of a `list` block.
    pub(crate) fn clear_list_items(&mut self, block_id: &str) -> bool {
        self.set_items(block_id, Vec::new())
    }

    /// Set the truncation window (§9) of a `list` block.
    pub(crate) fn set_list_truncation(&mut self, block_id: &str, offset: u64, total: u64) -> bool {
        self.edit(block_id, |b| {
            let Block::List {
                offset: o,
                total: t,
                ..
            } = b
            else {
                return false;
            };
            replace_if_new(o, Some(offset)) | replace_if_new(t, Some(total))
        })
    }

    /// Remove a single field of a `fields` block by label.
    pub(crate) fn remove_field(&mut self, block_id: &str, label: &str) -> bool {
        self.edit(block_id, |b| {
            let Block::Fields { items, .. } = b else {
                return false;
            };
            let Some(pos) = items.iter().position(|f| f.label == label) else {
                return false;
            };
            items.remove(pos);
            true
        })
    }

    /// Mark a field sensitive (redacting its value, §4.5) or clear the flag.
    /// Redaction is one-way: turning it off does not restore the plaintext.
    pub(crate) fn set_field_sensitive(
        &mut self,
        block_id: &str,
        label: &str,
        sensitive: bool,
    ) -> bool {
        self.edit(block_id, |b| {
            let Block::Fields { items, .. } = b else {
                return false;
            };
            let Some(field) = items.iter_mut().find(|f| f.label == label) else {
                return false;
            };
            if !sensitive {
                return replace_if_new(&mut field.sensitive, None);
            }
            replace_if_new(&mut field.sensitive, Some(true))
                | replace_if_new(&mut field.value, Value::String("••••••".into()))
        })
    }

    /// Update a `media` block's source (MIME type and URL), keeping its `alt`.
    pub(crate) fn set_media(&mut self, block_id: &str, mime_type: String, url: String) -> bool {
        self.edit(block_id, |b| {
            let Block::Media {
                mime_type: m,
                url: u,
                ..
            } = b
            else {
                return false;
            };
            replace_if_new(m, mime_type) | replace_if_new(u, url)
        })
    }

    /// Set (or clear) a `media` block's `alt` description.
    pub(crate) fn set_media_alt(&mut self, block_id: &str, new_alt: Option<String>) -> bool {
        self.edit(block_id, |b| {
            let Block::Media { alt, .. } = b else {
                return false;
            };
            replace_if_new(alt, new_alt)
        })
    }

    /// Replace an existing block in place, keeping its id.
    ///
    /// The id is copied onto the incoming block first, so the comparison that
    /// follows is about content alone — replacing a block with an equal one is
    /// a no-op, like every other write.
    pub(crate) fn replace_block(&mut self, block_id: &str, mut block: Block) -> bool {
        block.set_id(block_id.to_string());
        self.edit(block_id, move |slot| replace_if_new(slot, block))
    }

    /// Show or hide one action in `tools/list` (§5.6). An unknown name is a
    /// no-op.
    ///
    /// Availability is not part of the window resource, so this bumps no
    /// version — it changes the tool surface, which the notifier detects on its
    /// own by comparing signatures.
    pub(crate) fn set_action_available(&mut self, name: &str, available: bool) -> bool {
        self.actions
            .get_mut(name)
            .is_some_and(|a| replace_if_new(&mut a.available, available))
    }

    pub(crate) fn set_summary(&mut self, summary: Option<String>) -> bool {
        let changed = replace_if_new(&mut self.summary, summary);
        if changed {
            self.version += 1;
        }
        changed
    }

    /// Replace every block with `new`, matched positionally so that ids
    /// survive.
    ///
    /// A block at the same position and of the same kind is the same logical
    /// block: it keeps its id and only its content is at stake, so `block.id`
    /// stays stable for an agent that referenced it (§4.4 / §10.3) and an
    /// unchanged description costs nothing. A kind change at a position is a
    /// different block and gets a fresh id, as does every appended one.
    ///
    /// This is what makes describing a whole window one write: the version
    /// bumps at most once, and no intermediate state is ever readable.
    pub(crate) fn set_blocks(&mut self, new: Vec<Block>) -> bool {
        let mut changed = self.blocks.len() != new.len();
        let mut next = Vec::with_capacity(new.len());
        for (i, mut block) in new.into_iter().enumerate() {
            if self.blocks.get(i).is_some_and(|old| same_kind(old, &block)) {
                block.set_id(self.blocks[i].id().to_string());
                changed |= self.blocks[i] != block;
            } else {
                block.set_id(self.alloc_block_id());
                changed = true;
            }
            next.push(block);
        }
        if changed {
            self.blocks = next;
            self.version += 1;
        }
        changed
    }

    /// Remove every block. Block ids are still never reused (the sequence
    /// counter is not reset). Returns whether anything changed.
    pub(crate) fn clear_blocks(&mut self) -> bool {
        self.set_blocks(Vec::new())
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
    ///
    /// Two rules, in order: a window that owns a modal is blocked by it, and
    /// once any app-level modal exists nothing outside its own chain is
    /// operable at all.
    pub(crate) fn operable(&self) -> Vec<String> {
        let owners_with_modal: HashSet<&str> = self
            .windows
            .values()
            .filter(|w| w.modal)
            .filter_map(|w| w.owner_id.as_deref())
            .collect();
        let app_modal_exists = self
            .windows
            .values()
            .any(|w| w.modal && w.owner_id.is_none());

        self.windows
            .keys()
            .filter(|id| !owners_with_modal.contains(id.as_str()))
            .filter(|id| !app_modal_exists || self.root_is_app_modal(id))
            .cloned()
            .collect()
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

#[cfg(test)]
mod tests {
    use super::*;

    fn window() -> WindowState {
        WindowState::new("W".into(), false, None)
    }

    fn ids(w: &WindowState) -> Vec<&str> {
        w.blocks.iter().map(|b| b.id()).collect()
    }

    #[test]
    fn a_changed_block_keeps_its_id() {
        let mut w = window();
        w.set_blocks(vec![Block::text("a"), Block::notice(Severity::Info, "n")]);
        assert_eq!(ids(&w), ["b1", "b2"]);

        // Same kinds in the same places: the same two logical blocks. An agent
        // that referenced b1 still means this block after the content moved.
        assert!(w.set_blocks(vec![Block::text("b"), Block::notice(Severity::Info, "n"),]));
        assert_eq!(ids(&w), ["b1", "b2"]);
    }

    #[test]
    fn an_equal_description_changes_nothing() {
        let mut w = window();
        w.set_blocks(vec![Block::text("a")]);
        let steady = w.version;
        assert!(!w.set_blocks(vec![Block::text("a")]));
        assert_eq!(w.version, steady);
    }

    #[test]
    fn a_different_kind_in_a_slot_is_a_different_block() {
        let mut w = window();
        w.set_blocks(vec![Block::text("a")]);
        assert!(w.set_blocks(vec![Block::notice(Severity::Error, "boom")]));
        // Ids are never reused, so the notice cannot be mistaken for the text
        // that used to sit there.
        assert_eq!(ids(&w), ["b2"]);
    }

    #[test]
    fn blocks_are_appended_and_truncated() {
        let mut w = window();
        w.set_blocks(vec![Block::text("a")]);
        assert!(w.set_blocks(vec![Block::text("a"), Block::text("b")]));
        assert_eq!(ids(&w), ["b1", "b2"]);
        assert!(w.set_blocks(vec![Block::text("a")]));
        assert_eq!(ids(&w), ["b1"]);
        assert!(w.set_blocks(Vec::new()));
        assert!(w.blocks.is_empty());
    }

    #[test]
    fn a_whole_window_costs_one_version_bump() {
        let mut w = window();
        let before = w.version;
        w.set_blocks(vec![
            Block::fields([("A", 1), ("B", 2)]),
            Block::text("t"),
            Block::notice(Severity::Info, "n"),
        ]);
        // Three blocks, one bump — that is the whole point of describing a
        // window instead of patching it.
        assert_eq!(w.version, before + 1);
    }
}
