//! What the decision tools of an Operation's charge answer, recorded byte for byte.

use std::path::Path;
use std::time::Duration;

use super::*;
use crate::directorates::m::deliverables::{Deliverable, DeliverableKind};
use crate::directorates::registry::runs::{Evidence, NewRun, RunLaunch, RunResult, RunUpdate};
use crate::directorates::registry::source_items::{Offered, offer};
use crate::directorates::registry::suite::brief;
use crate::station::server::tests::test_state;

const AGENTS: &str = "[agent.007]\nhandler = \"mock-recorder\"\nclearance = \"00\"\n\
     [agent.008]\nhandler = \"mock-recorder\"\nclearance = \"desk\"\n";

fn station(root: &Path) -> DaemonState {
    test_state(root, "clearance = \"00\"\n", AGENTS)
}

fn desk(state: &DaemonState, agent: &str) -> DecisionDesk {
    DecisionDesk::new(
        state.clone(),
        "G".to_owned(),
        agent.to_owned(),
        "charge--operation-G".to_owned(),
    )
}

/// A Run of Mission `mission` of Operation `G`, left in `how`; a verifying one owes a branch and
/// has found it.
fn run(state: &DaemonState, mission: &str, how: &str) {
    let id = format!("run-{mission}");
    let launch = RunLaunch::new("mock-recorder", "pty", "/work").agent(Some("007".to_owned()));
    let opened = state
        .intake
        .open_run(
            NewRun::builder(id.as_str(), mission, state.station_id.as_str())
                .operation("G")
                .handle(format!("{mission}.1"))
                .launch(launch)
                .build(),
            Duration::from_secs(600),
        )
        .unwrap();
    let mut update = RunUpdate::default().result(RunResult::new(how));
    if how == "verifying" {
        let branch = Deliverable::new(DeliverableKind::Branch, Some("feature-x".to_owned()));
        update = update
            .deliverables(vec![branch.clone()])
            .evidence(vec![Evidence::new(
                branch,
                crate::directorates::registry::runs::ProbeResult::Found,
                "the branch is there",
                5.0,
            )]);
    }
    state
        .intake
        .update_run(&id, &state.station_id, opened.fence, update)
        .unwrap();
}

/// The Mission `id` of Operation `G`, filed with a brief.
fn filed(state: &DaemonState, id: &str, how: &str) -> String {
    let mut queued = brief(id);
    queued.operation = Some("G".to_owned());
    queued.title = format!("title of {id}");
    queued.body = format!("the brief of {id}");
    state.intake.submit_brief(&queued).unwrap();
    run(state, &queued.key(), how);
    queued.key()
}

fn item(id: &str, body: &str) -> crate::SourceItem {
    crate::SourceItem {
        id: id.to_owned(),
        title: format!("title of {id}"),
        body: body.to_owned(),
        url: Some("https://example.invalid/1".to_owned()),
        labels: vec!["bug".to_owned()],
        author: Some("reporter".to_owned()),
        updated: "2026-01-01T00:00:00Z".to_owned(),
        code: None,
        code_tag: None,
        event: None,
    }
}

fn line(name: &str, reply: Result<String, String>) -> String {
    match reply {
        Ok(reply) => format!("== {name}\n{reply}\n"),
        Err(error) => format!("== {name} refused\n{error}\n"),
    }
}

#[test]
fn the_decision_tools_answer_as_recorded() {
    let root = tempfile::tempdir().unwrap();
    let state = station(root.path());
    let first = filed(&state, "G-1", "verifying");
    let second = filed(&state, "G-2", "verifying");
    run(&state, "G-3", "working");
    let own = desk(&state, "007");
    let advising = desk(&state, "008");

    let mut text = String::new();
    text.push_str(&line("missions", own.missions()));
    text.push_str(&line("detail", own.detail(&first)));
    text.push_str(&line("deliverables", own.deliverables(&first)));
    text.push_str(&line("probe asked", own.probe(&first)));
    text.push_str(&line(
        "recommended",
        advising.decide(&second, "failed", "the branch is wrong", None),
    ));
    text.push_str(&line(
        "decided",
        own.decide(&first, "redispatch", "try again", Some("name the branch")),
    ));
    text.push_str(&line("detail decided", own.detail(&first)));
    text.push_str(&line("detail recommended", own.detail(&second)));

    let mut reports = Vec::new();
    for (id, body, at) in [("o/r#1", "It fails.", 100.0), ("o/r#2", "", 200.0)] {
        let Offered::Filed(report) =
            offer(state.intake.as_ref(), "G", "github", &item(id, body), at).unwrap()
        else {
            panic!("a new item is filed");
        };
        reports.push(report.id);
    }
    text.push_str(&line("items", own.items()));
    text.push_str(&line("item", own.item(&reports[0])));
    text.push_str(&line("item without text", own.item(&reports[1])));
    crate::golden::check(
        "charge_decision_replies.txt",
        &crate::golden::mask(&text, &["at"]),
    );
}

#[test]
fn a_done_decision_is_held_on_a_finding_another_run_read_and_passes_on_this_runs() {
    let root = tempfile::tempdir().unwrap();
    let state = station(root.path());
    let key = filed(&state, "G-4", "verifying");
    let own = desk(&state, "007");

    // The finding `run` leaves names no Run, so it is not fresh coverage of this one.
    let held = own.decide(&key, "done", "all there", None).unwrap_err();
    assert!(
        held.contains("not fresh coverage") && held.contains("read for no named Run"),
        "{held}"
    );
    let record = state.intake.latest_run(&key).unwrap().unwrap();
    let branch = record.deliverables[0].clone();
    let other = Evidence::new(
        branch.clone(),
        crate::directorates::registry::runs::ProbeResult::Found,
        "the branch is there",
        6.0,
    )
    .produced_by("an-earlier-run", 1.0, 6.0);
    state
        .intake
        .update_run(
            &record.id,
            &state.station_id,
            record.fence,
            RunUpdate::default().evidence(vec![other]),
        )
        .unwrap();
    let held = own.decide(&key, "done", "all there", None).unwrap_err();
    assert!(held.contains("read for another Run"), "{held}");

    // A finding read for this Run, over its interval, is.
    let record = state.intake.latest_run(&key).unwrap().unwrap();
    let at = record.coverage_start().unwrap_or_default() + 10.0;
    let fresh = Evidence::new(
        branch,
        crate::directorates::registry::runs::ProbeResult::Found,
        "the branch is there",
        at,
    )
    .produced_by(record.id.as_str(), at - 5.0, at);
    state
        .intake
        .update_run(
            &record.id,
            &state.station_id,
            record.fence,
            RunUpdate::default().evidence(vec![fresh]),
        )
        .unwrap();
    own.decide(&key, "done", "all there", None).unwrap();
}

#[test]
fn an_approval_the_charge_cannot_enact_is_filed_as_a_report_linked_to_it() {
    use crate::directorates::m::approvals::ActionScope;
    use crate::directorates::registry::approvals::{ApprovalRequest, Ruling};
    use crate::directorates::registry::reports::{
        ReportFiler, ReportFilter, ReportLinkKind, ReportScope,
    };
    use crate::{MissionId, RunId};
    let root = tempfile::tempdir().unwrap();
    let state = station(root.path());
    let own = desk(&state, "007");
    let now = state.clock.now() as f64;
    let request = ApprovalRequest::try_new(
        "G",
        MissionId::try_new("G-1").unwrap(),
        RunId::try_new("run-G-1").unwrap(),
        "007",
        ActionScope::try_new("push", "origin:main").unwrap(),
        "the release is green",
        "k1",
        &Default::default(),
    )
    .unwrap()
    .expiring(now, Duration::from_secs(3_600));
    state.intake.request_approval(&request).unwrap();

    // A request nobody decided is not an approval to enact.
    let refused = own.approval_not_enacted(&request.id, "the branch is gone");
    assert!(refused.is_err(), "{refused:?}");
    state
        .intake
        .decide_approval(
            "G",
            &request.id,
            &Ruling::approve("person-1", now, now + 3_600.0),
        )
        .unwrap();
    assert!(own.approval_not_enacted(&request.id, " ").is_err());
    assert!(
        desk(&state, "007")
            .approval_not_enacted("green-ink-unknown", "why")
            .is_err()
    );

    let answer = own
        .approval_not_enacted(&request.id, "the branch it names no longer exists")
        .unwrap();
    assert!(answer.contains("\"filed\":true"), "{answer}");
    let reports = state
        .intake
        .reports(&ReportFilter::all().in_scope(ReportScope::Operation("G".to_owned())))
        .unwrap();
    let [report] = reports.as_slice() else {
        panic!("one Report: {reports:?}");
    };
    assert_eq!(report.kind, "approval-not-enacted");
    assert!(report.text.contains("no longer exists"), "{}", report.text);
    assert!(matches!(&report.filer, ReportFiler::Charge { scope, .. } if scope == "operation:G"));
    let linked: Vec<_> = report
        .links
        .iter()
        .map(|link| (link.kind, link.id.as_str()))
        .collect();
    assert_eq!(
        linked,
        [
            (ReportLinkKind::Decision, request.id.as_str()),
            (ReportLinkKind::Mission, "G-1"),
        ]
    );
    // The approval is left as it stands.
    assert!(
        state
            .intake
            .live_approval("G", "G-1", &request.scope, now)
            .unwrap()
            .is_some()
    );
    let audited = state
        .intake
        .audit_records()
        .unwrap()
        .iter()
        .filter(|record| record.action == "approval.not_enacted")
        .count();
    assert_eq!(audited, 1);
}
