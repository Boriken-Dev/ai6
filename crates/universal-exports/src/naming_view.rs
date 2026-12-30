//! A record as it takes effect: with what other records say of where its secrets go.
//!
//! An Agent takes settings from the one it extends and an address from its pool, an Operation from the ones above it, a
//! loadout from the servers, overlays and sandbox it names. An Operation adds overlays to every Run of its Missions, and a
//! Theater is where Runs are placed with all they hold. A write or a removal of one of those changes where the
//! secrets of the others go, so each is judged in every view it is read in: the global one and each Station's, whose
//! own records replace the global ones.

use std::collections::{BTreeMap, BTreeSet};

use ai6::directorates::q::moving::moves_requests;
use ai6::guatiao::{List, Map, TryAsMut, TryAsRef};
use ai6::{
    ConfigProvider, ConfigRecord, ConfigScope, FamilyAsRead, RosterError, RosterErrorKind,
    StoredRecord,
};

use super::{Goes, Naming, PLAIN, Told, Why, addresses, table, text};
use crate::config_secrets::{inherits, lay_over, lineage};

/// A record as a write leaves it; `None` for one that is removed.
pub(super) type Change = (ConfigRecord, String, Option<StoredRecord>);

/// One family's records by key.
type Family = BTreeMap<String, StoredRecord>;

/// The families read together: the first holds the names, the others say where its secrets go.
const GROUPS: [&[ConfigRecord]; 4] = [
    &[ConfigRecord::Agent, ConfigRecord::Pool],
    &[ConfigRecord::Operation, ConfigRecord::Overlay],
    &[ConfigRecord::Theater],
    &[
        ConfigRecord::Loadout,
        ConfigRecord::Sandbox,
        ConfigRecord::Mcp,
        ConfigRecord::Overlay,
    ],
];

/// Fields of a pool's account, a server or an overlay that say nothing of where a value goes, besides [`PLAIN`].
const PLAIN_OF_ANOTHER: [&str; 7] = [
    "kind",
    "credentials",
    "operations",
    "secrets",
    "deny",
    "optional",
    "private",
];

/// Whether the secrets of a record of `record` go where other records say as well.
pub(super) fn is_judged_with_others(record: ConfigRecord) -> bool {
    GROUPS.iter().any(|group| group[0] == record)
}

/// A record with what the records it names or takes from say.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct View {
    pub(super) whole: StoredRecord,
    /// Where other records send its secrets, each part under the family and key of its record.
    pub(super) others: Map,
    /// The records it was read from, besides its own.
    pub(super) read: BTreeSet<(ConfigRecord, String)>,
    /// The places of it that say where credentials go which it does not name.
    pub(super) told: Vec<Naming>,
}

/// The place `steps` of a record that says by `goes` where credentials go.
fn moving(steps: Vec<String>, goes: Map) -> Naming {
    Naming {
        secret: None,
        written: None,
        steps,
        told: Some(Told {
            goes: Goes {
                marked: goes,
                beside: Map::new(),
            },
            why: Why::Moves,
            by_default: false,
            chosen: Goes::default(),
        }),
    }
}

/// Every variable of `env`, at the keys `steps`, that says where requests go, each with `beside`: whose requests.
fn moving_env(env: Option<&Map>, steps: &[&str], beside: &Map) -> Vec<Naming> {
    env.into_iter()
        .flat_map(|env| env.iter())
        .filter(|entry| moves_requests(entry.key()))
        .map(|entry| {
            let mut goes = beside.clone();
            goes.set(entry.key(), entry.value().clone());
            let mut at: Vec<String> = steps.iter().map(|step| (*step).to_owned()).collect();
            at.push(entry.key().to_owned());
            moving(at, goes)
        })
        .collect()
}

/// The variables of an Agent as it takes effect that say where requests go, for each harness and pool they reach: a
/// value approved for one gateway's accounts is not for those of another pool.
fn moving_agent(agent: &StoredRecord) -> Vec<Naming> {
    let env = |held: Option<&ai6::guatiao::Value>| held.and_then(table).cloned();
    let own = env(agent.get("env"));
    let draws = |handler: Option<&str>, pool: Option<&str>| {
        let mut draws = Map::new();
        for (field, value) in [
            ("handler", handler),
            ("pool", pool.or(agent.get_str("pool"))),
        ] {
            if let Some(value) = value.filter(|value| !value.is_empty()) {
                draws.set(field, value);
            }
        }
        draws
    };
    let routes: Vec<&Map> = agent
        .get("route")
        .and_then(TryAsRef::<List>::try_as_ref)
        .into_iter()
        .flat_map(|routes| routes.iter())
        .filter_map(table)
        .collect();
    if routes.is_empty() {
        return moving_env(
            own.as_ref(),
            &["env"],
            &draws(agent.get_str("handler"), None),
        );
    }
    let mut found: Vec<Naming> = Vec::new();
    for route in routes {
        let held = |key: &str| route.get(key).and_then(text);
        let draws = draws(
            held("handler"),
            held("pool").filter(|pool| !pool.is_empty()),
        );
        for naming in moving_env(own.as_ref(), &["env"], &draws)
            .into_iter()
            .chain(moving_env(
                env(route.get("env")).as_ref(),
                &["route", "env"],
                &draws,
            ))
        {
            if !found.contains(&naming) {
                found.push(naming);
            }
        }
    }
    found
}

/// The variables of a loadout that say where requests go, in every Operation and in one.
fn moving_loadout(loadout: &StoredRecord) -> Vec<Naming> {
    let none = Map::new();
    let mut found = moving_env(loadout.get("env").and_then(table), &["env"], &none);
    for operation in loadout
        .get("operation")
        .and_then(table)
        .into_iter()
        .flat_map(|operations| operations.iter())
    {
        let env = table(operation.value()).and_then(|held| held.get("env"));
        found.extend(moving_env(
            env.and_then(table),
            &["operation", operation.key(), "env"],
            &none,
        ));
    }
    found
}

/// Fields of a Theater's `access` and `runner` that say how long something takes or is kept, not where a Run goes.
const PLAIN_OF_THEATER: [&str; 9] = [
    "connect_timeout_secs",
    "exit_grace_ms",
    "keepalive_secs",
    "keepalive_max",
    "keep_failed",
    "keep_failed_hours",
    "connect_timeout_ms",
    "initialize_timeout_ms",
    "request_timeout_ms",
];

/// Where a Theater has a Run go with all it holds: the host and how it is known, the proxy its harness is sent
/// through, the program that takes it there. None for one on the Station's own host that sets none of these.
pub(super) fn moving_theater(theater: &StoredRecord) -> Vec<Naming> {
    let mut found = Vec::new();
    for field in ["access", "egress", "runner"] {
        // A mode that is a word alone names no host: `local`, `direct`, `station`.
        let Some(held) = theater.get(field).and_then(table) else {
            continue;
        };
        let mut goes = Map::new();
        let mut take = |at: &str, held: &Map| {
            for entry in held
                .iter()
                .filter(|entry| !PLAIN_OF_THEATER.contains(&entry.key()))
            {
                goes.set(&format!("{at}.{}", entry.key()), addresses(entry.value()));
            }
        };
        if field == "access" {
            for way in held.iter() {
                match table(way.value()) {
                    Some(settings) => take(&format!("{field}.{}", way.key()), settings),
                    None => take(field, held),
                }
            }
        } else {
            take(field, held);
        }
        if !goes.is_empty() {
            found.push(moving(vec![field.to_owned()], goes));
        }
    }
    found
}

/// The texts of the list `value`.
pub(super) fn texts(value: Option<&ai6::guatiao::Value>) -> Vec<String> {
    value
        .and_then(TryAsRef::<List>::try_as_ref)
        .into_iter()
        .flat_map(|names| names.iter())
        .filter_map(text)
        .map(str::to_owned)
        .collect()
}

impl View {
    /// A record that says everything itself.
    pub(super) fn alone(definition: &StoredRecord) -> Self {
        Self {
            whole: definition.clone(),
            others: Map::new(),
            read: BTreeSet::new(),
            told: Vec::new(),
        }
    }
}

/// The records that count together: the global ones, or a Station's over them.
#[derive(Debug, Clone, Default)]
pub(super) struct World(BTreeMap<ConfigRecord, Family>);

impl World {
    pub(super) fn family(
        &self,
        record: ConfigRecord,
    ) -> impl Iterator<Item = (&String, &StoredRecord)> {
        self.0.get(&record).into_iter().flatten()
    }

    pub(super) fn get(&self, record: ConfigRecord, key: &str) -> Option<&StoredRecord> {
        self.0.get(&record)?.get(key)
    }

    fn over(&self, own: &Self) -> Self {
        let mut merged = self.clone();
        for (record, records) in &own.0 {
            merged.0.entry(*record).or_default().extend(records.clone());
        }
        merged
    }

    fn with(&self, changes: &[Change]) -> Self {
        let mut after = self.clone();
        for (record, key, definition) in changes {
            let family = after.0.entry(*record).or_default();
            match definition {
                Some(definition) => family.insert(key.clone(), definition.clone()),
                None => family.remove(key),
            };
        }
        after
    }

    /// These records with each of `record` changed by `change`.
    pub(super) fn mapped(
        &self,
        record: ConfigRecord,
        change: impl Fn(&str, &mut StoredRecord),
    ) -> Self {
        let mut mapped = self.clone();
        for (key, definition) in mapped.0.get_mut(&record).into_iter().flatten() {
            change(key, definition);
        }
        mapped
    }

    /// `definition`, of the family `record` and the key `key`, as it takes effect here.
    pub(super) fn view(&self, record: ConfigRecord, key: &str, definition: &StoredRecord) -> View {
        match record {
            ConfigRecord::Agent => self.agent(definition),
            ConfigRecord::Operation => self.operation(key, definition),
            ConfigRecord::Loadout => self.loadout(definition),
            ConfigRecord::Theater => {
                let mut view = View::alone(definition);
                view.told = moving_theater(definition);
                view
            }
            _ => View::alone(definition),
        }
    }

    fn agent(&self, definition: &StoredRecord) -> View {
        let empty = Family::new();
        let agents = self.0.get(&ConfigRecord::Agent).unwrap_or(&empty);
        let (line, dangling) = line(definition, agents);
        let mut view = View::alone(&merged(definition, &line));
        view.read.extend(
            line.iter()
                .map(|(key, _)| (*key).to_owned())
                .chain(dangling)
                .map(|key| (ConfigRecord::Agent, key)),
        );
        let routes = view
            .whole
            .get("route")
            .and_then(TryAsRef::<List>::try_as_ref);
        let pools: BTreeSet<String> = routes
            .into_iter()
            .flat_map(|routes| routes.iter())
            .filter_map(|route| table(route)?.get("pool").and_then(text))
            .chain(view.whole.get_str("pool"))
            .map(str::to_owned)
            .collect();
        for pool in pools {
            if let Some(held) = self.get(ConfigRecord::Pool, &pool) {
                let mut said = Map::new();
                for field in ["handler", "login_command"] {
                    if let Some(value) = held.get(field) {
                        said.set(field, addresses(value));
                    }
                }
                let mut accounts = Map::new();
                for account in held
                    .get("account")
                    .and_then(table)
                    .into_iter()
                    .flat_map(|accounts| accounts.iter())
                {
                    let account_says = table(account.value()).map(said_of).unwrap_or_default();
                    // An account that says no address is none to compare.
                    if !account_says.is_empty() {
                        accounts.set(account.key(), account_says);
                    }
                }
                said.set("account", accounts);
                view.others.set(&format!("pool.{pool}"), said);
            }
            view.read.insert((ConfigRecord::Pool, pool));
        }
        view.told = moving_agent(&view.whole);
        view
    }

    /// The Agents `agent` extends, the nearest first.
    pub(super) fn line_of<'a>(
        &'a self,
        agent: &'a StoredRecord,
    ) -> Vec<(&'a str, &'a StoredRecord)> {
        self.0
            .get(&ConfigRecord::Agent)
            .map(|agents| line(agent, agents).0)
            .unwrap_or_default()
    }

    /// The Agent that `definition`, of the family `record`, extends, as it takes effect here.
    pub(super) fn extended(&self, record: ConfigRecord, definition: &StoredRecord) -> Option<View> {
        if record != ConfigRecord::Agent {
            return None;
        }
        let agents = self.0.get(&ConfigRecord::Agent)?;
        let (line, _) = line(definition, agents);
        line.first().map(|(_, parent)| self.agent(parent))
    }

    fn operation(&self, key: &str, definition: &StoredRecord) -> View {
        let empty = Family::new();
        let operations = self.0.get(&ConfigRecord::Operation).unwrap_or(&empty);
        let above = lineage(key, definition, operations);
        let mut whole = Map::new();
        for operation in &above {
            if let Some(held) = table(operation.value()) {
                let mut held = held.clone();
                for own in ai6::directorates::m::inherit::NOT_INHERITED {
                    remove_dotted(&mut held, own);
                }
                lay_over(&mut whole, &held);
            }
        }
        if let Some(own) = table(definition.value()) {
            lay_over(&mut whole, own);
        }
        let mut record = StoredRecord::new();
        for entry in whole.iter() {
            record.insert(entry.key(), entry.value().clone());
        }
        let mut view = View::alone(&record);
        // A safe house works from the Operation's checkout where no source is named.
        if own_source(&record).is_none()
            && let Some(path) = record.get("path")
        {
            view.others.set("path", path.clone());
        }
        let mut current = Some(definition);
        while let Some(operation) = current.filter(|operation| inherits(operation))
            && let Some(parent) = operation.get_str("parent")
            && view
                .read
                .insert((ConfigRecord::Operation, parent.to_owned()))
        {
            current = operations.get(parent);
        }
        // Its overlays' programs, rules and environment are in every Run of its Missions, beside all that one holds.
        for name in texts(view.whole.get("overlays")) {
            let mut goes = Map::new();
            goes.set(
                "overlay",
                self.get(ConfigRecord::Overlay, &name)
                    .and_then(|held| table(held.value()))
                    .map(said_of)
                    .unwrap_or_default(),
            );
            view.told
                .push(moving(vec!["overlays".to_owned(), name.clone()], goes));
            view.read.insert((ConfigRecord::Overlay, name));
        }
        view
    }

    /// What an Operation written as `definition` takes from the one it is put under, with no checkout of that one
    /// where it names none itself: what it names there is no name of its own.
    pub(super) fn above(&self, definition: &StoredRecord) -> Option<View> {
        let parent = definition
            .get_str("parent")
            .filter(|_| inherits(definition))?;
        let mut view = self.operation(parent, self.get(ConfigRecord::Operation, parent)?);
        if own_source(definition).is_none() {
            if let Some(workspace) = view
                .whole
                .get("workspace")
                .and_then(table)
                .map(|workspace| {
                    let mut workspace = workspace.clone();
                    workspace.remove("source");
                    workspace
                })
            {
                view.whole.insert("workspace", workspace);
            }
            if definition.get("path").is_none() {
                view.others = Map::new();
            }
        }
        Some(view)
    }

    fn loadout(&self, definition: &StoredRecord) -> View {
        let mut view = View::alone(definition);
        view.told = moving_loadout(definition);
        let sandbox = definition.get_str("sandbox").map(str::to_owned);
        for (record, keys) in [
            (ConfigRecord::Sandbox, sandbox.into_iter().collect()),
            (ConfigRecord::Mcp, texts(definition.get("mcp"))),
            (ConfigRecord::Overlay, texts(definition.get("overlays"))),
        ] {
            for key in keys {
                if let Some(held) = self.get(record, &key).and_then(|held| table(held.value())) {
                    view.others
                        .set(&format!("{}.{key}", record.name()), said_of(held));
                }
                view.read.insert((record, key));
            }
        }
        view
    }
}

/// The fields of another record, or of an account, that may say where a value goes.
pub(super) fn said_of(held: &Map) -> Map {
    let mut said = Map::new();
    for entry in held.iter().filter(|entry| {
        !PLAIN.contains(&entry.key())
            && !PLAIN_OF_ANOTHER.contains(&entry.key())
            && !super::is_reference(entry.value())
    }) {
        said.set(entry.key(), addresses(entry.value()));
    }
    said
}

fn own_source(operation: &StoredRecord) -> Option<&str> {
    operation
        .get("workspace")
        .and_then(table)?
        .get("source")
        .and_then(text)
}

fn remove_dotted(held: &mut Map, key: &str) {
    match key.split_once('.') {
        None => {
            held.remove(key);
        }
        Some((head, rest)) => {
            if let Some(inner) = held.get_mut(head).and_then(TryAsMut::<Map>::try_as_mut) {
                remove_dotted(inner, rest);
            }
        }
    }
}

/// The Agents `agent` extends, the nearest first, by key and else by alias, as the roster finds them; and the name that
/// no Agent has, when the line ends at one.
fn line<'a>(
    agent: &'a StoredRecord,
    agents: &'a Family,
) -> (Vec<(&'a str, &'a StoredRecord)>, Option<String>) {
    let mut found: Vec<(&str, &StoredRecord)> = Vec::new();
    let mut current = agent;
    while let Some(parent) = current.get_str("extends") {
        let named = agents.get_key_value(parent).or_else(|| {
            agents.iter().find(|(_, held)| {
                held.get("aliases")
                    .and_then(TryAsRef::<List>::try_as_ref)
                    .is_some_and(|aliases| aliases.iter().any(|alias| text(alias) == Some(parent)))
            })
        });
        let Some((key, record)) = named else {
            return (found, Some(parent.to_owned()));
        };
        if found.iter().any(|(seen, _)| *seen == key.as_str()) {
            break;
        }
        found.push((key.as_str(), record));
        current = record;
    }
    (found, None)
}

/// `agent` over the Agents of `line`, in what decides which secrets its Runs get and where they are sent, as the roster
/// resolves them.
fn merged(agent: &StoredRecord, line: &[(&str, &StoredRecord)]) -> StoredRecord {
    let filled = |record: &StoredRecord, field: &str| {
        record.get(field).is_some_and(|value| {
            table(value).is_none_or(|held| !held.is_empty())
                && TryAsRef::<List>::try_as_ref(value).is_none_or(|held| !held.is_empty())
        })
    };
    let mut whole = StoredRecord::new();
    let mut env = Map::new();
    for record in line.iter().rev().map(|(_, record)| *record).chain([agent]) {
        // A handler and routes each replace the other form of what is extended.
        for (field, other) in [("handler", "route"), ("route", "handler")] {
            if filled(record, field) {
                whole.remove(other);
            }
        }
        for field in ["handler", "route", "handler_settings", "pool"] {
            if filled(record, field)
                && let Some(value) = record.get(field)
            {
                whole.insert(field, value.clone());
            }
        }
        for entry in record
            .get("env")
            .and_then(table)
            .into_iter()
            .flat_map(|env| env.iter())
        {
            env.set(entry.key(), entry.value().clone());
        }
    }
    if !env.is_empty() {
        whole.insert("env", env);
    }
    whole
}

/// The records of one view before and after a write, and the scope whose own records are in it.
pub(super) struct Turn {
    pub(super) at: ConfigScope,
    /// The families read together; the names are judged in the first.
    pub(super) group: &'static [ConfigRecord],
    pub(super) before: World,
    pub(super) after: World,
    /// The global records before the write.
    pub(super) global: World,
    /// The records of the write's scope before it, without another scope's.
    pub(super) own: World,
    /// The Station's own records after it; none in the global view.
    station: World,
}

impl Turn {
    pub(super) fn judged(&self) -> ConfigRecord {
        self.group[0]
    }

    /// Whether the record counting here is the Station's own.
    pub(super) fn is_own(&self, record: ConfigRecord, key: &str) -> bool {
        self.station.get(record, key).is_some()
    }
}

/// The records of `families` at `scope`; none of a provider that does not list them.
fn layer(
    source: &dyn ConfigProvider,
    families: &[ConfigRecord],
    scope: &ConfigScope,
) -> Result<World, RosterError> {
    let mut world = World::default();
    for record in families {
        if *scope != ConfigScope::Global && !record.station_scoped() {
            continue;
        }
        match source.definitions(*record, scope) {
            Ok(held) => {
                world.0.insert(*record, held.records.into_iter().collect());
            }
            Err(error) if error.kind() == RosterErrorKind::ReadOnly => {}
            Err(error) => return Err(error),
        }
    }
    Ok(world)
}

/// The global records of `families`, then each Station's view of them with the records that are its own.
pub(super) fn worlds(
    source: &dyn ConfigProvider,
    families: &[ConfigRecord],
) -> Result<Vec<(ConfigScope, World, World)>, RosterError> {
    let global = layer(source, families, &ConfigScope::Global)?;
    let mut found = vec![(ConfigScope::Global, global.clone(), global.clone())];
    for scope in source.scopes()? {
        if scope != ConfigScope::Global {
            let own = layer(source, families, &scope)?;
            found.push((scope, global.over(&own), own));
        }
    }
    Ok(found)
}

/// The records of `held` that are `scope`'s own.
fn layer_of(held: &[FamilyAsRead], scope: &ConfigScope) -> World {
    let mut world = World::default();
    for family in held {
        let own = world.0.entry(family.record).or_default();
        for ((_, key), definition) in family.records.iter().filter(|((at, _), _)| at == scope) {
            own.insert(key.clone(), definition.clone());
        }
    }
    world
}

/// Every view that `changes` at `scope` has a part in, with the family whose names are judged there; and the families
/// as they were read for it, which must still be so when the change is made.
pub(super) fn turns(
    source: &dyn ConfigProvider,
    scope: &ConfigScope,
    changes: &[Change],
) -> Result<(Vec<Turn>, Vec<FamilyAsRead>), RosterError> {
    let mut found = Vec::new();
    let mut read: Vec<FamilyAsRead> = Vec::new();
    for group in GROUPS {
        if !changes.iter().any(|(record, _, _)| group.contains(record)) {
            continue;
        }
        // A global write is judged in every Station's view; a Station's in its own, over the global records.
        let scopes: Vec<Option<&ConfigScope>> = match scope {
            ConfigScope::Global => vec![None],
            own => vec![Some(&ConfigScope::Global), Some(own)],
        };
        let mut held: Vec<FamilyAsRead> = Vec::new();
        for record in group {
            for at in &scopes {
                if at.is_some_and(|at| *at != ConfigScope::Global) && !record.station_scoped() {
                    continue;
                }
                held.push(FamilyAsRead::read(source, *record, *at)?);
            }
        }
        let layer = |scope: &ConfigScope| layer_of(&held, scope);
        let global = layer(&ConfigScope::Global);
        let stations: BTreeSet<ConfigScope> = match scope {
            ConfigScope::Global => held
                .iter()
                .flat_map(|family| family.records.keys())
                .map(|(at, _)| at.clone())
                .filter(|at| *at != ConfigScope::Global)
                .collect(),
            own => [own.clone()].into(),
        };
        if *scope == ConfigScope::Global {
            found.push(Turn {
                at: ConfigScope::Global,
                group,
                before: global.clone(),
                after: global.with(changes),
                global: global.clone(),
                own: global.clone(),
                station: World::default(),
            });
        }
        for station in stations {
            let own = layer(&station);
            let before = global.over(&own);
            let (after, written, kept) = if *scope == ConfigScope::Global {
                (global.with(changes).over(&own), global.clone(), own)
            } else {
                let changed = own.with(changes);
                (global.over(&changed), own, changed)
            };
            found.push(Turn {
                at: station,
                group,
                before,
                after,
                global: global.clone(),
                own: written,
                station: kept,
            });
        }
        // One family is read for two groups: a change between the two reads refuses, whichever is kept.
        read.extend(held);
    }
    Ok((found, read))
}

#[cfg(test)]
pub(super) fn world(
    records: impl IntoIterator<Item = (ConfigRecord, &'static str, StoredRecord)>,
) -> World {
    let mut world = World::default();
    for (record, key, definition) in records {
        world
            .0
            .entry(record)
            .or_default()
            .insert(key.to_owned(), definition);
    }
    world
}
