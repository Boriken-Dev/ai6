//! An Operation with no charge of its own is kept by its nearest ancestor's: what that charge is
//! woken for, told and may settle, and what stops being its own.

use std::collections::BTreeMap;
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use super::decide::DecisionDesk;
use super::{area, unowned, wake_text};
use crate::directorates::m::charges::ChargeScope;
use crate::directorates::m::policies::{PoliciesRecord, PolicyLayers};
use crate::directorates::m::roster::Roster;
use crate::directorates::registry::approvals::ApprovalStatus;
use crate::directorates::registry::cables::{
    CableAction, CableEndpoint, CableGrant, CablePolicy, CablePrincipal, CableRelay, CableScope,
    CableSendRequest, CableTarget,
};
use crate::directorates::registry::reports::{ReportFiler, ReportScope};
use crate::directorates::registry::runs::{NewRun, RunLaunch, RunResult, RunUpdate};
use crate::station::server::cables::cables_keeper;
use crate::station::server::green_ink::{Asked, Desk};
use crate::station::server::reports::AssessCall;
use crate::station::server::tests::test_state;
use crate::station::server::{DaemonState, unix_now};

const AGENTS: &str = "[agent.007]\nhandler = \"mock-recorder\"\nclearance = \"field\"\n\
     [agent.chief]\nhandler = \"mock-recorder\"\nclearance = \"00\"\n";

/// `G`, with `H` under it and `J` under `H`, and `K` beside `H`; `H` allows no more than `field`.
const TREE: &str = "clearance = \"00\"\n\
     [operation.H]\nparent = \"G\"\nclearance = \"field\"\n\
     [operation.J]\nparent = \"H\"\nclearance = \"field\"\n\
     [operation.K]\nparent = \"G\"\nclearance = \"00\"\n";

/// Gives the Operations named a charge, and no other.
fn charges(state: &mut DaemonState, root: &Path, operations: &[&str]) {
    let records: String = operations
        .iter()
        .map(|operation| format!("[charge.\"operation:{operation}\"]\nagent = \"chief\"\n"))
        .collect();
    std::fs::write(root.join("charges.toml"), records).unwrap();
    state.roster = Arc::new(Roster::read_dir(root).unwrap());
}

fn station(root: &Path, kept: &[&str]) -> DaemonState {
    let mut state = test_state(root, TREE, AGENTS);
    charges(&mut state, root, kept);
    state.config.use_policy(
        PolicyLayers::fresh()
            .unwrap()
            .with_record(PoliciesRecord {
                using: "default".to_owned(),
                ..PoliciesRecord::default()
            })
            .unwrap()
            .effective()
            .unwrap(),
    );
    state
}

fn desk(state: &DaemonState, operation: &str) -> DecisionDesk {
    DecisionDesk::new(
        state.clone(),
        operation.to_owned(),
        "chief".to_owned(),
        format!("charge--operation-{operation}"),
    )
}

/// A Run of Mission `mission` of `operation` that ended and waits to be verified.
fn ended(state: &DaemonState, operation: &str, mission: &str) {
    let id = format!("run-{mission}");
    let launch = RunLaunch::new("mock-recorder", "pty", "/work").agent(Some("007".to_owned()));
    let opened = state
        .intake
        .open_run(
            NewRun::builder(id.as_str(), mission, state.station_id.as_str())
                .operation(operation)
                .handle(format!("{mission}.1"))
                .launch(launch)
                .build(),
            Duration::from_secs(600),
        )
        .unwrap();
    state
        .intake
        .update_run(
            &id,
            &state.station_id,
            opened.fence,
            RunUpdate::default().result(RunResult::new("verifying")),
        )
        .unwrap();
}

/// Who recorded the verdict on the Run of `mission`.
fn decided_by(state: &DaemonState, mission: &str) -> Option<String> {
    let run = state.intake.latest_run(mission).unwrap().unwrap();
    run.verdict.map(|verdict| verdict.by)
}

#[tokio::test(flavor = "multi_thread")]
async fn a_childs_ended_mission_wakes_the_parents_charge_and_is_settled_by_it() {
    let root = tempfile::tempdir().unwrap();
    let state = station(root.path(), &["G"]);
    ended(&state, "H", "H-1");

    let told = wake_text(&state, "operation:G").await;
    assert!(
        told.contains("H-1") && told.contains("\"operation\": \"H\""),
        "{told}"
    );
    let own = desk(&state, "G");
    assert!(own.missions().unwrap().contains("H-1"));
    own.decide(&"H-1".to_owned(), "failed", "nothing was delivered", None)
        .unwrap();
    assert_eq!(
        decided_by(&state, "H-1").as_deref(),
        Some("charge:operation:G")
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn a_mission_two_levels_down_is_kept_by_the_charge_at_the_top() {
    let root = tempfile::tempdir().unwrap();
    let state = station(root.path(), &["G"]);
    ended(&state, "J", "J-1");

    assert_eq!(state.roster.charge_keeper("J"), Some("G"));
    assert_eq!(state.roster.charge_keeps("G"), ["G", "H", "J", "K"]);
    let told = wake_text(&state, "operation:G").await;
    assert!(
        told.contains("J-1") && told.contains("\"operation\": \"J\""),
        "{told}"
    );
    desk(&state, "G")
        .decide(&"J-1".to_owned(), "failed", "nothing was delivered", None)
        .unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn a_child_with_its_own_charge_is_left_alone() {
    let root = tempfile::tempdir().unwrap();
    let state = station(root.path(), &["G", "H"]);
    ended(&state, "H", "H-1");
    ended(&state, "J", "J-1");

    assert_eq!(state.roster.charge_keeps("G"), ["G", "K"]);
    assert_eq!(state.roster.charge_keeps("H"), ["H", "J"]);
    let parent = wake_text(&state, "operation:G").await;
    assert!(
        !parent.contains("H-1") && !parent.contains("J-1"),
        "{parent}"
    );
    let child = wake_text(&state, "operation:H").await;
    assert!(child.contains("H-1") && child.contains("J-1"), "{child}");
    let own = desk(&state, "G");
    assert!(!own.missions().unwrap().contains("H-1"));
    let refused = own
        .decide(&"H-1".to_owned(), "failed", "not mine", None)
        .unwrap_err();
    assert_eq!(refused, "that is not a Mission of your Operation");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_siblings_work_is_not_a_charges_own() {
    let root = tempfile::tempdir().unwrap();
    let state = station(root.path(), &["H"]);
    ended(&state, "K", "K-1");
    ended(&state, "G", "G-1");

    let told = wake_text(&state, "operation:H").await;
    assert!(!told.contains("K-1") && !told.contains("G-1"), "{told}");
    for mission in ["K-1", "G-1"] {
        assert!(
            desk(&state, "H")
                .decide(&mission.to_owned(), "failed", "not mine", None)
                .is_err()
        );
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_charge_record_added_to_the_child_takes_the_open_work_over() {
    let root = tempfile::tempdir().unwrap();
    let mut state = station(root.path(), &["G"]);
    ended(&state, "H", "H-1");
    ended(&state, "H", "H-2");
    desk(&state, "G")
        .decide(&"H-1".to_owned(), "failed", "nothing was delivered", None)
        .unwrap();

    charges(&mut state, root.path(), &["G", "H"]);
    let child = wake_text(&state, "operation:H").await;
    assert!(child.contains("H-2"), "{child}");
    let parent = wake_text(&state, "operation:G").await;
    assert!(!parent.contains("H-2"), "{parent}");
    assert!(
        desk(&state, "G")
            .decide(&"H-2".to_owned(), "failed", "not mine now", None)
            .is_err()
    );
    // What the parent's decided is not decided again.
    let refused = desk(&state, "H")
        .decide(&"H-1".to_owned(), "failed", "again", None)
        .unwrap_err();
    assert!(refused.contains("has already decided"), "{refused}");

    charges(&mut state, root.path(), &["G"]);
    let back = wake_text(&state, "operation:G").await;
    assert!(back.contains("H-2"), "{back}");
}

#[test]
fn a_cable_to_the_child_reaches_the_parents_charge() {
    for (kept, reaches) in [(&["G"][..], true), (&["G", "H"][..], false)] {
        let root = tempfile::tempdir().unwrap();
        let state = station(root.path(), kept);
        let station = state.station_id.clone();
        let roster = state.roster.clone();
        let endpoint = |agent: &str, operation: &str, mission: Option<&str>| {
            CableEndpoint::try_new(
                agent.to_owned(),
                operation.to_owned(),
                None,
                station.clone(),
                Some(format!("run-{agent}")),
                mission.map(str::to_owned),
            )
            .unwrap()
        };
        let endpoints = vec![
            endpoint("chief", "G", None),
            endpoint("007", "H", Some("mission-h")),
        ];
        let group = CableTarget::try_new(CableScope::Operation, Some("G".to_owned())).unwrap();
        let grants = [("007", CableAction::Send), ("chief", CableAction::Receive)]
            .map(|(who, action)| {
                CableGrant::try_new(who.to_owned(), action, group.clone()).unwrap()
            })
            .to_vec();
        let lineage = roster.clone();
        let relay = CableRelay::builder(
            state.intake.clone(),
            CablePolicy::try_new(grants, BTreeMap::new()).unwrap(),
            move || endpoints.clone(),
            BTreeMap::new(),
        )
        .lineage(move |operation| {
            let above = lineage.lineage(operation);
            above.into_iter().map(str::to_owned).collect()
        })
        .keeps(move |agent, own, operation| cables_keeper(&roster, agent, own, operation))
        .durable_audit(|_| Ok(()))
        .build();
        let principal = |agent: &str, operation: &str, mission: Option<&str>| {
            CablePrincipal::try_new(
                agent.to_owned(),
                operation.to_owned(),
                None,
                station.clone(),
                Some(format!("run-{agent}")),
                mission.map(str::to_owned),
            )
            .unwrap()
        };
        let child = CableTarget::try_new(CableScope::Operation, Some("H".to_owned())).unwrap();
        let _ = relay.send(
            &principal("007", "H", Some("mission-h")),
            CableSendRequest::new(child, "the build is red".to_owned(), "k-1".to_owned()),
        );

        let inbox = relay.inbox(&principal("chief", "G", None), 10).unwrap();
        assert_eq!(!inbox.is_empty(), reaches, "{kept:?}");
    }
}

#[test]
fn the_parents_charge_decides_a_held_brief_and_a_green_ink_request_of_a_child_held_at_field() {
    let root = tempfile::tempdir().unwrap();
    let state = station(root.path(), &["G"]);

    let mut queued = crate::directorates::registry::suite::brief("H-9");
    queued.operation = Some("H".to_owned());
    state.intake.submit_brief(&queued).unwrap();
    let key = queued.key();
    let finding = crate::directorates::m::vetting::Finding::new(
        crate::directorates::m::vetting::FindingKind::Duplicate,
        "the same ticket as H-8",
    );
    let vetting = crate::directorates::m::vetting::Vetting::from_findings(vec![finding]);
    state.intake.hold_brief("H", &key, &vetting, 1.0).unwrap();

    state
        .missions
        .lock()
        .unwrap()
        .create(
            crate::MissionId::try_new("mission-h").unwrap(),
            Some("H".to_owned()),
            "work in H".to_owned(),
            Some("007".to_owned()),
            None,
        )
        .unwrap();
    let answer = Desk::new(state.clone())
        .request(Asked {
            operation: "H".to_owned(),
            mission: "mission-h".to_owned(),
            run: "provider-h".to_owned(),
            agent: "007".to_owned(),
            kind: "merge".to_owned(),
            target: "PR 7".to_owned(),
            reason: "the checks are green".to_owned(),
            links: Vec::new(),
            options: Vec::new(),
            form: None,
            recommended: None,
            on_expiry: None,
            idempotency_key: "merge-7".to_owned(),
            exposed: false,
        })
        .unwrap();
    let request = answer.request_id.expect("a request was filed");

    let own = desk(&state, "G");
    own.release_held_brief(&key, "it is not a repeat").unwrap();
    own.decide_green_ink(&request, 1, "approve", "the checks are green", None)
        .unwrap();
    let decided = state.intake.approval("H", &request, unix_now()).unwrap();
    let Some(ApprovalStatus::Decided(approval)) = decided else {
        panic!("the request is decided: {decided:?}");
    };
    assert_eq!(approval.signer, "charge:operation:G");
}

#[test]
fn the_parents_charge_assesses_a_childs_report() {
    let root = tempfile::tempdir().unwrap();
    let state = station(root.path(), &["G"]);
    let report = crate::directorates::m::reports::ReportFiling {
        title: "the disk is full".to_owned(),
        text: "no room for a checkout".to_owned(),
        ..Default::default()
    }
    .into_report(
        ReportScope::Operation("H".to_owned()),
        ReportFiler::Probe {
            probe: "disk".to_owned(),
        },
        [],
        unix_now(),
        &state.intake.limits().reports,
        &state.roster.settings().reports,
    )
    .unwrap();
    state.intake.file_report(&report).unwrap();
    assert_eq!(
        area::unassessed(&state, &ChargeScope::Operation("G".to_owned())),
        1
    );

    let call = AssessCall {
        report: report.id.clone(),
        assessment: "no_action".to_owned(),
        reason: "the cache was cleared".to_owned(),
        ..AssessCall::default()
    };
    desk(&state, "G").assess(call).unwrap();
    assert_eq!(
        area::unassessed(&state, &ChargeScope::Operation("G".to_owned())),
        0
    );
}

#[test]
fn with_no_ancestors_charge_m_has_it_as_before() {
    let root = tempfile::tempdir().unwrap();
    let mut state = station(root.path(), &[]);
    let child = ReportScope::Operation("H".to_owned());

    assert_eq!(state.roster.charge_keeper("H"), None);
    assert!(area::covers(&state, &ChargeScope::M, &child));
    assert!(unowned::gap(&state, "H").is_some());

    charges(&mut state, root.path(), &["G"]);
    assert!(!area::covers(&state, &ChargeScope::M, &child));
}
