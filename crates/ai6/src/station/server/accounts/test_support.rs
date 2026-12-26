//! Test doubles and helpers used by the tests of several modules.

use super::*;
use crate::directorates::section_00::agent::Answer;
use std::collections::BTreeMap;
use std::fs;
use std::path::Path;
use std::sync::atomic::{AtomicI64, Ordering};
use std::sync::{Arc, Mutex};
use super::testing::{LISTED, POOLED_CALLS, POOLED_RESET, PooledCall};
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
use crate::station::plugins::account_testing::{
    self, KIND as GATEWAY_KIND, PROVIDER as GATEWAY,
};

pub(super) const START: i64 = POOLED_RESET - 3_600;

/// The homes a fake `codex login` logged in to, and what it does while it logs in.
#[derive(Default)]
pub(super) struct LoginLog {
    pub(super) homes: Vec<PathBuf>,
    pub(super) during: Option<Arc<dyn Fn() + Send + Sync>>,
}

pub(super) type Logins = Arc<Mutex<LoginLog>>;

/// Stands in for `codex login`: writes the credential to `login` in the home.
pub(super) struct FakeLogin(pub(super) Logins);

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
pub(super) fn pooled_state(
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

pub(super) fn calls(mission: &str) -> Vec<PooledCall> {
    POOLED_CALLS
        .lock()
        .unwrap()
        .iter()
        .filter(|call| call.0 == mission)
        .cloned()
        .collect()
}

pub(super) fn account(state: &DaemonState, pool: &str, name: &str) -> AccountState {
    state
        .intake
        .accounts()
        .unwrap()
        .into_iter()
        .find(|state| state.account == AccountRef::new(pool, name))
        .unwrap_or_else(|| panic!("account {pool}/{name} is recorded"))
}

pub(super) fn events(state: &DaemonState, action: &str) -> Vec<TimelineEvent> {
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
pub(super) async fn until_released(state: &DaemonState) {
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

pub(super) fn create_mission(state: &DaemonState, id: &str) {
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

pub(super) const ENV_POOLS: &str = r#"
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
pub(super) const ROUTE_POOLS: &str = r#"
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
pub(super) fn routed_state(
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
pub(super) async fn run(state: &DaemonState, id: &str) {
    create_mission(state, id);
    start_mission_by_id(state, id).await;
    wait_for_done(state, id).await;
    until_released(state).await;
}

pub(super) fn launch_of(state: &DaemonState, id: &str) -> crate::directorates::registry::runs::RunLaunch {
    let hold = run_hold(state, id).unwrap();
    state.intake.run(&hold.id).unwrap().unwrap().launch.unwrap()
}

const LOGIN_POOLS: &str = "[pool.free]\nhandler = \"mock-pooled\"\n\
                               [pool.free.account.shared]\nkind = \"harness-login\"\n\
                               files = [\".fake/auth.json\"]\n";

pub(super) const LOGIN_FILE: &str = ".fake/auth.json";

pub(super) const LOGIN_TEXT: &str = r#"{"refresh_token":"planted-0451","expires_at":1790100000}"#;

/// A Station with a sealing key, and a second Station's vault; the login is sealed to
/// `stations`.
pub(super) fn login_state(
    root: &Path,
    stations: &[&str],
) -> (DaemonState, Arc<crate::directorates::q::sealing::Vault>) {
    let (state, other, _) = login_state_with(root, stations, None);
    (state, other)
}

/// [`login_state`], with an account reader and the Station's clock.
pub(super) fn login_state_with(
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

pub(super) fn opened_login(vault: &crate::directorates::q::sealing::Vault) -> String {
    use crate::directorates::q::logins::sealed_name;
    vault
        .open(&sealed_name(&AccountRef::new("free", "shared")))
        .unwrap()
        .value
        .as_str()
        .to_owned()
}

/// A pool of one provided account per record in `accounts`, served by `handler`.
pub(super) fn gateway_pool(handler: &str, allow_inline: bool, accounts: &str) -> String {
    format!(
        "[pool.gw]\nhandler = \"{handler}\"\nallow_inline_credentials = {allow_inline}\n{accounts}"
    )
}

pub(super) const GATEWAY_ONE: &str = r#"
[pool.gw.account.one]
provider = "test_gateway_accounts"
kind = "test-gateway"
[pool.gw.account.one.settings]
base_url = "http://127.0.0.1:1"
api_key = { secret = "gw-key" }
"#;

/// What `hand_over` leaves in the environment of a Run for the first account of the pool `gw`, or why it refused.
pub(super) fn handed_over(state: &DaemonState, account: &str) -> Result<BTreeMap<String, String>, String> {
    handed_over_in(state, account, BTreeMap::new())
}

/// As [`handed_over`], for a Run whose environment already holds `environment`.
pub(super) fn handed_over_in(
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

pub(super) fn env_of(pairs: &[(&str, &str)]) -> BTreeMap<String, String> {
    pairs
        .iter()
        .map(|(name, value)| ((*name).to_owned(), (*value).to_owned()))
        .collect()
}
