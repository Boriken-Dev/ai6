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

use std::time::Duration;

use super::super::{DaemonState, unix_now};
use crate::directorates::registry::reports::{
    ReportCondition, ReportFilter, ReportResolution, ReportState,
};
use crate::directorates::registry::store::AuditRecord;

/// Who closes a Report whose condition cleared, as its resolution and the audit record say.
pub(in crate::station::server) const CLEARED_BY: &str = "ai6:condition";

/// The audit action of a Report closed because its condition cleared.
pub(in crate::station::server) const CLEARED_ACTION: &str = "report.condition_cleared";

/// One pass: closes every open Report whose condition has cleared. Returns the IDs closed.
/// Nothing is judged from memory: a Registry that cannot be read closes nothing.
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
        let Some(condition) = report.condition.clone() else {
            continue;
        };
        let Some(reason) = cleared(state, &condition, now) else {
            continue;
        };
        if close(state, &report.id, &condition, &reason, now) {
            closed.push(report.id);
        }
    }
    closed
}

/// Closes the Report `id` because `condition` cleared, `reason` saying how: audited first, then
/// closed with the resolution, only while it is still open and still names that condition.
fn close(
    state: &DaemonState,
    id: &str,
    condition: &ReportCondition,
    reason: &str,
    now: f64,
) -> bool {
    let record = AuditRecord {
        id: format!("{CLEARED_ACTION}-{}", uuid::Uuid::new_v4().simple()),
        actor: CLEARED_BY.to_owned(),
        action: CLEARED_ACTION.to_owned(),
        operation: String::new(),
        resource: Some(format!("station:{}", state.station_id)),
        target: format!("{id} {condition}"),
        at: now,
    };
    if state.intake.record_audit(&record).is_err() {
        return false;
    }
    let mut change = |report: &mut crate::directorates::registry::reports::Report| {
        if report.state != ReportState::Open || report.condition.as_ref() != Some(condition) {
            return Err(std::io::Error::new(
                std::io::ErrorKind::InvalidInput,
                "the report is no longer open on that condition",
            ));
        }
        let mut resolution = ReportResolution::new(CLEARED_BY, now);
        resolution.note = Some(reason.to_owned());
        report.state = ReportState::Closed;
        report.resolution = Some(resolution);
        report.updated = now;
        Ok(())
    };
    state.intake.change_report(id, &mut change).is_ok()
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
            let limits = check_in.resource_limits.clone().unwrap_or_default();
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
        _ => None,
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
