//! A credential typed into the settings of an Operation's Source, a Theater's transport or an Agent's handler, over the
//! gateway's routes: it is sealed as the record is saved, and no save, held, refused, raced or put back, loses it or
//! leaves it readable.

use ai6::directorates::registry::backend::*;
use ai6::{ConfigProvider, ConfigRecord, ConfigScope};
use axum::http::StatusCode;
use serde_json::{Value, json};

use crate::destination_tests::{ROLES, Rig, SECRET_RIGHTS, rig_over};
use crate::ha_tests::OwnSchema;

const EARLIER: &str = "open planted sesame";
const FIRST: &str = "planted-first-0451";
const SECOND: &str = "planted-second-9983";
const ADDRESS: &str = "https://a.example";

/// A place of a family that holds a provider's settings. Its provider's schema marks `opener`, whose name does not say
/// so, and leaves `password_note`, whose name does, a plain text.
struct Place {
    record: ConfigRecord,
    key: &'static str,
    around: fn(Value) -> Value,
    settings: &'static str,
    /// Whether it is in a list, whose entries have no name to find a held-back text by.
    listed: bool,
}

const PLACES: [Place; 4] = [
    Place {
        record: ConfigRecord::Operation,
        key: "G",
        around: |mut settings| {
            settings["provider"] = json!("tracker");
            json!({ "sources": { "desk": settings } })
        },
        settings: "/sources/desk",
        listed: false,
    },
    Place {
        record: ConfigRecord::Theater,
        key: "box",
        around: |settings| json!({"access": {"transport": {"provider": "link", "config": settings}}}),
        settings: "/access/transport/config",
        listed: false,
    },
    Place {
        record: ConfigRecord::Agent,
        key: "007",
        around: |settings| json!({"handler": "marked", "handler_settings": settings}),
        settings: "/handler_settings",
        listed: false,
    },
    Place {
        record: ConfigRecord::Agent,
        key: "008",
        around: |settings| {
            json!({"route": [{"handler": "claude"},
            {"handler": "marked", "handler_settings": settings}]})
        },
        settings: "/route/1/handler_settings",
        listed: true,
    },
];

impl Place {
    fn holding(&self, opener: impl Into<Value>) -> Value {
        (self.around)(json!({
            "opener": opener.into(), "password_note": "ask the desk", "remote": ADDRESS
        }))
    }

    fn path(&self) -> String {
        format!("{}/{}", self.record.name(), self.key)
    }

    fn opener(&self, record: &Value) -> Value {
        record.pointer(self.settings).unwrap()["opener"].clone()
    }

    fn stored(&self, rig: &Rig) -> Value {
        rig.stored(self.record, self.key)
    }

    fn is_stored(&self, rig: &Rig) -> bool {
        let held = rig.source.definitions(self.record, &ConfigScope::Global);
        held.unwrap().records.iter().any(|(key, _)| key == self.key)
    }
}

/// A record of each family that reads a secret, or holds a provider's settings that none is read into, with a value in
/// one of them, and the place of that value.
type Holding = (
    ConfigRecord,
    &'static str,
    fn(Value) -> (Value, &'static str),
);

const INLINE: [Holding; 9] = [
    (ConfigRecord::SecretProvider, "v", |value| {
        (json!({"provider": "vault", "unlock": value}), "unlock")
    }),
    (ConfigRecord::Pool, "gw", |value| {
        (
            json!({"handler": "claude", "allow_inline_credentials": true, "account": {"a": {
                "provider": "gateway_accounts", "kind": "test-gateway",
                "settings": {"base_url": ADDRESS, "api_key": value}}}}),
            "account.a.settings.api_key",
        )
    }),
    (ConfigRecord::Operation, "G", |value| {
        (
            json!({"sources": {"desk": {"provider": "tracker", "opener": value}}}),
            "sources.desk.opener",
        )
    }),
    (ConfigRecord::Operation, "H", |value| {
        (
            json!({"workspace": {"provider": "vaulted", "settings": {"token": value}}}),
            "workspace.settings.token",
        )
    }),
    (ConfigRecord::Theater, "box", |value| {
        (
            json!({"access": {"transport": {"provider": "link", "config": {"opener": value}}}}),
            "access.transport.config.opener",
        )
    }),
    (ConfigRecord::Agent, "007", |value| {
        (
            json!({"handler": "marked", "handler_settings": {"opener": value}}),
            "handler_settings.opener",
        )
    }),
    // In a setting nothing says is a credential.
    (ConfigRecord::Agent, "009", |value| {
        (
            json!({"handler": "marked", "handler_settings": {"remote": value}}),
            "handler_settings.remote",
        )
    }),
    (ConfigRecord::Agent, "008", |value| {
        (
            json!({"route": [{"handler": "claude"},
                {"handler": "acp", "handler_settings": {"env": {"MODE": value}}}]}),
            "route.1.handler_settings.env.MODE",
        )
    }),
    (ConfigRecord::Unex, "settings", |value| {
        (
            json!({"directory": "ldap", "directory_config": {"url": ADDRESS, "bind_password": value}}),
            "directory_config.bind_password",
        )
    }),
];

/// The secret `text` as the `inline` provider's.
fn inline(text: &str) -> Value {
    json!({"provider": "inline", "value": text})
}

/// A rig whose Station can seal, on SQLite and, where a server is named, on PostgreSQL.
async fn on_every_store() -> Vec<(Rig, Option<OwnSchema>)> {
    let roles = roles();
    let mut rigs = vec![(rig_over(&roles, None, true).await, None)];
    match OwnSchema::new() {
        Some(schema) => {
            let rig = rig_over(&roles, Some(&schema.location()), true).await;
            rigs.push((rig, Some(schema)));
        }
        None => eprintln!("skipped the PostgreSQL case: AI6_TEST_POSTGRES_URL is not set"),
    }
    rigs
}

/// The operator may manage every record these tests write.
fn roles() -> String {
    format!(
        "{ROLES}{SECRET_RIGHTS}\n[[rule]]\nsubject = \"person:operator-007\"\nscope = \"config:theater\"\nrole = \"managers\"\n"
    )
}

/// One save of `definition`, on the revision `on` when given; its status and answer.
async fn save(
    rig: &Rig,
    path: &str,
    definition: &Value,
    confirm: bool,
    on: Option<&str>,
) -> (StatusCode, String) {
    let mut request = reqwest::Client::new()
        .put(format!(
            "{}/v1/user/roster/{path}?confirm={confirm}",
            rig.served.base
        ))
        .bearer_auth(&rig.served.operator)
        .json(definition);
    if let Some(revision) = on {
        request = request.header("if-match", format!("\"{revision}\""));
    }
    let answer = request.send().await.unwrap();
    (answer.status(), answer.text().await.unwrap())
}

async fn saved(rig: &Rig, place: &Place, definition: &Value) -> Value {
    let (status, answer) = save(rig, &place.path(), definition, true, None).await;
    assert_eq!(status, StatusCode::OK, "{}: {answer}", place.path());
    for planted in [EARLIER, FIRST, SECOND] {
        assert!(!answer.contains(planted), "{answer}");
    }
    serde_json::from_str(&answer).unwrap()
}

/// The versions the history shows of a record, newest first.
async fn versions(rig: &Rig, place: &Place) -> Vec<Value> {
    let answer = reqwest::Client::new()
        .get(format!(
            "{}/v1/user/resources/{}/history",
            rig.served.base,
            place.path()
        ))
        .bearer_auth(&rig.served.operator)
        .send()
        .await
        .unwrap();
    assert_eq!(answer.status(), StatusCode::OK);
    let answer: Value = answer.json().await.unwrap();
    let versions = answer["versions"].as_array().unwrap();
    versions
        .iter()
        .map(|version| version["definition"].clone())
        .collect()
}

/// The `[secret]` records, by name, and whether each is retired.
fn secrets(rig: &Rig) -> Vec<(String, bool)> {
    let held = rig
        .source
        .definitions(ConfigRecord::Secret, &ConfigScope::Global);
    held.unwrap()
        .records
        .into_iter()
        .map(|(name, record)| {
            let retired = record
                .get("retired")
                .is_some_and(|retired| bool::try_from(retired).unwrap());
            (name, retired)
        })
        .collect()
}

fn asked(rig: &Rig) -> usize {
    let held = rig.served.registry.sealed_revisions().unwrap();
    held.keys()
        .filter(|name| name.starts_with("secret-request/"))
        .count()
}

/// Everything the configuration store, its history, the audit and the Registry's files hold in the clear.
fn readable(rig: &Rig) -> String {
    let mut seen = crate::controls::tests::text_below(rig.served.directory.path());
    let places = PLACES.iter().map(|place| (place.record, place.key));
    for (record, key) in places.chain(INLINE.map(|(record, key, _)| (record, key))) {
        let held = rig.source.definitions(record, &ConfigScope::Global);
        seen.push_str(&format!("{:?}", held.unwrap().records));
        let kept = rig
            .source
            .versions(record, &ConfigScope::Global, key)
            .unwrap();
        for version in kept {
            seen.push_str(&version.definition.text());
        }
    }
    let held = rig
        .source
        .definitions(ConfigRecord::Secret, &ConfigScope::Global);
    seen.push_str(&format!("{:?}", held.unwrap().records));
    for row in rig.served.registry.list_audit(500).unwrap() {
        seen.push_str(&format!("{row:?}"));
    }
    seen
}

fn assert_nothing_readable(rig: &Rig) {
    let seen = readable(rig);
    for planted in [EARLIER, FIRST, SECOND] {
        assert!(!seen.contains(planted), "{seen}");
    }
}

#[tokio::test]
async fn a_typed_credential_is_sealed_and_no_version_of_the_record_holds_one() {
    for (rig, _schema) in on_every_store().await {
        for place in &PLACES {
            // Two versions from before, with a credential that neither its name nor its shape gives away.
            for remote in ["https://older.example", ADDRESS] {
                let mut before = place.holding(EARLIER);
                before.pointer_mut(place.settings).unwrap()["remote"] = json!(remote);
                rig.seed(place.record, place.key, &before);
            }
            assert!(
                readable(&rig).contains(EARLIER),
                "the name `opener` says nothing"
            );
            let answer = saved(&rig, place, &place.holding(FIRST)).await;
            let stored = place.stored(&rig);
            let reference = place.opener(&stored);
            let name = reference["secret"].as_str().unwrap().to_owned();
            let steps = place.settings[1..].replace('/', ".");
            let stem = format!("{}.{}.{steps}.opener.", place.record.name(), place.key);
            assert!(name.starts_with(&stem), "{name}");
            assert_eq!(rig.sealed(&reference), FIRST);
            assert_eq!(
                stored.pointer(place.settings).unwrap()["password_note"],
                "ask the desk",
                "the provider's schema decides, not the name"
            );
            let sealed = answer["sealed"].as_array().unwrap();
            assert_eq!(sealed.len(), 1, "{answer}");
            assert_eq!(sealed[0]["record"], place.path());
            assert_eq!(sealed[0]["key"], format!("{steps}.opener"));
            assert_eq!(sealed[0]["secret"], json!(name));
            assert_nothing_readable(&rig);
            let kept = versions(&rig, place).await;
            assert!(kept.len() >= 3, "the versions stay: {kept:?}");
            assert!(
                format!("{kept:?}").contains("https://older.example"),
                "and so does the rest of each"
            );
            let audited = rig.served.registry.list_audit(200).unwrap();
            for (action, target) in [
                ("secret.request", format!("put global {name}")),
                ("roster.update", format!("secret {name}")),
            ] {
                assert!(
                    audited
                        .iter()
                        .any(|row| row.action == action && row.target.contains(&target)),
                    "{action} {target}: {audited:?}"
                );
            }
            // Read and written back it stays as it is, and asks nothing more.
            let before = asked(&rig);
            saved(&rig, place, &stored).await;
            assert_eq!(place.stored(&rig), stored);
            assert_eq!(asked(&rig), before);
        }
    }
}

#[tokio::test]
async fn of_two_saves_at_once_the_record_names_the_credential_of_one() {
    for (rig, _schema) in on_every_store().await {
        for place in &PLACES {
            saved(&rig, place, &place.holding(json!({"secret": "team"}))).await;
            let page = reqwest::Client::new()
                .get(format!(
                    "{}/v1/user/roster/{}",
                    rig.served.base,
                    place.record.name()
                ))
                .bearer_auth(&rig.served.operator);
            let page: Value = page.send().await.unwrap().json().await.unwrap();
            let read = page["records"].as_array().unwrap().iter();
            let read = read.clone().find(|record| record["key"] == place.key);
            let revision = read.unwrap()["revision"].as_str().unwrap().to_owned();
            // Both on the revision they read, then both on none.
            for on in [Some(revision.as_str()), None] {
                let path = place.path();
                let (first, second) = (place.holding(FIRST), place.holding(SECOND));
                let (one, two) = tokio::join!(
                    save(&rig, &path, &first, true, on),
                    save(&rig, &path, &second, true, on),
                );
                let mut kept = Vec::new();
                for ((status, answer), typed) in [(one, FIRST), (two, SECOND)] {
                    assert!(
                        [StatusCode::OK, StatusCode::CONFLICT].contains(&status),
                        "{path}: {status} {answer}"
                    );
                    if status == StatusCode::OK {
                        kept.push(typed);
                    }
                }
                assert!(!kept.is_empty(), "{path}: one of them is stored");
                assert!(on.is_none() || kept.len() == 1, "{path}: {kept:?}");
                let reference = place.opener(&place.stored(&rig));
                assert!(kept.contains(&rig.sealed(&reference).as_str()), "{path}");
                // The other's secret is left for the sweep, never live beside it.
                let live: Vec<String> = secrets(&rig)
                    .into_iter()
                    .filter(|(name, retired)| {
                        !retired && name.starts_with(&format!("{}.{}.", place.record, place.key))
                    })
                    .map(|(name, _)| name)
                    .collect();
                assert_eq!(live, [reference["secret"].as_str().unwrap()], "{path}");
                assert_nothing_readable(&rig);
            }
        }
    }
}

#[tokio::test]
async fn a_held_save_stores_and_asks_nothing_until_it_is_confirmed() {
    for (rig, _schema) in on_every_store().await {
        for place in &PLACES {
            // What the gateway's own record loosens holds the whole apply; each place needs one of its own.
            let unex = json!({"secret_fields": ["bind_password"],
                "directory_config": {"url": "ldaps://dc", "bind_password": "of the gateway"}});
            let records = json!([
                {"kind": place.record.name(), "key": place.key, "definition": place.holding(FIRST)},
                {"kind": "unex", "key": "settings", "definition": unex}]);
            let (requests, held) = (asked(&rig), secrets(&rig));
            for confirm in [false, true] {
                let answer = reqwest::Client::new()
                    .post(format!("{}/v1/user/resources/apply", rig.served.base))
                    .bearer_auth(&rig.served.operator)
                    .json(&json!({"confirm": confirm, "records": records}))
                    .send()
                    .await
                    .unwrap();
                let status = answer.status();
                let answer = answer.text().await.unwrap();
                assert_eq!(status, StatusCode::OK, "{answer}");
                assert!(!answer.contains(FIRST), "{answer}");
                let answer: Value = serde_json::from_str(&answer).unwrap();
                assert_eq!(answer["applied"], confirm, "{answer}");
                assert_nothing_readable(&rig);
                if confirm {
                    let reference = place.opener(&place.stored(&rig));
                    assert_eq!(rig.sealed(&reference), FIRST);
                } else {
                    assert!(!place.is_stored(&rig));
                    assert_eq!((asked(&rig), secrets(&rig)), (requests, held.clone()));
                }
            }
            rig.source
                .remove(ConfigRecord::Unex, &ConfigScope::Global, "settings")
                .unwrap();
        }
        // An Agent's own save waits for a yes to the proxy that stood in it.
        let place = &PLACES[2];
        let proxied = |opener: Value| {
            let mut agent = place.holding(opener);
            agent["env"] = json!({"HTTPS_PROXY": "http://old.example"});
            agent
        };
        rig.seed(place.record, place.key, &proxied(json!({"secret": "team"})));
        let (requests, held) = (asked(&rig), secrets(&rig));
        let typed = proxied(json!(SECOND));
        let (status, answer) = save(&rig, &place.path(), &typed, false, None).await;
        assert_eq!(status, StatusCode::OK, "{answer}");
        let answer: Value = serde_json::from_str(&answer).unwrap();
        assert_eq!(answer["applied"], false, "{answer}");
        assert_eq!(place.opener(&place.stored(&rig))["secret"], "team");
        assert_eq!((asked(&rig), secrets(&rig)), (requests, held));
        assert_nothing_readable(&rig);
        let approves = answer["approves"].as_str().unwrap();
        let path = format!(
            "{}/v1/user/roster/{}?confirm=true&approves={approves}",
            rig.served.base,
            place.path()
        );
        let answer = reqwest::Client::new()
            .put(path)
            .bearer_auth(&rig.served.operator)
            .json(&typed)
            .send()
            .await
            .unwrap();
        assert_eq!(answer.status(), StatusCode::OK);
        assert_eq!(rig.sealed(&place.opener(&place.stored(&rig))), SECOND);
        assert_nothing_readable(&rig);
    }
}

#[tokio::test]
async fn a_refused_save_leaves_the_stored_credential_and_nothing_of_the_typed_one() {
    for (rig, _schema) in on_every_store().await {
        for place in &PLACES {
            saved(&rig, place, &place.holding(FIRST)).await;
            let stored = place.stored(&rig);
            let live = |rig: &Rig| {
                let mut held = secrets(rig);
                held.retain(|(_, retired)| !retired);
                held
            };
            let before = live(&rig);
            // Refused as it is stored, once the credential was asked sealed: the record is no longer what was read.
            let typed = place.holding(SECOND);
            let (status, answer) = save(&rig, &place.path(), &typed, true, Some("0")).await;
            assert_eq!(status, StatusCode::CONFLICT, "{answer}");
            assert!(!answer.contains(SECOND), "{answer}");
            assert_eq!(place.stored(&rig), stored);
            assert_eq!(live(&rig), before, "no secret of it is live");
            assert_eq!(rig.sealed(&place.opener(&stored)), FIRST);
            assert_nothing_readable(&rig);
        }
    }
    // With no Station to seal it, and for a person without the right to the secrets.
    let theater = "\n[[rule]]\nsubject = \"person:operator-007\"\nscope = \"config:theater\"\nrole = \"managers\"\n";
    for (roles, seals, refused) in [
        (roles(), false, StatusCode::UNPROCESSABLE_ENTITY),
        (format!("{ROLES}{theater}"), true, StatusCode::FORBIDDEN),
    ] {
        let rig = rig_over(&roles, None, seals).await;
        for place in &PLACES {
            let stored = place.holding(json!({"secret": "team"}));
            rig.seed(place.record, place.key, &stored);
            let typed = place.holding(FIRST);
            let (status, answer) = save(&rig, &place.path(), &typed, true, None).await;
            assert_eq!(status, refused, "{answer}");
            assert!(!answer.contains(FIRST), "{answer}");
            assert_eq!(place.stored(&rig), stored);
        }
        assert!(secrets(&rig).is_empty() && asked(&rig) == 0);
        assert_nothing_readable(&rig);
    }
}

#[tokio::test]
async fn an_older_version_put_back_names_its_credential_again_or_is_refused() {
    for (rig, _schema) in on_every_store().await {
        for place in &PLACES {
            rig.seed(place.record, place.key, &place.holding(EARLIER));
            saved(&rig, place, &place.holding(FIRST)).await;
            let first = place.opener(&place.stored(&rig));
            assert_eq!(rig.sealed(&first), FIRST);
            saved(&rig, place, &place.holding(SECOND)).await;
            let second = place.opener(&place.stored(&rig));
            assert_eq!(rig.sealed(&second), SECOND);
            let is_retired = |secret: &Value| {
                let held = secrets(&rig);
                let found = held.iter().find(|(name, _)| secret["secret"] == **name);
                found.unwrap().1
            };
            assert!(is_retired(&first) && !is_retired(&second));

            // The version that named the first credential: its secret is live again, and the second's is retired.
            let kept = versions(&rig, place).await;
            let older = kept
                .iter()
                .find(|version| place.opener(version) == first)
                .unwrap();
            saved(&rig, place, older).await;
            assert_eq!(place.opener(&place.stored(&rig)), first);
            assert!(!is_retired(&first) && is_retired(&second));
            assert_eq!(rig.sealed(&first), FIRST);

            // The version from before it was sealed says nothing of its text: what is stored stays, never the text
            // `<redacted>`. An entry of a list has no name to find its credential by, so there the save is refused.
            let oldest = kept.last().unwrap();
            assert_eq!(place.opener(oldest), "<redacted>");
            let (status, answer) = save(&rig, &place.path(), oldest, true, None).await;
            let expected = if place.listed {
                StatusCode::UNPROCESSABLE_ENTITY
            } else {
                StatusCode::OK
            };
            assert_eq!(status, expected, "{answer}");
            assert_eq!(place.opener(&place.stored(&rig)), first);

            // Once the second's value is on its way out, or gone, the version that names it is refused.
            let name = second["secret"].as_str().unwrap();
            let leaving = rig.stored(ConfigRecord::Secret, name);
            let mut asked_out = leaving.clone();
            asked_out["remove_request"] = json!("0badc0de");
            rig.seed(ConfigRecord::Secret, name, &asked_out);
            for gone in [false, true] {
                if gone {
                    rig.source
                        .remove(ConfigRecord::Secret, &ConfigScope::Global, name)
                        .unwrap();
                }
                let (status, answer) = save(
                    &rig,
                    &place.path(),
                    &place.holding(second.clone()),
                    true,
                    None,
                )
                .await;
                assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{answer}");
                assert!(answer.contains("type the credential again"), "{answer}");
                assert_eq!(place.opener(&place.stored(&rig)), first);
            }
            assert_nothing_readable(&rig);
        }
    }
}

#[tokio::test]
async fn no_record_takes_an_inline_secret_and_nothing_keeps_its_text() {
    for (rig, _schema) in on_every_store().await {
        for (record, key, holding) in &INLINE {
            for typed in [
                inline(FIRST),
                json!({"provider": "inline", "key": "k", "value": FIRST}),
            ] {
                let (definition, place) = holding(typed);
                let path = format!("{}/{key}", record.name());
                let refusals = rig.refusals();
                let (status, answer) = save(&rig, &path, &definition, true, None).await;
                assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{path}: {answer}");
                for said in [place, "takes no `inline` secret", "name a stored secret"] {
                    assert!(answer.contains(said), "{path}: {answer}");
                }
                assert!(!answer.contains(FIRST), "{path}: {answer}");
                assert_eq!(rig.refusals(), refusals + 1, "{path}: it is audited");
                for dry_run in [true, false] {
                    let answer = reqwest::Client::new()
                        .post(format!("{}/v1/user/resources/apply", rig.served.base))
                        .bearer_auth(&rig.served.operator)
                        .json(&json!({"dry_run": dry_run, "confirm": true, "records": [
                            {"kind": record.name(), "key": key, "definition": definition}]}))
                        .send()
                        .await
                        .unwrap();
                    let answer = answer.text().await.unwrap();
                    assert!(
                        answer.contains("takes no `inline` secret") && !answer.contains(FIRST),
                        "{path}: {answer}"
                    );
                }
                let held = rig.source.definitions(*record, &ConfigScope::Global);
                assert!(
                    held.unwrap().records.iter().all(|(held, _)| held != key),
                    "{path}: nothing is stored"
                );
            }
        }
        assert_nothing_readable(&rig);
        assert_eq!(asked(&rig), 0, "and nothing is sealed");
    }
}

/// A record that holds an `inline` secret from before is read without its text, on its page, in its history and in what
/// the Station's policy says of it.
#[tokio::test]
async fn an_inline_secret_stored_before_is_shown_nowhere_and_its_place_is_said() {
    for (rig, _schema) in on_every_store().await {
        for (record, key, holding) in &INLINE {
            let (definition, place) = holding(inline(EARLIER));
            rig.seed(*record, key, &definition);
            let read = async |path: String| {
                let answer = reqwest::Client::new()
                    .get(format!("{}/v1/user/{path}", rig.served.base))
                    .bearer_auth(&rig.served.operator)
                    .send()
                    .await
                    .unwrap();
                assert_eq!(answer.status(), StatusCode::OK, "{path}");
                answer.text().await.unwrap()
            };
            let family = record.name();
            let page = read(format!("roster/{family}")).await;
            let history = read(format!("resources/{family}/{key}/history")).await;
            for shown in [&page, &history] {
                assert!(!shown.contains(EARLIER), "{family}/{key}: {shown}");
                assert!(shown.contains("inline"), "{family}/{key}: {shown}");
            }
            // The gateway's own record and a pool's have a rule of their own, beside this one.
            if ![ConfigRecord::Unex, ConfigRecord::Pool].contains(record) {
                assert!(
                    page.contains(&format!("{family}.{key}.{place}")),
                    "{family}/{key}: {page}"
                );
            }
        }
    }
}

/// A key of an open table, which no schema declares, is a credential when its name says so: typed, it is sealed when
/// the record is saved; stored before, it is shown to nobody and said until the record is saved.
#[tokio::test]
async fn a_credential_in_an_open_table_is_sealed_by_its_name() {
    let agent = |key: Value| {
        json!({"handler": "acp", "handler_settings": {"command": "agent", "token_file": "a/file",
            "env": {"OPENAI_API_KEY": key, "LOG_LEVEL": "debug", "TOKEN_BUDGET": "9"}}})
    };
    let roles = format!(
        "{}\n[role.readers]\nactions = [\"config.read\", \"roster.read\"]\n\
         [[rule]]\nsubject = \"person:viewer-007\"\nscope = \"config:agent\"\nrole = \"readers\"\n\
         [[rule]]\nsubject = \"person:viewer-007\"\nscope = \"config:roster\"\nrole = \"readers\"\n",
        roles()
    );
    let mut rigs = vec![(rig_over(&roles, None, true).await, None)];
    if let Some(schema) = OwnSchema::new() {
        let rig = rig_over(&roles, Some(&schema.location()), true).await;
        rigs.push((rig, Some(schema)));
    }
    for (rig, _schema) in rigs {
        rig.seed(ConfigRecord::Agent, "007", &agent(json!(EARLIER)));
        let page = async || -> Value {
            let page = reqwest::Client::new()
                .get(format!("{}/v1/user/roster/agent", rig.served.base))
                .bearer_auth(&rig.served.viewer);
            page.send().await.unwrap().json().await.unwrap()
        };
        let shown = page().await;
        assert_eq!(
            shown["records"][0]["definition"],
            agent(json!("<redacted>")),
            "{shown}"
        );
        let said = shown["records"][0]["settings_differ"].to_string();
        assert!(
            said.contains("agent.007.handler_settings.env.OPENAI_API_KEY"),
            "{shown}"
        );
        assert!(!said.contains("TOKEN_BUDGET") && !said.contains("token_file"));

        let (status, answer) = save(&rig, "agent/007", &agent(json!(FIRST)), true, None).await;
        assert_eq!(status, StatusCode::OK, "{answer}");
        assert!(!answer.contains(FIRST), "{answer}");
        let stored = rig.stored(ConfigRecord::Agent, "007");
        let reference = stored["handler_settings"]["env"]["OPENAI_API_KEY"].clone();
        assert_eq!(rig.sealed(&reference), FIRST);
        assert_eq!(stored, agent(reference), "the rest is as it was typed");
        assert_nothing_readable(&rig);

        // What is sent back as it was shown keeps the credential, and nothing is left to say.
        let (status, answer) = save(&rig, "agent/007", &stored, true, None).await;
        assert_eq!(status, StatusCode::OK, "{answer}");
        assert_eq!(rig.stored(ConfigRecord::Agent, "007"), stored);
        let shown = page().await;
        assert!(
            shown["records"][0].get("settings_differ").is_none(),
            "{shown}"
        );
    }
}

/// A gateway over configuration files takes no edit, so a typed credential reaches neither the files nor a request.
#[tokio::test]
async fn a_configuration_of_files_takes_no_typed_credential() {
    use std::sync::Arc;

    let directory = crate::controls::tests::CaseDir::new();
    let file = directory.path().join("agents.toml");
    let before = "[agent.007]\nhandler = \"marked\"\n\n[agent.007.handler_settings]\ntoken = { secret = \"team\" }\n";
    std::fs::write(&file, before).unwrap();
    let source = Arc::new(ai6::FileProvider::new(directory.path()));
    let served =
        crate::controls::tests::served_configured(&roles(), Some(source), None, |gateway| gateway)
            .await;
    let answer = reqwest::Client::new()
        .put(format!("{}/v1/user/roster/agent/007", served.base))
        .bearer_auth(&served.operator)
        .json(&json!({"handler": "marked", "handler_settings": {"token": FIRST}}))
        .send()
        .await
        .unwrap();
    assert!(answer.status().is_client_error(), "{}", answer.status());
    let answer = answer.text().await.unwrap();
    assert!(!answer.contains(FIRST), "{answer}");
    let listed: Vec<_> = std::fs::read_dir(directory.path())
        .unwrap()
        .map(|entry| entry.unwrap().file_name())
        .collect();
    assert_eq!(listed, ["agents.toml"]);
    assert_eq!(std::fs::read_to_string(&file).unwrap(), before);
    let held = served.registry.sealed_revisions().unwrap();
    assert!(held.keys().all(|name| !name.starts_with("secret-request/")));
    let audited = served.registry.list_audit(200).unwrap();
    assert!(
        audited
            .iter()
            .all(|row| !format!("{row:?}").contains(FIRST))
    );
}
