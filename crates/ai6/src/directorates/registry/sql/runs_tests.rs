//! The Runs' move, their table and what is asked of it.

use std::io;
use std::time::Duration;

use coqui_db::Value;
use coqui_db::testing::layout;

use super::moves_tests::{
    assert_unmoved, columns, has_table, insert, int, is_instant, make_earlier, plan_of, raw,
    statements_of, text,
};
use super::tests::on_each_database;
use super::{SqlOptions, SqlRegistry};
use crate::directorates::registry::backend::*;
use crate::directorates::registry::runs::{NewRun, RunQuery, RunRecord, RunUpdate};

fn insert_run(database: &coqui_db::Database, run: &RunRecord) {
    insert(
        database,
        "INSERT INTO ai6_runs (run_id, mission_id, record, revision) VALUES ($1, $2, $3, 1)",
        &[
            run.id.as_str().into(),
            run.mission_id.as_str().into(),
            serde_json::to_string(run).unwrap().into(),
        ],
    );
}

/// Runs with every field a Run can hold between them.
fn runs() -> Vec<RunRecord> {
    let full = serde_json::json!({
        "id": "run-1", "mission_id": "m-1", "handle": "G-1.1", "operation": "G",
        "provider_id": "p-1", "station": "s-1", "theater": "local", "number": 1,
        "predecessor": null, "status": "lost", "parked_until": 1_766_000_010.5,
        "lease_expires": 1_766_000_060.25, "fence": 7,
        "exposure": [{"source": "brief:source", "at": 1_766_000_001.123_456_7}],
        "launch": {"handler": "claude", "terminal": "pty", "working_directory": "/w",
            "model": "opus", "effort": "high", "pool": "team", "mode": "remote-hands",
            "runner": "k", "clearance": "desk", "agent": "007",
            "overlays": [{"overlay": "o", "digest": "d"}]},
        "recent": ["one", "two"],
        "checkpoint": {"remote": "origin", "branch": "b", "commit": "c", "base": "d"},
        "checkpointed_at": 1_766_000_002.0, "lost": "gone",
        "ended_by": {"by": "exit-code", "code": -1}, "last_activity_at": 1_766_000_003.0,
        "account": {"pool": "team", "account": "a"}, "opened_at": 1_766_000_000.0,
        "closed_at": 1_766_000_004.75,
        "result": {"state": "blocked", "reason": "budget", "denied_tools": 3, "changes": 0,
            "since": 1_766_000_004},
        "window": "20261025T0300Z",
        "verdict": {"verdict": "failed-verification", "note": "n", "amendment": "a", "by": "ada",
            "at": 1_766_000_005.5},
        "deliverables": ["branch"], "derived": ["file:out.txt"], "claimed": ["comment"],
        "evidence": [{"deliverable": "branch", "result": "found", "detail": "there",
            "at": 1_766_000_006.0, "run": "run-1",
            "collected": {"from": 1.5, "to": 2.5}, "older_than_input": 1_765_000_000.0}],
        "probe_requested": 1_766_000_007.0, "comments_through": "x\ty", "compacted_to": 12,
        "recommendation": {"verdict": "confirmed", "by": "charge:G", "at": 1_766_000_008.0},
        "starts": [{"at": 1_766_000_000.0, "handler": "claude", "station": "s-1",
            "history": {"resumed": {"provider_id": "p-0"}},
            "prompt": {"excerpt": "do", "chars": 2, "sha256": "ab"}}],
        "ran_on": {"revision": "4", "route": {"handler": "claude", "model": "opus"}},
        "restrictions": ["proposals", "secrets"],
        "loadouts": [{"id": "l", "revision": "r"}],
        "brief": {"key": "m-1", "generation": 2},
        "input": {"definition": "d1", "sweep": {"source": "tracker", "listed": 2, "left_out": 1,
            "through": {"updated": "2025-12-18T00:00:00Z", "item": "7"}}}
    });
    let bare = serde_json::json!({
        "id": "run-2", "mission_id": "m-1", "provider_id": null, "station": "s-2",
        "theater": null, "number": 2, "predecessor": "run-1", "status": "active",
        "parked_until": null, "lease_expires": 1_766_000_060.0, "fence": 8, "exposure": [],
        "restrictions": [],
        "result": {"state": "a-word-of-another-build", "denied_tools": 0}
    });
    vec![
        serde_json::from_value(full).unwrap(),
        serde_json::from_value(bare).unwrap(),
    ]
}

#[test]
fn a_run_kept_as_text_moves_with_every_field_and_back() {
    on_each_database(|location| {
        make_earlier(location);
        for run in runs() {
            insert_run(&raw(location), &run);
        }
        let registry = SqlRegistry::open(location).unwrap();
        assert_eq!(registry.runs().unwrap(), runs());
        assert!(!has_table(&raw(location), "ai6_runs"));
        let added = registry
            .open_run_at(
                NewRun::builder("run-3", "m-3", "s-1")
                    .number(1, None)
                    .build(),
                Duration::from_secs(60),
                1_766_000_100.0,
            )
            .unwrap();
        let now = registry.runs().unwrap();
        drop(registry);

        SqlOptions::default().move_back(location).unwrap();
        assert_eq!(
            text(
                location,
                "SELECT record FROM ai6_runs WHERE run_id = 'run-1'"
            ),
            serde_json::to_string(&runs()[0]).unwrap()
        );
        let kept = text(
            location,
            "SELECT record FROM ai6_runs WHERE run_id = 'run-3'",
        );
        assert_eq!(serde_json::from_str::<RunRecord>(&kept).unwrap(), added);
        let again = SqlRegistry::open(location).unwrap();
        assert_eq!(again.runs().unwrap(), now);
    });
}

#[test]
fn a_run_of_a_shape_no_build_reads_any_more_stops_the_start_by_name() {
    on_each_database(|location| {
        make_earlier(location);
        // The shape of a Run before Sessions became Runs.
        let old = r#"{"session_id":"run-9","mission_id":"m","station":"s"}"#;
        insert(
            &raw(location),
            "INSERT INTO ai6_runs (run_id, mission_id, record, revision) VALUES ($1, 'm', $2, 1)",
            &["run-9".into(), old.into()],
        );
        let refused = SqlRegistry::open(location).unwrap_err();
        assert_eq!(refused.kind(), io::ErrorKind::InvalidData, "{refused}");
        let said = refused.to_string();
        for part in ["\"run-9\"", "ai6_runs", "session_id"] {
            assert!(said.contains(part), "{part}: {said}");
        }
        assert_unmoved(location, 0);
    });
}

#[test]
fn a_run_has_a_column_for_each_field_and_no_text_of_a_record() {
    on_each_database(|location| {
        SqlRegistry::open(location).unwrap();
        let database = raw(location);
        assert!(!has_table(&database, "ai6_runs"));
        let held = columns(&database, "ai6_rec_runs");
        for column in [
            "status",
            "fence",
            "launch_agent",
            "result_state",
            "ran_on_handler",
            "account_pool",
            "brief_generation",
            "input",
        ] {
            assert!(held.iter().any(|name| name == column), "{column}: {held:?}");
        }
        assert!(!held.iter().any(|name| name == "record"));
        for column in ["lease_expires", "closed_at", "verdict_at", "result_since"] {
            assert!(is_instant(&database, "ai6_rec_runs", column), "{column}");
        }
    });
}

#[cfg(feature = "sqlite")]
#[test]
fn a_run_is_found_by_an_index_and_not_among_all() {
    let store = crate::directorates::registry::suite::SqliteStore::new();
    let location = store.location();
    SqlRegistry::open(&location).unwrap();
    for column in ["mission_id", "provider_id", "operation"] {
        let plan = plan_of(
            &location,
            &format!("SELECT id FROM ai6_rec_runs WHERE {column} = ?1 ORDER BY id"),
            &[Value::from("x")],
        );
        assert!(
            plan.contains("SEARCH") && plan.contains(&format!("({column}=?)")),
            "{column}: {plan}"
        );
    }
}

/// Each statement is a round trip or two of a Station far from its database, and those of a Run's
/// write are made while every other writer waits.
#[test]
fn a_renewal_sends_the_statements_it_needs() {
    on_each_database(|location| {
        let registry = SqlRegistry::open(location).unwrap();
        let run = NewRun::builder("run-1", "m-1", "s-1")
            .number(1, None)
            .build();
        let opened = registry.open_run(run, Duration::from_secs(60)).unwrap();
        let sent = statements_of(&registry, || {
            registry
                .renew_run("run-1", "s-1", opened.fence, Duration::from_secs(60))
                .unwrap();
        });
        eprintln!("a renewal: {sent}");
        assert!(sent <= 7, "{sent}");
    });
}

/// Every `ai6_*` table with a text or bytes that names `id`.
fn tables_naming(database: &coqui_db::Database, id: &str) -> Vec<String> {
    let tables = layout(database).unwrap().tables;
    let names = |value: &Value| match value {
        Value::Text(text) => text.contains(id),
        Value::Bytes(bytes) => bytes.windows(id.len()).any(|part| part == id.as_bytes()),
        _ => false,
    };
    tables
        .iter()
        .filter(|(name, _)| name.starts_with("ai6_"))
        .filter(|(name, table)| {
            let columns: Vec<&str> = table.columns.iter().map(|c| c.name.as_str()).collect();
            coqui_db::testing::rows(database, name, &columns)
                .unwrap()
                .into_iter()
                .any(|row| row.into_values().iter().any(names))
        })
        .map(|(name, _)| name.clone())
        .collect()
}

#[test]
fn what_is_deleted_after_the_move_is_gone_from_the_kept_tables_and_stays_gone() {
    on_each_database(|location| {
        // A settled Mission with two closed Runs, and another that stays, kept as text.
        let registry = SqlRegistry::open(location).unwrap();
        let mut texts = Vec::new();
        for id in ["purged", "stays"] {
            registry
                .submit_brief(&crate::directorates::registry::suite::brief(id))
                .unwrap();
            let claimed = registry.claim_new(None).unwrap().unwrap();
            let mission = claimed.key().to_owned();
            for number in 1..=2 {
                let run = format!("{id}-run-{number}");
                registry
                    .open_run_at(
                        NewRun::builder(&run, &mission, "s-1")
                            .number(number, None)
                            .build(),
                        Duration::from_secs(60),
                        1_000.0,
                    )
                    .unwrap();
                texts.push(registry.lose_run_at(&run, "gone", 1_100.0).unwrap());
            }
            assert!(
                registry
                    .finish(
                        &claimed,
                        &crate::MissionOutcome::bare(true),
                        true,
                        None,
                        None
                    )
                    .unwrap()
            );
        }
        let purged = texts[0].mission_id.clone();
        let stays = texts[2].mission_id.clone();
        let briefs = [&purged, &stays].map(|key| registry.stored_brief(key).unwrap());
        drop(registry);
        make_earlier(location);
        let database = raw(location);
        for (key, brief) in [&purged, &stays].into_iter().zip(briefs) {
            super::moves_tests::insert(
                &database,
                "INSERT INTO ai6_briefs (key, state, brief, outcome, reported, revision) \
                 VALUES ($1, 'done', $2, '{\"state\":\"done\"}', 1, 1)",
                &[key.as_str().into(), brief.into()],
            );
        }
        for run in &texts {
            insert_run(&database, run);
        }

        let registry = SqlRegistry::open(location).unwrap();
        assert!(tables_naming(&database, &purged).contains(&"ai6_kept_runs".to_owned()));
        registry.delete_mission(&purged, None).unwrap();
        // The tombstone says the item was handled, so nothing files it again.
        assert_eq!(
            tables_naming(&database, &purged),
            ["ai6_rec_mission_tombstones"]
        );
        // One Run alone goes the same way.
        registry.delete_run("stays-run-1", None).unwrap();
        assert!(tables_naming(&database, "stays-run-1").is_empty());
        assert!(tables_naming(&database, "stays-run-2").contains(&"ai6_kept_runs".to_owned()));
        drop(registry);

        SqlOptions::default().move_back(location).unwrap();
        assert_eq!(
            tables_naming(&database, &purged),
            ["ai6_mission_tombstones"]
        );
        assert_eq!(int(&database, "SELECT count(*) FROM ai6_runs"), 1);
        assert!(tables_naming(&database, &stays).contains(&"ai6_runs".to_owned()));
    });
}

#[test]
fn a_run_changed_answers_what_a_reader_finds() {
    on_each_database(|location| {
        let registry = SqlRegistry::open(location).unwrap();
        // A lease that ends at no whole microsecond.
        let opened = registry
            .open_run_at(
                NewRun::builder("run-1", "m-1", "s-1")
                    .number(1, None)
                    .build(),
                Duration::from_nanos(60_000_000_333),
                1_766_000_000.123_456_7,
            )
            .unwrap();
        assert_eq!(registry.run("run-1").unwrap().as_ref(), Some(&opened));
        let changed = registry
            .write_fenced(
                "run-1",
                "s-1",
                opened.fence,
                1_766_000_001.765_432_1,
                Some(Duration::from_secs(60)),
                RunUpdate::default(),
            )
            .unwrap();
        assert_eq!(registry.run("run-1").unwrap(), Some(changed));
    });
}

#[test]
fn a_query_of_runs_answers_what_the_whole_list_filtered_would() {
    on_each_database(|location| {
        let registry = SqlRegistry::open(location).unwrap();
        for (id, mission, number, provider) in [
            ("a1", "a", 1, Some("p-a1")),
            ("a2", "a", 2, None),
            ("b1", "b", 1, Some("p-b1")),
        ] {
            let mut run = NewRun::builder(id, mission, "s-1").number(number, None);
            if let Some(provider) = provider {
                run = run.provider_id(provider);
            }
            registry
                .open_run_at(
                    run.build(),
                    Duration::from_secs(60),
                    1_000.0 + f64::from(number),
                )
                .unwrap();
        }
        let all = registry.runs().unwrap();
        for query in [
            RunQuery::new(),
            RunQuery::new().latest(),
            RunQuery::new().provided().latest(),
            RunQuery::new().missions(["a"]).latest(),
            RunQuery::new().missions(Vec::<String>::new()),
            RunQuery::new().missions((0..1_200).map(|n| format!("x{n}")).chain(["b".to_owned()])),
            RunQuery::new().provider("p-b1"),
            RunQuery::new().providers(["p-a1", "p-b1"]).missions(["a"]),
            RunQuery::new().since(1_002.0),
            RunQuery::new().operation("G"),
            RunQuery::new().open().unsettled(),
        ] {
            let found = registry.find_runs(&query).unwrap();
            assert_eq!(found, query.of(all.clone()), "{query:?}");
        }
        assert_eq!(
            registry
                .run_counts()
                .unwrap()
                .into_iter()
                .collect::<Vec<_>>(),
            [("a".to_owned(), 2), ("b".to_owned(), 1)]
        );
    });
}
