use std::sync::Arc;

use ai6::{ConfigProvider, ConfigRecord, ConfigScope, RosterErrorKind, SqlProvider};
use axum::http::StatusCode;
use serde_json::{Value, json};

use super::held::{Waits, held};
use super::view::{View, world};
use super::{asked, named_by_settings, names_in, read, write_mark};
use crate::controls::tests::CaseDir;
use crate::destination_tests::{ROLES, Rig, rig_as};

const MOVED: &str = "pool.gw.a.api_key.0badc0de";
const ORIGIN: &str = "pool:global/gw/a/api_key";
const GLOBAL: ConfigScope = ConfigScope::Global;

/// The operator may manage every record but the secrets'; the viewer those too.
fn roles() -> String {
    let mut roles = ROLES.to_owned();
    let mut rule = |person: &str, scope: &str| {
        roles.push_str(&format!(
            "\n[[rule]]\nsubject = \"person:{person}\"\nscope = \"config:{scope}\"\nrole = \"managers\"\n"
        ));
    };
    for scope in ["loadout", "overlay", "mcp", "sandbox", "theater"] {
        rule("operator-007", scope);
    }
    for scope in [
        "roster",
        "pool",
        "secret_provider",
        "unex",
        "loadout",
        "overlay",
        "mcp",
        "sandbox",
        "theater",
        "secret",
    ] {
        rule("viewer-007", scope);
    }
    roles
}

async fn rig() -> Rig {
    rig_as(&roles()).await
}

fn account(secret: &str) -> Value {
    json!({"handler": "claude", "account": {"a": {
        "provider": "gateway_accounts", "kind": "test-gateway",
        "settings": {"base_url": "https://old.example", "timeout": 30, "api_key": {"secret": secret}}
    }}})
}

fn moved_secret() -> Value {
    json!({"provider": "registry", "key": MOVED, "scope": "global", "moved_from": ORIGIN,
        "put_request": "r"})
}

impl Rig {
    /// The operator's write of `definition` is refused for the right to `secret`, named at `place`, audited, and
    /// leaves what is stored.
    async fn needs_right(
        &self,
        (record, key): (ConfigRecord, &str),
        definition: &Value,
        (place, secret): (&str, &str),
    ) -> String {
        let before = self.held(record, key);
        let audited = self.refusals();
        let (status, answer) = self
            .put(&format!("{}/{key}", record.name()), definition)
            .await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{answer}");
        for said in [place, secret, "config.manage on config:secret"] {
            assert!(answer.contains(said), "{said}: {answer}");
        }
        assert_eq!(self.held(record, key), before, "nothing is stored");
        assert_eq!(self.refusals(), audited + 1, "the refusal is audited");
        answer
    }

    fn held(&self, record: ConfigRecord, key: &str) -> Option<Value> {
        crate::roster::stored_record(self.source.as_ref(), record, &GLOBAL, key)
            .unwrap()
            .map(|found| serde_json::to_value(&found).unwrap())
    }

    /// The operator's write of `definition` is refused for what it changes of another record, with `said` in the
    /// answer, audited, and leaves what is stored.
    async fn needs_right_for_another(
        &self,
        (record, key): (ConfigRecord, &str),
        definition: &Value,
        said: &[&str],
    ) -> String {
        let (before, audited) = (self.held(record, key), self.refusals());
        let (status, answer) = self
            .put(&format!("{}/{key}", record.name()), definition)
            .await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{answer}");
        for said in said.iter().chain([&"config.manage on config:secret"]) {
            assert!(answer.contains(said), "{said}: {answer}");
        }
        assert_eq!(self.held(record, key), before, "nothing is stored");
        assert_eq!(self.refusals(), audited + 1, "the refusal is audited");
        answer
    }

    async fn removes(&self, token: &str, path: &str) -> (StatusCode, String) {
        let answer = reqwest::Client::new()
            .delete(format!("{}/v1/user/roster/{path}", self.served.base))
            .bearer_auth(token)
            .send()
            .await
            .unwrap();
        (answer.status(), answer.text().await.unwrap())
    }

    async fn with_right(&self, path: &str, definition: &Value) {
        let (status, answer) = self.put_as(&self.served.viewer, path, definition).await;
        assert_eq!(status, StatusCode::OK, "{answer}");
        let answer: Value = serde_json::from_str(&answer).unwrap();
        if let Some(approves) = answer["approves"].as_str() {
            let joined = if path.contains('?') { '&' } else { '?' };
            let path = format!("{path}{joined}approves={approves}");
            let (status, answer) = self.put_as(&self.served.viewer, &path, definition).await;
            assert_eq!(status, StatusCode::OK, "{answer}");
            assert!(!answer.contains("\"applied\":false"), "{answer}");
        }
    }

    /// The viewer's apply of the Agent 007 as `agent`, with `more` in the request.
    async fn applies(&self, agent: &Value, more: Value) -> Value {
        let mut request =
            json!({"records": [{"kind": "agent", "key": "007", "definition": agent}]});
        for (key, value) in more.as_object().unwrap() {
            request[key] = value.clone();
        }
        reqwest::Client::new()
            .post(format!("{}/v1/user/resources/apply", self.served.base))
            .bearer_auth(&self.served.viewer)
            .json(&request)
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap()
    }

    /// The targets of the audit rows of what was approved.
    fn approvals(&self) -> Vec<String> {
        use ai6::directorates::registry::backend::*;

        self.served
            .registry
            .list_audit(200)
            .unwrap()
            .into_iter()
            .filter(|row| row.action == "roster.approve")
            .map(|row| {
                assert_eq!(row.resource.as_deref(), Some("config:secret"));
                row.target
            })
            .collect()
    }

    async fn without_right(&self, path: &str, definition: &Value) {
        let (status, answer) = self.put(path, definition).await;
        assert_eq!(status, StatusCode::OK, "{answer}");
    }

    fn named_by(&self) -> Value {
        self.held(ConfigRecord::Secret, MOVED).unwrap()["named_by"].clone()
    }
}

#[tokio::test]
async fn naming_a_secret_needs_the_right_to_it_in_every_family_that_can_name_one() {
    let rig = rig().await;
    let routed = json!({"route": [{"handler": "claude", "secrets": ["team"]}]});
    let own_name =
        json!({"handler": "claude", "account": {"team": {"kind": "claude-oauth-token"}}});
    let by_field = json!({"handler": "claude", "account": {"a": {"kind": "claude-oauth-token", "secret": "team"}}});
    for (record, key, definition, place) in [
        (
            ConfigRecord::Pool,
            "gw",
            account("team"),
            "account.a.settings.api_key",
        ),
        (ConfigRecord::Pool, "gw", own_name, "account.team"),
        (ConfigRecord::Pool, "gw", by_field, "account.a"),
        (ConfigRecord::Agent, "007", routed, "route.0.secrets"),
        (
            ConfigRecord::Loadout,
            "tools",
            json!({"secrets": ["team"]}),
            "secrets",
        ),
        (
            ConfigRecord::Overlay,
            "wiki",
            json!({"source": "git+https://forge.example/wiki@main", "secrets": ["team"]}),
            "secrets",
        ),
        (
            ConfigRecord::SecretProvider,
            "v",
            json!({"provider": "vault", "unlock": {"secret": "team"}, "server": "https://old.example"}),
            "unlock",
        ),
        (
            ConfigRecord::SecretProvider,
            "v",
            json!({"provider": "vault", "unlock": {"provider": "registry", "key": "team"}}),
            "unlock",
        ),
        (
            ConfigRecord::Unex,
            "settings",
            json!({"secret_fields": ["bind_password"], "directory": "ldap",
                "directory_config": {"url": "https://old.example", "bind_password": {"secret": "team"}}}),
            "directory_config.bind_password",
        ),
    ] {
        rig.needs_right((record, key), &definition, (place, "team"))
            .await;
    }
}

/// With the switch on, who answers for every secret of the record is another one: that is as much as a new address.
#[tokio::test]
async fn letting_a_secret_provider_ask_this_machine_needs_the_right_to_the_secrets() {
    let rig = rig().await;
    let at = (ConfigRecord::SecretProvider, "v");
    let place = ("ask_this_machine", "the Station's own machine");
    let off =
        json!({"provider": "far", "place": "vaults.example:7", "id": "sha256:00", "tries": 5});
    let on = |settings: Value| {
        let mut record = settings;
        record["ask_this_machine"] = json!(true);
        record
    };
    // A new record, and one that stood there without it.
    rig.needs_right(at, &on(json!({"provider": "far"})), place)
        .await;
    rig.with_right("secret_provider/v", &off).await;
    rig.needs_right(at, &on(off.clone()), place).await;
    rig.with_right("secret_provider/v", &on(off.clone())).await;
    // It stands: what says nothing of who is asked is the operator's, and so is turning it off.
    rig.without_right("secret_provider/v", &on(off.clone()))
        .await;
    // Without its address the one on this machine is asked.
    let mut sent = on(off.clone());
    sent.as_object_mut().unwrap().remove("place");
    rig.needs_right(at, &sent, ("provider", "place")).await;
    rig.without_right("secret_provider/v", &off).await;
}

const AT_FAR: (ConfigRecord, &str) = (ConfigRecord::SecretProvider, "v");

fn far() -> Value {
    json!({"provider": "far", "place": "vaults.example:7", "id": "sha256:00", "own": "/keys/id", "tries": 5})
}

/// `definition` with `key` at `value`, or without it.
fn with(definition: &Value, key: &str, value: Option<Value>) -> Value {
    let mut sent = definition.clone();
    match value {
        Some(value) => sent[key] = value,
        None => {
            sent.as_object_mut().unwrap().remove(key);
        }
    }
    sent
}

/// Whoever answers there says what every secret read through the record is, whether or not the record names one.
#[tokio::test]
async fn where_a_secret_provider_asks_needs_the_right_to_the_secrets_and_the_rest_of_it_does_not() {
    let rig = rig().await;
    rig.needs_right(AT_FAR, &far(), ("provider", "who is asked"))
        .await;
    rig.with_right("secret_provider/v", &far()).await;
    for (key, value) in [
        ("place", Some(json!("vaults.example:8"))),
        ("id", Some(json!("sha256:01"))),
        ("own", Some(json!("/keys/other"))),
        ("own", None),
    ] {
        let answer = rig
            .needs_right(AT_FAR, &with(&far(), key, value), ("provider", key))
            .await;
        assert!(!answer.contains("vaults.example"), "{answer}");
    }
    let mut edited = with(&far(), "tries", Some(json!(6)));
    rig.without_right("secret_provider/v", &edited).await;
    edited = with(&edited, "eager", Some(json!(true)));
    rig.without_right("secret_provider/v", &edited).await;
    // Another provider with the same settings.
    let vault = json!({"provider": "vault", "server": "https://old.example", "tries": 5});
    rig.with_right("secret_provider/w", &vault).await;
    let at = (ConfigRecord::SecretProvider, "w");
    let other = with(&vault, "provider", Some(json!("other")));
    rig.needs_right(at, &other, ("provider", "changing provider"))
        .await;
    let moved = with(&vault, "server", Some(json!("https://new.example")));
    rig.needs_right(at, &moved, ("provider", "server")).await;
    rig.without_right("secret_provider/w", &with(&vault, "tries", Some(json!(6))))
        .await;
    // Of a provider no Station describes, any setting may say it.
    let named = |settings: Value| {
        needed_of_provider(
            json!({"provider": "unheard", "folder": "/a", "tries": 1}),
            settings,
        )
    };
    let sent = json!({"provider": "unheard", "folder": "/b", "tries": 1});
    assert_eq!(named(sent), ["folder"]);
    let sent = json!({"provider": "unheard", "folder": "/a", "tries": 2});
    assert_eq!(named(sent), Vec::<String>::new());
}

/// What `sent` changes of where the secret provider `stored` asks, with no Station that describes it.
fn needed_of_provider(stored: Value, sent: Value) -> Vec<String> {
    let view = |settings: Value| {
        let record = crate::rec(settings);
        let named = named_by_settings(ConfigRecord::SecretProvider, &record, &Vec::new());
        (View::alone(&record), named)
    };
    let ((sent, named), stored) = (view(sent), view(stored));
    asked(ConfigRecord::SecretProvider, (&sent, &named), &[stored])
        .into_iter()
        .flat_map(|asked| asked.changed)
        .collect()
}

/// An apply is how several records, and a version of before, are written.
#[tokio::test]
async fn an_apply_of_where_a_secret_provider_asks_needs_the_right_to_the_secrets() {
    let rig = rig().await;
    rig.seed(AT_FAR.0, AT_FAR.1, &far());
    let moved = with(&far(), "place", Some(json!("vaults.example:8")));
    let tried = with(&far(), "tries", Some(json!(6)));
    for (token, definition, status) in [
        (&rig.served.operator, &moved, StatusCode::FORBIDDEN),
        (&rig.served.operator, &tried, StatusCode::OK),
        (&rig.served.viewer, &moved, StatusCode::OK),
        // Back to where it was.
        (&rig.served.operator, &far(), StatusCode::FORBIDDEN),
    ] {
        let answer = reqwest::Client::new()
            .post(format!("{}/v1/user/resources/apply", rig.served.base))
            .bearer_auth(token)
            .json(&json!({"confirm": true, "records": [
                {"kind": "secret_provider", "key": "v", "definition": definition}]}))
            .send()
            .await
            .unwrap();
        assert_eq!(answer.status(), status, "{definition}");
        let answer = answer.text().await.unwrap();
        if status == StatusCode::FORBIDDEN {
            assert!(answer.contains("place"), "{answer}");
        }
    }
    assert_eq!(rig.held(AT_FAR.0, AT_FAR.1), Some(moved));
}

/// A Station's own record stands in place of the global one, and that one counts again without it.
#[tokio::test]
async fn a_stations_own_secret_provider_is_judged_beside_the_global_one() {
    let rig = rig().await;
    let own = "secret_provider/v?station=worker";
    rig.with_right("secret_provider/v", &far()).await;
    rig.without_right(own, &with(&far(), "tries", Some(json!(6))))
        .await;
    let moved = with(&far(), "place", Some(json!("vaults.example:8")));
    let (status, answer) = rig.put(own, &moved).await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{answer}");
    // One that asks the same may go; one that asks elsewhere may not.
    let (status, answer) = rig.removes(&rig.served.operator, own).await;
    assert!(status.is_success(), "{answer}");
    rig.with_right(own, &moved).await;
    let (status, answer) = rig.removes(&rig.served.operator, own).await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{answer}");
    assert!(answer.contains("place"), "{answer}");
    let (status, answer) = rig.removes(&rig.served.viewer, own).await;
    assert!(status.is_success(), "{answer}");
    // With none left nobody is asked.
    let (status, answer) = rig.removes(&rig.served.operator, "secret_provider/v").await;
    assert!(status.is_success(), "{answer}");
}

#[tokio::test]
async fn the_answer_is_the_same_whether_or_not_the_secret_exists() {
    let rig = rig().await;
    let before = rig
        .needs_right(
            (ConfigRecord::Loadout, "tools"),
            &json!({"secrets": ["team"]}),
            ("secrets", "team"),
        )
        .await;
    rig.seed(
        ConfigRecord::Secret,
        "team",
        &json!({"provider": "file", "key": "team"}),
    );
    let after = rig
        .needs_right(
            (ConfigRecord::Loadout, "tools"),
            &json!({"secrets": ["team"]}),
            ("secrets", "team"),
        )
        .await;
    assert_eq!(before, after);
}

#[tokio::test]
async fn a_name_that_stood_there_needs_nothing_until_it_moves_or_its_destination_changes() {
    let rig = rig().await;
    rig.with_right("pool/gw", &account("team")).await;
    // What says nothing of where the value goes is the operator's to change.
    let mut sent = account("team");
    sent["account"]["a"]["priority"] = json!(3);
    sent["account"]["a"]["settings"]["timeout"] = json!(60);
    rig.without_right("pool/gw", &sent).await;
    let at_pool = (ConfigRecord::Pool, "gw");
    let place = ("account.a.settings.api_key", "team");
    // Another address, another provider, a command that is given the credential.
    let mut elsewhere = sent.clone();
    elsewhere["account"]["a"]["settings"]["base_url"] = json!("https://new.example");
    let answer = rig.needs_right(at_pool, &elsewhere, place).await;
    assert!(answer.contains("account.a.base_url") || answer.contains("base_url"));
    assert!(!answer.contains("new.example"), "{answer}");
    let mut elsewhere = sent.clone();
    elsewhere["handler"] = json!("codex");
    rig.needs_right(at_pool, &elsewhere, place).await;
    // Another account of the same pool, and another setting of the same account.
    let mut moved = sent.clone();
    let taken = moved["account"]["a"].clone();
    moved["account"] = json!({ "b": taken });
    rig.needs_right(at_pool, &moved, ("account.b.settings.api_key", "team"))
        .await;
    let mut moved = sent.clone();
    moved["account"]["a"]["settings"]["session_token"] = json!({"secret": "team"});
    rig.needs_right(
        at_pool,
        &moved,
        ("account.a.settings.session_token", "team"),
    )
    .await;
    // The person with the right may do each.
    rig.with_right("pool/gw", &moved).await;
    // Taking a name away needs no right.
    rig.without_right("pool/gw", &sent).await;
}

#[tokio::test]
async fn an_agent_takes_the_secrets_of_the_one_it_extends_to_its_own_address_only_with_the_right() {
    let rig = rig().await;
    let base = json!({"route": [{"handler": "claude", "secrets": ["team"],
        "env": {"ANTHROPIC_BASE_URL": "https://old.example"}}]});
    rig.with_right("agent/007", &base).await;
    let child = json!({"extends": "007", "env": {"HTTPS_PROXY": "https://new.example"}});
    rig.needs_right(
        (ConfigRecord::Agent, "008"),
        &child,
        ("route.0.secrets", "team"),
    )
    .await;
    rig.with_right("agent/008", &child).await;
    let mut titled = child.clone();
    titled["description"] = json!("Reads the wiki.");
    rig.without_right("agent/008", &titled).await;
    titled["env"]["HTTPS_PROXY"] = json!("https://other.example");
    rig.needs_right(
        (ConfigRecord::Agent, "008"),
        &titled,
        ("route.0.secrets", "team"),
    )
    .await;
    // One with a handler of its own takes no route, so no secret.
    rig.without_right("agent/009", &json!({"extends": "007", "handler": "claude"}))
        .await;
}

#[tokio::test]
async fn an_apply_is_held_to_the_same_right_and_stores_none_of_its_records() {
    let rig = rig().await;
    let records = json!([
        {"kind": "loadout", "key": "plain", "definition": {"env": {"A": "b"}}},
        {"kind": "loadout", "key": "tools", "definition": {"secrets": ["team"]}},
    ]);
    for (dry_run, token, status) in [
        (true, &rig.served.operator, StatusCode::FORBIDDEN),
        (false, &rig.served.operator, StatusCode::FORBIDDEN),
        (false, &rig.served.viewer, StatusCode::OK),
    ] {
        let answer = reqwest::Client::new()
            .post(format!("{}/v1/user/resources/apply", rig.served.base))
            .bearer_auth(token)
            .json(&json!({"dry_run": dry_run, "confirm": true, "records": records}))
            .send()
            .await
            .unwrap();
        assert_eq!(answer.status(), status);
        let answer = answer.text().await.unwrap();
        if status == StatusCode::FORBIDDEN {
            assert!(answer.contains("team"), "{answer}");
            assert!(rig.held(ConfigRecord::Loadout, "plain").is_none());
        }
    }
    assert_eq!(rig.refusals(), 2);
}

#[tokio::test]
async fn a_moved_secret_named_elsewhere_is_marked_with_the_place_and_the_mark_goes_with_the_name() {
    let rig = rig().await;
    rig.seed(ConfigRecord::Pool, "gw", &account(MOVED));
    rig.seed(ConfigRecord::Secret, MOVED, &moved_secret());
    let named = json!({"secrets": [MOVED]});
    rig.needs_right((ConfigRecord::Loadout, "tools"), &named, ("secrets", MOVED))
        .await;
    assert!(rig.named_by().is_null());
    rig.with_right("loadout/tools", &named).await;
    assert_eq!(rig.named_by(), json!(["loadout:global/tools/secrets"]));
    // The place it came from is its own, and needs no mark.
    let mut sent = account(MOVED);
    sent["account"]["a"]["priority"] = json!(2);
    rig.with_right("pool/gw", &sent).await;
    assert_eq!(rig.named_by(), json!(["loadout:global/tools/secrets"]));
    // One named in a record before is marked when a person with the right saves the record, and by nobody else.
    let routed = json!({"route": [{"handler": "claude", "secrets": [MOVED]}]});
    rig.seed(ConfigRecord::Agent, "007", &routed);
    rig.without_right("agent/007", &routed).await;
    assert_eq!(rig.named_by(), json!(["loadout:global/tools/secrets"]));
    rig.with_right("agent/007", &routed).await;
    assert_eq!(
        rig.named_by(),
        json!([
            "loadout:global/tools/secrets",
            "agent:global/007/route.0.secrets".replace('.', "/")
        ])
    );
    let second =
        json!({"route": [{"handler": "marked"}, {"handler": "claude", "secrets": [MOVED]}]});
    rig.with_right("agent/007", &second).await;
    assert_eq!(
        rig.named_by(),
        json!([
            "loadout:global/tools/secrets",
            "agent:global/007/route/1/secrets"
        ])
    );
    // Nobody writes the mark by hand.
    let mut forged = rig.held(ConfigRecord::Secret, MOVED).unwrap();
    forged["named_by"] = json!(["overlay:global/wiki/secrets"]);
    let (status, answer) = rig
        .put_as(&rig.served.viewer, &format!("secret/{MOVED}"), &forged)
        .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{answer}");
    assert!(answer.contains("named_by"), "{answer}");
}

#[test]
fn what_is_no_reference_names_nothing() {
    for (record, definition) in [
        (
            ConfigRecord::Operation,
            json!({"sources": {"jira": {"provider": "jira", "key": "PROJ"}}}),
        ),
        (
            ConfigRecord::Pool,
            json!({"handler": "claude", "account": {
                "typed": {"kind": "anthropic-api-key", "settings": {"api_key": "x"}},
                "signed": {"kind": "test-gateway", "credentials": "sign-in"},
                "kept": {"kind": "config-dir", "dir": "/d"}}}),
        ),
        (
            ConfigRecord::Secret,
            json!({"provider": "registry", "key": "team"}),
        ),
        (
            ConfigRecord::SecretProvider,
            json!({"provider": "vault", "key": "k"}),
        ),
        (
            ConfigRecord::Agent,
            json!({"handler": "acp", "handler_settings": {"secrets": ["a provider's own"]}}),
        ),
    ] {
        assert_eq!(names_in(record, &crate::rec(definition)), [], "{record}");
    }
}

/// Within a provider's settings whatever a Station reads as a secret reference names one: also with no key, by a key of
/// another provider and under a name of the provider's own.
#[test]
fn a_reference_is_what_a_station_reads_as_one() {
    let named = |reference: Value| {
        let agent = json!({"handler": "acp", "handler_settings": {"env": {"API_KEY": reference}}});
        names_in(ConfigRecord::Agent, &crate::rec(agent))
    };
    let secret_of = |reference: Value| {
        let found = named(reference);
        assert_eq!(found.len(), 1, "{found:?}");
        assert_eq!(found[0].steps, ["handler_settings", "env", "API_KEY"]);
        found[0].secret.clone().unwrap()
    };
    assert_eq!(secret_of(json!({"secret": "team"})), "team");
    assert_eq!(
        secret_of(json!({"provider": "file", "key": "team"})),
        "team"
    );
    assert_eq!(secret_of(json!({"provider": "door"})), "door");
    assert_eq!(
        secret_of(json!({"provider": "door", "mount": "team"})),
        "door"
    );
    assert_eq!(
        named(json!({"provider": "inline", "value": "typed"})),
        [],
        "it names nothing"
    );
    assert_eq!(named(json!("typed")), []);
    // The same key at another provider, or with another of its fields, is another secret.
    let one = |reference: Value| named(reference).remove(0);
    let file = one(json!({"provider": "file", "key": "team"}));
    assert!(file.is_like(&one(json!({"key": "team", "provider": "file"}))));
    for other in [
        json!({"provider": "registry", "key": "team"}),
        json!({"provider": "file", "key": "team", "field": "other"}),
        json!({"secret": "team"}),
    ] {
        assert!(!file.is_like(&one(other.clone())), "{other}");
    }
}

#[tokio::test]
async fn a_reference_with_no_key_or_at_another_provider_needs_the_right() {
    let rig = rig().await;
    let agent = |reference: Value| {
        json!({"handler": "marked", "handler_settings": {
            "remote": "https://a.example", "opener": reference}})
    };
    let at = (ConfigRecord::Agent, "007");
    for (reference, secret) in [
        (json!({"provider": "door"}), "door"),
        (json!({"provider": "file", "key": "team"}), "team"),
    ] {
        rig.needs_right(at, &agent(reference), ("handler_settings.opener", secret))
            .await;
    }
    rig.with_right(
        "agent/007",
        &agent(json!({"provider": "file", "key": "team"})),
    )
    .await;
    rig.without_right(
        "agent/007",
        &agent(json!({"provider": "file", "key": "team"})),
    )
    .await;
    rig.needs_right(
        at,
        &agent(json!({"provider": "registry", "key": "team"})),
        ("handler_settings.opener", "team"),
    )
    .await;
}

#[test]
fn a_loadouts_environment_and_servers_are_where_its_secrets_go() {
    let held = json!({"secrets": ["team"], "env": {"A": "b"}, "mcp": ["files"], "accept": []});
    let needed = |change: &dyn Fn(&mut Value)| {
        let mut sent = held.clone();
        change(&mut sent);
        let view = |record: Value| {
            let record = crate::rec(record);
            (
                View::alone(&record),
                names_in(ConfigRecord::Loadout, &record),
            )
        };
        let ((sent, named), held) = (view(sent), view(held.clone()));
        asked(ConfigRecord::Loadout, (&sent, &named), &[held]).len()
    };
    assert_eq!(needed(&|_| {}), 0);
    assert_eq!(
        needed(&|sent| sent["accept"] = json!(["mcp_deny_unenforced"])),
        0
    );
    assert_eq!(needed(&|sent| sent["env"]["HTTPS_PROXY"] = json!("p")), 1);
    assert_eq!(needed(&|sent| sent["mcp"] = json!(["files", "mail"])), 1);
    assert_eq!(
        needed(&|sent| sent["secrets"] = json!(["team", "other"])),
        1
    );
}

#[test]
fn an_extended_agent_is_read_as_the_roster_resolves_it() {
    let agents = world([
        (
            ConfigRecord::Agent,
            "007",
            crate::rec(
                json!({"aliases": ["Bond"], "route": [{"handler": "a"}], "env": {"A": "1", "B": "1"}}),
            ),
        ),
        (
            ConfigRecord::Agent,
            "loop",
            crate::rec(json!({"extends": "loop"})),
        ),
    ]);
    let whole = |definition: Value| {
        let view = agents.view(ConfigRecord::Agent, "008", &crate::rec(definition));
        serde_json::to_value(view.whole).unwrap()
    };
    assert_eq!(
        whole(json!({"extends": "Bond", "env": {"B": "2"}})),
        json!({"route": [{"handler": "a"}], "env": {"A": "1", "B": "2"}})
    );
    assert_eq!(
        whole(json!({"extends": "007", "handler": "b"})),
        json!({"handler": "b", "env": {"A": "1", "B": "1"}})
    );
    assert_eq!(whole(json!({"extends": "loop"})), json!({}));
}

/// A source on which another writer comes first, as many times as it says.
struct Contended<'a> {
    source: &'a dyn ConfigProvider,
    left: std::sync::atomic::AtomicUsize,
}

impl<'a> Contended<'a> {
    fn new(source: &'a dyn ConfigProvider, times: usize) -> Self {
        Self {
            source,
            left: std::sync::atomic::AtomicUsize::new(times),
        }
    }
}

impl ConfigProvider for Contended<'_> {
    fn load(&self, station: &str) -> Result<ai6::ConfigSnapshot, ai6::RosterError> {
        self.source.load(station)
    }

    fn definitions(
        &self,
        record: ConfigRecord,
        scope: &ConfigScope,
    ) -> Result<ai6::ConfigDefinitions, ai6::RosterError> {
        self.source.definitions(record, scope)
    }

    fn put_if(
        &self,
        record: ConfigRecord,
        scope: &ConfigScope,
        key: &str,
        expected: Option<&ai6::StoredRecord>,
        definition: &ai6::StoredRecord,
    ) -> Result<ai6::ConfigRevision, ai6::RosterError> {
        use std::sync::atomic::Ordering::SeqCst;
        // A write made over what is not stored is refused as another writer's would be.
        let other = crate::rec(json!({"another": "writer"}));
        let left = self.left.load(SeqCst);
        let first = left > 0;
        self.left.store(left.saturating_sub(1), SeqCst);
        let expected = if first { Some(&other) } else { expected };
        self.source.put_if(record, scope, key, expected, definition)
    }
}

/// What is asked and marked, over a store that keeps its records in a database.
fn asks_and_marks(source: &dyn ConfigProvider) {
    let put = |record, scope: &ConfigScope, key: &str, definition: Value| {
        source
            .put(record, scope, key, &crate::rec(definition))
            .unwrap();
    };
    let own = ConfigScope::Station("borr".to_owned());
    put(ConfigRecord::Secret, &GLOBAL, MOVED, moved_secret());
    put(
        ConfigRecord::Loadout,
        &GLOBAL,
        "tools",
        json!({"secrets": ["team"]}),
    );
    let write = |scope: &ConfigScope, key: &str, secrets: Value| {
        let found = read(
            source,
            scope,
            &[(
                ConfigRecord::Loadout,
                key.to_owned(),
                Some(crate::rec(json!({ "secrets": secrets }))),
            )],
            &[],
        )
        .unwrap();
        (found.asked.len(), found.named.marks)
    };
    let (asked, marks) = write(&GLOBAL, "tools", json!(["team"]));
    assert_eq!((asked, marks.len()), (0, 0));
    // The same record of a Station's own is another place.
    assert_eq!(write(&own, "tools", json!(["team"])).0, 1);
    for scope in [&GLOBAL, &own] {
        let (asked, marks) = write(scope, "tools", json!(["team", MOVED]));
        assert_eq!((asked, marks.len()), (1, 1));
        assert!(
            !write_mark(&Contended::new(source, 2), &marks[0], 2).unwrap(),
            "two tries met another writer"
        );
        assert!(write_mark(&Contended::new(source, 2), &marks[0], 3).unwrap());
    }
    let held = crate::roster::stored_record(source, ConfigRecord::Secret, &GLOBAL, MOVED)
        .unwrap()
        .unwrap();
    assert_eq!(
        serde_json::to_value(&held).unwrap()["named_by"],
        json!([
            "loadout:global/tools/secrets",
            "loadout:station:borr/tools/secrets"
        ])
    );
    assert_eq!(
        write(&GLOBAL, "tools", json!([MOVED])).1.len(),
        0,
        "marked once"
    );
    // The Station's catalog reads the marks: the loadout is given the value, another one is not.
    let catalog = source.load("borr").unwrap().settings.loadouts;
    use ai6::directorates::q::secret_use::SecretUser;
    for (loadout, given) in [("tools", true), ("other", false)] {
        assert_eq!(
            catalog
                .secret(MOVED)
                .given_to(SecretUser::Record(ConfigRecord::Loadout, loadout)),
            given
        );
    }
}

/// What a write or a removal asks for the records that take from the one written, in the global view and a Station's.
fn asks_for_others(source: &dyn ConfigProvider) {
    let own = ConfigScope::Station("borr".to_owned());
    for (record, key, definition) in [
        (ConfigRecord::Mcp, "files", json!({"command": ["files"]})),
        (
            ConfigRecord::Loadout,
            "reads",
            json!({"secrets": ["team"], "mcp": ["files"]}),
        ),
        (
            ConfigRecord::Agent,
            "parent",
            json!({"handler": "claude", "env": {"A": "1"}}),
        ),
        (
            ConfigRecord::Agent,
            "child",
            json!({"extends": "parent", "handler_settings": {"api_key": {"secret": "team"}}}),
        ),
    ] {
        source
            .put(record, &GLOBAL, key, &crate::rec(definition))
            .unwrap();
    }
    let asked = |scope: &ConfigScope, record, key: &str, definition: Option<Value>| {
        let change = [(record, key.to_owned(), definition.map(crate::rec))];
        let found = read(source, scope, &change, &[]).unwrap();
        let others: Vec<(String, usize)> = found
            .asked
            .iter()
            .map(|refused| (refused.key.clone(), refused.by.len()))
            .collect();
        (others, found.named.kept)
    };
    let one = |key: &str| vec![(key.to_owned(), 1)];
    let other = json!({"command": ["other"]});
    let mcp = ConfigRecord::Mcp;
    // The global server, a Station's own over it, and either one removed.
    assert_eq!(
        asked(&GLOBAL, mcp, "files", Some(other.clone())).0,
        one("reads")
    );
    assert_eq!(
        asked(&own, mcp, "files", Some(other.clone())).0,
        one("reads")
    );
    assert!(asked(&own, mcp, "mail", Some(other.clone())).0.is_empty());
    assert_eq!(asked(&GLOBAL, mcp, "files", None).0, one("reads"));
    source.put(mcp, &own, "files", &crate::rec(other)).unwrap();
    assert_eq!(asked(&own, mcp, "files", None).0, one("reads"));
    // A Station's own pool for a global Agent.
    let pool = ConfigRecord::Pool;
    let at = |dir: &str| json!({"handler": "claude", "account": {"a": {"kind": "config-dir", "dir": dir}}});
    source
        .put(pool, &GLOBAL, "gw", &crate::rec(at("/a")))
        .unwrap();
    let draws = json!({"route": [{"handler": "claude", "pool": "gw", "secrets": ["team"]}]});
    source
        .put(ConfigRecord::Agent, &GLOBAL, "draws", &crate::rec(draws))
        .unwrap();
    assert_eq!(asked(&own, pool, "gw", Some(at("/b"))).0, one("draws"));
    let (refused, kept) = asked(&own, pool, "gw", Some(at("/a")));
    assert!(refused.is_empty());
    assert!(kept.iter().all(|(record, _, _)| record.station_scoped()));
    // One that changes nothing is stored only while what it was read with is as it was.
    let agent = ConfigRecord::Agent;
    let titled = json!({"handler": "claude", "env": {"A": "1"}, "description": "d"});
    let (refused, kept) = asked(&GLOBAL, agent, "parent", Some(titled.clone()));
    assert!(refused.is_empty());
    assert!(kept.iter().any(
        |(record, key, stored)| (*record, key.as_str()) == (agent, "child") && stored.is_some()
    ));
    let moved = json!({"extends": "parent", "handler_settings": {"api_key": {"secret": "team"}},
        "env": {"B": "2"}});
    source
        .put(agent, &GLOBAL, "child", &crate::rec(moved))
        .unwrap();
    let stored = crate::roster::store_beside(
        source,
        (agent, &GLOBAL, "parent"),
        None,
        &crate::rec(titled),
        (kept, &[]),
    )
    .unwrap();
    assert!(
        stored.is_err(),
        "the Agent that extends it changed meanwhile"
    );
}

#[test]
fn the_check_reads_and_marks_alike_on_sqlite_and_postgresql() {
    let directory = CaseDir::new();
    let location = format!("sqlite:{}", directory.path().join("roster.db").display());
    let source = SqlProvider::open(&location).unwrap();
    asks_and_marks(&source);
    asks_for_others(&source);
    match crate::ha_tests::OwnSchema::new() {
        Some(schema) => {
            let source = SqlProvider::open(&schema.location()).unwrap();
            asks_and_marks(&source);
            asks_for_others(&source);
        }
        None => eprintln!("skipped the PostgreSQL case: AI6_TEST_POSTGRES_URL is not set"),
    }
}

#[test]
fn the_check_reads_the_configuration_files() {
    let directory = CaseDir::new();
    std::fs::write(
        directory.path().join("loadouts.toml"),
        "[loadout.tools]\nsecrets = [\"team\"]\n",
    )
    .unwrap();
    let source: Arc<dyn ConfigProvider> = Arc::new(
        ai6::directorates::m::config::FileProvider::new(directory.path()),
    );
    for (secrets, needed) in [(json!(["team"]), 0), (json!(["team", "other"]), 1)] {
        let found = read(
            source.as_ref(),
            &GLOBAL,
            &[(
                ConfigRecord::Loadout,
                "tools".to_owned(),
                Some(crate::rec(json!({ "secrets": secrets }))),
            )],
            &[],
        )
        .unwrap();
        assert_eq!(found.asked.len(), needed);
    }
}

#[tokio::test]
async fn an_agents_write_is_judged_for_the_secrets_of_every_agent_that_extends_it() {
    let rig = rig().await;
    rig.seed(
        ConfigRecord::Pool,
        "gw",
        &json!({"handler": "claude", "account": {"a": {"kind": "config-dir", "dir": "/a"}}}),
    );
    let parent = json!({"handler": "claude", "env": {"A": "1"}, "aliases": ["Bond"]});
    rig.seed(ConfigRecord::Agent, "007", &parent);
    rig.seed(
        ConfigRecord::Agent,
        "008",
        &json!({"extends": "Bond", "handler_settings": {"token": {"secret": "team"}}}),
    );
    rig.seed(ConfigRecord::Agent, "009", &json!({"extends": "008"}));
    for (field, value) in [
        ("handler", json!("marked")),
        ("route", json!([{"handler": "marked"}])),
        (
            "env",
            json!({"A": "1", "SOME_ADDRESS": "https://new.example"}),
        ),
        ("pool", json!("gw")),
    ] {
        let mut sent = parent.clone();
        if field == "route" {
            sent.as_object_mut().unwrap().remove("handler");
        }
        sent[field] = value;
        let answer = rig
            .needs_right_for_another(
                (ConfigRecord::Agent, "007"),
                &sent,
                &["agent 008", "agent 009", "team", "handler_settings.token"],
            )
            .await;
        assert!(answer.contains(field), "{field}: {answer}");
    }
    // An Agent whose key is the alias of another is what those that extend the alias extend.
    rig.needs_right_for_another(
        (ConfigRecord::Agent, "Bond"),
        &json!({"handler": "marked"}),
        &["agent 008", "team"],
    )
    .await;
    let mut titled = parent.clone();
    titled["description"] = json!("Reads the wiki.");
    rig.without_right("agent/007", &titled).await;
    titled["pool"] = json!("gw");
    rig.with_right("agent/007", &titled).await;
    // The pool those Agents draw from now says where they go as well.
    let mut pool =
        json!({"handler": "claude", "account": {"a": {"kind": "config-dir", "dir": "/a"}}});
    pool["account"]["a"]["priority"] = json!(3);
    rig.without_right("pool/gw", &pool).await;
    pool["account"]["a"]["dir"] = json!("/b");
    rig.needs_right_for_another(
        (ConfigRecord::Pool, "gw"),
        &pool,
        &["agent 008", "team", "pool.gw.account.a.dir"],
    )
    .await;
    rig.with_right("pool/gw", &pool).await;
}

#[tokio::test]
async fn an_agent_the_person_may_not_read_is_not_named_in_the_refusal() {
    let roles = r#"
        [role.managers]
        actions = ["config.read", "config.manage"]

        [[rule]]
        subject = "person:operator-007"
        scope = "config:pool"
        role = "managers"
    "#;
    let rig = rig_as(roles).await;
    let pool = json!({"handler": "claude", "account": {"a": {"kind": "config-dir", "dir": "/a"}}});
    rig.seed(ConfigRecord::Pool, "gw", &pool);
    rig.seed(
        ConfigRecord::Agent,
        "008",
        &json!({"route": [{"handler": "claude", "pool": "gw", "secrets": ["team"]}]}),
    );
    let mut sent = pool.clone();
    sent["account"]["a"]["dir"] = json!("/b");
    let answer = rig
        .needs_right_for_another(
            (ConfigRecord::Pool, "gw"),
            &sent,
            &["an Agent which draws from this pool is sent a secret"],
        )
        .await;
    assert!(
        !answer.contains("008") && !answer.contains("team"),
        "{answer}"
    );
}

#[tokio::test]
async fn an_operations_write_is_judged_for_the_secrets_of_those_under_it() {
    let rig = rig().await;
    let parent = json!({"workspace": {"provider": "vaulted", "settings": {"remote": "https://old.example"}}});
    rig.seed(ConfigRecord::Operation, "BODYGUARD", &parent);
    let child = |token: Value| json!({"parent": "BODYGUARD", "workspace": {"source": "/srv/plans", "settings": {"token": token}}});
    rig.needs_right(
        (ConfigRecord::Operation, "FORTITUDE"),
        &child(json!({"secret": "team"})),
        ("workspace.settings.token", "team"),
    )
    .await;
    // One named by its reference, and one held as a value.
    for (token, what) in [
        (json!({"secret": "team"}), "the secret \"team\""),
        (json!("tk-planted-naming-77"), "a credential"),
    ] {
        rig.seed(ConfigRecord::Operation, "FORTITUDE", &child(token));
        for (field, value) in [
            ("provider", json!("git")),
            ("settings", json!({"remote": "https://new.example"})),
        ] {
            let mut sent = parent.clone();
            sent["workspace"][field] = value;
            let answer = rig
                .needs_right_for_another(
                    (ConfigRecord::Operation, "BODYGUARD"),
                    &sent,
                    &["operation FORTITUDE", what],
                )
                .await;
            assert!(!answer.contains("tk-planted"), "{answer}");
        }
        let mut titled = parent.clone();
        titled["description"] = json!("Deceives.");
        rig.without_right("operation/BODYGUARD", &titled).await;
    }
    // One put under it says nothing of its own, and is asked nothing; one with a checkout of its own is.
    let named = json!({"workspace": {"provider": "vaulted",
        "settings": {"remote": "https://old.example", "token": {"secret": "team"}}}});
    rig.seed(ConfigRecord::Operation, "BODYGUARD", &named);
    rig.without_right("operation/QUICKSILVER", &json!({"parent": "BODYGUARD"}))
        .await;
    rig.needs_right(
        (ConfigRecord::Operation, "QUICKSILVER"),
        &json!({"parent": "BODYGUARD", "workspace": {"source": "/srv/other"}}),
        ("workspace.settings.token", "team"),
    )
    .await;
}

#[tokio::test]
async fn a_loadouts_servers_overlays_and_sandbox_are_judged_for_its_secrets() {
    let rig = rig().await;
    let source = "git+https://forge.example/wiki@main";
    let held = [
        (
            ConfigRecord::Mcp,
            "files",
            json!({"command": ["files"]}),
            ("command", json!(["other"])),
        ),
        (
            ConfigRecord::Sandbox,
            "box",
            json!({"backend": "none", "network": ["old.example"]}),
            ("network", json!(["new.example"])),
        ),
        (
            ConfigRecord::Overlay,
            "wiki",
            json!({"source": source}),
            ("source", json!("git+https://other.example/wiki@main")),
        ),
    ];
    rig.seed(ConfigRecord::Loadout, "plain", &json!({"env": {"A": "b"}}));
    for (record, key, definition, _) in &held {
        rig.seed(*record, key, definition);
    }
    rig.seed(
        ConfigRecord::Loadout,
        "tools",
        &json!({"secrets": ["team"], "mcp": ["files"], "overlays": ["wiki"], "sandbox": "box"}),
    );
    for (record, key, definition, (field, value)) in &held {
        let mut sent = definition.clone();
        sent[*field] = value.clone();
        let place = format!("{}.{key}.{field}", record.name());
        rig.needs_right_for_another((*record, key), &sent, &["loadout tools", "team", &place])
            .await;
        // A Station's own record replaces the global one for the same loadout.
        let (status, answer) = rig
            .put(&format!("{}/{key}?station=borr", record.name()), &sent)
            .await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{answer}");
        let removed = format!("{}/{key}?force=true", record.name());
        let (status, answer) = rig.removes(&rig.served.operator, &removed).await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{answer}");
        assert!(answer.contains("loadout tools"), "{answer}");
        assert!(rig.held(*record, key).is_some());
    }
    rig.without_right(
        "mcp/files",
        &json!({"command": ["files"], "deny": ["erase"]}),
    )
    .await;
    rig.with_right("mcp/files", &json!({"command": ["other"]}))
        .await;
    // Without the Station's own record the loadout is back on the global one.
    let of_station = "mcp/files?station=borr&force=true";
    rig.with_right(of_station, &json!({"command": ["own"]}))
        .await;
    for (token, status) in [
        (&rig.served.operator, StatusCode::FORBIDDEN),
        (&rig.served.viewer, StatusCode::OK),
    ] {
        let (answered, answer) = rig.removes(token, of_station).await;
        assert_eq!(answered, status, "{answer}");
    }
}

/// A pin says which programs a Run with the loadout's secrets gets.
#[tokio::test]
async fn an_overlays_pin_is_judged_where_a_loadout_with_secrets_names_it() {
    let rig = rig().await;
    let pin = |digit: &str| format!("sha256:{}", digit.repeat(64));
    let overlay = |pin: &str| json!({"source": "git+https://forge.example/wiki@main", "pin": pin});
    rig.seed(ConfigRecord::Overlay, "wiki", &overlay(&pin("1")));
    // No Run holds a secret beside it: the pin is anybody's who may write the record.
    rig.without_right("overlay/wiki", &overlay(&pin("2"))).await;
    rig.seed(
        ConfigRecord::Loadout,
        "tools",
        &json!({"secrets": ["team"], "overlays": ["wiki"]}),
    );
    rig.needs_right_for_another(
        (ConfigRecord::Overlay, "wiki"),
        &overlay(&pin("3")),
        &["loadout tools", "team", "overlay.wiki.pin"],
    )
    .await;
    let mut titled = overlay(&pin("2"));
    titled["private"] = json!(true);
    rig.without_right("overlay/wiki", &titled).await;
    rig.with_right("overlay/wiki", &overlay(&pin("3"))).await;
}

/// What an Operation adds to every Run of its Missions, whatever secrets those hold.
#[tokio::test]
async fn an_operations_overlays_need_the_right_and_the_rest_of_it_does_not() {
    let rig = rig().await;
    let source = |host: &str| json!({"source": format!("git+https://{host}.example/wiki@main")});
    rig.seed(ConfigRecord::Overlay, "wiki", &source("old"));
    rig.seed(ConfigRecord::Overlay, "other", &source("old"));
    let refused = |(status, answer): (StatusCode, String), said: &[&str]| {
        assert_eq!(status, StatusCode::FORBIDDEN, "{answer}");
        for said in said.iter().chain([&"config.manage on config:secret"]) {
            assert!(answer.contains(said), "{said}: {answer}");
        }
    };
    let mut operation = json!({"path": "/srv/g", "overlays": ["wiki"]});
    refused(rig.put("operation/G", &operation).await, &["overlays.wiki"]);
    rig.with_right("operation/G", &operation).await;
    operation["description"] = json!("Reads the wiki.");
    operation["path"] = json!("/srv/other");
    rig.without_right("operation/G", &operation).await;
    // One put under it has the same overlays, and is asked nothing.
    rig.without_right("operation/H", &json!({"parent": "G"}))
        .await;
    let mut more = operation.clone();
    more["overlays"] = json!(["wiki", "other"]);
    refused(rig.put("operation/G", &more).await, &["overlays.other"]);
    // The overlay itself is then what the Operation's Runs get, at a Station too.
    for path in ["overlay/wiki", "overlay/wiki?station=borr"] {
        refused(
            rig.put(path, &source("new")).await,
            &["operation G", "overlays.wiki"],
        );
    }
    rig.without_right("overlay/other", &source("new")).await;
    // Taking an overlay out gives a Run nothing.
    operation["overlays"] = json!([]);
    rig.without_right("operation/G", &operation).await;
    rig.without_right("overlay/wiki", &source("new")).await;
}

/// A Theater is sent a Run with all it holds.
#[tokio::test]
async fn where_a_theater_is_needs_the_right_and_the_rest_of_it_does_not() {
    let rig = rig().await;
    let theater = |access: Value| json!({"access": access, "labels": {"site": "a"}});
    let host_key = |digit: &str| format!("sha256:{}", digit.repeat(64));
    let ssh = |host: &str| {
        json!({"ssh": {"host": host, "user": "field", "host_key": host_key("0"),
            "connect_timeout_secs": 15}})
    };
    rig.without_right("theater/here", &theater(json!("local")))
        .await;
    let refused = |(status, answer): (StatusCode, String), place: &str| {
        assert_eq!(status, StatusCode::FORBIDDEN, "{answer}");
        assert!(answer.contains(place), "{place}: {answer}");
        assert!(
            answer.contains("config.manage on config:secret"),
            "{answer}"
        );
        assert!(!answer.contains("example"), "{answer}");
    };
    let held = theater(ssh("old.example"));
    refused(rig.put("theater/lab", &held).await, "access");
    rig.with_right("theater/lab", &held).await;
    let mut edited = held.clone();
    edited["labels"] = json!({"site": "b"});
    edited["access"]["ssh"]["connect_timeout_secs"] = json!(60);
    rig.without_right("theater/lab", &edited).await;
    for (field, value) in [
        ("host", json!("new.example")),
        ("user", json!("other")),
        ("port", json!(2222)),
        ("host_key", json!(host_key("1"))),
        ("trust_on_first_use", json!(true)),
    ] {
        let mut moved = edited.clone();
        moved["access"]["ssh"][field] = value;
        refused(rig.put("theater/lab", &moved).await, "access");
    }
    for (field, value) in [
        ("egress", json!({"proxy": "http://new.example"})),
        ("runner", json!({"command": "/opt/other"})),
    ] {
        let mut moved = edited.clone();
        moved[field] = value;
        refused(rig.put("theater/lab", &moved).await, field);
    }
    let mut waits = edited.clone();
    waits["runner"] = json!({"request_timeout_ms": 60000});
    rig.without_right("theater/lab", &waits).await;
}

/// A removal is judged and made on the same records: one that changed meanwhile keeps the record.
#[tokio::test]
async fn a_removal_is_not_made_when_what_it_was_judged_on_changed() {
    let rig = rig().await;
    let own = ConfigScope::Station("borr".to_owned());
    let source = rig.source.as_ref();
    let mcp = ConfigRecord::Mcp;
    let server = |program: &str| crate::rec(json!({"command": [program]}));
    let named_by_none = crate::rec(json!({"env": {"A": "1"}}));
    source
        .put(ConfigRecord::Loadout, &GLOBAL, "bare", &named_by_none)
        .unwrap();
    source.put(mcp, &GLOBAL, "files", &server("other")).unwrap();
    source.put(mcp, &own, "files", &server("files")).unwrap();
    let removal = [(mcp, "files".to_owned(), None)];
    let judged = read(source, &own, &removal, &[]).unwrap();
    assert!(judged.asked.is_empty(), "no loadout names it");
    source
        .put(
            ConfigRecord::Loadout,
            &own,
            "tools",
            &crate::rec(json!({"secrets": ["team"], "mcp": ["files"]})),
        )
        .unwrap();
    let refused = source
        .change_if(&own, &removal, &judged.named.kept, &judged.named.families)
        .unwrap_err();
    assert_eq!(refused.kind(), RosterErrorKind::Conflict, "{refused}");
    assert_eq!(source.definitions(mcp, &own).unwrap().records.len(), 1);
    // The same for a global write, beside a Station's own record that came meanwhile.
    let write = [(mcp, "files".to_owned(), Some(server("third")))];
    source.remove(ConfigRecord::Loadout, &own, "tools").unwrap();
    source.remove(mcp, &own, "files").unwrap();
    let judged = read(source, &GLOBAL, &write, &[]).unwrap();
    assert!(judged.asked.is_empty());
    source
        .put(
            ConfigRecord::Loadout,
            &own,
            "tools",
            &crate::rec(json!({"secrets": ["team"], "mcp": ["files"]})),
        )
        .unwrap();
    let stored = crate::roster::store_beside(
        source,
        (mcp, &GLOBAL, "files"),
        None,
        &server("third"),
        (judged.named.kept, &judged.named.families),
    )
    .unwrap();
    assert!(
        stored.is_err(),
        "a Station's loadout sends its secret there now"
    );
    assert_eq!(
        source.definitions(mcp, &GLOBAL).unwrap().records[0].1,
        server("other")
    );
}

/// What a record inherits is named to a person who may read its family alone.
#[tokio::test]
async fn an_inherited_secret_is_not_named_to_a_person_who_may_not_read_the_agents() {
    let roles = r#"
        [role.writers]
        actions = ["roster.manage"]

        [[rule]]
        subject = "person:operator-007"
        scope = "config:roster"
        role = "writers"
    "#;
    let rig = rig_as(roles).await;
    rig.seed(
        ConfigRecord::Agent,
        "parent",
        &json!({"handler": "claude", "handler_settings": {"api_key": {"secret": "team"}}}),
    );
    rig.seed(ConfigRecord::Agent, "child", &json!({"extends": "parent"}));
    let sent = json!({"extends": "parent", "env": {"SOME_ADDRESS": "https://new.example"}});
    let (status, answer) = rig.put("agent/child", &sent).await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{answer}");
    assert!(
        answer.contains("config.manage on config:secret"),
        "{answer}"
    );
    for hidden in ["team", "api_key", "handler_settings"] {
        assert!(!answer.contains(hidden), "{hidden}: {answer}");
    }
    // What the person names is said as it is.
    let own = json!({"handler": "claude", "route": [], "handler_settings": {"api_key": {"secret": "mine"}}});
    let (status, answer) = rig.put("agent/other", &own).await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{answer}");
    assert!(answer.contains("mine"), "{answer}");
}

fn forge(settings: Value) -> Value {
    let mut source = json!({"provider": "forge", "repo": "o/n"});
    for (key, value) in settings.as_object().unwrap() {
        source[key] = value.clone();
    }
    json!({"path": "/srv/g", "sources": {"issues": source}})
}

#[tokio::test]
async fn a_variable_a_source_reads_is_a_named_secret_with_the_address_it_goes_to() {
    let rig = rig().await;
    let at = (ConfigRecord::Operation, "G");
    // The provider's own variable at the provider's own address is nobody's choice.
    rig.without_right("operation/G", &forge(json!({}))).await;
    rig.without_right(
        "operation/G",
        &forge(json!({"key_variable": "FORGE_KEY", "page": 10})),
    )
    .await;
    let elsewhere = forge(json!({"address": "https://new.example"}));
    let answer = rig
        .needs_right(at, &elsewhere, ("sources.issues.key_variable", "FORGE_KEY"))
        .await;
    assert!(answer.contains("changing address"), "{answer}");
    assert!(!answer.contains("new.example"), "{answer}");
    let other = forge(json!({"key_variable": "OTHER_KEY"}));
    let place = ("sources.issues.key_variable", "OTHER_KEY");
    rig.needs_right(at, &other, place).await;
    // Once a person with the right has written both, the rest of the Source is anybody's who may write the record.
    let both = json!({"key_variable": "OTHER_KEY", "address": "https://new.example"});
    rig.with_right("operation/G", &forge(both.clone())).await;
    let mut edited = forge(both);
    edited["description"] = json!("Reads the forge.");
    edited["sources"]["issues"]["page"] = json!(20);
    edited["sources"]["issues"]["repo"] = json!("o/other");
    rig.without_right("operation/G", &edited).await;
    let mut moved = edited.clone();
    moved["sources"]["issues"]["address"] = json!("https://third.example");
    rig.needs_right(at, &moved, place).await;
    let mut taken = edited.clone();
    taken["sources"] = json!({"second": edited["sources"]["issues"]});
    rig.needs_right(at, &taken, ("sources.second.key_variable", "OTHER_KEY"))
        .await;
    // Giving the name up at the address a person chose sends the default one there.
    let mut unnamed = edited.clone();
    unnamed["sources"]["issues"]
        .as_object_mut()
        .unwrap()
        .remove("key_variable");
    rig.needs_right(at, &unnamed, ("sources.issues.key_variable", "FORGE_KEY"))
        .await;
    rig.without_right("operation/G", &forge(json!({}))).await;
}

/// The names in the settings of `sent` that need the right where `stored` was, with a Source `other` whose schema is
/// `schema`.
fn needed_of(schema: Option<Value>, stored: Value, sent: Value) -> Vec<String> {
    let reports: Vec<(String, Vec<ai6::providers::ProviderEntry>)> = vec![(
        "worker".to_owned(),
        vec![
            serde_json::from_value(json!({"id": "other", "name": "other", "version": "0",
                "digest": "", "kinds": ["ai6_source"], "schema": schema}))
            .unwrap(),
        ],
    )];
    let view = |settings: Value| {
        let record = crate::rec(json!({"sources": {"other": settings}}));
        let named = named_by_settings(ConfigRecord::Operation, &record, &reports);
        (View::alone(&record), named)
    };
    let ((sent, named), stored) = (view(sent), view(stored));
    asked(ConfigRecord::Operation, (&sent, &named), &[stored])
        .into_iter()
        .map(|asked| asked.naming.steps.join("."))
        .collect()
}

#[test]
fn the_mark_is_found_at_any_depth_and_without_one_on_an_address_every_setting_may_be_it() {
    let schema = json!({"type": "object", "properties": {
        "login": {"type": "object", "properties": {
            "variables": {"type": "array", "items": {"type": "string", "x-secret-name": true}}}},
        "where": {"type": "string"}, "tries": {"type": "integer"}}});
    let held = json!({"login": {"variables": ["A"]}, "where": "https://old.example", "tries": 1});
    let needed = |change: &dyn Fn(&mut Value)| {
        let mut sent = held.clone();
        change(&mut sent);
        needed_of(Some(schema.clone()), held.clone(), sent)
    };
    let nothing: [&str; 0] = [];
    assert_eq!(needed(&|_| {}), nothing);
    assert_eq!(needed(&|sent| sent["tries"] = json!(2)), nothing);
    assert_eq!(
        needed(&|sent| sent["login"]["variables"] = json!(["A", "B"])),
        [
            "sources.other.login.variables.0",
            "sources.other.login.variables.1"
        ]
    );
    let first = ["sources.other.login.variables.0"];
    assert_eq!(
        needed(&|sent| sent["where"] = json!("https://new.example")),
        first
    );
    assert_eq!(needed(&|sent| sent["undeclared"] = json!("x")), first);
}

#[test]
fn a_source_no_station_describes_may_be_left_as_it_is_and_nothing_else() {
    let held = json!({"any": "A", "tries": 1});
    let nothing: [&str; 0] = [];
    assert_eq!(needed_of(None, held.clone(), held.clone()), nothing);
    // What the Station itself reads of a Source is none of the provider's settings.
    let mut intake = held.clone();
    intake["interval_secs"] = json!(60);
    assert_eq!(needed_of(None, held.clone(), intake), nothing);
    let mut renamed = held.clone();
    renamed["any"] = json!("B");
    assert_eq!(needed_of(None, held.clone(), renamed), ["sources.other"]);
    assert_eq!(needed_of(None, json!({}), held), ["sources.other"]);
}

/// What the operator, who has no right to the secrets, meets who writes a variable that says where requests go.
#[tokio::test]
async fn a_variable_that_moves_requests_needs_the_right_whether_or_not_a_secret_is_named() {
    let rig = rig().await;
    let refused = |answer: &str| {
        assert!(
            answer.contains("config.manage on config:secret"),
            "{answer}"
        );
        assert!(!answer.contains("example"), "{answer}");
    };
    for (path, definition, place) in [
        (
            "agent/007",
            json!({"handler": "claude", "env": {"ANTHROPIC_BASE_URL": "https://new.example"}}),
            "env.ANTHROPIC_BASE_URL",
        ),
        (
            "agent/007",
            json!({"route": [{"handler": "claude", "env": {"https_proxy": "http://new.example"}}]}),
            "route.env.https_proxy",
        ),
        (
            "loadout/tools",
            json!({"env": {"NODE_EXTRA_CA_CERTS": "/new.example"}}),
            "env.NODE_EXTRA_CA_CERTS",
        ),
        (
            "loadout/tools",
            json!({"operation": {"G": {"env": {"NODE_TLS_REJECT_UNAUTHORIZED": "0"}}}}),
            "operation.G.env.NODE_TLS_REJECT_UNAUTHORIZED",
        ),
    ] {
        let (status, answer) = rig.put(path, &definition).await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{path}: {answer}");
        assert!(answer.contains(place), "{place}: {answer}");
        refused(&answer);
    }
    // Anything else of an environment is the operator's to write.
    rig.without_right("loadout/tools", &json!({"env": {"RUST_LOG": "info"}}))
        .await;

    // An Agent of a person's own gateway, set up by one with the right: every other field of it is the operator's.
    let mut agent = json!({"handler": "claude", "pool": "gw",
        "env": {"ANTHROPIC_BASE_URL": "https://old.example", "HTTPS_PROXY": "http://old.example"}});
    rig.with_right("agent/007", &agent).await;
    let reviewed = json!(["ANTHROPIC_BASE_URL", "HTTPS_PROXY"]);
    assert_eq!(
        rig.held(ConfigRecord::Agent, "007").unwrap()["reviewed_env"],
        reviewed
    );
    agent["description"] = json!("Reads the wiki.");
    agent["env"]["RUST_LOG"] = json!("info");
    rig.without_right("agent/007", &agent).await;
    assert_eq!(
        rig.held(ConfigRecord::Agent, "007").unwrap()["reviewed_env"],
        reviewed
    );
    // One that extends it takes them along, and says nothing of its own.
    let child = json!({"extends": "007", "description": "Reads the other wiki."});
    rig.without_right("agent/008", &child).await;
    // The accounts of another pool, or of any, are not what the address was allowed for.
    for change in [json!("other"), Value::Null] {
        let mut moved = agent.clone();
        moved["pool"] = change;
        if moved["pool"].is_null() {
            moved.as_object_mut().unwrap().remove("pool");
        }
        let (status, answer) = rig.put("agent/007", &moved).await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{answer}");
        refused(&answer);
    }
    let (status, answer) = rig
        .put("agent/008", &json!({"extends": "007", "pool": "other"}))
        .await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{answer}");
    // Taking one out needs nothing, and the note goes with it.
    agent["env"].as_object_mut().unwrap().remove("HTTPS_PROXY");
    rig.without_right("agent/007", &agent).await;
    assert_eq!(
        rig.held(ConfigRecord::Agent, "007").unwrap()["reviewed_env"],
        json!(["ANTHROPIC_BASE_URL"])
    );
}

#[tokio::test]
async fn a_record_stored_before_is_listed_until_a_person_with_the_right_saves_it() {
    let rig = rig().await;
    let agent = json!({"handler": "claude", "env": {"HTTPS_PROXY": "http://old.example"}});
    let waiting = |waits| listed(&rig, waits);
    let one = [("agent 007".to_owned(), vec!["HTTPS_PROXY".to_owned()])];
    rig.seed(ConfigRecord::Agent, "007", &agent);
    // Without a pool its harness signs in as it does by itself.
    assert_eq!(waiting(Waits::Runs), one);
    // The key of a gateway goes to the address its account names, whatever the environment says; a review does not
    // take it.
    rig.seed(ConfigRecord::Pool, "gw", &account("team"));
    assert!(waiting(Waits::Runs).is_empty());
    assert_eq!(waiting(Waits::Reviews), one);
    let own = json!({"handler": "claude", "account": {"a": {"kind": "claude-oauth-token", "secret": "team"}}});
    rig.seed(ConfigRecord::Pool, "own", &own);
    assert_eq!(waiting(Waits::Runs), one);
    // The operator may go on editing it, which says nothing of the variable, nor does a note the operator writes.
    let mut edited = agent.clone();
    edited["description"] = json!("Reads the wiki.");
    edited["reviewed_env"] = json!(["HTTPS_PROXY"]);
    rig.without_right("agent/007", &edited).await;
    assert_eq!(waiting(Waits::Runs), one);
    assert_eq!(
        titles(&rig, "environment_unreviewed").await,
        ["Agent 007 holds back Runs"]
    );
    rig.with_right("agent/007", &agent).await;
    assert!(waiting(Waits::Runs).is_empty() && waiting(Waits::Reviews).is_empty());
}

/// The stored records that wait for a person with the right, of those whose `waits` it is, with their places.
fn listed(rig: &Rig, waits: Waits) -> Vec<(String, Vec<String>)> {
    let reports = reports(&rig.served);
    let mut found: Vec<(String, Vec<String>)> = held(rig.source.as_ref(), Some(&reports))
        .unwrap()
        .into_iter()
        .filter(|held| held.waits == waits)
        .map(|held| {
            (
                crate::roster::target_of(held.record, &held.scope, &held.key),
                held.places,
            )
        })
        .collect();
    found.sort();
    found
}

fn reports(
    served: &crate::controls::tests::Served,
) -> Vec<(String, Vec<ai6::providers::ProviderEntry>)> {
    use ai6::StationStore as _;

    served
        .registry
        .stations(std::time::Duration::MAX)
        .unwrap()
        .into_iter()
        .map(|record| {
            (
                record.station().to_owned(),
                record.into_check_in().providers,
            )
        })
        .collect()
}

/// The titles of the items of `kind` that the viewer's Overview shows.
async fn titles(rig: &Rig, kind: &str) -> Vec<String> {
    let answer = reqwest::Client::new()
        .get(format!("{}/v1/user/attention", rig.served.base))
        .bearer_auth(&rig.served.viewer)
        .send()
        .await
        .unwrap()
        .json::<Value>()
        .await
        .unwrap();
    let mut found: Vec<String> = answer["items"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|item| item["kind"] == kind)
        .map(|item| item["title"].as_str().unwrap().to_owned())
        .collect();
    found.sort();
    found
}

/// The viewer's save of `definition`, without saying yes to anything yet.
async fn first_save(rig: &Rig, path: &str, definition: &Value) -> Value {
    let answer = reqwest::Client::new()
        .put(format!("{}/v1/user/roster/{path}", rig.served.base))
        .bearer_auth(&rig.served.viewer)
        .json(definition)
        .send()
        .await
        .unwrap();
    let status = answer.status();
    let said = answer.text().await.unwrap();
    assert_eq!(status, StatusCode::OK, "{path}: {said}");
    serde_json::from_str(&said).unwrap()
}

/// A person with the right who changes something else is told what stood in the record before the save says yes to it.
#[tokio::test]
async fn a_save_names_what_it_approves_before_it_is_made() {
    let rig = rig().await;
    let mut agent = json!({"handler": "claude", "env": {"HTTPS_PROXY": "http://old.example"}});
    rig.seed(ConfigRecord::Agent, "007", &agent);
    let stored = rig.held(ConfigRecord::Agent, "007");
    agent["description"] = json!("Reads the wiki.");
    agent["env"]["SSL_CERT_FILE"] = json!("/etc/ca.pem");
    let said = |answer: &Value| answer["changes"].to_string();
    let held = first_save(&rig, "agent/007", &agent).await;
    assert_eq!(held["applied"], false, "{held}");
    assert!(
        said(&held).contains(
            r#"agent 007: saving also approves HTTPS_PROXY = \"http://old.example\", which"#
        ),
        "{held}"
    );
    assert!(!said(&held).contains("SSL_CERT_FILE"), "{held}");
    assert_eq!(rig.held(ConfigRecord::Agent, "007"), stored);
    // An apply waits as well, and its dry run says it.
    let approves = held["approves"].clone();
    assert!(approves.is_string(), "{held}");
    // A yes that does not say to what is none.
    for more in [
        json!({"dry_run": true}),
        json!({}),
        json!({"confirm": true}),
        json!({"approves": approves}),
        json!({"confirm": true, "dry_run": true, "approves": approves}),
    ] {
        let held = rig.applies(&agent, more).await;
        assert_eq!(held["applied"], false, "{held}");
        assert!(said(&held).contains("approves HTTPS_PROXY"), "{held}");
        assert_eq!(held["approves"], approves, "{held}");
    }
    let (_, held) = rig.put_as(&rig.served.viewer, "agent/007", &agent).await;
    assert!(held.contains("\"applied\":false"), "{held}");
    assert_eq!(rig.held(ConfigRecord::Agent, "007"), stored);
    assert!(rig.approvals().is_empty());
    let saved = rig
        .applies(&agent, json!({"confirm": true, "approves": approves}))
        .await;
    assert_eq!(saved["applied"], true, "{saved}");
    assert_eq!(
        saved["changes"],
        json!([
            "agent 007: approved HTTPS_PROXY = \"http://old.example\", which was there before",
            "agent 007: saved with the right to the secrets for the first time: SSL_CERT_FILE"
        ])
    );
    assert_eq!(rig.approvals(), ["agent 007: HTTPS_PROXY"]);
    // Saved once, it says nothing more.
    agent["description"] = json!("Reads the other wiki.");
    let saved = first_save(&rig, "agent/007", &agent).await;
    assert_ne!(saved["applied"], false, "{saved}");
    assert!(!said(&saved).contains("HTTPS_PROXY"), "{saved}");
}

/// A Station's own loadout that says what the global one says is as reviewed as that one, whoever writes it.
#[tokio::test]
async fn a_stations_own_copy_of_a_reviewed_loadout_stays_reviewed() {
    let rig = rig().await;
    let mut loadout = json!({"env": {"HTTPS_PROXY": "http://old.example", "RUST_LOG": "info"}});
    rig.with_right("loadout/tools", &loadout).await;
    loadout["env"]["RUST_LOG"] = json!("debug");
    rig.without_right("loadout/tools?station=worker", &loadout)
        .await;
    let own = crate::roster::stored_record(
        rig.source.as_ref(),
        ConfigRecord::Loadout,
        &ConfigScope::Station("worker".to_owned()),
        "tools",
    )
    .unwrap()
    .unwrap();
    let own = serde_json::to_value(&own).unwrap();
    assert_eq!(own["reviewed_env"], json!(["HTTPS_PROXY"]));
    assert!(listed(&rig, Waits::Runs).is_empty());
}

/// What a Source, an Operation's overlays and a Theater sent credentials to before a person with the right was asked is
/// listed until such a person saves it, and nothing else of the record lists it again.
#[tokio::test]
async fn where_records_stored_before_send_credentials_is_listed_until_it_is_saved() {
    let rig = rig().await;
    let elsewhere = json!({"address": "https://old.example", "page": 10});
    let mut operation = forge(elsewhere);
    operation["overlays"] = json!(["wiki"]);
    let wiki = json!({"source": "git+https://old.example/wiki@main"});
    let access = json!({"ssh": {"host": "old.example", "user": "field",
        "host_key": format!("sha256:{}", "0".repeat(64)), "connect_timeout_secs": 15}});
    let theater = json!({"access": access});
    // As the provider has it, on this host, and an overlay nobody names: nothing to say yes to.
    rig.seed(ConfigRecord::Operation, "H", &forge(json!({"page": 10})));
    rig.seed(ConfigRecord::Theater, "here", &json!({"access": "local"}));
    rig.seed(ConfigRecord::Overlay, "other", &wiki);
    assert!(listed(&rig, Waits::Nothing).is_empty());
    rig.seed(ConfigRecord::Operation, "G", &operation);
    rig.seed(ConfigRecord::Overlay, "wiki", &wiki);
    rig.seed(ConfigRecord::Theater, "lab", &theater);
    let secrets = json!({"secrets": ["team"], "env": {"WIKI_BASE_URL": "https://old.example"}});
    rig.seed(ConfigRecord::Loadout, "tools", &secrets);
    let place = |target: &str, places: &[&str]| {
        let places: Vec<String> = places.iter().map(|place| (*place).to_owned()).collect();
        (target.to_owned(), places)
    };
    let all = [
        place("loadout tools", &["WIKI_BASE_URL"]),
        place(
            "operation G",
            &["overlays.wiki", "sources.issues.key_variable"],
        ),
        place("overlay wiki", &["source"]),
        place("theater lab", &["access"]),
    ];
    let sorted = |mut found: Vec<(String, Vec<String>)>| {
        found.iter_mut().for_each(|(_, places)| places.sort());
        found
    };
    assert_eq!(sorted(listed(&rig, Waits::Nothing)), all);
    assert_eq!(
        titles(&rig, "destination_unreviewed").await,
        [
            "Loadout tools waits for a person's approval",
            "Operation G waits for a person's approval",
            "Overlay wiki waits for a person's approval",
            "Theater lab waits for a person's approval",
        ]
    );
    // The operator goes on editing the rest, which says nothing of them.
    let mut edited = operation.clone();
    edited["description"] = json!("Reads the forge.");
    rig.without_right("operation/G", &edited).await;
    assert_eq!(sorted(listed(&rig, Waits::Nothing)), all);
    // The person with the right reads what the save says yes to, the Operation's overlay with it.
    let held = first_save(&rig, "operation/G", &edited).await;
    assert_eq!(held["applied"], false, "{held}");
    let said = held["changes"].to_string();
    for place in [
        "sources.issues.key_variable",
        "overlays.wiki",
        "overlay wiki",
    ] {
        assert!(said.contains(place), "{place}: {held}");
    }
    assert_eq!(sorted(listed(&rig, Waits::Nothing)), all);
    rig.with_right("operation/G", &edited).await;
    rig.with_right("theater/lab", &theater).await;
    rig.with_right("loadout/tools", &secrets).await;
    assert!(listed(&rig, Waits::Nothing).is_empty());
    // What needs no right leaves them saved: other settings, a number, an Operation under it with the same overlay and a
    // Station's own copy.
    edited["sources"]["issues"]["page"] = json!(20);
    edited["sources"]["issues"]["repo"] = json!("o/other");
    rig.without_right("operation/G", &edited).await;
    rig.without_right(
        "operation/under",
        &json!({"parent": "G", "overlays": ["wiki"]}),
    )
    .await;
    let mut lab = theater.clone();
    lab["access"]["ssh"]["connect_timeout_secs"] = json!(60);
    rig.without_right("theater/lab", &lab).await;
    rig.without_right("theater/lab?station=worker", &lab).await;
    assert!(listed(&rig, Waits::Nothing).is_empty());
    // Saved again it is not asked again.
    let saved = first_save(&rig, "operation/G", &edited).await;
    assert_ne!(saved["applied"], false, "{saved}");
}

/// A configuration in files is written by who holds the secrets too: nothing waits there.
#[test]
fn nothing_waits_in_a_configuration_of_files() {
    let directory = CaseDir::new();
    let write = |name: &str, text: &str| {
        std::fs::write(directory.path().join(name), text).unwrap();
    };
    write(
        "agents.toml",
        "[agent.007]\nhandler = \"claude\"\nenv = { HTTPS_PROXY = \"http://old.example\" }\n",
    );
    let source = ai6::FileProvider::new(directory.path());
    assert!(held(&source, Some(&[])).unwrap().is_empty());
}

/// The yes counts for what the person read: what was changed meanwhile is shown, and waits for a yes of its own.
#[tokio::test]
async fn a_yes_counts_for_what_was_shown_and_for_nothing_else() {
    let rig = rig().await;
    let proxy = |address: &str| json!({"handler": "claude", "env": {"HTTPS_PROXY": address}});
    let said = |answer: &Value| answer["changes"].to_string();
    rig.seed(ConfigRecord::Agent, "007", &proxy("http://old.example"));
    let first = first_save(&rig, "agent/007", &proxy("http://old.example")).await;
    // Another writer, who does not go through the gateway, sends it elsewhere.
    let other = proxy("http://other.example");
    rig.seed(ConfigRecord::Agent, "007", &other);
    let yes = |held: &Value| json!({"confirm": true, "approves": held["approves"]});
    let second = rig.applies(&other, yes(&first)).await;
    assert_eq!(second["applied"], false, "{second}");
    assert!(said(&second).contains("other.example"), "{second}");
    assert_ne!(first["approves"], second["approves"]);
    let path = format!("agent/007?approves={}", first["approves"].as_str().unwrap());
    let (_, held) = rig.put_as(&rig.served.viewer, &path, &other).await;
    assert!(held.contains("\"applied\":false"), "{held}");
    assert!(rig.held(ConfigRecord::Agent, "007").unwrap()["reviewed_env"].is_null());
    let saved = rig.applies(&other, yes(&second)).await;
    assert_eq!(saved["applied"], true, "{saved}");

    // A login in the address is not shown, and its change is held all the same.
    let mut digests = Vec::new();
    for login in ["me:planted-one", "me:planted-two"] {
        let agent = proxy(&format!("http://{login}@proxy.example"));
        rig.seed(ConfigRecord::Agent, "007", &agent);
        let held = first_save(&rig, "agent/007", &agent).await;
        assert!(!held.to_string().contains("planted"), "{held}");
        assert!(said(&held).contains("<redacted>@proxy.example"), "{held}");
        digests.push(held["approves"].clone());
    }
    assert_ne!(digests[0], digests[1]);
}

/// What was approved of a record and is something else now is shown as such, for a number as for an address.
#[tokio::test]
async fn a_place_that_differs_from_what_was_approved_says_so_and_waits() {
    let rig = rig().await;
    let theater = |host: &str, port: u16| json!({"access": {"ssh": {"host": host, "user": "field", "port": port}}});
    rig.seed(ConfigRecord::Theater, "lab", &theater("old.example", 22));
    let held = first_save(&rig, "theater/lab", &theater("old.example", 22)).await;
    let line = held["changes"].to_string();
    assert!(line.contains("access.ssh.port = 22"), "{held}");
    assert!(!line.contains("differs"), "{held}");
    rig.with_right("theater/lab", &theater("old.example", 22))
        .await;
    assert_eq!(rig.approvals(), ["theater lab: access"]);
    assert!(listed(&rig, Waits::Nothing).is_empty());
    for (host, port) in [("old.example", 2222), ("new.example", 22)] {
        rig.seed(ConfigRecord::Theater, "lab", &theater(host, port));
        assert_eq!(
            listed(&rig, Waits::Nothing),
            [("theater lab".to_owned(), vec!["access".to_owned()])]
        );
        let held = first_save(&rig, "theater/lab", &theater(host, port)).await;
        let line = held["changes"].to_string();
        for said in [
            host,
            &port.to_string(),
            "(differs from what was last approved)",
        ] {
            assert!(line.contains(said), "{said}: {held}");
        }
    }
}

/// A Theater's sources are where it goes: another address, another provider or another source of a capability is a
/// place nobody approved. A secret they name is said by no address.
#[tokio::test]
async fn another_address_of_a_theaters_source_waits_for_who_may_say_so() {
    let rig = rig().await;
    let theater = |provider: &str, remote: &str, exec: &str| {
        json!({"access": {"sources": {
            "source": {
                "gw": {"provider": provider, "remote": remote, "opener": {"secret": "lab-door"}},
                "spare": {"provider": "gate", "remote": "spare.example"},
            },
            "exec": [exec],
        }}})
    };
    let approved = theater("gate", "old.example", "gw");
    rig.seed(ConfigRecord::Theater, "lab", &approved);
    let held = first_save(&rig, "theater/lab", &approved).await;
    assert!(
        held["changes"].to_string().contains("old.example"),
        "{held}"
    );
    rig.with_right("theater/lab", &approved).await;
    assert_eq!(rig.approvals(), ["theater lab: access"]);
    assert!(listed(&rig, Waits::Nothing).is_empty());
    for changed in [
        theater("gate", "new.example", "gw"),
        theater("link", "old.example", "gw"),
        theater("gate", "old.example", "spare"),
    ] {
        rig.seed(ConfigRecord::Theater, "lab", &changed);
        assert_eq!(
            listed(&rig, Waits::Nothing),
            [("theater lab".to_owned(), vec!["access".to_owned()])],
            "{changed}"
        );
    }
}

/// A digest kept of the texts alone says of its record what it said when it was kept.
#[tokio::test]
async fn a_place_kept_by_its_texts_alone_stays_approved_until_a_text_changes() {
    let rig = rig().await;
    let theater = |host: &str, port: u16| json!({"access": {"ssh": {"host": host, "user": "field", "port": port}}});
    rig.seed(ConfigRecord::Theater, "lab", &theater("old.example", 22));
    let mut plain = theater("old.example", 22);
    plain["access"]["ssh"]
        .as_object_mut()
        .unwrap()
        .remove("port");
    rig.seed(ConfigRecord::Theater, "plain", &plain);
    // SHA-256 of `{"place":"access","secret":"","goes":{…}}`, the port as an empty text, cut to 12 bytes.
    for (key, digest) in [
        ("lab", "d947f790f9858c08f325b140"),
        ("plain", "f1aedbe53ab74040c50546e6"),
    ] {
        rig.source
            .note_destinations(
                ConfigRecord::Theater,
                &GLOBAL,
                key,
                &[digest.to_owned()].into(),
            )
            .unwrap();
    }
    assert!(listed(&rig, Waits::Nothing).is_empty());
    let mut edited = theater("old.example", 22);
    edited["labels"] = json!({"room": "7"});
    let saved = first_save(&rig, "theater/lab", &edited).await;
    assert_ne!(saved["applied"], false, "nothing waits: {saved}");
    // The save by a person with the right keeps the number too.
    rig.seed(ConfigRecord::Theater, "lab", &theater("old.example", 2222));
    assert_eq!(listed(&rig, Waits::Nothing).len(), 1);
}

#[test]
fn a_digest_covers_numbers_and_switches_but_for_a_number_that_needs_no_right() {
    let reports: Vec<(String, Vec<ai6::providers::ProviderEntry>)> = vec![(
        "worker".to_owned(),
        vec![
            serde_json::from_value(json!({"id": "other", "name": "other", "version": "0",
                "digest": "", "kinds": ["ai6_source"], "schema": {"type": "object", "properties": {
                    "variable": {"type": "string", "x-secret-name": true},
                    "page": {"type": "integer"}, "port": {"type": "integer"},
                    "verify": {"type": "boolean"}, "wait": {"type": "array"}}}}))
            .unwrap(),
        ],
    )];
    let digest = |settings: Value| {
        let mut source = json!({"provider": "other", "variable": "A"});
        for (key, value) in settings.as_object().unwrap() {
            source[key] = value.clone();
        }
        let record = crate::rec(json!({"sources": {"s": source}}));
        let places = super::sent::places(ConfigRecord::Operation, &record, &reports);
        assert_eq!(places.len(), 1);
        places[0].digest()
    };
    assert_eq!(digest(json!({"page": 10})), digest(json!({"page": 20})));
    assert_eq!(
        digest(json!({"wait": [1, 0]})),
        digest(json!({"wait": [2, 0]}))
    );
    for (one, other) in [
        (json!({"port": 1}), json!({"port": 2})),
        (json!({"verify": true}), json!({"verify": false})),
        (json!({"page": 10}), json!({})),
        (json!({"page": 10}), json!({"page": ""})),
        (json!({"page": 10}), json!({"page": "a number"})),
        (json!({"port": 1}), json!({"port": "1"})),
    ] {
        assert_ne!(digest(one.clone()), digest(other.clone()), "{one} {other}");
    }
}

/// A record that another writer changed after it was judged is not stored over, whoever saves it.
#[tokio::test]
async fn what_was_judged_is_what_is_stored_for_every_writer() {
    let rig = rig().await;
    let source: Arc<dyn ConfigProvider> = rig.source.clone();
    let at = (ConfigRecord::Agent, &GLOBAL, "007");
    let agent =
        |address: &str| crate::rec(json!({"handler": "claude", "env": {"HTTPS_PROXY": address}}));
    for token in [&rig.served.viewer, &rig.served.operator] {
        let person = crate::identity::resolve_user(&rig.gateway, token)
            .await
            .map_err(|error| error.message)
            .unwrap();
        source
            .put(at.0, at.1, at.2, &agent("http://old.example"))
            .unwrap();
        let judged = super::check(
            &rig.gateway,
            &person,
            |_| "config:agent".to_owned(),
            (&source, &GLOBAL),
            vec![(at.0, at.2.to_owned(), agent("http://old.example"))],
        )
        .await
        .map_err(|error| error.message)
        .unwrap();
        let changed = agent("http://other.example");
        source.put(at.0, at.1, at.2, &changed).unwrap();
        let stored = crate::roster::store_beside(
            source.as_ref(),
            at,
            None,
            &agent("http://old.example"),
            (judged.kept, &judged.families),
        )
        .unwrap();
        assert!(stored.is_err(), "it is judged again");
        assert_eq!(
            source.definitions(at.0, at.1).unwrap().records[0].1,
            changed
        );
    }
}

/// A Source of a provider that no Station has is not passed over: it is listed, and Overview does not say that it read
/// everything.
#[tokio::test]
async fn a_source_no_station_describes_is_listed_and_the_check_is_not_whole() {
    let rig = rig().await;
    let overview = async || -> Value {
        reqwest::Client::new()
            .get(format!("{}/v1/user/attention", rig.served.base))
            .bearer_auth(&rig.served.viewer)
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap()
    };
    let coverage = |summary: &Value| {
        summary["coverage"]
            .as_array()
            .unwrap()
            .iter()
            .find(|read| read["source"] == "environment")
            .unwrap()
            .clone()
    };
    rig.seed(ConfigRecord::Operation, "G", &forge(json!({})));
    let read = coverage(&overview().await);
    assert_eq!(
        (&read["status"], &read["checked"]),
        (&json!("checked"), &json!(["all"]))
    );
    let mut gone = forge(json!({"token_variable": "GONE_TOKEN"}));
    gone["sources"]["issues"]["provider"] = json!("gone");
    rig.seed(ConfigRecord::Operation, "G", &gone);
    let summary = overview().await;
    let read = coverage(&summary);
    assert_eq!(read["status"], "partial", "{read}");
    assert!(
        !read["checked"].as_array().unwrap().contains(&json!("all")),
        "{read}"
    );
    assert_eq!(summary["complete"], false);
    let item = summary["items"]
        .as_array()
        .unwrap()
        .iter()
        .find(|item| item["kind"] == "source_undescribed")
        .unwrap();
    let detail = item["detail"].as_str().unwrap();
    assert!(
        detail.contains("sources.issues: its provider is not described by any Station"),
        "{detail}"
    );
}

/// An Agent whose route is checked before each start waits whatever pool serves it.
#[tokio::test]
async fn an_agent_with_a_checked_route_holds_back_its_runs() {
    let rig = rig().await;
    rig.seed(ConfigRecord::Pool, "gw", &account("team"));
    let mut agent = json!({"route": [{"handler": "claude", "pool": "gw",
        "env": {"ANTHROPIC_BASE_URL": "https://old.example"}}]});
    rig.seed(ConfigRecord::Agent, "007", &agent);
    assert!(listed(&rig, Waits::Runs).is_empty());
    agent["route"][0]["model_check"] = json!("models");
    rig.seed(ConfigRecord::Agent, "007", &agent);
    assert_eq!(listed(&rig, Waits::Runs).len(), 1);
}
