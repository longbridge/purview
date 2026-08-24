//! [`Projection`]: a whole window's agent-facing surface, as one value.

use crate::block::Block;

/// What a window looks like to an agent right now — its summary, its blocks,
/// and which of its registered actions are on offer.
///
/// Applied with [`Window::set_projection`](crate::Window::set_projection),
/// which takes the state lock once, bumps `version` once, and notifies once.
/// A projection is therefore the unit in which a window changes: an agent can
/// never read half of one.
///
/// Summary and blocks are **replaced** — this value is the whole description,
/// so a projection that mentions no summary has none. Action availability is a
/// **switch** on actions registered elsewhere: [`enable`](Self::enable) says
/// what to change and leaves everything else as registered. That asymmetry is
/// deliberate — blocks are anonymous and positional, so one value can describe
/// them all, while actions carry schemas and handlers that no projection could
/// re-declare.
///
/// # Examples
///
/// ```
/// use purview::{Block, GuiBridge, Projection, Severity};
///
/// let (_bridge, app) = GuiBridge::headless().build();
/// let win = app.open("Order");
/// win.set_projection(
///     Projection::new()
///         .summary("Editing order #12345")
///         .block(Block::fields([
///             ("Recipient", "Alice"),
///             ("Amount", "$100.00"),
///         ]))
///         .block(Block::notice(Severity::Success, "Ready to submit")),
/// );
/// ```
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Projection {
    pub(crate) summary: Option<String>,
    pub(crate) blocks: Vec<Block>,
    pub(crate) switches: Vec<(String, bool)>,
}

impl Projection {
    /// An empty projection: no summary, no blocks, nothing switched.
    pub fn new() -> Projection {
        Projection::default()
    }

    /// Set the window's one-line summary.
    pub fn summary(mut self, summary: impl Into<String>) -> Self {
        self.summary = Some(summary.into());
        self
    }

    /// Append one block.
    pub fn block(mut self, block: Block) -> Self {
        self.blocks.push(block);
        self
    }

    /// Append several blocks.
    pub fn blocks(mut self, blocks: impl IntoIterator<Item = Block>) -> Self {
        self.blocks.extend(blocks);
        self
    }

    /// Offer, or stop offering, one already-registered action (§5.6).
    ///
    /// Unmentioned actions keep whatever they were registered with, and an
    /// unknown name is a no-op — the same rule the rest of the crate follows.
    pub fn enable(mut self, action: impl Into<String>, enabled: bool) -> Self {
        self.switches.push((action.into(), enabled));
        self
    }
}
