//! Deciding a Mission whose latest run is verifying: the one path a person (through the
//! gateway) and an Operation's charge both take.
//!
//! A decision is audited first, then recorded as the run's verdict, then put on the
//! Operation's timeline. A charge held at `desk` clearance does not decide: it recommends, which
//! is audited and timelined the same way and settles nothing.

use super::backend::RegistryBackend;
use super::runs::{
    Judging, MissionVerdict, NO_OPERATION, OutcomeVerdict, RunError, RunRecord, judged_run,
};
use super::store::AuditRecord;
use super::timeline::{TimelineDetailKey, TimelineEvent};
use crate::bounds::{Limit, one_line_cut};
use crate::directorates::m::deliverables;

/// What the audit record of a Mission done over its deliverables may hold: the Mission, what was
/// passed over and the reason.
const OVERRIDE_BYTES: Limit = Limit::at(1_000);

/// What `by` found of the Mission's verifying run.
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq)]
pub struct VerifyingDecision<'a> {
    /// The Operation the Mission belongs to.
    pub operation: &'a str,
    /// The Mission's UID.
    pub mission: &'a str,
    /// The Run it is on (a UID or handle), when the one deciding named it; none takes the Run
    /// that [`judged_run`] picks.
    pub run: Option<&'a str>,
    /// `Confirmed` (done), `FailedVerification` (failed) or `Redispatch`.
    pub verdict: OutcomeVerdict,
    /// Why; the next run of a redispatch is told it.
    pub reason: &'a str,
    /// For a redispatch, what the next run is told beyond the brief and the reason.
    pub amendment: Option<&'a str>,
    /// Who decided: a person ID, or `charge:operation:<codename>`.
    pub by: &'a str,
    /// When, as Unix seconds.
    pub at: f64,
    /// The reason a person passes a `done` over deliverables the probes do not find; none refuses
    /// it while any is open. Audited with the ones passed over.
    pub override_deliverables: Option<&'a str>,
}

impl<'a> VerifyingDecision<'a> {
    /// A decision of `by`, who found `verdict` for `reason`.
    pub fn new(
        operation: &'a str,
        mission: &'a str,
        verdict: OutcomeVerdict,
        reason: &'a str,
        by: &'a str,
        at: f64,
    ) -> Self {
        Self {
            operation,
            mission,
            run: None,
            verdict,
            reason,
            amendment: None,
            by,
            at,
            override_deliverables: None,
        }
    }

    /// This decision, when it is `done`, passing over the deliverables not found for `reason`.
    #[must_use]
    pub fn override_deliverables(mut self, reason: Option<&'a str>) -> Self {
        self.override_deliverables = reason;
        self
    }

    /// This decision on the Run `run` (a UID or handle), refused when another Run holds
    /// verification.
    #[must_use]
    pub fn run(mut self, run: Option<&'a str>) -> Self {
        self.run = run;
        self
    }

    /// This decision with what a redispatch tells the next run.
    #[must_use]
    pub fn amendment(mut self, amendment: Option<&'a str>) -> Self {
        self.amendment = amendment;
        self
    }

    /// The verdict a decision word names: `done`, `failed` or `redispatch`.
    pub fn verdict_named(word: &str) -> Option<OutcomeVerdict> {
        match word {
            "done" => Some(OutcomeVerdict::Confirmed),
            "failed" => Some(OutcomeVerdict::FailedVerification),
            "redispatch" => Some(OutcomeVerdict::Redispatch),
            _ => None,
        }
    }

    /// The word of the verdict: `done`, `failed` or `redispatch`.
    pub fn word(&self) -> &'static str {
        match self.verdict {
            OutcomeVerdict::Confirmed => "done",
            OutcomeVerdict::Redispatch => "redispatch",
            _ => "failed",
        }
    }

    fn verdict_record(&self) -> MissionVerdict {
        MissionVerdict::new(self.verdict, self.by, self.at, Some(self.reason.to_owned()))
            .amendment(self.amendment.map(str::to_owned))
    }
}

/// Why `latest`, the latest run at a Mission, is not one `operation` may decide, recommend
/// on or probe: it is not the Operation's, or not verifying.
///
/// # Errors
///
/// `NotFound` for no run or another Operation's; `Unsettled` with its state otherwise.
pub fn check_verifying(latest: &Option<RunRecord>, operation: &str) -> Result<(), RunError> {
    match latest {
        Some(record) if record.operation.as_deref().unwrap_or(NO_OPERATION) == operation => {
            let state = record
                .result
                .as_ref()
                .map_or("unrecorded", |result| result.state.as_str());
            if state == "verifying" && !record.status.is_closed() {
                Ok(())
            } else {
                Err(RunError::Unsettled(state.to_owned()))
            }
        }
        _ => Err(RunError::NotFound),
    }
}

/// The Run `run` (or the one [`judged_run`] picks) of a Mission of `operation`, if it can take
/// `judging` now. The write that follows checks again in its own transaction.
///
/// # Errors
///
/// As [`judged_run`].
pub fn check_judged(
    store: &dyn RegistryBackend,
    operation: &str,
    mission: &str,
    run: Option<&str>,
    judging: Judging,
) -> Result<RunRecord, RunError> {
    judged_run(
        store.mission_runs(mission)?,
        operation,
        run,
        judging,
        |key| store.lease(key),
    )
}

fn audit(decision: &VerifyingDecision<'_>, action: &str) -> AuditRecord {
    AuditRecord {
        id: uuid::Uuid::new_v4().to_string(),
        actor: decision.by.to_owned(),
        action: action.to_owned(),
        operation: decision.operation.to_owned(),
        resource: Some(format!("mission:{}", decision.mission)),
        target: format!("{} {}", decision.mission, decision.word()),
        at: decision.at,
    }
}

/// Refuses a `done` over deliverables `record`'s findings do not bear out, naming each with why: the
/// refusal a charge's `done` meets ([`deliverables::open`]), for a person. With `passing`, the
/// reason to pass over them, it stands, and an audit record names what was passed over, before
/// the verdict is recorded.
///
/// # Errors
///
/// [`RunError::Undelivered`] for any open deliverable and no reason; `Io` for a reason with
/// nothing in it, or an audit that cannot be written.
pub fn check_delivered(
    store: &dyn RegistryBackend,
    record: &RunRecord,
    passing: Option<&str>,
    (operation, by, at): (&str, &str, f64),
) -> Result<(), RunError> {
    let open = deliverables::open(record, &record.evidence);
    if open.is_empty() {
        return Ok(());
    }
    let Some(reason) = passing else {
        return Err(RunError::Undelivered(open));
    };
    if reason.trim().is_empty() {
        return Err(RunError::Io(std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            "passing over deliverables needs its reason",
        )));
    }
    let said = format!(
        "{} done over {}: {}",
        record.mission_id,
        open.iter()
            .map(ToString::to_string)
            .collect::<Vec<_>>()
            .join("; "),
        reason.trim()
    );
    let said = one_line_cut(&said, OVERRIDE_BYTES);
    store.record_audit(&AuditRecord {
        id: uuid::Uuid::new_v4().to_string(),
        actor: by.to_owned(),
        action: "mission.verify.override".to_owned(),
        operation: operation.to_owned(),
        resource: Some(format!("mission:{}", record.mission_id)),
        target: said,
        at,
    })?;
    Ok(())
}

/// The timeline entry of an applied decision. One that cannot be written is left out: the audit
/// record and the verdict stand.
fn timeline(
    store: &dyn RegistryBackend,
    decision: &VerifyingDecision<'_>,
    kind: &str,
    record: &RunRecord,
) {
    let mut event = TimelineEvent::new(kind, decision.word(), decision.operation, decision.at)
        .mission(record.mission_id.clone())
        .run(record.id.clone())
        .actor(decision.by);
    // The reason names what the decision found, such as the branch that is missing.
    if !decision.reason.trim().is_empty() {
        let reason = one_line_cut(decision.reason.trim(), store.limits().timeline.text_bytes);
        event = event.detail(TimelineDetailKey::Reason, reason);
    }
    let _ = store.record_event(&event);
}

/// Decides the verifying run: audited, recorded as its verdict, and on the timeline. The
/// Mission's Station then settles it done or failed, or queues the next run. A later decision
/// replaces this one until then.
///
/// # Errors
///
/// As [`judged_run`] for a Run being verified; `Io` for a decision out of
/// bounds, an audit that cannot be written, or a Registry failure.
pub fn decide(
    store: &dyn RegistryBackend,
    decision: &VerifyingDecision<'_>,
) -> Result<RunRecord, RunError> {
    let judged = check_judged(
        store,
        decision.operation,
        decision.mission,
        decision.run,
        Judging::Verifying,
    )?;
    if decision.verdict == OutcomeVerdict::Confirmed {
        check_delivered(
            store,
            &judged,
            decision.override_deliverables,
            (decision.operation, decision.by, decision.at),
        )?;
    }
    // Audited first: a decision that cannot be audited is not given.
    store.record_audit(&audit(decision, "mission.verify"))?;
    let record = store.record_verdict_on(
        decision.operation,
        decision.mission,
        decision.run,
        &decision.verdict_record(),
    )?;
    timeline(store, decision, "verify", &record);
    Ok(record)
}

/// Records what a charge at `desk` clearance advises for the verifying run, as `decide` does a
/// decision, except that nothing is settled: a person confirms it by deciding the same way.
///
/// # Errors
///
/// As [`decide`].
pub fn recommend(
    store: &dyn RegistryBackend,
    decision: &VerifyingDecision<'_>,
) -> Result<RunRecord, RunError> {
    check_judged(
        store,
        decision.operation,
        decision.mission,
        decision.run,
        Judging::Verifying,
    )?;
    store.record_audit(&audit(decision, "mission.recommend"))?;
    let record = store.record_recommendation_on(
        decision.operation,
        decision.mission,
        decision.run,
        &decision.verdict_record(),
    )?;
    timeline(store, decision, "recommend", &record);
    Ok(record)
}
