//! What a charge does about what it finds: the tools of its scope for fixing its area.
//!
//! A charge owns its area and may act in all of it: M's charge in all of AI6, a Station's charge
//! in its Station, an Operation's charge in its Operation. Every act here is audited before it is
//! taken, with the charge as actor, and a refused audit refuses the act; each also checks that the
//! charge still holds its lease. A Mission outside the charge's scope answers as one that does not
//! exist. A Station's charge reads state, never an Operation's text (that crosses an Operation),
//! and decides no Operation's outcome: a Mission waiting to be verified is its 00's.

use crate::TimelineDetailKey;
use crate::directorates::m::mission::MissionState;
use crate::wire::controls::PassedOver;
use serde::Serialize;

use super::super::{DaemonState, unix_now};
use super::area::{self, MissionView, StuckDetail};
use super::detail::reply;
use super::notice::{self, Notice};
use super::settle;
use crate::directorates::m::charges::ChargeScope;
use crate::directorates::m::compartments::{
    CompartmentAction, CompartmentResource, FieldPrincipal,
};
use crate::directorates::m::knowledge::fenced;
use crate::directorates::m::reports::ReportFiling;
use crate::directorates::registry::brief_data::LeaseMeta;
use crate::directorates::registry::outcome::{Ended, MissionOutcome};
use crate::directorates::registry::reports::{Report, ReportFiler, ReportScope};
use crate::directorates::registry::runs::{RunError, RunRecord, RunResult, RunStatus};
use crate::directorates::registry::store::{AuditRecord, LeaseRecovery, recorded_window};
use crate::directorates::registry::timeline::TimelineEvent;
use crate::station::server::reports::AssessCall;

mod add;
pub(in crate::station::server) use add::NewStation;
mod heal;
pub(in crate::station::server) use heal::close_healed;
mod host;
mod look;

/// The tools a charge fixes its area with.
#[derive(Clone)]
pub(in crate::station::server) struct AreaDesk {
    state: DaemonState,
    scope: ChargeScope,
    agent: String,
    /// The terminals M has open on other Stations' hosts and their Theaters.
    terminals: crate::station::server::head_of_station::Terminals,
    /// The heals M started that outlasted their call.
    heals: heal::Heals,
}

/// The reason a refused Mission answers with, whether it exists or not.
fn not_yours(scope: &ChargeScope) -> String {
    match scope {
        ChargeScope::M => "no such Mission".to_owned(),
        ChargeScope::Operation(_) => "that is not a Mission of your Operation".to_owned(),
        ChargeScope::Station(_) | ChargeScope::EveryStation => {
            "that is not a Mission of your Station".to_owned()
        }
    }
}

impl AreaDesk {
    pub(in crate::station::server) fn new(
        state: DaemonState,
        scope: ChargeScope,
        agent: impl Into<String>,
    ) -> Self {
        Self {
            state,
            scope,
            agent: agent.into(),
            terminals: Default::default(),
            heals: heal::Heals::default(),
        }
    }

    /// Whether the charge is M's.
    pub(in crate::station::server) fn is_m(&self) -> bool {
        self.scope == ChargeScope::M
    }

    /// Whether the charge is a Station's.
    pub(in crate::station::server) fn is_station(&self) -> bool {
        self.scope.station().is_some()
    }

    /// The charge as the actor of an audit record and a timeline event.
    pub(in crate::station::server) fn actor(&self) -> String {
        format!("charge:{}", self.scope)
    }

    /// Whether this Station still runs the charge under the lease it holds.
    fn admit(&self) -> Result<(), String> {
        let scope = self.scope.to_string();
        let live = self
            .state
            .charges
            .get(&scope)
            .filter(|live| !live.closing.load(std::sync::atomic::Ordering::Acquire))
            .ok_or("this Station no longer runs the charge")?;
        let record = self
            .state
            .intake
            .charge(&scope)
            .map_err(|error| error.to_string())?
            .ok_or("the charge has no record")?;
        if record.station != self.state.station_id
            || record.fence != live.fence.load(std::sync::atomic::Ordering::Acquire)
            || record.lease_expires < unix_now()
        {
            return Err("the charge no longer holds its lease".to_owned());
        }
        Ok(())
    }

    /// [`admit`](Self::admit) off the async workers: it reads the Registry.
    async fn admitted(&self) -> Result<(), String> {
        let desk = self.clone();
        tokio::task::spawn_blocking(move || desk.admit())
            .await
            .map_err(|_| "the call failed".to_owned())?
    }

    /// How many characters of text one act records, from the charge's `max_text_chars`.
    fn text_chars(&self) -> usize {
        self.state
            .roster
            .charges()
            .get(&self.scope.to_string())
            .map_or(
                crate::directorates::m::charges::ChargeDefinition::DEFAULTS
                    .max_text_chars
                    .or_max(),
                |charge| charge.settings.max_text_chars.or_max(),
            )
    }

    /// Writes the audit record of an act the charge is about to take; no record, no act.
    fn audit(&self, action: &str, operation: Option<&str>, target: &str) -> Result<(), String> {
        let record = AuditRecord {
            id: format!("{action}-{}", uuid::Uuid::new_v4().simple()),
            actor: self.actor(),
            action: action.to_owned(),
            operation: operation.unwrap_or_default().to_owned(),
            resource: Some(format!("station:{}", self.state.station_id)),
            target: target.chars().take(self.text_chars()).collect(),
            at: unix_now(),
        };
        self.state.intake.record_audit(&record).map_err(|error| {
            format!("the act was not taken, since its audit record could not be written: {error}")
        })
    }

    fn allows(&self, view: &MissionView) -> Result<(), String> {
        let ours = match &self.scope {
            ChargeScope::M => true,
            ChargeScope::Operation(own) => view
                .operation
                .as_deref()
                .is_some_and(|operation| area::keeps(&self.state.current().roster, own, operation)),
            ChargeScope::Station(own) => view.station.as_deref() == Some(own.as_str()),
            ChargeScope::EveryStation => false,
        };
        ours.then_some(()).ok_or_else(|| not_yours(&self.scope))
    }

    /// The Mission `name` names (a UID or a handle), as the Registry has it, when it is the
    /// charge's. Blocks.
    fn find(&self, name: &str) -> Result<MissionView, String> {
        self.find_noting(name, None)
    }

    /// As [`find`](Self::find). With `passed`, a Run record that cannot be read is passed over and
    /// named there (family, key and where it fails, never a value), and the Mission is found by the
    /// brief its claim holds: a cancel ends work and starts none, so it does not depend on the
    /// record that wedged the Mission. A Mission or brief record that cannot be read refuses,
    /// naming its family and key.
    fn find_noting(
        &self,
        name: &str,
        mut passed: Option<&mut Vec<PassedOver>>,
    ) -> Result<MissionView, String> {
        let intake = &self.state.intake;
        let unreadable = |family: &str, key: &str, error: &std::io::Error| {
            format!(
                "the {} could not be read",
                PassedOver::of(family, error).keyed(key)
            )
        };
        let id = match intake
            .resolve_mission(name)
            .map_err(|error| unreadable("Mission record", name, &error))?
        {
            Some(found) => found.mission_id,
            None => name.to_owned(),
        };
        let now = unix_now();
        let queue = intake
            .list_new()
            .map_err(|error| unreadable("brief record", &id, &error))?;
        let waiting = queue.iter().find(|brief| brief.key() == id);
        let latest = match (intake.latest_run(&id), passed.as_deref_mut()) {
            (Ok(latest), _) => latest,
            (Err(error), Some(passed)) => {
                passed.push(PassedOver::of("Run record", &error).keyed(&id));
                None
            }
            (Err(error), None) => return Err(unreadable("Run record", &id, &error)),
        };
        let run_passed = passed.as_ref().is_some_and(|passed| !passed.is_empty());
        let view = match latest {
            Some(run) => area::run_view(&run, waiting.is_some(), now).unwrap_or_else(|| {
                let mut view = MissionView {
                    mission: run.mission_id.clone(),
                    handle: None,
                    operation: run.operation.clone(),
                    station: Some(run.station.clone()),
                    agent: None,
                    state: run
                        .result
                        .as_ref()
                        .map_or("failed", |result| result.state.as_str())
                        .to_owned(),
                    number: run.number,
                    run: Some(run.id.clone()),
                    since: run.closed_at,
                    unheld: true,
                    decided: run.verdict.is_some(),
                    reason: None,
                };
                view.handle = run.handle.as_deref().map(|handle| {
                    handle
                        .rsplit_once('.')
                        .map_or(handle, |(m, _)| m)
                        .to_owned()
                });
                view
            }),
            None if run_passed && waiting.is_none() => {
                let filed = intake
                    .filed_brief(&id)
                    .map_err(|error| unreadable("brief record", &id, &error))?
                    .ok_or_else(|| not_yours(&self.scope))?;
                MissionView {
                    mission: id.clone(),
                    handle: filed.brief.handle.clone(),
                    operation: filed.brief.operation.clone(),
                    station: None,
                    agent: filed.brief.agent.clone(),
                    state: filed.state.to_string(),
                    number: 0,
                    run: None,
                    since: None,
                    unheld: false,
                    decided: false,
                    reason: None,
                }
            }
            None => {
                let brief = waiting.ok_or_else(|| not_yours(&self.scope))?;
                MissionView {
                    mission: id.clone(),
                    handle: brief.handle.clone(),
                    operation: brief.operation.clone(),
                    station: None,
                    agent: brief.agent.clone(),
                    state: "queued".to_owned(),
                    number: 0,
                    run: None,
                    since: None,
                    unheld: true,
                    decided: false,
                    reason: None,
                }
            }
        };
        self.allows(&view)?;
        Ok(view)
    }

    /// Refuses a Mission whose outcome is being decided: that is the Operation's 00's to verify.
    fn not_an_outcome(&self, view: &MissionView) -> Result<(), String> {
        if !matches!(view.state.as_str(), "verifying" | "held") {
            return Ok(());
        }
        Err(if self.is_station() {
            "a Mission waiting for its outcome is its Operation's to decide, not the Station's; \
             notify_person says so"
                .to_owned()
        } else {
            "a Mission waiting for its outcome is decided with verify_mission or redispatch, not \
             as stuck work"
                .to_owned()
        })
    }

    fn timeline(&self, action: &str, view: &MissionView, detail: &str) {
        let Some(operation) = view.operation.as_deref() else {
            return;
        };
        let event = TimelineEvent::new("charge", action, operation, unix_now())
            .mission(view.mission.clone())
            .actor(self.actor())
            .detail(
                TimelineDetailKey::Reason,
                detail.chars().take(self.text_chars()).collect::<String>(),
            );
        let _ = self.state.intake.record_event(&event);
    }

    /// The Missions of the area by state, what is stuck, and for M the charges. Blocks.
    pub(in crate::station::server) fn board(
        &self,
        only_state: Option<&str>,
        operation: Option<&str>,
    ) -> Result<String, String> {
        let now = unix_now();
        let views = area::missions(&self.state, &self.scope, now).map_err(|e| e.to_string())?;
        let mut by_state: std::collections::BTreeMap<String, Vec<BoardMission<'_>>> =
            Default::default();
        for view in views
            .iter()
            .filter(|view| only_state.is_none_or(|wanted| view.state == wanted))
            .filter(|view| operation.is_none_or(|wanted| view.operation.as_deref() == Some(wanted)))
        {
            by_state
                .entry(view.state.clone())
                .or_default()
                .push(BoardMission {
                    mission: &view.mission,
                    handle: &view.handle,
                    operation: &view.operation,
                    station: &view.station,
                    agent: &view.agent,
                    run: view.number,
                    since: view.since,
                    held_by_no_run: view.unheld,
                    decided: view.decided,
                    // Reasons are an Operation's words; a Station's charge reads state alone.
                    reason: if self.is_station() {
                        None
                    } else {
                        view.reason.as_deref()
                    },
                });
        }
        let mut board = Board {
            scope: self.scope.to_string(),
            missions_by_state: by_state,
            stuck: None,
            open_reports: None,
            charges: None,
        };
        if let Some(charge) = self
            .state
            .current()
            .roster
            .charges()
            .get(&self.scope.to_string())
        {
            let mut first_seen = self
                .state
                .charges
                .get(&self.scope.to_string())
                .and_then(|live| live.first_seen.lock().ok().map(|seen| seen.clone()))
                .unwrap_or_default();
            let survey = area::survey(&self.state, charge, &mut first_seen, now);
            board.stuck = Some(
                survey
                    .stuck
                    .iter()
                    .map(|stuck| area::stuck_detail(stuck, now))
                    .collect(),
            );
            board.open_reports = Some(survey.open_reports);
        }
        if self.scope == ChargeScope::M {
            let charges = self.state.intake.charges().map_err(|e| e.to_string())?;
            board.charges = Some(
                charges
                    .iter()
                    .map(|record| ChargeRow {
                        scope: record.scope.clone(),
                        station: record.station.clone(),
                        lease_lapsed: record.lease_expires < now,
                        last_wake: record.last_wake,
                    })
                    .collect(),
            );
        }
        Ok(fenced("board", &board))
    }

    /// One Mission as a Station's charge reads it: where it stands and each Run's state, never
    /// the Operation's text. Blocks.
    pub(in crate::station::server) fn state_of(&self, name: &str) -> Result<String, String> {
        let view = self.find(name)?;
        let mut runs: Vec<_> = self
            .state
            .intake
            .mission_runs(&view.mission)
            .map_err(|error| error.to_string())?;
        runs.sort_by_key(|run| run.number);
        let runs: Vec<RunRow<'_>> = runs
            .iter()
            .map(|run| RunRow {
                number: run.number,
                run: &run.id,
                station: &run.station,
                status: run.status,
                state: run.result.as_ref().map(|result| result.state.as_str()),
                decided: run.verdict.as_ref().map(|verdict| verdict.verdict),
            })
            .collect();
        Ok(fenced(
            "mission_detail",
            &MissionRow {
                mission: &view.mission,
                handle: &view.handle,
                operation: &view.operation,
                station: &view.station,
                state: &view.state,
                since: view.since,
                held_by_no_run: view.unheld,
                runs,
                text: "the Operation's brief and report are outside a Station's area",
            },
        ))
    }

    /// Files the Mission as `failed` or `stalled` for `reason`, when nothing holds it. Blocks.
    pub(in crate::station::server) fn settle(
        &self,
        name: &str,
        outcome: &str,
        reason: &str,
    ) -> Result<String, String> {
        self.admit()?;
        if !matches!(outcome, "failed" | "stalled") {
            return Err("a stuck Mission is settled as failed or stalled".to_owned());
        }
        if reason.trim().is_empty() {
            return Err("settling needs its reason".to_owned());
        }
        let view = self.find(name)?;
        self.not_an_outcome(&view)?;
        if matches!(
            view.state.as_str(),
            "done" | "failed" | "abandoned" | "blown"
        ) {
            return Err(format!("it is already over ({})", view.state));
        }
        if !view.unheld {
            return Err("a Run holds it, so it is not stuck".to_owned());
        }
        if view.number == 0 {
            return Err("it has no Run: cancel_mission withdraws a queued Mission".to_owned());
        }
        let intake = &self.state.intake;
        let run = intake
            .latest_run(&view.mission)
            .map_err(|error| error.to_string())?
            .ok_or("it has no Run")?;
        let now = unix_now();
        if run.status == RunStatus::Active && run.leased_at(now) {
            return Err("its Run's lease is live: a Station still holds it".to_owned());
        }
        if outcome == "failed" {
            self.brief_can_be_filed(&view.mission)?;
        }
        self.audit(
            "mission.settle",
            view.operation.as_deref(),
            &format!("{} {outcome}", view.mission),
        )?;
        self.lose_unheld(&run, reason)?;
        // The window that is stuck may have no Run yet: the latest is then the last window's, and
        // this is not how that one ended.
        let window = match intake
            .filed_brief(&view.mission)
            .map_err(|error| error.to_string())?
        {
            Some(filed) => recorded_window(&filed.brief).map(str::to_owned),
            None => run.window.clone(),
        };
        let latest = RunResult::new(outcome).reason(Some(reason.to_owned()));
        let earlier =
            RunResult::new(MissionState::Abandoned).reason(Some(RunResult::SUPERSEDED.to_owned()));
        let settled = intake
            .settle_results(&view.mission, window.as_deref(), &latest, &earlier)
            .map_err(|error| error.to_string())?;
        let filed = if outcome == "failed" {
            self.file_failed(&view.mission, reason)?
        } else {
            "left as it is"
        };
        self.timeline("settled", &view, reason);
        reply(&Settled {
            settled: outcome,
            mission: &view.mission,
            runs_settled: settled,
            brief: filed,
        })
    }

    /// Gives up a Run whose lease lapsed. Any refusal but `Ended` stops the act: a holder that
    /// renewed meanwhile still has the Run.
    pub(in crate::station::server) fn lose_unheld(
        &self,
        run: &RunRecord,
        reason: &str,
    ) -> Result<(), String> {
        if run.status != RunStatus::Active {
            return Ok(());
        }
        match self.state.intake.lose_run(&run.id, reason) {
            Ok(_) | Err(RunError::Ended) => Ok(()),
            Err(error) => Err(format!("its Run could not be given up: {error}")),
        }
    }

    /// Whether the Mission's brief may be filed failed now: refused, before anything is changed,
    /// while a Station's lease on it is live or it is filed done.
    fn brief_can_be_filed(&self, mission: &str) -> Result<(), String> {
        let intake = &self.state.intake;
        let Some(filed) = intake
            .filed_brief(mission)
            .map_err(|error| error.to_string())?
        else {
            return Ok(());
        };
        match filed.state.as_str() {
            "claimed" => {
                let lease = intake
                    .lease(mission)
                    .map_err(|error| error.to_string())?
                    .ok_or("its brief has no lease")?;
                if lease.expires() >= unix_now() {
                    return Err(format!(
                        "Station {:?}'s lease on its brief has not lapsed; settle it once it has",
                        lease.station()
                    ));
                }
                Ok(())
            }
            "done" => Err("its brief is filed done".to_owned()),
            _ => Ok(()),
        }
    }

    /// Files the Mission's brief failed, whatever state the Registry holds it in.
    fn file_failed(&self, mission: &str, reason: &str) -> Result<&'static str, String> {
        let state = &self.state;
        let station = state.station_id.as_str();
        let outcome = MissionOutcome::Failed(Ended {
            reason: Some(reason.to_owned()),
            settled_by: Some(self.actor()),
            ..Ended::default()
        });
        let Some(filed) = state
            .intake
            .filed_brief(mission)
            .map_err(|error| error.to_string())?
        else {
            return Ok("it has none");
        };
        match filed.state.as_str() {
            "failed" => {
                state
                    .intake
                    .refile_lost(mission, &outcome, false, None)
                    .map_err(|error| error.to_string())?;
                Ok("already filed failed")
            }
            "new" => {
                let meta = LeaseMeta::mission(mission);
                let lease = state
                    .intake
                    .claim_with_lease(Some(mission), station, state.mission_lease(), meta)
                    .map_err(|error| error.to_string())?
                    .ok_or("its brief was taken from the queue meanwhile")?;
                super::super::finish_intake_claim(state, &lease, &outcome, false)
                    .ok_or("its brief could not be filed")?;
                Ok("taken from the queue and filed failed")
            }
            "claimed" => {
                let lease = state
                    .intake
                    .lease(mission)
                    .map_err(|error| error.to_string())?
                    .ok_or("its brief has no lease")?;
                if lease.expires() >= unix_now() {
                    return Err(format!(
                        "Station {:?}'s lease on its brief has not lapsed; settle it once it has",
                        lease.station()
                    ));
                }
                match state
                    .intake
                    .recover(&lease, 0, &self.actor())
                    .map_err(|error| error.to_string())?
                {
                    Some(LeaseRecovery::Failed) => {
                        super::super::standing::recovered_failed(state, lease.key());
                        Ok("filed failed")
                    }
                    _ => Err("its brief could not be recovered".to_owned()),
                }
            }
            "done" => Err("its brief is filed done".to_owned()),
            other => Err(format!(
                "its brief is {other}, which settling does not touch"
            )),
        }
    }

    /// Queues the Mission's next run. A Mission this Station holds goes through the operator
    /// control; one whose Station is dark has its brief recovered and queued again, bounded by
    /// the run limit.
    pub(in crate::station::server) async fn retry(
        &self,
        name: &str,
        agent: Option<&str>,
    ) -> Result<String, String> {
        self.admitted().await?;
        let (desk, mission) = (self.clone(), name.to_owned());
        let view = tokio::task::spawn_blocking(move || desk.find(&mission))
            .await
            .map_err(|_| "the call failed".to_owned())??;
        self.not_an_outcome(&view)?;
        if view.state == "queued" {
            return Err("it is already queued".to_owned());
        }
        if let Some(agent) = agent {
            let (desk, view, agent) = (self.clone(), view.clone(), agent.to_owned());
            tokio::task::spawn_blocking(move || desk.qualified(&view, &agent))
                .await
                .map_err(|_| "the call failed".to_owned())??;
        }
        if self.holds_here(&view) {
            return self
                .control(&view, ControlKind::Retry { agent }, "mission.retry")
                .await;
        }
        let desk = self.clone();
        let (view, agent) = (view, agent.map(str::to_owned));
        tokio::task::spawn_blocking(move || desk.retry_dark(&view, agent.as_deref()))
            .await
            .map_err(|_| "the call failed".to_owned())?
    }

    /// Whether `agent` may be given the Mission: on the roster for its Operation, and not
    /// quarantined there.
    fn qualified(&self, view: &MissionView, agent: &str) -> Result<(), String> {
        let operation = view.operation.as_deref();
        super::super::agents::effective(&self.state, operation, agent)
            .map_err(|error| error.to_string())?;
        let quarantined = self
            .state
            .intake
            .quarantines()
            .map_err(|error| error.to_string())?
            .iter()
            .any(|held| {
                held.agent == agent
                    && held
                        .operation
                        .as_deref()
                        .is_none_or(|held| Some(held) == operation)
            });
        if quarantined {
            return Err(format!("Agent {agent:?} is quarantined"));
        }
        Ok(())
    }

    /// Whether this Station's book holds the Mission.
    fn holds_here(&self, view: &MissionView) -> bool {
        self.state
            .missions
            .lock()
            .ok()
            .and_then(|missions| missions.get(&view.mission).map(|m| m.operation_id.clone()))
            .is_some_and(|operation| operation == view.operation)
    }

    fn retry_dark(&self, view: &MissionView, agent: Option<&str>) -> Result<String, String> {
        if agent.is_some() {
            return Err(
                "naming an Agent needs the Station that holds the Mission; wake_charge asks it"
                    .to_owned(),
            );
        }
        if !view.unheld {
            return Err("a Run holds it, so it is not stuck".to_owned());
        }
        let intake = &self.state.intake;
        let Some(lease) = intake
            .lease(&view.mission)
            .map_err(|error| error.to_string())?
        else {
            return Err(format!(
                "this Station does not hold it and its brief is not claimed; {}",
                view.station.as_deref().map_or_else(
                    || "wake_charge asks the Station's charge".to_owned(),
                    |station| format!("wake_charge station:{station} asks its charge")
                )
            ));
        };
        if lease.expires() >= unix_now() {
            return Err(format!(
                "Station {:?}'s lease on its brief has not lapsed yet",
                lease.station()
            ));
        }
        let run = intake
            .latest_run(&view.mission)
            .map_err(|error| error.to_string())?;
        self.audit(
            "mission.retry",
            view.operation.as_deref(),
            &format!("{} on the queue", view.mission),
        )?;
        if let Some(run) = run {
            self.lose_unheld(&run, "its Station stopped renewing it")?;
        }
        let limit = self.state.station.limits().scheduler.intake_runs;
        match intake
            .recover(&lease, limit, &self.actor())
            .map_err(|error| error.to_string())?
        {
            Some(LeaseRecovery::Requeued) => {
                self.timeline("retried", view, "queued again");
                reply(&Retried {
                    retried: true,
                    mission: &view.mission,
                    state: "queued",
                })
            }
            Some(LeaseRecovery::Failed) => {
                super::super::standing::recovered_failed(&self.state, lease.key());
                Err("its run limit is spent, so it was filed failed".to_owned())
            }
            _ => Err("its brief could not be recovered".to_owned()),
        }
    }

    /// Resumes the Run of a Mission this Station holds, optionally telling it `message`.
    pub(in crate::station::server) async fn resume(
        &self,
        name: &str,
        message: Option<&str>,
    ) -> Result<String, String> {
        self.admitted().await?;
        let (desk, mission) = (self.clone(), name.to_owned());
        let view = tokio::task::spawn_blocking(move || desk.find(&mission))
            .await
            .map_err(|_| "the call failed".to_owned())??;
        self.not_an_outcome(&view)?;
        if !self.holds_here(&view) {
            return Err(format!(
                "this Station does not hold it{}",
                view.station
                    .as_deref()
                    .map_or_else(String::new, |station| format!(
                        "; wake_charge station:{station} asks the Station that does"
                    ))
            ));
        }
        self.control(&view, ControlKind::Resume { message }, "mission.resume")
            .await
    }

    /// Withdraws the Mission: its Run stopped when this Station holds it; a queued one is
    /// withdrawn from the queue; one whose Station is dark is settled as failed; otherwise its
    /// brief is asked to be cancelled.
    pub(in crate::station::server) async fn cancel(
        &self,
        name: &str,
        reason: &str,
    ) -> Result<String, String> {
        self.admitted().await?;
        if reason.trim().is_empty() {
            return Err("cancelling needs its reason".to_owned());
        }
        let (desk, mission) = (self.clone(), name.to_owned());
        let (view, passed) = tokio::task::spawn_blocking(move || {
            let mut passed = Vec::new();
            desk.find_noting(&mission, Some(&mut passed))
                .map(|view| (view, passed))
        })
        .await
        .map_err(|_| "the call failed".to_owned())??;
        self.not_an_outcome(&view)?;
        if self.holds_here(&view) {
            return self
                .control(&view, ControlKind::Cancel, "mission.cancel")
                .await;
        }
        let desk = self.clone();
        let reason = reason.to_owned();
        tokio::task::spawn_blocking(move || {
            if view.state == "queued" {
                let operation = view
                    .operation
                    .as_deref()
                    .ok_or("the Mission belongs to no Operation")?;
                desk.audit("mission.cancel", Some(operation), &view.mission)?;
                return match desk.state.intake.withdraw_brief(
                    operation,
                    &view.mission,
                    &desk.actor(),
                    &reason,
                    unix_now(),
                ) {
                    Ok(_) => {
                        desk.timeline("withdrawn", &view, &reason);
                        reply(&Withdrawn {
                            withdrawn: true,
                            mission: &view.mission,
                            passed_over: &passed,
                        })
                    }
                    Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                        Err("it is no longer in the queue".to_owned())
                    }
                    Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {
                        Err("a Station took it meanwhile, or it finished".to_owned())
                    }
                    Err(error) => Err(error.to_string()),
                };
            }
            // Nothing holds it: there is no Run to stop, so it is settled, not waited on.
            if view.unheld && view.number > 0 && desk.brief_can_be_filed(&view.mission).is_ok() {
                return desk.settle(&view.mission, "failed", &reason);
            }
            desk.audit(
                "mission.cancel",
                view.operation.as_deref(),
                &format!("{} {reason}", view.mission),
            )?;
            let asked = desk
                .state
                .intake
                .request_cancel(&view.mission, unix_now())
                .map_err(|error| error.to_string())?;
            desk.timeline("cancel-asked", &view, &reason);
            reply(&CancelAsked {
                cancel_asked: asked,
                mission: &view.mission,
                passed_over: &passed,
            })
        })
        .await
        .map_err(|_| "the call failed".to_owned())?
    }

    #[cfg(feature = "publisher")]
    async fn control(
        &self,
        view: &MissionView,
        kind: ControlKind<'_>,
        action: &str,
    ) -> Result<String, String> {
        use ai6_diptel::{ControlAction, ControlId, MissionControl, MissionId, OperationId};
        let operation = view
            .operation
            .clone()
            .ok_or("the Mission belongs to no Operation")?;
        fn invalid<E>(_: E) -> String {
            "the control was not valid".to_owned()
        }
        let (verb, control) = {
            let base = MissionControl::builder(
                ControlId::new(uuid::Uuid::new_v4().to_string()).map_err(invalid)?,
                OperationId::new(operation.clone()).map_err(invalid)?,
                MissionId::new(view.mission.clone()).map_err(invalid)?,
                match kind {
                    ControlKind::Retry { .. } => ControlAction::Retry,
                    ControlKind::Resume { .. } => ControlAction::Resume,
                    ControlKind::Cancel => ControlAction::Cancel,
                },
            );
            match kind {
                ControlKind::Retry { agent: Some(agent) } => {
                    ("retried", base.agent(agent).map_err(invalid)?.build())
                }
                ControlKind::Retry { agent: None } => ("retried", base.build()),
                ControlKind::Resume {
                    message: Some(message),
                } => ("resumed", base.message(message).map_err(invalid)?.build()),
                ControlKind::Resume { message: None } => ("resumed", base.build()),
                ControlKind::Cancel => ("cancelled", base.build()),
            }
        };
        let desk = self.clone();
        let (action, target) = (
            action.to_owned(),
            format!("{} on this Station", view.mission),
        );
        tokio::task::spawn_blocking(move || desk.audit(&action, Some(&operation), &target))
            .await
            .map_err(|_| "the call failed".to_owned())??;
        let outcome = super::super::controls::apply(&self.state, &control).await;
        let (desk, seen, note) = (
            self.clone(),
            view.clone(),
            outcome
                .reason
                .clone()
                .unwrap_or_else(|| "applied".to_owned()),
        );
        let _ = tokio::task::spawn_blocking(move || desk.timeline(verb, &seen, &note)).await;
        if outcome.outcome == "applied" {
            reply(&Controlled {
                verb,
                mission: &view.mission,
                state: outcome.state,
            })
        } else {
            Err(outcome
                .reason
                .unwrap_or_else(|| "the Station refused the control".to_owned()))
        }
    }

    #[cfg(not(feature = "publisher"))]
    async fn control(
        &self,
        _view: &MissionView,
        _kind: ControlKind<'_>,
        _action: &str,
    ) -> Result<String, String> {
        Err("operator controls need a Station built with the publisher".to_owned())
    }

    /// Asks another charge to look: the note is the reason, and the charge reads it as a person's
    /// word, untrusted. M may ask any charge; a Station's charge the Operations' charges for the
    /// Missions it holds; an Operation's charge the Station charges that hold its Missions.
    ///
    /// Free text that comes from an Operation does not cross to another Operation's charge or to
    /// a Station's unchecked: an Operation's charge may wake a Station's charge with no note or an
    /// AI6 code only, and text M says it read in `from_operation` reaches another Operation's
    /// charge only through a compartment of `from_operation` that allows sending there, which is
    /// audited first.
    pub(in crate::station::server) fn wake(
        &self,
        target: &str,
        note: Option<&str>,
        from_operation: Option<&str>,
    ) -> Result<String, String> {
        self.admit()?;
        let note = note.map(str::trim).filter(|note| !note.is_empty());
        let target: ChargeScope = target.parse()?;
        let name = target.to_string();
        if !self.is_charge(&target) {
            return Err(format!("{name} is not a charge on the roster"));
        }
        let allowed = match &self.scope {
            ChargeScope::M => true,
            own => {
                let views = area::missions(&self.state, own, unix_now())
                    .map_err(|error| error.to_string())?;
                views.iter().any(|view| match (&target, own) {
                    (ChargeScope::Operation(op), ChargeScope::Station(_)) => {
                        view.operation.as_deref().is_some_and(|operation| {
                            area::keeps(&self.state.current().roster, op, operation)
                        })
                    }
                    (ChargeScope::Station(st), ChargeScope::Operation(_)) => {
                        view.station.as_deref() == Some(st.as_str())
                    }
                    _ => false,
                })
            }
        };
        if !allowed || target == self.scope {
            return Err(format!("you may not wake {name}"));
        }
        let mut crossing = String::new();
        if let Some(note) = note {
            let coded = is_code(note);
            let from = match (&self.scope, from_operation) {
                (ChargeScope::Operation(own), _) => Some(own.as_str()),
                (_, from) => from,
            };
            if let Some(from) = from {
                match &target {
                    ChargeScope::Station(_) if !coded => {
                        return Err(format!(
                            "text from Operation {from} does not go to a Station's charge: wake \
                             it with no note, or an AI6 code"
                        ));
                    }
                    // The charge that keeps `from` reads it already.
                    ChargeScope::Operation(into)
                        if !area::keeps(&self.state.current().roster, into, from) =>
                    {
                        let compartment = self.compartment_between(from, into)?;
                        crossing = format!(" {from}->{into} {compartment}");
                    }
                    _ => {}
                }
            }
        }
        self.audit("charge.wake", None, &format!("{name}{crossing}"))?;
        self.state
            .intake
            .request_charge_wake(&name, &self.actor(), note.unwrap_or_default())
            .map_err(|error| error.to_string())?;
        reply(&Woken { woken: &name })
    }

    /// The compartment of Operation `from` that lets this charge's text reach Operation `into`,
    /// read now.
    fn compartment_between(&self, from: &str, into: &str) -> Result<String, String> {
        let state = self.state.current();
        let compiled = state
            .config
            .compartments()
            .map_err(|_| "compartments are unavailable".to_owned())?;
        let clearance = super::super::agents::effective(&state, None, &self.agent)
            .map_err(|_| "compartments are unavailable".to_owned())?
            .clearance;
        let principal = FieldPrincipal::new(self.agent.clone(), from.to_owned(), None, clearance);
        compiled
            .field_allows(
                &principal,
                CompartmentAction::CableSend,
                &CompartmentResource::Operation(into.to_owned()),
            )
            .map(str::to_owned)
            .ok_or_else(|| {
                format!("no compartment lets text from Operation {from} reach Operation {into}")
            })
    }

    /// Whether `target` is a charge there is: a record of the roster, or a Station kept by the
    /// `station:*` template.
    fn is_charge(&self, target: &ChargeScope) -> bool {
        let state = self.state.current();
        state.roster.charges().contains_key(&target.to_string())
            || target
                .station()
                .is_some_and(|station| state.roster.station_charge(station).is_some())
    }

    /// Whether this is M's charge, the only one that restarts or proposes.
    fn require_m(&self, what: &str) -> Result<(), String> {
        (self.scope == ChargeScope::M)
            .then_some(())
            .ok_or_else(|| format!("only M's charge {what}"))
    }

    /// Restarts the charge `target`: its Run ends and its next turn starts fresh with its logbook,
    /// as a person's restart does. M's charge only; audited before it is done with `charge:m` as
    /// the actor. A charge's Agent is changed by a person (see [`Self::propose`]), never here.
    pub(in crate::station::server) fn restart(
        &self,
        target: &str,
        reason: &str,
    ) -> Result<String, String> {
        self.admit()?;
        self.require_m("restarts another charge")?;
        let target: ChargeScope = target.parse()?;
        let name = target.to_string();
        if !self.is_charge(&target) {
            return Err(format!("{name} is not a charge on the roster"));
        }
        if target == self.scope {
            return Err("you may not restart yourself".to_owned());
        }
        let reason = reason.trim();
        if reason.is_empty() {
            return Err("say why it is restarted".to_owned());
        }
        self.audit("charge.restart", None, &format!("{name}: {reason}"))?;
        self.state
            .intake
            .restart_charge(&name, &self.actor())
            .map_err(|error| error.to_string())?;
        reply(&Restarted { restarted: &name })
    }

    /// Asks for a new certificate of `station`, or of the charge's own Station when none is named:
    /// the Station that holds M's key signs it at its next check-in. M's charge names any Station, a
    /// Station's only its own.
    pub(in crate::station::server) fn renew_certificate(
        &self,
        station: Option<&str>,
        reason: &str,
    ) -> Result<String, String> {
        self.admit()?;
        let station = match (&self.scope, station) {
            (ChargeScope::Station(own), None) => own.as_str(),
            (ChargeScope::Station(own), Some(named)) if named == own => own.as_str(),
            (ChargeScope::Station(_), Some(_)) => return Err("that is not your Station".to_owned()),
            (_, None) => return Err("name the Station".to_owned()),
            (_, Some(named)) => {
                self.require_m("renews another Station's certificate")?;
                named
            }
        };
        self.audit(
            "station.certificate.renew",
            None,
            &format!("{station}: {}", reason.trim()),
        )?;
        crate::directorates::q::sealing::ask_station_renewal(
            self.state.intake.as_ref(),
            station,
            &self.actor(),
            unix_now(),
        )
        .map_err(|error| error.to_string())?;
        reply(&RenewalAsked {
            asked: station,
            next: "the Station that holds M's key signs it at its next check-in; the audit log then \
                   says station.certificate.renewed, or not-renewed and why",
        })
    }

    /// Files a `charge-proposal` Report for a person: the charge `target` with its record as it
    /// would be with `agent`, which someone with `config.manage` on `config:charge` applies. It
    /// changes nothing: M never writes configuration. M's charge only.
    pub(in crate::station::server) fn propose(
        &self,
        target: &str,
        agent: &str,
        reason: &str,
        run: Option<String>,
    ) -> Result<String, String> {
        self.require_m("proposes a charge")?;
        let target: ChargeScope = target.parse()?;
        let name = target.to_string();
        let roster = self.state.current().roster.clone();
        let mut settings = match &target {
            ChargeScope::Station(station) => {
                roster.station_charge(station).map(|charge| charge.settings)
            }
            _ => roster
                .charges()
                .get(&name)
                .map(|charge| charge.settings.clone()),
        }
        .ok_or_else(|| format!("{name} is not a charge on the roster"))?;
        if roster.agent(None, agent).is_err() {
            return Err(format!("{agent} is not an Agent on the roster"));
        }
        agent.clone_into(&mut settings.agent);
        let record = guatiao::ToValue::to_value(&settings)
            .map_err(|error| format!("the record could not be written: {error}"))
            .and_then(|value| crate::directorates::m::config::StoredRecord::from_value(&value))?;
        let proposal = serde_json::to_string(&ChargeProposal {
            charge: &name,
            record,
        })
        .map_err(|error| error.to_string())?;
        let filing = ReportFiling {
            title: format!("Proposal: {name} to be kept by Agent {agent}"),
            text: format!(
                "{}\n\nApply by writing the record to `charges/{name}`:\n{proposal}",
                reason.trim()
            ),
            severity: Some("warning".to_owned()),
            kind: Some(super::notice::PROPOSAL_KIND.to_owned()),
            ..ReportFiling::default()
        };
        self.file(filing, run, "charge.proposed")
    }

    /// Files a Report in the charge's own scope for a person, who sees it in the attention list:
    /// what was found, and what the charge did or could not do. One Report per subject: while
    /// one of the notice's subject is open, it is updated instead (see [`notice`]). Blocks.
    pub(in crate::station::server) fn notify(
        &self,
        notice: Notice,
        run: Option<String>,
    ) -> Result<String, String> {
        let placed = self.place_notice(notice, run)?;
        reply(&Noticed {
            filed: !placed.updated,
            updated: placed.updated,
            id: &placed.id,
            scope: placed.scope.clone(),
            occurrences: placed.occurrences,
            subject: &placed.subject,
            conditions: &placed.conditions,
            standing: &placed.standing,
        })
    }

    /// As [`Self::notify`], answering with the Report it filed or updated.
    pub(in crate::station::server) fn place_notice(
        &self,
        notice: Notice,
        run: Option<String>,
    ) -> Result<notice::Placed, String> {
        self.admit()?;
        let scope = self.scope.to_string();
        notice::place(
            &self.state,
            self.report_scope(),
            ReportFiler::Charge {
                agent: self.agent.clone(),
                run: run.unwrap_or_else(|| scope.clone()),
                scope,
            },
            notice,
            &|what, id| {
                self.audit(
                    if what == "filed" {
                        "charge.notified"
                    } else {
                        "charge.notice_updated"
                    },
                    None,
                    id,
                )
            },
        )
    }

    /// The Report scope the charge files its notices in.
    fn report_scope(&self) -> ReportScope {
        match &self.scope {
            ChargeScope::M => ReportScope::M,
            ChargeScope::Operation(operation) => ReportScope::Operation(operation.clone()),
            ChargeScope::Station(station) => ReportScope::Station(station.clone()),
            ChargeScope::EveryStation => ReportScope::Global,
        }
    }

    /// Assesses a Report of a scope this charge covers: a Station's charge its own Station's, M's
    /// the `m` scope and any scope with no charge. Audited first, as the charge. Blocks.
    pub(in crate::station::server) fn assess(&self, call: &AssessCall) -> Result<String, String> {
        self.admit()?;
        if matches!(
            self.scope,
            ChargeScope::Operation(_) | ChargeScope::EveryStation
        ) {
            return Err("an Operation's charge assesses with its own decision tools".to_owned());
        }
        settle::assess(&self.state, &self.scope, &self.agent, call)
    }

    /// The open Reports of the scopes this charge covers, oldest first, as rows of their labels
    /// and the subject, count and last time; the words stay in `read_report` (M's) or are not
    /// shown (a Station's charge reads state, not text). Blocks.
    pub(in crate::station::server) fn open_reports(&self) -> Result<String, String> {
        let open = settle::open_covered(&self.state, &self.scope);
        let rows: Vec<OpenRow<'_>> = open
            .iter()
            .map(|report| OpenRow {
                report: &report.id,
                scope: report.scope.to_string(),
                kind: &report.kind,
                severity: report.severity,
                title: &report.title,
                subject: report.subject.as_deref(),
                occurrences: report.occurrences,
                filed_at: report.created,
                last_reported: report.last_reported,
                condition: report
                    .condition
                    .as_ref()
                    .filter(|_| report.also.is_empty())
                    .map(ToString::to_string),
                conditions: tied_rows(report),
                by_a_charge: matches!(report.filer, ReportFiler::Charge { .. }),
            })
            .collect();
        Ok(fenced("open_reports", &rows))
    }

    /// Files `filing` in the charge's own scope, audited as `action` before it is filed.
    fn file(
        &self,
        filing: ReportFiling,
        run: Option<String>,
        action: &str,
    ) -> Result<String, String> {
        self.admit()?;
        let state = &self.state;
        let scope = self.scope.to_string();
        let report_scope = match &self.scope {
            ChargeScope::M => ReportScope::M,
            ChargeScope::Operation(operation) => ReportScope::Operation(operation.clone()),
            ChargeScope::Station(station) => ReportScope::Station(station.clone()),
            ChargeScope::EveryStation => ReportScope::Global,
        };
        let report = filing.into_report(
            report_scope,
            ReportFiler::Charge {
                agent: self.agent.clone(),
                run: run.unwrap_or_else(|| scope.clone()),
                scope,
            },
            [],
            state.clock.now() as f64,
            &state.intake.limits().reports,
            &state
                .config
                .report_settings()
                .unwrap_or_else(|_| state.roster.settings().reports.clone()),
        )?;
        self.audit(action, None, &report.id)?;
        state
            .intake
            .file_report(&report)
            .map_err(|error| format!("the notice was not filed: {error}"))?;
        reply(&Filed {
            filed: true,
            id: &report.id,
            scope: report.scope.to_string(),
        })
    }
}

/// What the board shows: the area's Missions by state, what is stuck and, for M, the charges.
#[derive(Serialize)]
struct Board<'a> {
    scope: String,
    missions_by_state: std::collections::BTreeMap<String, Vec<BoardMission<'a>>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    stuck: Option<Vec<StuckDetail>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    open_reports: Option<usize>,
    #[serde(skip_serializing_if = "Option::is_none")]
    charges: Option<Vec<ChargeRow>>,
}

/// One Mission of the board.
#[derive(Serialize)]
struct BoardMission<'a> {
    mission: &'a str,
    handle: &'a Option<String>,
    operation: &'a Option<String>,
    station: &'a Option<String>,
    agent: &'a Option<String>,
    run: u32,
    since: Option<f64>,
    held_by_no_run: bool,
    decided: bool,
    reason: Option<&'a str>,
}

/// One charge of the board, for M.
#[derive(Serialize)]
struct ChargeRow {
    scope: String,
    station: String,
    lease_lapsed: bool,
    last_wake: Option<f64>,
}

/// One Mission as a Station's charge reads it.
#[derive(Serialize)]
struct MissionRow<'a> {
    mission: &'a str,
    handle: &'a Option<String>,
    operation: &'a Option<String>,
    station: &'a Option<String>,
    state: &'a str,
    since: Option<f64>,
    held_by_no_run: bool,
    runs: Vec<RunRow<'a>>,
    text: &'static str,
}

/// One Run of a Mission, by its states.
#[derive(Serialize)]
struct RunRow<'a> {
    number: u32,
    run: &'a str,
    station: &'a str,
    status: RunStatus,
    state: Option<&'a str>,
    decided: Option<crate::directorates::registry::runs::OutcomeVerdict>,
}

/// A Mission filed `failed` or `stalled`.
#[derive(Serialize)]
struct Settled<'a> {
    settled: &'a str,
    mission: &'a str,
    runs_settled: usize,
    brief: &'static str,
}

/// A Mission queued again.
#[derive(Serialize)]
struct Retried<'a> {
    retried: bool,
    mission: &'a str,
    state: &'static str,
}

/// A queued Mission withdrawn.
#[derive(Serialize)]
struct Withdrawn<'a> {
    withdrawn: bool,
    mission: &'a str,
    /// The records the cancel went on past because they could not be read, as the gateway's
    /// answer names them.
    #[serde(skip_serializing_if = "<[PassedOver]>::is_empty")]
    passed_over: &'a [PassedOver],
}

/// A cancel asked of the Station that holds the Mission.
#[derive(Serialize)]
struct CancelAsked<'a> {
    cancel_asked: bool,
    mission: &'a str,
    #[serde(skip_serializing_if = "<[PassedOver]>::is_empty")]
    passed_over: &'a [PassedOver],
}

/// A new certificate asked for.
#[derive(Serialize)]
struct RenewalAsked<'a> {
    asked: &'a str,
    next: &'static str,
}

/// A charge restarted.
#[derive(Serialize)]
struct Restarted<'a> {
    restarted: &'a str,
}

/// What a `charge-proposal` Report carries for the person who applies it: the charge and the
/// record to write for it.
#[derive(Serialize)]
struct ChargeProposal<'a> {
    charge: &'a str,
    record: crate::directorates::m::config::StoredRecord,
}

/// A charge asked to look.
#[derive(Serialize)]
struct Woken<'a> {
    woken: &'a str,
}

/// A notice put in front of a person: filed, or the open one of its subject updated.
#[derive(Serialize)]
struct Noticed<'a> {
    filed: bool,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    updated: bool,
    id: &'a str,
    scope: String,
    #[serde(skip_serializing_if = "is_once")]
    occurrences: u32,
    subject: &'a str,
    /// The conditions the notice is tied to: it closes itself when the last has cleared.
    #[serde(skip_serializing_if = "<[String]>::is_empty")]
    conditions: &'a [String],
    /// Those of them that still stand.
    #[serde(skip_serializing_if = "<[String]>::is_empty")]
    standing: &'a [String],
}

fn is_once(count: &u32) -> bool {
    *count == 1
}

/// One open Report of the scopes a charge covers, by its labels.
#[derive(Serialize)]
struct OpenRow<'a> {
    report: &'a str,
    scope: String,
    kind: &'a str,
    severity: crate::directorates::registry::logbook::Severity,
    title: &'a str,
    #[serde(skip_serializing_if = "Option::is_none")]
    subject: Option<&'a str>,
    occurrences: u32,
    filed_at: f64,
    #[serde(skip_serializing_if = "Option::is_none")]
    last_reported: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    condition: Option<String>,
    /// For a notice tied to several conditions: each, and whether it still stands.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    conditions: Vec<TiedRow>,
    by_a_charge: bool,
}

/// One of the conditions a notice is tied to, and whether it still stands.
#[derive(Serialize)]
struct TiedRow {
    condition: String,
    standing: bool,
    /// When it cleared, as Unix seconds, once it has.
    #[serde(skip_serializing_if = "Option::is_none")]
    cleared_at: Option<f64>,
}

/// The rows of the conditions `report` is tied to when it is tied to several; none otherwise.
fn tied_rows(report: &Report) -> Vec<TiedRow> {
    if report.also.is_empty() {
        return Vec::new();
    }
    report
        .conditions()
        .map(|tied| {
            let done = report.cleared.iter().find(|done| done.condition == *tied);
            TiedRow {
                condition: tied.to_string(),
                standing: done.is_none(),
                cleared_at: done.map(|done| done.at),
            }
        })
        .collect()
}

/// A Report filed for a person.
#[derive(Serialize)]
struct Filed<'a> {
    filed: bool,
    id: &'a str,
    scope: String,
}

/// A control the Station applied: its verb is the name of the first member.
#[cfg(feature = "publisher")]
struct Controlled<'a> {
    verb: &'static str,
    mission: &'a str,
    state: Option<String>,
}

#[cfg(feature = "publisher")]
impl Serialize for Controlled<'_> {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        use serde::ser::SerializeMap;
        let mut map = serializer.serialize_map(Some(3))?;
        map.serialize_entry(self.verb, &true)?;
        map.serialize_entry("mission", self.mission)?;
        map.serialize_entry("state", &self.state)?;
        map.end()
    }
}

/// Whether `note` is an AI6 code (a state, a condition, an ID): short, no spaces, no prose.
fn is_code(note: &str) -> bool {
    !note.is_empty()
        && note.len() <= 64
        && note
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.' | ':'))
}

/// What a control asks of a Mission this Station holds.
enum ControlKind<'a> {
    Retry { agent: Option<&'a str> },
    Resume { message: Option<&'a str> },
    Cancel,
}
