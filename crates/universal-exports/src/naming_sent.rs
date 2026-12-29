//! Where a stored record sends credentials it does not hold itself, place by place: to tell a place that a person with
//! the right to the secrets has saved from one that was stored before that was asked.

use std::collections::{BTreeMap, BTreeSet};

use ai6::guatiao::{List, Map, TryAsRef, Value};
use ai6::{ConfigProvider, ConfigRecord, ConfigScope, RosterError, RosterErrorKind, StoredRecord};
use sha2::{Digest, Sha256};

use super::view::{Change, moving_theater, said_of, texts};
use super::{Why, named_by_settings, table, text};
use crate::roster::{stored_record, target_of};

/// The families whose places are kept with a digest. An Agent and a loadout say it themselves (`reviewed_env`).
pub(super) const KEPT: [ConfigRecord; 3] = [
    ConfigRecord::Operation,
    ConfigRecord::Theater,
    ConfigRecord::Overlay,
];

/// The digests of `definition`'s places, each with the place as a person reads it.
pub(super) type Places = BTreeMap<String, String>;

/// Where `definition`, a record of `record`, sends credentials, but for what a provider does by itself: a Source's
/// variable and address, an Operation's overlays, a Theater's host, proxy and runner, an overlay's own source.
pub(super) fn places(
    record: ConfigRecord,
    definition: &StoredRecord,
    reports: &ai6::providers::Reports,
) -> Places {
    let mut found = Places::new();
    let mut note = |steps: &[&str], secret: Option<&str>, goes: &Map| {
        let place = steps.join(".");
        found.insert(digest(&place, secret, goes), place);
    };
    match record {
        ConfigRecord::Operation => {
            for naming in named_by_settings(record, definition, reports) {
                if let Some(told) = &naming.told
                    && told.why == Why::Setting
                    && !told.by_default
                {
                    let steps: Vec<&str> = naming.steps.iter().map(String::as_str).collect();
                    note(&steps, naming.secret.as_deref(), &told.chosen);
                }
            }
            for name in texts(definition.get("overlays")) {
                note(&["overlays", &name], None, &Map::new());
            }
        }
        ConfigRecord::Theater => {
            for naming in moving_theater(definition) {
                if let Some(told) = &naming.told {
                    let steps: Vec<&str> = naming.steps.iter().map(String::as_str).collect();
                    note(&steps, None, &told.goes.marked);
                }
            }
        }
        ConfigRecord::Overlay => {
            let said = table(definition.value()).map(said_of).unwrap_or_default();
            if !said.is_empty() {
                let fields: Vec<&str> = said.iter().map(|entry| entry.key()).collect();
                note(&[&fields.join(", ")], None, &said);
            }
        }
        _ => {}
    }
    found
}

fn digest(place: &str, secret: Option<&str>, goes: &Map) -> String {
    let mut held = StoredRecord::new();
    held.insert("place", place);
    held.insert("secret", secret.unwrap_or_default());
    held.insert("goes", said(&Value::from(goes.clone())));
    data_encoding::HEXLOWER.encode(&Sha256::digest(held.to_string().as_bytes())[..12])
}

/// `value` with its keys in order and its texts alone: a number, which a person without the right may change, counts as
/// being there.
fn said(value: &Value) -> Value {
    if let Some(held) = table(value) {
        let keys: BTreeSet<&str> = held.iter().map(|entry| entry.key()).collect();
        let mut kept = Map::new();
        for key in keys {
            if let Some(value) = held.get(key) {
                kept.set(key, said(value));
            }
        }
        return kept.into();
    }
    if let Some(items) = TryAsRef::<List>::try_as_ref(value) {
        let mut kept = List::new();
        for item in items.iter() {
            kept.push(said(item));
        }
        return kept.into();
    }
    text(value).unwrap_or_default().into()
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

/// Records as a person reads them, each with its places that stood there.
type Stood = Vec<(String, Vec<String>)>;

/// What a write of `changes` at `scope` confirms if its writer has the right, and for each record the places that stood
/// there and that nobody with it had saved. An Operation's overlays are confirmed with it, as it is judged with them.
pub(super) fn confirmed(
    source: &dyn ConfigProvider,
    scope: &ConfigScope,
    changes: &[Change],
    reports: &ai6::providers::Reports,
) -> Result<(Vec<Confirmed>, Stood), RosterError> {
    let mut found: Vec<Confirmed> = Vec::new();
    let mut stood = Stood::new();
    if !changes
        .iter()
        .any(|(record, _, definition)| KEPT.contains(record) && definition.is_some())
    {
        return Ok((found, stood));
    }
    let Some(noted) = noted(source)? else {
        return Ok((found, stood));
    };
    let mut take =
        |record: ConfigRecord, scope: &ConfigScope, key: &str, now: Places, before: Places| {
            let held = noted.get(&(record, scope.clone(), key.to_owned()));
            if (now.is_empty() && held.is_none())
                || found.iter().any(|seen| {
                    (seen.record, &seen.scope, seen.key.as_str()) == (record, scope, key)
                })
            {
                return;
            }
            let open: Vec<String> = now
                .iter()
                .filter(|(digest, _)| {
                    before.contains_key(*digest) && !held.is_some_and(|held| held.contains(*digest))
                })
                .map(|(_, place)| place.clone())
                .collect();
            if !open.is_empty() {
                stood.push((target_of(record, scope, key), open));
            }
            found.push(Confirmed {
                record,
                scope: scope.clone(),
                key: key.to_owned(),
                digests: now.into_keys().collect(),
            });
        };
    for (record, key, definition) in changes {
        if let Some(definition) = definition.as_ref().filter(|_| KEPT.contains(record)) {
            let before = stored_record(source, *record, scope, key)?
                .map(|stored| places(*record, &stored, reports))
                .unwrap_or_default();
            take(
                *record,
                scope,
                key,
                places(*record, definition, reports),
                before,
            );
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
                    let now = places(ConfigRecord::Overlay, &overlay, reports);
                    take(ConfigRecord::Overlay, scope, &name, now.clone(), now);
                }
            }
        }
    }
    Ok((found, stood))
}
