//! A Run that ends done does not settle its Mission: the Mission is `verifying` until
//! someone decides it, and the Station only provides what a decision is made from.
//!
//! The Station records what the Mission was to deliver, reads those things back on request with
//! read-only probes (`station::probes`), keeps what each found as evidence on the run, and
//! carries out the decision a person (later, the Operation's 00) records in the Registry: done,
//! failed, or the next run with the reason. It never decides whether the work is enough.

use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::Duration;

use coqui_acp_provider::AgentEvent;
use serde::Serialize;

use super::{DaemonState, agents, observations, publish_lifecycle, run_hold, standing, vetting};
use crate::bounds::one_line_cut;
use crate::directorates::m::charges::M_SCOPE;
use crate::directorates::m::claims::Claims;
use crate::directorates::m::deliverables::{self, Deliverable, DeliverableKind};
use crate::directorates::m::mission::{Mission, MissionState, RunHold};
use crate::directorates::m::theaters::{LOCAL_THEATER, TheaterAccess};
use crate::directorates::registry::logbook::Severity;
use crate::directorates::registry::mission_issues::LinkState;
use crate::directorates::registry::reports::ReportFiler;
use crate::directorates::registry::runs::{
    Evidence, MissionVerdict, ProbeResult, RunRecord, RunResult, RunStatus, RunUpdate,
};
use crate::directorates::registry::timeline::{TimelineDetailKey, TimelineEvent};
use crate::directorates::registry::tracker::SourceRead;
use crate::station::probes;
use crate::station::sources::{build_source, build_tracker};

/// The event kind that leaves a Mission to be verified.
pub(super) const VERIFYING_EVENT: &str = "verifying";

/// The runs a probe is running for, so a pass that finds the request still open does not
/// start a second one.
static PROBING: Mutex<Vec<String>> = Mutex::new(Vec::new());

/// Takes the right to probe the run `run`: false when a probe of it is already running.
fn claim_probe(run: &str) -> bool {
    PROBING.lock().is_ok_and(|mut running| {
        let fresh = !running.iter().any(|id| id == run);
        if fresh {
            running.push(run.to_owned());
        }
        fresh
    })
}

fn release_probe(run: &str) {
    if let Ok(mut running) = PROBING.lock() {
        running.retain(|id| id != run);
    }
}

/// Whether a probe of the run `run` is running, so its charge is told of the Mission once the
/// probe has said what it found.
pub(super) fn is_probing(run: &str) -> bool {
    PROBING
        .lock()
        .is_ok_and(|running| running.iter().any(|id| id == run))
}

/// Whether the effective policy accepts the Station taking up `what` by itself: the kinds
/// `probe-on-entry`, `derived-deliverables`, `claims` and `unowned`. A profile that leaves the
/// checking to a person (`attended`) does not, and the Station does as it did before.
fn takes_up(state: &DaemonState, what: &str) -> bool {
    state.config.effective_policy().accepts_verification(what)
}

/// Whether a Mission's `done` waits to be verified. The Missions that supervise others' work
/// (reviews, panels) do not. A Mission with no Operation is M's to verify, when the Station has
/// M's charge and the profile in use accepts that.
fn owes_verification(state: &DaemonState, mission: &Mission) -> bool {
    mission.trial.is_none()
        && !vetting::is_review_mission(mission)
        && (mission.operation_id.is_some() || unowned_is_ms(state))
}

/// Whether M's charge verifies what no Operation charge covers here.
pub(super) fn unowned_is_ms(state: &DaemonState) -> bool {
    state.roster.charges().contains_key(M_SCOPE) && takes_up(state, "unowned")
}

/// `event`, or for a `completed` whose Mission owes verification, the event that leaves it
/// verifying instead. A Mission already held or verifying is ending by a decision.
pub(super) fn verify_done(
    state: &DaemonState,
    mission_id: &str,
    mut event: AgentEvent,
) -> AgentEvent {
    if event.kind != "completed" {
        return event;
    }
    let owes = state.missions.lock().ok().is_some_and(|missions| {
        missions.get(mission_id).is_some_and(|mission| {
            !matches!(mission.state, MissionState::Held | MissionState::Verifying)
                && owes_verification(state, mission)
        })
    });
    if owes {
        event.kind = VERIFYING_EVENT.to_owned();
    }
    event
}

/// Records on the Mission's latest run what it was to deliver: its role's deliverables and its
/// brief's.
pub(super) fn begin(state: &DaemonState, mission_id: &str) {
    let Some(hold) = run_hold(state, mission_id) else {
        return;
    };
    let declared = declared_by(state, mission_id).unwrap_or_else(|error| {
        tracing::warn!(%error, "Mission {mission_id:?}: its deliverables were not read");
        Vec::new()
    });
    let mission = state
        .missions
        .lock()
        .ok()
        .and_then(|missions| missions.get(mission_id).cloned());
    // The report is the Agent's word: it names what to look for and is never obeyed.
    let claims = state
        .intake
        .final_report(&hold.id)
        .ok()
        .flatten()
        .map(|report| Claims::read(&report.text, state.station.limits().probes.claims))
        .unwrap_or_default();
    let derived = match &mission {
        Some(mission) if takes_up(state, "derived-deliverables") => {
            derive(state, mission, &hold.id, &claims, &declared)
        }
        _ => Vec::new(),
    };
    let claimed = if takes_up(state, "claims") {
        claims
            .deliverables()
            .into_iter()
            .filter(|claim| !declared.contains(claim))
            .collect()
    } else {
        Vec::new()
    };
    let update = RunUpdate::default()
        .deliverables(declared)
        .derived(derived)
        .claimed(claimed);
    if let Err(error) = state
        .intake
        .update_run(&hold.id, &state.station_id, hold.fence, update)
    {
        tracing::warn!(%error, "Mission {mission_id:?}: its deliverables were not recorded");
    }
    if takes_up(state, "claims") {
        note_unprobed_requests(state, mission, &hold.id, &claims);
    }
    if takes_up(state, "probe-on-entry") {
        probe_in_background(state, mission_id, &hold.id);
    }
}

/// Puts what of the report's claims is not looked at on the Operation's timeline as `unknown`: each
/// pull or merge request it says it opened, which nothing here can read back, and how many claims
/// `[probes] claims` left out. A person or the charge is told they were not checked.
fn note_unprobed_requests(
    state: &DaemonState,
    mission: Option<Mission>,
    run: &str,
    claims: &Claims,
) {
    let Some(mission) = mission else {
        return;
    };
    let Some(operation) = mission.operation_id.as_deref() else {
        return;
    };
    let requests = claims.requests.iter().map(|request| {
        format!("unknown: a claimed request {request} cannot be read back by this Station")
    });
    let left_out = (claims.left_out > 0).then(|| {
        format!(
            "unknown: {} more claims of the report were not read (station.probes.claims)",
            claims.left_out
        )
    });
    let room = state.intake.limits().timeline.text_bytes;
    for said in requests.chain(left_out) {
        let event = TimelineEvent::new(
            "verify",
            "claim-unknown",
            operation,
            (state.clock.now() as f64).max(1.0),
        )
        .mission(mission.mission_id.to_string())
        .run(run.to_owned())
        .actor(format!("station:{}", state.station_id))
        .detail(TimelineDetailKey::Reason, one_line_cut(&said, room));
        if let Err(error) = state.intake.record_event(&event) {
            tracing::warn!(%error, "Mission {:?}: an unprobed claim was not noted", mission.mission_id);
        }
    }
}

/// What a Mission owes that its role and brief did not declare, read from what it did: its own
/// branch when its safe house reported changes, the base of a merge its report names, a comment
/// when a tracker item is linked, and each file its report names. The ones already declared are
/// left to `declared`.
fn derive(
    state: &DaemonState,
    mission: &Mission,
    run: &str,
    claims: &Claims,
    declared: &[Deliverable],
) -> Vec<Deliverable> {
    let mut owed = Vec::new();
    let made_commits = state
        .intake
        .run(run)
        .ok()
        .flatten()
        .and_then(|record| record.result.and_then(|result| result.changes))
        .is_some_and(|changes| changes > 0);
    if made_commits
        && mission
            .safe_house
            .as_ref()
            .is_some_and(|house| house.branch.is_some())
    {
        owed.push(Deliverable::new(DeliverableKind::Branch, None));
    }
    for base in &claims.merged_into {
        owed.push(Deliverable::new(
            DeliverableKind::CommitOn,
            Some(base.clone()),
        ));
    }
    let linked = state
        .intake
        .issue_links(mission.mission_id.as_str())
        .is_ok_and(|links| links.iter().any(|link| link.state == LinkState::Active));
    if linked {
        owed.push(Deliverable::new(DeliverableKind::Comment, None));
    }
    for file in &claims.files {
        owed.push(Deliverable::new(DeliverableKind::File, Some(file.clone())));
    }
    let mut kept: Vec<Deliverable> = Vec::new();
    for deliverable in owed {
        if !declared.contains(&deliverable) && !kept.contains(&deliverable) {
            kept.push(deliverable);
        }
    }
    kept
}

/// Everything a run is to be probed for: what was declared, what the Station derived and what
/// the report claimed, each once.
pub(super) fn owed(record: &RunRecord) -> Vec<Deliverable> {
    let mut all: Vec<Deliverable> = Vec::new();
    for deliverable in record
        .deliverables
        .iter()
        .chain(&record.derived)
        .chain(&record.claimed)
    {
        if !all.contains(deliverable) {
            all.push(deliverable.clone());
        }
    }
    all
}

/// Where a thing a Mission owes came from.
#[derive(
    Debug,
    Clone,
    Copy,
    PartialEq,
    Eq,
    Serialize,
    guatiao::ToValue,
    guatiao::FromValue,
    guatiao::Schema,
)]
#[serde(rename_all = "snake_case")]
#[map(rename_all = "snake_case")]
pub(super) enum Owed {
    /// Its role or brief declared it.
    Declared,
    /// The Station derived it from what the Mission did.
    Derived,
    /// The Run's report claimed it.
    Claimed,
}

/// What the latest fresh look at a deliverable says.
#[derive(
    Debug,
    Clone,
    Copy,
    PartialEq,
    Eq,
    Serialize,
    guatiao::ToValue,
    guatiao::FromValue,
    guatiao::Schema,
)]
#[serde(rename_all = "snake_case")]
#[map(rename_all = "snake_case")]
pub(super) enum Status {
    /// It is there.
    Found,
    /// The place it should be was read, and it is not there.
    Missing,
    /// The look could not be made or failed, so nothing is known: not a missing deliverable.
    Unknown,
    /// No look has been made for this Run yet.
    NotRead,
}

/// One thing a Mission owes and what the Station found of it.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub(super) struct Finding {
    pub(super) deliverable: String,
    pub(super) from: Owed,
    pub(super) status: Status,
    pub(super) detail: String,
    /// The date of what was found, as Unix seconds, when it is before the Run was given its
    /// input.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) older_than_input: Option<f64>,
}

/// What the Station found of each thing the run owes: the latest look read for this Run. A claim
/// the evidence does not bear out is `missing`, by name; one that could not be looked at is
/// `unknown`, and is looked at again.
pub(super) fn findings(record: &RunRecord) -> Vec<Finding> {
    let mut found: Vec<Finding> = Vec::new();
    for (from, list) in [
        (Owed::Declared, &record.deliverables),
        (Owed::Derived, &record.derived),
        (Owed::Claimed, &record.claimed),
    ] {
        for wanted in list {
            let latest = record.evidence.iter().rev().find(|look| {
                &look.deliverable == wanted && look.freshness(record).counts(wanted.accepts_prior)
            });
            let older_than_input = latest.and_then(|look| look.older_than_input);
            let (status, detail) = match latest {
                None => (Status::NotRead, String::new()),
                Some(look) => (
                    match look.result {
                        ProbeResult::Found => Status::Found,
                        ProbeResult::Missing | ProbeResult::Unused => Status::Missing,
                        ProbeResult::Failed | ProbeResult::Unprobed => Status::Unknown,
                    },
                    look.detail.clone(),
                ),
            };
            found.push(Finding {
                deliverable: wanted.to_string(),
                from,
                status,
                detail,
                older_than_input,
            });
        }
    }
    found
}

/// Probes the run's deliverables on a thread of its own, so a slow remote never holds up the
/// Station, and keeps the run marked as being probed until it has said what it found.
fn probe_in_background(state: &DaemonState, mission_id: &str, run: &str) {
    if !claim_probe(run) {
        return;
    }
    let (worker, mission_id, run) = (state.clone(), mission_id.to_owned(), run.to_owned());
    std::thread::spawn(move || {
        if let Err(error) = probe_and_record(&worker, &mission_id) {
            tracing::warn!(%error, "Mission {mission_id:?}: its deliverables were not probed");
        }
        release_probe(&run);
    });
}

/// Looks again at the verifying Missions of this Station whose last look at something could not
/// be made, after `[probes] retry_after`: a remote that did not answer or a tracker with no
/// credential says nothing about the work, so it is asked again and never taken for missing.
pub(super) fn retry_unknown_probes(state: &DaemonState) {
    if !takes_up(state, "probe-on-entry") {
        return;
    }
    let after = state.station.limits().probes.retry_after.0.as_secs_f64();
    let now = state.clock.now() as f64;
    let verifying: Vec<String> = state
        .missions
        .lock()
        .map(|missions| {
            missions
                .list()
                .into_iter()
                .filter(|mission| mission.state == MissionState::Verifying)
                .map(|mission| mission.mission_id.to_string())
                .collect()
        })
        .unwrap_or_default();
    for mission_id in verifying {
        let Some(hold) = run_hold(state, &mission_id) else {
            continue;
        };
        let Some(record) = state.intake.run(&hold.id).ok().flatten() else {
            continue;
        };
        if needs_retry(&record, now, after) {
            probe_in_background(state, &mission_id, &hold.id);
        }
    }
}

/// Whether a Run still awaiting a decision has a look that failed at least `after` seconds before
/// `now`: nothing is known of it, so it is looked at again.
fn needs_retry(record: &RunRecord, now: f64, after: f64) -> bool {
    // The latest look at each thing owed, when that look failed.
    let failed_at = owed(record)
        .iter()
        .filter_map(|wanted| {
            record
                .evidence
                .iter()
                .rev()
                .find(|look| {
                    &look.deliverable == wanted
                        && look.freshness(record).counts(wanted.accepts_prior)
                })
                .filter(|look| look.result == ProbeResult::Failed)
                .map(|look| look.at)
        })
        .fold(None, |latest: Option<f64>, at| {
            Some(latest.map_or(at, |held| held.max(at)))
        });
    record.verdict.is_none() && failed_at.is_some_and(|at| now - at >= after)
}

fn declared_by(state: &DaemonState, mission_id: &str) -> Result<Vec<Deliverable>, String> {
    let mission = state
        .missions
        .lock()
        .ok()
        .and_then(|missions| missions.get(mission_id).cloned())
        .ok_or("the Mission is not in this Station's book")?;
    let role = match (mission.role_id.as_deref(), mission.operation_id.as_deref()) {
        (Some(role), operation) => super::configured_agent_role(state, operation, role)
            .map(|role| role.deliverables)
            .unwrap_or_default(),
        (None, _) => Vec::new(),
    };
    let data = state
        .intake
        .filed_brief(mission_id)
        .map_err(|error| error.to_string())?
        .map(|filed| filed.brief.data)
        .unwrap_or_default();
    deliverables::declared(&role, &data).map_err(|error| error.to_string())
}

/// The Operation's own checkout on this Station, which the Mission's copy is a worktree of.
fn operation_checkout(state: &DaemonState, mission: &Mission) -> Option<PathBuf> {
    let operation = state
        .roster
        .operation(mission.operation_id.as_deref()?)
        .ok()?;
    operation
        .workspace
        .source
        .clone()
        .or_else(|| operation.path.clone())
}

/// Whether the Mission's working directory is on this Station's own disk.
fn works_here(state: &DaemonState, mission_id: &str) -> Option<PathBuf> {
    let manifest = state.missions.lock().ok()?.operation(mission_id)?;
    let theater = manifest
        .theater_id
        .clone()
        .unwrap_or_else(|| LOCAL_THEATER.to_owned());
    let local = state
        .transports
        .theater(&theater)
        .is_none_or(|known| known.access == TheaterAccess::Local);
    let dir = PathBuf::from(manifest.working_directory);
    (local && dir.is_dir()).then_some(dir)
}

/// Probes `deliverables` of the Mission, each within its `[probes]` timeout, and says what each
/// found. A kind it cannot look at from here is `unprobed`, with the reason.
pub(super) fn probe_all(
    state: &DaemonState,
    mission: &Mission,
    deliverables: &[Deliverable],
) -> Vec<Evidence> {
    let mission_id = mission.mission_id.as_str();
    let limits = state.station.limits().probes.clone();
    let work = works_here(state, mission_id);
    // Where a remote is read: the address the Mission's Operation's record names, never one a
    // checkout names, since a Run can write a checkout's configuration.
    let address = match mission.operation_id.as_deref() {
        None => Err("the Mission has no Operation".to_owned()),
        Some(id) => state
            .roster
            .operation(id)
            .map_err(|_| format!("there is no Operation {id}"))
            .and_then(|operation| {
                crate::station::source_reads::operation_address(operation, &|provider, settings| {
                    build_source(&state.plugins, provider, settings)
                })
            }),
    };
    let own_branch = mission
        .safe_house
        .as_ref()
        .and_then(|house| house.branch.clone());
    let record = reading_for(state, mission_id);
    deliverables
        .iter()
        .map(|deliverable| {
            let mut dated = None;
            let (result, detail) = probe_one(
                state,
                mission,
                deliverable,
                (address.as_ref(), work.as_deref(), own_branch.as_deref()),
                &limits,
                &mut dated,
            );
            let at = state.clock.now() as f64;
            let found = Evidence::new(deliverable.clone(), result, detail, at);
            match &record {
                Some(run) => found
                    .produced_by(
                        run.id.clone(),
                        run.coverage_start().unwrap_or(at).min(at),
                        at,
                    )
                    .dated(dated, run),
                None => found,
            }
        })
        .collect()
}

/// The record of the Run the Mission's probes read for.
fn reading_for(state: &DaemonState, mission_id: &str) -> Option<RunRecord> {
    let hold = run_hold(state, mission_id)?;
    state.intake.run(&hold.id).ok().flatten()
}

fn probe_one(
    state: &DaemonState,
    mission: &Mission,
    deliverable: &Deliverable,
    (address, work, own_branch): (
        Result<&crate::directorates::m::repository::Address, &String>,
        Option<&Path>,
        Option<&str>,
    ),
    limits: &crate::station::limits::ProbeLimits,
    dated: &mut Option<f64>,
) -> (ProbeResult, String) {
    let unprobed = |why: &str| (ProbeResult::Unprobed, why.to_owned());
    let target = deliverable.target.as_deref();
    let git_wait = limits.git_timeout.0;
    match deliverable.kind {
        DeliverableKind::Branch => {
            let Some(name) = target.or(own_branch) else {
                return unprobed("no branch is named and the Mission has none");
            };
            let (result, mut detail) = match address {
                Ok(address) => probes::branch(address, name, git_wait),
                Err(why) => unprobed(why),
            };
            if result != ProbeResult::Found
                && let Some(checkout) = operation_checkout(state, mission)
                && let Some(tip) = probes::local_branch_tip(&checkout, name, git_wait)
            {
                detail.push_str(&format!(
                    "; not pushed, but {name} is in the Operation's checkout at {tip}"
                ));
            }
            (result, detail)
        }
        DeliverableKind::CommitOn => {
            let address = match address {
                Ok(address) => address,
                Err(why) => return unprobed(why),
            };
            let (branch, commit) = target
                .and_then(|target| target.split_once('@'))
                .map_or((target.unwrap_or_default(), None), |(branch, commit)| {
                    (branch, Some(commit))
                });
            // The work's own commit is its branch's tip in the Operation's checkout, never read
            // from the copy, which a Run can write.
            let tip = (commit.is_none())
                .then(|| own_branch.zip(operation_checkout(state, mission)))
                .flatten()
                .and_then(|(own, checkout)| probes::local_branch_tip(&checkout, own, git_wait));
            probes::commit_on(address, work, (branch, commit.or(tip.as_deref())), git_wait)
        }
        DeliverableKind::File => {
            let Some(work) = work else {
                return unprobed("the work is not on this Station's disk");
            };
            let (work, relative) = (work.to_path_buf(), target.unwrap_or_default().to_owned());
            let looked = probes::within(limits.file_timeout.0, move || {
                let found = probes::file(&work, &relative);
                let written = (found.0 == ProbeResult::Found)
                    .then(|| probes::file_dated(&work, &relative))
                    .flatten();
                (found, written)
            });
            match looked {
                Some((found, written)) => {
                    *dated = written;
                    found
                }
                None => timed_out(limits.file_timeout.0),
            }
        }
        DeliverableKind::Artifact => {
            probes::artifact(target.unwrap_or_default(), limits.http_timeout.0)
        }
        DeliverableKind::Approval | DeliverableKind::ApprovalUsed => {
            let Some(operation) = mission.operation_id.as_deref() else {
                return unprobed("the Mission has no Operation");
            };
            let now = state.clock.now() as f64;
            match state
                .intake
                .mission_approvals(operation, mission.mission_id.as_str(), now)
            {
                Ok(statuses) => probes::approval(
                    &statuses,
                    target,
                    deliverable.kind == DeliverableKind::ApprovalUsed,
                ),
                Err(error) => (
                    ProbeResult::Failed,
                    format!("approvals could not be read: {error}"),
                ),
            }
        }
        DeliverableKind::Comment => {
            comment(state, mission, target.unwrap_or_default(), limits, dated)
        }
    }
}

fn timed_out(after: Duration) -> (ProbeResult, String) {
    (
        ProbeResult::Failed,
        format!("no answer within {}s", after.as_secs_f64()),
    )
}

/// Reads back the tracker items the Mission is linked to and looks for `text` among their latest
/// comments. Only a Station that holds the tracker's credentials can read it.
fn comment(
    state: &DaemonState,
    mission: &Mission,
    text: &str,
    limits: &crate::station::limits::ProbeLimits,
    dated: &mut Option<f64>,
) -> (ProbeResult, String) {
    let Some(operation) = mission.operation_id.clone() else {
        return (
            ProbeResult::Unprobed,
            "the Mission has no Operation".to_owned(),
        );
    };
    let links = match state.intake.issue_links(mission.mission_id.as_str()) {
        Ok(links) => links,
        Err(error) => {
            return (
                ProbeResult::Failed,
                format!("links could not be read: {error}"),
            );
        }
    };
    if links.is_empty() {
        return (
            ProbeResult::Unprobed,
            "the Mission is linked to no tracker item".to_owned(),
        );
    }
    let wait = limits.tracker_timeout.0;
    let most = u32::try_from(limits.comments.or_max()).unwrap_or(u32::MAX);
    let mut last = (ProbeResult::Missing, String::new());
    for link in links {
        let read = SourceRead {
            id: "probe".to_owned(),
            operation: operation.clone(),
            tracker: Some(link.tracker.clone()),
            item: Some(link.item.clone()),
            query: None,
            comments: most,
            items: 0,
            boards: false,
        };
        let worker = state.clone();
        let answered = probes::within(wait, move || {
            let plugins = worker.plugins.clone();
            crate::station::source_reads::answer(
                &read,
                &worker.roster,
                &worker.station.limits().sources,
                &|provider: &str, settings: &crate::station::sources::SourceSettings| {
                    build_source(&plugins, provider, settings)
                },
                &|provider: &str, settings: &crate::station::sources::SourceSettings| {
                    build_tracker(&plugins, provider, settings)
                },
            )
        });
        let name = format!("{}:{}", link.tracker, link.item);
        let found = match answered {
            None => timed_out(wait),
            Some(answer) => match answer.error.filter(|_| answer.item.is_none()) {
                Some(error) => (ProbeResult::Failed, error),
                None => {
                    *dated = probes::comment_dated(
                        answer
                            .comments
                            .iter()
                            .map(|comment| (comment.body.as_str(), comment.at.as_str())),
                        text,
                    );
                    let bodies: Vec<String> = answer.comments.into_iter().map(|c| c.body).collect();
                    probes::comment(&name, &bodies, text)
                }
            },
        };
        if found.0 == ProbeResult::Found {
            return found;
        }
        last = found;
    }
    last
}

/// Probes every deliverable of the run `mission_id` is on and keeps what was found as its
/// evidence, answering the request for it. A probe that fails is kept as `failed` evidence and
/// journaled, so the request never stays open and the Mission says why.
pub(super) fn probe_and_record(state: &DaemonState, mission_id: &str) -> Result<usize, String> {
    probe_and_record_with(state, mission_id, &|state, mission, deliverables| {
        Ok(probe_all(state, mission, deliverables))
    })
}

type Probe<'a> =
    &'a dyn Fn(&DaemonState, &Mission, &[Deliverable]) -> Result<Vec<Evidence>, String>;

fn probe_and_record_with(
    state: &DaemonState,
    mission_id: &str,
    probe: Probe<'_>,
) -> Result<usize, String> {
    let hold = run_hold(state, mission_id).ok_or("the Mission has no Run record")?;
    match probe_run(state, mission_id, &hold, probe) {
        Ok(found) => Ok(found),
        Err(error) => {
            tracing::warn!(%error, "Mission {mission_id:?}: probing its deliverables failed");
            record_failed_probe(state, mission_id, &hold, &error);
            Err(error)
        }
    }
}

fn probe_run(
    state: &DaemonState,
    mission_id: &str,
    hold: &RunHold,
    probe: Probe<'_>,
) -> Result<usize, String> {
    let mission = state
        .missions
        .lock()
        .ok()
        .and_then(|missions| missions.get(mission_id).cloned())
        .ok_or("the Mission is not in this Station's book")?;
    let record = state
        .intake
        .run(&hold.id)
        .map_err(|error| error.to_string())?
        .ok_or("the Run record is gone")?;
    let evidence = probe(state, &mission, &owed(&record))?;
    let found = evidence.len();
    let readback = evidence.clone();
    let update = RunUpdate::default().evidence(evidence).probed();
    state
        .intake
        .update_run(&hold.id, &state.station_id, hold.fence, update)
        .map_err(|error| error.to_string())?;
    report_readback(state, &mission, &hold.id, &readback);
    note_missing_claims(state, &mission, &record, &readback);
    Ok(found)
}

/// Puts each claim of the Run's report that a look found missing on the Operation's timeline,
/// by name, the first time it is found so. A claim that could not be looked at is not noted: it
/// is looked at again.
fn note_missing_claims(
    state: &DaemonState,
    mission: &Mission,
    record: &RunRecord,
    now: &[Evidence],
) {
    let Some(operation) = mission.operation_id.as_deref() else {
        return;
    };
    for look in now.iter().filter(|look| {
        look.result == ProbeResult::Missing
            && record.claimed.contains(&look.deliverable)
            && !record.deliverables.contains(&look.deliverable)
    }) {
        let noted_before = record.evidence.iter().rev().find(|earlier| {
            earlier.deliverable == look.deliverable
                && earlier
                    .freshness(record)
                    .counts(look.deliverable.accepts_prior)
        });
        if noted_before.is_some_and(|earlier| earlier.result == ProbeResult::Missing) {
            continue;
        }
        let said = one_line_cut(
            &format!("{}: {}", look.deliverable, look.detail),
            state.intake.limits().timeline.text_bytes,
        );
        let event = TimelineEvent::new("verify", "claim-missing", operation, look.at.max(1.0))
            .mission(mission.mission_id.to_string())
            .run(record.id.clone())
            .actor(format!("station:{}", state.station_id))
            .detail(TimelineDetailKey::Reason, said);
        if let Err(error) = state.intake.record_event(&event) {
            tracing::warn!(%error, "Mission {:?}: a missing claim was not noted", mission.mission_id);
        }
    }
}

/// Keeps a probe's failure on the Run as evidence of the first deliverable it was to read and
/// answers the request, so the Mission shows why and verification can still be decided.
fn record_failed_probe(state: &DaemonState, mission_id: &str, hold: &RunHold, why: &str) {
    let deliverable = state
        .intake
        .run(&hold.id)
        .ok()
        .flatten()
        .and_then(|record| owed(&record).first().cloned())
        .or_else(|| Deliverable::parse("branch").ok());
    let Some(deliverable) = deliverable else {
        return;
    };
    let at = state.clock.now() as f64;
    let failed = Evidence::new(deliverable, ProbeResult::Failed, why.to_owned(), at).produced_by(
        hold.id.clone(),
        at,
        at,
    );
    let update = RunUpdate::default().evidence(vec![failed]).probed();
    if let Err(error) = state
        .intake
        .update_run(&hold.id, &state.station_id, hold.fence, update)
    {
        tracing::warn!(%error, "Mission {mission_id:?}: the failed probe could not be recorded");
    }
}

/// Files what the probes found as a Report of the Mission's Operation, linked to the Mission.
/// Reading the same run back again updates the one Report. Anything not found makes it a
/// warning.
fn report_readback(state: &DaemonState, mission: &Mission, attempt: &str, evidence: &[Evidence]) {
    let Some(operation) = mission.operation_id.as_deref() else {
        return;
    };
    // A Mission that owes no deliverable has nothing to read back, and "0 of 0 not found" is a
    // Report nobody can act on: every Mission of a first start would open one.
    if evidence.is_empty() {
        return;
    }
    let missing = evidence
        .iter()
        .filter(|found| found.result != ProbeResult::Found)
        .count();
    let text = evidence
        .iter()
        .map(|found| {
            let from = found.run.as_ref().map_or_else(
                || "no Run named".to_owned(),
                |run| match found.collected {
                    Some(span) => format!("Run {run}, collected {} to {}", span.from, span.to),
                    None => format!("Run {run}"),
                },
            );
            format!(
                "{}: {} ({}; {from}{}{})",
                found.deliverable,
                ai6_diptel::word_of(&found.result),
                found.detail,
                if found.prior { ", prior" } else { "" },
                found.older_than_input.map_or_else(String::new, |dated| {
                    format!(", older than the Run's input: dated {dated:.0}")
                }),
            )
        })
        .collect::<Vec<_>>()
        .join("\n");
    observations::observe(
        state,
        observations::Observed {
            operation,
            filer: ReportFiler::Probe {
                probe: "deliverables".to_owned(),
            },
            kind: "evidence",
            severity: if missing > 0 {
                Severity::Warning
            } else {
                Severity::Info
            },
            about: attempt,
            title: format!(
                "Deliverables of {}: {} of {} not found",
                mission.mission_id,
                missing,
                evidence.len()
            ),
            text,
            mission: Some(mission.mission_id.as_str()),
            links: Vec::new(),
        },
    );
}

/// Runs the probes a person asked for on Missions of this Station that are verifying, each on a
/// thread of its own so a slow remote never holds up the Station's beat.
pub(super) fn answer_probe_requests(state: &DaemonState) {
    let verifying: Vec<String> = state
        .missions
        .lock()
        .map(|missions| {
            missions
                .list()
                .into_iter()
                .filter(|mission| mission.state == MissionState::Verifying)
                .map(|mission| mission.mission_id.to_string())
                .collect()
        })
        .unwrap_or_default();
    for mission_id in verifying {
        let Some(hold) = run_hold(state, &mission_id) else {
            continue;
        };
        let asked = state
            .intake
            .run(&hold.id)
            .ok()
            .flatten()
            .is_some_and(|record| record.probe_requested.is_some());
        if !asked {
            continue;
        }
        probe_in_background(state, &mission_id, &hold.id);
    }
}

/// Queues a verifying Mission as its next run, told what the person who decided said was
/// wrong. The run that was verified is over: it keeps its verdict, and so counts against its
/// Agent.
pub(super) fn redispatch(state: &DaemonState, mission: &Mission, verdict: &MissionVerdict) {
    let mission_id = mission.mission_id.as_str();
    let agent = match agents::retry_agent(state, mission) {
        Ok(agent) => agent,
        Err(reason) => {
            tracing::info!("Mission {mission_id:?} was not redispatched: {reason}");
            return;
        }
    };
    let attempt = run_hold(state, mission_id).map_or(1, |hold| hold.number);
    let mut told = format!(
        "Run {attempt} of this Mission was not accepted by {}: {}",
        verdict.by,
        verdict.note.as_deref().unwrap_or("no reason was given"),
    );
    if let Some(amendment) = &verdict.amendment {
        told.push_str("\n\n");
        told.push_str(amendment);
    }
    let hold = run_hold(state, mission_id);
    if let Some(hold) = &hold {
        let _ = state.intake.update_run(
            &hold.id,
            &state.station_id,
            hold.fence,
            RunUpdate::default()
                .result(
                    RunResult::new(MissionState::Abandoned)
                        .reason(Some(RunResult::REDISPATCHED.to_owned())),
                )
                .status(RunStatus::Ended),
        );
    }
    // Runs before it that were redispatched when this Station was not the one to close them.
    let run = hold.as_ref().map(|hold| hold.id.as_str());
    let over =
        RunResult::new(MissionState::Abandoned).reason(Some(RunResult::REDISPATCHED.to_owned()));
    let settled = standing::window_answered(state, mission_id, run).and_then(|window| {
        state
            .intake
            .settle_results(mission_id, window.as_deref(), &over, &over)
    });
    if let Err(error) = settled {
        tracing::warn!(%error, "Mission {mission_id:?}: its Run records were not settled");
    }
    let queued = state
        .missions
        .lock()
        .map_err(|_| "the Mission book is unavailable".to_owned())
        .and_then(|mut missions| {
            missions
                .redispatch(mission_id, agent, told)
                .map_err(|error| format!("{error:?}"))
        });
    match queued {
        Ok(queued) => publish_lifecycle(state, mission_id, queued.state),
        Err(error) => tracing::warn!(%error, "Mission {mission_id:?} was not redispatched"),
    }
}

#[cfg(test)]
mod tests {
    use std::path::Path;
    use std::process::Command;

    use super::super::tests::{
        start_mission_by_id, test_state, wait_for_state, wait_for_verifying,
    };
    use super::*;
    use crate::directorates::m::identity::MissionId;
    use crate::directorates::m::scorecard::{self, Judgment};
    use crate::directorates::registry::brief_data::{LeaseMeta, OriginSweep, SleeperOrigin};
    use crate::directorates::registry::runs::OutcomeVerdict;
    use crate::directorates::registry::runs::ResultState;

    /// Agents that finish at once, under a role that owes a branch that was never pushed and a
    /// file that was never written, and under one that owes nothing.
    const AGENTS: &str = "[role.shipper]\npurpose = \"Ships\"\npolicy = \"Ship it.\"\n\
         deliverables = [\"branch:never-pushed\", \"file:out.txt\"]\n\
         [role.plain]\npurpose = \"Writes\"\npolicy = \"Write it.\"\n\
         [agent.007]\nhandler = \"mock-verdict\"\nmodel = \"clear\"\n\
         roles = [\"shipper\", \"plain\"]\n";

    fn mission_for(state: &DaemonState, name: &str, role: &str) -> String {
        let mission_id = format!("verifying-{name}-{}", std::process::id());
        state
            .missions
            .lock()
            .unwrap()
            .create(
                MissionId::try_new(&mission_id).unwrap(),
                Some("G".to_owned()),
                "do the work".to_owned(),
                Some("007".to_owned()),
                Some(role.to_owned()),
            )
            .unwrap();
        mission_id
    }

    fn git(dir: &Path, args: &[&str]) {
        let output = Command::new("git")
            .arg("-C")
            .arg(dir)
            .args(args)
            .env("GIT_AUTHOR_NAME", "t")
            .env("GIT_AUTHOR_EMAIL", "t@example.com")
            .env("GIT_COMMITTER_NAME", "t")
            .env("GIT_COMMITTER_EMAIL", "t@example.com")
            .output()
            .unwrap();
        assert!(output.status.success(), "{args:?}: {output:?}");
    }

    /// The Operation's checkout with a pushed `main` on a bare `origin`.
    fn checkout_with_remote(root: &Path) {
        let (bare, work) = (root.join("origin.git"), root.join("checkout"));
        std::fs::create_dir_all(&bare).unwrap();
        git(&bare, &["init", "--bare", "--initial-branch=main"]);
        git(&work, &["init", "--initial-branch=main"]);
        git(&work, &["remote", "add", "origin", bare.to_str().unwrap()]);
        std::fs::write(work.join("a.txt"), "one").unwrap();
        git(&work, &["add", "."]);
        git(&work, &["commit", "-m", "one"]);
        git(&work, &["push", "origin", "main"]);
        crate::station::source_reads::on_disk::stands_at(&work, &bare);
    }

    fn latest(state: &DaemonState, mission_id: &str) -> crate::RunRecord {
        state.intake.latest_run(mission_id).unwrap().unwrap()
    }

    fn stop(state: &DaemonState) {
        state
            .stopping
            .store(true, std::sync::atomic::Ordering::Release);
    }

    #[tokio::test]
    async fn a_done_run_leaves_its_mission_verifying_and_nothing_settles_it() {
        let root = tempfile::tempdir().unwrap();
        let state = test_state(root.path(), "", AGENTS);
        let owing = mission_for(&state, "owing", "shipper");
        let owing_nothing = mission_for(&state, "nothing", "plain");
        for mission_id in [&owing, &owing_nothing] {
            start_mission_by_id(&state, mission_id).await;
            wait_for_verifying(&state, mission_id).await;
        }

        // Passes of the Station's beat and its scheduler change nothing.
        for _ in 0..3 {
            super::super::verdicts::settle_held(&state);
            answer_probe_requests(&state);
            super::super::schedule_intake_once(&state);
            super::super::schedule_queued_once(&state).await;
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        for mission_id in [&owing, &owing_nothing] {
            let mission = state
                .missions
                .lock()
                .unwrap()
                .get(mission_id)
                .cloned()
                .unwrap();
            assert_eq!(mission.state, MissionState::Verifying, "{mission_id}");
            let record = latest(&state, mission_id);
            assert_eq!(
                record.result.as_ref().unwrap().state,
                MissionState::Verifying
            );
            assert!(!record.status.is_closed(), "a decision settles it");
            assert_eq!(scorecard::judge(&record), Judgment::WaitingOnPerson);
        }
        let declared = |mission_id: &str| {
            latest(&state, mission_id)
                .deliverables
                .iter()
                .map(ToString::to_string)
                .collect::<Vec<_>>()
        };
        assert_eq!(declared(&owing), ["branch:never-pushed", "file:out.txt"]);
        assert!(declared(&owing_nothing).is_empty());
        stop(&state);
    }

    #[tokio::test]
    async fn a_probe_of_a_mission_with_no_deliverables_answers_and_clears_the_request() {
        let root = tempfile::tempdir().unwrap();
        let state = test_state(root.path(), "", AGENTS);
        let mission_id = mission_for(&state, "nothing-owed", "plain");
        start_mission_by_id(&state, &mission_id).await;
        wait_for_verifying(&state, &mission_id).await;
        let now = state.clock.now() as f64;
        state.intake.request_probe("G", &mission_id, now).unwrap();
        assert!(latest(&state, &mission_id).probe_requested.is_some());
        assert_eq!(probe_and_record(&state, &mission_id), Ok(0));
        let record = latest(&state, &mission_id);
        assert_eq!(record.probe_requested, None, "the request is answered");
        assert!(record.evidence.is_empty());
        stop(&state);
    }

    #[tokio::test]
    async fn a_probe_that_fails_is_recorded_as_failed_evidence_and_clears_the_request() {
        let root = tempfile::tempdir().unwrap();
        let state = test_state(root.path(), "", AGENTS);
        let mission_id = mission_for(&state, "failing", "plain");
        start_mission_by_id(&state, &mission_id).await;
        wait_for_verifying(&state, &mission_id).await;
        let now = state.clock.now() as f64;
        state.intake.request_probe("G", &mission_id, now).unwrap();
        let failed = probe_and_record_with(&state, &mission_id, &|_, _, _| {
            Err("the remote hung up".to_owned())
        });
        assert_eq!(failed, Err("the remote hung up".to_owned()));
        let record = latest(&state, &mission_id);
        assert_eq!(record.probe_requested, None, "the request is answered");
        assert_eq!(record.evidence.len(), 1);
        assert_eq!(record.evidence[0].result, ProbeResult::Failed);
        assert!(record.evidence[0].detail.contains("hung up"));
        stop(&state);
    }

    #[tokio::test]
    async fn a_probe_of_a_missing_branch_reports_it_by_name_and_keeps_the_evidence() {
        let root = tempfile::tempdir().unwrap();
        let state = test_state(root.path(), "", AGENTS);
        let mission_id = mission_for(&state, "probe", "shipper");
        start_mission_by_id(&state, &mission_id).await;
        wait_for_verifying(&state, &mission_id).await;
        while is_probing(&run_hold(&state, &mission_id).unwrap().id) {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        // The checkout is a repository only once the work is done: a Run in one would be
        // given a safe house, which this Station's test providers do not include.
        checkout_with_remote(root.path());
        // The probe made on entry looked before there was a remote to look at.
        let entry = latest(&state, &mission_id).evidence.len();
        assert_eq!(entry, 2);

        // A person asks; the Station answers on its next pass, off its beat's thread.
        let now = state.clock.now() as f64;
        state.intake.request_probe("G", &mission_id, now).unwrap();
        assert_eq!(latest(&state, &mission_id).probe_requested, Some(now));
        answer_probe_requests(&state);
        let answered = tokio::time::timeout(Duration::from_secs(60), async {
            loop {
                let record = latest(&state, &mission_id);
                if record.probe_requested.is_none() && record.evidence.len() > entry {
                    return record;
                }
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
        })
        .await
        .expect("the probe was answered");
        let found: Vec<_> = answered.evidence[entry..]
            .iter()
            .map(|found| (found.deliverable.to_string(), found.result))
            .collect();
        assert_eq!(
            found,
            [
                ("branch:never-pushed".to_owned(), ProbeResult::Missing),
                ("file:out.txt".to_owned(), ProbeResult::Missing),
            ]
        );
        assert!(
            answered.evidence[entry].detail.contains("never-pushed"),
            "{}",
            answered.evidence[entry].detail
        );
        assert_eq!(
            state
                .missions
                .lock()
                .unwrap()
                .get(&mission_id)
                .unwrap()
                .state,
            MissionState::Verifying,
            "a probe decides nothing"
        );

        // Once the work is there, the same probe finds it.
        let checkout = root.path().join("checkout");
        git(&checkout, &["branch", "never-pushed"]);
        let mission = state.missions.lock().unwrap().get(&mission_id).cloned();
        let branch = Deliverable::new(DeliverableKind::Branch, Some("never-pushed".to_owned()));
        let unpushed = probe_all(&state, &mission.unwrap(), &[branch]);
        assert_eq!(unpushed[0].result, ProbeResult::Missing);
        assert!(
            unpushed[0]
                .detail
                .contains("never-pushed is in the Operation's checkout at"),
            "{}",
            unpushed[0].detail
        );
        git(&checkout, &["push", "origin", "never-pushed"]);
        std::fs::write(checkout.join("out.txt"), "done").unwrap();
        assert_eq!(probe_and_record(&state, &mission_id), Ok(2));
        let results: Vec<_> = latest(&state, &mission_id).evidence[entry..]
            .iter()
            .map(|found| found.result)
            .collect();
        assert_eq!(
            results,
            [
                ProbeResult::Missing,
                ProbeResult::Missing,
                ProbeResult::Found,
                ProbeResult::Found
            ],
            "the evidence grows, oldest first"
        );
        stop(&state);
    }

    #[tokio::test]
    async fn a_mission_that_owes_no_deliverable_opens_no_report_of_none_found() {
        use crate::directorates::registry::reports::ReportFilter;
        let root = tempfile::tempdir().unwrap();
        let state = test_state(root.path(), "", AGENTS);
        let mission_id = mission_for(&state, "owes-nothing", "shipper");
        let mission = state
            .missions
            .lock()
            .unwrap()
            .get(&mission_id)
            .cloned()
            .unwrap();
        report_readback(&state, &mission, "a-run", &[]);
        let reports = state.intake.reports(&ReportFilter::all()).unwrap();
        assert!(
            reports.is_empty(),
            "a Report nobody can act on was opened: {reports:?}"
        );
        stop(&state);
    }

    /// Starts the Mission of a brief a standing order queued from `definition` and waits for its
    /// Run to be verified.
    async fn verifying_from(state: &DaemonState, name: &str, definition: Option<&str>) -> String {
        let mission_id = mission_for(state, name, "shipper");
        let mut brief = super::super::placement_tests::pinned_brief(&mission_id, &[]);
        brief.mission_id = Some(mission_id.clone());
        brief.data.sleeper = Some(SleeperOrigin {
            operation: "G".to_owned(),
            name: "daily".to_owned(),
            window: "20261202T0300Z".to_owned(),
            manual: None,
            event: None,
            standing: false,
            resume: false,
            definition: definition.map(str::to_owned),
            sweep: Some(OriginSweep {
                source: "tracker".to_owned(),
                listed: 2,
                left_out: 0,
                through: None,
            }),
        });
        state.intake.submit_brief(&brief).unwrap();
        state
            .intake
            .claim_with_lease(
                Some(mission_id.as_str()),
                &state.station_id,
                Duration::from_secs(600),
                LeaseMeta::mission(&mission_id),
            )
            .unwrap()
            .expect("the brief is claimed");
        start_mission_by_id(state, &mission_id).await;
        wait_for_verifying(state, &mission_id).await;
        while is_probing(&run_hold(state, &mission_id).unwrap().id) {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        mission_id
    }

    /// Writes `out.txt` in the Mission's working directory as last written at `at`, probes, and
    /// answers what was found of it.
    fn probed_file(state: &DaemonState, mission_id: &str, at: f64) -> (Evidence, Finding) {
        let manifest = state.missions.lock().unwrap().operation(mission_id);
        let path = Path::new(&manifest.unwrap().working_directory).join("out.txt");
        std::fs::write(&path, "done").unwrap();
        std::fs::File::options()
            .write(true)
            .open(&path)
            .unwrap()
            .set_modified(std::time::UNIX_EPOCH + Duration::from_secs_f64(at))
            .unwrap();
        probe_and_record(state, mission_id).unwrap();
        let record = latest(state, mission_id);
        let is_file = |name: &str| name == "file:out.txt";
        let evidence = record
            .evidence
            .iter()
            .rev()
            .find(|look| is_file(&look.deliverable.to_string()))
            .unwrap()
            .clone();
        let finding = findings(&record)
            .into_iter()
            .find(|finding| is_file(&finding.deliverable))
            .unwrap();
        (evidence, finding)
    }

    #[tokio::test]
    async fn a_file_written_before_a_standing_runs_input_is_marked_older_and_counts_as_before() {
        let root = tempfile::tempdir().unwrap();
        let state = test_state(root.path(), "", AGENTS);
        let mission_id = verifying_from(&state, "input", Some("d1")).await;
        let record = latest(&state, &mission_id);
        let input = record
            .input
            .clone()
            .expect("the Run keeps what it was given");
        assert_eq!(input.definition, "d1");
        assert_eq!(input.sweep.map(|sweep| sweep.listed), Some(2));
        let given = record.input_given().unwrap().floor();

        let (evidence, finding) = probed_file(&state, &mission_id, given - 1_000.0);
        assert_eq!(evidence.older_than_input, Some(given - 1_000.0));
        assert_eq!(finding.older_than_input, Some(given - 1_000.0));
        assert_eq!(finding.status, Status::Found, "a mark, not a refusal");

        let (evidence, finding) = probed_file(&state, &mission_id, given + 5.0);
        assert_eq!(evidence.older_than_input, None);
        assert_eq!(finding.older_than_input, None);
        stop(&state);
    }

    #[tokio::test]
    async fn a_run_no_definition_gave_its_input_marks_nothing() {
        let root = tempfile::tempdir().unwrap();
        let state = test_state(root.path(), "", AGENTS);
        let mission_id = verifying_from(&state, "no-definition", None).await;
        assert_eq!(latest(&state, &mission_id).input, None);
        let (evidence, _) = probed_file(&state, &mission_id, 1_000_000.0);
        assert_eq!(evidence.result, ProbeResult::Found);
        assert_eq!(evidence.older_than_input, None);
        stop(&state);
    }

    #[tokio::test]
    async fn evidence_from_a_previous_run_is_flagged_at_verification() {
        use crate::directorates::registry::runs::Freshness;
        let root = tempfile::tempdir().unwrap();
        let state = test_state(root.path(), "", AGENTS);
        let mission_id = mission_for(&state, "stale", "shipper");
        start_mission_by_id(&state, &mission_id).await;
        wait_for_verifying(&state, &mission_id).await;
        while is_probing(&run_hold(&state, &mission_id).unwrap().id) {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        let record = latest(&state, &mission_id);
        let hold = run_hold(&state, &mission_id).unwrap();
        let wanted = record.deliverables[0].clone();
        let since = record.coverage_start().unwrap_or_default();

        // An earlier Run's finding, offered as this Run's, and context carried over on purpose.
        let earlier = Evidence::new(wanted.clone(), ProbeResult::Found, "it was there", since)
            .produced_by("an-earlier-run", since - 100.0, since - 50.0);
        let carried = Evidence::new(wanted.clone(), ProbeResult::Found, "it was there", since)
            .produced_by(record.id.as_str(), since, since + 1.0)
            .reused();
        state
            .intake
            .update_run(
                &hold.id,
                &state.station_id,
                hold.fence,
                RunUpdate::default().evidence(vec![earlier, carried]),
            )
            .unwrap();
        let flags = latest(&state, &mission_id).evidence_flags();
        let how: Vec<_> = flags
            .iter()
            .map(|flag| (flag.freshness, flag.run.as_deref()))
            .collect();
        assert_eq!(
            how,
            [
                (Freshness::OtherRun, Some("an-earlier-run")),
                (Freshness::Prior, Some(record.id.as_str())),
            ]
        );
        assert!(
            !Freshness::OtherRun.counts(true),
            "no deliverable accepts it"
        );
        assert!(Freshness::Prior.counts(true) && !Freshness::Prior.counts(false));

        // What the Station reads now is read for this Run, from its start to the probe.
        let before = latest(&state, &mission_id).evidence.len();
        assert_eq!(probe_and_record(&state, &mission_id), Ok(2));
        let after = latest(&state, &mission_id);
        let read: Vec<_> = after.evidence[before..].iter().collect();
        assert_eq!(read.len(), 2);
        for found in read {
            assert_eq!(found.run.as_deref(), Some(record.id.as_str()));
            assert_eq!(found.freshness(&after), Freshness::Fresh);
            let span = found.collected.unwrap();
            assert!(span.from <= span.to && span.to >= since.floor(), "{span:?}");
        }
        assert_eq!(
            after.evidence_flags().len(),
            2,
            "the old findings stay flagged"
        );
        stop(&state);
    }

    #[tokio::test]
    async fn a_decision_settles_done_redispatches_as_the_next_run_or_fails() {
        let root = tempfile::tempdir().unwrap();
        let state = test_state(root.path(), "", AGENTS);
        let (done, failed, again) = (
            mission_for(&state, "done", "plain"),
            mission_for(&state, "failed", "plain"),
            mission_for(&state, "again", "plain"),
        );
        for mission_id in [&done, &failed, &again] {
            start_mission_by_id(&state, mission_id).await;
            wait_for_verifying(&state, mission_id).await;
        }
        let now = state.clock.now() as f64;
        let give = |mission_id: &str, verdict: MissionVerdict| {
            state
                .intake
                .record_verdict("G", mission_id, &verdict)
                .unwrap();
        };
        let said =
            |word, note: &str| MissionVerdict::new(word, "person-m", now, Some(note.to_owned()));
        give(&done, said(OutcomeVerdict::Confirmed, "all there"));
        give(
            &failed,
            said(OutcomeVerdict::FailedVerification, "never pushed"),
        );
        give(
            &again,
            said(OutcomeVerdict::Redispatch, "no branch on the remote")
                .amendment(Some("Push the branch.".to_owned())),
        );
        super::super::verdicts::settle_held(&state);
        wait_for_state(&state, &done, MissionState::Done).await;
        wait_for_state(&state, &failed, MissionState::Failed).await;

        // The redispatched Mission is queued as the next run, told why.
        let queued = state.missions.lock().unwrap().get(&again).cloned().unwrap();
        assert_eq!(queued.state, MissionState::Queued);
        assert_eq!(queued.prompt, "do the work", "the brief is as filed");
        let task = queued.task();
        assert!(
            task.contains(
                "Run 1 of this Mission was not accepted by person-m: no branch on the remote"
            ) && task.ends_with("Push the branch."),
            "{task}"
        );
        let first = latest(&state, &again);
        assert_eq!(first.number, 1);
        assert!(first.status.is_closed(), "the verified attempt is over");
        assert_eq!(
            scorecard::judge(&first),
            Judgment::Disputed,
            "it counts against its Agent"
        );

        super::super::schedule_queued_once(&state).await;
        wait_for_verifying(&state, &again).await;
        let second = latest(&state, &again);
        assert_eq!(second.number, 2);
        assert_eq!(second.predecessor.as_deref(), Some(first.id.as_str()));
        assert!(second.verdict.is_none(), "the next run starts clean");
        let superseded = state
            .intake
            .run(&first.id)
            .unwrap()
            .unwrap()
            .result
            .unwrap();
        assert_eq!(
            (superseded.state.as_str(), superseded.reason.as_deref()),
            ("abandoned", Some(RunResult::REDISPATCHED)),
            "a redispatched run no longer reports verifying"
        );

        // A person then confirms the second run: none of the Mission's runs is left verifying.
        give(&again, said(OutcomeVerdict::Confirmed, "now it is there"));
        super::super::verdicts::settle_held(&state);
        wait_for_state(&state, &again, MissionState::Done).await;
        let states: Vec<_> = state
            .intake
            .runs()
            .unwrap()
            .into_iter()
            .filter(|record| record.mission_id == again)
            .map(|record| record.result.map(|result| result.state))
            .collect();
        assert_eq!(states.len(), 2);
        assert!(
            states.iter().all(|found| !matches!(
                found,
                Some(ResultState::Known(MissionState::Verifying)) | None
            )),
            "{states:?}"
        );
        stop(&state);
    }

    #[tokio::test]
    async fn a_mission_with_no_operation_settles_done_as_before() {
        let root = tempfile::tempdir().unwrap();
        let state = test_state(root.path(), "", AGENTS);
        let free = format!("no-operation-{}", std::process::id());
        state
            .missions
            .lock()
            .unwrap()
            .create(
                MissionId::try_new(&free).unwrap(),
                None,
                "do the work".to_owned(),
                Some("007".to_owned()),
                None,
            )
            .unwrap();
        let event = |kind: &str| AgentEvent {
            kind: kind.to_owned(),
            text: None,
            data: None,
            limit: None,
            tools: Vec::new(),
            report: None,
        };
        assert_eq!(
            verify_done(&state, &free, event("completed")).kind,
            "completed"
        );
        let owing = mission_for(&state, "owing", "plain");
        assert_eq!(
            verify_done(&state, &owing, event("completed")).kind,
            VERIFYING_EVENT
        );
        assert_eq!(verify_done(&state, &owing, event("failed")).kind, "failed");
        stop(&state);
    }
}

/// What a Mission owes by default: probes at entry, derived deliverables, the claims of its
/// report against the evidence, M for what no Operation charge covers, and where each stops.
#[cfg(all(test, feature = "cables-mcp"))]
mod by_default {
    use std::path::Path;
    use std::process::Command;
    use std::sync::Arc;

    use super::super::charges::decide::DecisionDesk;
    use super::super::tests::{
        start_mission_by_id, test_state, wait_for_state, wait_for_verifying,
    };
    use super::*;
    use crate::directorates::m::identity::MissionId;
    use crate::directorates::m::policies::{PoliciesRecord, PolicyLayers};
    use crate::directorates::m::roster::Roster;
    use crate::directorates::registry::runs::FinalReport;

    const AGENTS: &str = "[role.plain]\npurpose = \"Writes\"\npolicy = \"Write it.\"\n\
         [role.shipper]\npurpose = \"Ships\"\npolicy = \"Ship it.\"\n\
         deliverables = [\"file:out.txt\"]\n\
         [role.brancher]\npurpose = \"Pushes\"\npolicy = \"Push it.\"\n\
         deliverables = [\"branch:topic\"]\n\
         [agent.007]\nhandler = \"mock-verdict\"\nmodel = \"clear\"\n\
         roles = [\"plain\", \"shipper\", \"brancher\"]\nclearance = \"field\"\n\
         [agent.chief]\nhandler = \"mock-recorder\"\nclearance = \"00\"\n\
         [agent.ghost]\nhandler = \"no-such-handler\"\nclearance = \"00\"\n";

    fn station(root: &Path, charges: &str, profile: &str) -> DaemonState {
        let mut state = test_state(root, "clearance = \"00\"\n", AGENTS);
        if !charges.is_empty() {
            std::fs::write(root.join("charges.toml"), charges).unwrap();
            state.roster = Arc::new(Roster::read_dir(root).unwrap());
        }
        state.config.use_policy(
            PolicyLayers::fresh()
                .unwrap()
                .with_record(PoliciesRecord {
                    using: profile.to_owned(),
                    ..PoliciesRecord::default()
                })
                .unwrap()
                .effective()
                .unwrap(),
        );
        state
    }

    const OPERATION_CHARGE: &str =
        "[charge.\"operation:G\"]\nagent = \"chief\"\nwake_every = \"none\"\n";
    const M_CHARGE: &str = "[charge.m]\nagent = \"chief\"\nwake_every = \"none\"\n";

    fn create(
        state: &DaemonState,
        name: &str,
        operation: Option<&str>,
        role: Option<&str>,
    ) -> String {
        let id = format!("by-default-{name}-{}", std::process::id());
        state
            .missions
            .lock()
            .unwrap()
            .create(
                MissionId::try_new(&id).unwrap(),
                operation.map(str::to_owned),
                "do the work".to_owned(),
                Some("007".to_owned()),
                role.map(str::to_owned),
            )
            .unwrap();
        id
    }

    fn git(dir: &Path, args: &[&str]) {
        let output = Command::new("git")
            .arg("-C")
            .arg(dir)
            .args(args)
            .env("GIT_AUTHOR_NAME", "t")
            .env("GIT_AUTHOR_EMAIL", "t@example.com")
            .env("GIT_COMMITTER_NAME", "t")
            .env("GIT_COMMITTER_EMAIL", "t@example.com")
            .output()
            .unwrap();
        assert!(output.status.success(), "{args:?}: {output:?}");
    }

    /// The Operation's checkout with a pushed `main` on a bare `origin`, made once the Mission's
    /// Run is done.
    fn remote(root: &Path) {
        let (bare, work) = (root.join("origin.git"), root.join("checkout"));
        std::fs::create_dir_all(&bare).unwrap();
        git(&bare, &["init", "--bare", "--initial-branch=main"]);
        git(&work, &["init", "--initial-branch=main"]);
        git(&work, &["remote", "add", "origin", bare.to_str().unwrap()]);
        std::fs::write(work.join("a.txt"), "one").unwrap();
        git(&work, &["add", "."]);
        git(&work, &["commit", "-m", "one"]);
        git(&work, &["push", "origin", "main"]);
        crate::station::source_reads::on_disk::stands_at(&work, &bare);
    }

    fn latest(state: &DaemonState, mission: &str) -> RunRecord {
        state.intake.latest_run(mission).unwrap().unwrap()
    }

    /// Waits until no probe of the Mission's run is running.
    async fn idle(state: &DaemonState, mission: &str) {
        let run = run_hold(state, mission).unwrap().id;
        tokio::time::timeout(Duration::from_secs(60), async {
            while is_probing(&run) {
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        })
        .await
        .expect("the probe ended");
    }

    async fn verifying(state: &DaemonState, mission: &str) {
        start_mission_by_id(state, mission).await;
        wait_for_verifying(state, mission).await;
        idle(state, mission).await;
    }

    /// Starts a Mission that has no Operation in `dir` and waits for it to be verifying.
    async fn verifying_free(state: &DaemonState, mission: &str, dir: &Path) {
        let _ = super::super::start_mission(
            axum::extract::State(state.clone()),
            axum::extract::Path(mission.to_owned()),
            axum::Json(super::super::StartMission {
                working_directory: Some(dir.to_string_lossy().into_owned()),
                initial_context: Vec::new(),
                environment: std::collections::BTreeMap::new(),
            }),
        )
        .await
        .unwrap_or_else(|error| panic!("start failed: {:?}", error.1.0.error));
        wait_for_verifying(state, mission).await;
        idle(state, mission).await;
    }

    /// Files `text` as the Run's report and reads the Mission's deliverables and claims again,
    /// as the Station does when it goes `verifying`.
    async fn reported(state: &DaemonState, mission: &str, text: &str) {
        let hold = run_hold(state, mission).unwrap();
        let report = FinalReport::new(
            hold.id.clone(),
            mission,
            text,
            state.clock.now() as f64,
            state.intake.limits().runs.final_report_bytes,
        );
        state
            .intake
            .file_final_report(&report, &state.station_id, hold.fence)
            .unwrap();
        begin(state, mission);
        idle(state, mission).await;
    }

    fn operation_desk(state: &DaemonState) -> DecisionDesk {
        DecisionDesk::new(
            state.clone(),
            "G".to_owned(),
            "chief".to_owned(),
            "k".to_owned(),
        )
    }

    fn m_desk(state: &DaemonState) -> DecisionDesk {
        DecisionDesk::for_m(state.clone(), "chief".to_owned(), "k-m".to_owned())
    }

    fn status_of(record: &RunRecord, from: Owed, wanted: &str) -> Status {
        findings(record)
            .into_iter()
            .find(|found| found.from == from && found.deliverable == wanted)
            .unwrap_or_else(|| panic!("no finding for {wanted}: {:?}", findings(record)))
            .status
    }

    fn stop(state: &DaemonState) {
        state
            .stopping
            .store(true, std::sync::atomic::Ordering::Release);
    }

    #[tokio::test]
    async fn a_run_that_goes_verifying_is_probed_with_no_one_asking() {
        let root = tempfile::tempdir().unwrap();
        let state = station(root.path(), "", "default");
        let mission = create(&state, "entry", Some("G"), Some("shipper"));
        verifying(&state, &mission).await;
        let record = latest(&state, &mission);
        assert_eq!(record.probe_requested, None, "nobody asked");
        let looked: Vec<_> = record
            .evidence
            .iter()
            .map(|look| look.deliverable.to_string())
            .collect();
        assert_eq!(looked, ["file:out.txt"], "{:?}", record.evidence);
        stop(&state);
    }

    #[tokio::test]
    async fn attended_does_not_probe_a_run_that_goes_verifying() {
        let root = tempfile::tempdir().unwrap();
        let state = station(root.path(), "", "attended");
        let mission = create(&state, "attended-entry", Some("G"), Some("shipper"));
        verifying(&state, &mission).await;
        assert!(latest(&state, &mission).evidence.is_empty());
        reported(&state, &mission, "Done.").await;
        assert!(latest(&state, &mission).evidence.is_empty());
        stop(&state);
    }

    #[tokio::test]
    async fn attended_derives_no_deliverables() {
        let root = tempfile::tempdir().unwrap();
        let state = station(root.path(), "", "attended");
        let mission = create(&state, "attended-derive", Some("G"), Some("shipper"));
        verifying(&state, &mission).await;
        reported(
            &state,
            &mission,
            "Merged `topic` into main. I wrote `docs/note.md`.",
        )
        .await;
        assert!(latest(&state, &mission).derived.is_empty());
        stop(&state);
    }

    #[tokio::test]
    async fn attended_reads_no_claims_from_the_report() {
        let root = tempfile::tempdir().unwrap();
        let state = station(root.path(), "", "attended");
        let mission = create(&state, "attended-claims", Some("G"), Some("shipper"));
        verifying(&state, &mission).await;
        reported(
            &state,
            &mission,
            "I pushed `somewhere`. Opened a pull request #12.",
        )
        .await;
        assert!(latest(&state, &mission).claimed.is_empty());
        assert!(
            state
                .intake
                .timeline_events("G")
                .unwrap()
                .iter()
                .all(|event| !event.action.starts_with("claim-")),
            "nothing is noted of a claim"
        );
        stop(&state);
    }

    #[tokio::test]
    async fn a_request_the_report_says_it_opened_is_noted_unknown_by_name_never_missing() {
        let root = tempfile::tempdir().unwrap();
        let state = station(root.path(), OPERATION_CHARGE, "default");
        let mission = create(&state, "request", Some("G"), Some("plain"));
        verifying(&state, &mission).await;
        reported(&state, &mission, "Opened a pull request #12.").await;
        let events = state.intake.timeline_events("G").unwrap();
        assert!(
            events.iter().any(|event| event.action == "claim-unknown"
                && event
                    .detail
                    .iter()
                    .any(|(_, said)| said.contains("#12") && said.contains("unknown"))),
            "{events:?}"
        );
        assert!(events.iter().all(|event| event.action != "claim-missing"));
        stop(&state);
    }

    #[test]
    fn the_profiles_accept_what_the_station_takes_up_by_itself() {
        for (profile, accepted) in [("default", true), ("open", true), ("attended", false)] {
            let layers = PolicyLayers::fresh()
                .unwrap()
                .with_record(PoliciesRecord {
                    using: profile.to_owned(),
                    ..PoliciesRecord::default()
                })
                .unwrap()
                .effective()
                .unwrap();
            for what in [
                "probe-on-entry",
                "derived-deliverables",
                "claims",
                "unowned",
            ] {
                assert_eq!(
                    layers.accepts_verification(what),
                    accepted,
                    "{profile} {what}"
                );
            }
        }
    }

    #[tokio::test]
    async fn a_claimed_branch_the_remote_lacks_is_missing_by_name_and_done_is_refused() {
        let root = tempfile::tempdir().unwrap();
        let state = station(root.path(), OPERATION_CHARGE, "default");
        let mission = create(&state, "ghost", Some("G"), Some("plain"));
        verifying(&state, &mission).await;
        remote(root.path());
        reported(&state, &mission, "Done. I pushed `ghost-branch` to origin.").await;
        let record = latest(&state, &mission);
        assert_eq!(
            record
                .claimed
                .iter()
                .map(ToString::to_string)
                .collect::<Vec<_>>(),
            ["branch:ghost-branch"]
        );
        assert_eq!(
            status_of(&record, Owed::Claimed, "branch:ghost-branch"),
            Status::Missing
        );
        let desk = operation_desk(&state);
        let refused = desk
            .decide(&mission, "done", "looks fine", None)
            .unwrap_err();
        assert!(refused.contains("ghost-branch"), "{refused}");
        // The timeline names the branch, with no one's word for it.
        let events = state.intake.timeline_events("G").unwrap();
        assert!(
            events.iter().any(|event| event.action == "claim-missing"
                && event
                    .detail
                    .iter()
                    .any(|(_, said)| said.contains("ghost-branch"))),
            "{events:?}"
        );
        // The charge redispatches it, naming the branch, with no person.
        desk.decide(
            &mission,
            "redispatch",
            "ghost-branch is not on the remote",
            Some("Push ghost-branch."),
        )
        .unwrap();
        super::super::verdicts::settle_held(&state);
        wait_for_state(&state, &mission, MissionState::Queued).await;
        stop(&state);
    }

    #[tokio::test]
    async fn a_claim_the_evidence_bears_out_lets_the_charge_decide_done() {
        let root = tempfile::tempdir().unwrap();
        let state = station(root.path(), OPERATION_CHARGE, "default");
        let mission = create(&state, "honest", Some("G"), Some("plain"));
        verifying(&state, &mission).await;
        remote(root.path());
        let work = root.path().join("checkout");
        git(&work, &["branch", "real-branch"]);
        git(&work, &["push", "origin", "real-branch"]);
        reported(&state, &mission, "I pushed `real-branch`.").await;
        assert_eq!(
            status_of(
                &latest(&state, &mission),
                Owed::Claimed,
                "branch:real-branch"
            ),
            Status::Found
        );
        operation_desk(&state)
            .decide(&mission, "done", "the branch is there", None)
            .unwrap();
        super::super::verdicts::settle_held(&state);
        wait_for_state(&state, &mission, MissionState::Done).await;
        stop(&state);
    }

    #[tokio::test]
    async fn a_probe_that_cannot_run_is_unknown_never_missing_and_is_asked_again() {
        let root = tempfile::tempdir().unwrap();
        let state = station(root.path(), OPERATION_CHARGE, "default");
        let mission = create(&state, "unreachable", Some("G"), Some("plain"));
        verifying(&state, &mission).await;
        remote(root.path());
        // The remote no longer answers.
        crate::station::source_reads::on_disk::stands_at(
            &root.path().join("checkout"),
            &root.path().join("gone.git"),
        );
        reported(&state, &mission, "I pushed `some-branch`.").await;
        let record = latest(&state, &mission);
        assert_eq!(
            status_of(&record, Owed::Claimed, "branch:some-branch"),
            Status::Unknown
        );
        // Nothing is noted as missing, and the claim does not hold a `done`.
        assert!(
            !state
                .intake
                .timeline_events("G")
                .unwrap()
                .iter()
                .any(|event| event.action == "claim-missing")
        );
        assert!(needs_retry(
            &record,
            record.evidence.last().unwrap().at + 120.0,
            60.0
        ));
        assert!(!needs_retry(
            &record,
            record.evidence.last().unwrap().at + 10.0,
            60.0
        ));
        operation_desk(&state)
            .decide(&mission, "done", "the work is in the report", None)
            .unwrap();
        stop(&state);
    }

    /// An Operation whose record names no repository: its declared branch is held as one nothing
    /// could read, naming the setting that is missing, and the Mission can still be settled.
    #[tokio::test]
    async fn a_branch_of_an_operation_with_no_repository_is_unprobed_saying_what_to_set_and_settles()
     {
        let root = tempfile::tempdir().unwrap();
        let state = station(root.path(), OPERATION_CHARGE, "default");
        let mission = create(&state, "no-repository", Some("G"), Some("brancher"));
        verifying(&state, &mission).await;
        reported(&state, &mission, "Done.").await;
        super::super::verification::probe_and_record(&state, &mission).unwrap();
        let found = latest(&state, &mission)
            .evidence
            .into_iter()
            .rfind(|found| found.deliverable.to_string() == "branch:topic")
            .expect("the branch was looked at");
        assert_eq!(found.result, ProbeResult::Unprobed);
        assert!(found.detail.contains("set its `repository`"), "{found:?}");
        let desk = operation_desk(&state);
        let held = desk
            .decide(&mission, "done", "looks fine", None)
            .unwrap_err();
        assert!(held.contains("branch:topic"), "{held}");
        // Nothing can ever read it here: the charge ends the Mission.
        desk.decide(&mission, "failed", "nothing can read the branch back", None)
            .unwrap();
        super::super::verdicts::settle_held(&state);
        wait_for_state(&state, &mission, MissionState::Failed).await;
        stop(&state);
    }

    #[tokio::test]
    async fn an_address_set_while_a_mission_is_verified_is_read_at_the_next_decision() {
        let root = tempfile::tempdir().unwrap();
        let state = station(root.path(), OPERATION_CHARGE, "default");
        let mission = create(&state, "address-later", Some("G"), Some("brancher"));
        verifying(&state, &mission).await;
        reported(&state, &mission, "Done.").await;
        let desk = operation_desk(&state);
        let held = desk
            .decide(&mission, "done", "looks fine", None)
            .unwrap_err();
        assert!(held.contains("branch:topic"), "{held}");
        // A person gives the Operation its address, where the branch is.
        remote(root.path());
        let work = root.path().join("checkout");
        git(&work, &["push", "origin", "main:refs/heads/topic"]);
        desk.decide(&mission, "done", "the branch is there", None)
            .unwrap();
        super::super::verdicts::settle_held(&state);
        wait_for_state(&state, &mission, MissionState::Done).await;
        stop(&state);
    }

    #[tokio::test]
    async fn the_things_a_mission_did_are_derived_apart_from_what_was_declared() {
        let root = tempfile::tempdir().unwrap();
        let state = station(root.path(), OPERATION_CHARGE, "default");
        let mission = create(&state, "derive", Some("G"), Some("shipper"));
        verifying(&state, &mission).await;
        reported(
            &state,
            &mission,
            "Merged `topic` into main. I wrote `docs/note.md` and `out.txt`.",
        )
        .await;
        let record = latest(&state, &mission);
        let words = |list: &[Deliverable]| list.iter().map(ToString::to_string).collect::<Vec<_>>();
        assert_eq!(words(&record.deliverables), ["file:out.txt"]);
        // `out.txt` is declared already, so it is not derived again.
        assert_eq!(
            words(&record.derived),
            ["commit_on:main", "file:docs/note.md"]
        );
        stop(&state);
    }

    #[tokio::test]
    async fn a_mission_with_no_operation_is_verified_by_m_and_settles_done_as_before_under_attended()
     {
        let root = tempfile::tempdir().unwrap();
        let state = station(root.path(), M_CHARGE, "default");
        let free = create(&state, "free", None, None);
        verifying_free(&state, &free, &root.path().join("checkout")).await;
        m_desk(&state)
            .decide(&free, "done", "nothing to check", None)
            .unwrap();
        super::super::verdicts::settle_held(&state);
        wait_for_state(&state, &free, MissionState::Done).await;
        stop(&state);
    }

    #[tokio::test]
    async fn attended_settles_a_mission_with_no_operation_done_as_before() {
        let attended = tempfile::tempdir().unwrap();
        let state = station(attended.path(), M_CHARGE, "attended");
        let free = create(&state, "free-attended", None, None);
        let _ = super::super::start_mission(
            axum::extract::State(state.clone()),
            axum::extract::Path(free.clone()),
            axum::Json(super::super::StartMission {
                working_directory: Some(
                    attended
                        .path()
                        .join("checkout")
                        .to_string_lossy()
                        .into_owned(),
                ),
                initial_context: Vec::new(),
                environment: std::collections::BTreeMap::new(),
            }),
        )
        .await
        .unwrap();
        wait_for_state(&state, &free, MissionState::Done).await;
        stop(&state);
    }

    #[tokio::test]
    async fn m_decides_an_operations_mission_only_while_its_charge_is_missing_or_cannot_be_started()
    {
        let both = format!("{OPERATION_CHARGE}{M_CHARGE}stuck_verifying_after = 0\n");
        let root = tempfile::tempdir().unwrap();
        let state = station(root.path(), &both, "default");
        let covered = create(&state, "covered", Some("G"), Some("plain"));
        verifying(&state, &covered).await;
        let refused = m_desk(&state)
            .decide(&covered, "done", "ok", None)
            .unwrap_err();
        assert!(refused.contains("covers this Mission"), "{refused}");
        stop(&state);

        // Its Agent cannot be started: M decides once the Mission has waited its time.
        let ghost = tempfile::tempdir().unwrap();
        let charges = "[charge.\"operation:G\"]\nagent = \"ghost\"\nwake_every = \"none\"\n[charge.m]\nagent = \"chief\"\nwake_every = \"none\"\nstuck_verifying_after = 600\n";
        let state = station(ghost.path(), charges, "default");
        let orphan = create(&state, "orphan", Some("G"), Some("plain"));
        verifying(&state, &orphan).await;
        let early = m_desk(&state)
            .decide(&orphan, "done", "ok", None)
            .unwrap_err();
        assert!(early.contains("stuck_verifying_after"), "{early}");
        stop(&state);

        let waited = tempfile::tempdir().unwrap();
        let charges = "[charge.\"operation:G\"]\nagent = \"ghost\"\nwake_every = \"none\"\n[charge.m]\nagent = \"chief\"\nwake_every = \"none\"\nstuck_verifying_after = 0\n";
        let state = station(waited.path(), charges, "default");
        let orphan = create(&state, "orphan-waited", Some("G"), Some("plain"));
        verifying(&state, &orphan).await;
        m_desk(&state)
            .decide(&orphan, "done", "its charge cannot run", None)
            .unwrap();
        let by = latest(&state, &orphan).verdict.unwrap().by;
        assert_eq!(by, "charge:m");
        stop(&state);
    }

    #[tokio::test]
    async fn attended_leaves_m_unrestricted_over_a_covered_operation_mission() {
        let both = format!("{OPERATION_CHARGE}{M_CHARGE}stuck_verifying_after = 0\n");
        let attended = tempfile::tempdir().unwrap();
        let state = station(attended.path(), &both, "attended");
        let covered = create(&state, "covered-attended", Some("G"), Some("plain"));
        verifying(&state, &covered).await;
        m_desk(&state).decide(&covered, "done", "ok", None).unwrap();
        stop(&state);
    }

    #[tokio::test]
    async fn two_deciders_at_once_give_one_decision() {
        let charges = "[charge.\"operation:G\"]\nagent = \"chief\"\nwake_every = \"none\"\n[charge.m]\nagent = \"chief\"\nwake_every = \"none\"\nstuck_verifying_after = 0\n";
        let root = tempfile::tempdir().unwrap();
        let state = station(root.path(), charges, "attended");
        let mission = create(&state, "race", Some("G"), Some("plain"));
        verifying(&state, &mission).await;
        let (a, b) = (operation_desk(&state), m_desk(&state));
        let (one, two) = (mission.clone(), mission.clone());
        let first = std::thread::spawn(move || a.decide(&one, "done", "by the Operation", None));
        let second = std::thread::spawn(move || b.decide(&two, "failed", "by M", None));
        let answers = [first.join().unwrap(), second.join().unwrap()];
        assert_eq!(
            answers.iter().filter(|answer| answer.is_ok()).count(),
            1,
            "{answers:?}"
        );
        let by = latest(&state, &mission).verdict.unwrap().by;
        assert!(by == "charge:operation:G" || by == "charge:m", "{by}");
        stop(&state);
    }

    #[tokio::test]
    async fn a_mission_sent_back_for_a_claim_goes_up_to_m_and_then_to_a_person_not_round_for_ever()
    {
        let charges = "[charge.\"operation:G\"]\nagent = \"chief\"\nwake_every = \"none\"\nmax_redispatches = 1\n[charge.m]\nagent = \"chief\"\nwake_every = \"none\"\nmax_redispatches = 1\n";
        let root = tempfile::tempdir().unwrap();
        let state = station(root.path(), charges, "default");
        let mission = create(&state, "loop", Some("G"), Some("plain"));
        verifying(&state, &mission).await;

        // The Operation's charge redispatches once, and the next run is verifying again.
        operation_desk(&state)
            .decide(
                &mission,
                "redispatch",
                "ghost is missing",
                Some("Push ghost."),
            )
            .unwrap();
        super::super::verdicts::settle_held(&state);
        wait_for_state(&state, &mission, MissionState::Queued).await;
        super::super::schedule_queued_once(&state).await;
        wait_for_verifying(&state, &mission).await;
        assert_eq!(latest(&state, &mission).number, 2);

        // The second is refused: it has gone to M, which may now decide it.
        let gone = operation_desk(&state)
            .decide(
                &mission,
                "redispatch",
                "ghost is still missing",
                Some("Push."),
            )
            .unwrap_err();
        assert!(gone.contains("gone to M's charge"), "{gone}");
        m_desk(&state)
            .decide(
                &mission,
                "redispatch",
                "ghost is still missing",
                Some("Push ghost."),
            )
            .unwrap();
        super::super::verdicts::settle_held(&state);
        wait_for_state(&state, &mission, MissionState::Queued).await;
        super::super::schedule_queued_once(&state).await;
        wait_for_verifying(&state, &mission).await;
        assert_eq!(latest(&state, &mission).number, 3);

        // Run 3: the Operation's charge sends it to M again, and M, past its own limit, to a person.
        assert!(
            operation_desk(&state)
                .decide(&mission, "redispatch", "again", Some("Push."))
                .is_err()
        );
        let up = m_desk(&state)
            .decide(&mission, "redispatch", "again", Some("Push."))
            .unwrap_err();
        assert!(up.contains("gone to a person"), "{up}");
        for desk in [operation_desk(&state), m_desk(&state)] {
            let waits = desk.decide(&mission, "done", "ok", None).unwrap_err();
            assert!(waits.contains("a person"), "{waits}");
        }
        assert_eq!(
            state
                .intake
                .reports(&crate::directorates::registry::reports::ReportFilter::all())
                .unwrap()
                .iter()
                .filter(|report| report.kind == "verification-limit")
                .count(),
            1
        );
        stop(&state);
    }

    #[tokio::test]
    async fn claims_past_the_setting_are_not_read_and_the_timeline_says_how_many() {
        let root = tempfile::tempdir().unwrap();
        let mut state = station(root.path(), OPERATION_CHARGE, "default");
        let mut limits = state.station.limits().clone();
        limits.probes.claims = crate::Limit::at(1);
        state.station = state.station.clone().into_builder().limits(limits).build();
        let mission = create(&state, "many", Some("G"), Some("plain"));
        verifying(&state, &mission).await;
        remote(root.path());
        let long = format!("http://example.test/{}", "a".repeat(400));
        reported(
            &state,
            &mission,
            &format!(
                "I pushed `branch-a`.\nI pushed `branch-b`.\nI pushed `branch-c`.\n\
                 Opened a pull request {long} today."
            ),
        )
        .await;
        assert_eq!(latest(&state, &mission).claimed.len(), 1);
        let noted: Vec<String> = state
            .intake
            .timeline_events("G")
            .unwrap()
            .iter()
            .filter(|event| event.action == "claim-unknown")
            .flat_map(|event| event.detail.iter().map(|(_, said)| said.clone()))
            .collect();
        assert!(
            noted
                .iter()
                .any(|said| said.contains("2 more claims of the report were not read")),
            "{noted:?}"
        );
        // A name longer than an event's text is noted all the same, and marked.
        assert!(
            noted
                .iter()
                .any(|said| said.contains("http://example.test/aaa") && said.ends_with('…')),
            "{noted:?}"
        );
        stop(&state);
    }

    #[tokio::test]
    async fn a_decisions_long_reason_reaches_the_timeline_and_is_marked() {
        let root = tempfile::tempdir().unwrap();
        let state = station(root.path(), OPERATION_CHARGE, "default");
        let mission = create(&state, "wordy", Some("G"), Some("plain"));
        verifying(&state, &mission).await;
        let reason = format!("nothing was written {}", "and more ".repeat(60));
        operation_desk(&state)
            .decide(&mission, "failed", &reason, None)
            .unwrap();
        let events = state.intake.timeline_events("G").unwrap();
        assert!(
            events
                .iter()
                .any(|event| event.detail.iter().any(|(_, said)| said
                    .starts_with("nothing was written")
                    && said.ends_with('…'))),
            "{events:?}"
        );
        stop(&state);
    }
}
