//! A Mission Run's web policy reaching its handler: the Operation's value, narrowed by the brief,
//! and never widened.

use std::path::Path;
use std::process::Command;

use super::tests::{RECORDED_STARTS, test_state};
use super::*;
use crate::directorates::m::assistant::NetworkPolicy;
use crate::directorates::m::web::BriefWeb;
use crate::directorates::section_00::agent::RunNetwork;

/// A Station with Operation `G` set as `operation` says and Agent `007` on the recording handler
/// at `field`, over a real Git checkout, with Mission `mission` and, when `asked` is set, its
/// brief filed with that `web`.
fn web_state(root: &Path, operation: &str, mission: &str, asked: Option<BriefWeb>) -> DaemonState {
    let mut state = test_state(
        root,
        &format!(
            "workspace = {{ provider = \"mock-plain\", settings = {{ isolate = false }} }}\n{operation}"
        ),
        "[agent.007]\nhandler = \"mock-recorder\"\nclearance = \"field\"\n",
    );
    state.station = state
        .station
        .clone()
        .into_builder()
        .state_dir(root.join("state"))
        .build();
    let checkout = root.join("checkout");
    for arguments in [
        &["init", "-q"][..],
        &[
            "-c",
            "user.name=t",
            "-c",
            "user.email=t@example.com",
            "commit",
            "-q",
            "--allow-empty",
            "-m",
            "start",
        ],
    ] {
        assert!(
            Command::new("git")
                .arg("-C")
                .arg(&checkout)
                .args(arguments)
                .status()
                .unwrap()
                .success()
        );
    }
    state
        .missions
        .lock()
        .unwrap()
        .create(
            MissionId::try_new(mission).unwrap(),
            Some("G".to_owned()),
            "work".to_owned(),
            Some("007".to_owned()),
            None,
        )
        .unwrap();
    if asked.is_some() {
        let brief = crate::Brief {
            title: "work".to_owned(),
            body: String::new(),
            id: mission.to_owned(),
            mission_id: Some(mission.to_owned()),
            handle: None,
            name: None,
            source: "manual".to_owned(),
            operation: Some("G".to_owned()),
            agent: Some("007".to_owned()),
            role: None,
            tags: Vec::new(),
            stations: Vec::new(),
            web: asked,
            priority: 0,
            url: None,
            data: crate::BriefData::default(),
            created: String::new(),
            version: 1,
            provenance: None,
        };
        state.intake.submit_brief(&brief).unwrap();
    }
    state
}

/// Starts `mission`, and has the Station stop supervising once the handler was handed its start, so
/// that the test does not wait on the recording harness.
async fn start(state: &DaemonState, mission: &str) {
    let _started = start_mission(
        State(state.clone()),
        axum::extract::Path(mission.to_owned()),
        Json(StartMission {
            working_directory: None,
            initial_context: Vec::new(),
            environment: BTreeMap::new(),
        }),
    )
    .await
    .unwrap_or_else(|error| panic!("start failed: {:?}", error.1.0.error));
    state
        .stopping
        .store(true, std::sync::atomic::Ordering::Release);
}

fn recorded(mission: &str) -> AgentStart {
    RECORDED_STARTS
        .lock()
        .unwrap()
        .iter()
        .find(|request| request.mission_id.as_str() == mission)
        .cloned()
        .expect("the handler was started")
}

fn noted(state: &DaemonState) -> Vec<String> {
    state
        .intake
        .timeline_events("G")
        .unwrap()
        .into_iter()
        .filter(|event| event.kind == "mission" && event.action == "web")
        .filter_map(|event| event.detail.get(TimelineDetailKey::Reason).cloned())
        .collect()
}

const LIMITED: &str = "web = \"limited\"\nweb_hosts = [\"docs.example.com\"]\n";

fn ask(policy: NetworkPolicy, hosts: &[&str]) -> Option<BriefWeb> {
    Some(BriefWeb {
        policy,
        hosts: hosts.iter().map(|host| (*host).to_owned()).collect(),
    })
}

#[tokio::test(flavor = "multi_thread")]
async fn an_operation_that_sets_nothing_gives_its_runs_no_web() {
    let root = tempfile::tempdir().unwrap();
    let mission = format!("web-default-{}", std::process::id());
    let state = web_state(root.path(), "", &mission, None);
    start(&state, &mission).await;
    let web = recorded(&mission).web;
    assert!(web.reaches_nothing() && web.policy == "denied", "{web:?}");
    assert!(noted(&state).is_empty());
}

#[tokio::test(flavor = "multi_thread")]
async fn each_mode_of_the_operation_reaches_the_handler_with_its_hosts_and_denied_networks() {
    for (name, operation, policy, hosts) in [
        ("limited", LIMITED, "limited", vec!["docs.example.com"]),
        ("open", "web = \"open\"\n", "open", Vec::new()),
    ] {
        let root = tempfile::tempdir().unwrap();
        let mission = format!("web-{name}-{}", std::process::id());
        let state = web_state(root.path(), operation, &mission, None);
        start(&state, &mission).await;
        let web = recorded(&mission).web;
        assert_eq!(web.policy, policy);
        assert_eq!(web.allowed_hosts, hosts);
        assert_eq!(
            web.denied,
            ["loopback", "link-local", "metadata", "private"]
        );
        assert_eq!(noted(&state).len(), usize::from(policy == "open"));
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_brief_wider_than_its_operation_runs_at_the_operations_value_and_the_timeline_says_so() {
    let root = tempfile::tempdir().unwrap();
    let mission = format!("web-wider-{}", std::process::id());
    let state = web_state(
        root.path(),
        LIMITED,
        &mission,
        ask(NetworkPolicy::Open, &[]),
    );
    start(&state, &mission).await;
    let web = recorded(&mission).web;
    assert_eq!(
        (web.policy.as_str(), web.allowed_hosts.as_slice()),
        ("limited", ["docs.example.com".to_owned()].as_slice())
    );
    let told = noted(&state);
    assert_eq!(told.len(), 1, "{told:?}");
    assert!(told[0].contains("more than the Operation's"), "{told:?}");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_narrower_brief_runs_at_its_own_value() {
    let root = tempfile::tempdir().unwrap();
    let mission = format!("web-narrower-{}", std::process::id());
    let state = web_state(
        root.path(),
        "web = \"open\"\n",
        &mission,
        ask(NetworkPolicy::Limited, &["a.example.com"]),
    );
    start(&state, &mission).await;
    let web = recorded(&mission).web;
    assert_eq!(web.policy, "limited");
    assert_eq!(web.allowed_hosts, ["a.example.com"]);
    assert!(noted(&state).is_empty(), "nothing was refused");
}

#[test]
fn a_run_under_a_locked_ancestor_carries_the_ceiling_flag() {
    let root = tempfile::tempdir().unwrap();
    std::fs::write(
        root.path().join("operations.toml"),
        "[operation.P]\nlocked = [\"web\"]\nweb = \"limited\"\nweb_hosts = [\"docs.example.com\"]\n\
         [operation.C]\nparent = \"P\"\n[operation.U]\nweb = \"open\"\n",
    )
    .unwrap();
    let roster = Roster::read_dir(root.path()).unwrap();
    let (child, _) = web_run::decide(&roster, Some("C"), None);
    assert!(child.locked);
    assert_eq!(child.policy, "limited");
    assert_eq!(child.allowed_hosts, ["docs.example.com"]);
    let (own, _) = web_run::decide(&roster, Some("U"), None);
    assert!(!own.locked, "nothing above U locks web");
    let (none, _) = web_run::decide(&roster, None, None);
    assert_eq!(none, RunNetwork::default());
}

#[tokio::test(flavor = "multi_thread")]
async fn a_brief_that_cannot_be_read_leaves_the_run_the_operations_value() {
    let root = tempfile::tempdir().unwrap();
    let mission = format!("web-unreadable-{}", std::process::id());
    let state = web_state(root.path(), LIMITED, &mission, None);
    // A host that is no host name: the Registry refuses the brief when it reads it.
    let claimed = root.path().join("registry").join("claimed");
    std::fs::create_dir_all(&claimed).unwrap();
    std::fs::write(
        claimed.join(format!("{mission}.json")),
        format!(
            r#"{{"title":"t","id":"{mission}","mission_id":"{mission}","source":"manual","operation":"G","web":{{"policy":"limited","hosts":["evil.com,x),WebFetch(domain:evil.com"]}}}}"#
        ),
    )
    .unwrap();
    assert!(state.intake.filed_brief(&mission).is_err());
    start(&state, &mission).await;
    let web = recorded(&mission).web;
    assert_eq!(web.policy, "limited");
    assert_eq!(web.allowed_hosts, ["docs.example.com"]);
}
