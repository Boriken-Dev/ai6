//! The credentials a pool record holds written in its accounts' settings, and the rewrite that
//! names a Registry secret in their place.
//!
//! The gateway moves each such value into a `registry` secret when it takes the write
//! (`universal-exports`' `inline_seal`); these are its plain pieces: which settings are credentials,
//! the name the moved value is given, the `{ secret = ... }` rewrite, and the `[secret.<name>]`
//! record that reads the value back.

use std::fmt;

use guatiao::{Map, TryAsMut, TryAsRef, Value};
use zeroize::Zeroizing;

use crate::directorates::m::config::StoredRecord;
use crate::directorates::m::provider_secrets::REDACTED;
use crate::providers::Reports;

/// The length a secret's name may have.
const NAME_BYTES: usize = 64;

/// The hex digits that end a moved value's name.
const SUFFIX_DIGITS: usize = 8;

/// A credential written in an account's settings.
pub struct InlineCredential {
    /// The account, by its key in the pool record.
    pub account: String,
    /// The setting that holds the credential.
    pub key: String,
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
/// account then setting order.
///
/// A setting is a credential when its kind's schema, as `reports` give it, marks it `x-sensitive`
/// (an old `anthropic-auth-token` account's is `auth_token`). Skipped: a value that is a reference
/// (`{ secret = ... }`), the placeholder a read shows ([`REDACTED`]), an account of one of the
/// harness's own kinds, and an account whose credentials are the provider's sign-in, which refuses
/// a value written in the record and is never moved.
///
/// # Errors
///
/// A message naming the account, its kind and provider, never a value, for an account of a kind no
/// host reports that holds a text: which of its settings is a credential cannot be told, and
/// sealing every text would seal an address too.
pub fn inline_credentials(
    definition: &StoredRecord,
    reports: &Reports,
) -> Result<Vec<InlineCredential>, String> {
    let mut found = Vec::new();
    for (name, account) in accounts(definition) {
        let kind = text_of(account, "kind").unwrap_or_default();
        let provider = text_of(account, "provider");
        if super::AccountKind::parse(kind).is_some()
            || text_of(account, "credentials") == Some("sign-in")
        {
            continue;
        }
        let Some(settings) = account
            .get("settings")
            .and_then(TryAsRef::<Map>::try_as_ref)
        else {
            continue;
        };
        let texts = || {
            settings.iter().filter_map(|entry| {
                let text = TryAsRef::<str>::try_as_ref(entry.value())?;
                (text != REDACTED).then_some((entry.key(), text))
            })
        };
        let keys: Vec<String> = match super::legacy_credential_keys(provider, kind) {
            Some(keys) => keys.iter().map(|key| (*key).to_owned()).collect(),
            None => match crate::providers::account_kind_schema(provider, kind, reports) {
                Some(schema) => crate::providers::credential_keys(&schema),
                None => {
                    if texts().next().is_some() {
                        return Err(format!(
                            "account {name:?}: no Station reports kind {kind:?} of provider {:?}, so its credentials cannot be told from its settings to seal them: name a secret as {{ secret = \"<name>\" }}",
                            super::provider_for(provider, kind).unwrap_or_default()
                        ));
                    }
                    continue;
                }
            },
        };
        for (key, text) in texts() {
            if keys.iter().any(|credential| credential == key) {
                found.push(InlineCredential {
                    account: name.to_owned(),
                    key: key.to_owned(),
                    value: Zeroizing::new(text.to_owned()),
                });
            }
        }
    }
    Ok(found)
}

/// A fresh name for the Registry secret that holds the value of `key` of `account` of `pool`:
/// `pool.<pool>.<account>.<key>.<8 lowercase hex>`, the hex from a new UUID. Two writes of one
/// account never share a name, so neither overwrites the other's value. A character a secret's
/// name does not take becomes `_`, and a name over 64 bytes is cut short before the hex.
pub fn sealed_name(pool: &str, account: &str, key: &str) -> String {
    let hex = uuid::Uuid::new_v4().simple().to_string();
    let mut stem: String = format!("pool.{pool}.{account}.{key}")
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || matches!(c, '_' | '.' | '-') {
                c
            } else {
                '_'
            }
        })
        .collect();
    stem.truncate(NAME_BYTES - SUFFIX_DIGITS - 1);
    format!("{stem}.{}", &hex[..SUFFIX_DIGITS])
}

/// `definition` with `key` of `account` set to `{ secret = "<secret>" }`. Nothing when the
/// account has no `settings` table.
pub fn rewrite(definition: &mut StoredRecord, account: &str, key: &str, secret: &str) {
    let Some(settings) = TryAsMut::<Map>::try_as_mut(definition.value_mut())
        .and_then(|record| record.get_mut("account"))
        .and_then(TryAsMut::<Map>::try_as_mut)
        .and_then(|accounts| accounts.get_mut(account))
        .and_then(TryAsMut::<Map>::try_as_mut)
        .and_then(|account| account.get_mut("settings"))
        .and_then(TryAsMut::<Map>::try_as_mut)
    else {
        return;
    };
    let mut reference = Map::new();
    reference.set("secret", secret);
    settings.set(key, Value::from(reference));
}

/// The `[secret.<name>]` record that reads the value the Registry holds as `name`, sealed under
/// the key of `scope`; `operations` are the Operations whose Runs may be leased it (omitted when
/// there are none).
pub fn secret_record(name: &str, scope: &str, operations: &[String]) -> StoredRecord {
    let mut record = StoredRecord::new()
        .with(
            "provider",
            crate::directorates::q::secret_kind::REGISTRY_PROVIDER,
        )
        .with("key", name)
        .with("scope", scope);
    if !operations.is_empty() {
        let mut listed = guatiao::List::new();
        for operation in operations {
            listed.push(operation.as_str());
        }
        record.insert("operations", Value::from(listed));
    }
    record
}

/// Whether `name` has the shape [`sealed_name`] gives under `prefix`: the prefix, then a stem,
/// then `.` and the hex.
fn moved_under(name: &str, prefix: &str) -> bool {
    name.strip_prefix(prefix).is_some_and(|rest| {
        rest.rsplit_once('.').is_some_and(|(stem, hex)| {
            !stem.is_empty()
                && hex.len() == SUFFIX_DIGITS
                && hex.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
        })
    })
}

/// The secrets the pool record `definition` of `pool` names under the names [`sealed_name`] gives
/// its accounts, as `(account, secret)`: the moved values a later write replaces, for clean-up.
/// A secret a person named is not one of them.
pub fn moved_secrets(definition: &StoredRecord, pool: &str) -> Vec<(String, String)> {
    let mut found = Vec::new();
    for (account, body) in accounts(definition) {
        let prefix = format!("pool.{pool}.{account}.");
        let Some(settings) = body.get("settings").and_then(TryAsRef::<Map>::try_as_ref) else {
            continue;
        };
        for entry in settings.iter() {
            let Some(reference) = TryAsRef::<Map>::try_as_ref(entry.value()) else {
                continue;
            };
            if reference.len() != 1 {
                continue;
            }
            if let Some(secret) = text_of(reference, "secret")
                && moved_under(secret, &prefix)
            {
                found.push((account.to_owned(), secret.to_owned()));
            }
        }
    }
    found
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
    fn an_account_that_signs_in_or_is_the_harness_s_own_is_never_moved() {
        let reports = reports();
        let signs_in = rec(json!({"handler": "claude", "account": {"gw": {
            "provider": "gateway_accounts", "kind": "test-gateway",
            "credentials": "sign-in", "settings": {"api_key": PLANTED}}}}));
        assert!(inline_credentials(&signs_in, &reports).unwrap().is_empty());
        let own =
            rec(json!({"handler": "claude", "account": {"a": {"kind": "claude-oauth-token"}}}));
        assert!(inline_credentials(&own, &reports).unwrap().is_empty());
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
            "provider": "elsewhere_accounts", "kind": "mystery", "settings": {"count": 3}}}}));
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
    }

    #[test]
    fn a_rewritten_setting_is_a_reference_and_no_credential_is_left() {
        let mut record = pool(json!({"base_url": "http://gateway.example", "api_key": PLANTED}));
        let name = sealed_name("p", "gw", "api_key");
        rewrite(&mut record, "gw", "api_key", &name);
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
    fn a_moved_name_is_fresh_valid_and_found_again_under_its_account() {
        let (one, two) = (
            sealed_name("p", "gw", "api_key"),
            sealed_name("p", "gw", "api_key"),
        );
        assert_ne!(one, two, "two writes never share a name");
        assert!(one.starts_with("pool.p.gw.api_key."), "{one}");
        let long = sealed_name(&"p".repeat(40), "an account with spaces", "api_key");
        assert!(long.len() <= 64, "{long}");
        assert!(
            long.bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'.' | b'-')),
            "{long}"
        );
        let mut record = pool(json!({"api_key": PLANTED, "base_url": {"secret": "named-by-hand"}}));
        rewrite(&mut record, "gw", "api_key", &one);
        assert_eq!(
            moved_secrets(&record, "p"),
            vec![("gw".to_owned(), one)],
            "a secret a person named is not a moved one"
        );
        assert!(moved_secrets(&record, "other").is_empty());
    }

    #[test]
    fn the_secret_record_reads_back_as_a_registry_secret_in_its_scope() {
        let record = secret_record(
            "pool.p.gw.api_key.0badc0de",
            "operation:G",
            &["G".to_owned()],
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
        let open = secret_record("n", "global", &[]);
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
