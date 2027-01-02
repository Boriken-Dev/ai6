//! Pool accounts as every Station sees them: who is using each, how much of its provider
//! quota is left, until when it is limited, and the tokens it spent per day.
//!
//! Accounts are shared by every Station, so choosing one is a single Registry write: the
//! claim reads the candidates' states, picks by the pool's strategy and records the claim
//! under one lock (file Registry) or hold of the accounts' tables (SQL Registry). A Mission has
//! one claim, whichever Station runs it: a Station that takes the Run over takes the claim with
//! it. A claim lapses unless its Station renews it, so a Station that goes dark frees its
//! accounts with its Run leases.
//!
//! What lapses is judged by one clock: the database's, or the caller's `now` in a Registry of
//! files. [`AccountStore::account_book`] answers the accounts with the instant to judge them at.

use std::collections::BTreeMap;
use std::fmt;
use std::fs;
use std::io;
use std::path::PathBuf;
use std::time::Duration;

use serde::{Deserialize, Serialize};

use super::account_logins::{self, SharedLogin};
use super::limits::AccountLimits;
use super::newer::{self, Kind};
use super::store::{FileRegistry, invalid_data};
use crate::directorates::medical::usage::utc_day;
use crate::directorates::q::{AccountPool, PoolStrategy, pool_pick};
use crate::provider_settings::ChosenSettings;

/// One account of one pool.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
#[derive(guatiao::ToValue, guatiao::FromValue, guatiao::Schema)]
pub struct AccountRef {
    /// The pool ID.
    pub pool: String,
    /// The account's name in the pool.
    pub account: String,
}

impl AccountRef {
    /// Account `account` of pool `pool`.
    pub fn new(pool: impl Into<String>, account: impl Into<String>) -> Self {
        Self {
            pool: pool.into(),
            account: account.into(),
        }
    }
}

impl fmt::Display for AccountRef {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}/{}", self.pool, self.account)
    }
}

/// A Run a Station has, as [`AccountStore::renew_account_claims`] is told of it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AccountUse {
    /// The Mission the Run works for.
    pub mission: String,
    /// The account its harness uses, which is claimed again when the claim lapsed; `None` while
    /// it is being claimed.
    pub account: Option<AccountRef>,
    /// The Mission's Operation, when it has one.
    pub operation: Option<String>,
}

/// The accounts at one instant.
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq)]
pub struct AccountBook {
    /// The instant to judge limits, resets and claims at, as Unix seconds: by the clock a claim
    /// would be judged by.
    pub now: f64,
    /// Every account recorded, by pool and name.
    pub accounts: Vec<AccountState>,
}

/// A Run's hold on an account.
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AccountClaim {
    /// The Station running the Run.
    pub station: String,
    /// The Mission the Run works for.
    pub mission: String,
    /// When the claim was made, as Unix seconds.
    pub since: f64,
    /// When the claim lapses unless its Station renews it, as Unix seconds.
    pub expires: f64,
    /// The Mission's Operation, when it has one: the board shows another Operation's claims
    /// only as a count.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub operation: Option<String>,
}

/// How much of one provider quota window an account has used, as last reported.
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct QuotaWindow {
    /// The window's name (`five_hour`, `seven_day`, `codex:weekly`, ...).
    pub name: String,
    /// Thousandths of the window used, when the provider says.
    pub used_permille: Option<u16>,
    /// When the window resets, as Unix seconds, when the provider says.
    pub resets_at: Option<f64>,
    /// The provider's status for the window (`allowed`, `allowed_warning`, `rejected`), when
    /// it reports one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub status: Option<String>,
    /// The models the window covers, when the provider names them; empty for every model, or
    /// when it did not say.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub models: Vec<String>,
    /// When it was reported, as Unix seconds.
    pub observed_at: f64,
}

impl QuotaWindow {
    /// A report of window `name` observed at `observed_at`, with nothing else known.
    pub fn new(name: impl Into<String>, observed_at: f64) -> Self {
        Self {
            name: name.into(),
            used_permille: None,
            resets_at: None,
            status: None,
            models: Vec::new(),
            observed_at,
        }
    }

    /// Sets the models the window covers.
    #[must_use]
    pub fn models(mut self, models: Vec<String>) -> Self {
        self.models = models;
        self
    }

    /// Sets the thousandths used.
    #[must_use]
    pub fn used_permille(mut self, used: u16) -> Self {
        self.used_permille = Some(used.min(1000));
        self
    }

    /// Sets the reset time.
    #[must_use]
    pub fn resets_at(mut self, at: f64) -> Self {
        self.resets_at = Some(at);
        self
    }

    /// Sets the provider's status.
    #[must_use]
    pub fn status(mut self, status: impl Into<String>) -> Self {
        self.status = Some(status.into());
        self
    }

    /// The thousandths used at `now`: none once the window has reset, `unknown` when its
    /// provider reported none.
    pub fn use_at(&self, now: f64, unknown: u16) -> u16 {
        if self.resets_at.is_some_and(|reset| reset <= now) {
            return 0;
        }
        self.used_permille.unwrap_or(unknown)
    }
}

/// What a Station's configuration says about an account, for the board: never its secret.
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AccountProfile {
    /// The AgentHandler the pool serves.
    pub handler: String,
    /// How the harness reads the credential (`claude-oauth-token`, ...), or the kind an account provider defines
    /// (`anthropic-api-key`, ...).
    pub kind: String,
    /// The account provider that keeps the kind, for a kind a provider defines.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub provider: Option<String>,
    /// The kind's settings that name no credential, for a kind a provider defines: what the board shows of it.
    #[serde(default, skip_serializing_if = "ChosenSettings::is_empty")]
    pub settings: ChosenSettings,
    /// What using the kind brings with it, as its provider says it.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub notices: Vec<String>,
    /// The Operations that may draw from the pool.
    pub operations: Vec<String>,
    /// The account's priority.
    pub priority: i64,
    /// The most Runs that may use it at once.
    pub max_concurrent: Option<usize>,
    /// It is switched off: it takes no new Run.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub off: bool,
    /// Labels shown with the account.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub labels: BTreeMap<String, String>,
    /// Its login is kept sealed in the Registry: it has none to show until one is added.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub sealed_login: bool,
    /// Names the login the account leads to, and tells nothing of it: the accounts that name the
    /// same share its limit and `max_concurrent`. `None` where the Station cannot say. The Registry
    /// keeps it beside the record, whose stored profile an earlier build reads.
    #[serde(skip)]
    pub login: Option<String>,
}

impl AccountProfile {
    /// The profile of `account` of `pool`, open to `operations`.
    pub fn of(pool: &AccountPool, account: &str, operations: Vec<String>) -> Option<Self> {
        let account = pool.get(account)?;
        Some(Self {
            handler: pool.handler().to_owned(),
            kind: account.kind_id().to_owned(),
            provider: account
                .provided()
                .map(|provided| provided.provider_id().to_owned()),
            settings: ChosenSettings::new(),
            notices: Vec::new(),
            operations,
            priority: account.priority_value(),
            max_concurrent: account.concurrency(),
            off: account.is_off(),
            labels: account.labels().clone(),
            sealed_login: account.keeps_login_files(),
            login: None,
        })
    }
}

/// The renewal lease of a login kept sealed in the Registry: who may renew it, until when.
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RenewalLease {
    /// The Station that holds it.
    pub station: String,
    /// When it lapses unless renewed, as Unix seconds.
    pub until: f64,
}

/// What every Station may know of a login kept sealed in the Registry: never the login.
#[non_exhaustive]
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LoginState {
    /// The Stations it is sealed to.
    pub stations: Vec<String>,
    /// The sealed value's revision when this was written.
    pub revision: u64,
    /// When the login ends, as Unix seconds, when its files say.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expires_at: Option<f64>,
    /// When a renewed copy last reached the Registry, or it was added, as Unix seconds.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub renewed_at: Option<f64>,
    /// When a renewal last ran and left it as it was, as Unix seconds.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub checked_at: Option<f64>,
    /// Who may renew it now.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lease: Option<RenewalLease>,
    /// Renewals that failed since the last that did not.
    #[serde(default)]
    pub failures: u32,
    /// No renewal before this, as Unix seconds.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub next_try: Option<f64>,
    /// When a person was last warned it may lapse with no way to renew it, as Unix seconds.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub warned_at: Option<f64>,
    /// Why it can no longer be renewed without a person; `None` while it can. Its Runs go to
    /// the next account or route.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub needs_person: Option<String>,
    /// How the last renewal ended, in words that name no file content: `renewed`, `unchanged`
    /// or `failed: <why>`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_result: Option<String>,
    /// When that renewal ended, as Unix seconds.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_attempt_at: Option<f64>,
    /// Changes a person asked for that only a Station holding the login can make, oldest first.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub requests: Vec<LoginRequest>,
}

/// What a person asked of a login that a Station holding it makes: sealing needs its key.
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, tag = "action", rename_all = "snake_case")]
pub enum LoginRequestAction {
    /// Seal it to one more Station.
    AddStation {
        /// The Station.
        station: String,
    },
    /// Stop sealing it to a Station, dropping that Station's copy.
    RemoveStation {
        /// The Station.
        station: String,
    },
    /// Sign out at the provider with the account's `logout_command`, then forget the login.
    SignOutAndForget,
}

/// A change to a login waiting for a Station that holds it, and who asked.
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct LoginRequest {
    /// What is asked.
    #[serde(flatten)]
    pub action: LoginRequestAction,
    /// The person.
    pub by: String,
    /// When, as Unix seconds.
    pub at: f64,
}

/// A person's request that a Station holding an account read its usage now, and how a Station
/// answered. A request waits in the Registry because the gateway reaches no Station.
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct UsageRequest {
    /// Who asked.
    pub by: String,
    /// When, as Unix seconds.
    pub at: f64,
    /// When a Station answered, as Unix seconds; `None` while it waits.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub done_at: Option<f64>,
    /// How the answer went: `read`, `reading from <age> ago` or `not read: <why>`; never a
    /// credential.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub result: Option<String>,
    /// How many characters of the answer were left out to keep it within `[accounts] usage_result_chars`;
    /// 0 when it is whole.
    #[serde(default, skip_serializing_if = "usage_zero")]
    pub truncated: u64,
}

fn usage_zero(count: &u64) -> bool {
    *count == 0
}

impl UsageRequest {
    /// A request made at `at` by `by` that no Station has answered.
    pub fn new(by: impl Into<String>, at: f64) -> Self {
        Self {
            by: by.into(),
            at,
            done_at: None,
            result: None,
            truncated: 0,
        }
    }

    /// Whether no Station has answered it.
    pub fn waits(&self) -> bool {
        self.done_at.is_none()
    }
}

impl LoginState {
    /// Whether `station` may use it: it is sealed to that Station and no person is needed.
    pub fn usable_by(&self, station: &str) -> bool {
        self.needs_person.is_none() && self.stations.iter().any(|named| named == station)
    }

    /// Whether a lease on it is still good at `now`.
    pub fn leased_at(&self, now: f64) -> Option<&RenewalLease> {
        self.lease.as_ref().filter(|lease| lease.until > now)
    }
}

/// One account as the Registry holds it.
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AccountState {
    /// Which account.
    pub account: AccountRef,
    /// What each Station's configuration says about it, by Station ID: Stations with
    /// different rosters each keep their own.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub profiles: BTreeMap<String, AccountProfile>,
    /// The Runs using it now.
    #[serde(default)]
    pub active: Vec<AccountClaim>,
    /// The quota windows last reported, one per name.
    #[serde(default)]
    pub windows: Vec<QuotaWindow>,
    /// Until when its provider refuses work, as Unix seconds.
    pub limited_until: Option<f64>,
    /// Why its provider refuses the login and a person must sign it in again; `None` while it
    /// does not. Unlike a limit it never lapses by itself: its Runs go to the next account or
    /// route until a sign-in or a renewed login clears it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sign_in_needed: Option<String>,
    /// When a Run last claimed it, as Unix seconds.
    pub last_used: Option<f64>,
    /// Tokens its Runs and charges used per UTC day (`YYYY-MM-DD`), the last few days.
    #[serde(default)]
    pub daily_tokens: BTreeMap<String, u64>,
    /// Its login, when one is kept sealed in the Registry.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub login: Option<LoginState>,
    /// The last time a person asked for its usage to be read now.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub usage_request: Option<UsageRequest>,
    /// What the other accounts over its login say of it, as an [`AccountBook`] answers it; never
    /// stored.
    #[serde(skip)]
    pub shared: SharedLogin,
}

impl AccountState {
    /// A state with nothing recorded.
    pub fn new(account: AccountRef) -> Self {
        Self {
            account,
            profiles: BTreeMap::new(),
            active: Vec::new(),
            windows: Vec::new(),
            limited_until: None,
            sign_in_needed: None,
            last_used: None,
            daily_tokens: BTreeMap::new(),
            login: None,
            usage_request: None,
            shared: SharedLogin::default(),
        }
    }

    /// What the Stations say about it together: the first Station's settings, open to every
    /// Operation any Station names. `None` until one has declared it.
    pub fn profile(&self) -> Option<AccountProfile> {
        let mut merged = self.profiles.values().next()?.clone();
        let mut operations: Vec<String> = self
            .profiles
            .values()
            .flat_map(|profile| profile.operations.iter().cloned())
            .collect();
        operations.sort();
        operations.dedup();
        merged.operations = operations;
        Some(merged)
    }

    /// The claims still live at `now`.
    pub fn live_claims(&self, now: f64) -> impl Iterator<Item = &AccountClaim> {
        self.active.iter().filter(move |claim| claim.expires >= now)
    }

    /// The logins the Stations say it leads to.
    pub(super) fn logins(&self) -> impl Iterator<Item = &str> {
        self.profiles
            .values()
            .filter_map(|profile| profile.login.as_deref())
    }

    /// How many Runs are on its login at `now`: its own, and those of the other accounts over it.
    pub fn runs_on_login(&self, now: f64) -> usize {
        let others = self.shared.active.iter();
        self.live_claims(now).count() + others.filter(|claim| claim.expires >= now).count()
    }

    /// The most Runs its login takes at once, where `own` is the account's `max_concurrent`: the
    /// least that any account over the login sets.
    pub fn login_cap(&self, own: Option<usize>) -> Option<usize> {
        account_logins::least(own, self.shared.max_concurrent)
    }

    /// Whether its provider refuses work at `now`.
    pub fn is_limited(&self, now: f64) -> bool {
        self.limited_until.is_some_and(|until| until > now)
    }

    /// Until when it takes no Run at `now`: its provider's limit, or the reset of an allowance
    /// for every model that its last reading says is used up. Extra usage bought on top of a
    /// plan is no allowance.
    pub(crate) fn out_until(&self, now: f64) -> Option<f64> {
        self.windows
            .iter()
            .filter(|window| window.models.is_empty())
            .filter(|window| !window.name.contains("overage") && !window.name.contains("extra"))
            .filter(|window| {
                window.status.as_deref() == Some("rejected") || window.used_permille == Some(1000)
            })
            .filter_map(|window| window.resets_at)
            .chain(self.limited_until)
            .filter(|until| *until > now)
            .reduce(f64::max)
    }

    /// The use of its most used window at `now` ([`QuotaWindow::use_at`]); `unknown` when
    /// none was reported.
    pub fn highest_use(&self, now: f64, unknown: u16) -> u16 {
        self.windows
            .iter()
            .map(|window| window.use_at(now, unknown))
            .max()
            .unwrap_or(unknown)
    }

    /// The use of its most used window that counts for `model` at `now`: a window that names
    /// other models only does not. With no model named, every window counts, as in
    /// [`AccountState::highest_use`].
    pub fn highest_use_for(&self, model: Option<&str>, now: f64, unknown: u16) -> u16 {
        self.windows
            .iter()
            .filter(|window| {
                window.models.is_empty()
                    || model.is_none_or(|model| window.models.iter().any(|named| named == model))
            })
            .map(|window| window.use_at(now, unknown))
            .max()
            .unwrap_or(unknown)
    }

    /// Tokens used on the UTC day containing `now`.
    pub fn tokens_on_day(&self, now: i64) -> u64 {
        self.daily_tokens
            .get(&utc_day(now))
            .copied()
            .unwrap_or_default()
    }
}

/// One account a claim may pick, with the settings its pool gives it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AccountCandidate {
    /// The account's name in the pool.
    pub account: String,
    /// Its priority; higher first.
    pub priority: i64,
    /// The most Runs that may use it at once.
    pub max_concurrent: Option<usize>,
    /// It is switched off: no claim picks it.
    pub off: bool,
    /// Its login is kept sealed in the Registry, so it has room only where that can be opened.
    pub sealed_login: bool,
}

/// A Run's request for one account of a pool.
#[derive(Debug, Clone, PartialEq)]
pub struct AccountClaimRequest {
    pool: String,
    strategies: Vec<PoolStrategy>,
    candidates: Vec<AccountCandidate>,
    prefer: Option<String>,
    station: String,
    mission: String,
    operation: Option<String>,
    ttl: Duration,
    in_use: bool,
    unknown_use: u16,
}

impl AccountClaimRequest {
    /// A claim on any account of `pool` for `station`'s Run of `mission`, balanced as
    /// the pool says, held for `ttl` unless renewed.
    pub fn new(
        pool: &AccountPool,
        station: impl Into<String>,
        mission: impl Into<String>,
        ttl: Duration,
    ) -> Self {
        Self {
            pool: pool.id().to_owned(),
            strategies: pool.balancing().to_vec(),
            candidates: pool
                .accounts()
                .map(|account| AccountCandidate {
                    account: account.name().to_owned(),
                    priority: account.priority_value(),
                    max_concurrent: account.concurrency(),
                    off: account.is_off(),
                    sealed_login: account.keeps_login_files(),
                })
                .collect(),
            prefer: None,
            station: station.into(),
            mission: mission.into(),
            operation: None,
            ttl,
            in_use: false,
            unknown_use: crate::station::limits::AccountLimits::default().unknown_use_permille,
        }
    }

    /// Counts an account whose provider reported no use as `permille` thousandths used
    /// (default 500, the `station` record's `[accounts] unknown_use_permille`).
    #[must_use]
    pub fn unknown_use(mut self, permille: u16) -> Self {
        self.unknown_use = permille;
        self
    }

    /// Records the Mission's Operation on the claim.
    #[must_use]
    pub fn operation(mut self, operation: Option<String>) -> Self {
        self.operation = operation;
        self
    }

    /// Records a claim on the first candidate whatever its room: a harness already running
    /// on the account (a re-attached Run) is counted even past `max_concurrent` or a
    /// limit.
    #[must_use]
    pub fn in_use(mut self) -> Self {
        self.in_use = true;
        self
    }

    /// Takes `account` whenever it has room, before the strategy is consulted: a Run
    /// keeps the account its provider history lives with.
    #[must_use]
    pub fn prefer(mut self, account: impl Into<String>) -> Self {
        self.prefer = Some(account.into());
        self
    }

    /// Leaves `account` out.
    #[must_use]
    pub fn excluding(mut self, account: &str) -> Self {
        self.candidates
            .retain(|candidate| candidate.account != account);
        self
    }

    /// Considers `account` alone: a Run that cannot move to another account.
    #[must_use]
    pub fn only(mut self, account: &str) -> Self {
        self.candidates
            .retain(|candidate| candidate.account == account);
        self
    }

    /// The pool ID.
    pub fn pool(&self) -> &str {
        &self.pool
    }

    /// The accounts it may pick.
    pub fn candidates(&self) -> &[AccountCandidate] {
        &self.candidates
    }
}

/// Which account a pool's `strategies` pick among `candidates` at `now`, given their states: each
/// [`PoolStrategy`] settles the ties the ones before it left, after `prefer` when it has room. An account has room when it is
/// not switched off, not limited, its last reading does not say its allowance is used up until a reset to come, and
/// its login has fewer live claims than its `max_concurrent`. One whose use was read goes before
/// one never read, which counts as `unknown_use` thousandths used. An account whose login is kept
/// sealed also needs a login that `station` may use.
pub fn choose_account<'a>(
    strategies: &[PoolStrategy],
    candidates: &'a [AccountCandidate],
    states: &BTreeMap<String, AccountState>,
    prefer: Option<&str>,
    now: f64,
    unknown_use: u16,
    station: &str,
) -> Option<&'a AccountCandidate> {
    let active = |name: &str| states.get(name).map_or(0, |state| state.runs_on_login(now));
    let terms = Terms {
        strategies,
        prefer,
        now,
        unknown_use,
        station,
    };
    choose_among(&terms, candidates, |name| states.get(name), active)
}

/// What a choice is made by, besides the accounts.
struct Terms<'a> {
    strategies: &'a [PoolStrategy],
    prefer: Option<&'a str>,
    now: f64,
    unknown_use: u16,
    station: &'a str,
}

/// [`choose_account`], with the live claims on each account's login by the account's name.
fn choose_among<'a, 's>(
    terms: &Terms<'_>,
    candidates: &'a [AccountCandidate],
    state_of: impl Fn(&str) -> Option<&'s AccountState>,
    active: impl Fn(&str) -> usize,
) -> Option<&'a AccountCandidate> {
    let &Terms {
        strategies,
        prefer,
        now,
        unknown_use,
        station,
    } = terms;
    // Ties go to the account named first, whatever order the candidates are listed in.
    let mut listed: Vec<&'a AccountCandidate> = candidates.iter().collect();
    listed.sort_by(|left, right| left.account.cmp(&right.account));
    let entries: Vec<pool_pick::Entry> = listed
        .iter()
        .map(|candidate| {
            let state = state_of(&candidate.account);
            pool_pick::Entry {
                priority: candidate.priority,
                max_concurrent: state.map_or(candidate.max_concurrent, |state| {
                    state.login_cap(candidate.max_concurrent)
                }),
                active: active(&candidate.account),
                used_permille: Some(
                    state.map_or(unknown_use, |state| state.highest_use(now, unknown_use)),
                ),
                last_used: state.and_then(|state| state.last_used),
                unavailable: if candidate.off {
                    Some("switched off")
                } else if state.is_some_and(|state| state.out_until(now).is_some()) {
                    Some("limited")
                } else if state.is_some_and(|state| state.sign_in_needed.is_some()) {
                    Some("its login needs a sign-in")
                } else if candidate.sealed_login
                    && !state
                        .and_then(|state| state.login.as_ref())
                        .is_some_and(|login| login.usable_by(station))
                {
                    Some("its sealed login cannot be opened here")
                } else {
                    None
                },
            }
        })
        .collect();
    let prefer = prefer.and_then(|name| listed.iter().position(|each| each.account == name));
    if let Some(kept) = prefer
        && pool_pick::pick(strategies, &entries, prefer, unknown_use) == Some(kept)
    {
        return Some(listed[kept]);
    }
    let read: Vec<pool_pick::Entry> = entries
        .iter()
        .zip(&listed)
        .map(|(entry, candidate)| {
            let mut entry = entry.clone();
            if state_of(&candidate.account).is_none_or(|state| state.windows.is_empty()) {
                entry.unavailable.get_or_insert("never read");
            }
            entry
        })
        .collect();
    pool_pick::pick(strategies, &read, None, unknown_use)
        .or_else(|| pool_pick::pick(strategies, &entries, None, unknown_use))
        .map(|at| listed[at])
}

impl AccountClaimRequest {
    /// The candidate that takes the Run at `now`, given each account's record, which the others
    /// over its login were joined to, and how many other Runs are on that login, by name.
    pub(super) fn choose<'s>(
        &self,
        now: f64,
        state_of: impl Fn(&str) -> Option<&'s AccountState>,
        active: impl Fn(&str) -> usize,
    ) -> Option<&AccountCandidate> {
        if self.in_use {
            return self.candidates.first();
        }
        let terms = Terms {
            strategies: &self.strategies,
            prefer: self.prefer.as_deref(),
            now,
            unknown_use: self.unknown_use,
            station: &self.station,
        };
        choose_among(&terms, &self.candidates, state_of, active)
    }

    /// Whether the claim is of an account the Run uses already, whatever its room.
    #[cfg(any(feature = "sqlite", feature = "postgres"))]
    pub(super) const fn is_in_use(&self) -> bool {
        self.in_use
    }

    /// The Station that asks.
    #[cfg(any(feature = "sqlite", feature = "postgres"))]
    pub(super) fn station(&self) -> &str {
        &self.station
    }

    /// The Mission the Run works for.
    #[cfg(any(feature = "sqlite", feature = "postgres"))]
    pub(super) fn mission(&self) -> &str {
        &self.mission
    }

    /// The Mission's Operation.
    #[cfg(any(feature = "sqlite", feature = "postgres"))]
    pub(super) fn of_operation(&self) -> Option<&str> {
        self.operation.as_deref()
    }

    /// How long the claim lasts unless renewed.
    #[cfg(any(feature = "sqlite", feature = "postgres"))]
    pub(super) const fn ttl(&self) -> Duration {
        self.ttl
    }

    /// Every candidate as an account, its names checked.
    pub(super) fn accounts(&self) -> io::Result<Vec<AccountRef>> {
        self.candidates
            .iter()
            .map(|candidate| {
                let account = AccountRef::new(&self.pool, &candidate.account);
                validate_ref(&account)?;
                Ok(account)
            })
            .collect()
    }
}

/// Claims an account among `all`: the chosen one, and every state that changed. The claim takes
/// the place of any the Mission had, whichever Station held it; with no account chosen this
/// Station's own is dropped and another's stays.
fn claim_among(
    all: Vec<AccountState>,
    request: &AccountClaimRequest,
    now: f64,
    limits: &AccountLimits,
) -> (Option<AccountRef>, Vec<AccountState>) {
    let chosen = {
        let mut joined = all.clone();
        account_logins::share(&mut joined);
        let pool: BTreeMap<&str, &AccountState> = joined
            .iter()
            .filter(|state| state.account.pool == request.pool)
            .map(|state| (state.account.account.as_str(), state))
            .collect();
        let others = |name: &str| {
            pool.get(name).map_or(0, |state| {
                state
                    .live_claims(now)
                    .chain(state.shared.active.iter())
                    .filter(|claim| claim.expires >= now && claim.mission != request.mission)
                    .count()
            })
        };
        request
            .choose(now, |name| pool.get(name).copied(), others)
            .map(|candidate| AccountRef::new(&request.pool, &candidate.account))
    };
    let mut changed = Vec::new();
    let mut taken = chosen.clone();
    let claim_on = |state: &mut AccountState| {
        state.active.push(AccountClaim {
            station: request.station.clone(),
            mission: request.mission.clone(),
            since: now,
            expires: now + request.ttl.as_secs_f64(),
            operation: request.operation.clone(),
        });
        if !limits.claims.allows(state.active.len()) {
            state.active.remove(0);
        }
        state.last_used = Some(now);
    };
    for mut state in all {
        let before = state.active.len();
        state.active.retain(|claim| {
            claim.expires >= now
                && (claim.mission != request.mission
                    || (chosen.is_none() && claim.station != request.station))
        });
        let mut differs = state.active.len() != before;
        if taken.as_ref() == Some(&state.account) {
            taken = None;
            claim_on(&mut state);
            differs = true;
        }
        if differs {
            changed.push(state);
        }
    }
    if let Some(account) = taken {
        let mut state = AccountState::new(account);
        claim_on(&mut state);
        changed.push(state);
    }
    (chosen, changed)
}

/// Drops `station`'s claims for `mission`; whether there were any.
fn release_in(state: &mut AccountState, station: &str, mission: &str) -> bool {
    let before = state.active.len();
    state
        .active
        .retain(|claim| !(claim.station == station && claim.mission == mission));
    state.active.len() != before
}

/// Extends `station`'s claims for the Runs it has (`uses`) to `now + ttl`, drops its others and
/// every lapsed one, and claims again the account of a Run whose claim is gone, unless another
/// Station has claimed for its Mission. Returns every state that changed.
fn renew_among(
    all: Vec<AccountState>,
    station: &str,
    uses: &[AccountUse],
    ttl: Duration,
    now: f64,
) -> Vec<AccountState> {
    let expires = now + ttl.as_secs_f64();
    let mut states: BTreeMap<AccountRef, (AccountState, bool)> = BTreeMap::new();
    for mut state in all {
        let before = state.active.clone();
        state.active.retain(|claim| {
            claim.expires >= now
                && (claim.station != station || uses.iter().any(|run| run.mission == claim.mission))
        });
        for claim in &mut state.active {
            if claim.station == station {
                claim.expires = expires;
            }
        }
        let differs = state.active != before;
        states.insert(state.account.clone(), (state, differs));
    }
    for run in uses {
        let Some(account) = &run.account else {
            continue;
        };
        let claimed = |(state, _): &(AccountState, bool)| {
            state
                .active
                .iter()
                .any(|claim| claim.mission == run.mission)
        };
        if states.values().any(claimed) {
            continue;
        }
        let (state, differs) = states
            .entry(account.clone())
            .or_insert_with(|| (AccountState::new(account.clone()), true));
        state.active.push(AccountClaim {
            station: station.to_owned(),
            mission: run.mission.clone(),
            since: now,
            expires,
            operation: run.operation.clone(),
        });
        *differs = true;
    }
    states
        .into_values()
        .filter_map(|(state, differs)| differs.then_some(state))
        .collect()
}

/// Merges `reports` into `state`'s windows, replacing each window of the same name.
pub(super) fn report_in(state: &mut AccountState, reports: &[QuotaWindow], limits: &AccountLimits) {
    for report in reports {
        state.windows.retain(|window| window.name != report.name);
        state.windows.push(report.clone());
    }
    state
        .windows
        .sort_by(|left, right| left.name.cmp(&right.name));
    while !limits.windows.allows(state.windows.len()) {
        state.windows.remove(0);
    }
}

/// Adds `tokens` to the UTC day of `now`, keeping the last `limits.kept_days` days.
pub(super) fn add_tokens(state: &mut AccountState, tokens: u64, now: i64, limits: &AccountLimits) {
    let day = state.daily_tokens.entry(utc_day(now)).or_default();
    *day = day.saturating_add(tokens);
    while state.daily_tokens.len() > limits.kept_days as usize {
        state.daily_tokens.pop_first();
    }
}

/// Checks the names of an account before a path or row is made from them.
pub(super) fn validate_ref(account: &AccountRef) -> io::Result<()> {
    let valid = |value: &str| {
        let mut bytes = value.bytes();
        value.len() <= 64
            && bytes
                .next()
                .is_some_and(|byte| byte.is_ascii_alphanumeric())
            && bytes.all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'.' | b'-'))
    };
    if valid(&account.pool) && valid(&account.account) {
        Ok(())
    } else {
        Err(invalid_data(format!("invalid pool account {account}")))
    }
}

/// Pool accounts: their claims, quota and daily tokens.
pub trait AccountStore {
    /// Records what `station`'s configuration says about an account, replacing only that
    /// Station's profile and keeping what Runs recorded.
    ///
    /// # Errors
    ///
    /// Returns an error for an invalid name or when the Registry cannot be written.
    fn declare_account(
        &self,
        account: &AccountRef,
        station: &str,
        profile: &AccountProfile,
    ) -> io::Result<()>;

    /// [`declare_account`](Self::declare_account) for each of `declared`, with one answer for each,
    /// in order: an account that cannot be declared (an invalid name, a record past the size limit)
    /// is its own error and does not stop the others. A Registry in a database writes them in one
    /// transaction and writes nothing for an account whose profile from `station` it already
    /// holds, so a Station that starts again with the same configuration changes nothing.
    ///
    /// The default declares them one by one.
    fn declare_accounts(
        &self,
        station: &str,
        declared: &[(AccountRef, AccountProfile)],
    ) -> Vec<io::Result<()>> {
        declared
            .iter()
            .map(|(account, profile)| self.declare_account(account, station, profile))
            .collect()
    }

    /// Drops `station`'s profile of an account its configuration no longer declares, keeping
    /// other Stations' profiles and what Runs recorded.
    ///
    /// # Errors
    ///
    /// Returns an error for an invalid name or when the Registry cannot be written.
    fn withdraw_account(&self, account: &AccountRef, station: &str) -> io::Result<()>;

    /// Picks an account of the request's pool and records the claim, in one write, in place of
    /// any claim the Mission had, on whatever account and by whichever Station. `None` when no
    /// account has room: each is limited or at its `max_concurrent`; then `station`'s own
    /// earlier claim for the Mission is dropped and another Station's stays.
    ///
    /// `now` is the time a Registry of files judges by; one in a database judges by the
    /// database's clock.
    ///
    /// # Errors
    ///
    /// Returns an error when the Registry cannot be read or written.
    fn claim_account(
        &self,
        request: &AccountClaimRequest,
        now: f64,
    ) -> io::Result<Option<AccountRef>>;

    /// Drops `station`'s claims for `mission`, once its Run ends, is fenced out or fails;
    /// whether there were any. A claim another Station holds for the Mission stays.
    ///
    /// # Errors
    ///
    /// Returns an error when the Registry cannot be written.
    fn release_account(&self, station: &str, mission: &str) -> io::Result<bool>;

    /// Extends `station`'s claims for the Runs it has and drops its others. A Run whose claim
    /// lapsed meanwhile is claimed for again on the account it uses, whatever the account's
    /// room, unless another Station has claimed for its Mission.
    ///
    /// `held` answers the Runs. It is asked once, with every claim made before in the Registry
    /// and none able to be made until this ends, so a claim made meanwhile is not dropped; it
    /// must not wait for anything that waits for the Registry.
    ///
    /// # Errors
    ///
    /// Returns an error when the Registry cannot be written.
    fn renew_account_claims(
        &self,
        station: &str,
        held: &mut dyn FnMut() -> Vec<AccountUse>,
        ttl: Duration,
        now: f64,
    ) -> io::Result<()>;

    /// Records quota windows a provider reported for an account.
    ///
    /// # Errors
    ///
    /// Returns an error for an invalid name or when the Registry cannot be written.
    fn report_quota(&self, account: &AccountRef, windows: &[QuotaWindow]) -> io::Result<()>;

    /// Marks an account limited until `until` (Unix seconds); a later limit already recorded
    /// is kept.
    ///
    /// # Errors
    ///
    /// Returns an error for an invalid name or when the Registry cannot be written.
    fn limit_account(&self, account: &AccountRef, until: f64) -> io::Result<()>;

    /// Marks an account limited as the provider said, judged by the clock the limits are
    /// judged by: until `reset` (Unix seconds) when it is still ahead, else `fallback` from
    /// that clock, and never past `horizon` from it. A Registry of files judges by `now`, a
    /// database by its own clock, so a Station whose clock is ahead or behind marks the same
    /// span as every other. A later limit already recorded is kept. Answers the instant the
    /// account is limited until, as recorded now.
    ///
    /// # Errors
    ///
    /// Returns an error for an invalid name or when the Registry cannot be written.
    fn limit_account_for(
        &self,
        account: &AccountRef,
        reset: Option<f64>,
        fallback: std::time::Duration,
        horizon: std::time::Duration,
        now: f64,
    ) -> io::Result<f64>;

    /// Lifts an account's limit, and that of every other account over its login; whether there
    /// was one.
    ///
    /// # Errors
    ///
    /// Returns an error for an invalid name or when the Registry cannot be written.
    fn clear_account_limit(&self, account: &AccountRef) -> io::Result<bool>;

    /// Marks an account as needing a person to sign it in again, because its provider refused
    /// the login. `why` names no credential. It stays until [`AccountStore::clear_sign_in_needed`].
    ///
    /// # Errors
    ///
    /// Returns an error for an invalid name or when the Registry cannot be written.
    fn mark_sign_in_needed(&self, account: &AccountRef, why: &str) -> io::Result<()>;

    /// Clears an account's need of a sign-in; whether it had one.
    ///
    /// # Errors
    ///
    /// Returns an error for an invalid name or when the Registry cannot be written.
    fn clear_sign_in_needed(&self, account: &AccountRef) -> io::Result<bool>;

    /// Adds `tokens` to an account's count for the UTC day of `now` (Unix seconds).
    ///
    /// # Errors
    ///
    /// Returns an error for an invalid name or when the Registry cannot be written.
    fn record_account_usage(&self, account: &AccountRef, tokens: u64, now: i64) -> io::Result<()>;

    /// Every account recorded, with the instant to judge them at: `now` in a Registry of files,
    /// the database's clock in one. Accounts over one login ([`AccountProfile::login`]) each have
    /// its limit and its windows, whichever of them they were reported for, and the others' Runs in
    /// [`AccountState::shared`].
    ///
    /// # Errors
    ///
    /// Returns an error when a record cannot be read.
    fn account_book(&self, now: f64) -> io::Result<AccountBook>;

    /// The instant the Registry judges leases and waits by: the database's clock in one, so that
    /// every Station sets them by one clock whatever its own says; `station_now` in a Registry of
    /// files, which has none of its own.
    ///
    /// # Errors
    ///
    /// Returns an error when the database cannot be asked.
    fn registry_clock(&self, station_now: f64) -> io::Result<f64> {
        Ok(station_now)
    }

    /// Every account recorded, by pool and name.
    ///
    /// # Errors
    ///
    /// Returns an error when a record cannot be read.
    fn accounts(&self) -> io::Result<Vec<AccountState>> {
        Ok(self.account_book(0.0)?.accounts)
    }

    /// Changes an account's login state in one write and returns what it holds afterwards.
    ///
    /// # Errors
    ///
    /// Returns an error for an invalid name or when the Registry cannot be written.
    fn change_login(
        &self,
        account: &AccountRef,
        change: &mut dyn FnMut(&mut Option<LoginState>),
    ) -> io::Result<Option<LoginState>>;

    /// Changes the request for an account's usage to be read in one write and returns what it
    /// holds afterwards.
    ///
    /// # Errors
    ///
    /// Returns an error for an invalid name or when the Registry cannot be written.
    fn change_usage_request(
        &self,
        account: &AccountRef,
        change: &mut dyn FnMut(&mut Option<UsageRequest>),
    ) -> io::Result<Option<UsageRequest>>;
}

impl FileRegistry {
    pub(super) fn accounts_dir(&self) -> PathBuf {
        self.root.join("accounts")
    }

    pub(super) fn account_path(&self, account: &AccountRef) -> PathBuf {
        self.accounts_dir()
            .join(&account.pool)
            .join(format!("{}.json", account.account))
    }

    /// Where the logins the Stations say an account leads to are kept, by Station: a file of its
    /// own, which an earlier build passes over.
    fn logins_path(&self, account: &AccountRef) -> PathBuf {
        self.accounts_dir()
            .join(&account.pool)
            .join(format!("{}.logins", account.account))
    }

    fn read_account(&self, account: &AccountRef) -> io::Result<AccountState> {
        let bytes = match fs::read(self.account_path(account)) {
            Ok(bytes) => bytes,
            Err(error) if error.kind() == io::ErrorKind::NotFound => {
                return Ok(AccountState::new(account.clone()));
            }
            Err(error) => return Err(error),
        };
        let mut state = parse_state(
            &account_key(account),
            &bytes,
            &self.current_limits().accounts,
        )?;
        self.name_logins(&mut state)?;
        Ok(state)
    }

    /// Puts the login each Station says the account leads to with that Station's profile.
    fn name_logins(&self, state: &mut AccountState) -> io::Result<()> {
        let bytes = match fs::read(self.logins_path(&state.account)) {
            Ok(bytes) => bytes,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(()),
            Err(error) => return Err(error),
        };
        let named: BTreeMap<String, String> = serde_json::from_slice(&bytes)
            .map_err(|error| invalid_data(format!("invalid account logins: {error}")))?;
        for (station, login) in named {
            if let Some(profile) = state.profiles.get_mut(&station) {
                profile.login = Some(login);
            }
        }
        Ok(())
    }

    /// Changes what a Station says of an account, and which login it leads to.
    fn update_profiles(
        &self,
        account: &AccountRef,
        change: impl FnOnce(&mut BTreeMap<String, AccountProfile>),
    ) -> io::Result<()> {
        let named = |state: &AccountState| -> BTreeMap<String, String> {
            let profiles = state.profiles.iter();
            profiles
                .filter_map(|(station, profile)| Some((station.clone(), profile.login.clone()?)))
                .collect()
        };
        validate_ref(account)?;
        let _lock = self.lock()?;
        let mut state = self.read_account(account)?;
        let before = named(&state);
        change(&mut state.profiles);
        self.write_account(&state)?;
        let after = named(&state);
        if after != before {
            let bytes = serde_json::to_vec(&after).map_err(io::Error::other)?;
            self.write_atomic(&self.logins_path(account), &bytes)?;
        }
        Ok(())
    }

    /// Every account as it is kept, by pool and name, with nothing of the others over its login.
    pub(super) fn kept_accounts(&self) -> io::Result<Vec<AccountState>> {
        let mut states = Vec::new();
        let pools = match fs::read_dir(self.accounts_dir()) {
            Ok(pools) => pools,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(states),
            Err(error) => return Err(error),
        };
        for pool in pools {
            let pool = pool?.path();
            if !pool.is_dir() {
                continue;
            }
            for entry in fs::read_dir(&pool)? {
                let path = entry?.path();
                if path
                    .extension()
                    .is_some_and(|extension| extension == "json")
                {
                    let read = newer::listed(Kind::Account, &path, |bytes| {
                        let pool = pool.file_name().unwrap_or_default().to_string_lossy();
                        let key = format!("{pool}/{}", newer::key_of(&path));
                        let mut state = parse_state(&key, bytes, &self.current_limits().accounts)?;
                        self.name_logins(&mut state)?;
                        Ok(state)
                    });
                    states.extend(read);
                }
            }
        }
        states.sort_by(|left, right| left.account.cmp(&right.account));
        Ok(states)
    }

    /// Moves the files beside an account's record (the logins it leads to, who may hold it) to
    /// the new name's.
    pub(super) fn move_beside(&self, from: &AccountRef, to: &AccountRef) -> io::Result<()> {
        let beside = |account: &AccountRef, path: &PathBuf| {
            let extension = path.extension().unwrap_or_default();
            self.account_path(account).with_extension(extension)
        };
        let mut files = vec![self.logins_path(from)];
        files.push(self.account_path(from).with_extension("every"));
        for file in files {
            match fs::read(&file) {
                Ok(bytes) => {
                    self.write_atomic(&beside(to, &file), &bytes)?;
                    fs::remove_file(&file)?;
                }
                Err(error) if error.kind() == io::ErrorKind::NotFound => {}
                Err(error) => return Err(error),
            }
        }
        Ok(())
    }

    pub(super) fn write_account(&self, state: &AccountState) -> io::Result<()> {
        self.write_atomic(
            &self.account_path(&state.account),
            &state_bytes(state, &self.current_limits().accounts)?,
        )
    }

    /// Reads, changes and writes one account under the Registry lock.
    fn update_account(
        &self,
        account: &AccountRef,
        change: impl FnOnce(&mut AccountState),
    ) -> io::Result<()> {
        validate_ref(account)?;
        let _lock = self.lock()?;
        let mut state = self.read_account(account)?;
        change(&mut state);
        self.write_account(&state)
    }
}

/// The instant an account is limited until: `reset` when it is still ahead of `now`, else
/// `fallback` after `now`, and never more than `horizon` after `now`.
pub(super) fn limited_until(
    reset: Option<f64>,
    fallback: std::time::Duration,
    horizon: std::time::Duration,
    now: f64,
) -> f64 {
    reset
        .filter(|reset| *reset > now)
        .unwrap_or(now + fallback.as_secs_f64())
        .min(now + horizon.as_secs_f64())
}

fn account_key(account: &AccountRef) -> String {
    format!("{}/{}", account.pool, account.account)
}

/// A stored account, refused past the size limit.
fn parse_state(key: &str, bytes: &[u8], limits: &AccountLimits) -> io::Result<AccountState> {
    if !limits.record_bytes.allows(bytes.len()) {
        return Err(invalid_data("account record exceeds the size limit"));
    }
    newer::read(Kind::Account, key, bytes)
        .map_err(|error| invalid_data(format!("invalid account record: {error}")))
}

/// An account as stored, refused past the size limit.
fn state_bytes(state: &AccountState, limits: &AccountLimits) -> io::Result<Vec<u8>> {
    let bytes = serde_json::to_vec(state).map_err(io::Error::other)?;
    if !limits.record_bytes.allows(bytes.len()) {
        return Err(invalid_data("account record exceeds the size limit"));
    }
    Ok(bytes)
}

impl AccountStore for FileRegistry {
    fn declare_account(
        &self,
        account: &AccountRef,
        station: &str,
        profile: &AccountProfile,
    ) -> io::Result<()> {
        self.update_profiles(account, |profiles| {
            profiles.insert(station.to_owned(), profile.clone());
        })
    }

    fn withdraw_account(&self, account: &AccountRef, station: &str) -> io::Result<()> {
        self.update_profiles(account, |profiles| {
            profiles.remove(station);
        })
    }

    fn claim_account(
        &self,
        request: &AccountClaimRequest,
        now: f64,
    ) -> io::Result<Option<AccountRef>> {
        request.accounts()?;
        let _lock = self.lock()?;
        let limits = &self.current_limits().accounts;
        let (chosen, changed) = claim_among(self.kept_accounts()?, request, now, limits);
        for state in &changed {
            self.write_account(state)?;
        }
        Ok(chosen)
    }

    fn release_account(&self, station: &str, mission: &str) -> io::Result<bool> {
        let _lock = self.lock()?;
        let mut released = false;
        for mut state in self.kept_accounts()? {
            if release_in(&mut state, station, mission) {
                self.write_account(&state)?;
                released = true;
            }
        }
        Ok(released)
    }

    fn renew_account_claims(
        &self,
        station: &str,
        held: &mut dyn FnMut() -> Vec<AccountUse>,
        ttl: Duration,
        now: f64,
    ) -> io::Result<()> {
        let _lock = self.lock()?;
        let uses = held();
        for state in renew_among(self.kept_accounts()?, station, &uses, ttl, now) {
            self.write_account(&state)?;
        }
        Ok(())
    }

    fn report_quota(&self, account: &AccountRef, windows: &[QuotaWindow]) -> io::Result<()> {
        self.update_account(account, |state| {
            report_in(state, windows, &self.current_limits().accounts)
        })
    }

    fn limit_account(&self, account: &AccountRef, until: f64) -> io::Result<()> {
        self.update_account(account, |state| {
            state.limited_until = Some(state.limited_until.map_or(until, |own| own.max(until)));
        })
    }

    fn limit_account_for(
        &self,
        account: &AccountRef,
        reset: Option<f64>,
        fallback: std::time::Duration,
        horizon: std::time::Duration,
        now: f64,
    ) -> io::Result<f64> {
        let until = limited_until(reset, fallback, horizon, now);
        self.limit_account(account, until)?;
        Ok(until)
    }

    fn clear_account_limit(&self, account: &AccountRef) -> io::Result<bool> {
        validate_ref(account)?;
        let _lock = self.lock()?;
        let mut cleared = false;
        for mut state in account_logins::over_login_of(self.kept_accounts()?, account) {
            if state.limited_until.take().is_some() {
                self.write_account(&state)?;
                cleared = true;
            }
        }
        Ok(cleared)
    }

    fn mark_sign_in_needed(&self, account: &AccountRef, why: &str) -> io::Result<()> {
        self.update_account(account, |state| {
            state.sign_in_needed = Some(why.to_owned());
        })
    }

    fn clear_sign_in_needed(&self, account: &AccountRef) -> io::Result<bool> {
        let mut cleared = false;
        self.update_account(account, |state| {
            cleared = state.sign_in_needed.take().is_some();
        })?;
        Ok(cleared)
    }

    fn record_account_usage(&self, account: &AccountRef, tokens: u64, now: i64) -> io::Result<()> {
        self.update_account(account, |state| {
            add_tokens(state, tokens, now, &self.current_limits().accounts)
        })
    }

    fn account_book(&self, now: f64) -> io::Result<AccountBook> {
        let mut accounts = self.kept_accounts()?;
        account_logins::share(&mut accounts);
        Ok(AccountBook { now, accounts })
    }

    fn change_login(
        &self,
        account: &AccountRef,
        change: &mut dyn FnMut(&mut Option<LoginState>),
    ) -> io::Result<Option<LoginState>> {
        let mut after = None;
        self.update_account(account, |state| {
            change(&mut state.login);
            after = state.login.clone();
        })?;
        Ok(after)
    }

    fn change_usage_request(
        &self,
        account: &AccountRef,
        change: &mut dyn FnMut(&mut Option<UsageRequest>),
    ) -> io::Result<Option<UsageRequest>> {
        let mut after = None;
        self.update_account(account, |state| {
            change(&mut state.usage_request);
            after = state.usage_request.clone();
        })?;
        Ok(after)
    }
}

#[cfg(test)]
impl FileRegistry {
    /// Moves the claims of `missions` back in time by `by`.
    pub(crate) fn age_claims(&self, missions: &[&str], by: Duration) {
        let _lock = self.lock().unwrap();
        for mut state in self.kept_accounts().unwrap() {
            for claim in &mut state.active {
                if missions.contains(&claim.mission.as_str()) {
                    claim.since -= by.as_secs_f64();
                    claim.expires -= by.as_secs_f64();
                }
            }
            self.write_account(&state).unwrap();
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::{Arc, Barrier};

    use super::*;
    use crate::directorates::q::{Account, AccountKind};
    use crate::directorates::registry::suite::{Store, TestRegistry, backend_tests};

    /// A time to report at. Claims, limits and resets are judged at [`now`], the backend's clock.
    const NOW: f64 = 1_790_000_000.0;
    const TTL: Duration = Duration::from_secs(60);

    fn pool(strategy: PoolStrategy, accounts: &[(&str, i64, Option<usize>)]) -> AccountPool {
        let mut pool = AccountPool::new("team", "claude").strategy(strategy);
        for (name, priority, limit) in accounts {
            let mut account =
                Account::new(*name, AccountKind::ClaudeOauthToken).priority(*priority);
            if let Some(limit) = limit {
                account = account.max_concurrent(*limit);
            }
            pool = pool.account(account);
        }
        pool
    }

    fn claim(
        registry: &dyn TestRegistry,
        pool: &AccountPool,
        station: &str,
        mission: &str,
    ) -> Option<String> {
        ask(
            registry,
            &AccountClaimRequest::new(pool, station, mission, TTL),
        )
    }

    fn ask(registry: &dyn TestRegistry, request: &AccountClaimRequest) -> Option<String> {
        registry
            .claim_account(request, now(registry))
            .unwrap()
            .map(|account| account.account)
    }

    /// The instant the backend judges a claim at.
    fn now(registry: &dyn TestRegistry) -> f64 {
        let clock = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap();
        registry.account_book(clock.as_secs_f64()).unwrap().now
    }

    /// A Run as its Station lists it at a check-in.
    fn run(mission: &str, account: Option<(&str, &str)>) -> AccountUse {
        AccountUse {
            mission: mission.to_owned(),
            account: account.map(|(pool, name)| AccountRef::new(pool, name)),
            operation: Some("G".to_owned()),
        }
    }

    fn renew(registry: &dyn TestRegistry, station: &str, runs: &[AccountUse]) {
        let now = now(registry);
        registry
            .renew_account_claims(station, &mut || runs.to_vec(), TTL, now)
            .unwrap();
    }

    /// The Station and Mission of each live claim on the account.
    fn claims(registry: &dyn TestRegistry, name: &str) -> Vec<(String, String)> {
        let now = now(registry);
        let mut on_it: Vec<_> = state(registry, name)
            .live_claims(now)
            .map(|claim| (claim.station.clone(), claim.mission.clone()))
            .collect();
        on_it.sort();
        on_it
    }

    fn on(station: &str, mission: &str) -> (String, String) {
        (station.to_owned(), mission.to_owned())
    }

    fn state(registry: &dyn TestRegistry, name: &str) -> AccountState {
        registry
            .accounts()
            .unwrap()
            .into_iter()
            .find(|state| state.account.account == name)
            .unwrap()
    }

    #[test]
    fn a_limit_is_a_span_added_to_the_clock_it_is_judged_by() {
        let (fallback, horizon) = (Duration::from_secs(600), Duration::from_secs(3_600));
        let until = |reset, now| limited_until(reset, fallback, horizon, now);
        assert_eq!(until(None, NOW), NOW + 600.0, "no reset: the fallback");
        assert_eq!(
            until(Some(NOW + 60.0), NOW),
            NOW + 60.0,
            "a reset ahead is kept"
        );
        assert_eq!(
            until(Some(NOW - 5.0), NOW),
            NOW + 600.0,
            "a past reset takes the fallback"
        );
        assert_eq!(
            until(Some(NOW + 9_000.0), NOW),
            NOW + 3_600.0,
            "cut to the horizon"
        );
        // Another clock marks the same span from itself.
        assert_eq!(until(None, NOW + 7_200.0), NOW + 7_800.0);
    }

    backend_tests!(
        concurrent_stations_claiming_a_pool_of_one_get_one_winner,
        a_limited_account_is_skipped_until_its_reset,
        an_account_that_needs_a_sign_in_is_skipped_until_it_is_cleared,
        headroom_prefers_the_least_used_then_the_least_busy_account,
        round_robin_and_priority_pick_as_they_say,
        a_used_up_account_is_not_taken_and_a_never_read_one_comes_last,
        a_run_keeps_its_preferred_account_while_it_has_room,
        a_switched_off_account_takes_no_new_run,
        claims_are_released_on_run_end_and_lapse_with_a_dark_station,
        quota_reports_and_usage_are_kept_per_account,
        a_claim_in_another_pool_frees_the_missions_earlier_account,
        stations_with_different_rosters_keep_their_own_profiles,
        two_stations_never_both_take_the_last_place_on_a_route,
        a_routes_own_account_is_limited_for_every_station,
        a_usage_request_waits_until_answered_and_an_answered_one_is_replaced,
        eight_stations_never_put_more_runs_on_an_account_than_it_allows,
        a_limited_account_is_taken_again_when_its_provider_said_and_not_before,
        a_claim_is_freed_once_however_its_run_ends,
        a_run_taken_over_keeps_its_claim_and_its_first_station_frees_nothing,
        a_run_whose_station_slept_past_its_claim_is_counted_again,
        a_refused_claim_drops_the_stations_own_and_no_other,
        a_claim_made_during_a_check_in_is_not_dropped,
        an_account_withdrawn_or_replaced_keeps_the_runs_on_it,
        accounts_over_one_login_share_its_places_across_pools_and_stations,
        accounts_over_one_login_share_its_limit_and_what_is_left_of_it,
        the_login_an_account_leads_to_is_what_its_stations_say_now,
        stations_over_one_login_never_put_more_runs_on_it_than_it_allows,
    );

    /// Declares `pool/account` as `station` configures it: over the login `login`, taking `most`
    /// Runs at once. Answers its pool.
    fn lead(
        registry: &dyn TestRegistry,
        station: &str,
        (pool, account): (&str, &str),
        login: Option<&str>,
        most: Option<usize>,
    ) -> AccountPool {
        let mut own = Account::new(account, AccountKind::ClaudeOauthToken);
        if let Some(most) = most {
            own = own.max_concurrent(most);
        }
        let configured = AccountPool::new(pool, "claude").account(own);
        let mut profile = AccountProfile::of(&configured, account, vec!["G".to_owned()]).unwrap();
        profile.login = login.map(str::to_owned);
        registry
            .declare_account(&AccountRef::new(pool, account), station, &profile)
            .unwrap();
        configured
    }

    fn accounts_over_one_login_share_its_places_across_pools_and_stations(store: &dyn Store) {
        let registry = store.handle();
        let registry = registry.as_ref();
        let one = lead(registry, "s1", ("one", "a"), Some("l"), Some(2));
        let two = lead(registry, "s2", ("two", "b"), Some("l"), None);
        let other = lead(registry, "s2", ("two", "c"), Some("m"), Some(1));
        assert!(claim(registry, &one, "s1", "m1").is_some());
        assert!(claim(registry, &two, "s2", "m2").is_some());
        // Two is the most the login takes, whoever asks and through whichever account.
        assert_eq!(claim(registry, &one, "s1", "m3"), None);
        assert_eq!(claim(registry, &two, "s2", "m3"), None);
        assert!(
            claim(registry, &other, "s2", "m4").is_some(),
            "another login"
        );
        // A Run that has a place keeps it when it moves to the other account.
        assert_eq!(claim(registry, &two, "s2", "m1").as_deref(), Some("b"));
        assert_eq!(claims(registry, "b"), [on("s2", "m1"), on("s2", "m2")]);
        assert!(claims(registry, "a").is_empty());
        let a = state(registry, "a");
        assert_eq!(a.shared.accounts, [AccountRef::new("two", "b")]);
        assert_eq!(
            (a.runs_on_login(now(registry)), a.login_cap(None)),
            (2, None)
        );
        assert_eq!(state(registry, "b").login_cap(None), Some(2));
        assert_eq!(state(registry, "c").shared, SharedLogin::default());
        // One that ended, or whose Station went dark, leaves its place to either.
        assert!(registry.release_account("s2", "m1").unwrap());
        assert_eq!(claim(registry, &one, "s1", "m3").as_deref(), Some("a"));
        assert_eq!(claim(registry, &one, "s1", "m5"), None);
        registry.age_claims(&["m2"], TTL + Duration::from_secs(1));
        assert_eq!(claim(registry, &one, "s1", "m5").as_deref(), Some("a"));
        // A Run found on its account is counted whatever the room, and its claims last as any do.
        let found = AccountClaimRequest::new(&two, "s2", "m6", TTL).in_use();
        assert_eq!(ask(registry, &found).as_deref(), Some("b"));
        renew(registry, "s1", &[run("m3", None)]);
        assert_eq!(claims(registry, "a"), [on("s1", "m3")]);
        assert_eq!(claim(registry, &two, "s2", "m7"), None);
    }

    fn accounts_over_one_login_share_its_limit_and_what_is_left_of_it(store: &dyn Store) {
        let registry = store.handle();
        let registry = registry.as_ref();
        let (a, b) = (AccountRef::new("one", "a"), AccountRef::new("two", "b"));
        let one = lead(registry, "s1", ("one", "a"), Some("l"), None);
        let two = lead(registry, "s2", ("two", "b"), Some("l"), None)
            .account(Account::new("c", AccountKind::ClaudeOauthToken));
        let until = now(registry) + 3_600.0;
        registry.limit_account(&a, until).unwrap();
        registry.limit_account(&b, until - 1_800.0).unwrap();
        for name in ["a", "b"] {
            assert_eq!(state(registry, name).limited_until, Some(until), "{name}");
        }
        assert_eq!(claim(registry, &one, "s1", "m1"), None);
        assert_eq!(claim(registry, &two, "s2", "m2").as_deref(), Some("c"));
        // Lifted through either, it is lifted; a claim meanwhile wrote no limit into the other.
        assert!(registry.clear_account_limit(&b).unwrap());
        assert!(!registry.clear_account_limit(&a).unwrap());
        for name in ["a", "b"] {
            assert_eq!(state(registry, name).limited_until, None, "{name}");
        }
        assert!(claim(registry, &one, "s1", "m1").is_some());

        let report = |account: &AccountRef, used: u16, at: f64| {
            let window = QuotaWindow::new("five_hour", at).used_permille(used);
            registry.report_quota(account, &[window]).unwrap();
        };
        // `c` reported nothing and comes last; the latest reading of the login decides.
        report(&b, 100, NOW);
        report(&a, 900, NOW + 5.0);
        assert_eq!(state(registry, "b").highest_use(NOW, 500), 900);
        assert_eq!(claim(registry, &two, "s2", "m3").as_deref(), Some("b"));
        report(&b, 200, NOW + 9.0);
        assert_eq!(state(registry, "a").highest_use(NOW, 500), 200);
        assert_eq!(claim(registry, &two, "s2", "m4").as_deref(), Some("b"));
    }

    fn the_login_an_account_leads_to_is_what_its_stations_say_now(store: &dyn Store) {
        let registry = store.handle();
        let registry = registry.as_ref();
        let one = lead(registry, "s1", ("one", "a"), Some("l"), Some(1));
        let two = lead(registry, "s2", ("two", "b"), Some("l"), None);
        assert!(claim(registry, &one, "s1", "m1").is_some());
        assert_eq!(claim(registry, &two, "s2", "m2"), None);
        // Another login, then none that can be said, then the first again.
        for login in [Some("other"), None] {
            lead(registry, "s2", ("two", "b"), login, None);
            assert!(claim(registry, &two, "s2", "m2").is_some(), "{login:?}");
            assert!(registry.release_account("s2", "m2").unwrap());
        }
        let profile = lead(registry, "s2", ("two", "b"), Some("l"), None);
        assert_eq!(claim(registry, &profile, "s2", "m2"), None);
        let b = state(registry, "b");
        assert_eq!(b.profiles["s2"].login.as_deref(), Some("l"));
        // A Station that leads one of them elsewhere does not part what another joins.
        lead(registry, "s3", ("two", "b"), Some("elsewhere"), None);
        assert_eq!(claim(registry, &two, "s2", "m2"), None);
        registry
            .withdraw_account(&AccountRef::new("one", "a"), "s1")
            .unwrap();
        assert!(claim(registry, &two, "s2", "m2").is_some());
        let again = lead(registry, "s1", ("one", "a"), None, Some(1));
        assert_eq!(state(registry, "a").profiles["s1"].login, None);
        assert_eq!(claim(registry, &again, "s1", "m3"), None, "its own Run");
    }

    /// Eight Stations, half of them through each of two accounts.
    fn stations_over_one_login_never_put_more_runs_on_it_than_it_allows(store: &dyn Store) {
        let watch = store.handle();
        let pools = [
            lead(watch.as_ref(), "s0", ("one", "a"), Some("l"), Some(3)),
            lead(watch.as_ref(), "s1", ("two", "b"), Some("l"), None),
        ];
        let start = Arc::new(Barrier::new(8));
        let claimed: Vec<Option<String>> = (0..8)
            .map(|index| {
                let (registry, start) = (store.handle(), start.clone());
                let pool = pools[index % 2].clone();
                std::thread::spawn(move || {
                    start.wait();
                    let station = format!("s{}", index % 2);
                    claim(registry.as_ref(), &pool, &station, &format!("m{index}"))
                })
            })
            .collect::<Vec<_>>()
            .into_iter()
            .map(|handle| handle.join().unwrap())
            .collect();
        assert_eq!(claimed.iter().flatten().count(), 3, "{claimed:?}");
        let at = now(watch.as_ref());
        assert_eq!(state(watch.as_ref(), "a").runs_on_login(at), 3);
    }

    /// The build before reads every file it wrote, and passes over the one this build adds.
    #[test]
    fn a_registry_of_files_keeps_the_logins_out_of_the_records() {
        let folder = tempfile::tempdir().unwrap();
        let registry = FileRegistry::open(folder.path());
        lead(&registry, "s1", ("one", "a"), Some("name-of-it"), None);
        let dir = folder.path().join("accounts").join("one");
        let record = fs::read_to_string(dir.join("a.json")).unwrap();
        assert!(!record.contains("name-of-it"), "{record}");
        let record: serde_json::Value = serde_json::from_str(&record).unwrap();
        for unknown in ["login", "shared"] {
            assert!(record.get(unknown).is_none(), "{unknown}");
            assert!(record["profiles"]["s1"].get(unknown).is_none(), "{unknown}");
        }
        let names: Vec<_> = fs::read_dir(&dir)
            .unwrap()
            .map(|entry| entry.unwrap().path())
            .filter(|path| {
                path.extension()
                    .is_some_and(|extension| extension == "json")
            })
            .collect();
        assert_eq!(names, [dir.join("a.json")]);
        // One the build before withdrew leads nowhere, whatever was said of it.
        let mut withdrawn = record.clone();
        withdrawn["profiles"] = serde_json::json!({});
        fs::write(dir.join("a.json"), withdrawn.to_string()).unwrap();
        assert!(state(&registry, "a").profiles.is_empty());
    }

    /// However they come together, and again after some have ended: as many as it allows, and
    /// every place taken.
    fn eight_stations_never_put_more_runs_on_an_account_than_it_allows(store: &dyn Store) {
        const STATIONS: usize = 8;
        let caps = [("a", 1), ("b", 2), ("c", 4)];
        for strategy in [PoolStrategy::Headroom, PoolStrategy::RoundRobin] {
            let accounts = caps.map(|(name, most)| (name, 0, Some(most)));
            let pool = Arc::new(pool(strategy, &accounts));
            let watch = store.handle();
            let taken = |round: usize| {
                let barrier = Arc::new(Barrier::new(STATIONS));
                let stations: Vec<_> = (0..STATIONS)
                    .map(|n| {
                        let (registry, pool) = (store.handle(), pool.clone());
                        let barrier = barrier.clone();
                        std::thread::spawn(move || {
                            barrier.wait();
                            (0..3)
                                .filter_map(|m| {
                                    let mission = format!("m-{round}-{n}-{m}");
                                    let station = format!("s{n}");
                                    let on_it =
                                        claim(registry.as_ref(), &pool, &station, &mission)?;
                                    Some((on_it, station, mission))
                                })
                                .collect::<Vec<_>>()
                        })
                    })
                    .collect();
                stations
                    .into_iter()
                    .flat_map(|station| station.join().unwrap())
                    .collect::<Vec<_>>()
            };
            let counted = || {
                caps.map(|(name, most)| {
                    let live = claims(watch.as_ref(), name).len();
                    assert!(live <= most, "{name}: {live} of {most}");
                    live
                })
            };
            let first = taken(0);
            assert_eq!(first.len(), 7, "every place went, once: {first:?}");
            assert_eq!(counted(), [1, 2, 4]);
            let (ended, going) = first.split_at(4);
            for (_, station, mission) in ended {
                assert!(watch.release_account(station, mission).unwrap());
            }
            assert_eq!(taken(1).len(), 4, "as many as ended, and no more");
            assert_eq!(counted(), [1, 2, 4]);
            for (name, station, mission) in going {
                let still = claims(watch.as_ref(), name);
                assert!(still.contains(&on(station, mission)), "{mission}");
            }
            for (name, _) in caps {
                for (station, mission) in claims(watch.as_ref(), name) {
                    assert!(watch.release_account(&station, &mission).unwrap());
                }
            }
        }
    }

    fn a_limited_account_is_taken_again_when_its_provider_said_and_not_before(store: &dyn Store) {
        let registry = store.handle();
        let registry = registry.as_ref();
        let pool = pool(PoolStrategy::Headroom, &[("a", 0, None)]);
        let until = now(registry) + 1.2;
        registry
            .limit_account(&AccountRef::new("team", "a"), until)
            .unwrap();
        let mut refused = 0;
        loop {
            let before = now(registry);
            let taken = claim(registry, &pool, "s", "m1");
            let after = now(registry);
            if taken.is_some() {
                assert!(after >= until, "{after} is before {until}");
                break;
            }
            assert!(
                before < until,
                "passed over at {before}, limited to {until}"
            );
            refused += 1;
            std::thread::sleep(Duration::from_millis(20));
        }
        assert!(refused > 0, "it was limited");
    }

    fn a_claim_is_freed_once_however_its_run_ends(store: &dyn Store) {
        let registry = store.handle();
        let registry = registry.as_ref();
        let pool = pool(PoolStrategy::Headroom, &[("a", 0, Some(2))]);
        for mission in ["m1", "m2"] {
            assert!(claim(registry, &pool, "s", mission).is_some());
        }
        // It ends, or is cancelled: its Station says so, and once more.
        assert!(registry.release_account("s", "m1").unwrap());
        assert!(claim(registry, &pool, "other", "m3").is_some());
        assert!(!registry.release_account("s", "m1").unwrap());
        assert_eq!(claims(registry, "a"), [on("other", "m3"), on("s", "m2")]);
        // It is lost: its Station lists it no more, then releases it as well.
        renew(registry, "s", &[]);
        assert_eq!(claims(registry, "a"), [on("other", "m3")]);
        assert!(claim(registry, &pool, "other", "m4").is_some());
        assert!(!registry.release_account("s", "m2").unwrap());
        assert_eq!(
            claims(registry, "a"),
            [on("other", "m3"), on("other", "m4")]
        );
        // Its Station dies: the claims lapse, and one that comes back late frees nobody else's.
        registry.age_claims(&["m3", "m4"], TTL + Duration::from_secs(1));
        assert!(claim(registry, &pool, "s", "m5").is_some());
        assert!(claim(registry, &pool, "s", "m6").is_some());
        assert!(
            claim(registry, &pool, "s", "m7").is_none(),
            "both places went"
        );
        registry.release_account("other", "m3").unwrap();
        renew(registry, "other", &[]);
        assert_eq!(claims(registry, "a"), [on("s", "m5"), on("s", "m6")]);
    }

    fn a_run_taken_over_keeps_its_claim_and_its_first_station_frees_nothing(store: &dyn Store) {
        let registry = store.handle();
        let registry = registry.as_ref();
        let pool = pool(PoolStrategy::Headroom, &[("a", 0, Some(1))]);
        assert!(claim(registry, &pool, "first", "m1").is_some());
        let adopted = AccountClaimRequest::new(&pool, "second", "m1", TTL)
            .operation(Some("G".to_owned()))
            .only("a")
            .in_use();
        assert_eq!(ask(registry, &adopted).as_deref(), Some("a"));
        assert_eq!(claims(registry, "a"), [on("second", "m1")], "one Run");
        let kept = state(registry, "a").active[0].clone();
        assert_eq!(kept.operation.as_deref(), Some("G"));
        // The first Station still thinks it has the Run, then finds out.
        renew(registry, "first", &[run("m1", Some(("team", "a")))]);
        assert_eq!(claims(registry, "a"), [on("second", "m1")]);
        assert!(!registry.release_account("first", "m1").unwrap());
        renew(registry, "first", &[]);
        assert!(claim(registry, &pool, "third", "m2").is_none());
        assert!(registry.release_account("second", "m1").unwrap());
        assert!(claim(registry, &pool, "third", "m2").is_some());
    }

    fn a_run_whose_station_slept_past_its_claim_is_counted_again(store: &dyn Store) {
        let registry = store.handle();
        let registry = registry.as_ref();
        let pool = pool(PoolStrategy::Headroom, &[("a", 0, Some(2))]);
        assert!(claim(registry, &pool, "s", "m1").is_some());
        registry.age_claims(&["m1"], TTL + Duration::from_secs(1));
        assert!(claims(registry, "a").is_empty());
        // One whose account is not known yet is left to the claim that is being made.
        renew(registry, "s", &[run("m1", None)]);
        assert!(claims(registry, "a").is_empty());
        renew(registry, "s", &[run("m1", Some(("team", "a")))]);
        assert_eq!(claims(registry, "a"), [on("s", "m1")]);
        let again = state(registry, "a").active[0].clone();
        assert_eq!(again.operation.as_deref(), Some("G"));
        // Both its places went meanwhile: it is counted all the same, and nobody else gets on.
        registry.age_claims(&["m1"], TTL + Duration::from_secs(1));
        assert!(claim(registry, &pool, "other", "m2").is_some());
        assert!(claim(registry, &pool, "other", "m3").is_some());
        renew(registry, "s", &[run("m1", Some(("team", "a")))]);
        assert_eq!(claims(registry, "a").len(), 3);
        assert!(registry.release_account("other", "m2").unwrap());
        assert!(claim(registry, &pool, "other", "m4").is_none());
    }

    fn a_refused_claim_drops_the_stations_own_and_no_other(store: &dyn Store) {
        let registry = store.handle();
        let registry = registry.as_ref();
        let first = pool(PoolStrategy::Headroom, &[("a", 0, None)]);
        let full = AccountPool::new("full", "claude")
            .account(Account::new("b", AccountKind::ClaudeOauthToken).max_concurrent(1));
        assert!(claim(registry, &full, "s", "busy").is_some());
        assert!(claim(registry, &first, "s", "m1").is_some());
        assert!(claim(registry, &full, "other", "m1").is_none());
        assert_eq!(claims(registry, "a"), [on("s", "m1")], "the Run it has");
        assert!(claim(registry, &full, "s", "m1").is_none());
        assert!(claims(registry, "a").is_empty(), "its own is dropped");
        assert_eq!(claims(registry, "b"), [on("s", "busy")]);
    }

    fn a_claim_made_during_a_check_in_is_not_dropped(store: &dyn Store) {
        let registry = store.handle();
        let pool = pool(PoolStrategy::Headroom, &[("a", 0, None)]);
        assert!(claim(registry.as_ref(), &pool, "s", "m1").is_some());
        let mut claiming = None;
        let mut other = Some(store.handle());
        let listed = &mut || {
            // The list is asked for with the accounts held: a claim of the Station's that is not
            // in it can only come after.
            let other = other.take().expect("the list is asked for once");
            let request = AccountClaimRequest::new(&pool, "s", "m2", TTL);
            let (said, made) = std::sync::mpsc::channel();
            claiming = Some(std::thread::spawn(move || {
                let taken = ask(other.as_ref(), &request);
                let _ = said.send(());
                taken
            }));
            assert!(
                made.recv_timeout(Duration::from_millis(400)).is_err(),
                "it waits for the check-in"
            );
            vec![run("m1", Some(("team", "a")))]
        };
        registry
            .renew_account_claims("s", listed, TTL, now(registry.as_ref()))
            .unwrap();
        assert!(claiming.unwrap().join().unwrap().is_some());
        assert_eq!(
            claims(registry.as_ref(), "a"),
            [on("s", "m1"), on("s", "m2")]
        );
    }

    fn an_account_withdrawn_or_replaced_keeps_the_runs_on_it(store: &dyn Store) {
        let registry = store.handle();
        let registry = registry.as_ref();
        let account = AccountRef::new("team", "a");
        let pool = pool(PoolStrategy::Headroom, &[("a", 0, Some(2)), ("b", 0, None)]);
        let only = |station: &str, mission: &str| {
            let request = AccountClaimRequest::new(&pool, station, mission, TTL).only("a");
            ask(registry, &request)
        };
        let profile = AccountProfile::of(&pool, "a", vec!["G".to_owned()]).unwrap();
        registry.declare_account(&account, "s", &profile).unwrap();
        assert!(only("s", "m1").is_some());
        assert!(only("s", "m2").is_some());
        registry.withdraw_account(&account, "s").unwrap();
        assert_eq!(claims(registry, "a").len(), 2, "its Runs go on");
        assert!(only("s", "m3").is_none());
        // Another login under the same name: the Runs of the first are still on it.
        registry.declare_account(&account, "s", &profile).unwrap();
        registry
            .change_login(&account, &mut |login| *login = Some(LoginState::default()))
            .unwrap();
        assert!(only("s", "m3").is_none());
        // A Run that moved away frees nothing of the account it left.
        let away = AccountClaimRequest::new(&pool, "s", "m1", TTL).only("b");
        assert!(ask(registry, &away).is_some());
        assert!(only("other", "m3").is_some());
        assert!(registry.release_account("s", "m1").unwrap());
        assert_eq!(claims(registry, "a"), [on("other", "m3"), on("s", "m2")]);
        assert!(claims(registry, "b").is_empty());
    }

    fn a_usage_request_waits_until_answered_and_an_answered_one_is_replaced(store: &dyn Store) {
        use crate::directorates::q::usage_standing::{answer, request};
        let registry = store.handle();
        let account = AccountRef::new("team", "a");
        let asked = request(registry.as_ref(), &account, "ana", NOW).unwrap();
        assert!(asked.waits());
        assert_eq!(
            request(registry.as_ref(), &account, "bo", NOW + 5.0).unwrap(),
            asked,
            "a request nobody answered is kept, so a burst of asks is one"
        );
        // An answer to a request that is not the waiting one changes nothing.
        let chars = crate::bounds::Limit::at(300);
        answer(
            registry.as_ref(),
            &account,
            NOW - 1.0,
            NOW + 6.0,
            "read",
            chars,
        )
        .unwrap();
        assert!(state(registry.as_ref(), "a").usage_request.unwrap().waits());
        answer(
            registry.as_ref(),
            &account,
            NOW,
            NOW + 7.0,
            "read\nin two lines",
            chars,
        )
        .unwrap();
        let held = state(registry.as_ref(), "a").usage_request.unwrap();
        assert!(!held.waits());
        assert_eq!(held.done_at, Some(NOW + 7.0));
        assert_eq!(held.result.as_deref(), Some("readin two lines"));
        // A quota report keeps it; a new ask after an answer is a new request.
        registry
            .report_quota(&account, &[QuotaWindow::new("five_hour", NOW + 8.0)])
            .unwrap();
        assert!(!state(registry.as_ref(), "a").usage_request.unwrap().waits());
        let next = request(registry.as_ref(), &account, "bo", NOW + 30.0).unwrap();
        assert!(next.waits());
        assert_eq!((next.by.as_str(), next.at), ("bo", NOW + 30.0));
        assert_eq!(next.result, None);
        // An answer past `usage_result_chars` is cut, and the request says by how much.
        let four = crate::bounds::Limit::at(4);
        answer(
            registry.as_ref(),
            &account,
            NOW + 30.0,
            NOW + 31.0,
            "0123456789",
            four,
        )
        .unwrap();
        let cut = state(registry.as_ref(), "a").usage_request.unwrap();
        assert_eq!((cut.result.as_deref(), cut.truncated), (Some("0123"), 6));
        assert_eq!(held.truncated, 0, "a whole answer says nothing was cut");
    }

    /// One Station claims first; the other, which read the same room, gets nothing and takes the
    /// next route instead.
    fn two_stations_never_both_take_the_last_place_on_a_route(store: &dyn Store) {
        let first = store.handle();
        let second = store.handle();
        let gateway = pool(PoolStrategy::Headroom, &[("a", 0, Some(1))]);
        let other = AccountPool::new("other", "claude")
            .account(Account::new("b", AccountKind::HarnessLogin).max_concurrent(1));
        assert!(claim(first.as_ref(), &gateway, "s1", "m1").is_some());
        assert!(
            claim(second.as_ref(), &gateway, "s2", "m2").is_none(),
            "the last place went once"
        );
        assert!(
            claim(second.as_ref(), &other, "s2", "m2").is_some(),
            "the next route has room"
        );
        assert!(claim(first.as_ref(), &other, "s1", "m3").is_none());
    }

    /// A limit one Station saw on a route with no pool holds on another until it resets, and the
    /// row is an account like any other: it counts Runs and when it was last used.
    fn a_routes_own_account_is_limited_for_every_station(store: &dyn Store) {
        let first = store.handle();
        let second = store.handle();
        let route = AccountPool::new("route-0123456789abcdef", "acp")
            .account(Account::new("login", AccountKind::HarnessLogin));
        let reference = AccountRef::new("route-0123456789abcdef", "login");
        assert!(claim(first.as_ref(), &route, "s1", "assistant--a").is_some());
        let limited = now(first.as_ref()) + 0.8;
        first.limit_account(&reference, limited).unwrap();
        assert!(first.release_account("s1", "assistant--a").unwrap());
        assert!(claim(second.as_ref(), &route, "s2", "assistant--b").is_none());
        crate::directorates::registry::suite::until(|| {
            (now(second.as_ref()) >= limited).then_some(())
        });
        assert!(claim(second.as_ref(), &route, "s2", "assistant--b").is_some());
        let row = second
            .accounts()
            .unwrap()
            .into_iter()
            .find(|row| row.account == reference)
            .unwrap();
        assert!(row.last_used >= Some(limited), "{:?}", row.last_used);
        assert_eq!(row.live_claims(limited).count(), 1);
    }

    fn a_claim_in_another_pool_frees_the_missions_earlier_account(store: &dyn Store) {
        let registry = store.handle();
        let first = pool(PoolStrategy::Headroom, &[("a", 0, None)]);
        let second = AccountPool::new("other", "claude")
            .account(Account::new("b", AccountKind::ClaudeOauthToken));
        assert!(claim(registry.as_ref(), &first, "s", "m1").is_some());
        assert!(claim(registry.as_ref(), &second, "s", "m1").is_some());
        assert!(
            state(registry.as_ref(), "a").active.is_empty(),
            "a Mission holds one account at a time"
        );
        assert_eq!(state(registry.as_ref(), "b").active.len(), 1);
    }

    fn stations_with_different_rosters_keep_their_own_profiles(store: &dyn Store) {
        let registry = store.handle();
        let account = AccountRef::new("team", "a");
        let pool = pool(PoolStrategy::Headroom, &[("a", 0, None)]);
        for (station, operations) in [("s1", vec!["G"]), ("s2", vec!["L"]), ("s1", vec!["G", "H"])]
        {
            let profile = AccountProfile::of(
                &pool,
                "a",
                operations.into_iter().map(str::to_owned).collect(),
            )
            .unwrap();
            registry
                .declare_account(&account, station, &profile)
                .unwrap();
        }
        let a = state(registry.as_ref(), "a");
        assert_eq!(
            a.profiles.len(),
            2,
            "one per Station; a Station replaces its own"
        );
        assert_eq!(a.profile().unwrap().operations, ["G", "H", "L"]);

        registry.withdraw_account(&account, "s1").unwrap();
        let a = state(registry.as_ref(), "a");
        assert_eq!(
            a.profiles.keys().collect::<Vec<_>>(),
            ["s2"],
            "a Station withdraws only its own profile"
        );
        assert_eq!(a.profile().unwrap().operations, ["L"]);
        registry.withdraw_account(&account, "s2").unwrap();
        assert!(state(registry.as_ref(), "a").profile().is_none());
    }

    fn concurrent_stations_claiming_a_pool_of_one_get_one_winner(store: &dyn Store) {
        let pool = Arc::new(pool(PoolStrategy::Headroom, &[("only", 0, Some(1))]));
        for round in 0..10 {
            let stations = 6;
            let barrier = Arc::new(Barrier::new(stations));
            let winners: Vec<_> = (0..stations)
                .map(|index| {
                    let (registry, pool, barrier) = (store.handle(), pool.clone(), barrier.clone());
                    std::thread::spawn(move || {
                        barrier.wait();
                        claim(
                            registry.as_ref(),
                            &pool,
                            &format!("station-{index}"),
                            &format!("mission-{round}-{index}"),
                        )
                    })
                })
                .collect::<Vec<_>>()
                .into_iter()
                .filter_map(|handle| handle.join().unwrap())
                .collect();
            assert_eq!(winners, ["only"], "round {round}: one winner");
            let registry = store.handle();
            assert_eq!(claims(registry.as_ref(), "only").len(), 1);
            let holder = state(registry.as_ref(), "only").active[0].clone();
            assert!(
                registry
                    .release_account(&holder.station, &holder.mission)
                    .unwrap()
            );
        }
    }

    fn an_account_that_needs_a_sign_in_is_skipped_until_it_is_cleared(store: &dyn Store) {
        let registry = store.handle();
        let pool = pool(PoolStrategy::Headroom, &[("a", 0, None), ("b", 0, None)]);
        let account = AccountRef::new("team", "a");
        registry
            .mark_sign_in_needed(&account, "401 Unauthorized")
            .unwrap();
        assert_eq!(
            state(registry.as_ref(), "a").sign_in_needed.as_deref(),
            Some("401 Unauthorized")
        );
        // No wait lifts it.
        for (index, wait) in [0.0, 86_400.0].into_iter().enumerate() {
            let request = AccountClaimRequest::new(&pool, "s", format!("m{index}"), TTL);
            let taken = registry
                .claim_account(&request, now(registry.as_ref()) + wait)
                .unwrap();
            assert_eq!(taken, Some(AccountRef::new("team", "b")));
        }
        assert!(registry.clear_sign_in_needed(&account).unwrap());
        assert!(!registry.clear_sign_in_needed(&account).unwrap());
        let request = AccountClaimRequest::new(&pool, "s", "m9", TTL).excluding("b");
        assert_eq!(
            ask(registry.as_ref(), &request).as_deref(),
            Some("a"),
            "used again once signed in"
        );
    }

    fn a_limited_account_is_skipped_until_its_reset(store: &dyn Store) {
        let registry = store.handle();
        let pool = pool(PoolStrategy::Headroom, &[("a", 0, None), ("b", 0, None)]);
        let account = AccountRef::new("team", "a");
        let until = now(registry.as_ref()) + 3_600.0;
        registry.limit_account(&account, until).unwrap();
        registry.limit_account(&account, until - 3_000.0).unwrap();
        assert_eq!(state(registry.as_ref(), "a").limited_until, Some(until));
        for index in 0..3 {
            assert_eq!(
                claim(registry.as_ref(), &pool, "s", &format!("m{index}")).as_deref(),
                Some("b")
            );
        }
        let request = AccountClaimRequest::new(&pool, "s", "m9", TTL).excluding("b");
        assert_eq!(ask(registry.as_ref(), &request), None);
        assert!(registry.clear_account_limit(&account).unwrap());
        assert!(!registry.clear_account_limit(&account).unwrap());
        assert_eq!(
            ask(registry.as_ref(), &request).as_deref(),
            Some("a"),
            "used again once the limit is lifted"
        );
    }

    fn headroom_prefers_the_least_used_then_the_least_busy_account(store: &dyn Store) {
        let registry = store.handle();
        let pool = pool(
            PoolStrategy::Headroom,
            &[("a", 0, None), ("b", 0, None), ("c", 0, None)],
        );
        let report = |name: &str, used: u16| {
            registry
                .report_quota(
                    &AccountRef::new("team", name),
                    &[QuotaWindow::new("five_hour", NOW).used_permille(used)],
                )
                .unwrap();
        };
        report("a", 800);
        report("b", 200);
        assert_eq!(
            claim(registry.as_ref(), &pool, "s", "m1").as_deref(),
            Some("b")
        );
        // c was never read: it comes after those known to have room.
        report("b", 600);
        assert_eq!(
            claim(registry.as_ref(), &pool, "s", "m2").as_deref(),
            Some("b")
        );
        report("c", 600);
        // b and c are equally used, and c has no Run on it.
        assert!(registry.release_account("s", "m1").unwrap());
        assert_eq!(
            claim(registry.as_ref(), &pool, "s", "m3").as_deref(),
            Some("c")
        );
        // A window that has reset counts as unused.
        registry
            .report_quota(
                &AccountRef::new("team", "a"),
                &[QuotaWindow::new("five_hour", NOW)
                    .used_permille(900)
                    .resets_at(now(registry.as_ref()) - 1.0)],
            )
            .unwrap();
        assert_eq!(
            claim(registry.as_ref(), &pool, "s", "m4").as_deref(),
            Some("a")
        );
    }

    fn a_used_up_account_is_not_taken_and_a_never_read_one_comes_last(store: &dyn Store) {
        let registry = store.handle();
        let pool = pool(
            PoolStrategy::Priority,
            &[("spent", 9, None), ("unread", 5, None), ("known", 1, None)],
        );
        let report = |name: &str, window: QuotaWindow| {
            registry
                .report_quota(&AccountRef::new("team", name), &[window])
                .unwrap();
        };
        let reset = now(registry.as_ref()) + 3_600.0;
        report(
            "spent",
            QuotaWindow::new("five_hour", NOW)
                .used_permille(1000)
                .resets_at(reset),
        );
        report(
            "known",
            QuotaWindow::new("five_hour", NOW).used_permille(900),
        );
        let pick = |mission: &str| claim(registry.as_ref(), &pool, "s", mission);
        assert_eq!(pick("m1").as_deref(), Some("known"));
        let only = AccountClaimRequest::new(&pool, "s", "m2", TTL).excluding("known");
        assert_eq!(
            ask(registry.as_ref(), &only).as_deref(),
            Some("unread"),
            "a never-read account is taken when no read one has room"
        );
        let none = only.excluding("unread");
        assert_eq!(ask(registry.as_ref(), &none), None, "not before its reset");
        let passed = now(registry.as_ref()) - 1.0;
        report(
            "spent",
            QuotaWindow::new("five_hour", NOW + 1.0)
                .used_permille(1000)
                .resets_at(passed),
        );
        assert_eq!(ask(registry.as_ref(), &none).as_deref(), Some("spent"));
    }

    fn round_robin_and_priority_pick_as_they_say(store: &dyn Store) {
        let registry = store.handle();
        let accounts = [("a", 1, None), ("b", 5, Some(1)), ("c", 3, None)];
        let rotating = pool(PoolStrategy::RoundRobin, &accounts);
        let picks: Vec<_> = (0..4)
            .map(|index| claim(registry.as_ref(), &rotating, "s", &format!("r{index}")).unwrap())
            .collect();
        assert_eq!(picks, ["a", "b", "c", "a"], "b is full after its one Run");

        let ranked = AccountPool::new("ranked", "claude")
            .strategy(PoolStrategy::Priority)
            .account(Account::new("a", AccountKind::ClaudeOauthToken).priority(1))
            .account(
                Account::new("b", AccountKind::ClaudeOauthToken)
                    .priority(5)
                    .max_concurrent(1),
            )
            .account(Account::new("c", AccountKind::ClaudeOauthToken).priority(3));
        assert_eq!(
            claim(registry.as_ref(), &ranked, "s", "p1").as_deref(),
            Some("b")
        );
        assert_eq!(
            claim(registry.as_ref(), &ranked, "s", "p2").as_deref(),
            Some("c")
        );
    }

    fn a_switched_off_account_takes_no_new_run(store: &dyn Store) {
        let registry = store.handle();
        let off = |name: &str| Account::new(name, AccountKind::ClaudeOauthToken).switched_off();
        let team = AccountPool::new("team", "claude")
            .account(Account::new("a", AccountKind::ClaudeOauthToken))
            .account(off("b"));
        let asked = AccountClaimRequest::new(&team, "s", "m1", TTL).prefer("b");
        assert_eq!(ask(registry.as_ref(), &asked).as_deref(), Some("a"));
        let idle = AccountPool::new("idle", "claude").account(off("c"));
        assert_eq!(claim(registry.as_ref(), &idle, "s", "m2"), None);
    }

    fn a_run_keeps_its_preferred_account_while_it_has_room(store: &dyn Store) {
        let registry = store.handle();
        let pool = pool(PoolStrategy::Headroom, &[("a", 0, None), ("b", 0, Some(1))]);
        registry
            .report_quota(
                &AccountRef::new("team", "b"),
                &[QuotaWindow::new("five_hour", NOW).used_permille(900)],
            )
            .unwrap();
        let request = AccountClaimRequest::new(&pool, "s", "m1", TTL).prefer("b");
        assert_eq!(ask(registry.as_ref(), &request).as_deref(), Some("b"));
        // Claiming again for the same Run replaces its claim rather than adding one.
        assert_eq!(ask(registry.as_ref(), &request).as_deref(), Some("b"));
        assert_eq!(claims(registry.as_ref(), "b"), [on("s", "m1")]);
        // Full for another Run, so the preference gives way.
        let other = AccountClaimRequest::new(&pool, "s", "m2", TTL).prefer("b");
        assert_eq!(ask(registry.as_ref(), &other).as_deref(), Some("a"));
    }

    fn claims_are_released_on_run_end_and_lapse_with_a_dark_station(store: &dyn Store) {
        let registry = store.handle();
        let registry = registry.as_ref();
        let pool = pool(PoolStrategy::Headroom, &[("only", 0, Some(1))]);
        assert!(claim(registry, &pool, "dark", "m1").is_some());
        assert!(claim(registry, &pool, "live", "m2").is_none());
        // The live Station renews its own (it has none here); the dark one renews nothing.
        registry.age_claims(&["m1"], TTL / 2);
        renew(registry, "live", &[run("m2", None)]);
        assert!(claim(registry, &pool, "live", "m2").is_none(), "still held");
        registry.age_claims(&["m1"], TTL / 2 + Duration::from_secs(1));
        assert_eq!(
            claim(registry, &pool, "live", "m2").as_deref(),
            Some("only"),
            "a dark Station's claim lapses with its lease"
        );
        // Renewal keeps the claims of Missions the Station still runs and drops the rest.
        registry.age_claims(&["m2"], TTL / 2 + Duration::from_secs(5));
        renew(registry, "live", &[run("m2", None)]);
        registry.age_claims(&["m2"], TTL / 2 + Duration::from_secs(5));
        assert!(claim(registry, &pool, "x", "m3").is_none(), "renewed");
        renew(registry, "live", &[]);
        assert!(state(registry, "only").active.is_empty(), "fenced out");
        assert!(claim(registry, &pool, "x", "m3").is_some());
        assert!(registry.release_account("x", "m3").unwrap());
        assert!(!registry.release_account("x", "m3").unwrap());
        assert!(state(registry, "only").active.is_empty());
    }

    fn quota_reports_and_usage_are_kept_per_account(store: &dyn Store) {
        let registry = store.handle();
        let account = AccountRef::new("team", "a");
        let profile = AccountProfile {
            handler: "claude".to_owned(),
            kind: "claude-oauth-token".to_owned(),
            provider: None,
            settings: crate::provider_settings::ChosenSettings::new(),
            notices: Vec::new(),
            operations: vec!["G".to_owned()],
            priority: 1,
            max_concurrent: Some(2),
            off: false,
            labels: BTreeMap::new(),
            sealed_login: false,
            login: None,
        };
        registry
            .report_quota(
                &account,
                &[
                    QuotaWindow::new("five_hour", NOW).used_permille(100),
                    QuotaWindow::new("weekly", NOW).used_permille(300),
                ],
            )
            .unwrap();
        registry
            .report_quota(
                &account,
                &[QuotaWindow::new("five_hour", NOW + 5.0)
                    .used_permille(400)
                    .status("allowed_warning")],
            )
            .unwrap();
        registry
            .declare_account(&account, "station-a", &profile)
            .unwrap();
        let day = NOW as i64;
        registry.record_account_usage(&account, 1_000, day).unwrap();
        registry.record_account_usage(&account, 500, day).unwrap();
        registry
            .record_account_usage(&AccountRef::new("team", "b"), 7, day)
            .unwrap();
        let a = state(registry.as_ref(), "a");
        assert_eq!(
            a.profile().as_ref(),
            Some(&profile),
            "declaring keeps the rest"
        );
        assert_eq!(a.windows.len(), 2);
        assert_eq!(a.highest_use(NOW, 500), 400);
        assert_eq!(a.windows[0].status.as_deref(), Some("allowed_warning"));
        assert_eq!(a.tokens_on_day(day), 1_500);
        assert_eq!(a.tokens_on_day(day + 86_400), 0);
        assert_eq!(state(registry.as_ref(), "b").tokens_on_day(day), 7);
        assert!(
            registry
                .limit_account(&AccountRef::new("bad name", "a"), NOW)
                .is_err()
        );
    }
}
