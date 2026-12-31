//! A Run that moves to another account takes its session's record along, with a stand-in for
//! Claude Code that keeps and resumes transcripts where Claude Code does.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use axum::Json;
use axum::extract::State;
use coqui_acp_provider::{AgentEvent, AgentSession, LIMIT_EVENT};

use super::super::testing::{POOLED_CALLS, POOLED_RESET};
use super::*;
use crate::directorates::m::identity::RunId;
use crate::directorates::m::mission::MissionState;
use crate::directorates::q::terminal::AgentTerminal;
use crate::directorates::registry::charges::ChargeLogEntry;
use crate::directorates::section_00::agent::{
    AgentHandler, AgentHandlerOffers, AgentResume, AgentStart,
};
use crate::guatiao::library::{Object, ProviderError};
use crate::guatiao::{Provider, Status};
use crate::station::server::tests::{
    MockRun, plugins_of, start_mission_by_id, test_registry, wait_for_done, wait_for_state,
};
use crate::station::server::{ResumeMission, charges, resume_mission, schedule_parked_once};

/// Keeps each Run's transcript under `CLAUDE_CONFIG_DIR`, resumes only one it finds there, and
/// stops at a usage limit once on a directory that holds `limit-once`.
#[derive(Default, Provider)]
#[provider(AgentHandler, id = "claude", name = "Stand-in Claude Code", crate = crate::guatiao)]
struct StandInClaude;

crate::guatiao::local_providers!(
    id = "ai6-stand-in-claude",
    version = "0.0.0",
    providers = [StandInClaude]
);

fn error(message: &str) -> ProviderError {
    ProviderError::new(Status::GUATIAO_ERR_INTERNAL, message)
}

fn config(environment: &BTreeMap<String, String>) -> PathBuf {
    PathBuf::from(&environment["CLAUDE_CONFIG_DIR"])
}

fn transcript(config: &Path, cwd: &str, id: &str) -> PathBuf {
    config
        .join("projects")
        .join(coqui_acp_claude::project_directory(Path::new(cwd)))
        .join(format!("{id}.jsonl"))
}

fn ended(config: &Path) -> AgentEvent {
    let limited = fs::remove_file(config.join("limit-once")).is_ok();
    let mut hit = coqui_acp_api::LimitHit::new(0);
    hit.resets_at = Some(POOLED_RESET);
    AgentEvent {
        kind: if limited { LIMIT_EVENT } else { "completed" }.to_owned(),
        text: None,
        data: None,
        limit: limited.then_some(hit),
        tools: Vec::new(),
        report: None,
    }
}

impl AgentHandler for StandInClaude {
    fn start(
        &self,
        request: AgentStart,
        _terminal: Object<dyn AgentTerminal>,
    ) -> Result<Object<dyn AgentSession>, ProviderError> {
        let id = uuid::Uuid::new_v4().to_string();
        let config = config(&request.environment);
        let path = transcript(&config, &request.working_directory, &id);
        fs::create_dir_all(path.parent().unwrap()).map_err(|why| error(&why.to_string()))?;
        fs::write(&path, "first part\n").map_err(|why| error(&why.to_string()))?;
        POOLED_CALLS.lock().unwrap().push((
            request.mission_id.to_string(),
            "start",
            request.environment,
            request.initial_context,
        ));
        let run = RunId::try_new(id).map_err(|why| error(&why.to_string()))?;
        Ok(MockRun::with_event(run, ended(&config)).into_object())
    }

    fn resume(
        &self,
        request: AgentResume,
        _terminal: Object<dyn AgentTerminal>,
    ) -> Result<Object<dyn AgentSession>, ProviderError> {
        let config = config(&request.environment);
        let path = transcript(&config, &request.working_directory, request.run_id.as_str());
        let held = fs::read_to_string(&path).map_err(|_| error("no conversation found"))?;
        fs::write(&path, held + "second part\n").map_err(|why| error(&why.to_string()))?;
        POOLED_CALLS.lock().unwrap().push((
            request.mission_id.to_string(),
            "resume",
            request.environment,
            Vec::new(),
        ));
        Ok(MockRun::with_event(request.run_id, ended(&config)).into_object())
    }
}

impl AgentHandlerOffers for StandInClaude {}

/// A Station whose Agent 007 is on the stand-in, drawing from a pool of two `config-dir`
/// accounts, `a` taken first; `a` stops at a limit once.
fn two_logins(root: &Path, operation: &str, agent: &str) -> (DaemonState, PathBuf, PathBuf) {
    let (a, b) = (root.join("a"), root.join("b"));
    for directory in [&a, &b] {
        fs::create_dir_all(directory).unwrap();
    }
    fs::write(a.join("limit-once"), "").unwrap();
    fs::write(a.join("login-of-a"), "a's own").unwrap();
    let account = |name: &str, directory: &Path, priority: u8| {
        format!(
            "[pool.desk.account.{name}]\nkind = \"config-dir\"\ndir = {:?}\n\
             priority = {priority}\n",
            directory.to_string_lossy()
        )
    };
    let loadouts = format!(
        "[pool.desk]\nhandler = \"claude\"\nstrategy = \"priority\"\n{}{}",
        account("a", &a, 2),
        account("b", &b, 1)
    );
    let (mut state, _now, _) = pooled_state(root, operation, agent, &loadouts);
    state.station = state
        .station
        .clone()
        .into_builder()
        .state_dir(root.join("state"))
        .build();
    fs::write(
        root.join("agents.toml"),
        format!("[agent.007]\nhandler = \"claude\"\n{agent}"),
    )
    .unwrap();
    state.roster = Arc::new(crate::directorates::m::roster::Roster::read_dir(root).unwrap());
    let mut registry = test_registry();
    registry
        .register_local("ai6-stand-in-claude", library)
        .expect("the stand-in registers");
    state.plugins = Arc::new(plugins_of(registry));
    (state, a, b)
}

/// The Run of `mission` as the stand-in was asked to resume it, and the one transcript it wrote
/// under `directory`.
fn record_under(directory: &Path, id: &str) -> Option<String> {
    fs::read_dir(directory.join("projects"))
        .ok()?
        .filter_map(Result::ok)
        .find_map(|project| fs::read_to_string(project.path().join(format!("{id}.jsonl"))).ok())
}

fn run_of(state: &DaemonState, mission: &str) -> String {
    state.missions.lock().unwrap().get(mission).unwrap().run_ids[0]
        .as_str()
        .to_owned()
}

fn actions(state: &DaemonState) -> Vec<String> {
    state
        .intake
        .timeline_events("G")
        .unwrap()
        .into_iter()
        .filter(|event| event.kind == TIMELINE_KIND)
        .map(|event| event.action)
        .collect()
}

#[tokio::test]
async fn a_run_on_a_login_goes_on_on_another_account_with_its_own_record() {
    let root = tempfile::tempdir().unwrap();
    let (state, a, b) = two_logins(root.path(), "", "");
    let other = a.join("projects/another/5f0c9a51-0000-4000-8000-000000000000.jsonl");
    fs::create_dir_all(other.parent().unwrap()).unwrap();
    fs::write(&other, "someone else's session\n").unwrap();

    create_mission(&state, "carry-run");
    start_mission_by_id(&state, "carry-run").await;
    wait_for_state(&state, "carry-run", MissionState::Parked).await;
    schedule_parked_once(&state).await;
    wait_for_done(&state, "carry-run").await;

    let made = calls("carry-run");
    assert_eq!(
        made.iter().map(|call| call.1).collect::<Vec<_>>(),
        ["start", "resume"],
        "the same Run, and no second one"
    );
    assert_eq!(made[1].2["CLAUDE_CONFIG_DIR"], b.to_string_lossy());
    let id = run_of(&state, "carry-run");
    assert_eq!(
        record_under(&b, &id).as_deref(),
        Some("first part\nsecond part\n")
    );
    assert!(
        !b.join("projects/another").exists(),
        "no other session's record"
    );
    assert!(!b.join("login-of-a").exists(), "nothing of the login");
    let moved = events(&state, "moved");
    assert_eq!(moved.len(), 1);
    assert_eq!(moved[0].detail[TimelineDetailKey::From], "desk/a");
    assert_eq!(moved[0].detail[TimelineDetailKey::To], "desk/b");
    assert_eq!(
        moved[0].detail[TimelineDetailKey::Reason],
        "it is at its limit"
    );
}

#[tokio::test]
async fn a_parked_mission_goes_on_when_another_account_of_its_pool_frees() {
    let root = tempfile::tempdir().unwrap();
    let (state, _a, b) = two_logins(root.path(), "on_limit = \"wait\"\n", "");
    let other = AccountRef::new("desk", "b");
    state
        .intake
        .limit_account(&other, (POOLED_RESET + 7_200) as f64)
        .unwrap();

    create_mission(&state, "carry-waits");
    start_mission_by_id(&state, "carry-waits").await;
    wait_for_state(&state, "carry-waits", MissionState::Parked).await;
    schedule_parked_once(&state).await;
    assert_eq!(calls("carry-waits").len(), 1, "no account has room");

    state.intake.clear_account_limit(&other).unwrap();
    schedule_parked_once(&state).await;
    wait_for_done(&state, "carry-waits").await;
    let made = calls("carry-waits");
    assert_eq!(made[1].1, "resume");
    assert_eq!(made[1].2["CLAUDE_CONFIG_DIR"], b.to_string_lossy());
    assert_eq!(
        record_under(&b, &run_of(&state, "carry-waits")).as_deref(),
        Some("first part\nsecond part\n")
    );
}

#[tokio::test]
async fn resume_names_the_soonest_account_when_none_has_room_and_takes_one_that_has() {
    let root = tempfile::tempdir().unwrap();
    let (state, _a, b) = two_logins(root.path(), "on_limit = \"wait\"\n", "");
    let other = AccountRef::new("desk", "b");
    state
        .intake
        .limit_account(&other, (POOLED_RESET + 7_200) as f64)
        .unwrap();
    create_mission(&state, "carry-asked");
    start_mission_by_id(&state, "carry-asked").await;
    wait_for_state(&state, "carry-asked", MissionState::Parked).await;

    let resume = || {
        resume_mission(
            State(state.clone()),
            axum::extract::Path("carry-asked".to_owned()),
            Json(ResumeMission {
                message: None,
                environment: BTreeMap::new(),
            }),
        )
    };
    let refused = resume().await.expect_err("no account has room");
    let soonest = crate::wire::times::moment(POOLED_RESET as f64);
    assert!(
        refused.1.0.error.contains(&soonest),
        "{}",
        refused.1.0.error
    );

    state.intake.clear_account_limit(&other).unwrap();
    let _ = resume()
        .await
        .unwrap_or_else(|error| panic!("resume failed: {:?}", error.1.0.error));
    wait_for_done(&state, "carry-asked").await;
    assert_eq!(
        calls("carry-asked")[1].2["CLAUDE_CONFIG_DIR"],
        b.to_string_lossy()
    );
}

#[tokio::test]
async fn a_record_that_is_gone_starts_a_new_run_and_the_timeline_says_why() {
    let root = tempfile::tempdir().unwrap();
    let (state, a, _b) = two_logins(root.path(), "", "");
    create_mission(&state, "carry-lost");
    start_mission_by_id(&state, "carry-lost").await;
    wait_for_state(&state, "carry-lost", MissionState::Parked).await;
    fs::remove_dir_all(a.join("projects")).unwrap();

    schedule_parked_once(&state).await;
    wait_for_state(&state, "carry-lost", MissionState::Queued).await;
    assert_eq!(calls("carry-lost").len(), 1, "nothing was resumed");
    let stayed = events(&state, "not_moved");
    assert_eq!(stayed.len(), 1, "{:?}", actions(&state));
    assert!(
        stayed[0].detail[TimelineDetailKey::Reason].contains("not where the harness kept it"),
        "{:?}",
        stayed[0].detail
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_charge_takes_its_next_turn_on_another_account_with_its_record() {
    let root = tempfile::tempdir().unwrap();
    fs::write(
        root.path().join("charges.toml"),
        "[charge.\"operation:G\"]\nagent = \"007\"\nwake_every = \"none\"\n",
    )
    .unwrap();
    let held = "clearance = \"00\"\n";
    let (state, _a, b) = two_logins(root.path(), held, held);
    let key = "charge--operation-G";
    let turns = || {
        state
            .intake
            .charge("operation:G")
            .unwrap()
            .map_or(0, |record| {
                record.logbook.iter().filter(|entry| is_turn(entry)).count()
            })
    };
    charges::tend(&state, false, true).await;
    for (count, note) in [(1, "first"), (2, "second")] {
        state
            .intake
            .request_charge_wake("operation:G", "person-1", note)
            .unwrap();
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(90);
        while turns() < count {
            assert!(std::time::Instant::now() < deadline, "no turn {count}");
            charges::tend(&state, false, true).await;
            tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        }
    }

    // Another test's charge of this Operation shares the record of calls.
    let made: Vec<_> = calls(key)
        .into_iter()
        .filter(|call| {
            call.2
                .get("CLAUDE_CONFIG_DIR")
                .is_some_and(|directory| Path::new(directory).starts_with(root.path()))
        })
        .collect();
    assert_eq!(
        made.iter().map(|call| call.1).collect::<Vec<_>>(),
        ["start", "resume"]
    );
    assert_eq!(made[1].2["CLAUDE_CONFIG_DIR"], b.to_string_lossy());
    let id = state
        .intake
        .charge("operation:G")
        .unwrap()
        .unwrap()
        .provider_id
        .unwrap();
    assert_eq!(
        record_under(&b, &id).as_deref(),
        Some("first part\nsecond part\n")
    );
    assert_eq!(events(&state, "moved").len(), 1, "{:?}", actions(&state));
    charges::close_all(&state).await;
}

fn is_turn(entry: &ChargeLogEntry) -> bool {
    entry.kind == "turn" && !entry.text.contains("took no turn")
}
