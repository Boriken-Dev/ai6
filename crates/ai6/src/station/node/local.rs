//! Grants made on the host itself, for bootstrap and for the way in when the Registry cannot be
//! reached (`ai6 theater grant`).
//!
//! They are a file in the node's directory, read again at every question when it changed, and
//! they merge with the Registry's grants. A grant made here is audited at the node's next contact
//! with the Registry (`station.host.grant.local`).

use std::io;
use std::path::{Path, PathBuf};

use bohio::policy::Grant;
use serde::{Deserialize, Serialize};

use super::{NodeError, grant, settings};

/// The file of local grants, in the node's directory.
pub const LOCAL_FILE: &str = "local-grants.json";

/// One grant made on this host.
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LocalGrant {
    /// The peer's Bohío id, `sha256:` and 64 hex digits.
    pub peer: String,
    /// Bohío's permission names.
    pub allow: Vec<String>,
    /// The directories file operations are confined to.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub fs_roots: Vec<String>,
    /// The programs `exec` and `shell` may start; empty lets them run any.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub programs: Vec<String>,
    /// Where `forward.connect` may reach; none allows nothing.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub forward_connect: Vec<String>,
    /// What `forward.listen` may bind; none allows nothing.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub forward_listen: Vec<String>,
    /// When the grant ends, as Unix seconds; none does not end.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expires_at: Option<f64>,
    /// When it was made, as Unix seconds.
    pub issued_at: f64,
    /// Whether the Registry has been told of it.
    #[serde(default)]
    pub audited: bool,
}

impl LocalGrant {
    /// A grant of `allow` to `peer`, made at `now`.
    #[must_use]
    pub fn new(peer: impl Into<String>, allow: Vec<String>, now: f64) -> Self {
        Self {
            peer: peer.into(),
            allow,
            fs_roots: Vec::new(),
            programs: Vec::new(),
            forward_connect: Vec::new(),
            forward_listen: Vec::new(),
            expires_at: None,
            issued_at: now,
            audited: false,
        }
    }

    /// Whether the grant still holds at `now`.
    #[must_use]
    pub fn live(&self, now: f64) -> bool {
        self.expires_at.is_none_or(|end| now < end)
    }

    /// The Bohío grant this says.
    ///
    /// # Errors
    ///
    /// An unknown permission name.
    pub fn grant(&self) -> Result<Grant, String> {
        grant::build(
            &self.allow,
            &self.fs_roots,
            &self.programs,
            &self.forward_connect,
            &self.forward_listen,
        )
    }
}

/// The local grants of one node directory. The file is read at every question: it is small, and a
/// grant taken away must stop applying at the next one.
#[derive(Debug)]
pub struct LocalGrants {
    path: PathBuf,
}

impl LocalGrants {
    /// The local grants of the node whose state directory is `state_dir`.
    #[must_use]
    pub fn new(state_dir: &Path) -> Self {
        Self {
            path: settings::dir(state_dir).join(LOCAL_FILE),
        }
    }

    /// Where the file is.
    #[must_use]
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Every grant in the file, live or not. No file holds none; a file that cannot be read or
    /// understood is an error, so a question about it fails closed.
    ///
    /// # Errors
    ///
    /// The file exists and cannot be read, or is not a list of grants.
    pub fn all(&self) -> io::Result<Vec<LocalGrant>> {
        let bytes = match std::fs::read(&self.path) {
            Ok(bytes) => bytes,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
            Err(error) => return Err(error),
        };
        serde_json::from_slice(&bytes).map_err(|_| {
            io::Error::new(
                io::ErrorKind::InvalidData,
                "the local grants file is not a list of grants",
            )
        })
    }

    /// The grant `peer` holds from this file at `now`: its live grants together. `None` when it
    /// holds none; a grant that names no permission of this build is left out.
    ///
    /// # Errors
    ///
    /// As [`all`](Self::all).
    pub fn grant_of(&self, peer: &str, now: f64) -> io::Result<Option<Grant>> {
        let mut grants = Vec::new();
        for entry in self
            .all()?
            .iter()
            .filter(|entry| entry.peer == peer && entry.live(now))
        {
            match entry.grant() {
                Ok(one) => grants.push(one),
                Err(error) => {
                    tracing::warn!(%error, "a local grant names something Bohío does not have")
                }
            }
        }
        Ok((!grants.is_empty()).then(|| grant::union(&grants)))
    }

    /// Makes `new` hold, replacing what `new.peer` held from this file.
    ///
    /// # Errors
    ///
    /// An unknown permission, an id that is not `sha256:` and 64 hex digits, or the file cannot
    /// be written.
    pub fn add(&self, new: LocalGrant) -> Result<(), NodeError> {
        new.grant().map_err(NodeError::new)?;
        peer_id(&new.peer)?;
        let mut all = self.all().map_err(io_error)?;
        all.retain(|held| held.peer != new.peer);
        all.push(new);
        self.write(&all)
    }

    /// Takes away what `peer` holds from this file; whether it held any.
    ///
    /// # Errors
    ///
    /// The file cannot be read or written.
    pub fn revoke(&self, peer: &str) -> Result<bool, NodeError> {
        let mut all = self.all().map_err(io_error)?;
        let before = all.len();
        all.retain(|held| held.peer != peer);
        let removed = all.len() != before;
        if removed {
            self.write(&all)?;
        }
        Ok(removed)
    }

    /// Marks every grant as told to the Registry.
    ///
    /// # Errors
    ///
    /// The file cannot be read or written.
    pub fn mark_audited(&self, peers: &[String]) -> Result<(), NodeError> {
        let mut all = self.all().map_err(io_error)?;
        for held in &mut all {
            if peers.contains(&held.peer) {
                held.audited = true;
            }
        }
        self.write(&all)
    }

    fn write(&self, all: &[LocalGrant]) -> Result<(), NodeError> {
        let bytes =
            serde_json::to_vec_pretty(all).map_err(|error| NodeError::new(error.to_string()))?;
        if let Some(parent) = self.path.parent() {
            std::fs::create_dir_all(parent).map_err(io_error)?;
        }
        crate::private_file::replace(&self.path, &bytes).map_err(io_error)
    }
}

fn io_error(error: io::Error) -> NodeError {
    NodeError::new(error.to_string())
}

/// `text` as a Bohío peer id.
///
/// # Errors
///
/// `text` is not `sha256:` and 64 hex digits.
pub fn peer_id(text: &str) -> Result<coqui_peer::PeerId, NodeError> {
    text.parse::<coqui_peer::PeerId>()
        .map_err(|_| NodeError::new("a peer id is `sha256:` and 64 hex digits"))
}

/// The seconds since the Unix epoch, as the audit records and grants count them.
pub fn unix_now() -> f64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0.0, |elapsed| elapsed.as_secs_f64())
}

/// Keys and grants from the local file alone: who may reach a node whose Registry is out of
/// reach and has no cache. A file that cannot be read answers no key and no grant.
#[derive(Debug)]
pub struct LocalTrust {
    grants: LocalGrants,
}

impl LocalTrust {
    /// Trust over the local grants of the node in `state_dir`.
    #[must_use]
    pub fn new(state_dir: &Path) -> Self {
        Self {
            grants: LocalGrants::new(state_dir),
        }
    }
}

impl bohio::node::Keys for LocalTrust {
    fn is_accepted(&self, peer: &coqui_peer::PeerId) -> bool {
        matches!(
            self.grants.grant_of(&peer.to_string(), unix_now()),
            Ok(Some(_))
        )
    }
}

impl bohio::node::Grants for LocalTrust {
    fn grant(&self, peer: &coqui_peer::PeerId) -> Result<Grant, bohio::node::GrantsError> {
        match self.grants.grant_of(&peer.to_string(), unix_now()) {
            Ok(Some(grant)) => Ok(grant),
            Ok(None) => Ok(Grant::none()),
            Err(_) => Err(bohio::node::GrantsError::new(
                "the local grants cannot be read",
            )),
        }
    }
}
