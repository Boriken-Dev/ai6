// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Credentials inside a provider's configuration (a directory's bind password, an authorizer's
//! token): which fields hold one, what they may hold, and what a read of the record shows.
//!
//! A field is secret-bearing when the provider's own schema marks it `x-sensitive` or the record's
//! `secret_fields` names it; no name is assumed. Such a field holds a **reference**,
//! `{ provider = "file", key = "..." }` or `{ secret = "name" }`, read when the provider is
//! built and used in memory only. A literal there still works and is listed by name.
//! Anything that shows the record shows a reference as it is and a literal as [`REDACTED`], and a
//! write that sends [`REDACTED`] back leaves the stored literal as it was.

use std::collections::BTreeSet;

use guatiao::schema::read::{FieldRef, SchemaRef};
use guatiao::{List, Map, TryAsMut, TryAsRef, Value};
pub use zeroize::Zeroizing;

use crate::bootstrap::SecretRef;

/// What a secret-bearing literal is shown as.
pub const REDACTED: &str = "<redacted>";

/// Which fields of a provider's configuration hold a credential.
#[derive(Debug, Clone, Copy)]
pub struct SecretBearing<'a> {
    /// The provider's configuration schema, when one is known.
    pub schema: Option<&'a guatiao::Value>,
    /// The record's `secret_fields`.
    pub listed: &'a [String],
}

impl<'a> SecretBearing<'a> {
    /// The fields the provider's schema declares at the top.
    fn declared(&self) -> Vec<FieldRef<'a>> {
        self.schema
            .and_then(SchemaRef::new)
            .map(|schema| schema.fields().collect())
            .unwrap_or_default()
    }

    /// Calls `visit` on each secret-bearing field of `config`, at any depth.
    fn walk<E>(
        &self,
        config: &mut Map,
        declared: &[FieldRef<'_>],
        visit: &mut dyn FnMut(&str, &mut Value) -> Result<(), E>,
    ) -> Result<(), E> {
        for (key, value) in config.iter_mut() {
            let field: &str = key;
            let property = declared.iter().find(|property| property.key() == field);
            let marked = property.is_some_and(FieldRef::is_sensitive);
            if marked || self.listed.iter().any(|name| name == field) {
                visit(field, value)?;
            } else {
                self.walk_into(field, value, property.copied(), visit)?;
            }
        }
        Ok(())
    }

    /// [`walk`](Self::walk) of what an unmarked `field` holds: a table's fields, and each entry of a list by the
    /// schema of its items.
    fn walk_into<E>(
        &self,
        field: &str,
        value: &mut Value,
        property: Option<FieldRef<'_>>,
        visit: &mut dyn FnMut(&str, &mut Value) -> Result<(), E>,
    ) -> Result<(), E> {
        if let Some(inner) = TryAsMut::<Map>::try_as_mut(value) {
            let nested: Vec<FieldRef<'_>> = property
                .map(|property| property.kind().fields().collect())
                .unwrap_or_default();
            return self.walk(inner, &nested, visit);
        }
        if let Some(entries) = TryAsMut::<List>::try_as_mut(value) {
            let item = property
                .and_then(|property| TryAsRef::<Map>::try_as_ref(property.as_value()))
                .and_then(|schema| schema.get("items"))
                .and_then(|items| FieldRef::new(field, items));
            for entry in entries.iter_mut() {
                if item.as_ref().is_some_and(FieldRef::is_sensitive) {
                    visit(field, entry)?;
                } else {
                    self.walk_into(field, entry, item, visit)?;
                }
            }
        }
        Ok(())
    }

    /// `config` with each secret-bearing literal replaced by [`REDACTED`], in lists and tables too; a reference
    /// stays.
    pub fn redact(&self, config: &mut Map) {
        let shown: Result<(), std::convert::Infallible> =
            self.walk(config, &self.declared(), &mut |_, value| {
                hide(value);
                Ok(())
            });
        // Nothing in the visitor can fail.
        let _ = shown;
    }

    /// Replaces each reference in a secret-bearing field with what `read` gives for it; a literal
    /// stays. The values are in memory only: the caller wipes what it builds from them.
    ///
    /// # Errors
    ///
    /// A field holding an object that is no reference, or what `read` refuses; the text names the
    /// field and never a value.
    pub fn resolve(
        &self,
        config: &mut Map,
        read: &dyn Fn(&SecretRef) -> Result<Zeroizing<String>, String>,
    ) -> Result<(), String> {
        self.walk(config, &self.declared(), &mut |field, value| {
            if TryAsRef::<Map>::try_as_ref(value).is_none() {
                return Ok(());
            }
            let reference: SecretRef = crate::directorates::m::records::from_value(value)
                .map_err(|_| format!("`{field}` is a credential: a secret reference"))?;
            let text = read(&reference).map_err(|why| format!("`{field}`: {why}"))?;
            *value = Value::from(text.as_str());
            Ok(())
        })
    }

    /// Each secret-bearing field of `config` that holds a text, at any depth, as the keys that lead to it and the
    /// text: the same walk [`SecretBearing::redact`] makes, read-only so no copy of a value is made.
    pub fn literal_paths(&self, config: &Map) -> Vec<(Vec<String>, Zeroizing<String>)> {
        let mut found = Vec::new();
        self.collect(config, &self.declared(), &mut Vec::new(), &mut found);
        found
    }

    fn collect(
        &self,
        config: &Map,
        declared: &[FieldRef<'_>],
        path: &mut Vec<String>,
        found: &mut Vec<(Vec<String>, Zeroizing<String>)>,
    ) {
        for entry in config.iter() {
            let field: &str = entry.key();
            let value = entry.value();
            let property = declared.iter().find(|property| property.key() == field);
            let marked = property.is_some_and(FieldRef::is_sensitive);
            path.push(field.to_owned());
            if marked || self.listed.iter().any(|name| name == field) {
                if let Some(text) = TryAsRef::<str>::try_as_ref(value) {
                    found.push((path.clone(), Zeroizing::new(text.to_owned())));
                }
            } else if let Some(inner) = TryAsRef::<Map>::try_as_ref(value) {
                let nested: Vec<FieldRef<'_>> = property
                    .map(|property| property.kind().fields().collect())
                    .unwrap_or_default();
                self.collect(inner, &nested, path, found);
            }
            path.pop();
        }
    }

    /// The credential fields of `config` written as a literal, by name, so the report can list them.
    pub fn literals(&self, config: &Map) -> BTreeSet<String> {
        let mut found = BTreeSet::new();
        let mut copy = config.clone();
        let _ = self.walk(
            &mut copy,
            &self.declared(),
            &mut |field, value| -> Result<(), ()> {
                if TryAsRef::<str>::try_as_ref(value).is_some() {
                    found.insert(field.to_owned());
                }
                Ok(())
            },
        );
        found
    }
}

/// `value` with every text in it as [`REDACTED`]; a reference in it stays.
fn hide(value: &mut Value) {
    if TryAsRef::<str>::try_as_ref(value).is_some() {
        *value = Value::from(REDACTED);
    } else if let Some(entries) = TryAsMut::<List>::try_as_mut(value) {
        entries.iter_mut().for_each(hide);
    } else if <SecretRef as guatiao::FromValue>::from_value(value).is_err()
        && let Some(fields) = TryAsMut::<Map>::try_as_mut(value)
    {
        fields.iter_mut().for_each(|(_, value)| hide(value));
    }
}

/// Puts the text `stored` holds back wherever `sent` has [`REDACTED`] at the same place, so a record read and
/// written back loses nothing. A place is the keys that lead to it, and in a list the entry's position: a list is
/// followed when it is as long as the stored one and at most one of its entries was changed, since a shorter or a
/// rearranged one does not say which entry a held text was of. What is not put back stays [`REDACTED`], which a write
/// refuses.
pub fn keep_redacted(sent: &mut Map, stored: &Map) {
    for (key, value) in sent.iter_mut() {
        if let Some(stored) = stored.get(key) {
            put_back(value, stored);
        }
    }
}

fn put_back(sent: &mut Value, stored: &Value) {
    if is_held(sent) {
        if let Some(text) = TryAsRef::<str>::try_as_ref(stored) {
            *sent = Value::from(text);
        }
    } else if let Some(sent) = TryAsMut::<Map>::try_as_mut(sent) {
        if let Some(stored) = TryAsRef::<Map>::try_as_ref(stored) {
            keep_redacted(sent, stored);
        }
    } else if let Some(sent) = TryAsMut::<List>::try_as_mut(sent)
        && let Some(stored) = TryAsRef::<List>::try_as_ref(stored)
        && sent.len() == stored.len()
        && sent
            .iter()
            .zip(stored.iter())
            .filter(|(sent, stored)| !same_as_shown(sent, stored))
            .count()
            <= 1
    {
        for (sent, stored) in sent.iter_mut().zip(stored.iter()) {
            put_back(sent, stored);
        }
    }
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

/// Sets the value at `path` of `config` (each step a table), when every step but the last is one; whether it was set.
pub fn set_at(config: &mut Map, path: &[String], value: Value) -> bool {
    let Some((last, parents)) = path.split_last() else {
        return false;
    };
    let mut at = config;
    for step in parents {
        let Some(next) = at.get_mut(step).and_then(TryAsMut::<Map>::try_as_mut) else {
            return false;
        };
        at = next;
    }
    at.set(last.as_str(), value);
    true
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

    fn listed() -> Vec<String> {
        ["bind_password", "token", "ref_password"]
            .map(str::to_owned)
            .to_vec()
    }

    fn schema() -> guatiao::Value {
        guatiao_serde::from_serde(
            json!({"type": "object", "properties": {"inner": {"type": "object",
                "properties": {"name": {"type": "string", "x-sensitive": true}}}}}),
        )
        .unwrap()
    }

    #[test]
    fn a_literal_is_shown_redacted_and_a_reference_as_it_is_at_any_depth() {
        let list = listed();
        let bearing = SecretBearing {
            schema: None,
            listed: &list,
        };
        let mut shown = config();
        bearing.redact(&mut shown);
        assert_eq!(text(&shown, "bind_password"), Some(REDACTED));
        assert_eq!(text(&shown, "inner.token"), Some(REDACTED));
        assert_eq!(text(&shown, "inner.name"), Some("x"));
        assert_eq!(text(&shown, "url"), Some("ldaps://dc"));
        assert_eq!(shown.get("ref_password"), config().get("ref_password"));
        assert!(!format!("{:?}", Value::from(shown)).contains(PLANTED));
    }

    #[test]
    fn the_schema_marks_fields_with_no_list_and_no_name_is_assumed() {
        let marked = schema();
        let bearing = SecretBearing {
            schema: Some(&marked),
            listed: &[],
        };
        let mut shown = config();
        bearing.redact(&mut shown);
        assert_eq!(text(&shown, "inner.name"), Some(REDACTED));
        // `bind_password` is named by neither: shown as written.
        assert_eq!(text(&shown, "bind_password"), Some(PLANTED));
        assert_eq!(
            bearing.literals(&config()).into_iter().collect::<Vec<_>>(),
            ["name"]
        );
    }

    #[test]
    fn a_redacted_value_written_back_keeps_the_stored_literal() {
        let list = listed();
        let bearing = SecretBearing {
            schema: None,
            listed: &list,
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
            schema: None,
            listed: &list,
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
            schema: None,
            listed: &list,
        };
        let found = bearing.literals(&config());
        assert_eq!(
            found.into_iter().collect::<Vec<_>>(),
            ["bind_password", "token"]
        );
    }
}
