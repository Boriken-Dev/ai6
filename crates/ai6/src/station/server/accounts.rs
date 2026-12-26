//! Pool accounts for a Run: which pools its Agent may draw from, the account claimed for
//! it in the Registry, and the one credential that reaches its harness.
//!
//! An environment kind's value is leased like a loadout secret and lives only in the harness
//! environment. A Codex login kind is logged in to a `CODEX_HOME` the Station makes for the
//! Mission under its state directory, kept while the Mission may resume its thread there and
//! removed once the Mission is over. A `config-dir` account hands the harness its directory.
//! Timeline events and messages carry pool and account names, never a credential.

use crate::TimelineDetailKey;
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use crate::directorates::m::mission::Mission;
use crate::directorates::m::mission::ParkedOn;
use crate::directorates::m::placement;
use crate::directorates::m::roster::{Agent, AgentRoute};
use crate::directorates::q::harness_accounts;
use crate::directorates::q::{
    Account, AccountKind, AccountLogin, AccountPool, CREDENTIAL_VARIABLES, CommandLogin, Loadout,
    LoadoutCatalog, PoolChoice, SecretBroker, SecretLease, SecretLeaseRequest, choose_pools,
};
use crate::directorates::registry::accounts::{
    AccountBook, AccountClaimRequest, AccountProfile, AccountRef, AccountState, AccountUse,
    QuotaWindow, choose_account,
};
use crate::directorates::registry::runs::RunRecord;
use crate::directorates::registry::timeline::TimelineEvent;
use coqui_acp_api::{Bucket, Coverage, Refill, Status as BucketStatus, UsageReport};

use super::DaemonState;

pub(super) use self::claims::*;
pub(super) use self::routing::*;
pub(crate) use self::usage::*;

mod claims;
mod declaring;
mod usage;
mod routing;

/// What holds an account: a Mission, or an assistant conversation under the Run name it
/// starts its harness with, which belongs to no Operation.
#[derive(Debug, Clone, Copy)]
pub(super) struct Holder<'a> {
    /// The Mission ID the claim is recorded under.
    pub(super) id: &'a str,
    /// Its Operation, when it has one.
    pub(super) operation: Option<&'a str>,
}

impl<'a> From<&'a Mission> for Holder<'a> {
    fn from(mission: &'a Mission) -> Self {
        Self {
            id: mission.mission_id.as_str(),
            operation: mission.operation_id.as_deref(),
        }
    }
}

/// A claim on an account for `state`'s Run of `mission_id`, held for `[accounts]
/// claim_ttl` unless the Station renews it at its check-in, so a dark Station's accounts free
/// up with its Run leases.
fn claim_request(state: &DaemonState, pool: &AccountPool, mission_id: &str) -> AccountClaimRequest {
    let limits = &state.station.limits().accounts;
    AccountClaimRequest::new(
        pool,
        state.station_id.as_str(),
        mission_id,
        limits.claim_ttl.0,
    )
    .unknown_use(limits.unknown_use_permille)
}
const TIMELINE_KIND: &str = "account";
const CODEX_CONFIG: &str = "# Written by AI6: this home holds one pool account's login.\n\
                            cli_auth_credentials_store = \"file\"\n";
/// Marks a Mission's directory of Codex homes as made by this Station, so cleanup removes
/// nothing else that sits in the homes directory.
const HOME_MARKER: &str = ".ai6-account-homes";

/// The Station's account logins and the account each of its Missions holds.
#[derive(Clone, Default)]
pub(crate) struct AccountDesk {
    login: Option<Arc<dyn AccountLogin>>,
    homes: Option<PathBuf>,
    /// The home of the Station's user, where a harness on the Station's host keeps its own login;
    /// the process's home when none is set.
    ambient_home: Option<PathBuf>,
    /// Never locked over a call to the Registry, nor is `pending`: a check-in reads both while it
    /// holds the accounts there ([`tend`]).
    held: Arc<Mutex<BTreeMap<String, Held>>>,
    /// Missions whose account is being claimed and handed over: their claims are renewed
    /// like held ones.
    pending: Arc<Mutex<BTreeSet<String>>>,
    waiting: Arc<Mutex<BTreeMap<String, String>>>,
    /// Logins kept sealed in the Registry.
    pub(super) logins: super::logins::LoginDesk,
}

impl std::fmt::Debug for AccountDesk {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("AccountDesk")
            .field("homes", &self.homes)
            .finish_non_exhaustive()
    }
}

impl PartialEq for AccountDesk {
    fn eq(&self, other: &Self) -> bool {
        self.homes == other.homes && Arc::ptr_eq(&self.held, &other.held)
    }
}

impl Eq for AccountDesk {}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

impl AccountDesk {
    /// The login set in code, else the pool's login command, killed after `timeout`.
    pub(super) fn login(&self, timeout: Duration) -> Arc<dyn AccountLogin> {
        self.login
            .clone()
            .unwrap_or_else(|| Arc::new(CommandLogin::default().timeout(timeout)))
    }

    /// The home of the Station's user, where the harnesses on this host keep their own logins.
    pub(super) fn ambient_home(&self) -> Option<PathBuf> {
        self.ambient_home.clone().or_else(std::env::home_dir)
    }

    pub(super) fn homes(&self) -> Result<PathBuf, String> {
        match &self.homes {
            Some(dir) => Ok(dir.clone()),
            None => crate::bootstrap::platform_state_dir()
                .map(|dir| dir.join("accounts"))
                .map_err(|error| format!("no state directory for account homes: {error}")),
        }
    }

    /// The Mission's home for `account`, private to the Station's user and marked as this
    /// Station's, so its cleanup removes it with the Mission and nothing else.
    pub(super) fn private_home(
        &self,
        mission_id: &str,
        pool: &AccountPool,
        account: &Account,
    ) -> Result<PathBuf, String> {
        let root = self.homes()?;
        let mission = root.join(path_component(mission_id));
        let home = mission.join(format!("{}--{}", pool.id(), account.name()));
        (|| {
            fs::create_dir_all(&home)?;
            fs::write(mission.join(HOME_MARKER), b"")?;
            for dir in [&root, &mission, &home] {
                private(dir)?;
            }
            Ok::<(), std::io::Error>(())
        })()
        .map_err(|error| format!("{}: {error}", home.display()))?;
        Ok(home)
    }
}
/// Builds a [`AccountDesk`]: set what differs from the defaults, then [`build`](Self::build).
#[derive(Debug, Clone)]
#[must_use]
pub(crate) struct AccountDeskBuilder(AccountDesk);

impl AccountDesk {
    /// A builder over this value, to change what it holds.
    pub(crate) fn into_builder(self) -> AccountDeskBuilder {
        AccountDeskBuilder(self)
    }
}

impl AccountDeskBuilder {
    /// The finished [`AccountDesk`].
    #[must_use]
    pub(crate) fn build(self) -> AccountDesk {
        self.0
    }

    pub(crate) fn login(mut self, login: Arc<dyn AccountLogin>) -> Self {
        self.0.login = Some(login);
        self
    }

    pub(crate) fn homes(mut self, dir: PathBuf) -> Self {
        self.0.homes = Some(dir);
        self
    }

    /// Reads the logins harnesses keep for the Station's user from `dir` instead of the
    /// process's home.
    #[cfg(test)]
    pub(crate) fn ambient_home(mut self, dir: PathBuf) -> Self {
        self.0.ambient_home = Some(dir);
        self
    }

    /// Makes homes under `dir` unless a directory was already set.
    pub(crate) fn default_homes(mut self, dir: PathBuf) -> Self {
        self.0.homes.get_or_insert(dir);
        self
    }
}

/// A handler for pool tests: it records what each start and resume was given, and its
/// provider stops at a usage limit the first time it runs on a credential containing
/// `-limited-`.
#[cfg(test)]
pub(super) mod testing {
    use std::collections::{BTreeMap, BTreeSet};
    use std::sync::Mutex;

    use crate::directorates::m::identity::RunId;
    use crate::directorates::q::terminal::AgentTerminal;
    use crate::directorates::section_00::agent::{AgentHandler, AgentResume, AgentStart};
    use crate::guatiao::library::{Object, ProviderError};
    use crate::guatiao::{Provider, Status};
    use coqui_acp_api::{Bucket, LimitHit, Refill, Spend, UsageReport};
    use coqui_acp_provider::{AgentEvent, AgentSession, LIMIT_EVENT};

    use super::super::tests::MockRun;

    /// The reset time the pooled mock reports with its limit.
    pub(in crate::station::server) const POOLED_RESET: i64 = 1_790_003_600;

    /// Makes `mission_id`'s Run hold `account`, as a claim does.
    pub(in crate::station::server) fn hold(
        state: &super::DaemonState,
        mission_id: &str,
        account: crate::directorates::registry::accounts::AccountRef,
    ) {
        super::lock(&state.station.credentials.accounts.held).insert(
            mission_id.to_owned(),
            super::Held {
                account,
                operation: None,
                carries_run: true,
            },
        );
    }

    /// One call: the Mission, `start` or `resume`, the environment and initial context.
    pub(in crate::station::server) type PooledCall =
        (String, &'static str, BTreeMap<String, String>, Vec<String>);

    pub(in crate::station::server) static POOLED_CALLS: Mutex<Vec<PooledCall>> =
        Mutex::new(Vec::new());
    static LIMITED: Mutex<BTreeSet<String>> = Mutex::new(BTreeSet::new());
    static REFUSED: Mutex<BTreeSet<String>> = Mutex::new(BTreeSet::new());
    /// Each start is a new Run.
    static STARTS: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

    #[derive(Default, Provider)]
    #[provider(AgentHandler, id = "mock-pooled", name = "Mock Pooled", crate = crate::guatiao)]
    pub(in crate::station::server) struct MockPooledHandler;

    /// The credential the harness was given: an environment token, or the login a fake
    /// `codex login` left in its `CODEX_HOME`.
    fn credential(environment: &BTreeMap<String, String>) -> String {
        environment
            .get("CLAUDE_CODE_OAUTH_TOKEN")
            .cloned()
            .or_else(|| {
                environment.get("CODEX_HOME").and_then(|home| {
                    std::fs::read_to_string(std::path::Path::new(home).join("login")).ok()
                })
            })
            .unwrap_or_default()
    }

    fn outcome(environment: &BTreeMap<String, String>) -> AgentEvent {
        let credential = credential(environment);
        // A credential containing `-signin-` is refused the first time it is used.
        if credential.contains("-signin-") && REFUSED.lock().unwrap().insert(credential.clone()) {
            return AgentEvent {
                kind: LIMIT_EVENT.to_owned(),
                text: Some("401 Unauthorized".to_owned()),
                data: None,
                limit: Some(crate::sign_in_needed_hit(
                    0,
                    Some("401 Unauthorized".to_owned()),
                )),
                tools: Vec::new(),
                report: None,
            };
        }
        let limited =
            credential.contains("-limited-") && LIMITED.lock().unwrap().insert(credential.clone());
        let mut bucket = Bucket::new("five_hour");
        bucket.limit = Some(1000);
        bucket.used = Some(if limited { 1000 } else { 300 });
        bucket.refill = Refill::FixedWindow {
            length: None,
            resets_at: Some(POOLED_RESET),
        };
        let mut report = UsageReport::new();
        report.buckets = vec![bucket];
        if !limited {
            let mut spend = Spend::new("pooled");
            spend.input = 100;
            spend.output = 20;
            report.spend = Some(spend);
        }
        let mut hit = LimitHit::new(0);
        hit.bucket = Some("five_hour".to_owned());
        hit.resets_at = Some(POOLED_RESET);
        AgentEvent {
            kind: if limited { LIMIT_EVENT } else { "completed" }.to_owned(),
            text: None,
            data: None,
            limit: limited.then_some(hit),
            tools: Vec::new(),
            report: Some(report),
        }
    }

    fn error(message: &str) -> ProviderError {
        ProviderError::new(Status::GUATIAO_ERR_INTERNAL, message)
    }

    /// Models the pooled mock answers a one-line question about with "not loaded".
    pub(in crate::station::server) static MISSING: Mutex<BTreeSet<String>> =
        Mutex::new(BTreeSet::new());

    /// The environment of each look at the models, in order.
    pub(in crate::station::server) static LISTED: Mutex<Vec<BTreeMap<String, String>>> =
        Mutex::new(Vec::new());

    impl AgentHandler for MockPooledHandler {
        /// Lists one model, and keeps the environment it was asked with.
        fn start_options(
            &self,
            environment: BTreeMap<String, String>,
        ) -> Result<crate::directorates::section_00::agent::StartOptions, ProviderError> {
            use crate::directorates::section_00::agent::{Answer, StartOptions};
            let had_credential = environment.contains_key("CLAUDE_CODE_OAUTH_TOKEN")
                || environment.contains_key("ANTHROPIC_API_KEY")
                || environment.contains_key("ANTHROPIC_AUTH_TOKEN");
            LISTED.lock().unwrap().push(environment);
            Ok(StartOptions {
                models: Answer::known(vec![crate::directorates::section_00::agent::ModelInfo {
                    id: "mock-model".to_owned(),
                    name: None,
                    description: Some(
                        if had_credential {
                            "listed with a credential"
                        } else {
                            "listed with none"
                        }
                        .to_owned(),
                    ),
                    efforts: Vec::new(),
                }]),
                ..StartOptions::unknown("the mock describes only its models")
            })
        }

        /// Answers a one-line question: the model is there unless a test put it in [`MISSING`];
        /// `leaky` refuses with the credential it was given in its words.
        fn check_model(
            &self,
            environment: BTreeMap<String, String>,
            model: Option<String>,
        ) -> Result<Option<String>, ProviderError> {
            let model = model.unwrap_or_default();
            if model == "leaky" {
                let key = environment
                    .get("ANTHROPIC_AUTH_TOKEN")
                    .cloned()
                    .unwrap_or_default();
                return Ok(Some(format!("refused, and it said {key}")));
            }
            Ok(MISSING
                .lock()
                .unwrap()
                .contains(&model)
                .then(|| format!("{model} is not loaded")))
        }

        /// Stands for a handler that cannot hold a `desk` Run, as `acp` cannot.
        fn clearance_refusal(&self, clearance: String) -> Result<Option<String>, ProviderError> {
            Ok((clearance == "desk").then(|| "it cannot keep commands from one".to_owned()))
        }

        fn start(
            &self,
            request: AgentStart,
            _terminal: Object<dyn AgentTerminal>,
        ) -> Result<Object<dyn AgentSession>, ProviderError> {
            let event = outcome(&request.environment);
            POOLED_CALLS.lock().unwrap().push((
                request.mission_id.to_string(),
                "start",
                request.environment,
                request.initial_context,
            ));
            let started = STARTS.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            let run = RunId::try_new(format!("provider-id-pooled-{started}"))
                .map_err(|failure| error(&failure.to_string()))?;
            Ok(MockRun::with_event(run, event).into_object())
        }

        fn resume(
            &self,
            request: AgentResume,
            _terminal: Object<dyn AgentTerminal>,
        ) -> Result<Object<dyn AgentSession>, ProviderError> {
            let event = outcome(&request.environment);
            POOLED_CALLS.lock().unwrap().push((
                request.mission_id.to_string(),
                "resume",
                request.environment,
                Vec::new(),
            ));
            Ok(MockRun::with_event(request.run_id, event).into_object())
        }
    }
}

#[cfg(test)]
mod tests {
    use crate::directorates::section_00::agent::Answer;
    use std::collections::BTreeMap;
    use std::fs;
    use std::path::Path;
    use std::sync::atomic::{AtomicI64, Ordering};
    use std::sync::{Arc, Mutex};

    use super::testing::{LISTED, POOLED_CALLS, POOLED_RESET, PooledCall};
    use super::*;
    use crate::directorates::m::identity::MissionId;
    use crate::directorates::m::mission::MissionState;
    use crate::directorates::registry::runs::RunStatus;
    use crate::directorates::registry::timeline::TimelineEvent;

    use super::super::routes;
    use super::super::tests::{limited_state, start_mission_by_id, wait_for_done, wait_for_state};
    use super::super::{
        StartMission, publish_station_check_in, run_hold, schedule_intake_once,
        schedule_parked_once, schedule_queued_once, start_mission,
    };

    const START: i64 = POOLED_RESET - 3_600;

    /// The homes a fake `codex login` logged in to, and what it does while it logs in.
    #[derive(Default)]
    struct LoginLog {
        homes: Vec<PathBuf>,
        during: Option<Arc<dyn Fn() + Send + Sync>>,
    }

    type Logins = Arc<Mutex<LoginLog>>;

    /// Stands in for `codex login`: writes the credential to `login` in the home.
    struct FakeLogin(Logins);

    impl AccountLogin for FakeLogin {
        fn login(
            &self,
            _pool: &AccountPool,
            _account: &Account,
            _grant: &coqui_acp_api::AccountGrant,
            _key: Option<&str>,
            home: &Path,
            credential: &str,
        ) -> Result<(), String> {
            let during = {
                let mut log = self.0.lock().unwrap();
                log.homes.push(home.to_path_buf());
                log.during.clone()
            };
            if let Some(during) = during {
                during();
            }
            fs::write(home.join("login"), credential).map_err(|error| error.to_string())
        }
    }

    /// A Station whose Agent 007 (handler `mock-pooled`, plus `agent` settings) draws from
    /// the pools of `loadouts`, with Operation `G` set by `operation`, its clock at [`START`].
    fn pooled_state(
        root: &Path,
        operation: &str,
        agent: &str,
        loadouts: &str,
    ) -> (DaemonState, Arc<AtomicI64>, Logins) {
        let (mut state, now) = limited_state(
            root,
            operation,
            &format!("[agent.007]\nhandler = \"mock-pooled\"\n{agent}"),
            START,
        );
        let logins = Logins::default();
        state.station = state
            .station
            .clone()
            .into_builder()
            .loadouts(
                crate::directorates::q::LoadoutCatalog::from_text(
                    crate::bootstrap::format::Format::Toml,
                    loadouts,
                )
                .unwrap()
                .into_builder()
                .default_secret_provider("fake-secrets")
                .build(),
            )
            .account_login(FakeLogin(logins.clone()))
            .account_homes(root.join("homes"))
            .build();
        for id in ["mission-1", "mission-2"] {
            abandon(&state, id);
        }
        (state, now, logins)
    }

    fn calls(mission: &str) -> Vec<PooledCall> {
        POOLED_CALLS
            .lock()
            .unwrap()
            .iter()
            .filter(|call| call.0 == mission)
            .cloned()
            .collect()
    }

    fn account(state: &DaemonState, pool: &str, name: &str) -> AccountState {
        state
            .intake
            .accounts()
            .unwrap()
            .into_iter()
            .find(|state| state.account == AccountRef::new(pool, name))
            .unwrap_or_else(|| panic!("account {pool}/{name} is recorded"))
    }

    fn events(state: &DaemonState, action: &str) -> Vec<TimelineEvent> {
        state
            .intake
            .timeline_events("G")
            .unwrap()
            .into_iter()
            .filter(|event| event.kind == TIMELINE_KIND && event.action == action)
            .collect()
    }

    /// Waits until no account is claimed: a Run's account is freed just after its
    /// Mission is marked done.
    async fn until_released(state: &DaemonState) {
        tokio::time::timeout(Duration::from_secs(60), async {
            while state
                .intake
                .accounts()
                .unwrap()
                .iter()
                .any(|account| !account.active.is_empty())
            {
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        })
        .await
        .expect("the account claim is released");
    }

    fn create_mission(state: &DaemonState, id: &str) {
        state
            .missions
            .lock()
            .unwrap()
            .create(
                MissionId::try_new(id).unwrap(),
                Some("G".to_owned()),
                format!("work for {id}"),
                Some("007".to_owned()),
                None,
            )
            .unwrap();
    }

    fn abandon(state: &DaemonState, id: &str) {
        state
            .missions
            .lock()
            .unwrap()
            .transition(id, MissionState::Abandoned)
            .unwrap();
    }

    const ENV_POOLS: &str = r#"
[pool.team]
handler = "mock-pooled"

[pool.team.account.alpha]
kind = "claude-oauth-token"
secret = "env-alpha"

[pool.team.account.beta]
kind = "claude-oauth-token"
secret = "env-beta"

[pool.elsewhere]
handler = "mock-pooled"
operations = ["other-*"]

[pool.elsewhere.account.gamma]
kind = "claude-oauth-token"
secret = "env-gamma"
"#;

    /// Two routes of Agent 007 to one model under two names, each with a pool of its own.
    const ROUTE_POOLS: &str = r#"
[pool.one]
handler = "mock-pooled"
named_only = true
[pool.one.account.a]
kind = "claude-oauth-token"
secret = "one-a"

[pool.two]
handler = "mock-pooled"
named_only = true
[pool.two.account.b]
kind = "claude-oauth-token"
secret = "two-b"
"#;

    /// A Station with the roster's agents file `agents` and `loadouts`, Operation `G` set by
    /// `operation`, its clock at [`START`].
    fn routed_state(
        root: &Path,
        operation: &str,
        agents: &str,
        loadouts: &str,
    ) -> (DaemonState, Arc<AtomicI64>) {
        let (mut state, now) = limited_state(root, operation, agents, START);
        state.station = state
            .station
            .clone()
            .into_builder()
            .loadouts(
                crate::directorates::q::LoadoutCatalog::from_text(
                    crate::bootstrap::format::Format::Toml,
                    loadouts,
                )
                .unwrap()
                .into_builder()
                .default_secret_provider("fake-secrets")
                .build(),
            )
            .account_homes(root.join("homes"))
            .build();
        for id in ["mission-1", "mission-2"] {
            abandon(&state, id);
        }
        (state, now)
    }

    /// Starts `id` and waits for it to finish.
    async fn run(state: &DaemonState, id: &str) {
        create_mission(state, id);
        start_mission_by_id(state, id).await;
        wait_for_done(state, id).await;
        until_released(state).await;
    }

    fn launch_of(state: &DaemonState, id: &str) -> crate::directorates::registry::runs::RunLaunch {
        let hold = run_hold(state, id).unwrap();
        state.intake.run(&hold.id).unwrap().unwrap().launch.unwrap()
    }

    const LOGIN_POOLS: &str = "[pool.free]\nhandler = \"mock-pooled\"\n\
                               [pool.free.account.shared]\nkind = \"harness-login\"\n\
                               files = [\".fake/auth.json\"]\n";
    const LOGIN_FILE: &str = ".fake/auth.json";
    const LOGIN_TEXT: &str = r#"{"refresh_token":"planted-0451","expires_at":1790100000}"#;

    /// A Station with a sealing key, and a second Station's vault; the login is sealed to
    /// `stations`.
    fn login_state(
        root: &Path,
        stations: &[&str],
    ) -> (DaemonState, Arc<crate::directorates::q::sealing::Vault>) {
        let (state, other, _) = login_state_with(root, stations, None);
        (state, other)
    }

    /// [`login_state`], with an account reader and the Station's clock.
    fn login_state_with(
        root: &Path,
        stations: &[&str],
        reader: Option<Arc<dyn crate::directorates::q::logins::AccountReader>>,
    ) -> (
        DaemonState,
        Arc<crate::directorates::q::sealing::Vault>,
        Arc<AtomicI64>,
    ) {
        use crate::directorates::q::logins::add_login;
        use crate::directorates::q::sealing::{Recipient, SealingKey, Trust, Vault};
        use crate::directorates::registry::sealed::StationSealingKey;

        let (mut state, clock, _) = pooled_state(root, "", "", LOGIN_POOLS);
        let vault = |name: &str| {
            let key = Arc::new(SealingKey::generate());
            state
                .intake
                .publish_sealing_key(&StationSealingKey::new(name, key.public_key().to_text()))
                .unwrap();
            Arc::new(
                Vault::builder(state.intake.clone(), name, key)
                    .trust(Trust::unsigned())
                    .build(),
            )
        };
        let (own, other) = (vault(state.station_id.as_str()), vault("other"));
        let dir = root.join("logged-in");
        fs::create_dir_all(dir.join(".fake")).unwrap();
        fs::write(dir.join(LOGIN_FILE), LOGIN_TEXT).unwrap();
        let named: Vec<Recipient> = stations
            .iter()
            .map(|name| {
                Recipient::named(match *name {
                    "own" => state.station_id.as_str(),
                    other => other,
                })
            })
            .collect();
        add_login(
            &other,
            &AccountRef::new("free", "shared"),
            &dir,
            &[LOGIN_FILE.to_owned()],
            &named,
            START as f64,
        )
        .unwrap();
        let desk = super::super::logins::LoginDesk::builder().vault(own);
        state.station.credentials.accounts.logins = match reader {
            Some(reader) => desk.account_reader(reader),
            None => desk,
        }
        .build();
        (state, other, clock)
    }

    fn opened_login(vault: &crate::directorates::q::sealing::Vault) -> String {
        use crate::directorates::q::logins::sealed_name;
        vault
            .open(&sealed_name(&AccountRef::new("free", "shared")))
            .unwrap()
            .value
            .as_str()
            .to_owned()
    }

    // Accounts of a kind an account provider defines, as the Station applies and reads them.

    use crate::station::plugins::account_testing::{
        self, KIND as GATEWAY_KIND, PROVIDER as GATEWAY,
    };

    /// A pool of one provided account per record in `accounts`, served by `handler`.
    fn gateway_pool(handler: &str, allow_inline: bool, accounts: &str) -> String {
        format!(
            "[pool.gw]\nhandler = \"{handler}\"\nallow_inline_credentials = {allow_inline}\n{accounts}"
        )
    }

    const GATEWAY_ONE: &str = r#"
[pool.gw.account.one]
provider = "test_gateway_accounts"
kind = "test-gateway"
[pool.gw.account.one.settings]
base_url = "http://127.0.0.1:1"
api_key = { secret = "gw-key" }
"#;

    /// What `hand_over` leaves in the environment of a Run for the first account of the pool `gw`, or why it refused.
    fn handed_over(state: &DaemonState, account: &str) -> Result<BTreeMap<String, String>, String> {
        handed_over_in(state, account, BTreeMap::new())
    }

    /// As [`handed_over`], for a Run whose environment already holds `environment`.
    fn handed_over_in(
        state: &DaemonState,
        account: &str,
        mut environment: BTreeMap<String, String>,
    ) -> Result<BTreeMap<String, String>, String> {
        let (catalog, broker) = super::super::credentials::listing_broker(state).unwrap();
        let pool = catalog.pool("gw").unwrap();
        let account = pool.get(account).unwrap();
        let lease = hand_over(
            state,
            &broker,
            pool,
            account,
            "gw-mission",
            Site {
                resuming: false,
                on_station: true,
            },
            &mut environment,
        )?;
        if let Some(lease) = lease {
            lease.revoke().unwrap();
        }
        Ok(environment)
    }

    fn env_of(pairs: &[(&str, &str)]) -> BTreeMap<String, String> {
        pairs
            .iter()
            .map(|(name, value)| ((*name).to_owned(), (*value).to_owned()))
            .collect()
    }

    mod relay;
    mod sign_in;
}
