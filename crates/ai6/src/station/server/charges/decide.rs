//! The tools an Operation's charge decides with: what its Missions stand at, what a verifying one
//! was to deliver and what the probes found, and the decision itself.
//!
//! The charge is the Operation's 00 Agent in charge, so it verifies and the Station only provides.
//! A decision takes the path a person's does ([`decisions::decide`]): audited, recorded as the
//! run's verdict, on the timeline, and applied by the Mission's Station, which counts it on
//! the scorecard. A charge whose clearance has been lowered to `desk` recommends instead, and a
//! person confirms. A person's decision replaces a charge's, and a charge never replaces a person's.

use std::collections::BTreeMap;

use serde::Serialize;

use super::super::compartments::Reader;
use super::super::reports::{AnswerCall, AssessCall, ReportDesk};
use super::super::{DaemonState, agents, leases, verification};
use super::detail::reply;
use super::{area, unowned};
use crate::directorates::m::approvals::DEFAULT_REQUEST_TTL;
use crate::directorates::m::charges::ChargeScope;
use crate::directorates::m::deliverables::{self, Deliverable};
use crate::directorates::m::knowledge::fenced;
use crate::directorates::m::mission::MissionState;
use crate::directorates::m::reports::ReportFiling;
use crate::directorates::m::vetting::FindingKind;
use crate::directorates::medical::exposure::ExposureGate;
use crate::directorates::registry::approvals::ApprovalStatus;
use crate::directorates::registry::decisions::{self, VerifyingDecision};
use crate::directorates::registry::outcome::{AlreadyImplemented, MissionOutcome, SettledBy};
use crate::directorates::registry::reports::{
    Report, ReportAssessment, ReportFiler, ReportFilter, ReportLink, ReportLinkKind, ReportScope,
    ReportState,
};
use crate::directorates::registry::runs::{
    Evidence, Judging, OutcomeVerdict, ProbeResult, RunQuery, RunRecord, RunStatus,
    holds_verification,
};
use crate::directorates::registry::source_items::{self, ITEM_KIND};
use crate::directorates::registry::store::AuditRecord;
use crate::directorates::registry::timeline::{TimelineDetailKey, TimelineEvent};
use crate::directorates::registry::vetting::HeldBrief;

/// The prefix of the name a charge's decisions are recorded under.
const BY_PREFIX: &str = "charge:operation:";

/// The Mission a charge's tool names (a UID or a handle), and the Run of it (a UID or a handle) when
/// it names one.
#[derive(Clone, Copy)]
pub(in crate::station::server) struct Target<'a> {
    pub(in crate::station::server) mission: &'a str,
    pub(in crate::station::server) run: Option<&'a str>,
}

impl<'a> From<&'a String> for Target<'a> {
    fn from(mission: &'a String) -> Self {
        Self { mission, run: None }
    }
}

/// An Operation's charge at work on the Missions it keeps.
#[derive(Clone)]
pub(in crate::station::server) struct DecisionDesk {
    pub(in crate::station::server) state: DaemonState,
    pub(in crate::station::server) operation: String,
    agent: String,
    /// The charge's Run name, which its proposals name as their parent.
    key: String,
    /// M's charge: it decides the Missions of every Operation, not one Operation's.
    any: bool,
    /// The approvals standing on the charge, which a filed answer marks answered.
    standing: Option<super::Standings>,
}

impl DecisionDesk {
    pub(in crate::station::server) fn new(
        state: DaemonState,
        operation: String,
        agent: String,
        key: String,
    ) -> Self {
        Self {
            state,
            operation,
            agent,
            key,
            any: false,
            standing: None,
        }
    }

    /// The desk answers into `standing`: an approval it files `approval_not_enacted` for is
    /// answered, and is no longer offered.
    pub(in crate::station::server) fn answering(mut self, standing: super::Standings) -> Self {
        self.standing = Some(standing);
        self
    }

    /// The desk of M's charge, kept by `agent`: it decides the Missions of every Operation.
    pub(in crate::station::server) fn for_m(
        state: DaemonState,
        agent: String,
        key: String,
    ) -> Self {
        Self {
            state,
            operation: String::new(),
            agent,
            key,
            any: true,
            standing: None,
        }
    }

    /// Whether the desk is M's.
    pub(in crate::station::server) fn is_any(&self) -> bool {
        self.any
    }

    /// The Operations the charge keeps now, its own first.
    pub(super) fn kept(&self) -> Vec<String> {
        area::kept(&self.state.current().roster, &self.operation)
    }

    /// Whether the charge keeps `operation` now.
    pub(in crate::station::server) fn keeps(&self, operation: &str) -> bool {
        area::keeps(&self.state.current().roster, &self.operation, operation)
    }

    fn operation_only(&self) -> Result<(), String> {
        if self.any {
            Err("M's charge has no Operation of its own; the Operation's 00 does this".to_owned())
        } else {
            Ok(())
        }
    }

    pub(in crate::station::server) fn key(&self) -> &str {
        &self.key
    }

    fn by(&self) -> String {
        if self.any {
            "charge:m".to_owned()
        } else {
            format!("{BY_PREFIX}{}", self.operation)
        }
    }

    /// The latest run at the Mission `name` names (a UID or a handle), when the charge keeps its
    /// Operation.
    fn latest(&self, name: &str) -> Result<RunRecord, String> {
        let intake = &self.state.intake;
        let latest = match intake.latest_run(name).ok().flatten() {
            Some(record) => Some(record),
            None => {
                let handle = intake
                    .resolve_mission(name)
                    .map_err(|error| error.to_string())?
                    .ok_or("no Mission goes by that name")?;
                intake
                    .latest_run(&handle.mission_id)
                    .map_err(|error| error.to_string())?
            }
        };
        latest
            .filter(|record| {
                self.any || record.operation.as_deref().is_some_and(|op| self.keeps(op))
            })
            .ok_or_else(|| "that is not a Mission of your Operation".to_owned())
    }

    /// The Run a probe or a decision on `target` is on, with its Operation: the one a person's word
    /// would be on ([`decisions::check_judged`]).
    fn verifying(&self, target: Target<'_>) -> Result<(RunRecord, String), String> {
        let latest = self.latest(target.mission)?;
        // A Mission with no Operation is decided under no Operation's name.
        let operation = latest.operation.clone().unwrap_or_default();
        let record = decisions::check_judged(
            self.state.intake.as_ref(),
            &operation,
            &latest.mission_id,
            target.run,
            Judging::Verifying,
        )
        .map_err(|error| error.to_string())?;
        Ok((record, operation))
    }

    /// The Run `target` is read as: the one it names, in any state; else the one a decision would be
    /// on, and the latest when none is verifying.
    fn read(&self, target: Target<'_>) -> Result<RunRecord, String> {
        let latest = self.latest(target.mission)?;
        let Some(run) = target.run else {
            return Ok(self.verifying(target).map_or(latest, |(record, _)| record));
        };
        self.state
            .intake
            .mission_runs(&latest.mission_id)
            .map_err(|error| error.to_string())?
            .into_iter()
            .find(|record| {
                record.operation == latest.operation
                    && (record.id == run || record.handle.as_deref() == Some(run))
            })
            .ok_or_else(|| "that is not a Run of that Mission".to_owned())
    }

    /// The findings kept for the Run `id`.
    fn evidence_of(&self, id: &str) -> Vec<Evidence> {
        let record = self.state.intake.run(id).ok().flatten();
        record.map(|record| record.evidence).unwrap_or_default()
    }

    /// Whether this Station is verifying `record`, and so reads its deliverables itself.
    fn verifies_here(&self, record: &RunRecord) -> bool {
        let state = self.state.missions.lock().ok().and_then(|missions| {
            missions
                .get(&record.mission_id)
                .map(|mission| mission.state)
        });
        state == Some(MissionState::Verifying)
            && leases::run_hold(&self.state, &record.mission_id)
                .is_some_and(|hold| hold.id == record.id)
    }

    /// The Missions of the Operations you keep that are not settled: the run of each that is judged when none is
    /// named, with its state. That is the latest, unless it was lost while an earlier one is
    /// verifying.
    pub(in crate::station::server) fn missions(&self) -> Result<String, String> {
        let mut latest: BTreeMap<String, RunRecord> = BTreeMap::new();
        let kept = if self.any { Vec::new() } else { self.kept() };
        let find = |asked: fn() -> RunQuery| -> Result<Vec<RunRecord>, String> {
            let intake = &self.state.intake;
            let asked: Vec<RunQuery> = if self.any {
                vec![asked()]
            } else {
                kept.iter()
                    .map(|operation| asked().operation(operation.as_str()))
                    .collect()
            };
            let mut found = Vec::new();
            for query in asked {
                found.extend(
                    intake
                        .find_runs(&query)
                        .map_err(|error| error.to_string())?,
                );
            }
            Ok(found)
        };
        let open = find(|| RunQuery::new().open())?;
        for record in find(|| RunQuery::new().latest())? {
            match latest.get(&record.mission_id) {
                Some(held) if held.number >= record.number => {}
                _ => {
                    latest.insert(record.mission_id.clone(), record);
                }
            }
        }
        for record in open.into_iter().filter(holds_verification) {
            if let Some(held) = latest.get_mut(&record.mission_id)
                && (held.status == RunStatus::Lost
                    || (holds_verification(held) && held.number < record.number))
            {
                *held = record;
            }
        }
        let open: Vec<RunRecord> = latest
            .into_values()
            .filter(|record| !record.status.is_closed())
            .collect();
        let rows: Vec<MissionRow<'_>> = open
            .iter()
            .map(|record| MissionRow {
                mission: &record.mission_id,
                handle: &record.handle,
                operation: record.operation.as_deref(),
                number: record.number,
                state: record.result.as_ref().map(|result| result.state.as_str()),
                agent: record
                    .launch
                    .as_ref()
                    .and_then(|launch| launch.agent.as_deref()),
                decided: record.verdict.is_some(),
                recommended: record.recommendation.is_some(),
            })
            .collect();
        Ok(fenced("operation_missions", &rows))
    }

    /// One Run of a Mission: its brief, its final report, what it was to deliver, what the
    /// probes found and what has been decided.
    pub(in crate::station::server) fn detail<'a>(
        &self,
        target: impl Into<Target<'a>>,
    ) -> Result<String, String> {
        let record = self.read(target.into())?;
        Ok(fenced(
            "mission_detail",
            &super::run_detail(&self.state, &record),
        ))
    }

    /// What the Mission was to deliver.
    pub(in crate::station::server) fn deliverables<'a>(
        &self,
        target: impl Into<Target<'a>>,
    ) -> Result<String, String> {
        let record = self.read(target.into())?;
        Ok(fenced(
            "deliverables",
            &Deliverables {
                mission: &record.mission_id,
                number: record.number,
                deliverables: &record.deliverables,
            },
        ))
    }

    /// Reads every deliverable of the verifying run back and keeps what was found as its
    /// evidence. A Mission another Station holds is asked of that Station, which answers on its
    /// next pass.
    pub(in crate::station::server) fn probe<'a>(
        &self,
        target: impl Into<Target<'a>>,
    ) -> Result<String, String> {
        let (record, operation) = self.verifying(target.into())?;
        let now = unix_seconds();
        self.may_act(&record, now)?;
        let audit = AuditRecord {
            id: uuid::Uuid::new_v4().to_string(),
            actor: self.by(),
            action: "mission.probe".to_owned(),
            operation: operation.clone(),
            resource: Some(format!("mission:{}", record.mission_id)),
            target: record.mission_id.clone(),
            at: now,
        };
        self.state
            .intake
            .record_audit(&audit)
            .map_err(|error| error.to_string())?;
        if !self.verifies_here(&record) {
            self.state
                .intake
                .request_probe_on(&operation, &record.mission_id, Some(&record.id), now)
                .map_err(|error| error.to_string())?;
            return reply(&Asked {
                asked: true,
                note: "the Station holding this Mission reads its deliverables on its next \
                       pass; mission_detail then shows what it found",
            });
        }
        let found = verification::probe_and_record(&self.state, &record.mission_id)?;
        let evidence = self.evidence_of(&record.id);
        let fresh = evidence.len().saturating_sub(found);
        Ok(fenced(
            "deliverable_probe",
            &Found {
                mission: &record.mission_id,
                found: &evidence[fresh..],
            },
        ))
    }

    /// Refuses `done` for a Mission whose declared deliverables the probes do not find: each is
    /// read back now (a Mission another Station holds is asked to), and one that is missing, or
    /// whose look failed or could not be made, holds the Mission for a person or a redispatch. The
    /// rule is [`deliverables::open`], the one a person's `done` is held to.
    fn hold_unless_delivered(&self, record: &RunRecord, operation: &str) -> Result<(), String> {
        // What was declared, and what the Run's report claimed that was not.
        let owed: Vec<(Deliverable, bool)> = record
            .deliverables
            .iter()
            .map(|wanted| (wanted.clone(), false))
            .chain(
                record
                    .claimed
                    .iter()
                    .filter(|claim| !record.deliverables.contains(claim))
                    .map(|claim| (claim.clone(), true)),
            )
            .collect();
        if owed.is_empty() {
            return Ok(());
        }
        let here = self.verifies_here(record);
        // What the latest finding of a deliverable says, and whether it is fresh coverage of this
        // Run: another Run's, or a carried-over one a deliverable does not accept, is not.
        let latest = |evidence: &[Evidence], wanted: &Deliverable| {
            evidence
                .iter()
                .rev()
                .find(|found| &found.deliverable == wanted)
                .map(|found| {
                    (
                        found.result,
                        found.freshness(record).counts(wanted.accepts_prior),
                    )
                })
        };
        let mut evidence = record.evidence.clone();
        // What the charge already read back and found for this Run stands; anything else is read
        // now, also what could not be looked at then: its Operation may have an address since.
        if here
            && owed.iter().any(|(wanted, _)| {
                !matches!(latest(&evidence, wanted), Some((ProbeResult::Found, true)))
            })
        {
            verification::probe_and_record(&self.state, &record.mission_id)?;
            evidence = self.evidence_of(&record.id);
        }
        let open: Vec<String> = deliverables::open(record, &evidence)
            .iter()
            .map(ToString::to_string)
            .collect();
        if open.is_empty() {
            return Ok(());
        }
        if !here {
            self.state
                .intake
                .request_probe_on(
                    operation,
                    &record.mission_id,
                    Some(&record.id),
                    unix_seconds(),
                )
                .map_err(|error| error.to_string())?;
        }
        tracing::info!(
            "Mission {:?} is held, not passed: {}",
            record.mission_id,
            open.join("; ")
        );
        Err(format!(
            "held, not passed: what the Mission was to deliver is not all there: {}. Redispatch \
             or fail it, or leave it to a person",
            open.join("; ")
        ))
    }

    /// Whether this charge may act on the verifying run now: a person's decision is awaited
    /// when the Mission was sent up to one, and M decides only what no Operation charge covers.
    fn may_act(&self, record: &RunRecord, now: f64) -> Result<(), String> {
        if self.any {
            return unowned::m_may_decide(&self.state, record, now);
        }
        if unowned::handed_to(&self.state, record, unowned::Handoff::Person) {
            return Err("it was sent up to a person, who decides it".to_owned());
        }
        Ok(())
    }

    /// Refuses a redispatch past this charge's `max_redispatches` of one Mission, sending the
    /// Mission up instead: an Operation's charge to M, M to a person.
    fn within_redispatch_limit(&self, record: &RunRecord) -> Result<(), String> {
        let scope = if self.any {
            ChargeScope::M
        } else {
            ChargeScope::Operation(self.operation.clone())
        };
        let used = unowned::redispatches(&self.state, &record.mission_id, &self.by());
        let Some(most) = unowned::redispatch_limit(&self.state, &scope) else {
            return Ok(());
        };
        if used < most {
            return Ok(());
        }
        let to = if self.any {
            unowned::Handoff::Person
        } else {
            unowned::Handoff::M
        };
        unowned::hand_off(&self.state, record, to, &self.by(), used)?;
        Err(format!(
            "you have redispatched this Mission {used} times, as often as your charge allows; it \
             has gone to {}. Decide it done or failed, or leave it",
            match to {
                unowned::Handoff::M => "M's charge",
                unowned::Handoff::Person => "a person",
            }
        ))
    }

    /// Decides the verifying Mission `done` or `failed`, or redispatches it with `amendment`.
    /// Held at `desk` clearance, the charge records a recommendation a person confirms instead.
    pub(in crate::station::server) fn decide<'a>(
        &self,
        target: impl Into<Target<'a>>,
        word: &str,
        reason: &str,
        amendment: Option<&str>,
    ) -> Result<String, String> {
        let verdict = VerifyingDecision::verdict_named(word)
            .ok_or("a decision is done, failed or redispatch")?;
        if reason.trim().is_empty() {
            return Err("a decision needs its reason".to_owned());
        }
        if amendment.is_some() && verdict != OutcomeVerdict::Redispatch {
            return Err("only a redispatch takes an amendment".to_owned());
        }
        let (record, operation) = self.verifying(target.into())?;
        if let Some(by) = record
            .verdict
            .as_ref()
            .map(|given| given.by.as_str())
            .filter(|by| !by.starts_with("charge:") || *by != self.by())
        {
            return Err(format!("{by} has already decided this Mission"));
        }
        self.may_act(&record, unix_seconds())?;
        if verdict == OutcomeVerdict::Redispatch {
            self.within_redispatch_limit(&record)?;
        }
        if verdict == OutcomeVerdict::Confirmed {
            self.hold_unless_delivered(&record, &operation)?;
        }
        let clearance = agents::effective(
            &self.state,
            (!self.any).then_some(self.operation.as_str()),
            &self.agent,
        )
        .map_err(|error| error.to_string())?
        .clearance;
        let by = self.by();
        let at = unix_seconds();
        let decision =
            VerifyingDecision::new(&operation, &record.mission_id, verdict, reason, &by, at)
                .amendment(amendment)
                .run(Some(&record.id));
        let store = self.state.intake.as_ref();
        if clearance == "desk" {
            decisions::recommend(store, &decision).map_err(|error| error.to_string())?;
            return reply(&Recommended {
                recommended: word,
                settled: false,
                note: "your clearance is desk, so this is a recommendation a person confirms",
            });
        }
        decisions::decide(store, &decision).map_err(|error| error.to_string())?;
        reply(&Decided {
            decided: word,
            number: record.number,
            note: "the Mission's Station settles it, or queues the next run, on its next pass",
        })
    }
}

/// The findings a charge may settle a held brief for: a duplicate, the rate, work its tracker
/// proves landed. A brief held for anything else (screening, a malformed brief, the day's budget,
/// a review) waits for a person.
pub(in crate::station::server) const CHARGE_HELD: [FindingKind; 3] = [
    FindingKind::Duplicate,
    FindingKind::Rate,
    FindingKind::Landed,
];

impl DecisionDesk {
    /// Whether the charge may settle the held briefs of an Operation it keeps.
    pub(in crate::station::server) fn may_settle_held(&self) -> Result<(), String> {
        self.operation_only()?;
        let mut refused = None;
        for operation in self.kept() {
            match self.settles_held_in(&operation) {
                Ok(()) => return Ok(()),
                Err(reason) => {
                    refused.get_or_insert(reason);
                }
            }
        }
        Err(refused.unwrap_or_default())
    }

    /// Whether the charge may settle the held briefs of `operation`: that Operation's settings
    /// give them to it, the effective policy accepts that, and its clearance is above `desk`.
    pub(super) fn settles_held_in(&self, operation: &str) -> Result<(), String> {
        let current = self.state.current();
        let operation = current
            .roster
            .operation(operation)
            .map_err(|error| error.to_string())?;
        if !operation.vetting.charge_settles_held
            || !self.state.config.effective_policy().accepts_operation(
                &crate::directorates::m::policies::OperationKeys::of(operation),
                "vetting.charge_settles_held",
            )
        {
            return Err(
                "the Operation's rules, or the profile in use, leave held briefs to a person"
                    .to_owned(),
            );
        }
        let clearance = agents::effective(&self.state, Some(&self.operation), &self.agent)
            .map_err(|error| error.to_string())?
            .clearance;
        if clearance == "desk" {
            return Err("your clearance is desk, so a person settles held briefs".to_owned());
        }
        Ok(())
    }

    /// The held brief `key` and the Operation that holds it, when the charge may settle what it
    /// is held for.
    fn held_of_charge(&self, key: &str) -> Result<(HeldBrief, String), String> {
        self.may_settle_held()?;
        let most = self.state.intake.limits().held.results.or_max();
        let mut found = None;
        for operation in self.kept() {
            let held = self
                .state
                .intake
                .held_briefs(&operation, most)
                .map_err(|error| error.to_string())?;
            if let Some(held) = held.into_iter().find(|held| held.brief.key() == key) {
                found = Some((held, operation));
                break;
            }
        }
        let (held, operation) = found.ok_or("your Operation holds no such brief")?;
        self.settles_held_in(&operation)?;
        if let Some(kind) = held
            .vetting
            .kinds()
            .into_iter()
            .find(|kind| !CHARGE_HELD.contains(kind))
        {
            return Err(format!(
                "that brief is held for {}: a person decides it",
                ai6_diptel::word_of(&kind)
            ));
        }
        Ok((held, operation))
    }

    /// Audits and puts on the timeline what the charge did to a held brief.
    fn record_held(
        &self,
        operation: &str,
        key: &str,
        action: &str,
        reason: &str,
        at: f64,
    ) -> Result<(), String> {
        let audit = AuditRecord {
            id: uuid::Uuid::new_v4().to_string(),
            actor: self.by(),
            action: format!("mission.brief.{action}"),
            operation: operation.to_owned(),
            resource: None,
            target: key.to_owned(),
            at,
        };
        self.state
            .intake
            .record_audit(&audit)
            .map_err(|error| error.to_string())?;
        let event = TimelineEvent::new("intake", action, operation.to_owned(), at)
            .mission(key)
            .actor(self.by())
            .detail(TimelineDetailKey::Reason, reason.to_owned());
        let _ = self.state.intake.record_event(&event);
        Ok(())
    }

    /// Releases a brief held for a duplicate, the rate or landed work back to the queue, cleared of
    /// what it was held for, after the charge read the findings. Audited with the reason.
    pub(in crate::station::server) fn release_held_brief(
        &self,
        key: &str,
        reason: &str,
    ) -> Result<String, String> {
        if reason.trim().is_empty() {
            return Err("a release needs its reason".to_owned());
        }
        let (_, operation) = self.held_of_charge(key)?;
        let at = unix_seconds();
        self.state
            .intake
            .release_held(&operation, key, &self.by(), at)
            .map_err(|error| error.to_string())?;
        self.record_held(&operation, key, "released", reason, at)?;
        reply(&HeldDecided {
            brief: key,
            state: "queued",
        })
    }

    /// Settles a brief held because its tracker proves the work landed as already implemented,
    /// after the charge read the proof. Audited with the reason. A brief held for another kind
    /// that a charge may settle is released instead.
    pub(in crate::station::server) fn settle_held_brief(
        &self,
        key: &str,
        reason: &str,
    ) -> Result<String, String> {
        if reason.trim().is_empty() {
            return Err("a settlement needs its reason".to_owned());
        }
        let (held, operation) = self.held_of_charge(key)?;
        let Some(finding) = held
            .vetting
            .findings
            .iter()
            .find(|finding| finding.kind == FindingKind::Landed)
        else {
            return Err("the brief is not held for work its tracker proves done".to_owned());
        };
        let by = self.by();
        let outcome = MissionOutcome::AlreadyImplemented(AlreadyImplemented {
            mission_id: key.to_owned(),
            branch: finding.related.clone().unwrap_or_default(),
            by: SettledBy::Tracker,
            reason: format!("{}; confirmed by {by}: {}", finding.detail, reason.trim()),
            proofs: Vec::new(),
            evidence: None,
            agent: None,
            run_ids: Vec::new(),
            station: None,
        });
        let at = unix_seconds();
        self.state
            .intake
            .settle_held(&operation, key, &by, &outcome)
            .map_err(|error| error.to_string())?;
        self.record_held(&operation, key, "confirmed", reason, at)?;
        reply(&HeldDecided {
            brief: key,
            state: "already_implemented",
        })
    }

    /// Decides a green ink request the Operation's settings gave to its charge: approves it or
    /// refuses it with the reason, audited as the charge's. The Agent hears the decision as it
    /// hears a person's, and a person may still decide a request the charge has not.
    pub(in crate::station::server) fn decide_green_ink(
        &self,
        request: &str,
        revision: u32,
        decision: &str,
        reason: &str,
        option: Option<&str>,
    ) -> Result<String, String> {
        self.operation_only()?;
        let approve = match decision {
            "approve" => true,
            "reject" => false,
            _ => return Err("a decision is approve or reject".to_owned()),
        };
        let clearance = agents::effective(&self.state, Some(&self.operation), &self.agent)
            .map_err(|error| error.to_string())?
            .clearance;
        if clearance == "desk" {
            return Err("your clearance is desk, so a person decides green ink".to_owned());
        }
        let by = self.by();
        // A request is filed under the Operation it was asked in.
        let mut operation = self.operation.clone();
        for kept in self.kept() {
            let found = self.state.intake.approval(&kept, request, unix_seconds());
            if found.map_err(|error| error.to_string())?.is_some() {
                operation = kept;
                break;
            }
        }
        let decided = super::super::green_ink::decide_by_charge(
            &self.state.current(),
            &operation,
            request,
            &super::super::green_ink::ChargeRuling {
                by: &by,
                revision,
                approve,
                reason,
                option,
            },
        )?;
        reply(&GreenInkDecided {
            decided: &decided,
            request,
            note: "the Agent is told as it is of a person's decision",
        })
    }

    /// Releases the quarantine of `agent` in `operation` (every Operation when `None`) before its
    /// window passes, as M's charge. Only a quarantine a Station raised by itself is M's to
    /// release: one an operator put in place stays until an operator lifts it. The release is
    /// audited with the reason, and leaves the usual mark in the Agent's history.
    pub(in crate::station::server) fn release_quarantine(
        &self,
        agent: &str,
        operation: Option<&str>,
        reason: &str,
    ) -> Result<String, String> {
        if !self.any {
            return Err("an Operation's charge releases no quarantine; M's charge does".to_owned());
        }
        if reason.trim().is_empty() {
            return Err("a release needs its reason".to_owned());
        }
        let store = self.state.intake.as_ref();
        let record = store
            .quarantines()
            .map_err(|error| error.to_string())?
            .into_iter()
            .find(|record| record.agent == agent && record.operation.as_deref() == operation)
            .ok_or("that Agent has no such quarantine")?;
        if !record.by.starts_with("station:") {
            return Err(format!(
                "{} quarantined that Agent; only an operator lifts it",
                record.by
            ));
        }
        let at = unix_seconds();
        let audit = AuditRecord {
            id: uuid::Uuid::new_v4().to_string(),
            actor: self.by(),
            action: "agent.quarantine.release".to_owned(),
            operation: operation.unwrap_or_default().to_owned(),
            resource: operation
                .is_none()
                .then(|| format!("station:{}", self.state.station_id)),
            target: agent.to_owned(),
            at,
        };
        store
            .record_audit(&audit)
            .map_err(|error| error.to_string())?;
        let released = store
            .lift_quarantine(agent, operation, None, at)
            .map_err(|error| error.to_string())?;
        if !released {
            return Err("that quarantine was already lifted".to_owned());
        }
        tracing::info!("charge:m released the quarantine of Agent {agent:?}: {reason}");
        reply(&Released {
            released: agent,
            note: "its stopped Missions go back to the queue on the Station's next pass",
        })
    }

    /// The Source items of the Operations you keep that wait for a decision, the longest waiting
    /// first.
    pub(in crate::station::server) fn items(&self) -> Result<String, String> {
        self.operation_only()?;
        let mut open = Vec::new();
        for operation in self.kept() {
            let filter = ReportFilter::all()
                .in_scope(ReportScope::Operation(operation))
                .of_kind(ITEM_KIND)
                .in_state(ReportState::Open);
            open.extend(
                self.state
                    .intake
                    .reports(&filter)
                    .map_err(|error| error.to_string())?,
            );
        }
        open.sort_by(|a, b| a.created.total_cmp(&b.created));
        let rows: Vec<ItemRow<'_>> = open.iter().map(item_row).collect();
        Ok(fenced("source_items", &rows))
    }

    /// One Source item as the Source reported it, with the words of the item.
    pub(in crate::station::server) fn item(&self, id: &str) -> Result<String, String> {
        self.operation_only()?;
        let mut found = Err("your Operation has no such item".to_owned());
        for (at, operation) in self.kept().iter().enumerate() {
            let item = source_items::item_report(self.state.intake.as_ref(), operation, id);
            match item {
                Ok(report) => {
                    found = Ok(report);
                    break;
                }
                // Its own Operation's refusal is the one it reads.
                Err(error) if at == 0 => found = Err(error.to_string()),
                Err(_) => {}
            }
        }
        let report = found?;
        let row = ItemDetail {
            row: item_row(&report),
            text: &report.text,
            labels: report.item.as_ref().map(|item| item.labels.as_slice()),
            author: report.item.as_ref().and_then(|item| item.author.as_deref()),
            links: &report.links,
            assessment: &report.assessment,
        };
        Ok(fenced("source_item", &row))
    }

    /// Assesses an open Report of the Operation: `mission`, `duplicate`, `related`, `no_action`,
    /// `awaiting`, `later` or `decision`, as the call says, with the credibility, priority and
    /// judgement it states. A `mission` of a Source item is queued by the Station that polls the
    /// Source, vetted as any brief is. At `desk` clearance the charge assesses nothing and a
    /// person does.
    pub(in crate::station::server) fn assess(&self, call: AssessCall) -> Result<String, String> {
        if self.any {
            // M's charge also assesses the `m` scope and any scope with no charge of its own,
            // each as the charge, audited first; anything else is a Report it does not cover.
            let scope = self
                .state
                .intake
                .report(&call.report)
                .ok()
                .flatten()
                .map(|report| report.scope);
            if scope.is_some_and(|scope| scope != ReportScope::Global) {
                return super::settle::assess(
                    &self.state,
                    &crate::directorates::m::charges::ChargeScope::M,
                    &self.agent,
                    &call,
                );
            }
            // M's charge decides what is proposed to the global scope, as a person with
            // `memory.write` on `config:memory` may.
            return ReportDesk::for_m(self.state.clone()).assess(
                &self.reader(),
                &call,
                &self.by(),
                DEFAULT_REQUEST_TTL,
            );
        }
        self.above_desk("your clearance is desk, so a person assesses a report")?;
        let ttl = self.question_ttl(&self.operation_of_report(&call.report));
        ReportDesk::new(self.state.clone()).assess(&self.reader(), &call, &self.by(), ttl)
    }

    /// Refuses, as `refusal`, a charge whose Agent works at `desk` clearance.
    fn above_desk(&self, refusal: &str) -> Result<(), String> {
        let clearance = agents::effective(&self.state, Some(&self.operation), &self.agent)
            .map_err(|error| error.to_string())?
            .clearance;
        if clearance == "desk" {
            return Err(refusal.to_owned());
        }
        Ok(())
    }

    /// The Operation of the Report `id` when the charge keeps it, else the charge's own.
    fn operation_of_report(&self, id: &str) -> String {
        match self.state.intake.report(id).ok().flatten().map(|r| r.scope) {
            Some(ReportScope::Operation(operation)) if self.keeps(&operation) => operation,
            _ => self.operation.clone(),
        }
    }

    /// How long a question of `operation` to those who sign waits for them.
    fn question_ttl(&self, operation: &str) -> std::time::Duration {
        self.state
            .current()
            .roster
            .operation(operation)
            .map_or(DEFAULT_REQUEST_TTL, |operation| {
                operation.green_ink.request_ttl()
            })
    }

    /// Answers what a person wrote on a question the charge referred, or asks it again in other
    /// words. At `desk` clearance it only answers.
    pub(in crate::station::server) fn answer_question(
        &self,
        call: &AnswerCall,
    ) -> Result<String, String> {
        self.operation_only()?;
        if call.asks_again() {
            self.above_desk(
                "your clearance is desk, so you answer with text and a person asks the question",
            )?;
        }
        let asked_in = self
            .kept()
            .into_iter()
            .find(|operation| {
                let referral = self.state.intake.referral(operation, &call.request);
                referral.is_ok_and(|referral| referral.is_some())
            })
            .unwrap_or_else(|| self.operation.clone());
        ReportDesk::new(self.state.clone()).answer_question(
            &self.reader(),
            call,
            &self.by(),
            self.question_ttl(&asked_in),
        )
    }

    /// Opens an assessed or closed Report of the Operation again, for the reason given.
    pub(in crate::station::server) fn reopen(&self, id: &str, why: &str) -> Result<String, String> {
        self.operation_only()?;
        self.above_desk("your clearance is desk, so a person opens a report again")?;
        ReportDesk::new(self.state.clone()).reopen(&self.reader(), id, why, &self.by())
    }

    /// Files a Report to the Operation, linked to the person's approval and its Mission, saying
    /// why the charge cannot enact the approved step. The approval is left as it is: it still
    /// covers the step until it lapses.
    pub(in crate::station::server) fn approval_not_enacted(
        &self,
        approval: &str,
        why: &str,
    ) -> Result<String, String> {
        self.operation_only()?;
        if why.trim().is_empty() {
            return Err("say why the approval cannot be enacted".to_owned());
        }
        let now = unix_seconds();
        let mut found = None;
        for operation in self.kept() {
            let status = self.state.intake.approval(&operation, approval, now);
            if let Some(status) = status.map_err(|error| error.to_string())? {
                found = Some((status, operation));
                break;
            }
        }
        let Some((ApprovalStatus::Decided(decided), operation)) = found else {
            return Err("that is no decided approval of your Operation".to_owned());
        };
        if !decided.is_live(now) || decided.used_at.is_some() || decided.spent_at.is_some() {
            return Err("that approval is no longer waiting to be enacted".to_owned());
        }
        let request = &decided.request;
        let state = &self.state;
        let report = ReportFiling {
            title: format!(
                "Approved {} of {} is not enacted",
                request.scope.kind, request.scope.target
            ),
            text: why.to_owned(),
            severity: Some("warning".to_owned()),
            kind: Some(super::notice::NOT_ENACTED_KIND.to_owned()),
            ..ReportFiling::default()
        }
        .into_report(
            ReportScope::Operation(operation.clone()),
            ReportFiler::Charge {
                agent: self.agent.clone(),
                scope: format!("operation:{}", self.operation),
                run: self.key.clone(),
            },
            [
                ReportLink::new(ReportLinkKind::Decision, &request.id),
                ReportLink::mission(request.mission.as_str()),
            ],
            now,
            &state.intake.limits().reports,
            &state
                .config
                .report_settings()
                .unwrap_or_else(|_| state.roster.settings().reports.clone()),
        )?;
        state
            .intake
            .file_report(&report)
            .map_err(|error| format!("the report was not filed: {error}"))?;
        let audit = AuditRecord {
            id: uuid::Uuid::new_v4().to_string(),
            actor: self.by(),
            action: "approval.not_enacted".to_owned(),
            operation,
            resource: Some(format!("mission:{}", request.mission)),
            target: request.id.clone(),
            at: now,
        };
        state
            .intake
            .record_audit(&audit)
            .map_err(|error| error.to_string())?;
        if let Some(standing) = &self.standing
            && let Ok(mut held) = standing.lock()
            && let Some(held) = held.get_mut(&request.id)
        {
            held.record.answered = true;
        }
        reply(&Filed {
            filed: true,
            report: report.id,
            approval: request.id.clone(),
        })
    }

    /// The charge as a reader of its own Operation's Reports.
    fn reader(&self) -> Reader {
        Reader {
            agent: self.agent.clone(),
            operation: self.operation.clone(),
            mission: None,
            exposure: ExposureGate::default(),
        }
    }
}

/// An item Report as a row of a list.
fn item_row(report: &Report) -> ItemRow<'_> {
    let item = report.item.as_ref();
    ItemRow {
        report: &report.id,
        operation: match &report.scope {
            ReportScope::Operation(operation) => Some(operation.as_str()),
            _ => None,
        },
        source: match &report.filer {
            ReportFiler::Source { source, .. } => Some(source.as_str()),
            _ => None,
        },
        item: item.map(|item| item.id.as_str()),
        url: item.and_then(|item| item.url.as_deref()),
        title: &report.title,
        state: report.state,
        decision: report
            .assessment
            .as_ref()
            .map(|assessment| assessment.verdict.as_str()),
        filed: report.created,
        changed: report.updated,
    }
}

/// One Mission with an open Run.
#[derive(Serialize)]
struct MissionRow<'a> {
    mission: &'a str,
    handle: &'a Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    operation: Option<&'a str>,
    number: u32,
    state: Option<&'a str>,
    agent: Option<&'a str>,
    decided: bool,
    recommended: bool,
}

/// What the Mission was to deliver.
#[derive(Serialize)]
struct Deliverables<'a> {
    mission: &'a str,
    number: u32,
    deliverables: &'a [Deliverable],
}

/// A probe asked of the Station that holds the Mission.
#[derive(Serialize)]
struct Asked {
    asked: bool,
    note: &'static str,
}

/// What a probe found, newest last.
#[derive(Serialize)]
struct Found<'a> {
    mission: &'a str,
    found: &'a [Evidence],
}

/// A recommendation a person confirms.
#[derive(Serialize)]
struct Recommended<'a> {
    recommended: &'a str,
    settled: bool,
    note: &'static str,
}

/// What became of a held brief.
#[derive(Serialize)]
struct HeldDecided<'a> {
    brief: &'a str,
    state: &'static str,
}

/// A green ink decision taken.
#[derive(Serialize)]
struct GreenInkDecided<'a> {
    decided: &'a str,
    request: &'a str,
    note: &'static str,
}

/// A quarantine released.
#[derive(Serialize)]
struct Released<'a> {
    released: &'a str,
    note: &'static str,
}

/// A Report filed for an approval the charge did not enact.
#[derive(Serialize)]
struct Filed {
    filed: bool,
    report: String,
    approval: String,
}

/// A decision taken.
#[derive(Serialize)]
struct Decided<'a> {
    decided: &'a str,
    number: u32,
    note: &'static str,
}

/// An item Report as a row of a list.
#[derive(Serialize)]
struct ItemRow<'a> {
    report: &'a str,
    /// The Operation the item is for.
    #[serde(skip_serializing_if = "Option::is_none")]
    operation: Option<&'a str>,
    source: Option<&'a str>,
    item: Option<&'a str>,
    url: Option<&'a str>,
    title: &'a str,
    state: ReportState,
    decision: Option<&'a str>,
    filed: f64,
    changed: f64,
}

/// An item Report with the words of the item.
#[derive(Serialize)]
struct ItemDetail<'a> {
    #[serde(flatten)]
    row: ItemRow<'a>,
    text: &'a str,
    labels: Option<&'a [String]>,
    author: Option<&'a str>,
    links: &'a [ReportLink],
    assessment: &'a Option<ReportAssessment>,
}

fn unix_seconds() -> f64 {
    super::super::unix_now()
}

#[cfg(all(test, feature = "cables-mcp"))]
#[path = "decide_tests.rs"]
mod tests;

#[cfg(all(test, feature = "cables-mcp"))]
#[path = "green_ink_tests.rs"]
mod green_ink_tests;
