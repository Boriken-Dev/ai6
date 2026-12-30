//! What the decision tools of an Operation's charge answer, recorded byte for byte.

use std::path::Path;
use std::time::Duration;

use super::*;
use crate::directorates::m::deliverables::{Deliverable, DeliverableKind};
use crate::directorates::registry::approvals::{Decision, EXPIRY_SIGNER, OnExpiry};
use crate::directorates::registry::logbook::Severity;
use crate::directorates::registry::referrals::{Recommended, Referral};
use crate::directorates::registry::runs::{Evidence, NewRun, RunLaunch, RunResult, RunUpdate};
use crate::directorates::registry::source_items::{Offered, offer};
use crate::directorates::registry::suite::brief;
use crate::station::server::tests::test_state;
use crate::station::server::{Clock, assessing};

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

/// The second Run of `mission`, lost: `run-lost`.
fn lost_second_run(state: &DaemonState, mission: &str) {
    state
        .intake
        .open_run(
            NewRun::builder("run-lost", mission, state.station_id.as_str())
                .operation("G")
                .handle(format!("{mission}.2"))
                .number(2, Some(format!("run-{mission}")))
                .build(),
            Duration::from_nanos(1),
        )
        .unwrap();
    loop {
        match state.intake.lose_run("run-lost", "its Station went dark") {
            Ok(_) => break,
            Err(crate::directorates::registry::runs::RunError::HeldBy(_)) => {
                std::thread::sleep(Duration::from_millis(5));
            }
            Err(error) => panic!("{error}"),
        }
    }
}

#[test]
fn the_verifying_run_behind_a_lost_attempt_is_the_one_probed_and_decided() {
    let root = tempfile::tempdir().unwrap();
    let state = station(root.path());
    let key = filed(&state, "G-5", "verifying");
    let other = filed(&state, "G-6", "verifying");
    lost_second_run(&state, &key);
    let verifying = format!("run-{key}");
    let own = desk(&state, "007");
    let on = |run| Target {
        mission: &key,
        run: Some(run),
    };
    let held = |id: &str| state.intake.run(id).unwrap().unwrap();

    // The lost Run is refused by name, and so is a Run of another Mission of the Operation.
    let elsewhere = format!("run-{other}");
    for named in ["run-lost", elsewhere.as_str()] {
        for refused in [
            own.probe(on(named)),
            own.decide(on(named), "failed", "the branch is wrong", None),
        ] {
            let why = refused.unwrap_err();
            assert!(
                why.contains(&format!("Run {named:?} is not the Run to judge"))
                    && why.contains(&format!("Run {verifying:?} holds verification")),
                "{why}"
            );
        }
    }
    assert!(own.detail(on(&elsewhere)).is_err());
    for id in [verifying.as_str(), "run-lost", elsewhere.as_str()] {
        assert_eq!(held(id).probe_requested, None, "{id}");
        assert_eq!(held(id).verdict, None, "{id}");
    }

    // Unnamed, the lost latest gives way to the Run that is verifying.
    let shown = own.detail(&key).unwrap();
    assert!(shown.contains("the branch is there"), "{shown}");
    own.probe(&key).unwrap();
    assert!(held(&verifying).probe_requested.is_some());
    assert_eq!(held("run-lost").probe_requested, None);
    own.decide(&key, "redispatch", "the branch is wrong", None)
        .unwrap();
    assert_eq!(
        held(&verifying).verdict.unwrap().verdict,
        OutcomeVerdict::Redispatch
    );
    assert_eq!(held("run-lost").verdict, None);

    // Named by its handle, it is taken as well.
    let handle = held(&elsewhere).handle.unwrap();
    own.decide(
        Target {
            mission: &other,
            run: Some(&handle),
        },
        "failed",
        "the branch is wrong",
        None,
    )
    .unwrap();
    assert!(held(&elsewhere).verdict.is_some());
}

/// The rows of a listing, checking it is fenced as data.
fn rows(reply: Result<String, String>) -> Vec<serde_json::Value> {
    let text = reply.unwrap();
    let (fence, rest) = text.split_once('\n').unwrap();
    assert!(fence.starts_with("<ai6-data"), "{text}");
    serde_json::from_str(rest.strip_suffix("\n</ai6-data>").unwrap()).unwrap()
}

#[test]
fn a_mission_whose_verifying_run_has_a_lost_one_above_it_is_listed() {
    let root = tempfile::tempdir().unwrap();
    let state = station(root.path());
    let key = filed(&state, "G-7", "verifying");
    lost_second_run(&state, &key);
    let of_m = DecisionDesk::for_m(state.clone(), "007".to_owned(), "charge--m".to_owned());
    for desk in [desk(&state, "007"), of_m] {
        let listed = rows(desk.missions());
        assert_eq!(listed.len(), 1, "{listed:?}");
        assert_eq!(listed[0]["mission"], key.as_str());
        assert_eq!(listed[0]["number"], 1, "the Run that is judged");
        assert_eq!(listed[0]["state"], "verifying");
    }
}

/// Operation `G` whose charge, kept by 007, has `default_on_expiry` `switch`, with the open Report
/// `r-1`.
fn with_switch(root: &Path, switch: &str) -> DaemonState {
    std::fs::write(
        root.join("charges.toml"),
        format!("[charge.\"operation:G\"]\nagent = \"007\"\ndefault_on_expiry = \"{switch}\"\n"),
    )
    .unwrap();
    let state = station(root);
    let report = Report::new(
        "r-1",
        ReportScope::Operation("G".to_owned()),
        "finding",
        Severity::Info,
        "The old API",
        "It is still there.",
        ReportFiler::BuiltIn,
        100.0,
    );
    state.intake.file_report(&report).unwrap();
    state
}

/// The charge's `decision` on `r-1`.
fn refers(recommended: Option<&str>, on_expiry: Option<OnExpiry>) -> AssessCall {
    AssessCall {
        report: "r-1".to_owned(),
        assessment: "decision".to_owned(),
        reason: "it is a person's call".to_owned(),
        question: Some("May we drop the old API?".to_owned()),
        recommended: recommended.map(str::to_owned),
        recommended_reason: recommended.map(|_| "nobody calls it".to_owned()),
        on_expiry,
        ..AssessCall::default()
    }
}

/// Runs the Station's pass twice once the question of `r-1` has expired: the Report, and the
/// request and its referral as they then stand.
fn past_expiry(state: &mut DaemonState) -> (Report, ApprovalStatus, Referral) {
    let ttl = state.roster.operation("G").unwrap().green_ink.request_ttl();
    let later = state.clock.now() + ttl.as_secs() as i64 + 60;
    state.clock = Clock(std::sync::Arc::new(move || later));
    assessing::settle(state);
    assessing::settle(state);
    let report = state.intake.report("r-1").unwrap().unwrap();
    let mut newest_first = report.links.iter().rev();
    let request = newest_first
        .find(|link| link.kind == ReportLinkKind::Decision)
        .unwrap()
        .id
        .clone();
    let status = state.intake.approval("G", &request, later as f64).unwrap();
    let referral = state.intake.referral("G", &request).unwrap();
    (report, status.unwrap(), referral.unwrap())
}

#[tokio::test]
async fn a_recommendation_is_enacted_only_under_the_switch_of_its_operations_charge() {
    for switch in ["enact_recommendation", "re_ask", "park"] {
        let enacts = switch == "enact_recommendation";
        let root = tempfile::tempdir().unwrap();
        let mut state = with_switch(root.path(), switch);
        let call = refers(Some("approve"), Some(OnExpiry::EnactRecommendation));
        let answer = desk(&state, "007").assess(call).unwrap();
        let answer: serde_json::Value = serde_json::from_str(&answer).unwrap();
        assert_eq!(answer["state"], "assessed", "{answer}");
        let does = if enacts { switch } else { "park" };
        assert_eq!(answer["on_expiry"], does, "the charge is told: {answer}");
        assert_eq!(answer["parks_because"].is_string(), !enacts, "{answer}");

        let (report, status, referral) = past_expiry(&mut state);
        let ApprovalStatus::Decided(approval) = status else {
            panic!("{switch}: it is not asked again");
        };
        assert_eq!(referral.by, "charge:operation:G");
        if enacts {
            assert_eq!(report.state, ReportState::Closed);
            assert_eq!(approval.decision, Decision::Approved);
            assert_eq!(approval.signer, EXPIRY_SIGNER);
        } else {
            assert_eq!(report.state, ReportState::Assessed, "{switch}: it stays");
            assert_eq!(approval.decision, Decision::Expired);
            let why = referral.parked_since(&approval).unwrap();
            assert!(why.contains("default_on_expiry"), "{switch}: {why}");
        }
    }
}

#[tokio::test]
async fn a_question_that_names_no_expiry_follows_the_switch_and_a_wrong_one_is_refused() {
    let root = tempfile::tempdir().unwrap();
    let mut state = with_switch(root.path(), "re_ask");
    let own = desk(&state, "007");
    let elsewhere = AssessCall {
        assessment: "no_action".to_owned(),
        question: None,
        ..refers(Some("approve"), None)
    };
    for (call, says) in [
        (refers(Some("maybe"), None), "approve or reject"),
        (
            refers(None, Some(OnExpiry::EnactRecommendation)),
            "needs recommended",
        ),
        (elsewhere, "only with decision"),
    ] {
        let why = refused(own.assess(call));
        assert!(why.contains(says), "{why}");
    }
    let report = state.intake.report("r-1").unwrap().unwrap();
    assert_eq!(
        report.state,
        ReportState::Open,
        "a refusal assesses nothing"
    );

    own.assess(refers(Some("reject"), None)).unwrap();
    let (report, status, referral) = past_expiry(&mut state);
    assert_eq!(report.state, ReportState::Assessed);
    let ApprovalStatus::Pending(asked) = status else {
        panic!("it is asked again");
    };
    assert_eq!(asked.re_asks, 1, "once for one expiry");
    assert_eq!(referral.recommended, Some(Recommended::Reject));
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
            &Ruling::approve("person-1", 1, now, now + 3_600.0),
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

const CATALOG: &str = "[loadout.review-tools]\nenv = { REVIEW = \"1\" }\n\
     [loadout.read-only]\nsandbox = \"tight\"\n\
     [loadout.writable]\nsandbox = \"wide\"\n\
     [sandbox.tight]\nread_only = [\"$WORKTREE\"]\n\
     [sandbox.wide]\nread_write = [\"$WORKTREE\"]\n";

#[test]
fn the_charge_assigns_an_agent_and_its_loadouts() {
    use crate::directorates::registry::reports::ReportFilter;
    use crate::directorates::registry::sources::IntakeRoles;

    let root = tempfile::tempdir().unwrap();
    let agents = format!(
        "{AGENTS}[role.writer]\npurpose = \"Writes\"\npolicy = \"Write it.\"\n\
         loadouts = [\"review-tools\", \"read-only\"]\n"
    );
    let mut state = test_state(root.path(), "clearance = \"00\"\n", &agents);
    state.station = state
        .station
        .clone()
        .into_builder()
        .loadouts(
            crate::directorates::q::LoadoutCatalog::from_text(
                crate::bootstrap::format::Format::Toml,
                CATALOG,
            )
            .unwrap(),
        )
        .build();
    let own = desk(&state, "007");
    let Offered::Filed(report) = offer(
        state.intake.as_ref(),
        "G",
        "github",
        &item("o/r#1", "It fails."),
        100.0,
    )
    .unwrap() else {
        panic!("a new item is filed");
    };
    let list = |names: &[&str]| Some(names.iter().map(|name| (*name).to_owned()).collect());
    let call = |agent: Option<&str>, loadouts: Option<Vec<String>>| AssessCall {
        report: report.id.clone(),
        assessment: "mission".to_owned(),
        reason: "it is work".to_owned(),
        role: Some("writer".to_owned()),
        agent: agent.map(str::to_owned),
        loadouts,
        ..AssessCall::default()
    };

    // The persona and the tools are chosen together, and each choice is checked as one.
    let conflict = refused(own.assess(call(Some("008"), list(&["read-only", "writable"]))));
    assert!(
        conflict.contains("read-only")
            && conflict.contains("writable")
            && conflict.contains("sandbox"),
        "names both loadouts and the item: {conflict}"
    );
    let outside = refused(own.assess(call(Some("008"), list(&["review-tools", "writable"]))));
    assert!(
        outside.contains("writer") && outside.contains("writable"),
        "names the role: {outside}"
    );
    let unknown = refused(own.assess(call(Some("nobody"), list(&["review-tools"]))));
    assert!(unknown.contains("nobody"), "{unknown}");
    let missing = refused(own.assess(call(Some("008"), list(&["absent"]))));
    assert!(missing.contains("absent"), "{missing}");
    let plain = state
        .intake
        .reports(&ReportFilter::all())
        .unwrap()
        .into_iter()
        .find(|each| each.id == report.id)
        .unwrap();
    assert!(
        plain.assessment.is_none(),
        "a refused choice assesses nothing"
    );

    // Chosen, they are kept on the assessment, in order, and the brief the item queues has them.
    let assessed = own
        .assess(call(Some("008"), list(&["review-tools", "read-only"])))
        .unwrap();
    assert!(assessed.contains("assessed"), "{assessed}");
    let kept = state
        .intake
        .reports(&ReportFilter::all())
        .unwrap()
        .into_iter()
        .find(|each| each.id == report.id)
        .and_then(|each| each.assessment)
        .unwrap();
    assert_eq!(kept.agent.as_deref(), Some("008"));
    assert_eq!(
        kept.loadouts.as_deref(),
        Some(&["review-tools".to_owned(), "read-only".to_owned()][..])
    );
    let roles = IntakeRoles::new(kept.role.as_deref(), None)
        .assigned(kept.agent.as_deref(), kept.loadouts.as_deref());
    state
        .intake
        .ingest_source_item_as(
            "G",
            "github",
            &item("o/r#1", "It fails."),
            "station-a",
            roles,
        )
        .unwrap();
    let queued = state.intake.list_new().unwrap();
    let [brief] = queued.as_slice() else {
        panic!("one brief: {queued:?}");
    };
    assert_eq!(brief.agent.as_deref(), Some("008"));
    assert_eq!(brief.role.as_deref(), Some("writer"));
    assert_eq!(
        brief.data.assigned_loadouts.as_deref(),
        Some(&["review-tools".to_owned(), "read-only".to_owned()][..])
    );
    assert_eq!(brief.data.loadouts, None, "no request: the charge chose");
}

/// The request that waits about `r-1`.
fn question_of(state: &DaemonState) -> crate::ApprovalRequest {
    let now = state.clock.now() as f64;
    state
        .intake
        .pending_approvals("G", now)
        .unwrap()
        .into_iter()
        .find(|request| request.scope.target == "report:r-1")
        .unwrap()
}

#[tokio::test]
async fn what_a_person_rejected_between_two_passes_reaches_the_charge() {
    let root = tempfile::tempdir().unwrap();
    let mut state = with_switch(root.path(), "enact_recommendation");
    let own = desk(&state, "007");
    own.assess(refers(Some("approve"), None)).unwrap();
    let request = question_of(&state);
    let now = state.clock.now() as f64;
    let note = Some("clients still call it".to_owned());
    let reject = crate::Ruling::reject("person-1", 1, now, note);
    state
        .intake
        .decide_approval("G", &request.id, &reject)
        .unwrap();

    // No pass has closed the Report: the charge opens it itself, and reads what was decided.
    let opened = own.reopen("r-1", "I ask in other words").unwrap();
    let opened: serde_json::Value = serde_json::from_str(&opened).unwrap();
    assert_eq!(opened["rejected"]["by"], "person-1", "{opened}");
    assert_eq!(opened["rejected"]["note"], "clients still call it");

    // Asked again, it waits for a person whatever the charge asks of its expiry, and says so.
    let asked = own
        .assess(refers(Some("approve"), Some(OnExpiry::EnactRecommendation)))
        .unwrap();
    let asked: serde_json::Value = serde_json::from_str(&asked).unwrap();
    assert_eq!(asked["on_expiry"], "park", "{asked}");
    assert_eq!(asked["rejected"]["by"], "person-1", "{asked}");
    let read = ReportDesk::new(state.clone())
        .read(&own.reader(), None, "r-1")
        .unwrap();
    assert!(read.contains("clients still call it"), "{read}");
    let (report, status, _) = past_expiry(&mut state);
    assert_eq!(report.state, ReportState::Assessed);
    let ApprovalStatus::Decided(approval) = status else {
        panic!("it is not asked again");
    };
    assert_eq!(approval.decision, Decision::Expired);
}

#[tokio::test]
async fn a_charge_at_desk_clearance_answers_and_neither_asks_nor_opens_again() {
    let root = tempfile::tempdir().unwrap();
    let state = with_switch(root.path(), "park");
    let advising = desk(&state, "008");
    desk(&state, "007")
        .assess(refers(Some("approve"), None))
        .unwrap();
    let why = refused(advising.reopen("r-1", "again"));
    assert!(why.contains("your clearance is desk"), "{why}");
    let report = state.intake.report("r-1").unwrap().unwrap();
    assert_eq!(report.state, ReportState::Assessed);

    let request = question_of(&state);
    let now = state.clock.now() as f64;
    let words = crate::Amendment::Say {
        by: "person-1".to_owned(),
        revision: 1,
        text: "who calls it?".to_owned(),
        at: now,
    };
    state
        .intake
        .amend_approval("G", &request.id, &words, now)
        .unwrap();
    let mut call = AnswerCall {
        request: request.id.clone(),
        text: Some("nobody".to_owned()),
        question: Some("May we drop it in May?".to_owned()),
        ..AnswerCall::default()
    };
    let why = refused(advising.answer_question(&call));
    assert!(why.contains("your clearance is desk"), "{why}");
    call.question = None;
    let answered = advising.answer_question(&call).unwrap();
    assert!(answered.contains("\"waits_for\":\"person\""), "{answered}");
}

/// What a refused assessment says: the desk answers it as a refusal in its reply.
fn refused(reply: Result<String, String>) -> String {
    match reply {
        Err(error) => error,
        Ok(text) => {
            assert!(text.contains("\"status\":\"refused\""), "{text}");
            text
        }
    }
}
