//! What M verifies, and when a Mission goes up from the charge that has it.
//!
//! An Operation's charge verifies its Operation's Missions. M's charge verifies the Missions no
//! Operation charge covers: a Mission with no Operation, and an Operation's `verifying` Missions
//! while that Operation's charge is missing or cannot be started, once a Mission has waited past
//! M's `stuck_verifying_after`. When the charge is back it has them again. A charge that has
//! redispatched one Mission as often as its `max_redispatches` allows sends it up: an Operation's
//! charge to M, M to a person. Each step is audited, so every charge reads the same answer.

#![cfg_attr(not(feature = "cables-mcp"), allow(dead_code))]

use super::super::{DaemonState, observations, verification};
use super::area;
use crate::directorates::m::charges::{ChargeScope, M_SCOPE};
use crate::directorates::registry::logbook::Severity;
use crate::directorates::registry::reports::ReportFiler;
pub(in crate::station::server) use crate::directorates::registry::run_waits::Handoff;
use crate::directorates::registry::run_waits::{HANDOFF, HANDOFFS_READ};
use crate::directorates::registry::runs::{OutcomeVerdict, RunRecord};
use crate::directorates::registry::store::AuditRecord;

/// The scope of the charge that keeps `operation`: its own, an ancestor's, else the one it would
/// have of its own.
pub(in crate::station::server) fn keeper_scope(
    state: &DaemonState,
    operation: &str,
) -> ChargeScope {
    let current = state.current();
    let keeper = current.roster.charge_keeper(operation).unwrap_or(operation);
    ChargeScope::Operation(keeper.to_owned())
}

/// How the Missions of `operation` are covered, when they are not: no charge keeps it, or the
/// Agent of the one that does cannot be started here.
pub(in crate::station::server) fn gap(state: &DaemonState, operation: &str) -> Option<String> {
    let scope = keeper_scope(state, operation).to_string();
    match area::charge_in_force(state, &scope) {
        None => Some(format!(
            "no charge keeps it (neither `{scope}` nor one of an Operation above it)"
        )),
        Some(charge) => super::handlers_lacking(state, &charge).map(|lacks| {
            if lacks.is_empty() {
                format!("the Agent of `{scope}` is not on the roster")
            } else {
                format!(
                    "the Agent of `{scope}` needs a handler this Station lacks or has no program for: {}",
                    lacks.join(", ")
                )
            }
        }),
    }
}

/// Whether the run `run` was sent up to `to`.
pub(in crate::station::server) fn handed_to(
    state: &DaemonState,
    run: &RunRecord,
    to: Handoff,
) -> bool {
    let wanted = to.target(run);
    state
        .intake
        .list_audit_by_action(HANDOFF, HANDOFFS_READ)
        .is_ok_and(|records| records.iter().any(|record| record.target == wanted))
}

/// Sends the run up to `to`, audited as `by`, once. A person is also told through a Report of
/// the Mission's Operation, which reaches the attention feed.
pub(in crate::station::server) fn hand_off(
    state: &DaemonState,
    run: &RunRecord,
    to: Handoff,
    by: &str,
    count: u64,
) -> Result<(), String> {
    if handed_to(state, run, to) {
        return Ok(());
    }
    let audit = AuditRecord {
        id: uuid::Uuid::new_v4().to_string(),
        actor: by.to_owned(),
        action: HANDOFF.to_owned(),
        operation: run.operation.clone().unwrap_or_default(),
        resource: Some(format!("mission:{}", run.mission_id)),
        target: to.target(run),
        at: state.clock.now() as f64,
    };
    state
        .intake
        .record_audit(&audit)
        .map_err(|error| error.to_string())?;
    if to == Handoff::Person
        && let Some(operation) = run.operation.as_deref()
    {
        observations::observe(
            state,
            observations::Observed {
                operation,
                filer: ReportFiler::Probe {
                    probe: "verification".to_owned(),
                },
                kind: "verification-limit",
                severity: Severity::Warning,
                about: &run.id,
                title: format!("Mission {} waits for a person", run.mission_id),
                text: format!(
                    "{by} redispatched it {count} times, as often as its charge allows, \
                     and run {} is still not accepted. Decide it done or failed, or redispatch it.",
                    run.number
                ),
                mission: Some(run.mission_id.as_str()),
                links: Vec::new(),
            },
        );
    }
    Ok(())
}

/// How many times `by` has redispatched the Mission: its runs that carry its redispatch.
pub(in crate::station::server) fn redispatches(
    state: &DaemonState,
    mission: &str,
    by: &str,
) -> u64 {
    state
        .intake
        .mission_runs(mission)
        .map(|runs| {
            runs.iter()
                .filter(|run| {
                    run.verdict
                        .as_ref()
                        .is_some_and(|v| v.verdict == OutcomeVerdict::Redispatch && v.by == by)
                })
                .count() as u64
        })
        .unwrap_or_default()
}

/// The most redispatches the charge of `scope` allows of one Mission: `None` for no bound.
pub(in crate::station::server) fn redispatch_limit(
    state: &DaemonState,
    scope: &ChargeScope,
) -> Option<u64> {
    let charge = area::charge_in_force(state, &scope.to_string());
    charge
        .map_or(
            crate::directorates::m::charges::ChargeDefinition::DEFAULTS.max_redispatches,
            |charge| charge.settings.max_redispatches,
        )
        .get()
}

/// Whether M's charge may decide the verifying run `run` now, and why not when it may not.
pub(in crate::station::server) fn m_may_decide(
    state: &DaemonState,
    run: &RunRecord,
    now: f64,
) -> Result<(), String> {
    if handed_to(state, run, Handoff::Person) {
        return Err("it was sent up to a person, who decides it".to_owned());
    }
    // Where the profile in use leaves verifying to a person, M acts as it always did.
    if !verification::unowned_is_ms(state) {
        return Ok(());
    }
    let Some(operation) = run.operation.as_deref() else {
        return Ok(());
    };
    if handed_to(state, run, Handoff::M) {
        return Ok(());
    }
    let Some(gap) = gap(state, operation) else {
        return Err(format!(
            "`{}` keeps Operation {operation}, covers this Mission and decides it; M decides it \
             only while that charge is missing or cannot be started, or after the charge sends it up",
            keeper_scope(state, operation)
        ));
    };
    let after = area::charge_in_force(state, M_SCOPE)
        .map(|charge| charge.settings.stuck_verifying_after)
        .and_then(|after| after.get());
    let waited = run
        .result
        .as_ref()
        .and_then(|result| result.since)
        .map(|since| now - since as f64);
    match (after, waited) {
        (Some(after), Some(waited)) if waited >= after.as_secs_f64() => Ok(()),
        _ => Err(format!(
            "{gap}, but the Mission has not waited as long as M's stuck_verifying_after yet"
        )),
    }
}

/// The runs M's charge is to verify now: a Mission with no Operation, and an Operation's whose
/// charge cannot cover them past `stuck_verifying_after`, or that the charge sent up.
pub(in crate::station::server) fn for_m(state: &DaemonState, run: &RunRecord, now: f64) -> bool {
    verification::unowned_is_ms(state) && m_may_decide(state, run, now).is_ok()
}
