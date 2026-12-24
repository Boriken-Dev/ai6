//! The usage ledgers' move, their table, and that what was spent is the same to the last unit.

use std::io;
use std::time::Duration;

use super::moves_tests::{
    columns, has_table, insert, make_earlier, make_version_4, raw, statements_of, text,
};
use super::tests::on_each_database;
use super::{SqlOptions, SqlRegistry};
use crate::bounds::Limit;
use crate::directorates::medical::usage::{CacheAsk, MissionUsage, UsageTotals, utc_day};
use crate::directorates::registry::backend::*;
use crate::directorates::registry::limits::{RegistryLimits, UsageLimits};
use crate::directorates::registry::runs::{NewRun, RunStatus, RunUpdate};
use crate::directorates::registry::usage::{add_usage, cost_on_day};

/// Noon of a day; each test's days are around it.
const NOON: i64 = 1_766_059_200;
const DAY: i64 = 86_400;

fn insert_usage(database: &coqui_db::Database, operation: &str, mission: &str, ledger: &str) {
    insert(
        database,
        "INSERT INTO ai6_usage (operation, mission, ledger, revision) VALUES ($1, $2, $3, 1)",
        &[operation.into(), mission.into(), ledger.into()],
    );
}

fn totals(input: u64, cost_micro_usd: u64) -> UsageTotals {
    UsageTotals {
        input,
        output: input / 3,
        cache_read: input * 2,
        cache_write: input / 7,
        cost_micro_usd,
    }
}

fn ask(kind: &str) -> CacheAsk {
    CacheAsk {
        kind: kind.to_owned(),
        lifetime: "short".to_owned(),
    }
}

/// Ledgers of Operations `''`, `G`, `H` and `H2`, of no day to more days than are kept, as the
/// builds before made them: with the operation and the Mission of each.
fn ledgers() -> Vec<(&'static str, String, MissionUsage)> {
    let limits = UsageLimits::default();
    let mut made = Vec::new();
    for (n, operation) in ["", "G", "H", "H2"]
        .into_iter()
        .cycle()
        .take(60)
        .enumerate()
    {
        let mut usage = MissionUsage::default();
        let n = n as u64;
        for step in 0..n % 13 {
            let run = format!("run-{n}-{}", step % 4);
            let at = NOON - DAY * i64::try_from(step).unwrap() + i64::try_from(n % 5).unwrap();
            let cost = if step % 5 == 4 {
                0
            } else {
                n * 1_000_003 + step
            };
            add_usage(&mut usage, &run, &totals(n * 100 + step, cost), at, &limits);
            usage.note_cache(&run, (step % 3 != 0).then(|| ask("mission")).as_ref());
        }
        made.push((operation, format!("m-{n:02}"), usage));
    }
    made
}

#[test]
fn a_ledger_kept_as_text_moves_whole_and_every_sum_is_the_same() {
    on_each_database(|location| {
        make_version_4(location);
        let ledgers = ledgers();
        for (operation, mission, usage) in &ledgers {
            let text = serde_json::to_string(usage).unwrap();
            insert_usage(&raw(location), operation, mission, &text);
        }
        let registry = SqlRegistry::open(location).unwrap();
        assert!(!has_table(&raw(location), "ai6_usage"));
        for (operation, mission, usage) in &ledgers {
            assert_eq!(
                registry.mission_usage(Some(operation), mission).unwrap(),
                Some(usage.clone()),
                "{operation}/{mission}"
            );
        }
        assert_eq!(registry.mission_usage(None, "m-00").unwrap(), {
            let (_, _, usage) = &ledgers[0];
            Some(usage.clone())
        });
        assert_eq!(registry.mission_usage(Some("G"), "m-00").unwrap(), None);
        // What the builds before answered: each ledger read, and its day added.
        let before = |operation: &str, now: i64| {
            ledgers
                .iter()
                .filter(|(of, _, _)| *of == operation)
                .fold(0_u64, |sum, (_, _, usage)| {
                    sum.saturating_add(cost_on_day(usage, now))
                })
        };
        let mut spent = 0;
        for day in -14..3 {
            for second in [-12 * 3_600, 0, 12 * 3_600 - 1] {
                let now = NOON + DAY * day + second;
                for operation in ["", "G", "H", "H2", "other"] {
                    let wanted = before(operation, now);
                    assert_eq!(
                        registry
                            .operation_cost_on_day(Some(operation), now)
                            .unwrap(),
                        wanted,
                        "{operation} on {}",
                        utc_day(now)
                    );
                    spent += wanted;
                }
                assert_eq!(
                    registry
                        .operations_cost_on_day(&["H", "G", "H", "other"], now)
                        .unwrap(),
                    2 * before("H", now) + before("G", now)
                );
            }
        }
        assert!(spent > 0);
        assert_eq!(registry.operations_cost_on_day(&[], NOON).unwrap(), 0);
    });
}

#[test]
fn a_ledger_goes_on_from_what_was_moved_and_goes_back_as_it_is() {
    on_each_database(|location| {
        make_version_4(location);
        let ledgers = ledgers();
        for (operation, mission, usage) in &ledgers {
            let text = serde_json::to_string(usage).unwrap();
            insert_usage(&raw(location), operation, mission, &text);
        }
        // Written before the cache was kept, with a space no build of today writes.
        let bare = r#"{"total":{"input":5}, "runs":{"r":{"input":5}}}"#;
        insert_usage(&raw(location), "G", "bare", bare);
        let registry = SqlRegistry::open(location).unwrap();
        let limits = UsageLimits::default();
        // The next day of a Mission with as many days as are kept: its first one goes.
        let (operation, mission, mut usage) = ledgers[38].clone();
        assert_eq!(usage.daily_cost_micro_usd.len(), 8);
        let delta = totals(11, 7);
        add_usage(&mut usage, "run-38-0", &delta, NOON + DAY, &limits);
        usage.note_cache("run-38-0", Some(&ask("review")));
        assert_eq!(usage.daily_cost_micro_usd.len(), 8);
        let cache = ask("review");
        let answered = registry
            .record_run_usage(
                Some(operation),
                &mission,
                "run-38-0",
                &delta,
                NOON + DAY,
                Some(&cache),
            )
            .unwrap();
        assert_eq!(answered, usage);
        assert_eq!(
            registry.mission_usage(Some(operation), &mission).unwrap(),
            Some(usage.clone())
        );
        let added = registry
            .record_usage(None, "m-new", "r", &totals(1, 2), NOON)
            .unwrap();
        drop(registry);

        SqlOptions::default().move_back(location).unwrap();
        let held = |operation: &str, mission: &str| {
            text(
                location,
                &format!(
                    "SELECT ledger FROM ai6_usage \
                     WHERE operation = '{operation}' AND mission = '{mission}'"
                ),
            )
        };
        assert_eq!(held("G", "bare"), bare, "nobody touched it");
        for (operation, mission, wanted) in [
            (operation, mission.as_str(), &usage),
            ("", "m-new", &added),
            ("G", "m-01", &ledgers[1].2),
        ] {
            assert_eq!(
                held(operation, mission),
                serde_json::to_string(wanted).unwrap()
            );
        }
        let again = SqlRegistry::open(location).unwrap();
        assert_eq!(
            again.mission_usage(Some(operation), &mission).unwrap(),
            Some(usage)
        );
    });
}

#[test]
fn a_count_past_what_a_column_holds_is_kept_as_the_most_it_can() {
    on_each_database(|location| {
        make_version_4(location);
        let mut usage = MissionUsage::default();
        let most = totals(0, u64::MAX);
        add_usage(&mut usage, "r", &most, NOON, &UsageLimits::default());
        for mission in ["m-1", "m-2", "m-3"] {
            let text = serde_json::to_string(&usage).unwrap();
            insert_usage(&raw(location), "G", mission, &text);
        }
        let registry = SqlRegistry::open(location).unwrap();
        assert_eq!(
            registry.operation_cost_on_day(Some("G"), NOON).unwrap(),
            u64::MAX,
            "the sum stops at the most, as it did"
        );
        let held = registry.mission_usage(Some("G"), "m-1").unwrap().unwrap();
        assert_eq!(held.total.cost_micro_usd, i64::MAX as u64);
        registry
            .record_usage(Some("G"), "m-1", "r", &most, NOON)
            .unwrap();
    });
}

#[test]
fn a_ledger_that_does_not_read_stops_the_start_by_name_and_is_not_quoted() {
    on_each_database(|location| {
        make_earlier(location);
        insert_usage(
            &raw(location),
            "G",
            "m-9",
            r#"{"runs":{"hunter2":"hunter2"}}"#,
        );
        let refused = SqlRegistry::open(location).unwrap_err();
        assert_eq!(refused.kind(), io::ErrorKind::InvalidData, "{refused}");
        let said = refused.to_string();
        assert!(
            said.contains("\"G\", \"m-9\"") && said.contains("ai6_usage"),
            "{said}"
        );
        assert!(!said.contains("hunter2"), "{said}");
    });
}

#[test]
fn a_run_deleted_for_good_goes_from_the_kept_ledger_and_its_day_s_cost_stays() {
    on_each_database(|location| {
        make_version_4(location);
        let mut usage = MissionUsage::default();
        for (run, cost) in [("run-1", 5), ("run-2", 7)] {
            let delta = totals(10, cost);
            add_usage(&mut usage, run, &delta, NOON, &UsageLimits::default());
            usage.note_cache(run, Some(&ask("mission")));
        }
        let ledger = serde_json::to_string(&usage).unwrap();
        insert_usage(&raw(location), "G", "m-1", &ledger);
        let registry = SqlRegistry::open(location).unwrap();
        let run = NewRun::builder("run-1", "m-1", "s-1")
            .number(1, None)
            .operation("G")
            .build();
        let lease = Duration::from_secs(600);
        let fence = registry.open_run(run, lease).unwrap().fence;
        let ended = RunUpdate::default().status(RunStatus::Ended);
        registry.update_run("run-1", "s-1", fence, ended).unwrap();
        registry.delete_run("run-1", None).unwrap();

        let left = registry.mission_usage(Some("G"), "m-1").unwrap().unwrap();
        assert_eq!(left.total, totals(10, 7));
        assert_eq!(left.runs.keys().collect::<Vec<_>>(), ["run-2"]);
        assert_eq!(left.kinds["mission"].runs, 1);
        assert_eq!(
            registry.operation_cost_on_day(Some("G"), NOON).unwrap(),
            12,
            "that money was spent"
        );
        let kept = text(location, "SELECT ledger FROM ai6_kept_usage");
        assert_eq!(kept, serde_json::to_string(&left).unwrap());
    });
}

#[test]
fn a_ledger_has_a_column_for_each_field_and_is_read_only_within_its_bound() {
    on_each_database(|location| {
        let registry = SqlRegistry::open(location).unwrap();
        assert_eq!(
            columns(&raw(location), "ai6_rec_usage"),
            [
                "cache_kind",
                "cache_lifetime",
                "cache_read",
                "cache_write",
                "cost_micro_usd",
                "input",
                "mission",
                "name",
                "operation",
                "output",
                "part"
            ]
        );
        registry
            .record_usage(Some("G"), "m-1", "r", &totals(1, 1), NOON)
            .unwrap();
        let sent = statements_of(&registry, || {
            let one = totals(1, 1);
            registry
                .record_usage(Some("G"), "m-1", "r", &one, NOON)
                .unwrap();
        });
        assert!(sent <= 7, "a report of a Run's usage: {sent}");
        let sent = statements_of(&registry, || {
            registry
                .operations_cost_on_day(&["G", "H", "I"], NOON)
                .unwrap();
        });
        assert_eq!(sent, 1, "what several Operations spent");

        let mut limits = RegistryLimits::default();
        limits.usage.ledger_bytes = Limit::at(40);
        let bounded = SqlOptions::default().into_builder().limits(limits).build();
        let bounded = bounded.open_sql_registry(location).unwrap();
        for refused in [
            bounded.mission_usage(Some("G"), "m-1").map(|_| ()),
            bounded
                .record_usage(Some("G"), "m-1", "r", &totals(1, 1), NOON)
                .map(|_| ()),
        ] {
            assert_eq!(refused.unwrap_err().kind(), io::ErrorKind::InvalidData);
        }
    });
}

#[cfg(feature = "sqlite")]
#[test]
fn the_spending_of_a_day_reads_an_index_and_no_ledger() {
    let store = crate::directorates::registry::suite::SqliteStore::new();
    let location = store.location();
    SqlRegistry::open(&location).unwrap();
    let plan = super::moves_tests::plan_of(
        &location,
        "SELECT operation, cost_micro_usd FROM ai6_rec_usage \
         WHERE part = 'day' AND name = ?1 AND operation IN ('G', 'H')",
        &["2026-12-18".into()],
    );
    assert!(
        plan.contains("SEARCH") && plan.contains("COVERING INDEX") && !plan.contains("SCAN"),
        "{plan}"
    );
}
