//! The node's settings: the `[node]` table of the `station` record, with the last good copy kept
//! in the state directory so a node starts when the configuration provider is dark.

use std::path::{Path, PathBuf};

use crate::directorates::m::records;
use crate::station::limits::NodeLimits;

use super::NodeError;

/// The directory of the node's own files, in the state directory.
pub const DIR: &str = "node";

/// The last good copy of the settings, in [`DIR`].
pub const SETTINGS_FILE: &str = "settings.json";

/// The node's directory in `state_dir`.
#[must_use]
pub fn dir(state_dir: &Path) -> PathBuf {
    state_dir.join(DIR)
}

/// Where the settings a node holds came from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Source {
    /// The `station` record, read now.
    Record,
    /// The copy kept from an earlier read: the record could not be read.
    Cache,
    /// Neither: the defaults.
    Defaults,
}

/// The settings a node runs by, and where they came from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Settings {
    /// The `[node]` table.
    pub limits: NodeLimits,
    /// Where it was read from.
    pub source: Source,
}

/// The settings for a node in `state_dir`: `record` when the `station` record was read (and kept
/// as the last good copy), else the copy kept, else the defaults.
///
/// # Errors
///
/// `record` holds a table that cannot work ([`NodeLimits::validate`]); nothing is kept then.
pub fn resolve(state_dir: &Path, record: Option<NodeLimits>) -> Result<Settings, NodeError> {
    let file = dir(state_dir).join(SETTINGS_FILE);
    if let Some(limits) = record {
        limits.validate().map_err(NodeError::new)?;
        // A copy that cannot be written leaves the node running on what it read.
        if let Err(error) = keep(&file, &limits) {
            tracing::warn!(path = %file.display(), %error, "the node's settings could not be kept");
        }
        return Ok(Settings {
            limits,
            source: Source::Record,
        });
    }
    match read(&file) {
        Some(limits) => Ok(Settings {
            limits,
            source: Source::Cache,
        }),
        None => Ok(Settings {
            limits: NodeLimits::default(),
            source: Source::Defaults,
        }),
    }
}

fn keep(file: &Path, limits: &NodeLimits) -> std::io::Result<()> {
    use guatiao::ToValue as _;
    let value = limits
        .to_value()
        .map_err(|error| std::io::Error::other(error.to_string()))?;
    let bytes = serde_json::to_vec_pretty(&guatiao_serde::Serializable::from(&value))
        .map_err(std::io::Error::other)?;
    if let Some(parent) = file.parent() {
        std::fs::create_dir_all(parent)?;
    }
    crate::private_file::replace(file, &bytes)
}

/// The copy kept, when there is one this build reads and that can work.
fn read(file: &Path) -> Option<NodeLimits> {
    let bytes = std::fs::read(file).ok()?;
    let limits: NodeLimits =
        records::from_json(&mut serde_json::Deserializer::from_slice(&bytes)).ok()?;
    limits.validate().ok()?;
    Some(limits)
}
