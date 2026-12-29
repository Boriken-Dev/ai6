//! The retention purge, at Headquarters: settled Missions that have been kept as long as their
//! Operation keeps them are deleted, so a long-running deployment sheds old records without a
//! person deleting each.
//!
//! An Operation with no `[retention]` time is never touched. Each pass reads what is due in
//! every Operation (at most `max_per_pass` each, oldest first), writes one audit record naming
//! the pass and how many Missions each Operation loses, and then deletes them one by one through
//! [`PurgeStore::delete_mission`]: spend is kept and a tombstone is left, as for any delete. Only
//! the elected Headquarters Station purges, so two Stations never run a pass at once.
//!
//! The Mission of a standing Sleeper stays, however long ago it settled: the Sleeper's next window
//! is a run of it, and a deleted one is never started again. A pass that deletes others names it on
//! the timeline, and a purge listed by hand names it always.

use crate::TimelineDetailKey;
use std::collections::BTreeMap;

use super::DaemonState;
use crate::bounds::one_line_cut;
use crate::directorates::registry::purge::{Due, DueMissions, PurgeError};
use crate::directorates::registry::sleepers::standing_missions;
use crate::directorates::registry::store::AuditRecord;
use crate::directorates::registry::timeline::TimelineEvent;

/// The audit action and timeline action of a pass.
const ACTION: &str = "retention.purge";

/// What a pass took out of one Operation.
#[derive(Debug, Default, PartialEq, Eq)]
struct Removal {
    missions: u64,
    skipped: u64,
    counts: BTreeMap<String, u64>,
}

/// One pass over every Operation; does nothing unless this Station is Headquarters.
pub(super) fn tend(state: &DaemonState, is_headquarters: bool) {
    if !is_headquarters {
        return;
    }
    let now = state.clock.now() as f64;
    let mut plan: Vec<(String, DueMissions)> = Vec::new();
    for operation in state.roster.operations() {
        let Some(cutoff) = operation.retention.cutoff(now) else {
            continue;
        };
        let registry = state.intake.as_ref();
        let most = operation.retention.max_per_pass;
        match standing_missions(registry, &operation.id, &operation.sleepers)
            .and_then(|standing| registry.settled_before(&operation.id, cutoff, most, &standing))
        {
            Ok(found) if !found.due.is_empty() => plan.push((operation.id.clone(), found)),
            Ok(_) => {}
            Err(error) => tracing::warn!(
                "retention of {:?} could not read its Missions: {error}",
                operation.id
            ),
        }
    }
    if plan.is_empty() {
        return;
    }

    let station = state.station_id.as_str();
    let named: Vec<String> = plan
        .iter()
        .map(|(operation, found)| format!("{operation}={}", found.due.len()))
        .collect();
    let record = AuditRecord {
        id: format!("{ACTION}-{}", uuid::Uuid::new_v4().simple()),
        actor: format!("station:{station}"),
        action: ACTION.to_owned(),
        operation: String::new(),
        resource: Some(format!("station:{station}")),
        target: one_line_cut(&named.join(","), state.station.limits().audit.target_bytes),
        at: now,
    };
    // Written before anything is deleted: a pass that cannot be recorded does not run.
    if let Err(error) = state.intake.record_audit(&record) {
        tracing::warn!(%error, "retention pass was not run, its audit record was not written");
        return;
    }
    for (operation, found) in plan {
        let removal = purge(state, &found.due);
        let mut event = TimelineEvent::new("control", "retention.done", &operation, now)
            .station(station)
            .actor(format!("station:{station}"))
            .detail(TimelineDetailKey::Pass, &record.id)
            .detail(TimelineDetailKey::Missions, removal.missions.to_string())
            .detail(TimelineDetailKey::Skipped, removal.skipped.to_string());
        if !removal.counts.is_empty() {
            let counts: Vec<String> = removal
                .counts
                .iter()
                .map(|(kind, count)| format!("{kind}={count}"))
                .collect();
            event = event.detail(TimelineDetailKey::Removed, counts.join(","));
        }
        if !found.kept.is_empty() {
            let kept: Vec<&str> = found.kept.iter().map(|kept| kept.handle.as_str()).collect();
            event = event.detail(
                TimelineDetailKey::Kept,
                one_line_cut(&kept.join(","), state.station.limits().audit.target_bytes),
            );
        }
        if let Err(error) = state.intake.record_event(&event) {
            tracing::warn!(%error, "retention result of {operation:?} was not recorded");
        }
    }
}

/// Deletes each Mission of `due`. One that is gone, working again or changed is left, and a
/// Registry that fails ends the Operation's part of the pass.
fn purge(state: &DaemonState, due: &[Due]) -> Removal {
    let mut removal = Removal::default();
    for mission in due {
        match state.intake.delete_mission(&mission.mission_id, None) {
            Ok(removed) => {
                removal.missions += 1;
                crate::directorates::section_00::answer_only::sweep(&mission.mission_id);
                for (kind, count) in removed.counts {
                    *removal.counts.entry(kind).or_default() += count;
                }
            }
            Err(PurgeError::NotFound | PurgeError::Unsettled(_) | PurgeError::Changed { .. }) => {
                removal.skipped += 1;
            }
            Err(error) => {
                tracing::warn!("retention could not delete {}: {error}", mission.handle);
                break;
            }
        }
    }
    removal
}

#[cfg(test)]
#[path = "retention_tests.rs"]
mod tests;
