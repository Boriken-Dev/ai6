//! Which account carries a Run: the sources, the pools and the room each account has.

use super::*;

/// The longest a provider limit keeps an account out, `[accounts] limit_horizon`: a reset
/// reported years ahead is not trusted.
pub(super) fn horizon_secs(state: &DaemonState) -> i64 {
    i64::try_from(state.station.limits().accounts.limit_horizon.0.as_secs()).unwrap_or(i64::MAX)
}

/// The account a Mission's Run holds on this Station.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Held {
    pub(super) account: AccountRef,
    /// The Run's Operation, when it has one.
    pub(super) operation: Option<String>,
    /// Whether the Run can move to another account of this kind and keep its history ([`carries`]).
    pub(super) carries_run: bool,
}

/// Whether a Run can move away from `account` of `pool` and keep its history: the harness's own environment kinds
/// do, and so does an account of a kind a provider defines whose slot in the harness is a variable. One that cannot
/// be resolved (its provider is not loaded) does not.
pub(in super::super) fn carries(
    state: &DaemonState,
    pool: &AccountPool,
    account: &Account,
) -> bool {
    match account.carries_run_natively() {
        Some(carries) => carries,
        None => super::super::provided::resolve(state, pool, account)
            .and_then(|resolved| resolved.applying(pool.handler()))
            .is_ok_and(|applying| applying.carries_run()),
    }
}

/// Where a Run's harness runs and whether it continues a Run.
#[derive(Debug, Clone, Copy)]
pub(in super::super) struct Site {
    /// The Run resumes a Run rather than starting one.
    pub(in super::super) resuming: bool,
    /// The harness runs on the Station's own host, where a `CODEX_HOME` it makes is visible.
    pub(in super::super) on_station: bool,
}

/// Where a route's Run gets its account.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(in super::super) enum Source {
    /// No pool serves it.
    Unpooled,
    /// These pools, by ID, in the order to try them.
    Pools(Vec<String>),
    /// Pools serve it but none may be used here, for this reason.
    Refused(String),
}

/// Where `agent`, on the route it works on, draws its account for `operation`. A pool named where
/// the Station has no loadouts is refused, since nothing is there to read its accounts from.
pub(in super::super) fn source_of(
    state: &DaemonState,
    operation: Option<&str>,
    agent: &Agent,
) -> Source {
    let Some(catalog) = state.station.credentials.catalog() else {
        return match &agent.pool {
            Some(pool) => Source::Refused(format!("pool {pool:?} is not configured")),
            None => Source::Unpooled,
        };
    };
    match pools_for(state, catalog, operation, agent) {
        PoolChoice::Unpooled => Source::Unpooled,
        PoolChoice::Refused(reason) => Source::Refused(reason),
        PoolChoice::Pools(pools) => {
            Source::Pools(pools.iter().map(|pool| pool.id().to_owned()).collect())
        }
    }
}

/// The accounts, and the instant a claim would judge them at; none when the Registry cannot be
/// read.
pub(in super::super) fn book(state: &DaemonState) -> AccountBook {
    let now = state.clock.now() as f64;
    let empty = AccountBook {
        now,
        accounts: Vec::new(),
    };
    state.intake.account_book(now).unwrap_or(empty)
}

/// The best account `pools` have room on at `now`, each pool by its own strategy, the least used
/// across them; `None` when none has room.
pub(in super::super) fn best_account(
    pools: &[&AccountPool],
    states: &[AccountState],
    now: f64,
    unknown_use: u16,
    station: &str,
) -> Option<AccountState> {
    pools
        .iter()
        .filter_map(|pool| {
            let request = AccountClaimRequest::new(pool, "", "", Duration::ZERO);
            let by_name = pool_states(pool, states);
            let chosen = choose_account(
                pool.balancing(),
                request.candidates(),
                &by_name,
                None,
                now,
                unknown_use,
                station,
            )?;
            Some(
                by_name.get(&chosen.account).cloned().unwrap_or_else(|| {
                    AccountState::new(AccountRef::new(pool.id(), &chosen.account))
                }),
            )
        })
        .min_by_key(|state| state.highest_use(now, unknown_use))
}

/// Why `pools` have no account with room, as a person reads it.
pub(in super::super) fn no_room(
    pools: &[&AccountPool],
    states: &[AccountState],
    now: f64,
) -> String {
    let ids: Vec<String> = pools.iter().map(|pool| pool.id().to_owned()).collect();
    placement::no_account_headroom("", &ids, frees_at(pools, states, now)).reason
}

/// What an Operation's Agent may draw from here, for a request of an account: the pools that
/// have an account with room, or why none does. No account is claimed and none is named.
pub(in super::super) fn answer_for(
    state: &DaemonState,
    operation: &str,
    agent: &str,
) -> Result<super::super::resources::Provided, String> {
    use super::super::resources::{Account, Provided};
    let named = state
        .roster
        .agent(Some(operation), agent)
        .map_err(|error| format!("outside the Operation's allowance: {error}"))?;
    match source_of(state, Some(operation), &named) {
        Source::Unpooled => Ok(Provided::Account(Account {
            agent: agent.to_owned(),
            pools: Vec::new(),
            note: Some(
                "no pool serves this Agent: it uses the login of its own harness".to_owned(),
            ),
        })),
        Source::Refused(reason) => Err(format!("outside the Operation's allowance: {reason}")),
        Source::Pools(ids) => {
            let Some(catalog) = state.station.credentials.catalog() else {
                return Err(
                    "not fitted: this Station has no loadouts to read accounts from".to_owned(),
                );
            };
            let pools: Vec<&AccountPool> = ids.iter().filter_map(|id| catalog.pool(id)).collect();
            let AccountBook {
                now,
                accounts: states,
            } = book(state);
            let unknown_use = state.station.limits().accounts.unknown_use_permille;
            if best_account(&pools, &states, now, unknown_use, &state.station_id).is_some() {
                Ok(Provided::Account(Account {
                    agent: agent.to_owned(),
                    pools: ids,
                    note: None,
                }))
            } else {
                Err(format!("busy: {}", no_room(&pools, &states, now)))
            }
        }
    }
}

/// Whether a Run can move to an account of `route`'s pools.
pub(in super::super) fn route_carries_run(
    state: &DaemonState,
    operation: Option<&str>,
    agent: &Agent,
    route: &AgentRoute,
) -> bool {
    let Some(catalog) = state.station.credentials.catalog() else {
        return false;
    };
    let PoolChoice::Pools(pools) = pools_for(state, catalog, operation, &agent.on_route(route))
    else {
        return false;
    };
    let AccountBook {
        now,
        accounts: states,
    } = book(state);
    let unknown_use = state.station.limits().accounts.unknown_use_permille;
    has_room(
        &pools,
        &states,
        (now, unknown_use),
        &state.station_id,
        |pool, account| carries(state, pool, account),
    )
}

/// Whether the account `earlier` names is of a kind a Run can move away from.
pub(in super::super) fn carries_run(state: &DaemonState, earlier: Option<&AccountRef>) -> bool {
    let Some(earlier) = earlier else {
        return false;
    };
    state
        .station
        .credentials
        .catalog()
        .and_then(|catalog| carries_of(state, catalog, earlier))
        .unwrap_or(false)
}

/// What `agent`, on the route it works on, may draw from: its handler's pools that admit
/// `operation`, as narrowed by the Operation's `pools` and the Agent's or route's pin.
pub(super) fn pools_for<'a>(
    state: &DaemonState,
    catalog: &'a LoadoutCatalog,
    operation: Option<&str>,
    agent: &Agent,
) -> PoolChoice<'a> {
    let allowed = operation
        .and_then(|id| state.roster.operation(id).ok())
        .and_then(|operation| operation.pools.clone());
    let ancestors = lineage(state, operation);
    choose_pools(
        catalog.pools(),
        agent.handler.as_deref(),
        operation,
        &ancestors,
        allowed.as_deref(),
        agent.pool.as_deref(),
    )
}

/// The variables that carry a provider credential, for an Agent that draws from a pool:
/// [`CREDENTIAL_VARIABLES`] and every account's own. `None` for an Agent no pool serves.
pub(in super::super) fn credential_variables(
    state: &DaemonState,
    catalog: &LoadoutCatalog,
    operation: Option<&str>,
    agent: &Agent,
) -> Option<BTreeSet<String>> {
    if let PoolChoice::Unpooled = pools_for(state, catalog, operation, agent) {
        return None;
    }
    let mut variables: BTreeSet<String> = CREDENTIAL_VARIABLES.iter().cloned().collect();
    for pool in catalog.pools() {
        for account in pool.accounts() {
            variables.extend(account.variable(pool.handler()));
        }
    }
    Some(variables)
}

/// What the policy in force makes of a Run of a route that names no account and holds no
/// credential of its own: its harness, on the Station's own host, reads the login it keeps for
/// the Station's user. `None` when the route has an account or a credential, the harness keeps
/// no login there, or the harness is not on this host (the Theater's own report names its
/// ambient logins). The shipped `default` reports it; a profile that refuses it fails the start.
///
/// # Errors
///
/// The refusal line of a profile that refuses an ambient login, naming the file.
pub(in super::super) fn ambient_login(
    state: &DaemonState,
    agent: &str,
    on: &super::super::routes::OnRoute,
    site: Site,
) -> Result<Option<crate::directorates::m::policies::SettingFinding>, String> {
    if on.implicit.is_none() || !on.route.secrets.is_empty() || !site.on_station {
        return Ok(None);
    }
    let file = match harness_accounts::Harness::named(&on.route.handler) {
        Some(harness_accounts::Harness::Claude) => crate::directorates::q::CLAUDE_LOGIN_FILE,
        Some(harness_accounts::Harness::Codex) => crate::directorates::q::CODEX_LOGIN_FILE,
        None => return Ok(None),
    };
    let Some(home) = state.station.credentials.accounts.ambient_home() else {
        return Ok(None);
    };
    if !fs::metadata(home.join(file)).is_ok_and(|login| login.is_file() && login.len() > 0) {
        return Ok(None);
    }
    let named = format!("Agent {agent:?}, route {}: ~/{file}", on.route.reference());
    state
        .config
        .effective_policy()
        .judge_route_ambient_login(&named)
}

/// Whether any of `pools`' accounts that `keep` admits has room at `now`, an account with no
/// reported use counting as `unknown_use` thousandths used.
pub(super) fn has_room(
    pools: &[&AccountPool],
    states: &[AccountState],
    (now, unknown_use): (f64, u16),
    station: &str,
    keep: impl Fn(&AccountPool, &Account) -> bool,
) -> bool {
    pools.iter().any(|pool| {
        // Only its candidates are read: it claims nothing.
        let mut request = AccountClaimRequest::new(pool, "", "", Duration::ZERO);
        for account in pool.accounts() {
            if !keep(pool, account) {
                request = request.excluding(account.name());
            }
        }
        choose_account(
            pool.balancing(),
            request.candidates(),
            &pool_states(pool, states),
            None,
            now,
            unknown_use,
            station,
        )
        .is_some()
    })
}

/// `pool`'s accounts' states, by account name.
fn pool_states(pool: &AccountPool, states: &[AccountState]) -> BTreeMap<String, AccountState> {
    states
        .iter()
        .filter(|state| state.account.pool == pool.id())
        .map(|state| (state.account.account.clone(), state.clone()))
        .collect()
}

/// When the first of `pools`' accounts comes back from its limit, if every account is
/// limited; `None` when one is merely at its `max_concurrent`.
pub(super) fn frees_at(pools: &[&AccountPool], states: &[AccountState], now: f64) -> Option<f64> {
    frees_first(pools, states, now).map(|(at, _)| at)
}

/// [`frees_at`], and which account comes back first (`pool/account`).
pub(in super::super) fn frees_first(
    pools: &[&AccountPool],
    states: &[AccountState],
    now: f64,
) -> Option<(f64, String)> {
    let mut earliest: Option<(f64, String)> = None;
    for pool in pools {
        let by_name = pool_states(pool, states);
        for account in pool.accounts() {
            let until = by_name
                .get(account.name())
                .and_then(|state| state.limited_until)
                .filter(|until| *until > now)?;
            if earliest.as_ref().is_none_or(|(known, _)| until < *known) {
                earliest = Some((until, format!("{}/{}", pool.id(), account.name())));
            }
        }
    }
    earliest
}

#[cfg(test)]
mod tests {

    use super::super::testing::POOLED_RESET;
    use super::super::*;
    use std::collections::BTreeMap;
    use std::fs;
    use std::path::Path;
    use std::sync::atomic::Ordering;
    use std::sync::{Arc, Mutex};

    use crate::directorates::m::mission::MissionState;

    use super::super::super::tests::limited_state;
    use super::super::super::{publish_station_check_in, schedule_intake_once};
    use crate::station::plugins::account_testing::{
        self, KIND as GATEWAY_KIND, PROVIDER as GATEWAY,
    };

    #[test]
    fn a_station_that_restarts_picks_up_its_homes_and_what_they_renewed() {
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
        let mut environment = BTreeMap::new();
        let site = Site {
            resuming: false,
            on_station: true,
        };
        super::super::super::logins::hand_over(
            &state,
            &pool,
            pool.get("shared").unwrap(),
            "login-5",
            site,
            &mut environment,
        )
        .unwrap();
        let home = Path::new(&environment["HOME"]).to_path_buf();
        let scratch = state
            .station
            .credentials
            .accounts
            .homes()
            .unwrap()
            .join("renewing-left");
        fs::create_dir_all(&scratch).unwrap();
        fs::write(
            home.join(LOGIN_FILE),
            r#"{"refresh_token":"while-down","expires_at":1790300000}"#,
        )
        .unwrap();
        // The same state directory under a Station that remembers nothing.
        let mut restarted = state.clone();
        restarted.station.credentials.accounts.logins =
            super::super::super::logins::LoginDesk::builder()
                .vault(
                    state
                        .station
                        .credentials
                        .accounts
                        .logins
                        .vault()
                        .unwrap()
                        .clone(),
                )
                .build();
        super::super::super::logins::recover(&restarted);
        let name = crate::directorates::q::logins::sealed_name(&AccountRef::new("free", "shared"));
        assert_eq!(
            other.open(&name).unwrap().revision,
            2,
            "what it renewed went back"
        );
        assert!(!scratch.exists(), "a throwaway home a renewal left is gone");
    }

    #[test]
    fn a_brief_whose_accounts_are_all_limited_waits_with_the_reason_until_the_reset() {
        let root = tempfile::tempdir().unwrap();
        let (state, now, _) = pooled_state(root.path(), "", "", ENV_POOLS);
        for name in ["alpha", "beta"] {
            state
                .intake
                .limit_account(&AccountRef::new("team", name), POOLED_RESET as f64)
                .unwrap();
        }
        let queue = root.path().join("registry").join("new");
        fs::create_dir_all(&queue).unwrap();
        fs::write(
            queue.join("manual--brief-9.json"),
            r#"{"title":"Pooled work","id":"brief-9","source":"manual","operation":"G","agent":"007"}"#,
        )
        .unwrap();
        publish_station_check_in(&state);
        schedule_intake_once(&state);
        assert!(
            state.intake.lease("manual--brief-9").unwrap().is_none(),
            "it waits"
        );
        assert_eq!(state.intake.list_new().unwrap().len(), 1);
        let waiting = events(&state, "waiting");
        assert_eq!(waiting.len(), 1);
        assert_eq!(
            waiting[0].detail[TimelineDetailKey::Reason],
            format!(
                "no account with headroom in pools team; the first limit resets at \
                 {POOLED_RESET} (Unix seconds)"
            )
        );
        schedule_intake_once(&state);
        assert_eq!(
            events(&state, "waiting").len(),
            1,
            "the reason is recorded once"
        );

        now.store(POOLED_RESET, Ordering::SeqCst);
        schedule_intake_once(&state);
        assert_eq!(
            state
                .intake
                .lease("manual--brief-9")
                .unwrap()
                .unwrap()
                .station(),
            "test",
            "placed once a limit has reset"
        );
        assert_eq!(
            state
                .missions
                .lock()
                .unwrap()
                .get("manual--brief-9")
                .unwrap()
                .state,
            MissionState::Queued
        );
    }

    #[test]
    fn homes_go_only_when_made_here_and_the_mission_book_is_readable() {
        let root = tempfile::tempdir().unwrap();
        let (mut state, _now) = limited_state(
            root.path(),
            "",
            "[agent.007]\nhandler = \"mock-pooled\"\n",
            START,
        );
        let homes = root.path().join("homes");
        // No pool is configured any more; homes made for one still go.
        state.station = state
            .station
            .clone()
            .into_builder()
            .loadouts(
                crate::directorates::q::LoadoutCatalog::from_text(
                    crate::bootstrap::format::Format::Toml,
                    "[loadout.007]\n",
                )
                .unwrap(),
            )
            .account_homes(homes.clone())
            .build();
        for name in ["gone", "gone-later"] {
            fs::create_dir_all(homes.join(name).join("old--a")).unwrap();
            fs::write(homes.join(name).join(HOME_MARKER), b"").unwrap();
        }
        fs::create_dir_all(homes.join("someone-elses")).unwrap();
        let book = state.missions.clone();
        let _ = std::thread::spawn(move || {
            let _held = book.lock().unwrap();
            panic!("poison the Mission book");
        })
        .join();
        tend(&state);
        assert!(
            homes.join("gone").exists(),
            "an unreadable Mission book removes nothing"
        );
        state.missions = Arc::new(Mutex::new(Default::default()));
        tend(&state);
        assert!(!homes.join("gone").exists() && !homes.join("gone-later").exists());
        assert!(
            homes.join("someone-elses").exists(),
            "a directory the Station did not make stays"
        );
    }

    #[test]
    fn a_provided_account_is_given_the_slots_credential_and_address_in_a_claude_pool() {
        let root = tempfile::tempdir().unwrap();
        let loadouts = gateway_pool("claude", false, GATEWAY_ONE);
        let (state, _now, _logins) = pooled_state(root.path(), "", "", &loadouts);
        let environment = handed_over(&state, "one").expect("a claude pool takes anthropic-api");
        assert_eq!(environment["ANTHROPIC_API_KEY"], "fake-gw-key-0451");
        assert_eq!(environment["ANTHROPIC_BASE_URL"], "http://127.0.0.1:1");
        assert!(
            !environment.contains_key("CODEX_HOME"),
            "{:?}",
            environment.keys()
        );
        let account = state
            .station
            .credentials
            .catalog()
            .and_then(|catalog| catalog.pool("gw"))
            .and_then(|pool| pool.get("one"))
            .unwrap();
        assert_eq!(account.kind_id(), GATEWAY_KIND);
        assert!(
            carries(
                &state,
                state
                    .station
                    .credentials
                    .catalog()
                    .unwrap()
                    .pool("gw")
                    .unwrap(),
                account
            ),
            "the slot is a variable, so a Run moves between such accounts"
        );
    }

    /// An account of the kind a gateway's bearer token had before it was an `api-gateway` account.
    const GATEWAY_TOKEN: &str = r#"
[pool.gw.account.token]
kind = "anthropic-auth-token"
[pool.gw.account.token.settings]
base_url = "http://127.0.0.1:1"
auth_token = { secret = "gw-token" }
"#;

    #[test]
    fn an_anthropic_auth_token_account_is_still_given_as_a_bearer_token_at_its_address() {
        let root = tempfile::tempdir().unwrap();
        let loadouts = gateway_pool("claude", false, GATEWAY_TOKEN);
        let (state, _now, _logins) = pooled_state(root.path(), "", "", &loadouts);
        let environment = handed_over(&state, "token").expect("a claude pool takes anthropic-api");
        assert_eq!(environment["ANTHROPIC_AUTH_TOKEN"], "fake-gw-token-0451");
        assert_eq!(environment["ANTHROPIC_BASE_URL"], "http://127.0.0.1:1");
        assert!(
            !environment.contains_key("ANTHROPIC_API_KEY"),
            "the token is a bearer token, not a key: {:?}",
            environment.keys()
        );
        let account = state
            .station
            .credentials
            .catalog()
            .and_then(|catalog| catalog.pool("gw"))
            .and_then(|pool| pool.get("token"))
            .unwrap();
        assert_eq!(
            (
                account.provided().map(|provided| provided.provider_id()),
                account.kind_id()
            ),
            (Some("api_gateway_accounts"), "api-gateway")
        );
    }

    #[test]
    fn an_api_gateway_account_is_given_its_key_as_its_by_standard_table_says() {
        let root = tempfile::tempdir().unwrap();
        let loadouts = gateway_pool(
            "claude",
            false,
            r#"
[pool.gw.account.plain]
kind = "api-gateway"
[pool.gw.account.plain.settings]
base_url = "http://127.0.0.1:1"
standards = ["anthropic-api"]
api_key = { secret = "gw-plain" }

[pool.gw.account.moved]
kind = "api-gateway"
[pool.gw.account.moved.settings]
base_url = "http://127.0.0.1:1"
standards = ["anthropic-api", "openai-api"]
api_key = { secret = "gw-moved" }
[pool.gw.account.moved.settings.by_standard.anthropic-api]
base_url = "http://127.0.0.1:2/anthropic"
credential = "auth_token"
"#,
        );
        let (state, _now, _logins) = pooled_state(root.path(), "", "", &loadouts);
        let plain = handed_over(&state, "plain").expect("a key");
        assert_eq!(plain["ANTHROPIC_API_KEY"], "fake-gw-plain-0451");
        assert_eq!(plain["ANTHROPIC_BASE_URL"], "http://127.0.0.1:1");
        assert!(!plain.contains_key("ANTHROPIC_AUTH_TOKEN"), "{plain:?}");
        let moved = handed_over(&state, "moved").expect("a bearer token at another address");
        assert_eq!(moved["ANTHROPIC_AUTH_TOKEN"], "fake-gw-moved-0451");
        assert_eq!(
            moved["ANTHROPIC_BASE_URL"], "http://127.0.0.1:2/anthropic",
            "the address the kind names for the standard"
        );
        assert!(!moved.contains_key("ANTHROPIC_API_KEY"), "{moved:?}");
    }

    /// A gateway's key is an API key: a record that names a harness's own login among its standards (which the
    /// gateway provider lets through) is refused when a Run claims it, and no credential key it names is honoured there.
    #[test]
    fn a_gateway_account_is_refused_where_the_harness_would_take_it_as_its_own_login() {
        let root = tempfile::tempdir().unwrap();
        let loadouts = gateway_pool(
            "claude",
            false,
            r#"
[pool.gw.account.login]
kind = "api-gateway"
[pool.gw.account.login.settings]
base_url = "http://127.0.0.1:1"
standards = ["claude-code"]
api_key = { secret = "gw-login" }
[pool.gw.account.login.settings.by_standard.claude-code]
credential = "auth_token"
"#,
        );
        let (state, _now, logins) = pooled_state(root.path(), "", "", &loadouts);
        let refused = handed_over(&state, "login").expect_err("a login is no gateway's to fill");
        assert!(refused.contains("claude-code"), "{refused}");
        assert!(!refused.contains("fake-gw-login"), "{refused}");
        assert!(logins.lock().unwrap().homes.is_empty());
    }

    #[test]
    fn a_provided_account_is_refused_in_a_codex_pool_naming_both_standard_lists() {
        let root = tempfile::tempdir().unwrap();
        let loadouts = gateway_pool("codex", false, GATEWAY_ONE);
        let (state, _now, logins) = pooled_state(root.path(), "", "", &loadouts);
        let refused = handed_over(&state, "one").expect_err("codex takes no anthropic-api");
        assert!(
            refused.contains("anthropic-api")
                && refused.contains("openai-api")
                && refused.contains("codex"),
            "{refused}"
        );
        assert!(!refused.contains("fake-gw-key"), "{refused}");
        assert!(logins.lock().unwrap().homes.is_empty());
    }

    #[test]
    fn a_provided_accounts_usage_is_read_through_its_provider_with_its_credential_and_settings() {
        let root = tempfile::tempdir().unwrap();
        let loadouts = gateway_pool("claude", false, GATEWAY_ONE);
        let (state, _now, _logins) = pooled_state(root.path(), "", "", &loadouts);
        let (catalog, broker) = super::super::super::credentials::listing_broker(&state).unwrap();
        let pool = catalog.pool("gw").unwrap();
        let report = super::super::super::provided::usage(
            &state,
            &broker,
            pool,
            pool.get("one").unwrap(),
            "usage-gw",
            None,
        )
        .expect("the provider answered");
        assert!(report.supported, "{report:?}");
        assert!(
            report
                .buckets
                .iter()
                .any(|bucket| bucket.id == "from-the-provider")
        );
        assert!(
            !format!("{report:?}").contains("fake-gw-key"),
            "no credential in the report"
        );
        let asked = account_testing::asked_of("gw/one");
        assert_eq!(asked.len(), 1, "{asked:?}");
        assert_eq!(asked[0].credentials["api_key"], "fake-gw-key-0451");
        assert_eq!(asked[0].base_url.as_deref(), Some("http://127.0.0.1:1"));
        assert_eq!(
            asked[0].settings,
            ["base_url"],
            "the credential is no setting of the grant"
        );
        assert_eq!(asked[0].provides, ["anthropic-api"]);
    }

    #[test]
    fn a_kind_with_no_default_address_is_not_read_for_an_account_that_names_none() {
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
        let (catalog, broker) = super::super::super::credentials::listing_broker(&state).unwrap();
        let pool = catalog.pool("gw").unwrap();
        let report = super::super::super::provided::usage(
            &state,
            &broker,
            pool,
            pool.get("bare").unwrap(),
            "usage-gw",
            None,
        )
        .expect("said so");
        assert!(!report.supported);
        assert!(
            report
                .unsupported_because
                .as_deref()
                .is_some_and(|why| why.contains("no endpoint") && why.contains("base_url")),
            "{report:?}"
        );
        assert!(
            account_testing::asked_of("gw/bare").is_empty(),
            "nothing was sent to the provider, so no credential left the Station"
        );
    }

    #[test]
    fn a_setting_the_kind_does_not_have_is_refused_naming_the_provider_and_the_key() {
        let root = tempfile::tempdir().unwrap();
        let loadouts = gateway_pool(
            "claude",
            false,
            r#"
[pool.gw.account.odd]
provider = "test_gateway_accounts"
kind = "test-gateway"
secret = "gw-odd"
[pool.gw.account.odd.settings]
nope = 1
"#,
        );
        let (state, _now, _logins) = pooled_state(root.path(), "", "", &loadouts);
        let refused = handed_over(&state, "odd").expect_err("an unknown setting");
        assert!(
            refused.contains("test_gateway_accounts") && refused.contains("\"nope\""),
            "{refused}"
        );
    }

    const GATEWAY_INLINE: &str = r#"
[pool.gw.account.inline]
provider = "test_gateway_accounts"
kind = "test-gateway"
[pool.gw.account.inline.settings]
base_url = "http://127.0.0.1:1"
api_key = "sk-inline-canary-7"
"#;

    #[test]
    fn a_credential_written_in_the_record_is_refused_unless_the_pool_allows_it_and_is_then_listed()
    {
        let root = tempfile::tempdir().unwrap();
        let strict = gateway_pool("claude", false, GATEWAY_INLINE);
        let (state, _now, _logins) = pooled_state(root.path(), "", "", &strict);
        let refused = handed_over(&state, "inline").expect_err("not allowed");
        assert!(
            refused.contains("\"api_key\"") && refused.contains("allow_inline_credentials"),
            "{refused}"
        );
        assert!(!refused.contains("sk-inline-canary-7"), "{refused}");

        let root = tempfile::tempdir().unwrap();
        let loose = gateway_pool("claude", true, GATEWAY_INLINE);
        let (state, _now, _logins) = pooled_state(root.path(), "", "", &loose);
        let environment = handed_over(&state, "inline").expect("the pool allows it");
        assert_eq!(environment["ANTHROPIC_API_KEY"], "sk-inline-canary-7");
        let pools: Vec<&AccountPool> = state
            .station
            .credentials
            .catalog()
            .unwrap()
            .pools()
            .collect();
        let policy = crate::directorates::m::policies::EffectivePolicy::shipped_default();
        let mut facts = crate::directorates::m::policies::StationFacts::default();
        facts.pools =
            crate::directorates::m::policies::facts::PoolFacts::of_pools(pools.iter().copied());
        facts.pools.inline_credentials = super::super::super::provided::inline_credential_facts(
            &state.plugins,
            state.station.credentials.catalog(),
        );
        let findings = policy.judge_facts(&facts).unwrap();
        assert!(
            findings.iter().any(|f| f.key == "pools.inline_credentials"),
            "{findings:?}"
        );
        let pool_findings = policy.judge_pool(pools[0], None).unwrap();
        assert!(
            pool_findings
                .iter()
                .any(|f| f.key == "allow_inline_credentials"),
            "the record alone shows the setting: {pool_findings:?}"
        );
        let (_, view_notices) =
            super::super::super::provided::view(&state, pools[0].get("inline").unwrap())
                .expect("the provider is loaded");
        assert_eq!(view_notices, ["the key is sent to the address named here"]);
        let (settings, _) =
            super::super::super::provided::view(&state, pools[0].get("inline").unwrap())
                .expect("the provider is loaded");
        assert!(
            settings.get("api_key").is_none() && settings.get_str("base_url").is_some(),
            "the view holds no credential, whatever the record holds"
        );
    }

    /// A setting its kind declares by a reference that leads nowhere is no credential: a pool that allows none written in
    /// the record takes it and its provider is given it as a setting. The view hides it, and a finding says why.
    #[test]
    fn a_setting_whose_declaration_leads_nowhere_reaches_the_accounts_provider_and_is_shown_nowhere()
     {
        let root = tempfile::tempdir().unwrap();
        let loadouts = gateway_pool(
            "claude",
            false,
            r#"
[pool.gw.account.lost]
provider = "test_gateway_accounts"
kind = "test-gateway"
secret = "gw-lost"
[pool.gw.account.lost.settings]
base_url = "http://127.0.0.1:1"
lost = "planted-lost-0451"
"#,
        );
        let (state, _now, _logins) = pooled_state(root.path(), "", "", &loadouts);
        handed_over(&state, "lost").expect("it is a setting like any other");
        let (catalog, broker) = super::super::super::credentials::listing_broker(&state).unwrap();
        let pool = catalog.pool("gw").unwrap();
        let account = pool.get("lost").unwrap();
        super::super::super::provided::usage(&state, &broker, pool, account, "usage-lost", None)
            .expect("the provider answers");
        let asked = account_testing::asked_of("gw/lost");
        assert_eq!(asked[0].lost.as_deref(), Some("planted-lost-0451"));
        assert!(!asked[0].credentials.contains_key("lost"));

        let (settings, _) = super::super::super::provided::view(&state, account).unwrap();
        assert_eq!(settings.get_str("lost"), Some("<redacted>"));
        assert_eq!(settings.get_str("base_url"), Some("http://127.0.0.1:1"));
        let said = super::super::super::provided::inline_credential_facts(
            &state.plugins,
            state.station.credentials.catalog(),
        );
        let [said] = &said[..] else {
            panic!("{said:?}");
        };
        assert!(
            said.starts_with("gw.lost.lost (") && said.contains("leads nowhere"),
            "{said}"
        );
    }

    #[test]
    fn an_http_address_beyond_this_machine_is_a_finding_of_the_default_policy() {
        let root = tempfile::tempdir().unwrap();
        let loadouts = gateway_pool(
            "claude",
            false,
            r#"
[pool.gw.account.far]
provider = "test_gateway_accounts"
kind = "test-gateway"
secret = "gw-far"
[pool.gw.account.far.settings]
base_url = "http://gateway.example/v1"
"#,
        );
        let (state, _now, _logins) = pooled_state(root.path(), "", "", &loadouts);
        let environment = handed_over(&state, "far").expect("accepted");
        assert_eq!(
            environment["ANTHROPIC_BASE_URL"],
            "http://gateway.example/v1"
        );
        let pools: Vec<&AccountPool> = state
            .station
            .credentials
            .catalog()
            .unwrap()
            .pools()
            .collect();
        let mut facts = crate::directorates::m::policies::StationFacts::default();
        facts.pools =
            crate::directorates::m::policies::facts::PoolFacts::of_pools(pools.iter().copied());
        facts.pools.inline_credentials = super::super::super::provided::inline_credential_facts(
            &state.plugins,
            state.station.credentials.catalog(),
        );
        let findings = crate::directorates::m::policies::EffectivePolicy::shipped_default()
            .judge_facts(&facts)
            .unwrap();
        assert!(
            findings
                .iter()
                .any(|f| f.key == "pools.plain_http_beyond_loopback"),
            "{findings:?}"
        );
    }

    #[test]
    fn an_openai_key_on_a_codex_pool_is_logged_in_to_a_home_as_before() {
        let root = tempfile::tempdir().unwrap();
        let loadouts = gateway_pool(
            "codex",
            false,
            r#"
[pool.gw.account.carol]
kind = "openai-api-key"
secret = "codex-key"
"#,
        );
        let (state, _now, logins) = pooled_state(root.path(), "", "", &loadouts);
        let environment = handed_over(&state, "carol").expect("codex takes openai-api");
        let homes = logins.lock().unwrap().homes.clone();
        assert_eq!(homes.len(), 1, "logged in once");
        assert_eq!(
            environment["CODEX_HOME"],
            homes[0].to_string_lossy(),
            "Codex runs on the home its key was saved to"
        );
        assert_eq!(
            fs::read_to_string(homes[0].join("login")).unwrap(),
            "fake-codex-key-0451"
        );
        assert!(
            !environment
                .values()
                .any(|value| value.contains("fake-codex-key")),
            "the key is in no variable"
        );
        let (catalog, _) = super::super::super::credentials::listing_broker(&state).unwrap();
        let pool = catalog.pool("gw").unwrap();
        assert!(
            !carries(&state, pool, pool.get("carol").unwrap()),
            "a login saved to a home keeps its history there"
        );
        let _ = GATEWAY;
    }

    #[test]
    fn an_anthropic_key_on_a_claude_pool_gets_its_variable_from_the_lease() {
        let root = tempfile::tempdir().unwrap();
        let loadouts = gateway_pool(
            "claude",
            false,
            r#"
[pool.gw.account.k]
kind = "anthropic-api-key"
secret = "team-key"
"#,
        );
        let (state, _now, _logins) = pooled_state(root.path(), "", "", &loadouts);
        let environment = handed_over(&state, "k").expect("claude takes anthropic-api");
        assert_eq!(environment["ANTHROPIC_API_KEY"], "fake-team-key-0451");
    }

    #[test]
    fn an_anthropic_key_is_read_by_coqui_acp_anthropic_at_the_address_its_account_names() {
        let (address, seen) = account_testing::loopback();
        let root = tempfile::tempdir().unwrap();
        let loadouts = gateway_pool(
            "claude",
            false,
            &format!(
                "[pool.gw.account.k]\nkind = \"anthropic-api-key\"\nsecret = \"team-key\"\n\
                 [pool.gw.account.k.settings]\nbase_url = \"{address}\"\n"
            ),
        );
        let (state, _now, _logins) = pooled_state(root.path(), "", "", &loadouts);
        let (catalog, broker) = super::super::super::credentials::listing_broker(&state).unwrap();
        let pool = catalog.pool("gw").unwrap();
        let report = super::super::super::provided::usage(
            &state,
            &broker,
            pool,
            pool.get("k").unwrap(),
            "usage-gw",
            None,
        )
        .expect("the vendor's provider answered");
        assert!(report.supported && !report.buckets.is_empty(), "{report:?}");
        assert_eq!(report.account.as_deref(), Some("gw/k"));
        assert!(
            !format!("{report:?}").contains("fake-team-key"),
            "no credential in the report"
        );
        let requests = seen.lock().unwrap().join("\n").to_lowercase();
        assert!(
            requests.contains("x-api-key: fake-team-key-0451"),
            "{requests}"
        );
    }

    #[test]
    fn an_openai_key_is_read_and_listed_by_coqui_acp_openai_at_the_address_its_account_names() {
        use coqui_acp_api::{AccountKeeper as _, AccountModelsQuery, ProcessSpawner as _};
        let (address, seen) = account_testing::loopback();
        let root = tempfile::tempdir().unwrap();
        let loadouts = gateway_pool(
            "codex",
            false,
            &format!(
                "[pool.gw.account.c]\nkind = \"openai-api-key\"\nsecret = \"codex-key\"\n\
                 [pool.gw.account.c.settings]\nbase_url = \"{address}\"\n"
            ),
        );
        let (state, _now, _logins) = pooled_state(root.path(), "", "", &loadouts);
        let (catalog, broker) = super::super::super::credentials::listing_broker(&state).unwrap();
        let pool = catalog.pool("gw").unwrap();
        let account = pool.get("c").unwrap();
        let report =
            super::super::super::provided::usage(&state, &broker, pool, account, "usage-gw", None)
                .expect("the vendor's provider answered");
        assert!(report.supported && !report.buckets.is_empty(), "{report:?}");
        // The models of the same account, asked of the same provider with the same grant.
        let resolved = super::super::super::provided::resolve(&state, pool, account).unwrap();
        let grant = coqui_acp_api::AccountGrant::new("gw/c", "openai-api-key")
            .provides(resolved.provides.clone())
            .settings(resolved.settings.value().clone())
            .credentials(
                [("api_key", "key-canary-5521")]
                    .into_iter()
                    .collect::<coqui_acp_api::Credentials>(),
            );
        let models = resolved
            .provider
            .models(
                AccountModelsQuery::new(grant),
                coqui_acp_harness::LocalSpawner::new().into_object(),
                crate::directorates::q::harness_accounts::NoKeeper.into_object(),
                ai6_api::account::NoAccountHost::object(ai6_api::account::AccountHostContext::new(
                    "test",
                )),
            )
            .expect("listed");
        assert!(models.known, "{models:?}");
        assert!(models.models.iter().any(|model| model.id == "model-one"));
        let requests = seen.lock().unwrap().join("\n").to_lowercase();
        assert!(
            requests.contains("authorization: bearer fake-codex-key-0451")
                && requests.contains("authorization: bearer key-canary-5521"),
            "{requests}"
        );
    }
}
