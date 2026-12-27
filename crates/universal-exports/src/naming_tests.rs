use std::sync::Arc;

use ai6::{ConfigProvider, ConfigRecord, ConfigScope, SqlProvider};
use axum::http::StatusCode;
use serde_json::{Value, json};

use super::{asked, names_in, read, resolved, write_mark};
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
    for scope in ["loadout", "overlay"] {
        rule("operator-007", scope);
    }
    for scope in [
        "roster",
        "pool",
        "secret_provider",
        "unex",
        "loadout",
        "overlay",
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

    async fn with_right(&self, path: &str, definition: &Value) {
        let (status, answer) = self.put_as(&self.served.viewer, path, definition).await;
        assert_eq!(status, StatusCode::OK, "{answer}");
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
        json!({"route": [{"handler": "claude"}, {"handler": "claude", "secrets": [MOVED]}]});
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

#[test]
fn a_loadouts_environment_and_servers_are_where_its_secrets_go() {
    let held = json!({"secrets": ["team"], "env": {"A": "b"}, "mcp": ["files"], "accept": []});
    let needed = |change: &dyn Fn(&mut Value)| {
        let mut sent = held.clone();
        change(&mut sent);
        let (sent, held) = (crate::rec(sent), crate::rec(held.clone()));
        asked(ConfigRecord::Loadout, &sent, Some(&held)).1.len()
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
    let agents = [
        (
            "007".to_owned(),
            crate::rec(json!({"aliases": ["Bond"], "route": [{"handler": "a"}], "env": {"A": "1", "B": "1"}})),
        ),
        ("loop".to_owned(), crate::rec(json!({"extends": "loop"}))),
    ]
    .into();
    let whole = |definition: Value| {
        serde_json::to_value(resolved(&crate::rec(definition), &agents)).unwrap()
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
                crate::rec(json!({ "secrets": secrets })),
            )],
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
        assert!(write_mark(source, &marks[0]).unwrap());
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

#[test]
fn the_check_reads_and_marks_alike_on_sqlite_and_postgresql() {
    let directory = CaseDir::new();
    let location = format!("sqlite:{}", directory.path().join("roster.db").display());
    asks_and_marks(&SqlProvider::open(&location).unwrap());
    match crate::ha_tests::OwnSchema::new() {
        Some(schema) => asks_and_marks(&SqlProvider::open(&schema.location()).unwrap()),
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
                crate::rec(json!({ "secrets": secrets })),
            )],
        )
        .unwrap();
        assert_eq!(found.asked.len(), needed);
    }
}
