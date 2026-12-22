//! Whether a Registry takes this build's writes: what `GET /ready` asks, and what a check that
//! changes nothing reports of the schema.

use std::time::Duration;

use super::store::FileRegistry;

/// Whether a Registry can take this build's writes now.
pub trait Readiness {
    /// `Ok` when the stored schema is one this build writes; the answer is kept for `within`, so
    /// a probe is no load. A Registry that is a directory of files has no schema to outgrow.
    ///
    /// # Errors
    ///
    /// [`NotReady`] with the reason for a caller and the detail for the log.
    fn ready(&self, within: Duration) -> Result<(), NotReady>;
}

impl Readiness for FileRegistry {
    fn ready(&self, _within: Duration) -> Result<(), NotReady> {
        Ok(())
    }
}

/// Why a Registry cannot take writes: the part that is safe to show a caller, and the detail for
/// the log.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NotReady {
    /// Whether a newer build changed the Registry, or it did not answer.
    pub kind: NotReadyKind,
    /// What the log keeps: the versions, the database's own words.
    pub detail: String,
}

/// The two ways a Registry is not ready.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NotReadyKind {
    /// The stored schema is newer than this build writes.
    Newer,
    /// The database did not answer the question.
    Unanswered,
}

impl NotReadyKind {
    /// The words an unauthenticated caller may read: no address, table or version.
    pub fn reason(self) -> &'static str {
        match self {
            Self::Newer => "the Registry was changed by a newer build",
            Self::Unanswered => "the Registry does not answer",
        }
    }
}

/// What a reading open found of the schema: the version stored and the one this build writes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SchemaMove {
    /// The version stored (0 when the database holds none).
    pub from: i64,
    /// The version this build writes.
    pub to: i64,
}

impl std::fmt::Display for SchemaMove {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            formatter,
            "this build would move the schema from {} to {}; the check changes nothing",
            self.from, self.to
        )
    }
}
