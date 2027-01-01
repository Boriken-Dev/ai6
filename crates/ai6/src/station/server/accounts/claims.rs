//! Claiming an account for a Run, handing it over and the homes it works in.

use super::*;
use crate::directorates::registry::ledgers::charge_run_key;

/// Claims the account of a route with no pool for `holder`'s Run: it hands over nothing, and
/// the claim fails when the route's limit stands, so a limit one Station saw holds on every one.
pub(in super::super) fn claim_implicit(
    state: &DaemonState,
    pool: &AccountPool,
    holder: Holder<'_>,
) -> Result<(), String> {
    let now = state.clock.now() as f64;
    let desk = &state.station.credentials.accounts;
    lock(&desk.pending).insert(holder.id.to_owned());
    let request =
        claim_request(state, pool, holder.id).operation(holder.operation.map(str::to_owned));
    let claimed = state.intake.claim_account(&request, now);
    lock(&desk.pending).remove(holder.id);
    let chosen = claimed
        .map_err(|error| format!("route's account could not be claimed: {error}"))?
        .ok_or("the route's limit has not reset")?;
    lock(&desk.held).insert(
        holder.id.to_owned(),
        Held {
            account: chosen,
            operation: holder.operation.map(str::to_owned),
            carries_run: false,
        },
    );
    Ok(())
}

/// Claims an account for `mission`'s Run and puts its credential in `environment`,
/// after removing every other credential variable, so the harness sees exactly one account.
/// Returns the lease to revoke with the Run's, if the credential is a secret.
///
/// An Agent no pool serves gets nothing here ([`super::super::moved_requests::check_unpooled`] is
/// asked before). A pool that may not be used, or no account
/// with room, fails the start with the reason. A Run that continues a Run
/// keeps its account when that Run cannot move (Codex, `config-dir`), and moves only to
/// an account of a kind that carries it.
///
/// The harness's own login or token is not handed over beside `unreviewed`, variables that say where requests go and
/// that nobody with the right to the secrets has saved.
#[allow(clippy::too_many_arguments)]
pub(in super::super) fn issue(
    state: &DaemonState,
    catalog: &LoadoutCatalog,
    broker: &SecretBroker,
    holder: Holder<'_>,
    (agent, unreviewed): (&Agent, &[String]),
    site: Site,
    environment: &mut BTreeMap<String, String>,
) -> Result<Option<SecretLease>, String> {
    let agent_id = agent.id.as_str();
    let pools = match pools_for(state, catalog, holder.operation, agent) {
        PoolChoice::Unpooled => return Ok(None),
        PoolChoice::Refused(reason) => return Err(format!("Agent {agent_id:?}: {reason}")),
        PoolChoice::Pools(pools) => pools,
    };
    for variable in
        credential_variables(state, catalog, holder.operation, agent).unwrap_or_default()
    {
        environment.remove(&variable);
    }
    // A home the Station made for another account holds that account's login.
    if let Ok(homes) = state.station.credentials.accounts.homes() {
        environment.retain(|name, value| {
            !(matches!(name.as_str(), "HOME" | "USERPROFILE" | "CODEX_HOME")
                && Path::new(value).starts_with(&homes))
        });
    }
    // The claim picks on what each account's quota says: read the ones that may be picked.
    super::super::usage_reads::before_claim(state, &pools);
    let mission_id = holder.id;
    let desk = &state.station.credentials.accounts;
    // A check-in during a slow hand-over (a Codex login) renews this claim too.
    lock(&desk.pending).insert(mission_id.to_owned());
    let issued = claim_and_hand_over(
        state,
        broker,
        catalog,
        &pools,
        holder,
        (agent_id, unreviewed),
        site,
        environment,
    );
    lock(&desk.pending).remove(mission_id);
    if issued.is_err()
        && let Err(release) = state.intake.release_account(&state.station_id, mission_id)
    {
        tracing::info!("account claim of Mission {mission_id:?} not released: {release}");
    }
    issued
}

#[allow(clippy::too_many_arguments)]
fn claim_and_hand_over(
    state: &DaemonState,
    broker: &SecretBroker,
    catalog: &LoadoutCatalog,
    pools: &[&AccountPool],
    holder: Holder<'_>,
    (agent_id, unreviewed): (&str, &[String]),
    site: Site,
    environment: &mut BTreeMap<String, String>,
) -> Result<Option<SecretLease>, String> {
    let mission_id = holder.id;
    let now = state.clock.now() as f64;
    let ran_on = state
        .intake
        .latest_run(mission_id)
        .ok()
        .flatten()
        .and_then(|record| record.account);
    // A charge or a conversation has no Run record. One that cannot move is started again
    // rather than waited for.
    let earlier = ran_on.clone().or_else(|| {
        session(state, mission_id)
            .map(|left| left.account)
            .filter(|left| carries_of(state, catalog, left) == Some(true))
    });
    let (pool, chosen) = claim(state, catalog, pools, holder, earlier.as_ref(), site, now)?;
    let account = pool
        .get(&chosen.account)
        .ok_or("the claimed account is not configured")?;
    if !unreviewed.is_empty() && is_own_login(state, pool, account) {
        super::super::moved_requests::check(
            agent_id,
            &format!("the login of account {chosen}"),
            unreviewed,
        )?;
    }
    let lease = hand_over(state, broker, pool, account, mission_id, site, environment)?;
    if let Some((_, notices)) = super::super::provided::view(state, account) {
        // What using the kind brings with it, as its provider says it.
        for notice in notices {
            tracing::info!("account {}/{}: {notice}", pool.id(), account.name());
        }
    }
    lock(&state.station.credentials.accounts.held).insert(
        mission_id.to_owned(),
        Held {
            account: chosen.clone(),
            operation: holder.operation.map(str::to_owned),
            carries_run: carries(state, pool, account),
        },
    );
    if let Some(operation) = holder.operation {
        record(
            state,
            TimelineEvent::new(TIMELINE_KIND, "claimed", operation, now)
                .mission(mission_id)
                .actor(agent_id)
                .detail(TimelineDetailKey::Account, chosen.to_string())
                .detail(TimelineDetailKey::Kind, account.kind_id()),
        );
    }
    // A new run on another account; a session that goes on says so once it is there ([`follow`]).
    if !site.resuming
        && let Some(from) = ran_on.filter(|from| *from != chosen)
    {
        record_move(state, holder, &from, &chosen);
    }
    Ok(lease)
}

/// Puts a move from one account to another on the timeline, and answers it in one line.
fn record_move(
    state: &DaemonState,
    holder: Holder<'_>,
    from: &AccountRef,
    to: &AccountRef,
) -> String {
    let AccountBook { now, accounts } = book(state);
    let why = match accounts.iter().find(|account| account.account == *from) {
        Some(account) if account.sign_in_needed.is_some() => "it needs a new sign-in",
        Some(account) if account.out_until(now).is_some() => "it is at its limit",
        _ => "it was not free for this Run",
    };
    if let Some(operation) = holder.operation {
        record(
            state,
            TimelineEvent::new(TIMELINE_KIND, "moved", operation, now)
                .mission(holder.id)
                .detail(TimelineDetailKey::From, from.to_string())
                .detail(TimelineDetailKey::To, to.to_string())
                .detail(TimelineDetailKey::Reason, why),
        );
    }
    format!("moved from account {from} to {to}: {why}")
}

/// Says on the timeline why a Run's session stays behind and a new run takes its place.
pub(in super::super) fn note_not_moved(state: &DaemonState, holder: Holder<'_>, why: &str) {
    if let Some(operation) = holder.operation {
        let now = state.clock.now() as f64;
        record(
            state,
            TimelineEvent::new(TIMELINE_KIND, "not_moved", operation, now)
                .mission(holder.id)
                .detail(TimelineDetailKey::Reason, why)
                .detail(TimelineDetailKey::Next, "new run"),
        );
    }
}

/// Whether the account named `pool/account` takes no work now: at its limit, or waiting for a
/// sign-in.
pub(in super::super) fn is_out(state: &DaemonState, account: &str) -> bool {
    let AccountBook { now, accounts } = book(state);
    accounts
        .iter()
        .find(|state| state.account.to_string() == account)
        .is_some_and(|state| state.sign_in_needed.is_some() || state.out_until(now).is_some())
}

/// Where the harness of `handler`, given `environment`, keeps its session, for a harness with a
/// record the Station can take along. On the Station's own host, its default is under the home
/// of the Station's user.
pub(in super::super) fn history_directory(
    state: &DaemonState,
    handler: &str,
    environment: &BTreeMap<String, String>,
    on_station: bool,
) -> Option<String> {
    let harness = harness_accounts::Harness::named(handler)?;
    let home = on_station
        .then(|| state.station.credentials.accounts.ambient_home())
        .flatten();
    history::directory(harness, environment, home.as_deref())
}

/// A session to go on with, as it was left.
pub(in super::super) struct Left<'a> {
    /// The account it ran on.
    pub(in super::super) account: Option<&'a AccountRef>,
    /// Where its harness kept it, when the Station recorded that.
    pub(in super::super) history: Option<&'a str>,
    pub(in super::super) working_directory: &'a str,
    /// The harness's own id of the session.
    pub(in super::super) id: &'a str,
}

/// Takes the session `left` to the account `holder` now holds, when that is another one: its
/// record goes where that account's harness reads it, and the move goes on the timeline. Answers
/// the move in one line.
///
/// # Errors
///
/// Why the session cannot go on there, so that a new one is started.
pub(in super::super) fn follow(
    state: &DaemonState,
    holder: Holder<'_>,
    handler: &str,
    left: &Left<'_>,
    environment: &BTreeMap<String, String>,
    host: history::Host<'_>,
) -> Result<Option<String>, String> {
    let Some(to) = held(state, holder.id) else {
        return Ok(None);
    };
    if left.account == Some(&to) {
        return Ok(None);
    }
    if let Some(harness) = harness_accounts::Harness::named(handler) {
        let on_station = matches!(host, history::Host::Station);
        let from = left
            .history
            .map(str::to_owned)
            .or_else(|| {
                let account = left.account?;
                let catalog = state.station.credentials.catalog()?;
                let configured = catalog.pool(&account.pool)?.get(&account.account)?;
                (configured.kind() == AccountKind::ConfigDir)
                    .then(|| configured.login_dir())
                    .flatten()
                    .map(|directory| directory.display().to_string())
            })
            .or_else(|| history_directory(state, handler, &BTreeMap::new(), on_station));
        let into = history_directory(state, handler, environment, on_station);
        history::carry(
            host,
            harness,
            (from.as_deref(), into.as_deref()),
            left.working_directory,
            left.id,
        )
        .map_err(|why| {
            let from = left
                .account
                .map_or_else(|| "its own login".to_owned(), ToString::to_string);
            format!("the session on {from} did not move to account {to}: {why}")
        })?;
    }
    Ok(left
        .account
        .map(|from| record_move(state, holder, from, &to)))
}

/// Notes the session the harness of a charge or a conversation now runs, once its environment is
/// complete: its account and where its harness keeps it.
pub(in super::super) fn note_session(
    state: &DaemonState,
    holder: &str,
    history: Option<String>,
    route: Option<crate::directorates::m::roster::RouteRef>,
) {
    if let Some(account) = held(state, holder) {
        lock(&state.station.credentials.accounts.sessions).insert(
            holder.to_owned(),
            Session {
                account,
                history,
                route,
                spent: false,
            },
        );
    }
}

/// The session [`note_session`] last noted for `holder`.
pub(in super::super) fn session(state: &DaemonState, holder: &str) -> Option<Session> {
    lock(&state.station.credentials.accounts.sessions)
        .get(holder)
        .cloned()
}

/// Says the account of `holder`'s session reached its limit or needs a sign-in.
pub(super) fn session_spent(state: &DaemonState, holder: &str) {
    if let Some(session) = lock(&state.station.credentials.accounts.sessions).get_mut(holder) {
        session.spent = true;
    }
}

/// Lets go of the session of a charge that is closed, so its homes may be removed.
pub(in super::super) fn forget_session(state: &DaemonState, holder: &str) {
    lock(&state.station.credentials.accounts.sessions).remove(holder);
}

/// Whether an account of the pools `agent`, on the route it works on, draws from has room now.
pub(in super::super) fn room_for(
    state: &DaemonState,
    operation: Option<&str>,
    agent: &Agent,
) -> bool {
    let Some(catalog) = state.station.credentials.catalog() else {
        return false;
    };
    let PoolChoice::Pools(pools) = pools_for(state, catalog, operation, agent) else {
        return false;
    };
    let AccountBook { now, accounts } = book(state);
    let unknown_use = state.station.limits().accounts.unknown_use_permille;
    has_room(
        &pools,
        &accounts,
        (now, unknown_use),
        &state.station_id,
        |_, _| true,
    )
}

/// Whether `account` holds the harness's own login or token, which goes wherever the Run's environment says, and not a
/// key for an address the account names.
fn is_own_login(state: &DaemonState, pool: &AccountPool, account: &Account) -> bool {
    account.kind() != AccountKind::Provided
        || super::super::provided::resolve(state, pool, account)
            .and_then(|resolved| resolved.applying(pool.handler()))
            .is_ok_and(|applying| !harness_accounts::is_api_standard(applying.standard()))
}

/// Whether a Run can move away from the account `earlier` names, when it is still configured, whichever route it
/// was claimed for.
pub(super) fn carries_of(
    state: &DaemonState,
    catalog: &LoadoutCatalog,
    earlier: &AccountRef,
) -> Option<bool> {
    let pool = catalog.pool(&earlier.pool)?;
    let account = pool.get(&earlier.account)?;
    Some(carries(state, pool, account))
}

/// Claims the first account with room, pool by pool, preferring the account the Mission's
/// last Run used. A resumed Run stays on its account while that has room; one whose harness
/// keeps no record the Station can take along stays on it whatever its room.
fn claim<'a>(
    state: &DaemonState,
    catalog: &LoadoutCatalog,
    pools: &[&'a AccountPool],
    holder: Holder<'_>,
    earlier: Option<&AccountRef>,
    site: Site,
    now: f64,
) -> Result<(&'a AccountPool, AccountRef), String> {
    let request = |pool: &AccountPool| {
        claim_request(state, pool, holder.id).operation(holder.operation.map(str::to_owned))
    };
    let failed = |pool: &AccountPool, error: std::io::Error| {
        format!("pool {:?} could not be claimed from: {error}", pool.id())
    };
    let earlier_carries = earlier.and_then(|earlier| carries_of(state, catalog, earlier));
    if site.resuming
        && let (Some(earlier), Some(false)) = (earlier, earlier_carries)
        && let Some(pool) = pools.iter().find(|pool| pool.id() == earlier.pool)
    {
        let only = request(pool).only(&earlier.account);
        return match state.intake.claim_account(&only, now) {
            Ok(Some(chosen)) => Ok((pool, chosen)),
            Ok(None) => Err(format!(
                "the Mission's Run lives with account {earlier}, which has no \
                 room now"
            )),
            Err(error) => Err(failed(pool, error)),
        };
    }
    let carried = site.resuming && earlier_carries == Some(true);
    // A Run stays on its account while that has room, whichever of its pools holds it.
    if carried
        && let Some(earlier) = earlier
        && let Some(pool) = pools.iter().find(|pool| pool.id() == earlier.pool)
    {
        let only = request(pool).only(&earlier.account);
        if let Some(chosen) = state
            .intake
            .claim_account(&only, now)
            .map_err(|error| failed(pool, error))?
        {
            return Ok((pool, chosen));
        }
    }
    for pool in pools {
        let mut wanted = request(pool);
        if carried {
            for account in pool.accounts() {
                if !carries(state, pool, account)
                    || (!site.on_station && station_bound(state, pool, account))
                {
                    wanted = wanted.excluding(account.name());
                }
            }
        }
        if wanted.candidates().is_empty() {
            continue;
        }
        if let Some(earlier) = earlier.filter(|earlier| earlier.pool == pool.id()) {
            wanted = wanted.prefer(&earlier.account);
        }
        match state.intake.claim_account(&wanted, now) {
            Ok(Some(chosen)) => return Ok((pool, chosen)),
            Ok(None) => continue,
            Err(error) => return Err(failed(pool, error)),
        }
    }
    let AccountBook { now, accounts } = book(state);
    Err(no_room(pools, &accounts, now))
}

/// Puts `account`'s credential where the harness reads it.
pub(in super::super) fn hand_over(
    state: &DaemonState,
    broker: &SecretBroker,
    pool: &AccountPool,
    account: &Account,
    mission_id: &str,
    site: Site,
    environment: &mut BTreeMap<String, String>,
) -> Result<Option<SecretLease>, String> {
    if account.kind() == AccountKind::HarnessLogin {
        if account.keeps_login_files() {
            super::super::logins::hand_over(state, pool, account, mission_id, site, environment)?;
        }
        return Ok(None);
    }
    if account.kind() == AccountKind::Provided {
        return super::super::provided::hand_over(
            state,
            broker,
            pool,
            account,
            mission_id,
            site,
            environment,
        );
    }
    let name = format!("{}/{}", pool.id(), account.name());
    let variable = account
        .variable(pool.handler())
        .ok_or_else(|| format!("account {name} has no variable for its credential"))?;
    // An account that names its own variable is set by AI6 alone: its harness's account provider
    // knows nothing of it.
    let provided = account.variable_override().is_none();
    if account.kind() == AccountKind::ConfigDir {
        let dir = account
            .login_dir()
            .ok_or_else(|| format!("account {name} has no directory"))?;
        if provided && harness_accounts::Harness::named(pool.handler()).is_some() {
            harness_accounts::apply_directory(
                pool.handler(),
                pool.id(),
                account.name(),
                dir,
                environment,
            )
            .map_err(|error| format!("account {name}: {error}"))?;
        } else {
            environment.insert(variable, dir.display().to_string());
        }
        return Ok(None);
    }
    let logs_in = harness_accounts::logs_in_to_a_home(account.kind());
    if logs_in && !site.on_station {
        return Err(format!(
            "account {name} is logged in to a CODEX_HOME on the Station, so its harness must \
             run on the Station's own host"
        ));
    }
    let loadout = Loadout::for_account(pool, account)
        .ok_or_else(|| format!("account {name} reads no secret"))?;
    let secret = loadout.secret_names()[0].clone();
    let request = SecretLeaseRequest::with_ttl(
        state.station_id.clone(),
        mission_id,
        state.station.limits().secrets.lease_ttl.0,
    )
    .map_err(|error| error.to_string())?;
    let lease = broker
        .lease(&loadout, request)
        .map_err(|error| format!("account {name}'s credential could not be leased: {error}"))?;
    let handed = if logs_in {
        home_for(state, mission_id, pool, account).and_then(|home| {
            let login = state
                .station
                .credentials
                .accounts
                .login(state.station.limits().accounts.login_timeout.0);
            let grant = harness_accounts::grant_of(
                format!("{}/{}", pool.id(), account.name()),
                account.kind(),
            );
            lease
                .expose(&secret, |value| {
                    login.login(pool, account, &grant, None, &home, value)
                })
                .map_err(|error| error.to_string())?
                .map_err(|error| format!("account {name} was not logged in: {error}"))?;
            if provided {
                // The kind belongs to Codex whatever the pool's handler is called.
                let owner: &str = harness_accounts::owner(account.kind())
                    .map(harness_accounts::Harness::handler)
                    .unwrap_or(pool.handler());
                harness_accounts::apply_directory(
                    owner,
                    pool.id(),
                    account.name(),
                    &home,
                    environment,
                )
                .map_err(|error| format!("account {name}: {error}"))
            } else {
                environment.insert(variable, home.display().to_string());
                Ok(())
            }
        })
    } else if provided {
        lease
            .expose(&secret, |value| {
                harness_accounts::apply_secret(
                    pool.id(),
                    account.name(),
                    account.kind(),
                    value,
                    environment,
                )
            })
            .map_err(|error| error.to_string())
            .and_then(|applied| applied.map_err(|error| format!("account {name}: {error}")))
    } else {
        lease
            .expose(&secret, |value| {
                environment.insert(variable, value.to_owned());
            })
            .map_err(|error| error.to_string())
    };
    match handed {
        Ok(()) => Ok(Some(lease)),
        Err(error) => {
            let _ = lease.revoke();
            Err(error)
        }
    }
}

/// The Mission's `CODEX_HOME` for `account`, made private to the Station's user, with a
/// configuration that keeps the login in the home rather than the OS keyring, where every
/// account would share one entry.
pub(in super::super) fn home_for(
    state: &DaemonState,
    mission_id: &str,
    pool: &AccountPool,
    account: &Account,
) -> Result<PathBuf, String> {
    let home = state
        .station
        .credentials
        .accounts
        .private_home(mission_id, pool, account)
        .map_err(|error| format!("CODEX_HOME could not be made: {error}"))?;
    fs::write(home.join("config.toml"), CODEX_CONFIG)
        .map_err(|error| format!("CODEX_HOME {} could not be made: {error}", home.display()))?;
    Ok(home)
}

/// Whether a route of `handler` names a secret that sets one of the variables Codex's API key is held in.
pub(in super::super) fn route_holds_codex_key(
    handler: &str,
    variables: impl IntoIterator<Item = String>,
) -> bool {
    harness_accounts::Harness::named(handler) == Some(harness_accounts::Harness::Codex)
        && variables.into_iter().any(|variable| {
            harness_accounts::CODEX_KEY_VARIABLES
                .iter()
                .any(|key| *key == variable)
        })
}

/// Gives the OpenAI key a routed Codex Agent holds (the route's secret, in `OPENAI_API_KEY` or `CODEX_API_KEY`) a
/// `CODEX_HOME` of its own: Codex reads no key from its environment, so a key left there is ignored and Codex runs
/// on the login of the Station's user (`~/.codex`) and sends its requests to OpenAI. The home holds only this key, with
/// the route's `OPENAI_BASE_URL` as its `openai_base_url`, and the key and address leave the environment. A route that
/// holds no key is left as it is.
///
/// # Errors
///
/// Why the home could not be made or the key saved in it: the Run is refused, and never falls back to `~/.codex`.
pub(in super::super) fn route_home(
    state: &DaemonState,
    mission_id: &str,
    agent: &str,
    environment: &mut BTreeMap<String, String>,
) -> Result<(), String> {
    let Some(key) = harness_accounts::CODEX_KEY_VARIABLES
        .iter()
        .find_map(|variable| environment.get(*variable).filter(|key| !key.is_empty()))
        .cloned()
    else {
        return Ok(());
    };
    let refused = |why: String| {
        format!(
            "Agent {agent:?}'s route holds an API key, which Codex reads only from a home of its own, and {why}"
        )
    };
    let pool = AccountPool::new("route", "codex");
    let account = Account::new(path_component(agent), AccountKind::CodexAccessToken);
    let home = home_for(state, mission_id, &pool, &account)
        .map_err(|error| refused(format!("that home could not be made: {error}")))?;
    let grant = coqui_acp_api::AccountGrant::new(format!("route/{agent}"), "openai-api-key")
        .provides([coqui_acp_api::standard::OPENAI_API]);
    state
        .station
        .credentials
        .accounts
        .login(state.station.limits().accounts.login_timeout.0)
        .login(&pool, &account, &grant, Some("api_key"), &home, &key)
        .map_err(|error| refused(format!("the key was not saved in it: {error}")))?;
    if let (Some(setting), Some(url)) = (
        harness_accounts::codex_key_endpoint_setting(),
        environment.get("OPENAI_BASE_URL"),
    ) {
        super::super::provided::set_in_home(&home, &setting, url).map_err(refused)?;
    }
    for variable in harness_accounts::CODEX_KEY_VARIABLES {
        environment.remove(variable);
    }
    harness_accounts::strip_endpoints(environment);
    environment.insert("CODEX_HOME".to_owned(), home.display().to_string());
    Ok(())
}

#[cfg(unix)]
pub(in super::super) fn private(dir: &Path) -> std::io::Result<()> {
    use std::os::unix::fs::PermissionsExt;
    fs::set_permissions(dir, fs::Permissions::from_mode(0o700))
}

/// Windows keeps the inherited access list of the state directory; [`declare`] logs that.
#[cfg(not(unix))]
pub(in super::super) fn private(_dir: &Path) -> std::io::Result<()> {
    Ok(())
}

/// A Mission ID as one path component.
pub(in super::super) fn path_component(id: &str) -> String {
    id.chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.') {
                c
            } else {
                '_'
            }
        })
        .collect()
}

/// Frees the account `mission_id`'s Run holds on this Station, once it stops here.
pub(in super::super) fn release(state: &DaemonState, mission_id: &str) {
    let held = lock(&state.station.credentials.accounts.held).remove(mission_id);
    if held.is_some()
        && let Err(error) = state.intake.release_account(&state.station_id, mission_id)
    {
        tracing::warn!(%error, "account claim of Mission {mission_id:?} not released");
    }
}

/// The account `mission_id`'s Run holds on this Station.
pub(in super::super) fn held(state: &DaemonState, mission_id: &str) -> Option<AccountRef> {
    lock(&state.station.credentials.accounts.held)
        .get(mission_id)
        .map(|held| held.account.clone())
}

/// Whether the home the harness of `mission_id`'s Run reads its transcripts from may take one the
/// Station seeds. It may where the home is the Run's own (a login kept sealed, or one made for
/// the Mission), where every Run of the harness shares it whatever the token (an environment
/// credential, or no pool), and where it is the very account `earlier`, the Mission's previous
/// Run, used. It may not in another account's `config-dir`: that directory is a person's, kept
/// across Runs, and a Run that moves to it is started again instead (the same rule as a Run's
/// resume, [`claim`]).
pub(in super::super) fn takes_transcript(
    state: &DaemonState,
    mission_id: &str,
    earlier: Option<&AccountRef>,
) -> bool {
    let Some(account) = held(state, mission_id) else {
        return true;
    };
    let Some(configured) = state
        .station
        .credentials
        .catalog()
        .and_then(|catalog| catalog.pool(&account.pool))
        .and_then(|pool| pool.get(&account.account))
    else {
        return false;
    };
    let same = earlier == Some(&account);
    match configured.kind() {
        AccountKind::ConfigDir => same,
        AccountKind::HarnessLogin => configured.keeps_login_files() || same,
        _ => true,
    }
}

/// Takes the account a re-attached Run (after a restart or an adoption) already runs on,
/// as its Run record names it: the harness keeps the credential it started with, so the
/// claim is recorded even past the account's `max_concurrent` or a limit, and said so on the
/// timeline.
pub(in super::super) fn reattach(state: &DaemonState, mission: &Mission, run: &RunRecord) {
    let Some(account) = &run.account else {
        return;
    };
    let mission_id = mission.mission_id.as_str();
    let configured = state.station.credentials.catalog().and_then(|catalog| {
        let pool = catalog.pool(&account.pool)?.clone();
        Some((pool, carries_of(state, catalog, account)?))
    });
    let own_account = || {
        let handler = run.launch.as_ref()?.handler.as_str();
        super::super::routes::is_implicit(&account.pool).then(|| {
            (
                super::super::routes::implicit_pool_named(&account.pool, handler),
                false,
            )
        })
    };
    let Some((pool, carries_run)) = configured.or_else(own_account) else {
        tracing::info!(
            "Mission {mission_id:?} runs on account {account}, which this Station does not \
             configure; its use is not counted"
        );
        return;
    };
    let request = claim_request(state, &pool, mission_id)
        .operation(mission.operation_id.clone())
        .only(&account.account)
        .in_use();
    let now = state.clock.now() as f64;
    let desk = &state.station.credentials.accounts;
    // A check-in between the claim and the note of it below leaves the claim.
    lock(&desk.pending).insert(mission_id.to_owned());
    let claimed = state.intake.claim_account(&request, now);
    if matches!(claimed, Ok(Some(_))) {
        lock(&desk.held).insert(
            mission_id.to_owned(),
            Held {
                account: account.clone(),
                operation: mission.operation_id.clone(),
                carries_run,
            },
        );
    }
    lock(&desk.pending).remove(mission_id);
    match claimed {
        Ok(Some(_)) => {}
        Ok(None) => {
            tracing::warn!("account {account} of Mission {mission_id:?} could not be claimed");
            return;
        }
        Err(error) => {
            tracing::warn!(%error, "account {account} of Mission {mission_id:?} not claimed");
            return;
        }
    }
    if let Some(operation) = mission.operation_id.as_deref() {
        record(
            state,
            TimelineEvent::new(TIMELINE_KIND, "reclaimed", operation, now)
                .mission(mission_id)
                .detail(TimelineDetailKey::Account, account.to_string())
                .detail(
                    TimelineDetailKey::Note,
                    "a re-attached Run keeps its account, even past max_concurrent or a limit",
                ),
        );
    }
}

/// The Runs of this Station that have an account or are being given one, by Mission.
fn uses(desk: &AccountDesk) -> BTreeMap<String, AccountUse> {
    let of = |mission: &String| AccountUse {
        mission: mission.clone(),
        account: None,
        operation: None,
    };
    // Pending first: an issue moves its Mission to held before it leaves pending.
    let mut uses: BTreeMap<String, AccountUse> = lock(&desk.pending)
        .iter()
        .map(|mission| (mission.clone(), of(mission)))
        .collect();
    for (mission, held) in lock(&desk.held).iter() {
        let run = AccountUse {
            account: Some(held.account.clone()),
            operation: held.operation.clone(),
            ..of(mission)
        };
        uses.insert(mission.clone(), run);
    }
    uses
}

/// At each check-in: renews this Station's claims for the Missions it still runs (dropping
/// any other, and claiming again what lapsed while the Station did not run), and removes the
/// private homes of Missions that are over, after taking back what a harness renewed in one.
pub(in super::super) fn tend(state: &DaemonState) {
    let desk = &state.station.credentials.accounts;
    let has_pools = !lock(&desk.held).is_empty()
        || state
            .station
            .credentials
            .catalog()
            .is_some_and(|catalog| catalog.pools().next().is_some());
    let now = state.clock.now() as f64;
    if has_pools
        && let Err(error) = state.intake.renew_account_claims(
            &state.station_id,
            &mut || uses(desk).into_values().collect(),
            state.station.limits().accounts.claim_ttl.0,
            now,
        )
    {
        tracing::warn!(%error, "account claims not renewed");
    }
    super::super::logins::tend(state);
    // A home with a session still to go on with is kept, claimed or not.
    let mut holders: Vec<String> = uses(desk).into_keys().collect();
    holders.extend(lock(&desk.sessions).keys().cloned());
    sweep_homes(state, &holders);
}

/// Removes the Codex homes of Missions that are over, also once their pool is gone. Only the
/// directories this Station made are touched, and nothing while the Mission book is unreadable.
fn sweep_homes(state: &DaemonState, claimed: &[String]) {
    let Ok(root) = state.station.credentials.accounts.homes() else {
        return;
    };
    let Ok(entries) = fs::read_dir(&root) else {
        return;
    };
    let Ok(book) = state.missions.lock() else {
        return;
    };
    let live: BTreeSet<String> = book
        .list()
        .into_iter()
        .filter(|mission| !super::super::is_terminal_state(mission.state))
        .map(|mission| path_component(mission.mission_id.as_str()))
        .collect();
    drop(book);
    let mut charges = None;
    for entry in entries.flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        if live.contains(&name)
            || claimed
                .iter()
                .any(|mission| path_component(mission) == name)
            || !entry.path().join(HOME_MARKER).is_file()
        {
            continue;
        }
        // A charge goes on with its Run after a restart, when nothing in memory holds its home yet.
        if name.starts_with(CHARGE_HOME)
            && charges
                .get_or_insert_with(|| charges_with_a_run(state))
                .as_ref()
                .is_none_or(|kept| kept.contains(&name))
        {
            continue;
        }
        // A copy its harness renewed that waits on an account read is the only working login:
        // its home is kept for a later look, up to the limit.
        if let Some((account, since)) = state
            .station
            .credentials
            .accounts
            .logins
            .waiting_copy(&entry.path())
        {
            let now = state.clock.now() as f64;
            let keep = state.station.limits().accounts.login_read_keep;
            if now - since < keep.0.as_secs_f64() {
                continue;
            }
            tracing::warn!(
                "account {account}'s renewed login was not kept: its account could not be read \
                 for {} seconds, so the home of a finished Mission is removed with it",
                keep.0.as_secs()
            );
        }
        if let Err(error) = fs::remove_dir_all(entry.path()) {
            tracing::warn!(%error, "account home {name:?} not removed");
        }
    }
}

/// What the name of a charge's home begins with.
const CHARGE_HOME: &str = "charge--";

/// The homes of the charges this Station keeps that have a Run to go on with; `None` when the
/// Registry does not say.
fn charges_with_a_run(state: &DaemonState) -> Option<BTreeSet<String>> {
    let charges = state.intake.charges().ok()?;
    Some(
        charges
            .into_iter()
            .filter(|charge| charge.station == state.station_id && charge.provider_id.is_some())
            .map(|charge| path_component(&charge_run_key(&charge.scope)))
            .collect(),
    )
}

/// The Operations `operation` is subordinate to, nearest first.
pub(super) fn lineage(state: &DaemonState, operation: Option<&str>) -> Vec<String> {
    operation
        .map(|operation| {
            state
                .roster
                .lineage(operation)
                .into_iter()
                .map(str::to_owned)
                .collect()
        })
        .unwrap_or_default()
}

/// Records this Station's view of each configured account in the Registry, with the
/// Operations of its roster that may draw from the pool, so the board can show it before any
/// Run claims it, and withdraws its profile of every account its configuration no longer
/// declares. Run when the Station starts and whenever its roster or loadouts change.
pub(in super::super) fn declare(state: &DaemonState) {
    let mut declared = std::collections::BTreeSet::new();
    let mut batch = Vec::new();
    let mut logins = BTreeMap::new();
    let catalog = state.station.credentials.catalog();
    let secrets = catalog.map(LoadoutCatalog::secrets).unwrap_or_default();
    let pools = catalog.into_iter();
    for pool in pools.flat_map(|catalog| catalog.pools()) {
        let operations: Vec<String> = state
            .roster
            .operations()
            .filter(|operation| {
                pool.admits(Some(&operation.id), &lineage(state, Some(&operation.id)))
                    && operation
                        .pools
                        .as_ref()
                        .is_none_or(|allowed| allowed.iter().any(|id| id == pool.id()))
            })
            .map(|operation| operation.id.clone())
            .collect();
        for account in pool.accounts() {
            let Some(mut profile) = AccountProfile::of(pool, account.name(), operations.clone())
            else {
                continue;
            };
            if let Some((settings, notices)) = super::super::provided::view(state, account) {
                profile.settings = settings;
                profile.notices = notices;
            }
            let reference = AccountRef::new(pool.id(), account.name());
            profile.login = login_names::login_of(state, &secrets, pool, account);
            if let Some(login) = &profile.login {
                logins.insert(reference.to_string(), login.clone());
            }
            declared.insert(reference.clone());
            batch.push((reference, profile));
            if cfg!(windows)
                && (harness_accounts::logs_in_to_a_home(account.kind())
                    || (account.kind() == AccountKind::Provided
                        && super::super::provided::resolve(state, pool, account)
                            .and_then(|resolved| resolved.applying(pool.handler()))
                            .is_ok_and(|applying| applying.logs_in_to_a_home())))
            {
                tracing::warn!(
                    "account {}/{}: on Windows its CODEX_HOME keeps the access list it \
                     inherits from the Station's state directory",
                    pool.id(),
                    account.name()
                );
            }
            if cfg!(windows) && account.keeps_login_files() {
                tracing::warn!(
                    "account {}/{}: on Windows a Run's home keeps the access list it \
                     inherits from the Station's state directory",
                    pool.id(),
                    account.name()
                );
            }
        }
    }
    super::super::usage_reads::know_logins(state, logins);
    declaring::declare_together(
        &*state.intake,
        &state.station_id,
        &batch,
        |account, error| {
            format!(
                "account {}/{} not declared: {error}",
                account.pool, account.account
            )
        },
    );
    let mut routed = Vec::new();
    for (pool, operations) in super::super::routes::implicit_accounts(state).into_values() {
        for account in pool.accounts() {
            let Some(profile) = AccountProfile::of(&pool, account.name(), operations.clone())
            else {
                continue;
            };
            let reference = AccountRef::new(pool.id(), account.name());
            declared.insert(reference.clone());
            routed.push((reference, profile));
        }
    }
    declaring::declare_together(
        &*state.intake,
        &state.station_id,
        &routed,
        |account, error| format!("route account {account} not declared: {error}"),
    );
    let stale = match state.intake.accounts() {
        Ok(accounts) => accounts
            .into_iter()
            .filter(|account| {
                account.profiles.contains_key(&state.station_id)
                    && !declared.contains(&account.account)
            })
            .map(|account| account.account)
            .collect::<Vec<_>>(),
        Err(error) => {
            tracing::warn!(%error, "accounts this Station no longer declares were not withdrawn");
            Vec::new()
        }
    };
    for account in stale {
        if let Err(error) = state.intake.withdraw_account(&account, &state.station_id) {
            tracing::warn!(%error, "account {account} not withdrawn");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::testing::{LISTED, POOLED_RESET};
    use super::super::*;
    use crate::directorates::m::identity::MissionId;
    use crate::directorates::m::mission::MissionState;
    use crate::directorates::registry::runs::RunStatus;
    use crate::directorates::section_00::agent::Answer;
    use std::collections::BTreeMap;
    use std::fs;
    use std::path::Path;
    use std::sync::atomic::Ordering;
    use std::sync::{Arc, Mutex};

    use super::super::super::routes;
    use super::super::super::tests::{start_mission_by_id, wait_for_done, wait_for_state};
    use super::super::super::{
        StartMission, publish_station_check_in, run_hold, schedule_parked_once,
        schedule_queued_once, start_mission,
    };

    fn token(mission: &str) -> String {
        calls(mission)
            .last()
            .expect("the handler was called")
            .2
            .get("CLAUDE_CODE_OAUTH_TOKEN")
            .cloned()
            .unwrap_or_default()
    }

    /// [`create_mission`] with the catalog loadout `007` assigned to it, as its charge would.
    fn create_mission_with_loadout(state: &DaemonState, id: &str) {
        create_mission(state, id);
        state
            .missions
            .lock()
            .unwrap()
            .record_loadouts(id, &["007".to_owned()])
            .unwrap();
    }

    fn two_routes(balance: &str) -> String {
        format!(
            r#"[agent.007]
balance = "{balance}"
[[agent.007.route]]
handler = "mock-pooled"
model = "name-one"
pool = "one"
priority = 1
[[agent.007.route]]
handler = "mock-pooled"
model = "name-two"
pool = "two"
priority = 2
"#
        )
    }

    fn report_use(state: &DaemonState, pool: &str, name: &str, used: u16) {
        state
            .intake
            .report_quota(
                &AccountRef::new(pool, name),
                &[QuotaWindow::new("five_hour", START as f64).used_permille(used)],
            )
            .unwrap();
    }

    #[test]
    fn a_look_at_the_models_keeps_its_private_home_in_the_stations_state_not_the_shared_temp() {
        let root = tempfile::tempdir().unwrap();
        let (state, _now, _logins) = pooled_state(root.path(), "", "", ENV_POOLS);
        let environment = super::super::super::models::base(&state);
        let home = std::path::PathBuf::from(&environment["HOME"]);
        assert!(
            home.starts_with(state.station.state_dir().unwrap()),
            "the private home of a look is {}, which the Station's own state does not hold",
            home.display()
        );
        assert!(home.is_dir(), "it is made");
    }

    #[test]
    fn the_models_each_account_may_use_are_listed_with_its_credential_and_it_is_never_in_the_answer()
     {
        let root = tempfile::tempdir().unwrap();
        let (state, _now, _logins) = pooled_state(root.path(), "", "", ENV_POOLS);
        LISTED.lock().unwrap().clear();
        super::super::super::models::look(&state);

        let found = state.models.found();
        let sources: Vec<_> = found.iter().map(|found| found.source.as_str()).collect();
        assert_eq!(sources, ["elsewhere/gamma", "team/alpha", "team/beta"]);
        for entry in &found {
            let models = entry.options.models.value().expect("the models are known");
            assert_eq!(models[0].id, "mock-model");
            assert_eq!(
                models[0].description.as_deref(),
                Some("listed with a credential"),
                "the handler was given the account's credential: {entry:?}"
            );
        }
        let given = LISTED.lock().unwrap().clone();
        let credentials: Vec<String> = given
            .iter()
            .filter_map(|environment| {
                environment
                    .get("CLAUDE_CODE_OAUTH_TOKEN")
                    .or_else(|| environment.get("ANTHROPIC_API_KEY"))
                    .or_else(|| environment.get("ANTHROPIC_AUTH_TOKEN"))
                    .cloned()
            })
            .collect();
        // Other tests share the handler's record; these three accounts' credentials are among it.
        for expected in [
            "fake-env-alpha-0451",
            "fake-env-beta-0451",
            "fake-env-gamma-0451",
        ] {
            assert!(
                credentials.iter().any(|given| given == expected),
                "the handler was given {expected}"
            );
        }
        let reported = serde_json::to_string(&found).unwrap();
        let checked_in = serde_json::to_string(&serde_json::json!(state.models.found())).unwrap();
        for credential in &credentials {
            assert!(
                credential.starts_with("fake-"),
                "a planted credential: {credential}"
            );
            assert!(!reported.contains(credential.as_str()), "{reported}");
            assert!(!checked_in.contains(credential.as_str()));
        }
        assert!(
            given
                .iter()
                .all(|environment| !environment.contains_key("ANTHROPIC_BASE_URL")),
            "nothing but the account's own and the Station's base"
        );
    }

    #[test]
    fn a_route_no_pool_serves_is_listed_with_its_own_env_and_secret_and_none_leaks() {
        let root = tempfile::tempdir().unwrap();
        let agents = r#"[agent.007]
env = { SHARED = "agent" }
[[agent.007.route]]
handler = "mock-pooled"
model = "anthropic/name"
secrets = ["gateway"]
env = { GATEWAY_URL = "https://llm.example", SHARED = "route" }
"#;
        let loadouts = format!("{ROUTE_POOLS}[secret.gateway]\nenv = \"ANTHROPIC_AUTH_TOKEN\"\n");
        let (state, _now) = routed_state(root.path(), "", agents, &loadouts);
        LISTED.lock().unwrap().clear();
        super::super::super::models::look(&state);

        let found = state.models.found();
        let route = found
            .iter()
            .find(|found| found.agent.as_deref() == Some("007"))
            .expect("its route is looked at");
        assert!(route.options.models.is_known(), "{route:?}");
        assert_eq!(
            route.route.as_ref().unwrap().model.as_deref(),
            Some("anthropic/name")
        );
        let given = LISTED.lock().unwrap().clone();
        let asked = given
            .iter()
            .find(|environment| environment.contains_key("GATEWAY_URL"))
            .expect("the route's env reached the handler");
        assert_eq!(asked["SHARED"], "route", "the route's over the Agent's");
        assert_eq!(asked["ANTHROPIC_AUTH_TOKEN"], "fake-gateway-0451");
        assert!(
            !serde_json::to_string(&found)
                .unwrap()
                .contains("fake-gateway")
        );
        assert!(
            found.iter().any(|found| found.source == "one/a"),
            "the pool accounts are listed too"
        );
        assert!(
            state
                .station
                .credentials
                .issued_for("models-007-mock-pooled")
                .is_empty(),
            "the lease taken for a look is revoked"
        );
    }

    #[test]
    fn a_route_with_a_token_cap_shows_it_in_the_models_listing_and_one_without_shows_none() {
        let root = tempfile::tempdir().unwrap();
        let agents = "[agent.007]
[[agent.007.route]]
handler = \"mock-pooled\"
model = \"capped\"
token_cap = 300000
[[agent.007.route]]
handler = \"mock-pooled\"
model = \"open\"
";
        let (state, _now) = routed_state(root.path(), "", agents, ROUTE_POOLS);
        super::super::super::models::look(&state);
        let found = state.models.found();
        let cap_of = |model: &str| {
            found
                .iter()
                .find(|found| {
                    found
                        .route
                        .as_ref()
                        .and_then(|route| route.model.as_deref())
                        == Some(model)
                })
                .map(|found| found.token_cap)
        };
        assert_eq!(cap_of("capped"), Some(Some(300_000)));
        assert_eq!(cap_of("open"), Some(None));
        let reported = serde_json::to_value(&found).unwrap();
        assert!(reported.to_string().contains("\"token_cap\":300000"));
    }

    #[test]
    fn a_handler_that_cannot_list_or_is_not_here_says_unknown() {
        let root = tempfile::tempdir().unwrap();
        let (state, _now, _logins) = pooled_state(
            root.path(),
            "",
            "",
            r#"
[pool.absent]
handler = "not-on-this-station"
[pool.absent.account.a]
kind = "claude-oauth-token"
secret = "env-alpha"
"#,
        );
        super::super::super::models::look(&state);
        let found = state.models.found();
        let absent = found
            .iter()
            .find(|found| found.source == "absent/a")
            .expect("the account is looked at");
        assert!(!absent.options.any_known());
        assert!(matches!(
            &absent.options.models,
            Answer::Unknown { reason } if reason.contains("not on this Station")
        ));
    }

    /// Agent `models` are routes of one handler, so the one whose model's quota window has room
    /// takes the Run, not the one listed first.
    #[tokio::test]
    async fn a_models_set_goes_to_the_model_whose_own_quota_window_has_room() {
        let root = tempfile::tempdir().unwrap();
        let agents = "[agent.007]
handler = \"mock-pooled\"
pool = \"one\"
                      models = [\"name-one\", \"name-two\"]
";
        let (state, _now) = routed_state(root.path(), "", agents, ROUTE_POOLS);
        state
            .intake
            .report_quota(
                &AccountRef::new("one", "a"),
                &[
                    QuotaWindow::new("weekly_one", START as f64)
                        .used_permille(900)
                        .models(vec!["name-one".to_owned()]),
                    QuotaWindow::new("five_hour", START as f64).used_permille(100),
                ],
            )
            .unwrap();
        run(&state, "models-1").await;
        let launch = launch_of(&state, "models-1");
        assert_eq!(
            launch.model.as_deref(),
            Some("name-two"),
            "name-one's own window is nearly spent"
        );
    }

    const SPREAD_AGENTS: &str = "[agent.alpha]
handler = \"mock-pooled\"
pool = \"one\"
                                 [agent.beta]
handler = \"mock-pooled\"
pool = \"two\"
";

    fn best_agent(state: &DaemonState) -> String {
        publish_station_check_in(state);
        let (placed, _) = super::super::super::placement_of(
            state,
            "G",
            &crate::directorates::m::placement::PlacementRequest::default(),
            &[],
        )
        .unwrap();
        placed.choices[0].agent.clone()
    }

    /// Agents of equal priority take Missions in turn of quota: the one whose account has more
    /// left first, and with `[placement] spread` off, by codename as before.
    #[test]
    fn equal_agents_are_placed_by_the_quota_left_and_spread_off_keeps_the_codename_order() {
        let root = tempfile::tempdir().unwrap();
        let (spreading, _now) = routed_state(root.path(), "", SPREAD_AGENTS, ROUTE_POOLS);
        report_use(&spreading, "one", "a", 800);
        report_use(&spreading, "two", "b", 100);
        assert_eq!(
            best_agent(&spreading),
            "beta",
            "beta's account has more left"
        );
        report_use(&spreading, "two", "b", 900);
        assert_eq!(best_agent(&spreading), "alpha");
        report_use(&spreading, "two", "b", 100);

        let mut limits = spreading.station.limits().clone();
        limits.placement.spread = false;
        let mut off = spreading;
        off.station = off.station.clone().into_builder().limits(limits).build();
        assert_eq!(
            best_agent(&off),
            "alpha",
            "codename order when not spreading"
        );
    }

    #[tokio::test]
    async fn headroom_sends_work_to_the_route_whose_best_account_has_most_left() {
        let root = tempfile::tempdir().unwrap();
        let (state, _now) = routed_state(root.path(), "", &two_routes("headroom"), ROUTE_POOLS);
        report_use(&state, "one", "a", 800);
        report_use(&state, "two", "b", 100);
        run(&state, "route-headroom-1").await;
        assert_eq!(token("route-headroom-1"), "fake-two-b-0451");
        let launch = launch_of(&state, "route-headroom-1");
        assert_eq!(
            (
                launch.handler.as_str(),
                launch.model.as_deref(),
                launch.pool.as_deref()
            ),
            ("mock-pooled", Some("name-two"), Some("two")),
            "the Run record says which route ran"
        );
        // The mock reports 300 on the account it ran on, so `two` stays ahead of 800.
        report_use(&state, "two", "b", 900);
        run(&state, "route-headroom-2").await;
        assert_eq!(token("route-headroom-2"), "fake-one-a-0451");
        let chosen: Vec<_> = state
            .intake
            .timeline_events("G")
            .unwrap()
            .into_iter()
            .filter(|event| event.kind == "route" && event.action == "chosen")
            .collect();
        assert_eq!(chosen.len(), 2, "the timeline says which route each took");
        assert_eq!(chosen[0].detail[TimelineDetailKey::Model], "name-two");
        assert_eq!(chosen[0].detail[TimelineDetailKey::Pool], "two");
        assert_eq!(chosen[1].detail[TimelineDetailKey::Model], "name-one");
    }

    #[tokio::test]
    async fn round_robin_takes_each_route_in_turn() {
        let root = tempfile::tempdir().unwrap();
        let (state, now) = routed_state(root.path(), "", &two_routes("round_robin"), ROUTE_POOLS);
        let mut seen = Vec::new();
        for (turn, id) in ["route-rr-1", "route-rr-2", "route-rr-3"]
            .iter()
            .enumerate()
        {
            now.store(START + 1 + turn as i64, Ordering::SeqCst);
            run(&state, id).await;
            seen.push(token(id));
        }
        assert_eq!(
            seen,
            ["fake-one-a-0451", "fake-two-b-0451", "fake-one-a-0451"]
        );
    }

    #[tokio::test]
    async fn priority_keeps_to_the_first_with_room_and_a_limited_route_is_skipped_until_its_reset()
    {
        let root = tempfile::tempdir().unwrap();
        let (state, now) = routed_state(root.path(), "", &two_routes("priority"), ROUTE_POOLS);
        run(&state, "route-priority-1").await;
        assert_eq!(token("route-priority-1"), "fake-two-b-0451", "priority 2");
        state
            .intake
            .limit_account(&AccountRef::new("two", "b"), (START + 100) as f64)
            .unwrap();
        run(&state, "route-priority-2").await;
        assert_eq!(token("route-priority-2"), "fake-one-a-0451");
        now.store(START + 101, Ordering::SeqCst);
        run(&state, "route-priority-3").await;
        assert_eq!(
            token("route-priority-3"),
            "fake-two-b-0451",
            "back after it"
        );
    }

    #[tokio::test]
    async fn a_held_route_takes_no_new_work_until_a_person_lifts_the_hold() {
        use crate::directorates::m::roster::RouteRef;
        use crate::directorates::registry::holds::RosterHold;

        let root = tempfile::tempdir().unwrap();
        let (state, _now) = routed_state(root.path(), "", &two_routes("priority"), ROUTE_POOLS);
        let two = RouteRef::new(
            "mock-pooled",
            Some("name-two".to_owned()),
            Some("two".to_owned()),
        );
        state
            .intake
            .put_hold(&RosterHold::new(
                "G",
                "007",
                Some(two.clone()),
                "failing",
                "alice",
                1.0,
            ))
            .unwrap();
        run(&state, "route-held-1").await;
        assert_eq!(
            token("route-held-1"),
            "fake-one-a-0451",
            "priority prefers two, which is held"
        );
        assert_eq!(
            launch_of(&state, "route-held-1").model.as_deref(),
            Some("name-one")
        );

        state.intake.lift_hold("G", "007", Some(&two)).unwrap();
        run(&state, "route-held-2").await;
        assert_eq!(token("route-held-2"), "fake-two-b-0451", "back once lifted");
    }

    #[tokio::test]
    async fn a_route_naming_what_this_station_lacks_is_passed_over_with_the_reason() {
        let root = tempfile::tempdir().unwrap();
        let agents = r#"[agent.007]
balance = "priority"
[[agent.007.route]]
handler = "mock-pooled"
secrets = ["nowhere"]
[[agent.007.route]]
handler = "mock-pooled"
model = "green"
secrets = ["signed"]
[[agent.007.route]]
handler = "mock-pooled"
model = "unknown"
pool = "nowhere"
"#;
        let loadouts = format!(
            "{ROUTE_POOLS}[secret.signed]\nenv = \"X\"\nprovider = \"env\"\nkey = \"X\"\ngreen_ink = true\nkinds = [\"push\"]\n"
        );
        let (state, _now) = routed_state(root.path(), "", agents, &loadouts);
        let agent = state.roster.agent(Some("G"), "007").unwrap();
        let place = routes::Place {
            refuses: &|_| None,
            clearance: None,
            review: false,
            loadouts: &[],
            private: None,
        };
        let reason = routes::choose(&state, Some("G"), &agent, &place).unwrap_err();
        assert!(
            reason.contains("secret \"nowhere\" is not configured"),
            "{reason}"
        );
        assert!(reason.contains("green ink"), "{reason}");
        assert!(
            reason.contains("pinned pool \"nowhere\" is not configured"),
            "{reason}"
        );
    }

    const TRAINING_ROUTES: &str = r#"[agent.007]
balance = "priority"
[[agent.007.route]]
handler = "mock-pooled"
model = "free"
priority = 9
trains_on_input = true
[[agent.007.route]]
handler = "mock-pooled"
model = "paid"
priority = 1
"#;

    fn chosen_model(
        root: &Path,
        operation: &str,
        loadouts: &str,
        agents: &str,
    ) -> Result<Option<String>, String> {
        let (state, _now) = routed_state(root, operation, agents, loadouts);
        let agent = state.roster.agent(Some("G"), "007").unwrap();
        // The charge's assignment names the loadout the document declares for the work.
        let assigned: Vec<String> = loadouts
            .contains("[loadout.007]")
            .then(|| "007".to_owned())
            .into_iter()
            .collect();
        let place = routes::Place {
            refuses: &|_| None,
            clearance: None,
            review: false,
            loadouts: &assigned,
            private: None,
        };
        routes::choose(&state, Some("G"), &agent, &place).map(|on| on.route.model)
    }

    #[test]
    fn a_route_whose_start_failed_is_passed_over_until_every_route_has_failed() {
        let root = tempfile::tempdir().unwrap();
        let (state, _now) = routed_state(root.path(), "", TRAINING_ROUTES, ROUTE_POOLS);
        let agent = state.roster.agent(Some("G"), "007").unwrap();
        let place = routes::Place {
            refuses: &|_| None,
            clearance: None,
            review: false,
            loadouts: &[],
            private: None,
        };
        let pick = || {
            routes::choose_for_start(&state, Some("G"), &agent, &place, "m-1")
                .unwrap()
                .route
                .model
        };
        assert_eq!(pick(), Some("free".to_owned()));
        // A start that fails on the first route is remembered; the next try takes the other.
        drop(routes::Trying::new(
            &state,
            "m-1",
            &routes::choose(&state, Some("G"), &agent, &place).unwrap(),
        ));
        assert_eq!(pick(), Some("paid".to_owned()));
        // With the other failed too, the routes are tried again from the best.
        drop(routes::Trying::new(
            &state,
            "m-1",
            &routes::choose_for_start(&state, Some("G"), &agent, &place, "m-1").unwrap(),
        ));
        assert_eq!(pick(), Some("free".to_owned()));
        // Another Mission is not held back by it.
        let other = routes::choose_for_start(&state, Some("G"), &agent, &place, "m-2").unwrap();
        assert_eq!(other.route.model, Some("free".to_owned()));
    }

    #[test]
    fn a_route_that_trains_on_its_input_is_refused_for_a_private_operation_and_a_private_overlay() {
        let root = tempfile::tempdir().unwrap();
        let free = Some("free".to_owned());
        // Nothing private: the higher priority route is the free one.
        assert_eq!(
            chosen_model(root.path(), "", ROUTE_POOLS, TRAINING_ROUTES).unwrap(),
            free
        );
        // A private Operation passes it over for the next route.
        assert_eq!(
            chosen_model(
                root.path(),
                "private = true\n",
                ROUTE_POOLS,
                TRAINING_ROUTES
            )
            .unwrap(),
            Some("paid".to_owned())
        );
        // So does a loadout's private overlay, on an Operation that is not private.
        let overlay = format!(
            "[overlay.notes]\npath = {:?}\nprivate = true\n[loadout.007]\noverlays = [\"notes\"]\n",
            root.path().to_string_lossy()
        );
        assert_eq!(
            chosen_model(root.path(), "", &overlay, TRAINING_ROUTES).unwrap(),
            Some("paid".to_owned())
        );
        // And an overlay the Operation adds.
        let added = format!(
            "[overlay.notes]\npath = {:?}\nprivate = true\n",
            root.path().to_string_lossy()
        );
        assert_eq!(
            chosen_model(
                root.path(),
                "overlays = [\"notes\"]\n",
                &added,
                TRAINING_ROUTES
            )
            .unwrap(),
            Some("paid".to_owned())
        );
        // With nothing else to run on, it says why.
        let only =
            "[agent.007]\n[[agent.007.route]]\nhandler = \"mock-pooled\"\ntrains_on_input = true\n";
        let reason = chosen_model(root.path(), "private = true\n", ROUTE_POOLS, only).unwrap_err();
        assert!(reason.contains("trains on what it is sent"), "{reason}");
        // An overlay that is not marked private does not hold it back.
        let plain = format!(
            "[overlay.notes]\npath = {:?}\n[loadout.007]\noverlays = [\"notes\"]\n",
            root.path().to_string_lossy()
        );
        assert_eq!(
            chosen_model(root.path(), "", &plain, TRAINING_ROUTES).unwrap(),
            free
        );
    }

    #[test]
    fn a_private_overlay_required_by_another_keeps_a_training_route_out() {
        let root = tempfile::tempdir().unwrap();
        let free = Some("free".to_owned());
        let source = root.path().join("overlays");
        let notes =
            crate::station::overlays::testing::overlay_dir(&source, "notes", &[("kb/a.md", "a\n")]);
        let top = crate::station::overlays::testing::overlay_dir(
            &source,
            "top",
            &[("overlay.cfg", "requires = [\"notes\"]\n")],
        );
        let loadouts = |notes_private: &str| {
            format!(
                "[overlay.notes]\npath = {:?}\n{notes_private}[overlay.top]\npath = {:?}\n[loadout.007]\noverlays = [\"top\"]\n",
                notes.to_string_lossy(),
                top.to_string_lossy()
            )
        };
        // `top` is not private and only requires `notes`, which is: the Run is issued both.
        assert_eq!(
            chosen_model(
                root.path(),
                "",
                &loadouts("private = true\n"),
                TRAINING_ROUTES
            )
            .unwrap(),
            Some("paid".to_owned())
        );
        // Neither is private: the free route stays.
        assert_eq!(
            chosen_model(root.path(), "", &loadouts(""), TRAINING_ROUTES).unwrap(),
            free
        );
    }

    /// The model a conversation with Moneypenny runs on for the `[assistant]` table `assistant`.
    fn conversation_model(root: &Path, assistant: &str) -> Result<Option<String>, String> {
        let agents = format!("{TRAINING_ROUTES}{assistant}");
        let (state, _now) = routed_state(root, "", &agents, ROUTE_POOLS);
        let agent = state.roster.agent(None, "007").unwrap();
        let place = routes::Place {
            refuses: &|_| None,
            clearance: None,
            review: false,
            loadouts: &[],
            private: routes::conversation_privacy(&state),
        };
        routes::for_conversation(&state, None, &agent, None, &place).map(|(on, _)| on.route.model)
    }

    #[test]
    fn a_private_conversation_never_takes_a_training_route() {
        let root = tempfile::tempdir().unwrap();
        // Nothing is set: her conversations are private, and the free route trains on its input.
        assert_eq!(
            conversation_model(root.path(), "").unwrap(),
            Some("paid".to_owned())
        );
        assert_eq!(
            conversation_model(root.path(), "[assistant]\nconversations_private = true\n").unwrap(),
            Some("paid".to_owned())
        );
        // With nothing else to run on, it says why.
        let only =
            "[agent.007]\n[[agent.007.route]]\nhandler = \"mock-pooled\"\ntrains_on_input = true\n";
        let (state, _now) = routed_state(root.path(), "", only, ROUTE_POOLS);
        let agent = state.roster.agent(None, "007").unwrap();
        let place = routes::Place {
            refuses: &|_| None,
            clearance: None,
            review: false,
            loadouts: &[],
            private: routes::conversation_privacy(&state),
        };
        let reason = routes::for_conversation(&state, None, &agent, None, &place).unwrap_err();
        assert!(reason.contains("trains on what it is sent"), "{reason}");
        assert!(reason.contains("conversations_private"), "{reason}");
        // A person who turns it off gets the route that trains.
        assert_eq!(
            conversation_model(root.path(), "[assistant]\nconversations_private = false\n")
                .unwrap(),
            Some("free".to_owned())
        );
    }

    #[tokio::test]
    async fn a_limit_moves_a_resumable_run_to_a_route_of_the_same_handler_and_says_so() {
        let root = tempfile::tempdir().unwrap();
        let loadouts = r#"
[pool.one]
handler = "mock-pooled"
[pool.one.account.a]
kind = "claude-oauth-token"
secret = "route-limited-a"
[pool.two]
handler = "mock-pooled"
[pool.two.account.b]
kind = "claude-oauth-token"
secret = "two-b"
"#;
        let (state, _now) = routed_state(root.path(), "", &two_routes("headroom"), loadouts);
        report_use(&state, "two", "b", 900);
        create_mission(&state, "route-move");
        start_mission_by_id(&state, "route-move").await;
        wait_for_state(&state, "route-move", MissionState::Parked).await;
        assert_eq!(
            events(&state, "limited")[0].detail[TimelineDetailKey::Next],
            "resume on another account"
        );
        assert!(account(&state, "one", "a").limited_until.is_some());
        schedule_parked_once(&state).await;
        wait_for_done(&state, "route-move").await;
        let made = calls("route-move");
        assert_eq!(
            made.iter().map(|call| call.1).collect::<Vec<_>>(),
            ["start", "resume"],
            "the same Run, since this kind carries it"
        );
        assert_eq!(made[1].2["CLAUDE_CODE_OAUTH_TOKEN"], "fake-two-b-0451");
        let launch = launch_of(&state, "route-move");
        assert_eq!(launch.model.as_deref(), Some("name-two"));
        assert_eq!(launch.pool.as_deref(), Some("two"));
        assert_eq!(
            state
                .intake
                .timeline_events("G")
                .unwrap()
                .iter()
                .filter(|event| event.kind == "route" && event.action == "moved")
                .count(),
            1,
            "the timeline says it moved"
        );
    }

    #[tokio::test]
    async fn a_resume_stays_on_its_route_when_only_that_route_has_room() {
        let root = tempfile::tempdir().unwrap();
        let loadouts = r#"
[pool.one]
handler = "mock-pooled"
[pool.one.account.a]
kind = "claude-oauth-token"
secret = "keep-limited-a"
"#;
        let agents = "[agent.007]\n[[agent.007.route]]\nhandler = \"mock-pooled\"\nmodel = \"name-one\"\npool = \"one\"\n";
        let (state, now) = routed_state(root.path(), "", agents, loadouts);
        create_mission(&state, "route-keep");
        start_mission_by_id(&state, "route-keep").await;
        wait_for_state(&state, "route-keep", MissionState::Parked).await;
        schedule_parked_once(&state).await;
        assert_eq!(calls("route-keep").len(), 1, "it waits for the reset");
        now.store(POOLED_RESET + 3_600, Ordering::SeqCst);
        schedule_parked_once(&state).await;
        wait_for_done(&state, "route-keep").await;
        let made = calls("route-keep");
        assert_eq!(
            made.iter().map(|call| call.1).collect::<Vec<_>>(),
            ["start", "resume"]
        );
        assert_eq!(
            made[1].2["CLAUDE_CODE_OAUTH_TOKEN"],
            "fake-keep-limited-a-0451"
        );
        assert_eq!(
            launch_of(&state, "route-keep").model.as_deref(),
            Some("name-one")
        );
    }

    #[tokio::test]
    async fn a_limit_on_a_route_history_cannot_leave_starts_a_new_run_on_another() {
        let root = tempfile::tempdir().unwrap();
        let agents = r#"[agent.007]
balance = "priority"
[[agent.007.route]]
handler = "mock-pooled"
model = "first"
secrets = ["fresh-limited-a"]
priority = 2
[[agent.007.route]]
handler = "mock-pooled"
model = "second"
secrets = ["second"]
"#;
        let loadouts = "[secret.fresh-limited-a]\nenv = \"CLAUDE_CODE_OAUTH_TOKEN\"\n\
                        [secret.second]\nenv = \"CLAUDE_CODE_OAUTH_TOKEN\"\n";
        let (state, _now) = routed_state(root.path(), "", agents, loadouts);
        declare(&state);
        create_mission(&state, "route-fresh");
        start_mission_by_id(&state, "route-fresh").await;
        tokio::time::timeout(Duration::from_secs(30), async {
            while state
                .missions
                .lock()
                .unwrap()
                .get("route-fresh")
                .unwrap()
                .state
                != MissionState::Queued
            {
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        })
        .await
        .expect("a new run is queued");
        let first_route = state
            .intake
            .accounts()
            .unwrap()
            .into_iter()
            .find(|row| row.is_limited(START as f64))
            .expect("the route's own account is marked");
        assert!(routes::is_implicit(&first_route.account.pool));
        assert_eq!(
            first_route.profile().unwrap().labels["model"],
            "first",
            "the board can say which route it is"
        );
        // The run it replaces closes just after the Mission is queued.
        schedule_queued_once(&state).await;
        wait_for_done(&state, "route-fresh").await;
        let made = calls("route-fresh");
        assert_eq!(
            made.iter().map(|call| call.1).collect::<Vec<_>>(),
            ["start", "start"],
            "history does not leave the first source"
        );
        assert_eq!(made[1].2["CLAUDE_CODE_OAUTH_TOKEN"], "fake-second-0451");
        assert!(
            made[1]
                .3
                .iter()
                .any(|line| line.contains("continues an earlier run")),
            "the Agent is told: {:?}",
            made[1].3
        );
        assert_eq!(
            launch_of(&state, "route-fresh").model.as_deref(),
            Some("second")
        );
    }

    #[tokio::test]
    async fn the_resume_rule_stays_moves_starts_afresh_or_waits() {
        let root = tempfile::tempdir().unwrap();
        let (state, _now) = routed_state(root.path(), "", &two_routes("priority"), ROUTE_POOLS);
        let agent = state.roster.agent(Some("G"), "007").unwrap();
        let place = routes::Place {
            refuses: &|_| None,
            clearance: None,
            review: false,
            loadouts: &[],
            private: None,
        };
        let one = crate::directorates::m::roster::RouteRef::new(
            "mock-pooled",
            Some("name-one".to_owned()),
            Some("one".to_owned()),
        );
        let resume = |carried, earlier: &crate::directorates::m::roster::RouteRef| {
            routes::for_resume(&state, Some("G"), &agent, earlier, carried, &place)
        };
        assert!(
            matches!(resume(false, &one), routes::ResumeOn::Stay(on) if on.route.reference() == one)
        );
        state
            .intake
            .limit_account(&AccountRef::new("one", "a"), (START + 100) as f64)
            .unwrap();
        assert!(
            matches!(resume(true, &one), routes::ResumeOn::Move(on) if on.route.model.as_deref() == Some("name-two")),
            "same handler, an account kind that carries the history"
        );
        assert!(
            matches!(resume(false, &one), routes::ResumeOn::NewRun(why) if why.contains("name-one")),
            "the last account cannot carry it"
        );
        let gone = crate::directorates::m::roster::RouteRef::new(
            "mock-pooled",
            Some("gone".to_owned()),
            None,
        );
        assert!(
            matches!(resume(false, &gone), routes::ResumeOn::NewRun(why) if why.contains("no longer")),
        );
        state
            .intake
            .limit_account(&AccountRef::new("two", "b"), (START + 100) as f64)
            .unwrap();
        assert!(
            matches!(resume(true, &one), routes::ResumeOn::Wait(why) if why.contains("name-two")),
            "no route has room"
        );
    }

    #[tokio::test]
    async fn a_reattached_run_keeps_the_account_of_its_route_with_no_pool() {
        let root = tempfile::tempdir().unwrap();
        let agents = "[agent.007]\n[[agent.007.route]]\nhandler = \"mock-pooled\"\nmodel = \"m\"\n";
        let (state, _now) = routed_state(root.path(), "", agents, ROUTE_POOLS);
        run(&state, "route-again").await;
        let hold = run_hold(&state, "route-again").unwrap();
        let record = state.intake.run(&hold.id).unwrap().unwrap();
        let own = record.account.clone().expect("its own account is recorded");
        assert!(routes::is_implicit(&own.pool));
        let mission = state
            .missions
            .lock()
            .unwrap()
            .get("route-again")
            .cloned()
            .unwrap();
        reattach(&state, &mission, &record);
        assert_eq!(held(&state, "route-again"), Some(own));
    }

    /// Strict exposure takes an exposed Run's secrets, not the credential its harness reaches
    /// its model with: without that one no Source Mission could run at all.
    #[tokio::test]
    async fn an_exposed_run_gets_its_harness_credential_and_no_other_secret() {
        for (mission, loadouts, wanted) in [
            (
                "exposed-pooled",
                format!(
                    "{ENV_POOLS}\n[loadout.007]\nsecrets = [\"forge\"]\n[secret.forge]\nenv = \"GH_TOKEN\"\n"
                ),
                "fake-env-alpha-0451",
            ),
            (
                "exposed-loadout",
                "[loadout.007]\nsecrets = [\"model\", \"forge\"]\n\
                 [secret.model]\nenv = \"CLAUDE_CODE_OAUTH_TOKEN\"\n\
                 [secret.forge]\nenv = \"GH_TOKEN\"\n"
                    .to_owned(),
                "fake-model-0451",
            ),
        ] {
            let root = tempfile::tempdir().unwrap();
            let (state, _now, _) = pooled_state(root.path(), "", "", &loadouts);
            declare(&state);
            create_mission_with_loadout(&state, mission);
            state
                .missions
                .lock()
                .unwrap()
                .expose(mission, &["brief:source".to_owned()])
                .unwrap();
            start_mission_by_id(&state, mission).await;
            wait_for_done(&state, mission).await;
            let (_, _, environment, _) = calls(mission).remove(0);
            assert_eq!(
                environment
                    .get("CLAUDE_CODE_OAUTH_TOKEN")
                    .map(String::as_str),
                Some(wanted),
                "{mission}"
            );
            assert!(!environment.contains_key("GH_TOKEN"), "{mission}");
            until_released(&state).await;
        }
    }

    /// The AOS session variables of a pooled Run name its account by the label it has in its pool and
    /// say how it signs in, and never hold its credential.
    #[tokio::test]
    async fn a_pooled_run_sees_its_account_in_the_aos_session_variables() {
        let root = tempfile::tempdir().unwrap();
        let (state, _now, _) = pooled_state(root.path(), "", "", ENV_POOLS);
        declare(&state);
        create_mission(&state, "pooled-aos");
        start_mission_by_id(&state, "pooled-aos").await;
        wait_for_done(&state, "pooled-aos").await;
        let (_, _, environment, _) = calls("pooled-aos").remove(0);
        assert_eq!(environment["AGENTS_ACCOUNT"], "alpha");
        assert_eq!(environment["AGENTS_ACCOUNT_KIND"], "subscription");
        assert!(
            !environment.contains_key("AGENTS_ACCOUNT_PROVIDER"),
            "a harness no vendor is known for has no provider"
        );
        assert_eq!(environment["AGENTS_HOST"], "ai6");
        assert_eq!(environment["AGENTS_HARNESS"], "mock-pooled");
        for (name, value) in &environment {
            if name == "AGENT" || name.starts_with("AGENTS_") {
                assert!(!value.is_empty(), "{name} is empty");
                assert!(!value.contains("fake-"), "{name} holds the credential");
            }
        }
        until_released(&state).await;
    }

    #[tokio::test]
    async fn a_run_gets_exactly_one_account_credential_and_frees_it_when_done() {
        let root = tempfile::tempdir().unwrap();
        let (state, _now, _) = pooled_state(
            root.path(),
            "",
            "[agent.007.env]\nANTHROPIC_API_KEY = \"stray\"\nCLAUDE_CONFIG_DIR = \"/stray\"\n\
             ANTHROPIC_BASE_URL = \"https://gateway.example\"\nCLAUDE_CODE_USE_BEDROCK = \"1\"\n",
            &format!(
                "{ENV_POOLS}\n[loadout.007]\nsecrets = [\"leftover\", \"forge\"]\n\
                 [secret.leftover]\nenv = \"ANTHROPIC_API_KEY\"\n\
                 [secret.forge]\nenv = \"FORGE_TOKEN\"\n"
            ),
        );
        declare(&state);
        create_mission_with_loadout(&state, "pooled-env");
        start_mission_by_id(&state, "pooled-env").await;
        wait_for_done(&state, "pooled-env").await;
        let (_, _, environment, _) = calls("pooled-env").remove(0);
        let carried: Vec<_> = CREDENTIAL_VARIABLES
            .iter()
            .filter(|variable| environment.contains_key(*variable))
            .collect();
        assert_eq!(
            carried,
            [&"CLAUDE_CODE_OAUTH_TOKEN".to_owned()],
            "one account, and no stray credential"
        );
        assert_eq!(
            environment["CLAUDE_CODE_OAUTH_TOKEN"],
            "fake-env-alpha-0451"
        );
        assert_eq!(
            environment["ANTHROPIC_BASE_URL"], "https://gateway.example",
            "the Agent's own endpoint is not a credential, and the provider's clearing leaves it"
        );
        assert_eq!(environment["CLAUDE_CODE_USE_BEDROCK"], "1");
        assert_eq!(
            environment["FORGE_TOKEN"], "fake-forge-0451",
            "a loadout secret outside the credential variables is still issued"
        );
        let hold = run_hold(&state, "pooled-env").unwrap();
        let record = state.intake.run(&hold.id).unwrap().unwrap();
        assert_eq!(record.account, Some(AccountRef::new("team", "alpha")));
        until_released(&state).await;
        let alpha = account(&state, "team", "alpha");
        assert_eq!(alpha.last_used, Some(START as f64));
        assert_eq!(
            alpha.windows.len(),
            1,
            "the provider's quota report is kept"
        );
        assert_eq!(alpha.windows[0].name, "five_hour");
        assert_eq!(alpha.windows[0].used_permille, Some(300));
        assert_eq!(alpha.windows[0].resets_at, Some(POOLED_RESET as f64));
        assert_eq!(
            alpha.tokens_on_day(START),
            120,
            "the Run's tokens count for it"
        );
        assert_eq!(
            alpha.profile().unwrap().operations,
            ["G"],
            "declared with the Operations that may draw from it"
        );
        assert!(
            account(&state, "elsewhere", "gamma")
                .profile()
                .unwrap()
                .operations
                .is_empty(),
            "pool elsewhere admits no registered Operation"
        );
        let claimed = events(&state, "claimed");
        assert_eq!(claimed.len(), 1);
        assert_eq!(claimed[0].detail[TimelineDetailKey::Account], "team/alpha");
        assert!(
            !serde_json::to_string(&state.intake.timeline_events("G").unwrap())
                .unwrap()
                .contains("0451"),
            "the timeline carries names, never a credential"
        );
    }

    /// The environment a charge's Run of 007 is given, on an Agent record that says `agent` and the pools `pools`, on a
    /// Station whose records people write through Universal Exports.
    fn issued_to(agent: &str, pools: &str) -> Result<BTreeMap<String, String>, String> {
        let root = tempfile::tempdir().unwrap();
        let agents = format!("[agent.007]\nhandler = \"claude\"\n{agent}");
        let (state, _now) = routed_state(root.path(), "", &agents, pools);
        state.config.follow_reviewed_writes();
        let agent = state.roster.agent(Some("G"), "007").unwrap().clone();
        let mut environment = agent.env.clone();
        super::super::super::credentials::issue_for_charge(
            &state,
            Holder {
                id: "charge-1",
                operation: Some("G"),
            },
            &agent,
            None,
            (&[], true),
            Site {
                resuming: false,
                on_station: true,
            },
            &mut environment,
        )
        .map(|_| environment)
    }

    #[test]
    fn a_harness_token_goes_only_where_a_person_with_the_right_to_the_secrets_says() {
        let pools = ENV_POOLS.replace("mock-pooled", "claude");
        let moved = "env = { ANTHROPIC_BASE_URL = \"https://a.example\", https_proxy = \"http://b.example\" }\n";
        let refused = issued_to(moved, &pools).expect_err("nobody with the right saved it");
        for said in ["007", "ANTHROPIC_BASE_URL", "https_proxy", "team/alpha"] {
            assert!(refused.contains(said), "{said}: {refused}");
        }
        assert!(!refused.contains("example"), "no value: {refused}");
        let one = format!("reviewed_env = [\"https_proxy\"]\n{moved}");
        let refused = issued_to(&one, &pools).expect_err("one of the two is not");
        assert!(!refused.contains("https_proxy"), "{refused}");
        let both = format!("reviewed_env = [\"ANTHROPIC_BASE_URL\", \"https_proxy\"]\n{moved}");
        let environment = issued_to(&both, &pools).unwrap();
        assert_eq!(
            environment["CLAUDE_CODE_OAUTH_TOKEN"],
            "fake-env-alpha-0451"
        );
        assert_eq!(environment["https_proxy"], "http://b.example");
        // What says nothing of where requests go holds nothing back.
        assert!(issued_to("env = { RUST_LOG = \"info\" }\n", &pools).is_ok());
    }

    #[test]
    fn a_harness_keeps_its_own_login_to_itself_where_no_pool_serves_the_agent() {
        // Another handler's pool, or none at all.
        let none = "[loadout.plain]\nenv = { RUST_LOG = \"info\" }\n";
        for pools in [ENV_POOLS, none] {
            let moved = "env = { ANTHROPIC_BASE_URL = \"https://a.example\" }\n";
            let refused = issued_to(moved, pools).expect_err("nobody with the right saved it");
            for said in ["007", "ANTHROPIC_BASE_URL", "the login of its harness"] {
                assert!(refused.contains(said), "{said}: {refused}");
            }
            assert!(!refused.contains("example"), "no value: {refused}");
            let reviewed = format!("reviewed_env = [\"ANTHROPIC_BASE_URL\"]\n{moved}");
            let environment = issued_to(&reviewed, pools).unwrap();
            assert_eq!(environment["ANTHROPIC_BASE_URL"], "https://a.example");
            assert!(issued_to("env = { RUST_LOG = \"info\" }\n", pools).is_ok());
        }
    }

    #[test]
    fn a_gateway_of_a_persons_own_goes_on_working_behind_any_proxy() {
        let pools = gateway_pool("claude", false, GATEWAY_ONE);
        let environment = issued_to(
            "env = { HTTPS_PROXY = \"http://b.example\", ANTHROPIC_BASE_URL = \"https://a.example\" }\n",
            &pools,
        )
        .expect("the key is the gateway's own, sent to the address the account names");
        assert_eq!(environment["ANTHROPIC_API_KEY"], "fake-gw-key-0451");
        assert_eq!(environment["ANTHROPIC_BASE_URL"], "http://127.0.0.1:1");
        assert_eq!(environment["HTTPS_PROXY"], "http://b.example");
    }

    #[tokio::test]
    async fn the_operation_list_and_the_agent_pin_refuse_the_start_by_name() {
        for (operation, agent, expected) in [
            (
                "pools = [\"elsewhere\"]\n",
                "",
                "pool \"team\" is not in the Operation's `pools`",
            ),
            (
                "",
                "pool = \"elsewhere\"\n",
                "pinned pool \"elsewhere\" admits only Operations matching other-*",
            ),
        ] {
            let root = tempfile::tempdir().unwrap();
            let (state, _now, _) = pooled_state(root.path(), operation, agent, ENV_POOLS);
            create_mission(&state, "pooled-refused");
            let Err(refused) = start_mission(
                axum::extract::State(state.clone()),
                axum::extract::Path("pooled-refused".to_owned()),
                axum::Json(StartMission {
                    working_directory: None,
                    initial_context: Vec::new(),
                    environment: BTreeMap::new(),
                }),
            )
            .await
            else {
                panic!("the start is refused");
            };
            assert!(
                refused.1.0.error.contains(expected),
                "{}",
                refused.1.0.error
            );
            assert!(calls("pooled-refused").is_empty(), "no harness was started");
        }
    }

    #[tokio::test]
    async fn a_limit_resumes_the_same_claude_run_on_another_account_until_the_reset() {
        let root = tempfile::tempdir().unwrap();
        let loadouts = r#"
[pool.rotate]
handler = "mock-pooled"
[pool.rotate.account.a]
kind = "claude-oauth-token"
secret = "rotate-limited-a"
[pool.rotate.account.b]
kind = "claude-oauth-token"
secret = "rotate-b"
"#;
        let (state, now, _) = pooled_state(root.path(), "", "", loadouts);
        create_mission(&state, "pooled-rotate");
        start_mission_by_id(&state, "pooled-rotate").await;
        wait_for_state(&state, "pooled-rotate", MissionState::Parked).await;
        let limited = account(&state, "rotate", "a");
        assert_eq!(limited.limited_until, Some(POOLED_RESET as f64));
        assert!(limited.active.is_empty(), "the limited account is freed");
        assert_eq!(
            state
                .missions
                .lock()
                .unwrap()
                .get("pooled-rotate")
                .unwrap()
                .parked_until,
            Some(START),
            "parked only until the next scheduler pass"
        );
        assert_eq!(
            events(&state, "limited")[0].detail[TimelineDetailKey::Next],
            "resume on another account"
        );
        schedule_parked_once(&state).await;
        wait_for_done(&state, "pooled-rotate").await;
        let made = calls("pooled-rotate");
        assert_eq!(
            made.iter().map(|call| call.1).collect::<Vec<_>>(),
            ["start", "resume"],
            "the same Run resumes"
        );
        assert_eq!(
            made[0].2["CLAUDE_CODE_OAUTH_TOKEN"],
            "fake-rotate-limited-a-0451"
        );
        assert_eq!(made[1].2["CLAUDE_CODE_OAUTH_TOKEN"], "fake-rotate-b-0451");
        let provider_ids = state
            .missions
            .lock()
            .unwrap()
            .get("pooled-rotate")
            .unwrap()
            .run_ids
            .len();
        assert_eq!(provider_ids, 1, "one Run");
        let hold = run_hold(&state, "pooled-rotate").unwrap();
        assert_eq!(
            state.intake.run(&hold.id).unwrap().unwrap().account,
            Some(AccountRef::new("rotate", "b"))
        );
        until_released(&state).await;

        // A is skipped until its reset ...
        now.store(START + 10, Ordering::SeqCst);
        create_mission(&state, "pooled-rotate-3");
        start_mission_by_id(&state, "pooled-rotate-3").await;
        wait_for_done(&state, "pooled-rotate-3").await;
        assert_eq!(token("pooled-rotate-3"), "fake-rotate-b-0451");
        until_released(&state).await;

        // ... and taken again after it, being the least recently used.
        now.store(POOLED_RESET + 1, Ordering::SeqCst);
        create_mission(&state, "pooled-rotate-4");
        start_mission_by_id(&state, "pooled-rotate-4").await;
        wait_for_done(&state, "pooled-rotate-4").await;
        assert_eq!(token("pooled-rotate-4"), "fake-rotate-limited-a-0451");
    }

    #[tokio::test]
    async fn an_unauthorized_codex_error_marks_the_account_sign_in_needed() {
        let root = tempfile::tempdir().unwrap();
        let loadouts = r#"
[pool.refused]
handler = "mock-pooled"
[pool.refused.account.a]
kind = "claude-oauth-token"
secret = "refused-signin-a"
[pool.refused.account.b]
kind = "claude-oauth-token"
secret = "refused-b"
"#;
        let (state, now, _) = pooled_state(root.path(), "", "", loadouts);
        create_mission(&state, "pooled-signin");
        start_mission_by_id(&state, "pooled-signin").await;
        wait_for_state(&state, "pooled-signin", MissionState::Parked).await;
        let refused = account(&state, "refused", "a");
        assert_eq!(refused.sign_in_needed.as_deref(), Some("401 Unauthorized"));
        assert_eq!(refused.limited_until, None, "no wait lifts it");
        assert!(refused.active.is_empty(), "the account is freed");
        assert_eq!(
            events(&state, "sign_in_needed")[0].detail[TimelineDetailKey::Next],
            "resume on another account",
            "the Mission moves as it does for a limit"
        );
        schedule_parked_once(&state).await;
        wait_for_done(&state, "pooled-signin").await;
        assert_eq!(
            calls("pooled-signin").last().unwrap().2["CLAUDE_CODE_OAUTH_TOKEN"],
            "fake-refused-b-0451"
        );
        until_released(&state).await;

        // Long after any fallback wait the account is still passed over.
        now.store(POOLED_RESET + 86_400, Ordering::SeqCst);
        create_mission(&state, "pooled-signin-2");
        start_mission_by_id(&state, "pooled-signin-2").await;
        wait_for_done(&state, "pooled-signin-2").await;
        assert_eq!(token("pooled-signin-2"), "fake-refused-b-0451");
        assert!(account(&state, "refused", "a").sign_in_needed.is_some());
    }

    #[tokio::test]
    async fn a_codex_limit_retries_the_mission_on_another_account_with_a_hand_off() {
        let root = tempfile::tempdir().unwrap();
        let loadouts = r#"
[pool.codex-team]
handler = "mock-pooled"
[pool.codex-team.account.a]
kind = "codex-access-token"
secret = "codex-limited-a"
[pool.codex-team.account.b]
kind = "codex-access-token"
secret = "codex-b"
"#;
        let (state, _now, logins) = pooled_state(root.path(), "", "", loadouts);
        create_mission(&state, "pooled-codex");
        start_mission_by_id(&state, "pooled-codex").await;
        tokio::time::timeout(Duration::from_secs(60), async {
            while state
                .missions
                .lock()
                .unwrap()
                .get("pooled-codex")
                .unwrap()
                .state
                != MissionState::Queued
            {
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        })
        .await
        .expect("the limited Mission is queued again");
        let first = run_hold(&state, "pooled-codex").unwrap();
        // The Mission is queued again before the run it replaces is closed.
        tokio::time::timeout(Duration::from_secs(60), async {
            while state.intake.run(&first.id).unwrap().unwrap().status != RunStatus::Ended {
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        })
        .await
        .expect("the limited attempt is closed");
        schedule_queued_once(&state).await;
        wait_for_done(&state, "pooled-codex").await;
        let made = calls("pooled-codex");
        assert_eq!(
            made.iter().map(|call| call.1).collect::<Vec<_>>(),
            ["start", "start"],
            "a new run, not a resume"
        );
        let homes: Vec<String> = made
            .iter()
            .map(|call| call.2["CODEX_HOME"].clone())
            .collect();
        assert_ne!(homes[0], homes[1], "each account has its own CODEX_HOME");
        assert!(homes[1].ends_with("codex-team--b"), "{homes:?}");
        assert!(
            made[1]
                .3
                .iter()
                .any(|line| line.contains("continues an earlier run")),
            "the new run is told it continues one"
        );
        assert_eq!(logins.lock().unwrap().homes.len(), 2);
        assert_eq!(
            fs::read_to_string(Path::new(&homes[1]).join("config.toml")).unwrap(),
            CODEX_CONFIG,
            "the login stays in the home, out of the OS keyring"
        );
        let second = run_hold(&state, "pooled-codex").unwrap();
        assert_eq!(second.number, 2);
        assert_eq!(
            state.intake.run(&second.id).unwrap().unwrap().account,
            Some(AccountRef::new("codex-team", "b"))
        );
        assert_eq!(
            events(&state, "limited")[0].detail[TimelineDetailKey::Next],
            "new run on another account"
        );
        until_released(&state).await;
        // The Mission is over: its homes go at the next check-in.
        tend(&state);
        assert!(!Path::new(&homes[0]).exists() && !Path::new(&homes[1]).exists());
    }

    #[tokio::test]
    async fn a_run_on_a_sealed_login_has_its_own_home_and_what_it_renews_comes_back() {
        use base64::Engine as _;
        let root = tempfile::tempdir().unwrap();
        let (state, other) = login_state(root.path(), &["own", "other"]);
        run(&state, "login-1").await;
        let made = calls("login-1");
        let home = made[0].2["HOME"].clone();
        assert!(home.ends_with("free--shared"), "{home}");
        assert!(Path::new(&home).starts_with(root.path()), "{home}");
        if cfg!(windows) {
            assert_eq!(made[0].2["USERPROFILE"], home);
        }
        let file = Path::new(&home).join(LOGIN_FILE);
        assert_eq!(fs::read_to_string(&file).unwrap(), LOGIN_TEXT);
        assert_eq!(
            state
                .intake
                .run(&run_hold(&state, "login-1").unwrap().id)
                .unwrap()
                .unwrap()
                .account,
            Some(AccountRef::new("free", "shared"))
        );

        // The harness renews: the next poll seals it for the other Station too.
        let renewed = r#"{"refresh_token":"renewed-0451","expires_at":1790200000}"#;
        fs::write(&file, renewed).unwrap();
        super::super::super::logins::tend(&state);
        let text = base64::engine::general_purpose::STANDARD;
        assert!(opened_login(&other).contains(&text.encode(renewed)));
        let login = account(&state, "free", "shared").login.unwrap();
        assert_eq!(login.revision, 2);
        assert_eq!(login.expires_at, Some(1_790_200_000.0));

        // The Mission is over: its home goes at the next check-in, and nothing stays.
        tend(&state);
        assert!(!Path::new(&home).exists());
        assert!(!Path::new(&home).parent().unwrap().exists());
    }

    /// The sweep after a restart knows no live session yet: the Registry says which charges go on.
    #[tokio::test]
    async fn the_home_of_a_charge_that_has_a_run_outlives_a_restart() {
        use crate::directorates::registry::charges::ChargeUpdate;
        use crate::directorates::registry::ledgers::charge_run_key;
        let root = tempfile::tempdir().unwrap();
        let (state, _other) = login_state(root.path(), &["own", "other"]);
        let homes = state.station.credentials.accounts.homes().unwrap();
        let home = |scope: &str| {
            let home = homes.join(path_component(&charge_run_key(scope)));
            fs::create_dir_all(&home).unwrap();
            fs::write(home.join(HOME_MARKER), "").unwrap();
            home
        };
        let (kept, over) = (home("m"), home("operation:over"));
        let ttl = std::time::Duration::from_secs(60);
        let m = state
            .intake
            .claim_charge("m", "0014", &state.station_id, ttl)
            .unwrap();
        let change = |update| {
            state
                .intake
                .update_charge("m", &state.station_id, m.fence, None, update)
                .unwrap()
        };
        change(ChargeUpdate::default().run("codex", "thread-1"));
        tend(&state);
        assert!(kept.exists());
        assert!(!over.exists());

        let mut forgotten = ChargeUpdate::default();
        forgotten.run = Some(None);
        change(forgotten);
        tend(&state);
        assert!(!kept.exists());
    }

    /// The Station's part of being told at once: no poll of this test's looks at the home.
    #[cfg(feature = "publisher")]
    #[tokio::test]
    async fn a_station_told_that_a_login_moved_writes_it_over_its_runs_files() {
        use crate::bounds::Limit;
        use crate::directorates::q::logins::LoginFiles;
        let root = tempfile::tempdir().unwrap();
        let (state, other) = login_state(root.path(), &["own", "other"]);
        run(&state, "login-told").await;
        let home = calls("login-told")[0].2["HOME"].clone();
        let file = Path::new(&home).join(LOGIN_FILE);
        assert_eq!(fs::read_to_string(&file).unwrap(), LOGIN_TEXT);

        let renewed = r#"{"refresh_token":"renewed-0451","expires_at":1790200000}"#;
        let theirs = root.path().join("theirs");
        let written = theirs.join(LOGIN_FILE);
        fs::create_dir_all(written.parent().unwrap()).unwrap();
        fs::write(&written, renewed).unwrap();
        let login = LoginFiles::read(&theirs, &[LOGIN_FILE.to_owned()], Limit::UNBOUNDED).unwrap();
        let account = AccountRef::new("free", "shared");
        let name = crate::directorates::q::login_standing::sealed_name(&account);
        let now = state.clock.now() as f64;
        assert_eq!(other.replace(&name, &login.to_value(), 1, now).unwrap(), 2);
        assert_eq!(fs::read_to_string(&file).unwrap(), LOGIN_TEXT);

        super::super::super::logins::told(&state, &account);
        assert_eq!(fs::read_to_string(&file).unwrap(), renewed);
    }

    /// A reader that names one account for every copy, or cannot answer.
    struct Switch(std::sync::atomic::AtomicBool);

    impl crate::directorates::q::logins::AccountReader for Switch {
        fn account_of(
            &self,
            _login: &crate::directorates::q::logins::LoginFiles,
        ) -> Result<Option<String>, crate::directorates::q::logins::ReadFailure> {
            if self.0.load(std::sync::atomic::Ordering::SeqCst) {
                return Err(crate::directorates::q::logins::ReadFailure::Unavailable(
                    "the provider is down".to_owned(),
                ));
            }
            Ok(Some("acct-a".to_owned()))
        }
    }

    /// A reader that takes a second over a copy that asks for it.
    #[derive(Default)]
    struct Slow {
        began: std::sync::atomic::AtomicBool,
        answered: std::sync::atomic::AtomicBool,
    }

    impl crate::directorates::q::logins::AccountReader for Slow {
        fn account_of(
            &self,
            login: &crate::directorates::q::logins::LoginFiles,
        ) -> Result<Option<String>, crate::directorates::q::logins::ReadFailure> {
            use std::sync::atomic::Ordering;
            let slow = login
                .get(LOGIN_FILE)
                .is_some_and(|bytes| bytes.windows(9).any(|window| window == b"slow-0451"));
            if slow {
                self.began.store(true, Ordering::SeqCst);
                std::thread::sleep(std::time::Duration::from_secs(1));
                self.answered.store(true, Ordering::SeqCst);
            }
            Ok(Some("acct-a".to_owned()))
        }
    }

    #[tokio::test]
    async fn a_slow_look_at_one_home_holds_up_no_other() {
        use std::sync::atomic::Ordering;
        let root = tempfile::tempdir().unwrap();
        let slow = Arc::new(Slow::default());
        let (state, _other, _clock) =
            login_state_with(root.path(), &["own", "other"], Some(slow.clone()));
        run(&state, "login-slow-a").await;
        run(&state, "login-slow-b").await;
        let home = |mission: &str| calls(mission)[0].2["HOME"].clone();
        let (first, second) = (home("login-slow-a"), home("login-slow-b"));
        fs::write(
            Path::new(&first).join(LOGIN_FILE),
            r#"{"refresh_token":"slow-0451","expires_at":1790200000}"#,
        )
        .unwrap();
        let looking = {
            let state = state.clone();
            std::thread::spawn(move || super::super::super::logins::tend(&state))
        };
        while !slow.began.load(Ordering::SeqCst) {
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        let desk = &state.station.credentials.accounts.logins;
        assert_eq!(desk.waiting_copy(Path::new(&second)), None);
        assert_eq!(
            super::super::super::logins::stale_note(&state, "login-slow-b"),
            None
        );
        assert!(!slow.answered.load(Ordering::SeqCst), "they waited for it");
        looking.join().unwrap();
        assert_eq!(account(&state, "free", "shared").login.unwrap().revision, 2);
    }

    #[tokio::test]
    async fn a_renewed_login_whose_account_could_not_be_read_outlives_its_runs_end() {
        use std::sync::atomic::Ordering;
        let root = tempfile::tempdir().unwrap();
        let down = Arc::new(Switch(std::sync::atomic::AtomicBool::new(false)));
        let (state, _other, clock) =
            login_state_with(root.path(), &["own", "other"], Some(down.clone()));
        run(&state, "login-wait-a").await;
        let home = calls("login-wait-a")[0].2["HOME"].clone();
        let file = Path::new(&home).join(LOGIN_FILE);
        let renewed = r#"{"refresh_token":"renewed-0451","expires_at":1790200000}"#;
        fs::write(&file, renewed).unwrap();

        // The provider cannot answer when the Run ends: the home stays, the Registry is as it was.
        down.0.store(true, Ordering::SeqCst);
        super::super::super::logins::tend(&state);
        tend(&state);
        assert_eq!(
            fs::read_to_string(&file).unwrap(),
            renewed,
            "the home keeps the renewed copy"
        );
        assert_eq!(account(&state, "free", "shared").login.unwrap().revision, 1);

        // Asked again too soon, the provider is not asked and the home stays.
        tend(&state);
        assert!(file.exists());

        // The provider answers at a later look: the copy goes back, and the home goes at the next check-in.
        down.0.store(false, Ordering::SeqCst);
        clock.fetch_add(120, Ordering::SeqCst);
        tend(&state);
        assert_eq!(account(&state, "free", "shared").login.unwrap().revision, 2);
        tend(&state);
        assert!(!Path::new(&home).exists());
    }

    #[tokio::test]
    async fn a_renewed_login_that_could_never_be_read_is_dropped_with_its_home_after_the_limit() {
        use std::sync::atomic::Ordering;
        let root = tempfile::tempdir().unwrap();
        let down = Arc::new(Switch(std::sync::atomic::AtomicBool::new(false)));
        let (state, _other, clock) =
            login_state_with(root.path(), &["own", "other"], Some(down.clone()));
        run(&state, "login-wait-b").await;
        let home = calls("login-wait-b")[0].2["HOME"].clone();
        fs::write(
            Path::new(&home).join(LOGIN_FILE),
            r#"{"refresh_token":"renewed-0451","expires_at":1790200000}"#,
        )
        .unwrap();
        down.0.store(true, Ordering::SeqCst);
        super::super::super::logins::tend(&state);
        tend(&state);
        assert!(Path::new(&home).exists());
        let shipped = state.station.limits().accounts.login_read_keep;
        clock.fetch_add(shipped.0.as_secs() as i64 + 1, Ordering::SeqCst);
        super::super::super::logins::tend(&state);
        tend(&state);
        assert!(!Path::new(&home).exists(), "the limit ends the wait");
    }

    /// `[accounts] login_read_retry` and `login_read_keep` say when the provider is asked again and
    /// how long the home of a Mission that is over waits for its answer.
    #[tokio::test]
    async fn the_wait_for_a_login_s_account_follows_the_accounts_settings() {
        use std::sync::atomic::Ordering;
        let root = tempfile::tempdir().unwrap();
        let down = Arc::new(Switch(std::sync::atomic::AtomicBool::new(false)));
        let (mut state, _other, clock) =
            login_state_with(root.path(), &["own", "other"], Some(down.clone()));
        let mut limits = state.station.limits().clone();
        limits.accounts.login_read_retry = crate::Seconds::new(5);
        limits.accounts.login_read_keep = crate::Seconds::new(20);
        state.station = state.station.clone().into_builder().limits(limits).build();
        let renew = |home: &str, login: &str| {
            fs::write(Path::new(home).join(LOGIN_FILE), login).unwrap();
        };

        // Asked again after 5 seconds, where the shipped wait is a minute.
        run(&state, "login-wait-c").await;
        let home = calls("login-wait-c")[0].2["HOME"].clone();
        renew(
            &home,
            r#"{"refresh_token":"renewed-0451","expires_at":1790200000}"#,
        );
        down.0.store(true, Ordering::SeqCst);
        super::super::super::logins::tend(&state);
        down.0.store(false, Ordering::SeqCst);
        super::super::super::logins::tend(&state);
        assert_eq!(account(&state, "free", "shared").login.unwrap().revision, 1);
        clock.fetch_add(6, Ordering::SeqCst);
        super::super::super::logins::tend(&state);
        assert_eq!(account(&state, "free", "shared").login.unwrap().revision, 2);
        tend(&state);
        assert!(!Path::new(&home).exists());

        // The home goes after 20 seconds, where the shipped wait is an hour.
        run(&state, "login-wait-d").await;
        let home = calls("login-wait-d")[0].2["HOME"].clone();
        renew(
            &home,
            r#"{"refresh_token":"renewed-0452","expires_at":1790300000}"#,
        );
        down.0.store(true, Ordering::SeqCst);
        tend(&state);
        assert!(Path::new(&home).exists());
        clock.fetch_add(21, Ordering::SeqCst);
        tend(&state);
        assert!(!Path::new(&home).exists(), "the setting ends the wait");
    }

    /// The Run is over and the Station restarts while the provider is down: the renewed login is
    /// still in the home, the wait goes on from where it began, and the next answer keeps it.
    #[tokio::test]
    async fn a_renewed_login_waiting_on_its_account_survives_the_runs_end_and_a_station_restart() {
        use std::sync::atomic::Ordering;
        let root = tempfile::tempdir().unwrap();
        let down = Arc::new(Switch(std::sync::atomic::AtomicBool::new(false)));
        let (state, _other, clock) =
            login_state_with(root.path(), &["own", "other"], Some(down.clone()));
        run(&state, "login-wait-e").await;
        let home = calls("login-wait-e")[0].2["HOME"].clone();
        let file = Path::new(&home).join(LOGIN_FILE);
        let renewed = r#"{"refresh_token":"renewed-0451","expires_at":1790200000}"#;
        fs::write(&file, renewed).unwrap();
        down.0.store(true, Ordering::SeqCst);
        tend(&state);
        assert_eq!(fs::read_to_string(&file).unwrap(), renewed);

        // The same state directory under a Station that remembers nothing, the provider still down.
        let restarted = |state: &DaemonState| {
            let mut restarted = state.clone();
            let vault = state.station.credentials.accounts.logins.vault().unwrap();
            restarted.station.credentials.accounts.logins =
                super::super::super::logins::LoginDesk::builder()
                    .vault(vault.clone())
                    .account_reader(down.clone())
                    .build();
            super::super::super::logins::recover(&restarted);
            restarted
        };
        clock.fetch_add(1_800, Ordering::SeqCst);
        let second = restarted(&state);
        tend(&second);
        assert_eq!(
            fs::read_to_string(&file).unwrap(),
            renewed,
            "neither the restart nor the sweep takes the only working login"
        );
        assert_eq!(
            account(&second, "free", "shared").login.unwrap().revision,
            1
        );

        // It answers after another restart: the login reaches the Registry, then the home goes.
        down.0.store(false, Ordering::SeqCst);
        clock.fetch_add(120, Ordering::SeqCst);
        let third = restarted(&second);
        assert_eq!(account(&third, "free", "shared").login.unwrap().revision, 2);
        tend(&third);
        assert!(!Path::new(&home).exists());
    }

    /// A restart does not start the wait again: it ends `login_read_keep` after it began.
    #[tokio::test]
    async fn a_station_restart_does_not_lengthen_the_wait_for_a_login_s_account() {
        use std::sync::atomic::Ordering;
        let root = tempfile::tempdir().unwrap();
        let down = Arc::new(Switch(std::sync::atomic::AtomicBool::new(false)));
        let (state, _other, clock) =
            login_state_with(root.path(), &["own", "other"], Some(down.clone()));
        run(&state, "login-wait-f").await;
        let home = calls("login-wait-f")[0].2["HOME"].clone();
        fs::write(
            Path::new(&home).join(LOGIN_FILE),
            r#"{"refresh_token":"renewed-0451","expires_at":1790200000}"#,
        )
        .unwrap();
        down.0.store(true, Ordering::SeqCst);
        tend(&state);
        clock.fetch_add(3_000, Ordering::SeqCst);
        let mut restarted = state.clone();
        let vault = state.station.credentials.accounts.logins.vault().unwrap();
        restarted.station.credentials.accounts.logins =
            super::super::super::logins::LoginDesk::builder()
                .vault(vault.clone())
                .account_reader(down.clone())
                .build();
        super::super::super::logins::recover(&restarted);
        tend(&restarted);
        assert!(Path::new(&home).exists());
        clock.fetch_add(601, Ordering::SeqCst);
        tend(&restarted);
        assert!(!Path::new(&home).exists(), "an hour from the first wait");
    }

    #[tokio::test]
    async fn a_station_the_login_does_not_name_does_not_take_the_account() {
        let root = tempfile::tempdir().unwrap();
        let (state, other) = login_state(root.path(), &["other"]);
        let before = opened_login(&other);
        create_mission(&state, "login-2");
        let reason = refused_start(&state, "login-2").await;
        assert!(reason.contains("free"), "{reason}");
        assert!(calls("login-2").is_empty(), "its harness never started");
        assert_eq!(
            account(&state, "free", "shared").active.len(),
            0,
            "no claim was left behind"
        );
        assert_eq!(opened_login(&other), before);
    }

    #[tokio::test]
    async fn a_person_is_needed_and_the_account_is_passed_over() {
        let root = tempfile::tempdir().unwrap();
        let (state, _) = login_state(root.path(), &["own"]);
        state
            .intake
            .change_login(&AccountRef::new("free", "shared"), &mut |login| {
                login.as_mut().unwrap().needs_person = Some("a person must log in".to_owned());
            })
            .unwrap();
        create_mission(&state, "login-3");
        let reason = refused_start(&state, "login-3").await;
        assert!(reason.contains("free"), "{reason}");
        assert!(calls("login-3").is_empty(), "its harness never started");
    }

    /// Why a Mission that should not start did not.
    async fn refused_start(state: &DaemonState, id: &str) -> String {
        let Err(refused) = start_mission(
            axum::extract::State(state.clone()),
            axum::extract::Path(id.to_owned()),
            axum::Json(StartMission {
                working_directory: None,
                initial_context: Vec::new(),
                environment: BTreeMap::new(),
            }),
        )
        .await
        else {
            panic!("{id} started");
        };
        refused.1.0.error.clone()
    }

    const CODEX_ONE: &str = r#"
[pool.solo]
handler = "mock-pooled"
[pool.solo.account.only]
kind = "codex-access-token"
secret = "race-only"
"#;

    #[tokio::test]
    async fn a_check_in_during_a_slow_hand_over_keeps_the_new_claim() {
        let root = tempfile::tempdir().unwrap();
        let (state, _now, logins) = pooled_state(root.path(), "", "", CODEX_ONE);
        let (watcher, kept) = (state.clone(), Arc::new(Mutex::new(None)));
        let seen = kept.clone();
        logins.lock().unwrap().during = Some(Arc::new(move || {
            tend(&watcher);
            let claimed = watcher.intake.accounts().unwrap().iter().any(|account| {
                account
                    .live_claims(START as f64)
                    .any(|claim| claim.mission == "pooled-race")
            });
            *seen.lock().unwrap() = Some(claimed);
        }));
        create_mission(&state, "pooled-race");
        start_mission_by_id(&state, "pooled-race").await;
        wait_for_done(&state, "pooled-race").await;
        assert_eq!(
            *kept.lock().unwrap(),
            Some(true),
            "the check-in renewed the claim being handed over"
        );
    }

    #[test]
    fn a_check_in_counts_a_run_again_whose_claim_lapsed_while_the_host_slept() {
        let root = tempfile::tempdir().unwrap();
        let (state, _now, _) = pooled_state(root.path(), "", "", CODEX_ONE);
        let on_it = || {
            let accounts = state.intake.accounts().unwrap();
            let claims = accounts.iter().flat_map(|account| &account.active);
            claims
                .map(|claim| claim.mission.clone())
                .collect::<Vec<_>>()
        };
        // Its harness goes on with the account, and the Registry holds no claim for it any more.
        super::super::testing::hold(&state, "slept", AccountRef::new("solo", "only"));
        assert!(on_it().is_empty());
        tend(&state);
        assert_eq!(on_it(), ["slept"]);
        release(&state, "slept");
        tend(&state);
        assert!(on_it().is_empty(), "it ended, and is not claimed for again");
    }

    #[test]
    fn a_reattached_run_takes_its_recorded_account_even_past_its_limit() {
        let root = tempfile::tempdir().unwrap();
        let loadouts = "[pool.solo]\nhandler = \"mock-pooled\"\n[pool.solo.account.only]\n\
                        kind = \"claude-oauth-token\"\nmax_concurrent = 1\n";
        let (state, _now, _) = pooled_state(root.path(), "", "", loadouts);
        let pool = crate::directorates::q::LoadoutCatalog::from_text(
            crate::bootstrap::format::Format::Toml,
            loadouts,
        )
        .unwrap();
        let pool = pool.pool("solo").unwrap().clone();
        state
            .intake
            .claim_account(
                &AccountClaimRequest::new(
                    &pool,
                    "elsewhere",
                    "other",
                    crate::directorates::registry::store::DEFAULT_LEASE,
                ),
                START as f64,
            )
            .unwrap()
            .unwrap();
        create_mission(&state, "pooled-reattach");
        let mission = state
            .missions
            .lock()
            .unwrap()
            .get("pooled-reattach")
            .unwrap()
            .clone();
        let record = state
            .intake
            .open_run(
                crate::directorates::registry::runs::NewRun::builder(
                    "record-reattach",
                    "pooled-reattach",
                    "test",
                )
                .account(AccountRef::new("solo", "only"))
                .build(),
                crate::directorates::registry::store::DEFAULT_LEASE,
            )
            .unwrap();
        reattach(&state, &mission, &record);
        assert_eq!(
            held(&state, "pooled-reattach"),
            Some(AccountRef::new("solo", "only"))
        );
        tend(&state);
        let only = account(&state, "solo", "only");
        let missions: Vec<_> = only
            .live_claims(START as f64)
            .map(|claim| claim.mission.as_str())
            .collect();
        assert_eq!(
            missions,
            ["other", "pooled-reattach"],
            "counted past max_concurrent, and kept by the check-in"
        );
        let reclaimed = events(&state, "reclaimed");
        assert_eq!(reclaimed.len(), 1);
        assert!(reclaimed[0].detail[TimelineDetailKey::Note].contains("past max_concurrent"));
    }

    #[tokio::test]
    async fn a_claude_run_is_not_resumed_on_a_config_dir_account_but_tried_again() {
        let root = tempfile::tempdir().unwrap();
        let loadouts = r#"
[pool.mixed]
handler = "mock-pooled"
[pool.mixed.account.a]
kind = "claude-oauth-token"
secret = "mixed-limited-a"
[pool.mixed.account.b]
kind = "config-dir"
dir = "/logins/b"
env = "MOCK_CONFIG_DIR"
"#;
        let (state, _now, _) = pooled_state(root.path(), "", "", loadouts);
        create_mission(&state, "pooled-mixed");
        start_mission_by_id(&state, "pooled-mixed").await;
        wait_for_state(&state, "pooled-mixed", MissionState::Queued).await;
        assert_eq!(
            events(&state, "limited")[0].detail[TimelineDetailKey::Next],
            "new run on another account",
            "b's directory holds none of a's transcript"
        );
    }

    /// A seeded transcript is written into the home the harness reads: never into another
    /// account's `config-dir`, which is a person's login directory kept across Runs.
    #[test]
    fn a_config_dir_account_takes_no_seeded_transcript_unless_the_earlier_run_used_it() {
        let root = tempfile::tempdir().unwrap();
        let loadouts = r#"
[pool.seed]
handler = "mock-pooled"
[pool.seed.account.a]
kind = "config-dir"
dir = "/logins/a"
env = "MOCK_CONFIG_DIR"
[pool.seed.account.b]
kind = "config-dir"
dir = "/logins/b"
env = "MOCK_CONFIG_DIR"
[pool.seed.account.t]
kind = "claude-oauth-token"
secret = "seed-t"
"#;
        let (state, _now, _) = pooled_state(root.path(), "", "", loadouts);
        let on = |mission: &str, account: &str, earlier: Option<&str>| {
            create_mission(&state, mission);
            let held = state.missions.lock().unwrap().get(mission).unwrap().clone();
            let record = state
                .intake
                .open_run(
                    crate::directorates::registry::runs::NewRun::builder(
                        format!("record-{mission}"),
                        mission,
                        "test",
                    )
                    .account(AccountRef::new("seed", account))
                    .build(),
                    crate::directorates::registry::store::DEFAULT_LEASE,
                )
                .unwrap();
            reattach(&state, &held, &record);
            takes_transcript(
                &state,
                mission,
                earlier.map(|name| AccountRef::new("seed", name)).as_ref(),
            )
        };
        assert!(!on("seed-moved", "b", Some("a")), "another config-dir");
        assert!(!on("seed-first", "b", None), "no account to compare with");
        assert!(on("seed-same", "b", Some("b")), "the account it used");
        assert!(
            on("seed-token", "t", Some("a")),
            "a token shares the harness's home"
        );
        assert!(
            takes_transcript(&state, "seed-nobody", None),
            "no pool, no account"
        );
    }

    #[tokio::test]
    async fn a_limit_keeps_an_account_out_no_longer_than_the_horizon() {
        let root = tempfile::tempdir().unwrap();
        let loadouts = "[pool.short]\nhandler = \"mock-pooled\"\n[pool.short.account.a]\n\
                        kind = \"claude-oauth-token\"\nsecret = \"short-limited-a\"\n";
        let (mut state, _now, _) = pooled_state(root.path(), "", "", loadouts);
        let mut limits = crate::station::limits::StationLimits::default();
        limits.accounts.limit_horizon = crate::Seconds::new(60);
        state.station = state.station.clone().into_builder().limits(limits).build();
        create_mission(&state, "pooled-short");
        start_mission_by_id(&state, "pooled-short").await;
        wait_for_state(&state, "pooled-short", MissionState::Parked).await;
        assert_eq!(
            account(&state, "short", "a").limited_until,
            Some((START + 60) as f64),
            "the reported reset is an hour away; the horizon is a minute"
        );
    }

    #[tokio::test]
    async fn a_mission_outside_any_operation_rotates_by_default() {
        let root = tempfile::tempdir().unwrap();
        let loadouts = r#"
[pool.free]
handler = "mock-pooled"
[pool.free.account.a]
kind = "claude-oauth-token"
secret = "free-limited-a"
[pool.free.account.b]
kind = "claude-oauth-token"
secret = "free-b"
"#;
        let (state, _now, _) = pooled_state(root.path(), "", "", loadouts);
        state
            .missions
            .lock()
            .unwrap()
            .create(
                MissionId::try_new("pooled-free").unwrap(),
                None,
                "work outside any Operation".to_owned(),
                Some("007".to_owned()),
                None,
            )
            .unwrap();
        let Ok(_) = start_mission(
            axum::extract::State(state.clone()),
            axum::extract::Path("pooled-free".to_owned()),
            axum::Json(StartMission {
                working_directory: Some(root.path().join("checkout").display().to_string()),
                initial_context: Vec::new(),
                environment: BTreeMap::new(),
            }),
        )
        .await
        else {
            panic!("the Mission starts");
        };
        wait_for_state(&state, "pooled-free", MissionState::Parked).await;
        assert_eq!(
            state
                .missions
                .lock()
                .unwrap()
                .get("pooled-free")
                .unwrap()
                .parked_until,
            Some(START),
            "rotated: parked only until the next pass, not until the reset"
        );
    }

    #[test]
    fn a_routed_codex_key_is_kept_in_a_home_of_its_own_and_never_the_users() {
        let root = tempfile::tempdir().unwrap();
        let (state, _now, logins) = pooled_state(
            root.path(),
            "",
            "",
            &gateway_pool("claude", false, GATEWAY_ONE),
        );
        let ambient = root.path().join("ambient");
        fs::create_dir_all(ambient.join(".codex")).unwrap();
        fs::write(ambient.join(".codex/auth.json"), "{\"ambient\": true}").unwrap();
        let mut environment = env_of(&[
            ("OPENAI_API_KEY", "route-key-canary"),
            ("OPENAI_BASE_URL", "http://127.0.0.1:9"),
            ("HOME", &ambient.display().to_string()),
        ]);
        route_home(&state, "route-mission", "007", &mut environment).expect("a home is made");
        let home = PathBuf::from(&environment["CODEX_HOME"]);
        assert!(home.starts_with(root.path().join("homes")), "{home:?}");
        assert!(!home.starts_with(&ambient));
        assert_eq!(logins.lock().unwrap().homes, std::slice::from_ref(&home));
        assert_eq!(
            fs::read_to_string(home.join("login")).unwrap(),
            "route-key-canary",
            "only the route's key is saved there"
        );
        let configuration = fs::read_to_string(home.join("config.toml")).unwrap();
        assert!(
            configuration.contains("openai_base_url = \"http://127.0.0.1:9\""),
            "{configuration}"
        );
        for gone in ["OPENAI_API_KEY", "CODEX_API_KEY", "OPENAI_BASE_URL"] {
            assert!(!environment.contains_key(gone), "{gone}: {environment:?}");
        }
        assert_eq!(
            fs::read_to_string(ambient.join(".codex/auth.json")).unwrap(),
            "{\"ambient\": true}",
            "the user's own login is left as it was"
        );
        // A route that holds no key keeps its environment.
        let mut keyless = env_of(&[("HOME", "/h")]);
        route_home(&state, "route-mission", "007", &mut keyless).unwrap();
        assert_eq!(keyless, env_of(&[("HOME", "/h")]));
    }

    #[test]
    fn a_routed_codex_run_is_refused_when_its_home_cannot_be_made() {
        let root = tempfile::tempdir().unwrap();
        let (mut state, _now, _logins) = pooled_state(
            root.path(),
            "",
            "",
            &gateway_pool("claude", false, GATEWAY_ONE),
        );
        let blocked = root.path().join("not-a-directory");
        fs::write(&blocked, b"").unwrap();
        state.station = state
            .station
            .clone()
            .into_builder()
            .account_homes(blocked.join("homes"))
            .build();
        let mut environment = env_of(&[("OPENAI_API_KEY", "route-key-canary")]);
        let refused = route_home(&state, "route-mission", "007", &mut environment)
            .expect_err("no home, no run");
        assert!(
            refused.contains("could not be made") && !refused.contains("route-key-canary"),
            "{refused}"
        );
        assert!(
            !environment.contains_key("CODEX_HOME"),
            "no fallback to the user's own home"
        );
    }

    #[test]
    fn only_a_codex_route_with_a_key_variable_gets_a_home() {
        let keys = |names: &[&str]| {
            names
                .iter()
                .map(|name| (*name).to_owned())
                .collect::<Vec<_>>()
        };
        assert!(route_holds_codex_key("codex", keys(&["OPENAI_API_KEY"])));
        assert!(route_holds_codex_key(
            "codex",
            keys(&["OTHER", "CODEX_API_KEY"])
        ));
        assert!(!route_holds_codex_key("codex", keys(&["OTHER"])));
        assert!(!route_holds_codex_key("claude", keys(&["OPENAI_API_KEY"])));
    }
}
