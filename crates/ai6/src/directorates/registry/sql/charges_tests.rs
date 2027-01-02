//! The charges' move, their table, and that a holder whose lease is gone writes nothing.

use std::io;
use std::time::Duration;

use super::moves_tests::{
    columns, has_table, insert, make_earlier, make_version_3, raw, statements_of, text,
};
use super::tests::on_each_database;
use super::{SqlOptions, SqlRegistry};
use crate::directorates::registry::backend::*;
use crate::directorates::registry::charges::{
    ChargeControl, ChargeError, ChargeLogEntry, ChargeRecord, ChargeUpdate, add_message,
};
use crate::directorates::registry::control_note::ControlNote;

fn insert_charge(database: &coqui_db::Database, scope: &str, record: &str) {
    insert(
        database,
        "INSERT INTO ai6_charges (scope, record, revision) VALUES ($1, $2, 1)",
        &[scope.into(), record.into()],
    );
}

/// A charge with every field one can hold, and one with none it can do without. A turn's time has
/// digits below the microsecond and is said three times.
fn charges() -> [ChargeRecord; 2] {
    let turn = 1_766_000_000.123_456_7;
    let full = serde_json::json!({
        "scope": "operation:G", "agent": "007-G", "station": "s-1", "fence": 7,
        "lease_expires": 1_766_000_060.000_000_2, "opened_at": 1_765_000_000.5,
        "provider_id": "p-1", "handler": "claude", "last_wake": turn,
        "next_wake": 1_766_000_600.123_456_7, "context_tokens": 12_345,
        "turns": [1_765_999_000.25, turn],
        "logbook": [{"at": turn, "kind": "turn", "text": "said \"é\"\n", "agent": "007-G"}],
        "seen": ["a", "b"],
        "controls": [{"id": "c-1", "by": "ada", "note": "wake", "at": 1_765_999_999.0,
            "restart": true, "taken_at": turn, "taken_by": "s-1", "turn_at": turn}],
        "taken": [{"id": "c-0", "by": "bob", "at": 1.5, "run": "r-0", "lost_turn_at": 2.5}],
        "failed_turns": 2,
        "failing": {"reason": "no tools", "retry_after": 1_766_000_300.5,
            "tools_unanswered": true},
        "running_since": turn,
        "triage": {"agent": "003", "provider_id": "p-t", "handler": "codex",
            "context_tokens": 9, "turns": [turn]},
        "approvals": [{"request": "green-ink-1", "mission": "m-1", "wakes": 3,
            "expires_at": 1_766_003_600.123_456_7, "answered": true, "reported": true}],
        "ran_on": {"revision": "4", "route": {"handler": "claude", "model": "opus",
            "pool": "team"}},
        "notices_unchanged": {"digest": "d", "turns": 4},
        "spent": [{"day": "2025-12-17", "spent": {"input": 7, "output": 6, "cache_read": 5,
            "cache_write": 4, "cost_micro_usd": 3}}]
    });
    let bare = serde_json::json!({
        "scope": "m", "agent": "M", "station": "s-2", "fence": 1, "lease_expires": 2.5,
        "opened_at": 1.0, "failing": {"reason": "at once"}
    });
    [full, bare].map(|value| serde_json::from_value(value).unwrap())
}

#[test]
fn a_charge_kept_as_text_moves_with_every_field_and_back() {
    on_each_database(|location| {
        make_version_3(location);
        let [full, bare] = charges();
        for record in [&full, &bare] {
            insert_charge(
                &raw(location),
                &record.scope,
                &serde_json::to_string(record).unwrap(),
            );
        }
        let registry = SqlRegistry::open(location).unwrap();
        assert_eq!(registry.charges().unwrap(), [bare.clone(), full.clone()]);
        assert!(!has_table(&raw(location), "ai6_charges"));
        // The lease of `m` lapsed long ago: another Station takes it over with a higher fence.
        let taken = registry
            .claim_charge("m", "M", "s-3", Duration::from_secs(600))
            .unwrap();
        assert_eq!((taken.fence, taken.station.as_str()), (2, "s-3"));
        assert_eq!(registry.charge("m").unwrap().as_ref(), Some(&taken));
        drop(registry);

        SqlOptions::default().move_back(location).unwrap();
        assert_eq!(
            text(
                location,
                "SELECT record FROM ai6_charges WHERE scope = 'operation:G'"
            ),
            serde_json::to_string(&full).unwrap()
        );
        let held = text(location, "SELECT record FROM ai6_charges WHERE scope = 'm'");
        assert_eq!(serde_json::from_str::<ChargeRecord>(&held).unwrap(), taken);
        let again = SqlRegistry::open(location).unwrap();
        assert_eq!(again.charges().unwrap(), [taken, full]);
    });
}

#[test]
fn a_database_from_before_a_charges_spending_was_counted_gets_the_column() {
    on_each_database(|location| {
        let registry = SqlRegistry::open(location).unwrap();
        registry
            .claim_charge("m", "M", "s-1", Duration::from_secs(600))
            .unwrap();
        drop(registry);
        raw(location)
            .write(|tx| {
                tx.batch("ALTER TABLE ai6_rec_charges DROP COLUMN spent")?;
                tx.batch("UPDATE coqui_db_schema SET version = 1 WHERE name = 'ai6_records_2'")
            })
            .unwrap();
        let kept = SqlRegistry::open(location).unwrap().charges().unwrap();
        assert_eq!(kept.len(), 1);
        assert_eq!((kept[0].scope.as_str(), kept[0].spent.len()), ("m", 0));
    });
}

#[test]
fn a_charge_that_does_not_read_stops_the_start_by_name_and_is_not_quoted() {
    on_each_database(|location| {
        make_earlier(location);
        let good = serde_json::to_string(&charges()[1]).unwrap();
        for planted in [
            good.replacen("\"fence\":1", "\"fence\":\"hunter2\"", 1),
            good.replacen("\"scope\":\"m\"", "\"scope\":\"station:hunter2\"", 1),
        ] {
            assert_ne!(planted, good);
            insert_charge(&raw(location), "m", &planted);
            let refused = SqlRegistry::open(location).unwrap_err();
            assert_eq!(refused.kind(), io::ErrorKind::InvalidData, "{refused}");
            let said = refused.to_string();
            assert!(
                said.contains("\"m\"") && said.contains("ai6_charges"),
                "{said}"
            );
            assert!(!said.contains("hunter2"), "{said}");
            insert(&raw(location), "DELETE FROM ai6_charges", &[]);
        }
        SqlRegistry::open(location).unwrap();
    });
}

#[test]
fn a_charge_has_a_column_for_each_field_and_no_text_of_a_record() {
    on_each_database(|location| {
        SqlRegistry::open(location).unwrap();
        let held = columns(&raw(location), "ai6_rec_charges");
        for column in [
            "station",
            "fence",
            "lease_expires",
            "next_wake",
            "running_since",
            "failing_retry_after",
            "triage_agent",
            "ran_on_handler",
            "notices_unchanged_digest",
        ] {
            assert!(held.iter().any(|name| name == column), "{column}: {held:?}");
        }
        assert!(!held.iter().any(|name| name == "record"));
    });
}

#[test]
fn a_holder_whose_lease_another_took_writes_nothing_and_a_renewal_takes_no_clock() {
    on_each_database(|location| {
        let registry = SqlRegistry::open(location).unwrap();
        let first = registry
            .claim_charge("m", "M", "s-1", Duration::from_millis(1))
            .unwrap();
        registry.request_charge_wake("m", "ada", "please").unwrap();
        std::thread::sleep(Duration::from_millis(20));
        let long = Duration::from_secs(600);
        let second = registry.claim_charge("m", "M", "s-2", long).unwrap();
        assert!(second.fence > first.fence);
        let update = || {
            ChargeUpdate::default()
                .run("claude", "p-late")
                .log(ChargeLogEntry::new("turn", "late", 1.0))
                .started(1.0, vec![second.controls[0].id.clone()])
        };
        for (station, fence) in [("s-1", first.fence), ("s-1", second.fence), ("s-2", 1)] {
            let refused = registry
                .update_charge("m", station, fence, Some(long), update())
                .unwrap_err();
            assert!(matches!(refused, ChargeError::Stale), "{refused}");
        }
        assert!(matches!(
            registry.claim_charge("m", "M", "s-1", long).unwrap_err(),
            ChargeError::HeldBy(holder) if holder == "s-2"
        ));
        assert_eq!(registry.charge("m").unwrap(), Some(second.clone()));

        let clock = "SELECT revision FROM ai6_clock WHERE name = 'registry'";
        let before = super::moves_tests::int(&raw(location), clock);
        let sent = statements_of(&registry, || {
            registry
                .update_charge("m", "s-2", second.fence, Some(long), update())
                .unwrap();
        });
        eprintln!("a charge's write: {sent}");
        assert!(sent <= 6, "{sent}");
        assert_eq!(super::moves_tests::int(&raw(location), clock), before);
    });
}

/// Another writer comes in while a far Station works a change out: neither waits for the other,
/// and neither change is lost. The last round has more writers than a change is tried for.
#[test]
fn a_change_of_a_charge_is_worked_out_while_others_write() {
    on_each_database(|location| {
        let registry = SqlRegistry::open(location).unwrap();
        let other = SqlRegistry::open(location).unwrap();
        let long = Duration::from_secs(600);
        registry.claim_charge("m", "M", "s-1", long).unwrap();
        let limits = registry.current_limits().charges.clone();
        for (round, meanwhile) in [0_usize, 1, 3].into_iter().enumerate() {
            let tries = std::cell::Cell::new(0);
            let (_, record) = registry
                .change_charge("m", |record, now| {
                    let tried = tries.replace(tries.get() + 1);
                    // The try that holds the charges keeps every other writer out.
                    if tried < meanwhile {
                        let text = format!("other {round}.{tried}");
                        other.send_charge_message("m", "o", &text).unwrap();
                    }
                    add_message(record, "s", &format!("own {round}"), now, &limits)
                })
                .unwrap();
            assert_eq!(tries.get(), meanwhile + 1);
            let kept = registry.charge("m").unwrap().unwrap();
            assert_eq!(kept, record);
            let count = |from: &str| {
                let asked = |control: &&ChargeControl| matches!(&control.note, ControlNote::Text(text) if text.starts_with(from));
                kept.controls.iter().filter(asked).count()
            };
            assert_eq!(count(&format!("other {round}.")), meanwhile);
            assert_eq!(count(&format!("own {round}")), 1);
        }
    });
}
