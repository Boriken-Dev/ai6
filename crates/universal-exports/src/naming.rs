//! The right to name a stored secret in a record: the one check every write of a record goes through.
//!
//! A write that names a secret at a place where the stored record did not, or that keeps one while it changes where the
//! value is sent, needs `config.manage` on `config:secret` besides the right to the record. Whether the secret exists is
//! not looked at, so the answer says nothing of it. A credential moved out of an account pool is given only to the place
//! it came from: one named elsewhere by a person with the right is marked with that place (`named_by`).

use std::collections::BTreeMap;
use std::sync::Arc;

use ai6::directorates::m::provider_secrets::changed_destinations;
use ai6::directorates::q::AccountKind;
use ai6::directorates::q::secret_use::SecretPlace;
use ai6::guatiao::{List, Map, TryAsRef, Value};
use ai6::{ConfigProvider, ConfigRecord, ConfigScope, Person, RosterErrorKind, StoredRecord};
use axum::http::StatusCode;

use crate::config_secrets::credential_name;
use crate::roster::{audit, stored_record};
use crate::{ApiError, Gateway, resource_action_allowed};

/// The secrets' records.
const SECRETS: &str = "config:secret";
/// What naming a secret needs on them.
const MANAGE: &str = "config.manage";

/// Fields of a record that say nothing of where a value goes.
const PLAIN: [&str; 7] = [
    "title",
    "description",
    "note",
    "labels",
    "priority",
    "max_concurrent",
    "secret",
];

/// A secret a record names, and the keys and list positions that lead to the name.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Naming {
    secret: String,
    steps: Vec<String>,
}

fn table(value: &Value) -> Option<&Map> {
    TryAsRef::<Map>::try_as_ref(value)
}

fn text(value: &Value) -> Option<&str> {
    TryAsRef::<str>::try_as_ref(value)
}

/// What a table names when it is a secret reference: `{ secret = "..." }`, or a provider and its key.
fn referenced(table: &Map) -> Option<&str> {
    let held = |key: &str| {
        table
            .get(key)
            .and_then(text)
            .filter(|held| !held.is_empty())
    };
    match held("secret") {
        Some(secret) if table.len() == 1 => Some(secret),
        _ => held("provider")
            .filter(|provider| *provider != "inline")
            .and(held("key")),
    }
}

/// Whether `value` is a secret reference.
fn is_reference(value: &Value) -> bool {
    table(value).is_some_and(|table| referenced(table).is_some())
}

/// Every place of `definition`, a record of `record`, that names a secret. A `[secret]` record names none: writing one
/// is itself the right asked for.
fn names_in(record: ConfigRecord, definition: &StoredRecord) -> Vec<Naming> {
    let mut found = Vec::new();
    if record != ConfigRecord::Secret {
        look(
            record,
            definition.value(),
            &mut Vec::new(),
            false,
            &mut found,
        );
    }
    found
}

fn look(
    record: ConfigRecord,
    value: &Value,
    steps: &mut Vec<String>,
    settings: bool,
    found: &mut Vec<Naming>,
) {
    let mut name = |secret: &str, steps: &[String]| {
        found.push(Naming {
            secret: secret.to_owned(),
            steps: steps.to_vec(),
        });
    };
    if let Some(items) = TryAsRef::<List>::try_as_ref(value) {
        for (at, item) in items.iter().enumerate() {
            steps.push(at.to_string());
            look(record, item, steps, settings, found);
            steps.pop();
        }
        return;
    }
    let Some(held) = table(value) else {
        return;
    };
    // A record, and a Source, hold a provider's name beside its settings and are no reference themselves.
    let whole = steps.is_empty() || (steps.len() == 2 && steps[0] == "sources");
    if !whole && let Some(secret) = referenced(held) {
        name(secret, steps);
        return;
    }
    let account = record == ConfigRecord::Pool && steps.len() == 2 && steps[0] == "account";
    if account {
        match held.get("secret").and_then(text) {
            Some(secret) => name(secret, steps),
            // One that names no credential reads the secret of its own name.
            None if reads_its_own(held) => name(&steps[1].clone(), steps),
            None => {}
        }
    }
    for entry in held.iter() {
        let key = entry.key();
        steps.push(key.to_owned());
        if key == "secrets"
            && !settings
            && let Some(listed) = TryAsRef::<List>::try_as_ref(entry.value())
        {
            for secret in listed.iter().filter_map(text) {
                found.push(Naming {
                    secret: secret.to_owned(),
                    steps: steps.clone(),
                });
            }
        } else {
            let settings = settings
                || ["settings", "handler_settings", "config"].contains(&key)
                || key.ends_with("_config")
                || (steps.len() == 2 && steps[0] == "sources");
            look(record, entry.value(), steps, settings, found);
        }
        steps.pop();
    }
}

/// Whether an account that names no secret reads the one of its own name.
fn reads_its_own(account: &Map) -> bool {
    let Some(kind) = account.get("kind").and_then(text) else {
        return false;
    };
    AccountKind::parse(kind).is_none_or(AccountKind::reads_secret)
        && account.get("credentials").and_then(text) != Some("sign-in")
        && !account
            .get("settings")
            .and_then(table)
            .is_some_and(|settings| {
                settings.iter().any(|entry| {
                    is_reference(entry.value())
                        || (text(entry.value()).is_some() && holds_credential(entry.key()))
                })
            })
}

/// Whether the name of a setting says it holds a credential. A bare `key` is one in an account's settings.
fn holds_credential(name: &str) -> bool {
    name == "key" || credential_name(name)
}

/// The value `path` leads to.
fn at<'a>(definition: &'a StoredRecord, path: &[&str]) -> Option<&'a Value> {
    path.iter().try_fold(
        definition.value(),
        |at, step| match TryAsRef::<List>::try_as_ref(at) {
            Some(list) => list.get(step.parse::<usize>().ok()?),
            None => table(at)?.get(step),
        },
    )
}

/// `value` without its secret references and the texts whose name says they are credentials: neither says where
/// another secret is sent.
fn addresses(value: &Value) -> Value {
    if let Some(held) = table(value) {
        let mut kept = Map::new();
        for entry in held.iter() {
            let credential = text(entry.value()).is_some() && credential_name(entry.key());
            if !credential && !is_reference(entry.value()) {
                kept.set(entry.key(), addresses(entry.value()));
            }
        }
        return kept.into();
    }
    if let Some(items) = TryAsRef::<List>::try_as_ref(value) {
        let mut kept = List::new();
        for item in items.iter() {
            kept.push(addresses(item));
        }
        return kept.into();
    }
    value.clone()
}

/// What `definition` holds beside a secret named at `steps` that may say where its value goes, each part under the
/// place it has in the record.
fn beside(record: ConfigRecord, definition: &StoredRecord, steps: &[String]) -> Map {
    let mut found = Map::new();
    let mut take = |path: &[&str]| {
        if let Some(value) = at(definition, path) {
            found.set(&path.join("."), addresses(value));
        }
    };
    let own: Vec<String> = table(definition.value())
        .into_iter()
        .flat_map(|record| record.iter())
        .map(|entry| entry.key().to_owned())
        .collect();
    let steps: Vec<&str> = steps.iter().map(String::as_str).collect();
    match (record, steps.as_slice()) {
        (ConfigRecord::Pool, ["account", account, ..]) => {
            take(&["handler"]);
            take(&["login_command"]);
            for field in at(definition, &["account", account])
                .and_then(table)
                .into_iter()
                .flat_map(|account| account.iter())
                .filter(|entry| !PLAIN.contains(&entry.key()))
            {
                take(&["account", account, field.key()]);
            }
        }
        (ConfigRecord::Agent, steps) => {
            for field in ["handler", "handler_settings", "env", "pool"] {
                take(&[field]);
                // The Agent's own settings go to every route, a route's to that route.
                match steps {
                    ["route", route, ..] => take(&["route", route, field]),
                    _ => {
                        let routes = at(definition, &["route"])
                            .and_then(TryAsRef::<List>::try_as_ref)
                            .map_or(0, |list| list.len());
                        for route in 0..routes {
                            take(&["route", &route.to_string(), field]);
                        }
                    }
                }
            }
        }
        (ConfigRecord::Loadout, _) => {
            for field in ["env", "operation", "mcp", "overlays", "sandbox"] {
                take(&[field]);
            }
        }
        (ConfigRecord::Overlay, _) => {
            for field in ["source", "path", "hooks"] {
                take(&[field]);
            }
        }
        (ConfigRecord::Operation, ["sources", source, ..]) => take(&["sources", source]),
        (ConfigRecord::Operation, ["workspace", ..]) => {
            take(&["workspace"]);
            take(&["parent"]);
        }
        (ConfigRecord::Unex, ["authenticators", entry, ..]) => take(&["authenticators", entry]),
        (ConfigRecord::Unex, [first, ..]) => {
            take(&[first]);
            if let Some(chooser) = first.strip_suffix("_config") {
                take(&[chooser]);
            }
        }
        (ConfigRecord::Operation, [first, ..]) => take(&[first]),
        _ => {
            for field in own.iter().filter(|field| !PLAIN.contains(&field.as_str())) {
                take(&[field]);
            }
        }
    }
    found
}

/// `agent` with what it takes from the Agents it extends that decides which secrets its Runs get and where they are
/// sent, as the roster resolves them: `agents` are the records of every Agent.
fn resolved(agent: &StoredRecord, agents: &BTreeMap<String, StoredRecord>) -> StoredRecord {
    let mut line = vec![agent];
    let mut seen = Vec::new();
    while let Some(parent) = line.last().and_then(|agent| agent.get_str("extends"))
        && !seen.contains(&parent)
        && let Some((_, record)) = agents.get_key_value(parent).or_else(|| {
            agents.iter().find(|(_, held)| {
                held.get("aliases")
                    .and_then(TryAsRef::<List>::try_as_ref)
                    .is_some_and(|aliases| aliases.iter().any(|alias| text(alias) == Some(parent)))
            })
        })
    {
        seen.push(parent);
        line.push(record);
    }
    let filled = |record: &StoredRecord, field: &str| {
        record.get(field).is_some_and(|value| {
            table(value).is_none_or(|held| held.len() > 0)
                && TryAsRef::<List>::try_as_ref(value).is_none_or(|held| held.len() > 0)
        })
    };
    let mut whole = StoredRecord::new();
    let mut env = Map::new();
    for record in line.iter().rev() {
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
    if env.len() > 0 {
        whole.insert("env", env);
    }
    whole
}

/// A place that names a secret the stored record did not name there, or that sends it somewhere else now.
#[derive(Debug, PartialEq, Eq)]
struct Asked {
    naming: Naming,
    /// What the write changes beside a name that stood there before.
    changed: Vec<String>,
}

/// The places of `sent` that need the right to the secret they name, `stored` being the record as it is.
fn asked(
    record: ConfigRecord,
    sent: &StoredRecord,
    stored: Option<&StoredRecord>,
) -> (Vec<Naming>, Vec<Asked>) {
    let named = names_in(record, sent);
    let held = stored.map_or_else(Vec::new, |stored| names_in(record, stored));
    let asked = named
        .iter()
        .filter_map(|naming| {
            let changed = match stored.filter(|_| held.contains(naming)) {
                None => Vec::new(),
                Some(stored) => {
                    let changed = changed_destinations(
                        &beside(record, sent, &naming.steps),
                        &beside(record, stored, &naming.steps),
                        &[],
                    );
                    if changed.is_empty() {
                        return None;
                    }
                    changed
                }
            };
            Some(Asked {
                naming: naming.clone(),
                changed,
            })
        })
        .collect();
    (named, asked)
}

/// The place `naming` of the record `key` as a secret's `named_by` writes it.
fn place(record: ConfigRecord, scope: &ConfigScope, key: &str, naming: &Naming) -> SecretPlace {
    let steps = match (record, naming.steps.as_slice()) {
        (ConfigRecord::Pool, [_, account]) => vec![account.clone()],
        (ConfigRecord::Pool, [_, account, _, setting @ ..]) => {
            vec![account.clone(), setting.join(".")]
        }
        (_, steps) => steps.to_vec(),
    };
    SecretPlace {
        record,
        scope: scope_label(scope),
        key: key.to_owned(),
        steps,
    }
}

fn scope_label(scope: &ConfigScope) -> String {
    match scope {
        ConfigScope::Global => "global".to_owned(),
        other => other.as_text(),
    }
}

/// A secret moved out of a pool that a record names, and the place to add to its `named_by`.
#[derive(Debug, Clone)]
struct Mark {
    scope: ConfigScope,
    secret: String,
    place: SecretPlace,
    /// Every place of the same record that names it.
    held: Vec<SecretPlace>,
}

/// What [`check`] found in a write it let through.
#[derive(Debug, Default)]
pub(crate) struct Named {
    marks: Vec<Mark>,
    /// The records that keep a name without the right to it, which must still be what was read when they are stored.
    pub(crate) kept: Vec<(ConfigRecord, String, Option<StoredRecord>)>,
}

/// What a write names, read beside what is stored.
struct Read {
    asked: Vec<(ConfigRecord, String, Vec<Asked>)>,
    named: Named,
}

fn read(
    source: &dyn ConfigProvider,
    scope: &ConfigScope,
    writes: &[(ConfigRecord, String, StoredRecord)],
) -> Result<Read, ai6::RosterError> {
    let agents = |scopes: &[&ConfigScope]| -> Result<BTreeMap<String, StoredRecord>, _> {
        let mut held = BTreeMap::new();
        for scope in scopes {
            held.extend(source.definitions(ConfigRecord::Agent, scope)?.records);
        }
        Ok::<_, ai6::RosterError>(held)
    };
    let before = if writes
        .iter()
        .any(|(record, _, _)| *record == ConfigRecord::Agent)
    {
        match scope {
            ConfigScope::Global => agents(&[scope])?,
            own => agents(&[&ConfigScope::Global, own])?,
        }
    } else {
        BTreeMap::new()
    };
    let mut after = before.clone();
    for (record, key, definition) in writes {
        if *record == ConfigRecord::Agent {
            after.insert(key.clone(), definition.clone());
        }
    }
    let mut found = Read {
        asked: Vec::new(),
        named: Named::default(),
    };
    let mut places = Vec::new();
    for (record, key, definition) in writes {
        let (sent, known);
        let (named, asked) = if *record == ConfigRecord::Agent {
            sent = resolved(definition, &after);
            if names_in(*record, &sent).is_empty() {
                continue;
            }
            let stored = stored_record(source, *record, scope, key)?;
            known = stored.as_ref().map(|stored| resolved(stored, &before));
            found.named.kept.push((*record, key.clone(), stored));
            self::asked(*record, &sent, known.as_ref())
        } else {
            if names_in(*record, definition).is_empty() {
                continue;
            }
            let stored = stored_record(source, *record, scope, key)?;
            let read = self::asked(*record, definition, stored.as_ref());
            found.named.kept.push((*record, key.clone(), stored));
            read
        };
        let held: Vec<(String, SecretPlace)> = named
            .iter()
            .map(|naming| (naming.secret.clone(), place(*record, scope, key, naming)))
            .collect();
        places.push(held);
        if !asked.is_empty() {
            found.asked.push((*record, key.clone(), asked));
        }
    }
    if !places.is_empty() {
        found.named.marks = marks(source, scope, &places)?;
    }
    Ok(found)
}

/// The marks that the moved secrets among `places`, one list for each record of `scope`, do not have yet.
fn marks(
    source: &dyn ConfigProvider,
    scope: &ConfigScope,
    places: &[Vec<(String, SecretPlace)>],
) -> Result<Vec<Mark>, ai6::RosterError> {
    // A global record may name a Station's own secret; a Station's record names its own or a global one.
    let scopes = match scope {
        ConfigScope::Global => source.scopes()?,
        own => vec![ConfigScope::Global, own.clone()],
    };
    let mut found = Vec::new();
    for scope in scopes {
        let secrets = match source.definitions(ConfigRecord::Secret, &scope) {
            Ok(held) => held.records,
            Err(error) if error.kind() == RosterErrorKind::ReadOnly => continue,
            Err(error) => return Err(error),
        };
        for (secret, record) in &secrets {
            let Some(from) = record.get_str("moved_from") else {
                continue;
            };
            let marked = named_by(record);
            for named in places {
                let held: Vec<SecretPlace> = named
                    .iter()
                    .filter(|(name, _)| name == secret)
                    .map(|(_, place)| place.clone())
                    .collect();
                found.extend(
                    held.iter()
                        .filter(|place| place.to_string() != from && !marked.contains(place))
                        .map(|place| Mark {
                            scope: scope.clone(),
                            secret: secret.clone(),
                            place: place.clone(),
                            held: held.clone(),
                        }),
                );
            }
        }
    }
    Ok(found)
}

/// The places a secret's record says it was named at.
fn named_by(record: &StoredRecord) -> Vec<SecretPlace> {
    record
        .get("named_by")
        .and_then(TryAsRef::<List>::try_as_ref)
        .into_iter()
        .flat_map(|places| places.iter())
        .filter_map(|place| SecretPlace::parse(text(place)?))
        .collect()
}

/// Refuses the write of `writes` at `scope` when it names a stored secret, or sends one somewhere else, and `person`
/// has no right to the secrets: 403, audited under `resource`. `writes` are as they will be stored, with the credentials
/// a read held back put back. What it lets through is given to [`mark`] once the records are stored.
pub(crate) async fn check(
    gateway: &Gateway,
    person: &Person,
    resource: impl Fn(ConfigRecord) -> String,
    (source, scope): (&Arc<dyn ConfigProvider>, &ConfigScope),
    writes: Vec<(ConfigRecord, String, StoredRecord)>,
) -> Result<Named, ApiError> {
    let (reading, at) = (source.clone(), scope.clone());
    let found = tokio::task::spawn_blocking(move || read(reading.as_ref(), &at, &writes))
        .await
        .map_err(|_| ApiError::internal())?
        .map_err(|_| ApiError::unavailable())?;
    if found.asked.is_empty() && found.named.marks.is_empty() {
        return Ok(found.named);
    }
    if resource_action_allowed(gateway, person.clone(), SECRETS.to_owned(), MANAGE).await? {
        return Ok(Named {
            kept: Vec::new(),
            ..found.named
        });
    }
    if found.asked.is_empty() {
        return Ok(Named {
            marks: Vec::new(),
            ..found.named
        });
    }
    let mut said = Vec::new();
    for (record, key, asked) in &found.asked {
        let reason = refusal(asked);
        let target = crate::roster::target_of(*record, scope, key);
        audit(
            gateway,
            person,
            &resource(*record),
            "roster.refused",
            &format!("{target}: {reason}"),
        )
        .await?;
        said.push(if found.asked.len() == 1 {
            reason
        } else {
            format!("{target}: {reason}")
        });
    }
    Err(ApiError::refused(StatusCode::FORBIDDEN, said.join("; ")))
}

/// The sentence that refuses a write. It starts with the place, where a form shows it.
fn refusal(asked: &[Asked]) -> String {
    let each: Vec<String> = asked
        .iter()
        .map(|asked| {
            let (place, secret) = (asked.naming.steps.join("."), &asked.naming.secret);
            if asked.changed.is_empty() {
                format!("{place}: naming the secret {secret:?} here")
            } else {
                format!(
                    "{place}: keeping the secret {secret:?} while changing {}, which may say where it is sent,",
                    asked.changed.join(", ")
                )
            }
        })
        .collect();
    format!(
        "{} needs {MANAGE} on {SECRETS}, besides the right to this record",
        each.join("; ")
    )
}

/// Writes in the record of each moved secret that `named` found where it is named now, and drops the places of the same
/// record that name it no more. The records are stored already: what could not be marked is said, not refused.
pub(crate) async fn mark(
    gateway: &Gateway,
    person: &Person,
    source: &Arc<dyn ConfigProvider>,
    named: Named,
) -> Vec<String> {
    let mut said = Vec::new();
    for mark in named.marks {
        let (writing, actor, wanted) = (source.clone(), crate::actor_of(person), mark.clone());
        let marked = tokio::task::spawn_blocking(move || {
            let _acting = ai6::acting_as(&actor);
            write_mark(writing.as_ref(), &wanted)
        })
        .await;
        let target = format!("secret {} named by {}", mark.secret, mark.place);
        if !matches!(marked, Ok(Ok(true))) {
            eprintln!("universal-exports: {target} could not be written in the secret's record");
            said.push(format!(
                "the secret {:?} was moved out of an account pool, and that it is named here could not be written in its record, so no Run is given it: save this record again",
                mark.secret
            ));
        } else if audit(gateway, person, SECRETS, "roster.update", &target)
            .await
            .is_err()
        {
            eprintln!("universal-exports: the audit row of {target} could not be written");
        }
    }
    said
}

/// How often a mark is tried when another writer changes the secret's record meanwhile.
const MARK_TRIES: usize = 5;

fn write_mark(source: &dyn ConfigProvider, mark: &Mark) -> Result<bool, ai6::RosterError> {
    for _ in 0..MARK_TRIES {
        let Some(stored) = stored_record(source, ConfigRecord::Secret, &mark.scope, &mark.secret)?
        else {
            return Ok(false);
        };
        let mut places = named_by(&stored);
        places.retain(|place| !place.same_record(&mark.place) || mark.held.contains(place));
        if !places.contains(&mark.place) {
            places.push(mark.place.clone());
        }
        let mut written = List::new();
        for place in &places {
            written.push(place.to_string());
        }
        let next = stored.clone().with("named_by", written);
        match source.put_if(
            ConfigRecord::Secret,
            &mark.scope,
            &mark.secret,
            Some(&stored),
            &next,
        ) {
            Ok(_) => return Ok(true),
            Err(error) if error.kind() == RosterErrorKind::Conflict => {}
            Err(error) => return Err(error),
        }
    }
    Ok(false)
}

#[cfg(test)]
#[path = "naming_tests.rs"]
mod tests;
