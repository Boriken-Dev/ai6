//! A pool or one of its accounts under a new name, or an account in another pool. The Registry moves what it keeps
//! of it (the sealed login with its Stations, limit, standing and Runs) and every stored record that names it is
//! rewritten, or nothing changes.

use ai6::directorates::q::account_pool;
use ai6::directorates::q::secret_use::SecretPlace;
pub use ai6::wire::pools::{RenameAccount, RenamePool};
use ai6::{
    AccountRef, ConfigRecord, ConfigScope, RegistryBackend, RenameError, Renaming, RosterErrorKind,
    RosterHold, StoredRecord,
};
use axum::Json;
use axum::extract::{Path, State};
use axum::http::{HeaderMap, StatusCode};
use guatiao::{List, Map, TryAsMut, TryAsRef, Value};

use crate::{ApiError, Gateway, authorize_resource_action, bearer, resolve_user, unix_timestamp};

/// The pool records are configuration: changing their names takes what editing them takes.
const RESOURCE: &str = "config:pool";
const MANAGE: &str = "config.manage";

/// `POST /v1/user/pools/{pool}/rename`: gives a pool a new name. Needs `config.manage` on `config:pool`; audited
/// (`pool.rename`) first. `409` while a Run holds one of its logins or when the new name is taken.
pub(crate) async fn rename_pool(
    State(gateway): State<Gateway>,
    headers: HeaderMap,
    Path(pool): Path<String>,
    Json(asked): Json<RenamePool>,
) -> Result<StatusCode, ApiError> {
    let renaming = Renaming::Pool {
        from: pool,
        to: asked.to,
    };
    rename(gateway, headers, renaming).await
}

/// `POST /v1/user/pools/{pool}/{account}/rename`: gives an account a new name, moves it to another pool, or both.
/// Needs `config.manage` on `config:pool`; audited (`pool.account.rename`) first. `409` while a Run holds its login
/// or when the new name is taken.
pub(crate) async fn rename_account(
    State(gateway): State<Gateway>,
    headers: HeaderMap,
    Path((pool, account)): Path<(String, String)>,
    Json(asked): Json<RenameAccount>,
) -> Result<StatusCode, ApiError> {
    let renaming = Renaming::Account {
        to: AccountRef::new(
            asked.pool.unwrap_or_else(|| pool.clone()),
            asked.account.unwrap_or_else(|| account.clone()),
        ),
        from: AccountRef::new(pool, account),
    };
    rename(gateway, headers, renaming).await
}

async fn rename(
    gateway: Gateway,
    headers: HeaderMap,
    renaming: Renaming,
) -> Result<StatusCode, ApiError> {
    let person = resolve_user(&gateway, bearer(&headers)?).await?;
    authorize_resource_action(&gateway, person.clone(), RESOURCE.to_owned(), MANAGE).await?;
    let (action, target, unchanged, named) = match &renaming {
        Renaming::Pool { from, to } => (
            "pool.rename",
            format!("{from} -> {to}"),
            from == to,
            is_name(to),
        ),
        Renaming::Account { from, to } => (
            "pool.account.rename",
            format!("{from} -> {to}"),
            from == to,
            is_name(&to.pool) && is_name(&to.account),
        ),
    };
    if !named
        || !gateway
            .config
            .unex()
            .text
            .roster_key_bytes
            .allows(target.len())
    {
        return Err(ApiError::invalid(
            "a name is letters, digits, dots, dashes and underscores".to_owned(),
        ));
    }
    if unchanged {
        return Ok(StatusCode::NO_CONTENT);
    }
    let source = gateway.roster.clone().ok_or_else(ApiError::unavailable)?;
    let registry = gateway.registry.clone().ok_or_else(ApiError::unavailable)?;
    let (read_from, asked) = (source.clone(), renaming.clone());
    let (changes, operations) = tokio::task::spawn_blocking(move || {
        let held = read(read_from.as_ref())?;
        let changes = plan(&held, &asked)?;
        let operations: Vec<String> = held
            .iter()
            .flat_map(|held| held.operations.iter().map(|(key, _)| key.clone()))
            .collect();
        Ok::<_, ApiError>((changes, operations))
    })
    .await
    .map_err(|_| ApiError::internal())??;
    // What is written is judged as any other write of these records is.
    for change in &changes {
        let written: Vec<(ConfigRecord, String, StoredRecord)> = change
            .after
            .iter()
            .filter_map(|(record, key, definition)| {
                definition
                    .clone()
                    .map(|definition| (*record, key.clone(), definition))
            })
            .collect();
        for (_, key, definition) in written.iter().filter(|held| held.0 == ConfigRecord::Pool) {
            account_pool(key, definition)
                .map_err(|reason| ApiError::refused(StatusCode::UNPROCESSABLE_ENTITY, reason))?;
        }
        let leaves =
            crate::roster::judged_under(&gateway, &source, &change.scope, written, None).await?;
        if let Some(reason) = leaves.refusal() {
            return Err(ApiError::refused(StatusCode::UNPROCESSABLE_ENTITY, reason));
        }
    }
    crate::roster::audit(&gateway, &person, RESOURCE, action, &target).await?;
    let actor = crate::actor_of(&person);
    let now = unix_timestamp()?;
    tokio::task::spawn_blocking(move || {
        let _acting = ai6::acting_as(&actor);
        store(
            source.as_ref(),
            registry.as_ref(),
            (&renaming, now),
            &changes,
            &operations,
        )
    })
    .await
    .map_err(|_| ApiError::internal())??;
    Ok(StatusCode::NO_CONTENT)
}

fn is_name(name: &str) -> bool {
    !name.is_empty()
        && !name.starts_with('.')
        && name
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'-' | b'_'))
}

/// Moves what the Registry keeps, then stores the records; a record that is not stored puts everything back.
fn store(
    source: &dyn ai6::ConfigProvider,
    registry: &dyn RegistryBackend,
    (renaming, now): (&Renaming, f64),
    changes: &[ScopeChange],
    operations: &[String],
) -> Result<(), ApiError> {
    registry
        .rename_accounts(renaming, now)
        .map_err(|error| match error {
            RenameError::Held(_) | RenameError::Kept(_) => {
                ApiError::refused(StatusCode::CONFLICT, error.to_string())
            }
            _ => ApiError::internal(),
        })?;
    for (at, change) in changes.iter().enumerate() {
        if let Err(error) = source.change_if(&change.scope, &change.after, &change.before, &[]) {
            for done in &changes[..at] {
                if let Err(error) = source.change_if(&done.scope, &done.before, &done.after, &[]) {
                    tracing::error!(%error, "a record of a rename could not be put back");
                }
            }
            if let Err(error) = registry.rename_accounts(&renaming.reversed(), now) {
                tracing::error!(%error, "a rename could not be put back in the Registry");
            }
            return Err(match error.kind() {
                RosterErrorKind::Conflict => ApiError::refused(
                    StatusCode::CONFLICT,
                    "the records changed meanwhile; try again".to_owned(),
                ),
                RosterErrorKind::ReadOnly => ApiError::refused(
                    StatusCode::CONFLICT,
                    "the configuration is read-only".to_owned(),
                ),
                _ => ApiError::unavailable(),
            });
        }
    }
    if let Renaming::Pool { from, to } = renaming {
        for operation in operations {
            if let Err(error) = move_holds(registry, operation, (from, to)) {
                tracing::error!(%error, operation, "a hold kept the old pool name");
            }
        }
    }
    Ok(())
}

/// A hold on a route names its pool, so it takes the new name too.
fn move_holds(
    registry: &dyn RegistryBackend,
    operation: &str,
    (from, to): (&str, &str),
) -> std::io::Result<()> {
    for hold in registry.holds(operation)? {
        let Some(route) = hold
            .route
            .clone()
            .filter(|route| route.pool.as_deref() == Some(from))
        else {
            continue;
        };
        let mut moved: RosterHold = hold.clone();
        let mut renamed = route.clone();
        renamed.pool = Some(to.to_owned());
        moved.route = Some(renamed);
        registry.put_hold(&moved)?;
        registry.lift_hold(operation, &hold.agent, Some(&route))?;
    }
    Ok(())
}

type Change = (ConfigRecord, String, Option<StoredRecord>);

/// The records of one scope as they will be, and as they were read.
struct ScopeChange {
    scope: ConfigScope,
    after: Vec<Change>,
    before: Vec<Change>,
}

impl ScopeChange {
    fn set(
        &mut self,
        record: ConfigRecord,
        key: &str,
        before: Option<StoredRecord>,
        after: Option<StoredRecord>,
    ) {
        self.before.push((record, key.to_owned(), before));
        self.after.push((record, key.to_owned(), after));
    }
}

type Records = Vec<(String, StoredRecord)>;

/// What one scope holds of the families that name a pool or an account.
struct Held {
    scope: ConfigScope,
    pools: Records,
    agents: Records,
    operations: Records,
    secrets: Records,
}

fn read(source: &dyn ai6::ConfigProvider) -> Result<Vec<Held>, ApiError> {
    let scopes = source.scopes().map_err(|_| ApiError::unavailable())?;
    scopes
        .into_iter()
        .map(|scope| {
            let family = |record: ConfigRecord| -> Result<Records, ApiError> {
                if scope != ConfigScope::Global && !record.station_scoped() {
                    return Ok(Vec::new());
                }
                match source.definitions(record, &scope) {
                    Ok(found) => Ok(found.records),
                    Err(error) if error.kind() == RosterErrorKind::ReadOnly => Ok(Vec::new()),
                    Err(_) => Err(ApiError::unavailable()),
                }
            };
            Ok(Held {
                pools: family(ConfigRecord::Pool)?,
                agents: family(ConfigRecord::Agent)?,
                operations: family(ConfigRecord::Operation)?,
                secrets: family(ConfigRecord::Secret)?,
                scope,
            })
        })
        .collect()
}

fn find<'a>(records: &'a Records, key: &str) -> Option<&'a StoredRecord> {
    records
        .iter()
        .find(|(held, _)| held == key)
        .map(|(_, record)| record)
}

fn accounts(pool: &StoredRecord) -> Option<&Map> {
    pool.get("account").and_then(TryAsRef::<Map>::try_as_ref)
}

fn accounts_mut(pool: &mut StoredRecord) -> Option<&mut Map> {
    TryAsMut::<Map>::try_as_mut(pool.value_mut())?
        .get_mut("account")
        .and_then(TryAsMut::<Map>::try_as_mut)
}

fn declares(pool: &StoredRecord, account: &str) -> bool {
    accounts(pool).is_some_and(|accounts| accounts.get(account).is_some())
}

fn refused(reason: String) -> ApiError {
    ApiError::refused(StatusCode::UNPROCESSABLE_ENTITY, reason)
}

fn taken(what: String) -> ApiError {
    ApiError::refused(StatusCode::CONFLICT, format!("there is already {what}"))
}

/// Each scope's records as `renaming` leaves them.
fn plan(held: &[Held], renaming: &Renaming) -> Result<Vec<ScopeChange>, ApiError> {
    let pool_exists = |name: &str| held.iter().any(|held| find(&held.pools, name).is_some());
    let account_exists = |account: &AccountRef| {
        held.iter().any(|held| {
            find(&held.pools, &account.pool).is_some_and(|pool| declares(pool, &account.account))
        })
    };
    match renaming {
        Renaming::Pool { from, to } => {
            if !pool_exists(from) {
                return Err(ApiError::not_found());
            }
            if pool_exists(to) {
                return Err(taken(format!("a pool {to}")));
            }
        }
        Renaming::Account { from, to } => {
            if !account_exists(from) {
                return Err(ApiError::not_found());
            }
            if account_exists(to) {
                return Err(taken(format!("an account {to}")));
            }
        }
    }
    let mut changes = Vec::new();
    for held in held {
        let mut change = ScopeChange {
            scope: held.scope.clone(),
            after: Vec::new(),
            before: Vec::new(),
        };
        match renaming {
            Renaming::Pool { from, to } => {
                if let Some(pool) = find(&held.pools, from) {
                    change.set(ConfigRecord::Pool, from, Some(pool.clone()), None);
                    change.set(ConfigRecord::Pool, to, None, Some(pool.clone()));
                }
                for (key, agent) in &held.agents {
                    let mut next = agent.clone();
                    if agent_named(&mut next, from, to) {
                        change.set(ConfigRecord::Agent, key, Some(agent.clone()), Some(next));
                    }
                }
                for (key, operation) in &held.operations {
                    let mut next = operation.clone();
                    if operation_named(&mut next, from, to) {
                        change.set(
                            ConfigRecord::Operation,
                            key,
                            Some(operation.clone()),
                            Some(next),
                        );
                    }
                }
            }
            Renaming::Account { from, to } => move_account(held, from, to, &mut change)?,
        }
        for (key, secret) in &held.secrets {
            let mut next = secret.clone();
            if secret_moved(&mut next, renaming) {
                change.set(ConfigRecord::Secret, key, Some(secret.clone()), Some(next));
            }
        }
        if !change.after.is_empty() {
            changes.push(change);
        }
    }
    if let Renaming::Account { from, to } = renaming
        && from.pool != to.pool
    {
        keep_named_pool(held, from)?;
    }
    Ok(changes)
}

/// Refuses a move that would take the last account of a pool a record names: a pool holds at least one.
fn keep_named_pool(held: &[Held], from: &AccountRef) -> Result<(), ApiError> {
    let stays = held.iter().any(|held| {
        find(&held.pools, &from.pool).is_some_and(|pool| {
            accounts(pool).is_some_and(|accounts| accounts.len() > 1)
                || !declares(pool, &from.account)
        })
    });
    if stays {
        return Ok(());
    }
    let pool = &from.pool;
    let named: Vec<String> = held
        .iter()
        .flat_map(|held| {
            let agents = held
                .agents
                .iter()
                .filter(|(_, agent)| agent_named(&mut agent.clone(), pool, pool))
                .map(|(key, _)| format!("the Agent {key}"));
            let operations = held
                .operations
                .iter()
                .filter(|(_, operation)| operation_named(&mut operation.clone(), pool, pool))
                .map(|(key, _)| format!("the Operation {key}"));
            agents.chain(operations)
        })
        .collect();
    if named.is_empty() {
        return Ok(());
    }
    Err(refused(format!(
        "{pool} would be left with no account, and {} names it",
        named.join(", ")
    )))
}

/// Takes the account out of its pool record and puts it, under its new name, where it goes.
fn move_account(
    held: &Held,
    from: &AccountRef,
    to: &AccountRef,
    change: &mut ScopeChange,
) -> Result<(), ApiError> {
    let Some(source) = find(&held.pools, &from.pool) else {
        return Ok(());
    };
    let mut left = source.clone();
    let Some(mut table) = accounts_mut(&mut left).and_then(|map| map.remove(&from.account)) else {
        return Ok(());
    };
    if from.account != to.account {
        keep_secret(&from.pool, source, &from.account, &mut table);
    }
    if from.pool == to.pool {
        if let Some(map) = accounts_mut(&mut left) {
            map.set(to.account.as_str(), table);
        }
        change.set(
            ConfigRecord::Pool,
            &from.pool,
            Some(source.clone()),
            Some(left),
        );
        return Ok(());
    }
    let Some(target) = find(&held.pools, &to.pool) else {
        return Err(refused(format!(
            "there is no pool {} beside {}",
            to.pool, from.pool
        )));
    };
    let handler = target.get_str("handler").unwrap_or_default();
    if source.get_str("handler") != Some(handler) {
        return Err(refused(format!("the pool {} serves {handler}", to.pool)));
    }
    let mut joined = target.clone();
    if accounts(&joined).is_none() {
        joined.insert("account", Map::new());
    }
    if let Some(map) = accounts_mut(&mut joined) {
        map.set(to.account.as_str(), table);
    }
    let left = accounts(&left)
        .is_some_and(|accounts| !accounts.is_empty())
        .then_some(left);
    change.set(ConfigRecord::Pool, &from.pool, Some(source.clone()), left);
    change.set(
        ConfigRecord::Pool,
        &to.pool,
        Some(target.clone()),
        Some(joined),
    );
    Ok(())
}

/// Writes down the secret an account reads by its own name, so that the new name reads the same one.
fn keep_secret(pool: &str, record: &StoredRecord, account: &str, table: &mut Value) {
    let by_name = account_pool(pool, record).is_ok_and(|pool| {
        pool.get(account)
            .is_some_and(|held| held.secret_names() == [account])
    });
    let Some(table) = TryAsMut::<Map>::try_as_mut(table) else {
        return;
    };
    let referenced = table
        .get("settings")
        .and_then(TryAsRef::<Map>::try_as_ref)
        .is_some_and(|settings| {
            settings.iter().any(|entry| {
                TryAsRef::<Map>::try_as_ref(entry.value())
                    .is_some_and(|value| value.get("secret").is_some())
            })
        });
    if by_name && !referenced && table.get("secret").is_none() {
        table.set("secret", account);
    }
}

/// Puts `to` where `value` is the text `from`; whether it did.
fn rename_text(value: &mut Value, from: &str, to: &str) -> bool {
    let named = <&str>::try_from(&*value).is_ok_and(|held| held == from);
    if named {
        *value = Value::from(to);
    }
    named
}

/// Renames the pool an Agent or one of its routes names; whether any did.
fn agent_named(record: &mut StoredRecord, from: &str, to: &str) -> bool {
    let Some(agent) = TryAsMut::<Map>::try_as_mut(record.value_mut()) else {
        return false;
    };
    let mut named = agent
        .get_mut("pool")
        .is_some_and(|pool| rename_text(pool, from, to));
    if let Some(routes) = agent
        .get_mut("route")
        .and_then(TryAsMut::<List>::try_as_mut)
    {
        for route in routes.iter_mut() {
            if let Some(pool) =
                TryAsMut::<Map>::try_as_mut(route).and_then(|route| route.get_mut("pool"))
            {
                named |= rename_text(pool, from, to);
            }
        }
    }
    named
}

/// Renames the pool in an Operation's `pools`; whether it was there.
fn operation_named(record: &mut StoredRecord, from: &str, to: &str) -> bool {
    let Some(pools) = TryAsMut::<Map>::try_as_mut(record.value_mut())
        .and_then(|operation| operation.get_mut("pools"))
        .and_then(TryAsMut::<List>::try_as_mut)
    else {
        return false;
    };
    let mut named = false;
    for pool in pools.iter_mut() {
        named |= rename_text(pool, from, to);
    }
    named
}

/// Gives a moved credential's marks the new place; whether any named an old one. The name keeps the shape of the
/// place it was made for, which `made_for` remembers.
fn secret_moved(record: &mut StoredRecord, renaming: &Renaming) -> bool {
    let moved = |text: &str| -> Option<String> {
        let mut place = SecretPlace::parse(text)?;
        if place.record != ConfigRecord::Pool {
            return None;
        }
        match renaming {
            Renaming::Pool { from, to } if place.key == *from => place.key.clone_from(to),
            Renaming::Account { from, to }
                if place.key == from.pool && place.steps.first() == Some(&from.account) =>
            {
                place.key.clone_from(&to.pool);
                place.steps[0].clone_from(&to.account);
            }
            _ => return None,
        }
        Some(place.to_string())
    };
    let mut any = false;
    if let Some(first) = record.get_str("moved_from").map(str::to_owned)
        && let Some(next) = moved(&first)
    {
        if record.get_str("made_for").is_none() {
            record.insert("made_for", first.as_str());
        }
        record.insert("moved_from", next.as_str());
        any = true;
    }
    if let Some(places) = TryAsMut::<Map>::try_as_mut(record.value_mut())
        .and_then(|secret| secret.get_mut("named_by"))
        .and_then(TryAsMut::<List>::try_as_mut)
    {
        for place in places.iter_mut() {
            if let Some(next) = <&str>::try_from(&*place).ok().and_then(moved) {
                *place = Value::from(next.as_str());
                any = true;
            }
        }
    }
    any
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;
    use std::time::Duration;

    use ai6::directorates::registry::backend::*;
    use ai6::{
        Account, AccountClaimRequest, AccountKind, AccountPool, AccountProfile, AccountRef,
        ConfigProvider, ConfigRecord, ConfigScope, SqlProvider, StoredRecord,
    };
    use axum::http::StatusCode;
    use serde_json::{Value, json};

    use crate::controls::tests::{CaseDir, Served, served_with_roster};

    const ROLES: &str = r#"
        [role.pool-managers]
        actions = ["config.read", "config.manage"]

        [[rule]]
        subject = "person:operator-007"
        scope = "config:pool"
        role = "pool-managers"
    "#;

    struct Fixture {
        served: Served,
        source: Arc<SqlProvider>,
        _config: CaseDir,
    }

    /// The pool `team` with the account `alpha` and a login, an Agent pinned to it, a route through it and an
    /// Operation that lists it.
    async fn fixture() -> Fixture {
        let config = CaseDir::new();
        let location = format!("sqlite:{}", config.path().join("config.db").display());
        let source = Arc::new(SqlProvider::open(&location).unwrap());
        let put = |record, key: &str, value: Value| {
            source
                .put(record, &ConfigScope::Global, key, &crate::rec(value))
                .unwrap();
        };
        put(
            ConfigRecord::Pool,
            "team",
            json!({"handler": "claude", "account": {"alpha": {"kind": "claude-oauth-token"}}}),
        );
        put(ConfigRecord::Operation, "G", json!({"pools": ["team"]}));
        put(
            ConfigRecord::Agent,
            "007",
            json!({"handler": "claude", "pool": "team"}),
        );
        put(
            ConfigRecord::Agent,
            "009",
            json!({"route": [{"handler": "claude", "model": "opus", "pool": "team"}]}),
        );
        let served = served_with_roster(ROLES, Some(source.clone())).await;
        let pool = AccountPool::new("team", "claude")
            .account(Account::new("alpha", AccountKind::ClaudeOauthToken));
        let account = AccountRef::new("team", "alpha");
        let profile = AccountProfile::of(&pool, "alpha", vec!["G".to_owned()]).unwrap();
        served
            .registry
            .declare_account(&account, "worker", &profile)
            .unwrap();
        served
            .registry
            .change_login(&account, &mut |state| {
                let mut login = ai6::LoginState::default();
                login.stations = vec!["worker".to_owned()];
                login.revision = 1;
                *state = Some(login);
            })
            .unwrap();
        Fixture {
            served,
            source,
            _config: config,
        }
    }

    #[tokio::test]
    async fn a_pool_is_not_removed_while_a_run_holds_a_login() {
        let fixture = fixture().await;
        let pool = AccountPool::new("team", "claude")
            .account(Account::new("alpha", AccountKind::ClaudeOauthToken));
        let now = crate::unix_timestamp().unwrap_or_default();
        let claim = AccountClaimRequest::new(&pool, "worker", "bond-7", Duration::from_secs(600));
        fixture
            .served
            .registry
            .claim_account(&claim, now)
            .unwrap()
            .unwrap();
        // Forcing answers for the records that name it, never for a Run that uses it.
        let response = fixture.delete("roster/pools/team?force=true").await;
        assert_eq!(response.status(), StatusCode::UNPROCESSABLE_ENTITY);
        let answer: Value = response.json().await.unwrap();
        assert!(
            answer["refused"].as_str().unwrap().contains("bond-7"),
            "{answer}"
        );
        assert!(fixture.record(ConfigRecord::Pool, "team").is_some());
        assert_eq!(fixture.login_stations("team", "alpha"), ["worker"]);
    }

    #[tokio::test]
    async fn a_removed_pool_takes_its_logins_with_it() {
        let fixture = fixture().await;
        let response = fixture.delete("roster/pools/team?force=true").await;
        assert_eq!(response.status(), StatusCode::OK);
        assert!(fixture.record(ConfigRecord::Pool, "team").is_none());
        assert!(fixture.login_stations("team", "alpha").is_empty());
    }

    impl Fixture {
        async fn delete(&self, path: &str) -> reqwest::Response {
            reqwest::Client::new()
                .delete(format!("{}/v1/user/{path}", self.served.base))
                .bearer_auth(&self.served.operator)
                .send()
                .await
                .unwrap()
        }

        async fn post(&self, path: &str, body: Value) -> reqwest::Response {
            reqwest::Client::new()
                .post(format!("{}/v1/user/{path}", self.served.base))
                .bearer_auth(&self.served.operator)
                .json(&body)
                .send()
                .await
                .unwrap()
        }

        fn record(&self, record: ConfigRecord, key: &str) -> Option<StoredRecord> {
            self.source
                .definitions(record, &ConfigScope::Global)
                .unwrap()
                .records
                .into_iter()
                .find(|(held, _)| held == key)
                .map(|(_, record)| record)
        }

        fn text(&self, record: ConfigRecord, key: &str) -> Value {
            serde_json::to_value(self.record(record, key).unwrap()).unwrap()
        }

        fn accounts(&self) -> Vec<String> {
            let states = self.served.registry.accounts().unwrap();
            let mut names: Vec<String> = states
                .iter()
                .map(|state| state.account.to_string())
                .collect();
            names.sort();
            names
        }

        fn login_stations(&self, pool: &str, account: &str) -> Vec<String> {
            let account = AccountRef::new(pool, account);
            self.served
                .registry
                .accounts()
                .unwrap()
                .into_iter()
                .find(|state| state.account == account)
                .and_then(|state| state.login)
                .map(|login| login.stations)
                .unwrap_or_default()
        }
    }

    #[tokio::test]
    async fn a_renamed_pool_keeps_its_login_and_every_pin_follows() {
        let fixture = fixture().await;
        let response = fixture
            .post("pools/team/rename", json!({"to": "crew"}))
            .await;
        assert_eq!(response.status(), StatusCode::NO_CONTENT);
        assert!(fixture.record(ConfigRecord::Pool, "team").is_none());
        assert!(fixture.record(ConfigRecord::Pool, "crew").is_some());
        assert_eq!(fixture.text(ConfigRecord::Agent, "007")["pool"], "crew");
        assert_eq!(
            fixture.text(ConfigRecord::Agent, "009")["route"][0]["pool"],
            "crew"
        );
        assert_eq!(
            fixture.text(ConfigRecord::Operation, "G")["pools"],
            json!(["crew"])
        );
        assert_eq!(fixture.accounts(), ["crew/alpha"]);
        assert_eq!(fixture.login_stations("crew", "alpha"), ["worker"]);
    }

    #[tokio::test]
    async fn nothing_is_renamed_while_a_run_holds_the_login() {
        let fixture = fixture().await;
        let pool = AccountPool::new("team", "claude")
            .account(Account::new("alpha", AccountKind::ClaudeOauthToken));
        let now = crate::unix_timestamp().unwrap_or_default();
        let claim = AccountClaimRequest::new(&pool, "worker", "bond-7", Duration::from_secs(600));
        fixture
            .served
            .registry
            .claim_account(&claim, now)
            .unwrap()
            .unwrap();
        for (path, body) in [
            ("pools/team/rename", json!({"to": "crew"})),
            ("pools/team/alpha/rename", json!({"account": "gamma"})),
        ] {
            let response = fixture.post(path, body).await;
            assert_eq!(response.status(), StatusCode::CONFLICT);
            let answer: Value = response.json().await.unwrap();
            assert!(
                answer["error"].as_str().unwrap().contains("bond-7"),
                "{answer}"
            );
        }
        assert!(fixture.record(ConfigRecord::Pool, "team").is_some());
        assert_eq!(fixture.text(ConfigRecord::Agent, "007")["pool"], "team");
        assert_eq!(fixture.accounts(), ["team/alpha"]);
    }

    #[tokio::test]
    async fn a_renamed_account_reads_the_same_secret_and_a_named_pool_is_not_emptied() {
        let fixture = fixture().await;
        let response = fixture
            .post("pools/team/alpha/rename", json!({"account": "gamma"}))
            .await;
        assert_eq!(response.status(), StatusCode::NO_CONTENT);
        let pool = fixture.text(ConfigRecord::Pool, "team");
        assert_eq!(pool["account"]["gamma"]["secret"], "alpha");
        assert_eq!(fixture.login_stations("team", "gamma"), ["worker"]);

        fixture
            .source
            .put(
                ConfigRecord::Pool,
                &ConfigScope::Global,
                "free",
                &crate::rec(
                    json!({"handler": "claude", "account": {"one": {"kind": "claude-oauth-token"}}}),
                ),
            )
            .unwrap();
        let response = fixture
            .post("pools/team/gamma/rename", json!({"pool": "free"}))
            .await;
        assert_eq!(response.status(), StatusCode::UNPROCESSABLE_ENTITY);
        assert_eq!(fixture.accounts(), ["team/gamma"]);
    }
}
