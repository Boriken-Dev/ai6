//! The move and tables of quarantines, incidents and clearance grants: who may run, and how far
//! each may act, is as it was.

use std::io;

use super::moves_tests::{
    columns, has_table, insert, int, make_earlier, make_version_4, raw, statements_of, text,
};
use super::tests::on_each_database;
use super::{SqlOptions, SqlRegistry};
use crate::bounds::Limit;
use crate::directorates::medical::quarantine::{Incident, IncidentKind};
use crate::directorates::registry::backend::*;
use crate::directorates::registry::clearance::ClearanceGrant;
use crate::directorates::registry::limits::RegistryLimits;
use crate::directorates::registry::quarantine::{Quarantine, add_incident};

/// Digits below the microsecond, as a Station's clock gives them.
const AT: f64 = 1_766_000_000.123_456_7;

fn quarantines() -> Vec<Quarantine> {
    let one = |agent: &str, operation: Option<&str>, n: f64| {
        Quarantine::new(
            agent,
            operation.map(str::to_owned),
            "it \"blew\"",
            "ada",
            AT + n,
        )
    };
    vec![
        one("007", None, 0.0),
        one("007", Some("G"), 1.0),
        one("008", Some("G"), 2.0),
        one("008", Some("H"), 3.0),
    ]
}

fn insert_quarantine(database: &coqui_db::Database, record: &Quarantine) {
    insert(
        database,
        "INSERT INTO ai6_quarantines (agent, scope, record, revision) VALUES ($1, $2, $3, 1)",
        &[
            record.agent.as_str().into(),
            record.operation.as_deref().unwrap_or("").into(),
            serde_json::to_string(record).unwrap().into(),
        ],
    );
}

fn assert_covers_as_before(registry: &SqlRegistry, records: &[Quarantine]) {
    assert_eq!(registry.quarantines().unwrap(), records);
    let mut covered = 0;
    for agent in ["007", "008", "009"] {
        for operation in [None, Some("G"), Some("H"), Some("I")] {
            // Every record read, and asked.
            let wanted = records.iter().any(|record| record.covers(agent, operation));
            let found = registry.is_quarantined(agent, operation).unwrap();
            assert_eq!(found, wanted, "{agent} in {operation:?}");
            covered += usize::from(found);
        }
    }
    assert!((1..12).contains(&covered));
}

#[test]
fn a_quarantine_covers_what_it_covered_before_and_a_lifted_one_stays_lifted() {
    on_each_database(|location| {
        make_version_4(location);
        let mut records = quarantines();
        for record in &records {
            insert_quarantine(&raw(location), record);
        }
        let registry = SqlRegistry::open(location).unwrap();
        assert!(!has_table(&raw(location), "ai6_quarantines"));
        assert_covers_as_before(&registry, &records);
        assert!(registry.release_quarantine("007", None).unwrap());
        assert!(!registry.release_quarantine("007", None).unwrap());
        records.remove(0);
        // The first record of an Agent and Operation stands.
        let again = Quarantine::new("008", Some("G".to_owned()), "again", "bob", AT + 9.0);
        assert_eq!(registry.quarantine_agent(&again).unwrap(), records[1]);
        assert_covers_as_before(&registry, &records);
        let sent = statements_of(&registry, || {
            registry.is_quarantined("007", Some("G")).unwrap();
        });
        assert_eq!(sent, 1);
        drop(registry);

        SqlOptions::default().move_back(location).unwrap();
        let count = "SELECT count(*) FROM ai6_quarantines";
        assert_eq!(int(&raw(location), count), 3);
        let held = text(
            location,
            "SELECT record FROM ai6_quarantines WHERE agent = '008' AND scope = 'G'",
        );
        assert_eq!(held, serde_json::to_string(&records[1]).unwrap());
        let registry = SqlRegistry::open(location).unwrap();
        assert_covers_as_before(&registry, &records);
    });
}

fn incident(n: u32, kind: IncidentKind) -> Incident {
    Incident {
        kind,
        at: AT + f64::from(n),
        operation: n.is_multiple_of(2).then(|| "G".to_owned()),
        mission: format!("m-{}", n % 3),
    }
}

#[test]
fn an_agent_s_incidents_move_in_order_and_go_as_the_bounds_say() {
    on_each_database(|location| {
        make_version_4(location);
        let mut history: Vec<Incident> = (0..6)
            .map(|n| {
                incident(
                    n / 2,
                    [IncidentKind::Stall, IncidentKind::LiftedReset][n as usize % 2],
                )
            })
            .collect();
        insert(
            &raw(location),
            "INSERT INTO ai6_incidents (agent, history, revision) VALUES ('007', $1, 1)",
            &[serde_json::to_string(&history).unwrap().into()],
        );
        let mut limits = RegistryLimits::default();
        limits.quarantine.incidents = Limit::at(7);
        let within = limits.quarantine.clone();
        let options = SqlOptions::default().into_builder().limits(limits).build();
        let registry = options.open_sql_registry(location).unwrap();
        assert_eq!(registry.incidents("007").unwrap(), history);
        let kept = "SELECT count(*) FROM ai6_kept_incidents";
        // Two that fit, two that push the oldest out, one so late that every other is too old.
        let late = Incident {
            at: AT + 1.0e8,
            ..incident(9, IncidentKind::Blown)
        };
        for (n, added) in [3, 3, 3, 4]
            .map(|n| incident(n, IncidentKind::Loop))
            .into_iter()
            .chain([late])
            .enumerate()
        {
            let answered = registry.record_incident("007", added.clone()).unwrap();
            let before = history.clone();
            add_incident(&mut history, added, &within);
            assert_eq!(answered, history, "{n}");
            assert_eq!(registry.incidents("007").unwrap(), history, "{n}");
            if history.len() <= before.len() {
                assert_eq!(int(&raw(location), kept), 0, "what went is nowhere");
            }
        }
        assert_eq!(history.len(), 1);
        drop(registry);
        SqlOptions::default().move_back(location).unwrap();
        let held = text(location, "SELECT history FROM ai6_incidents");
        assert_eq!(held, serde_json::to_string(&history).unwrap());
    });
}

fn grants() -> Vec<ClearanceGrant> {
    let mut raise = ClearanceGrant::raise("007", "G", "00", "green-ink-1", "ada", AT);
    raise.base = Some("desk".to_owned());
    raise.model = Some("opus".to_owned());
    raise.expires_at = Some(AT + 60.000_000_3);
    raise.reason = Some("é".to_owned());
    let mut other = raise.clone();
    other.operation = "H".to_owned();
    other.expires_at = None;
    let mut lower = raise.clone();
    lower.operation = "I".to_owned();
    (lower.approval, lower.base, lower.model) = (None, None, None);
    let mut lapsed = raise.clone();
    lapsed.agent = "008".to_owned();
    lapsed.at = AT - 100.0;
    lapsed.expires_at = Some(AT - 1.0);
    vec![raise, lapsed, other, lower]
}

fn insert_grant(database: &coqui_db::Database, grant: &ClearanceGrant, record: &str) {
    insert(
        database,
        "INSERT INTO ai6_clearance_grants (operation, agent, record, revision) \
         VALUES ($1, $2, $3, 1)",
        &[
            grant.operation.as_str().into(),
            grant.agent.as_str().into(),
            record.into(),
        ],
    );
}

#[test]
fn a_clearance_grant_is_what_it_was_and_a_quarantine_takes_the_raises() {
    on_each_database(|location| {
        make_version_4(location);
        let grants = grants();
        for grant in &grants {
            grant
                .validate(&RegistryLimits::default().clearance)
                .unwrap();
            let record = serde_json::to_string(grant).unwrap();
            insert_grant(&raw(location), grant, &record);
        }
        let registry = SqlRegistry::open(location).unwrap();
        for grant in &grants {
            let found = registry.clearance_grant(&grant.operation, &grant.agent);
            let found = found.unwrap().unwrap();
            assert_eq!(found, *grant);
            for now in [AT, AT + 60.0, AT + 60.000_000_1, AT + 60.000_000_5] {
                assert_eq!(found.is_live(now), grant.is_live(now));
            }
        }
        assert_eq!(registry.clearance_grants("G").unwrap(), grants[..2]);
        let reads = registry.clearance_grant_reads().unwrap();
        assert_eq!(reads.len(), 4);
        assert!(reads.values().all(Result::is_ok));
        // Only the one it was read as is replaced or removed.
        let mut next = grants[3].clone();
        next.reason = Some("another".to_owned());
        assert!(!registry.replace_clearance_grant(None, &next).unwrap());
        assert!(!registry.remove_clearance_grant_if(&next).unwrap());
        assert!(
            registry
                .replace_clearance_grant(Some(&grants[3]), &next)
                .unwrap()
        );
        // Every Operation: both raises of 007 go, its lower and 008's raise stay.
        let everywhere = Quarantine::new("007", None, "r", "ada", AT);
        registry.quarantine_agent(&everywhere).unwrap();
        assert_eq!(registry.clearance_grants("G").unwrap(), [grants[1].clone()]);
        assert!(registry.clearance_grants("H").unwrap().is_empty());
        assert_eq!(registry.clearance_grants("I").unwrap(), [next]);
        drop(registry);
        SqlOptions::default().move_back(location).unwrap();
        let raises = "SELECT count(*) FROM ai6_clearance_grants WHERE agent = '007'";
        assert_eq!(int(&raw(location), raises), 1, "what was taken stays taken");
    });
}

#[test]
fn a_grant_out_of_its_bounds_is_an_error_and_never_no_grant() {
    on_each_database(|location| {
        make_version_4(location);
        let whole = &grants()[0];
        let odd = serde_json::to_string(whole)
            .unwrap()
            .replace("\"00\"", "\"of-no-kind\"");
        insert_grant(&raw(location), whole, &odd);
        let registry = SqlRegistry::open(location).unwrap();
        assert!(registry.clearance_grant("G", "007").is_err());
        assert!(registry.clearance_grants("G").unwrap().is_empty());
        let reads = registry.clearance_grant_reads().unwrap();
        assert!(reads[&("G".to_owned(), "007".to_owned())].is_err());
    });
}

#[test]
fn a_row_that_does_not_read_stops_the_start_by_name_and_is_not_quoted() {
    on_each_database(|location| {
        make_earlier(location);
        for (table, planted) in [
            ("ai6_quarantines", r#"{"agent":"a-1","hunter2":1}"#),
            (
                "ai6_quarantines",
                r#"{"agent":"hunter2","operation":"b-1","reason":"r","by":"b","at":1.0}"#,
            ),
            ("ai6_clearance_grants", r#"{"agent":"b-1","hunter2":1}"#),
        ] {
            let sql = format!("INSERT INTO {table} VALUES ('a-1', 'b-1', $1, 1)");
            insert(&raw(location), &sql, &[planted.into()]);
            let refused = SqlRegistry::open(location).unwrap_err();
            assert_eq!(refused.kind(), io::ErrorKind::InvalidData, "{refused}");
            let said = refused.to_string();
            assert!(
                said.contains("\"a-1\", \"b-1\"") && said.contains(table),
                "{said}"
            );
            assert!(!said.contains("hunter2"), "{said}");
            insert(&raw(location), &format!("DELETE FROM {table}"), &[]);
        }
        insert(
            &raw(location),
            "INSERT INTO ai6_incidents VALUES ('a-1', '[{\"kind\":\"hunter2\"}]', 1)",
            &[],
        );
        let said = SqlRegistry::open(location).unwrap_err().to_string();
        assert!(
            said.contains("ai6_incidents") && !said.contains("hunter2"),
            "{said}"
        );
    });
}

#[test]
fn each_has_a_column_for_each_field() {
    on_each_database(|location| {
        SqlRegistry::open(location).unwrap();
        for (table, wanted) in [
            ("ai6_rec_quarantines", "agent at at_nsec by reason scope"),
            (
                "ai6_rec_incidents",
                "agent at at_nsec kind mission operation seq",
            ),
            (
                "ai6_rec_clearance_grants",
                "agent approval at at_nsec base clearance expires_at expires_at_nsec model \
                 operation reason signer",
            ),
        ] {
            let wanted: Vec<&str> = wanted.split_whitespace().collect();
            assert_eq!(columns(&raw(location), table), wanted);
        }
    });
}
