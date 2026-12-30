//! The credentials a pool record holds written in its accounts' settings, and the rewrite of a record that
//! names a Registry secret in a credential's place.
//!
//! The gateway moves each such value into a `registry` secret when it takes the write
//! (`universal-exports`' `inline_seal`); these are its plain pieces: which settings are credentials, the
//! `{ secret = ... }` rewrite, and the `[secret.<name>]` record that reads the value back and marks where it
//! came from ([`SecretPlace`], which gives the moved value's name too).

use std::fmt;

use guatiao::{List, Map, TryAsMut, TryAsRef, Value};
use zeroize::Zeroizing;

use crate::directorates::m::config::StoredRecord;
use crate::directorates::m::provider_secrets::{REDACTED, SecretBearing, set_at};
use crate::directorates::q::secret_use::SecretPlace;
use crate::providers::Reports;

/// A credential written in an account's settings.
pub struct InlineCredential {
    /// The account, by its key in the pool record.
    pub account: String,
    /// The setting that holds the credential, as the keys that lead to it joined with `.`.
    pub key: String,
    /// The keys and list positions that lead to the setting in the record.
    pub path: Vec<String>,
    /// The value. Wiped when dropped; never printed.
    pub value: Zeroizing<String>,
}

impl fmt::Debug for InlineCredential {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("InlineCredential")
            .field("account", &self.account)
            .field("key", &self.key)
            .finish_non_exhaustive()
    }
}

/// Whether `text` is a scope a secret's key can belong to: `global`, `operation:<id>` or
/// `compartment:<id>`, with an `<id>` of 1 to 200 bytes and no control character.
pub fn valid_scope(text: &str) -> bool {
    let named = |id: &str| !id.is_empty() && id.len() <= 200 && !id.contains(char::is_control);
    match text.split_once(':') {
        None => text == "global",
        Some(("operation" | "compartment", id)) => named(id),
        Some(_) => false,
    }
}

fn text_of<'a>(map: &'a Map, key: &str) -> Option<&'a str> {
    map.get(key).and_then(TryAsRef::<str>::try_as_ref)
}

fn accounts(definition: &StoredRecord) -> impl Iterator<Item = (&str, &Map)> {
    definition
        .get("account")
        .and_then(TryAsRef::<Map>::try_as_ref)
        .into_iter()
        .flat_map(|accounts| accounts.iter())
        .filter_map(|entry| Some((entry.key(), TryAsRef::<Map>::try_as_ref(entry.value())?)))
}

/// The credentials the pool record `definition` holds written in its accounts' settings, in
/// account then setting order, found with the walk that shows a pool's credentials as `<redacted>`.
///
/// A setting is a credential when its kind's schema, as `reports` give it, marks it `x-sensitive`, at any depth
/// (an old `anthropic-auth-token` account's are `auth_token` and `api_key`). Skipped: a value that is a reference
/// (`{ secret = ... }`), the placeholder a read shows ([`REDACTED`]), an account of one of the harness's own kinds,
/// and an account that signs in and holds none.
///
/// # Errors
///
/// A message naming the account, its kind and provider, never a value, for an account of a kind no host reports
/// that holds a text (which of its settings is a credential cannot be told, and sealing every text would seal an
/// address too), and for an account that takes its credentials from the provider's sign-in and holds one (or, of a
/// kind no host reports, any text): such an account is never moved, and is never stored with a value in it.
pub fn inline_credentials(
    definition: &StoredRecord,
    reports: &Reports,
) -> Result<Vec<InlineCredential>, String> {
    let mut found = Vec::new();
    for (name, account) in accounts(definition) {
        let kind = text_of(account, "kind").unwrap_or_default();
        let provider = text_of(account, "provider");
        if super::AccountKind::parse(kind).is_some() {
            continue;
        }
        let Some(settings) = account
            .get("settings")
            .and_then(TryAsRef::<Map>::try_as_ref)
        else {
            continue;
        };
        let signs_in = text_of(account, "credentials") == Some("sign-in");
        let legacy: Option<Vec<String>> = super::legacy_credential_keys(provider, kind)
            .map(|keys| keys.iter().map(|key| (*key).to_owned()).collect());
        let schema = if legacy.is_some() {
            None
        } else {
            crate::providers::account_kind_schema(provider, kind, reports)
        };
        let literals: Vec<(Vec<String>, Zeroizing<String>)> = match (&legacy, &schema) {
            (None, None) => {
                // A kind no host reports: a credential may be any value, at any depth, that is not a reference.
                if settings.iter().any(|entry| unjudged(entry.value())) {
                    return Err(if signs_in {
                        format!(
                            "account {name:?} takes its credentials from the provider's sign-in and holds a value written in its settings, and no Station reports kind {kind:?} of provider {:?} to say which is a credential: leave the settings that are not plain out",
                            super::provider_for(provider, kind).unwrap_or_default()
                        )
                    } else {
                        format!(
                            "account {name:?}: no Station reports kind {kind:?} of provider {:?}, so its credentials cannot be told from its settings to seal them: name a secret as {{ secret = \"<name>\" }}",
                            super::provider_for(provider, kind).unwrap_or_default()
                        )
                    });
                }
                continue;
            }
            (legacy, schema) => {
                let listed = legacy.clone().unwrap_or_default();
                // A Station reads the credentials of an account where its kind marks them and nowhere else.
                SecretBearing {
                    schemas: schema.as_ref().as_slice(),
                    listed: &listed,
                    own: &[],
                }
                .declared_literal_paths(settings)
            }
        };
        for (path, value) in literals {
            if value.as_str() == REDACTED {
                continue;
            }
            let key = path.join(".");
            if signs_in {
                return Err(format!(
                    "account {name:?} takes its credentials from the provider's sign-in, and {key:?} is a credential written in its settings: leave it out; such an account is never moved"
                ));
            }
            found.push(InlineCredential {
                account: name.to_owned(),
                key,
                path: ["account", name, "settings"]
                    .map(str::to_owned)
                    .into_iter()
                    .chain(path)
                    .collect(),
                value,
            });
        }
    }
    Ok(found)
}

/// Whether `value`, a setting of a kind no host reports, may be a credential: a text (but the placeholder a read shows), a
/// number or a null, or a table or list that holds one, anywhere. Only a reference (`{ secret = ... }`) and a boolean are not.
fn unjudged(value: &Value) -> bool {
    if let Some(text) = TryAsRef::<str>::try_as_ref(value) {
        return text != REDACTED;
    }
    if let Some(table) = TryAsRef::<Map>::try_as_ref(value) {
        if table.len() == 1 && text_of(table, "secret").is_some() {
            return false;
        }
        return table.iter().any(|entry| unjudged(entry.value()));
    }
    if let Some(list) = TryAsRef::<List>::try_as_ref(value) {
        return list.iter().any(unjudged);
    }
    bool::try_from(value).is_err()
}

/// `definition` with `{ secret = "<secret>" }` at `path`. Nothing when the path leads nowhere.
pub fn rewrite(definition: &mut StoredRecord, path: &[String], secret: &str) {
    let mut reference = Map::new();
    reference.set("secret", secret);
    if let Some(record) = TryAsMut::<Map>::try_as_mut(definition.value_mut()) {
        set_at(record, path, Value::from(reference));
    }
}

/// The `[secret.<name>]` record that reads the value the Registry holds as `name`, sealed under the key of `scope`,
/// moved out of the place `moved_from` writes ([`SecretPlace`]) by the request `put_request`; `operations` are the
/// Operations whose Runs may be leased it (omitted when there are none).
pub fn secret_record(
    name: &str,
    scope: &str,
    operations: &[String],
    moved_from: &str,
    put_request: &str,
) -> StoredRecord {
    let mut record = StoredRecord::new()
        .with(
            "provider",
            crate::directorates::q::secret_kind::REGISTRY_PROVIDER,
        )
        .with("key", name)
        .with("scope", scope)
        .with("moved_from", moved_from)
        .with("put_request", put_request);
    if !operations.is_empty() {
        let mut listed = guatiao::List::new();
        for operation in operations {
            listed.push(operation.as_str());
        }
        record.insert("operations", Value::from(listed));
    }
    record
}

/// A reference `{ secret = "<secret>" }` a pool record names, and the setting that holds it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MovedRef {
    /// The account.
    pub account: String,
    /// The setting, as the keys that lead to it joined with `.`.
    pub key: String,
    /// The secret it names.
    pub secret: String,
}

fn references(
    map: &Map,
    path: &mut Vec<String>,
    account: &str,
    pool: &str,
    out: &mut Vec<MovedRef>,
) {
    for entry in map.iter() {
        path.push(entry.key().to_owned());
        reference_in(entry.value(), path, account, pool, out);
        path.pop();
    }
}

/// [`references`] of one value: a table is read as one, a list by the position of each entry.
fn reference_in(
    value: &Value,
    path: &mut Vec<String>,
    account: &str,
    pool: &str,
    out: &mut Vec<MovedRef>,
) {
    if let Some(inner) = TryAsRef::<Map>::try_as_ref(value) {
        if inner.len() == 1
            && let Some(secret) = text_of(inner, "secret")
        {
            let key = path.join(".");
            if SecretPlace::of_account("", pool, account, &key).is_sealed_name(secret) {
                out.push(MovedRef {
                    account: account.to_owned(),
                    key,
                    secret: secret.to_owned(),
                });
            }
        } else {
            references(inner, path, account, pool, out);
        }
    } else if let Some(list) = TryAsRef::<List>::try_as_ref(value) {
        for (at, entry) in list.iter().enumerate() {
            path.push(at.to_string());
            reference_in(entry, path, account, pool, out);
            path.pop();
        }
    }
}

/// The secrets the pool record `definition` of `pool` names, each in the setting whose [`SecretPlace::sealed_name`] shape
/// it has: the moved values a later write replaces. A secret a person named, or one made for another setting or pool, is
/// not one of them. Whether it was made by the gateway is the record's `moved_from`, which the caller checks.
pub fn moved_secrets(definition: &StoredRecord, pool: &str) -> Vec<MovedRef> {
    let mut found = Vec::new();
    for (account, body) in accounts(definition) {
        if let Some(settings) = body.get("settings").and_then(TryAsRef::<Map>::try_as_ref) {
            references(settings, &mut Vec::new(), account, pool, &mut found);
        }
    }
    found
}

/// Whether the record `definition` names the secret `name` anywhere, as `{ secret = "<name>" }`.
pub fn references_secret(definition: &StoredRecord, name: &str) -> bool {
    fn within(value: &Value, name: &str) -> bool {
        if let Some(list) = TryAsRef::<List>::try_as_ref(value) {
            return list.iter().any(|entry| within(entry, name));
        }
        let Some(map) = TryAsRef::<Map>::try_as_ref(value) else {
            return false;
        };
        if map.len() == 1 && text_of(map, "secret") == Some(name) {
            return true;
        }
        map.iter().any(|entry| within(entry.value(), name))
    }
    within(definition.value(), name)
}

/// Wipes `text` where it stands: a value in a request the gateway has sent.
pub fn wipe(text: &mut String) {
    use zeroize::Zeroize as _;
    text.zeroize();
}

/// What a pool record says about moving the credentials its accounts hold.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PoolSealing {
    /// Whether the pool allows a credential written in the record (`allow_inline_credentials`).
    pub allowed: bool,
    /// The scope whose key seals a moved credential: `credential_scope`, `global` when unset.
    pub scope: String,
    /// The pool's `operations`.
    pub operations: Vec<String>,
}

/// What the pool record `definition` says about moving credentials; `None` for a record that is no readable pool.
pub fn pool_sealing(definition: &StoredRecord) -> Option<PoolSealing> {
    let raw = definition.read::<super::RawPool>().ok()?;
    Some(PoolSealing {
        allowed: raw.allow_inline_credentials,
        scope: raw
            .credential_scope
            .filter(|scope| !scope.is_empty())
            .unwrap_or_else(|| "global".to_owned()),
        operations: raw.operations,
    })
}

/// The Operations a secret that serves `pool_operations` may be leased to: the pool's own when
/// every entry is a plain Operation ID (no `*`, `?` or `[`), else none.
pub fn plain_operations(pool_operations: &[String]) -> Vec<String> {
    if pool_operations
        .iter()
        .all(|id| !id.contains(['*', '?', '[']))
    {
        pool_operations.to_vec()
    } else {
        Vec::new()
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;
    use crate::directorates::m::config::stored::rec;

    const PLANTED: &str = "sk-planted-4242";

    fn reports() -> Vec<(String, Vec<crate::providers::ProviderEntry>)> {
        let entry: crate::providers::ProviderEntry = serde_json::from_value(json!({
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

    fn pool(settings: serde_json::Value) -> StoredRecord {
        rec(json!({
            "handler": "claude",
            "allow_inline_credentials": true,
            "account": {"gw": {
                "provider": "gateway_accounts",
                "kind": "test-gateway",
                "settings": settings,
            }},
        }))
    }

    fn sealed_name(pool: &str, account: &str, key: &str) -> String {
        SecretPlace::of_account("global", pool, account, key).sealed_name()
    }

    fn at_key(account: &str) -> Vec<String> {
        ["account", account, "settings", "api_key"]
            .map(str::to_owned)
            .to_vec()
    }

    fn as_json(record: &StoredRecord) -> serde_json::Value {
        serde_json::to_value(record).unwrap()
    }

    #[test]
    fn an_inline_credential_is_found_and_a_plain_setting_is_left_alone() {
        let record = pool(json!({"base_url": "http://gateway.example", "api_key": PLANTED}));
        let found = inline_credentials(&record, &reports()).unwrap();
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].account, "gw");
        assert_eq!(found[0].key, "api_key");
        assert_eq!(found[0].value.as_str(), PLANTED);
        assert!(
            !format!("{found:?}").contains(PLANTED),
            "the value is never printed"
        );
    }

    #[test]
    fn a_placeholder_and_a_reference_are_no_inline_credential() {
        let reports = reports();
        let shown = pool(json!({"api_key": REDACTED}));
        assert!(inline_credentials(&shown, &reports).unwrap().is_empty());
        let named = pool(json!({"api_key": {"secret": "team"}}));
        assert!(inline_credentials(&named, &reports).unwrap().is_empty());
    }

    #[test]
    fn an_account_that_signs_in_and_holds_a_credential_is_refused_and_one_that_holds_none_is_skipped()
     {
        let reports = reports();
        let holding = rec(json!({"handler": "claude", "account": {"gw": {
            "provider": "gateway_accounts", "kind": "test-gateway",
            "credentials": "sign-in", "settings": {"api_key": PLANTED}}}}));
        let refused = inline_credentials(&holding, &reports).unwrap_err();
        assert!(
            refused.contains("sign-in") && refused.contains("api_key"),
            "{refused}"
        );
        assert!(!refused.contains(PLANTED), "never the value: {refused}");
        // Of a kind no host reports, any text is refused: which one is the credential cannot be told.
        let unreported = rec(json!({"handler": "claude", "account": {"gw": {
            "provider": "elsewhere_accounts", "kind": "mystery",
            "credentials": "sign-in", "settings": {"api_key": PLANTED}}}}));
        let refused = inline_credentials(&unreported, &reports).unwrap_err();
        assert!(
            refused.contains("sign-in") && refused.contains("mystery"),
            "{refused}"
        );
        assert!(!refused.contains(PLANTED), "never the value: {refused}");
        let none = rec(json!({"handler": "claude", "account": {"gw": {
            "provider": "gateway_accounts", "kind": "test-gateway",
            "credentials": "sign-in", "settings": {"base_url": "http://gateway.example"}}}}));
        assert!(inline_credentials(&none, &reports).unwrap().is_empty());
        let own =
            rec(json!({"handler": "claude", "account": {"a": {"kind": "claude-oauth-token"}}}));
        assert!(inline_credentials(&own, &reports).unwrap().is_empty());
    }

    #[test]
    fn a_nested_sensitive_field_is_found_at_its_path_and_rewritten_there() {
        let nested: crate::providers::ProviderEntry = serde_json::from_value(json!({
            "id": "nested_accounts", "name": "n", "version": "0", "digest": "",
            "kinds": ["account_provider"],
            "account_kinds": [{"id": "deep", "title": "t", "settings": {"properties": {
                "api_key": {"type": "string", "x-sensitive": true},
                "extra": {"type": "object", "properties": {
                    "token": {"type": "string", "x-sensitive": true},
                    "label": {"type": "string"}}}
            }}}]
        }))
        .unwrap();
        let reports = vec![("worker".to_owned(), vec![nested])];
        let mut record = rec(json!({"handler": "claude", "account": {"d": {
            "provider": "nested_accounts", "kind": "deep",
            "settings": {"api_key": PLANTED, "extra": {"token": "sk-nested-7", "label": "x"}}}}}));
        let found = inline_credentials(&record, &reports).unwrap();
        let keys: Vec<&str> = found.iter().map(|found| found.key.as_str()).collect();
        assert_eq!(keys, ["api_key", "extra.token"], "{found:?}");
        // Rewriting only the top-level one leaves the nested literal, which a second look finds.
        rewrite(&mut record, &found[0].path, "pool.p.d.api_key.0badc0de");
        let left = inline_credentials(&record, &reports).unwrap();
        assert_eq!(left.len(), 1);
        assert_eq!(left[0].path, ["account", "d", "settings", "extra", "token"]);
        rewrite(&mut record, &left[0].path, "pool.p.d.extra.token.0badc0df");
        assert!(inline_credentials(&record, &reports).unwrap().is_empty());
        let shown = as_json(&record);
        assert_eq!(
            shown["account"]["d"]["settings"]["extra"],
            json!({"token": {"secret": "pool.p.d.extra.token.0badc0df"}, "label": "x"})
        );
    }

    #[test]
    fn a_credential_inside_a_list_is_found_sealed_in_place_and_found_again_as_moved() {
        let listing: crate::providers::ProviderEntry = serde_json::from_value(json!({
            "id": "list_accounts", "name": "l", "version": "0", "digest": "",
            "kinds": ["account_provider"],
            "account_kinds": [{"id": "multi", "title": "t", "settings": {"properties": {
                "keys": {"type": "array", "items": {"type": "string", "x-sensitive": true}},
                "servers": {"type": "array", "items": {"type": "object", "properties": {
                    "host": {"type": "string"},
                    "password": {"type": "string", "x-sensitive": true}}}}
            }}}]
        }))
        .unwrap();
        let reports = vec![("worker".to_owned(), vec![listing])];
        let mut record = rec(json!({"handler": "claude", "account": {"m": {
            "provider": "list_accounts", "kind": "multi",
            "settings": {"keys": [PLANTED, "sk-second"],
                "servers": [{"host": "h1", "password": "sk-third"}]}}}}));
        let mut found = inline_credentials(&record, &reports).unwrap();
        found.sort_by(|a, b| a.key.cmp(&b.key));
        let keys: Vec<&str> = found.iter().map(|found| found.key.as_str()).collect();
        assert_eq!(
            keys,
            ["keys.0", "keys.1", "servers.0.password"],
            "{found:?}"
        );
        assert_eq!(found[0].value.as_str(), PLANTED);
        let mut names = Vec::new();
        for credential in &found {
            let name = sealed_name("p", "m", &credential.key);
            rewrite(&mut record, &credential.path, &name);
            names.push(name);
        }
        assert!(inline_credentials(&record, &reports).unwrap().is_empty());
        let shown = as_json(&record);
        assert!(!shown.to_string().contains(PLANTED), "{shown}");
        assert!(!shown.to_string().contains("sk-third"), "{shown}");
        assert_eq!(
            shown["account"]["m"]["settings"]["keys"],
            json!([{"secret": names[0]}, {"secret": names[1]}])
        );
        assert_eq!(
            shown["account"]["m"]["settings"]["servers"][0],
            json!({"host": "h1", "password": {"secret": names[2]}})
        );
        // The moved values are found where they now stand, so a later write replaces them.
        let mut moved: Vec<String> = moved_secrets(&record, "p")
            .into_iter()
            .map(|moved| format!("{}={}", moved.key, moved.secret))
            .collect();
        moved.sort();
        let mut want: Vec<String> = found
            .iter()
            .zip(&names)
            .map(|(credential, name)| format!("{}={name}", credential.key))
            .collect();
        want.sort();
        assert_eq!(moved, want);
        assert!(names.iter().all(|name| references_secret(&record, name)));
    }

    #[test]
    fn a_kind_no_host_reports_that_holds_a_text_is_refused_naming_it() {
        let record = rec(json!({"handler": "claude", "account": {"x": {
            "provider": "elsewhere_accounts", "kind": "mystery", "settings": {"token": PLANTED}}}}));
        let refused = inline_credentials(&record, &reports()).unwrap_err();
        assert!(
            refused.contains("\"mystery\"") && refused.contains("elsewhere_accounts"),
            "{refused}"
        );
        assert!(!refused.contains(PLANTED), "never the value: {refused}");
        let empty = rec(json!({"handler": "claude", "account": {"x": {
            "provider": "elsewhere_accounts", "kind": "mystery", "settings": {"flag": true}}}}));
        // A credential may sit nested in a table, in a list, or as a number: none of it may be stored.
        for settings in [
            json!({"by_standard": {"anthropic-api": {"api_key": PLANTED}}}),
            json!({"token": [PLANTED]}),
            json!({"token": 123_456}),
            json!({"token": null}),
        ] {
            for credentials in ["secret", "sign-in"] {
                let record = rec(json!({"handler": "claude", "account": {"x": {
                    "provider": "elsewhere_accounts", "kind": "mystery",
                    "credentials": credentials, "settings": settings}}}));
                let refused = inline_credentials(&record, &reports()).unwrap_err();
                assert!(
                    refused.contains("\"mystery\""),
                    "{credentials} {settings}: {refused}"
                );
                assert!(!refused.contains(PLANTED), "never the value: {refused}");
            }
        }
        let named = rec(json!({"handler": "claude", "account": {"x": {
            "provider": "elsewhere_accounts", "kind": "mystery",
            "settings": {"token": {"secret": "team"}, "nested": {"api_key": {"secret": "t"}}, "flag": false}}}}));
        assert!(inline_credentials(&named, &reports()).unwrap().is_empty());
        assert!(inline_credentials(&empty, &reports()).unwrap().is_empty());
    }

    #[test]
    fn the_old_bearer_token_kind_holds_its_credential_as_auth_token() {
        let record = rec(json!({"handler": "claude", "account": {"t": {
            "kind": "anthropic-auth-token",
            "settings": {"base_url": "http://gateway.example", "auth_token": PLANTED}}}}));
        let found = inline_credentials(&record, &reports()).unwrap();
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].key, "auth_token");
        // One typed under the name a gateway's account has is a credential as well.
        let record = rec(json!({"handler": "claude", "account": {"t": {
            "kind": "anthropic-auth-token",
            "settings": {"base_url": "http://gateway.example", "api_key": PLANTED}}}}));
        let found = inline_credentials(&record, &reports()).unwrap();
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].key, "api_key");
    }

    #[test]
    fn a_rewritten_setting_is_a_reference_and_no_credential_is_left() {
        let mut record = pool(json!({"base_url": "http://gateway.example", "api_key": PLANTED}));
        let name = sealed_name("p", "gw", "api_key");
        rewrite(&mut record, &at_key("gw"), &name);
        assert!(inline_credentials(&record, &reports()).unwrap().is_empty());
        let shown = as_json(&record);
        assert!(!shown.to_string().contains(PLANTED), "{shown}");
        assert_eq!(
            shown["account"]["gw"]["settings"]["api_key"],
            json!({"secret": name})
        );
        assert_eq!(
            shown["account"]["gw"]["settings"]["base_url"],
            "http://gateway.example"
        );
    }

    #[test]
    fn a_moved_name_is_found_again_only_under_its_own_setting() {
        let one = sealed_name("p", "gw", "api_key");
        let mut record = pool(json!({"api_key": PLANTED, "base_url": {"secret": "named-by-hand"}}));
        rewrite(&mut record, &at_key("gw"), &one);
        assert_eq!(
            moved_secrets(&record, "p"),
            vec![MovedRef {
                account: "gw".to_owned(),
                key: "api_key".to_owned(),
                secret: one.clone()
            }],
            "a secret a person named is not a moved one"
        );
        assert!(moved_secrets(&record, "other").is_empty());
    }

    #[test]
    fn a_name_matches_only_the_exact_pool_account_and_key_it_was_made_for() {
        // Pool `a.b` account `c` and pool `a` account `b.c` make names with one prefix: neither claims the other's.
        let of_dotted_pool = sealed_name("a.b", "c", "api_key");
        let place = |pool, account, key| SecretPlace::of_account("global", pool, account, key);
        assert!(place("a.b", "c", "api_key").is_sealed_name(&of_dotted_pool));
        // The stems are one string, so the name alone cannot tell them apart: the record's `moved_from`, which keeps the
        // parts apart, does.
        assert!(place("a", "b.c", "api_key").is_sealed_name(&of_dotted_pool));
        assert_ne!(
            place("a.b", "c", "api_key").to_string(),
            place("a", "b.c", "api_key").to_string()
        );
        assert!(!place("a", "b.c", "other").is_sealed_name(&of_dotted_pool));
        let mut record = pool(json!({"api_key": PLANTED}));
        rewrite(&mut record, &at_key("gw"), &of_dotted_pool);
        assert!(moved_secrets(&record, "a").is_empty());
        // A name made for another account is not this account's, though the pool is the same.
        let other_account = sealed_name("p", "other", "api_key");
        rewrite(&mut record, &at_key("gw"), &other_account);
        assert!(moved_secrets(&record, "p").is_empty());
    }

    #[test]
    fn the_secret_record_reads_back_as_a_registry_secret_in_its_scope() {
        let record = secret_record(
            "pool.p.gw.api_key.0badc0de",
            "operation:G",
            &["G".to_owned()],
            "pool:p/gw/api_key",
            "0123456789abcdef",
        );
        let document = serde_json::json!({"secret": {"pool.p.gw.api_key.0badc0de": record}});
        let catalog = crate::directorates::q::LoadoutCatalog::from_text(
            crate::bootstrap::format::Format::Json,
            &document.to_string(),
        )
        .unwrap();
        let secret = catalog.secret("pool.p.gw.api_key.0badc0de");
        assert_eq!(secret.source().provider, "registry");
        assert_eq!(secret.source().key, "pool.p.gw.api_key.0badc0de");
        assert_eq!(secret.source().fields.get_str("scope"), Some("operation:G"));
        assert_eq!(secret.operations(), ["G".to_owned()]);
        assert_eq!(
            secret.source().fields.get_str("moved_from"),
            None,
            "the marks are AI6's, not the provider's fields"
        );
        assert_eq!(record.get_str("moved_from"), Some("pool:p/gw/api_key"));
        assert_eq!(record.get_str("put_request"), Some("0123456789abcdef"));
        let open = secret_record("n", "global", &[], "pool:p/gw/api_key", "r");
        assert!(open.get("operations").is_none());
    }

    #[test]
    fn a_pool_says_whether_it_allows_a_credential_and_which_scope_seals_it() {
        let plain = pool_sealing(&pool(json!({}))).unwrap();
        assert!(plain.allowed);
        assert_eq!(plain.scope, "global");
        assert!(plain.operations.is_empty());
        let narrowed = pool_sealing(&rec(json!({"handler": "claude", "operations": ["G"],
            "credential_scope": "operation:G"})))
        .unwrap();
        assert!(!narrowed.allowed);
        assert_eq!(narrowed.scope, "operation:G");
        assert_eq!(narrowed.operations, ["G".to_owned()]);
        assert!(pool_sealing(&rec(json!({"nope": 1}))).is_none());
    }

    #[test]
    fn only_a_plain_operation_id_list_is_carried_to_the_secret() {
        assert_eq!(plain_operations(&["G".to_owned()]), vec!["G".to_owned()]);
        assert!(plain_operations(&["G".to_owned(), "ops-*".to_owned()]).is_empty());
        assert!(plain_operations(&[]).is_empty());
    }

    #[test]
    fn a_scope_is_global_or_an_operation_or_a_compartment() {
        for good in ["global", "operation:G", "compartment:x"] {
            assert!(valid_scope(good), "{good}");
        }
        for bad in ["nowhere:x", "", "operation:", "global:x", "operation:a\nb"] {
            assert!(!valid_scope(bad), "{bad:?}");
        }
    }
}
