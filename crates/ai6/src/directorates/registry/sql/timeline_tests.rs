//! The timeline's move, its table, and that a read of it is a range of an index.

use std::io;

use super::moves_tests::{
    columns, has_table, insert, int, make_earlier, make_version_4, raw, statements_of, text,
};
use super::tests::on_each_database;
use super::{SqlOptions, SqlRegistry};
use crate::bounds::Limit;
use crate::directorates::registry::backend::*;
use crate::directorates::registry::limits::RegistryLimits;
use crate::directorates::registry::timeline::{EventQuery, TimelineDetailKey, TimelineEvent};

/// Digits below the microsecond, as a Station's clock gives them.
const AT: f64 = 1_766_000_000.123_456_7;

pub(super) fn event(n: u32) -> TimelineEvent {
    let mut event = TimelineEvent::new("control", "cancel.applied", "G", AT + f64::from(n));
    event.id = format!("event-{n:05}");
    if n.is_multiple_of(2) {
        event = event
            .station("hq")
            .mission(format!("m-{}", n % 5))
            .run("r-1")
            .actor("ada")
            .detail(TimelineDetailKey::Reason, "é \"quoted\"")
            .detail(TimelineDetailKey::Other("a_later_key".to_owned()), "x");
    }
    event
}

pub(super) fn insert_event(database: &coqui_db::Database, event: &TimelineEvent) {
    insert(
        database,
        "INSERT INTO ai6_timeline (id, operation, at_micros, event, revision) \
         VALUES ($1, $2, $3, $4, 1)",
        &[
            event.id.as_str().into(),
            event.operation.as_str().into(),
            i64::try_from(event.micros()).unwrap().into(),
            serde_json::to_string(event).unwrap().into(),
        ],
    );
}

fn bounded_to(location: &str, records: u64) -> SqlRegistry {
    let mut limits = RegistryLimits::default();
    limits.timeline.records = Limit::at(records);
    let options = SqlOptions::default().into_builder().limits(limits).build();
    options.open_sql_registry(location).unwrap()
}

#[test]
fn events_kept_as_text_move_to_the_last_digit_and_back() {
    on_each_database(|location| {
        make_version_4(location);
        for n in 0..6 {
            insert_event(&raw(location), &event(n));
        }
        let registry = SqlRegistry::open(location).unwrap();
        let mut events: Vec<TimelineEvent> = (0..6).map(event).collect();
        assert_eq!(registry.timeline_events("G").unwrap(), events);
        assert!(!has_table(&raw(location), "ai6_timeline"));
        registry.record_event(&event(9)).unwrap();
        events.push(event(9));
        drop(registry);

        SqlOptions::default().move_back(location).unwrap();
        for event in &events {
            let of = |column: &str| {
                format!(
                    "SELECT {column} FROM ai6_timeline WHERE id = '{}'",
                    event.id
                )
            };
            let held = text(location, &of("event"));
            assert_eq!(held, serde_json::to_string(event).unwrap());
            let micros = int(&raw(location), &of("at_micros"));
            assert_eq!(micros, i64::try_from(event.micros()).unwrap());
        }
        let again = SqlRegistry::open(location).unwrap();
        assert_eq!(again.timeline_events("G").unwrap(), events);
    });
}

#[test]
fn an_event_that_does_not_read_stops_the_start_by_name_and_is_not_quoted() {
    on_each_database(|location| {
        make_earlier(location);
        for planted in [
            r#"{"id":"e-1","at":"hunter2"}"#,
            r#"{"id":"hunter2","at":1.0,"kind":"k","action":"a","operation":"G"}"#,
        ] {
            insert(
                &raw(location),
                "INSERT INTO ai6_timeline VALUES ('e-1', 'G', 1, $1, 1)",
                &[planted.into()],
            );
            let refused = SqlRegistry::open(location).unwrap_err();
            assert_eq!(refused.kind(), io::ErrorKind::InvalidData, "{refused}");
            let said = refused.to_string();
            assert!(
                said.contains("\"e-1\"") && said.contains("ai6_timeline"),
                "{said}"
            );
            assert!(!said.contains("hunter2"), "{said}");
            insert(&raw(location), "DELETE FROM ai6_timeline", &[]);
        }
        SqlRegistry::open(location).unwrap();
    });
}

#[test]
fn the_oldest_events_go_past_the_bound_and_from_the_kept_table() {
    on_each_database(|location| {
        make_version_4(location);
        for n in 0..6 {
            insert_event(&raw(location), &event(n));
        }
        let registry = bounded_to(location, 5);
        registry.record_event(&event(20)).unwrap();
        // Older than all: the first to go.
        let mut ancient = event(30);
        ancient.at = 5.0;
        registry.record_event(&ancient).unwrap();
        let left: Vec<TimelineEvent> = [2, 3, 4, 5, 20].map(event).into();
        assert_eq!(registry.timeline_events("G").unwrap(), left);
        let database = raw(location);
        assert_eq!(int(&database, "SELECT count(*) FROM ai6_kept_timeline"), 4);
    });
}

#[test]
fn an_event_has_a_column_for_each_field_and_waits_for_no_clock() {
    on_each_database(|location| {
        let registry = SqlRegistry::open(location).unwrap();
        assert_eq!(
            columns(&raw(location), "ai6_rec_timeline"),
            [
                "action",
                "actor",
                "at",
                "at_nsec",
                "detail",
                "id",
                "kind",
                "mission",
                "operation",
                "run",
                "station"
            ]
        );
        let clock = "SELECT revision FROM ai6_clock WHERE name = 'registry'";
        let before = int(&raw(location), clock);
        let sent = statements_of(&registry, || registry.record_event(&event(1)).unwrap());
        assert!(sent <= 5, "an event: {sent}");
        assert_eq!(int(&raw(location), clock), before);
        let sent = statements_of(&registry, || {
            let asked = EventQuery::new("G").mission("m-1").newest(5);
            registry.find_events(&asked).unwrap();
        });
        assert_eq!(sent, 1, "a page of the timeline");
    });
}

#[cfg(feature = "sqlite")]
#[test]
fn a_page_of_a_timeline_reads_its_operation_s_range_of_an_index() {
    let store = crate::directorates::registry::suite::SqliteStore::new();
    let location = store.location();
    SqlRegistry::open(&location).unwrap();
    let plan = super::moves_tests::plan_of(
        &location,
        "SELECT id FROM ai6_rec_timeline WHERE operation = ?1 AND (at, at_nsec, id) < (?2, 0, 'x') \
         ORDER BY at DESC, at_nsec DESC, id DESC LIMIT 5",
        &["G".into(), 5.into()],
    );
    assert!(
        plan.contains("SEARCH")
            && plan.contains("operation=?")
            && plan.contains("(at,")
            && !plan.contains("TEMP B-TREE"),
        "{plan}"
    );
}
