//! The node's own key: a Noise identity in `node.key` in the state directory.
//!
//! It is not the Station's certificate: the node speaks Bohío's Noise proof, a key is not reused
//! across protocols, and the two rotate apart. The file is made at first start with no access but
//! its owner's (mode 0600 on Unix, the user's own access list on Windows) and read back after.

use std::path::{Path, PathBuf};

use cabuya::auth::{Identity, Method};
use coqui_peer::PeerId;

use super::NodeError;

/// The key file, in the state directory.
pub const KEY_FILE: &str = "node.key";

/// Where the node's key is kept.
#[must_use]
pub fn path(state_dir: &Path) -> PathBuf {
    state_dir.join(KEY_FILE)
}

/// The node's key, made when the file is not there.
///
/// # Errors
///
/// The state directory or the file cannot be made, or the file holds a key of another method. The
/// text never holds key material.
pub fn open(state_dir: &Path) -> Result<Identity, NodeError> {
    std::fs::create_dir_all(state_dir)
        .map_err(|error| NodeError::new(format!("{}: {error}", state_dir.display())))?;
    let file = path(state_dir);
    crate::private_file::open_link_key(&file, Method::DEFAULT)
        .map_err(|error| NodeError::new(format!("{}: {error}", file.display())))
}

/// The node's id, `sha256:` and the hash of its public key: what a client pins.
///
/// # Errors
///
/// As [`open`].
pub fn id(state_dir: &Path) -> Result<PeerId, NodeError> {
    open(state_dir).map(|identity| identity.peer_id())
}
