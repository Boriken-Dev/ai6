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

/// Saves with a yes to what stood in the record before, which `approves` names.
async fn approved(rig: &Rig, place: &Place, definition: &Value, approves: &str) -> Value {
    let answer = reqwest::Client::new()
        .put(format!(
            "{}/v1/user/roster/{}?confirm=true&approves={approves}",
            rig.served.base,
            place.path()
        ))
        .bearer_auth(&rig.served.operator)
        .json(definition)
        .send()
        .await
        .unwrap();
    assert_eq!(answer.status(), StatusCode::OK);
    answer.json().await.unwrap()
}

/// Saves and says yes to all that is asked, so the record is stored.
async fn saved(rig: &Rig, place: &Place, definition: &Value) -> Value {
    let (status, answer) = save(rig, &place.path(), definition, true, None).await;
    assert_eq!(status, StatusCode::OK, "{}: {answer}", place.path());
    let mut answer: Value = serde_json::from_str(&answer).unwrap();
    if let Some(approves) = answer["approves"].as_str() {
        answer = approved(rig, place, definition, approves).await;
    }
    assert_ne!(answer["applied"], false, "{answer}");
    for planted in [EARLIER, FIRST, SECOND] {
        assert!(!answer.to_string().contains(planted), "{answer}");
    }
    answer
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
    for place in &PLACES {
        let held = rig.source.definitions(place.record, &ConfigScope::Global);
        seen.push_str(&format!("{:?}", held.unwrap().records));
        let kept = rig
            .source
            .versions(place.record, &ConfigScope::Global, place.key)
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
            // What the gateway's own record asks to have confirmed holds the whole apply: each place needs one of its own.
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
        approved(&rig, place, &typed, approves).await;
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
