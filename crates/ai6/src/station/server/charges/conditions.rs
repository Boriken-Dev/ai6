//! Notices and flags that report a condition AI6 tracks close themselves when it clears.
//!
//! A charge that files a notice or a flag about a Station gone dark, a charge whose lease lapsed
//! or whose turns fail, a Source poll that froze, or a Station's own health signal names the
//! condition (`condition: "station-dark:ID"`). On every beat of a Station the open Reports that
//! name one are read against what AI6 knows now: the Station checked in again, the lease was
//! renewed, the turn succeeded, the poll finished, the signal is back inside its limit. A Report
//! whose condition has cleared is closed, with the time and the reason as its resolution, and an
//! audit record says so. A condition AI6 cannot judge from here (a Source this Station does not
//! poll, a Station it has no check-in of) is left open: not knowing is not clearing.
//!
//! A notice about several conditions (two Stations that went dark) is tied to each. It records
//! each that clears and stays open, showing which still stand, until the last has cleared; then it
//! closes, and its resolution says for each when it cleared. One that clears and comes back is
//! taken back into the ones that stand.

use std::time::Duration;

use super::super::{DaemonState, unix_now};
use crate::directorates::registry::reports::{
    ConditionsJudged, Report, ReportCondition, ReportFilter, ReportState,
};
use crate::directorates::registry::store::AuditRecord;

/// Who closes a Report whose condition cleared, as its resolution and the audit record say.
pub(in crate::station::server) const CLEARED_BY: &str = "ai6:condition";

/// The audit action of a Report closed because its condition cleared.
pub(in crate::station::server) const CLEARED_ACTION: &str = "report.condition_cleared";

/// The audit action of a tied condition that stands again after it had cleared.
pub(in crate::station::server) const BACK_ACTION: &str = "report.condition_back";

/// One pass: judges every condition of every open Report tied to some, and closes a Report whose
/// conditions have all cleared. A Report tied to several records each that clears and each that
/// comes back, and stays open while any stands. Returns the IDs closed. Nothing is judged from
/// memory: a Registry that cannot be read closes nothing.
pub(in crate::station::server) fn sweep(state: &DaemonState) -> Vec<String> {
    let Ok(open) = state
        .intake
        .reports(&ReportFilter::all().in_state(ReportState::Open))
    else {
        return Vec::new();
    };
    let now = unix_now();
    let mut closed = Vec::new();
    for report in open {
        let judged: Vec<(ReportCondition, Option<String>)> = report
            .conditions()
            .map(|condition| (condition.clone(), cleared(state, condition, now)))
            .collect();
        if judged.is_empty() {
            continue;
        }
        if apply(state, &report, &judged, now) {
            closed.push(report.id);
        }
    }
    closed
}

/// Applies `judged` (every condition of `report`, in order, with why it cleared) to the Report:
/// audited first, one record for each condition that cleared or came back, then written only
/// while the stored Report is still open and still tied to exactly these conditions, so two
/// Stations judging at once change it once. Returns whether the Report is now closed.
fn apply(
    state: &DaemonState,
    report: &Report,
    judged: &[(ReportCondition, Option<String>)],
    now: f64,
) -> bool {
    let mut probe = report.clone();
    let Ok(step) = probe.judge_conditions(judged, CLEARED_BY, now) else {
        return false;
    };
    let was = |condition: &ReportCondition| {
        report
            .cleared
            .iter()
            .any(|done| done.condition == *condition)
    };
    for (condition, reason) in judged {
        let action = match (reason.is_some(), was(condition)) {
            (true, false) => CLEARED_ACTION,
            (false, true) => BACK_ACTION,
            _ => continue,
        };
        let record = AuditRecord {
            id: format!("{action}-{}", uuid::Uuid::new_v4().simple()),
            actor: CLEARED_BY.to_owned(),
            action: action.to_owned(),
            operation: String::new(),
            resource: Some(format!("station:{}", state.station_id)),
            target: format!("{} {condition}", report.id),
            at: now,
        };
        if state.intake.record_audit(&record).is_err() {
            return false;
        }
    }
    let mut change =
        |stored: &mut Report| stored.judge_conditions(judged, CLEARED_BY, now).map(drop);
    let written = state.intake.change_report(&report.id, &mut change);
    matches!(step, ConditionsJudged::Closed) && written.is_ok()
}

/// Why `condition` no longer holds, in a sentence, or `None` while it holds or cannot be judged.
pub(in crate::station::server) fn cleared(
    state: &DaemonState,
    condition: &ReportCondition,
    now: f64,
) -> Option<String> {
    let alive_within = state.intake.limits().stations.gone_dark_after.0;
    match condition {
        ReportCondition::StationDark { station } => {
            let alive = state.intake.stations(alive_within).ok()?;
            let record = alive.iter().find(|record| record.station() == station)?;
            Some(format!(
                "Station {station} checked in again, {}s before this was settled",
                (now - record.seen()).max(0.0) as u64
            ))
        }
        ReportCondition::ChargeLapsed { scope } => {
            let record = state.intake.charge(scope).ok().flatten()?;
            (record.lease_expires >= now).then(|| {
                format!(
                    "the lease of {scope} was renewed: Station {} holds it for another {}s",
                    record.station,
                    (record.lease_expires - now) as u64
                )
            })
        }
        ReportCondition::ChargeFailed { scope } => {
            let record = state.intake.charge(scope).ok().flatten()?;
            (record.failed_turns == 0 && record.lease_expires >= now)
                .then(|| format!("{scope} took a turn that did not fail"))
        }
        ReportCondition::SourcePollFrozen { source } => {
            let after = poll_frozen_after(state)?;
            // A Source this Station does not poll is judged by whichever Station does.
            let polled = state
                .charges
                .polls
                .snapshot()
                .into_iter()
                .any(|(name, _)| name == *source);
            let frozen = state
                .charges
                .polls
                .frozen(now, after)
                .into_iter()
                .any(|poll| poll.source == *source);
            (polled && !frozen).then(|| format!("the poll of {source} finished again"))
        }
        ReportCondition::StationHealth { station, signal } => {
            let alive = state.intake.stations(alive_within).ok()?;
            let record = alive.iter().find(|record| record.station() == station)?;
            let check_in = record.check_in();
            let limits = check_in.resource_limits.unwrap_or_default();
            if signal == "memory" {
                let free = check_in.resources.as_ref()?.memory_available_mb?;
                (free >= limits.min_free_memory_mb).then(|| {
                    format!(
                        "Station {station} has {free} MiB free, over its {} MiB floor",
                        limits.min_free_memory_mb
                    )
                })
            } else if signal == "cpu" {
                let busy = check_in.resources.as_ref()?.cpu_busy()?;
                (busy * 100.0 <= f64::from(limits.max_cpu_percent)).then(|| {
                    format!(
                        "Station {station} is back under {}% CPU",
                        limits.max_cpu_percent
                    )
                })
            } else {
                let kind = signal.strip_prefix("degraded:")?;
                (!check_in.degraded.iter().any(|each| each.kind == kind))
                    .then(|| format!("Station {station} no longer reports {kind} as degraded"))
            }
        }
    }
}

/// How long a poll may stand before it is frozen, from M's charge's settings.
fn poll_frozen_after(state: &DaemonState) -> Option<Duration> {
    state
        .roster
        .charges()
        .get("m")
        .and_then(|charge| charge.settings.poll_frozen_after.get())
}
