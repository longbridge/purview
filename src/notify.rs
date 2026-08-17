//! Peer registry plus the notifier task that turns internal "dirty" signals
//! into `resources/updated` and `tools/list_changed` broadcasts (§6 / §10.1).

use std::{
    sync::{Arc, Mutex},
    time::Duration,
};

use rmcp::{Peer, model::ResourceUpdatedNotificationParam, service::RoleServer};
use tokio::sync::mpsc::UnboundedReceiver;

use crate::handle::Inner;

/// The canonical resource uri (§4.1).
pub(crate) const WINDOWS_URI: &str = "app://windows";

/// Debounce window: after the first dirty signal we wait this long for a burst
/// of rapid mutations to settle, so a multi-step build (`open` + several
/// `add_*` + `action`, or a `clear_*` + rebuild) collapses into a single
/// broadcast. It also shrinks the window in which a concurrent reader could
/// observe a half-built window. Small enough to be imperceptible to an agent.
const DEBOUNCE: Duration = Duration::from_millis(10);

/// Registry of connected peers; notifications are broadcast to all of them
/// (multi-session, §10.1).
#[derive(Clone, Default)]
pub(crate) struct Broadcaster {
    peers: Arc<Mutex<Vec<Peer<RoleServer>>>>,
}

impl Broadcaster {
    pub(crate) fn new() -> Self {
        Broadcaster {
            peers: Arc::new(Mutex::new(Vec::new())),
        }
    }

    pub(crate) fn register(&self, peer: Peer<RoleServer>) {
        self.peers.lock().expect("peers mutex poisoned").push(peer);
    }

    fn snapshot(&self) -> Vec<Peer<RoleServer>> {
        self.peers.lock().expect("peers mutex poisoned").clone()
    }
}

/// Drain "dirty" signals and broadcast. Always sends `resources/updated`;
/// additionally sends `tools/list_changed` whenever the tool surface changed.
pub(crate) async fn run_notifier<Cx>(inner: Arc<Inner<Cx>>, mut rx: UnboundedReceiver<()>) {
    let mut last_sig = inner
        .state
        .lock()
        .expect("state mutex poisoned")
        .tools_signature();

    while rx.recv().await.is_some() {
        // Debounce: let a burst of rapid mutations settle, then coalesce every
        // signal enqueued during the window into this single round.
        tokio::time::sleep(DEBOUNCE).await;
        while rx.try_recv().is_ok() {}

        let sig = inner
            .state
            .lock()
            .expect("state mutex poisoned")
            .tools_signature();
        let tools_changed = sig != last_sig;
        last_sig = sig;

        for peer in inner.broadcaster.snapshot() {
            let _ = peer
                .notify_resource_updated(ResourceUpdatedNotificationParam::new(WINDOWS_URI))
                .await;
            if tools_changed {
                let _ = peer.notify_tool_list_changed().await;
            }
        }
    }
}
