//! The stored records whose variables hold a Run back: each says where requests go, in an Agent's or a loadout's
//! environment, and nobody with the right to the secrets has saved it ([`ai6::directorates::q::moving`]).

use std::collections::BTreeSet;

use ai6::directorates::q::AccountKind;
use ai6::directorates::q::moving::unreviewed_variables;
use ai6::guatiao::{List, Map, TryAsRef};
use ai6::{ConfigProvider, ConfigRecord, ConfigScope, Person, StoredRecord};

use super::view::{World, worlds};
use super::{ApiError, Gateway, may_read, table, text};

/// A stored record that holds a Run back, and its variables that nobody with the right has saved.
pub(crate) struct HeldBack {
    pub(crate) record: ConfigRecord,
    pub(crate) scope: ConfigScope,
    pub(crate) key: String,
    pub(crate) variables: Vec<String>,
}

/// The records that hold a Run back, of the families `person` may read.
pub(crate) async fn held_back(
    gateway: &Gateway,
    person: &Person,
) -> Result<Vec<HeldBack>, ApiError> {
    let Some(source) = gateway.roster.clone() else {
        return Ok(Vec::new());
    };
    let found = tokio::task::spawn_blocking(move || held(source.as_ref()))
        .await
        .map_err(|_| ApiError::internal())?
        .map_err(|_| ApiError::unavailable())?;
    let mut shown = Vec::new();
    for record in [ConfigRecord::Agent, ConfigRecord::Loadout] {
        if may_read(gateway, person, record).await? {
            shown.push(record);
        }
    }
    Ok(found
        .into_iter()
        .filter(|held| shown.contains(&held.record))
        .collect())
}

pub(super) fn held(source: &dyn ConfigProvider) -> Result<Vec<HeldBack>, ai6::RosterError> {
    let mut found: Vec<HeldBack> = Vec::new();
    for (scope, world, own) in worlds(
        source,
        &[
            ConfigRecord::Agent,
            ConfigRecord::Pool,
            ConfigRecord::Loadout,
        ],
    )? {
        for (record, key, variables) in in_world(&world) {
            let scope = if own.get(record, &key).is_some() {
                scope.clone()
            } else {
                ConfigScope::Global
            };
            if !found
                .iter()
                .any(|held| held.record == record && held.key == key && held.scope == scope)
            {
                found.push(HeldBack {
                    record,
                    scope,
                    key,
                    variables,
                });
            }
        }
    }
    Ok(found)
}

/// The records of one view that hold a Run back: only where a pool gives a harness's own login or token, since the key
/// of a gateway goes to the address its account names, or where a loadout without secrets is joined with one that has.
fn in_world(world: &World) -> Vec<(ConfigRecord, String, Vec<String>)> {
    let own_logins: BTreeSet<(&str, &str)> = world
        .family(ConfigRecord::Pool)
        .filter(|(_, pool)| gives_own_login(pool))
        .filter_map(|(id, pool)| Some((id.as_str(), pool.get_str("handler")?)))
        .collect();
    let draws = |handler: Option<&str>, pool: Option<&str>| {
        own_logins.iter().any(|(id, served)| {
            handler == Some(*served) && pool.is_none_or(|pool| pool.is_empty() || pool == *id)
        })
    };
    let mut found = Vec::new();
    let mut note = |record: ConfigRecord, key: &str, definition: &StoredRecord| {
        let variables = unreviewed_variables(record, definition);
        if !variables.is_empty() {
            found.push((record, key.to_owned(), variables));
        }
    };
    for (key, agent) in world.family(ConfigRecord::Agent) {
        let whole = world.view(ConfigRecord::Agent, key, agent).whole;
        let routes: Vec<&Map> = whole
            .get("route")
            .and_then(TryAsRef::<List>::try_as_ref)
            .into_iter()
            .flat_map(|routes| routes.iter())
            .filter_map(table)
            .collect();
        let pool = whole.get_str("pool");
        let holds = draws(whole.get_str("handler"), pool)
            || routes.iter().any(|route| {
                let held = |key: &str| {
                    route
                        .get(key)
                        .and_then(text)
                        .filter(|held| !held.is_empty())
                };
                draws(held("handler"), held("pool").or(pool))
            });
        if holds {
            note(ConfigRecord::Agent, key, agent);
            for (above, record) in world.line_of(agent) {
                note(ConfigRecord::Agent, above, record);
            }
        }
    }
    let has_secrets = |loadout: &StoredRecord| {
        loadout
            .get("secrets")
            .and_then(TryAsRef::<List>::try_as_ref)
            .is_some_and(|names| !names.is_empty())
    };
    let any_has = world
        .family(ConfigRecord::Loadout)
        .any(|(_, loadout)| has_secrets(loadout));
    for (key, loadout) in world.family(ConfigRecord::Loadout) {
        if !own_logins.is_empty() || (any_has && !has_secrets(loadout)) {
            note(ConfigRecord::Loadout, key, loadout);
        }
    }
    found
}

/// Whether an account of `pool` is of one of the harnesses' own kinds.
fn gives_own_login(pool: &StoredRecord) -> bool {
    pool.get("account")
        .and_then(table)
        .into_iter()
        .flat_map(|accounts| accounts.iter())
        .filter_map(|account| table(account.value())?.get("kind").and_then(text))
        .any(|kind| AccountKind::parse(kind).is_some())
}
