//! The credentials in a record's provider configurations, as the record is shown and written back:
//! those of the providers any record chose, a pool's accounts' and the `unex` record's, where the
//! record's `secret_fields` says which fields hold one. A reference shows as it is, a literal as `<redacted>`, and `<redacted>` sent back keeps the stored literal
//! ([`ai6::directorates::m::provider_secrets`]), unless the same write changes something that may say where the
//! credential is sent ([`Diverted`]).

use std::collections::{BTreeMap, BTreeSet};

use ai6::StoredRecord;
use ai6::directorates::m::provider_secrets::{
    NOWHERE, REDACTED, SecretBearing, Zeroizing, changed_beside_credentials, credential_name,
    declared, held_paths, hide_value, is_inline, is_secret, keep_redacted_at, keep_redacted_beside,
    value_places,
};
use ai6::directorates::q::inline_seal::moved_secrets;
use ai6::guatiao::schema::read::{FieldRef, Kind, SchemaRef};
use ai6::guatiao::{FromValue, List, Map, TryAsMut, TryAsRef, Value};

/// Each account of a pool record that holds `settings`, with the provider and kind it names.
fn pool_settings(definition: &mut StoredRecord) -> Vec<(Option<String>, String, &mut Map)> {
    let Some(accounts) = TryAsMut::<Map>::try_as_mut(definition.value_mut())
        .and_then(|record| record.get_mut("account"))
        .and_then(TryAsMut::<Map>::try_as_mut)
    else {
        return Vec::new();
    };
    let mut found = Vec::new();
    for (_, account) in accounts.iter_mut() {
        let Some(account) = TryAsMut::<Map>::try_as_mut(account) else {
            continue;
        };
        let text = |key: &str| {
            account
                .get(key)
                .and_then(TryAsRef::<str>::try_as_ref)
                .map(str::to_owned)
        };
        let (provider, kind) = (text("provider"), text("kind").unwrap_or_default());
        if let Some(settings) = account
            .get_mut("settings")
            .and_then(TryAsMut::<Map>::try_as_mut)
        {
            found.push((provider, kind, settings));
        }
    }
    found
}

/// The names of the settings that hold a text, at any depth and in a list: all a kind no host reports could
/// mean as a credential. What a reference names is none.
fn text_keys(settings: &Map) -> Vec<String> {
    fn within(key: &str, value: &Value, found: &mut Vec<String>) {
        if TryAsRef::<str>::try_as_ref(value).is_some() {
            found.push(key.to_owned());
        } else if let Some(entries) = TryAsRef::<List>::try_as_ref(value) {
            for entry in entries.iter() {
                within(key, entry, found);
            }
        } else if ai6::bootstrap::SecretRef::from_value(value).is_err()
            && let Some(inner) = TryAsRef::<Map>::try_as_ref(value)
        {
            for entry in inner.iter() {
                within(entry.key(), entry.value(), found);
            }
        }
    }
    let mut found = Vec::new();
    for entry in settings.iter() {
        within(entry.key(), entry.value(), &mut found);
    }
    found.sort_unstable();
    found.dedup();
    found
}

/// Where an account's `settings` hold its credentials.
struct PoolBearing {
    schema: Option<Value>,
    /// The settings held back by name.
    listed: Vec<String>,
    /// Whether every name of `listed` is a credential's: the fixed names of an old kind are, what is taken for
    /// one of a kind no host reports is not.
    known: bool,
}

/// The bearing of an account naming `provider` and `kind`: what the kind's schema marks `x-sensitive`, as `reports`
/// give the kind; for a kind no host reports, every text of `settings` is taken for a credential.
fn pool_bearing(
    provider: Option<&str>,
    kind: &str,
    settings: &[&Map],
    reports: &ai6::providers::Reports,
) -> PoolBearing {
    // An old `anthropic-auth-token` record holds its token as `auth_token` or `api_key`, the first of which the
    // gateway's schema (that marks `api_key`) does not know: the record is judged as it is stored.
    if let Some(keys) = ai6::directorates::q::legacy_credential_keys(provider, kind) {
        return PoolBearing {
            schema: None,
            listed: keys.iter().map(|key| (*key).to_owned()).collect(),
            known: true,
        };
    }
    let schema = ai6::providers::account_kind_schema(provider, kind, reports);
    let listed = match schema {
        Some(_) => Vec::new(),
        None => settings.iter().copied().flat_map(text_keys).collect(),
    };
    PoolBearing {
        schema,
        listed,
        known: false,
    }
}

/// `definition`, a pool record, as it is shown: every credential an account's settings hold as a value is
/// `<redacted>` ([`pool_bearing`]).
pub(crate) fn redact_pool(definition: &mut StoredRecord, reports: &ai6::providers::Reports) {
    for (provider, kind, settings) in pool_settings(definition) {
        let bearing = pool_bearing(provider.as_deref(), &kind, &[&*settings], reports);
        SecretBearing {
            schemas: bearing.schema.as_ref().as_slice(),
            listed: &bearing.listed,
            own: &[],
        }
        .redact(settings);
    }
    hide_values(ai6::ConfigRecord::Pool, definition);
}

/// Replaces the text that any reference of `definition`, a record of `record`, holds as its `value` by `<redacted>`,
/// whatever setting it is in and whichever provider it names: that one may be an instance of `inline`. A `[secret]`
/// record is such a reference itself.
fn hide_values(record: ai6::ConfigRecord, definition: &mut StoredRecord) {
    if let Some(held) = TryAsMut::<Map>::try_as_mut(definition.value_mut()) {
        SecretBearing::default().redact(held);
        if record == ai6::ConfigRecord::Secret {
            hide_value(held);
        }
    }
}

/// The names of `listed` that say they hold a credential, and those that do not.
fn by_name(listed: Vec<String>) -> (Vec<String>, Vec<String>) {
    listed.into_iter().partition(|name| credential_name(name))
}

/// Why a write may not keep what is stored: the places that would keep a stored credential, and what else the write
/// changes in the same provider's settings that may say where it is sent. Paths in the record, and no value.
#[derive(Debug, Default, PartialEq, Eq)]
pub(crate) struct Diverted {
    credentials: BTreeSet<String>,
    changed: BTreeSet<String>,
}

impl Diverted {
    /// Notes one provider's settings, which `credentials` of them would keep while `changed` differ.
    fn note(
        &mut self,
        credentials: impl IntoIterator<Item = String>,
        changed: impl IntoIterator<Item = String>,
    ) {
        let (credentials, changed): (Vec<String>, Vec<String>) = (
            credentials.into_iter().collect(),
            changed.into_iter().collect(),
        );
        if !credentials.is_empty() && !changed.is_empty() {
            self.credentials.extend(credentials);
            self.changed.extend(changed);
        }
    }

    fn check(self) -> Result<(), Self> {
        if self.changed.is_empty() {
            Ok(())
        } else {
            Err(self)
        }
    }

    /// The sentence that refuses the write. It starts with the credential's place, where a form shows it.
    pub(crate) fn refusal(&self) -> String {
        let list = |names: &BTreeSet<String>| {
            names
                .iter()
                .map(String::as_str)
                .collect::<Vec<_>>()
                .join(", ")
        };
        let (credentials, changed) = (list(&self.credentials), list(&self.changed));
        format!(
            "{credentials}: a stored credential is not kept by a write that also changes {changed}, which may say where the credential is sent; type the credential again, or put {changed} back"
        )
    }
}

/// The text `key` of `table` holds; none for an empty one.
fn named<'a>(table: &'a Map, key: &str) -> Option<&'a str> {
    table
        .get(key)
        .and_then(TryAsRef::<str>::try_as_ref)
        .filter(|text| !text.is_empty())
}

fn accounts(definition: &StoredRecord) -> impl Iterator<Item = (String, &Map)> {
    TryAsRef::<Map>::try_as_ref(definition.value())
        .and_then(|record| record.get("account"))
        .and_then(TryAsRef::<Map>::try_as_ref)
        .into_iter()
        .flat_map(|accounts| accounts.iter())
        .filter_map(|entry| {
            let account = TryAsRef::<Map>::try_as_ref(entry.value())?;
            Some((entry.key().to_owned(), account))
        })
}

fn settings_of(account: &Map) -> Option<&Map> {
    account
        .get("settings")
        .and_then(TryAsRef::<Map>::try_as_ref)
}

/// Puts the text `stored`, the pool record `pool`, holds back wherever `definition` sends `<redacted>` in an
/// account's settings: whichever setting it was, since what a read showed as `<redacted>` was a text of the record.
///
/// # Errors
///
/// An account whose provider, kind or a setting that may say where a credential goes changed, while it keeps a
/// stored one: by `<redacted>`, or by the reference to the secret the gateway moved it into, sent back as it is.
/// `definition` is then as it was sent. A credential's own setting is not compared ([`pool_bearing`], as
/// `reports` give the kinds), and one that is hidden only because its declaration leads nowhere is kept unless a setting
/// changes that the kind's schema marks as a destination ([`nowhere_kept`]).
pub(crate) fn keep_redacted_pool(
    definition: &mut StoredRecord,
    pool: &str,
    stored: &StoredRecord,
    reports: &ai6::providers::Reports,
) -> Result<(), Diverted> {
    let held: BTreeMap<String, &Map> = accounts(stored).collect();
    let moved = moved_secrets(stored, pool);
    let kept_moved: Vec<_> = moved_secrets(definition, pool)
        .into_iter()
        .filter(|sent| moved.contains(sent))
        .collect();
    let mut diverted = Diverted::default();
    let mut credentials_of: BTreeMap<String, (Option<Value>, Vec<String>)> = BTreeMap::new();
    for (name, account) in accounts(definition) {
        let (Some(before), Some(sent)) = (held.get(&name), settings_of(account)) else {
            continue;
        };
        let Some(settings) = settings_of(before) else {
            continue;
        };
        let at = format!("account.{name}.");
        let bearing = pool_bearing(
            named(before, "provider"),
            named(before, "kind").unwrap_or_default(),
            &[sent, settings],
            reports,
        );
        let sent_kind = ai6::providers::account_kind_schema(
            named(account, "provider"),
            named(account, "kind").unwrap_or_default(),
            reports,
        );
        let chosen: Vec<&str> = ["provider", "kind"]
            .into_iter()
            .filter(|key| named(account, key) != named(before, key))
            .collect();
        let sent_schema = sent_kind.as_ref();
        let redirected = redirected(sent_schema.as_slice(), !chosen.is_empty(), (sent, settings));
        let nowhere = if redirected.is_some() {
            Vec::new()
        } else {
            nowhere_kept(
                (&described_by(sent_schema.as_slice()), sent),
                (&described_by(bearing.schema.as_ref().as_slice()), settings),
            )
        };
        let credentials = held_paths(sent, &[])
            .into_iter()
            .filter(|path| !nowhere.contains(path))
            .chain(
                kept_moved
                    .iter()
                    .filter(|moved| moved.account == name)
                    .map(|moved| moved.key.clone()),
            )
            .map(|path| format!("{at}settings.{path}"));
        let chosen = chosen.into_iter().map(|key| format!("{at}{key}"));
        let (credential_names, held) = if bearing.known {
            (bearing.listed, Vec::new())
        } else {
            by_name(bearing.listed)
        };
        let schema = bearing.schema.as_ref();
        let compared = SecretBearing {
            schemas: schema.as_slice(),
            listed: &credential_names,
            own: &[],
        };
        let changed = changed_beside_credentials(&[compared], &held, sent, settings, &[])
            .into_iter()
            .chain(redirected.into_iter().flatten())
            .map(|path| format!("{at}settings.{path}"));
        diverted.note(credentials, chosen.chain(changed));
        credentials_of.insert(name, (bearing.schema, credential_names));
    }
    diverted.check()?;
    let Some(sent) = TryAsMut::<Map>::try_as_mut(definition.value_mut())
        .and_then(|record| record.get_mut("account"))
        .and_then(TryAsMut::<Map>::try_as_mut)
    else {
        return Ok(());
    };
    for (name, account) in sent.iter_mut() {
        let Some(before) = held
            .get(&name.to_string())
            .and_then(|held| settings_of(held))
        else {
            continue;
        };
        let Some((schema, listed)) = credentials_of.get(&name.to_string()) else {
            continue;
        };
        if let Some(settings) = TryAsMut::<Map>::try_as_mut(account)
            .and_then(|account| account.get_mut("settings"))
            .and_then(TryAsMut::<Map>::try_as_mut)
        {
            let schema = schema.as_ref();
            let compared = SecretBearing {
                schemas: schema.as_slice(),
                listed,
                own: &[],
            };
            keep_redacted_beside(&[compared], settings, before);
        }
    }
    Ok(())
}

/// The settings that one of `schemas` marks as saying where a credential goes and whose value, as written or by its
/// default, `sent` changes from `stored`; none where no such setting changes, and an empty list where the provider
/// itself is another (`chosen`) and a schema marks any. Without a mark nothing tells.
fn redirected(
    schemas: &[&Value],
    chosen: bool,
    (sent, stored): (&Map, &Map),
) -> Option<Vec<String>> {
    let marked: Vec<FieldRef<'_>> = schemas
        .iter()
        .filter_map(|schema| SchemaRef::new(schema))
        .flat_map(|schema| schema.fields().collect::<Vec<_>>())
        .filter(|field| crate::naming::says_where(field, 0))
        .collect();
    let changed: Vec<String> = marked
        .iter()
        .filter(|field| {
            let at = |held: &Map| held.get(field.key()).or_else(|| field.default()).cloned();
            at(sent) != at(stored)
        })
        .map(|field| field.key().to_owned())
        .collect();
    (!changed.is_empty() || (chosen && !marked.is_empty())).then_some(changed)
}

/// What `schemas` alone say of settings.
fn described_by<'a>(schemas: &'a [&'a Value]) -> SecretBearing<'a> {
    SecretBearing {
        schemas,
        ..SecretBearing::default()
    }
}

/// The places of `sent` that hold `<redacted>` only because the declaration of their setting leads nowhere, in the
/// settings sent and in those `stored` alike, dotted: what stands there was never said to be a credential, so a write
/// that changes a setting beside it keeps it, but for one its provider's schema marks as a destination ([`redirected`]).
fn nowhere_kept(
    (sent_by, sent): (&SecretBearing<'_>, &Map),
    (stored_by, stored): (&SecretBearing<'_>, &Map),
) -> Vec<String> {
    let fields = stored_by.nowhere_fields(stored);
    sent_by
        .nowhere_paths(sent)
        .into_iter()
        .filter(|path| fields.iter().any(|field| path.starts_with(field)))
        .map(|path| path.join("."))
        .collect()
}

/// The settings of the providers `definition` holds that are hidden only because their declaration leads nowhere, by the
/// keys and list positions that lead to each in the record: every such setting, or with `texts` each text in one.
pub(crate) fn nowhere_places(
    record: ai6::ConfigRecord,
    definition: &StoredRecord,
    reports: &ai6::providers::Reports,
    texts: bool,
) -> Vec<Vec<String>> {
    let mut found = Vec::new();
    each_bearing(
        record,
        &mut definition.clone(),
        reports,
        &mut |held, bearing| {
            let places = if texts {
                bearing.nowhere_paths(held.settings)
            } else {
                bearing.nowhere_fields(held.settings)
            };
            found.extend(
                places
                    .into_iter()
                    .map(|path| [held.steps.clone(), path].concat()),
            );
        },
    );
    found
}

/// The settings of the pool `definition` that are hidden only because their declaration leads nowhere, as a finding
/// names each below the pool's ID.
pub(crate) fn nowhere_in_pool(
    definition: &StoredRecord,
    reports: &ai6::providers::Reports,
) -> Vec<String> {
    accounts(definition)
        .filter_map(|(name, account)| {
            let schema = ai6::providers::account_kind_schema(
                named(account, "provider"),
                named(account, "kind").unwrap_or_default(),
                reports,
            );
            let found =
                described_by(schema.as_ref().as_slice()).nowhere_paths(settings_of(account)?);
            Some(
                found
                    .into_iter()
                    .map(move |path| format!("{name}.{}{NOWHERE}", path.join("."))),
            )
        })
        .flatten()
        .collect()
}

/// The Guatiao kind of a safe house.
const SAFE_HOUSE: &str = "ai6_safehouse";

/// The IDs of the providers that may take `held`, in one order; none when the record does not say. A Source that
/// names no provider is one of the provider its own name is.
fn takers(held: &ai6::providers::HeldSettings<'_>) -> Vec<String> {
    let mut named: Vec<String> = held.providers.iter().map(|id| (*id).to_owned()).collect();
    if named.is_empty()
        && held.kind == "ai6_source"
        && let Some(name) = held
            .place
            .as_deref()
            .and_then(|place| place.strip_prefix("sources."))
    {
        named.push(name.to_owned());
    }
    named.sort_unstable();
    named
}

/// The settings none of `schemas` declares.
pub(crate) fn undeclared(settings: &Map, schemas: &[&Value]) -> Map {
    let mut left = settings.clone();
    for schema in schemas {
        for field in SchemaRef::new(schema)
            .into_iter()
            .flat_map(|schema| schema.fields().collect::<Vec<_>>())
        {
            left.remove(field.key());
        }
    }
    left
}

/// What the hosts report of the providers that may take some settings.
pub(crate) struct Described<'a> {
    /// The IDs of the providers the record names for them ([`takers`]).
    pub(crate) named: Vec<String>,
    /// The schema of each that a host reports, or of every one of the kind where the record names none.
    pub(crate) schemas: Vec<&'a Value>,
    /// Whether a host reports a schema of every provider in `named`.
    pub(crate) all: bool,
}

/// Calls `visit` with the settings of each provider `definition` holds and what `reports` say of the providers that may
/// take them.
pub(crate) fn each_described(
    record: ai6::ConfigRecord,
    definition: &mut StoredRecord,
    reports: &ai6::providers::Reports,
    visit: &mut dyn FnMut(&mut ai6::providers::HeldSettings<'_>, &Described<'_>),
) {
    let schema = family_schema(record);
    let Some(schema) = Option::as_ref(&schema) else {
        return;
    };
    ai6::providers::each_settings(schema, definition.value_mut(), &mut |mut held| {
        let named = takers(&held);
        let described: Vec<(&str, &Value)> = reports
            .iter()
            .flat_map(|(_, entries)| entries)
            .filter(|entry| {
                entry.serves(held.kind) && (named.is_empty() || named.contains(&entry.id))
            })
            .filter_map(|entry| Some((entry.id.as_str(), entry.schema.as_deref()?)))
            .collect();
        let all = named
            .iter()
            .all(|named| described.iter().any(|(id, _)| id == named));
        let described = Described {
            schemas: described.into_iter().map(|(_, schema)| schema).collect(),
            named,
            all,
        };
        visit(&mut held, &described);
    });
}

/// Calls `visit` with the settings of each provider `definition` holds and which of them hold a credential: those the
/// schema of any provider that may take them marks, a key none of those schemas declares whose name says so, and every
/// text when one of those is a provider no host reports. Of settings the record names no provider for, any reported one
/// of the kind may take them, and a text none of them declares counts as well.
fn each_bearing(
    record: ai6::ConfigRecord,
    definition: &mut StoredRecord,
    reports: &ai6::providers::Reports,
    visit: &mut dyn FnMut(&mut ai6::providers::HeldSettings<'_>, &SecretBearing<'_>),
) {
    each_described(record, definition, reports, &mut |held, described| {
        let Described {
            named,
            schemas,
            all: all_described,
        } = described;
        let mut listed = if !named.is_empty() && *all_described {
            Vec::new()
        } else if !named.is_empty() {
            text_keys(held.settings)
        } else if schemas.is_empty() && held.kind == SAFE_HOUSE {
            // Most Operations name no safe house: their branch and base stay readable while no Station reports.
            by_name(text_keys(held.settings)).0
        } else {
            text_keys(&undeclared(held.settings, schemas))
        };
        listed.retain(|key| !held.own.contains(&key.as_str()));
        let own = held.own.clone();
        let bearing = SecretBearing {
            schemas,
            listed: &listed,
            own: &own,
        };
        visit(held, &bearing);
    });
}

/// Why `definition`, a record of `record`, is not stored while it writes a secret with the `inline` provider,
/// wherever in it.
pub(crate) fn inline_refusal(
    record: ai6::ConfigRecord,
    definition: &StoredRecord,
) -> Option<String> {
    let settings = TryAsRef::<Map>::try_as_ref(definition.value())?;
    ai6::directorates::m::provider_secrets::refuse_inline(record, settings).err()
}

/// Where a reference in `definition` holds a text as its `value`: the `inline` provider's, or any other's.
pub(crate) fn inline_secrets(definition: &StoredRecord) -> Vec<String> {
    TryAsRef::<Map>::try_as_ref(definition.value())
        .map(value_places)
        .unwrap_or_default()
}

/// `definition`, a record of a family other than `unex` and pools, as it is shown: every credential its
/// providers' settings hold as a text is `<redacted>`.
pub(crate) fn redact_settings(
    record: ai6::ConfigRecord,
    definition: &mut StoredRecord,
    reports: &ai6::providers::Reports,
) {
    each_bearing(record, definition, reports, &mut |held, bearing| {
        bearing.redact(held.settings);
    });
    hide_values(record, definition);
}

/// `definition` with every credential its providers' settings hold as a text `<redacted>`: as [`redact_settings`], but
/// of a provider no host reports only the texts whose setting's name says so.
pub(crate) fn hide_credentials(
    record: ai6::ConfigRecord,
    definition: &mut StoredRecord,
    reports: &ai6::providers::Reports,
) {
    each_bearing(record, definition, reports, &mut |held, bearing| {
        SecretBearing {
            listed: &by_name(bearing.listed.to_vec()).0,
            ..*bearing
        }
        .redact(held.settings);
    });
    hide_values(record, definition);
}

/// [`hide_credentials`] but of a setting whose declaration leads nowhere, which stays: for a judgement of whose
/// credentials a record holds, never for showing.
pub(crate) fn hide_known_credentials(
    record: ai6::ConfigRecord,
    definition: &mut StoredRecord,
    reports: &ai6::providers::Reports,
) {
    each_bearing(record, definition, reports, &mut |held, bearing| {
        SecretBearing {
            listed: &by_name(bearing.listed.to_vec()).0,
            ..*bearing
        }
        .redact_known(held.settings);
    });
    hide_values(record, definition);
}

/// The credentials written as a text in the settings of the providers `definition` holds, each by the keys and list
/// positions that lead to it in the record: of the providers whose secrets a Station reads
/// ([`READS_SECRETS`](ai6::providers::READS_SECRETS)) alone. Of a provider no host reports they are the texts whose
/// setting's name says so.
pub(crate) fn written_credentials(
    record: ai6::ConfigRecord,
    definition: &StoredRecord,
    reports: &ai6::providers::Reports,
) -> Vec<(Vec<String>, Zeroizing<String>)> {
    let mut found: BTreeMap<Vec<String>, Zeroizing<String>> = BTreeMap::new();
    each_written(record, definition, reports, &mut |held, bearing| {
        found.extend(
            bearing
                .literal_paths(held.settings)
                .into_iter()
                .filter(|(_, value)| value.as_str() != REDACTED)
                .map(|(path, value)| ([held.steps.clone(), path].concat(), value)),
        );
    });
    found.into_iter().collect()
}

/// Calls `visit` with the settings of each provider `definition` holds whose secrets a Station reads, and what of them
/// is a credential: of a provider no host reports, what its setting's name says.
fn each_written(
    record: ai6::ConfigRecord,
    definition: &StoredRecord,
    reports: &ai6::providers::Reports,
    visit: &mut dyn FnMut(&mut ai6::providers::HeldSettings<'_>, &SecretBearing<'_>),
) {
    each_bearing(
        record,
        &mut definition.clone(),
        reports,
        &mut |held, bearing| {
            if ai6::providers::READS_SECRETS.contains(&held.kind) {
                let listed = by_name(bearing.listed.to_vec()).0;
                visit(
                    held,
                    &SecretBearing {
                        listed: &listed,
                        ..*bearing
                    },
                );
            }
        },
    );
}

/// The settings of `definition` that hold a credential written in the record, by the keys and list positions that lead
/// to each: those of [`written_credentials`], each `inline` secret as the setting it is, and with a setting whose
/// declaration leads nowhere, that it does.
pub(crate) fn credential_places(
    record: ai6::ConfigRecord,
    definition: &StoredRecord,
    reports: &ai6::providers::Reports,
) -> Vec<String> {
    let mut found: BTreeSet<String> = inline_secrets(definition).into_iter().collect();
    each_written(record, definition, reports, &mut |held, bearing| {
        found.extend(bearing.told_places(&held.steps.join("."), held.settings));
    });
    found.into_iter().collect()
}

/// `definition`, a version the history kept, without the texts that stand where `live`, the record now, names a secret:
/// what was moved into one, or typed there before a person named one, is a credential whatever its setting is called. An
/// entry of a list is held against every entry of the live one, since entries may have moved.
pub(crate) fn redact_since_named(definition: &mut StoredRecord, live: &StoredRecord) {
    fn walk(value: &mut Value, live: &Value) {
        if TryAsRef::<str>::try_as_ref(value).is_some() {
            if ai6::bootstrap::SecretRef::from_value(live).is_ok() {
                *value = Value::from(REDACTED);
            }
        } else if let Some(fields) = TryAsMut::<Map>::try_as_mut(value) {
            let Some(live) = TryAsRef::<Map>::try_as_ref(live) else {
                return;
            };
            for (name, inner) in fields.iter_mut() {
                if let Some(live) = live.get(name) {
                    walk(inner, live);
                }
            }
        } else if let Some(items) = TryAsMut::<List>::try_as_mut(value)
            && let Some(live) = TryAsRef::<List>::try_as_ref(live)
        {
            for item in items.iter_mut() {
                live.iter().for_each(|live| walk(item, live));
            }
        }
    }
    walk(definition.value_mut(), live.value());
}

/// `definition`, a version the history kept, as it is shown: what a host's schema of a provider marks as a
/// credential is `<redacted>`. The history hides by a setting's name when it keeps a version
/// ([`redact_family`]), which misses a credential whose name does not say so. A provider no host reports is
/// left as it was kept: with every text of it hidden, no version of it could be put back.
pub(crate) fn redact_reported(
    record: ai6::ConfigRecord,
    definition: &mut StoredRecord,
    reports: &ai6::providers::Reports,
) {
    each_bearing(record, definition, reports, &mut |held, bearing| {
        SecretBearing {
            listed: &[],
            ..*bearing
        }
        .redact(held.settings);
    });
    hide_values(record, definition);
}

/// Puts the text, or the reference to a secret, that `stored` holds back wherever `definition` sends `<redacted>` in the
/// settings of the same provider at the same place ([`keep_redacted`]). A provider that is an entry of a list has no name to
/// find it by, so there `<redacted>` stays, and is refused: never another entry's credential.
///
/// # Errors
///
/// A place that sends `<redacted>` while its provider, or a setting that may say where a credential goes, changed.
/// `definition` is then as it was sent. A credential's own setting is none of those: one the provider's schema
/// marks, or, of a provider no host reports, one whose name says so. A setting hidden only because its declaration leads
/// nowhere is kept, in an entry of a list too, unless a setting changes that its provider's schema marks as a destination.
pub(crate) fn keep_redacted_settings(
    record: ai6::ConfigRecord,
    definition: &mut StoredRecord,
    stored: &StoredRecord,
    reports: &ai6::providers::Reports,
) -> Result<(), Diverted> {
    // By place: the providers that may take the settings, the settings, and those held back by name.
    let mut kept: BTreeMap<String, (Vec<String>, Map, Vec<String>)> = BTreeMap::new();
    each_bearing(
        record,
        &mut stored.clone(),
        reports,
        &mut |held, bearing| {
            if let Some(place) = held.place.clone() {
                let listed = bearing.listed.to_vec();
                kept.insert(place, (takers(held), held.settings.clone(), listed));
            }
        },
    );
    let fields = nowhere_places(record, stored, reports, false);
    let nowhere: Vec<Vec<String>> = nowhere_places(record, definition, reports, true)
        .into_iter()
        .filter(|path| fields.iter().any(|field| path.starts_with(field)))
        .collect();
    let mut diverted = Diverted::default();
    let mut credentials_of: BTreeMap<String, Vec<String>> = BTreeMap::new();
    each_bearing(
        record,
        &mut definition.clone(),
        reports,
        &mut |held, bearing| {
            let Some(place) = held.place.as_deref() else {
                return;
            };
            let Some((providers, before, held_back)) = kept.get(place) else {
                return;
            };
            let at = |path: String| {
                if place.is_empty() {
                    path
                } else {
                    format!("{place}.{path}")
                }
            };
            let another = record != ai6::ConfigRecord::Agent && *providers != takers(held);
            let mut settings = held.settings.clone();
            held.own.iter().for_each(|own| {
                settings.remove(own);
            });
            let redirected = redirected(bearing.schemas, another, (&settings, before));
            // An Agent's handlers are compared with what each is given ([`changed_beside_table`]).
            let mut changed = if another {
                vec![if place.is_empty() {
                    "the provider".to_owned()
                } else {
                    format!("the provider of {place}")
                }]
            } else {
                let mut listed = bearing.listed.to_vec();
                listed.extend(held_back.iter().cloned());
                let (credential_names, unsure) = by_name(listed);
                let compared = SecretBearing {
                    listed: &credential_names,
                    ..*bearing
                };
                let changed = changed_beside_credentials(
                    &[compared],
                    &unsure,
                    held.settings,
                    before,
                    &held.own,
                );
                credentials_of.insert(place.to_owned(), credential_names);
                let mut changed: Vec<String> = changed.into_iter().map(at).collect();
                changed.extend(changed_beside_table(record, place, definition, stored));
                changed
            };
            let kept_anyway: Vec<String> = nowhere
                .iter()
                .filter(|_| redirected.is_none())
                .filter_map(|path| path.strip_prefix(&held.steps[..]))
                .map(|path| path.join("."))
                .collect();
            changed.extend(redirected.into_iter().flatten().map(at));
            diverted.note(
                held_paths(held.settings, &held.own)
                    .into_iter()
                    .filter(|path| !kept_anyway.contains(path))
                    .map(at),
                changed,
            );
        },
    );
    diverted.check()?;
    each_bearing(record, definition, reports, &mut |held, bearing| {
        let Some(place) = held.place.as_ref() else {
            return;
        };
        if let Some((_, before, _)) = kept.get(place)
            && let Some(listed) = credentials_of.get(place)
        {
            let compared = SecretBearing { listed, ..*bearing };
            keep_redacted_beside(&[compared], held.settings, before);
        }
    });
    if let (Some(sent), Some(stored)) = (
        TryAsMut::<Map>::try_as_mut(definition.value_mut()),
        TryAsRef::<Map>::try_as_ref(stored.value()),
    ) {
        keep_redacted_at(sent, stored, &nowhere);
    }
    Ok(())
}

/// What a record holds beside the provider's table at `place` that says where that provider is reached, and that
/// `definition` changes from `stored`: an Operation's `workspace.source`, and the Operation above it when that one
/// chooses the safe house; an Agent's `env`, the Agent it is based on, and the handler or routes given the settings.
fn changed_beside_table(
    record: ai6::ConfigRecord,
    place: &str,
    definition: &StoredRecord,
    stored: &StoredRecord,
) -> Vec<String> {
    match (record, place) {
        (ai6::ConfigRecord::Operation, "workspace.settings") => ["workspace.source", "parent"]
            .into_iter()
            .filter(|path| {
                (*path != "parent" || text_at(definition, "workspace.provider").is_none())
                    && text_at(definition, path) != text_at(stored, path)
            })
            .map(str::to_owned)
            .collect(),
        (ai6::ConfigRecord::Agent, "handler_settings") => {
            let mut changed = Vec::new();
            if environment(definition.get("env")) != environment(stored.get("env")) {
                changed.push("env".to_owned());
            }
            if text_at(definition, "extends") != text_at(stored, "extends") {
                changed.push("extends".to_owned());
            }
            let before = given_settings(stored);
            changed.extend(
                given_settings(definition)
                    .into_iter()
                    .filter(|given| {
                        !before
                            .iter()
                            .any(|held| (held.handler, &held.env) == (given.handler, &given.env))
                    })
                    .map(|given| given.place),
            );
            changed
        }
        _ => Vec::new(),
    }
}

/// One place of an Agent's record that is given the Agent's own `handler_settings`.
struct Given<'a> {
    place: String,
    handler: Option<&'a str>,
    /// The environment the place adds to the Agent's.
    env: BTreeMap<String, String>,
}

/// Where an Agent's own `handler_settings` go: every route that brings none of its own, or the Agent's one handler.
/// A route taken away gives them to nobody new.
fn given_settings(agent: &StoredRecord) -> Vec<Given<'_>> {
    let routes = agent
        .get("route")
        .and_then(TryAsRef::<List>::try_as_ref)
        .filter(|routes| routes.iter().next().is_some());
    let Some(routes) = routes else {
        return vec![Given {
            place: "handler".to_owned(),
            handler: text_at(agent, "handler"),
            env: BTreeMap::new(),
        }];
    };
    routes
        .iter()
        .enumerate()
        .filter_map(|(at, route)| Some((at, TryAsRef::<Map>::try_as_ref(route)?)))
        .filter(|(_, route)| {
            route
                .get("handler_settings")
                .and_then(TryAsRef::<Map>::try_as_ref)
                .is_none_or(|own| own.iter().next().is_none())
        })
        .map(|(at, route)| Given {
            place: format!("route.{at}"),
            handler: named(route, "handler"),
            env: environment(route.get("env")),
        })
        .collect()
}

/// An `env` table of a record.
fn environment(table: Option<&Value>) -> BTreeMap<String, String> {
    table
        .and_then(TryAsRef::<Map>::try_as_ref)
        .into_iter()
        .flat_map(|table| table.iter())
        .filter_map(|entry| {
            let value = TryAsRef::<str>::try_as_ref(entry.value())?;
            Some((entry.key().to_owned(), value.to_owned()))
        })
        .collect()
}

/// Whether an Operation's record takes what the Operations above it say.
pub(crate) fn inherits(operation: &StoredRecord) -> bool {
    operation
        .get("inherit")
        .and_then(|inherit| bool::try_from(inherit).ok())
        .unwrap_or(true)
}

/// The records an Operation written as `definition` under `key` takes settings from, the root first.
pub(crate) fn lineage<'a>(
    key: &str,
    definition: &'a StoredRecord,
    operations: &'a BTreeMap<String, StoredRecord>,
) -> Vec<&'a StoredRecord> {
    let mut found = Vec::new();
    let mut seen = BTreeSet::from([key.to_owned()]);
    let mut current = definition;
    while inherits(current)
        && let Some(parent) = text_at(current, "parent")
        && seen.insert(parent.to_owned())
        && let Some(record) = operations.get(parent)
    {
        found.push(record);
        current = record;
    }
    found.reverse();
    found
}

/// An Operation's own `workspace.settings`.
fn safe_house_settings(operation: &StoredRecord) -> Option<&Map> {
    operation
        .get("workspace")
        .and_then(TryAsRef::<Map>::try_as_ref)?
        .get("settings")
        .and_then(TryAsRef::<Map>::try_as_ref)
}

/// Lays `above` over `below` as an Operation's settings are laid over its parent's: tables key by key, anything
/// else replacing.
pub(crate) fn lay_over(below: &mut Map, above: &Map) {
    for entry in above.iter() {
        if let Some(table) = TryAsRef::<Map>::try_as_ref(entry.value())
            && let Some(held) = below
                .get_mut(entry.key())
                .and_then(TryAsMut::<Map>::try_as_mut)
        {
            lay_over(held, table);
        } else {
            below.set(entry.key(), entry.value().clone());
        }
    }
}

/// Refuses a write of the Operation `key` that takes a credential an Operation above it holds somewhere new: an
/// Operation's safe house settings are its ancestors' with its own over them, while its `workspace.source` is its
/// own. `operations` are the stored records, `key`'s own among them when it has one. A write that types the
/// credential holds its own, and is none of this.
///
/// # Errors
///
/// The inherited credential, and what the write changes that may say where it is sent.
pub(crate) fn keep_inherited(
    key: &str,
    definition: &StoredRecord,
    operations: &BTreeMap<String, StoredRecord>,
    reports: &ai6::providers::Reports,
) -> Result<(), Diverted> {
    let above = lineage(key, definition, operations);
    let (mut inherited, mut provider, mut source) = (Map::new(), None, None);
    for operation in above {
        if let Some(settings) = safe_house_settings(operation) {
            lay_over(&mut inherited, settings);
        }
        provider = text_at(operation, "workspace.provider").or(provider);
        source = text_at(operation, "workspace.source");
    }
    if inherited.iter().next().is_none() {
        return Ok(());
    }
    let own = safe_house_settings(definition);
    let mut kept = inherited.clone();
    for entry in own.into_iter().flat_map(|own| own.iter()) {
        kept.remove(entry.key());
    }
    let mut after = inherited.clone();
    if let Some(own) = own {
        lay_over(&mut after, own);
    }
    let chosen = text_at(definition, "workspace.provider").or(provider);
    let sent_to = text_at(definition, "workspace.source");
    // What this record said before, while it stays under the same parent; otherwise what its parent says, and no
    // source of its own.
    let stored = operations.get(key).filter(|stored| {
        text_at(stored, "parent") == text_at(definition, "parent")
            && inherits(stored) == inherits(definition)
    });
    let mut before = inherited;
    let (was_chosen, was_sent_to) = match stored {
        Some(stored) => {
            if let Some(own) = safe_house_settings(stored) {
                lay_over(&mut before, own);
            }
            (
                text_at(stored, "workspace.provider").or(provider),
                text_at(stored, "workspace.source"),
            )
        }
        None => (provider, sent_to.and(source)),
    };
    let schemas: Vec<&Value> = reports
        .iter()
        .flat_map(|(_, entries)| entries)
        .filter(|entry| entry.id == chosen.unwrap_or("git") && entry.serves("ai6_safehouse"))
        .filter_map(|entry| entry.schema.as_deref())
        .collect();
    let listed = if schemas.is_empty() {
        let mut names = text_keys(&after);
        names.extend(text_keys(&before));
        by_name(names).0
    } else {
        Vec::new()
    };
    let bearing = SecretBearing {
        schemas: &schemas,
        listed: &listed,
        own: &[],
    };
    let mut shown = kept;
    bearing.redact_known(&mut shown);
    let at = |path: String| format!("workspace.settings.{path}");
    let mut changed: Vec<String> =
        changed_beside_credentials(&[bearing], &[], &after, &before, &[])
            .into_iter()
            .map(at)
            .collect();
    if chosen != was_chosen {
        changed.push("workspace.provider".to_owned());
    }
    if sent_to != was_sent_to {
        changed.push("workspace.source".to_owned());
    }
    let mut diverted = Diverted::default();
    diverted.note(held_paths(&shown, &[]).into_iter().map(at), changed);
    diverted.check()
}

/// The provider configurations of a `unex` definition: the four `*_config` objects, each
/// authenticator's `config` and the sign-in policy's.
fn configs(definition: &mut Value) -> Vec<(String, &mut Map)> {
    let Some(record) = TryAsMut::<Map>::try_as_mut(definition) else {
        return Vec::new();
    };
    let mut found = Vec::new();
    for (name, value) in record.iter_mut() {
        match &**name {
            "directory_config"
            | "authorizer_config"
            | "accounts_config"
            | "page_authenticator_config" => {
                if let Some(config) = TryAsMut::<Map>::try_as_mut(value) {
                    found.push((name.to_string(), config));
                }
            }
            "authenticators" => {
                if let Some(entries) = TryAsMut::<List>::try_as_mut(value) {
                    for (index, entry) in entries.iter_mut().enumerate() {
                        if let Some(config) = TryAsMut::<Map>::try_as_mut(entry)
                            .and_then(|entry| entry.get_mut("config"))
                            .and_then(TryAsMut::<Map>::try_as_mut)
                        {
                            found.push((format!("authenticators.{index}.config"), config));
                        }
                    }
                }
            }
            "sign_in_policy" => {
                if let Some(config) = TryAsMut::<Map>::try_as_mut(value)
                    .and_then(|policy| policy.get_mut("config"))
                    .and_then(TryAsMut::<Map>::try_as_mut)
                {
                    found.push(("sign_in_policy.config".to_owned(), config));
                }
            }
            _ => {}
        }
    }
    found
}

fn listed(definition: &StoredRecord) -> Vec<String> {
    definition
        .get("secret_fields")
        .and_then(TryAsRef::<List>::try_as_ref)
        .map(|names| {
            names
                .iter()
                .filter_map(|name| TryAsRef::<str>::try_as_ref(name).map(str::to_owned))
                .collect()
        })
        .unwrap_or_default()
}

/// `definition` as it is shown: every secret-bearing literal is `<redacted>`.
pub(crate) fn redact_unex(definition: &mut StoredRecord) {
    redact_unex_as(definition, None);
}

/// [`redact_unex`] for a version kept of a record whose live definition is `live`: a field either of them
/// lists as a secret is one in both.
pub(crate) fn redact_unex_as(definition: &mut StoredRecord, live: Option<&StoredRecord>) {
    let mut listed = listed(definition);
    if let Some(live) = live {
        listed.extend(self::listed(live));
    }
    let bearing = SecretBearing {
        listed: &listed,
        ..SecretBearing::default()
    };
    for (_, config) in configs(definition.value_mut()) {
        bearing.redact(config);
    }
    hide_values(ai6::ConfigRecord::Unex, definition);
}

/// The schema of a family's record with its references inlined, read once; none for a family that has no
/// form or whose schema cannot be read.
pub(crate) fn family_schema(record: ai6::ConfigRecord) -> std::sync::Arc<Option<Value>> {
    use std::sync::{Arc, Mutex, OnceLock, PoisonError};
    static KNOWN: OnceLock<Mutex<BTreeMap<String, Arc<Option<Value>>>>> = OnceLock::new();
    let known = KNOWN.get_or_init(Default::default);
    if let Some(schema) = known
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .get(record.name())
    {
        return schema.clone();
    }
    let schema = Arc::new(record.form().ok().flatten().and_then(|form| {
        let schema = form.schema.to_value().ok()?;
        ai6::guatiao::schema::inline_refs(&schema).ok()
    }));
    known
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .insert(record.name().to_owned(), schema.clone());
    schema
}

/// A record of any family as the history keeps it: a text is `<redacted>` when the family's schema marks the
/// field it sits in as a secret, or when it is shaped like a credential (a host's token, a private key, a
/// signed token). Where the schema declares no field (an environment, a provider's settings, whose schema is
/// the provider's own and may not be held here) the field's name decides ([`credential_name`]). A number, a
/// switch and a reference (`{provider, key}`) show as they are.
pub(crate) fn redact_family(record: ai6::ConfigRecord, definition: &mut StoredRecord) {
    fn walk(value: &mut Value, kind: Option<Kind<'_>>, secret: bool) {
        if let Some(text) = TryAsRef::<str>::try_as_ref(value) {
            let shaped =
                || ai6::directorates::q::outbound::mask(text, &Default::default()).as_str() != text;
            if text != REDACTED && (secret || shaped()) {
                *value = Value::from(REDACTED);
            }
        } else if let Some(items) = TryAsMut::<List>::try_as_mut(value) {
            for item in items.iter_mut() {
                walk(item, kind.map(Kind::items), secret);
            }
        } else if TryAsRef::<Map>::try_as_ref(value).is_some() {
            // What a reference names is no credential, whatever field the reference is under.
            let reference = ai6::bootstrap::SecretRef::from_value(value).is_ok();
            let Some(fields) = TryAsMut::<Map>::try_as_mut(value) else {
                return;
            };
            // An `inline` secret names nothing: it holds the text.
            let inline = is_inline(fields);
            for (name, inner) in fields.iter_mut() {
                if inline {
                    walk(inner, None, &**name != "provider");
                    continue;
                }
                match kind.and_then(|kind| declared(kind, name)) {
                    Some(field) => walk(inner, Some(field.kind()), is_secret(&field)),
                    None if reference && ["provider", "key", "secret"].contains(&&**name) => {
                        walk(inner, None, false);
                    }
                    // What an instance of `inline` reads is the text itself.
                    None if reference && &**name == "value" => walk(inner, None, true),
                    None => walk(
                        inner,
                        kind.map(Kind::values),
                        (secret && !reference) || credential_name(name),
                    ),
                }
            }
        }
    }
    let schema = family_schema(record);
    let kind = Option::as_ref(&schema)
        .and_then(|schema| FieldRef::new("", schema))
        .map(|field| field.kind());
    walk(definition.value_mut(), kind, false);
}

/// Where `definition` holds the text `<redacted>`, as a path of names, for a refusal.
pub(crate) fn placeholder_at(definition: &StoredRecord) -> Option<String> {
    placeholders(definition)
        .first()
        .map(|steps| steps.join("."))
}

/// Every place where `definition` holds the text `<redacted>`, by the keys and list positions that lead to it.
pub(crate) fn placeholders(definition: &StoredRecord) -> Vec<Vec<String>> {
    fn find(value: &Value, path: &mut Vec<String>, found: &mut Vec<Vec<String>>) {
        let mut inner = |name: String, value: &Value| {
            path.push(name);
            find(value, path, found);
            path.pop();
        };
        if let Some(fields) = TryAsRef::<Map>::try_as_ref(value) {
            for entry in fields.iter() {
                inner(entry.key().to_owned(), entry.value());
            }
        } else if let Some(items) = TryAsRef::<List>::try_as_ref(value) {
            for (at, value) in items.iter().enumerate() {
                inner(at.to_string(), value);
            }
        } else if TryAsRef::<str>::try_as_ref(value) == Some(REDACTED) {
            found.push(path.clone());
        }
    }
    let mut found = Vec::new();
    find(definition.value(), &mut Vec::new(), &mut found);
    found
}

/// The text at the dotted `path` of `definition`, a list's entry by its position; none for an empty one.
fn text_at<'a>(definition: &'a StoredRecord, path: &str) -> Option<&'a str> {
    let mut at = definition.value();
    for step in path.split('.') {
        at = match TryAsRef::<Map>::try_as_ref(at) {
            Some(table) => table.get(step)?,
            None => TryAsRef::<List>::try_as_ref(at)?.get(step.parse::<usize>().ok()?)?,
        };
    }
    TryAsRef::<str>::try_as_ref(at).filter(|text| !text.is_empty())
}

/// Where a `unex` record names the provider of the configuration at `config`: `directory` for
/// `directory_config`, the `provider` beside a `config`.
fn chooser(config: &str) -> String {
    match config.strip_suffix("_config") {
        Some(field) => field.to_owned(),
        None => format!("{}.provider", config.trim_end_matches(".config")),
    }
}

/// Puts the literals `stored` holds back where `definition` sends `<redacted>`.
///
/// # Errors
///
/// A provider configuration that sends `<redacted>` while its provider, or a setting that may say where a
/// credential goes, changed. `definition` is then as it was sent. A setting `secret_fields` names is a
/// credential's when its name says so too: the list is the writer's to change.
pub(crate) fn keep_redacted_unex(
    definition: &mut StoredRecord,
    stored: &StoredRecord,
) -> Result<(), Diverted> {
    let held: BTreeMap<String, Map> = configs(stored.clone().value_mut())
        .into_iter()
        .map(|(at, config)| (at, config.clone()))
        .collect();
    let mut names = listed(definition);
    names.extend(listed(stored));
    let (credential_names, unsure) = by_name(names);
    let compared = [SecretBearing {
        listed: &credential_names,
        ..SecretBearing::default()
    }];
    let mut diverted = Diverted::default();
    for (at, config) in configs(definition.clone().value_mut()) {
        let Some(before) = held.get(&at) else {
            continue;
        };
        let below = |path: String| format!("{at}.{path}");
        let chosen = chooser(&at);
        let mut changed: Vec<String> =
            changed_beside_credentials(&compared, &unsure, config, before, &[])
                .into_iter()
                .map(below)
                .collect();
        if text_at(definition, &chosen) != text_at(stored, &chosen) {
            changed.push(chosen);
        }
        diverted.note(held_paths(config, &[]).into_iter().map(below), changed);
    }
    diverted.check()?;
    for (at, config) in configs(definition.value_mut()) {
        if let Some(before) = held.get(&at) {
            keep_redacted_beside(&compared, config, before);
        }
    }
    Ok(())
}

/// The dotted paths of `definition`, written over `stored`, where it types a text that a read would hold back; a
/// list is named as a whole, as a change in one is.
pub(crate) fn typed_secrets(
    record: ai6::ConfigRecord,
    definition: &StoredRecord,
    stored: &StoredRecord,
    reports: &ai6::providers::Reports,
) -> Vec<String> {
    fn walk(
        sent: &Value,
        shown: &Value,
        path: &mut Vec<String>,
        in_list: bool,
        found: &mut BTreeSet<String>,
    ) {
        if let (Some(sent), Some(shown)) = (
            TryAsRef::<Map>::try_as_ref(sent),
            TryAsRef::<Map>::try_as_ref(shown),
        ) {
            for entry in sent.iter() {
                let Some(shown) = shown.get(entry.key()) else {
                    continue;
                };
                if !in_list {
                    path.push(entry.key().to_owned());
                }
                walk(entry.value(), shown, path, in_list, found);
                if !in_list {
                    path.pop();
                }
            }
        } else if let (Some(sent), Some(shown)) = (
            TryAsRef::<List>::try_as_ref(sent),
            TryAsRef::<List>::try_as_ref(shown),
        ) {
            for (sent, shown) in sent.iter().zip(shown.iter()) {
                walk(sent, shown, path, true, found);
            }
        } else if TryAsRef::<str>::try_as_ref(shown) == Some(REDACTED)
            && TryAsRef::<str>::try_as_ref(sent).is_some_and(|text| text != REDACTED)
        {
            found.insert(path.join("."));
        }
    }
    let mut shown = definition.clone();
    match record {
        ai6::ConfigRecord::Unex => redact_unex_as(&mut shown, Some(stored)),
        ai6::ConfigRecord::Pool => redact_pool(&mut shown, reports),
        other => redact_settings(other, &mut shown, reports),
    }
    let mut found = BTreeSet::new();
    walk(
        definition.value(),
        shown.value(),
        &mut Vec::new(),
        false,
        &mut found,
    );
    found.into_iter().collect()
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    const PLANTED: &str = "hunter2-planted";

    fn record() -> StoredRecord {
        crate::rec(json!({
            "directory": "ldap",
            "secret_fields": ["bind_password"],
            "directory_config": {"url": "ldaps://dc", "bind_password": PLANTED},
            "authorizer_config": {"bind_password": {"provider": "file", "key": "ldap-bind"}},
            "authenticators": [{"provider": "ldap", "config": {"bind_password": PLANTED}}],
        }))
    }

    fn as_json(record: &StoredRecord) -> serde_json::Value {
        serde_json::to_value(record).unwrap()
    }

    #[test]
    fn a_shown_record_holds_no_credential_and_keeps_its_references() {
        let mut shown = record();
        redact_unex(&mut shown);
        let shown = as_json(&shown);
        assert!(!shown.to_string().contains(PLANTED), "{shown}");
        assert_eq!(shown["directory_config"]["bind_password"], "<redacted>");
        assert_eq!(shown["directory_config"]["url"], "ldaps://dc");
        assert_eq!(
            shown["authorizer_config"]["bind_password"],
            as_json(&record())["authorizer_config"]["bind_password"]
        );
        assert_eq!(
            shown["authenticators"][0]["config"]["bind_password"],
            "<redacted>"
        );
    }

    #[test]
    fn a_name_says_it_holds_a_credential_by_its_last_word() {
        for name in [
            "bind_password",
            "GITHUB_TOKEN",
            "TOKEN_2",
            "authToken",
            "x-api-key",
            "apiKey",
            "AWS_SECRET_ACCESS_KEY",
            "PGPASSWORD",
            "session",
            "session_key",
            "Authorization",
        ] {
            assert!(credential_name(name), "{name}");
        }
        for name in [
            "context_tokens",
            "max_tokens",
            "token_budget",
            "tokenizer",
            "password_file",
            "secret_fields",
            "AWS_ACCESS_KEY_ID",
            "resume_session",
            "key",
            "",
        ] {
            assert!(!credential_name(name), "{name}");
        }
    }

    #[test]
    fn a_family_shows_a_credential_redacted_and_everything_else_as_it_is() {
        let route = json!({
            "handler": "acp", "model": "m",
            "env": {"GITHUB_TOKEN": PLANTED, "LANG": "C", "MAX_TOKENS": "8000"},
            "handler_settings": {
                "context_tokens": "large", "max_tokens": 8000, "token_budget": "none",
                "auth_token": PLANTED,
                "password": {"provider": "file", "key": "harness"},
                "api_key": {"provider": "vault", "key": "harness", "field": "value"},
                "link": {"provider": "vault", "url": "https://vault.example", "token": PLANTED},
                "headers": [{"token": PLANTED}, "plain"],
                "token": 12,
            },
        });
        let mut shown = crate::rec(json!({ "roles": ["r"], "route": [route.clone()] }));
        redact_family(ai6::ConfigRecord::Agent, &mut shown);
        let mut wanted = route;
        for at in [
            "/env/GITHUB_TOKEN",
            "/handler_settings/auth_token",
            "/handler_settings/link/token",
            "/handler_settings/headers/0/token",
        ] {
            *wanted.pointer_mut(at).unwrap() = json!(REDACTED);
        }
        assert_eq!(as_json(&shown)["route"][0], wanted);
        // Shown again, it is the same.
        let mut again = shown.clone();
        redact_family(ai6::ConfigRecord::Agent, &mut again);
        assert_eq!(again, shown);
        assert_eq!(
            placeholder_at(&shown).as_deref(),
            Some("route.0.env.GITHUB_TOKEN")
        );
    }

    /// The field a family declares is what its schema says it is: one whose name speaks of a credential and
    /// that is not marked is shown, so each of them is looked at here once.
    #[test]
    fn a_declared_field_named_as_a_credential_and_not_marked_is_known_to_hold_none() {
        fn collect(kind: Kind<'_>, path: &str, found: &mut Vec<String>) {
            let mut fields: Vec<FieldRef<'_>> = kind.fields().collect();
            kind.arms().for_each(|arm| fields.extend(arm.fields()));
            for field in fields {
                let path = format!("{path}.{}", field.key());
                let text = matches!(field.kind(), Kind::Str { .. } | Kind::Union(_));
                if text && credential_name(field.key()) && !is_secret(&field) {
                    found.push(path.clone());
                }
                collect(field.kind(), &path, found);
            }
            if matches!(kind, Kind::List { .. }) {
                collect(kind.items(), path, found);
            }
            if matches!(kind, Kind::MapOf(_)) {
                collect(kind.values(), path, found);
            }
            for kind in kind.alternatives() {
                collect(kind, path, found);
            }
        }
        let mut found = Vec::new();
        for record in ai6::ConfigRecord::ALL {
            let schema = family_schema(record);
            if let Some(schema) = Option::as_ref(&schema) {
                let root = FieldRef::new("", schema).unwrap();
                collect(root.kind(), record.name(), &mut found);
            }
        }
        found.sort();
        found.dedup();
        // The name of a sealed value, not the value; a pool's record has a rule of its own.
        assert_eq!(found, ["pool.account.secret"]);
    }

    #[test]
    fn a_record_shown_and_written_back_keeps_what_it_stored() {
        let mut sent = record();
        redact_unex(&mut sent);
        let mut edited = as_json(&sent);
        edited["login_tries_per_address"] = json!(4);
        let mut moved = edited.clone();
        moved["directory_config"]["url"] = json!("ldaps://other");
        let mut moved = crate::rec(moved);
        let as_sent = moved.clone();
        let diverted = keep_redacted_unex(&mut moved, &record()).unwrap_err();
        assert!(
            diverted
                .refusal()
                .starts_with("directory_config.bind_password:")
        );
        assert_eq!(moved, as_sent, "nothing is put back");
        let mut sent = crate::rec(edited);
        keep_redacted_unex(&mut sent, &record()).unwrap();
        let sent = as_json(&sent);
        assert_eq!(sent["directory_config"]["bind_password"], PLANTED);
        assert_eq!(sent["login_tries_per_address"], 4);
        assert_eq!(
            sent["authenticators"][0]["config"]["bind_password"],
            PLANTED
        );
        // A name no one listed is shown as written: nothing is assumed.
        let mut unlisted = as_json(&record());
        unlisted.as_object_mut().unwrap().remove("secret_fields");
        let mut unlisted = crate::rec(unlisted);
        redact_unex(&mut unlisted);
        assert_eq!(
            as_json(&unlisted)["directory_config"]["bind_password"],
            PLANTED
        );
    }

    /// A provider as a host reports it, with one credential and one plain setting.
    fn reported(id: &str, kind: &str) -> ai6::providers::ProviderEntry {
        serde_json::from_value(json!({
            "id": id, "name": id, "version": "0", "kinds": [kind], "digest": "",
            "schema": {"type": "object", "properties": {
                "unlock": {"type": "string", "x-sensitive": true, "x-section": "agent"},
                "server": {"type": "string", "x-section": "agent"},
            }},
        }))
        .unwrap()
    }

    /// Each family that holds a provider's settings: beside its name, in a map's entry, in a member.
    #[test]
    fn a_providers_credential_is_held_back_in_every_family_and_kept_by_a_write_back() {
        use ai6::ConfigRecord as Family;
        let settings = json!({"unlock": PLANTED, "server": "https://a.example"});
        let beside = |id: &str| {
            let mut held = settings.clone();
            held["provider"] = json!(id);
            held
        };
        let reports = vec![(
            "station-1".to_owned(),
            vec![
                reported("vault", "ai6_secret"),
                reported("tracker", "ai6_source"),
                reported("link", "host_exec"),
                reported("gate", "bohio_source"),
                reported("cli", "ai6_agent_handler"),
            ],
        )];
        for (family, record, place) in [
            (
                Family::Theater,
                json!({"access": {"sources": {"source": {"gw": beside("gate")}, "exec": ["gw"]}}}),
                "/access/sources/source/gw",
            ),
            (Family::SecretProvider, beside("vault"), ""),
            (
                Family::Operation,
                json!({"sources": {"my repo": beside("tracker")}}),
                "/sources/my repo",
            ),
            (
                Family::Theater,
                json!({"access": {"transport": {"provider": "link", "config": settings}}}),
                "/access/transport/config",
            ),
            (
                Family::Agent,
                json!({"handler": "cli", "handler_settings": settings}),
                "/handler_settings",
            ),
        ] {
            let stored = crate::rec(record);
            let mut shown = stored.clone();
            redact_settings(family, &mut shown, &reports);
            let read = as_json(&shown);
            let read = read.pointer(place).unwrap();
            assert_eq!(read["unlock"], REDACTED, "{family}");
            assert_eq!(read["server"], "https://a.example", "{family}");

            let mut sent = shown.clone();
            keep_redacted_settings(family, &mut sent, &stored, &reports).unwrap();
            let sent = as_json(&sent);
            assert_eq!(sent.pointer(place).unwrap()["unlock"], PLANTED, "{family}");

            let mut edited = as_json(&shown);
            edited.pointer_mut(place).unwrap()["server"] = json!("https://b.example");
            let mut sent = crate::rec(edited);
            let diverted = keep_redacted_settings(family, &mut sent, &stored, &reports)
                .unwrap_err()
                .refusal();
            assert!(
                diverted.contains("unlock") && diverted.contains("server"),
                "{family}: {diverted}"
            );
            assert!(!sent.text().contains(PLANTED), "{family}");
        }
    }

    #[test]
    fn a_held_credential_reaches_no_other_provider_place_or_entry() {
        use ai6::ConfigRecord as Family;
        let reports = vec![(
            "station-1".to_owned(),
            vec![
                reported("vault", "ai6_secret"),
                reported("other", "ai6_secret"),
                reported("tracker", "ai6_source"),
                reported("cli", "ai6_agent_handler"),
            ],
        )];
        let route = |held: &str| json!({"handler": "cli", "handler_settings": {"unlock": held}});
        let source = |held: &str| json!({"provider": "tracker", "unlock": held});
        for (family, stored, sent) in [
            (
                Family::SecretProvider,
                json!({"provider": "vault", "unlock": PLANTED}),
                json!({"provider": "other", "unlock": REDACTED}),
            ),
            (
                Family::Operation,
                json!({"sources": {"a": source(PLANTED)}}),
                json!({"sources": {"b": source(REDACTED)}}),
            ),
            (
                Family::Agent,
                json!({"route": [route(PLANTED), route("another")]}),
                json!({"route": [route(REDACTED), route(REDACTED)]}),
            ),
        ] {
            let mut sent = crate::rec(sent);
            let kept = keep_redacted_settings(family, &mut sent, &crate::rec(stored), &reports);
            assert!(!sent.text().contains(PLANTED), "{family}: {}", sent.text());
            assert!(
                kept.is_err() || placeholder_at(&sent).is_some(),
                "{family}: it is refused"
            );
        }
    }

    #[test]
    fn of_a_provider_no_host_reports_every_text_is_held_back_and_a_reference_shows() {
        let stored = crate::rec(json!({
            "provider": "vault", "unlock": PLANTED, "server": "https://a.example", "tries": 3,
            "password": {"provider": "file", "key": "vault"}, "proxy": {"login": PLANTED},
        }));
        let mut shown = stored.clone();
        redact_settings(ai6::ConfigRecord::SecretProvider, &mut shown, &[]);
        assert_eq!(
            as_json(&shown),
            json!({
                "provider": "vault", "unlock": REDACTED, "server": REDACTED, "tries": 3,
                "password": {"provider": "file", "key": "vault"}, "proxy": {"login": REDACTED},
            })
        );
        keep_redacted_settings(ai6::ConfigRecord::SecretProvider, &mut shown, &stored, &[])
            .unwrap();
        assert_eq!(as_json(&shown), as_json(&stored));
    }

    /// Texts in lists are held back as those beside them are, and put back at their own place: two of one name are two
    /// texts, and a list that lost an entry or was rearranged says nothing of which text was whose.
    #[test]
    fn a_text_in_a_list_or_of_a_repeated_name_is_held_back_and_put_back_where_it_was() {
        let family = ai6::ConfigRecord::SecretProvider;
        let stored = crate::rec(json!({
            "provider": "vault", "hosts": ["a-planted", "b-planted"], "mixed": [1, "c-planted", 3],
            "rows": [{"n": 1, "t": "d-planted"}, {"n": 2}, {"n": 3, "t": "e-planted"}],
            "one": {"token": "f-planted"}, "two": {"token": "g-planted"},
            "refs": [{"provider": "file", "key": "vault"}],
        }));
        let mut shown = stored.clone();
        redact_settings(family, &mut shown, &[]);
        let read = as_json(&shown);
        assert_eq!(
            read,
            json!({
                "provider": "vault", "hosts": [REDACTED, REDACTED], "mixed": [1, REDACTED, 3],
                "rows": [{"n": 1, "t": REDACTED}, {"n": 2}, {"n": 3, "t": REDACTED}],
                "one": {"token": REDACTED}, "two": {"token": REDACTED},
                "refs": [{"provider": "file", "key": "vault"}],
            })
        );
        let written = |sent: serde_json::Value| {
            let mut sent = crate::rec(sent);
            keep_redacted_settings(family, &mut sent, &stored, &[]).map(|()| sent)
        };
        assert_eq!(as_json(&written(read.clone()).unwrap()), as_json(&stored));

        // A number changed beside them: each text stays at its own place.
        let mut edited = read.clone();
        edited["mixed"] = json!([1, REDACTED, 3]);
        edited["refs"] = read["refs"].clone();
        assert_eq!(as_json(&written(edited).unwrap()), as_json(&stored));
        // A list that changed, or lost an entry, or was rearranged, is a change: no held text is kept beside it.
        for (place, list) in [
            ("hosts", json!(["typed", REDACTED])),
            ("hosts", json!([REDACTED])),
            (
                "rows",
                json!([{"n": 3, "t": REDACTED}, {"n": 2}, {"n": 1, "t": REDACTED}]),
            ),
        ] {
            let mut edited = read.clone();
            edited[place] = list;
            let refused = written(edited).unwrap_err().refusal();
            assert!(refused.contains(place), "{place}: {refused}");
        }
    }

    #[test]
    fn a_credential_a_schema_marks_in_the_entries_of_a_list_is_held_back() {
        let mut entry = reported("vault", "ai6_secret");
        entry.schema = Some(
            serde_json::from_value(json!({"type": "object", "properties": {
                "logins": {"type": "array", "items": {"type": "object", "properties": {
                    "name": {"type": "string"},
                    "key": {"type": "string", "x-sensitive": true},
                }}},
                "keys": {"type": "array", "items": {"type": "string", "x-sensitive": true}},
                "names": {"type": "array", "items": {"type": "string"}},
            }}))
            .unwrap(),
        );
        let reports = vec![("station-1".to_owned(), vec![entry])];
        let mut shown = crate::rec(json!({
            "provider": "vault", "logins": [{"name": "a", "key": PLANTED}], "keys": [PLANTED], "names": ["b"],
        }));
        redact_settings(ai6::ConfigRecord::SecretProvider, &mut shown, &reports);
        assert_eq!(
            as_json(&shown),
            json!({
                "provider": "vault", "logins": [{"name": "a", "key": REDACTED}], "keys": [REDACTED], "names": ["b"],
            })
        );
    }

    fn pool_record() -> StoredRecord {
        crate::rec(json!({
            "handler": "claude",
            "allow_inline_credentials": true,
            "account": {
                "keyed": {"provider": "gateway_accounts", "kind": "test-gateway", "settings": {
                    "base_url": "http://gateway.example",
                    "api_key": PLANTED,
                }},
                "named": {"provider": "gateway_accounts", "kind": "test-gateway", "settings": {
                    "api_key": {"secret": "team"},
                }},
                "unreported": {"kind": "elsewhere", "settings": {"token": PLANTED, "count": 3}},
                "legacy": {"kind": "anthropic-auth-token", "settings": {
                    "base_url": "http://gateway.example",
                    "auth_token": PLANTED,
                    "api_key": PLANTED,
                }},
            },
        }))
    }

    fn gateway_reports() -> Vec<(String, Vec<ai6::providers::ProviderEntry>)> {
        let entry: ai6::providers::ProviderEntry = serde_json::from_value(json!({
            "id": "gateway_accounts", "name": "g", "version": "0", "digest": "",
            "kinds": ["account_provider"],
            "account_kinds": [{"id": "test-gateway", "title": "t", "settings": {"properties": {
                "api_key": {"type": "string", "x-sensitive": true},
                "base_url": {"type": "string"}
            }}}]
        }))
        .unwrap();
        vec![("worker".to_owned(), vec![entry])]
    }

    #[test]
    fn a_shown_pool_holds_no_credential_an_account_wrote_in_it() {
        let reports = gateway_reports();
        let mut shown = pool_record();
        redact_pool(&mut shown, &reports);
        let shown = as_json(&shown);
        assert!(!shown.to_string().contains(PLANTED), "{shown}");
        let settings = |account: &str| shown["account"][account]["settings"].clone();
        assert_eq!(settings("keyed")["api_key"], "<redacted>");
        assert_eq!(
            settings("keyed")["base_url"],
            "http://gateway.example",
            "a setting that is no credential is shown"
        );
        assert_eq!(
            settings("named")["api_key"],
            json!({"secret": "team"}),
            "a reference to a named secret shows as it is"
        );
        // The old kind holds its token as `auth_token`, which the gateway kind's schema does not mark.
        assert_eq!(settings("legacy")["auth_token"], "<redacted>");
        assert_eq!(settings("legacy")["api_key"], "<redacted>");
        assert_eq!(settings("legacy")["base_url"], "http://gateway.example");
        // A kind no host reports: every text is taken for a credential, and a number is none.
        assert_eq!(settings("unreported")["token"], "<redacted>");
        assert_eq!(settings("unreported")["count"], 3);
    }

    #[test]
    fn a_pool_read_and_written_back_keeps_the_credential_it_held() {
        let reports = gateway_reports();
        let stored = pool_record();
        let mut sent = pool_record();
        redact_pool(&mut sent, &reports);
        keep_redacted_pool(&mut sent, "gw", &stored, &reports).unwrap();
        assert_eq!(as_json(&sent), as_json(&stored));
        // Whatever the placeholder stands for is put back, a plain setting a read showed as one included.
        let mut sent = as_json(&stored);
        sent["account"]["keyed"]["settings"]["base_url"] = json!("<redacted>");
        let mut sent = crate::rec(sent);
        keep_redacted_pool(&mut sent, "gw", &stored, &reports).unwrap();
        assert_eq!(
            as_json(&sent)["account"]["keyed"]["settings"]["base_url"],
            "http://gateway.example"
        );
        // A new value is written as sent, and a credential the person did not resend is not invented.
        let mut changed = pool_record();
        redact_pool(&mut changed, &reports);
        let mut json = as_json(&changed);
        json["account"]["keyed"]["settings"]["api_key"] = json!("a-new-value");
        let mut changed = crate::rec(json);
        keep_redacted_pool(&mut changed, "gw", &stored, &reports).unwrap();
        assert_eq!(
            as_json(&changed)["account"]["keyed"]["settings"]["api_key"],
            "a-new-value"
        );
    }
}
