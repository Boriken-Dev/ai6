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
    /// For an Operation, the exposure restrictions in force before and after the apply.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) exposure: Option<ExposureChange>,
}

impl FieldDiff {
    /// Counts `paths` as changed whatever they held, in an order that does not say which of them did differ.
    pub(crate) fn also_changed(&mut self, paths: &[String]) {
        self.changed.extend_from_slice(paths);
        self.changed.sort_unstable();
        self.changed.dedup();
    }
}

/// The restrictions an Operation holds an exposed Run to, as the roster enforces them, before the
/// apply and after it; `before` is absent for an Operation the apply creates.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, serde::Deserialize)]
pub(crate) struct ExposureChange {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) before: Option<Vec<ai6::Restriction>>,
    pub(crate) after: Vec<ai6::Restriction>,
}

impl ExposureChange {
    /// What an exposed Run is held to once applied, and what it was held to, in a line.
    pub(crate) fn line(&self) -> String {
        let words = |held: &[ai6::Restriction]| {
            if held.is_empty() {
                "nothing".to_owned()
            } else {
                held.iter()
                    .map(ai6_diptel::word_of)
                    .collect::<Vec<_>>()
                    .join(", ")
            }
        };
        let before = self
            .before
            .as_deref()
            .map_or_else(|| "none, it is new".to_owned(), words);
        format!(
            "an exposed Run is held to {} (it was held to {before})",
            words(&self.after)
        )
    }
}

/// The exposure of the Operation `id` in the stored Operation records `stored` and in the same
/// with the proposed `held` laid over them, each resolved with its ancestors by the roster's own
/// code. None when the proposed Operation cannot be read, which the apply refuses by itself.
pub(crate) fn exposure_change(
    stored: &[(String, StoredRecord)],
    held: &[(String, StoredRecord)],
    settings: (Option<&StoredRecord>, Option<&StoredRecord>),
    id: &str,
) -> Option<ExposureChange> {
    let mut proposed: Vec<(String, StoredRecord)> = stored
        .iter()
        .filter(|(key, _)| !held.iter().any(|(kept, _)| kept == key))
        .cloned()
        .collect();
    proposed.extend(held.iter().cloned());
    let restrictions = |policy: ai6::ExposurePolicy| policy.restrictions().collect::<Vec<_>>();
    let after = ai6::directorates::m::roster::exposure_in(&proposed, settings.1, id).ok()?;
    let before = ai6::directorates::m::roster::exposure_in(stored, settings.0, id).ok();
    Some(ExposureChange {
        before: before.map(restrictions),
        after: restrictions(after),
    })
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
