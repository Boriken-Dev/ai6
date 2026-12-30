// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Credentials inside a provider's configuration (a directory's bind password, an authorizer's
//! token): which fields hold one, what they may hold, and what a read of the record shows.
//!
//! A field is secret-bearing when the provider's own schema marks it a secret ([`is_secret`]) or the record's
//! `secret_fields` names it. One whose schema is a reference that leads nowhere ([`leads_nowhere`]) is hidden and sealed
//! as they are, and refused nowhere. Of a key the schema declares no field for (one of an open table, as an environment), the
//! name decides ([`credential_name`]). Such a field holds a **reference**,
//! `{ provider = "file", key = "..." }` or `{ secret = "name" }`, read when the provider is
//! built and used in memory only. A literal there still works and is listed by name.
//! Anything that shows the record shows a reference as it is and a literal as [`REDACTED`], and a
//! write that sends [`REDACTED`] back leaves the stored literal as it was.

use std::borrow::Cow;
use std::collections::BTreeSet;

use guatiao::schema::read::{FieldRef, Kind, SchemaRef};
use guatiao::schema::{inline_refs, vocab};
use guatiao::value::error::MAX_DEPTH;
use guatiao::{List, Map, TryAsMut, TryAsRef, Value};
pub use zeroize::Zeroizing;

use crate::bootstrap::SecretRef;
use crate::directorates::m::config::ConfigRecord;

/// What a secret-bearing literal is shown as.
pub const REDACTED: &str = "<redacted>";

/// Whether what `field` holds is never shown: guatiao's own answer ([`FieldRef::is_secret`]), which takes a `$ref` that
/// is still there after [`in_place`] for a secret, and so for a field one of whose shapes is such a `$ref`. Whether
/// the field is one only because of that is [`leads_nowhere`].
#[must_use]
pub fn is_secret(field: &FieldRef<'_>) -> bool {
    field.is_secret() || leads_nowhere(field)
}

/// Whether `field` is declared by a `$ref` that leads nowhere and nothing beside it marks a secret: a name the schema
/// does not define, an address elsewhere, or a definition inside itself past its first turn. Its value is hidden
/// ([`is_secret`]) since nothing says it is no secret, and nothing says it is one either: no value is refused for being
/// written there, and a provider is given it where it stands. Ask it of a schema [`in_place`] has read.
#[must_use]
pub fn leads_nowhere(field: &FieldRef<'_>) -> bool {
    let lost = |kind: Kind<'_>| matches!(kind, Kind::Unknown(vocab::REF));
    match field.kind() {
        Kind::Unknown(vocab::REF) => {
            let beside = without_reference(field.as_value(), 0);
            !FieldRef::new(field.key(), &beside).is_some_and(|field| field.is_secret())
        }
        kind @ Kind::Union(_) => !field.is_secret() && kind.alternatives().any(lost),
        _ => false,
    }
}

/// `schema` without the `$ref` it holds itself, on what an optional wraps or on a member of an `allOf`.
fn without_reference(schema: &Value, depth: u32) -> Value {
    let mut bare = schema.clone();
    if depth < MAX_DEPTH
        && let Some(schema) = TryAsMut::<Map>::try_as_mut(&mut bare)
    {
        schema.remove(vocab::REF);
        for wrapper in [vocab::ALL_OF, vocab::ANY_OF] {
            let members = schema
                .get_mut(wrapper)
                .and_then(TryAsMut::<List>::try_as_mut);
            for member in members.into_iter().flat_map(|members| members.iter_mut()) {
                *member = without_reference(member, depth + 1);
            }
        }
    }
    bare
}

/// `schema` with every `$ref` to a definition of its own replaced by that definition, so that a field declared by
/// one is judged by what it leads to; as it is when it holds none.
#[must_use]
pub fn in_place(schema: &Value) -> Cow<'_, Value> {
    let mut left = vec![schema];
    while let Some(value) = left.pop() {
        if let Some(table) = TryAsRef::<Map>::try_as_ref(value) {
            if table.get(vocab::REF).is_some() {
                return inline_refs(schema).map_or(Cow::Borrowed(schema), Cow::Owned);
            }
            left.extend(table.iter().map(|entry| entry.value()));
        } else if let Some(items) = TryAsRef::<List>::try_as_ref(value) {
            left.extend(items.iter());
        }
    }
    Cow::Borrowed(schema)
}

/// Whether a setting called `name` says it holds a credential: its last word does (`bind_password`,
/// `GITHUB_TOKEN`, `apiKey`), so what only speaks of one (`context_tokens`, `token_budget`,
/// `password_file`) does not.
#[must_use]
pub fn credential_name(name: &str) -> bool {
    let mut words = vec![String::new()];
    let mut lower = false;
    for letter in name.chars() {
        if !letter.is_alphanumeric() || (lower && letter.is_uppercase()) {
            words.push(String::new());
        }
        lower = letter.is_lowercase();
        if letter.is_alphanumeric()
            && let Some(word) = words.last_mut()
        {
            word.extend(letter.to_lowercase());
        }
    }
    // `TOKEN_2` is a token as `TOKEN` is.
    words.retain(|word| !word.is_empty() && !word.chars().all(|letter| letter.is_ascii_digit()));
    let Some((last, before)) = words.split_last() else {
        return false;
    };
    let ends = |endings: &[&str]| endings.iter().any(|ending| last.ends_with(ending));
    ends(&[
        "password",
        "passwd",
        "passphrase",
        "secret",
        "token",
        "credential",
        "credentials",
        "authorization",
        "apikey",
        "privatekey",
        "secretkey",
    ]) || (last == "key"
        && before.last().is_some_and(|word| {
            ["api", "private", "secret", "access", "session"].contains(&word.as_str())
        }))
        || (last == "session" && before.is_empty())
}

/// The field `kind` declares under `key`; of a value that may have several shapes, one that says it is a
/// secret wins, then one that leads nowhere.
#[must_use]
pub fn declared<'a>(kind: Kind<'a>, key: &str) -> Option<FieldRef<'a>> {
    let rank = |field: &FieldRef<'a>| (is_secret(field), !leads_nowhere(field));
    let mut found: Option<FieldRef<'a>> = None;
    let mut take = |field: Option<FieldRef<'a>>| {
        if let Some(field) = field
            && found.is_none_or(|found| is_secret(&field) && rank(&field) >= rank(&found))
        {
            found = Some(field);
        }
    };
    match kind {
        // The key that tells the arms apart is declared as well.
        Kind::Variant { .. } => kind
            .arms()
            .for_each(|arm| take(SchemaRef::new(arm.as_value()).and_then(|arm| arm.find(key)))),
        Kind::Union(_) => kind
            .alternatives()
            .for_each(|kind| take(declared(kind, key))),
        _ => take(kind.fields().find(|field| field.key() == key)),
    }
    found
}

/// The kinds `field` describes a value by: its own, and that of a table where it declares fields without saying that
/// it is one, as a schema with no `type` does.
fn kinds_of<'a>(field: &FieldRef<'a>) -> impl Iterator<Item = Kind<'a>> + use<'a> {
    let kind = field.kind();
    let schema = field.as_value();
    let untold = !matches!(kind, Kind::Map(_))
        && TryAsRef::<Map>::try_as_ref(schema)
            .is_some_and(|schema| schema.get(vocab::PROPERTIES).is_some());
    std::iter::once(kind).chain(untold.then_some(Kind::Map(schema)))
}

/// The schemas `kind` gives for what a list holds (`listed`), or for what a table holds under a key it declares no
/// field for.
fn within<'a>(kind: Kind<'a>, listed: bool, found: &mut Vec<FieldRef<'a>>) {
    let inner = match kind {
        Kind::Union(_) => {
            kind.alternatives()
                .for_each(|kind| within(kind, listed, found));
            return;
        }
        Kind::List { items, .. } if listed => Some(items),
        Kind::Map(table) | Kind::MapOf(table) if !listed => TryAsRef::<Map>::try_as_ref(table)
            .and_then(|table| table.get(vocab::ADDITIONAL_PROPERTIES)),
        _ => None,
    };
    found.extend(inner.and_then(|schema| FieldRef::new("", schema)));
}

/// Whether each field of `fields` that is hidden is so only because it [`leads_nowhere`].
fn nothing_marks(fields: &[FieldRef<'_>]) -> bool {
    fields
        .iter()
        .filter(|field| is_secret(field))
        .all(leads_nowhere)
}

/// Which fields of a provider's configuration hold a credential.
#[derive(Debug, Clone, Copy, Default)]
pub struct SecretBearing<'a> {
    /// The configuration schema of each provider that may take the configuration, of those that are known. A field one
    /// of them marks is a secret; the name of a key decides only where none of them declares it, and with no schema
    /// it decides nothing.
    pub schemas: &'a [&'a Value],
    /// The fields named as secrets beside them: the record's `secret_fields`.
    pub listed: &'a [String],
    /// The keys of the configuration that are the record's own, where it holds the settings beside them: no name
    /// of these, or in them, is judged.
    pub own: &'a [&'a str],
}

/// One step to a value inside a configuration: a key of a table, or the position in a list.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Step {
    Key(String),
    Index(usize),
}

impl Step {
    fn text(&self) -> String {
        match self {
            Self::Key(key) => key.clone(),
            Self::Index(at) => at.to_string(),
        }
    }
}

type Path = Vec<Step>;

/// Where a secret-bearing value stands.
struct Place {
    path: Path,
    /// Whether it is one only because its field [`leads_nowhere`].
    nowhere: bool,
}

/// The field a path ends in: its last key, whatever positions in lists follow it.
fn field_of(path: &[Step]) -> &str {
    path.iter()
        .rev()
        .find_map(|step| match step {
            Step::Key(key) => Some(key.as_str()),
            Step::Index(_) => None,
        })
        .unwrap_or_default()
}

/// The value `path` leads to in `config`.
fn value_at<'v>(config: &'v Map, path: &[Step]) -> Option<&'v Value> {
    let (first, rest) = path.split_first()?;
    let Step::Key(key) = first else {
        return None;
    };
    let mut at = config.get(key.as_str())?;
    for step in rest {
        at = match step {
            Step::Key(key) => TryAsRef::<Map>::try_as_ref(at)?.get(key.as_str())?,
            Step::Index(index) => TryAsRef::<List>::try_as_ref(at)?.get(*index)?,
        };
    }
    Some(at)
}

/// The value `path` leads to in `config`, to change.
fn value_at_mut<'v>(config: &'v mut Map, path: &[Step]) -> Option<&'v mut Value> {
    let (first, rest) = path.split_first()?;
    let Step::Key(key) = first else {
        return None;
    };
    let mut at = config.get_mut(key.as_str())?;
    for step in rest {
        at = match step {
            Step::Key(key) => TryAsMut::<Map>::try_as_mut(at)?.get_mut(key.as_str())?,
            Step::Index(index) => TryAsMut::<List>::try_as_mut(at)?.get_mut(*index)?,
        };
    }
    Some(at)
}

/// Where each reference inside `value` stands, below `path`: the value itself when it is one, and those in a list
/// or a table, each with what it names.
fn references(value: &Value, path: &mut Path, found: &mut Vec<(Path, SecretRef)>) {
    if let Some(entries) = TryAsRef::<List>::try_as_ref(value) {
        for (at, entry) in entries.iter().enumerate() {
            path.push(Step::Index(at));
            references(entry, path, found);
            path.pop();
        }
    } else if let Some(fields) = TryAsRef::<Map>::try_as_ref(value) {
        if let Ok(reference) = <SecretRef as guatiao::FromValue>::from_value(value) {
            found.push((path.clone(), reference));
            return;
        }
        for entry in fields.iter() {
            path.push(Step::Key(entry.key().to_owned()));
            references(entry.value(), path, found);
            path.pop();
        }
    }
}

/// Where each text inside `value` stands, below `path`: the value itself when it is one, and those in a
/// list or a table. A reference (`{ secret = ... }`) holds none.
fn leaves(value: &Value, path: &mut Path, found: &mut Vec<Path>) {
    if TryAsRef::<str>::try_as_ref(value).is_some() {
        found.push(path.clone());
    } else if let Some(entries) = TryAsRef::<List>::try_as_ref(value) {
        for (at, entry) in entries.iter().enumerate() {
            path.push(Step::Index(at));
            leaves(entry, path, found);
            path.pop();
        }
    } else if <SecretRef as guatiao::FromValue>::from_value(value).is_err()
        && let Some(fields) = TryAsRef::<Map>::try_as_ref(value)
    {
        for entry in fields.iter() {
            path.push(Step::Key(entry.key().to_owned()));
            leaves(entry.value(), path, found);
            path.pop();
        }
    }
}

/// Where the tables in `config` that write a secret with the `inline` provider stand, at any depth.
fn inline_paths(config: &Map) -> Vec<Path> {
    fn look(value: &Value, path: &mut Path, found: &mut Vec<Path>) {
        if let Some(entries) = TryAsRef::<List>::try_as_ref(value) {
            for (at, entry) in entries.iter().enumerate() {
                path.push(Step::Index(at));
                look(entry, path, found);
                path.pop();
            }
        } else if let Some(table) = TryAsRef::<Map>::try_as_ref(value) {
            if is_inline(table) {
                found.push(path.clone());
                return;
            }
            for entry in table.iter() {
                path.push(Step::Key(entry.key().to_owned()));
                look(entry.value(), path, found);
                path.pop();
            }
        }
    }
    let mut found = Vec::new();
    for entry in config.iter() {
        let mut path = vec![Step::Key(entry.key().to_owned())];
        look(entry.value(), &mut path, &mut found);
    }
    found
}

/// Where the text stands that a reference of `config` holds as its `value`, at any depth: what the `inline` provider
/// reads, and so does an instance of it under a name of its own. A Source, which holds its settings beside its
/// provider, is no reference.
fn value_paths(config: &Map) -> Vec<Path> {
    fn look(value: &Value, path: &mut Path, found: &mut Vec<Path>) {
        if let Some(entries) = TryAsRef::<List>::try_as_ref(value) {
            for (at, entry) in entries.iter().enumerate() {
                path.push(Step::Index(at));
                look(entry, path, found);
                path.pop();
            }
            return;
        }
        let Some(table) = TryAsRef::<Map>::try_as_ref(value) else {
            return;
        };
        let source =
            path.len() == 2 && matches!(&path[0], Step::Key(key) if key.as_str() == "sources");
        let reads_value = !source && holds_value(table);
        for entry in table.iter() {
            path.push(Step::Key(entry.key().to_owned()));
            if reads_value && entry.key() == "value" {
                found.push(path.clone());
            } else {
                look(entry.value(), path, found);
            }
            path.pop();
        }
    }
    let mut found = Vec::new();
    for entry in config.iter() {
        let mut path = vec![Step::Key(entry.key().to_owned())];
        look(entry.value(), &mut path, &mut found);
    }
    found
}

/// Whether `table` names a provider and holds a text as its `value`.
fn holds_value(table: &Map) -> bool {
    let text = |key: &str| table.get(key).and_then(TryAsRef::<str>::try_as_ref);
    text("provider").is_some_and(|provider| !provider.is_empty()) && text("value").is_some()
}

/// Where the references of `config` that hold a text as their `value` stand, as dotted paths (a list's entry by its
/// position): the places of [`inline_places`], and those of any other provider.
#[must_use]
pub fn value_places(config: &Map) -> Vec<String> {
    value_paths(config)
        .iter()
        .map(|path| steps_of(&path[..path.len() - 1]).join("."))
        .collect()
}

/// Puts [`REDACTED`] in the place of the text `reference` holds as its `value`, when it names a provider.
pub fn hide_value(reference: &mut Map) {
    if holds_value(reference) {
        reference.set("value", REDACTED);
    }
}

/// Whether `table` is a secret written with the `inline` provider: `{ provider = "inline", value = "..." }`.
#[must_use]
pub fn is_inline(table: &Map) -> bool {
    table
        .get("provider")
        .and_then(TryAsRef::<str>::try_as_ref)
        .is_some_and(|provider| provider == "inline")
        && table.get("value").is_some()
}

/// Where `config` writes a secret with the `inline` provider, as dotted paths (a list's entry by its position).
#[must_use]
pub fn inline_places(config: &Map) -> Vec<String> {
    inline_paths(config)
        .iter()
        .map(|path| path.iter().map(Step::text).collect::<Vec<_>>().join("."))
        .collect()
}

/// Refuses `settings`, a record of `record`, when they write a secret with the `inline` provider, which keeps its text
/// in the record, or are a secret provider that is an instance of it, which would keep the text of each secret where it
/// is named.
///
/// # Errors
///
/// The setting and what to write in its place, never the text.
pub fn refuse_inline(record: ConfigRecord, settings: &Map) -> Result<(), String> {
    if record == ConfigRecord::SecretProvider
        && settings
            .get("provider")
            .and_then(TryAsRef::<str>::try_as_ref)
            == Some("inline")
    {
        return Err(
            "provider: a record takes no instance of `inline`, which would keep the text of a secret in each record that \
             names it. Store the secret, and name it as { secret = \"<name>\" }"
                .to_owned(),
        );
    }
    let Some(at) = inline_places(settings).into_iter().next() else {
        return Ok(());
    };
    let sealed = match record {
        ConfigRecord::SecretProvider
        | ConfigRecord::Operation
        | ConfigRecord::Theater
        | ConfigRecord::Agent => ", which is sealed when the record is saved",
        _ => "",
    };
    Err(format!(
        "{at}: a record takes no `inline` secret. Type the text itself{sealed}, or name a stored secret as {{ secret = \"<name>\" }}"
    ))
}

/// Whether what stands under a credential's name can be the credential: a text, a reference to one, or a list of
/// those. A table of settings is looked into instead.
fn may_be_credential(value: &Value) -> bool {
    if let Some(entries) = TryAsRef::<List>::try_as_ref(value) {
        return entries.iter().any(may_be_credential);
    }
    TryAsRef::<str>::try_as_ref(value).is_some()
        || <SecretRef as guatiao::FromValue>::from_value(value).is_ok()
}

/// Whether `value` holds a reference to a secret, at any depth.
pub(crate) fn names_a_secret(value: &Value) -> bool {
    let mut found = Vec::new();
    references(value, &mut Vec::new(), &mut found);
    !found.is_empty()
}

/// Whether `value` holds a text that is no part of a secret reference, at any depth.
pub fn holds_literal(value: &Value) -> bool {
    let mut found = Vec::new();
    leaves(value, &mut Vec::new(), &mut found);
    !found.is_empty()
}

/// Puts what `read` gives for each reference of `found` in its place in `config`.
fn read_into(
    config: &mut Map,
    found: Vec<(Path, SecretRef)>,
    read: &dyn Fn(&SecretRef) -> Result<Zeroizing<String>, String>,
) -> Result<(), String> {
    for (path, reference) in found {
        let field = field_of(&path);
        let text = read(&reference).map_err(|why| format!("`{field}`: {why}"))?;
        let text = guatiao::Text::new_in(guatiao::Alloc::wiping(), text.as_str())
            .map_err(|_| format!("`{field}` cannot be held"))?;
        if let Some(value) = value_at_mut(config, &path) {
            *value = Value::from(text);
        }
    }
    Ok(())
}

/// Replaces each reference of `config` to a named secret `wanted` says yes to, wherever it stands, with what `read`
/// gives for it.
///
/// # Errors
///
/// What `read` refuses; the text names the field and never a value.
#[cfg_attr(
    not(feature = "daemon"),
    allow(dead_code, reason = "used only by the daemon")
)]
pub(crate) fn resolve_named(
    config: &mut Map,
    wanted: &dyn Fn(&str) -> bool,
    read: &dyn Fn(&SecretRef) -> Result<Zeroizing<String>, String>,
) -> Result<(), String> {
    let mut found = Vec::new();
    for entry in config.iter() {
        let mut path = vec![Step::Key(entry.key().to_owned())];
        references(entry.value(), &mut path, &mut found);
    }
    found.retain(|(_, reference)| matches!(reference, SecretRef::Named(name) if wanted(name)));
    read_into(config, found, read)
}

impl SecretBearing<'_> {
    /// Where each value of `config` stands that is known for a credential: what reads a reference, judges a value or
    /// compares two writes goes where this says. A field that [`leads_nowhere`] is none of them.
    fn marked(&self, config: &Map) -> Vec<Path> {
        self.walked(config, true)
            .into_iter()
            .filter(|place| !place.nowhere)
            .map(|place| place.path)
            .collect()
    }

    /// The one walk: where each secret-bearing value of `config` stands, at any depth, in a table and in a list
    /// (an entry of a list whose items the schema marks, or a field of the tables a list holds), the keys no schema
    /// declares judged by their name only when `named` says so. Redaction, the move into a sealed secret and the read
    /// of a reference all start from it, so they cannot disagree.
    fn walked(&self, config: &Map, named: bool) -> Vec<Place> {
        let schemas: Vec<Cow<'_, Value>> =
            self.schemas.iter().map(|schema| in_place(schema)).collect();
        let kinds: Vec<Kind<'_>> = schemas
            .iter()
            .filter_map(|schema| FieldRef::new("", schema))
            .flat_map(|schema| kinds_of(&schema))
            .collect();
        let mut found = Vec::new();
        for entry in config.iter() {
            let named = named && !kinds.is_empty() && !self.own.contains(&entry.key());
            let mut path = vec![Step::Key(entry.key().to_owned())];
            self.look(entry.value(), &kinds, named, &mut path, &mut found);
        }
        found
    }

    /// The walk of `value`, which stands under the last key of `path` in a table that `kinds` describe.
    fn look(
        &self,
        value: &Value,
        kinds: &[Kind<'_>],
        named: bool,
        path: &mut Path,
        found: &mut Vec<Place>,
    ) {
        let field = field_of(path);
        let mut fields: Vec<FieldRef<'_>> = kinds
            .iter()
            .filter_map(|kind| declared(*kind, field))
            .collect();
        let undeclared = fields.is_empty();
        if undeclared {
            kinds
                .iter()
                .for_each(|kind| within(*kind, false, &mut fields));
        }
        let known = self.listed.iter().any(|name| name == field)
            || (named && undeclared && credential_name(field) && may_be_credential(value));
        if known || fields.iter().any(is_secret) {
            found.push(Place {
                path: path.clone(),
                nowhere: !known && nothing_marks(&fields),
            });
        } else {
            self.look_into(value, &fields, named, path, found);
        }
    }

    /// The walk of what an unmarked field that `fields` describe holds: a table's keys, and each entry of a list by
    /// the schema of its items.
    fn look_into(
        &self,
        value: &Value,
        fields: &[FieldRef<'_>],
        named: bool,
        path: &mut Path,
        found: &mut Vec<Place>,
    ) {
        let kinds: Vec<Kind<'_>> = fields.iter().flat_map(kinds_of).collect();
        if let Some(inner) = TryAsRef::<Map>::try_as_ref(value) {
            // The name of a stored secret, as `{ secret = "name" }` holds it, is no credential.
            let named = named
                && !matches!(
                    <SecretRef as guatiao::FromValue>::from_value(value),
                    Ok(SecretRef::Named(_))
                );
            for entry in inner.iter() {
                path.push(Step::Key(entry.key().to_owned()));
                self.look(entry.value(), &kinds, named, path, found);
                path.pop();
            }
        } else if let Some(entries) = TryAsRef::<List>::try_as_ref(value) {
            let mut items = Vec::new();
            kinds
                .iter()
                .for_each(|kind| within(*kind, true, &mut items));
            for (at, entry) in entries.iter().enumerate() {
                path.push(Step::Index(at));
                if items.iter().any(is_secret) {
                    found.push(Place {
                        path: path.clone(),
                        nowhere: nothing_marks(&items),
                    });
                } else {
                    self.look_into(entry, &items, named, path, found);
                }
                path.pop();
            }
        }
    }

    /// Where each text a secret-bearing value holds stands: the places of [`walked`](Self::walked) that `wanted` takes,
    /// then the texts in what each holds, and those of each `inline` secret whatever setting it is in.
    fn texts(&self, config: &Map, named: bool, wanted: impl Fn(&Place) -> bool) -> Vec<Path> {
        let mut found = Vec::new();
        for mut place in self.walked(config, named).into_iter().filter(wanted) {
            if let Some(value) = value_at(config, &place.path) {
                leaves(value, &mut place.path, &mut found);
            }
        }
        for mut path in inline_paths(config) {
            let table = value_at(config, &path).and_then(TryAsRef::<Map>::try_as_ref);
            for entry in table.into_iter().flat_map(|table| table.iter()) {
                if entry.key() != "provider" {
                    path.push(Step::Key(entry.key().to_owned()));
                    leaves(entry.value(), &mut path, &mut found);
                    path.pop();
                }
            }
        }
        let mut seen = BTreeSet::new();
        found.retain(|path| seen.insert(path.iter().map(Step::text).collect::<Vec<_>>()));
        found
    }

    /// `config` with each secret-bearing literal replaced by [`REDACTED`], in lists and tables too; a reference
    /// stays, but for the text it holds as its `value`.
    pub fn redact(&self, config: &mut Map) {
        hide(config, self.texts(config, true, |_| true));
        hide(config, value_paths(config));
    }

    /// [`redact`](Self::redact), but of a setting that [`leads_nowhere`], which stays: for a judgement of what is known
    /// for a credential, never for showing.
    pub fn redact_known(&self, config: &mut Map) {
        hide(config, self.texts(config, true, |place| !place.nowhere));
        hide(config, value_paths(config));
    }

    /// The texts of `config` that [`redact`](Self::redact) hides only because their field [`leads_nowhere`], each by the
    /// steps that lead to it.
    pub fn nowhere_paths(&self, config: &Map) -> Vec<Vec<String>> {
        let known = self.texts(config, true, |place| !place.nowhere);
        self.texts(config, true, |place| place.nowhere)
            .iter()
            .filter(|path| !known.contains(path))
            .map(|path| steps_of(path))
            .collect()
    }

    /// The settings of `config` that [`leads_nowhere`], whatever each holds, by the steps that lead to it.
    pub fn nowhere_fields(&self, config: &Map) -> Vec<Vec<String>> {
        self.walked(config, true)
            .iter()
            .filter(|place| place.nowhere)
            .map(|place| steps_of(&place.path))
            .collect()
    }

    /// Replaces each reference in a secret-bearing field, or in the list or table it holds, with what `read` gives
    /// for it; a literal stays, and so does all that a field that [`leads_nowhere`] holds: of that, `resolve_named` reads
    /// what a save moved out of the record. The values are in memory only, in texts that are wiped when they are dropped.
    ///
    /// # Errors
    ///
    /// A field holding an object with no reference in it, or what `read` refuses; the text names the
    /// field and never a value.
    pub fn resolve(
        &self,
        config: &mut Map,
        read: &dyn Fn(&SecretRef) -> Result<Zeroizing<String>, String>,
    ) -> Result<(), String> {
        for mut path in self.marked(config) {
            let mut found = Vec::new();
            if let Some(value) = value_at(config, &path) {
                references(value, &mut path, &mut found);
                if found.is_empty() && TryAsRef::<Map>::try_as_ref(value).is_some() {
                    let field = field_of(&path);
                    return Err(format!("`{field}` is a credential: a secret reference"));
                }
            }
            read_into(config, found, read)?;
        }
        Ok(())
    }

    /// `config` with a text in the place of each reference [`resolve`](Self::resolve) would read: what a check of the
    /// settings judges, since the provider is given the text.
    pub(crate) fn as_given(&self, config: &Map) -> Map {
        let mut given = config.clone();
        for mut path in self.marked(config) {
            let mut found = Vec::new();
            if let Some(value) = value_at(config, &path) {
                references(value, &mut path, &mut found);
            }
            for (path, _) in found {
                if let Some(value) = value_at_mut(&mut given, &path) {
                    *value = Value::from("reference");
                }
            }
        }
        given
    }

    /// Each text a secret-bearing field of `config` holds, at any depth, as the steps that lead to it (a key of a
    /// table, or the position in a list as digits) and the text: the places [`SecretBearing::redact`] hides, read-only
    /// so no copy of a value is made. [`set_at`] takes such a path.
    pub fn literal_paths(&self, config: &Map) -> Vec<(Vec<String>, Zeroizing<String>)> {
        literals_at(config, self.texts(config, true, |_| true))
    }

    /// [`literal_paths`](Self::literal_paths) without the texts under a key that only its name says is a credential's,
    /// and without those of a field that [`leads_nowhere`].
    pub fn declared_literal_paths(&self, config: &Map) -> Vec<(Vec<String>, Zeroizing<String>)> {
        literals_at(config, self.texts(config, false, |place| !place.nowhere))
    }

    /// The settings of `config` that hold a credential written in it, by the steps that lead to each: the places of
    /// [`literal_paths`](Self::literal_paths), and of an `inline` secret the setting it is.
    pub fn literal_places(&self, config: &Map) -> Vec<Vec<String>> {
        let mut inline: Vec<Path> = inline_paths(config);
        let mut found: Vec<Path> = self
            .texts(config, true, |_| true)
            .into_iter()
            .filter(|path| !inline.iter().any(|inline| path.starts_with(inline)))
            .collect();
        found.append(&mut inline);
        found.iter().map(|path| steps_of(path)).collect()
    }

    /// [`literal_places`](Self::literal_places) as a finding names each: dotted below `place` (empty for the record
    /// itself), and with why it counts where the setting [`leads_nowhere`].
    pub fn told_places(&self, place: &str, config: &Map) -> Vec<String> {
        let nowhere = self.nowhere_paths(config);
        let below = if place.is_empty() { "" } else { "." };
        self.literal_places(config)
            .into_iter()
            .map(|path| {
                let said = if nowhere.contains(&path) { NOWHERE } else { "" };
                format!("{place}{below}{}{said}", path.join("."))
            })
            .collect()
    }

    /// The credential fields of `config` written as a literal, by name, so the report can list them.
    pub fn literals(&self, config: &Map) -> BTreeSet<String> {
        self.texts(config, true, |_| true)
            .iter()
            .map(|path| field_of(path).to_owned())
            .collect()
    }
}

/// What is said beside the name of a setting that counts as a credential only because it [`leads_nowhere`].
pub const NOWHERE: &str = " (hidden: its provider's schema declares it by a reference that leads nowhere, so nothing says it is no secret)";

fn steps_of(path: &[Step]) -> Vec<String> {
    path.iter().map(Step::text).collect()
}

/// Puts [`REDACTED`] at each of `paths` in `config`.
fn hide(config: &mut Map, paths: Vec<Path>) {
    for path in paths {
        if let Some(value) = value_at_mut(config, &path) {
            *value = Value::from(REDACTED);
        }
    }
}

/// The text at each of `paths` in `config`, with the steps that lead to it.
fn literals_at(config: &Map, paths: Vec<Path>) -> Vec<(Vec<String>, Zeroizing<String>)> {
    paths
        .iter()
        .filter_map(|path| {
            let text = value_at(config, path).and_then(TryAsRef::<str>::try_as_ref)?;
            Some((steps_of(path), Zeroizing::new(text.to_owned())))
        })
        .collect()
}

/// The value the steps `path` lead to in `config`: a key of a table, or the position in a list as digits.
fn value_of<'v>(config: &'v Map, path: &[String]) -> Option<&'v Value> {
    let (first, rest) = path.split_first()?;
    let mut at = config.get(first.as_str())?;
    for step in rest {
        at = match TryAsRef::<Map>::try_as_ref(at) {
            Some(table) => table.get(step.as_str())?,
            None => TryAsRef::<List>::try_as_ref(at)?.get(step.parse::<usize>().ok()?)?,
        };
    }
    Some(at)
}

/// Puts back what `stored` holds at each of `paths` where `sent` has [`REDACTED`], as [`keep_redacted`] would put it: no
/// other place of `sent` changes.
pub fn keep_redacted_at(sent: &mut Map, stored: &Map, paths: &[Vec<String>]) {
    let held: Vec<&Vec<String>> = paths
        .iter()
        .filter(|path| value_of(sent, path).is_some_and(is_held))
        .collect();
    if held.is_empty() {
        return;
    }
    let mut kept = sent.clone();
    keep_redacted(&mut kept, stored);
    for path in held {
        if let Some(value) = value_of(&kept, path) {
            set_at(sent, path, value.clone());
        }
    }
}

/// Where `sent` holds [`REDACTED`], as dotted paths below it (a list's entry by its position). The keys in `own`,
/// the record's own where it holds a provider's settings beside them, are not looked at.
pub fn held_paths(sent: &Map, own: &[&str]) -> Vec<String> {
    fn look(value: &Value, path: String, found: &mut Vec<String>) {
        if is_held(value) {
            found.push(path);
        } else if let Some(table) = TryAsRef::<Map>::try_as_ref(value) {
            for entry in table.iter() {
                look(entry.value(), format!("{path}.{}", entry.key()), found);
            }
        } else if let Some(entries) = TryAsRef::<List>::try_as_ref(value) {
            for (at, entry) in entries.iter().enumerate() {
                look(entry, format!("{path}.{at}"), found);
            }
        }
    }
    let mut found = Vec::new();
    for entry in sent.iter().filter(|entry| !own.contains(&entry.key())) {
        look(entry.value(), entry.key().to_owned(), &mut found);
    }
    found
}

/// The settings `sent` changes from `stored` that may say where a credential goes, as dotted paths below them: a
/// stored credential is not kept in a write that changes one. A [`REDACTED`] in the place of a stored text is no
/// change. A table is judged field by field (a secret reference as one value) and a list as one value; a setting
/// that is added or removed is a change whatever it holds. A number or a duration is none, unless the last word of
/// its key, or of a table's above it, is `port` or `ports`. The keys in `own` are not looked at.
pub fn changed_destinations(sent: &Map, stored: &Map, own: &[&str]) -> Vec<String> {
    let mut found = Vec::new();
    changes(sent, stored, own, ("", false), &mut found);
    found
}

/// [`changed_destinations`] for a write that keeps a stored credential beside what it types. No credential is
/// compared, so what the write is answered does not depend on whether a typed one equals the stored one.
/// `credentials` say which places hold one, in either map. `held` names settings a read holds back though nothing
/// says they are credentials: a text typed there is a change whatever it holds.
pub fn changed_beside_credentials(
    credentials: &[SecretBearing<'_>],
    held: &[String],
    sent: &Map,
    stored: &Map,
    own: &[&str],
) -> Vec<String> {
    let (mut sent, mut stored) = blank(credentials, sent, stored);
    let held = SecretBearing {
        listed: held,
        ..SecretBearing::default()
    };
    for path in held.marked(&sent) {
        if value_at(&sent, &path).is_some_and(holds_typed) {
            if let Some(value) = value_at_mut(&mut sent, &path) {
                *value = Value::from(false);
            }
            if let Some(value) = value_at_mut(&mut stored, &path) {
                *value = Value::from(REDACTED);
            }
        }
    }
    changed_destinations(&sent, &stored, own)
}

/// Copies of `sent` and `stored` in which every place `credentials` mark, in either, holds the same in both, or
/// is in neither.
fn blank(credentials: &[SecretBearing<'_>], sent: &Map, stored: &Map) -> (Map, Map) {
    let paths: Vec<Path> = credentials
        .iter()
        .flat_map(|bearing| {
            bearing
                .marked(sent)
                .into_iter()
                .chain(bearing.marked(stored))
        })
        .collect();
    let (mut sent, mut stored) = (sent.clone(), stored.clone());
    for path in paths {
        match (
            value_at(&sent, &path).is_some(),
            value_at(&stored, &path).is_some(),
        ) {
            (true, true) => {
                for side in [&mut sent, &mut stored] {
                    if let Some(value) = value_at_mut(side, &path) {
                        *value = Value::from(REDACTED);
                    }
                }
            }
            (true, false) => drop_key(&mut sent, &path),
            (false, true) => drop_key(&mut stored, &path),
            (false, false) => {}
        }
    }
    (sent, stored)
}

/// Removes the key `path` ends in. A position in a list stays: the list's length already says it changed.
fn drop_key(map: &mut Map, path: &[Step]) {
    let Some((Step::Key(key), above)) = path.split_last() else {
        return;
    };
    if above.is_empty() {
        map.remove(key.as_str());
    } else if let Some(table) = value_at_mut(map, above).and_then(TryAsMut::<Map>::try_as_mut) {
        table.remove(key.as_str());
    }
}

/// Whether `value` holds a text other than what a read shows in a credential's place.
fn holds_typed(value: &Value) -> bool {
    if let Some(text) = TryAsRef::<str>::try_as_ref(value) {
        text != REDACTED
    } else if let Some(entries) = TryAsRef::<List>::try_as_ref(value) {
        entries.iter().any(holds_typed)
    } else {
        plain_table(value).is_some_and(|table| table.iter().any(|entry| holds_typed(entry.value())))
    }
}

/// [`changed_destinations`] of the table at the path `below`, all of it ports when `ports` says so.
fn changes(
    sent: &Map,
    stored: &Map,
    own: &[&str],
    (below, ports): (&str, bool),
    found: &mut Vec<String>,
) {
    let keys: BTreeSet<&str> = sent
        .iter()
        .chain(stored.iter())
        .map(|entry| entry.key())
        .filter(|key| !own.contains(key))
        .collect();
    for key in keys {
        let path = format!("{below}{key}");
        let (Some(new), Some(old)) = (sent.get(key), stored.get(key)) else {
            found.push(path);
            continue;
        };
        let ports = ports || names_port(key);
        if let (Some(new), Some(old)) = (plain_table(new), plain_table(old)) {
            changes(new, old, &[], (&format!("{path}."), ports), found);
        } else if !same_as_shown(new, old) && (ports || can_redirect(old) || can_redirect(new)) {
            found.push(path);
        }
    }
}

/// Whether the last word of the setting's name `key` is `port` or `ports` (`ldap_port`, `smtpPort`, `LDAPPort`; not
/// `report`, `REPORT` or `port_timeout`): a number under it is part of an address. Digits after the word don't count.
fn names_port(key: &str) -> bool {
    let key = key.trim_end_matches(|letter: char| !letter.is_alphabetic());
    ["port", "ports"].iter().any(|word| {
        let Some((before, last)) = key
            .len()
            .checked_sub(word.len())
            .and_then(|at| key.split_at_checked(at))
        else {
            return false;
        };
        // A word starts the name, follows what is no letter, or starts with the capital of camel case.
        let mut letters = last.chars();
        let (first, second) = (letters.next(), letters.next());
        last.eq_ignore_ascii_case(word)
            && before.chars().next_back().is_none_or(|end| {
                !end.is_alphabetic()
                    || (first.is_some_and(char::is_uppercase)
                        && (end.is_lowercase() || second.is_some_and(char::is_lowercase)))
            })
    })
}

/// `value` as a table of settings: a secret reference is one value, not a table of them.
fn plain_table(value: &Value) -> Option<&Map> {
    TryAsRef::<Map>::try_as_ref(value)
        .filter(|_| <SecretRef as guatiao::FromValue>::from_value(value).is_err())
}

/// Whether a setting that holds `value` can say where a credential is sent. The type says it: a number cannot, nor a
/// duration (`[seconds, nanoseconds]`); a text, a switch, a list, a table and everything else can. A schema's
/// `x-destination` is not asked, since a provider may mark nothing, or may be one no host reports, and what is judged
/// here also lies beside the provider's table, where its schema does not reach.
fn can_redirect(value: &Value) -> bool {
    let number = |value: &Value| TryAsRef::<guatiao::Number>::try_as_ref(value).is_some();
    let duration = TryAsRef::<List>::try_as_ref(value)
        .is_some_and(|parts| parts.len() == 2 && parts.iter().all(number));
    !(number(value) || duration)
}

/// Puts the text `stored` holds back wherever `sent` has [`REDACTED`] at the same place, so a record read and
/// written back loses nothing. A place is the keys that lead to it, and in a list the entry's position: a list is
/// followed when it is as long as the stored one and at most one of its entries was changed, since a shorter or a
/// rearranged one does not say which entry a held text was of. What is not put back stays [`REDACTED`], which a write
/// refuses.
pub fn keep_redacted(sent: &mut Map, stored: &Map) {
    for (key, value) in sent.iter_mut() {
        if let Some(stored) = stored.get(key) {
            put_back(value, stored, (None, None));
        }
    }
}

/// [`keep_redacted`] where the places `credentials` mark don't count when it is asked whether an entry of a list
/// was changed.
pub fn keep_redacted_beside(credentials: &[SecretBearing<'_>], sent: &mut Map, stored: &Map) {
    let compared = blank(credentials, sent, stored);
    for (key, value) in sent.iter_mut() {
        if let Some(stored) = stored.get(key) {
            put_back(value, stored, (compared.0.get(key), compared.1.get(key)));
        }
    }
}

/// `compared` is what stands for `sent` and `stored` when a list's changed entries are counted, when not they
/// themselves.
fn put_back(sent: &mut Value, stored: &Value, compared: (Option<&Value>, Option<&Value>)) {
    if is_held(sent) {
        if let Some(text) = TryAsRef::<str>::try_as_ref(stored) {
            *sent = Value::from(text);
        } else if <SecretRef as guatiao::FromValue>::from_value(stored).is_ok() {
            // An older version of a record shows a credential so that has been moved into a secret since.
            *sent = stored.clone();
        }
    } else if let Some(sent) = TryAsMut::<Map>::try_as_mut(sent) {
        if let Some(stored) = TryAsRef::<Map>::try_as_ref(stored) {
            let tables = (
                compared.0.and_then(TryAsRef::<Map>::try_as_ref),
                compared.1.and_then(TryAsRef::<Map>::try_as_ref),
            );
            for (key, value) in sent.iter_mut() {
                if let Some(stored) = stored.get(key) {
                    let below = (
                        tables.0.and_then(|table| table.get(key)),
                        tables.1.and_then(|table| table.get(key)),
                    );
                    put_back(value, stored, below);
                }
            }
        }
    } else if let Some(sent) = TryAsMut::<List>::try_as_mut(sent)
        && let Some(stored) = TryAsRef::<List>::try_as_ref(stored)
        && sent.len() == stored.len()
    {
        let lists = (
            compared.0.and_then(TryAsRef::<List>::try_as_ref),
            compared.1.and_then(TryAsRef::<List>::try_as_ref),
        );
        let changed = match lists {
            (Some(sent), Some(stored)) => differing(sent, stored),
            // The whole list is a credential's place.
            _ if compared.0.is_some_and(is_held) => 0,
            _ => differing(sent, stored),
        };
        if changed <= 1 {
            for (at, (sent, stored)) in sent.iter_mut().zip(stored.iter()).enumerate() {
                let below = (
                    lists.0.and_then(|list| list.get(at)),
                    lists.1.and_then(|list| list.get(at)),
                );
                put_back(sent, stored, below);
            }
        }
    }
}

/// How many entries of `sent` are not those of `stored` as a read shows them.
fn differing(sent: &List, stored: &List) -> usize {
    sent.iter()
        .zip(stored.iter())
        .filter(|(sent, stored)| !same_as_shown(sent, stored))
        .count()
}

/// Whether `value` is what a held text is shown as.
fn is_held(value: &Value) -> bool {
    TryAsRef::<str>::try_as_ref(value) == Some(REDACTED)
}

/// Whether `sent` is `stored` as a read shows it: equal but for the texts held back.
fn same_as_shown(sent: &Value, stored: &Value) -> bool {
    if is_held(sent) {
        return TryAsRef::<str>::try_as_ref(stored).is_some();
    }
    if let (Some(sent), Some(stored)) = (
        TryAsRef::<Map>::try_as_ref(sent),
        TryAsRef::<Map>::try_as_ref(stored),
    ) {
        return sent.len() == stored.len()
            && sent.iter().all(|entry| {
                stored
                    .get(entry.key())
                    .is_some_and(|stored| same_as_shown(entry.value(), stored))
            });
    }
    if let (Some(sent), Some(stored)) = (
        TryAsRef::<List>::try_as_ref(sent),
        TryAsRef::<List>::try_as_ref(stored),
    ) {
        return sent.len() == stored.len()
            && sent
                .iter()
                .zip(stored.iter())
                .all(|(sent, stored)| same_as_shown(sent, stored));
    }
    sent == stored
}

/// Sets the value at `path` of `config`, as [`SecretBearing::literal_paths`] gives it: at each step the value so far
/// is a table, which the step names a key of, or a list, which it names a position of (in digits). Every step but the
/// last must lead somewhere; the last key of a table is set whether or not it was there, and the last position of a
/// list must exist. Whether it was set.
pub fn set_at(config: &mut Map, path: &[String], value: Value) -> bool {
    set_in_table(config, path, value)
}

fn set_in_table(table: &mut Map, path: &[String], value: Value) -> bool {
    let Some((first, rest)) = path.split_first() else {
        return false;
    };
    if rest.is_empty() {
        table.set(first.as_str(), value);
        return true;
    }
    match table.get_mut(first.as_str()) {
        Some(next) => set_in(next, rest, value),
        None => false,
    }
}

fn set_in(at: &mut Value, path: &[String], value: Value) -> bool {
    if let Some(table) = TryAsMut::<Map>::try_as_mut(at) {
        return set_in_table(table, path, value);
    }
    let Some(list) = TryAsMut::<List>::try_as_mut(at) else {
        return false;
    };
    let Some((first, rest)) = path.split_first() else {
        return false;
    };
    let Some(slot) = first
        .parse::<usize>()
        .ok()
        .and_then(|index| list.get_mut(index))
    else {
        return false;
    };
    if rest.is_empty() {
        *slot = value;
        true
    } else {
        set_in(slot, rest, value)
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    const PLANTED: &str = "hunter2-planted";

    fn map_of(value: serde_json::Value) -> Map {
        let value: Value = guatiao_serde::from_serde(value).unwrap();
        TryAsRef::<Map>::try_as_ref(&value).cloned().unwrap()
    }

    fn config() -> Map {
        map_of(json!({
            "url": "ldaps://dc",
            "bind_password": PLANTED,
            "inner": { "token": PLANTED, "name": "x" },
            "ref_password": { "provider": "file", "key": "ldap-bind" },
        }))
    }

    /// The text at a dotted path of `config`.
    fn text<'a>(config: &'a Map, path: &str) -> Option<&'a str> {
        let mut at: &Value = config.get(path.split('.').next()?)?;
        for key in path.split('.').skip(1) {
            at = TryAsRef::<Map>::try_as_ref(at)?.get(key)?;
        }
        TryAsRef::<str>::try_as_ref(at)
    }

    /// The whole of `config` as text: the `Debug` of a value shows none of what it holds.
    fn written(config: Map) -> String {
        serde_json::to_string(&guatiao_serde::SerdeValue::from(Value::from(config))).unwrap()
    }

    fn listed() -> Vec<String> {
        ["bind_password", "token", "ref_password"]
            .map(str::to_owned)
            .to_vec()
    }

    #[test]
    fn a_literal_is_shown_redacted_and_a_reference_as_it_is_at_any_depth() {
        let list = listed();
        let bearing = SecretBearing {
            listed: &list,
            ..SecretBearing::default()
        };
        let mut shown = config();
        bearing.redact(&mut shown);
        assert_eq!(text(&shown, "bind_password"), Some(REDACTED));
        assert_eq!(text(&shown, "inner.token"), Some(REDACTED));
        assert_eq!(text(&shown, "inner.name"), Some("x"));
        assert_eq!(text(&shown, "url"), Some("ldaps://dc"));
        assert_eq!(shown.get("ref_password"), config().get("ref_password"));
        let shown = written(shown);
        assert!(
            shown.contains("ldaps://dc") && !shown.contains(PLANTED),
            "{shown}"
        );
    }

    #[test]
    fn the_schema_marks_its_fields_and_the_name_decides_for_a_key_it_does_not_declare() {
        let marked: Value = guatiao_serde::from_serde(json!({"type": "object", "properties": {
            "url": {"type": "string"},
            "bind_password": {"type": "string"},
            "inner": {"type": "object", "properties": {
                "name": {"type": "string", "x-sensitive": true}}}}}))
        .unwrap();
        let bearing = SecretBearing {
            schemas: &[&marked],
            ..SecretBearing::default()
        };
        let mut shown = config();
        bearing.redact(&mut shown);
        assert_eq!(text(&shown, "inner.name"), Some(REDACTED));
        // `bind_password` is declared and not marked: shown as written. `token` is not declared.
        assert_eq!(text(&shown, "bind_password"), Some(PLANTED));
        assert_eq!(text(&shown, "inner.token"), Some(REDACTED));
        assert_eq!(text(&shown, "url"), Some("ldaps://dc"));
        assert_eq!(
            bearing.literals(&config()).into_iter().collect::<Vec<_>>(),
            ["name", "token"]
        );
        // The caller that reads no such key back asks for the marked ones alone.
        assert_eq!(
            bearing
                .declared_literal_paths(&config())
                .into_iter()
                .map(|(path, _)| path.join("."))
                .collect::<Vec<_>>(),
            ["inner.name"]
        );
        // With no schema a name decides nothing, and what is the record's own is not judged.
        let mut shown = config();
        SecretBearing::default().redact(&mut shown);
        assert_eq!(Value::from(shown), Value::from(config()));
        let own = SecretBearing {
            own: &["inner"],
            ..bearing
        };
        let mut shown = config();
        own.redact(&mut shown);
        assert_eq!(text(&shown, "inner.token"), Some(PLANTED));
    }

    #[test]
    fn the_text_a_reference_holds_as_its_value_is_hidden_whichever_provider_it_names() {
        let mut config = map_of(json!({
            "unlock": {"provider": "texts", "value": PLANTED},
            "list": [{"provider": "texts", "key": "k", "value": PLANTED}],
            "named": {"provider": "vault", "key": "shown"},
            "plain": {"value": "shown"},
            "sources": {"board": {"provider": "forge", "value": "shown"}},
        }));
        assert_eq!(value_places(&config), ["unlock", "list.0"]);
        SecretBearing::default().redact(&mut config);
        let shown = written(config);
        assert!(!shown.contains(PLANTED), "{shown}");
        assert_eq!(shown.matches("shown").count(), 3, "{shown}");
        assert_eq!(shown.matches(REDACTED).count(), 2, "{shown}");
    }

    #[test]
    fn an_instance_of_inline_is_no_record() {
        let refused = |record, settings| refuse_inline(record, &map_of(settings));
        let instance = json!({"provider": "inline"});
        let why = refused(ConfigRecord::SecretProvider, instance.clone()).unwrap_err();
        assert!(why.starts_with("provider: "), "{why}");
        assert_eq!(refused(ConfigRecord::Operation, instance), Ok(()));
        let files = json!({"provider": "file", "dir": "/run/keys"});
        assert_eq!(refused(ConfigRecord::SecretProvider, files), Ok(()));
    }

    /// The schema of an open table says what its values are and names none of its keys, whatever the table is under:
    /// a choice, a list or another open table.
    #[test]
    fn a_key_of_an_open_table_is_a_credential_by_its_name() {
        let schema: Value = guatiao_serde::from_serde(json!({"type": "object", "properties": {
            "env": {"type": "object", "additionalProperties": {"type": "string"}},
            "meta": {"type": "object"},
            "maybe": {"anyOf": [{"type": "object", "additionalProperties": {"type": "string"}},
                {"type": "null"}]},
            "ways": {"type": "object", "additionalProperties": {"type": "object", "properties": {
                "api_token": {"type": "string"},
                "door": {"type": "string", "writeOnly": true}}}},
            "pins": {"type": "object", "additionalProperties": {"type": "string", "x-sensitive": true}},
            "session": {"type": "string"}}}))
        .unwrap();
        let bearing = SecretBearing {
            schemas: &[&schema],
            ..SecretBearing::default()
        };
        let config = map_of(json!({
            "env": {"OPENAI_API_KEY": PLANTED, "GITHUB_TOKEN": {"secret": "named"}, "LANG": "C",
                "TOKEN_BUDGET": "12"},
            "meta": {"deep": [{"password": PLANTED, "user": "ada"}], "credentials": {"user": "ada"},
                "ACCESS_TOKEN": [PLANTED, "second"]},
            "maybe": {"client_secret": PLANTED},
            "ways": {"one": {"api_token": "shown", "door": PLANTED, "passphrase": PLANTED}},
            "pins": {"front": PLANTED},
            "session": "shown",
        }));
        let mut paths: Vec<String> = bearing
            .literal_paths(&config)
            .into_iter()
            .map(|(path, _)| path.join("."))
            .collect();
        paths.sort();
        assert_eq!(
            paths,
            [
                "env.OPENAI_API_KEY",
                "maybe.client_secret",
                "meta.ACCESS_TOKEN.0",
                "meta.ACCESS_TOKEN.1",
                "meta.deep.0.password",
                "pins.front",
                "ways.one.door",
                "ways.one.passphrase",
            ]
        );
        // What the move leaves is read, beside a reference a person wrote; a check judges the text it will be.
        let given = bearing.as_given(&config);
        assert_eq!(text(&given, "env.GITHUB_TOKEN"), Some("reference"));
        let mut built = config.clone();
        for (path, _) in bearing.literal_paths(&config) {
            let named = map_of(json!({"secret": path.join("-")}));
            assert!(set_at(&mut built, &path, named.into()));
        }
        bearing
            .resolve(&mut built, &|reference| match reference {
                SecretRef::Named(name) => Ok(Zeroizing::new(format!("read-{name}"))),
                SecretRef::Provider(_) => Err("no".to_owned()),
            })
            .unwrap();
        assert_eq!(
            text(&built, "env.OPENAI_API_KEY"),
            Some("read-env-OPENAI_API_KEY")
        );
        assert_eq!(text(&built, "env.GITHUB_TOKEN"), Some("read-named"));
        assert_eq!(text(&built, "env.LANG"), Some("C"));
        assert_eq!(text(&built, "meta.credentials.user"), Some("ada"));
    }

    /// Of several providers that may take the settings, one that declares a key speaks for it where another does not.
    #[test]
    fn a_key_any_of_several_schemas_declares_goes_by_their_marks() {
        let of = |properties: serde_json::Value| -> Value {
            guatiao_serde::from_serde(json!({"type": "object", "properties": properties})).unwrap()
        };
        let one = of(json!({"api_token": {"type": "string"}, "door": {"type": "string"}}));
        let other = of(json!({"door": {"type": "string", "x-sensitive": true}}));
        let bearing = SecretBearing {
            schemas: &[&one, &other],
            ..SecretBearing::default()
        };
        let found = bearing.literals(&map_of(
            json!({"api_token": "shown", "door": PLANTED, "password": PLANTED}),
        ));
        assert_eq!(found.into_iter().collect::<Vec<_>>(), ["door", "password"]);
    }

    /// The text of an `inline` secret is hidden wherever it stands, marked or not, and still read where it was.
    #[test]
    fn the_text_of_an_inline_secret_is_a_literal_in_any_setting() {
        let inline = json!({"provider": "inline", "value": PLANTED});
        let config = map_of(json!({
            "door": inline, "note": inline, "deep": [{"way": inline}],
            "kept": {"provider": "file", "key": "a", "field": "b"}, "plain": {"provider": "inline"},
        }));
        let door = ["door".to_owned()];
        let bearing = SecretBearing {
            listed: &door,
            ..SecretBearing::default()
        };
        assert_eq!(inline_places(&config), ["door", "note", "deep.0.way"]);
        let places = bearing.literal_places(&config);
        assert_eq!(
            places.iter().map(|path| path.join(".")).collect::<Vec<_>>(),
            ["door", "note", "deep.0.way"]
        );
        let mut shown = config.clone();
        bearing.redact(&mut shown);
        assert!(!format!("{:?}", Value::from(shown.clone())).contains(PLANTED));
        assert_eq!(text(&shown, "door.provider"), Some("inline"));
        assert_eq!(text(&shown, "note.value"), Some(REDACTED));
        assert_eq!(text(&shown, "kept.field"), Some("b"));
        let mut built = config.clone();
        bearing
            .resolve(&mut built, &|_| Ok(Zeroizing::new("read".to_owned())))
            .unwrap();
        assert_eq!(text(&built, "door"), Some("read"));

        let refused = refuse_inline(ConfigRecord::Agent, &config).unwrap_err();
        assert!(
            refused.starts_with("door: ") && !refused.contains(PLANTED),
            "{refused}"
        );
        assert!(refused.contains("is sealed when the record is saved"));
        let gateways = refuse_inline(ConfigRecord::Unex, &shown).unwrap_err();
        assert!(!gateways.contains("sealed"), "{gateways}");
        assert!(
            refuse_inline(
                ConfigRecord::Agent,
                &map_of(json!({"door": "typed", "way": {"secret": "a"}}))
            )
            .is_ok()
        );
    }

    #[test]
    fn a_redacted_value_written_back_keeps_the_stored_literal() {
        let list = listed();
        let bearing = SecretBearing {
            listed: &list,
            ..SecretBearing::default()
        };
        let mut sent = config();
        bearing.redact(&mut sent);
        sent.set("url", "ldaps://other");
        keep_redacted(&mut sent, &config());
        assert_eq!(text(&sent, "bind_password"), Some(PLANTED));
        assert_eq!(text(&sent, "inner.token"), Some(PLANTED));
        assert_eq!(text(&sent, "url"), Some("ldaps://other"));
        // A new literal replaces the old; a reference replaces a literal.
        let mut changed = config();
        changed.set("bind_password", "new-one");
        keep_redacted(&mut changed, &config());
        assert_eq!(text(&changed, "bind_password"), Some("new-one"));
    }

    #[test]
    fn a_reference_is_read_into_memory_and_a_bad_one_is_refused_naming_the_field() {
        let list = listed();
        let bearing = SecretBearing {
            listed: &list,
            ..SecretBearing::default()
        };
        let mut built = config();
        built.set(
            "bind_password",
            map_of(json!({ "provider": "file", "key": "ldap-bind" })),
        );
        let read = |reference: &SecretRef| -> Result<Zeroizing<String>, String> {
            match reference {
                SecretRef::Provider(source) if source.key == "ldap-bind" => {
                    Ok(Zeroizing::new("from-the-file".to_owned()))
                }
                _ => Err("not found".to_owned()),
            }
        };
        bearing.resolve(&mut built, &read).unwrap();
        assert_eq!(text(&built, "bind_password"), Some("from-the-file"));
        assert_eq!(text(&built, "ref_password"), Some("from-the-file"));
        // The literal in `inner.token` stays as written.
        assert_eq!(text(&built, "inner.token"), Some(PLANTED));

        let mut bad = config();
        bad.set("bind_password", map_of(json!({ "nonsense": 1 })));
        let refused = bearing.resolve(&mut bad, &read).unwrap_err();
        assert!(refused.contains("bind_password"), "{refused}");
        let mut missing = config();
        missing.set(
            "bind_password",
            map_of(json!({ "provider": "file", "key": "other" })),
        );
        let refused = bearing.resolve(&mut missing, &read).unwrap_err();
        assert!(
            refused.contains("bind_password") && !refused.contains(PLANTED),
            "{refused}"
        );
    }

    #[test]
    fn literals_are_named_for_the_report_and_never_shown() {
        let list = listed();
        let bearing = SecretBearing {
            listed: &list,
            ..SecretBearing::default()
        };
        let found = bearing.literals(&config());
        assert_eq!(
            found.into_iter().collect::<Vec<_>>(),
            ["bind_password", "token"]
        );
    }

    /// Marked `writeOnly` alone, or on what an optional or an `allOf` wraps, a field is a secret as one marked
    /// `x-sensitive` is: hidden, found for the move, and read where it holds references.
    #[test]
    fn a_field_is_a_secret_however_its_schema_says_so() {
        let schema: Value = guatiao_serde::from_serde(json!({"type": "object", "properties": {
            "once": {"type": "string", "writeOnly": true},
            "maybe": {"anyOf": [{"type": "object", "x-sensitive": true, "properties": {
                "pin": {"type": "string"}}}, {"type": "null"}]},
            "both": {"allOf": [{"type": "string"}, {"writeOnly": true}]},
            "either": {"anyOf": [{"type": "string", "x-sensitive": true}, {"type": "integer"}]},
            "off": {"type": "string", "writeOnly": false},
            "url": {"type": "string"}}}))
        .unwrap();
        let fields = SchemaRef::new(&schema).unwrap();
        for (key, secret) in [
            ("once", true),
            ("maybe", true),
            ("both", true),
            ("either", false),
            ("off", false),
            ("url", false),
        ] {
            assert_eq!(is_secret(&fields.find(key).unwrap()), secret, "{key}");
        }
        let bearing = SecretBearing {
            schemas: &[&schema],
            ..SecretBearing::default()
        };
        let config = map_of(
            json!({"once": PLANTED, "maybe": {"pin": PLANTED}, "both": PLANTED,
            "url": "https://a.example"}),
        );
        let mut shown = config.clone();
        bearing.redact(&mut shown);
        for path in ["once", "maybe.pin", "both"] {
            assert_eq!(text(&shown, path), Some(REDACTED), "{path}");
        }
        assert_eq!(text(&shown, "url"), Some("https://a.example"));
        // What a move leaves in their places is read again there, the table's too.
        let mut moved = config.clone();
        for (path, _) in bearing.literal_paths(&config) {
            let named = map_of(json!({"secret": path.join("-")}));
            assert!(set_at(&mut moved, &path, named.into()));
        }
        assert!(bearing.literals(&moved).is_empty());
        bearing
            .resolve(&mut moved, &|reference| match reference {
                SecretRef::Named(name) => Ok(Zeroizing::new(format!("read-{name}"))),
                SecretRef::Provider(_) => Err("no".to_owned()),
            })
            .unwrap();
        assert_eq!(text(&moved, "once"), Some("read-once"));
        assert_eq!(text(&moved, "maybe.pin"), Some("read-maybe-pin"));
    }

    /// A setting declared by a `$ref` is what the definition it leads to says, at any depth and through another
    /// `$ref`; one that leads nowhere is a secret, whatever stands beside it.
    #[test]
    fn a_field_declared_by_a_reference_is_judged_by_what_it_leads_to() {
        let schema: Value = guatiao_serde::from_serde(json!({"type": "object", "properties": {
            "pass": {"$ref": "#/$defs/Hidden"},
            "again": {"$ref": "#/$defs/Alias"},
            "maybe": {"anyOf": [{"$ref": "#/$defs/Hidden"}, {"type": "null"}]},
            "login": {"$ref": "#/$defs/Login"},
            "logins": {"type": "array", "items": {"$ref": "#/$defs/Login"}},
            "plain": {"$ref": "#/$defs/Shown"},
            "lost": {"$ref": "#/$defs/Nowhere"},
            "afar": {"$ref": "https://a.example/schema"},
            "marked": {"$ref": "#/$defs/Nowhere", "writeOnly": true},
            "either": {"anyOf": [{"type": "string"}, {"$ref": "#/$defs/Nowhere"}]},
            "within": {"anyOf": [{"$ref": "#/$defs/Nowhere", "x-sensitive": true}, {"type": "null"}]}},
            "$defs": {"Hidden": {"type": "string", "writeOnly": true}, "Alias": {"$ref": "#/$defs/Hidden"},
                "Shown": {"type": "string"},
                "Login": {"type": "object", "properties": {"user": {"type": "string"},
                    "pin": {"$ref": "#/$defs/Hidden"}, "under": {"$ref": "#/$defs/Login"}}}}}))
        .unwrap();
        let whole = in_place(&schema);
        let fields = SchemaRef::new(&whole).unwrap();
        for (key, secret) in [
            ("pass", true),
            ("again", true),
            ("maybe", true),
            ("login", false),
            ("plain", false),
            ("lost", true),
            ("afar", true),
            ("either", true),
            ("marked", true),
            ("within", true),
        ] {
            let field = fields.find(key).unwrap();
            assert_eq!(is_secret(&field), secret, "{key}");
            let nowhere = ["lost", "afar", "either"].contains(&key);
            assert_eq!(leads_nowhere(&field), nowhere, "{key}");
        }
        assert!(matches!(in_place(&lists_schema()), Cow::Borrowed(_)));

        let bearing = SecretBearing {
            schemas: &[&schema],
            ..SecretBearing::default()
        };
        // `under` is the recursive definition past its first turn: nothing describes what is in it.
        let config = map_of(json!({"pass": PLANTED, "again": PLANTED, "maybe": PLANTED,
            "login": {"user": "ada", "pin": PLANTED, "under": {"user": "eve", "under": {"user": PLANTED}}},
            "logins": [{"user": "bob", "pin": PLANTED}],
            "plain": "a", "lost": PLANTED, "afar": PLANTED, "either": PLANTED, "marked": PLANTED}));
        let mut shown = config.clone();
        bearing.redact(&mut shown);
        let whole: Value = shown.clone().into();
        assert_eq!(texts_equal(&whole, PLANTED), 0, "{shown:?}");
        assert_eq!(texts_equal(&whole, REDACTED), 11, "{shown:?}");
        for (path, text) in [
            (&["login", "user"][..], "ada"),
            (&["login", "under", "user"], REDACTED),
            (&["plain"], "a"),
        ] {
            let path: Vec<String> = path.iter().map(|step| (*step).to_owned()).collect();
            let held = lookup(&shown, &path).and_then(TryAsRef::<str>::try_as_ref);
            assert_eq!(held, Some(text), "{path:?}");
        }
        let mut nowhere: Vec<String> = bearing
            .nowhere_paths(&config)
            .iter()
            .map(|path| path.join("."))
            .collect();
        nowhere.sort();
        let lost = [
            "afar",
            "either",
            "login.under.under.user",
            "login.under.user",
            "lost",
        ];
        assert_eq!(nowhere, lost);
        let told = bearing.told_places("agent.a", &config);
        assert_eq!(told.len(), 11, "{told:?}");
        for told in told {
            let named = lost
                .iter()
                .any(|path| told.starts_with(&format!("agent.a.{path} ")));
            assert_eq!(told.contains("leads nowhere"), named, "{told}");
        }
    }

    /// What a setting that leads nowhere holds is refused nowhere: a table with no reference in it is given as it is, one
    /// that happens to look like a reference is not read, and it is compared, and put back, as any other setting.
    #[test]
    fn a_setting_that_leads_nowhere_is_given_and_judged_as_it_is_written() {
        let schema: Value = guatiao_serde::from_serde(json!({"type": "object", "properties": {
            "token": {"type": "string", "x-sensitive": true},
            "lost": {"$ref": "#/$defs/Nowhere"},
            "rows": {"type": "array", "items": {"$ref": "#/$defs/Nowhere"}}}}))
        .unwrap();
        let bearing = SecretBearing {
            schemas: &[&schema],
            ..SecretBearing::default()
        };
        let none = |_: &SecretRef| Err("nothing is read".to_owned());
        for lost in [
            json!({"address": "https://a.example"}),
            json!({"provider": "file", "key": "k"}),
            json!(7),
        ] {
            let config = map_of(json!({"token": PLANTED, "lost": lost, "rows": [lost]}));
            let mut given = config.clone();
            bearing.resolve(&mut given, &none).unwrap();
            assert_eq!(Value::from(given), Value::from(config.clone()));
            assert_eq!(
                Value::from(bearing.as_given(&config)),
                Value::from(config.clone())
            );
            assert_eq!(bearing.declared_literal_paths(&config).len(), 1);
        }

        // It may be the address another credential is sent to, so a change of it is one.
        let stored = map_of(json!({"token": PLANTED, "lost": "https://a.example"}));
        let moved = map_of(json!({"token": REDACTED, "lost": "https://b.example"}));
        let changed = |sent: &Map| changed_beside_credentials(&[bearing], &[], sent, &stored, &[]);
        assert_eq!(changed(&moved), ["lost"]);
        let mut shown = stored.clone();
        bearing.redact(&mut shown);
        assert!(changed(&shown).is_empty());
        let mut back = shown.clone();
        keep_redacted_at(&mut back, &stored, &bearing.nowhere_paths(&shown));
        assert_eq!(text(&back, "lost"), Some("https://a.example"));
        assert_eq!(
            text(&back, "token"),
            Some(REDACTED),
            "only the places given"
        );
        let mut known = stored.clone();
        bearing.redact_known(&mut known);
        assert_eq!(text(&known, "lost"), Some("https://a.example"));
        assert_eq!(text(&known, "token"), Some(REDACTED));
    }

    fn lists_schema() -> guatiao::Value {
        guatiao_serde::from_serde(json!({"type": "object", "properties": {
            "tokens": {"type": "array", "items": {"type": "string", "x-sensitive": true}},
            "servers": {"type": "array", "items": {"type": "object", "properties": {
                "host": {"type": "string"},
                "password": {"type": "string", "x-sensitive": true}}}},
            "deep": {"type": "object", "properties": {"groups": {"type": "array", "items": {
                "type": "object", "properties": {"keys": {"type": "array",
                    "items": {"type": "string", "x-sensitive": true}}}}}}}
        }}))
        .unwrap()
    }

    /// The value the steps lead to: a key of a table, or the position in a list.
    fn lookup<'a>(config: &'a Map, path: &[String]) -> Option<&'a Value> {
        let mut at: &Value = config.get(path.first()?)?;
        for step in &path[1..] {
            at = match TryAsRef::<Map>::try_as_ref(at) {
                Some(table) => table.get(step)?,
                None => TryAsRef::<List>::try_as_ref(at)?.get(step.parse::<usize>().ok()?)?,
            };
        }
        Some(at)
    }

    /// How many texts at any depth of `value` are `wanted`.
    fn texts_equal(value: &Value, wanted: &str) -> usize {
        if let Some(text) = TryAsRef::<str>::try_as_ref(value) {
            usize::from(text == wanted)
        } else if let Some(table) = TryAsRef::<Map>::try_as_ref(value) {
            table
                .iter()
                .map(|entry| texts_equal(entry.value(), wanted))
                .sum()
        } else if let Some(items) = TryAsRef::<List>::try_as_ref(value) {
            items.iter().map(|item| texts_equal(item, wanted)).sum()
        } else {
            0
        }
    }

    #[test]
    fn redaction_and_the_move_go_to_the_same_places_in_a_list_a_table_in_a_list_and_a_nested_one() {
        let marked = lists_schema();
        let bearing = SecretBearing {
            schemas: &[&marked],
            ..SecretBearing::default()
        };
        let config = map_of(json!({
            "url": "ldaps://dc",
            "tokens": [PLANTED, {"secret": "named"}, "second-held"],
            "servers": [{"host": "h1", "password": PLANTED}, {"host": "h2", "password": "other-held"}],
            "deep": {"groups": [{"keys": ["deep-held", {"secret": "named-too"}]}]},
        }));
        let found = bearing.literal_paths(&config);
        let mut paths: Vec<String> = found.iter().map(|(path, _)| path.join(".")).collect();
        paths.sort();
        assert_eq!(
            paths,
            [
                "deep.groups.0.keys.0",
                "servers.0.password",
                "servers.1.password",
                "tokens.0",
                "tokens.2"
            ]
        );
        assert_eq!(
            bearing.literals(&config).into_iter().collect::<Vec<_>>(),
            ["keys", "password", "tokens"]
        );

        // What a read shows held is exactly what the move would take: no other place, and none missed.
        let mut shown = config.clone();
        bearing.redact(&mut shown);
        for (path, _) in &found {
            let held = lookup(&shown, path).and_then(TryAsRef::<str>::try_as_ref);
            assert_eq!(held, Some(REDACTED), "{path:?}");
        }
        assert_eq!(
            texts_equal(&Value::from(shown.clone()), REDACTED),
            found.len()
        );
        assert!(!format!("{:?}", Value::from(shown.clone())).contains(PLANTED));
        assert_eq!(text(&shown, "url"), Some("ldaps://dc"));
        assert!(
            lookup(&shown, &["tokens".to_owned(), "1".to_owned()]).is_some_and(|value| {
                TryAsRef::<Map>::try_as_ref(value)
                    .is_some_and(|table| table.get("secret").is_some())
            })
        );

        // Moving each by its path leaves no literal, and the references stay where they were.
        let mut moved = config.clone();
        for (path, _) in &found {
            let reference = map_of(json!({"secret": "sealed"}));
            assert!(set_at(&mut moved, path, Value::from(reference)), "{path:?}");
        }
        assert!(bearing.literal_paths(&moved).is_empty());
        let mut after = moved.clone();
        bearing.redact(&mut after);
        assert_eq!(
            Value::from(after),
            Value::from(moved.clone()),
            "nothing is left to hold back"
        );
        assert_eq!(
            lookup(
                &moved,
                &["servers".to_owned(), "1".to_owned(), "host".to_owned()]
            )
            .and_then(TryAsRef::<str>::try_as_ref),
            Some("h2")
        );
    }

    #[test]
    fn a_setting_of_any_type_but_a_number_or_a_duration_may_say_where_a_credential_goes() {
        let stored = map_of(json!({
            "url": "ldaps://dc", "tries": 3, "wait": [30, 0], "insecure": false,
            "addresses": ["a"], "by_standard": {"one": {"base_url": "u", "limit": 1}},
            "gone": 7, "password": PLANTED,
        }));
        // Read, with numbers and a duration changed: nothing says where the credential goes.
        let mut sent = stored.clone();
        sent.set("password", REDACTED);
        sent.set("tries", 4);
        sent.set(
            "wait",
            map_of(json!({"w": [60, 0]})).get("w").unwrap().clone(),
        );
        assert!(changed_destinations(&sent, &stored, &[]).is_empty());
        assert_eq!(held_paths(&sent, &[]), ["password"]);

        let sent = map_of(json!({
            "url": "ldaps://other", "tries": "3", "wait": [30, 0], "insecure": true,
            "addresses": ["a", "b"], "by_standard": {"one": {"base_url": "v", "limit": 2}},
            "password": REDACTED, "added": 1,
        }));
        assert_eq!(
            changed_destinations(&sent, &stored, &[]),
            [
                "added",
                "addresses",
                "by_standard.one.base_url",
                "gone",
                "insecure",
                "tries",
                "url",
            ]
        );
        // What is the record's own is no setting of the provider.
        assert_eq!(
            changed_destinations(&sent, &stored, &["added", "gone", "url"]),
            ["addresses", "by_standard.one.base_url", "insecure", "tries"]
        );
    }

    #[test]
    fn an_entry_that_is_gone_or_moved_keeps_no_credential_of_a_list() {
        let marked = lists_schema();
        let bearing = SecretBearing {
            schemas: &[&marked],
            ..SecretBearing::default()
        };
        let servers = |entries: &[(&str, &str)]| {
            let entries: Vec<_> = entries
                .iter()
                .map(|(host, password)| json!({"host": host, "password": password}))
                .collect();
            map_of(json!({"servers": entries}))
        };
        // Two entries of one address: nothing but the list's length says which one is gone.
        for (stored, sent) in [
            (
                servers(&[("dc", "one"), ("dc", "two")]),
                servers(&[("dc", REDACTED)]),
            ),
            (
                servers(&[("a", "one"), ("b", "two"), ("c", "three")]),
                servers(&[("b", REDACTED), ("c", REDACTED)]),
            ),
            (
                servers(&[("a", "one"), ("b", "two")]),
                servers(&[("b", REDACTED), ("a", REDACTED)]),
            ),
            (
                servers(&[("dc", "one")]),
                servers(&[("dc", REDACTED), ("dc", REDACTED)]),
            ),
        ] {
            assert_eq!(changed_destinations(&sent, &stored, &[]), ["servers"]);
            assert_eq!(
                changed_beside_credentials(&[bearing], &[], &sent, &stored, &[]),
                ["servers"]
            );
            let mut kept = sent.clone();
            keep_redacted_beside(&[bearing], &mut kept, &stored);
            assert_eq!(
                Value::from(kept),
                Value::from(sent),
                "nothing stored is put back"
            );
        }
    }

    #[test]
    fn a_number_that_is_a_port_says_where_a_credential_goes() {
        let stored = map_of(json!({
            "port": 389, "ldap_port": 636, "smtpPort": 25, "LDAPPort": 1, "PORT": 1, "port_2": 1,
            "ports": [80, 443], "listen_ports": {"http": 80},
            "by_standard": {"one": {"port": 1, "limit": 1}},
            "report": 1, "REPORT": 1, "transport": 1, "port_timeout": 30, "password": PLANTED,
        }));
        let sent = map_of(json!({
            "port": 390, "ldap_port": 637, "smtpPort": 26, "LDAPPort": 2, "PORT": 2, "port_2": 2,
            "ports": [80, 8443], "listen_ports": {"http": 8080},
            "by_standard": {"one": {"port": 2, "limit": 2}},
            "report": 2, "REPORT": 2, "transport": 2, "port_timeout": 60, "password": REDACTED,
        }));
        assert_eq!(
            changed_destinations(&sent, &stored, &[]),
            [
                "LDAPPort",
                "PORT",
                "by_standard.one.port",
                "ldap_port",
                "listen_ports.http",
                "port",
                "port_2",
                "ports",
                "smtpPort",
            ]
        );
        // A port that stays as it was is no change.
        assert!(changed_destinations(&stored, &stored, &[]).is_empty());
    }

    #[test]
    fn what_a_kept_credential_is_beside_is_answered_alike_whatever_a_typed_one_holds() {
        let marked = lists_schema();
        let bearing = SecretBearing {
            schemas: &[&marked],
            ..SecretBearing::default()
        };
        let stored = map_of(json!({
            "url": "ldaps://dc",
            "tokens": ["first", "second", "third"],
            "servers": [{"host": "h1", "password": "one"}, {"host": "h2", "password": "two"}],
        }));
        for typed in ["second", "a-guess"] {
            let mut sent = stored.clone();
            sent.set(
                "tokens",
                map_of(json!({"t": [REDACTED, typed, "new"]}))
                    .get("t")
                    .unwrap()
                    .clone(),
            );
            assert!(
                changed_beside_credentials(&[bearing], &[], &sent, &stored, &[]).is_empty(),
                "{typed}"
            );
            keep_redacted_beside(&[bearing], &mut sent, &stored);
            assert_eq!(
                texts_equal(&Value::from(sent), "first"),
                1,
                "the held one is put back: {typed}"
            );
        }
        // A setting beside the credentials of a list is compared as ever.
        let mut sent = stored.clone();
        sent.set(
            "servers",
            map_of(json!({"s": [{"host": "other", "password": REDACTED}, {"host": "h2", "password": "two"}]}))
                .get("s")
                .unwrap()
                .clone(),
        );
        assert_eq!(
            changed_beside_credentials(&[bearing], &[], &sent, &stored, &[]),
            ["servers"]
        );

        // A name held back that says nothing of a credential: typed is a change, the same or not.
        let held = ["url".to_owned()];
        for typed in ["ldaps://dc", "ldaps://other"] {
            let mut sent = stored.clone();
            sent.set("url", typed);
            assert_eq!(
                changed_beside_credentials(&[bearing], &held, &sent, &stored, &[]),
                ["url"],
                "{typed}"
            );
        }
        let mut shown = stored.clone();
        shown.set("url", REDACTED);
        assert!(changed_beside_credentials(&[bearing], &held, &shown, &stored, &[]).is_empty());
    }

    #[test]
    fn a_position_in_a_list_that_is_not_there_or_is_no_number_sets_nothing() {
        let mut config = map_of(json!({"tokens": ["a"], "inner": {"list": [{"k": "v"}]}}));
        let set = |config: &mut Map, path: &[&str]| {
            let path: Vec<String> = path.iter().map(|step| (*step).to_owned()).collect();
            set_at(config, &path, Value::from("x"))
        };
        assert!(!set(&mut config, &["tokens", "1"]));
        assert!(!set(&mut config, &["tokens", "first"]));
        assert!(!set(&mut config, &["tokens", "0", "deeper"]));
        assert!(!set(&mut config, &["missing", "0"]));
        assert!(set(&mut config, &["tokens", "0"]));
        assert!(set(&mut config, &["inner", "list", "0", "k"]));
        assert_eq!(
            lookup(&config, &["tokens".to_owned(), "0".to_owned()])
                .and_then(TryAsRef::<str>::try_as_ref),
            Some("x")
        );
    }
}
