// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The Bohío node a Station's host serves: `ai6 theater serve`, or the Station itself when no
//! service holds the node lock.
//!
//! The node is the Bohío library linked into `ai6`, with AI6's own settings (the `[node]` table
//! of the `station` record), its own key (`node.key` in the state directory) and AI6's own
//! grants answering every connection and every stream. Nothing here reads a Bohío configuration
//! file.
//!
//! * [`settings`]: the `[node]` table, and the last good copy kept for a Registry that is dark.
//! * [`key`]: the node's Noise key, made at first start with no access but its owner's.
//! * [`lock`]: the one holder of the node in a state directory.
//! * [`local`]: grants made on the host, which need no Registry.
//! * [`trust`]: who may connect and what each may do, from the Registry's grants and the signed
//!   records of the Stations' nodes, with the last good copy kept for a dark Registry.
//! * [`audit`] and [`act`]: the node's events and every act AI6 starts over it, in the audit log.
//! * [`dial`] and [`refresh`]: the links the node keeps up, and the reads that keep it current.
//! * [`gateway`]: the link the node keeps to Universal Exports, and the way through it.
//! * [`serve`]: the listeners and the node's threads.
//! * [`shared_port`]: a Bohío link told apart by its first byte on the Station's own ports.
//! * [`theater`]: another Station's host as a Theater, over that Station's node.
//! * `made`: the node made in this process for a Theater that is reached by its own sources.

use std::fmt;

pub mod act;
#[cfg(feature = "cables-mcp")]
pub(crate) mod add;
pub mod audit;
mod carried;
pub mod dial;
pub mod gateway;
pub mod grant;
pub mod host;
pub mod key;
pub mod local;
pub mod lock;
pub(crate) mod made;
pub mod refresh;
pub mod repair;
pub mod roots;
pub mod run;
pub mod serve;
pub mod settings;
pub mod shared_port;
pub mod theater;
pub mod trust;

/// Why the node could not start or answer. The text names a path or an endpoint, never key
/// material.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NodeError(String);

impl NodeError {
    pub(crate) fn new(reason: impl Into<String>) -> Self {
        Self(reason.into())
    }
}

impl fmt::Display for NodeError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.0)
    }
}

impl std::error::Error for NodeError {}

/// How a Station hosts its node, as its check-in reports it.
pub const HOSTING_IN_PROCESS: &str = "in-process";

#[cfg(test)]
mod tests;
