//! Roster administration: the Operations, Agents, Agent roles, cover policies and Moneypenny's
//! settings every Station reads, edited through a roster source that takes changes (a SQL
//! roster).
//!
//! Every Station polls the same source, so an accepted change reaches each without a restart.
//! The source checks the whole roster before it keeps a change: a refused edit changes
//! nothing, and is audited as an accepted one is. The routes need `roster.read` or
//! `roster.manage` on the resource `config:roster`. A write may name the revision of the record
//! it read in `If-Match`, so an edit made meanwhile is not overwritten.

use ai6::{
    AssistantSettings, AuditRecord, ConfigRecord, Person, RosterError, RosterErrorKind,
    StoredRecord,
};
use axum::Json;
use axum::extract::{Path, Query, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::access_admin::token;
use crate::inline_seal::Moved;
use crate::{
    ApiError, Gateway, GatewayError, bearer, resolve_user, resource_action_allowed, unix_timestamp,
};

pub(crate) use self::apply::*;
pub use self::effective::*;
pub use self::findings::*;
pub(crate) use self::history::*;
pub(crate) use self::write::*;
mod apply;
mod effective;
mod findings;
mod history;
#[cfg(test)]
mod test_support;
mod write;

/// The authorization resource of the roster.
pub(crate) const ROSTER_RESOURCE: &str = "config:roster";
/// One roster record as its source holds it.
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct RosterRecord {
    /// The Operation key, Agent codename, role ID, cover name, or `assistant`.
    pub key: String,
    /// The keys of the record's table in the configuration files.
    pub definition: StoredRecord,
    /// A digest of the stored record, for `If-Match` on a write.
    pub revision: String,
    /// Effective settings that differ from their defaults.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub settings_differ: Vec<String>,
}

/// The records of one kind.
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct RosterRecords {
    /// `operations`, `agents`, `roles`, `covers` or `assistant` (at most one record, keyed
    /// `settings`).
    pub kind: String,
    /// The roster revision they were read at, in decimal; Stations report the revision they
    /// run at check-in.
    pub revision: String,
    /// Whether the source takes edits.
    pub writable: bool,
    /// The records, by key.
    pub records: Vec<RosterRecord>,
}

/// The resolved roster, or `None` when the source cannot be read.
pub(crate) fn roster_of(source: &dyn ai6::ConfigProvider) -> Option<ai6::Roster> {
    source.load("").ok().map(|snapshot| snapshot.roster)
}

/// Whether a record of `record` decides which accounts an Agent may use.
pub(crate) fn decides_accounts(record: ConfigRecord) -> bool {
    matches!(
        record,
        ConfigRecord::Agent | ConfigRecord::Pool | ConfigRecord::Charge | ConfigRecord::Operation
    )
}

/// The work of the stored roster whose Agent no account pool serves, `assistant` being
/// Moneypenny's Agent; empty when the roster or the pools cannot be read.
pub(crate) fn unserved_of(
    source: &dyn ai6::ConfigProvider,
    assistant: Option<&str>,
) -> Vec<String> {
    use ai6::directorates::q::unserved::{pools_of_records, unserved_work};
    let Some(roster) = roster_of(source) else {
        return Vec::new();
    };
    let Ok(pools) = source.definitions(ConfigRecord::Pool, &ai6::ConfigScope::Global) else {
        return Vec::new();
    };
    unserved_work(&roster, &pools_of_records(pools.records), assistant)
}

#[cfg(test)]
mod tests {}
