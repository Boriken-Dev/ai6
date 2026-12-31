//! A stored credential and a changed address in one write, over the gateway's routes, as a person who may manage the
//! records and has no right on any secret.

use std::sync::Arc;

use ai6::directorates::q::sealing::{Marks, Recipient, Scope, SealingKey, Trust, Vault};
use ai6::directorates::registry::backend::*;
use ai6::directorates::registry::sealed::StationSealingKey;
use ai6::directorates::registry::store::FileRegistry;
use ai6::{ConfigProvider, ConfigRecord, ConfigScope, SqlProvider};
use axum::http::StatusCode;
use serde_json::{Value, json};

use crate::controls::tests::{CaseDir, Served, served_configured};

const PLANTED: &str = "sk-planted-destination-0451";
const SEALED: &str = "pool.gw.a.api_key.0badc0de";
const OLD: &str = "https://old.example";
const NEW: &str = "https://new.example";
pub(crate) const ROLES: &str = r#"
    [role.managers]
    actions = ["config.read", "config.manage", "roster.read", "roster.manage"]

    [[rule]]
    subject = "person:operator-007"
    scope = "config:roster"
    role = "managers"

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

    [[rule]]
    subject = "person:operator-007"
    scope = "config:operation"
    role = "managers"

    [[rule]]
    subject = "person:operator-007"
    scope = "config:agent"
    role = "managers"
"#;

pub(crate) struct Rig {
    pub(crate) served: Served,
    pub(crate) source: Arc<SqlProvider>,
    pub(crate) gateway: crate::Gateway,
    /// The Station `a`, which holds the `global` scope key; none in a rig nobody can seal in.
    station: Option<Vault>,
    _directory: CaseDir,
}

/// A gateway over a roster in SQLite whose one host reports the account kind `test-gateway` and the secret
/// providers `vault` and `other`.
async fn rig() -> Rig {
    rig_as(ROLES).await
}

/// [`rig`] with `roles` for its people.
pub(crate) async fn rig_as(roles: &str) -> Rig {
    rig_over(roles, None, false).await
}

/// The right to the secrets' records and values, which a write that types a credential needs.
pub(crate) const SECRET_RIGHTS: &str = r#"
    [[rule]]
    subject = "person:operator-007"
    scope = "config:secret"
    role = "managers"

    [[rule]]
    subject = "person:operator-007"
    scope = "config:secrets"
    role = "managers"
"#;

/// [`rig`] where the operator has the right to the secrets and Station `a` can seal one.
pub(crate) async fn sealing_rig() -> Rig {
    rig_over(&format!("{ROLES}{SECRET_RIGHTS}"), None, true).await
}

/// When the Station of [`sealing_rig`] made its key and answers, in Unix seconds.
const SEALED_AT: f64 = 1_790_000_000.0;

/// [`rig`] with `roles` for its people, over the roster at `location` (a SQLite file of its own when none), with a
/// Station that seals when `seals`.
pub(crate) async fn rig_over(roles: &str, location: Option<&str>, seals: bool) -> Rig {
    let directory = CaseDir::new();
    let location = location.map_or_else(
        || format!("sqlite:{}", directory.path().join("roster.db").display()),
        str::to_owned,
    );
    let source = Arc::new(SqlProvider::open(&location).unwrap());
    let mut kept = None;
    let served = served_configured(roles, Some(source.clone()), None, |gateway| {
        let gateway = if seals {
            gateway.secret_trust(Trust::unsigned())
        } else {
            gateway
        };
        kept = Some(gateway.clone());
        gateway
    })
    .await;
    let station = seals.then(|| {
        let registry: Arc<dyn RegistryBackend> =
            Arc::new(FileRegistry::open(served.directory.path()));
        let key = Arc::new(SealingKey::generate());
        registry
            .publish_sealing_key(&StationSealingKey::new("a", key.public_key().to_text()))
            .unwrap();
        let station = Vault::builder(registry, "a", key)
            .trust(Trust::unsigned())
            .marks(Arc::new(Marks::in_memory()))
            .build();
        station
            .put_scope_key(&Scope::global(), &[Recipient::named("a")], SEALED_AT)
            .unwrap();
        station
    });
    let account = json!({"id": "gateway_accounts", "name": "g", "version": "0", "digest": "",
    "kinds": ["account_provider"],
    "account_kinds": [{"id": "test-gateway", "title": "t", "provides": ["anthropic-api"],
        "settings": {"properties": {
            "api_key": {"type": "string", "x-sensitive": true},
            "session_token": {"type": "string", "x-sensitive": true},
            "base_url": {"type": "string"},
            "timeout": {"type": "integer"},
            "port": {"type": "integer"},
            "allow_http": {"type": "boolean"},
            "lost": {"$ref": "#/$defs/Nowhere"}
        }}}]});
    let secret = |id: &str| {
        json!({"id": id, "name": id, "version": "0", "digest": "", "kinds": ["guacara_secrets"],
        "schema": {"type": "object", "properties": {
            "unlock": {"type": "string", "x-sensitive": true},
            "second": {"type": "string", "x-sensitive": true},
            "tokens": {"type": "array", "items": {"type": "string", "x-sensitive": true}},
            "server": {"type": "string"},
            "port": {"type": "integer"},
            "tries": {"type": "integer"},
            "lost": {"$ref": "#/$defs/Nowhere"}
        }}})
    };
    // A provider that asks another machine: only the uses of its settings say so, not their names.
    let far = json!({"id": "far", "name": "far", "version": "0", "digest": "", "kinds": ["guacara_secrets"],
        "schema": {"type": "object", "properties": {
            "place": {"type": "string", "x-guacara-use": "machine_address"},
            "id": {"type": "string", "x-guacara-use": "machine_id"},
            "own": {"type": "string", "x-guacara-use": "machine_identity"},
            "tries": {"type": "integer"},
            "eager": {"type": "boolean"}
    }}});
    // A safe house and a handler made for these tests: no provider of this repository marks a secret in an
    // Operation's or an Agent's settings.
    let marked = |id: &str, kind: &str, section: &str| {
        json!({"id": id, "name": id, "version": "0", "digest": "", "kinds": [kind],
        "schema": {"type": "object", "properties": {
            "token": {"type": "string", "x-sensitive": true, "x-section": section},
            "opener": {"type": "string", "x-sensitive": true, "x-section": section},
            "password_note": {"type": "string", "x-section": section},
            "remote": {"type": "string", "x-section": section},
            "lost": {"$ref": "#/$defs/Nowhere", "x-section": section}
        }}})
    };
    // Its schema says which setting names a variable and which say where the variable's value goes.
    let forge = json!({"id": "forge", "name": "forge", "version": "0", "digest": "",
    "kinds": ["ai6_source"], "schema": {"type": "object", "properties": {
        "repo": {"type": "string", "x-section": "operation"},
        "key_variable": {"type": "string", "x-secret-name": true, "default": "FORGE_KEY",
            "x-section": "operation"},
        "address": {"type": "string", "x-destination": true, "default": "https://forge.example",
            "x-section": "operation"},
        "page": {"type": "integer", "default": 50, "x-section": "operation"}
    }}});
    // It says as much of where its settings go, and of one setting nothing.
    let sender = json!({"id": "sender", "name": "sender", "version": "0", "digest": "",
    "kinds": ["ai6_source"], "schema": {"type": "object", "properties": {
        "address": {"type": "string", "x-destination": true, "default": "https://forge.example",
            "x-section": "operation"},
        "folder": {"type": "string", "x-section": "operation"},
        "lost": {"$ref": "#/$defs/Nowhere", "x-section": "operation"}
    }}});
    // A handler as `acp` is: its environment is an open table, whose keys no schema declares.
    let acp = json!({"id": "acp", "name": "acp", "version": "0", "digest": "",
        "kinds": ["ai6_agent_handler"], "schema": {"type": "object", "properties": {
            "command": {"type": "string", "x-section": "agent"},
            "token_file": {"type": "string", "x-section": "agent"},
            "env": {"type": "object", "additionalProperties": {"type": "string"}, "x-section": "agent"}
    }}});
    let handler = json!({"id": "claude", "name": "claude", "version": "0", "digest": "",
        "kinds": ["ai6_agent_handler"], "schema": {"type": "object", "properties": {}}});
    served
        .registry
        .check_in(
            "worker",
            serde_json::from_value(json!({"operations": ["G"],
                "providers": [account, secret("vault"), secret("other"), far, handler,
                    marked("vaulted", "ai6_safehouse", "operation"),
                    marked("tracker", "ai6_source", "operation"),
                    sender,
                    marked("link", "host_exec", "theater"),
                    marked("gate", "bohio_source", "theater"),
                    forge, acp,
                    marked("marked", "ai6_agent_handler", "agent")]}))
            .unwrap(),
        )
        .unwrap();
    Rig {
        served,
        source,
        gateway: kept.unwrap(),
        station,
        _directory: directory,
    }
}

impl Rig {
    pub(crate) fn seed(&self, record: ConfigRecord, key: &str, definition: &Value) {
        self.source
            .put(
                record,
                &ConfigScope::Global,
                key,
                &crate::rec(definition.clone()),
            )
            .unwrap();
    }

    /// The value of the secret `reference` names, once the Station has done what waits for it.
    pub(crate) fn sealed(&self, reference: &Value) -> String {
        let station = self.station.as_ref().unwrap();
        station.serve_requests(SEALED_AT).unwrap();
        let name = reference["secret"]
            .as_str()
            .unwrap_or_else(|| panic!("no reference: {reference}"));
        let read = station.read_value_in(name, Some(&Scope::global())).unwrap();
        read.value.as_str().to_owned()
    }

    pub(crate) fn stored(&self, record: ConfigRecord, key: &str) -> Value {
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

    pub(crate) async fn put(&self, path: &str, definition: &Value) -> (StatusCode, String) {
        self.put_as(&self.served.operator, path, definition).await
    }

    pub(crate) async fn put_as(
        &self,
        token: &str,
        path: &str,
        definition: &Value,
    ) -> (StatusCode, String) {
        let joined = if path.contains('?') { '&' } else { '?' };
        let answer = reqwest::Client::new()
            .put(format!(
                "{}/v1/user/roster/{path}{joined}confirm=true",
                self.served.base
            ))
            .bearer_auth(token)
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

    pub(crate) fn refusals(&self) -> usize {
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
    let mut stored = unex();
    stored["directory_config"]["tries"] = json!(3);
    rig.seed(AT_UNEX.0, AT_UNEX.1, &stored);
    let mut sent = stored;
    sent["directory_config"]["bind_password"] = json!("<redacted>");
    sent["directory_config"]["tries"] = json!(5);
    let (status, answer) = rig.put("unex/settings", &sent).await;
    assert_eq!(status, StatusCode::OK, "{answer}");
    let stored = rig.stored(AT_UNEX.0, AT_UNEX.1);
    assert_eq!(stored["directory_config"]["bind_password"], PLANTED);
    assert_eq!(stored["directory_config"]["tries"], 5);
    // Typed again, the credential goes with the new address.
    sent["directory_config"]["bind_password"] = json!("typed-again");
    sent["directory_config"]["url"] = json!(NEW);
    let (status, answer) = rig.put("unex/settings", &sent).await;
    assert_eq!(status, StatusCode::OK, "{answer}");
    let stored = rig.stored(AT_UNEX.0, AT_UNEX.1);
    assert_eq!(stored["directory_config"]["bind_password"], "typed-again");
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
    // A secret a person named goes elsewhere only with the right to it.
    let named = pool(json!({"secret": "team"}));
    rig.seed(AT_POOL.0, AT_POOL.1, &named);
    let mut sent = named.clone();
    sent["account"]["a"]["settings"]["base_url"] = json!(NEW);
    let (status, answer) = rig.put("pool/gw", &sent).await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{answer}");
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

const SECOND: &str = "sk-planted-second-0452";

/// What a write was answered with, and the audit rows it left.
#[derive(Debug, PartialEq)]
struct Answered {
    status: StatusCode,
    body: Value,
    audited: Vec<(String, String, String)>,
}

impl Rig {
    async fn answered(&self, request: reqwest::RequestBuilder) -> Answered {
        let answer = request
            .bearer_auth(&self.served.operator)
            .send()
            .await
            .unwrap();
        let status = answer.status();
        // An error that is not a refusal answers in plain text.
        let text = answer.text().await.unwrap();
        let body = serde_json::from_str(&text).unwrap_or(Value::String(text));
        let mut audited: Vec<_> = self
            .served
            .registry
            .list_audit(200)
            .unwrap()
            .into_iter()
            .map(|row| (row.action, row.resource.unwrap_or_default(), row.target))
            .collect();
        audited.sort();
        Answered {
            status,
            body,
            audited,
        }
    }
}

/// `definition` written over `stored` at `path`, on a gateway of its own.
async fn written(
    at: (ConfigRecord, &str),
    stored: &Value,
    path: &str,
    definition: &Value,
) -> (Answered, Value) {
    let rig = rig().await;
    rig.seed(at.0, at.1, stored);
    let request = reqwest::Client::new()
        .put(format!(
            "{}/v1/user/roster/{path}?confirm=true",
            rig.served.base
        ))
        .json(definition);
    let answered = rig.answered(request).await;
    (answered, rig.stored(at.0, at.1))
}

/// The one record `definition` of `kind` applied over `stored`, on a gateway of its own.
async fn applied(
    at: (ConfigRecord, &str),
    stored: &Value,
    kind: &str,
    definition: &Value,
    dry_run: bool,
) -> Answered {
    let rig = rig().await;
    rig.seed(at.0, at.1, stored);
    rig.apply(kind, at.1, definition, dry_run).await
}

impl Rig {
    async fn apply(&self, kind: &str, key: &str, definition: &Value, dry_run: bool) -> Answered {
        let request = reqwest::Client::new()
            .post(format!("{}/v1/user/resources/apply", self.served.base))
            .json(&json!({"dry_run": dry_run, "confirm": true,
                "records": [{"kind": kind, "key": key, "definition": definition}]}));
        self.answered(request).await
    }
}

fn vault_of_two() -> Value {
    json!({"provider": "vault", "unlock": PLANTED, "second": SECOND, "server": OLD,
        "tokens": ["token-one", SECOND, "token-three"]})
}

/// `vault_of_two` read and written back with `second` typed.
fn typing_second(typed: &str) -> Value {
    let mut sent = vault_of_two();
    sent["unlock"] = json!("<redacted>");
    sent["second"] = json!(typed);
    sent["tokens"] = json!(["<redacted>", typed, "token-new"]);
    sent
}

fn unex_of_two() -> Value {
    json!({"secret_fields": ["bind_password", "client_secret"], "directory": "ldap",
        "directory_config": {"url": OLD, "bind_password": PLANTED, "client_secret": SECOND}})
}

fn pool_of_two() -> Value {
    let mut stored = pool(json!(PLANTED));
    stored["allow_inline_credentials"] = json!(true);
    stored["account"]["a"]["settings"]["session_token"] = json!(SECOND);
    stored
}

#[tokio::test]
async fn a_typed_credential_beside_a_kept_one_is_answered_alike_whatever_it_is() {
    let mut pool_sent = [pool_of_two(), pool_of_two()];
    let mut unex_sent = [unex_of_two(), unex_of_two()];
    for (at, typed) in [SECOND, "a-guess"].into_iter().enumerate() {
        pool_sent[at]["account"]["a"]["settings"]["api_key"] = json!("<redacted>");
        pool_sent[at]["account"]["a"]["settings"]["session_token"] = json!(typed);
        unex_sent[at]["directory_config"]["bind_password"] = json!("<redacted>");
        unex_sent[at]["directory_config"]["client_secret"] = json!(typed);
    }
    let cases = [
        // A typed credential of a secret provider or a pool is moved into a secret, which takes a right on secrets:
        // refused either way.
        (
            AT_VAULT,
            "secret_provider/v",
            vault_of_two(),
            [typing_second(SECOND), typing_second("a-guess")],
            StatusCode::FORBIDDEN,
        ),
        (
            AT_POOL,
            "pool/gw",
            pool_of_two(),
            pool_sent,
            StatusCode::FORBIDDEN,
        ),
        (
            AT_UNEX,
            "unex/settings",
            unex_of_two(),
            unex_sent,
            StatusCode::OK,
        ),
    ];
    for (at, path, stored, [right, wrong], status) in cases {
        let (answered, kept) = written(at, &stored, path, &right).await;
        assert_eq!(answered.status, status, "{path}: {answered:?}");
        assert_eq!(kept, stored, "{path}");
        let (other, _) = written(at, &stored, path, &wrong).await;
        assert_eq!(answered, other, "{path}");
    }
}

#[tokio::test]
async fn a_changed_address_beside_a_typed_credential_is_refused_and_does_not_name_it() {
    let mut answers = Vec::new();
    for typed in [SECOND, "a-guess"] {
        let mut sent = typing_second(typed);
        sent["server"] = json!(NEW);
        let (answered, kept) = written(AT_VAULT, &vault_of_two(), "secret_provider/v", &sent).await;
        assert_eq!(answered.status, StatusCode::UNPROCESSABLE_ENTITY);
        let refused = answered.body["refused"].as_str().unwrap();
        assert!(refused.contains("changes server,"), "{refused}");
        assert_eq!(kept, vault_of_two());
        answers.push(answered);
    }
    assert_eq!(answers[0], answers[1]);
}

/// Of a provider no host reports, and of a name `secret_fields` holds that says nothing of a credential, nothing
/// tells a credential from an address: what is typed there counts as a change, the same as stored or not.
#[tokio::test]
async fn a_held_setting_that_may_be_an_address_counts_as_changed_when_typed() {
    let stored = json!({"provider": "nowhere", "password": PLANTED, "unlock": SECOND});
    let listed = json!({"secret_fields": ["bind_password", "url"], "directory": "ldap",
        "directory_config": {"url": OLD, "bind_password": PLANTED}});
    let mut elsewhere = [Vec::new(), Vec::new()];
    for typed in [SECOND, "a-guess"] {
        let sent = json!({"provider": "nowhere", "password": "<redacted>", "unlock": typed});
        let (answered, kept) = written(AT_VAULT, &stored, "secret_provider/v", &sent).await;
        assert_eq!(answered.status, StatusCode::UNPROCESSABLE_ENTITY);
        assert_eq!(kept, stored);
        elsewhere[0].push(answered);
    }
    for typed in [OLD, NEW] {
        let mut sent = listed.clone();
        sent["directory_config"]["bind_password"] = json!("<redacted>");
        sent["directory_config"]["url"] = json!(typed);
        let (answered, kept) = written(AT_UNEX, &listed, "unex/settings", &sent).await;
        assert_eq!(answered.status, StatusCode::UNPROCESSABLE_ENTITY);
        let refused = answered.body["refused"].as_str().unwrap();
        assert!(refused.contains("directory_config.url"), "{refused}");
        assert_eq!(kept, listed);
        elsewhere[1].push(answered);
    }
    for answers in elsewhere {
        assert_eq!(answers[0], answers[1]);
    }
}

#[tokio::test]
async fn an_apply_and_its_dry_run_answer_alike_whatever_a_typed_credential_is() {
    let mut unlisting = [unex_of_two(), unex_of_two()];
    let mut listed = [unex_of_two(), unex_of_two()];
    for (at, typed) in [SECOND, "a-guess"].into_iter().enumerate() {
        for sent in [&mut unlisting[at], &mut listed[at]] {
            sent["directory_config"]["bind_password"] = json!("<redacted>");
            sent["directory_config"]["client_secret"] = json!(typed);
        }
        // The write that takes a name off the list still types what a read held back.
        unlisting[at]["secret_fields"] = json!(["bind_password"]);
    }
    let cases = [
        (AT_UNEX, "unex", unex_of_two(), listed),
        (AT_UNEX, "unex", unex_of_two(), unlisting),
    ];
    for (at, kind, stored, [right, wrong]) in cases {
        let answered = applied(at, &stored, kind, &right, true).await;
        assert_eq!(answered.status, StatusCode::OK, "{kind}: {answered:?}");
        assert_eq!(answered.body["records"][0]["change"], "changed", "{kind}");
        assert_eq!(answered.body["records"][0]["revision"], "", "{kind}");
        assert_eq!(answered, applied(at, &stored, kind, &wrong, true).await);

        let mut real = applied(at, &stored, kind, &right, false).await;
        let mut other = applied(at, &stored, kind, &wrong, false).await;
        assert_eq!(real.body["applied"], true, "{kind}: {real:?}");
        // Stored, each record has the revision of what it now holds.
        for answered in [&mut real, &mut other] {
            answered.body["records"][0]["revision"] = json!("");
        }
        assert_eq!(real, other, "{kind}");
    }
}

#[tokio::test]
async fn the_same_document_applied_again_is_unchanged() {
    let rig = rig().await;
    rig.seed(AT_UNEX.0, AT_UNEX.1, &unex_of_two());
    let mut shown = unex_of_two();
    shown["directory_config"]["bind_password"] = json!("<redacted>");
    shown["directory_config"]["client_secret"] = json!("<redacted>");
    // Written with its credentials, and as a read shows it.
    for document in [unex_of_two(), shown] {
        for dry_run in [false, false, true] {
            let answered = rig.apply("unex", "settings", &document, dry_run).await;
            assert_eq!(answered.status, StatusCode::OK, "{answered:?}");
            assert_eq!(answered.body["records"][0]["change"], "unchanged");
            assert!(answered.body["revision"].is_null(), "{answered:?}");
            assert!(
                !answered.audited.iter().any(|row| row.0 == "roster.update"),
                "{answered:?}"
            );
        }
    }
}

const AT_PARENT: (ConfigRecord, &str) = (ConfigRecord::Operation, "G");
const AT_CHILD: (ConfigRecord, &str) = (ConfigRecord::Operation, "H");
const AT_AGENT: (ConfigRecord, &str) = (ConfigRecord::Agent, "007");

fn parent() -> Value {
    json!({"workspace": {"provider": "vaulted", "source": OLD,
        "settings": {"token": PLANTED, "remote": OLD}}})
}

fn child() -> Value {
    json!({"parent": "G", "workspace": {"source": OLD}})
}

fn agent() -> Value {
    json!({"handler": "marked", "handler_settings": {"token": PLANTED}, "env": {"BASE": OLD}})
}

fn routed() -> Value {
    json!({"route": [{"handler": "marked", "handler_settings": {"token": PLANTED}, "env": {"BASE": OLD}}]})
}

impl Rig {
    async fn accepted(&self, path: &str, definition: &Value) {
        let (status, answer) = self.put(path, definition).await;
        assert_eq!(status, StatusCode::OK, "{path}: {answer}");
    }
}

#[tokio::test]
async fn an_operations_source_is_compared_beside_its_safe_house_settings() {
    let rig = rig().await;
    rig.seed(AT_PARENT.0, AT_PARENT.1, &parent());
    let mut sent = parent();
    sent["workspace"]["settings"]["token"] = json!("<redacted>");
    sent["workspace"]["source"] = json!(NEW);
    let named = ["workspace.settings.token", "workspace.source"];
    rig.refused(AT_PARENT, "operation/G", &sent, &named).await;
    sent["workspace"].as_object_mut().unwrap().remove("source");
    rig.refused(AT_PARENT, "operation/G", &sent, &named).await;
    sent["workspace"]["source"] = json!(OLD);
    rig.accepted("operation/G", &sent).await;
    assert_eq!(
        rig.stored(AT_PARENT.0, AT_PARENT.1)["workspace"]["settings"]["token"],
        PLANTED
    );
    // A write that keeps no credential changes the source as before.
    let mut typed = parent();
    typed["workspace"]["source"] = json!(NEW);
    rig.accepted("operation/G", &typed).await;
}

#[tokio::test]
async fn an_inherited_credential_is_not_taken_to_a_childs_own_source() {
    let rig = rig().await;
    rig.seed(AT_PARENT.0, AT_PARENT.1, &parent());
    rig.seed(AT_CHILD.0, AT_CHILD.1, &child());
    let mut sent = child();
    sent["workspace"]["source"] = json!(NEW);
    let named = ["workspace.settings.token", "workspace.source"];
    rig.refused(AT_CHILD, "operation/H", &sent, &named).await;
    let mut redirected = child();
    redirected["workspace"]["settings"] = json!({"remote": NEW});
    rig.refused(
        AT_CHILD,
        "operation/H",
        &redirected,
        &["workspace.settings.token", "workspace.settings.remote"],
    )
    .await;
    // A new Operation under the same parent, with a source of its own.
    let (status, answer) = rig.put("operation/J", &sent).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{answer}");
    assert!(answer.contains("workspace.source"), "{answer}");
    assert!(!answer.contains(PLANTED), "{answer}");

    let mut described = child();
    described["description"] = json!("the same place");
    rig.accepted("operation/H", &described).await;
    rig.accepted("operation/J", &json!({"parent": "G"})).await;
    // A credential typed here is this Operation's own.
    sent["workspace"]["settings"] = json!({"token": "its-own"});
    rig.accepted("operation/H", &sent).await;
}

#[tokio::test]
async fn an_agents_env_is_compared_beside_its_handler_settings() {
    let rig = sealing_rig().await;
    rig.seed(AT_AGENT.0, AT_AGENT.1, &agent());
    let mut sent = agent();
    sent["handler_settings"]["token"] = json!("<redacted>");
    sent["env"]["BASE"] = json!(NEW);
    rig.refused(
        AT_AGENT,
        "agent/007",
        &sent,
        &["handler_settings.token", "env"],
    )
    .await;
    sent["env"]["BASE"] = json!(OLD);
    rig.accepted("agent/007", &sent).await;
    let kept = rig.stored(AT_AGENT.0, AT_AGENT.1);
    assert_eq!(rig.sealed(&kept["handler_settings"]["token"]), PLANTED);
    let mut typed = agent();
    typed["env"]["BASE"] = json!(NEW);
    rig.accepted("agent/007", &typed).await;
}

/// A route has no name to find its settings by, so nothing is put back in one, whatever its `env` says.
#[tokio::test]
async fn nothing_is_put_back_in_a_routes_handler_settings() {
    let rig = rig().await;
    rig.seed(AT_AGENT.0, AT_AGENT.1, &routed());
    let mut sent = routed();
    sent["route"][0]["handler_settings"]["token"] = json!("<redacted>");
    for base in [OLD, NEW] {
        sent["route"][0]["env"]["BASE"] = json!(base);
        let before = rig.stored(AT_AGENT.0, AT_AGENT.1);
        let (status, answer) = rig.put("agent/007", &sent).await;
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{answer}");
        assert!(!answer.contains(PLANTED), "{answer}");
        assert_eq!(rig.stored(AT_AGENT.0, AT_AGENT.1), before);
    }
}

/// An Agent whose own `handler_settings` go to its routes: `marked` says `token` is a secret, `claude` says nothing.
fn routed_with_its_own() -> Value {
    json!({"handler_settings": {"token": PLANTED, "remote": OLD}, "env": {"BASE": OLD},
        "route": [{"handler": "claude"}, {"handler": "marked", "env": {"BASE": OLD}}]})
}

impl Rig {
    async fn read(&self, path: &str) -> Value {
        let answer = reqwest::Client::new()
            .get(format!("{}/v1/user/{path}", self.served.base))
            .bearer_auth(&self.served.operator)
            .send()
            .await
            .unwrap();
        assert_eq!(answer.status(), StatusCode::OK, "{path}");
        answer.json().await.unwrap()
    }
}

#[tokio::test]
async fn a_routed_agents_own_secret_is_on_no_read_and_is_kept_by_a_write() {
    let rig = sealing_rig().await;
    rig.seed(AT_AGENT.0, AT_AGENT.1, &routed_with_its_own());
    // Of an Agent that names no handler at all, any reported one may take the settings.
    let based = json!({"extends": "007", "handler_settings": {"token": PLANTED, "remote": OLD}});
    rig.seed(AT_AGENT.0, "008", &based);
    let read = rig.read("roster/agents").await;
    assert!(!read.to_string().contains(PLANTED), "{read}");
    let mut documents = std::collections::BTreeMap::new();
    for record in read["records"].as_array().unwrap() {
        let settings = &record["definition"]["handler_settings"];
        assert_eq!(settings["token"], "<redacted>", "{record}");
        assert_eq!(settings["remote"], OLD, "{record}");
        documents.insert(
            record["key"].as_str().unwrap().to_owned(),
            record["definition"].clone(),
        );
    }
    for (key, stored) in [("007", routed_with_its_own()), ("008", based)] {
        let mut sent = documents[key].clone();
        sent["description"] = json!("described");
        rig.accepted(&format!("agent/{key}"), &sent).await;
        let mut after = stored;
        after["description"] = json!("described");
        let mut kept = rig.stored(AT_AGENT.0, key);
        assert_eq!(rig.sealed(&kept["handler_settings"]["token"]), PLANTED);
        kept["handler_settings"]["token"] = json!(PLANTED);
        assert_eq!(kept, after);
        let kept = rig.read(&format!("resources/agent/{key}/history")).await;
        assert!(!kept.to_string().contains(PLANTED), "{kept}");
    }
    let audited = rig.served.registry.list_audit(200).unwrap();
    assert!(audited.iter().all(|row| !row.target.contains(PLANTED)));
}

#[tokio::test]
async fn a_routed_agents_kept_secret_goes_to_no_other_handler_or_environment() {
    let rig = sealing_rig().await;
    rig.seed(AT_AGENT.0, AT_AGENT.1, &routed_with_its_own());
    let mut read = routed_with_its_own();
    read["handler_settings"]["token"] = json!("<redacted>");
    type Change = (&'static str, fn(&mut Value));
    let changes: [Change; 6] = [
        ("env", |sent| sent["env"]["BASE"] = json!(NEW)),
        ("route.1", |sent| {
            sent["route"][1]["env"]["BASE"] = json!(NEW);
        }),
        ("route.0", |sent| {
            sent["route"][0]["handler"] = json!("another");
        }),
        ("route.2", |sent| {
            let route = json!({"handler": "marked", "env": {"BASE": NEW}});
            sent["route"].as_array_mut().unwrap().push(route);
        }),
        ("extends", |sent| sent["extends"] = json!("base")),
        ("handler_settings.remote", |sent| {
            sent["handler_settings"]["remote"] = json!(NEW);
        }),
    ];
    for (named, change) in changes {
        let mut sent = read.clone();
        change(&mut sent);
        let names = ["handler_settings.token", named];
        rig.refused(AT_AGENT, "agent/007", &sent, &names).await;
    }
    // A route that brings its own settings is not given the Agent's, and one taken away gives them to nobody new.
    let mut sent = read.clone();
    let own = json!({"handler": "marked", "model": "m", "handler_settings": {"token": "its-own"}, "env": {"BASE": NEW}});
    sent["route"] = json!([{"handler": "marked", "env": {"BASE": OLD}}, own]);
    rig.accepted("agent/007", &sent).await;
    let stored = rig.stored(AT_AGENT.0, AT_AGENT.1);
    assert_eq!(rig.sealed(&stored["handler_settings"]["token"]), PLANTED);
    let own = &stored["route"][1]["handler_settings"]["token"];
    assert_eq!(rig.sealed(own), "its-own");
}

/// With a route to a handler no host reports, nothing says which settings are its secrets: no text is shown.
#[tokio::test]
async fn a_route_to_an_unreported_handler_holds_every_text_back() {
    let rig = rig().await;
    let mut stored = routed_with_its_own();
    stored["route"][0]["handler"] = json!("nowhere");
    rig.seed(AT_AGENT.0, AT_AGENT.1, &stored);
    let read = rig.read("roster/agents").await;
    let settings = &read["records"][0]["definition"]["handler_settings"];
    assert_eq!(
        *settings,
        json!({"token": "<redacted>", "remote": "<redacted>"})
    );
}

/// A Source that names no provider is one of the provider its name is.
#[tokio::test]
async fn a_source_named_for_its_provider_shows_no_secret() {
    let rig = rig().await;
    let stored = json!({"sources": {"tracker": {"token": PLANTED, "remote": OLD}}});
    rig.seed(AT_PARENT.0, AT_PARENT.1, &stored);
    let read = rig.read("roster/operations").await;
    let source = &read["records"][0]["definition"]["sources"]["tracker"];
    assert_eq!(*source, json!({"token": "<redacted>", "remote": OLD}));
    let effective = rig.read("roster/operation/G/effective").await;
    assert!(!effective.to_string().contains(PLANTED), "{effective}");
}
