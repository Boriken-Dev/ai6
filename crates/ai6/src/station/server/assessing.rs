//! Closing the Reports a Mission or a signature resolves, and opening again those whose time has
//! come, as the Station's beat and a Mission's settling find them.
//!
//! A Report assessed into something that has not ended waits as `assessed`. Every Station may run
//! this: closing and reopening are decided where the Registry holds the Report, so a Report two
//! Stations meet at once is changed once. The Operation's charge is told by Cable of each Report
//! that comes back, by its ID and why, never its words. A Report keeps that its charge is still to
//! be told until the notice has gone, so any Headquarters Station can send one that failed or was
//! never sent; the notice has one key for each reopening, so it arrives once.

use std::collections::BTreeMap;
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use serde::Serialize;

use super::DaemonState;
use crate::OnExpiry;
use crate::directorates::m::charges::{ChargeDefinition, ChargeScope};
use crate::directorates::m::placement::Degradation;
use crate::directorates::m::policies::OperationKeys;
use crate::directorates::registry::assessments::{self, ExpiryRules, Swept};
use crate::directorates::registry::cables::{CableNoticeError, CablePrincipal};
use crate::directorates::registry::referrals::not_enacted_under;
use crate::directorates::registry::reports::{Report, ReportFiler, ReportFilter, ReportState};
use crate::directorates::registry::source_items::ITEM_KIND;
use crate::station::sources::note_untold;

/// How often the open Reports are read for one whose charge was not told, when `[sources]
/// retry_untold_every` gives no time.
const LOOK_AGAIN: Duration = Duration::from_secs(60);

/// What becomes of a request of `operation` that names no mode and expires undecided: its
/// charge's `default_on_expiry`.
pub(super) fn default_on_expiry(state: &DaemonState, operation: &str) -> OnExpiry {
    let scope = ChargeScope::Operation(operation.to_owned());
    let charge = state.roster.charges().get(&scope.to_string());
    let mode = charge.map_or(
        ChargeDefinition::DEFAULTS.default_on_expiry,
        |charge| charge.settings.default_on_expiry,
    );
    // Asking again is the charge's choice only where the effective policy accepts it.
    match (mode, state.roster.operation(operation)) {
        (OnExpiry::ReAsk, Ok(record))
            if !state.config.effective_policy().accepts_operation(
                &OperationKeys::of(record).with_charge(charge),
                "green_ink.re_asks_on_expiry",
            ) =>
        {
            OnExpiry::Park
        }
        (mode, _) => mode,
    }
}

/// The Reports whose charge this Station knows was not told of them.
#[derive(Default)]
pub(super) struct NoticeBoard(Mutex<Notices>);

#[derive(Default)]
struct Notices {
    /// When the open Reports are read again, as Unix seconds.
    next: f64,
    /// By Report: its Operation, and why its charge was not told.
    failing: BTreeMap<String, (String, String)>,
}

impl NoticeBoard {
    fn held(&self) -> MutexGuard<'_, Notices> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn cause(&self, report: &str) -> Option<String> {
        self.held()
            .failing
            .get(report)
            .map(|(_, cause)| cause.clone())
    }
}

/// One pass over every assessed Report: those whose Mission settled or whose green ink request
/// was signed are closed, and those whose deadline or time came are opened again. A question a
/// charge referred that expired unsigned is enacted, asked again or parked. The settings are read
/// at every pass; when they cannot be read nothing is judged from memory.
pub(super) fn settle(state: &DaemonState) {
    let Ok(settings) = state.config.report_settings() else {
        return;
    };
    let now = state.clock.now() as f64;
    let rules = |operation: &str| expiry_rules(state, operation);
    match assessments::sweep_under(state.intake.as_ref(), now, &settings, &rules) {
        Ok(swept) => told(state, &swept),
        Err(error) => tracing::warn!(%error, "assessed reports not brought up to date"),
    }
    // A notice about a condition AI6 tracks closes itself once the condition clears.
    super::charges::conditions::sweep(state);
}

/// What `operation` lets the expiry do now with a question its charge referred: `None` for one the
/// roster does not hold. The question is no step, so only the charge's own `default_on_expiry`
/// says whether its recommendation is enacted.
fn expiry_rules(state: &DaemonState, operation: &str) -> Option<ExpiryRules> {
    let green_ink = &state.roster.operation(operation).ok()?.green_ink;
    Some(ExpiryRules {
        enact_refusal: not_enacted_under(default_on_expiry(state, operation)),
        re_asks: state.station.limits().approvals.re_asks,
        request_ttl: green_ink.request_ttl(),
        approval_ttl: green_ink.approval_ttl(),
    })
}

/// Closes the Reports assessed `mission` that name the Mission `mission_id`, which has just
/// settled.
pub(super) fn mission_settled(state: &DaemonState, mission_id: &str) {
    let Ok(settings) = state.config.report_settings() else {
        return;
    };
    let now = state.clock.now() as f64;
    if let Err(error) =
        assessments::mission_settled(state.intake.as_ref(), mission_id, now, &settings)
    {
        tracing::warn!(%error, "Mission {mission_id:?}: the reports it resolves were not closed");
    }
}

fn told(state: &DaemonState, swept: &Swept) {
    for report in &swept.reopened {
        tell(state, report);
    }
}

/// What the charge is told of a Report that is open again: its ID, kind and the verdict it had,
/// never its words.
fn reopened_notice(report: &Report) -> String {
    #[derive(Serialize)]
    struct Notice<'a> {
        report: Reopened<'a>,
        next: &'static str,
    }
    #[derive(Serialize)]
    struct Reopened<'a> {
        change: &'static str,
        report: &'a str,
        kind: &'a str,
        was: Option<&'a str>,
    }
    let notice = Notice {
        report: Reopened {
            change: "reopened",
            report: &report.id,
            kind: &report.kind,
            was: report
                .assessment
                .as_ref()
                .map(|assessment| assessment.verdict.as_str()),
        },
        next: "read_report shows it; assess_report decides it again",
    };
    serde_json::to_string(&notice).unwrap_or_default()
}

/// The Agent of the charge of `operation`; `None` when it has no charge.
fn charge_agent(state: &DaemonState, operation: &str) -> Option<String> {
    state
        .roster
        .charges()
        .get(&ChargeScope::Operation(operation.to_owned()).to_string())
        .map(|charge| charge.settings.agent.clone())
}

/// Tells the charge of the Report's Operation that `report` is open again, and keeps on the Report
/// whether it was told. An Operation with no charge has nobody to tell. Answers why it was not.
fn tell(state: &DaemonState, report: &Report) -> Option<String> {
    let operation = report.scope.operation()?;
    let failed =
        charge_agent(state, operation).and_then(|agent| notify(state, report, operation, &agent));
    let now = state.clock.now() as f64;
    let registry = state.intake.as_ref();
    let Some(error) = failed else {
        note_untold(registry, &report.id, None, now);
        state.charges.notices.held().failing.remove(&report.id);
        return None;
    };
    note_untold(registry, &report.id, Some(error.words().to_owned()), now);
    let bytes = state.station.limits().sources.error_bytes;
    let cause = crate::bounds::one_line_cut(&error.to_string(), bytes);
    // A cause that stays the same is said once, not at each try.
    if state.charges.notices.cause(&report.id).as_ref() != Some(&cause) {
        tracing::warn!(
            "the charge of {operation} was not told that report {} is open: {cause}",
            report.id
        );
    }
    state
        .charges
        .notices
        .held()
        .failing
        .insert(report.id.clone(), (operation.to_owned(), cause.clone()));
    Some(cause)
}

/// Sends `agent` the notice, under one key for each reopening: a reopened Report keeps the
/// assessment it was opened from, whatever else changes on it until it is assessed again.
fn notify(
    state: &DaemonState,
    report: &Report,
    operation: &str,
    agent: &str,
) -> Option<CableNoticeError> {
    let from = CablePrincipal::try_new(
        "report:clock".to_owned(),
        operation.to_owned(),
        None,
        state.station_id.clone(),
        None,
        None,
    );
    let Ok(from) = from else {
        return Some(CableNoticeError::InvalidRequest);
    };
    let assessed = report
        .assessment
        .as_ref()
        .map_or(report.updated, |assessment| assessment.at);
    let key = format!(
        "report-{}-reopened-{}",
        report.id,
        (assessed * 1_000.0).round() as u64
    );
    state
        .cables
        .notice(&from, operation, agent, reopened_notice(report), &key)
        .err()
}

/// Tells the charges what they were not told: each open Report whose notice failed, or was never
/// sent because its Station stopped, once `[sources] retry_untold_every` has passed since. Only
/// the Headquarters Station does it, and keeps what still fails for [`degradations`]; any other
/// forgets what it knew. An item whose own notice failed is told by the Sources' desk, and is only
/// named here.
pub(super) fn retell(state: &DaemonState, is_headquarters: bool) {
    let board = &state.charges.notices;
    if !is_headquarters {
        *board.held() = Notices::default();
        return;
    }
    let now = state.clock.now() as f64;
    let every = state.station.limits().sources.retry_untold_every.get();
    {
        let mut held = board.held();
        if now < held.next {
            return;
        }
        held.next = now + every.unwrap_or(LOOK_AGAIN).as_secs_f64();
    }
    let untold = match untold_reports(state) {
        Ok(untold) => untold,
        Err(error) => {
            tracing::warn!(%error, "the reports whose charge was not told cannot be read");
            return;
        }
    };
    let mut failing = BTreeMap::new();
    for (report, since) in untold {
        let Some(operation) = report.scope.operation() else {
            continue;
        };
        // One with no reason was never tried, so a setting that stops the retries keeps none back.
        let wait = match &report.untold_reason {
            None => Some(every.unwrap_or(LOOK_AGAIN)),
            Some(_) if report.kind == ITEM_KIND => None,
            Some(_) => every,
        };
        let cause = if wait.is_some_and(|wait| now - since >= wait.as_secs_f64()) {
            tell(state, &report)
        } else if still_owed(state, &report, operation) {
            let known = board.cause(&report.id);
            report.untold_reason.clone().map(|why| known.unwrap_or(why))
        } else {
            None
        };
        if let Some(cause) = cause {
            failing.insert(report.id.clone(), (operation.to_owned(), cause));
        }
    }
    board.held().failing = failing;
}

/// Whether somebody is still to be told of `report`: its Operation has a charge, and the Source of
/// an item is still one of the Operation's.
fn still_owed(state: &DaemonState, report: &Report, operation: &str) -> bool {
    let polled = match &report.filer {
        ReportFiler::Source { source, .. } => state
            .roster
            .operation(operation)
            .is_ok_and(|operation| operation.sources.contains_key(source)),
        _ => true,
    };
    polled && charge_agent(state, operation).is_some()
}

/// Every open Report that says its charge is still to be told, with since when.
fn untold_reports(state: &DaemonState) -> std::io::Result<Vec<(Report, f64)>> {
    let filter = ReportFilter::all().in_state(ReportState::Open);
    let mut untold = Vec::new();
    let mut read = 0;
    loop {
        let page = state.intake.reports(&filter.clone().skipping(read))?;
        if page.is_empty() {
            return Ok(untold);
        }
        read += page.len();
        untold.extend(
            page.into_iter()
                .filter_map(|report| report.untold.map(|since| (report, since))),
        );
    }
}

/// The Operations whose charge this Station could not tell of a Report: one each, with every cause
/// and the first Report it kept back.
pub(super) fn degradations(state: &DaemonState) -> Vec<Degradation> {
    let mut operations: BTreeMap<String, (usize, BTreeMap<String, String>)> = BTreeMap::new();
    for (report, (operation, cause)) in &state.charges.notices.held().failing {
        let (count, causes) = operations.entry(operation.clone()).or_default();
        *count += 1;
        causes
            .entry(cause.clone())
            .or_insert_with(|| report.clone());
    }
    operations
        .into_iter()
        .map(|(operation, (count, causes))| {
            let causes: Vec<String> = causes
                .into_iter()
                .map(|(cause, report)| format!("report {report}: {cause}"))
                .collect();
            Degradation::new(
                "report-notice",
                ChargeScope::Operation(operation).to_string(),
                format!(
                    "its charge was not told of {count} open Report(s): {}",
                    causes.join("; ")
                ),
                vec!["what its charge decides on these Reports, until it is told".to_owned()],
            )
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::directorates::registry::logbook::Severity;
    use crate::directorates::registry::reports::{ReportAssessment, ReportFiler, ReportScope};

    #[test]
    fn the_charge_is_told_of_a_reopened_report_in_the_recorded_form() {
        let mut report = Report::new(
            "report-1",
            ReportScope::Operation("alpha".to_owned()),
            "finding",
            Severity::Info,
            "a title",
            "text that is never sent",
            ReportFiler::BuiltIn,
            1.0,
        );
        let mut text = format!("{}\n", reopened_notice(&report));
        report.assessment = Some(ReportAssessment::new("accepted", "007", 2.0));
        text.push_str(&reopened_notice(&report));
        text.push('\n');
        crate::golden::check("report_reopened_notice.txt", &text);
    }
}
