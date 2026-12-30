//! What a field runner says of a start or a resume it refuses, where the handler's settings name a secret.

use guatiao::library::{Object, ProviderError};
use guatiao::{Provider, Status};

use super::credentials::CredentialDesk;
use super::test_support::runner_station_of;
use super::tests::{MockRun, start_test_runner, wait_for_state};
use super::*;
use crate::directorates::q::LoadoutCatalog;
use crate::directorates::q::terminal::AgentTerminal;
use crate::directorates::section_00::agent::{
    AgentHandler, AgentHandlerOffers, AgentResume, AgentStart,
};

const PLANTED: &str = "pl4nted-way-in-0451";
/// With it in its environment a [`MockQuotingHandler`] starts.
const OPEN: &str = "AI6_QUOTING_OPEN";

#[derive(guatiao::ToValue, guatiao::FromValue, guatiao::Schema, Debug, Clone, Default)]
#[map(crate = crate::guatiao, deny_unknown_fields)]
pub(super) struct MockQuotingConfig {
    /// Marked a secret, under a name that says nothing of one.
    #[schema(section = "agent", title = "Way in", write_only)]
    #[map(default)]
    way_in: String,
    #[schema(section = "agent")]
    #[map(default)]
    env: BTreeMap<String, String>,
}

/// A handler that quotes its settings in each refusal: of a start without [`OPEN`], and of every resume.
#[derive(Provider)]
#[provider(
    AgentHandler,
    id = "mock-quoting",
    name = "Mock Quoting",
    crate = crate::guatiao,
    config = MockQuotingConfig
)]
pub(super) struct MockQuotingHandler(MockQuotingConfig);

impl From<MockQuotingConfig> for MockQuotingHandler {
    fn from(config: MockQuotingConfig) -> Self {
        Self(config)
    }
}

impl MockQuotingHandler {
    fn refusal(&self) -> ProviderError {
        ProviderError::new(
            Status::GUATIAO_ERR_INTERNAL,
            &format!("401 for {:?} {:?}", self.0.way_in, self.0.env),
        )
    }
}

impl AgentHandler for MockQuotingHandler {
    fn start(
        &self,
        request: AgentStart,
        _terminal: Object<dyn AgentTerminal>,
    ) -> Result<Object<dyn AgentSession>, ProviderError> {
        if !request.environment.contains_key(OPEN) {
            return Err(self.refusal());
        }
        let run = crate::RunId::try_new("provider-id-quoting").map_err(|_| self.refusal())?;
        Ok(MockRun::new(run, "blocked").into_object())
    }

    fn resume(
        &self,
        _request: AgentResume,
        _terminal: Object<dyn AgentTerminal>,
    ) -> Result<Object<dyn AgentSession>, ProviderError> {
        Err(self.refusal())
    }
}

impl AgentHandlerOffers for MockQuotingHandler {}

/// Every text in the files under `dir`.
fn text_below(dir: &std::path::Path) -> String {
    let mut seen = String::new();
    for entry in std::fs::read_dir(dir).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() {
            seen.push_str(&text_below(&path));
        } else if let Ok(bytes) = std::fs::read(&path) {
            seen.push_str(&String::from_utf8_lossy(&bytes));
        }
    }
    seen
}

/// A Station with a runner, whose Agent has `settings`, and the secret `door` they may name.
fn quoting_station(
    root: &std::path::Path,
    runner: &std::path::Path,
    settings: &str,
) -> DaemonState {
    let vault = root.join("vault");
    std::fs::create_dir_all(&vault).unwrap();
    std::fs::write(vault.join("door"), PLANTED).unwrap();
    let station = root.join("station");
    std::fs::create_dir_all(&station).unwrap();
    let state = runner_station_of(
        &station,
        runner,
        &format!("[agent.007]\nhandler = \"mock-quoting\"\nhandler_settings = {{ {settings} }}\n"),
    );
    let catalog = LoadoutCatalog::from_text(
        crate::bootstrap::format::Format::Toml,
        "[secret.door]\nprovider = 'file'\nkey = 'door'\n",
    )
    .unwrap();
    CredentialDesk::builder()
        .catalog(catalog)
        .secrets_dir(&vault)
        .build()
        .serve_records(&state.plugins);
    state
}

async fn start(state: &DaemonState, open: bool) -> Result<(), String> {
    let environment = open.then(|| (OPEN.to_owned(), "1".to_owned()));
    start_mission(
        State(state.clone()),
        axum::extract::Path("mission-1".to_owned()),
        Json(StartMission {
            working_directory: None,
            initial_context: Vec::new(),
            environment: environment.into_iter().collect(),
        }),
    )
    .await
    .map(|_| ())
    .map_err(|error| error.1.0.error)
}

async fn resume(state: &DaemonState) -> String {
    let refused = resume_mission(
        State(state.clone()),
        axum::extract::Path("mission-1".to_owned()),
        Json(ResumeMission {
            message: Some("carry on".to_owned()),
            environment: BTreeMap::new(),
        }),
    )
    .await;
    refused.expect_err("the handler refuses").1.0.error
}

/// The runner's handler is given the credential, also one an open table holds under a name that says so, and what the
/// runner says of a refusal is withheld from the Mission and from every file the Station keeps.
#[tokio::test(flavor = "multi_thread")]
async fn a_runners_refusal_is_withheld_where_its_settings_name_a_secret() {
    for settings in [
        "way_in = { secret = \"door\" }",
        "env = { GATE_TOKEN = { secret = \"door\" } }",
    ] {
        let root = tempfile::tempdir().unwrap();
        let runner_dir = tempfile::tempdir().unwrap();
        let _runner = start_test_runner(runner_dir.path()).await;
        let state = quoting_station(root.path(), runner_dir.path(), settings);
        let refused = start(&state, false).await.unwrap_err();
        assert!(!refused.contains(PLANTED), "{settings}: {refused}");
        assert!(refused.contains("the reason is withheld"), "{refused}");

        start(&state, true).await.unwrap();
        wait_for_state(&state, "mission-1", MissionState::Blocked).await;
        let refused = resume(&state).await;
        assert!(!refused.contains(PLANTED), "{settings}: {refused}");
        assert!(refused.contains("the reason is withheld"), "{refused}");

        let mission = state.missions.lock().unwrap().get("mission-1").cloned();
        assert!(!format!("{mission:?}").contains(PLANTED), "{mission:?}");
        let kept = text_below(&root.path().join("station"));
        assert!(!kept.contains(PLANTED), "{settings}: a file holds it");
        state.stopping.store(true, Ordering::Release);
    }
}

/// A Mission the scheduler starts waits, and is filed, with words that hold nothing of the credential.
#[tokio::test(flavor = "multi_thread")]
async fn a_mission_the_runner_refuses_waits_and_is_filed_without_the_credential() {
    let root = tempfile::tempdir().unwrap();
    let runner_dir = tempfile::tempdir().unwrap();
    let _runner = start_test_runner(runner_dir.path()).await;
    let state = quoting_station(
        root.path(),
        runner_dir.path(),
        "way_in = { secret = \"door\" }",
    );
    let seen = || {
        let mission = state.missions.lock().unwrap().get("mission-1").cloned();
        let events = state.events.lock().unwrap().get("mission-1").cloned();
        format!(
            "{mission:?} {events:?} {}",
            text_below(&root.path().join("station"))
        )
    };
    let mut told = String::new();
    for _ in 0..200 {
        schedule_queued_once(&state).await;
        told = seen();
        assert!(!told.contains(PLANTED), "{told}");
        if told.contains("the reason is withheld") {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    }
    assert!(told.contains("the reason is withheld"), "{told}");
    let mission = state.missions.lock().unwrap().get("mission-1").cloned();
    let mut mission = mission.unwrap();
    // A Mission given up on is filed with the words of its last start.
    mission.failure = Some(start(&state, false).await.err().unwrap_or_default());
    let filed = terminal_outcome(&state, "mission-1", &mission).to_string();
    assert!(!filed.contains(PLANTED), "{filed}");
    state.stopping.store(true, Ordering::Release);
}

/// Where no secret was read, the runner's reason is told as it is.
#[tokio::test(flavor = "multi_thread")]
async fn a_runners_refusal_is_told_where_its_settings_name_no_secret() {
    let root = tempfile::tempdir().unwrap();
    let runner_dir = tempfile::tempdir().unwrap();
    let _runner = start_test_runner(runner_dir.path()).await;
    let state = quoting_station(root.path(), runner_dir.path(), "env = { MODE = \"plain\" }");
    let refused = start(&state, false).await.unwrap_err();
    assert!(
        refused.contains("401 for") && refused.contains("plain"),
        "{refused}"
    );
    state.stopping.store(true, Ordering::Release);
}
