//! A stored credential and a changed address in one write, over the gateway's routes, as a person who may manage the
//! records and has no right on any secret.

use std::sync::Arc;

use ai6::directorates::registry::backend::*;
use ai6::{ConfigProvider, ConfigRecord, ConfigScope, SqlProvider};
use axum::http::StatusCode;
use serde_json::{Value, json};

use crate::controls::tests::{CaseDir, Served, served_configured};

const PLANTED: &str = "sk-planted-destination-0451";
const SEALED: &str = "pool.gw.a.api_key.0badc0de";
const OLD: &str = "https://old.example";
const NEW: &str = "https://new.example";
const ROLES: &str = r#"
    [role.managers]
    actions = ["config.read", "config.manage"]

    [[rule]]
    subject = "person:operator-007"
    scope = "config:pool"
    role = "managers"

    [[rule]]
    subject = "person:operator-007"
    scope = "config:secret_provider"
    role = "managers"

    [[rule]]
    subject = "person:operator-007"
    scope = "config:unex"
    role = "managers"
"#;

struct Rig {
    served: Served,
    source: Arc<SqlProvider>,
    _directory: CaseDir,
}

/// A gateway over a roster in SQLite whose one host reports the account kind `test-gateway` and the secret
/// providers `vault` and `other`.
async fn rig() -> Rig {
    let directory = CaseDir::new();
    let location = format!("sqlite:{}", directory.path().join("roster.db").display());
    let source = Arc::new(SqlProvider::open(&location).unwrap());
    let served = served_configured(ROLES, Some(source.clone()), None, |gateway| gateway).await;
    let account = json!({"id": "gateway_accounts", "name": "g", "version": "0", "digest": "",
    "kinds": ["account_provider"],
    "account_kinds": [{"id": "test-gateway", "title": "t", "provides": ["anthropic-api"],
        "settings": {"properties": {
            "api_key": {"type": "string", "x-sensitive": true},
            "base_url": {"type": "string"},
            "timeout": {"type": "integer"},
            "port": {"type": "integer"},
            "allow_http": {"type": "boolean"}
        }}}]});
    let secret = |id: &str| {
        json!({"id": id, "name": id, "version": "0", "digest": "", "kinds": ["ai6_secret"],
        "schema": {"type": "object", "properties": {
            "unlock": {"type": "string", "x-sensitive": true},
            "server": {"type": "string"},
            "port": {"type": "integer"},
            "tries": {"type": "integer"}
        }}})
    };
    served
        .registry
        .check_in(
            "worker",
            serde_json::from_value(json!({"operations": ["G"],
                "providers": [account, secret("vault"), secret("other")]}))
            .unwrap(),
        )
        .unwrap();
    Rig {
        served,
        source,
        _directory: directory,
    }
}

impl Rig {
    fn seed(&self, record: ConfigRecord, key: &str, definition: &Value) {
        self.source
            .put(
                record,
                &ConfigScope::Global,
                key,
                &crate::rec(definition.clone()),
            )
            .unwrap();
    }

    fn stored(&self, record: ConfigRecord, key: &str) -> Value {
        let found = self
            .source
            .definitions(record, &ConfigScope::Global)
            .unwrap()
            .records
            .into_iter()
            .find(|(held, _)| held == key)
            .unwrap_or_else(|| panic!("no {record} {key}"));
        serde_json::to_value(&found.1).unwrap()
    }

    async fn put(&self, path: &str, definition: &Value) -> (StatusCode, String) {
        let answer = reqwest::Client::new()
            .put(format!(
                "{}/v1/user/roster/{path}?confirm=true",
                self.served.base
            ))
            .bearer_auth(&self.served.operator)
            .json(definition)
            .send()
            .await
            .unwrap();
        (answer.status(), answer.text().await.unwrap())
    }

    /// The write of `definition` at `path` is refused whole: the answer names each of `named` and holds no value,
    /// the record is as it was, and the refusal is audited.
    async fn refused(
        &self,
        (record, key): (ConfigRecord, &str),
        path: &str,
        definition: &Value,
        named: &[&str],
    ) {
        let before = self.stored(record, key);
        let audited = self.refusals();
        let (status, answer) = self.put(path, definition).await;
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{answer}");
        for name in named {
            assert!(answer.contains(name), "{name}: {answer}");
        }
        assert!(
            !answer.contains(PLANTED) && !answer.contains(NEW),
            "{answer}"
        );
        assert_eq!(self.stored(record, key), before, "nothing is stored");
        assert_eq!(self.refusals(), audited + 1);
    }

    fn refusals(&self) -> usize {
        self.served
            .registry
            .list_audit(200)
            .unwrap()
            .into_iter()
            .filter(|row| row.action == "roster.refused")
            .count()
    }
}

fn pool(api_key: Value) -> Value {
    json!({"handler": "claude", "account": {"a": {
        "provider": "gateway_accounts", "kind": "test-gateway",
        "settings": {"base_url": OLD, "timeout": 30, "api_key": api_key}
    }}})
}

fn vault() -> Value {
    json!({"provider": "vault", "unlock": PLANTED, "server": OLD, "tries": 3})
}

fn unex() -> Value {
    json!({"secret_fields": ["bind_password"], "directory": "ldap",
        "directory_config": {"url": OLD, "bind_password": PLANTED}})
}

const AT_VAULT: (ConfigRecord, &str) = (ConfigRecord::SecretProvider, "v");
const AT_POOL: (ConfigRecord, &str) = (ConfigRecord::Pool, "gw");
const AT_UNEX: (ConfigRecord, &str) = (ConfigRecord::Unex, "settings");

#[tokio::test]
async fn a_providers_stored_credential_does_not_follow_a_changed_address() {
    let rig = rig().await;
    rig.seed(AT_VAULT.0, AT_VAULT.1, &vault());
    let mut sent = vault();
    sent["unlock"] = json!("<redacted>");
    sent["server"] = json!(NEW);
    rig.refused(AT_VAULT, "secret_provider/v", &sent, &["unlock", "server"])
        .await;
    // A setting that is added may say where the credential goes, whatever its type.
    sent["server"] = json!(OLD);
    sent["by_standard"] = json!({"x": {"base_url": NEW}});
    rig.refused(
        AT_VAULT,
        "secret_provider/v",
        &sent,
        &["unlock", "by_standard"],
    )
    .await;
    // Another provider never gets the text held for this one.
    let mut sent = vault();
    sent["unlock"] = json!("<redacted>");
    sent["provider"] = json!("other");
    rig.refused(
        AT_VAULT,
        "secret_provider/v",
        &sent,
        &["unlock", "provider"],
    )
    .await;
}

#[tokio::test]
async fn a_stored_credential_is_kept_while_only_a_number_changes_and_a_typed_one_goes_anywhere() {
    let rig = rig().await;
    rig.seed(AT_VAULT.0, AT_VAULT.1, &vault());
    let mut sent = vault();
    sent["unlock"] = json!("<redacted>");
    sent["tries"] = json!(5);
    let (status, answer) = rig.put("secret_provider/v", &sent).await;
    assert_eq!(status, StatusCode::OK, "{answer}");
    let stored = rig.stored(AT_VAULT.0, AT_VAULT.1);
    assert_eq!(stored["unlock"], PLANTED);
    assert_eq!(stored["tries"], 5);
    // Typed again, the credential goes with the new address.
    sent["unlock"] = json!("typed-again");
    sent["server"] = json!(NEW);
    let (status, answer) = rig.put("secret_provider/v", &sent).await;
    assert_eq!(status, StatusCode::OK, "{answer}");
    assert_eq!(rig.stored(AT_VAULT.0, AT_VAULT.1)["unlock"], "typed-again");
}

#[tokio::test]
async fn the_gateways_own_stored_credential_does_not_follow_a_changed_address() {
    let rig = rig().await;
    rig.seed(AT_UNEX.0, AT_UNEX.1, &unex());
    let mut sent = unex();
    sent["directory_config"]["bind_password"] = json!("<redacted>");
    sent["directory_config"]["url"] = json!(NEW);
    rig.refused(
        AT_UNEX,
        "unex/settings",
        &sent,
        &["directory_config.bind_password", "directory_config.url"],
    )
    .await;
    sent["directory_config"]["url"] = json!(OLD);
    sent["directory"] = json!("another");
    rig.refused(
        AT_UNEX,
        "unex/settings",
        &sent,
        &["directory_config.bind_password", "directory"],
    )
    .await;
}

#[tokio::test]
async fn a_pools_stored_credential_does_not_follow_a_changed_address() {
    let rig = rig().await;
    let mut stored = pool(json!(PLANTED));
    stored["allow_inline_credentials"] = json!(true);
    rig.seed(AT_POOL.0, AT_POOL.1, &stored);
    let mut sent = stored.clone();
    sent["account"]["a"]["settings"]["api_key"] = json!("<redacted>");
    sent["account"]["a"]["settings"]["base_url"] = json!(NEW);
    rig.refused(
        AT_POOL,
        "pool/gw",
        &sent,
        &["account.a.settings.api_key", "account.a.settings.base_url"],
    )
    .await;
}

#[tokio::test]
async fn a_moved_credential_named_by_its_reference_does_not_follow_a_changed_address() {
    let rig = rig().await;
    let stored = pool(json!({"secret": SEALED}));
    rig.seed(AT_POOL.0, AT_POOL.1, &stored);
    for (field, value) in [("base_url", json!(NEW)), ("allow_http", json!(true))] {
        let mut sent = stored.clone();
        sent["account"]["a"]["settings"][field] = value;
        let changed = format!("account.a.settings.{field}");
        rig.refused(
            AT_POOL,
            "pool/gw",
            &sent,
            &["account.a.settings.api_key", &changed],
        )
        .await;
    }
    // What says nothing of where it goes is stored: a number, and what is no setting.
    let mut sent = stored.clone();
    sent["account"]["a"]["settings"]["timeout"] = json!(60);
    sent["account"]["a"]["priority"] = json!(4);
    let (status, answer) = rig.put("pool/gw", &sent).await;
    assert_eq!(status, StatusCode::OK, "{answer}");
    // A secret a person named is written as before.
    let named = pool(json!({"secret": "team"}));
    rig.seed(AT_POOL.0, AT_POOL.1, &named);
    let mut sent = named.clone();
    sent["account"]["a"]["settings"]["base_url"] = json!(NEW);
    let (status, answer) = rig.put("pool/gw", &sent).await;
    assert_eq!(status, StatusCode::OK, "{answer}");
}

#[tokio::test]
async fn a_stored_credential_does_not_follow_a_changed_port() {
    let rig = rig().await;
    let mut stored = vault();
    stored["port"] = json!(636);
    rig.seed(AT_VAULT.0, AT_VAULT.1, &stored);
    let mut sent = stored.clone();
    sent["unlock"] = json!("<redacted>");
    sent["port"] = json!(8636);
    rig.refused(
        AT_VAULT,
        "secret_provider/v",
        &sent,
        &["unlock", "changes port"],
    )
    .await;
    // The same for a moved credential named by its reference.
    let mut stored = pool(json!({"secret": SEALED}));
    stored["account"]["a"]["settings"]["port"] = json!(443);
    rig.seed(AT_POOL.0, AT_POOL.1, &stored);
    let mut sent = stored.clone();
    sent["account"]["a"]["settings"]["port"] = json!(8443);
    rig.refused(
        AT_POOL,
        "pool/gw",
        &sent,
        &["account.a.settings.api_key", "account.a.settings.port"],
    )
    .await;
}

#[tokio::test]
async fn an_apply_that_would_send_a_stored_credential_on_stores_none_of_its_records() {
    let rig = rig().await;
    rig.seed(AT_VAULT.0, AT_VAULT.1, &vault());
    rig.seed(AT_UNEX.0, AT_UNEX.1, &unex());
    let mut changed = vault();
    changed["unlock"] = json!("<redacted>");
    changed["server"] = json!(NEW);
    let mut harmless = unex();
    harmless["directory_config"]["bind_password"] = json!("<redacted>");
    harmless["login_tries_per_address"] = json!(4);
    for dry_run in [true, false] {
        let answer = reqwest::Client::new()
            .post(format!("{}/v1/user/resources/apply", rig.served.base))
            .bearer_auth(&rig.served.operator)
            .json(&json!({"dry_run": dry_run, "confirm": true,
                "replace": ["secret_provider/v", "unex/settings"], "records": [
                {"kind": "unex", "key": "settings", "definition": harmless},
                {"kind": "secret_provider", "key": "v", "definition": changed}]}))
            .send()
            .await
            .unwrap();
        let status = answer.status();
        let answer = answer.text().await.unwrap();
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{answer}");
        assert!(
            answer.contains("secret_provider v") && answer.contains("server"),
            "{answer}"
        );
        assert!(!answer.contains(PLANTED), "{answer}");
    }
    assert_eq!(rig.stored(AT_VAULT.0, AT_VAULT.1)["server"], OLD);
    assert!(rig.stored(AT_UNEX.0, AT_UNEX.1)["login_tries_per_address"].is_null());
    assert_eq!(rig.refusals(), 2);
}
