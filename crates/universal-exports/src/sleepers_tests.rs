//! Sleepers through the gateway: the list, authorize, revoke and run now.

use std::sync::Arc;
use std::time::Duration;

use ai6::directorates::m::roster::{Operation, Roster};
use ai6::directorates::registry::backend::*;
use ai6::{MemoryProvider, Sleeper};
use serde_json::{Value, json};

use crate::controls::tests::{Served, served_with_roster};

fn nightly() -> Sleeper {
    Sleeper {
        schedule: "0 3 * * *".to_owned(),
        title: "Update dependencies".to_owned(),
        prompt: "Update the lockfile.".to_owned(),
        agent: None,
        role: Some("maintenance".to_owned()),
        priority: 0,
        stations: Vec::new(),
        standing: false,
        resume: false,
        on: None,
        sweep: None,
        loadouts: Vec::new(),
    }
}

fn roster(sleepers: &[(&str, Sleeper)]) -> Roster {
    let mut operation = Operation::new("G");
    for (name, sleeper) in sleepers {
        operation
            .sleepers
            .insert((*name).to_owned(), sleeper.clone());
    }
    Roster::builder().operation(operation).build().unwrap()
}

struct Fixture {
    served: Served,
    source: Arc<MemoryProvider>,
}

async fn fixture(sleepers: &[(&str, Sleeper)]) -> Fixture {
    let source = Arc::new(MemoryProvider::new(roster(sleepers)));
    let served = served_with_roster(crate::controls::tests::ROLES, Some(source.clone())).await;
    Fixture { served, source }
}

impl Fixture {
    async fn send(&self, token: &str, method: &str, path: &str, body: Value) -> (u16, Value) {
        let client = reqwest::Client::new();
        let url = format!("{}/v1/user/operations/{path}", self.served.base);
        let request = match method {
            "GET" => client.get(url),
            _ => client.post(url).json(&body),
        };
        let response = request.bearer_auth(token).send().await.unwrap();
        let status = response.status().as_u16();
        (status, response.json().await.unwrap_or(Value::Null))
    }

    async fn post(&self, path: &str, body: Value) -> (u16, Value) {
        self.send(&self.served.operator, "POST", path, body).await
    }

    async fn list(&self) -> Value {
        let (status, body) = self
            .send(&self.served.viewer, "GET", "G/sleepers", Value::Null)
            .await;
        assert_eq!(status, 200, "{body}");
        body["sleepers"][0].clone()
    }

    fn audited(&self, action: &str) -> bool {
        self.served
            .registry
            .audit_records()
            .unwrap()
            .iter()
            .any(|record| record.action == action)
    }
}

#[tokio::test]
async fn the_list_shows_what_recurs_when_it_fires_next_and_the_last_mission() {
    let fixture = fixture(&[("deps", nightly())]).await;
    let waiting = fixture.list().await;
    assert_eq!(waiting["name"], "deps");
    assert_eq!(waiting["trigger"], "schedule");
    assert_eq!(waiting["schedule"], "0 3 * * *");
    assert_eq!(waiting["authorization"], "waiting");
    assert_eq!(waiting["enabled"], true);
    assert!(waiting["next_window"].as_i64().unwrap() > 0);
    assert!(waiting["last"].is_null());

    let registry = &fixture.served.registry;
    registry
        .authorize_sleeper("G", "deps", &nightly(), "operator", 1)
        .unwrap();
    assert_eq!(fixture.list().await["authorization"], "authorized");
    let window = ai6::window_of;
    let _ = window;
    registry
        .fire_sleeper("G", "deps", &nightly(), 1_792_897_200, "hq")
        .unwrap();
    let fired = fixture.list().await;
    assert_eq!(fired["last"]["window"], "20261025T0300Z");
    assert_eq!(fired["last"]["state"], "new");
    assert!(
        fired["last"]["mission_id"]
            .as_str()
            .is_some_and(|id| !id.is_empty())
    );
    assert!(
        fired["last"]["handle"]
            .as_str()
            .unwrap()
            .starts_with("G-deps")
    );

    // An edit shows as unauthorized, and an operator's stop as disabled.
    let edited = Sleeper {
        title: "Update everything".to_owned(),
        ..nightly()
    };
    fixture.source.replace(roster(&[("deps", edited)]));
    assert_eq!(fixture.list().await["authorization"], "changed");
    registry
        .set_sleeper_disabled("G", "deps", true, "operator", 2)
        .unwrap();
    assert_eq!(fixture.list().await["enabled"], false);
}

/// A roster whose Agent `007` holds only the role `held`.
fn pinned_roster(sleeper: Sleeper, held: &str) -> Roster {
    let mut operation = Operation::new("G");
    operation.roster = vec!["007".to_owned()];
    operation.sleepers.insert("deps".to_owned(), sleeper);
    let mut agent = ai6::Agent::new("007");
    agent.roles = vec![held.to_owned()];
    Roster::builder()
        .operation(operation)
        .agent(agent)
        .build()
        .unwrap()
}

fn pinned() -> Sleeper {
    Sleeper {
        agent: Some("007".to_owned()),
        role: Some("intake".to_owned()),
        ..nightly()
    }
}

#[tokio::test]
async fn authorizing_a_sleeper_whose_pinned_agent_does_not_qualify_is_refused_with_the_reason() {
    let source = Arc::new(MemoryProvider::new(pinned_roster(pinned(), "review")));
    let served = served_with_roster(crate::controls::tests::ROLES, Some(source.clone())).await;
    let fixture = Fixture { served, source };
    let listed = fixture.list().await;
    let problem = listed["pin_problem"].as_str().unwrap();
    assert!(
        problem.contains("Agent 007")
            && problem.contains("does not hold role intake")
            && problem.contains("it holds: review"),
        "{listed}"
    );

    let (status, body) = fixture.post("G/sleepers/deps/authorize", json!({})).await;
    assert_eq!(status, 422, "{body}");
    let said = body["error"].as_str().unwrap();
    assert!(
        said.contains("sleeper deps its pin is unqualified: Agent 007")
            && said.contains("does not hold role intake")
            && said.contains("it holds: review"),
        "{body}"
    );
    assert!(
        fixture
            .served
            .registry
            .sleeper_authorization("G", "deps")
            .unwrap()
            .is_none(),
        "nothing was stored"
    );
    assert!(!fixture.audited("sleeper.authorize"));

    // Once the Agent holds the role again the same route approves it.
    let qualified = pinned_roster(pinned(), "intake");
    fixture.source.replace(qualified);
    assert!(fixture.list().await["pin_problem"].is_null());
    assert_eq!(
        fixture.post("G/sleepers/deps/authorize", json!({})).await.0,
        200
    );
}

#[tokio::test]
async fn an_event_sleeper_shows_its_trigger_and_no_next_window() {
    let on_event = Sleeper {
        schedule: String::new(),
        on: Some("source:github:check_failed".to_owned()),
        ..nightly()
    };
    let fixture = fixture(&[("ci", on_event)]).await;
    let view = fixture.list().await;
    assert_eq!(view["trigger"], "event");
    assert_eq!(view["on"], "source:github:check_failed");
    assert!(view["next_window"].is_null());
}

#[tokio::test]
async fn authorize_and_revoke_need_control_and_are_audited() {
    let fixture = fixture(&[("deps", nightly())]).await;
    let viewer = &fixture.served.viewer;
    for verb in ["authorize", "revoke", "fire"] {
        let (status, _) = fixture
            .send(
                viewer,
                "POST",
                &format!("G/sleepers/deps/{verb}"),
                json!({}),
            )
            .await;
        assert_eq!(status, 403, "{verb}");
    }
    assert!(
        fixture
            .served
            .registry
            .sleeper_authorization("G", "deps")
            .unwrap()
            .is_none(),
        "a refused verb changed nothing"
    );
    assert_eq!(
        fixture.post("G/sleepers/none/authorize", json!({})).await.0,
        404
    );

    let (status, body) = fixture.post("G/sleepers/deps/authorize", json!({})).await;
    assert_eq!(
        (status, &body["state"]),
        (200, &json!("authorized")),
        "{body}"
    );
    let stored = fixture
        .served
        .registry
        .sleeper_authorization("G", "deps")
        .unwrap()
        .unwrap();
    assert_eq!(stored.fingerprint, nightly().fingerprint());
    assert!(fixture.audited("sleeper.authorize"));

    assert_eq!(
        fixture.post("G/sleepers/deps/revoke", json!({})).await.0,
        200
    );
    assert!(fixture.audited("sleeper.revoke"));
    assert_eq!(
        fixture.post("G/sleepers/deps/revoke", json!({})).await.0,
        404,
        "nothing left to revoke"
    );
}

#[tokio::test]
async fn run_now_queues_a_one_shot_sleeper_and_its_next_scheduled_window_still_fires() {
    let fixture = fixture(&[("deps", nightly())]).await;
    let registry = &fixture.served.registry;
    let (status, body) = fixture.post("G/sleepers/deps/fire", json!({})).await;
    assert_eq!(status, 409, "not authorized yet: {body}");
    assert!(
        body["error"].to_string().contains("not authorized"),
        "{body}"
    );

    registry
        .authorize_sleeper("G", "deps", &nightly(), "operator", 1)
        .unwrap();
    // Disabled, it may still be run by hand.
    registry
        .set_sleeper_disabled("G", "deps", true, "operator", 2)
        .unwrap();
    let (status, body) = fixture.post("G/sleepers/deps/fire", json!({})).await;
    assert_eq!((status, &body["state"]), (200, &json!("fired")), "{body}");
    let window = body["window"].as_str().unwrap();
    assert!(window.starts_with("manual-"), "{window}");
    let queued = registry.list_new().unwrap();
    assert_eq!(queued.len(), 1);
    assert_eq!(ai6::window_of(&queued[0]), Some(window));
    assert!(fixture.audited("sleeper.fire"));

    assert_eq!(
        registry
            .fire_sleeper("G", "deps", &nightly(), 1_792_897_200, "hq")
            .unwrap(),
        ai6::Fire::Queued,
        "the scheduled window is its own Mission"
    );
    assert_eq!(registry.list_new().unwrap().len(), 2);

    // An edit withdraws the approval, so the new definition does not run until it is authorized.
    let edited = Sleeper {
        title: "Update everything".to_owned(),
        ..nightly()
    };
    fixture.source.replace(roster(&[("deps", edited)]));
    let (status, body) = fixture.post("G/sleepers/deps/fire", json!({})).await;
    assert_eq!(status, 409);
    assert!(body["error"].to_string().contains("edited"), "{body}");
    assert_eq!(registry.list_new().unwrap().len(), 2);
}

#[tokio::test]
async fn run_now_on_a_standing_sleeper_with_a_run_in_flight_is_refused_unless_it_supersedes() {
    let standing = Sleeper {
        standing: true,
        ..nightly()
    };
    let fixture = fixture(&[("deps", standing.clone())]).await;
    let registry = &fixture.served.registry;
    registry
        .authorize_sleeper("G", "deps", &standing, "operator", 1)
        .unwrap();
    let (status, _) = fixture.post("G/sleepers/deps/fire", json!({})).await;
    assert_eq!(status, 200, "the first Run");
    // A manual window is labelled to the second; the same second is the same window.
    tokio::time::sleep(Duration::from_millis(1100)).await;
    let mission = registry.list_new().unwrap().remove(0).key();

    let (status, body) = fixture.post("G/sleepers/deps/fire", json!({})).await;
    assert_eq!(status, 409);
    assert!(
        body["error"].to_string().contains(&mission),
        "names the Run in flight: {body}"
    );
    let (status, body) = fixture
        .post("G/sleepers/deps/fire", json!({"supersede": true}))
        .await;
    assert_eq!(
        status, 409,
        "a Run no Station holds cannot be superseded: {body}"
    );

    registry
        .claim_with_lease(
            Some(&mission),
            "worker",
            Duration::from_secs(60),
            ai6::LeaseMeta::default(),
        )
        .unwrap()
        .unwrap();
    let (status, body) = fixture
        .post("G/sleepers/deps/fire", json!({"supersede": true}))
        .await;
    assert_eq!((status, &body["state"]), (202, &json!("waiting")), "{body}");
    let approval = registry
        .sleeper_authorization("G", "deps")
        .unwrap()
        .unwrap();
    let request = approval
        .fire_request
        .expect("the request waits on the approval");
    assert!(request.supersede);
    assert_eq!(request.label, body["window"].as_str().unwrap());
    assert!(fixture.list().await["run_now_waiting"].as_bool().unwrap());
    assert!(
        registry
            .audit_records()
            .unwrap()
            .iter()
            .any(|record| record.action == "sleeper.fire" && record.target.contains("supersede"))
    );
}

#[tokio::test]
async fn a_window_no_station_takes_says_why_and_the_next_one_is_not_told_the_same() {
    use ai6::{MissionWait, MissionWaitKind};
    let fixture = fixture(&[("deps", nightly())]).await;
    let registry = &fixture.served.registry;
    registry
        .fire_sleeper("G", "deps", &nightly(), 1_792_897_200, "hq")
        .unwrap();
    assert!(fixture.list().await["last"]["reason"].is_null());
    let brief = registry.list_new().unwrap().remove(0);
    let why = "no place can take it: Station \"hq\", Agent \"007\": handler \"x\" is not available";
    let keep = |round: &str| {
        let kind = MissionWaitKind::Placement;
        registry
            .keep_mission_wait(&MissionWait::new(brief.key(), kind, "hq", round, why))
            .unwrap();
    };
    keep("an earlier window");
    assert!(fixture.list().await["last"]["reason"].is_null());
    keep(&brief.created);
    assert_eq!(fixture.list().await["last"]["reason"], json!(why));
    registry.claim_new(None).unwrap().unwrap();
    assert!(
        fixture.list().await["last"]["reason"].is_null(),
        "a Station has it"
    );
}

#[tokio::test]
async fn a_deleted_standing_mission_is_named_everywhere_and_only_renew_starts_another() {
    let standing = Sleeper {
        standing: true,
        ..nightly()
    };
    let fixture = fixture(&[("deps", standing.clone())]).await;
    let registry = &fixture.served.registry;
    let (status, body) = fixture.post("G/sleepers/deps/renew", json!({})).await;
    assert_eq!(status, 409, "it has no Mission yet: {body}");
    registry
        .authorize_sleeper("G", "deps", &standing, "operator", 1)
        .unwrap();
    assert_eq!(fixture.post("G/sleepers/deps/fire", json!({})).await.0, 200);
    assert!(fixture.list().await["deleted_mission"].is_null());
    let (status, _) = fixture.post("G/sleepers/deps/renew", json!({})).await;
    assert_eq!(status, 409, "its Mission is there");

    let brief = registry.claim_new(None).unwrap().unwrap();
    registry
        .finish(&brief, &ai6::MissionOutcome::bare(true), true, None, None)
        .unwrap();
    registry.delete_mission(&brief.key(), None).unwrap();
    let handle = brief.shown_handle();
    assert_eq!(fixture.list().await["deleted_mission"], json!(handle));
    for (verb, refused) in [("authorize", 422), ("fire", 409)] {
        let (status, body) = fixture
            .post(&format!("G/sleepers/deps/{verb}"), json!({}))
            .await;
        let said = body["error"].as_str().unwrap_or_default();
        assert_eq!(status, refused, "{verb}: {body}");
        assert!(
            said.contains(&handle) && said.contains("was deleted"),
            "{verb}: {body}"
        );
    }
    assert!(registry.list_new().unwrap().is_empty());

    let (status, _) = fixture
        .send(
            &fixture.served.viewer,
            "POST",
            "G/sleepers/deps/renew",
            json!({}),
        )
        .await;
    assert_eq!(status, 403);
    // The audit log cannot be written, its directory being a file: nothing is renewed.
    let audit = fixture.served.directory.path().join("audit");
    let kept = fixture.served.directory.path().join("audit-kept");
    std::fs::rename(&audit, &kept).unwrap();
    std::fs::write(&audit, b"not a directory").unwrap();
    let (status, _) = fixture.post("G/sleepers/deps/renew", json!({})).await;
    assert_eq!(status, 500);
    assert_eq!(fixture.list().await["deleted_mission"], json!(handle));
    std::fs::remove_file(&audit).unwrap();
    std::fs::rename(&kept, &audit).unwrap();
    let (status, body) = fixture.post("G/sleepers/deps/renew", json!({})).await;
    assert_eq!((status, &body["state"]), (200, &json!("renewed")), "{body}");
    assert!(fixture.list().await["deleted_mission"].is_null());
    assert!(
        registry
            .audit_records()
            .unwrap()
            .iter()
            .any(|record| record.action == "sleeper.renew" && record.target.contains(&handle))
    );
    let approval = registry.sleeper_authorization("G", "deps").unwrap();
    assert_eq!(approval.unwrap().at, 1, "the approval stays as it was");
    assert!(registry.mission_deleted(&brief.key()).unwrap());
    // The successor's first window, by the schedule's own act.
    assert_eq!(
        registry
            .fire_sleeper("G", "deps", &standing, 1_792_897_200, "hq")
            .unwrap(),
        ai6::Fire::Queued
    );
    assert_ne!(registry.list_new().unwrap()[0].key(), brief.key());
}

/// The access rules that let the operator of `ROLES` also read the loadout catalog.
const LOADOUT_READER: &str = r#"
    [role.loadout-reader]
    actions = ["config.read"]

    [[rule]]
    subject = "person:operator-007"
    scope = "config:loadout"
    role = "loadout-reader"
"#;

/// Agent `007` holds the role `intake`, which accepts only the loadout `read-only`; `deps` asks
/// for `loadouts`.
fn equipped_roster(loadouts: &[&str]) -> Roster {
    let mut operation = Operation::new("G");
    operation.roster = vec!["007".to_owned()];
    operation.sleepers.insert(
        "deps".to_owned(),
        Sleeper {
            agent: Some("007".to_owned()),
            role: Some("intake".to_owned()),
            loadouts: loadouts.iter().map(|name| (*name).to_owned()).collect(),
            ..nightly()
        },
    );
    let mut agent = ai6::Agent::new("007");
    agent.roles = vec!["intake".to_owned()];
    Roster::builder()
        .operation(operation)
        .agent(agent)
        .role(
            ai6::AgentRole::new("intake", "Take in.", "Report.")
                .loadouts(Some(vec!["read-only".to_owned()])),
        )
        .build()
        .unwrap()
}

fn declared() -> ai6::Settings {
    let mut settings = ai6::Settings::default();
    settings.loadouts = ai6::LoadoutCatalog::from_text(
        ai6::bootstrap::format::Format::Toml,
        "[loadout.read-only]\nenv = { A = \"1\" }\n[loadout.wide]\nenv = { B = \"1\" }\n",
    )
    .unwrap();
    settings
}

#[tokio::test]
async fn a_sleeper_whose_loadouts_the_role_refuses_is_neither_authorized_nor_run_and_says_why() {
    let source = Arc::new(MemoryProvider::new(equipped_roster(&["wide"])).settings(declared()));
    let served = served_with_roster(
        &format!("{}{LOADOUT_READER}", crate::controls::tests::ROLES),
        Some(source.clone()),
    )
    .await;
    let fixture = Fixture { served, source };
    let listed = fixture.list().await;
    assert_eq!(listed["loadouts"], json!(["wide"]));
    assert_eq!(
        listed["loadout_problem"],
        "its loadouts are refused: role \"intake\" does not accept the loadout \"wide\"",
        "{listed}"
    );

    let (status, body) = fixture.post("G/sleepers/deps/authorize", json!({})).await;
    assert_eq!(status, 422, "{body}");
    assert!(
        body["error"]
            .as_str()
            .unwrap()
            .contains("sleeper deps its loadouts are refused: role \"intake\""),
        "{body}"
    );
    assert!(
        fixture
            .served
            .registry
            .sleeper_authorization("G", "deps")
            .unwrap()
            .is_none(),
        "nothing was stored"
    );
    let (status, body) = fixture.post("G/sleepers/deps/fire", json!({})).await;
    assert_eq!(status, 409, "{body}");
    assert!(
        body["error"]
            .as_str()
            .unwrap()
            .contains("was not run: its loadouts are refused"),
        "{body}"
    );

    // Naming what the role accepts, and the catalog declares, the same route approves it, and
    // the approval is what the loadouts are part of.
    fixture.source.replace(equipped_roster(&["read-only"]));
    let listed = fixture.list().await;
    assert!(listed["loadout_problem"].is_null(), "{listed}");
    assert_eq!(
        fixture.post("G/sleepers/deps/authorize", json!({})).await.0,
        200
    );
    fixture
        .source
        .replace(equipped_roster(&["read-only", "wide"]));
    assert_eq!(fixture.list().await["authorization"], "changed");
}

#[tokio::test]
async fn a_person_who_may_not_read_the_loadouts_cannot_authorize_a_sleeper_that_names_them() {
    let source =
        Arc::new(MemoryProvider::new(equipped_roster(&["read-only"])).settings(declared()));
    // `ROLES` alone gives the operator no `config.read` on the catalog.
    let served = served_with_roster(crate::controls::tests::ROLES, Some(source.clone())).await;
    let fixture = Fixture { served, source };
    assert!(
        fixture.list().await["loadout_problem"].is_null(),
        "the order itself is acceptable"
    );
    let (status, body) = fixture.post("G/sleepers/deps/authorize", json!({})).await;
    assert_eq!(status, 422, "{body}");
    assert!(
        body["error"].as_str().unwrap().contains("config:loadout"),
        "{body}"
    );
    let approval = || {
        fixture
            .served
            .registry
            .sleeper_authorization("G", "deps")
            .unwrap()
    };
    assert!(approval().is_none());

    // Approved while they could read it, and the right taken away since: the person can neither
    // run it now nor give the approval again.
    let sleeper = equipped_roster(&["read-only"])
        .operation("G")
        .unwrap()
        .sleepers["deps"]
        .clone();
    fixture
        .served
        .registry
        .authorize_sleeper("G", "deps", &sleeper, "operator-007", 1)
        .unwrap();
    let (status, body) = fixture.post("G/sleepers/deps/fire", json!({})).await;
    assert_eq!(status, 409, "{body}");
    assert!(
        body["error"].as_str().unwrap().contains("config:loadout"),
        "{body}"
    );
    assert!(fixture.served.registry.list_new().unwrap().is_empty());
    let (status, body) = fixture.post("G/sleepers/deps/authorize", json!({})).await;
    assert_eq!(status, 422, "{body}");
    assert_eq!(approval().unwrap().at, 1, "the approval was not renewed");
}

#[tokio::test]
async fn the_list_says_which_source_a_sleeper_sweeps() {
    let sweeping = Sleeper {
        sweep: Some("tracker".to_owned()),
        ..nightly()
    };
    let fixture = fixture(&[("deps", sweeping)]).await;
    assert_eq!(fixture.list().await["sweep"], "tracker");

    fixture.source.replace(roster(&[("deps", nightly())]));
    assert!(fixture.list().await["sweep"].is_null());
}
