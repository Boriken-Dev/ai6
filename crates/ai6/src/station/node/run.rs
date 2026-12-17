//! `ai6 theater serve`: the node as a process of its own.

use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use super::NodeError;
use super::local::LocalTrust;
use super::lock::NodeLock;
use super::serve::{NodeParts, Running, start};
use crate::station::limits::NodeLimits;

/// What the node process runs by.
#[non_exhaustive]
pub struct RunConfig {
    /// The Station's state directory.
    pub state_dir: PathBuf,
    /// The `[node]` table, as [`resolve`](super::settings::resolve) settled it.
    pub limits: NodeLimits,
}

impl RunConfig {
    /// A node of the Station whose state is in `state_dir`, run by `limits`.
    #[must_use]
    pub fn new(state_dir: impl Into<PathBuf>, limits: NodeLimits) -> Self {
        Self {
            state_dir: state_dir.into(),
            limits,
        }
    }
}

/// Serves the node until `stop` is set. `ready` is called once the node listens.
///
/// # Errors
///
/// Another process holds the node lock, or the node cannot start; nothing is served then.
pub fn run(
    config: RunConfig,
    stop: &AtomicBool,
    ready: impl FnOnce(&Running),
) -> Result<(), NodeError> {
    let RunConfig { state_dir, limits } = config;
    let _lock = NodeLock::acquire(&state_dir)
        .map_err(|error| NodeError::new(format!("{}: {error}", state_dir.display())))?
        .ok_or_else(|| NodeError::new("another process already serves this Station's node"))?;
    let trust = Arc::new(LocalTrust::new(&state_dir));
    let node = start(NodeParts::new(&state_dir, limits, trust.clone(), trust))?;
    ready(&node);
    while !stop.load(Ordering::SeqCst) {
        std::thread::sleep(Duration::from_millis(200));
    }
    node.stop();
    Ok(())
}
