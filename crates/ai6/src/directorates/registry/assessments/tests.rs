//! Assessing Reports, with a stand-in charge: it calls the same functions the charge's tool and
//! the gateway call, under its own name.

use std::sync::Arc;
use std::time::Duration;

use super::*;
use crate::bounds::TimeLimit;
use crate::directorates::registry::approvals::Ruling;
use crate::directorates::registry::limits::{RegistryLimits, ReportLimits};
use crate::directorates::registry::logbook::Severity;
use crate::directorates::registry::reports::ReportFiler;
use crate::directorates::registry::sources::SourceItem;
use crate::directorates::registry::store::DEFAULT_LEASE;
use crate::directorates::registry::suite::{Store, TestRegistry, backend_tests};

backend_tests!(
    a_report_assessed_mission_closes_when_its_mission_settles,
    awaiting_comes_back_at_its_deadline_and_a_question_stays_within_the_handling_mark,
    a_decision_closes_when_its_green_ink_is_signed,
    a_duplicate_links_both_reports_and_a_crossing_is_checked,
    an_assessment_sets_credibility_priority_and_judgement,
    a_sources_reliability_follows_the_rule_in_the_settings,
    the_sweep_reads_every_page_of_assessed_reports,
    an_expired_question_is_enacted_where_the_operation_allows_it,
    without_the_switch_an_expired_question_is_parked_and_says_why,
    an_expired_question_is_asked_again_and_then_parked,
    an_expired_question_is_parked_as_its_charge_asked,
    two_sweeps_at_once_settle_a_question_once,
    a_person_who_acts_in_the_same_moment_is_not_overruled,
    a_restart_between_settling_and_closing_closes_the_report,
    a_question_a_person_wrote_on_waits_for_an_answer,
    a_question_asked_after_a_rejection_waits_until_a_person_opens_the_report,
    a_question_a_person_rejected_and_asks_again_waits_for_a_person,
    a_rejection_counts_after_its_question_was_asked_again,
    two_questions_of_one_report_in_the_same_second_are_two,
    a_question_whose_report_was_opened_again_is_over,
    a_charge_answers_what_a_person_wrote_on_its_question,
    only_an_operations_charge_answers_a_question,
    what_the_expiry_does_is_not_done_where_its_entry_cannot_be_written,
    what_was_said_of_a_question_goes_with_its_report,
);

const CHARGE: &str = "charge:operation:G";

fn agent() -> ReportFiler {
    ReportFiler::Agent {
        agent: "007".to_owned(),
        run: "run-1".to_owned(),
        mission: "G-1".to_owned(),
    }
}

fn operation(id: &str) -> ReportScope {
    ReportScope::Operation(id.to_owned())
}

fn filed(store: &dyn RegistryBackend, id: &str) -> Report {
    filed_in(store, id, "G")
}

fn filed_in(store: &dyn RegistryBackend, id: &str, scope: &str) -> Report {
    let report = Report::new(
        id,
        operation(scope),
        "finding",
        Severity::Info,
        format!("Title of {id}"),
        "What was seen.",
        agent(),
        100.0,
    );
    store.file_report(&report).unwrap();
    report
}

fn reads_g(scope: &ReportScope) -> bool {
    *scope == operation("G")
}

fn assessed(
    store: &dyn RegistryBackend,
    settings: &ReportSettings,
    id: &str,
    verdict: Verdict,
    at: f64,
) -> io::Result<Report> {
    assess(
        store,
        &Assessment::new(id, verdict, "from reading it", CHARGE, at),
        &Context::within(settings, &reads_g),
    )
}

fn audits(store: &dyn RegistryBackend, action: &str) -> usize {
    store
        .audit_records()
        .unwrap()
        .iter()
        .filter(|record| record.action == action)
        .count()
}

/// A Mission of `G` that exists in the Registry, claimed and so not yet settled; its UID.
fn mission(store: &dyn RegistryBackend, n: u32) -> String {
    let item = SourceItem {
        id: format!("o/r#{n}"),
        title: "Fix the build".to_owned(),
        body: "It fails.".to_owned(),
        url: None,
        labels: Vec::new(),
        author: None,
        updated: "2026-01-01T00:00:00Z".to_owned(),
        code: None,
        code_tag: None,
        event: None,
    };
    store
        .ingest_source_item("G", "github", &item, "station-a")
        .unwrap();
    let lease = store
        .claim_with_lease(
            None,
            "station-a",
            DEFAULT_LEASE,
            crate::LeaseMeta::default(),
        )
        .unwrap()
        .unwrap();
    lease.key().to_owned()
}

/// Settles the claimed Mission `uid`.
fn settle(store: &dyn RegistryBackend, uid: &str, ok: bool) {
    let brief = store.read_claimed(uid).unwrap().unwrap();
    let outcome = crate::MissionOutcome::bare(ok);
    assert!(
        store
            .finish(&brief, &outcome, ok, None, Some("station-a"))
            .unwrap()
    );
}

fn a_report_assessed_mission_closes_when_its_mission_settles(store: &dyn Store) {
    let registry: Arc<dyn TestRegistry> = store.handle();
    let store = registry.as_ref();
    let settings = ReportSettings::default();
    let done = mission(store, 1);
    filed(store, "r-done");
    // The Mission has to be the Operation's own, and named.
    assert!(
        assessed(
            store,
            &settings,
            "r-done",
            Verdict::Mission { mission: None },
            200.0
        )
        .is_err()
    );
    let other = Verdict::Mission {
        mission: Some("no-such-mission".to_owned()),
    };
    assert!(assessed(store, &settings, "r-done", other, 200.0).is_err());

    let report = assessed(
        store,
        &settings,
        "r-done",
        Verdict::Mission {
            mission: Some(done.clone()),
        },
        200.0,
    )
    .unwrap();
    assert_eq!(report.state, ReportState::Assessed);
    assert!(report.about_mission(&done), "the Report names its Mission");
    assert_eq!(report.assessment.as_ref().unwrap().by, CHARGE);
    assert_eq!(audits(store, "report.assess"), 1);

    // While the Mission has not settled, nothing closes.
    assert!(sweep(store, 300.0, &settings).unwrap().closed.is_empty());
    assert_eq!(
        store.report("r-done").unwrap().unwrap().state,
        ReportState::Assessed
    );
    // An assessed Report is not assessed again.
    let again = assessed(store, &settings, "r-done", Verdict::NoAction, 210.0).unwrap_err();
    assert!(again.to_string().contains("only an open report"));

    settle(store, &done, true);
    let closed = sweep(store, 400.0, &settings).unwrap().closed;
    assert_eq!(closed.len(), 1);
    let report = store.report("r-done").unwrap().unwrap();
    assert_eq!(report.state, ReportState::Closed);
    let resolution = report.resolution.as_ref().unwrap();
    assert_eq!(resolution.outcome.as_deref(), Some("mission_done"));
    assert!(resolution.note.as_deref().unwrap().contains(&done));
    assert_eq!(resolution.at, 400.0);
    assert_eq!(audits(store, "report.close"), 1);
    // The resolution is kept, and closing twice changes nothing.
    assert!(sweep(store, 500.0, &settings).unwrap().closed.is_empty());
    assert_eq!(audits(store, "report.close"), 1);

    // The source's tally counts a Mission that settled done as the Report being right.
    let source = store.report_source("agent:007").unwrap();
    assert_eq!((source.counted, source.confirmed), (1, 1));
    assert_eq!(
        source.reliability,
        Reliability::F,
        "too few counted to rate yet"
    );

    // A Mission that settles failed closes its Report too, the moment the Station says so.
    let lost = mission(store, 2);
    filed(store, "r-failed");
    assessed(
        store,
        &settings,
        "r-failed",
        Verdict::Mission {
            mission: Some(lost.clone()),
        },
        600.0,
    )
    .unwrap();
    settle(store, &lost, false);
    let closed = mission_settled(store, &lost, 700.0, &settings).unwrap();
    assert_eq!(closed.len(), 1);
    assert_eq!(
        closed[0].resolution.as_ref().unwrap().outcome.as_deref(),
        Some("mission_failed")
    );
    let source = store.report_source("agent:007").unwrap();
    assert_eq!((source.counted, source.confirmed), (2, 2));

    // Another Operation's Mission is refused.
    let item = SourceItem {
        id: "o/r#9".to_owned(),
        title: "Elsewhere".to_owned(),
        body: String::new(),
        url: None,
        labels: Vec::new(),
        author: None,
        updated: "2026-01-01T00:00:00Z".to_owned(),
        code: None,
        code_tag: None,
        event: None,
    };
    store
        .ingest_source_item("H", "github", &item, "station-a")
        .unwrap();
    let foreign = store.list_new().unwrap()[0].key();
    filed(store, "r-foreign");
    let refused = assessed(
        store,
        &settings,
        "r-foreign",
        Verdict::Mission {
            mission: Some(foreign),
        },
        800.0,
    )
    .unwrap_err();
    assert!(
        refused
            .to_string()
            .contains("not in the report's Operation")
    );
}

fn awaiting_comes_back_at_its_deadline_and_a_question_stays_within_the_handling_mark(
    store: &dyn Store,
) {
    let registry: Arc<dyn TestRegistry> = store.handle();
    let store = registry.as_ref();
    let settings = ReportSettings::default();
    filed(store, "r-ask");
    let question = |via: Option<&str>| Verdict::Awaiting {
        question: "Which branch is the target?".to_owned(),
        of: Some("cable:heads-of-station".to_owned()),
        via: via.map(str::to_owned),
        until: 1_000.0,
    };
    // A Report with no mark is the narrowest: its question may not leave the Operation.
    let refused = assessed(store, &settings, "r-ask", question(Some("peers")), 200.0).unwrap_err();
    assert!(
        refused.to_string().contains("may not go as far as peers"),
        "{refused}"
    );
    assert_eq!(
        store.report("r-ask").unwrap().unwrap().state,
        ReportState::Open
    );
    assert_eq!(
        audits(store, "report.assess"),
        0,
        "a refusal is not audited as given"
    );
    let unknown = assessed(store, &settings, "r-ask", question(Some("moon")), 200.0).unwrap_err();
    assert!(
        unknown
            .to_string()
            .contains("not one of the handling marks")
    );
    // A deadline that is not ahead is refused.
    let past = Verdict::Awaiting {
        question: "q".to_owned(),
        of: None,
        via: None,
        until: 150.0,
    };
    assert!(assessed(store, &settings, "r-ask", past, 200.0).is_err());

    store
        .change_report("r-ask", &mut |report| {
            report.handling = Some("peers".to_owned());
            Ok(())
        })
        .unwrap();
    let report = assessed(store, &settings, "r-ask", question(Some("peers")), 200.0).unwrap();
    assert_eq!(report.state, ReportState::Assessed);
    let assessment = report.assessment.as_ref().unwrap();
    assert_eq!(assessment.verdict, "awaiting");
    assert_eq!(assessment.until, Some(1_000.0));
    assert!(
        assessment
            .waits_for
            .as_deref()
            .unwrap()
            .contains("Which branch")
    );
    assert!(
        assessment
            .waits_for
            .as_deref()
            .unwrap()
            .contains("heads-of-station")
    );
    assert_eq!(audits(store, "report.assess"), 1);
    assert_eq!(audits(store, "report.cross"), 1, "the crossing is audited");

    // Not before its deadline; then it is open again, audited, with its assessment kept.
    assert!(sweep(store, 999.0, &settings).unwrap().reopened.is_empty());
    let swept = sweep(store, 1_000.0, &settings).unwrap();
    assert_eq!(swept.reopened.len(), 1);
    let report = store.report("r-ask").unwrap().unwrap();
    assert_eq!(report.state, ReportState::Open);
    // The same write says its charge is still to be told, so a Station that stops now loses nothing.
    assert_eq!((report.untold, report.untold_reason), (Some(1_000.0), None));
    assert_eq!(report.deadline, None);
    assert_eq!(report.assessment.as_ref().unwrap().verdict, "awaiting");
    assert_eq!(audits(store, "report.reopen"), 1);
    assert!(
        sweep(store, 2_000.0, &settings)
            .unwrap()
            .reopened
            .is_empty()
    );
    // It can be assessed again once open.
    assessed(store, &settings, "r-ask", Verdict::NoAction, 1_100.0).unwrap();

    // Later: a date, a condition, or both; a condition alone comes back only when reopened.
    filed(store, "r-later");
    let none = Verdict::Later {
        until: None,
        condition: None,
    };
    assert!(assessed(store, &settings, "r-later", none, 200.0).is_err());
    let report = assessed(
        store,
        &settings,
        "r-later",
        Verdict::Later {
            until: None,
            condition: Some("after the release".to_owned()),
        },
        200.0,
    )
    .unwrap();
    assert_eq!(report.state, ReportState::Assessed);
    assert!(
        sweep(store, 10_000.0, &settings)
            .unwrap()
            .reopened
            .is_empty()
    );
    assert!(reopen(store, "r-later", "person-1", " ", 300.0).is_err());
    let opened = reopen(store, "r-later", "person-1", "the release shipped", 300.0).unwrap();
    assert_eq!(opened.state, ReportState::Open);
    assert_eq!(audits(store, "report.reopen"), 2);
    assert!(
        reopen(store, "r-later", "person-1", "again", 310.0)
            .unwrap_err()
            .to_string()
            .contains("open already")
    );

    // A closed Report reopens too, and loses its resolution.
    let closed = store.report("r-ask").unwrap().unwrap();
    assert_eq!(closed.state, ReportState::Closed);
    let opened = reopen(store, "r-ask", "person-1", "it was not nothing", 400.0).unwrap();
    assert_eq!((opened.state, opened.resolution), (ReportState::Open, None));
}

fn a_decision_closes_when_its_green_ink_is_signed(store: &dyn Store) {
    let registry: Arc<dyn TestRegistry> = store.handle();
    let store = registry.as_ref();
    let settings = ReportSettings::default();
    let decide = |id: &str, at: f64, ttl: u64| {
        filed(store, id);
        let mut context = Context::within(&settings, &reads_g);
        context.request_ttl = Duration::from_secs(ttl);
        context.agent = "007";
        assess(
            store,
            &Assessment::new(
                id,
                Verdict::Decision {
                    question: "May we drop the old API?".to_owned(),
                },
                "it needs a person",
                CHARGE,
                at,
            ),
            &context,
        )
        .unwrap()
    };

    let report = decide("r-sign", 1_000.0, 3_600);
    assert_eq!(report.state, ReportState::Assessed);
    let link = report
        .links
        .iter()
        .find(|link| link.kind == ReportLinkKind::Decision)
        .expect("a decision links its request")
        .clone();
    let ApprovalStatus::Pending(request) = store.approval("G", &link.id, 1_001.0).unwrap().unwrap()
    else {
        panic!("the request waits for a signature");
    };
    assert_eq!(request.scope.kind, DECISION_KIND);
    assert!(request.scope.target.contains("r-sign"));
    assert_eq!(request.reason, "May we drop the old API?");
    assert!(sweep(store, 1_100.0, &settings).unwrap().closed.is_empty());

    store
        .decide_approval(
            "G",
            &link.id,
            &Ruling::approve("person-1", 1, 1_200.0, 9_000.0),
        )
        .unwrap();
    let swept = sweep(store, 1_300.0, &settings).unwrap();
    assert_eq!(swept.closed.len(), 1);
    let report = store.report("r-sign").unwrap().unwrap();
    assert_eq!(report.state, ReportState::Closed);
    let resolution = report.resolution.as_ref().unwrap();
    assert_eq!(resolution.outcome.as_deref(), Some("decision_approved"));
    assert_eq!(resolution.note.as_deref(), Some("approved by person-1"));

    // A refusal closes it as rejected.
    let report = decide("r-refused", 2_000.0, 3_600);
    let id = report
        .links
        .iter()
        .find(|link| link.kind == ReportLinkKind::Decision)
        .unwrap()
        .id
        .clone();
    store
        .decide_approval("G", &id, &Ruling::reject("person-1", 1, 2_100.0, None))
        .unwrap();
    sweep(store, 2_200.0, &settings).unwrap();
    let report = store.report("r-refused").unwrap().unwrap();
    assert_eq!(
        report.resolution.unwrap().outcome.as_deref(),
        Some("decision_rejected")
    );

    // A request nobody signs expires, and its Report comes back rather than stay closed on
    // an answer nobody gave.
    decide("r-silent", 3_000.0, 60);
    assert!(
        sweep(store, 3_030.0, &settings)
            .unwrap()
            .reopened
            .is_empty()
    );
    let swept = sweep(store, 3_100.0, &settings).unwrap();
    assert_eq!(swept.reopened.len(), 1);
    assert_eq!(
        store.report("r-silent").unwrap().unwrap().state,
        ReportState::Open
    );

    // The two signed ones counted toward the source: one confirmed, one not.
    let source = store.report_source("agent:007").unwrap();
    assert_eq!((source.counted, source.confirmed), (2, 1));
}

fn a_duplicate_links_both_reports_and_a_crossing_is_checked(store: &dyn Store) {
    let registry: Arc<dyn TestRegistry> = store.handle();
    let store = registry.as_ref();
    let settings = ReportSettings::default();
    filed(store, "r-first");
    filed(store, "r-second");
    let itself = Verdict::Duplicate {
        of: "r-first".to_owned(),
    };
    assert!(assessed(store, &settings, "r-first", itself, 200.0).is_err());

    let report = assessed(
        store,
        &settings,
        "r-second",
        Verdict::Duplicate {
            of: "r-first".to_owned(),
        },
        200.0,
    )
    .unwrap();
    assert_eq!(report.state, ReportState::Closed);
    assert_eq!(
        report.resolution.as_ref().unwrap().note.as_deref(),
        Some("duplicate of r-first")
    );
    let link = |kind, id: &str| ReportLink::new(kind, id);
    assert!(
        report
            .links
            .contains(&link(ReportLinkKind::Report, "r-first"))
    );
    let first = store.report("r-first").unwrap().unwrap();
    assert!(
        first
            .links
            .contains(&link(ReportLinkKind::Report, "r-second")),
        "the report it repeats names it back"
    );
    assert_eq!(
        first.state,
        ReportState::Open,
        "what it repeats is not closed by it"
    );
    // A duplicate is not counted toward its source: it says nothing of whether it was right.
    assert_eq!(store.report_source("agent:007").unwrap().counted, 0);

    // Related closes too, and names a Mission or evidence when it is not a Report.
    filed(store, "r-related");
    let related = assessed(
        store,
        &settings,
        "r-related",
        Verdict::Related {
            to: "build-log-17".to_owned(),
        },
        210.0,
    )
    .unwrap();
    assert_eq!(related.state, ReportState::Closed);
    assert!(
        related
            .links
            .contains(&link(ReportLinkKind::Evidence, "build-log-17"))
    );

    // Another Operation's Report: not unless the assessor reads it, and only as far as both
    // Reports' handling marks allow.
    filed_in(store, "r-other", "H");
    filed(store, "r-mine");
    let to_other = || Verdict::Duplicate {
        of: "r-other".to_owned(),
    };
    let refused = assessed(store, &settings, "r-mine", to_other(), 300.0).unwrap_err();
    assert!(
        refused.to_string().contains("scope you may not read"),
        "{refused}"
    );
    let reads_both = |_: &ReportScope| true;
    let crossing = |at: f64| {
        assess(
            store,
            &Assessment::new("r-mine", to_other(), "same fault", CHARGE, at),
            &Context::within(&settings, &reads_both),
        )
    };
    let refused = crossing(300.0).unwrap_err();
    assert!(refused.to_string().contains("narrowest mark"), "{refused}");
    for id in ["r-mine", "r-other"] {
        store
            .change_report(id, &mut |report| {
                report.handling = Some("compartments".to_owned());
                Ok(())
            })
            .unwrap();
    }
    let crossed = crossing(310.0).unwrap();
    assert_eq!(crossed.state, ReportState::Closed);
    assert_eq!(audits(store, "report.cross"), 1, "the crossing is audited");
    assert!(
        store
            .report("r-other")
            .unwrap()
            .unwrap()
            .links
            .contains(&link(ReportLinkKind::Report, "r-mine"))
    );
}

fn an_assessment_sets_credibility_priority_and_judgement(store: &dyn Store) {
    let registry: Arc<dyn TestRegistry> = store.handle();
    let store = registry.as_ref();
    let settings = ReportSettings::default();
    filed(store, "r-graded");
    let with = |credibility, priority: Option<&str>| {
        assess(
            store,
            &Assessment::new("r-graded", Verdict::NoAction, "known", CHARGE, 200.0)
                .believed(credibility)
                .prioritised(priority)
                .judged(Judgement::parse(Some("Highly-Likely"), Some("moderate")).unwrap()),
            &Context::within(&settings, &reads_g),
        )
    };
    assert!(with(Some(7), None).is_err(), "credibility is 1 to 6");
    assert!(with(Some(1), None).is_err(), "1 needs a corroborating link");
    assert!(
        with(None, Some("whenever")).is_err(),
        "a priority is from the list"
    );
    assert_eq!(
        audits(store, "report.assess"),
        0,
        "a refused assessment is not given"
    );
    assert_eq!(
        store.report("r-graded").unwrap().unwrap().state,
        ReportState::Open
    );

    let report = with(Some(3), Some("high")).unwrap();
    assert_eq!(
        (report.credibility, report.priority.as_deref()),
        (Some(3), Some("high"))
    );
    let judgement = report.assessment.as_ref().unwrap().judgement.unwrap();
    assert_eq!(judgement.likelihood, Likelihood::HighlyLikely);
    assert_eq!(judgement.confidence, Confidence::Moderate);
    assert_eq!(
        judgement.statement(),
        "highly likely (80-90%), moderate confidence"
    );
    assert_eq!(
        report.assessment.as_ref().unwrap().comment.as_deref(),
        Some("known"),
        "the comment is apart from the Report's words"
    );
    assert_eq!(report.text, "What was seen.");

    // 1 is allowed with a corroborating link, which a `related` tie provides.
    filed(store, "r-confirmed");
    let confirmed = assess(
        store,
        &Assessment::new(
            "r-confirmed",
            Verdict::Related {
                to: "probe-3".to_owned(),
            },
            "a probe read it back",
            CHARGE,
            210.0,
        )
        .believed(Some(1)),
        &Context::within(&settings, &reads_g),
    )
    .unwrap();
    assert_eq!(confirmed.credibility, Some(1));

    // Only both words, or neither.
    assert!(Judgement::parse(Some("likely"), None).is_err());
    assert_eq!(Judgement::parse(None, None).unwrap(), None);
    assert!(Judgement::parse(Some("probably"), Some("high")).is_err());
}

fn a_sources_reliability_follows_the_rule_in_the_settings(store: &dyn Store) {
    let registry: Arc<dyn TestRegistry> = store.handle();
    let store = registry.as_ref();
    let settings = ReportSettings {
        rating_min_reports: 2,
        ..ReportSettings::default()
    };
    // Two Reports the charge saw nothing in: counted, and not confirmed.
    for (n, id) in ["r-a", "r-b"].into_iter().enumerate() {
        filed(store, id);
        assessed(store, &settings, id, Verdict::NoAction, 200.0 + n as f64).unwrap();
    }
    let source = store.report_source("agent:007").unwrap();
    assert_eq!((source.counted, source.confirmed), (2, 0));
    assert_eq!(source.reliability, Reliability::E);
    assert_eq!(source.rated, 201.0);

    // The Reports behind the rating are shown with it.
    let standing = standing(store, "agent:007").unwrap();
    assert_eq!(standing.source.reliability, Reliability::E);
    let mut behind: Vec<&str> = standing
        .behind
        .iter()
        .map(|report| report.id.as_str())
        .collect();
    behind.sort_unstable();
    assert_eq!(behind, ["r-a", "r-b"]);
    assert!(
        standing.behind.iter().all(
            |report| report.resolution.as_ref().unwrap().outcome.as_deref() == Some("no_action")
        )
    );

    // Another source with Missions that settled done earns its way up, by the deployment's bands.
    for (n, id) in ["r-c", "r-d"].into_iter().enumerate() {
        store
            .file_report(&Report::new(
                id,
                operation("G"),
                "finding",
                Severity::Info,
                "t",
                "x",
                ReportFiler::Probe {
                    probe: "deliverables".to_owned(),
                },
                100.0,
            ))
            .unwrap();
        let uid = mission(store, 10 + n as u32);
        assessed(
            store,
            &settings,
            id,
            Verdict::Mission {
                mission: Some(uid.clone()),
            },
            200.0,
        )
        .unwrap();
        settle(store, &uid, true);
    }
    sweep(store, 300.0, &settings).unwrap();
    let probe = store.report_source("probe:deliverables").unwrap();
    assert_eq!((probe.counted, probe.confirmed), (2, 2));
    assert_eq!(probe.reliability, Reliability::A);

    // An outcome the rule does not count leaves the tally alone.
    let stricter = ReportSettings {
        rating_counts: vec!["mission_done".to_owned()],
        ..settings.clone()
    };
    filed(store, "r-e");
    assessed(store, &stricter, "r-e", Verdict::NoAction, 400.0).unwrap();
    assert_eq!(store.report_source("agent:007").unwrap().counted, 2);
}

#[test]
fn the_probability_words_and_their_bands_are_the_yardsticks() {
    let words: Vec<(String, &str)> = [
        "remote chance",
        "highly unlikely",
        "unlikely",
        "realistic_possibility",
        "LIKELY",
        "highly-likely",
        "almost certain",
    ]
    .into_iter()
    .map(|word| {
        let parsed: Likelihood = word.parse().unwrap();
        (parsed.words().to_owned(), parsed.band())
    })
    .collect();
    assert_eq!(
        words,
        [
            ("remote chance".to_owned(), "under 5%"),
            ("highly unlikely".to_owned(), "10-20%"),
            ("unlikely".to_owned(), "25-35%"),
            ("realistic possibility".to_owned(), "40-50%"),
            ("likely".to_owned(), "55-75%"),
            ("highly likely".to_owned(), "80-90%"),
            ("almost certain".to_owned(), "over 95%"),
        ]
    );
    assert!("certain".parse::<Likelihood>().is_err());
    assert!("sure".parse::<Confidence>().is_err());
    assert_eq!("High".parse::<Confidence>().unwrap(), Confidence::High);
}

#[test]
fn a_verdict_takes_only_what_it_needs() {
    let parse = |word: &str, parts: VerdictParts<'_>| Verdict::parse(word, &parts, 100.0);
    assert_eq!(
        parse("mission", VerdictParts::default()),
        Ok(Verdict::Mission { mission: None })
    );
    assert!(parse("duplicate", VerdictParts::default()).is_err());
    assert!(parse("related", VerdictParts::default()).is_err());
    assert!(
        parse(
            "awaiting",
            VerdictParts {
                question: Some("q"),
                ..VerdictParts::default()
            }
        )
        .is_err()
    );
    assert!(parse("decision", VerdictParts::default()).is_err());
    assert!(parse("later", VerdictParts::default()).is_err());
    assert!(
        parse(
            "no_action",
            VerdictParts {
                of: Some("x"),
                ..VerdictParts::default()
            }
        )
        .is_err()
    );
    assert!(
        parse(
            "mission",
            VerdictParts {
                wait_seconds: Some(5),
                ..VerdictParts::default()
            }
        )
        .is_err()
    );
    assert!(parse("closed", VerdictParts::default()).is_err());
    assert_eq!(
        parse(
            "later",
            VerdictParts {
                wait_seconds: Some(60),
                condition: Some("after the release"),
                ..VerdictParts::default()
            }
        ),
        Ok(Verdict::Later {
            until: Some(160.0),
            condition: Some("after the release".to_owned())
        })
    );
}

#[test]
fn a_tally_becomes_a_reliability_by_the_bands() {
    let bands = [90, 75, 50, 25];
    let of = |confirmed, counted| reliability_of(confirmed, counted, &bands);
    assert_eq!(of(10, 10), Reliability::A);
    assert_eq!(of(8, 10), Reliability::B);
    assert_eq!(of(5, 10), Reliability::C);
    assert_eq!(of(3, 10), Reliability::D);
    assert_eq!(of(2, 10), Reliability::E);
    assert_eq!(of(0, 0), Reliability::E);
    assert_eq!(
        reliability_of(10, 10, &[]),
        Reliability::E,
        "no bands, no letters above E"
    );
}

#[test]
fn a_handling_mark_lets_a_report_go_as_far_as_it_says() {
    let settings = ReportSettings::default();
    let mut report = Report::new(
        "r",
        operation("G"),
        "finding",
        Severity::Info,
        "t",
        "x",
        agent(),
        100.0,
    );
    assert!(settings.permits(&report, "operation").is_ok());
    assert!(
        settings.permits(&report, "compartments").is_err(),
        "unmarked is the narrowest"
    );
    report.handling = Some("compartments".to_owned());
    assert!(settings.permits(&report, "compartments").is_ok());
    assert!(settings.permits(&report, "peers").is_err());
    report.handling = Some("peers".to_owned());
    assert!(settings.permits(&report, "peers").is_ok());
    assert!(
        settings.permits(&report, "tracker").is_err(),
        "an unknown crossing is refused"
    );
}

fn the_sweep_reads_every_page_of_assessed_reports(store: &dyn Store) {
    let mut limits = crate::directorates::registry::limits::RegistryLimits::default();
    limits.reports.page = crate::bounds::Limit::at(2);
    let registry: Arc<dyn TestRegistry> = store.handle_with(limits);
    let store = registry.as_ref();
    let settings = ReportSettings::default();
    // Three Reports with time left come first in the listing, and fill its page of two; the two
    // behind them are due.
    for (id, priority, until) in [
        ("p-1", "normal", 5_000.0),
        ("p-2", "normal", 5_000.0),
        ("p-3", "normal", 5_000.0),
        ("p-4", "low", 150.0),
        ("p-5", "low", 150.0),
    ] {
        filed(store, id);
        let mut assessment = Assessment::new(
            id,
            Verdict::Later {
                until: Some(until),
                condition: None,
            },
            "not yet",
            CHARGE,
            120.0,
        );
        assessment.priority = Some(priority);
        assess(store, &assessment, &Context::within(&settings, &reads_g)).unwrap();
    }
    let swept = sweep(store, 1_000.0, &settings).unwrap();
    let mut reopened: Vec<&str> = swept.reopened.iter().map(|r| r.id.as_str()).collect();
    reopened.sort_unstable();
    assert_eq!(reopened, ["p-4", "p-5"], "the Reports past the first page");
}

const ENACTS: OnExpiry = OnExpiry::EnactRecommendation;
const REFUSAL: &str = "default_on_expiry of the Operation's charge is re_ask";

/// Rules that enact, or with `refusal` do not, and ask a question again once.
fn rules(refusal: Option<&str>) -> ExpiryRules {
    ExpiryRules {
        enact_refusal: refusal.map(str::to_owned),
        re_asks: Limit::at(1),
        request_ttl: Duration::from_secs(60),
        approval_ttl: Duration::from_secs(600),
    }
}

/// A Report whose question the charge refers at 1000, to expire at 1060, with `recommended` and
/// what its expiry was asked to do under a switch that enacts; the ID of its request.
fn referred(
    store: &dyn RegistryBackend,
    id: &str,
    recommended: Option<Recommended>,
    asked: Option<OnExpiry>,
) -> String {
    filed(store, id);
    asks(store, id, recommended, asked, 1_000.0)
}

/// [`referred`] of the open Report `id` at `at`, to expire a minute later.
fn asks(
    store: &dyn RegistryBackend,
    id: &str,
    recommended: Option<Recommended>,
    asked: Option<OnExpiry>,
    at: f64,
) -> String {
    let settings = ReportSettings::default();
    let mut context = Context::within(&settings, &reads_g);
    context.request_ttl = Duration::from_secs(60);
    let question = "May we drop the old API?".to_owned();
    let decision = Assessment::new(
        id,
        Verdict::Decision { question },
        "it needs a person",
        CHARGE,
        at,
    );
    let why = recommended.map(|_| "nobody calls it");
    let referring = Referring::new(recommended, why, asked, ENACTS).unwrap();
    let report = assess(store, &decision.referring(referring), &context).unwrap();
    assert_eq!(report.state, ReportState::Assessed);
    questions_of(&report).next().unwrap().to_owned()
}

/// A person's words on revision 1 of `request` at `at`.
fn says(store: &dyn RegistryBackend, request: &str, at: f64) {
    let said = Amendment::Say {
        by: "person-1".to_owned(),
        revision: 1,
        text: "who still calls it?".to_owned(),
        at,
    };
    store.amend_approval("G", request, &said, at).unwrap();
}

/// The charge's answer to `request` at 1010, with nothing in it yet.
fn answering(request: &str) -> QuestionAnswer<'_> {
    QuestionAnswer {
        keeps: false,
        request,
        by: CHARGE,
        text: None,
        again: None,
        at: 1_010.0,
        request_ttl: Duration::from_secs(60),
    }
}

/// Why `request`, which expired, is parked.
fn parked(store: &dyn RegistryBackend, request: &str, now: f64) -> Option<String> {
    let referral = store.referral("G", request).unwrap().unwrap();
    let expired = decided(store, request, now);
    referral.parked_since(&expired).map(str::to_owned)
}

fn a_question_a_person_wrote_on_waits_for_an_answer(store: &dyn Store) {
    let registry = store.handle();
    let store = registry.as_ref();
    let approve = Some(Recommended::Approve);
    let asked = [
        referred(store, "r-1", approve, Some(ENACTS)),
        referred(store, "r-2", Some(Recommended::Reject), Some(ENACTS)),
        referred(store, "r-3", approve, Some(OnExpiry::ReAsk)),
        referred(store, "r-4", approve, Some(OnExpiry::Park)),
    ];
    for request in &asked {
        says(store, request, 1_005.0);
    }
    let answered = referred(store, "r-5", approve, Some(ENACTS));
    says(store, &answered, 1_005.0);
    let mut answer = answering(&answered);
    answer.text = Some("nobody");
    answer_question(store, "G", &answer).unwrap();

    let allow = |_: &str| Some(rules(None));
    let swept = pass(store, 1_061.0, &allow);
    assert_eq!(swept.closed.len(), 1, "the one that was answered");
    assert_eq!(swept.closed[0].id, "r-5");
    for (request, id) in asked.iter().zip(["r-1", "r-2", "r-3", "r-4"]) {
        let why = parked(store, request, 1_062.0).unwrap();
        assert_eq!(why, "person-1 wrote on it and nobody answered");
        assert_eq!(state_of(store, id), ReportState::Assessed);
    }
    assert_eq!(audits(store, PARKED_ACTION), 4);
    assert_eq!(audits(store, RE_ASKED_ACTION), 0);

    // Asked again, it waits for the person, and the words still wait for an answer.
    let again = Rearming::new("person-1", 1_100.0, None);
    let request = store
        .rearm_approval("G", &asked[0], &again, 1_200.0)
        .unwrap();
    assert_eq!(request.awaiting, crate::Awaiting::Person);
    assert_eq!(pass(store, 1_201.0, &allow), Swept::default());
    assert!(parked(store, &asked[0], 1_202.0).is_some());
}

fn a_question_asked_after_a_rejection_waits_until_a_person_opens_the_report(store: &dyn Store) {
    let registry = store.handle();
    let store = registry.as_ref();
    let approve = Some(Recommended::Approve);
    let allow = |_: &str| Some(rules(None));
    let first = referred(store, "r-1", approve, Some(ENACTS));
    let note = Some("clients still call it".to_owned());
    let reject = Ruling::reject("person-1", 1, 1_010.0, note);
    store.decide_approval("G", &first, &reject).unwrap();
    // Opened by its charge between two sweeps: what was rejected is on the Report all the same.
    let opened = reopen(store, "r-1", CHARGE, "asking in other words", 1_020.0).unwrap();
    let rejection = last_rejection(store, &opened, 1_020.0).unwrap().unwrap();
    assert_eq!(
        (
            rejection.request.as_str(),
            rejection.by.as_str(),
            rejection.at,
            rejection.note.as_deref()
        ),
        (
            first.as_str(),
            "person-1",
            1_010.0,
            Some("clients still call it")
        )
    );

    for (n, asked) in [ENACTS, OnExpiry::ReAsk, OnExpiry::Park]
        .into_iter()
        .enumerate()
    {
        let at = 1_100.0 + 100.0 * n as f64;
        let question = asks(store, "r-1", approve, Some(asked), at);
        let referral = store.referral("G", &question).unwrap().unwrap();
        assert_eq!(referral.rejected.as_ref(), Some(&rejection));
        assert_eq!(pass(store, at + 61.0, &allow), Swept::default());
        let why = parked(store, &question, at + 62.0).unwrap();
        assert!(why.contains("person-1 rejected"), "{why}");
        assert_eq!(state_of(store, "r-1"), ReportState::Assessed);
        let report = store.report("r-1").unwrap().unwrap();
        let sight = crate::directorates::m::reports::ReportSight::Content;
        let mut view = crate::directorates::m::reports::report_view(&report, sight, None);
        show_questions(store, &mut view, &report, at + 62.0);
        let ReportView::Content(content) = view else {
            panic!("its content is shown");
        };
        assert_eq!(content.rejected.as_ref(), Some(&rejection));
        assert_eq!(content.referred.unwrap().request, question);
        reopen(store, "r-1", CHARGE, "asking in other words", at + 70.0).unwrap();
    }
    assert_eq!(audits(store, ENACTED_ACTION), 0);
    assert_eq!(audits(store, RE_ASKED_ACTION), 0);

    // A person opens the Report: its next question may do what its charge asks.
    let question = asks(store, "r-1", approve, Some(ENACTS), 1_500.0);
    reopen_by_person(store, "r-1", "person-1", "look again", 1_510.0).unwrap();
    assert!(parked(store, &question, 1_511.0).is_some());
    let question = asks(store, "r-1", approve, Some(ENACTS), 1_600.0);
    let referral = store.referral("G", &question).unwrap().unwrap();
    assert_eq!(
        (referral.on_expiry, referral.rejected),
        (ENACTS, Some(rejection)),
        "and it still shows what was rejected"
    );
    assert_eq!(pass(store, 1_661.0, &allow).closed.len(), 1);
    assert_eq!(audits(store, ENACTED_ACTION), 1);
}

fn a_question_a_person_rejected_and_asks_again_waits_for_a_person(store: &dyn Store) {
    let registry = store.handle();
    let store = registry.as_ref();
    let request = referred(store, "r-1", Some(Recommended::Approve), Some(ENACTS));
    let reject = Ruling::reject("person-1", 1, 1_010.0, None);
    store.decide_approval("G", &request, &reject).unwrap();
    let rejected = decided(store, &request, 1_011.0);
    asked_again_after_rejection(store, &rejected).unwrap();
    let again = Rearming::new("person-2", 1_020.0, None);
    store
        .rearm_approval("G", &request, &again, 1_080.0)
        .unwrap();
    let allow = |_: &str| Some(rules(None));
    assert_eq!(pass(store, 1_081.0, &allow), Swept::default());
    let why = parked(store, &request, 1_082.0).unwrap();
    assert_eq!(why, "person-1 rejected it before");
    let referral = store.referral("G", &request).unwrap().unwrap();
    assert_eq!(referral.rejected.unwrap().by, "person-1");
}

/// The question of `id` a person rejected at 1010 and another asked again at 1020, to expire at 1080.
fn rejected_and_asked_again(store: &dyn RegistryBackend, id: &str) -> String {
    let request = referred(store, id, Some(Recommended::Approve), Some(ENACTS));
    let reject = Ruling::reject("person-1", 1, 1_010.0, None);
    store.decide_approval("G", &request, &reject).unwrap();
    asked_again_after_rejection(store, &decided(store, &request, 1_011.0)).unwrap();
    let again = Rearming::new("person-2", 1_020.0, None);
    store
        .rearm_approval("G", &request, &again, 1_080.0)
        .unwrap();
    request
}

fn a_rejection_counts_after_its_question_was_asked_again(store: &dyn Store) {
    let registry = store.handle();
    let store = registry.as_ref();
    let approve = Some(Recommended::Approve);
    let allow = |_: &str| Some(rules(None));
    let enacts = || Referring::new(approve, Some("nobody calls it"), Some(ENACTS), ENACTS).unwrap();

    // A person writes on it, and the charge asks for its recommendation in the next revision.
    let request = rejected_and_asked_again(store, "r-1");
    let asked = store.pending_approvals("G", 1_021.0).unwrap().remove(0);
    let said = Amendment::Say {
        by: "person-2".to_owned(),
        revision: asked.revision,
        text: "who still calls it?".to_owned(),
        at: 1_025.0,
    };
    store.amend_approval("G", &request, &said, 1_025.0).unwrap();
    let mut answer = answering(&request);
    answer.at = 1_030.0;
    answer.text = Some("nobody");
    answer.again = Some(AskedAgain {
        question: None,
        referring: enacts(),
    });
    answer_question(store, "G", &answer).unwrap();
    assert_eq!(pass(store, 1_091.0, &allow), Swept::default());
    let why = parked(store, &request, 1_092.0).unwrap();
    assert!(why.contains("person-1 rejected"), "{why}");

    // The charge opens the Report and asks another question.
    rejected_and_asked_again(store, "r-2");
    reopen(store, "r-2", CHARGE, "asking in other words", 1_100.0).unwrap();
    let another = asks(store, "r-2", approve, Some(ENACTS), 1_110.0);
    assert_eq!(pass(store, 1_171.0, &allow), Swept::default());
    let why = parked(store, &another, 1_172.0).unwrap();
    assert!(why.contains("person-1 rejected"), "{why}");
    assert_eq!(audits(store, ENACTED_ACTION), 0);

    // A person opens it: what was rejected before that stands in the way of nothing.
    reopen_by_person(store, "r-2", "person-2", "look again", 1_200.0).unwrap();
    asks(store, "r-2", approve, Some(ENACTS), 1_210.0);
    assert_eq!(pass(store, 1_271.0, &allow).closed.len(), 1);
    assert_eq!(audits(store, ENACTED_ACTION), 1);
}

fn two_questions_of_one_report_in_the_same_second_are_two(store: &dyn Store) {
    let registry = store.handle();
    let store = registry.as_ref();
    let first = referred(store, "r-1", None, None);
    reopen(store, "r-1", CHARGE, "asking in other words", 1_000.0).unwrap();
    let second = asks(store, "r-1", None, None, 1_000.0);
    assert_ne!(first, second);
    let waiting = store.pending_approvals("G", 1_001.0).unwrap();
    assert_eq!(waiting.len(), 1, "the first was taken back");
    assert_eq!(waiting[0].id, second);
}

fn a_question_whose_report_was_opened_again_is_over(store: &dyn Store) {
    let registry = store.handle();
    let store = registry.as_ref();
    let request = referred(store, "r-1", Some(Recommended::Approve), Some(ENACTS));
    let asked = store.pending_approvals("G", 1_001.0).unwrap().remove(0);
    assert_eq!(question_over(store, &asked).unwrap(), None);
    reopen_by_person(store, "r-1", "person-1", "look again", 1_010.0).unwrap();
    assert_eq!(store.pending_approvals("G", 1_011.0).unwrap(), []);
    let withdrawn = decided(store, &request, 1_011.0);
    assert_eq!(withdrawn.decision, Decision::Expired);
    assert_eq!(
        parked(store, &request, 1_011.0).as_deref(),
        Some(OPENED_AGAIN)
    );
    assert_eq!(question_over(store, &asked).unwrap(), Some(OPENED_AGAIN));
    assert_eq!(audits(store, WITHDRAWN_ACTION), 1);
    let allow = |_: &str| Some(rules(None));
    assert_eq!(pass(store, 1_061.0, &allow), Swept::default());
    assert_eq!(audits(store, ENACTED_ACTION), 0);

    // One a person had decided stands as it is.
    let request = asks(store, "r-1", None, None, 1_100.0);
    let reject = Ruling::reject("person-1", 1, 1_110.0, None);
    store.decide_approval("G", &request, &reject).unwrap();
    reopen(store, "r-1", CHARGE, "asking in other words", 1_120.0).unwrap();
    assert_eq!(
        decided(store, &request, 1_121.0).decision,
        Decision::Rejected
    );
    assert_eq!(audits(store, WITHDRAWN_ACTION), 1);
}

fn a_charge_answers_what_a_person_wrote_on_its_question(store: &dyn Store) {
    let registry = store.handle();
    let store = registry.as_ref();
    let request = referred(store, "r-1", Some(Recommended::Approve), Some(ENACTS));
    let refused = |answer: &QuestionAnswer<'_>| answer_question(store, "G", answer).unwrap_err();
    let mut answer = answering(&request);
    answer.text = Some("nobody");
    let error = refused(&answer);
    assert!(error.to_string().contains("nobody wrote on"), "{error}");
    // The question of a charge that kept the Operation before is the one's that keeps it now.
    let mut keeper = answer.clone();
    (keeper.by, keeper.keeps) = ("charge:operation:H", true);
    let error = refused(&keeper);
    assert!(error.to_string().contains("nobody wrote on"), "{error}");
    says(store, &request, 1_005.0);
    assert!(
        refused(&answering(&request))
            .to_string()
            .contains("say something")
    );
    let mut other = answer.clone();
    other.by = "charge:operation:H";
    assert_eq!(refused(&other).kind(), io::ErrorKind::NotFound);
    assert_eq!(
        answer_question(store, "H", &answer).unwrap_err().kind(),
        io::ErrorKind::NotFound
    );
    assert_eq!(audits(store, REPLIED_ACTION), 0, "nothing was done");

    // It answers and asks in other words, as the next revision.
    let why = Some("two clients call it");
    answer.again = Some(AskedAgain {
        question: Some("May we drop it in May?"),
        referring: Referring::new(Some(Recommended::Reject), why, None, OnExpiry::Park).unwrap(),
    });
    let asked = answer_question(store, "G", &answer).unwrap();
    assert_eq!(
        (asked.id.as_str(), asked.revision, asked.awaiting),
        (request.as_str(), 2, crate::Awaiting::Person)
    );
    assert_eq!(asked.reason, "May we drop it in May?");
    assert_eq!(asked.expires_at, 1_070.0);
    let said = asked.thread.last().unwrap();
    assert_eq!((said.by.as_str(), said.text.as_str()), (CHARGE, "nobody"));
    let referral = store.referral("G", &request).unwrap().unwrap();
    assert_eq!(
        (referral.recommended, referral.reason.as_deref()),
        (Some(Recommended::Reject), why)
    );
    let report = store.report("r-1").unwrap().unwrap();
    assert_eq!(
        report.assessment.unwrap().waits_for.as_deref(),
        Some("May we drop it in May?")
    );
    assert_eq!(audits(store, REPLIED_ACTION), 1);
    assert_eq!(audits(store, REVISED_ACTION), 1);
    // The person's signature on what they read before is not one of what it asks now.
    let stale = Ruling::approve("person-1", 1, 1_020.0, 9_000.0);
    assert!(store.decide_approval("G", &request, &stale).is_err());
}

fn only_an_operations_charge_answers_a_question(store: &dyn Store) {
    let registry = store.handle();
    let store = registry.as_ref();
    let referred = referred(store, "r-1", None, None);
    filed(store, "r-2");
    let settings = ReportSettings::default();
    let question = "May we drop it?".to_owned();
    let decision = Verdict::Decision { question };
    let by_person = Assessment::new("r-2", decision, "ask", "person-1", 1_000.0);
    assess(store, &by_person, &Context::within(&settings, &reads_g)).unwrap();
    let waiting = store.pending_approvals("G", 1_001.0).unwrap();
    assert_eq!(waiting.len(), 2);
    for request in &waiting {
        let refused = words_refused(store, request).unwrap();
        assert_eq!(refused.is_none(), request.id == referred, "{refused:?}");
    }
}

fn what_the_expiry_does_is_not_done_where_its_entry_cannot_be_written(store: &dyn Store) {
    let registry = store.handle();
    let store = registry.as_ref();
    let request = referred(store, "r-1", Some(Recommended::Approve), Some(ENACTS));
    let entry = |action: &str| {
        AuditRecord::of_expiry(action, "G", &request, 1_060.0, "q".to_owned(), 1_061.0)
    };
    let ruling = Ruling::approve(EXPIRY_SIGNER, 1, 1_061.0, 2_000.0);
    let rearming = Rearming::new(EXPIRY_SIGNER, 1_061.0, None);
    let mut bad = entry(ENACTED_ACTION);
    bad.actor = String::new();
    // It expires first, which is what the Registry reads of the clock.
    let expired = decided(store, &request, 1_061.0);
    assert!(
        store
            .settle_expired_approval("G", &request, &ruling, &bad)
            .is_err()
    );
    assert!(
        store
            .rearm_approval_said("G", &request, &rearming, 1_200.0, Some(&bad))
            .is_err()
    );
    assert_eq!(decided(store, &request, 1_061.0), expired);
    assert_eq!(audits(store, ENACTED_ACTION), 0);

    let said = entry(ENACTED_ACTION);
    let settle = || store.settle_expired_approval("G", &request, &ruling, &said);
    assert!(settle().unwrap().is_some());
    assert_eq!(settle().unwrap(), None);
    assert_eq!(audits(store, ENACTED_ACTION), 1, "one act, one entry");
}

fn what_was_said_of_a_question_goes_with_its_report(store: &dyn Store) {
    let registry = store.handle_with(RegistryLimits {
        reports: ReportLimits {
            keep_closed: TimeLimit::secs(1_000),
            ..ReportLimits::default()
        },
        ..RegistryLimits::default()
    });
    let store = registry.as_ref();
    let allow = |_: &str| Some(rules(None));
    referred(store, "r-1", None, None);
    reopen_by_person(store, "r-1", "person-1", "look again", 1_010.0).unwrap();
    let old = asks(
        store,
        "r-1",
        Some(Recommended::Approve),
        Some(ENACTS),
        1_020.0,
    );
    let stays = referred(store, "r-2", None, None);
    assert_eq!(pass(store, 1_081.0, &allow).closed.len(), 1);
    assert!(store.opening("r-1").unwrap().is_some());
    // Filed long after, the closed Report is dropped.
    let next = Report::new(
        "r-3",
        operation("G"),
        "finding",
        Severity::Info,
        "Later",
        "What was seen.",
        agent(),
        9_000.0,
    );
    store.file_report(&next).unwrap();
    assert_eq!(store.report("r-1").unwrap(), None);
    assert_eq!(store.referral("G", &old).unwrap(), None);
    assert_eq!(store.opening("r-1").unwrap(), None);
    assert!(store.referral("G", &stays).unwrap().is_some());
}

fn pass(store: &dyn RegistryBackend, now: f64, rules: RulesOf<'_>) -> Swept {
    sweep_under(store, now, &ReportSettings::default(), rules).unwrap()
}

fn state_of(store: &dyn RegistryBackend, id: &str) -> ReportState {
    store.report(id).unwrap().unwrap().state
}

fn decided(store: &dyn RegistryBackend, request: &str, now: f64) -> Approval {
    match store.approval("G", request, now).unwrap() {
        Some(ApprovalStatus::Decided(approval)) => approval,
        other => panic!("{request} is not decided: {other:?}"),
    }
}

fn an_expired_question_is_enacted_where_the_operation_allows_it(store: &dyn Store) {
    let registry = store.handle();
    let store = registry.as_ref();
    let approve = referred(store, "r-yes", Some(Recommended::Approve), None);
    let reject = referred(store, "r-no", Some(Recommended::Reject), Some(ENACTS));
    let kept = store.referral("G", &approve).unwrap().unwrap();
    assert_eq!(
        (kept.by.as_str(), kept.reason.as_deref(), kept.on_expiry),
        (CHARGE, Some("nobody calls it"), ENACTS)
    );
    let allow = |_: &str| Some(rules(None));
    assert_eq!(pass(store, 1_059.0, &allow), Swept::default());

    let swept = pass(store, 1_061.0, &allow);
    assert_eq!((swept.closed.len(), swept.reopened.len()), (2, 0));
    for (id, request, decision, outcome) in [
        ("r-yes", &approve, Decision::Approved, "decision_approved"),
        ("r-no", &reject, Decision::Rejected, "decision_rejected"),
    ] {
        let settled = decided(store, request, 1_062.0);
        assert_eq!(settled.decision, decision);
        assert_eq!(settled.signer, EXPIRY_SIGNER, "never a person's signature");
        assert!(settled.note.unwrap().contains(CHARGE));
        let resolution = store.report(id).unwrap().unwrap().resolution.unwrap();
        assert_eq!(resolution.outcome.as_deref(), Some(outcome));
        let note = resolution.note.unwrap();
        assert!(note.contains(CHARGE) && note.contains("no person decided it"));
    }
    assert_eq!(audits(store, ENACTED_ACTION), 2);
}

fn without_the_switch_an_expired_question_is_parked_and_says_why(store: &dyn Store) {
    let registry = store.handle();
    let store = registry.as_ref();
    let request = referred(store, "r-1", Some(Recommended::Approve), Some(ENACTS));
    // The switch allowed it when the question was filed, and does not when it expires.
    let refuse = |_: &str| Some(rules(Some(REFUSAL)));
    for now in [1_061.0, 1_062.0] {
        assert_eq!(pass(store, now, &refuse), Swept::default());
    }
    assert_eq!(state_of(store, "r-1"), ReportState::Assessed);
    let expired = decided(store, &request, 1_063.0);
    assert_eq!(expired.decision, Decision::Expired);
    let referral = store.referral("G", &request).unwrap().unwrap();
    assert_eq!(referral.parked_since(&expired), Some(REFUSAL));
    assert_eq!(audits(store, PARKED_ACTION), 1, "parked once, said once");
    // A switch changed later does not enact what is parked.
    assert_eq!(
        pass(store, 1_064.0, &|_| Some(rules(None))),
        Swept::default()
    );
    assert_eq!(audits(store, ENACTED_ACTION), 0);

    // A person asks it again and decides it.
    let again = Rearming::new("person-1", 1_100.0, None);
    store
        .rearm_approval("G", &request, &again, 1_200.0)
        .unwrap();
    let approve = Ruling::approve("person-1", 1, 1_110.0, 9_000.0);
    store.decide_approval("G", &request, &approve).unwrap();
    assert_eq!(pass(store, 1_120.0, &refuse).closed.len(), 1);
    let resolution = store.report("r-1").unwrap().unwrap().resolution.unwrap();
    assert_eq!(resolution.note.as_deref(), Some("approved by person-1"));
}

fn an_expired_question_is_asked_again_and_then_parked(store: &dyn Store) {
    let registry = store.handle();
    let store = registry.as_ref();
    let request = referred(store, "r-1", None, Some(OnExpiry::ReAsk));
    let allow = |_: &str| Some(rules(None));
    assert_eq!(pass(store, 1_061.0, &allow), Swept::default());
    let Some(ApprovalStatus::Pending(asked)) = store.approval("G", &request, 1_062.0).unwrap()
    else {
        panic!("it is asked again");
    };
    assert_eq!((asked.re_asks, asked.expires_at), (1, 1_121.0));
    assert_eq!(state_of(store, "r-1"), ReportState::Assessed);
    assert_eq!(audits(store, RE_ASKED_ACTION), 1);

    assert_eq!(pass(store, 1_122.0, &allow), Swept::default());
    let expired = decided(store, &request, 1_123.0);
    let referral = store.referral("G", &request).unwrap().unwrap();
    let why = referral.parked_since(&expired).unwrap();
    assert!(why.contains("re_asks allows (1)"), "{why}");
    assert_eq!(audits(store, RE_ASKED_ACTION), 1);
}

fn an_expired_question_is_parked_as_its_charge_asked(store: &dyn Store) {
    let registry = store.handle();
    let store = registry.as_ref();
    let asked = referred(store, "r-1", None, Some(OnExpiry::Park));
    // The switch enacts, and there is nothing to enact.
    let nothing = referred(store, "r-2", None, None);
    // A sweep with no rules, and one of a Station that does not know the Operation, wait.
    let settings = ReportSettings::default();
    assert_eq!(sweep(store, 1_061.0, &settings).unwrap(), Swept::default());
    assert_eq!(pass(store, 1_061.0, &|_| None), Swept::default());
    assert_eq!(audits(store, PARKED_ACTION), 0);

    let allow = |_: &str| Some(rules(None));
    assert_eq!(pass(store, 1_061.0, &allow), Swept::default());
    for (request, says) in [(asked, CHARGE), (nothing, "no recommendation")] {
        let referral = store.referral("G", &request).unwrap().unwrap();
        let expired = decided(store, &request, 1_062.0);
        let why = referral.parked_since(&expired).unwrap();
        assert!(why.contains(says), "{why}");
    }
    for id in ["r-1", "r-2"] {
        assert_eq!(state_of(store, id), ReportState::Assessed);
    }
}

fn two_sweeps_at_once_settle_a_question_once(store: &dyn Store) {
    let first = store.handle();
    referred(first.as_ref(), "r-1", Some(Recommended::Approve), None);
    // The second pass runs whole after the first read the question as expired.
    let second = store.handle();
    let allow = |_: &str| Some(rules(None));
    let meanwhile = |_: &str| {
        assert_eq!(pass(second.as_ref(), 1_061.0, &allow).closed.len(), 1);
        Some(rules(None))
    };
    assert_eq!(pass(first.as_ref(), 1_061.0, &meanwhile), Swept::default());
    assert_eq!(audits(first.as_ref(), ENACTED_ACTION), 1);
    assert_eq!(audits(first.as_ref(), CLOSE_ACTION), 1);

    // And from two threads, over several questions of each kind.
    let referring = [
        (Some(Recommended::Approve), None),
        (Some(Recommended::Reject), None),
        (None, Some(OnExpiry::ReAsk)),
        (None, Some(OnExpiry::Park)),
    ];
    for (n, (recommended, asked)) in referring.into_iter().enumerate() {
        referred(first.as_ref(), &format!("r-t{n}"), recommended, asked);
    }
    let start = std::sync::Barrier::new(2);
    let closed: usize = std::thread::scope(|scope| {
        let threads = [&first, &second].map(|handle| {
            let start = &start;
            scope.spawn(move || {
                start.wait();
                let allow = |_: &str| Some(rules(None));
                pass(handle.as_ref(), 1_061.0, &allow).closed.len()
            })
        });
        threads.map(|each| each.join().unwrap()).iter().sum()
    });
    let store = first.as_ref();
    // One pass may read a question the other has settled and not closed yet: the next closes it.
    let closed = closed + pass(store, 1_061.0, &allow).closed.len();
    assert_eq!(closed, 2, "each Report closes once");
    assert_eq!(audits(store, ENACTED_ACTION), 3);
    assert_eq!(audits(store, RE_ASKED_ACTION), 1);
    assert_eq!(audits(store, PARKED_ACTION), 1);
    let source = store.report_source("agent:007").unwrap();
    assert_eq!(source.counted, 3, "each is counted once");
}

fn a_person_who_acts_in_the_same_moment_is_not_overruled(store: &dyn Store) {
    let registry = store.handle();
    let store = registry.as_ref();
    let request = referred(store, "r-1", Some(Recommended::Approve), None);
    let again = Rearming::new("person-1", 1_061.0, None);
    // The person asks it again after the pass read it as expired.
    let asks = |_: &str| {
        store
            .rearm_approval("G", &request, &again, 1_200.0)
            .unwrap();
        Some(rules(None))
    };
    assert_eq!(pass(store, 1_061.0, &asks), Swept::default());
    assert!(matches!(
        store.approval("G", &request, 1_062.0).unwrap(),
        Some(ApprovalStatus::Pending(_))
    ));
    // It expires again, and this time the person has also rejected it.
    let again = Rearming::new("person-1", 1_201.0, None);
    let rejects = |_: &str| {
        store
            .rearm_approval("G", &request, &again, 1_300.0)
            .unwrap();
        let reject = Ruling::reject("person-1", 1, 1_201.0, None);
        store.decide_approval("G", &request, &reject).unwrap();
        Some(rules(None))
    };
    assert_eq!(pass(store, 1_201.0, &rejects), Swept::default());
    assert_eq!(decided(store, &request, 1_202.0).signer, "person-1");
    assert_eq!(audits(store, ENACTED_ACTION), 0);
    assert_eq!(pass(store, 1_203.0, &|_| None).closed.len(), 1);
    let resolution = store.report("r-1").unwrap().unwrap().resolution.unwrap();
    assert_eq!(resolution.note.as_deref(), Some("rejected by person-1"));
}

fn a_restart_between_settling_and_closing_closes_the_report(store: &dyn Store) {
    let before = store.handle();
    let request = referred(before.as_ref(), "r-1", Some(Recommended::Approve), None);
    let ruling = Ruling::approve(EXPIRY_SIGNER, 1, 1_061.0, 2_000.0);
    let said = AuditRecord::of_expiry(ENACTED_ACTION, "G", &request, 1_060.0, "q".into(), 1_061.0);
    let settle = |ruling: &Ruling| before.settle_expired_approval("G", &request, ruling, &said);
    let person = Ruling::approve("person-1", 1, 1_061.0, 2_000.0);
    assert_eq!(
        settle(&person).unwrap_err().kind(),
        io::ErrorKind::InvalidInput,
        "a person decides a request that waits"
    );
    let stale = Ruling::approve(EXPIRY_SIGNER, 2, 1_061.0, 2_000.0);
    assert_eq!(settle(&stale).unwrap(), None);
    assert!(settle(&ruling).unwrap().is_some());
    assert_eq!(settle(&ruling).unwrap(), None, "settled once");
    assert_eq!(state_of(before.as_ref(), "r-1"), ReportState::Assessed);
    drop(before);

    let after = store.handle();
    let swept = pass(after.as_ref(), 1_070.0, &|_| None);
    assert_eq!(swept.closed.len(), 1);
    let note = swept.closed[0].resolution.as_ref().unwrap().note.clone();
    assert!(note.unwrap().contains(CHARGE));
}

#[test]
fn a_recommendation_goes_only_with_a_decision() {
    let directory = tempfile::tempdir().unwrap();
    let store = crate::FileRegistry::open(directory.path());
    filed(&store, "r-1");
    let settings = ReportSettings::default();
    let referring = Referring::new(None, None, None, OnExpiry::Park).unwrap();
    let error = assess(
        &store,
        &Assessment::new("r-1", Verdict::NoAction, "why", CHARGE, 1.0).referring(referring),
        &Context::within(&settings, &reads_g),
    )
    .unwrap_err();
    assert_eq!(error.kind(), io::ErrorKind::InvalidInput);
}
