//! Briefs that find no place, harnesses that cannot start, a model sweep beside the check-in
//! beat, and Missions withdrawn, cancelled or retried from outside their Station.

use crate::TimelineDetailKey;
use std::path::Path;

use guatiao::library::{Object, ProviderError};
use guatiao::{Provider, Status};

use super::tests::{MockRun, test_state};
use super::*;
use crate::bounds::{Limit, Seconds, TimeLimit};
use crate::directorates::q::terminal::AgentTerminal;
use crate::directorates::registry::limits::RegistryLimits;
use crate::directorates::registry::store::FileRegistry;
use crate::directorates::registry::timeline::TimelineEvent;
use crate::directorates::section_00::agent::{
    AgentHandler, AgentHandlerOffers, AgentResume, AgentStart, Answer, StartOptions,
};

/// What a [`MockProgramHandler`] is built with: an Agent's or route's `handler_settings`.
#[derive(guatiao::ToValue, guatiao::FromValue, guatiao::Schema, Debug, Clone, Default)]
#[map(crate = crate::guatiao, deny_unknown_fields)]
pub(super) struct MockProgramConfig {
    #[schema(section = "agent")]
    program: Option<String>,
    #[schema(section = "agent")]
    #[map(default)]
    models_ms: u64,
    #[schema(section = "agent")]
    #[map(default)]
    key: String,
}

/// A handler whose settings name its program (`program`), how long its model listing takes
/// (`models_ms`) and a key its counts are kept under (`key`).
#[derive(Provider)]
#[provider(
    AgentHandler,
    id = "mock-program",
    name = "Mock Program",
    crate = crate::guatiao,
    config = MockProgramConfig
)]
pub(super) struct MockProgramHandler {
    program: Option<String>,
    models_ms: u64,
    key: String,
}

impl TryFrom<MockProgramConfig> for MockProgramHandler {
    type Error = ProviderError;

    fn try_from(config: MockProgramConfig) -> Result<Self, ProviderError> {
        Ok(Self {
            program: config.program,
            models_ms: config.models_ms,
            key: config.key,
        })
    }
}

/// Starts and model listings a [`MockProgramHandler`] saw, by its settings' `key`.
#[derive(Default)]
struct Counts {
    starts: usize,
    listing: usize,
    most_listing: usize,
}

static COUNTS: Mutex<BTreeMap<String, Counts>> = Mutex::new(BTreeMap::new());

/// Keys whose listings are held until the test releases them, so a test can say what happens
/// while a listing is in flight without racing a clock.
static HELD: Mutex<BTreeSet<String>> = Mutex::new(BTreeSet::new());

/// What the starts of a key fail with, by key, until the test takes it away.
static REFUSED: Mutex<BTreeMap<String, String>> = Mutex::new(BTreeMap::new());

fn refuse_starts(key: &str, why: Option<&str>) {
    let mut refused = REFUSED.lock().unwrap();
    match why {
        Some(why) => refused.insert(key.to_owned(), why.to_owned()),
        None => refused.remove(key),
    };
}

fn counts<T>(key: &str, read: impl FnOnce(&mut Counts) -> T) -> T {
    read(COUNTS.lock().unwrap().entry(key.to_owned()).or_default())
}

impl AgentHandler for MockProgramHandler {
    fn start(
        &self,
        request: AgentStart,
        _terminal: Object<dyn AgentTerminal>,
    ) -> Result<Object<dyn AgentSession>, ProviderError> {
        counts(&self.key, |counts| counts.starts += 1);
        if let Some(why) = REFUSED.lock().unwrap().get(&self.key) {
            return Err(ProviderError::new(Status::GUATIAO_ERR_INTERNAL, why));
        }
        let run =
            RunId::try_new(format!("provider-id-{}", request.mission_id)).map_err(|error| {
                ProviderError::new(Status::GUATIAO_ERR_INTERNAL, &error.to_string())
            })?;
        Ok(MockRun::new(run, "blocked").into_object())
    }

    fn resume(
        &self,
        request: AgentResume,
        _terminal: Object<dyn AgentTerminal>,
    ) -> Result<Object<dyn AgentSession>, ProviderError> {
        Ok(MockRun::new(request.run_id, "completed").into_object())
    }

    fn program(&self) -> Result<Option<String>, ProviderError> {
        Ok(self.program.clone())
    }

    fn start_options(
        &self,
        _environment: BTreeMap<String, String>,
    ) -> Result<StartOptions, ProviderError> {
        counts(&self.key, |counts| {
            counts.listing += 1;
            counts.most_listing = counts.most_listing.max(counts.listing);
        });
        std::thread::sleep(Duration::from_millis(self.models_ms));
        while HELD.lock().unwrap().contains(&self.key) {
            std::thread::sleep(Duration::from_millis(5));
        }
        counts(&self.key, |counts| counts.listing -= 1);
        Ok(StartOptions {
            models: Answer::known(Vec::new()),
            ..StartOptions::unknown("the mock lists nothing")
        })
    }
}

impl AgentHandlerOffers for MockProgramHandler {}

/// A brief of Operation G with nothing named but the Stations it is pinned to.
pub(super) fn pinned_brief(id: &str, stations: &[&str]) -> Brief {
    serde_json::from_value(serde_json::json!({
        "title": format!("Pinned work {id}"),
        "id": id,
        "source": "manual",
        "operation": "G",
        "agent": null,
        "role": null,
        "url": null,
        "stations": stations,
    }))
    .unwrap()
}

fn waiting_events(state: &DaemonState) -> Vec<TimelineEvent> {
    state
        .intake
        .timeline_events("G")
        .unwrap()
        .into_iter()
        .filter(|event| event.action == "waiting")
        .collect()
}

fn waits_for(state: &DaemonState, key: &str) -> Vec<String> {
    waiting_events(state)
        .into_iter()
        .filter(|event| {
            event
                .detail
                .get(TimelineDetailKey::Brief)
                .map(String::as_str)
                == Some(key)
        })
        .filter_map(|event| event.detail.get(TimelineDetailKey::Reason).cloned())
        .collect()
}

/// A state whose Operation G is limited by `operation_settings`, with Agent 007 on the mock
/// handler, checked in as Station `test`.
fn checked_in(root: &Path, operation_settings: &str) -> DaemonState {
    let state = test_state(
        root,
        operation_settings,
        "[agent.007]\nhandler = \"mock-agent\"\n",
    );
    publish_station_check_in(&state);
    state
}

/// Placement decided on one Station counts another's leases against its capacity, except those
/// of Missions that Station says wait for a person.
#[test]
fn another_stations_waiting_missions_do_not_take_its_place() {
    let root = tempfile::tempdir().unwrap();
    let state = checked_in(root.path(), "");
    let mut info = state
        .intake
        .stations(Duration::MAX)
        .unwrap()
        .into_iter()
        .find(|record| record.station() == "test")
        .unwrap()
        .into_check_in();
    let worker = "worker-1a2b3c4d";
    for id in ["verifying", "running"] {
        let brief = pinned_brief(id, &[worker]);
        state.intake.submit_brief(&brief).unwrap();
        let meta = crate::LeaseMeta::mission(format!("manual--{id}"));
        state
            .intake
            .claim_with_lease(Some(&brief.key()), worker, DEFAULT_LEASE, meta)
            .unwrap()
            .unwrap();
    }
    let leases = state.intake.leases().unwrap();
    let load = |info: crate::wire::CheckIn| {
        state.intake.check_in(worker, info).unwrap();
        let record = state
            .intake
            .stations(Duration::MAX)
            .unwrap()
            .into_iter()
            .find(|record| record.station() == worker)
            .unwrap();
        station_load(&state, &leases, &record)
    };

    info.waiting_missions = Some(Default::default());
    assert_eq!(load(info.clone()), 2);
    info.waiting_missions = Some(["manual--verifying".to_owned()].into());
    assert_eq!(load(info), 1);
}

#[test]
fn a_brief_pinned_to_a_station_its_operation_excludes_says_so_once() {
    let root = tempfile::tempdir().unwrap();
    let state = checked_in(root.path(), "stations = [\"elsewhere\"]\n");
    let brief = pinned_brief("pin-excluded", &["test"]);
    state.intake.submit_brief(&brief).unwrap();

    for _ in 0..3 {
        schedule_intake_once(&state);
    }

    assert_eq!(state.intake.list_new().unwrap().len(), 1, "it stays queued");
    let reasons = waits_for(&state, &brief.key());
    assert_eq!(reasons.len(), 1, "noted once: {reasons:?}");
    assert!(
        reasons[0].contains("Station \"test\"")
            && reasons[0].contains("the Operation allows only Stations [elsewhere]"),
        "{}",
        reasons[0]
    );
}

/// What a pinned brief that never places looks like: an exact pin to a healthy Station places
/// at once, and a pin by another case, by host name, or to a Station without the Operation's
/// checkout is passed over every round. Each was silent; now each waits with its reason.
#[test]
fn a_pin_places_only_on_the_exact_id_of_a_station_that_can_take_it() {
    let root = tempfile::tempdir().unwrap();
    let state = checked_in(root.path(), "");
    // Another Station, alike but without a checkout of G, whose host is `worker`.
    let mut info = state
        .intake
        .stations(Duration::MAX)
        .unwrap()
        .into_iter()
        .find(|record| record.station() == "test")
        .unwrap()
        .into_check_in();
    info.common.operations.clear();
    info.common.host = Some("worker".to_owned());
    state.intake.check_in("worker-1a2b3c4d", info).unwrap();

    let exact = pinned_brief("pin-exact", &["test"]);
    let no_checkout = pinned_brief("pin-no-checkout", &["worker-1a2b3c4d"]);
    let other_case = pinned_brief("pin-case", &["WORKER-1A2B3C4D"]);
    let host_name = pinned_brief("pin-host", &["worker"]);
    for brief in [&exact, &no_checkout, &other_case, &host_name] {
        state.intake.submit_brief(brief).unwrap();
    }
    schedule_intake_once(&state);
    schedule_intake_once(&state);

    assert_eq!(
        state.intake.lease(&exact.key()).unwrap().unwrap().station(),
        "test"
    );
    let queued: Vec<String> = state
        .intake
        .list_new()
        .unwrap()
        .iter()
        .map(Brief::key)
        .collect();
    assert_eq!(queued.len(), 3, "{queued:?}");
    assert!(waits_for(&state, &exact.key()).is_empty());
    for (brief, expected) in [
        (
            &no_checkout,
            "this Station has no checkout of Operation \"G\"",
        ),
        (
            &other_case,
            "Station \"WORKER-1A2B3C4D\" has never checked in",
        ),
        (&host_name, "Station \"worker\" has never checked in"),
    ] {
        let reasons = waits_for(&state, &brief.key());
        assert_eq!(reasons.len(), 1, "{}: {reasons:?}", brief.id);
        assert!(reasons[0].contains(expected), "{}", reasons[0]);
        assert!(
            !reasons[0].contains("narrows placement"),
            "Stations the brief does not name are left out: {}",
            reasons[0]
        );
    }
}

#[test]
fn a_waiting_reason_longer_than_the_timeline_keeps_is_cut_and_still_recorded() {
    let root = tempfile::tempdir().unwrap();
    let state = checked_in(root.path(), "");
    let many: Vec<String> = (0..40).map(|n| format!("absent-station-{n}")).collect();
    let names: Vec<&str> = many.iter().map(String::as_str).collect();
    let brief = pinned_brief("pin-many", &names);
    state.intake.submit_brief(&brief).unwrap();

    schedule_intake_once(&state);

    let reasons = waits_for(&state, &brief.key());
    assert_eq!(reasons.len(), 1);
    let room = state.intake.limits().timeline.text_bytes.or_max();
    assert!(reasons[0].len() <= room, "{}", reasons[0].len());
    assert!(reasons[0].ends_with('…'), "{}", reasons[0]);
    assert!(reasons[0].starts_with("no place can take it: Station \"absent-station-0\""));
}

/// A standing Sleeper pinned to an Agent whose handler no Station has: its queued run says so, each
/// window anew, and the window behind it says what it waits for.
#[test]
fn a_window_nobody_can_take_keeps_why_with_its_brief_until_a_station_takes_it() {
    let root = tempfile::tempdir().unwrap();
    let mut state = checked_in(root.path(), "");
    let write = |handler: &str| {
        let checkout = root.path().join("checkout");
        let operations = format!(
            "[operation.G]\npath = {:?}\n\
             [operation.G.sleepers.deps]\nschedule = \"0 3 * * *\"\nagent = \"007\"\n\
             title = \"Update\"\nstanding = true\nprompt = \"Go.\"\n",
            checkout.to_string_lossy()
        );
        let agents = format!("[agent.007]\nhandler = {handler:?}\n");
        fs::write(root.path().join("operations.toml"), operations).unwrap();
        fs::write(root.path().join("agents.toml"), agents).unwrap();
        Arc::new(Roster::read_dir(root.path()).unwrap())
    };
    state.roster = write("nobody-has-it");
    let sleeper = state.roster.operation("G").unwrap().sleepers["deps"].clone();
    let day = 86_400;
    let first = STOPPED_CLOCK / day * day + 3 * 3600;
    let registry = state.intake.clone();
    registry
        .authorize_sleeper("G", "deps", &sleeper, "operator", first - day)
        .unwrap();
    let fire = |state: &DaemonState, at: i64| {
        crate::station::sources::fire_due_sleepers(
            registry.as_ref(),
            &state.roster,
            "test",
            at,
            &mut BTreeSet::new(),
        )
    };
    assert_eq!(fire(&state, first + 60), 1);
    let brief = registry.list_new().unwrap().remove(0);
    let kept = || {
        registry
            .mission_wait(&brief.key(), crate::MissionWaitKind::Placement)
            .unwrap()
    };
    schedule_intake_once(&state);
    schedule_intake_once(&state);
    let wait = kept().expect("the reason is kept with the brief");
    assert_eq!(wait.round, brief.created);
    assert!(wait.reason.contains("nobody-has-it"), "{}", wait.reason);
    assert_eq!(waits_for(&state, &brief.key()).len(), 1, "told once");

    assert_eq!(fire(&state, first + day + 60), 0);
    let approval = registry.sleeper_authorization("G", "deps").unwrap();
    let why = approval.unwrap().mark.unwrap().why.unwrap();
    assert!(
        why.contains("no Station has taken it") && why.contains("nobody-has-it"),
        "{why}"
    );

    state.roster = write("mock-agent");
    schedule_intake_once(&state);
    assert!(registry.lease(&brief.key()).unwrap().is_some());
    assert_eq!(kept(), None, "a Station has it");
}

/// The account path still notes each new reason, its figures included.
#[test]
fn an_account_hold_is_noted_again_when_its_reason_changes() {
    let root = tempfile::tempdir().unwrap();
    let state = checked_in(root.path(), "");
    accounts::note_waiting(&state, ("k", ""), "G", "frees at 100");
    accounts::note_waiting(&state, ("k", ""), "G", "frees at 100");
    accounts::note_waiting(&state, ("k", ""), "G", "frees at 200");
    assert_eq!(waits_for(&state, "k"), ["frees at 100", "frees at 200"]);
    // A placement reason whose figures alone changed is the same reason.
    let unplaced = |why: &str| accounts::note_unplaced(&state, ("p", ""), "G", why, why);
    unplaced("Station \"a\": silent for 10 seconds");
    unplaced("Station \"a\": silent for 12 seconds");
    unplaced("Station \"b\": silent for 12 seconds");
    assert_eq!(waits_for(&state, "p").len(), 2);
}

/// Agent 007 on the mock program handler, with `settings` as its `handler_settings` and
/// nothing else: no loadout, no `env`.
fn program_agent(settings: &str) -> String {
    format!("[agent.007]\nhandler = \"mock-program\"\n[agent.007.handler_settings]\n{settings}\n")
}

/// A Station whose book holds no Mission yet.
pub(super) fn empty_book(root: &Path, agents: &str) -> DaemonState {
    let mut state = test_state(root, "", agents);
    state.missions = Arc::new(Mutex::new(MissionStore::default()));
    publish_station_check_in(&state);
    state
}

fn named_brief(id: &str, agent: &str) -> Brief {
    let mut brief = pinned_brief(id, &[]);
    brief.agent = Some(agent.to_owned());
    brief
}

/// A Station whose Mission book is a file, as a real Station's is, with Agent 007 posted to `G`
/// through `G`'s roster, and the brief `id` placed on it: a Mission queued and not yet started.
fn placed_on_a_durable_book(root: &Path, id: &str) -> (DaemonState, String) {
    let mut state = test_state(
        root,
        "roster = [\"007\"]\n",
        "[agent.007]\nhandler = \"mock-agent\"\n[agent.008]\nhandler = \"mock-agent\"\n",
    );
    state.missions = Arc::new(Mutex::new(
        MissionStore::open(root.join("missions.json")).unwrap(),
    ));
    publish_station_check_in(&state);
    let brief = named_brief(id, "007");
    let key = brief.key();
    state.intake.submit_brief(&brief).unwrap();
    assert!(schedule_intake_once(&state));
    assert_eq!(
        super::tests::mission_state(&state, &key).state,
        MissionState::Queued
    );
    (state, key)
}

/// The roster as it is once Agent 007 is no longer posted to `G`.
fn unpost_the_agent(state: &mut DaemonState, root: &Path) {
    fs::write(
        root.join("operations.toml"),
        format!(
            "[operation.G]\npath = {:?}\nroster = [\"008\"]\n",
            root.join("checkout").to_string_lossy()
        ),
    )
    .unwrap();
    state.roster = Arc::new(Roster::read_dir(root).unwrap());
}

/// The Agent is taken off the Operation, a restart lets the brief's lease lapse, and intake files
/// the brief failed because it names that Agent, with the Mission still queued in the Station's
/// book. Nothing else would ever settle that Mission.
#[tokio::test]
async fn a_settled_brief_stops_retrying_and_its_mission_is_dropped_across_a_restart() {
    let root = tempfile::tempdir().unwrap();
    let (mut state, key) = placed_on_a_durable_book(root.path(), "pinned-settled");
    unpost_the_agent(&mut state, root.path());
    assert!(
        state
            .intake
            .renew(&key, "test", Duration::from_nanos(1))
            .unwrap()
    );
    let lapsed = loop {
        if let Some(lease) = state.intake.expired().unwrap().into_iter().next() {
            break lease;
        }
        std::thread::sleep(Duration::from_millis(5));
    };
    state.intake.recover(&lapsed, 5, "test").unwrap().unwrap();
    assert!(schedule_intake_once(&state));
    let filed = state.intake.filed_brief(&key).unwrap().unwrap();
    assert_eq!(filed.state, crate::BriefState::Failed);
    assert!(
        filed
            .outcome
            .unwrap()
            .reason()
            .unwrap()
            .contains("not posted"),
    );

    schedule_queued_once(&state).await;
    assert!(
        !state.retry_after.lock().unwrap().contains_key(&key),
        "a settled brief is not tried again"
    );
    assert!(
        state.missions.lock().unwrap().get(&key).is_none(),
        "its stale Mission is dropped"
    );
    let dropped = state
        .intake
        .timeline_events("G")
        .unwrap()
        .into_iter()
        .filter(|event| event.kind == "mission" && event.action == "dropped")
        .count();
    assert_eq!(dropped, 1);

    // After a restart the book has nothing to start.
    let book = MissionStore::open(root.path().join("missions.json")).unwrap();
    assert!(book.get(&key).is_none());
}

#[tokio::test]
async fn an_agent_not_posted_to_the_operation_fails_the_brief_once_naming_it() {
    let root = tempfile::tempdir().unwrap();
    let (mut state, key) = placed_on_a_durable_book(root.path(), "pinned-unposted");
    unpost_the_agent(&mut state, root.path());

    schedule_queued_once(&state).await;
    let mission = super::tests::mission_state(&state, &key);
    assert_eq!(mission.state, MissionState::Failed);
    let reason = mission.failure.unwrap();
    assert!(
        reason.contains("\"007\"") && reason.contains("not posted"),
        "{reason}"
    );
    assert!(state.retry_after.lock().unwrap().is_empty());
    assert!(schedule_intake_once(&state));
    let filed = state.intake.filed_brief(&key).unwrap().unwrap();
    assert_eq!(filed.state, crate::BriefState::Failed);
    assert_eq!(filed.outcome.unwrap().reason(), Some(reason.as_str()));

    // Nothing is left to try.
    schedule_queued_once(&state).await;
    assert!(state.retry_after.lock().unwrap().is_empty());
    assert_eq!(
        super::tests::mission_state(&state, &key).state,
        MissionState::Failed
    );
}

/// A Mission whose start keeps failing, with its brief still claimed, is ended by a cancel.
#[cfg(feature = "publisher")]
#[tokio::test]
async fn a_cancel_ends_a_mission_looping_in_its_start() {
    let root = tempfile::tempdir().unwrap();
    let (mut state, key) = placed_on_a_durable_book(root.path(), "pinned-looping");
    // A handler is a thing a roster can lose and get back, so this start is tried again.
    fs::write(root.path().join("agents.toml"), "[agent.007]\n").unwrap();
    state.roster = Arc::new(Roster::read_dir(root.path()).unwrap());
    schedule_queued_once(&state).await;
    assert!(state.retry_after.lock().unwrap().contains_key(&key));
    assert_eq!(
        super::tests::mission_state(&state, &key).state,
        MissionState::Queued
    );

    let control = ai6_diptel::MissionControl::new(
        ai6_diptel::ControlId::new("c-1").unwrap(),
        ai6_diptel::OperationId::new("G").unwrap(),
        ai6_diptel::MissionId::new(key.clone()).unwrap(),
        ai6_diptel::ControlAction::Cancel,
    );
    assert_eq!(
        controls::apply(&state, &control).await,
        crate::station::publisher::ControlOutcome::applied("abandoned")
    );
    assert!(schedule_intake_once(&state));
    assert_eq!(
        state.intake.filed_brief(&key).unwrap().unwrap().state,
        crate::BriefState::Failed
    );
    state.retry_after.lock().unwrap().clear();
    schedule_queued_once(&state).await;
    assert!(
        state.retry_after.lock().unwrap().is_empty(),
        "nothing is tried again"
    );
}

/// A Mission AI6 failed itself stays failed, though its last Run on record was lost: its
/// reason would fail the next try alike, and each try would queue the one after.
#[tokio::test]
async fn a_mission_ai6_failed_is_not_taken_for_a_lost_run_to_try_again() {
    use crate::directorates::registry::runs::{NewRun, RunError};

    let root = tempfile::tempdir().unwrap();
    let (state, key) = placed_on_a_durable_book(root.path(), "pinned-lost");
    state
        .intake
        .open_run(
            NewRun::builder("lost-run", key.as_str(), "elsewhere")
                .operation("G")
                .build(),
            Duration::from_nanos(1),
        )
        .unwrap();
    loop {
        match state.intake.lose_run("lost-run", "its Station went dark") {
            Ok(_) => break,
            Err(RunError::HeldBy(_)) => std::thread::sleep(Duration::from_millis(5)),
            Err(error) => panic!("{error}"),
        }
    }
    state
        .missions
        .lock()
        .unwrap()
        .fail_for(&key, "it cannot be started")
        .unwrap();
    assert!(schedule_intake_once(&state));
    assert_eq!(
        super::tests::mission_state(&state, &key).state,
        MissionState::Failed
    );
    assert_eq!(
        state.intake.filed_brief(&key).unwrap().unwrap().state,
        crate::BriefState::Failed
    );
}

/// A brief filed before an operator asks again stays filed, and the retry is what runs.
#[cfg(feature = "publisher")]
#[tokio::test]
async fn a_retry_an_operator_asked_for_runs_though_its_brief_is_settled() {
    let root = tempfile::tempdir().unwrap();
    let (state, key) = placed_on_a_durable_book(root.path(), "pinned-retried");
    state
        .missions
        .lock()
        .unwrap()
        .fail_for(&key, "it did not work")
        .unwrap();
    assert!(schedule_intake_once(&state));
    assert_eq!(
        state.intake.filed_brief(&key).unwrap().unwrap().state,
        crate::BriefState::Failed
    );
    let control = ai6_diptel::MissionControl::new(
        ai6_diptel::ControlId::new("c-1").unwrap(),
        ai6_diptel::OperationId::new("G").unwrap(),
        ai6_diptel::MissionId::new(key.clone()).unwrap(),
        ai6_diptel::ControlAction::Retry,
    );
    assert_eq!(controls::apply(&state, &control).await.outcome, "applied");

    schedule_queued_once(&state).await;
    assert_ne!(
        super::tests::mission_state(&state, &key).state,
        MissionState::Queued,
        "it started"
    );
    state.stopping.store(true, Ordering::Release);
}

/// A harness that is nowhere is what no wait changes: the Mission stays queued and says so with
/// where was looked, a person is told at once, nothing is tried by the clock, and the Mission
/// starts by itself when the harness is there. Its brief is never failed.
#[tokio::test]
async fn a_mission_whose_harness_is_missing_waits_for_a_person_and_starts_once_it_is_there() {
    use crate::directorates::registry::mission_waits::MissionWaitKind;
    use crate::directorates::registry::reports::{ReportFilter, ReportState};
    let root = tempfile::tempdir().unwrap();
    let bin = root.path().join("bin");
    fs::create_dir_all(&bin).unwrap();
    let key = "needs-a-person";
    let program = "ai6-test-harness-installed-later";
    let agents = format!(
        "[agent.007]\nhandler = \"mock-program\"\nenv = {{ PATH = {:?} }}\n\
         [agent.007.handler_settings]\nprogram = \"{program}\"\nkey = \"{key}\"\n",
        bin.to_string_lossy()
    );
    let state = empty_book(root.path(), &agents);
    let brief = named_brief(key, "007");
    let id = brief.key();
    state.intake.submit_brief(&brief).unwrap();
    schedule_intake_once(&state);
    let report = || {
        let mut filed = state
            .intake
            .reports(&ReportFilter::all().of_kind("start_blocked"))
            .unwrap();
        assert_eq!(filed.len(), 1, "one Report");
        filed.remove(0)
    };
    for round in 1..=3 {
        schedule_queued_once(&state).await;
        let mission = super::tests::mission_state(&state, &id);
        assert_eq!(mission.state, MissionState::Queued, "{:?}", mission.failure);
        let reason = mission.waiting.clone().unwrap();
        assert!(
            reason.contains(&bin.to_string_lossy().into_owned())
                && reason.contains("the Station's own PATH")
                && reason.contains("config.manage"),
            "where was looked, and who can change it: {reason}"
        );
        let entry = queue_entries(&state).remove(0);
        assert!(entry.needs_person);
        assert_eq!(entry.retry_in_secs, None, "no next try is promised");
        assert_eq!(entry.failures, 1, "round {round}: it is not tried again");
        assert_eq!(entry.waiting.as_deref(), Some(reason.as_str()));
        let kept = state.intake.mission_wait(&id, MissionWaitKind::Start);
        assert_eq!(kept.unwrap().unwrap().until, None);
        assert_eq!(report().state, ReportState::Open);
        assert!(
            report().text.contains("needs a person") && report().text.contains(&reason),
            "{}",
            report().text
        );
        if round == 2 {
            // The look at the Registry now and then changes none of it.
            state.retry_after.lock().unwrap().clear();
        }
    }
    schedule_intake_once(&state);
    let filed = state.intake.filed_brief(&id).unwrap().unwrap();
    assert_eq!(
        filed.state,
        crate::BriefState::Claimed,
        "its brief is not failed"
    );
    assert_eq!(counts(key, |counts| counts.starts), 0);

    let file = format!("{program}{}", std::env::consts::EXE_SUFFIX);
    fs::write(bin.join(file), "").unwrap();
    schedule_queued_once(&state).await;
    super::tests::wait_for_state(&state, &id, MissionState::Blocked).await;
    assert_eq!(counts(key, |counts| counts.starts), 1);
    assert_eq!(report().state, ReportState::Closed);
    state.stopping.store(true, Ordering::Release);
}

/// An operator's retry of a Mission that waits for a person is a try at once, and it waits for one
/// again when nothing changed.
#[cfg(feature = "publisher")]
#[tokio::test]
async fn a_retry_of_a_mission_that_needs_a_person_is_tried_and_held_again() {
    let root = tempfile::tempdir().unwrap();
    let state = empty_book(
        root.path(),
        &program_agent("program = \"ai6-test-harness-nowhere\"\nkey = \"held-retried\""),
    );
    let brief = named_brief("held-retried", "007");
    state.intake.submit_brief(&brief).unwrap();
    schedule_intake_once(&state);
    schedule_queued_once(&state).await;
    assert!(queue_entries(&state)[0].needs_person);
    forget_start_failures(&state, |id| id == brief.key());
    assert!(!queue_entries(&state)[0].needs_person, "it is to be tried");
    state.retry_after.lock().unwrap().clear();
    schedule_queued_once(&state).await;
    assert!(queue_entries(&state)[0].needs_person);
    state.stopping.store(true, Ordering::Release);
}

/// A Station whose `PATH` lacks the `.local/bin` of its user, as a service's often does, finds a
/// harness installed there and starts it, whether or not the Agent has a `PATH` of its own. The
/// test runs itself again with that environment, which is the whole process's.
#[tokio::test]
async fn a_harness_in_the_users_own_programs_starts_on_a_station_whose_path_lacks_them() {
    const CHILD: &str = "AI6_TEST_USERS_PROGRAMS";
    let program = "ai6-test-harness-of-the-user";
    if std::env::var_os(CHILD).is_none() {
        let home = tempfile::tempdir().unwrap();
        let programs = home.path().join(".local").join("bin");
        fs::create_dir_all(&programs).unwrap();
        let file = format!("{program}{}", std::env::consts::EXE_SUFFIX);
        fs::write(programs.join(file), "").unwrap();
        let ran = std::process::Command::new(std::env::current_exe().unwrap())
            .args([
                "station::server::placement_tests::a_harness_in_the_users_own_programs_starts_on_a_station_whose_path_lacks_them",
                "--exact",
                "--nocapture",
            ])
            .env(CHILD, "1")
            .env("HOME", home.path())
            .env("USERPROFILE", home.path())
            .output()
            .unwrap();
        let said = String::from_utf8_lossy(&ran.stdout).into_owned()
            + &String::from_utf8_lossy(&ran.stderr);
        assert!(ran.status.success(), "{said}");
        assert!(said.contains("1 passed"), "the test ran: {said}");
        return;
    }
    let root = tempfile::tempdir().unwrap();
    for (key, env) in [
        ("users-programs", String::new()),
        (
            "users-programs-own-path",
            format!("env = {{ PATH = {:?} }}\n", root.path().to_string_lossy()),
        ),
    ] {
        let state = empty_book(
            &root.path().join(key),
            &format!(
                "[agent.007]\nhandler = \"mock-program\"\n{env}\
                 [agent.007.handler_settings]\nprogram = \"{program}\"\nkey = \"{key}\"\n"
            ),
        );
        let brief = named_brief(key, "007");
        state.intake.submit_brief(&brief).unwrap();
        schedule_intake_once(&state);
        schedule_queued_once(&state).await;
        super::tests::wait_for_state(&state, &brief.key(), MissionState::Blocked).await;
        assert_eq!(counts(key, |counts| counts.starts), 1, "{key}");
        state.stopping.store(true, Ordering::Release);
    }
}

/// A Mission whose start fails for the same reason `[scheduler] start_report_after` times in a row
/// is put in front of the Operation's charge and a person in one Report, which names the reason and
/// what to do; the tries go on, no second Report is filed, and it closes when the Mission starts.
#[tokio::test]
async fn a_mission_that_cannot_start_for_a_lasting_reason_is_reported_once_and_the_report_closes() {
    use crate::directorates::registry::reports::{ReportFilter, ReportState};
    let root = tempfile::tempdir().unwrap();
    let key = "never-starts";
    let mut state = empty_book(root.path(), &program_agent(&format!("key = \"{key}\"")));
    refuse_starts(key, Some("the harness is out of order"));
    let mut limits = StationLimits::default();
    limits.scheduler.start_report_after = 3;
    state.station = state.station.clone().into_builder().limits(limits).build();
    let brief = named_brief("never-starts", "007");
    state.intake.submit_brief(&brief).unwrap();
    schedule_intake_once(&state);
    let reports = |state: &DaemonState| {
        state
            .intake
            .reports(&ReportFilter::all().of_kind("start_blocked"))
            .unwrap()
    };
    for round in 1..=4 {
        schedule_queued_once(&state).await;
        // The wait between tries is not what is tried here.
        state.retry_after.lock().unwrap().clear();
        match round {
            1 | 2 => assert!(reports(&state).is_empty(), "round {round}"),
            _ => {
                let filed = reports(&state);
                assert_eq!(filed.len(), 1, "round {round}: {filed:?}");
                assert_eq!(filed[0].state, ReportState::Open);
                assert!(
                    filed[0].text.contains("the harness is out of order"),
                    "the reason: {}",
                    filed[0].text
                );
                assert!(filed[0].text.contains("cancel the Mission"), "what to do");
            }
        }
    }
    assert_eq!(counts(key, |counts| counts.starts), 4, "the tries go on");
    let mission = super::tests::mission_state(&state, &brief.key());
    assert_eq!(mission.state, MissionState::Queued);

    // The Mission leaves the queue (it started, or was cancelled): its Report ends with it.
    forget_start_failures(&state, |id| id == brief.key());
    let ended = reports(&state);
    assert_eq!(ended[0].state, ReportState::Closed, "{ended:?}");
    state.stopping.store(true, Ordering::Release);
}

/// The Report outlives the Station that filed it: started again, the Station closes it when the
/// Mission starts at once, and one a person closed is not opened again by the next failure.
#[tokio::test]
async fn a_start_report_is_closed_after_a_restart_and_a_person_s_closing_stands() {
    use crate::directorates::registry::reports::{ReportFilter, ReportResolution, ReportState};
    let root = tempfile::tempdir().unwrap();
    let mut state = empty_book(root.path(), &program_agent("key = \"restarts\""));
    refuse_starts("restarts", Some("the harness is out of order"));
    let mut limits = StationLimits::default();
    limits.scheduler.start_report_after = 1;
    state.station = state.station.clone().into_builder().limits(limits).build();
    let brief = named_brief("restarts", "007");
    state.intake.submit_brief(&brief).unwrap();
    schedule_intake_once(&state);
    let report = |state: &DaemonState| {
        state
            .intake
            .reports(&ReportFilter::all().of_kind("start_blocked"))
            .unwrap()
            .remove(0)
    };
    schedule_queued_once(&state).await;
    assert_eq!(report(&state).state, ReportState::Open);
    // What the Station knew of its tries is gone with the process.
    let restarted = || {
        START_SAME
            .lock()
            .unwrap()
            .retain(|(daemon, _), _| *daemon != daemon_key(&state));
    };
    restarted();
    let mission = super::tests::mission_state(&state, &brief.key());
    start_worked(&state, &mission);
    assert_eq!(report(&state).state, ReportState::Closed);

    // It fails again: the Station opens what the Station closed.
    state.retry_after.lock().unwrap().clear();
    schedule_queued_once(&state).await;
    assert_eq!(report(&state).state, ReportState::Open);
    let id = report(&state).id;
    state
        .intake
        .change_report(&id, &mut |report| {
            report.state = ReportState::Closed;
            report.resolution = Some(ReportResolution::new("alice", report.updated));
            Ok(())
        })
        .unwrap();
    state.retry_after.lock().unwrap().clear();
    schedule_queued_once(&state).await;
    assert_eq!(
        report(&state).state,
        ReportState::Closed,
        "a person has seen it"
    );
    state.stopping.store(true, Ordering::Release);
}

/// A Mission that waits for a place in its Operation, or for an account at its limit, is not one that
/// cannot start: nobody is told.
#[tokio::test]
async fn a_mission_that_waits_its_turn_is_not_reported() {
    use crate::directorates::registry::reports::ReportFilter;
    let root = tempfile::tempdir().unwrap();
    // Missions 1 and 2 are queued, and the Operation runs one at a time.
    let mut state = test_state(
        root.path(),
        "max_concurrent = 1\n",
        "[agent.007]\nhandler = \"mock-agent\"\n",
    );
    let mut limits = StationLimits::default();
    limits.scheduler.start_report_after = 1;
    state.station = state.station.clone().into_builder().limits(limits).build();
    for _ in 0..3 {
        schedule_queued_once(&state).await;
        state.retry_after.lock().unwrap().clear();
    }
    state.stopping.store(true, Ordering::Release);
    let waiting = super::tests::mission_state(&state, "mission-2");
    assert_eq!(waiting.state, MissionState::Queued);
    assert!(waits_its_turn(&state, &waiting));
    assert!(
        state
            .intake
            .reports(&ReportFilter::all())
            .unwrap()
            .is_empty()
    );

    // An account at its limit, too, comes back by itself.
    let agent = state.roster.agent(Some("G"), "007").unwrap();
    assert!(!routes::waits_for_an_account(&state, Some("G"), &agent));
    let pool = routes::implicit_pool(&agent.id, &agent.route_list()[0]);
    let account = crate::directorates::registry::accounts::AccountRef::new(pool.id(), "login");
    state
        .intake
        .limit_account(&account, state.clock.now() as f64 + 600.0)
        .unwrap();
    assert!(routes::waits_for_an_account(&state, Some("G"), &agent));
}

/// With `[scheduler] start_report_after` at `0` nothing is filed, however often a start fails.
#[tokio::test]
async fn no_report_is_filed_for_a_mission_that_cannot_start_when_the_setting_is_zero() {
    use crate::directorates::registry::reports::ReportFilter;
    let root = tempfile::tempdir().unwrap();
    let mut state = empty_book(
        root.path(),
        &program_agent(
            "program = \"ai6-test-harness-nowhere\"
key = \"quiet\"",
        ),
    );
    let mut limits = StationLimits::default();
    limits.scheduler.start_report_after = 0;
    state.station = state.station.clone().into_builder().limits(limits).build();
    state
        .intake
        .submit_brief(&named_brief("quiet", "007"))
        .unwrap();
    schedule_intake_once(&state);
    for _ in 0..6 {
        schedule_queued_once(&state).await;
        state.retry_after.lock().unwrap().clear();
    }
    assert!(
        state
            .intake
            .reports(&ReportFilter::all().of_kind("start_blocked"))
            .unwrap()
            .is_empty()
    );
    state.stopping.store(true, Ordering::Release);
}

/// An MCP server of the Agent's loadout whose command its PATH does not reach is found at
/// placement: the brief waits, once, with the reason, and is placed when the command is there.
#[tokio::test]
async fn a_missing_mcp_command_is_a_waiting_reason() {
    let root = tempfile::tempdir().unwrap();
    let bin = root.path().join("bin");
    fs::create_dir_all(&bin).unwrap();
    let mut state = empty_book(root.path(), "[agent.007]\nhandler = \"mock-agent\"\n");
    let catalog = crate::directorates::q::LoadoutCatalog::from_text(
        crate::bootstrap::format::Format::Toml,
        &format!(
            "[loadout.007]\nenv = {{ PATH = {:?} }}\nmcp = [\"files\"]\n\
             [mcp.files]\ncommand = [\"ai6-test-mcp-nowhere\", \"--stdio\"]\n",
            bin.to_string_lossy()
        ),
    )
    .unwrap();
    state.station = state
        .station
        .clone()
        .into_builder()
        .loadouts(catalog)
        .build();
    let mut brief = named_brief("mcp-missing", "007");
    brief.data.loadouts = Some(vec!["007".to_owned()]);
    state.intake.submit_brief(&brief).unwrap();

    schedule_intake_once(&state);
    schedule_intake_once(&state);
    let filed = state.intake.filed_brief(&brief.key()).unwrap().unwrap();
    assert_eq!(
        filed.state,
        crate::BriefState::New,
        "it is neither placed nor failed"
    );
    let reasons = waits_for(&state, &brief.key());
    assert_eq!(reasons.len(), 1, "{reasons:?}");
    assert!(
        reasons[0]
            .contains("MCP server \"files\" command \"ai6-test-mcp-nowhere\" is not on its PATH"),
        "{}",
        reasons[0]
    );

    let file = if cfg!(windows) {
        "ai6-test-mcp-nowhere.exe"
    } else {
        "ai6-test-mcp-nowhere"
    };
    fs::write(bin.join(file), "").unwrap();
    schedule_intake_once(&state);
    let filed = state.intake.filed_brief(&brief.key()).unwrap().unwrap();
    assert_eq!(
        filed.state,
        crate::BriefState::Claimed,
        "placed once the command is there"
    );
}

#[tokio::test]
async fn a_harness_on_the_agents_own_path_starts() {
    let root = tempfile::tempdir().unwrap();
    let bin = root.path().join("bin");
    fs::create_dir_all(&bin).unwrap();
    let file = if cfg!(windows) {
        "ai6-test-harness.exe"
    } else {
        "ai6-test-harness"
    };
    fs::write(bin.join(file), "").unwrap();
    let key = "on-path";
    let agents = format!(
        "[agent.007]\nhandler = \"mock-program\"\nenv = {{ PATH = {:?} }}\n\
         [agent.007.handler_settings]\nprogram = \"ai6-test-harness\"\nkey = \"{key}\"\n",
        bin.to_string_lossy()
    );
    let state = empty_book(root.path(), &agents);
    let brief = named_brief("harness-found", "007");
    state.intake.submit_brief(&brief).unwrap();
    schedule_intake_once(&state);
    schedule_queued_once(&state).await;
    super::tests::wait_for_state(&state, &brief.key(), MissionState::Blocked).await;
    assert_eq!(counts(key, |counts| counts.starts), 1);
    state.stopping.store(true, Ordering::Release);
}

/// Whether `path` is a file a process can run: an executable bit, or `.exe`.
fn is_a_program(path: &Path) -> bool {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        path.metadata()
            .is_ok_and(|meta| meta.permissions().mode() & 0o111 != 0)
    }
    #[cfg(not(unix))]
    {
        path.extension()
            .is_some_and(|ext| ext.eq_ignore_ascii_case("exe"))
    }
}

/// A program on the Station's own PATH, in a directory a process given no PATH would not look in:
/// what a first start's seeding finds (the Agent it writes sets no `env`).
fn program_only_the_stations_path_reaches() -> Option<String> {
    let default_dirs: Vec<std::path::PathBuf> =
        std::env::split_paths(crate::directorates::section_00::programs::NO_PATH_SEARCH).collect();
    let path = std::env::var_os("PATH")?;
    std::env::split_paths(&path)
        .filter(|dir| !default_dirs.contains(dir))
        .flat_map(|dir| fs::read_dir(dir).into_iter().flatten().flatten())
        .map(|entry| entry.path())
        .filter(|path| path.is_file() && is_a_program(path))
        .filter_map(|path| path.file_stem()?.to_str().map(str::to_owned))
        .find(|name| {
            crate::directorates::section_00::programs::find_program(
                name,
                &std::collections::BTreeMap::from([(
                    "PATH".to_owned(),
                    crate::directorates::section_00::programs::NO_PATH_SEARCH.to_owned(),
                )]),
            )
            .is_none()
        })
}

/// An Agent that sets no PATH (as the Agent a first start seeds) starts a harness the Station
/// found on its own PATH: it is looked for, and started, with that PATH.
#[tokio::test]
async fn an_agent_with_no_path_starts_a_harness_on_the_stations_own_path() {
    let Some(program) = program_only_the_stations_path_reaches() else {
        return;
    };
    let root = tempfile::tempdir().unwrap();
    let key = "stations-path";
    let state = empty_book(
        root.path(),
        &program_agent(&format!("program = {program:?}\nkey = \"{key}\"")),
    );
    let brief = named_brief("stations-path", "007");
    state.intake.submit_brief(&brief).unwrap();
    schedule_intake_once(&state);
    schedule_queued_once(&state).await;
    super::tests::wait_for_state(&state, &brief.key(), MissionState::Blocked).await;
    assert_eq!(counts(key, |counts| counts.starts), 1);
    state.stopping.store(true, Ordering::Release);
}

/// A Station whose check-in comes every 100 ms and is dark after a second of silence, with a
/// route whose handler takes `models_ms` to list its models.
fn slow_listing_state(root: &Path, key: &str, models_ms: u64) -> DaemonState {
    let agents = format!(
        "[agent.009]\n[[agent.009.route]]\nhandler = \"mock-program\"\nmodel = \"slow\"\n\
         handler_settings = {{ models_ms = {models_ms}, key = \"{key}\" }}\n"
    );
    let mut state = test_state(root, "", &agents);
    state.missions = Arc::new(Mutex::new(MissionStore::default()));
    let mut limits = StationLimits::default();
    limits.scheduler.check_in = Seconds(Duration::from_millis(100));
    limits.scheduler.interval = Seconds(Duration::from_millis(20));
    limits.accounts.model_probe_timeout = TimeLimit::UNBOUNDED;
    state.station = state.station.clone().into_builder().limits(limits).build();
    let mut registry = RegistryLimits::default();
    registry.stations.gone_dark_after = Seconds(Duration::from_secs(1));
    state.intake = Arc::new(
        FileRegistry::builder(root.join("registry"))
            .limits(registry)
            .build(),
    );
    state
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_model_listing_slower_than_going_dark_leaves_the_check_ins_on_time() {
    let root = tempfile::tempdir().unwrap();
    let key = "slow-beat";
    let state = slow_listing_state(root.path(), key, 0);
    HELD.lock().unwrap().insert(key.to_owned());
    let running = tokio::spawn(scheduler_loop(state.clone()));
    // Counted, not timed: while the listing is held, check-ins must keep coming. A check-in the
    // listing blocked would never advance, and this would stop at the deadline.
    let seen = |state: &DaemonState| {
        state
            .intake
            .stations(Duration::MAX)
            .unwrap()
            .into_iter()
            .find(|record| record.station() == "test")
            .map(|record| record.seen())
    };
    let mut beats = 0;
    let mut last = None;
    let waiting = tokio::time::timeout(Duration::from_secs(120), async {
        while counts(key, |counts| counts.listing) == 0 || beats < 5 {
            tokio::time::sleep(Duration::from_millis(20)).await;
            if counts(key, |counts| counts.listing) == 0 {
                continue;
            }
            let now = seen(&state);
            if now.is_some() && now != last {
                if last.is_some() {
                    beats += 1;
                }
                last = now;
            }
        }
    })
    .await;
    let listing = counts(key, |counts| counts.listing);
    let found = state.models.found().len();
    HELD.lock().unwrap().remove(key);
    waiting.expect("the check-ins kept coming while the models were listed");
    assert_eq!(listing, 1, "the listing was still in flight");
    assert_eq!(found, 0, "and had not finished");
    tokio::time::timeout(Duration::from_secs(120), async {
        while !state
            .models
            .found()
            .iter()
            .any(|found| found.agent.as_deref() == Some("009"))
        {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .expect("the look finished once the listing was released");
    state.stopping.store(true, Ordering::Release);
    let _ = running.await;
}

#[test]
fn a_listing_that_does_not_answer_in_time_keeps_what_was_found_before() {
    let root = tempfile::tempdir().unwrap();
    let mut state = slow_listing_state(root.path(), "slow-kept", 0);
    models::look(&state);
    let before = state.models.found();
    assert_eq!(before.len(), 1);
    assert!(before[0].options.models.is_known());

    let mut limits = state.station.limits().clone();
    limits.accounts.model_probe_timeout = TimeLimit::at(Duration::from_millis(50));
    state.station = state.station.clone().into_builder().limits(limits).build();
    // Held until `look` has returned, so returning is not waiting for the listing.
    HELD.lock().unwrap().insert("slow-kept".to_owned());
    models::look(&state);
    HELD.lock().unwrap().remove("slow-kept");
    assert_eq!(state.models.found(), before, "the list it had is kept");

    // Nothing found before, and nothing in time: unknown, saying so.
    let other = tempfile::tempdir().unwrap();
    let mut fresh = slow_listing_state(other.path(), "slow-unknown", 0);
    let mut limits = fresh.station.limits().clone();
    limits.accounts.model_probe_timeout = TimeLimit::at(Duration::from_millis(50));
    fresh.station = fresh.station.clone().into_builder().limits(limits).build();
    HELD.lock().unwrap().insert("slow-unknown".to_owned());
    models::look(&fresh);
    HELD.lock().unwrap().remove("slow-unknown");
    let found = fresh.models.found();
    assert!(!found[0].options.any_known());
    assert!(
        matches!(
            &found[0].options.models,
            Answer::Unknown { reason } if reason.contains("did not answer within")
        ),
        "{found:?}"
    );
}

#[test]
fn a_look_asks_no_more_handlers_at_once_than_model_probes() {
    let root = tempfile::tempdir().unwrap();
    let key = "probes-at-once";
    let routes: String = (0..5)
        .map(|n| {
            format!(
                "[[agent.009.route]]\nhandler = \"mock-program\"\nmodel = \"m{n}\"\n\
                 handler_settings = {{ models_ms = 200, key = \"{key}\" }}\n"
            )
        })
        .collect();
    let mut state = test_state(root.path(), "", &format!("[agent.009]\n{routes}"));
    let mut limits = StationLimits::default();
    limits.accounts.model_probes = Limit::at(2);
    state.station = state.station.clone().into_builder().limits(limits).build();
    models::look(&state);
    assert_eq!(state.models.found().len(), 5);
    assert_eq!(counts(key, |counts| counts.most_listing), 2);
}

/// A Station whose Headquarters settles an unconfirmed cancel after `settle_after`.
#[cfg(feature = "publisher")]
fn settling_state(root: &Path, settle_after: Duration) -> DaemonState {
    let mut state = empty_book(root, "[agent.007]\nhandler = \"mock-agent\"\n");
    let mut registry = RegistryLimits::default();
    registry.briefs.cancel_settle_after = Seconds(settle_after);
    state.intake = Arc::new(
        FileRegistry::builder(root.join("registry"))
            .limits(registry)
            .build(),
    );
    state
}

/// What a wedged Mission's brief looks like: its Station renews the lease every pass for as long
/// as its Mission has not ended, and nothing else ends it. A cancel the Station never confirms is
/// settled by Headquarters once `cancel_settle_after` has passed, and the Station, finding the
/// brief settled, stops the Mission.
#[cfg(feature = "publisher")]
#[tokio::test]
async fn a_cancel_its_station_never_confirms_settles_the_brief_after_the_setting() {
    let root = tempfile::tempdir().unwrap();
    let state = settling_state(root.path(), Duration::from_secs(300));
    let brief = named_brief("wedged", "007");
    let key = brief.key();
    state.intake.submit_brief(&brief).unwrap();
    schedule_intake_once(&state);
    state
        .missions
        .lock()
        .unwrap()
        .transition(&key, MissionState::Working)
        .unwrap();
    let first = state.intake.lease(&key).unwrap().unwrap().expires();
    for _ in 0..3 {
        std::thread::sleep(Duration::from_millis(20));
        schedule_intake_once(&state);
    }
    assert!(
        state.intake.lease(&key).unwrap().unwrap().expires() >= first,
        "its Station keeps the lease"
    );
    assert_eq!(
        state.intake.filed_brief(&key).unwrap().unwrap().state,
        crate::BriefState::Claimed
    );

    // Asked a moment ago: not yet.
    assert!(state.intake.request_cancel(&key, unix_now()).unwrap());
    schedule_intake_once(&state);
    assert_eq!(
        state.intake.filed_brief(&key).unwrap().unwrap().state,
        crate::BriefState::Claimed
    );

    // The first request is the one that counts; one that old is settled.
    let other = tempfile::tempdir().unwrap();
    let state = settling_state(other.path(), Duration::from_secs(300));
    state.intake.submit_brief(&brief).unwrap();
    schedule_intake_once(&state);
    state
        .missions
        .lock()
        .unwrap()
        .transition(&key, MissionState::Working)
        .unwrap();
    assert!(
        state
            .intake
            .request_cancel(&key, unix_now() - 301.0)
            .unwrap()
    );
    assert!(state.intake.request_cancel(&key, unix_now()).unwrap());
    schedule_intake_once(&state);
    let filed = state.intake.filed_brief(&key).unwrap().unwrap();
    assert_eq!(filed.state, crate::BriefState::Failed);
    let outcome = filed.outcome.unwrap();
    assert_eq!(outcome.reason(), Some(controls::CANCEL_UNCONFIRMED));
    assert_eq!(
        outcome
            .as_ended()
            .and_then(|ended| ended.station.as_deref()),
        Some("test")
    );
    assert!(
        state.intake.lease(&key).unwrap().is_none(),
        "the lease is released"
    );
    assert!(state.intake.cancel_requests().unwrap().is_empty());

    controls::stop_settled(&state).await;
    assert_eq!(
        super::tests::mission_state(&state, &key).state,
        MissionState::Abandoned
    );
}

#[cfg(feature = "publisher")]
#[tokio::test]
async fn a_mission_retried_after_its_settlement_runs_on() {
    let root = tempfile::tempdir().unwrap();
    let state = settling_state(root.path(), Duration::ZERO);
    let brief = named_brief("retried", "007");
    let key = brief.key();
    state.intake.submit_brief(&brief).unwrap();
    schedule_intake_once(&state);
    assert!(state.intake.request_cancel(&key, unix_now()).unwrap());
    schedule_intake_once(&state);
    assert_eq!(
        state.intake.filed_brief(&key).unwrap().unwrap().state,
        crate::BriefState::Failed
    );
    // The Mission had a Run the settlement did not name: a later run.
    {
        let mut missions = state.missions.lock().unwrap();
        missions.transition(&key, MissionState::Working).unwrap();
        missions
            .attach_run(&key, RunId::try_new("provider-id-later").unwrap())
            .unwrap();
    }
    controls::stop_settled(&state).await;
    assert_eq!(
        super::tests::mission_state(&state, &key).state,
        MissionState::Working
    );
}

#[cfg(feature = "publisher")]
const ROLE_AGENTS: &str = "[agent.007]\nhandler = \"mock-agent\"\npriority = 5\n\
                           roles = [\"case-officer\"]\n\
                           [agent.008]\nhandler = \"mock-agent\"\nroles = [\"case-officer\"]\n";

/// A failed Mission of Agent 007 in role `case-officer`.
#[cfg(feature = "publisher")]
fn failed_case(state: &DaemonState) {
    let mut missions = state.missions.lock().unwrap();
    missions
        .create(
            MissionId::try_new("mission-case").unwrap(),
            Some("G".to_owned()),
            "work the case".to_owned(),
            Some("007".to_owned()),
            Some("case-officer".to_owned()),
        )
        .unwrap();
    missions
        .transition("mission-case", MissionState::Failed)
        .unwrap();
}

#[cfg(feature = "publisher")]
fn retry_case() -> ai6_diptel::MissionControl {
    ai6_diptel::MissionControl::new(
        ai6_diptel::ControlId::new("control-retry").unwrap(),
        ai6_diptel::OperationId::new("G").unwrap(),
        ai6_diptel::MissionId::new("mission-case").unwrap(),
        ai6_diptel::ControlAction::Retry,
    )
}

#[cfg(feature = "publisher")]
#[tokio::test]
async fn a_retry_goes_to_the_agent_the_roster_gives_now() {
    let root = tempfile::tempdir().unwrap();
    let mut state = test_state(root.path(), "", ROLE_AGENTS);
    failed_case(&state);
    // 007 is stripped of the role and drops to priority 1.
    fs::write(
        root.path().join("agents.toml"),
        ROLE_AGENTS.replace(
            "priority = 5\nroles = [\"case-officer\"]",
            "priority = 1\nroles = []",
        ),
    )
    .unwrap();
    state.roster = Arc::new(Roster::read_dir(root.path()).unwrap());

    let outcome = controls::apply(&state, &retry_case()).await;
    assert_eq!(outcome.outcome, "applied", "{:?}", outcome.reason);
    let retried = super::tests::mission_state(&state, "mission-case");
    assert_eq!(retried.state, MissionState::Queued);
    assert_eq!(retried.agent_id.as_deref(), Some("008"));
}

#[cfg(feature = "publisher")]
#[tokio::test]
async fn a_retry_keeps_its_agent_while_it_ranks_first_and_names_one_when_asked() {
    let root = tempfile::tempdir().unwrap();
    let state = test_state(root.path(), "", ROLE_AGENTS);
    failed_case(&state);
    assert_eq!(
        controls::apply(&state, &retry_case()).await.outcome,
        "applied"
    );
    assert_eq!(
        super::tests::mission_state(&state, "mission-case")
            .agent_id
            .as_deref(),
        Some("007")
    );

    state
        .missions
        .lock()
        .unwrap()
        .transition("mission-case", MissionState::Failed)
        .unwrap();
    let named = retry_case().into_builder().agent("008").unwrap().build();
    assert_eq!(controls::apply(&state, &named).await.outcome, "applied");
    assert_eq!(
        super::tests::mission_state(&state, "mission-case")
            .agent_id
            .as_deref(),
        Some("008"),
        "a named Agent is taken as named"
    );
}

#[cfg(feature = "publisher")]
#[tokio::test]
async fn a_retry_no_agent_can_take_is_refused_with_the_reason() {
    let root = tempfile::tempdir().unwrap();
    let mut state = test_state(root.path(), "", ROLE_AGENTS);
    failed_case(&state);
    fs::write(
        root.path().join("agents.toml"),
        "[agent.007]\nhandler = \"mock-agent\"\n",
    )
    .unwrap();
    state.roster = Arc::new(Roster::read_dir(root.path()).unwrap());
    let outcome = controls::apply(&state, &retry_case()).await;
    assert_eq!(outcome.outcome, "rejected");
    assert!(
        outcome
            .reason
            .as_deref()
            .is_some_and(|reason| reason.starts_with("no Agent can take the retry")),
        "{:?}",
        outcome.reason
    );
}

/// A brief of `G` for Agent 007 that the Registry filed `failed`, in no Station's book.
#[cfg(feature = "publisher")]
fn failed_before_booking(state: &DaemonState, id: &str) -> String {
    let brief = named_brief(id, "007");
    let key = brief.key();
    state.intake.submit_brief(&brief).unwrap();
    state.intake.claim_new(Some(&key)).unwrap().unwrap();
    let outcome = crate::MissionOutcome::failed("Agent 007 has no PATH in its environment");
    assert!(
        state
            .intake
            .finish(&brief, &outcome, false, None, None)
            .unwrap()
    );
    assert!(state.missions.lock().unwrap().get(&key).is_none());
    key
}

#[cfg(feature = "publisher")]
fn retry_of(key: &str) -> ai6_diptel::MissionControl {
    ai6_diptel::MissionControl::new(
        ai6_diptel::ControlId::new(format!("control-retry-{key}")).unwrap(),
        ai6_diptel::OperationId::new("G").unwrap(),
        ai6_diptel::MissionId::new(key).unwrap(),
        ai6_diptel::ControlAction::Retry,
    )
}

#[cfg(feature = "publisher")]
#[tokio::test]
async fn a_mission_failed_before_start_is_retried_from_the_registry() {
    let root = tempfile::tempdir().unwrap();
    let state = test_state(root.path(), "", ROLE_AGENTS);
    let key = failed_before_booking(&state, "failed-early");

    let outcome = controls::apply(&state, &retry_of(&key)).await;
    assert_eq!(outcome.outcome, "applied", "{:?}", outcome.reason);
    let filed = state.intake.filed_brief(&key).unwrap().unwrap();
    assert_eq!(
        filed.state,
        crate::BriefState::New,
        "the brief is queued again"
    );
    assert_eq!(filed.runs, 0);
    assert!(filed.outcome.is_none());
    assert_eq!(filed.brief.agent.as_deref(), Some("007"));

    // The same rights as any retry: another Operation's control, a Mission that did not fail and an
    // Agent the roster does not have are refused.
    let other = ai6_diptel::MissionControl::new(
        ai6_diptel::ControlId::new("control-other").unwrap(),
        ai6_diptel::OperationId::new("Q").unwrap(),
        ai6_diptel::MissionId::new(key.as_str()).unwrap(),
        ai6_diptel::ControlAction::Retry,
    );
    assert_eq!(controls::apply(&state, &other).await.outcome, "rejected");
    assert_eq!(
        controls::apply(&state, &retry_of(&key)).await.outcome,
        "rejected",
        "a queued brief is not retried"
    );
    let second = failed_before_booking(&state, "failed-again");
    let unknown = retry_of(&second)
        .into_builder()
        .agent("999")
        .unwrap()
        .build();
    let refused = controls::apply(&state, &unknown).await;
    assert_eq!(refused.outcome, "rejected");
    assert_eq!(
        state.intake.filed_brief(&second).unwrap().unwrap().state,
        crate::BriefState::Failed
    );
    let named = retry_of(&second)
        .into_builder()
        .agent("008")
        .unwrap()
        .build();
    assert_eq!(controls::apply(&state, &named).await.outcome, "applied");
    assert_eq!(
        state
            .intake
            .filed_brief(&second)
            .unwrap()
            .unwrap()
            .brief
            .agent
            .as_deref(),
        Some("008")
    );
}

/// The brief's lease lapses and the Registry queues it again, as when another Station may take it.
fn lapse_the_lease(state: &DaemonState, key: &str) {
    assert!(
        state
            .intake
            .renew(key, "test", Duration::from_nanos(1))
            .unwrap()
    );
    let lapsed = loop {
        if let Some(lease) = state.intake.expired().unwrap().into_iter().next() {
            break lease;
        }
        std::thread::sleep(Duration::from_millis(5));
    };
    state.intake.recover(&lapsed, 5, "test").unwrap().unwrap();
}

fn dropped_events(state: &DaemonState) -> usize {
    state
        .intake
        .timeline_events("G")
        .unwrap()
        .into_iter()
        .filter(|event| event.kind == "mission" && event.action == "dropped")
        .count()
}

/// A brief back in the Registry queue is no claim of this Station: its entry is dropped once.
#[tokio::test]
async fn an_entry_whose_brief_went_back_to_the_queue_is_dropped_once() {
    let root = tempfile::tempdir().unwrap();
    let (state, key) = placed_on_a_durable_book(root.path(), "pinned-requeued");
    lapse_the_lease(&state, &key);
    assert_eq!(
        state.intake.filed_brief(&key).unwrap().unwrap().state,
        crate::BriefState::New
    );

    schedule_queued_once(&state).await;
    assert!(state.missions.lock().unwrap().get(&key).is_none());
    assert_eq!(dropped_events(&state), 1);
    schedule_queued_once(&state).await;
    assert_eq!(dropped_events(&state), 1, "logged once");
}

/// A safe house provider that is not there stays missing: the brief fails once with the reason.
#[tokio::test]
async fn a_missing_safe_house_provider_fails_the_brief_once_with_its_reason() {
    let root = tempfile::tempdir().unwrap();
    let (mut state, key) = placed_on_a_durable_book(root.path(), "pinned-nohouse");
    fs::write(
        root.path().join("operations.toml"),
        format!(
            "[operation.G]\npath = {:?}\nroster = [\"007\"]\n\
             [operation.G.workspace]\nprovider = \"no-such-safehouse\"\n",
            root.path().join("checkout").to_string_lossy()
        ),
    )
    .unwrap();
    state.roster = Arc::new(Roster::read_dir(root.path()).unwrap());

    schedule_queued_once(&state).await;
    let mission = super::tests::mission_state(&state, &key);
    assert_eq!(mission.state, MissionState::Failed, "{:?}", mission.failure);
    assert!(mission.failure.unwrap().contains("no-such-safehouse"));
    assert!(state.retry_after.lock().unwrap().is_empty());
    assert!(
        !state
            .intake
            .runs()
            .unwrap()
            .iter()
            .any(|record| record.mission_id == key),
        "a start that failed leaves no Run record"
    );
    assert!(schedule_intake_once(&state));
    assert_eq!(
        state.intake.filed_brief(&key).unwrap().unwrap().state,
        crate::BriefState::Failed
    );
}

#[test]
fn start_retries_back_off_to_their_bound() {
    let delays: Vec<u64> = (1..=9)
        .map(|failures| {
            Backoff::doubling(Duration::from_secs(5), Duration::from_secs(600))
                .wait_after(failures)
                .as_secs()
        })
        .collect();
    assert_eq!(delays, [5, 10, 20, 40, 80, 160, 320, 600, 600]);
    assert_eq!(
        Backoff::doubling(Duration::ZERO, Duration::from_secs(600)).wait_after(40),
        Duration::ZERO,
        "no floor"
    );
    assert_eq!(
        Backoff::doubling(Duration::from_secs(5), Duration::from_secs(2)).wait_after(1),
        Duration::from_secs(2),
        "the bound wins"
    );
}

#[tokio::test]
async fn a_failing_start_waits_longer_each_time() {
    let root = tempfile::tempdir().unwrap();
    let (mut state, key) = placed_on_a_durable_book(root.path(), "pinned-backoff");
    fs::write(root.path().join("agents.toml"), "[agent.007]\n").unwrap();
    state.roster = Arc::new(Roster::read_dir(root.path()).unwrap());
    let mut waits = Vec::new();
    for _ in 0..3 {
        state.retry_after.lock().unwrap().clear();
        schedule_queued_once(&state).await;
        let at = *state.retry_after.lock().unwrap().get(&key).unwrap();
        waits.push(at.saturating_duration_since(Instant::now()).as_secs_f64());
    }
    // Each is up to half as long again: the spread's share of it.
    assert!(waits[0] <= 7.5 && waits[0] > 4.0, "{waits:?}");
    assert!(waits[1] > 9.0 && waits[2] > 19.0, "{waits:?}");
}

/// A brief settled while the Station was down is not resumed by the restart.
#[tokio::test]
async fn a_restart_does_not_resume_a_settled_brief() {
    let root = tempfile::tempdir().unwrap();
    let (state, key) = placed_on_a_durable_book(root.path(), "pinned-restart");
    super::tests::start_mission_by_id(&state, &key).await;
    let brief = state.intake.read_claimed(&key).unwrap().unwrap();
    state
        .intake
        .finish(
            &brief,
            &crate::MissionOutcome::failed("settled by an operator"),
            false,
            None,
            None,
        )
        .unwrap();
    state.runs.lock().unwrap().clear();
    // The mock harness may have moved the Mission on already; a restart finds it working.
    let _ = state
        .missions
        .lock()
        .unwrap()
        .transition(&key, MissionState::Working);
    assert_eq!(
        super::tests::mission_state(&state, &key).state,
        MissionState::Working
    );
    let mut recovered = MissionStore::open(root.path().join("missions.json")).unwrap();
    let pending = recover_startup_missions(&mut recovered).unwrap();
    *state.missions.lock().unwrap() = recovered;
    *state.startup_recovery.lock().unwrap() = pending;

    schedule_recovered_once(&state).await;
    assert!(state.startup_recovery.lock().unwrap().is_empty());
    assert!(state.runs.lock().unwrap().is_empty(), "nothing resumed");
    assert_eq!(
        super::tests::mission_state(&state, &key).state,
        MissionState::Abandoned
    );
}

/// A Mission whose Run record has ended is not waited on: its run is lost at restart.
#[tokio::test]
async fn a_restart_settles_a_mission_whose_run_is_gone() {
    let root = tempfile::tempdir().unwrap();
    let (state, key) = placed_on_a_durable_book(root.path(), "pinned-gone");
    super::tests::start_mission_by_id(&state, &key).await;
    let hold = run_hold(&state, &key).unwrap();
    state
        .intake
        .update_run(
            &hold.id,
            &state.station_id,
            hold.fence,
            RunUpdate::default().status(RunStatus::Ended),
        )
        .unwrap();
    state.runs.lock().unwrap().clear();
    // The mock harness may have moved the Mission on already; a restart finds it working.
    let _ = state
        .missions
        .lock()
        .unwrap()
        .transition(&key, MissionState::Working);
    assert_eq!(
        super::tests::mission_state(&state, &key).state,
        MissionState::Working
    );
    let mut recovered = MissionStore::open(root.path().join("missions.json")).unwrap();
    let pending = recover_startup_missions(&mut recovered).unwrap();
    *state.missions.lock().unwrap() = recovered;
    *state.startup_recovery.lock().unwrap() = pending;

    schedule_recovered_once(&state).await;
    assert!(state.startup_recovery.lock().unwrap().is_empty());
    let mission = super::tests::mission_state(&state, &key);
    assert!(
        matches!(
            mission.state,
            MissionState::Abandoned | MissionState::Failed
        ),
        "{:?}",
        mission.state
    );
}

fn queue_control(key: &str, action: ai6_diptel::ControlAction) -> ai6_diptel::MissionControl {
    ai6_diptel::MissionControl::new(
        ai6_diptel::ControlId::new(format!("c-{}", ai6_diptel::word_of(&action))).unwrap(),
        ai6_diptel::OperationId::new("G").unwrap(),
        ai6_diptel::MissionId::new(key.to_owned()).unwrap(),
        action,
    )
}

/// An operator clears a looping entry's wait, then ends it: its brief fails once with the reason.
#[cfg(feature = "publisher")]
#[tokio::test]
async fn a_queue_entry_is_reloaded_and_then_dropped_by_its_station() {
    let root = tempfile::tempdir().unwrap();
    let (mut state, key) = placed_on_a_durable_book(root.path(), "pinned-poisoned");
    fs::write(root.path().join("agents.toml"), "[agent.007]\n").unwrap();
    state.roster = Arc::new(Roster::read_dir(root.path()).unwrap());
    schedule_queued_once(&state).await;
    assert!(state.retry_after.lock().unwrap().contains_key(&key));
    let listed = queue_entries(&state);
    assert_eq!(listed.len(), 1);
    assert_eq!(listed[0].mission_id, key.as_str());
    assert_eq!(listed[0].failures, 1);
    assert!(
        listed[0]
            .waiting
            .as_deref()
            .is_some_and(|said| !said.is_empty()),
        "the entry says why its start failed: {:?}",
        listed[0]
    );

    let reloaded = controls::apply(
        &state,
        &queue_control(&key, ai6_diptel::ControlAction::Reload),
    )
    .await;
    assert_eq!(
        reloaded,
        crate::station::publisher::ControlOutcome::applied("queued")
    );
    assert!(state.retry_after.lock().unwrap().is_empty());

    let dropped = controls::apply(
        &state,
        &queue_control(&key, ai6_diptel::ControlAction::Drop),
    )
    .await;
    assert_eq!(
        dropped,
        crate::station::publisher::ControlOutcome::applied("failed")
    );
    let mission = super::tests::mission_state(&state, &key);
    assert_eq!(mission.state, MissionState::Failed);
    assert!(mission.failure.unwrap().contains("dropped"));
    assert!(queue_entries(&state).is_empty());
    let failed = failed_start_entries(&state);
    assert_eq!(failed.len(), 1);
    assert_eq!(failed[0].mission_id, key.as_str());
    assert!(failed[0].reason.as_deref().unwrap().contains("dropped"));
    assert!(schedule_intake_once(&state));
    assert_eq!(
        state.intake.filed_brief(&key).unwrap().unwrap().state,
        crate::BriefState::Failed
    );
}

/// The Unix second the Stations of these tests stand still at, 2030-03-17T17:46:40Z.
const STOPPED_CLOCK: i64 = 1_900_000_000;

/// A Station on Agent 007 of the mock program `key`, whose clock stands at [`STOPPED_CLOCK`], with
/// `missions` queued and never started.
fn standing_still(root: &Path, agents: &str, missions: &[&str]) -> DaemonState {
    let mut state = empty_book(root, agents);
    state.clock = Clock(Arc::new(|| STOPPED_CLOCK));
    for id in missions {
        let id = MissionId::try_new(*id).unwrap();
        let (operation, agent) = (Some("G".to_owned()), Some("007".to_owned()));
        let mut book = state.missions.lock().unwrap();
        book.create(id, operation, "work".to_owned(), agent, None)
            .unwrap();
    }
    state
}

/// How long after [`STOPPED_CLOCK`] each Mission is tried again, as the Registry keeps it.
fn kept_waits(state: &DaemonState) -> BTreeMap<String, f64> {
    let kind = crate::MissionWaitKind::Start;
    let kept = state.intake.station_mission_waits("test", kind).unwrap();
    kept.into_iter()
        .map(|wait| (wait.mission_id, wait.until.unwrap() - STOPPED_CLOCK as f64))
        .collect()
}

/// One cause fails many starts in one round: they do not all come back in one round.
#[tokio::test]
async fn missions_that_fail_to_start_together_come_back_apart() {
    let root = tempfile::tempdir().unwrap();
    let ids: Vec<String> = (0..10).map(|n| format!("apart-{n}")).collect();
    let ids: Vec<&str> = ids.iter().map(String::as_str).collect();
    let mut state = standing_still(root.path(), &program_agent("key = \"apart\""), &ids);
    refuse_starts("apart", Some("the harness fell over"));
    schedule_queued_once(&state).await;
    let waits = kept_waits(&state);
    assert_eq!(waits.len(), 10, "{waits:?}");
    assert!(
        waits.values().all(|wait| (5.0..=7.5).contains(wait)),
        "never sooner than the backoff, nor past its spread: {waits:?}"
    );
    let round = state.station.limits().scheduler.interval.0.as_secs_f64();
    let rounds: BTreeSet<u64> = waits.values().map(|wait| (wait / round) as u64).collect();
    assert!(rounds.len() >= 4, "they share {rounds:?}: {waits:?}");

    // The share is the owner's: none of it brings them back in step.
    let mut limits = StationLimits::default();
    limits.scheduler.retry_spread_permille = 0;
    state.station = state.station.clone().into_builder().limits(limits).build();
    state.retry_after.lock().unwrap().clear();
    schedule_queued_once(&state).await;
    let waits = kept_waits(&state);
    assert!(waits.values().all(|wait| *wait == 10.0), "{waits:?}");
    state.stopping.store(true, Ordering::Release);
}

/// A start the provider refuses until a time it names is not tried before: not after a few seconds,
/// and not at that very second, where its clock and this one may differ.
#[tokio::test]
async fn a_start_refused_by_a_limit_waits_for_the_reset_the_error_names() {
    let agent = program_agent("key = \"limited\"");
    for (said, at_least) in [
        (
            "usage limit reached, resets at: 2030-03-17T18:46:40Z",
            3_615.0,
        ),
        ("Error 429: rate limit, retry after 90 seconds", 90.0),
        // A reset that is past says nothing of when it lifts.
        ("usage limit reached, resets at: 2030-03-17T16:46:40Z", 5.0),
    ] {
        let root = tempfile::tempdir().unwrap();
        let state = standing_still(root.path(), &agent, &["limited-1"]);
        refuse_starts("limited", Some(said));
        schedule_queued_once(&state).await;
        let wait = kept_waits(&state)["limited-1"];
        assert!(
            (at_least..=at_least + 2.5).contains(&wait),
            "{said}: {wait}"
        );
        state.stopping.store(true, Ordering::Release);
    }
}

/// A limit closes one route: an Agent with a second one is tried on it after the usual wait.
#[tokio::test]
async fn a_start_refused_by_a_limit_does_not_hold_an_agent_with_another_route() {
    let root = tempfile::tempdir().unwrap();
    let route = |model: &str| {
        format!(
            "[[agent.007.route]]\nhandler = \"mock-program\"\nmodel = \"{model}\"\n\
             handler_settings = {{ key = \"routed-limit\" }}\n"
        )
    };
    let agents = format!("[agent.007]\n{}{}", route("first"), route("second"));
    let state = standing_still(root.path(), &agents, &["routed-1"]);
    let said = "usage limit reached, resets at: 2030-03-17T18:46:40Z";
    refuse_starts("routed-limit", Some(said));
    schedule_queued_once(&state).await;
    let wait = kept_waits(&state)["routed-1"];
    assert!((5.0..=7.5).contains(&wait), "{wait}");
    state.stopping.store(true, Ordering::Release);
}

/// A restart is no reason to try a failed start at once, nor to count its failures from one.
#[tokio::test]
async fn a_restart_keeps_how_long_a_failed_start_waits_and_how_often_it_failed() {
    use crate::directorates::registry::mission_waits::{MissionWait, MissionWaitKind};
    let root = tempfile::tempdir().unwrap();
    let mut state = empty_book(root.path(), &program_agent("key = \"kept-wait\""));
    state.clock = Clock(Arc::new(|| STOPPED_CLOCK));
    let brief = named_brief("kept-wait", "007");
    let key = brief.key();
    state.intake.submit_brief(&brief).unwrap();
    schedule_intake_once(&state);
    refuse_starts("kept-wait", Some("the harness fell over"));
    schedule_queued_once(&state).await;
    state.retry_after.lock().unwrap().clear();
    schedule_queued_once(&state).await;
    let wait = kept_waits(&state)[&key];
    assert!((10.0..=15.0).contains(&wait), "{wait}");

    // What a process knows of its tries is named by its retry book: another one knows nothing.
    let restarted = |clock: i64| {
        let mut restarted = state.clone();
        restarted.retry_after = Arc::new(Mutex::new(BTreeMap::new()));
        restarted.clock = Clock(Arc::new(move || clock));
        restore_start_waits(&restarted);
        restarted
    };
    let soon = restarted(STOPPED_CLOCK + 4);
    let retry_at = *soon.retry_after.lock().unwrap().get(&key).unwrap();
    let left = retry_at.saturating_duration_since(Instant::now());
    assert!(
        (wait - 5.0..=wait - 4.0).contains(&left.as_secs_f64()),
        "{left:?} of {wait}"
    );
    schedule_queued_once(&soon).await;
    assert_eq!(counts("kept-wait", |counts| counts.starts), 2, "not yet");
    let entry = queue_entries(&soon).remove(0);
    assert_eq!(entry.failures, 2);
    assert!(entry.waiting.unwrap().contains("the harness fell over"));

    // Down for longer than the wait, it is tried at once, and its third failure waits as a third.
    let late = restarted(STOPPED_CLOCK + 60);
    assert!(late.retry_after.lock().unwrap().is_empty());
    schedule_queued_once(&late).await;
    assert_eq!(counts("kept-wait", |counts| counts.starts), 3);
    let third = kept_waits(&late)[&key] - 60.0;
    assert!((20.0..=30.0).contains(&third), "{third}");

    // A wait of an earlier window of the Mission holds this one back no more.
    let start = MissionWaitKind::Start;
    let earlier = MissionWait::new(key.as_str(), start, "test", "another round", "old")
        .tried(9, STOPPED_CLOCK as f64 + 900.0);
    state.intake.keep_mission_wait(&earlier).unwrap();
    let next = restarted(STOPPED_CLOCK);
    assert!(next.retry_after.lock().unwrap().is_empty());
    assert_eq!(state.intake.mission_wait(&key, start).unwrap(), None);

    // Once it starts nothing is kept.
    schedule_queued_once(&next).await;
    assert!(state.intake.mission_wait(&key, start).unwrap().is_some());
    refuse_starts("kept-wait", None);
    next.retry_after.lock().unwrap().clear();
    schedule_queued_once(&next).await;
    assert_ne!(
        super::tests::mission_state(&next, &key).state,
        MissionState::Queued
    );
    assert_eq!(state.intake.mission_wait(&key, start).unwrap(), None);
    state.stopping.store(true, Ordering::Release);
}
