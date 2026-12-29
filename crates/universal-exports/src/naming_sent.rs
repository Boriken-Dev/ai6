//! Where a stored record sends credentials it does not hold itself, place by place: to tell a place that a person with
//! the right to the secrets has saved from one that was stored before that was asked.

use std::collections::{BTreeMap, BTreeSet};

use ai6::directorates::m::provider_secrets::changed_destinations;
use ai6::guatiao::{List, Map, TryAsRef, Value};
use ai6::{ConfigProvider, ConfigRecord, ConfigScope, RosterError, RosterErrorKind, StoredRecord};
use sha2::{Digest, Sha256};

use super::shown::{self, Stands};
use super::view::{Change, moving_theater, said_of, texts};
use super::{Goes, Why, named_by_settings, table, text};
use crate::roster::stored_record;

/// The families whose places are kept with a digest. An Agent and a loadout say it themselves (`reviewed_env`).
pub(super) const KEPT: [ConfigRecord; 3] = [
    ConfigRecord::Operation,
    ConfigRecord::Theater,
    ConfigRecord::Overlay,
];

/// Starts a digest that covers what is no text. One of texts alone has no such mark, and is the same in both.
const COVERS_ALL: &str = "2:";

/// A place of a record that sends credentials, and what there says where.
#[derive(Debug, Clone)]
pub(super) struct Sent {
    /// The place as a person reads it.
    pub(super) place: String,
    /// The secret it names.
    pub(super) secret: Option<String>,
    goes: Goes,
}

impl Sent {
    fn new(steps: &[String], secret: Option<&str>, goes: Goes) -> Self {
        Self {
            place: steps.join("."),
            secret: secret.map(str::to_owned),
            goes,
        }
    }

    /// All that says where its credentials go.
    pub(super) fn goes(&self) -> Map {
        let mut all = self.goes.beside.clone();
        for entry in self.goes.marked.iter() {
            all.set(entry.key(), entry.value().clone());
        }
        all
    }

    /// The digest kept once a person with the right has saved it: over every text, number and switch, but for a number
    /// a person without the right may change, which counts as being there.
    pub(super) fn digest(&self) -> String {
        if texts_alone(&self.goes().into()) {
            return self.digest_of_texts();
        }
        let mut goes = covered(&self.goes.beside, true, &mut Vec::new());
        for entry in covered(&self.goes.marked, false, &mut Vec::new()).iter() {
            goes.set(entry.key(), entry.value().clone());
        }
        format!("{COVERS_ALL}{}", self.hash(&sorted(&goes.into())))
    }

    /// The digest over the texts alone. A place kept with it was approved whatever its numbers and switches are.
    fn digest_of_texts(&self) -> String {
        self.hash(&said(&self.goes().into()))
    }

    fn hash(&self, goes: &Value) -> String {
        let held = StoredRecord::new()
            .with("place", self.place.as_str())
            .with("secret", self.secret.as_deref().unwrap_or_default())
            .with("goes", goes.clone());
        data_encoding::HEXLOWER.encode(&Sha256::digest(held.to_string().as_bytes())[..12])
    }

    /// Whether `noted`, the digests kept of its record, say that a person with the right saved it.
    pub(super) fn is_in(&self, noted: &BTreeSet<String>) -> bool {
        noted.contains(&self.digest()) || noted.contains(&self.digest_of_texts())
    }
}

/// Where `definition`, a record of `record`, sends credentials, but for what a provider does by itself: a Source's
/// variable and address, an Operation's overlays, a Theater's host, proxy and runner, an overlay's own source.
pub(super) fn places(
    record: ConfigRecord,
    definition: &StoredRecord,
    reports: &ai6::providers::Reports,
) -> Vec<Sent> {
    let marked = |goes: Map| Goes {
        marked: goes,
        beside: Map::new(),
    };
    let mut found: Vec<Sent> = Vec::new();
    match record {
        ConfigRecord::Operation => {
            for naming in named_by_settings(record, definition, reports) {
                if let Some(told) = &naming.told
                    && told.why == Why::Setting
                    && !told.by_default
                {
                    found.push(Sent::new(
                        &naming.steps,
                        naming.secret.as_deref(),
                        told.chosen.clone(),
                    ));
                }
            }
            for name in texts(definition.get("overlays")) {
                found.push(Sent::new(
                    &["overlays".to_owned(), name],
                    None,
                    Goes::default(),
                ));
            }
        }
        ConfigRecord::Theater => {
            for naming in moving_theater(definition) {
                if let Some(told) = naming.told {
                    found.push(Sent::new(&naming.steps, None, told.goes));
                }
            }
        }
        ConfigRecord::Overlay => {
            let said = table(definition.value()).map(said_of).unwrap_or_default();
            if !said.is_empty() {
                let fields: Vec<&str> = said.iter().map(|entry| entry.key()).collect();
                found.push(Sent::new(&[fields.join(", ")], None, marked(said)));
            }
        }
        _ => {}
    }
    found
}

/// The Sources of `definition`, an Operation's record, whose provider no host describes: whether one names a secret, and
/// where that goes, is not known.
pub(super) fn undescribed(
    definition: &StoredRecord,
    reports: &ai6::providers::Reports,
) -> Vec<String> {
    named_by_settings(ConfigRecord::Operation, definition, reports)
        .into_iter()
        .filter(|naming| {
            naming
                .told
                .as_ref()
                .is_some_and(|told| told.why == Why::Unread)
        })
        .map(|naming| naming.steps.join("."))
        .collect()
}

/// `value` with the keys of its tables in order.
pub(super) fn sorted(value: &Value) -> Value {
    mapped(value, &|leaf| leaf.clone())
}

/// `value` with its keys in order and its texts alone: anything else counts as being there.
fn said(value: &Value) -> Value {
    mapped(value, &|leaf| text(leaf).unwrap_or_default().into())
}

/// `value` with the keys of its tables in order and `leaf` of each value that is no table and no list.
fn mapped(value: &Value, leaf: &dyn Fn(&Value) -> Value) -> Value {
    if let Some(held) = table(value) {
        let keys: BTreeSet<&str> = held.iter().map(|entry| entry.key()).collect();
        let mut kept = Map::new();
        for key in keys {
            if let Some(value) = held.get(key) {
                kept.set(key, mapped(value, leaf));
            }
        }
        return kept.into();
    }
    if let Some(items) = TryAsRef::<List>::try_as_ref(value) {
        let mut kept = List::new();
        for item in items.iter() {
            kept.push(mapped(item, leaf));
        }
        return kept.into();
    }
    leaf(value)
}

/// Whether every value of `value` is a text that says something.
fn texts_alone(value: &Value) -> bool {
    if let Some(held) = table(value) {
        return held.iter().all(|entry| texts_alone(entry.value()));
    }
    if let Some(items) = TryAsRef::<List>::try_as_ref(value) {
        return items.iter().all(texts_alone);
    }
    text(value).is_some_and(|text| !text.is_empty())
}

/// `held`, at the keys `steps`, as a digest covers it. A text is told from the word that stands for a number which, with
/// `may_change`, needs no right.
fn covered(held: &Map, may_change: bool, steps: &mut Vec<String>) -> Map {
    let mut kept = Map::new();
    for entry in held.iter() {
        steps.push(entry.key().to_owned());
        if let Some(inner) = table(entry.value()) {
            kept.set(entry.key(), covered(inner, may_change, steps));
        } else if may_change && is_free(entry.value(), steps) {
            kept.set(entry.key(), "a number");
        } else {
            let told = mapped(entry.value(), &|leaf| match text(leaf) {
                Some(text) => format!("={text}").as_str().into(),
                None => leaf.clone(),
            });
            kept.set(entry.key(), told);
        }
        steps.pop();
    }
    kept
}

/// Whether `value`, at the keys `steps`, may become another number and count as no change ([`changed_destinations`]).
fn is_free(value: &Value, steps: &[String]) -> bool {
    let at = |value: Value| {
        let mut held = value;
        for step in steps.iter().rev() {
            let mut outer = Map::new();
            outer.set(step, held);
            held = outer.into();
        }
        table(&held).cloned().unwrap_or_default()
    };
    [0_i64, 1]
        .into_iter()
        .all(|other| changed_destinations(&at(other.into()), &at(value.clone()), &[]).is_empty())
}

/// The places of a record that a save by a person with the right confirms.
#[derive(Debug, Clone)]
pub(super) struct Confirmed {
    pub(super) record: ConfigRecord,
    pub(super) scope: ConfigScope,
    pub(super) key: String,
    pub(super) digests: BTreeSet<String>,
}

/// What a person with the right to the secrets had saved of each record; none of a configuration that keeps no such
/// note, whose writer holds the secrets too.
pub(super) fn noted(
    source: &dyn ConfigProvider,
) -> Result<Option<ai6::ReviewedDestinations>, RosterError> {
    match source.reviewed_destinations() {
        Ok(noted) => Ok(Some(noted)),
        Err(error) if error.kind() == RosterErrorKind::ReadOnly => Ok(None),
        Err(error) => Err(error),
    }
}

/// What a write of `changes` at `scope` confirms if its writer has the right, and the places that stood there and that
/// nobody with it had saved. An Operation's overlays are confirmed with it, as it is judged with them.
pub(super) fn confirmed(
    source: &dyn ConfigProvider,
    scope: &ConfigScope,
    changes: &[Change],
    reports: &ai6::providers::Reports,
) -> Result<(Vec<Confirmed>, Vec<Stands>), RosterError> {
    let mut found: Vec<Confirmed> = Vec::new();
    let mut stood: Vec<Stands> = Vec::new();
    if !changes
        .iter()
        .any(|(record, _, definition)| KEPT.contains(record) && definition.is_some())
    {
        return Ok((found, stood));
    }
    let Some(noted) = noted(source)? else {
        return Ok((found, stood));
    };
    let mut take = |record: ConfigRecord,
                    scope: &ConfigScope,
                    key: &str,
                    definition: &StoredRecord,
                    before: Option<&StoredRecord>| {
        let now = places(record, definition, reports);
        let held = noted.get(&(record, scope.clone(), key.to_owned()));
        if (now.is_empty() && held.is_none())
            || found
                .iter()
                .any(|seen| (seen.record, &seen.scope, seen.key.as_str()) == (record, scope, key))
        {
            return;
        }
        let before: BTreeSet<String> = before
            .map(|before| places(record, before, reports))
            .unwrap_or_default()
            .iter()
            .map(Sent::digest)
            .collect();
        let open: Vec<&Sent> = now
            .iter()
            .filter(|sent| {
                before.contains(&sent.digest()) && !held.is_some_and(|held| sent.is_in(held))
            })
            .collect();
        if !open.is_empty() {
            let visible: BTreeMap<String, Sent> =
                places(record, &shown::hidden(record, definition, reports), reports)
                    .into_iter()
                    .map(|sent| (sent.place.clone(), sent))
                    .collect();
            // What was approved of the record is not this.
            let differs = held.is_some_and(|held| !held.is_empty());
            stood.extend(open.into_iter().map(|sent| {
                Stands::sent(
                    (record, scope, key),
                    sent,
                    visible.get(&sent.place),
                    differs,
                )
            }));
        }
        found.push(Confirmed {
            record,
            scope: scope.clone(),
            key: key.to_owned(),
            digests: now.iter().map(Sent::digest).collect(),
        });
    };
    for (record, key, definition) in changes {
        if let Some(definition) = definition.as_ref().filter(|_| KEPT.contains(record)) {
            let before = stored_record(source, *record, scope, key)?;
            take(*record, scope, key, definition, before.as_ref());
        }
    }
    let mut scopes = source.scopes()?;
    if !scopes.contains(&ConfigScope::Global) {
        scopes.push(ConfigScope::Global);
    }
    for (_, _, definition) in changes
        .iter()
        .filter(|(record, _, _)| *record == ConfigRecord::Operation)
    {
        for name in texts(definition.as_ref().and_then(|held| held.get("overlays"))) {
            for scope in &scopes {
                if let Some(overlay) = stored_record(source, ConfigRecord::Overlay, scope, &name)? {
                    take(
                        ConfigRecord::Overlay,
                        scope,
                        &name,
                        &overlay,
                        Some(&overlay),
                    );
                }
            }
        }
    }
    Ok((found, stood))
}
