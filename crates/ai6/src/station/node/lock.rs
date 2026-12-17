//! The node lock: one holder of the Bohío node in a state directory.
//!
//! `ai6 theater serve` takes it for as long as it runs. `ai6 serve` serves the node on its own
//! threads only when it can take it, so a Station beside the service never answers on the
//! service's ports and a Station without the service still has a node.

use std::fs::{File, OpenOptions, TryLockError};
use std::io;
use std::path::{Path, PathBuf};

/// The lock file, in the state directory.
pub const LOCK_FILE: &str = "node.lock";

/// The node lock, held until this value is dropped or the process ends.
#[derive(Debug)]
pub struct NodeLock {
    file: File,
    path: PathBuf,
}

impl NodeLock {
    /// Takes the lock in `state_dir`; `None` when another process holds it.
    ///
    /// # Errors
    ///
    /// The lock file cannot be made or locked for a reason other than a holder.
    pub fn acquire(state_dir: &Path) -> io::Result<Option<Self>> {
        std::fs::create_dir_all(state_dir)?;
        let path = state_dir.join(LOCK_FILE);
        let file = OpenOptions::new()
            .create(true)
            .truncate(false)
            .read(true)
            .write(true)
            .open(&path)?;
        match file.try_lock() {
            Ok(()) => Ok(Some(Self { file, path })),
            Err(TryLockError::WouldBlock) => Ok(None),
            Err(TryLockError::Error(error)) => Err(error),
        }
    }

    /// Where the lock file is.
    #[must_use]
    pub fn path(&self) -> &Path {
        &self.path
    }
}

impl Drop for NodeLock {
    fn drop(&mut self) {
        let _ = self.file.unlock();
    }
}
