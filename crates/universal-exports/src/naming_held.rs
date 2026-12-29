//! The stored records that a person with the right to the secrets has yet to save: each says where credentials go, and
//! was stored before that was asked. A variable of an Agent's or a loadout's environment holds a Run back
//! ([`ai6::directorates::q::moving`]); what a Source, an overlay or a Theater says goes on as it did, and is listed.

use std::collections::BTreeSet;

use ai6::directorates::q::AccountKind;
use ai6::directorates::q::moving::unreviewed_variables;
use ai6::guatiao::{List, Map, TryAsRef};
use ai6::{ConfigProvider, ConfigRecord, ConfigScope, Person, StoredRecord};

use super::sent::{Sent, noted, places, undescribed};
use super::view::{World, texts, worlds};
use super::{ApiError, Gateway, may_read, table, text};

/// What waits until a person with the right saves the record.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum Waits {
    /// Nothing: its Runs go on.
    Nothing,
    /// The reviews it does.
    Reviews,
    /// Every Run.
    Runs,
}

/// A stored record that a person with the right to the secrets has yet to save, and what in it says where credentials
/// go.
pub(crate) struct Unsaved {
    pub(crate) record: ConfigRecord,
    pub(crate) scope: ConfigScope,
    pub(crate) key: String,
    pub(crate) places: Vec<String>,
    /// Its Sources whose provider no Station describes, so that nobody knows whether they are such places.
    pub(crate) undescribed: Vec<String>,
    pub(crate) waits: Waits,
}

/// What [`unsaved`] found.
#[derive(Default)]
pub(crate) struct Found {
    pub(crate) records: Vec<Unsaved>,
    /// Whether what the Stations' providers say of their settings was read: without it no Source is judged.
    pub(crate) described: bool,
}

const FAMILIES: [ConfigRecord; 6] = [
    ConfigRecord::Agent,
    ConfigRecord::Pool,
    ConfigRecord::Loadout,
    ConfigRecord::Operation,
    ConfigRecord::Overlay,
    ConfigRecord::Theater,
];

/// The records that wait for a person with the right, of the families `person` may read.
pub(crate) async fn unsaved(gateway: &Gateway, person: &Person) -> Result<Found, ApiError> {
    let Some(source) = gateway.roster.clone() else {
        return Ok(Found::default());
    };
    let reports = crate::providers::every_host(gateway).await.ok();
    let described = reports.is_some();
    let found = tokio::task::spawn_blocking(move || held(source.as_ref(), reports.as_deref()))
        .await
        .map_err(|_| ApiError::internal())?
        .map_err(|_| ApiError::unavailable())?;
    let mut shown = Vec::new();
    for record in found
        .iter()
        .map(|held| held.record)
        .collect::<BTreeSet<_>>()
    {
        if may_read(gateway, person, record).await? {
            shown.push(record);
        }
    }
    Ok(Found {
        records: found
            .into_iter()
            .filter(|held| shown.contains(&held.record))
            .collect(),
        described,
    })
}

/// The records that wait, by what the hosts report; with no `reports` nothing is said of the Sources.
pub(super) fn held(
    source: &dyn ConfigProvider,
    reports: Option<&ai6::providers::Reports>,
) -> Result<Vec<Unsaved>, ai6::RosterError> {
    let mut found: Vec<Unsaved> = Vec::new();
    // Whoever writes a configuration that keeps no such note holds the secrets too, and nothing is held back there.
    let Some(noted) = noted(source)? else {
        return Ok(found);
    };
    for (at, world, own) in worlds(source, &FAMILIES)? {
        let mut here = in_world(&world);
        here.extend(sent_elsewhere(&world, &at, &noted, reports));
        for Waiting {
            record,
            key,
            places,
            undescribed,
            waits,
        } in here
        {
            let scope = if own.get(record, &key).is_some() {
                at.clone()
            } else {
                ConfigScope::Global
            };
            match found
                .iter_mut()
                .find(|held| held.record == record && held.key == key && held.scope == scope)
            {
                // One record may hold back more on one Station than on another.
                Some(seen) => seen.waits = seen.waits.max(waits),
                None => found.push(Unsaved {
                    record,
                    scope,
                    key,
                    places,
                    undescribed,
                    waits,
                }),
            }
        }
    }
    Ok(found)
}

/// A record of one view: its family and key, its places, and what waits.
struct Waiting {
    record: ConfigRecord,
    key: String,
    places: Vec<String>,
    undescribed: Vec<String>,
    waits: Waits,
}

/// Who signs a harness in, as a Station picks it for an Agent.
#[derive(Clone, Copy, PartialEq, Eq)]
enum SignsIn {
    /// A pool that gives one of the harnesses' own logins, or no pool: the login the harness keeps.
    Own,
    /// A pool of gateways, whose keys go to the address the account names.
    Gateway,
}

fn signs_in(world: &World, handler: Option<&str>, pool: Option<&str>) -> SignsIn {
    let serving: Vec<&StoredRecord> = match pool.filter(|pool| !pool.is_empty()) {
        Some(pool) => world.get(ConfigRecord::Pool, pool).into_iter().collect(),
        None => world
            .family(ConfigRecord::Pool)
            .map(|(_, pool)| pool)
            .filter(|pool| {
                pool.get_str("handler") == handler
                    && pool
                        .get("named_only")
                        .and_then(|only| bool::try_from(only).ok())
                        != Some(true)
            })
            .collect(),
    };
    if serving.is_empty() || serving.into_iter().any(gives_own_login) {
        SignsIn::Own
    } else {
        SignsIn::Gateway
    }
}

/// The Agents and loadouts of one view with a variable that nobody with the right has saved.
fn in_world(world: &World) -> Vec<Waiting> {
    let mut found: Vec<Waiting> = Vec::new();
    let mut own_logins = world
        .family(ConfigRecord::Pool)
        .any(|(_, pool)| gives_own_login(pool));
    let mut note = |record: ConfigRecord, key: &str, definition: &StoredRecord, waits: Waits| {
        let variables = unreviewed_variables(record, definition);
        if !variables.is_empty() {
            found.push(Waiting {
                record,
                key: key.to_owned(),
                places: variables,
                undescribed: Vec::new(),
                waits,
            });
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
        let mut ways: Vec<SignsIn> = routes
            .iter()
            .map(|route| {
                let held = |key: &str| {
                    route
                        .get(key)
                        .and_then(text)
                        .filter(|held| !held.is_empty())
                };
                signs_in(world, held("handler"), held("pool").or(pool))
            })
            .collect();
        if let Some(handler) = whole.get_str("handler") {
            ways.push(signs_in(world, Some(handler), pool));
        }
        // One without a harness runs nothing itself: those that extend it count.
        if ways.is_empty() {
            continue;
        }
        let own = ways.contains(&SignsIn::Own);
        own_logins |= own;
        // A route whose model is checked first is closed until its environment is saved, whatever pool serves it.
        let checked = routes
            .iter()
            .any(|route| route.get("model_check").is_some());
        let waits = if own || checked {
            Waits::Runs
        } else {
            // A review signs in as its harness does by itself, whatever pool serves the Agent.
            Waits::Reviews
        };
        note(ConfigRecord::Agent, key, agent, waits);
        for (above, record) in world.line_of(agent) {
            note(ConfigRecord::Agent, above, record, waits);
        }
    }
    let has_secrets = |loadout: &StoredRecord| !texts(loadout.get("secrets")).is_empty();
    let any_has = world
        .family(ConfigRecord::Loadout)
        .any(|(_, loadout)| has_secrets(loadout));
    for (key, loadout) in world.family(ConfigRecord::Loadout) {
        let waits = if own_logins || (any_has && !has_secrets(loadout)) {
            Waits::Runs
        } else if has_secrets(loadout) {
            Waits::Nothing
        } else {
            Waits::Reviews
        };
        note(ConfigRecord::Loadout, key, loadout, waits);
    }
    found
}

/// The Operations, overlays of Operations and Theaters of the view of `at` with a place that sends credentials where
/// nobody with the right has saved it. What one takes from the Operation above it, or a Station's own from the global
/// one, was saved there.
fn sent_elsewhere(
    world: &World,
    at: &ConfigScope,
    noted: &ai6::ReviewedDestinations,
    reports: Option<&ai6::providers::Reports>,
) -> Vec<Waiting> {
    let is_noted = |record: ConfigRecord, key: &str, sent: &Sent| {
        [at, &ConfigScope::Global].into_iter().any(|scope| {
            noted
                .get(&(record, scope.clone(), key.to_owned()))
                .is_some_and(|digests| sent.is_in(digests))
        })
    };
    let above = |operation: &StoredRecord| {
        let mut line: Vec<String> = Vec::new();
        let mut parent = operation.get_str("parent").map(str::to_owned);
        while let Some(key) = parent.take().filter(|key| !line.contains(key)) {
            parent = world
                .get(ConfigRecord::Operation, &key)
                .and_then(|held| held.get_str("parent"))
                .map(str::to_owned);
            line.push(key);
        }
        line
    };
    let mut found: Vec<Waiting> = Vec::new();
    let mut note = |record: ConfigRecord, key: &str, definition: &StoredRecord, line: &[String]| {
        let undescribed = match reports {
            Some(reports) if record == ConfigRecord::Operation => undescribed(definition, reports),
            _ => Vec::new(),
        };
        let open: Vec<String> = places(record, definition, reports.unwrap_or_default())
            .into_iter()
            .filter(|sent| {
                !is_noted(record, key, sent)
                    && !line.iter().any(|above| is_noted(record, above, sent))
            })
            .map(|sent| sent.place)
            .collect();
        if !open.is_empty() || !undescribed.is_empty() {
            found.push(Waiting {
                record,
                key: key.to_owned(),
                places: open,
                undescribed,
                waits: Waits::Nothing,
            });
        }
    };
    let mut overlays: BTreeSet<String> = BTreeSet::new();
    for (key, operation) in world.family(ConfigRecord::Operation) {
        note(ConfigRecord::Operation, key, operation, &above(operation));
        overlays.extend(texts(operation.get("overlays")));
    }
    for name in overlays {
        if let Some(overlay) = world.get(ConfigRecord::Overlay, &name) {
            note(ConfigRecord::Overlay, &name, overlay, &[]);
        }
    }
    for (key, theater) in world.family(ConfigRecord::Theater) {
        note(ConfigRecord::Theater, key, theater, &[]);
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
