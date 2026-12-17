//! The nodes this one keeps a link to: the `[node] dial` entries, resolved by the signed node
//! records in the Registry.
//!
//! An entry is `headquarters`, which is whichever Station holds the lease now, or a Station ID.
//! A target is found when the Station published a node record with an endpoint; a host that cannot
//! take inbound connections publishes none and is reached through the link it dials.

use std::collections::BTreeMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread::JoinHandle;

use bohio::config::DialConfig;
use bohio::node::Node;
use coqui_peer::PeerId;

use super::trust::Snapshot;

/// The word that means the Station holding the Headquarters lease.
pub const HEADQUARTERS: &str = "headquarters";

/// One node to keep a link to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Target {
    /// The `dial` entry that named it.
    pub entry: String,
    /// The node's id, which the link is proven against.
    pub peer: PeerId,
    /// Where it listens.
    pub endpoint: String,
}

/// The targets `entries` name by `snapshot`; an entry whose Station published no node record or no
/// endpoint, or is this Station, has none now.
#[must_use]
pub fn targets(snapshot: &Snapshot, entries: &[String], own_station: &str) -> Vec<Target> {
    let mut found = Vec::new();
    for entry in entries {
        let station = if entry == HEADQUARTERS {
            match &snapshot.headquarters {
                Some(station) => station.as_str(),
                None => continue,
            }
        } else {
            entry.as_str()
        };
        if station == own_station {
            continue;
        }
        let Some(node) = snapshot.nodes.iter().find(|node| node.station == station) else {
            continue;
        };
        let (Some(endpoint), Ok(peer)) = (node.endpoints.first(), node.node_id.parse::<PeerId>())
        else {
            continue;
        };
        found.push(Target {
            entry: entry.clone(),
            peer,
            endpoint: endpoint.clone(),
        });
    }
    found
}

struct Active {
    target: Target,
    stop: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
}

impl Active {
    fn end(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

/// The links this node keeps up: one thread per target, ended when its target changes or goes.
pub struct Dialer {
    node: Arc<Node>,
    active: BTreeMap<String, Active>,
}

impl Dialer {
    /// A dialer that keeps links with `node`.
    #[must_use]
    pub fn new(node: Arc<Node>) -> Self {
        Self {
            node,
            active: BTreeMap::new(),
        }
    }

    /// Makes what is kept up match `wanted`: a target new or changed is dialed, one gone is let
    /// go.
    pub fn follow(&mut self, wanted: &[Target]) {
        let gone: Vec<String> = self
            .active
            .iter()
            .filter(|(entry, held)| {
                !wanted
                    .iter()
                    .any(|target| &target.entry == *entry && target == &held.target)
            })
            .map(|(entry, _)| entry.clone())
            .collect();
        for entry in gone {
            if let Some(mut held) = self.active.remove(&entry) {
                held.end();
            }
        }
        for target in wanted {
            if self.active.contains_key(&target.entry) {
                continue;
            }
            let stop = Arc::new(AtomicBool::new(false));
            let thread = {
                let node = Arc::clone(&self.node);
                let stop = Arc::clone(&stop);
                let target = target.clone();
                std::thread::spawn(move || {
                    node.run_dial(
                        &target.peer,
                        &target.endpoint,
                        &DialConfig::default(),
                        &stop,
                    );
                })
            };
            self.active.insert(
                target.entry.clone(),
                Active {
                    target: target.clone(),
                    stop,
                    thread: Some(thread),
                },
            );
        }
    }

    /// The entries that have a link kept up.
    #[must_use]
    pub fn entries(&self) -> Vec<String> {
        self.active.keys().cloned().collect()
    }
}

impl Drop for Dialer {
    fn drop(&mut self) {
        for held in self.active.values_mut() {
            held.stop.store(true, Ordering::SeqCst);
        }
        for held in self.active.values_mut() {
            held.end();
        }
    }
}
