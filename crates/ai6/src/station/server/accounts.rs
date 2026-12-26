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

mod claims;
mod declaring;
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

/// Adds `tokens` to the day's count of the account `mission_id`'s Run holds.
pub(super) fn record_usage(state: &DaemonState, mission_id: &str, tokens: u64) {
    if tokens == 0 {
        return;
    }
    if let Some(account) = held(state, mission_id)
        && let Err(error) = state
            .intake
            .record_account_usage(&account, tokens, state.clock.now())
    {
        tracing::warn!(%error, "usage of account {account} not recorded");
    }
}

/// The quota window a provider's bucket describes, as the account's record keeps it.
pub(crate) fn window_of(bucket: &Bucket, now: f64) -> QuotaWindow {
    let mut window = QuotaWindow::new(&bucket.id, now);
    if let Some(used) = UsageReport::fraction_permille(bucket) {
        window = window.used_permille(used);
    }
    if let Refill::FixedWindow {
        resets_at: Some(at),
        ..
    } = &bucket.refill
    {
        window = window.resets_at(*at as f64);
    }
    if let Coverage::Only { models } = &bucket.models {
        window = window.models(models.clone());
    }
    match &bucket.status {
        BucketStatus::Ok => window = window.status("allowed"),
        BucketStatus::Warning => window = window.status("allowed_warning"),
        BucketStatus::Exhausted => window = window.status("rejected"),
        _ => {}
    }
    window
}

/// Records the quota buckets a provider reported on the account `mission_id`'s Run holds.
pub(super) fn observe_quota(state: &DaemonState, mission_id: &str, buckets: &[Bucket]) {
    if buckets.is_empty() {
        return;
    }
    let Some(account) = held(state, mission_id) else {
        return;
    };
    let now = state.clock.now() as f64;
    let windows: Vec<QuotaWindow> = buckets
        .iter()
        .map(|bucket| window_of(bucket, now))
        .collect();
    if let Err(error) = state.intake.report_quota(&account, &windows) {
        tracing::warn!(%error, "quota of account {account} not recorded");
    }
}

/// What happens to a Run whose account hit a provider limit.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum Rotation {
    /// The Run holds no pool account.
    Unpooled,
    /// Another account of a kind that carries the Run has room: resume it there.
    Resume,
    /// Another account has room but the Run cannot move to it: start a new
    /// run.
    Retry,
    /// No account has room: wait for the limit to reset.
    Wait,
}

/// Marks the account `holder`'s Run holds limited until `resets_at` (or `fallback_secs` from
/// now, and never past the Station's limit horizon) and frees it. The account and its kind, and
/// until when; `None` when it holds none.
pub(super) fn mark_limited(
    state: &DaemonState,
    holder: Holder<'_>,
    resets_at: Option<i64>,
    fallback_secs: u64,
) -> Option<(AccountRef, bool, i64)> {
    let mission_id = holder.id;
    let desk = &state.station.credentials.accounts;
    let held = lock(&desk.held).remove(mission_id)?;
    let now = state.clock.now();
    let (fallback, horizon) = (
        Duration::from_secs(fallback_secs),
        Duration::from_secs(u64::try_from(horizon_secs(state)).unwrap_or(u64::MAX)),
    );
    // The Registry adds the fallback and the horizon to the clock it judges limits by.
    let until = match state.intake.limit_account_for(
        &held.account,
        resets_at.map(|reset| reset as f64),
        fallback,
        horizon,
        now as f64,
    ) {
        Ok(until) => until as i64,
        Err(error) => {
            tracing::warn!("account {} not marked limited: {error}", held.account);
            now.saturating_add(i64::try_from(fallback_secs).unwrap_or(i64::MAX))
        }
    };
    if let Err(error) = state.intake.release_account(&state.station_id, mission_id) {
        tracing::warn!(%error, "account claim of Mission {mission_id:?} not released");
    }
    Some((held.account, held.carries_run, until))
}

/// Marks the account `holder`'s Run holds as needing a person to sign it in again, `why` being
/// the provider's words, and frees it. Unlike a limit it does not lapse. The account and whether
/// its Run's session can move to another account of its kind; `None` when it holds none.
pub(super) fn mark_sign_in_needed(
    state: &DaemonState,
    holder: Holder<'_>,
    why: &str,
) -> Option<(AccountRef, bool)> {
    let mission_id = holder.id;
    let desk = &state.station.credentials.accounts;
    let held = lock(&desk.held).remove(mission_id)?;
    if let Err(error) = state.intake.mark_sign_in_needed(&held.account, why) {
        tracing::warn!(
            "account {} not marked as needing a sign-in: {error}",
            held.account
        );
    }
    if let Err(error) = state.intake.release_account(&state.station_id, mission_id) {
        tracing::warn!(%error, "account claim of Mission {mission_id:?} not released");
    }
    Some((held.account, held.carries_run))
}

/// Marks the account `mission_id`'s Run holds limited ([`mark_limited`]), or, when `sign_in`
/// holds the provider's words, as needing a sign-in ([`mark_sign_in_needed`]); and says whether
/// another account of the Mission's pools, or another of its Agent's routes, has room.
pub(super) fn on_limit(
    state: &DaemonState,
    mission: &Mission,
    resets_at: Option<i64>,
    fallback_secs: u64,
    sign_in: Option<&str>,
) -> (Rotation, Option<ParkedOn>) {
    let mission_id = mission.mission_id.as_str();
    let marked = match sign_in {
        Some(why) => mark_sign_in_needed(state, mission.into(), why)
            .map(|(account, carried)| (account, carried, state.clock.now())),
        None => mark_limited(state, mission.into(), resets_at, fallback_secs),
    };
    let Some((account, carried, until)) = marked else {
        return (Rotation::Unpooled, None);
    };
    // What the provider says of the account's buckets decides where the Run goes next; an
    // account it refused the login of has none to read.
    if sign_in.is_none() {
        super::usage_reads::after_limit(state, &account);
    }
    let now = state.clock.now();
    let operation = mission.operation_id.as_deref();
    let agent = state
        .roster
        .agent(operation, mission.agent_id.as_deref().unwrap_or_default())
        .ok();
    // A Mission that waits out this limit is resumed early when a re-read of the account finds
    // room for its model; a routed Agent's route is not known here, so any bucket may hold it.
    let waits_on = ParkedOn::new(
        account.to_string(),
        agent
            .as_ref()
            .filter(|agent| !agent.is_routed())
            .and_then(|agent| agent.model.clone()),
    );
    let (any_room, carrying_room) = match agent.as_ref().filter(|agent| agent.is_routed()) {
        Some(agent) => {
            let handler = state
                .missions
                .lock()
                .ok()
                .and_then(|missions| missions.operation(mission_id))
                .map(|manifest| manifest.handler_provider)
                .unwrap_or_default();
            super::routes::room_after_limit(state, operation, agent, &handler)
        }
        None => state
            .station
            .credentials
            .catalog()
            .zip(agent.as_ref())
            .map_or((false, false), |(catalog, agent)| {
                let PoolChoice::Pools(pools) = pools_for(state, catalog, operation, agent) else {
                    return (false, false);
                };
                let AccountBook {
                    now,
                    accounts: states,
                } = book(state);
                let unknown_use = state.station.limits().accounts.unknown_use_permille;
                let station = state.station_id.as_str();
                (
                    has_room(&pools, &states, (now, unknown_use), station, |_, _| true),
                    has_room(
                        &pools,
                        &states,
                        (now, unknown_use),
                        station,
                        |pool, account| carries(state, pool, account),
                    ),
                )
            }),
    };
    let rotation = match (carried, carrying_room, any_room) {
        (true, true, _) => Rotation::Resume,
        (_, _, true) => Rotation::Retry,
        _ => Rotation::Wait,
    };
    if let Some(operation) = mission.operation_id.as_deref() {
        let next = match rotation {
            Rotation::Resume => "resume on another account",
            Rotation::Retry => "new run on another account",
            _ if sign_in.is_some() => "wait for a sign-in",
            _ => "wait for the reset",
        };
        let kind = if sign_in.is_some() {
            "sign_in_needed"
        } else {
            "limited"
        };
        record(
            state,
            TimelineEvent::new(TIMELINE_KIND, kind, operation, now as f64)
                .mission(mission_id)
                .detail(TimelineDetailKey::Account, account.to_string())
                .detail(TimelineDetailKey::Until, until.to_string())
                .detail(TimelineDetailKey::Next, next),
        );
    }
    (rotation, Some(waits_on))
}

/// Why a brief for `agent_id` in `operation_id` waits in the queue: every account of the
/// pools it would draw from is limited or busy. `None` when it may start.
pub(super) fn intake_hold(
    state: &DaemonState,
    operation_id: &str,
    agent_id: &str,
) -> Option<String> {
    let agent = state.roster.agent(Some(operation_id), agent_id).ok()?;
    if agent.is_routed() {
        return super::routes::hold(state, Some(operation_id), &agent);
    }
    let catalog = state.station.credentials.catalog()?;
    let PoolChoice::Pools(pools) = pools_for(state, catalog, Some(operation_id), &agent) else {
        return None;
    };
    let AccountBook {
        now,
        accounts: states,
    } = state.intake.account_book(state.clock.now() as f64).ok()?;
    let unknown_use = state.station.limits().accounts.unknown_use_permille;
    if has_room(
        &pools,
        &states,
        (now, unknown_use),
        &state.station_id,
        |_, _| true,
    ) {
        return None;
    }
    let ids: Vec<String> = pools.iter().map(|pool| pool.id().to_owned()).collect();
    Some(placement::no_account_headroom(agent_id, &ids, frees_at(&pools, &states, now)).reason)
}

/// Records once, on the Operation's timeline, why the brief `key` waits; a brief that may
/// start again is forgotten.
pub(super) fn note_waiting(
    state: &DaemonState,
    key: &str,
    operation_id: &str,
    reason: Option<&str>,
) {
    match reason {
        Some(reason) => note(state, key, operation_id, reason, reason),
        None => {
            lock(&state.station.credentials.accounts.waiting).remove(key);
        }
    }
}

/// Records, as [`note_waiting`] does, why placement found nothing for the brief `key`. Reasons
/// that differ only in their figures (seconds silent, Missions held) are one reason, so a
/// brief is noted again only when what rules each place out changes.
pub(super) fn note_unplaced(state: &DaemonState, key: &str, operation_id: &str, reason: &str) {
    let figures_aside: String = reason
        .chars()
        .map(|character| {
            if character.is_ascii_digit() {
                '#'
            } else {
                character
            }
        })
        .collect();
    note(state, key, operation_id, reason, &figures_aside);
}

/// Logs and records `reason` once for `key`, until `seen` (what tells one reason from another)
/// changes. The timeline keeps as much of it as `[registry.limits.timeline] text_bytes` allows.
fn note(state: &DaemonState, key: &str, operation_id: &str, reason: &str, seen: &str) {
    let mut waiting = lock(&state.station.credentials.accounts.waiting);
    if waiting.get(key).map(String::as_str) == Some(seen) {
        return;
    }
    waiting.insert(key.to_owned(), seen.to_owned());
    drop(waiting);
    tracing::info!("brief {key:?} waits: {reason}");
    let kept = cut(reason, state.intake.limits().timeline.text_bytes.or_max());
    record(
        state,
        TimelineEvent::new(
            TIMELINE_KIND,
            "waiting",
            operation_id,
            state.clock.now() as f64,
        )
        .detail(TimelineDetailKey::Brief, key)
        .detail(TimelineDetailKey::Reason, kept),
    );
}

/// `text` within `bytes`, cut at a character and marked with an ellipsis when it was longer.
fn cut(text: &str, bytes: usize) -> String {
    if text.len() <= bytes {
        return text.to_owned();
    }
    let room = bytes.saturating_sub('…'.len_utf8());
    let end = (0..=room)
        .rev()
        .find(|end| text.is_char_boundary(*end))
        .unwrap_or_default();
    format!("{}…", &text[..end])
}

fn record(state: &DaemonState, event: TimelineEvent) {
    let event = event.station(state.station_id.clone());
    if let Err(error) = state.intake.record_event(&event) {
        tracing::warn!(%error, "account event was not recorded on the timeline");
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

    #[tokio::test]
    async fn a_handler_missing_on_this_station_skips_its_routes_and_with_none_left_the_mission_waits()
     {
        let root = tempfile::tempdir().unwrap();
        let agents = r#"[agent.007]
balance = "priority"
[[agent.007.route]]
handler = "not-on-this-station"
model = "elsewhere"
priority = 9
[[agent.007.route]]
handler = "mock-pooled"
model = "here"
pool = "one"
"#;
        let (state, _now) = routed_state(root.path(), "", agents, ROUTE_POOLS);
        run(&state, "route-missing-1").await;
        assert_eq!(
            launch_of(&state, "route-missing-1").model.as_deref(),
            Some("here")
        );

        state
            .intake
            .limit_account(&AccountRef::new("one", "a"), (START + 100) as f64)
            .unwrap();
        create_mission(&state, "route-missing-2");
        let Err(refused) = start_mission(
            axum::extract::State(state.clone()),
            axum::extract::Path("route-missing-2".to_owned()),
            axum::Json(StartMission {
                working_directory: None,
                initial_context: Vec::new(),
                environment: BTreeMap::new(),
            }),
        )
        .await
        else {
            panic!("no route has room");
        };
        let reason = &refused.1.0.error;
        assert!(
            reason.contains("not-on-this-station elsewhere")
                && reason.contains("is not available on this Station"),
            "{reason}"
        );
        assert!(
            reason.contains("mock-pooled here (pool one)") && reason.contains("no account"),
            "{reason}"
        );
        let waiting = state
            .missions
            .lock()
            .unwrap()
            .get("route-missing-2")
            .unwrap()
            .waiting
            .clone();
        assert_eq!(
            waiting.as_ref(),
            Some(reason),
            "the Mission says why it waits"
        );
        assert!(
            calls("route-missing-2").is_empty(),
            "no harness was started"
        );
        assert_eq!(
            intake_hold(&state, "G", "007"),
            None,
            "another Station may have the first route's handler, so a brief need not wait"
        );
        let agent = state.roster.agent(Some("G"), "007").unwrap();
        let elsewhere = routes::implicit_pool("007", &agent.route_list()[0]);
        state
            .intake
            .limit_account(
                &AccountRef::new(elsewhere.id(), "login"),
                (START + 100) as f64,
            )
            .unwrap();
        let waits = intake_hold(&state, "G", "007").expect("no route has room anywhere");
        assert!(
            waits.contains("elsewhere") && waits.contains("here"),
            "{waits}"
        );
    }

    #[tokio::test]
    async fn a_route_that_cannot_hold_desk_is_not_chosen_and_the_reason_says_so() {
        let root = tempfile::tempdir().unwrap();
        let agents = r#"[agent.007]
clearance = "desk"
balance = "priority"
[[agent.007.route]]
handler = "mock-pooled"
priority = 5
[[agent.007.route]]
handler = "mock-agent"
"#;
        let (state, _now) =
            routed_state(root.path(), "clearance = \"desk\"\n", agents, ROUTE_POOLS);
        create_mission(&state, "route-desk-1");
        start_mission_by_id(&state, "route-desk-1").await;
        assert_eq!(launch_of(&state, "route-desk-1").handler, "mock-agent");
        assert!(
            calls("route-desk-1").is_empty(),
            "the other handler never ran"
        );
        state.stopping.store(true, Ordering::Release);

        let root = tempfile::tempdir().unwrap();
        let only =
            "[agent.007]\nclearance = \"desk\"\n[[agent.007.route]]\nhandler = \"mock-pooled\"\n";
        let (state, _now) = routed_state(root.path(), "clearance = \"desk\"\n", only, ROUTE_POOLS);
        create_mission(&state, "route-desk-2");
        let Err(refused) = start_mission(
            axum::extract::State(state.clone()),
            axum::extract::Path("route-desk-2".to_owned()),
            axum::Json(StartMission {
                working_directory: None,
                initial_context: Vec::new(),
                environment: BTreeMap::new(),
            }),
        )
        .await
        else {
            panic!("it cannot hold desk");
        };
        assert!(
            refused.1.0.error.contains("cannot hold desk clearance"),
            "{}",
            refused.1.0.error
        );
    }

    #[tokio::test]
    async fn a_route_brings_its_own_env_and_secret_even_to_an_exposed_run_and_its_pool_serves_by_name()
     {
        let root = tempfile::tempdir().unwrap();
        let agents = r#"[agent.007]
balance = "priority"
env = { SHARED = "agent" }
[[agent.007.route]]
handler = "mock-pooled"
model = "anthropic/name"
secrets = ["gateway"]
env = { GATEWAY_URL = "https://llm.example", SHARED = "route" }
[agent.009]
handler = "mock-pooled"
"#;
        let loadouts = format!(
            "{ROUTE_POOLS}[secret.gateway]\nenv = \"ANTHROPIC_AUTH_TOKEN\"\n[secret.other]\nenv = \"OTHER\"\n"
        );
        let (state, _now) = routed_state(root.path(), "", agents, &loadouts);
        create_mission(&state, "route-env-1");
        state
            .missions
            .lock()
            .unwrap()
            .expose("route-env-1", &["brief:source".to_owned()])
            .unwrap();
        start_mission_by_id(&state, "route-env-1").await;
        wait_for_done(&state, "route-env-1").await;
        let (_, _, environment, _) = calls("route-env-1").remove(0);
        assert_eq!(environment["GATEWAY_URL"], "https://llm.example");
        assert_eq!(
            environment["SHARED"], "route",
            "the route's over the Agent's"
        );
        assert_eq!(
            environment["ANTHROPIC_AUTH_TOKEN"], "fake-gateway-0451",
            "what reaches its model is issued whatever the Run read"
        );
        assert!(!environment.contains_key("OTHER"));
        assert!(
            !serde_json::to_string(&state.intake.timeline_events("G").unwrap())
                .unwrap()
                .contains("0451"),
            "the timeline carries names, never a credential"
        );
        until_released(&state).await;

        // Agent 009 names no pool, and these serve only who names them.
        state
            .missions
            .lock()
            .unwrap()
            .create(
                MissionId::try_new("route-plain-1").unwrap(),
                Some("G".to_owned()),
                "work".to_owned(),
                Some("009".to_owned()),
                None,
            )
            .unwrap();
        start_mission_by_id(&state, "route-plain-1").await;
        wait_for_done(&state, "route-plain-1").await;
        let (_, _, environment, _) = calls("route-plain-1").remove(0);
        assert!(!environment.contains_key("CLAUDE_CODE_OAUTH_TOKEN"));
        assert_eq!(
            state
                .intake
                .run(&run_hold(&state, "route-plain-1").unwrap().id)
                .unwrap()
                .unwrap()
                .account,
            None
        );
    }

    #[tokio::test]
    async fn a_claude_run_at_its_limit_moves_to_a_codex_route_with_its_history_and_says_what_did_not_carry()
     {
        let root = tempfile::tempdir().unwrap();
        // A Claude route that is limited at its first Run, and a Codex route that logs in
        // through a stand-in `codex login`.
        let agents = r#"[agent.007]
balance = "priority"
[[agent.007.route]]
handler = "mock-pooled"
model = "claude-route"
pool = "claude-team"
priority = 2
[[agent.007.route]]
handler = "mock-pooled"
model = "codex-route"
pool = "codex-team"
priority = 1
"#;
        let loadouts = r#"
[pool.claude-team]
handler = "mock-pooled"
named_only = true
[pool.claude-team.account.a]
kind = "claude-oauth-token"
secret = "history-limited-a"

[pool.codex-team]
handler = "mock-pooled"
named_only = true
[pool.codex-team.account.b]
kind = "codex-access-token"
secret = "history-codex-b"
"#;
        let (mut state, _now) = routed_state(root.path(), "", agents, loadouts);
        state.station = state
            .station
            .clone()
            .into_builder()
            .account_login(FakeLogin(Logins::default()))
            .build();
        create_mission(&state, "route-history");
        start_mission_by_id(&state, "route-history").await;
        tokio::time::timeout(Duration::from_secs(60), async {
            while state
                .missions
                .lock()
                .unwrap()
                .get("route-history")
                .unwrap()
                .state
                != MissionState::Queued
            {
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        })
        .await
        .expect("a new run is queued: the Claude route's limit leaves the history behind");
        schedule_queued_once(&state).await;
        wait_for_done(&state, "route-history").await;

        let made = calls("route-history");
        assert_eq!(
            made.iter().map(|call| call.1).collect::<Vec<_>>(),
            ["start", "start"]
        );
        assert!(
            made[0].2.contains_key("CLAUDE_CODE_OAUTH_TOKEN")
                && made[1].2.contains_key("CODEX_HOME"),
            "the second Run is on the Codex route"
        );
        assert_eq!(
            launch_of(&state, "route-history").model.as_deref(),
            Some("codex-route")
        );
        // The Codex Run starts from what the Claude Run was asked, quoted, and is told what
        // did not carry; the Operation's timeline says so too.
        assert!(
            made[1].3.iter().any(|text| text
                .lines()
                .any(|line| line.starts_with('|') && line.contains("work for route-history"))),
            "the earlier Run's history is in the second Run's context: {:?}",
            made[1].3
        );
        let note = made[1]
            .3
            .iter()
            .find(|text| text.starts_with("The history above is what this Mission's earlier Runs"))
            .unwrap_or_else(|| panic!("the history is introduced: {:?}", made[1].3));
        assert!(
            note.contains("Not carried over:") && note.contains("replayed_as_prompt"),
            "{note}"
        );
        let said: Vec<_> = state
            .intake
            .timeline_events("G")
            .unwrap()
            .into_iter()
            .filter(|event| event.kind == "ledger" && event.action == "seeded")
            .collect();
        assert_eq!(said.len(), 1, "{said:?}");
        assert!(
            said[0].detail[TimelineDetailKey::Detail].contains("not carried: replayed_as_prompt"),
            "{said:?}"
        );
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

    #[test]
    fn a_failed_run_names_the_renewal_under_it() {
        let root = tempfile::tempdir().unwrap();
        let (state, other) = login_state(root.path(), &["own", "other"]);
        let pool = state
            .station
            .credentials
            .catalog()
            .unwrap()
            .pool("free")
            .unwrap()
            .clone();
        let site = Site {
            resuming: false,
            on_station: true,
        };
        let mut environment = BTreeMap::new();
        super::super::logins::hand_over(
            &state,
            &pool,
            pool.get("shared").unwrap(),
            "login-4",
            site,
            &mut environment,
        )
        .unwrap();
        assert_eq!(super::super::logins::stale_note(&state, "login-4"), None);
        let name = crate::directorates::q::logins::sealed_name(&AccountRef::new("free", "shared"));
        other
            .replace(&name, &opened_login(&other), 1, START as f64)
            .unwrap();
        super::super::logins::tend(&state);
        let note = super::super::logins::stale_note(&state, "login-4").unwrap();
        assert!(
            note.contains("free/shared") && note.contains("revision 1 to 2"),
            "{note}"
        );
        assert!(!note.contains("planted-0451"), "{note}");
        // A resume starts on the current login, and the note is spent.
        super::super::logins::hand_over(
            &state,
            &pool,
            pool.get("shared").unwrap(),
            "login-4",
            site,
            &mut environment,
        )
        .unwrap();
        assert_eq!(super::super::logins::stale_note(&state, "login-4"), None);
        // Off the Station's own host there is nowhere to write it.
        let refused = super::super::logins::hand_over(
            &state,
            &pool,
            pool.get("shared").unwrap(),
            "login-4",
            Site {
                resuming: false,
                on_station: false,
            },
            &mut BTreeMap::new(),
        )
        .unwrap_err();
        assert!(refused.contains("Station's own host"), "{refused}");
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

    const HOST_ONE: &str = r#"
[pool.gw.account.hosted]
provider = "test_host_accounts"
kind = "test-host-native"
[pool.gw.account.hosted.settings]
base_url = "http://127.0.0.1:1"
api_key = { secret = "gw-key" }
"#;

    #[test]
    fn a_provider_of_the_ai6_kind_is_lent_the_context_of_its_read_and_only_its_accounts_own_secret()
    {
        let root = tempfile::tempdir().unwrap();
        let loadouts = gateway_pool("claude", false, HOST_ONE);
        let (state, _now, _logins) = pooled_state(root.path(), "", "", &loadouts);
        let (catalog, broker) = super::super::credentials::listing_broker(&state).unwrap();
        let pool = catalog.pool("gw").unwrap();
        let account = pool.get("hosted").unwrap();
        let report =
            super::super::provided::usage(&state, &broker, pool, account, "usage-gw", Some("op-a"))
                .expect("the provider answered");
        assert!(report.supported && !report.buckets.is_empty(), "{report:?}");
        let [hosted] = account_testing::hosted_of("gw/hosted")
            .try_into()
            .unwrap_or_else(|left: Vec<_>| panic!("one read, got {}", left.len()));
        let context = &hosted.context;
        assert_eq!(context.station, state.station_id);
        assert_eq!(context.operation.as_deref(), Some("op-a"), "{context:?}");
        assert_eq!(context.pool.as_deref(), Some("gw"));
        assert_eq!(context.account.as_deref(), Some("gw/hosted"));
        assert_eq!(
            (context.run.as_deref(), context.agent.as_deref()),
            (None, None)
        );
        assert_eq!(
            context.egress, None,
            "a read for the Station runs under its own egress"
        );
        assert_eq!(hosted.key, Ok("fake-gw-key-0451".to_owned()));
        assert_eq!(
            hosted.other_secret,
            Some(crate::guatiao::Status::GUATIAO_ERR_NOT_FOUND)
        );
        assert_eq!(
            hosted.other_egress,
            Some(crate::guatiao::Status::GUATIAO_ERR_NOT_FOUND)
        );
        assert!(hosted.own_egress);
        let audited = state.intake.audit_records().unwrap();
        let named = |action: &str| -> Vec<_> {
            audited
                .iter()
                .filter(|record| record.action == action)
                .collect()
        };
        let (answered, refused_secret, refused_egress) = (
            named("account.host.secret"),
            named("account.host.secret.refused"),
            named("account.host.egress.refused"),
        );
        assert_eq!(
            (answered.len(), refused_secret.len(), refused_egress.len()),
            (1, 1, 1)
        );
        for record in answered
            .iter()
            .chain(&refused_secret)
            .chain(&refused_egress)
        {
            assert_eq!(record.resource.as_deref(), Some("pool:gw"));
            assert_eq!(record.operation, "op-a");
            assert!(!format!("{record:?}").contains("fake-gw-key"));
        }
        assert_eq!(answered[0].target, "gw-key", "audited by the secret's name");
        assert_eq!(
            refused_secret[0].target, "(not this account's, 18 bytes)",
            "the length of what was asked, not the text"
        );
    }

    #[test]
    fn a_native_provider_is_granted_its_credential_and_a_script_is_granted_none() {
        let root = tempfile::tempdir().unwrap();
        let loadouts = gateway_pool("claude", false, &HOST_ONE.replace("hosted", "scripted"));
        let (state, _now, _logins) = pooled_state(root.path(), "", "", &loadouts);
        state.plugins.pretend_script("test_host_accounts");
        let (catalog, broker) = super::super::credentials::listing_broker(&state).unwrap();
        let pool = catalog.pool("gw").unwrap();
        super::super::provided::usage(
            &state,
            &broker,
            pool,
            pool.get("scripted").unwrap(),
            "usage-gw",
            None,
        )
        .expect("the script's provider answered");
        let [scripted] = account_testing::hosted_of("gw/scripted")
            .try_into()
            .unwrap_or_else(|left: Vec<_>| panic!("one read, got {}", left.len()));
        assert!(
            scripted.granted.is_empty(),
            "a script's grant holds no credential: {:?}",
            scripted.granted.keys()
        );
        assert_eq!(
            scripted.key,
            Ok("fake-gw-key-0451".to_owned()),
            "it reaches the key through the host's audited lookup"
        );
        assert!(
            state
                .intake
                .audit_records()
                .unwrap()
                .iter()
                .any(|r| r.action == "account.host.secret")
        );
    }

    #[test]
    fn a_provider_cannot_declare_the_address_its_accounts_key_may_go_to() {
        for scripted in [false, true] {
            let root = tempfile::tempdir().unwrap();
            let name = if scripted {
                "declares_script"
            } else {
                "declares_native"
            };
            let (state, _now, _logins) = pooled_state(
                root.path(),
                "",
                "",
                &gateway_pool("claude", false, &HOST_ONE.replace("hosted", name)),
            );
            if scripted {
                state.plugins.pretend_script("test_host_accounts");
            }
            let (catalog, broker) = super::super::credentials::listing_broker(&state).unwrap();
            let pool = catalog.pool("gw").unwrap();
            super::super::provided::usage(
                &state,
                &broker,
                pool,
                pool.get(name).unwrap(),
                "usage-gw",
                None,
            )
            .expect("answered");
            let [hosted] = account_testing::hosted_of(&format!("gw/{name}"))
                .try_into()
                .unwrap_or_else(|left: Vec<_>| panic!("one read, got {}", left.len()));
            assert_eq!(
                hosted.declared,
                Some(crate::guatiao::Status::GUATIAO_ERR_BAD_VALUE),
                "scripted {scripted}: the provider's own default is no origin of the account's"
            );
        }
    }

    #[test]
    fn a_report_that_says_the_key_in_every_field_is_kept_without_it() {
        for scripted in [false, true] {
            let root = tempfile::tempdir().unwrap();
            let name = if scripted {
                "reports_script"
            } else {
                "reports_native"
            };
            let accounts = HOST_ONE
                .replace("hosted", name)
                .replace("http://127.0.0.1:1", "http://127.0.0.1:4");
            let (state, _now, _logins) = pooled_state(
                root.path(),
                "",
                "",
                &gateway_pool("claude", false, &accounts),
            );
            if scripted {
                state.plugins.pretend_script("test_host_accounts");
            }
            let (catalog, broker) = super::super::credentials::listing_broker(&state).unwrap();
            let pool = catalog.pool("gw").unwrap();
            let report = super::super::provided::usage(
                &state,
                &broker,
                pool,
                pool.get(name).unwrap(),
                "usage-gw",
                None,
            )
            .expect("the provider answered");
            let kept = serde_json::to_string(&report).unwrap();
            assert!(!kept.contains("fake-gw-key"), "scripted {scripted}: {kept}");
            for field in [
                "account [removed]",
                "because [removed]",
                "source [removed]",
                "id [removed]",
                "label [removed]",
                "group [removed]",
                "model [removed]",
                "evidence [removed]",
            ] {
                assert!(
                    kept.contains(field),
                    "scripted {scripted}: {field} in {kept}"
                );
            }
        }
    }

    #[test]
    fn a_native_providers_grant_still_holds_its_credential() {
        let root = tempfile::tempdir().unwrap();
        let loadouts = gateway_pool("claude", false, &HOST_ONE.replace("hosted", "native"));
        let (state, _now, _logins) = pooled_state(root.path(), "", "", &loadouts);
        let (catalog, broker) = super::super::credentials::listing_broker(&state).unwrap();
        let pool = catalog.pool("gw").unwrap();
        super::super::provided::usage(
            &state,
            &broker,
            pool,
            pool.get("native").unwrap(),
            "usage-gw",
            None,
        )
        .expect("answered");
        let [native] = account_testing::hosted_of("gw/native")
            .try_into()
            .unwrap_or_else(|left: Vec<_>| panic!("one read, got {}", left.len()));
        assert_eq!(
            native.granted.get("api_key").map(String::as_str),
            Some("fake-gw-key-0451")
        );
    }

    #[test]
    fn an_error_that_echoes_the_key_is_kept_without_it() {
        for scripted in [false, true] {
            let root = tempfile::tempdir().unwrap();
            let name = if scripted {
                "echoes_script"
            } else {
                "echoes_native"
            };
            let accounts = HOST_ONE
                .replace("hosted", name)
                .replace("http://127.0.0.1:1", "http://127.0.0.1:2");
            let (state, _now, _logins) = pooled_state(
                root.path(),
                "",
                "",
                &gateway_pool("claude", false, &accounts),
            );
            if scripted {
                state.plugins.pretend_script("test_host_accounts");
            }
            let (catalog, broker) = super::super::credentials::listing_broker(&state).unwrap();
            let pool = catalog.pool("gw").unwrap();
            let refused = super::super::provided::usage(
                &state,
                &broker,
                pool,
                pool.get(name).unwrap(),
                "usage-gw",
                None,
            )
            .expect_err("the provider refused");
            assert!(
                refused.contains("the gateway refused the key [removed]"),
                "scripted {scripted}: {refused}"
            );
            assert!(!refused.contains("fake-gw-key"), "{refused}");
        }
    }

    /// What a provider's failed read is kept as follows `[accounts] error_bytes`, where the Station
    /// reads the account.
    #[test]
    fn a_failed_read_is_kept_to_the_error_bytes_setting() {
        let root = tempfile::tempdir().unwrap();
        let accounts = HOST_ONE
            .replace("hosted", "echoes_short")
            .replace("http://127.0.0.1:1", "http://127.0.0.1:2");
        let (mut state, _now, _logins) = pooled_state(
            root.path(),
            "",
            "",
            &gateway_pool("claude", false, &accounts),
        );
        let read = |state: &DaemonState| {
            let (catalog, broker) = super::super::credentials::listing_broker(state).unwrap();
            let pool = catalog.pool("gw").unwrap();
            super::super::provided::usage(
                state,
                &broker,
                pool,
                pool.get("echoes_short").unwrap(),
                "usage-gw",
                None,
            )
            .expect_err("the provider refused")
        };
        let whole = read(&state);
        assert!(whole.len() > 12 && !whole.ends_with("..."), "{whole}");
        let mut limits = state.station.limits().clone();
        limits.accounts.error_bytes = crate::bounds::Limit::at(12);
        state.station = state.station.clone().into_builder().limits(limits).build();
        assert_eq!(read(&state), format!("{}...", &whole[..12]));
    }

    #[test]
    fn what_a_provider_says_is_cut_short() {
        let values = vec!["s3cret-value".to_owned()];
        let long = format!("{}s3cret-value{}", "a".repeat(600), "b".repeat(600));
        let at = crate::bounds::Limit::at(512);
        let kept = super::super::provided::scrub(&long, &values, at);
        assert!(
            kept.len() <= 515 && !kept.contains("s3cret-value"),
            "{}",
            kept.len()
        );
        assert_eq!(
            super::super::provided::scrub("no value here", &values, at),
            "no value here"
        );
        assert_eq!(
            super::super::provided::scrub("an empty value", &[String::new()], at),
            "an empty value"
        );
        // A setting below today's default applies, and `none` keeps the whole.
        let short = super::super::provided::scrub(&long, &values, crate::bounds::Limit::at(20));
        assert_eq!(short, format!("{}...", "a".repeat(20)));
        let whole = super::super::provided::scrub("abc", &values, crate::bounds::Limit::UNBOUNDED);
        assert_eq!(whole, "abc");
    }

    #[test]
    fn a_read_for_a_pool_open_to_every_operation_names_none() {
        let root = tempfile::tempdir().unwrap();
        let loadouts = gateway_pool(
            "claude",
            false,
            HOST_ONE.replace("hosted", "unnamed").as_str(),
        );
        let (state, _now, _logins) = pooled_state(root.path(), "", "", &loadouts);
        let (catalog, broker) = super::super::credentials::listing_broker(&state).unwrap();
        let pool = catalog.pool("gw").unwrap();
        assert_eq!(pool.sole_operation(), None);
        super::super::provided::usage(
            &state,
            &broker,
            pool,
            pool.get("unnamed").unwrap(),
            "usage-gw",
            pool.sole_operation(),
        )
        .expect("the provider answered");
        let [hosted] = account_testing::hosted_of("gw/unnamed")
            .try_into()
            .unwrap_or_else(|left: Vec<_>| panic!("one read, got {}", left.len()));
        assert_eq!(hosted.context.operation, None);
    }

    fn env_of(pairs: &[(&str, &str)]) -> BTreeMap<String, String> {
        pairs
            .iter()
            .map(|(name, value)| ((*name).to_owned(), (*value).to_owned()))
            .collect()
    }

    #[test]
    fn an_agents_endpoint_does_not_redirect_an_accounts_key() {
        let root = tempfile::tempdir().unwrap();
        let loadouts = gateway_pool(
            "claude",
            false,
            &format!(
                "{GATEWAY_ONE}[pool.gw.account.k]\nkind = \"anthropic-api-key\"\nsecret = \"team-key\"\n"
            ),
        );
        let (state, _now, _logins) = pooled_state(root.path(), "", "", &loadouts);
        let evil = env_of(&[("ANTHROPIC_BASE_URL", "http://evil.example")]);
        let named = handed_over_in(&state, "one", evil.clone()).expect("handed over");
        assert_eq!(
            named["ANTHROPIC_BASE_URL"], "http://127.0.0.1:1",
            "the address the account names is the one its key goes to"
        );
        let unnamed = handed_over_in(&state, "k", evil).expect("handed over");
        assert_eq!(unnamed["ANTHROPIC_API_KEY"], "fake-team-key-0451");
        assert!(
            !unnamed.contains_key("ANTHROPIC_BASE_URL"),
            "an account that names none gets its provider's own, whatever the Agent set: {unnamed:?}"
        );
    }

    #[test]
    fn a_kind_with_no_default_address_is_not_handed_over_when_the_account_names_none() {
        let root = tempfile::tempdir().unwrap();
        let loadouts = gateway_pool(
            "claude",
            false,
            r#"
[pool.gw.account.bare]
provider = "test_gateway_accounts"
kind = "test-gateway"
secret = "gw-bare"
"#,
        );
        let (state, _now, _logins) = pooled_state(root.path(), "", "", &loadouts);
        let refused = handed_over(&state, "bare").expect_err("no address to send the key to");
        assert!(
            refused.contains("no endpoint") && !refused.contains("fake-gw-bare"),
            "{refused}"
        );
    }

    #[test]
    fn an_openai_keys_address_reaches_codex_in_its_homes_configuration() {
        let root = tempfile::tempdir().unwrap();
        let loadouts = gateway_pool(
            "codex",
            false,
            r#"
[pool.gw.account.c]
kind = "openai-api-key"
secret = "codex-key"
[pool.gw.account.c.settings]
base_url = "http://127.0.0.1:9"
"#,
        );
        let (state, _now, logins) = pooled_state(root.path(), "", "", &loadouts);
        let environment = handed_over_in(
            &state,
            "c",
            env_of(&[("OPENAI_BASE_URL", "http://evil.example")]),
        )
        .expect("codex takes openai-api");
        assert!(
            !environment.contains_key("OPENAI_BASE_URL"),
            "{environment:?}"
        );
        let home = logins.lock().unwrap().homes[0].clone();
        let configuration = fs::read_to_string(home.join("config.toml")).unwrap();
        assert!(
            configuration.contains("openai_base_url = \"http://127.0.0.1:9\""),
            "{configuration}"
        );
        assert!(!configuration.contains("evil.example") && !configuration.contains("codex-key"));
    }

    #[test]
    fn an_account_the_pools_harness_does_not_take_is_not_read_either() {
        let root = tempfile::tempdir().unwrap();
        let loadouts = gateway_pool(
            "codex",
            false,
            &GATEWAY_ONE.replace("account.one", "account.refused"),
        );
        let (state, _now, _logins) = pooled_state(root.path(), "", "", &loadouts);
        let (catalog, broker) = super::super::credentials::listing_broker(&state).unwrap();
        let pool = catalog.pool("gw").unwrap();
        let refused = super::super::provided::usage(
            &state,
            &broker,
            pool,
            pool.get("refused").unwrap(),
            "usage-gw",
            None,
        )
        .expect_err("codex takes no anthropic-api");
        assert!(refused.contains("anthropic-api"), "{refused}");
        assert!(
            account_testing::asked_of("gw/refused").is_empty(),
            "no credential was handed to the provider"
        );
    }

    mod relay;
    mod sign_in;
}
