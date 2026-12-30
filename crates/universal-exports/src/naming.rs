//! The right to name a stored secret in a record: the one check every write of a record goes through.
//!
//! A write that names a secret at a place where the stored record did not, or that keeps one while it changes where the
//! value is sent, needs `config.manage` on `config:secret` besides the right to the record. Whether the secret exists is
//! not looked at, so the answer says nothing of it. A credential moved out of a record is given only to the place
//! it came from: one named elsewhere by a person with the right is marked with that place (`named_by`).
//!
//! Where a secret goes is said by other records as well: a write or a removal is judged for every record it changes
//! that for ([`view`]), and there for the credentials those hold as values too.

use std::collections::BTreeSet;
use std::sync::Arc;

use ai6::bootstrap::SecretRef;
use ai6::directorates::m::provider_secrets::{changed_destinations, credential_name};
use ai6::directorates::q::AccountKind;
use ai6::directorates::q::moving::note_reviewed;
use ai6::directorates::q::secret_use::SecretPlace;
use ai6::guatiao::{FromValue as _, List, Map, TryAsRef, Value};
use ai6::{
    ConfigProvider, ConfigRecord, ConfigScope, FamilyAsRead, Person, RosterErrorKind, StoredRecord,
};
use axum::http::StatusCode;

use crate::config_secrets::{hide_known_credentials, placeholders};
use crate::roster::{audit, may_read, stored_record, target_of};
use crate::{ApiError, Gateway, resource_action_allowed};

#[path = "naming_view.rs"]
mod view;

#[path = "naming_settings.rs"]
mod settings;

#[path = "naming_sent.rs"]
mod sent;

#[path = "naming_shown.rs"]
mod shown;

#[path = "naming_held.rs"]
mod held;

pub(crate) use held::{Waits, unsaved};
pub(crate) use settings::says_where;
pub(crate) use shown::Asks;

use settings::named_by_settings;
use view::{Change, Turn, View, is_judged_with_others, turns};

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
    /// None where the record holds a credential as a value.
    secret: Option<String>,
    /// The reference as a Station reads it, which says the provider and its fields besides the secret; None where the
    /// secret is named another way.
    written: Option<SecretRef>,
    steps: Vec<String>,
    /// What the place itself tells of where the value goes; None where the record around it does ([`beside`]).
    told: Option<Told>,
}

/// What makes a place one that needs the right to the secrets by itself.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Why {
    /// A provider's schema says that the setting names a secret.
    Setting,
    /// No host describes the provider, so that any of its settings may name one.
    Unread,
    /// It says where credentials go that the record does not name: an account's, a harness's own login, all that a
    /// Run holds.
    Moves,
    /// It lets a secret provider without an address ask the Guácara on the Station's machine, so that every secret read
    /// through the record may come from there.
    AsksHere,
    /// It says where a secret provider asks, so that every secret read through the record comes from there.
    Asks,
}

/// Where the value of a secret goes, as the place itself tells.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Told {
    goes: Goes,
    why: Why,
    /// Whether both the name and where its value goes are the provider's own defaults.
    by_default: bool,
    /// The settings of `goes` that are not the provider's defaults, where a provider's settings name the secret.
    chosen: Goes,
}

/// The settings that say where a value goes.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
struct Goes {
    /// Those known to: any change of one counts.
    marked: Map,
    /// Those that may: a change counts as [`changed_destinations`] says.
    beside: Map,
}

impl Goes {
    /// The settings that differ from `known`.
    fn changed(&self, known: &Self) -> Vec<String> {
        let keys: BTreeSet<&str> = self
            .marked
            .iter()
            .chain(known.marked.iter())
            .map(|entry| entry.key())
            .collect();
        keys.into_iter()
            .filter(|key| self.marked.get(key) != known.marked.get(key))
            .map(str::to_owned)
            .chain(changed_destinations(&self.beside, &known.beside, &[]))
            .collect()
    }
}

impl Naming {
    /// Whether `other` names the same secret at the same place, wherever each sends it.
    fn is_like(&self, other: &Self) -> bool {
        let why = |naming: &Self| naming.told.as_ref().map(|told| told.why);
        self.secret == other.secret
            && self.steps == other.steps
            && self.written == other.written
            && why(self) == why(other)
    }
}

fn table(value: &Value) -> Option<&Map> {
    TryAsRef::<Map>::try_as_ref(value)
}

fn text(value: &Value) -> Option<&str> {
    TryAsRef::<str>::try_as_ref(value)
}

/// What `value`, a setting of a provider, names when a Station reads it as a secret reference, which it does of every
/// [`SecretRef`]: the secret, the key at the provider, or the provider where that needs no key. An `inline` one
/// names nothing.
fn read_as(value: &Value) -> Option<String> {
    match SecretRef::from_value(value).ok()? {
        SecretRef::Named(name) => Some(name),
        SecretRef::Provider(source) if source.provider == "inline" => None,
        SecretRef::Provider(source) if source.key.is_empty() => Some(source.provider),
        SecretRef::Provider(source) => Some(source.key),
        _ => None,
    }
}

/// What a table outside a provider's settings names when it is a secret reference: `{ secret = "..." }`, or a provider
/// and its key. A provider alone is no reference there: a record chooses its providers so, their settings beside them.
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

/// Whether `value`, from anywhere in a record, is a secret reference by its own form ([`referenced`]).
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
            Within::Record,
            &mut found,
        );
    }
    found
}

/// Where a value of a record stands.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Within {
    Record,
    /// It is the settings of a provider.
    Settings,
    /// It is a setting, or in one.
    Setting,
}

fn look(
    record: ConfigRecord,
    value: &Value,
    steps: &mut Vec<String>,
    within: Within,
    found: &mut Vec<Naming>,
) {
    let mut name = |secret: &str, written: Option<&Value>, steps: &[String]| {
        found.push(Naming {
            secret: Some(secret.to_owned()),
            written: written.and_then(|written| SecretRef::from_value(written).ok()),
            steps: steps.to_vec(),
            told: None,
        });
    };
    if within == Within::Setting
        && let Some(secret) = read_as(value)
    {
        name(&secret, Some(value), steps);
        return;
    }
    if let Some(items) = TryAsRef::<List>::try_as_ref(value) {
        for (at, item) in items.iter().enumerate() {
            steps.push(at.to_string());
            look(record, item, steps, within, found);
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
        name(secret, Some(value), steps);
        return;
    }
    let account = record == ConfigRecord::Pool && steps.len() == 2 && steps[0] == "account";
    if account {
        match held.get("secret").and_then(text) {
            Some(secret) => name(secret, None, steps),
            // One that names no credential reads the secret of its own name.
            None if reads_its_own(held) => name(&steps[1].clone(), None, steps),
            None => {}
        }
    }
    for entry in held.iter() {
        let key = entry.key();
        steps.push(key.to_owned());
        if key == "secrets"
            && within == Within::Record
            && let Some(listed) = TryAsRef::<List>::try_as_ref(entry.value())
        {
            for secret in listed.iter().filter_map(text) {
                found.push(Naming {
                    secret: Some(secret.to_owned()),
                    written: None,
                    steps: steps.clone(),
                    told: None,
                });
            }
        } else {
            // A secret provider's record holds its settings beside the provider, as a Source does.
            let within = if within != Within::Record || record == ConfigRecord::SecretProvider {
                Within::Setting
            } else if ["settings", "handler_settings", "config"].contains(&key)
                || key.ends_with("_config")
                || (steps.len() == 2 && steps[0] == "sources")
            {
                Within::Settings
            } else {
                Within::Record
            };
            look(record, entry.value(), steps, within, found);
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
                    SecretRef::from_value(entry.value()).is_ok()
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

/// What `view`, of a record of `record`, holds beside a secret named at `steps` that may say where its value goes, each
/// part under the place it has in the record.
fn beside(record: ConfigRecord, view: &View, steps: &[String]) -> Map {
    let definition = &view.whole;
    let mut found = Map::new();
    let mut pools = BTreeSet::new();
    let mut take = |path: &[&str]| {
        if let Some(value) = at(definition, path) {
            if path.last() == Some(&"pool") {
                pools.extend(text(value).map(|pool| format!("pool.{pool}")));
            }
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
        (ConfigRecord::Operation, ["workspace", ..]) => take(&["workspace"]),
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
    for entry in view.others.iter().filter(|entry| match record {
        ConfigRecord::Agent => pools.contains(entry.key()),
        ConfigRecord::Operation => steps.first() == Some(&"workspace"),
        _ => true,
    }) {
        found.set(entry.key(), entry.value().clone());
    }
    found
}

/// A place that names a secret the stored record did not name there, or that sends it somewhere else now.
#[derive(Debug, PartialEq, Eq)]
struct Asked {
    naming: Naming,
    /// What the write changes beside a name that stood there before.
    changed: Vec<String>,
    /// Whether the record takes the place from the one it extends or is under, and says nothing of it itself.
    inherited: bool,
}

/// The places among `named` of `sent` that need the right to the secret they name. One that a view of `known`, the
/// record as it was, names with the same destination needs none.
fn asked(
    record: ConfigRecord,
    (sent, named): (&View, &[Naming]),
    known: &[(View, Vec<Naming>)],
) -> Vec<Asked> {
    named
        .iter()
        .filter(|naming| !naming.told.as_ref().is_some_and(|told| told.by_default))
        .filter_map(|naming| {
            let mut changed = Vec::new();
            let differences = known.iter().flat_map(|(view, held)| {
                held.iter()
                    .filter(|held| held.is_like(naming))
                    .map(move |held| match (&naming.told, &held.told) {
                        (Some(sent), Some(held)) => sent.goes.changed(&held.goes),
                        _ => changed_destinations(
                            &beside(record, sent, &naming.steps),
                            &beside(record, view, &naming.steps),
                            &[],
                        ),
                    })
            });
            for differs in differences {
                if differs.is_empty() {
                    return None;
                }
                if changed.is_empty() {
                    changed = differs;
                }
            }
            Some(Asked {
                naming: naming.clone(),
                changed,
                inherited: false,
            })
        })
        .collect()
}

/// Whether `definition` itself holds what `steps` lead to. A list is taken whole or not at all, and a Source is never
/// inherited.
fn holds_itself(definition: &StoredRecord, steps: &[String]) -> bool {
    if steps.first().is_some_and(|step| step == "sources") {
        return true;
    }
    let mut at = Some(definition.value());
    for step in steps {
        match at.and_then(table) {
            Some(held) => at = held.get(step),
            None => break,
        }
    }
    at.is_some()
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

/// A secret moved out of another record that a record names, and the place to add to its `named_by`.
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
    /// What was read of the records that name a secret and of those that say where it goes: they must still be so when
    /// it is stored, whoever writes.
    pub(crate) kept: Vec<(ConfigRecord, String, Option<StoredRecord>)>,
    /// The families that were read together to judge it: another record may have come to send a secret where this one
    /// says, in any scope.
    pub(crate) families: Vec<FamilyAsRead>,
    /// Whether the writer has the right to the secrets; false when nothing asked for it.
    with_right: bool,
    /// Each written record that says where requests go: as it is stored, and the global one a Station's own replaces.
    held: Vec<(ConfigRecord, String, Vec<StoredRecord>)>,
    /// Where the written records send credentials, to be kept as saved by a person with the right.
    confirmed: Vec<sent::Confirmed>,
    /// What this save is the first by a person with the right to say yes to although it stood there before. Such a save
    /// waits for a yes to it ([`Named::asks`]).
    stood: Vec<shown::Stands>,
    /// The families whose records the person may read: a value is shown of those alone.
    readable: BTreeSet<ConfigRecord>,
    /// The variables this save sets as the first of such a person, a line for each record.
    first: Vec<String>,
}

impl Named {
    /// Notes in `definition`, `record`'s `key` of `scope` as it is about to be stored, which of its variables that say
    /// where requests go a person with the right to the secrets has saved. The note a sender writes counts for nothing.
    pub(crate) fn note_reviewed(
        &mut self,
        (record, scope, key): (ConfigRecord, &ConfigScope, &str),
        definition: &mut StoredRecord,
    ) {
        let held: Vec<&StoredRecord> = self
            .held
            .iter()
            .filter(|(held, at, _)| *held == record && at == key)
            .flat_map(|(_, _, stored)| stored)
            .collect();
        let first = note_reviewed(record, definition, &held, self.with_right);
        let (stood, set): (Vec<_>, Vec<_>) = first.into_iter().partition(|first| first.stood);
        self.stood.extend(
            stood.iter().map(|first| {
                shown::Stands::variable((record, scope, key), &first.name, definition)
            }),
        );
        if !set.is_empty() {
            let names: Vec<String> = set.into_iter().map(|first| first.name).collect();
            self.first.push(format!(
                "{}: saved with the right to the secrets for the first time: {}",
                target_of(record, scope, key),
                names.join(", ")
            ));
        }
    }

    /// What the save has to be answered yes to before it is made. Asked once every record went through
    /// [`Self::note_reviewed`].
    pub(crate) fn asks(&self, gateway: &Gateway) -> Asks {
        shown::asks(gateway, &self.stood, &self.readable)
    }
}

/// A record that a write leaves with a secret it may not keep or name without the right.
#[derive(Debug, PartialEq, Eq)]
struct Refused {
    record: ConfigRecord,
    scope: ConfigScope,
    key: String,
    /// The written records that say where its secrets go; empty when it is one of those written.
    by: Vec<(ConfigRecord, String)>,
    asked: Vec<Asked>,
}

/// What a write names, read beside what is stored.
struct Read {
    asked: Vec<Refused>,
    named: Named,
}

/// `named` as places a secret's record is marked with.
fn places(
    (record, scope, key): (ConfigRecord, &ConfigScope, &str),
    named: &[Naming],
) -> Vec<(String, SecretPlace)> {
    named
        .iter()
        // A variable's name is no name of a `[secret]` record.
        .filter(|naming| naming.told.is_none())
        .filter_map(|naming| {
            let secret = naming.secret.clone()?;
            Some((secret, place(record, scope, key, naming)))
        })
        .collect()
}

fn read(
    source: &dyn ConfigProvider,
    scope: &ConfigScope,
    changes: &[Change],
    reports: &ai6::providers::Reports,
) -> Result<Read, ai6::RosterError> {
    let mut found = Read {
        asked: Vec::new(),
        named: Named::default(),
    };
    let mut named_at: Vec<Vec<(String, SecretPlace)>> = Vec::new();
    for (record, key, changed) in changes {
        if is_judged_with_others(*record) {
            continue;
        }
        // Where a Station has no secret provider of its own, the global one of that name is asked.
        let beneath = if *record == ConfigRecord::SecretProvider && *scope != ConfigScope::Global {
            stored_record(source, *record, &ConfigScope::Global, key)?
        } else {
            None
        };
        let Some(definition) = changed.as_ref().or(beneath.as_ref()) else {
            continue;
        };
        let names = |definition: &StoredRecord| {
            let mut named = names_in(*record, definition);
            named.extend(named_by_settings(*record, definition, reports));
            named
        };
        let named = names(definition);
        if named.is_empty() {
            continue;
        }
        let stored = stored_record(source, *record, scope, key)?;
        let known: Vec<(View, Vec<Naming>)> = stored
            .as_ref()
            .or(beneath.as_ref())
            .into_iter()
            .map(|stored| (View::alone(stored), names(stored)))
            .collect();
        let asked = asked(*record, (&View::alone(definition), &named), &known);
        found.named.kept.push((*record, key.clone(), stored));
        // A removal leaves no name at this scope to mark a secret with.
        if changed.is_some() {
            named_at.push(places((*record, scope, key), &named));
        }
        if !asked.is_empty() {
            found.asked.push(Refused {
                record: *record,
                scope: scope.clone(),
                key: key.clone(),
                by: Vec::new(),
                asked,
            });
        }
    }
    let (turns, families) = turns(source, scope, changes)?;
    found.named.families = families;
    for turn in turns {
        judge_turn(&turn, scope, changes, reports, (&mut found, &mut named_at));
    }
    if !named_at.is_empty() {
        found.named.marks = marks(source, scope, &named_at)?;
    }
    let (confirmed, stood) = sent::confirmed(source, scope, changes, reports)?;
    found.named.confirmed = confirmed;
    found.named.stood = stood;
    Ok(found)
}

/// What the records of one view name after `changes`, into `found`, and where they name it, into `named_at`.
fn judge_turn(
    turn: &Turn,
    scope: &ConfigScope,
    changes: &[Change],
    reports: &ai6::providers::Reports,
    (found, named_at): (&mut Read, &mut Vec<Vec<(String, SecretPlace)>>),
) {
    let record = turn.judged();
    let here = turn.at == *scope;
    let changed = |(record, key): (ConfigRecord, &str)| {
        changes
            .iter()
            .any(|(changed, at, _)| *changed == record && at == key)
    };
    // What a written record types is its writer's: only the credentials of the others count.
    let untyped = turn.after.mapped(record, |key, definition| {
        if changed((record, key)) {
            hide_known_credentials(record, definition, reports);
        }
    });
    let values = |whole: &StoredRecord| {
        let mut shown = whole.clone();
        hide_known_credentials(record, &mut shown, reports);
        let typed = placeholders(whole);
        placeholders(&shown)
            .into_iter()
            .filter(move |steps| !typed.contains(steps))
            .map(|steps| Naming {
                secret: None,
                written: None,
                steps,
                told: None,
            })
            .collect::<Vec<_>>()
    };
    let mut read_with = BTreeSet::new();
    for (key, definition) in turn.after.family(record) {
        let written = changed((record, key.as_str()));
        // A family that is global alone is written in every Station's view as in the global one.
        let mine = written && (here || !record.station_scoped());
        let sent = turn.after.view(record, key, definition);
        let mut named = names_in(record, &sent.whole);
        named.extend(named_by_settings(record, &sent.whole, reports));
        named.extend(sent.told.iter().cloned());
        // The route that stores an Operation compares the values it takes from the ones above it.
        if !(mine && record == ConfigRecord::Operation)
            && let Some(untyped_definition) = untyped.get(record, key)
        {
            named.extend(values(&untyped.view(record, key, untyped_definition).whole));
        }
        if named.is_empty() {
            continue;
        }
        let stored = if mine {
            turn.own.get(record, key)
        } else {
            turn.before.get(record, key)
        };
        let mut known: Vec<View> = stored
            .map(|stored| turn.before.view(record, key, stored))
            .into_iter()
            .collect();
        if mine {
            if record == ConfigRecord::Operation {
                known.extend(turn.before.above(definition));
            }
        } else if stored != Some(definition) {
            // A Station's own record is gone, and the global one counts again.
            known.extend(
                turn.global
                    .get(record, key)
                    .map(|global| turn.global.view(record, key, global)),
            );
        }
        let mut known: Vec<(View, Vec<Naming>)> = known
            .into_iter()
            .map(|view| {
                let mut held = names_in(record, &view.whole);
                held.extend(named_by_settings(record, &view.whole, reports));
                held.extend(values(&view.whole));
                held.extend(view.told.iter().cloned());
                (view, held)
            })
            .collect();
        // What says where requests go is approved where the record takes it from: the Agent it extends, the global
        // record a Station's own replaces.
        if mine {
            let global = turn
                .global
                .get(record, key)
                .map(|global| turn.global.view(record, key, global));
            known.extend(
                turn.before
                    .extended(record, definition)
                    .into_iter()
                    .chain(global)
                    .map(|view| {
                        let held = view.told.clone();
                        (view, held)
                    }),
            );
        }
        let mut asked = asked(record, (&sent, &named), &known);
        for asked in &mut asked {
            asked.inherited = !holds_itself(definition, &asked.naming.steps);
        }
        if here {
            read_with.extend(sent.read.iter().cloned());
            if mine {
                let global = (turn.at != ConfigScope::Global)
                    .then(|| turn.global.get(record, key))
                    .flatten();
                found.named.held.push((
                    record,
                    key.clone(),
                    stored.into_iter().chain(global).cloned().collect(),
                ));
                found
                    .named
                    .kept
                    .push((record, key.clone(), stored.cloned()));
            } else {
                read_with.insert((record, key.clone()));
            }
        }
        if asked.is_empty() && !(mine && here) {
            continue;
        }
        let at = if turn.is_own(record, key) {
            &turn.at
        } else {
            &ConfigScope::Global
        };
        let places = places((record, at, key), &named);
        if !named_at.contains(&places) {
            named_at.push(places);
        }
        if !asked.is_empty()
            && !found
                .asked
                .iter()
                .any(|seen| seen.record == record && seen.key == *key)
        {
            found.asked.push(Refused {
                record,
                scope: at.clone(),
                key: key.clone(),
                by: if written {
                    Vec::new()
                } else {
                    changes
                        .iter()
                        .filter(|(record, _, _)| turn.group.contains(record))
                        .map(|(record, key, _)| (*record, key.clone()))
                        .collect()
                },
                asked,
            });
        }
    }
    // A Station's scope holds no record of a family that is global alone.
    read_with.retain(|(record, key)| {
        (*scope == ConfigScope::Global || record.station_scoped())
            && !changed((*record, key.as_str()))
    });
    found.named.kept.extend(
        read_with
            .into_iter()
            .map(|(record, key)| (record, key.clone(), turn.own.get(record, &key).cloned())),
    );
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
    at: (&Arc<dyn ConfigProvider>, &ConfigScope),
    writes: Vec<(ConfigRecord, String, StoredRecord)>,
) -> Result<Named, ApiError> {
    let changes = writes
        .into_iter()
        .map(|(record, key, definition)| (record, key, Some(definition)))
        .collect();
    judge(gateway, person, resource, at, changes).await
}

/// Refuses, as [`check`] does, the removal of `record`'s `key` at `scope` when a secret of another record goes
/// somewhere else without it. What it was judged on must still be stored when it is removed.
pub(crate) async fn check_removal(
    gateway: &Gateway,
    person: &Person,
    resource: &str,
    at: (&Arc<dyn ConfigProvider>, &ConfigScope),
    (record, key): (ConfigRecord, &str),
) -> Result<Named, ApiError> {
    let changes = vec![(record, key.to_owned(), None)];
    judge(gateway, person, |_| resource.to_owned(), at, changes).await
}

async fn judge(
    gateway: &Gateway,
    person: &Person,
    resource: impl Fn(ConfigRecord) -> String,
    (source, scope): (&Arc<dyn ConfigProvider>, &ConfigScope),
    changes: Vec<Change>,
) -> Result<Named, ApiError> {
    // Without a host to ask, a credential held as a value is known by its setting's name alone, and any setting of a
    // Source may name one.
    let reports = crate::providers::every_host(gateway)
        .await
        .unwrap_or_default();
    let (reading, at) = (source.clone(), scope.clone());
    let written: BTreeSet<ConfigRecord> = changes.iter().map(|(record, _, _)| *record).collect();
    let found =
        tokio::task::spawn_blocking(move || read(reading.as_ref(), &at, &changes, &reports))
            .await
            .map_err(|_| ApiError::internal())?
            .map_err(|_| ApiError::unavailable())?;
    if found.asked.is_empty()
        && found.named.marks.is_empty()
        && found.named.kept.is_empty()
        && found.named.confirmed.is_empty()
    {
        return Ok(found.named);
    }
    if resource_action_allowed(gateway, person.clone(), SECRETS.to_owned(), MANAGE).await? {
        let mut readable = BTreeSet::new();
        // An Operation is saved with the overlays it names.
        for record in written.into_iter().chain([ConfigRecord::Overlay]) {
            if may_read(gateway, person, record).await? {
                readable.insert(record);
            }
        }
        return Ok(Named {
            readable,
            with_right: true,
            ..found.named
        });
    }
    if found.asked.is_empty() {
        return Ok(Named {
            marks: Vec::new(),
            confirmed: Vec::new(),
            stood: Vec::new(),
            ..found.named
        });
    }
    // The families whose records the person may read: a refusal says what those hold and nothing of another's.
    let mut readable = BTreeSet::new();
    for record in found
        .asked
        .iter()
        .map(|refused| refused.record)
        .chain(TAKEN_FROM)
        .collect::<BTreeSet<_>>()
    {
        if may_read(gateway, person, record).await? {
            readable.insert(record);
        }
    }
    // What the write itself names or moves is said first; the records it changes that for only when it does neither.
    let own: Vec<&Refused> = found
        .asked
        .iter()
        .filter(|refused| refused.by.is_empty())
        .collect();
    let mut reasons: Vec<(ConfigRecord, String, String)> = own
        .iter()
        .map(|refused| {
            (
                refused.record,
                target_of(refused.record, &refused.scope, &refused.key),
                refusal(refused, &readable),
            )
        })
        .collect();
    if own.is_empty() {
        // One write is refused once, whatever number of records it changes that for.
        let mut beside: Vec<(&Refused, Vec<String>)> = Vec::new();
        for refused in &found.asked {
            let sent = sent_beside(refused, &readable);
            match beside.iter_mut().find(|(first, _)| first.by == refused.by) {
                Some((_, said)) if said.contains(&sent) => {}
                Some((_, said)) => said.push(sent),
                None => beside.push((refused, vec![sent])),
            }
        }
        reasons.extend(beside.into_iter().map(|(first, sent)| {
            let targets: Vec<String> = first
                .by
                .iter()
                .map(|(record, key)| target_of(*record, scope, key))
                .collect();
            (
                first.by[0].0,
                targets.join(", "),
                format!(
                    "{}: this needs {MANAGE} on {SECRETS}, besides the right to this record",
                    sent.join("; ")
                ),
            )
        }));
    }
    let mut said = Vec::new();
    for (record, target, reason) in &reasons {
        audit(
            gateway,
            person,
            &resource(*record),
            "roster.refused",
            &format!("{target}: {reason}"),
        )
        .await?;
        said.push(if reasons.len() == 1 {
            reason.clone()
        } else {
            format!("{target}: {reason}")
        });
    }
    Err(ApiError::refused(StatusCode::FORBIDDEN, said.join("; ")))
}

/// The families another record takes from, whose fields a refusal may list ([`shown_changes`]).
const TAKEN_FROM: [ConfigRecord; 4] = [
    ConfigRecord::Pool,
    ConfigRecord::Mcp,
    ConfigRecord::Sandbox,
    ConfigRecord::Overlay,
];

/// `changed` for a person who may read the records of `readable`: a field of another family's record is told as that
/// record's alone.
fn shown_changes(changed: &[String], readable: &BTreeSet<ConfigRecord>) -> String {
    let mut shown: Vec<String> = Vec::new();
    for field in changed {
        let from = TAKEN_FROM.iter().find(|record| {
            field
                .strip_prefix(record.name())
                .is_some_and(|rest| rest.starts_with('.'))
        });
        let said = match from {
            Some(record) if !readable.contains(record) => format!("the {record} it names"),
            _ => field.clone(),
        };
        if !shown.contains(&said) {
            shown.push(said);
        }
    }
    shown.join(", ")
}

/// The sentence that refuses a write. It starts with the place, where a form shows it. What the record inherits is
/// named only when the records it may take that from are `readable`.
fn refusal(refused: &Refused, readable: &BTreeSet<ConfigRecord>) -> String {
    let each: Vec<String> = refused
        .asked
        .iter()
        .map(|asked| {
            let place = asked.naming.steps.join(".");
            let changed = shown_changes(&asked.changed, readable);
            if asked.inherited && !readable.contains(&refused.record) {
                return format!(
                    "sending a credential that this record takes from another {} somewhere else",
                    refused.record
                );
            }
            match asked.naming.told.as_ref().map(|told| told.why) {
                Some(Why::Unread) if changed.is_empty() => {
                    return format!("{place}: a Source of a provider no Station describes, which may name any variable,");
                }
                Some(Why::Unread) => {
                    return format!("{place}: changing {changed}, which may name a variable or say where its value is sent,");
                }
                Some(Why::Moves) => {
                    return format!("{place}: setting what may say where a Run's credentials are sent");
                }
                Some(Why::AsksHere) => {
                    return format!("{place}: letting the Station's own machine say what these secrets are");
                }
                Some(Why::Asks) if changed.is_empty() => {
                    return format!("{place}: saying who is asked for these secrets");
                }
                Some(Why::Asks) => {
                    return format!("{place}: changing {changed}, which may say who is asked for these secrets,");
                }
                Some(Why::Setting) | None => {}
            }
            match (&asked.naming.secret, changed) {
                (Some(secret), changed) if changed.is_empty() => {
                    format!("{place}: naming the secret {secret:?} here")
                }
                (Some(secret), changed) => format!(
                    "{place}: keeping the secret {secret:?} while changing {changed}, which may say where it is sent,"
                ),
                (None, changed) if changed.is_empty() => {
                    format!("{place}: taking the credential another record holds here")
                }
                (None, changed) => format!(
                    "{place}: keeping the credential another record holds here while changing {changed}, which may say where it is sent,"
                ),
            }
        })
        .collect();
    format!(
        "{} needs {MANAGE} on {SECRETS}, besides the right to this record",
        each.join("; ")
    )
}

/// What a write changes of another record, which is named only when the person may read its family.
fn sent_beside(refused: &Refused, readable: &BTreeSet<ConfigRecord>) -> String {
    if readable.contains(&refused.record) {
        let other = target_of(refused.record, &refused.scope, &refused.key);
        let each: Vec<String> = refused
            .asked
            .iter()
            .map(|asked| {
                let what = match &asked.naming.secret {
                    Some(secret) => format!("the secret {secret:?}"),
                    None => "a credential".to_owned(),
                };
                let place = asked.naming.steps.join(".");
                if asked
                    .naming
                    .told
                    .as_ref()
                    .is_some_and(|told| told.why == Why::Moves)
                {
                    format!("sends its credentials where {place} may say")
                } else if asked.changed.is_empty() {
                    format!("is given {what} at {place}")
                } else {
                    format!(
                        "sends {what} at {place} where {} may say",
                        shown_changes(&asked.changed, readable)
                    )
                }
            })
            .collect();
        format!("{other} takes what this changes, and {}", each.join(", "))
    } else {
        match (refused.record, refused.by[0].0) {
            (ConfigRecord::Agent, ConfigRecord::Agent) => {
                "an Agent which extends this one is sent a secret"
            }
            (ConfigRecord::Agent, _) => "an Agent which draws from this pool is sent a secret",
            (ConfigRecord::Operation, ConfigRecord::Operation) => {
                "an Operation under this one is sent a secret"
            }
            (ConfigRecord::Operation, _) => {
                "an Operation whose Runs get this overlay is sent a secret"
            }
            (ConfigRecord::Theater, _) => "a Theater is sent the credentials of its Runs",
            _ => "a loadout which names this one is sent a secret",
        }
        .to_owned()
    }
}

/// Writes in the record of each moved secret that `named` found where it is named now, and drops the places of the same
/// record that name it no more; and keeps where the records send credentials as saved by a person with the right.
/// Answers what the save approved, which one audit row names. The records are stored already: what could not be written
/// is said, not refused.
pub(crate) async fn mark(
    gateway: &Gateway,
    person: &Person,
    source: &Arc<dyn ConfigProvider>,
    named: Named,
) -> Vec<String> {
    let mut said = shown::approved(&named.stood, &named.readable);
    said.extend(named.first);
    if !named.stood.is_empty() {
        let approved = shown::names(&named.stood);
        if audit(gateway, person, SECRETS, "roster.approve", &approved)
            .await
            .is_err()
        {
            eprintln!(
                "universal-exports: the audit row of what was approved could not be written: {approved}"
            );
        }
    }
    if !named.confirmed.is_empty() {
        let (writing, confirmed) = (source.clone(), named.confirmed);
        let kept = tokio::task::spawn_blocking(move || {
            confirmed.iter().try_for_each(|places| {
                writing.note_destinations(
                    places.record,
                    &places.scope,
                    &places.key,
                    &places.digests,
                )
            })
        })
        .await;
        if !matches!(kept, Ok(Ok(()))) {
            said.push(
                "that you approved where these records send credentials could not be kept, so Overview goes on listing \
                 them: save them again"
                    .to_owned(),
            );
        }
    }
    for mark in named.marks {
        let (writing, actor, wanted) = (source.clone(), crate::actor_of(person), mark.clone());
        let tries = gateway.config.unex().moved_credentials.mark_tries;
        let marked = tokio::task::spawn_blocking(move || {
            let _acting = ai6::acting_as(&actor);
            write_mark(writing.as_ref(), &wanted, tries)
        })
        .await;
        let target = format!("secret {} named by {}", mark.secret, mark.place);
        if !matches!(marked, Ok(Ok(true))) {
            eprintln!("universal-exports: {target} could not be written in the secret's record");
            said.push(format!(
                "the secret {:?} was moved out of another record, and that it is named here could not be written in its record, so no Run is given it: save this record again",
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

/// Writes `mark` in its secret's record, tried `tries` times when another writer changes the
/// record meanwhile; `false` when each try met one.
fn write_mark(
    source: &dyn ConfigProvider,
    mark: &Mark,
    tries: u32,
) -> Result<bool, ai6::RosterError> {
    for _ in 0..tries {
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
