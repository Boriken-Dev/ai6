//! Preflight at dispatch: a Source instance that asks, before a brief is placed, whether its
//! change is already on the branch.

use std::collections::BTreeMap;
use std::fs;
use std::path::Path as FsPath;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use coqui_acp_api::{Spend, UsageReport};
use coqui_acp_provider::{AgentEvent, AgentSession};

use super::super::review::testing::{HELD, REPORTED, ScriptRun, event, fresh};
use super::super::tests::test_state;
use super::super::{
    DaemonState, publish_station_check_in, review, schedule_intake_once, schedule_queued_once,
    schedule_recovered_once,
};
use super::*;
use crate::directorates::m::mission::MissionStore;
use crate::directorates::m::vetting::FindingKind;
use crate::directorates::q::terminal::AgentTerminal;
use crate::directorates::registry::outcome::MissionOutcome;
use crate::directorates::registry::reviews::ReviewStatus;
use crate::directorates::registry::sources::{IntakeRoles, SourceItem};
use crate::directorates::registry::tracker::{
    IssueSpec, PostedComment, ReplyBatch, ReplyPoll, Tracker, TrackerCapabilities, TrackerIssue,
    TrackerLink, TrackerPost, TrackerUpdate,
};
use crate::directorates::section_00::agent::{
    AgentHandler, AgentHandlerOffers, AgentResume, AgentStart, READ_CLEARANCE,
};
use crate::guatiao::library::{Object, ProviderError};
use crate::guatiao::{Provider, Status};
use crate::{LANDING_COMMIT, LANDING_MERGED_PULL};

/// Each start of a deciding Agent, as the handler was asked for it.
static STARTS: Mutex<Vec<AgentStart>> = Mutex::new(Vec::new());
/// Each resume of a deciding Agent, as the handler was asked for it.
static RESUMES: Mutex<Vec<AgentResume>> = Mutex::new(Vec::new());

fn spent(input: u64, output: u64) -> AgentEvent {
    let mut spend = Spend::new("spend");
    spend.input = input;
    spend.output = output;
    let mut report = UsageReport::new();
    report.spend = Some(spend);
    AgentEvent {
        kind: "text".to_owned(),
        text: None,
        data: None,
        limit: None,
        tools: Vec::new(),
        report: Some(report),
    }
}

/// An Agent that looks, ends its turn, and works when it is sent the brief. A word of its prompt
/// in [`HELD`] holds its turn open, as a real harness is held by a tool call; `SPEND` in the
/// prompt makes it report 16 tokens before it ends.
#[derive(Default, Provider)]
#[provider(AgentHandler, id = "mock-decider", name = "Mock Decider", crate = crate::guatiao)]
pub(in crate::station::server) struct MockDeciderHandler;

impl AgentHandler for MockDeciderHandler {
    fn read_only_refusal(&self) -> Result<Option<String>, ProviderError> {
        Ok(None)
    }

    fn start(
        &self,
        request: AgentStart,
        _terminal: Object<dyn AgentTerminal>,
    ) -> Result<Object<dyn AgentSession>, ProviderError> {
        STARTS.lock().unwrap().push(request.clone());
        let mut events = vec![event("text", Some("looking".to_owned()))];
        if request.prompt.contains("SPEND") {
            events.push(spent(8, 8));
        }
        events.push(event("completed", Some("I looked".to_owned())));
        let mut run = ScriptRun::new(fresh("decider")?, false, events);
        run.hold = HELD
            .lock()
            .unwrap()
            .iter()
            .find(|word| request.prompt.contains(word.as_str()))
            .cloned();
        Ok(run.into_object())
    }

    fn resume(
        &self,
        request: AgentResume,
        _terminal: Object<dyn AgentTerminal>,
    ) -> Result<Object<dyn AgentSession>, ProviderError> {
        if !REPORTED.lock().unwrap().contains(request.run_id.as_str()) {
            return Err(ProviderError::new(
                Status::GUATIAO_ERR_INTERNAL,
                "no conversation found with that Run ID",
            ));
        }
        RESUMES.lock().unwrap().push(request.clone());
        Ok(ScriptRun::new(
            request.run_id,
            true,
            vec![event("completed", Some("worked on it".to_owned()))],
        )
        .into_object())
    }
}

impl AgentHandlerOffers for MockDeciderHandler {}

/// A tracker that answers [`Tracker::landed`] as it was told and remembers what it was asked.
struct Scripted {
    answer: Result<LandedAnswer, String>,
    asked: Mutex<Vec<LandedRequest>>,
}

impl Scripted {
    fn answering(answer: Result<LandedAnswer, String>) -> Arc<Self> {
        Arc::new(Self {
            answer,
            asked: Mutex::new(Vec::new()),
        })
    }

    fn merged() -> Arc<Self> {
        Self::answering(Ok(LandedAnswer {
            landings: vec![Landing {
                proof: LANDING_MERGED_PULL.to_owned(),
                reference: "o/r#9".to_owned(),
                url: Some("https://example.invalid/o/r/pull/9".to_owned()),
                detail: "pull request 9 was merged into main".to_owned(),
            }],
            unchecked: Vec::new(),
        }))
    }

    fn times_asked(&self) -> usize {
        self.asked.lock().unwrap().len()
    }
}

fn unsupported<T>() -> Result<T, ProviderError> {
    Err(ProviderError::new(
        Status::GUATIAO_ERR_UNSUPPORTED,
        "not for this test",
    ))
}

impl Tracker for Scripted {
    fn capabilities(&self, _: Option<String>) -> Result<TrackerCapabilities, ProviderError> {
        unsupported()
    }
    fn issue(&self, _: String) -> Result<TrackerIssue, ProviderError> {
        unsupported()
    }
    fn replies(&self, _: ReplyPoll) -> Result<ReplyBatch, ProviderError> {
        unsupported()
    }
    fn post(&self, _: TrackerPost) -> Result<PostedComment, ProviderError> {
        unsupported()
    }
    fn update(&self, _: TrackerUpdate) -> Result<(), ProviderError> {
        unsupported()
    }
    fn create(&self, _: IssueSpec) -> Result<TrackerIssue, ProviderError> {
        unsupported()
    }
    fn link(&self, _: TrackerLink) -> Result<(), ProviderError> {
        unsupported()
    }
    fn landed(&self, request: LandedRequest) -> Result<LandedAnswer, ProviderError> {
        self.asked.lock().unwrap().push(request);
        self.answer
            .clone()
            .map_err(|why| ProviderError::new(Status::GUATIAO_ERR_INTERNAL, &why))
    }
}

fn stand_in(provider: &str, tracker: &Arc<Scripted>) {
    let tracker: Arc<dyn Tracker> = tracker.clone();
    STAND_INS
        .lock()
        .unwrap()
        .insert(provider.to_owned(), tracker);
}

const AGENTS: &str = "[agent.007]\nhandler = \"mock-decider\"\nmodel = \"decider\"\n\
                      [agent.r1]\nhandler = \"mock-reviewer\"\nmodel = \"pass\"\n";

/// The Operation's Source instance `gh`, served by the stand-in `provider`, with `keys` of its
/// `preflight`, and `more` after it.
fn operation(provider: &str, keys: &str, more: &str) -> String {
    format!(
        "[operation.G.sources.gh]\nprovider = {provider:?}\ntarget = \"o/r\"\n\
         preflight = {{ {keys} }}\n[operation.G.vetting]\nenabled = false\n{more}"
    )
}

const OUTPUT_REVIEW: &str = "[operation.G.review]\noutput = \"one\"\n";

fn station(root: &FsPath, operation: &str) -> DaemonState {
    station_with(root, operation, AGENTS)
}

fn station_with(root: &FsPath, operation: &str, agents: &str) -> DaemonState {
    fs::write(
        root.join("reviews.toml"),
        "[review.one]\npanel = [{ agent = \"r1\" }]\n",
    )
    .unwrap();
    let mut state = test_state(root, operation, agents);
    state.missions = Arc::new(Mutex::new(
        MissionStore::open(root.join("missions.json")).unwrap(),
    ));
    publish_station_check_in(&state);
    state
}

/// Files the brief a Source makes of issue `o/r#3`, whose body carries `body`; its key.
fn ingest(state: &DaemonState, body: &str) -> String {
    let item = SourceItem {
        id: "o/r#3".to_owned(),
        title: "Add the widget".to_owned(),
        body: body.to_owned(),
        url: Some("https://example.invalid/o/r/issues/3".to_owned()),
        labels: Vec::new(),
        author: Some("reporter".to_owned()),
        updated: "2026-12-01T10:00:00Z".to_owned(),
        code: Some("3".to_owned()),
        code_tag: Some("gh".to_owned()),
        event: None,
    };
    state
        .intake
        .ingest_source_item_as("G", "gh", &item, "test", IntakeRoles::new(None, None))
        .unwrap();
    let queued = state.intake.list_new().unwrap();
    assert_eq!(queued.len(), 1, "one brief was queued");
    queued[0].key()
}

async fn tick(state: &DaemonState) {
    let worker = state.clone();
    let _ = tokio::task::spawn_blocking(move || schedule_intake_once(&worker)).await;
    review::advance(state).await;
    super::advance(state).await;
    schedule_recovered_once(state).await;
    schedule_queued_once(state).await;
}

async fn until(state: &DaemonState, what: &str, reached: impl Fn(&DaemonState) -> bool) {
    let deadline = Instant::now() + Duration::from_secs(60);
    while Instant::now() < deadline {
        if reached(state) {
            return;
        }
        tick(state).await;
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    panic!(
        "never reached: {what}; {:#?}",
        state.missions.lock().unwrap().list()
    );
}

fn mission(state: &DaemonState, id: &str) -> Option<Mission> {
    state.missions.lock().unwrap().get(id).cloned()
}

fn started(id: &str) -> Vec<AgentStart> {
    STARTS
        .lock()
        .unwrap()
        .iter()
        .filter(|start| start.mission_id.as_str() == id)
        .cloned()
        .collect()
}

fn resumed(id: &str) -> Vec<AgentResume> {
    RESUMES
        .lock()
        .unwrap()
        .iter()
        .filter(|resume| resume.mission_id.as_str() == id)
        .cloned()
        .collect()
}

fn events_of(state: &DaemonState, id: &str, action: &str) -> Vec<TimelineEvent> {
    state
        .intake
        .timeline_events("G")
        .unwrap()
        .into_iter()
        .filter(|found| {
            found.kind == PREFLIGHT_EVENT
                && found.action == action
                && found.mission.as_deref() == Some(id)
        })
        .collect()
}

fn audited(state: &DaemonState, action: &str, id: &str) -> usize {
    state
        .intake
        .audit_records()
        .unwrap()
        .iter()
        .filter(|record| record.action == action && record.target == id)
        .count()
}

fn outcome_of(state: &DaemonState, key: &str) -> Option<MissionOutcome> {
    state
        .intake
        .filed_brief(key)
        .unwrap()
        .and_then(|filed| filed.outcome)
}

/// Rounds until the Mission, its Run ended done, is verifying; then a person's confirmation as
/// the gateway records it, and rounds until the Station has settled it done.
async fn confirm(state: &DaemonState, id: &str) {
    until(state, "verifying", |state| {
        mission(state, id).is_some_and(|mission| {
            mission.state == crate::directorates::m::mission::MissionState::Verifying
        }) && state
            .intake
            .latest_run(id)
            .unwrap()
            .and_then(|record| record.result)
            .is_some_and(|result| {
                result.state == crate::directorates::m::mission::MissionState::Verifying
            })
    })
    .await;
    let confirmed = crate::directorates::registry::runs::MissionVerdict::new(
        crate::directorates::registry::runs::OutcomeVerdict::Confirmed,
        "person-test",
        state.clock.now() as f64,
        Some("checked".to_owned()),
    );
    state.intake.record_verdict("G", id, &confirmed).unwrap();
    until(state, "done", |state| {
        super::super::verdicts::settle_held(state);
        mission(state, id).is_some_and(|mission| {
            mission.state == crate::directorates::m::mission::MissionState::Done
        })
    })
    .await;
    until(state, "its brief is filed", |state| {
        state
            .intake
            .filed_brief(id)
            .unwrap()
            .is_some_and(|filed| filed.state == crate::BriefState::Done)
    })
    .await;
}

fn stop(state: &DaemonState) {
    state
        .stopping
        .store(true, std::sync::atomic::Ordering::Release);
}

// The cheap check.

#[tokio::test]
async fn a_merged_linked_pull_settles_the_brief_at_once_when_the_instance_skips_verification() {
    let tracker = Scripted::merged();
    stand_in("tracker-merged", &tracker);
    let root = tempfile::tempdir().unwrap();
    let state = station(
        root.path(),
        &operation(
            "tracker-merged",
            "check = true, settle_unverified = true",
            "",
        ),
    );
    let key = ingest(&state, "It needs a widget");
    until(&state, "the brief is settled", |state| {
        state
            .intake
            .filed_brief(&key)
            .unwrap()
            .is_some_and(|filed| filed.state == crate::BriefState::Done)
    })
    .await;

    let Some(MissionOutcome::AlreadyImplemented(settled)) = outcome_of(&state, &key) else {
        panic!(
            "settled as already implemented: {:?}",
            outcome_of(&state, &key)
        );
    };
    assert_eq!(settled.by, SettledBy::Tracker);
    assert_eq!(settled.proofs.len(), 1);
    assert_eq!(settled.proofs[0].kind, LANDING_MERGED_PULL);
    assert_eq!(settled.proofs[0].reference, "o/r#9");
    assert!(settled.reason.contains("already on"), "{}", settled.reason);
    assert!(settled.run_ids.is_empty(), "no Run");
    assert!(mission(&state, &key).is_none(), "no Mission was made");
    assert!(started(&key).is_empty(), "no harness started");
    assert_eq!(tracker.times_asked(), 1, "asked once, whatever the rounds");
    let asked = tracker.asked.lock().unwrap()[0].clone();
    assert_eq!(asked.item, "o/r#3");

    let on_the_timeline = events_of(&state, &key, "settled");
    assert_eq!(on_the_timeline.len(), 1);
    assert!(
        format!("{:?}", on_the_timeline[0].detail).contains("merged_pull: o/r#9"),
        "{:?}",
        on_the_timeline[0].detail
    );
    assert_eq!(audited(&state, "mission.already_implemented", &key), 1);
    let facts = crate::directorates::m::policies::facts::StationFacts::of(
        &state.roster,
        None,
        None,
        None,
        false,
    );
    assert_eq!(facts.operations.sources_settle_unverified, ["G.gh"]);
    let findings = crate::directorates::m::policies::EffectivePolicy::shipped_default()
        .judge_facts(&facts)
        .unwrap();
    assert!(
        findings
            .found
            .iter()
            .any(|f| f.key == "operations.sources_settle_unverified"),
        "{:?}",
        findings.places()
    );
    stop(&state);
}

/// Files the brief of a tracker that proves the work done, on an instance that verifies, and
/// rounds until it is held for a person.
async fn held_for_verification(
    provider: &str,
) -> (tempfile::TempDir, DaemonState, String, Arc<Scripted>) {
    let tracker = Scripted::merged();
    stand_in(provider, &tracker);
    let root = tempfile::tempdir().unwrap();
    let state = station(root.path(), &operation(provider, "check = true", ""));
    let key = ingest(&state, "It needs a widget");
    until(&state, "the brief is held", |state| {
        !state.intake.held_briefs("G", 10).unwrap().is_empty()
    })
    .await;
    (root, state, key, tracker)
}

#[tokio::test]
async fn a_tracker_settle_waits_for_a_persons_verification() {
    let (_root, state, key, tracker) = held_for_verification("tracker-verified").await;
    let held = state.intake.held_briefs("G", 10).unwrap();
    assert_eq!(held.len(), 1);
    assert_eq!(held[0].brief.key(), key);
    let finding = &held[0].vetting.findings[0];
    assert_eq!(finding.kind, FindingKind::Landed);
    assert!(
        finding.detail.contains("already implemented")
            && finding.detail.contains("by tracker")
            && finding.detail.contains("merged_pull: o/r#9"),
        "{}",
        finding.detail
    );
    // Nothing is settled, started or made until the person decides.
    for _ in 0..5 {
        tick(&state).await;
    }
    assert!(outcome_of(&state, &key).is_none());
    assert!(mission(&state, &key).is_none());
    assert!(started(&key).is_empty());
    assert_eq!(tracker.times_asked(), 1);
    assert_eq!(events_of(&state, &key, "held").len(), 1);
    assert!(events_of(&state, &key, "settled").is_empty());
    stop(&state);
}

#[tokio::test]
async fn a_person_confirming_it_settles_the_brief_as_already_implemented() {
    let (_root, state, key, _) = held_for_verification("tracker-confirmed").await;
    let finding = state.intake.held_briefs("G", 10).unwrap()[0]
        .vetting
        .findings[0]
        .clone();
    // What the gateway files for a person's confirmation.
    let outcome = MissionOutcome::AlreadyImplemented(crate::AlreadyImplemented {
        mission_id: key.clone(),
        branch: String::new(),
        by: SettledBy::Tracker,
        reason: format!("{}; confirmed by person-test", finding.detail),
        proofs: Vec::new(),
        evidence: None,
        agent: None,
        run_ids: Vec::new(),
        station: None,
    });
    state
        .intake
        .settle_held("G", &key, "person-test", &outcome)
        .unwrap();
    let filed = state.intake.filed_brief(&key).unwrap().unwrap();
    assert_eq!(filed.state, crate::BriefState::Done);
    assert!(matches!(
        filed.outcome,
        Some(MissionOutcome::AlreadyImplemented(_))
    ));
    for _ in 0..5 {
        tick(&state).await;
    }
    assert!(mission(&state, &key).is_none());
    assert!(started(&key).is_empty(), "nothing ran");
    // Confirming again answers the same, and a different outcome is refused.
    state
        .intake
        .settle_held("G", &key, "person-test", &outcome)
        .unwrap();
    assert!(
        state
            .intake
            .settle_held("G", &key, "person-test", &MissionOutcome::bare(true))
            .is_err()
    );
    stop(&state);
}

#[tokio::test]
async fn a_person_rejecting_it_places_the_brief_as_any_is() {
    let (_root, state, key, tracker) = held_for_verification("tracker-rejected").await;
    state
        .intake
        .release_held("G", &key, "person-test", state.clock.now() as f64)
        .unwrap();
    until(&state, "the brief is dispatched", |_| {
        !started(&key).is_empty()
    })
    .await;
    assert!(mission(&state, &key).is_some());
    assert!(state.intake.held_briefs("G", 10).unwrap().is_empty());
    assert!(outcome_of(&state, &key).is_none(), "not settled");
    assert_eq!(tracker.times_asked(), 1, "not asked again");
    stop(&state);
}

#[tokio::test]
async fn a_review_a_role_chosen_at_placement_carries_keeps_the_tracker_from_settling() {
    let tracker = Scripted::merged();
    stand_in("tracker-roles", &tracker);
    let root = tempfile::tempdir().unwrap();
    // The brief names no role and the Operation has no review; one role the roster has does.
    let agents = format!(
        "{AGENTS}[role.reviewed]\npurpose = \"Work.\"\npolicy = \"Work.\"\nreview = {{ output = \"one\" }}\n"
    );
    let state = station_with(
        root.path(),
        &operation("tracker-roles", "check = true", ""),
        &agents,
    );
    let key = ingest(&state, "It needs a widget");
    until(&state, "the brief is dispatched", |_| {
        !started(&key).is_empty()
    })
    .await;
    assert_eq!(tracker.times_asked(), 0, "nothing for the proof to settle");
    assert_eq!(events_of(&state, &key, "kept").len(), 1);
    assert!(state.intake.held_briefs("G", 10).unwrap().is_empty());
    assert!(outcome_of(&state, &key).is_none());
    stop(&state);
}

#[tokio::test]
async fn a_tracker_that_cannot_say_or_found_nothing_lets_the_brief_go_on() {
    let cannot = Scripted::answering(Ok(LandedAnswer {
        landings: Vec::new(),
        unchecked: vec!["pulls".to_owned()],
    }));
    let nothing = Scripted::answering(Ok(LandedAnswer::default()));
    let broken = Scripted::answering(Err("the tracker is down".to_owned()));
    for (provider, tracker, word) in [
        ("tracker-cannot", cannot, "unknown"),
        ("tracker-nothing", nothing, "checked"),
        ("tracker-broken", broken, "unknown"),
    ] {
        stand_in(provider, &tracker);
        let root = tempfile::tempdir().unwrap();
        let state = station(root.path(), &operation(provider, "check = true", ""));
        let key = ingest(&state, "It needs a widget");
        until(&state, "the brief is dispatched", |state| {
            !started(&key).is_empty() && mission(state, &key).is_some()
        })
        .await;
        assert_eq!(started(&key).len(), 1, "{provider}: dispatched once");
        assert!(
            started(&key)[0].prompt.contains("It needs a widget"),
            "{provider}: the real brief, not a question"
        );
        assert_eq!(tracker.times_asked(), 1, "{provider}: remembered");
        assert_eq!(events_of(&state, &key, word).len(), 1, "{provider}");
        assert!(events_of(&state, &key, "settled").is_empty(), "{provider}");
        assert!(
            outcome_of(&state, &key).is_none(),
            "{provider}: still its Mission's to finish"
        );
        stop(&state);
    }
}

#[tokio::test]
async fn a_tracker_is_not_asked_unless_the_instance_says() {
    let tracker = Scripted::merged();
    stand_in("tracker-off", &tracker);
    let root = tempfile::tempdir().unwrap();
    let state = station(root.path(), &operation("tracker-off", "", ""));
    let key = ingest(&state, "It needs a widget");
    until(&state, "the brief is dispatched", |_| {
        !started(&key).is_empty()
    })
    .await;
    assert_eq!(tracker.times_asked(), 0);
    assert!(events_of(&state, &key, "settled").is_empty());
    stop(&state);
}

#[tokio::test]
async fn a_review_that_applies_is_never_skipped_by_the_trackers_proof() {
    let tracker = Scripted::merged();
    stand_in("tracker-reviewed", &tracker);
    let root = tempfile::tempdir().unwrap();
    let state = station(
        root.path(),
        &operation("tracker-reviewed", "check = true", OUTPUT_REVIEW),
    );
    let key = ingest(&state, "It needs a widget");
    until(&state, "the brief is dispatched", |_| {
        !started(&key).is_empty()
    })
    .await;
    assert_eq!(tracker.times_asked(), 0, "nothing for the proof to settle");
    assert_eq!(events_of(&state, &key, "kept").len(), 1);
    assert!(events_of(&state, &key, "settled").is_empty());
    assert_eq!(audited(&state, "mission.already_implemented", &key), 0);
    stop(&state);
}

// The deciding turn.

const DECIDING: &str = "check = false, decide = true";

#[tokio::test]
async fn the_deciding_turn_asks_one_narrow_question_holding_only_what_reads() {
    HELD.lock().unwrap().insert("HOLD-ASKS".to_owned());
    let root = tempfile::tempdir().unwrap();
    let state = station(root.path(), &operation("tracker-none", DECIDING, ""));
    let key = ingest(&state, "It needs a widget HOLD-ASKS");
    until(&state, "the question is asked", |_| {
        !started(&key).is_empty()
    })
    .await;
    let start = started(&key).remove(0);
    assert_eq!(start.clearance, READ_CLEARANCE);
    assert!(!start.project_settings && !start.project_mcp);
    assert!(start.prompt.contains("landed_verdict"), "{}", start.prompt);
    assert!(
        start.prompt.contains("already on"),
        "a question about the branch: {}",
        start.prompt
    );
    assert!(
        start.prompt.contains("<ai6-data>"),
        "the issue is data: {}",
        start.prompt
    );
    assert!(start.initial_context.iter().any(|text| text == CONTEXT));
    let asked = mission(&state, &key).unwrap();
    assert!(in_deciding_stage(&asked));
    assert_eq!(
        asked.deciding.as_ref().unwrap().secs,
        300,
        "bounded by default"
    );
    HELD.lock().unwrap().remove("HOLD-ASKS");
    stop(&state);
}

#[tokio::test]
async fn a_done_answer_settles_the_brief_with_the_evidence_and_sends_no_work() {
    HELD.lock().unwrap().insert("HOLD-DONE".to_owned());
    let root = tempfile::tempdir().unwrap();
    let state = station(root.path(), &operation("tracker-none", DECIDING, ""));
    let key = ingest(&state, "It needs a widget HOLD-DONE");
    until(&state, "the question is asked", |_| {
        !started(&key).is_empty()
    })
    .await;
    let desk = Desk::new(state.clone(), key.clone());
    assert!(
        desk.answer(Verdict::Done, "  ").contains("Say what shows"),
        "a done with no evidence is not taken"
    );
    assert!(
        desk.answer(Verdict::Done, "commit 1234567 adds the widget")
            .contains("kept")
    );
    HELD.lock().unwrap().remove("HOLD-DONE");
    confirm(&state, &key).await;

    let Some(MissionOutcome::AlreadyImplemented(settled)) = outcome_of(&state, &key) else {
        panic!("already implemented: {:?}", outcome_of(&state, &key));
    };
    assert_eq!(settled.by, SettledBy::Agent);
    assert_eq!(settled.agent.as_deref(), Some("007"));
    assert!(
        settled
            .evidence
            .as_deref()
            .unwrap()
            .contains("commit 1234567"),
        "{:?}",
        settled.evidence
    );
    assert_eq!(settled.run_ids.len(), 1, "the one Run that looked");
    assert!(resumed(&key).is_empty(), "the brief was never sent");
    assert_eq!(started(&key).len(), 1);
    let on_the_timeline = events_of(&state, &key, "settled");
    assert_eq!(on_the_timeline.len(), 1);
    assert!(
        format!("{:?}", on_the_timeline[0].detail).contains("commit 1234567"),
        "the timeline shows the evidence"
    );
    assert_eq!(audited(&state, "mission.already_implemented", &key), 1);
    assert_eq!(events_of(&state, &key, "answered").len(), 1);
    stop(&state);
}

#[tokio::test]
async fn a_not_done_answer_goes_on_with_the_real_brief_in_the_same_run() {
    HELD.lock().unwrap().insert("HOLD-NOT".to_owned());
    let root = tempfile::tempdir().unwrap();
    let state = station(root.path(), &operation("tracker-none", DECIDING, ""));
    let key = ingest(&state, "It needs a widget HOLD-NOT");
    until(&state, "the question is asked", |_| {
        !started(&key).is_empty()
    })
    .await;
    let desk = Desk::new(state.clone(), key.clone());
    desk.answer(Verdict::NotDone, "nothing of it is on main");
    HELD.lock().unwrap().remove("HOLD-NOT");
    until(&state, "the brief is sent", |_| !resumed(&key).is_empty()).await;

    let sent = resumed(&key).remove(0);
    assert_ne!(
        sent.clearance, READ_CLEARANCE,
        "with the Mission's own tools"
    );
    let message = sent.message.clone().unwrap();
    assert!(
        message.contains("It needs a widget"),
        "the real brief: {message}"
    );
    assert!(
        message.contains(HAND_OFF.split('.').next().unwrap()),
        "{message}"
    );
    assert!(
        !sent.initial_context.iter().any(|text| text == CONTEXT),
        "the question is over"
    );
    assert_eq!(
        Some(&sent.run_id),
        mission(&state, &key).unwrap().run_ids.first(),
        "the same Run, as its stream reported it"
    );
    assert!(mission(&state, &key).unwrap().deciding.is_none());
    assert_eq!(started(&key).len(), 1, "one start, then a resume");
    assert_eq!(events_of(&state, &key, "continued").len(), 1);

    // The Mission then ends as any does: nothing says it was already implemented.
    confirm(&state, &key).await;
    assert!(matches!(
        outcome_of(&state, &key),
        Some(MissionOutcome::Done(_))
    ));
    assert!(events_of(&state, &key, "settled").is_empty());
    stop(&state);
}

#[tokio::test]
async fn an_agent_that_gives_no_answer_goes_on_with_the_brief() {
    HELD.lock().unwrap().insert("HOLD-NONE".to_owned());
    let root = tempfile::tempdir().unwrap();
    let state = station(root.path(), &operation("tracker-none", DECIDING, ""));
    let key = ingest(&state, "It needs a widget HOLD-NONE");
    until(&state, "the question is asked", |_| {
        !started(&key).is_empty()
    })
    .await;
    HELD.lock().unwrap().remove("HOLD-NONE");
    until(&state, "the brief is sent", |_| !resumed(&key).is_empty()).await;
    let continued = events_of(&state, &key, "continued");
    assert!(
        format!("{:?}", continued[0].detail).contains("no answer"),
        "{:?}",
        continued[0].detail
    );
    stop(&state);
}

#[tokio::test]
async fn the_verdict_tool_is_offered_during_the_deciding_turn_only() {
    HELD.lock().unwrap().insert("HOLD-TOOL".to_owned());
    let root = tempfile::tempdir().unwrap();
    let state = station(root.path(), &operation("tracker-none", DECIDING, ""));
    let key = ingest(&state, "It needs a widget HOLD-TOOL");
    until(&state, "the question is asked", |_| {
        !started(&key).is_empty()
    })
    .await;
    let desk = Desk::new(state.clone(), key.clone());
    HELD.lock().unwrap().remove("HOLD-TOOL");
    until(&state, "the brief is sent", |_| !resumed(&key).is_empty()).await;
    // After the first turn nothing takes an answer, and the resumed Run holds no such tool.
    assert!(
        desk.answer(Verdict::Done, "too late")
            .contains("no question"),
        "the tool answers nothing once the turn is over"
    );
    assert!(mission(&state, &key).unwrap().deciding.is_none());
    stop(&state);
}

#[tokio::test]
async fn an_endpoint_lists_the_verdict_tool_only_when_the_turn_opened_it() {
    use rmcp::ServiceExt;
    use rmcp::transport::streamable_http_client::{
        StreamableHttpClientTransport, StreamableHttpClientTransportConfig,
    };
    let root = tempfile::tempdir().unwrap();
    let state = station(root.path(), &operation("tracker-none", DECIDING, ""));
    let tools_of = |open: bool| {
        let (state, root) = (state.clone(), root.path().to_path_buf());
        async move {
            let relay = Arc::new(crate::directorates::registry::cables::CableRelay::new(
                Arc::new(crate::FileRegistry::open(&root)),
                crate::directorates::registry::cables::CablePolicy::try_new(
                    Vec::new(),
                    BTreeMap::new(),
                )
                .unwrap(),
                Vec::new,
                BTreeMap::new(),
            ));
            let identity = crate::directorates::registry::cables::CablePrincipal::try_new(
                "007".to_owned(),
                "G".to_owned(),
                None,
                "test".to_owned(),
                None,
                Some("mission-x".to_owned()),
            )
            .unwrap();
            let endpoint = super::super::cables_mcp::Endpoint::start(
                relay,
                identity,
                Arc::new(crate::FileRegistry::open(&root)),
                false,
            )
            .await
            .unwrap();
            if open {
                endpoint.open_verdict_tools(Desk::new(state, "mission-x".to_owned()));
            }
            let mut environment = BTreeMap::new();
            endpoint.add_environment(&mut environment);
            let transport = StreamableHttpClientTransport::with_client(
                crate::http::mcp_client(),
                StreamableHttpClientTransportConfig::with_uri(
                    environment["AI6_CABLE_MCP_URL"].clone(),
                )
                .auth_header(environment["AI6_CABLE_MCP_TOKEN"].clone()),
            );
            let client = ().serve(transport).await.unwrap();
            let names: Vec<String> = client
                .list_all_tools()
                .await
                .unwrap()
                .into_iter()
                .map(|tool| tool.name.to_string())
                .collect();
            client.cancel().await.unwrap();
            drop(endpoint);
            names
        }
    };
    assert_eq!(tools_of(true).await, ["landed_verdict"], "its only tool");
    assert!(
        !tools_of(false)
            .await
            .iter()
            .any(|name| name == "landed_verdict"),
        "a Run that was not asked has no such tool"
    );
}

#[tokio::test]
async fn a_done_answer_still_waits_for_the_review_the_operation_requires() {
    HELD.lock().unwrap().insert("HOLD-REVIEW".to_owned());
    let root = tempfile::tempdir().unwrap();
    let state = station(
        root.path(),
        &operation("tracker-none", DECIDING, OUTPUT_REVIEW),
    );
    let key = ingest(&state, "It needs a widget HOLD-REVIEW");
    until(&state, "the question is asked", |_| {
        !started(&key).is_empty()
    })
    .await;
    Desk::new(state.clone(), key.clone()).answer(Verdict::Done, "commit 7654321 has it");
    HELD.lock().unwrap().remove("HOLD-REVIEW");
    until(&state, "the review is opened", |state| {
        state
            .intake
            .mission_review(&key, crate::directorates::m::review::ReviewGate::Output)
            .unwrap()
            .is_some()
    })
    .await;
    let opened = state
        .intake
        .mission_review(&key, crate::directorates::m::review::ReviewGate::Output)
        .unwrap()
        .unwrap();
    assert!(
        opened.material.submitted.contains("commit 7654321"),
        "the panel is shown the evidence: {:?}",
        opened.material.submitted
    );
    // Until the panel decides, the brief is not settled, whatever the Agent said.
    assert!(
        state
            .intake
            .filed_brief(&key)
            .unwrap()
            .is_none_or(|filed| filed.state != crate::BriefState::Done)
    );
    until(&state, "the review passes", |state| {
        state
            .intake
            .mission_review(&key, crate::directorates::m::review::ReviewGate::Output)
            .unwrap()
            .is_some_and(|review| review.status == ReviewStatus::Passed)
    })
    .await;
    confirm(&state, &key).await;
    assert!(matches!(
        outcome_of(&state, &key),
        Some(MissionOutcome::AlreadyImplemented(_))
    ));
    stop(&state);
}

#[tokio::test]
async fn a_mission_whose_plan_is_reviewed_first_is_not_asked_the_question() {
    let root = tempfile::tempdir().unwrap();
    let state = station(
        root.path(),
        &operation(
            "tracker-none",
            DECIDING,
            "[operation.G.review]\nplan = \"one\"\n",
        ),
    );
    let key = ingest(&state, "It needs a widget");
    until(&state, "its plan waits for review", |state| {
        mission(state, &key).is_some_and(|mission| {
            mission.blocked_reason.as_deref() == Some(crate::directorates::m::review::PLAN_REASON)
        })
    })
    .await;
    let asked = mission(&state, &key).unwrap();
    assert!(asked.deciding.is_none(), "its plan comes first");
    let start = started(&key).remove(0);
    assert!(!start.prompt.contains("landed_verdict"), "{}", start.prompt);
    assert!(start.prompt.contains("It needs a widget"));
    assert!(!start.initial_context.iter().any(|text| text == CONTEXT));
    stop(&state);
}
#[tokio::test]
async fn a_turn_that_runs_past_its_time_is_dropped_and_the_brief_goes_on() {
    HELD.lock().unwrap().insert("HOLD-TIME".to_owned());
    let root = tempfile::tempdir().unwrap();
    let state = station(
        root.path(),
        &operation("tracker-none", "decide = true, decide_secs = 1", ""),
    );
    let key = ingest(&state, "It needs a widget HOLD-TIME");
    until(&state, "the question is asked", |_| {
        !started(&key).is_empty()
    })
    .await;
    tokio::time::sleep(Duration::from_millis(3200)).await;
    until(&state, "the question is dropped", |state| {
        mission(state, &key)
            .and_then(|mission| mission.deciding)
            .and_then(|deciding| deciding.answer)
            .is_some_and(|answered| answered.verdict == Verdict::Unsure)
    })
    .await;
    assert_eq!(events_of(&state, &key, "dropped").len(), 1);
    HELD.lock().unwrap().remove("HOLD-TIME");
    until(&state, "the brief is sent", |_| !resumed(&key).is_empty()).await;
    stop(&state);
}

#[tokio::test]
async fn what_the_turn_spends_is_the_runs_and_is_bounded() {
    let root = tempfile::tempdir().unwrap();
    let state = station(
        root.path(),
        &operation("tracker-none", "decide = true, decide_tokens = 10", ""),
    );
    let key = ingest(&state, "It needs a widget SPEND");
    until(&state, "the brief is sent", |_| !resumed(&key).is_empty()).await;
    let usage = state
        .intake
        .mission_usage(Some("G"), &key)
        .unwrap()
        .expect("the turn's usage was recorded");
    assert_eq!(
        usage.total.tokens(),
        16,
        "the question's tokens are the Run's"
    );
    assert_eq!(
        events_of(&state, &key, "dropped").len(),
        1,
        "over its 10 tokens"
    );
    stop(&state);
}

#[test]
fn a_branch_is_the_workspace_base_unless_it_is_head_or_a_commit() {
    let roster = |base: &str| {
        let root = tempfile::tempdir().unwrap();
        let state = station(
            root.path(),
            &format!(
                "[operation.G.workspace.settings]\nbase = {base:?}\n{}",
                operation("tracker-none", "", "")
            ),
        );
        branch_of(state.roster.operation("G").unwrap())
    };
    assert_eq!(roster("main"), "main");
    assert_eq!(roster("refs/heads/release/1.2"), "release/1.2");
    assert_eq!(roster("HEAD"), "");
    assert_eq!(roster("0123abc"), "");
}

#[test]
fn an_unproven_or_unsupported_answer_is_not_a_landing() {
    assert!(matches!(
        found_of(Ok(LandedAnswer::default())),
        Found::Unproven
    ));
    assert!(matches!(
        found_of(Ok(LandedAnswer {
            landings: Vec::new(),
            unchecked: vec!["commits".to_owned()]
        })),
        Found::Unknown(_)
    ));
    assert!(matches!(
        found_of(Err("down".to_owned())),
        Found::Unknown(_)
    ));
    let found = found_of(Ok(LandedAnswer {
        landings: vec![Landing {
            proof: LANDING_COMMIT.to_owned(),
            reference: "abc".to_owned(),
            url: None,
            detail: "d".to_owned(),
        }],
        unchecked: vec!["pulls".to_owned()],
    }));
    assert!(matches!(found, Found::Landed(proofs) if proofs[0].kind == "commit"));
}
