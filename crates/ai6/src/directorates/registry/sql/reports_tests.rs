//! The Reports' move and tables: each is open or closed, in the order and of the revision it was,
//! and what a person forgot is nowhere.

use std::io;

use super::moves_tests::{
    columns, has_table, insert, int, make_earlier, make_version_4, raw, statements_of, text,
};
use super::tests::on_each_database;
use super::{SqlOptions, SqlRegistry};
use crate::bounds::{Limit, TimeLimit};
use crate::directorates::registry::backend::*;
use crate::directorates::registry::knowledge::{ReportQuery, index_words, matching};
use crate::directorates::registry::limits::RegistryLimits;
use crate::directorates::registry::reports::{
    Reliability, Report, ReportClearance, ReportFilter, ReportLink, ReportScope, ReportSource,
    ReportState, order_reports,
};

/// Digits below the microsecond, as a Station's clock gives them.
const AT: f64 = 1_766_000_000.123_456_7;

fn from_json(value: serde_json::Value) -> Report {
    serde_json::from_value(value).unwrap()
}

/// A Report with every field one can hold.
fn full() -> Report {
    from_json(serde_json::json!({
        "id": "full", "scope": "operation:G", "kind": "memory", "severity": "warning",
        "title": "Disk \"nearly\" full", "text": "Only 4% free on /var é\n", "summary": "low",
        "topics": ["disk", "Ops"],
        "filer": {"type": "agent", "agent": "007", "run": "run-1", "mission": "G-1"},
        "links": [{"kind": "mission", "id": "G-1"}, {"kind": "decision", "id": "d"},
            {"kind": "mission", "id": "G-1"}],
        "sub_source": "df", "from": AT - 9.0, "credibility": 2, "classification": "restricted",
        "handling": "operation", "compartments": ["A", "KESTREL", "B"],
        "tearline": {"text": "disk", "classification": "open", "compartments": ["A", "B"]},
        "priority": "high", "deadline": AT + 3_600.0,
        "item": {"id": "1", "title": "t", "body": "b", "url": null, "labels": ["x"],
            "author": "eve", "updated": "u", "code": null, "code_tag": "c", "event": null},
        "state": "closed",
        "assessment": {"verdict": "mission", "by": "person:ada", "at": AT + 0.3, "comment": "é",
            "judgement": {"likelihood": "likely", "confidence": "high"}, "waits_for": "G-2",
            "until": AT + 60.0, "role": "r", "agent": "008", "loadouts": []},
        "resolution": {"by": "ai6", "at": AT + 0.7, "note": "n", "outcome": "done"},
        "created": AT, "updated": AT + 0.7, "revision": 3, "updated_by": "person:ada",
        "exposures": ["tool:Bash"], "proposes": {"target": "m-1", "revision": 4, "forget": true},
        "untold": AT + 0.1, "untold_reason": "quiet", "subject": "s", "occurrences": 7,
        "last_reported": AT + 0.2, "condition": "station-dark:a", "also": ["station-dark:b"],
        "cleared": [{"condition": "station-dark:b", "at": AT + 0.4, "note": "back"}]
    }))
}

/// Reports of every state, scope, filer, priority and age, with ties in each.
fn reports() -> Vec<Report> {
    let filers = [
        serde_json::json!({"type": "source", "source": "github", "item": "7"}),
        serde_json::json!({"type": "agent", "agent": "007", "run": "r", "mission": "G-1"}),
        serde_json::json!({"type": "charge", "agent": "M", "scope": "m", "run": "r"}),
        serde_json::json!({"type": "person", "person": "ada"}),
        serde_json::json!({"type": "assistant", "person": "ada"}),
        serde_json::json!({"type": "outside", "person": "eve", "origin": "site"}),
        serde_json::json!({"type": "probe", "probe": "p"}),
        serde_json::json!({"type": "review", "mission": "G-1"}),
        serde_json::json!({"type": "watchdog"}),
        serde_json::json!({"type": "built_in"}),
    ];
    let mut made = vec![full()];
    for n in 0..60_usize {
        let state = ["open", "assessed", "closed", "standing"][n % 4];
        // Only a memory stands, or is a person's or everyone's.
        let known = state == "standing" || matches!(n % 5, 2 | 4);
        let mut report = serde_json::json!({
            "id": format!("r-{n:02}"),
            "scope": (["operation:G", "station:hq", "person:ada", "m", "global"][n % 5]),
            "kind": if known { "memory" } else { "finding" },
            "severity": "info", "title": format!("Title {}", n % 7),
            "text": format!("word{} naïve foo-bar 3.14", n % 6),
            "filer": filers[n % 10], "state": state,
            "created": AT + (n / 3) as f64, "updated": AT + 100.0 + (n % 9) as f64,
            "revision": n + 1,
        });
        if n % 3 == 0 {
            report["priority"] = ["high", "low", "unheard-of"][n / 3 % 3].into();
        }
        if n % 4 == 1 {
            report["deadline"] = (AT + (n % 8) as f64 * 0.000_000_3).into();
        }
        if n % 5 == 2 {
            report["credibility"] = (n % 5 + 2).into();
        }
        if n % 6 == 0 {
            report["links"] = serde_json::json!([{"kind": "mission", "id": "G-9"}]);
        }
        made.push(from_json(report));
    }
    let limits = RegistryLimits::default();
    for report in &made {
        report.validate(&limits.reports).unwrap();
    }
    made
}

fn insert_old(database: &coqui_db::Database, report: &Report) {
    let limits = RegistryLimits::default();
    insert(
        database,
        "INSERT INTO ai6_reports \
         (id, scope, state, kind, run_id, source_key, priority, deadline, credibility, created, \
         updated, record, revision, words) \
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12, 1, $13)",
        &[
            report.id.as_str().into(),
            report.scope.to_string().into(),
            report.state.to_string().into(),
            report.kind.as_str().into(),
            report.filer.run().unwrap_or_default().into(),
            report.filer.source_key().into(),
            report.priority.as_deref().unwrap_or_default().into(),
            report.deadline.map_or(coqui_db::Value::Null, Into::into),
            report
                .credibility
                .map_or(coqui_db::Value::Null, |value| i64::from(value).into()),
            report.created.into(),
            report.updated.into(),
            serde_json::to_string(report).unwrap().into(),
            index_words(report, limits.reports.index_bytes).into(),
        ],
    );
    for link in &report.links {
        insert(
            database,
            "INSERT INTO ai6_report_links (report_id, kind, target) VALUES ($1, $2, $3) \
             ON CONFLICT (report_id, kind, target) DO NOTHING",
            &[
                report.id.as_str().into(),
                ai6_diptel::word_of(&link.kind).into(),
                link.id.as_str().into(),
            ],
        );
    }
}

fn insert_version(database: &coqui_db::Database, report: &Report) {
    insert(
        database,
        "INSERT INTO ai6_report_versions (id, report_revision, record, revision) \
         VALUES ($1, $2, $3, 1)",
        &[
            report.id.as_str().into(),
            i64::try_from(report.revision).unwrap().into(),
            serde_json::to_string(report).unwrap().into(),
        ],
    );
}

fn sources() -> Vec<ReportSource> {
    let mut agent = ReportSource::new("agent:007").rated_at(Reliability::B, AT);
    (agent.counted, agent.confirmed) = (9, 4);
    vec![
        agent,
        ReportSource::new("source:github").rated_at(Reliability::A, AT + 0.000_000_3),
    ]
}

fn fill(location: &str, reports: &[Report]) {
    let database = raw(location);
    for report in reports {
        insert_old(&database, report);
    }
    for source in sources() {
        insert(
            &database,
            "INSERT INTO ai6_report_sources VALUES ($1, $2, $3, 1)",
            &[
                source.key.as_str().into(),
                source.reliability.to_string().into(),
                serde_json::to_string(&source).unwrap().into(),
            ],
        );
    }
}

fn assert_answers_as_before(registry: &SqlRegistry, reports: &[Report]) {
    for report in reports {
        assert_eq!(
            registry.report(&report.id).unwrap().as_ref(),
            Some(report),
            "{}",
            report.id
        );
    }
    let priorities = vec!["high".to_owned(), "low".to_owned()];
    let every = || ReportFilter::all().ordered_by(priorities.clone());
    let mut listed = 0;
    for filter in [
        every(),
        ReportFilter::all().ordered_by(Vec::new()),
        every().in_scope(ReportScope::Operation("G".to_owned())),
        every().in_state(ReportState::Open),
        every()
            .in_state(ReportState::Closed)
            .in_scope(ReportScope::M),
        every().of_kind("memory"),
        every().about_mission("G-9"),
        every().about_mission("G-1"),
        every().from_source("person:ada"),
        every()
            .from_source("agent:007")
            .in_state(ReportState::Assessed),
    ] {
        // The builds before read them all, and ordered them so.
        let mut wanted: Vec<Report> = reports
            .iter()
            .filter(|report| {
                let is = |wanted: &Option<String>, held: &str| {
                    wanted.as_deref().is_none_or(|wanted| wanted == held)
                };
                filter
                    .scope
                    .as_ref()
                    .is_none_or(|scope| *scope == report.scope)
                    && filter.state.is_none_or(|state| state == report.state)
                    && is(&filter.kind, &report.kind)
                    && is(&filter.source, &report.filer.source_key())
                    && filter.mission.as_ref().is_none_or(|mission| {
                        report
                            .links
                            .contains(&ReportLink::mission(mission.as_str()))
                    })
            })
            .cloned()
            .collect();
        order_reports(&filter.priorities, &sources(), &mut wanted);
        let ids = |reports: &[Report]| -> Vec<String> {
            reports.iter().map(|report| report.id.clone()).collect()
        };
        assert_eq!(
            ids(&registry.reports(&filter).unwrap()),
            ids(&wanted),
            "{filter:?}"
        );
        listed += wanted.len();
        let mut page = filter.clone().skipping(3);
        page.limit = Some(4);
        let wanted: Vec<Report> = wanted.into_iter().skip(3).take(4).collect();
        assert_eq!(ids(&registry.reports(&page).unwrap()), ids(&wanted));
    }
    assert!(listed > 150, "{listed}");
    let mut scopes: Vec<ReportScope> = Vec::new();
    for report in reports {
        if !scopes.contains(&report.scope) {
            scopes.push(report.scope.clone());
        }
    }
    assert_eq!(registry.report_scopes().unwrap().len(), scopes.len());
    for asked in ["word3", "NAÏVE", "bar", "14", "title disk", "nothing", ""] {
        let query = ReportQuery::words(asked);
        let found = registry.report_candidates(&scopes, &query).unwrap();
        let ids = |reports: Vec<Report>| -> Vec<String> {
            matching(reports, &query)
                .into_iter()
                .map(|report| report.id)
                .collect()
        };
        assert_eq!(ids(found), ids(reports.to_vec()), "{asked}");
    }
}

#[test]
fn reports_move_whole_answer_as_before_and_go_back() {
    on_each_database(|location| {
        make_version_4(location);
        let mut reports = reports();
        fill(location, &reports);
        let clearance = ReportClearance::new("person:ana", "restricted", "person:chief", AT);
        insert(
            &raw(location),
            "INSERT INTO ai6_report_clearances VALUES ('person:ana', $1, 1)",
            &[serde_json::to_string(&clearance).unwrap().into()],
        );
        // Where SQLite's builds before kept the words apart.
        let sqlite = location.starts_with("sqlite");
        let apart = "SELECT count(*) FROM sqlite_master WHERE name = 'ai6_reports_search'";
        if sqlite {
            insert(
                &raw(location),
                "CREATE VIRTUAL TABLE ai6_reports_search USING fts5 (id UNINDEXED, words)",
                &[],
            );
        }
        let registry = SqlRegistry::open(location).unwrap();
        assert!(!has_table(&raw(location), "ai6_reports"));
        assert!(!sqlite || int(&raw(location), apart) == 0, "it went");
        assert_answers_as_before(&registry, &reports);
        assert_eq!(registry.report_source("agent:007").unwrap(), sources()[0]);
        assert_eq!(registry.report_clearances().unwrap(), [clearance]);
        // One closed, one filed, one whose links are others, one clearance taken back.
        let closed = registry
            .change_report("r-00", &mut |report| {
                report.state = ReportState::Closed;
                report.links = vec![ReportLink::mission("G-7")];
                report.updated = AT + 500.0;
                Ok(())
            })
            .unwrap();
        reports[1] = closed;
        let mut added = full();
        added.id = "added".to_owned();
        registry.file_historical_report(&added).unwrap();
        reports.push(added);
        registry.revoke_report_clearance("person:ana").unwrap();
        assert_answers_as_before(&registry, &reports);
        drop(registry);

        SqlOptions::default().move_back(location).unwrap();
        let database = raw(location);
        for report in &reports {
            let of = |column: &str| {
                let id = &report.id;
                format!("SELECT {column} FROM ai6_reports WHERE id = '{id}'")
            };
            let wanted = serde_json::to_string(report).unwrap();
            assert_eq!(text(location, &of("record")), wanted);
            assert_eq!(text(location, &of("state")), report.state.to_string());
        }
        let links = "SELECT count(*) FROM ai6_report_links WHERE report_id = 'r-00'";
        assert_eq!(int(&database, links), 1);
        let clearances = "SELECT count(*) FROM ai6_report_clearances";
        assert_eq!(int(&database, clearances), 0);
        if sqlite {
            let found = "SELECT count(*) FROM ai6_reports_search \
                         WHERE ai6_reports_search MATCH '\"word3\"'";
            let held = reports
                .iter()
                .filter(|report| report.text.contains("word3"));
            assert_eq!(int(&database, found), i64::try_from(held.count()).unwrap());
        }
        drop(database);
        let again = SqlRegistry::open(location).unwrap();
        assert_answers_as_before(&again, &reports);
    });
}

/// A memory, as an earlier revision and as it is.
fn memory(id: &str, revision: u64, text: &str) -> Report {
    from_json(serde_json::json!({
        "id": id, "scope": "person:ada", "kind": "memory", "severity": "info", "title": "t",
        "text": text, "filer": {"type": "person", "person": "ada"}, "state": "standing",
        "created": AT, "updated": AT + revision as f64, "revision": revision,
    }))
}

#[test]
fn the_revisions_of_a_report_move_go_on_and_go_back() {
    on_each_database(|location| {
        make_version_4(location);
        for revision in 1..4 {
            insert_version(&raw(location), &memory("m-1", revision, "earlier"));
        }
        insert_old(&raw(location), &memory("m-1", 4, "now"));
        let mut limits = RegistryLimits::default();
        limits.reports.versions = Limit::at(3);
        let options = SqlOptions::default().into_builder().limits(limits).build();
        let registry = options.open_sql_registry(location).unwrap();
        let of = |registry: &SqlRegistry| -> Vec<u64> {
            let versions = registry.report_versions("m-1").unwrap();
            versions.iter().map(|report| report.revision).collect()
        };
        assert_eq!(of(&registry), [3, 2, 1]);
        let mut next = memory("m-1", 4, "next");
        next.updated = AT + 50.0;
        let written = registry.write_report(&next, 4).unwrap();
        assert_eq!(written.revision, 5);
        assert_eq!(of(&registry), [4, 3, 2], "the bound holds three");
        let kept = "SELECT count(*) FROM ai6_kept_report_versions";
        assert_eq!(int(&raw(location), kept), 2, "the first went there too");
        let refused = registry.write_report(&next, 4).unwrap_err();
        assert!(format!("{refused:?}").contains("Changed"), "{refused:?}");
        let versions = registry.report_versions("m-1").unwrap();
        drop(registry);

        SqlOptions::default().move_back(location).unwrap();
        for version in &versions {
            let held = text(
                location,
                &format!(
                    "SELECT record FROM ai6_report_versions WHERE report_revision = {}",
                    version.revision
                ),
            );
            assert_eq!(held, serde_json::to_string(version).unwrap());
        }
        let again = SqlRegistry::open(location).unwrap();
        assert_eq!(again.report_versions("m-1").unwrap(), versions);
        assert_eq!(again.report("m-1").unwrap(), Some(written));
    });
}

#[test]
fn what_a_person_forgot_and_what_closed_long_ago_go_from_the_kept_tables() {
    on_each_database(|location| {
        make_version_4(location);
        for id in ["m-1", "m-2"] {
            insert_version(&raw(location), &memory(id, 1, "hunter2"));
            insert_old(
                &raw(location),
                &memory(id, 2, "hunter2").linked(ReportLink::mission("G-1")),
            );
        }
        let mut closed = full();
        closed.id = "closed".to_owned();
        closed.state = ReportState::Closed;
        insert_old(&raw(location), &closed);
        insert_version(
            &raw(location),
            &Report {
                revision: 2,
                ..closed.clone()
            },
        );
        let mut limits = RegistryLimits::default();
        limits.reports.keep_closed = TimeLimit::at(std::time::Duration::from_secs(86_400));
        let options = SqlOptions::default().into_builder().limits(limits).build();
        let registry = options.open_sql_registry(location).unwrap();
        let held = |of: &str| -> Vec<i64> {
            [
                ("ai6_kept_reports", "id"),
                ("ai6_kept_report_versions", "id"),
                ("ai6_kept_report_links", "report_id"),
                ("ai6_rec_reports", "id"),
                ("ai6_rec_report_versions", "id"),
                ("ai6_rec_report_links", "report_id"),
            ]
            .map(|(table, id)| {
                let sql = format!("SELECT count(*) FROM {table} WHERE {id} = '{of}'");
                int(&raw(location), &sql)
            })
            .into()
        };
        registry.forget_report("m-1", Some(2)).unwrap();
        assert_eq!(held("m-1"), [0; 6]);
        assert_eq!(held("m-2"), [1; 6]);
        assert_eq!(held("closed"), [1, 1, 2, 1, 1, 2]);
        let mut later = full();
        later.created = AT + 1.0e9;
        later.updated = later.created;
        registry.file_report(&later).unwrap();
        assert_eq!(held("closed"), [0; 6]);
        assert_eq!(held("m-2"), [1; 6]);
    });
}

#[test]
fn a_report_that_does_not_read_stops_the_start_by_name_and_is_not_quoted() {
    on_each_database(|location| {
        make_earlier(location);
        let whole = serde_json::to_string(&memory("m-1", 1, "hunter2")).unwrap();
        let in_reports = "INSERT INTO ai6_reports (id, scope, state, kind, run_id, source_key, \
                          priority, created, updated, record, revision) \
                          VALUES ('m-1', 'm', 'open', 'k', '', '', '', 1.0, 1.0, $1, 1)";
        for (sql, table, planted) in [
            (
                in_reports,
                "ai6_reports",
                whole.replace("\"scope\":\"person:ada\"", "\"scope\":\"hunter2\""),
            ),
            (
                in_reports,
                "ai6_reports",
                whole.replace("\"id\":\"m-1\"", "\"id\":\"hunter2\""),
            ),
            (
                "INSERT INTO ai6_report_versions VALUES ('m-1', 4, $1, 1)",
                "ai6_report_versions",
                whole.clone(),
            ),
            (
                "INSERT INTO ai6_report_sources VALUES ('m-1', 'A', $1, 1)",
                "ai6_report_sources",
                r#"{"key":"m-1","reliability":"hunter2","rated":1.0}"#.to_owned(),
            ),
            (
                "INSERT INTO ai6_report_clearances VALUES ('m-1', $1, 1)",
                "ai6_report_clearances",
                r#"{"subject":"m-1","hunter2":1}"#.to_owned(),
            ),
        ] {
            insert(&raw(location), sql, &[planted.into()]);
            let refused = SqlRegistry::open(location).unwrap_err();
            assert_eq!(refused.kind(), io::ErrorKind::InvalidData, "{refused}");
            let said = refused.to_string();
            assert!(said.contains("\"m-1\"") && said.contains(table), "{said}");
            assert!(!said.contains("hunter2"), "{said}");
            insert(&raw(location), &format!("DELETE FROM {table}"), &[]);
        }
        SqlRegistry::open(location).unwrap();
    });
}

#[test]
fn a_report_has_a_column_for_each_field_and_a_list_is_two_questions() {
    on_each_database(|location| {
        let registry = SqlRegistry::open(location).unwrap();
        let held = columns(&raw(location), "ai6_rec_reports");
        for wanted in [
            "assessment_judgement_likelihood",
            "assessment_until_nsec",
            "deadline",
            "filer_run",
            "from",
            "item_title",
            "proposes_target",
            "resolution_outcome",
            "revision",
            "scope",
            "size",
            "state",
            "tearline_text",
            "text",
            "title",
        ] {
            assert!(held.iter().any(|name| name == wanted), "{wanted}: {held:?}");
        }
        assert!(!held.iter().any(|name| name == "record"));
        for report in reports() {
            registry.file_historical_report(&report).unwrap();
        }
        let sent = statements_of(&registry, || {
            registry.reports(&ReportFilter::all()).unwrap();
        });
        assert!(sent <= 2, "{sent}");
        let sent = statements_of(&registry, || {
            registry.report("full").unwrap();
        });
        assert_eq!(sent, 1);
    });
}

#[cfg(feature = "sqlite")]
#[test]
fn what_a_scope_holds_is_read_from_an_index_and_no_report() {
    let store = crate::directorates::registry::suite::SqliteStore::new();
    let location = store.location();
    SqlRegistry::open(&location).unwrap();
    for (sql, wanted) in [
        (
            "SELECT state, count(*), sum(size) FROM ai6_rec_reports WHERE scope = 'm' \
             AND kind IN ('memory', 'lesson') AND state IN ('open', 'standing') GROUP BY state",
            "COVERING INDEX",
        ),
        (
            "SELECT filer_run FROM ai6_rec_reports WHERE scope = 'm' \
             AND (created, created_nsec) >= (5, 0)",
            "(scope=? AND (created,created_nsec)>(?,?))",
        ),
        (
            "SELECT id FROM ai6_rec_reports WHERE state = 'closed' \
             AND (updated, updated_nsec) < (5, 0)",
            "(state=? AND (updated,updated_nsec)<(?,?))",
        ),
    ] {
        let plan = super::moves_tests::plan_of(&location, sql, &[]);
        assert!(
            plan.contains("SEARCH") && plan.contains(wanted),
            "{sql}: {plan}"
        );
    }
}
