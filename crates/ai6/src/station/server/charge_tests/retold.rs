//! The notice that a Report is open again reaches its Operation's charge once: also when the first
//! try failed, when the Station stopped before it, and when another Station became the Headquarters.

use super::*;
use crate::directorates::registry::assessments;
use crate::directorates::registry::logbook::Severity;
use crate::directorates::registry::reports::{
    Report, ReportAssessment, ReportFiler, ReportScope, ReportState,
};
use crate::station::server::{assessing, health};

/// Station `name` of `root`'s Registry at `at`, whose charge may receive Cables when `granted`.
fn station_at(root: &Path, tag: &str, name: &str, granted: bool, at: i64) -> DaemonState {
    let extra = Extra {
        operation_cables: granted,
        ..Extra::default()
    };
    let mut state = station_with(root, tag, name, "", "", &extra);
    state.clock = Clock(Arc::new(move || at));
    state
}

/// Files the Report `id`, assessed to come back a second before `at`.
fn coming_back(state: &DaemonState, tag: &str, id: &str, at: i64) {
    let at = at as f64;
    state
        .intake
        .file_report(&Report::new(
            id,
            ReportScope::Operation(names(tag).0),
            "finding",
            Severity::Info,
            "a title",
            "what was seen",
            ReportFiler::BuiltIn,
            at - 100.0,
        ))
        .unwrap();
    state
        .intake
        .change_report(id, &mut |report| {
            let mut later = ReportAssessment::new("later", "007", at - 50.0);
            later.until = Some(at - 1.0);
            report.state = ReportState::Assessed;
            report.assessment = Some(later);
            Ok(())
        })
        .unwrap();
}

fn report(state: &DaemonState, id: &str) -> Report {
    state.intake.report(id).unwrap().unwrap()
}

/// How many notices that a Report is open again wait for the charge.
fn told(state: &DaemonState, tag: &str) -> usize {
    state
        .intake
        .cable_inbox(&names(tag).1, None, 100, None)
        .unwrap()
        .iter()
        .filter(|cable| cable.sender_agent() == "report:clock")
        .count()
}

/// What the Station says at check-in of notices that fail.
fn condition(state: &DaemonState) -> Option<String> {
    let found: Vec<_> = health::degradations(state)
        .into_iter()
        .filter(|found| found.kind == "report-notice")
        .collect();
    assert!(found.len() <= 1, "one for the Operation: {found:?}");
    found
        .into_iter()
        .next()
        .map(|found| format!("{}: {}", found.subject, found.reason))
}

#[test]
fn a_notice_no_grant_lets_through_says_so_and_arrives_once_from_the_next_headquarters() {
    let root = tempfile::tempdir().unwrap();
    let tag = "rt1";
    let now = Clock::system().now();
    let first = station_at(root.path(), tag, "retold-first", false, now);
    coming_back(&first, tag, "r-late", now);

    assessing::settle(&first);
    assessing::retell(&first, true);
    let kept = report(&first, "r-late");
    assert_eq!(kept.state, ReportState::Open);
    assert_eq!(kept.untold, Some(now as f64));
    let why = kept.untold_reason.unwrap();
    assert!(why.contains("no charge Agent may receive it"), "{why}");
    let said = condition(&first).expect("the Station says the notice fails");
    assert!(
        said.contains(&scope(tag)) && said.contains("r-late") && said.contains(&why),
        "{said}"
    );
    assert_eq!(told(&first, tag), 0);

    // Another Station leads, with the grant in place: not before the wait has passed, then once.
    let soon = station_at(root.path(), tag, "retold-second", true, now + 10);
    assessing::retell(&soon, true);
    assert_eq!(told(&soon, tag), 0);
    assert!(condition(&soon).is_some(), "it knows it from the Report");
    let second = station_at(root.path(), tag, "retold-second", true, now + 61);
    assessing::retell(&second, true);
    assert_eq!(told(&second, tag), 1);
    assert_eq!(condition(&second), None);
    let kept = report(&second, "r-late");
    assert_eq!((kept.untold, kept.untold_reason), (None, None));

    // The former Headquarters says nothing more, and neither it nor a restart sends another.
    assessing::retell(&first, false);
    assert_eq!(condition(&first), None);
    let restarted = station_at(root.path(), tag, "retold-first", true, now + 200);
    assessing::settle(&restarted);
    assessing::retell(&restarted, true);
    assert_eq!(told(&restarted, tag), 1);
}

#[test]
fn a_notice_the_registry_refuses_says_so_and_arrives_once_when_it_takes_them_again() {
    let root = tempfile::tempdir().unwrap();
    let tag = "rt2";
    let now = Clock::system().now();
    let mut state = station_at(root.path(), tag, "retold-store", true, now);
    coming_back(&state, tag, "r-late", now);
    // A file where the Registry keeps its Cables: every read and write of one fails.
    let cables = root.path().join("registry").join("cables");
    if cables.exists() {
        std::fs::remove_dir_all(&cables).unwrap();
    }
    std::fs::write(&cables, "not a directory").unwrap();

    assessing::settle(&state);
    let why = report(&state, "r-late").untold_reason.unwrap();
    assert_eq!(why, "the Registry could not take the notice");
    let said = condition(&state).expect("the Station says the notice fails");
    assert!(
        said.contains("r-late") && said.contains(&format!("{why}: ")),
        "with what the Registry said: {said}"
    );
    assert!(!said.contains("no charge Agent"), "{said}");

    // It still fails: the mark is renewed and nothing arrives.
    state.clock = Clock(Arc::new(move || now + 61));
    assessing::retell(&state, true);
    assert_eq!(report(&state, "r-late").untold, Some((now + 61) as f64));
    assert!(condition(&state).is_some());

    std::fs::remove_file(&cables).unwrap();
    state.clock = Clock(Arc::new(move || now + 122));
    assessing::retell(&state, true);
    assert_eq!(told(&state, tag), 1);
    assert_eq!(condition(&state), None);
    state.clock = Clock(Arc::new(move || now + 300));
    assessing::retell(&state, true);
    assert_eq!(told(&state, tag), 1);
}

#[test]
fn a_station_that_stopped_around_the_notice_leaves_it_to_arrive_once() {
    let root = tempfile::tempdir().unwrap();
    let tag = "rt3";
    let now = Clock::system().now();
    let stopped = station_at(root.path(), tag, "retold-stopped", true, now);
    coming_back(&stopped, tag, "r-before", now);
    // It opened the Report and stopped before it told anyone.
    let settings = stopped.config.report_settings().unwrap();
    let swept = assessments::sweep(stopped.intake.as_ref(), now as f64, &settings).unwrap();
    assert_eq!(swept.reopened.len(), 1);
    assert_eq!(told(&stopped, tag), 0);

    let next = station_at(root.path(), tag, "retold-next", true, now + 61);
    assessing::retell(&next, true);
    assert_eq!(told(&next, tag), 1);

    // It sent the notice and stopped before it said so on the Report.
    next.intake
        .change_report("r-before", &mut |report| {
            report.untold = Some(now as f64);
            Ok(())
        })
        .unwrap();
    let again = station_at(root.path(), tag, "retold-again", true, now + 200);
    assessing::retell(&again, true);
    assert_eq!(told(&again, tag), 1, "it is the notice already sent");
    assert_eq!(report(&again, "r-before").untold, None);
}
