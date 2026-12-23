//! The final reports' move, their table, and that they go with their Run.

use std::io;
use std::time::Duration;

use coqui_db::Value;

use super::moves_tests::{
    columns, has_table, insert, int, is_instant, make_earlier, make_version_3, raw, statements_of,
    text,
};
use super::tests::on_each_database;
use super::{SqlOptions, SqlRegistry};
use crate::bounds::Limit;
use crate::directorates::registry::backend::*;
use crate::directorates::registry::runs::{FinalReport, NewRun, RunStatus, RunUpdate};

fn report(run: &str, mission: &str, text: &str) -> FinalReport {
    FinalReport::new(run, mission, text, 1_766_000_000.5, Limit::UNBOUNDED)
}

/// Opens the Run on Station `s-1` and answers its fence.
fn open(registry: &SqlRegistry, run: &str, mission: &str) -> u64 {
    registry
        .open_run(
            NewRun::builder(run, mission, "s-1").number(1, None).build(),
            Duration::from_secs(600),
        )
        .unwrap()
        .fence
}

/// Files `report` as the Station of its Run does.
fn file(registry: &SqlRegistry, report: &FinalReport) {
    let fence = open(registry, &report.run_id, &report.mission_id);
    registry.file_final_report(report, "s-1", fence).unwrap();
}

fn insert_report(database: &coqui_db::Database, report: &FinalReport) {
    insert(
        database,
        "INSERT INTO ai6_final_reports (run_id, mission_id, record, revision) \
         VALUES ($1, $2, $3, 1)",
        &[
            report.run_id.as_str().into(),
            report.mission_id.as_str().into(),
            serde_json::to_string(report).unwrap().into(),
        ],
    );
}

#[test]
fn a_final_report_kept_as_text_moves_whole_and_back() {
    on_each_database(|location| {
        make_version_3(location);
        let database = raw(location);
        let long = report("run-1", "m-1", &"done \"é\"\n".repeat(10_000));
        insert_report(&database, &long);
        insert_report(&database, &report("run-2", "m-1", "first"));
        let registry = SqlRegistry::open(location).unwrap();
        assert_eq!(registry.final_report("run-1").unwrap(), Some(long.clone()));
        assert!(!has_table(&database, "ai6_final_reports"));
        let later = report("run-2", "m-1", "later");
        let added = report("run-3", "m-2", "added");
        for wanted in [&later, &added] {
            file(&registry, wanted);
        }
        drop(registry);

        SqlOptions::default().move_back(location).unwrap();
        for wanted in [&long, &later, &added] {
            let held = text(
                location,
                &format!(
                    "SELECT record FROM ai6_final_reports WHERE run_id = '{}'",
                    wanted.run_id
                ),
            );
            assert_eq!(held, serde_json::to_string(wanted).unwrap());
        }
        let again = SqlRegistry::open(location).unwrap();
        assert_eq!(again.final_report("run-2").unwrap(), Some(later));
    });
}

#[test]
fn a_final_report_that_does_not_read_stops_the_start_by_name_and_is_not_quoted() {
    on_each_database(|location| {
        make_earlier(location);
        for planted in [
            r#"{"run_id":"run-9","mission_id":"m","text":["hunter2"],"at":1.0}"#,
            r#"{"run_id":"hunter2","mission_id":"m","text":"","at":1.0}"#,
        ] {
            insert(
                &raw(location),
                "INSERT INTO ai6_final_reports VALUES ('run-9', 'm', $1, 1)",
                &[planted.into()],
            );
            let refused = SqlRegistry::open(location).unwrap_err();
            assert_eq!(refused.kind(), io::ErrorKind::InvalidData, "{refused}");
            let said = refused.to_string();
            assert!(
                said.contains("\"run-9\"") && said.contains("ai6_final_reports"),
                "{said}"
            );
            assert!(!said.contains("hunter2"), "{said}");
            insert(&raw(location), "DELETE FROM ai6_final_reports", &[]);
        }
        SqlRegistry::open(location).unwrap();
    });
}

#[test]
fn a_final_report_has_a_column_for_each_field_and_is_found_by_its_mission() {
    on_each_database(|location| {
        let registry = SqlRegistry::open(location).unwrap();
        let database = raw(location);
        assert_eq!(
            columns(&database, "ai6_rec_final_reports"),
            ["at", "mission_id", "run_id", "text"]
        );
        assert!(is_instant(&database, "ai6_rec_final_reports", "at"));
        let fence = open(&registry, "run-1", "m-1");
        let sent = statements_of(&registry, || {
            registry
                .file_final_report(&report("run-1", "m-1", "done"), "s-1", fence)
                .unwrap();
        });
        eprintln!("a final report: {sent}");
        assert!(sent <= 6, "{sent}");
        if location.starts_with("sqlite") {
            #[cfg(feature = "sqlite")]
            assert!(
                super::moves_tests::plan_of(
                    location,
                    "SELECT text FROM ai6_rec_final_reports WHERE mission_id = ?1",
                    &[Value::from("m")],
                )
                .contains("(mission_id=?)")
            );
        }
    });
}

/// A Run's record, its report and its Mission's green ink go in one transaction or not at all.
#[test]
fn a_run_that_may_not_go_keeps_its_report_and_one_that_may_takes_it_from_both_tables() {
    on_each_database(|location| {
        make_version_3(location);
        let database = raw(location);
        for run in ["run-1", "run-2"] {
            insert_report(&database, &report(run, "m-1", "done"));
        }
        let registry = SqlRegistry::open(location).unwrap();
        let opened = registry
            .open_run(
                NewRun::builder("run-1", "m-1", "s-1")
                    .number(1, None)
                    .build(),
                Duration::from_secs(600),
            )
            .unwrap();
        registry.delete_run("run-1", None).unwrap_err();
        assert!(registry.run("run-1").unwrap().is_some());
        assert!(registry.final_report("run-1").unwrap().is_some());
        let kept = "SELECT count(*) FROM ai6_kept_final_reports";
        assert_eq!(int(&database, kept), 2);

        registry
            .update_run(
                "run-1",
                "s-1",
                opened.fence,
                RunUpdate::default().status(RunStatus::Ended),
            )
            .unwrap();
        registry.delete_run("run-1", None).unwrap();
        assert!(registry.final_report("run-1").unwrap().is_none());
        assert!(registry.final_report("run-2").unwrap().is_some());
        assert_eq!(int(&database, kept), 1);
    });
}
