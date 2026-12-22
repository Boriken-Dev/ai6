//! What an apply does to a stored record, field by field: the fields it removes and changes, and
//! for an Operation the Sources and Sleepers it loses and the open standing Missions those
//! Sleepers feed.
//!
//! Only field names are told, never values: a record may hold a credential.

use std::collections::BTreeSet;

use ai6::StoredRecord;
use guatiao::{Map, TryAsRef, Value};
use serde::Serialize;

/// The fields of one record an apply removes and changes, as dotted paths (`green_ink.kinds`). A
/// table removed whole is named once; a table kept loses its members by name.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub(crate) struct FieldDiff {
    /// Fields the stored record holds that the document does not.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub(crate) removed: Vec<String>,
    /// Fields both hold, with another value.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub(crate) changed: Vec<String>,
    /// What an Operation loses with them: its Sources and Sleepers, and the open standing Missions
    /// each Sleeper feeds.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub(crate) loses: Vec<String>,
}

fn table(value: &Value) -> Option<&Map> {
    TryAsRef::<Map>::try_as_ref(value)
}

fn walk(path: &str, old: &Value, new: &Value, out: &mut FieldDiff) {
    let (Some(old_table), Some(new_table)) = (table(old), table(new)) else {
        if old != new {
            out.changed.push(path.to_owned());
        }
        return;
    };
    for entry in old_table.iter() {
        let name = format!("{path}.{}", entry.key());
        match new_table.get(entry.key()) {
            None => out.removed.push(name),
            Some(kept) => walk(&name, entry.value(), kept, out),
        }
    }
}

/// How `new` differs from `old`: what it removes and what it changes. Fields only `new` has are
/// additions, and need nothing said.
pub(crate) fn diff(old: &StoredRecord, new: &StoredRecord) -> FieldDiff {
    let mut out = FieldDiff::default();
    let (Some(old_table), Some(new_table)) = (old.map(), new.map()) else {
        return out;
    };
    for entry in old_table.iter() {
        match new_table.get(entry.key()) {
            None => out.removed.push(entry.key().to_owned()),
            Some(kept) => walk(entry.key(), entry.value(), kept, &mut out),
        }
    }
    out
}

/// The names under the table `field` of `record`.
fn names(record: &StoredRecord, field: &str) -> BTreeSet<String> {
    record
        .get(field)
        .and_then(table)
        .into_iter()
        .flat_map(|members| members.iter())
        .map(|entry| entry.key().to_owned())
        .collect()
}

/// The Sources and Sleepers `old`, an Operation, has that `new` does not.
pub(crate) fn lost_by(old: &StoredRecord, new: &StoredRecord) -> (Vec<String>, Vec<String>) {
    let lost = |field: &str| {
        let kept = names(new, field);
        names(old, field)
            .into_iter()
            .filter(|name| !kept.contains(name))
            .collect::<Vec<_>>()
    };
    (lost("sources"), lost("sleepers"))
}

/// What the loss of `sources` and `sleepers` says, given the open standing Missions each lost
/// Sleeper feeds (`missions`: its name, then the Mission's handle or id).
pub(crate) fn loss_lines(
    sources: &[String],
    sleepers: &[String],
    missions: &[(String, String)],
) -> Vec<String> {
    let mut lines = Vec::new();
    for source in sources {
        lines.push(format!("loses the Source {source}"));
    }
    for sleeper in sleepers {
        let feeds: Vec<&str> = missions
            .iter()
            .filter(|(name, _)| name == sleeper)
            .map(|(_, mission)| mission.as_str())
            .collect();
        if feeds.is_empty() {
            lines.push(format!("loses the Sleeper {sleeper}"));
        } else {
            lines.push(format!(
                "loses the Sleeper {sleeper}, which feeds the open standing Missions {}",
                feeds.join(", ")
            ));
        }
    }
    lines
}
