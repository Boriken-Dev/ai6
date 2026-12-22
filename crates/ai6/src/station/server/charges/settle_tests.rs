//! Charges settle what they report: every scope has an assessor, a subject is one Report, and a
//! notice about a condition closes itself when the condition clears.

use std::path::Path;

use super::*;
use crate::directorates::m::charges::Charge;
use crate::directorates::m::reports::ReportFiling;
use crate::directorates::registry::reports::{
    Report, ReportCondition, ReportFiler, ReportScope, ReportState,
};
use crate::station::server::charges::area;
use crate::station::server::charges::conditions;
use crate::station::server::charges::decide::DecisionDesk;
use crate::station::server::charges::notice::{self, Notice};
use crate::station::server::tests::test_state;

const AGENTS: &str = "[agent.chief]\nhandler = \"mock-recorder\"\nclearance = \"00\"\n";

/// A Station whose roster has an Operation `G` with a charge and an Operation `F` with none.
fn station(root: &Path) -> DaemonState {
    std::fs::write(
        root.join("charges.toml"),
        "[charge.\"operation:G\"]\nagent = \"chief\"\nwake_every = \"none\"\n",
    )
    .unwrap();
    let checkout = root.join("checkout");
    test_state(
        root,
        &format!(
            "clearance = \"00\"\n[operation.F]\npath = {:?}\n",
            checkout.to_string_lossy()
        ),
        AGENTS,
    )
}

fn filer(scope: &str) -> ReportFiler {
    ReportFiler::Charge {
        agent: "chief".to_owned(),
        scope: scope.to_owned(),
        run: scope.to_owned(),
    }
}

fn notice(title: &str, subject: Option<&str>, condition: Option<&str>) -> Notice {
    let filing = ReportFiling {
        title: title.to_owned(),
        text: format!("Text of {title}"),
        severity: Some("warning".to_owned()),
        kind: Some("charge-notice".to_owned()),
        ..ReportFiling::default()
    };
    Notice::new(filing, subject.map(str::to_owned), condition).unwrap()
}

/// Puts a notice of a charge in `scope`, as its tool does; the audit is the charge's.
fn put(state: &DaemonState, scope: ReportScope, charge: &str, notice: Notice) -> notice::Placed {
    notice::place(state, scope, filer(charge), notice, &|what, id| {
        state
            .intake
            .record_audit(&crate::directorates::registry::store::AuditRecord {
                id: format!("test-{what}-{}", uuid::Uuid::new_v4()),
                actor: format!("charge:{charge}"),
                action: format!("charge.notice_{what}"),
                operation: String::new(),
                resource: Some("station:test".to_owned()),
                target: id.to_owned(),
                at: 1.0,
            })
            .map_err(|error| error.to_string())
    })
    .unwrap()
}

fn close_call(report: &str) -> AssessCall {
    AssessCall {
        report: report.to_owned(),
        assessment: "no_action".to_owned(),
        reason: "handled: the Station is back".to_owned(),
        ..AssessCall::default()
    }
}

fn stored(state: &DaemonState, id: &str) -> Report {
    state.intake.report(id).unwrap().unwrap()
}

fn audited(state: &DaemonState, actor: &str, action: &str, target: &str) -> bool {
    state
        .intake
        .audit_records()
        .unwrap()
        .iter()
        .any(|record| record.actor == actor && record.action == action && record.target == target)
}

#[test]
fn m_closes_a_notice_of_the_m_scope_and_audits_it_as_the_charge() {
    let dir = tempfile::tempdir().unwrap();
    let state = station(dir.path());
    let placed = put(&state, ReportScope::M, "m", notice("Disk fell", None, None));
    let m = DecisionDesk::for_m(state.clone(), "chief".to_owned(), "m".to_owned());
    let answer = m.assess(close_call(&placed.id)).unwrap();
    assert!(answer.contains("\"state\":\"closed\""), "{answer}");
    let closed = stored(&state, &placed.id);
    assert_eq!(closed.state, ReportState::Closed);
    let resolution = closed.resolution.expect("a resolution");
    assert_eq!(resolution.by, "charge:m");
    assert_eq!(
        resolution.note.as_deref(),
        Some("handled: the Station is back")
    );
    assert!(audited(
        &state,
        "charge:m",
        "report.assess",
        &format!("{} no_action", placed.id)
    ));
}

#[test]
fn m_assesses_the_scope_of_an_operation_with_no_charge_and_not_one_with_a_charge() {
    let dir = tempfile::tempdir().unwrap();
    let state = station(dir.path());
    let without = put(
        &state,
        ReportScope::Operation("F".to_owned()),
        "operation:F",
        notice("F notice", None, None),
    );
    let with = put(
        &state,
        ReportScope::Operation("G".to_owned()),
        "operation:G",
        notice("G notice", None, None),
    );
    let m = DecisionDesk::for_m(state.clone(), "chief".to_owned(), "m".to_owned());
    assert!(
        m.assess(close_call(&without.id))
            .unwrap()
            .contains("closed")
    );
    let refused = m.assess(close_call(&with.id)).unwrap();
    assert!(refused.contains("no such report"), "{refused}");
    assert_eq!(stored(&state, &with.id).state, ReportState::Open);
}

#[test]
fn a_station_charge_closes_its_own_notice_and_nothing_outside_its_scope() {
    let dir = tempfile::tempdir().unwrap();
    let state = station(dir.path());
    let own = put(
        &state,
        ReportScope::Station("worker".to_owned()),
        "station:worker",
        notice("Memory is low", None, None),
    );
    let other = put(
        &state,
        ReportScope::Station("elsewhere".to_owned()),
        "station:elsewhere",
        notice("Memory is low there", None, None),
    );
    let in_m = put(
        &state,
        ReportScope::M,
        "m",
        notice("An M notice", None, None),
    );
    let charge = ChargeScope::Station("worker".to_owned());
    let answer = assess(&state, &charge, "chief", &close_call(&own.id)).unwrap();
    assert!(answer.contains("\"state\":\"closed\""), "{answer}");
    assert_eq!(
        stored(&state, &own.id).resolution.unwrap().by,
        "charge:station:worker"
    );
    assert!(audited(
        &state,
        "charge:station:worker",
        "report.assess",
        &format!("{} no_action", own.id)
    ));
    for report in [&other.id, &in_m.id] {
        let refused = assess(&state, &charge, "chief", &close_call(report)).unwrap();
        assert!(refused.contains("no such report"), "{refused}");
        assert_eq!(stored(&state, report).state, ReportState::Open);
    }
}

#[test]
fn a_second_notice_with_the_same_subject_updates_the_open_one() {
    let dir = tempfile::tempdir().unwrap();
    let state = station(dir.path());
    let scope = ReportScope::Station("worker".to_owned());
    let first = put(
        &state,
        scope.clone(),
        "station:worker",
        notice("Disk is falling", Some("disk"), None),
    );
    assert!(!first.updated);
    let second = put(
        &state,
        scope.clone(),
        "station:worker",
        notice("Disk is at 91%", Some("disk"), None),
    );
    assert!(second.updated, "the same subject updates");
    assert_eq!(second.id, first.id);
    assert_eq!(second.occurrences, 2);
    let held = stored(&state, &first.id);
    assert_eq!(held.title, "Disk is at 91%");
    assert_eq!(held.occurrences, 2);
    assert!(held.last_reported.is_some());
    let open = state
        .intake
        .reports(
            &crate::directorates::registry::reports::ReportFilter::all().in_scope(scope.clone()),
        )
        .unwrap();
    assert_eq!(open.len(), 1, "one Report for the subject");
    // Another subject is another Report; once the first is closed, the subject files anew.
    let other = put(
        &state,
        scope.clone(),
        "station:worker",
        notice("Memory is low", Some("memory"), None),
    );
    assert_ne!(other.id, first.id);
    assess(
        &state,
        &ChargeScope::Station("worker".to_owned()),
        "chief",
        &close_call(&first.id),
    )
    .unwrap();
    let again = put(
        &state,
        scope,
        "station:worker",
        notice("Disk is falling again", Some("disk"), None),
    );
    assert!(!again.updated);
    assert_ne!(again.id, first.id);
}

#[test]
fn the_backlog_notice_stays_one_report_and_its_count_ignores_charge_notices() {
    let dir = tempfile::tempdir().unwrap();
    let state = station(dir.path());
    // What a person or an Agent filed in the global scope is the backlog M assesses.
    for index in 0..3 {
        let mut report = Report::new(
            format!("proposal-{index}"),
            ReportScope::Global,
            "memory",
            crate::directorates::registry::logbook::Severity::Info,
            format!("Title {index}"),
            "Text",
            ReportFiler::Person {
                person: "operator".to_owned(),
            },
            1.0,
        );
        report.state = ReportState::Open;
        state.intake.file_report(&report).unwrap();
    }
    let count = |state: &DaemonState| area::unassessed(state, &ChargeScope::M);
    assert_eq!(count(&state), 3);
    let mut ids = std::collections::BTreeSet::new();
    for reached in 98..=104 {
        let placed = put(
            &state,
            ReportScope::M,
            "m",
            notice(
                &format!("Unassessed report backlog reached {reached}"),
                None,
                None,
            ),
        );
        ids.insert(placed.id);
        assert_eq!(
            count(&state),
            3,
            "a notice a charge filed never grows the count it reports"
        );
    }
    assert_eq!(
        ids.len(),
        1,
        "the backlog notice is one Report, updated in place"
    );
    let held = stored(&state, ids.iter().next().unwrap());
    assert_eq!(held.title, "Unassessed report backlog reached 104");
    assert_eq!(held.occurrences, 7);
}

#[test]
fn a_station_dark_flag_closes_when_the_station_checks_in() {
    let dir = tempfile::tempdir().unwrap();
    let state = station(dir.path());
    let placed = put(
        &state,
        ReportScope::M,
        "m",
        notice("Station worker is dark", None, Some("station-dark:worker")),
    );
    assert_eq!(
        stored(&state, &placed.id).condition,
        Some(ReportCondition::StationDark {
            station: "worker".to_owned()
        })
    );
    // No word from the Station yet: the flag stays.
    assert!(conditions::sweep(&state).is_empty());
    assert_eq!(stored(&state, &placed.id).state, ReportState::Open);
    // The Station checks in: the next pass closes it, with the reason as its resolution.
    state
        .intake
        .check_in("worker", crate::wire::CheckIn::default())
        .unwrap();
    assert_eq!(conditions::sweep(&state), vec![placed.id.clone()]);
    let closed = stored(&state, &placed.id);
    assert_eq!(closed.state, ReportState::Closed);
    let resolution = closed.resolution.unwrap();
    assert_eq!(resolution.by, conditions::CLEARED_BY);
    assert!(resolution.note.unwrap().contains("checked in again"));
    assert!(audited(
        &state,
        conditions::CLEARED_BY,
        conditions::CLEARED_ACTION,
        &format!("{} station-dark:worker", placed.id)
    ));
    // A second pass has nothing left to close.
    assert!(conditions::sweep(&state).is_empty());
}

#[test]
fn a_report_without_a_condition_is_never_closed_by_the_pass() {
    let dir = tempfile::tempdir().unwrap();
    let state = station(dir.path());
    let placed = put(&state, ReportScope::M, "m", notice("A thing", None, None));
    state
        .intake
        .check_in("worker", crate::wire::CheckIn::default())
        .unwrap();
    assert!(conditions::sweep(&state).is_empty());
    assert_eq!(stored(&state, &placed.id).state, ReportState::Open);
}

fn m_charge() -> Charge {
    Charge::new(
        ChargeScope::M,
        crate::directorates::m::charges::ChargeDefinition::new("chief"),
    )
}

/// A notice of `kind` in M's scope, filed by M's charge, as a tool files it.
fn notice_of_kind(title: &str, kind: &str, condition: Option<&str>) -> Notice {
    let filing = ReportFiling {
        title: title.to_owned(),
        text: format!("Text of {title}"),
        severity: Some("warning".to_owned()),
        kind: Some(kind.to_owned()),
        ..ReportFiling::default()
    };
    Notice::new(filing, None, condition).unwrap()
}

#[test]
fn a_notice_tied_to_any_tracked_condition_is_not_open_work_and_one_with_none_is() {
    let dir = tempfile::tempdir().unwrap();
    let state = station(dir.path());
    let charge = m_charge();
    let open = |state: &DaemonState| -> Vec<String> {
        area::own_notices(state, &charge)
            .into_iter()
            .map(|notice| notice.id)
            .collect()
    };
    // Each tracked condition closes its notice itself: the charge is not woken for it.
    for condition in [
        "station-dark:worker",
        "charge-lapsed:station:worker",
        "charge-failed:operation:G",
        "source-poll-frozen:G/tracker",
        "station-health:worker:memory",
    ] {
        put(
            &state,
            ReportScope::M,
            "m",
            notice_of_kind(
                &format!("About {condition}"),
                "charge-notice",
                Some(condition),
            ),
        );
        assert!(open(&state).is_empty(), "{condition}");
    }
    // A notice that names none is the charge's to settle, and no backlog.
    let loose = put(
        &state,
        ReportScope::M,
        "m",
        notice_of_kind("Disk fell", "charge-notice", None),
    );
    assert_eq!(open(&state), vec![loose.id.clone()]);
    assert_eq!(area::unassessed(&state, &ChargeScope::M), 0);
    // What a person decides, or the Station closes itself, is not it either.
    for kind in notice::SETTLED_ELSEWHERE {
        put(
            &state,
            ReportScope::M,
            "m",
            notice_of_kind(&format!("A {kind}"), kind, None),
        );
    }
    assert_eq!(open(&state), vec![loose.id.clone()]);
    // Another charge's notice is not this one's.
    put(
        &state,
        ReportScope::Operation("G".to_owned()),
        "operation:G",
        notice_of_kind("G's notice", "charge-notice", None),
    );
    assert_eq!(open(&state), vec![loose.id.clone()]);
    // Settled, it is no longer open work.
    let m = DecisionDesk::for_m(state.clone(), "chief".to_owned(), "m".to_owned());
    m.assess(close_call(&loose.id)).unwrap();
    assert!(open(&state).is_empty());
}

#[test]
fn an_area_with_only_a_notice_of_its_own_open_has_open_work_and_names_it_for_the_timer() {
    let dir = tempfile::tempdir().unwrap();
    let state = station(dir.path());
    let charge = m_charge();
    let quiet = area::survey(&state, &charge, &mut Default::default(), 1.0);
    assert!(!quiet.has_open_work());
    let placed = put(
        &state,
        ReportScope::M,
        "m",
        notice_of_kind("Disk fell", "charge-notice", None),
    );
    let survey = area::survey(&state, &charge, &mut Default::default(), 1.0);
    assert_eq!(survey.open_reports, 0, "it is no backlog");
    assert!(survey.has_open_work());
    let said = serde_json::to_string(&survey.summary()).unwrap();
    assert!(said.contains(&placed.id), "{said}");
    assert!(said.contains("do not file another notice"), "{said}");
}
