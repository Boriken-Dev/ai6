//! The move of an earlier build's rows into this build's tables: whole, once, or not at all. The
//! audit log's rows stand for any family's here; what is a family's own is tested beside it.

use std::io::{self, BufRead as _};
use std::process::{Command, Stdio};
use std::sync::mpsc;
use std::time::Duration;

use coqui_db::testing::layout;
use coqui_db::{ErrorKind, Location, Settings, Value};

use super::db::{SCHEMA_VERSION, schema_at};
use super::tests::on_each_database;
use super::{SqlOptions, SqlRegistry, approvals_tests, timeline_tests};
use crate::directorates::registry::approvals::ApprovalStatus;
use crate::directorates::registry::backend::*;
use crate::directorates::registry::charges::ChargeError;
use crate::directorates::registry::store::{AuditCursor, AuditQuery, AuditRecord};
use crate::directorates::registry::suite::until;

/// The tables schema 3 moved, as the schema files of the builds before it made them.
const OLD_TABLES: &[&str] = &[
    "CREATE TABLE ai6_audit (id TEXT PRIMARY KEY, at DOUBLE PRECISION NOT NULL, \
     record TEXT NOT NULL, revision BIGINT NOT NULL)",
    "CREATE INDEX ai6_audit_at ON ai6_audit (at, id)",
    "CREATE TABLE ai6_logbooks (station TEXT PRIMARY KEY, reports TEXT NOT NULL, \
     revision BIGINT NOT NULL)",
    "CREATE TABLE ai6_runs (run_id TEXT PRIMARY KEY, mission_id TEXT NOT NULL, \
     record TEXT NOT NULL, revision BIGINT NOT NULL)",
    "CREATE INDEX ai6_runs_mission ON ai6_runs (mission_id)",
];

/// The tables schema 4 moved, as the schema files of the builds before it made them.
const OLD_TABLES_4: &[&str] = &[
    "CREATE TABLE ai6_approvals (operation TEXT NOT NULL, id TEXT NOT NULL, \
     mission TEXT NOT NULL, state TEXT NOT NULL, record TEXT NOT NULL, seq BIGINT NOT NULL, \
     revision BIGINT NOT NULL, PRIMARY KEY (operation, id))",
    "CREATE INDEX ai6_approvals_mission ON ai6_approvals (operation, mission, seq)",
    "CREATE TABLE ai6_class_authorizations (operation TEXT NOT NULL, id TEXT NOT NULL, \
     created_at DOUBLE PRECISION NOT NULL, record TEXT NOT NULL, revision BIGINT NOT NULL, \
     PRIMARY KEY (operation, id))",
    "CREATE TABLE ai6_final_reports (run_id TEXT PRIMARY KEY, mission_id TEXT NOT NULL, \
     record TEXT NOT NULL, revision BIGINT NOT NULL)",
    "CREATE TABLE ai6_charges (scope TEXT PRIMARY KEY, record TEXT NOT NULL, \
     revision BIGINT NOT NULL)",
];

/// The tables schema 5 moved, as the schema files of the builds before it made them.
const OLD_TABLES_5: &[&str] = &[
    "CREATE TABLE ai6_usage (operation TEXT NOT NULL, mission TEXT NOT NULL, \
     ledger TEXT NOT NULL, revision BIGINT NOT NULL, PRIMARY KEY (operation, mission))",
    "CREATE TABLE ai6_timeline (id TEXT PRIMARY KEY, operation TEXT NOT NULL, \
     at_micros BIGINT NOT NULL, event TEXT NOT NULL, revision BIGINT NOT NULL)",
    "CREATE INDEX ai6_timeline_order ON ai6_timeline (at_micros, id)",
    "CREATE TABLE ai6_assistant_log (id TEXT PRIMARY KEY, conversation TEXT NOT NULL, \
     person TEXT NOT NULL, at_micros BIGINT NOT NULL, bytes BIGINT NOT NULL, \
     entry TEXT NOT NULL, revision BIGINT NOT NULL)",
    "CREATE TABLE ai6_run_contexts (run TEXT PRIMARY KEY, conversation TEXT NOT NULL, \
     operation TEXT NOT NULL, filed_micros BIGINT NOT NULL, record TEXT NOT NULL, \
     content TEXT NOT NULL, revision BIGINT NOT NULL)",
    "CREATE TABLE ai6_run_ledgers (mission TEXT PRIMARY KEY, operation TEXT NOT NULL, \
     header TEXT NOT NULL, updated_micros BIGINT NOT NULL, cut BIGINT NOT NULL, \
     next_seq BIGINT NOT NULL, bytes BIGINT NOT NULL, revision BIGINT NOT NULL)",
    "CREATE TABLE ai6_run_ledger_lines (mission TEXT NOT NULL, seq BIGINT NOT NULL, \
     line TEXT NOT NULL, revision BIGINT NOT NULL, PRIMARY KEY (mission, seq))",
    "CREATE TABLE ai6_access_tokens (token_id TEXT PRIMARY KEY, digest TEXT NOT NULL UNIQUE, \
     record TEXT NOT NULL, revision BIGINT NOT NULL)",
    "CREATE TABLE ai6_cables (id TEXT PRIMARY KEY, sender_agent TEXT NOT NULL, \
     idempotency_key TEXT NOT NULL, created_at DOUBLE PRECISION NOT NULL, \
     expires_at DOUBLE PRECISION NOT NULL, cable TEXT NOT NULL, revision BIGINT NOT NULL, \
     UNIQUE (sender_agent, idempotency_key))",
    "CREATE TABLE ai6_cable_quotas (key TEXT PRIMARY KEY, tokens DOUBLE PRECISION NOT NULL, \
     updated DOUBLE PRECISION NOT NULL, revision BIGINT NOT NULL)",
    "CREATE TABLE ai6_reports (id TEXT PRIMARY KEY, scope TEXT NOT NULL, state TEXT NOT NULL, \
     kind TEXT NOT NULL, run_id TEXT NOT NULL, source_key TEXT NOT NULL, priority TEXT NOT NULL, \
     deadline DOUBLE PRECISION, credibility BIGINT, created DOUBLE PRECISION NOT NULL, \
     updated DOUBLE PRECISION NOT NULL, record TEXT NOT NULL, words TEXT NOT NULL DEFAULT '', \
     revision BIGINT NOT NULL)",
    "CREATE INDEX ai6_reports_scope ON ai6_reports (scope, created)",
    "CREATE TABLE ai6_report_versions (id TEXT NOT NULL, report_revision BIGINT NOT NULL, \
     record TEXT NOT NULL, revision BIGINT NOT NULL, PRIMARY KEY (id, report_revision))",
    "CREATE TABLE ai6_report_links (report_id TEXT NOT NULL, kind TEXT NOT NULL, \
     target TEXT NOT NULL, PRIMARY KEY (report_id, kind, target))",
    "CREATE TABLE ai6_report_sources (source_key TEXT PRIMARY KEY, reliability TEXT NOT NULL, \
     record TEXT NOT NULL, revision BIGINT NOT NULL)",
    "CREATE TABLE ai6_report_clearances (subject TEXT PRIMARY KEY, record TEXT NOT NULL, \
     revision BIGINT NOT NULL)",
    "CREATE TABLE ai6_quarantines (agent TEXT NOT NULL, scope TEXT NOT NULL, \
     record TEXT NOT NULL, revision BIGINT NOT NULL, PRIMARY KEY (agent, scope))",
    "CREATE TABLE ai6_incidents (agent TEXT PRIMARY KEY, history TEXT NOT NULL, \
     revision BIGINT NOT NULL)",
    "CREATE TABLE ai6_clearance_grants (operation TEXT NOT NULL, agent TEXT NOT NULL, \
     record TEXT NOT NULL, revision BIGINT NOT NULL, PRIMARY KEY (operation, agent))",
    "CREATE TABLE ai6_roster_holds (operation TEXT NOT NULL, agent TEXT NOT NULL, \
     route TEXT NOT NULL, record TEXT NOT NULL, revision BIGINT NOT NULL, \
     PRIMARY KEY (operation, agent, route))",
    "CREATE TABLE ai6_api_keys (id TEXT PRIMARY KEY, owner TEXT NOT NULL, record TEXT NOT NULL, \
     revision BIGINT NOT NULL)",
    "CREATE TABLE ai6_sleeper_authorizations (operation TEXT NOT NULL, name TEXT NOT NULL, \
     record TEXT NOT NULL, revision BIGINT NOT NULL, PRIMARY KEY (operation, name))",
];

/// The tables schema 6 moved, as the schema files of the builds before it made them.
const OLD_TABLES_6: &[&str] = &[
    "CREATE TABLE ai6_briefs (key TEXT PRIMARY KEY, state TEXT NOT NULL, brief TEXT NOT NULL, \
     claims BIGINT NOT NULL DEFAULT 0, outcome TEXT, transcript BLOB, \
     report_attempts BIGINT NOT NULL DEFAULT 0, reported BIGINT NOT NULL DEFAULT 0, \
     provenance TEXT, finished_provenance TEXT, held TEXT, clearance TEXT, \
     cancel_requested_at DOUBLE PRECISION, revision BIGINT NOT NULL)",
    "CREATE INDEX ai6_briefs_state ON ai6_briefs (state)",
    "CREATE TABLE ai6_brief_leases (key TEXT PRIMARY KEY, station TEXT NOT NULL, \
     expires DOUBLE PRECISION NOT NULL, number BIGINT NOT NULL, meta TEXT NOT NULL, \
     revision BIGINT NOT NULL)",
    "CREATE TABLE ai6_mission_counters (name TEXT PRIMARY KEY, last BIGINT NOT NULL, \
     revision BIGINT NOT NULL)",
    "CREATE TABLE ai6_mission_ids (folded TEXT PRIMARY KEY, handle TEXT NOT NULL, \
     mission_id TEXT NOT NULL, entry TEXT UNIQUE, revision BIGINT NOT NULL)",
    "CREATE TABLE ai6_mission_tombstones (mission_id TEXT PRIMARY KEY, operation TEXT NOT NULL, \
     handle TEXT NOT NULL, revision INTEGER NOT NULL)",
    "CREATE TABLE ai6_mission_proposals (operation TEXT NOT NULL, id TEXT NOT NULL, \
     state TEXT NOT NULL, proposal TEXT NOT NULL, created_at DOUBLE PRECISION NOT NULL, \
     revision BIGINT NOT NULL, PRIMARY KEY (operation, id))",
    "CREATE TABLE ai6_source_cursors (operation TEXT NOT NULL, provider TEXT NOT NULL, \
     cursor TEXT NOT NULL, revision BIGINT NOT NULL, updated DOUBLE PRECISION NOT NULL, \
     PRIMARY KEY (operation, provider))",
];

/// The table schema 7 moved, as the schema files of the builds before it made it.
const OLD_TABLES_7: &[&str] = &[
    "CREATE TABLE ai6_accounts (pool TEXT NOT NULL, account TEXT NOT NULL, record TEXT NOT NULL, \
     revision BIGINT NOT NULL, PRIMARY KEY (pool, account))",
];

/// The tables of records schema 3 brought.
const NEW_TABLES: &[&str] = &["ai6_rec_audit", "ai6_rec_logbook", "ai6_rec_runs"];

/// The tables of records schema 4 brought.
const NEW_TABLES_4: &[&str] = &[
    "ai6_rec_approvals",
    "ai6_rec_class_authorizations",
    "ai6_rec_final_reports",
    "ai6_rec_charges",
];

/// The tables of records schema 5 brought.
const NEW_TABLES_5: &[&str] = &[
    "ai6_rec_usage",
    "ai6_rec_timeline",
    "ai6_rec_assistant_log",
    "ai6_rec_run_contexts",
    "ai6_rec_run_ledgers",
    "ai6_rec_run_ledger_lines",
    "ai6_rec_access_tokens",
    "ai6_rec_cables",
    "ai6_rec_cable_recipients",
    "ai6_rec_cable_quotas",
    "ai6_rec_reports",
    "ai6_rec_report_versions",
    "ai6_rec_report_links",
    "ai6_rec_report_sources",
    "ai6_rec_report_clearances",
    "ai6_rec_quarantines",
    "ai6_rec_incidents",
    "ai6_rec_clearance_grants",
    "ai6_rec_roster_holds",
    "ai6_rec_api_keys",
    "ai6_rec_sleeper_authorizations",
];

/// The tables of records schema 6 brought.
const NEW_TABLES_6: &[&str] = &[
    "ai6_rec_briefs",
    "ai6_rec_brief_transcripts",
    "ai6_rec_mission_ids",
    "ai6_rec_mission_counters",
    "ai6_rec_mission_tombstones",
    "ai6_rec_mission_proposals",
    "ai6_rec_source_cursors",
];

/// The tables of records schema 7 brought.
const NEW_TABLES_7: &[&str] = &["ai6_rec_accounts", "seat_accounts", "seats"];

/// The schemas of records schema 7 brought.
const NEW_SCHEMAS_7: &[&str] = &["ai6_records_5", "coqui_acp_seats"];

/// What schema 3 kept of schema 2, and its names there.
const KEPT_TABLES: &[(&str, &str)] = &[
    ("ai6_audit", "ai6_kept_audit"),
    ("ai6_logbooks", "ai6_kept_logbooks"),
    ("ai6_runs", "ai6_kept_runs"),
];

/// What schema 4 kept of schema 3, and its names there.
const KEPT_TABLES_4: &[(&str, &str)] = &[
    ("ai6_approvals", "ai6_kept_approvals"),
    ("ai6_class_authorizations", "ai6_kept_class_authorizations"),
    ("ai6_final_reports", "ai6_kept_final_reports"),
    ("ai6_charges", "ai6_kept_charges"),
];

pub(super) fn raw(location: &str) -> coqui_db::Database {
    coqui_db::Database::builder(Location::parse(location).unwrap())
        .open()
        .unwrap()
}

pub(super) fn int(database: &coqui_db::Database, sql: &str) -> i64 {
    database.read_one(sql, &[]).unwrap()[0].int(0).unwrap()
}

pub(super) fn has_table(database: &coqui_db::Database, table: &str) -> bool {
    layout(database).unwrap().tables.contains_key(table)
}

/// The names of a table's columns, sorted, but for the revision.
pub(super) fn columns(database: &coqui_db::Database, table: &str) -> Vec<String> {
    let mut names: Vec<String> = layout(database).unwrap().tables[table]
        .columns
        .iter()
        .map(|column| column.name.clone())
        .filter(|name| name != "coqui_db_revision")
        .collect();
    names.sort();
    names
}

/// Whether a column is of the store's own type for an instant.
pub(super) fn is_instant(database: &coqui_db::Database, table: &str, column: &str) -> bool {
    layout(database).unwrap().tables[table]
        .columns
        .iter()
        .any(|found| {
            found.name == column && found.kind == Some(coqui_db::records::ColumnKind::Timestamp)
        })
}

/// Makes the database at `location`, which holds no record of a family that moves, one the build
/// before made and nobody has moved.
pub(super) fn make_earlier(location: &str) {
    SqlRegistry::open(location).unwrap();
    raw(location)
        .write(|tx| {
            // Where coqui-db keeps the versions of its tables goes too.
            let versions = ["coqui_db_schema", "coqui_db_revisions"];
            let made = NEW_TABLES.iter().chain(NEW_TABLES_4).chain(NEW_TABLES_5);
            let made = made.chain(NEW_TABLES_6).chain(NEW_TABLES_7);
            for table in made.chain(&versions) {
                tx.batch(&format!("DROP TABLE {table}"))?;
            }
            tx.batch("DROP TABLE ai6_rec_station_stops")?;
            tx.batch("DROP TABLE ai6_rec_token_lifetimes")?;
            tx.batch("DROP TABLE ai6_rec_account_logins")?;
            tx.batch("DROP TABLE ai6_rec_mission_waits")?;
            tx.batch("DROP TABLE ai6_rec_referrals")?;
            tx.batch("DROP TABLE ai6_rec_report_openings")?;
            tx.batch("DROP TABLE ai6_rec_login_reach")?;
            make_old(
                tx,
                &[
                    OLD_TABLES,
                    OLD_TABLES_4,
                    OLD_TABLES_5,
                    OLD_TABLES_6,
                    OLD_TABLES_7,
                ],
            )?;
            tx.batch("UPDATE ai6_schema SET version = 2")
        })
        .unwrap();
}

/// As [`make_earlier`], one of schema 3, which a build of that schema moved from schema 2: with
/// the tables it kept.
pub(super) fn make_version_3(location: &str) {
    SqlRegistry::open(location).unwrap();
    raw(location)
        .write(|tx| {
            let made = NEW_TABLES_4.iter().chain(NEW_TABLES_5);
            for table in made.chain(NEW_TABLES_6).chain(NEW_TABLES_7) {
                tx.batch(&format!("DROP TABLE {table}"))?;
            }
            tx.batch("DROP TABLE ai6_rec_station_stops")?;
            tx.batch("DROP TABLE ai6_rec_token_lifetimes")?;
            tx.batch("DROP TABLE ai6_rec_account_logins")?;
            tx.batch("DROP TABLE ai6_rec_mission_waits")?;
            tx.batch("DROP TABLE ai6_rec_referrals")?;
            tx.batch("DROP TABLE ai6_rec_report_openings")?;
            tx.batch("DROP TABLE ai6_rec_login_reach")?;
            let made = [
                "ai6_records_stops",
                "ai6_records_lifetimes",
                "ai6_records_account_logins",
                "ai6_records_mission_waits",
                "ai6_records_referrals",
                "ai6_records_login_reach",
                "ai6_records_2",
                "ai6_records_3",
                "ai6_records_4",
            ];
            for made in made.iter().chain(NEW_SCHEMAS_7) {
                forget(tx, made)?;
            }
            make_old(
                tx,
                &[
                    OLD_TABLES,
                    OLD_TABLES_4,
                    OLD_TABLES_5,
                    OLD_TABLES_6,
                    OLD_TABLES_7,
                ],
            )?;
            for (old, kept) in KEPT_TABLES {
                tx.batch(&format!("ALTER TABLE {old} RENAME TO {kept}"))?;
            }
            tx.batch("UPDATE ai6_schema SET version = 3")
        })
        .unwrap();
}

/// As [`make_version_3`], one of schema 4 with what it kept of schema 3.
pub(super) fn make_version_4(location: &str) {
    SqlRegistry::open(location).unwrap();
    raw(location)
        .write(|tx| {
            for table in NEW_TABLES_5.iter().chain(NEW_TABLES_6).chain(NEW_TABLES_7) {
                tx.batch(&format!("DROP TABLE {table}"))?;
            }
            let made = ["ai6_records_3", "ai6_records_4"];
            for made in made.iter().chain(NEW_SCHEMAS_7) {
                forget(tx, made)?;
            }
            make_old(
                tx,
                &[OLD_TABLES_4, OLD_TABLES_5, OLD_TABLES_6, OLD_TABLES_7],
            )?;
            for (old, kept) in KEPT_TABLES_4 {
                tx.batch(&format!("ALTER TABLE {old} RENAME TO {kept}"))?;
            }
            tx.batch("UPDATE ai6_schema SET version = 4")
        })
        .unwrap();
}

/// As [`make_version_4`], one of schema 5 with what it kept of schema 4.
pub(super) fn make_version_5(location: &str) {
    SqlRegistry::open(location).unwrap();
    raw(location)
        .write(|tx| {
            for table in NEW_TABLES_6.iter().chain(NEW_TABLES_7) {
                tx.batch(&format!("DROP TABLE {table}"))?;
            }
            for made in ["ai6_records_4"].iter().chain(NEW_SCHEMAS_7) {
                forget(tx, made)?;
            }
            make_old(tx, &[OLD_TABLES_5, OLD_TABLES_6, OLD_TABLES_7])?;
            keep(tx, OLD_TABLES_5)?;
            tx.batch("UPDATE ai6_schema SET version = 5")
        })
        .unwrap();
}

/// As [`make_version_5`], one of schema 6 with what it kept of schema 5.
pub(super) fn make_version_6(location: &str) {
    SqlRegistry::open(location).unwrap();
    raw(location)
        .write(|tx| {
            for table in NEW_TABLES_7 {
                tx.batch(&format!("DROP TABLE {table}"))?;
            }
            for made in NEW_SCHEMAS_7 {
                forget(tx, made)?;
            }
            make_old(tx, &[OLD_TABLES_6, OLD_TABLES_7])?;
            keep(tx, OLD_TABLES_6)?;
            tx.batch("UPDATE ai6_schema SET version = 6")
        })
        .unwrap();
}

/// Gives the tables `statements` made the names a move keeps them under.
fn keep(tx: &mut coqui_db::Transaction<'_>, statements: &[&str]) -> coqui_db::Result<()> {
    for statement in statements {
        if let Some(rest) = statement.strip_prefix("CREATE TABLE ai6_") {
            let name = rest.split(' ').next().unwrap();
            tx.batch(&format!("ALTER TABLE ai6_{name} RENAME TO ai6_kept_{name}"))?;
        }
    }
    Ok(())
}

/// Makes the tables the statements of each of `versions` name.
fn make_old(tx: &mut coqui_db::Transaction<'_>, versions: &[&[&str]]) -> coqui_db::Result<()> {
    for statement in versions.iter().copied().flatten() {
        if tx.dialect() == coqui_db::Dialect::Postgres {
            tx.batch(&statement.replace(" BLOB", " BYTEA"))?;
        } else {
            tx.batch(statement)?;
        }
    }
    Ok(())
}

/// Takes what coqui-db keeps of the schema `name` away.
pub(super) fn forget(tx: &mut coqui_db::Transaction<'_>, name: &str) -> coqui_db::Result<()> {
    tx.batch(&format!(
        "DELETE FROM coqui_db_schema WHERE name = '{name}'"
    ))?;
    tx.batch(&format!(
        "DELETE FROM coqui_db_revisions WHERE owner = '{name}'"
    ))
}

pub(super) fn insert(database: &coqui_db::Database, sql: &str, params: &[Value]) {
    database.write(|tx| tx.execute(sql, params)).unwrap();
}

pub(super) fn insert_audit(database: &coqui_db::Database, entry: &AuditRecord) {
    insert(
        database,
        "INSERT INTO ai6_audit (id, at, record, revision) VALUES ($1, $2, $3, 1)",
        &[
            entry.id.as_str().into(),
            entry.at.into(),
            serde_json::to_string(entry).unwrap().into(),
        ],
    );
}

pub(super) fn entry(n: u32) -> AuditRecord {
    AuditRecord {
        id: format!("event-{n:05}"),
        actor: "operator-007".to_owned(),
        action: "mission.create".to_owned(),
        operation: if n.is_multiple_of(2) { "" } else { "G" }.to_owned(),
        resource: n.is_multiple_of(2).then(|| format!("station:s-{}", n % 3)),
        target: "m \"quoted\" é".to_owned(),
        // Digits below the microsecond, as the clock of a Station gives them.
        at: 1_766_000_000.123_456_7 + f64::from(n),
    }
}

/// How many entries the tests move: more than a page.
const ENTRIES: u32 = 1_203;

fn fill_earlier(location: &str) {
    let database = raw(location);
    for n in 0..ENTRIES {
        insert_audit(&database, &entry(n));
    }
}

/// To the microsecond, which is what a record keeps of an instant.
fn close(a: f64, b: f64) -> bool {
    (a - b).abs() <= 0.000_000_6
}

fn assert_moved(location: &str) {
    let registry = SqlRegistry::open(location).unwrap();
    let mut entries = registry.audit_records().unwrap();
    entries.sort_by(|a, b| a.id.cmp(&b.id));
    assert_eq!(entries.len(), 1_203);
    for (n, moved) in entries.iter().enumerate() {
        let was = entry(u32::try_from(n).unwrap());
        assert!(close(moved.at, was.at), "{} {}", moved.at, was.at);
        assert_eq!(
            *moved,
            AuditRecord {
                at: moved.at,
                ..was
            }
        );
    }
    let database = raw(location);
    assert!(!has_table(&database, "ai6_audit"), "the old table went");
    assert_eq!(int(&database, "SELECT count(*) FROM ai6_kept_audit"), 1_203);
    assert_eq!(
        int(&database, "SELECT max(version) FROM ai6_schema"),
        SCHEMA_VERSION
    );
}

/// Every row and name of the earlier build is there, and nothing has moved.
pub(super) fn assert_unmoved(location: &str, entries: i64) {
    let database = raw(location);
    assert_eq!(
        int(&database, "SELECT count(*) FROM ai6_audit"),
        entries,
        "the rows are where they were"
    );
    assert_eq!(int(&database, "SELECT max(version) FROM ai6_schema"), 2);
    assert!(!has_table(&database, "ai6_kept_audit"));
    if has_table(&database, "ai6_rec_audit") {
        assert_eq!(int(&database, "SELECT count(*) FROM ai6_rec_audit"), 0);
    }
    // The build before opens it.
    let location = Location::parse(location).unwrap();
    let schema = schema_at(location.dialect(), 2).unwrap();
    coqui_db::Database::builder(location)
        .schema(schema)
        .open()
        .expect("the earlier build's schema opens");
}

#[test]
fn the_rows_of_the_build_before_move_whole_and_once() {
    on_each_database(|location| {
        make_earlier(location);
        fill_earlier(location);
        assert_moved(location);
        // A second start finds nothing to move.
        assert_moved(location);
    });
}

#[test]
fn the_audit_log_has_a_column_for_each_field_and_no_text_of_a_record() {
    on_each_database(|location| {
        SqlRegistry::open(location).unwrap();
        let database = raw(location);
        assert!(!has_table(&database, "ai6_audit"));
        assert_eq!(
            columns(&database, "ai6_rec_audit"),
            [
                "action",
                "actor",
                "at",
                "id",
                "operation",
                "resource",
                "target"
            ]
        );
        assert!(is_instant(&database, "ai6_rec_audit", "at"));
    });
}

#[test]
fn a_row_that_cannot_move_stops_the_start_names_its_key_and_changes_nothing() {
    on_each_database(|location| {
        make_earlier(location);
        fill_earlier(location);
        // An action no entry may have, in the last page.
        insert_audit(
            &raw(location),
            &AuditRecord {
                action: "no action\n".to_owned(),
                ..entry(99_999)
            },
        );
        let refused = SqlRegistry::open(location).unwrap_err();
        assert_eq!(refused.kind(), io::ErrorKind::InvalidData, "{refused}");
        let said = refused.to_string();
        for part in ["\"event-99999\"", "ai6_audit", "action"] {
            assert!(said.contains(part), "{part}: {said}");
        }
        assert_unmoved(location, 1_204);

        // The check that changes nothing says the same before the first start.
        let reading = SqlOptions::default().into_builder().migrate(false).build();
        let to_move = reading.rows_to_move(location).unwrap().unwrap();
        assert_eq!(to_move.rows, 1_204);
        assert_eq!(to_move.unmovable.len(), 1);
        assert_eq!(to_move.unmovable[0].key, "event-99999");
        assert_unmoved(location, 1_204);

        insert(
            &raw(location),
            "DELETE FROM ai6_audit WHERE id = 'event-99999'",
            &[],
        );
        assert_moved(location);
        let reading = SqlOptions::default().into_builder().migrate(false).build();
        assert_eq!(reading.rows_to_move(location).unwrap(), None);
    });
}

#[test]
fn an_entry_of_a_time_no_instant_can_be_is_named_too() {
    on_each_database(|location| {
        make_earlier(location);
        let database = raw(location);
        insert_audit(
            &database,
            &AuditRecord {
                at: 9.0e12,
                ..entry(1)
            },
        );
        let refused = SqlRegistry::open(location).unwrap_err().to_string();
        assert!(
            refused.contains("\"event-00001\"") && refused.contains("ai6_audit"),
            "{refused}"
        );
        assert_unmoved(location, 1);
    });
}

/// Set for the process a test starts from its own binary: the database to open.
const CHILD_LOCATION: &str = "AI6_TEST_MOVE_LOCATION";

/// The process of the tests below: opens the Registry as a Station's start does.
#[test]
#[ignore = "run by the tests that start processes"]
fn child_opens_the_registry() {
    let Ok(location) = std::env::var(CHILD_LOCATION) else {
        return;
    };
    SqlRegistry::open(&location).unwrap();
    println!("opened");
}

fn child(location: &str) -> Command {
    // The harness names a test without its crate.
    let path = format!("{}::child_opens_the_registry", module_path!());
    let (_, name) = path.split_once("::").unwrap();
    let mut command = Command::new(std::env::current_exe().unwrap());
    command
        .args(["--exact", name, "--ignored", "--nocapture"])
        .env(CHILD_LOCATION, location)
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    command
}

/// How many requests the tests move from schema 3: more than a page.
const REQUESTS: u32 = 1_203;

/// Requests of two Operations with the same ids, so that a page ends within a key.
fn fill_version_3(location: &str) {
    let database = raw(location);
    for n in 0..REQUESTS {
        let asked = approvals_tests::request(
            &format!("asked-{:05}", n / 2),
            &format!("m-{}", n % 7),
            ("push", "main"),
            serde_json::json!({"operation": if n % 2 == 0 { "G" } else { "H" }}),
        );
        approvals_tests::insert_approval(&database, &ApprovalStatus::Pending(asked), n.into());
    }
}

/// Every row and table of schema 3 is there, and the build of that schema opens it.
fn assert_unmoved_from_3(location: &str) {
    let database = raw(location);
    assert_eq!(int(&database, "SELECT max(version) FROM ai6_schema"), 3);
    assert_eq!(
        int(&database, "SELECT count(*) FROM ai6_approvals"),
        i64::from(REQUESTS)
    );
    assert!(!has_table(&database, "ai6_kept_approvals"));
    for (_, kept) in KEPT_TABLES {
        assert!(has_table(&database, kept), "{kept} is still there");
    }
    let location = Location::parse(location).unwrap();
    let schema = schema_at(location.dialect(), 3).unwrap();
    coqui_db::Database::builder(location)
        .schema(schema)
        .open()
        .expect("the schema of the build before opens");
}

fn assert_moved_from_3(location: &str) {
    let registry = SqlRegistry::open(location).unwrap();
    let asked = |operation: &str| registry.pending_approvals(operation, 1.0).unwrap().len();
    assert_eq!((asked("G"), asked("H")), (602, 601));
    let database = raw(location);
    assert_eq!(
        int(&database, "SELECT max(version) FROM ai6_schema"),
        SCHEMA_VERSION
    );
    assert_eq!(
        int(&database, "SELECT count(*) FROM ai6_kept_approvals"),
        i64::from(REQUESTS)
    );
    for (_, kept) in KEPT_TABLES {
        assert!(!has_table(&database, kept), "{kept} went");
    }
}

#[test]
fn a_database_of_schema_3_moves_the_rest_drops_what_it_kept_and_goes_back_to_3() {
    on_each_database(|location| {
        make_version_3(location);
        fill_version_3(location);
        let before = SqlOptions::default().into_builder().migrate(false).build();
        let to_move = before.rows_to_move(location).unwrap().unwrap();
        assert_eq!(to_move.rows, u64::from(REQUESTS));
        let dropped: Vec<&str> = to_move.drops.iter().map(|one| one.table.as_str()).collect();
        assert_eq!(
            dropped,
            ["ai6_kept_audit", "ai6_kept_logbooks", "ai6_kept_runs"]
        );
        assert_unmoved_from_3(location);

        assert_moved_from_3(location);
        let registry = SqlRegistry::open(location).unwrap();
        registry.record_audit(&entry(7)).unwrap();
        drop(registry);
        SqlOptions::default().move_back(location).unwrap();
        let database = raw(location);
        assert_eq!(int(&database, "SELECT max(version) FROM ai6_schema"), 3);
        assert_eq!(
            int(&database, "SELECT count(*) FROM ai6_approvals"),
            i64::from(REQUESTS)
        );
        assert_eq!(int(&database, "SELECT count(*) FROM ai6_rec_approvals"), 0);
        assert_eq!(
            int(&database, "SELECT count(*) FROM ai6_rec_audit"),
            1,
            "what schema 3 keeps as records stays where it reads it"
        );
        drop(database);
        assert_eq!(
            SqlOptions::default()
                .move_back(location)
                .unwrap_err()
                .kind(),
            io::ErrorKind::InvalidInput
        );
        let again = SqlRegistry::open(location).unwrap();
        assert_eq!(again.audit_records().unwrap().len(), 1);
        assert_eq!(again.pending_approvals("G", 1.0).unwrap().len(), 602);
    });
}

#[test]
fn a_move_from_schema_3_that_is_killed_changes_nothing_and_processes_together_move_once() {
    on_each_database(|location| {
        make_version_3(location);
        fill_version_3(location);
        let mut killed = child(location)
            .env(super::moves::PAUSE_AT, "1100")
            .spawn()
            .unwrap();
        let mut said = io::BufReader::new(killed.stdout.take().unwrap()).lines();
        assert!(said.any(|line| line.unwrap().contains("paused after 1100 rows")));
        killed.kill().unwrap();
        killed.wait().unwrap();
        wait_for_the_clock(location);
        assert_unmoved_from_3(location);
        let starting: Vec<_> = (0..3).map(|_| child(location).spawn().unwrap()).collect();
        for one in starting {
            let ended = one.wait_with_output().unwrap();
            let said = String::from_utf8_lossy(&ended.stdout);
            assert!(ended.status.success() && said.contains("opened"), "{said}");
        }
        assert_moved_from_3(location);
    });
}

/// How many events the tests move from schema 4: more than a page.
const EVENTS: u32 = 1_203;

/// Every row and table of schema 4 is there, and the build of that schema opens it.
fn assert_unmoved_from_4(location: &str) {
    let database = raw(location);
    assert_eq!(int(&database, "SELECT max(version) FROM ai6_schema"), 4);
    let events = int(&database, "SELECT count(*) FROM ai6_timeline");
    assert_eq!(events, i64::from(EVENTS));
    assert!(!has_table(&database, "ai6_kept_timeline"));
    for (_, kept) in KEPT_TABLES_4 {
        assert!(has_table(&database, kept), "{kept} is still there");
    }
    let location = Location::parse(location).unwrap();
    let schema = schema_at(location.dialect(), 4).unwrap();
    coqui_db::Database::builder(location)
        .schema(schema)
        .open()
        .expect("the schema of the build before opens");
}

fn assert_moved_from_4(location: &str) {
    let registry = SqlRegistry::open(location).unwrap();
    let events = registry.timeline_events("G").unwrap();
    assert_eq!(events.len(), EVENTS as usize);
    let database = raw(location);
    let version = int(&database, "SELECT max(version) FROM ai6_schema");
    assert_eq!(version, SCHEMA_VERSION);
    for (_, kept) in KEPT_TABLES_4 {
        assert!(!has_table(&database, kept), "{kept} went");
    }
}

#[test]
fn a_database_of_schema_4_moves_the_rest_drops_what_it_kept_and_goes_back_to_4() {
    on_each_database(|location| {
        make_version_4(location);
        for n in 0..EVENTS {
            timeline_tests::insert_event(&raw(location), &timeline_tests::event(n));
        }
        let before = SqlOptions::default().into_builder().migrate(false).build();
        let to_move = before.rows_to_move(location).unwrap().unwrap();
        assert_eq!(to_move.rows, u64::from(EVENTS));
        let dropped: Vec<&str> = to_move.drops.iter().map(|one| one.table.as_str()).collect();
        let kept: Vec<&str> = KEPT_TABLES_4.iter().map(|(_, kept)| *kept).collect();
        assert_eq!(dropped, kept);
        assert_unmoved_from_4(location);

        assert_moved_from_4(location);
        SqlOptions::default().move_back(location).unwrap();
        let database = raw(location);
        assert_eq!(int(&database, "SELECT max(version) FROM ai6_schema"), 4);
        assert_eq!(int(&database, "SELECT count(*) FROM ai6_rec_timeline"), 0);
        assert!(
            has_table(&database, "ai6_rec_approvals"),
            "what schema 4 keeps as records stays where it reads it"
        );
        drop(database);
        assert_moved_from_4(location);
    });
}

#[test]
fn a_move_from_schema_4_that_is_killed_changes_nothing_and_processes_together_move_once() {
    on_each_database(|location| {
        make_version_4(location);
        for n in 0..EVENTS {
            timeline_tests::insert_event(&raw(location), &timeline_tests::event(n));
        }
        let mut killed = child(location)
            .env(super::moves::PAUSE_AT, "1100")
            .spawn()
            .unwrap();
        let mut said = io::BufReader::new(killed.stdout.take().unwrap()).lines();
        assert!(said.any(|line| line.unwrap().contains("paused after 1100 rows")));
        killed.kill().unwrap();
        killed.wait().unwrap();
        wait_for_the_clock(location);
        assert_unmoved_from_4(location);
        let starting: Vec<_> = (0..3).map(|_| child(location).spawn().unwrap()).collect();
        for one in starting {
            let ended = one.wait_with_output().unwrap();
            let said = String::from_utf8_lossy(&ended.stdout);
            assert!(ended.status.success() && said.contains("opened"), "{said}");
        }
        assert_moved_from_4(location);
    });
}

/// Starts a process that moves the rows of `location` and kills it at the row `count` of a table.
pub(super) fn killed_at(location: &str, count: u32) {
    let mut killed = child(location)
        .env(super::moves::PAUSE_AT, count.to_string())
        .spawn()
        .unwrap();
    let mut said = io::BufReader::new(killed.stdout.take().unwrap()).lines();
    let paused = format!("paused after {count} rows");
    assert!(said.any(|line| line.unwrap().contains(&paused)));
    killed.kill().unwrap();
    killed.wait().unwrap();
    wait_for_the_clock(location);
}

/// Starts three processes that open `location` at once, and waits for each to have opened it.
pub(super) fn opened_together(location: &str) {
    let starting: Vec<_> = (0..3).map(|_| child(location).spawn().unwrap()).collect();
    for one in starting {
        let ended = one.wait_with_output().unwrap();
        let said = String::from_utf8_lossy(&ended.stdout);
        assert!(ended.status.success() && said.contains("opened"), "{said}");
    }
}

#[test]
fn processes_that_start_together_move_the_rows_once() {
    on_each_database(|location| {
        make_earlier(location);
        fill_earlier(location);
        let starting: Vec<_> = (0..3).map(|_| child(location).spawn().unwrap()).collect();
        for one in starting {
            let ended = one.wait_with_output().unwrap();
            let said = String::from_utf8_lossy(&ended.stdout);
            assert!(ended.status.success() && said.contains("opened"), "{said}");
        }
        assert_moved(location);
    });
}

#[test]
fn a_start_killed_in_the_middle_of_the_move_leaves_the_database_to_the_next() {
    on_each_database(|location| {
        make_earlier(location);
        fill_earlier(location);
        let mut killed = child(location)
            .env(super::moves::PAUSE_AT, "700")
            .spawn()
            .unwrap();
        let mut said = io::BufReader::new(killed.stdout.take().unwrap()).lines();
        assert!(
            said.any(|line| line.unwrap().contains("paused after 700 rows")),
            "the move reached its middle"
        );
        killed.kill().unwrap();
        killed.wait().unwrap();
        wait_for_the_clock(location);
        assert_unmoved(location, 1_203);
        assert_moved(location);
    });
}

/// Opens the database at `location`, whose rows are to move, and has its server end the connection
/// that moves them once it writes `table`; answers what the start is refused with.
#[cfg(feature = "postgres")]
fn cut_off_in_a_move(location: &str, table: &str) -> io::Error {
    let database = raw(location);
    std::thread::scope(|scope| {
        let moving = scope.spawn(|| SqlRegistry::open(location).map(drop));
        until(|| {
            // Its schema is this test's own, so the table is named in no other test's.
            let ended = int(
                &database,
                &format!(
                    "SELECT count(pg_terminate_backend(a.pid)) FROM pg_stat_activity a \
                     JOIN pg_locks l ON l.pid = a.pid JOIN pg_class c ON c.oid = l.relation \
                     WHERE c.relnamespace = current_schema()::regnamespace \
                     AND c.relname = '{table}' AND l.mode = 'RowExclusiveLock'"
                ),
            );
            (ended > 0).then_some(())
        });
        moving.join().unwrap().unwrap_err()
    })
}

/// The one text a person reads when the database, and no row, ends a move.
#[cfg(feature = "postgres")]
#[test]
fn a_connection_lost_in_the_middle_of_the_move_blames_no_row() {
    let Some(store) = crate::directorates::registry::suite::PostgresStore::new() else {
        eprintln!("skipped a PostgreSQL test");
        return;
    };
    let location = store.location();
    let blames_none = |refused: io::Error| {
        assert_ne!(refused.kind(), io::ErrorKind::InvalidData, "{refused}");
        let said = refused.to_string();
        assert!(!said.contains("mend or remove the row"), "{said}");
    };
    make_version_3(&location);
    fill_version_3(&location);
    blames_none(cut_off_in_a_move(&location, "ai6_rec_approvals"));
    assert_unmoved_from_3(&location);
    assert_moved_from_3(&location);

    let Some(store) = crate::directorates::registry::suite::PostgresStore::new() else {
        return;
    };
    let location = store.location();
    make_earlier(&location);
    fill_earlier(&location);
    blames_none(cut_off_in_a_move(&location, "ai6_rec_audit"));
    assert_unmoved(&location, 1_203);
    assert_moved(&location);
}

/// Waits for the server to end the transaction of a process that was killed, once it finds the
/// connection gone.
fn wait_for_the_clock(location: &str) {
    until(|| {
        raw(location)
            .write(|tx| {
                tx.execute(
                    "UPDATE ai6_clock SET revision = revision WHERE name = 'registry'",
                    &[],
                )
            })
            .ok()
    });
}

/// What a write of the build before does: the clock with the version it checks, then its row.
fn write_as_before(
    database: &coqui_db::Database,
    entry: &AuditRecord,
    between: impl Fn(),
) -> coqui_db::Result<()> {
    database.write(|tx| {
        tx.query(
            "UPDATE ai6_clock SET revision = revision + 1 WHERE name = 'registry' RETURNING revision",
            &[],
        )?;
        between();
        tx.execute(
            "INSERT INTO ai6_audit (id, at, record, revision) VALUES ($1, $2, $3, 1)",
            &[
                entry.id.as_str().into(),
                entry.at.into(),
                serde_json::to_string(entry).unwrap().into(),
            ],
        )
        .map(|_| ())
    })
}

#[test]
fn a_write_the_build_before_has_begun_is_moved_and_one_after_the_move_is_refused() {
    on_each_database(|location| {
        make_earlier(location);
        let before = raw(location);
        insert_audit(&before, &entry(1));
        let (begun, wait) = mpsc::channel();
        std::thread::scope(|scope| {
            let writing = scope.spawn(|| {
                write_as_before(&before, &entry(2), || {
                    begun.send(()).unwrap();
                    std::thread::sleep(Duration::from_millis(700));
                })
            });
            wait.recv().unwrap();
            // Starts while the write above holds the clock.
            let moved = SqlRegistry::open(location).unwrap();
            writing.join().unwrap().expect("the write that came first");
            assert_eq!(moved.audit_records().unwrap().len(), 2, "both moved");
        });
        write_as_before(&before, &entry(3), || {}).expect_err("no table takes the row unseen");
        let location = Location::parse(location).unwrap();
        let refused = coqui_db::Database::builder(location.clone())
            .schema(schema_at(location.dialect(), 2).unwrap())
            .open()
            .unwrap_err();
        assert_eq!(refused.kind(), ErrorKind::SchemaNewer, "{refused}");
    });
}

/// The one text `sql` answers.
pub(super) fn text(location: &str, sql: &str) -> String {
    raw(location).read_one(sql, &[]).unwrap()[0]
        .text(0)
        .unwrap()
}

/// The Stations that are off are kept in a table no family moves: a database of schema 4 may
/// hold it already, and the move and the way back leave it and its rows as they are.
#[test]
fn a_station_stopped_on_purpose_stays_so_over_the_move_and_the_way_back() {
    on_each_database(|location| {
        let length = Duration::from_secs(600);
        let registry = SqlRegistry::open(location).unwrap();
        let first = registry
            .stop_station("station-a", Some(length), "a deploy", "m")
            .unwrap();
        drop(registry);
        make_version_4(location);
        let registry = SqlRegistry::open(location).unwrap();
        assert_eq!(
            registry.station_stops().unwrap(),
            std::slice::from_ref(&first)
        );
        let second = registry
            .stop_station("station-b", Some(length), "a new disk", "m")
            .unwrap();
        drop(registry);
        SqlOptions::default().move_back(location).unwrap();
        // What the build of schema 4 finds: its version, the rows, and the table's own version.
        let database = raw(location);
        assert_eq!(int(&database, "SELECT max(version) FROM ai6_schema"), 4);
        let rows = "SELECT count(*) FROM ai6_rec_station_stops";
        assert_eq!(int(&database, rows), 2);
        let own = "SELECT version FROM coqui_db_schema WHERE name = 'ai6_records_stops'";
        assert_eq!(int(&database, own), 1);
        drop(database);
        let registry = SqlRegistry::open(location).unwrap();
        assert_eq!(
            registry.station_stops().unwrap(),
            [first.clone(), second.clone()]
        );
        assert_eq!(registry.resume_station("station-a").unwrap(), Some(first));
        assert_eq!(registry.station_stops().unwrap(), [second]);
    });
}

/// A database of schema 4 from before that table gets it, empty, with the move.
#[test]
fn a_database_of_schema_4_without_the_stops_gets_their_table_with_the_move() {
    on_each_database(|location| {
        make_version_4(location);
        raw(location)
            .write(|tx| {
                tx.batch("DROP TABLE ai6_rec_station_stops")?;
                forget(tx, "ai6_records_stops")
            })
            .unwrap();
        let registry = SqlRegistry::open(location).unwrap();
        assert!(registry.station_stops().unwrap().is_empty());
        registry
            .stop_station("station-a", Some(Duration::from_secs(600)), "a deploy", "m")
            .unwrap();
        assert!(registry.station_stop("station-a").unwrap().is_some());
        drop(registry);
        SqlOptions::default().move_back(location).unwrap();
        let registry = SqlRegistry::open(location).unwrap();
        assert!(registry.station_stop("station-a").unwrap().is_some());
    });
}

#[test]
fn a_database_moved_back_holds_what_was_written_since_and_moves_again() {
    on_each_database(|location| {
        make_earlier(location);
        fill_earlier(location);
        let untouched = serde_json::to_string(&entry(5)).unwrap();
        let registry = SqlRegistry::open(location).unwrap();
        registry.record_audit(&entry(9_000)).unwrap();
        registry.prune_audit(entry(3).at - 0.5).unwrap();
        let mut now = registry.audit_records().unwrap();
        now.sort_by(|a, b| a.id.cmp(&b.id));
        drop(registry);

        SqlOptions::default().move_back(location).unwrap();
        let database = raw(location);
        assert_eq!(int(&database, "SELECT max(version) FROM ai6_schema"), 2);
        assert_eq!(
            int(&database, "SELECT count(*) FROM ai6_audit"),
            i64::try_from(now.len()).unwrap()
        );
        assert_eq!(
            text(
                location,
                "SELECT record FROM ai6_audit WHERE id = 'event-00005'"
            ),
            untouched,
            "a row nobody touched keeps its text, digits and all"
        );
        let added = text(
            location,
            "SELECT record FROM ai6_audit WHERE id = 'event-09000'",
        );
        assert_eq!(
            serde_json::from_str::<AuditRecord>(&added).unwrap().target,
            entry(9_000).target
        );
        drop(database);
        assert_eq!(
            SqlOptions::default()
                .move_back(location)
                .unwrap_err()
                .kind(),
            io::ErrorKind::InvalidInput,
            "there is nothing to move back twice"
        );

        // The next start of this build moves it all again.
        let again = SqlRegistry::open(location).unwrap();
        let mut entries = again.audit_records().unwrap();
        entries.sort_by(|a, b| a.id.cmp(&b.id));
        assert_eq!(entries, now);
    });
}

#[cfg(feature = "postgres")]
/// The emptied tables of a database that was moved back look like leftovers, and the build that runs
/// there says nothing when one is changed or goes: the next start of this build looks at them whole
/// and stops naming what is amiss, where the digest it kept before would have vouched for them.
#[test]
fn a_table_changed_after_the_way_back_stops_the_next_start_by_name() {
    on_each_database(|location| {
        make_earlier(location);
        fill_earlier(location);
        assert_moved(location);
        SqlOptions::default().move_back(location).unwrap();
        raw(location)
            .write(|tx| {
                tx.batch(
                    "DROP INDEX coqui_ix_09000b2af5c9be39; \
                     ALTER TABLE ai6_rec_api_keys RENAME COLUMN owner_name TO owned",
                )
            })
            .unwrap();
        let stopped = SqlRegistry::open(location).unwrap_err().to_string();
        assert!(
            stopped.contains("ai6_rec_api_keys") && stopped.contains("owner_name"),
            "{stopped}"
        );
        let database = raw(location);
        assert!(has_table(&database, "ai6_audit"), "nothing moved");
        // With the column mended, the index that went is the next thing named; made again, it moves.
        database
            .write(|tx| tx.batch("ALTER TABLE ai6_rec_api_keys RENAME COLUMN owned TO owner_name"))
            .unwrap();
        let stopped = SqlRegistry::open(location).unwrap_err().to_string();
        assert!(
            stopped.contains("ai6_rec_access_tokens") && stopped.contains("person_id"),
            "{stopped}"
        );
        raw(location)
            .write(|tx| {
                tx.batch(
                    "CREATE INDEX coqui_ix_09000b2af5c9be39 ON ai6_rec_access_tokens (person_id)",
                )
            })
            .unwrap();
        assert_moved(location);
    });
}

#[test]
fn the_moved_tables_have_the_statistics_a_plan_needs() {
    let Some(store) = crate::directorates::registry::suite::PostgresStore::new() else {
        eprintln!("skipped a PostgreSQL test");
        return;
    };
    let location = store.location();
    make_earlier(&location);
    fill_earlier(&location);
    SqlRegistry::open(&location).unwrap();
    assert!(
        int(
            &raw(&location),
            "SELECT count(*) FROM pg_stats \
             WHERE schemaname = current_schema() AND tablename = 'ai6_rec_audit'"
        ) > 0
    );
}

#[test]
fn what_retention_removes_from_the_log_goes_from_the_kept_log() {
    on_each_database(|location| {
        make_earlier(location);
        for n in 0..4 {
            insert_audit(&raw(location), &entry(n));
        }
        let registry = SqlRegistry::open(location).unwrap();
        assert_eq!(registry.prune_audit(entry(2).at - 0.5).unwrap(), 2);
        assert_eq!(
            int(&raw(location), "SELECT count(*) FROM ai6_kept_audit"),
            2
        );
    });
}

#[test]
fn a_page_from_a_time_between_two_microseconds_repeats_no_entry() {
    on_each_database(|location| {
        let registry = SqlRegistry::open(location).unwrap();
        let at = 1_766_000_000.123_457;
        registry
            .record_audit(&AuditRecord { at, ..entry(1) })
            .unwrap();
        // A timeline goes on from the time of an event of another kind, 0.3 microseconds older:
        // the entry was on the page before.
        let page = registry
            .audit_page(&AuditQuery::new(5).before(AuditCursor {
                at: 1_766_000_000.123_456_7,
                id: "~".to_owned(),
            }))
            .unwrap();
        assert!(page.records.is_empty(), "{page:?}");
        let page = registry
            .audit_page(&AuditQuery::new(5).before(AuditCursor {
                at: 1_766_000_000.123_457_4,
                id: String::new(),
            }))
            .unwrap();
        assert_eq!(page.records.len(), 1);
    });
}

#[test]
fn a_database_is_not_moved_back_under_a_station_that_runs_or_without_its_kept_tables() {
    on_each_database(|location| {
        let registry = SqlRegistry::open(location).unwrap();
        let refused = SqlOptions::default().move_back(location).unwrap_err();
        assert_eq!(refused.kind(), io::ErrorKind::NotFound, "{refused}");
        registry.check_in("station-a", Default::default()).unwrap();
        let refused = SqlOptions::default().move_back(location).unwrap_err();
        assert_eq!(refused.kind(), io::ErrorKind::ResourceBusy, "{refused}");
        assert!(refused.to_string().contains("station-a"), "{refused}");
    });
}

#[test]
fn a_process_of_this_build_stops_writing_a_database_that_was_moved_back() {
    on_each_database(|location| {
        make_earlier(location);
        let running = SqlRegistry::open(location).unwrap();
        SqlOptions::default().move_back(location).unwrap();
        let refused = running
            .check_in("station-a", Default::default())
            .unwrap_err();
        assert_eq!(refused.kind(), io::ErrorKind::Unsupported, "{refused}");
        assert!(refused.to_string().contains("moved back"), "{refused}");
        // A write of records alone takes no clock, and is refused as well: what it left would be
        // in the way of the next move forward.
        let refused = running.record_audit(&entry(9)).unwrap_err();
        assert_eq!(refused.kind(), io::ErrorKind::Unsupported, "{refused}");
        let claimed = running.claim_charge("m", "00", "station-a", Duration::from_secs(60));
        assert!(
            matches!(&claimed, Err(ChargeError::Io(error)) if error.kind() == io::ErrorKind::Unsupported),
            "{claimed:?}"
        );
        drop(running);
        SqlRegistry::open(location).unwrap();
    });
}

/// How SQLite would run `sql`.
#[cfg(feature = "sqlite")]
pub(super) fn plan_of(location: &str, sql: &str, params: &[Value]) -> String {
    raw(location)
        .read_statement(&format!("EXPLAIN QUERY PLAN {sql}"), params)
        .unwrap()
        .rows
        .iter()
        .map(|row| row.text(3).unwrap())
        .collect::<Vec<_>>()
        .join("; ")
}

#[cfg(feature = "sqlite")]
#[test]
fn a_page_of_the_log_reads_an_index_and_not_the_log() {
    let store = crate::directorates::registry::suite::SqliteStore::new();
    let location = store.location();
    SqlRegistry::open(&location).unwrap();
    // What the store asks for each page, its columns aside.
    for (asked, wanted) in [
        ("WHERE operation = ?1", "(operation=?)"),
        ("WHERE resource = ?1", "(resource=?)"),
        ("WHERE (at, id) < (?1, 'x')", "(at"),
    ] {
        let plan = plan_of(
            &location,
            &format!("SELECT id FROM ai6_rec_audit {asked} ORDER BY at DESC, id DESC LIMIT 5"),
            &[Value::from("G")],
        );
        assert!(
            plan.contains("SEARCH") && plan.contains(wanted) && !plan.contains("TEMP B-TREE"),
            "{asked}: {plan}"
        );
    }
}

#[test]
fn an_audit_entry_waits_for_no_other_write_of_the_registry() {
    on_each_database(|location| {
        // SQLite has one writer whatever it writes.
        if location.starts_with("sqlite") {
            return;
        }
        let registry = SqlRegistry::open(location).unwrap();
        let other = raw(location);
        let (held, wait) = mpsc::channel();
        let (done, finish) = mpsc::channel::<()>();
        std::thread::scope(|scope| {
            let other = &other;
            scope.spawn(move || {
                other
                    .write(|tx| {
                        tx.execute(
                            "UPDATE ai6_clock SET revision = revision + 1 WHERE name = 'registry'",
                            &[],
                        )?;
                        held.send(()).unwrap();
                        let _ = finish.recv_timeout(Duration::from_secs(20));
                        Ok::<_, coqui_db::Error>(())
                    })
                    .unwrap();
            });
            wait.recv().unwrap();
            let asked = std::time::Instant::now();
            registry.record_audit(&entry(1)).unwrap();
            assert!(asked.elapsed() < Duration::from_secs(5), "it waited");
            done.send(()).unwrap();
        });
    });
}

/// How many statements `work` sends through `registry`.
pub(super) fn statements_of(registry: &SqlRegistry, work: impl FnOnce()) -> u64 {
    let before = registry.tally().1;
    work();
    registry.tally().1 - before
}

/// A Station sends a few hundred KB when it checks in, and one far from the database would hold
/// every other writer off meanwhile.
#[test]
fn a_check_in_takes_no_clock() {
    on_each_database(|location| {
        let registry = SqlRegistry::open(location).unwrap();
        let clock = "SELECT revision FROM ai6_clock WHERE name = 'registry'";
        let before = int(&raw(location), clock);
        for _ in 0..2 {
            registry.check_in("station-a", Default::default()).unwrap();
        }
        assert_eq!(int(&raw(location), clock), before);
        let seen = registry.stations(Duration::from_secs(60)).unwrap();
        assert_eq!(seen.len(), 1);
    });
}

/// Each statement is a round trip or two of a Station far from its database.
#[test]
fn an_open_and_an_entry_send_the_statements_they_need() {
    on_each_database(|location| {
        SqlRegistry::open(location).unwrap();
        let registry = SqlRegistry::open(location).unwrap();
        eprintln!("an open with all in place: {}", registry.tally().1);
        let sent = statements_of(&registry, || registry.record_audit(&entry(1)).unwrap());
        eprintln!("an audit entry: {sent}");
        // The last of them reads the schema, which a person may have moved back meanwhile.
        assert!(sent <= 5, "{sent}");
    });
}

#[test]
fn a_page_of_an_operation_s_audit_reads_past_many_of_others() {
    on_each_database(|location| {
        let registry = SqlRegistry::open(location).unwrap();
        for n in 0..40 {
            registry.record_audit(&entry(n)).unwrap();
        }
        let page = registry
            .audit_page(&AuditQuery::new(7).operation("G"))
            .unwrap();
        assert_eq!(page.records.len(), 7);
        assert!(page.records.iter().all(|entry| entry.operation == "G"));
        assert!(page.next.is_some());
    });
}

/// The settings of a move are its own: a Station's timeouts are a share of its lease.
#[test]
fn a_move_is_given_time_a_station_s_statements_are_not() {
    let station = SqlOptions::for_lease(Duration::from_secs(2)).settings();
    let moving = super::moves::patient(station.clone());
    assert!(moving.statement_timeout > Settings::default().statement_timeout);
    assert!(moving.lock_timeout > station.lock_timeout);
    assert!(moving.idle_in_transaction_timeout > station.idle_in_transaction_timeout);
}

#[cfg(feature = "postgres")]
#[test]
fn a_start_waits_for_a_process_that_is_opening_the_database() {
    let Some(store) = crate::directorates::registry::suite::PostgresStore::new() else {
        eprintln!("skipped a PostgreSQL test");
        return;
    };
    let location = store.location();
    SqlRegistry::open(&location).unwrap();
    // A start that finds the digests of the last whole check has nothing to wait for.
    raw(&location)
        .write(|tx| tx.batch("UPDATE coqui_db_schema SET digest = NULL"))
        .unwrap();
    // Half a second for a statement.
    let options = SqlOptions::for_lease(Duration::from_secs(2));
    std::thread::scope(|scope| {
        let starting = raw(&location)
            .write(|tx| {
                // What coqui-db holds while it looks at the tables of a schema.
                tx.execute(
                    "SELECT pg_advisory_xact_lock(hashtext('coqui_db_schema'), \
                     hashtext(current_schema()))",
                    &[],
                )?;
                let starting = scope.spawn(|| options.open_sql_registry(&location).map(drop));
                std::thread::sleep(Duration::from_secs(3));
                assert!(!starting.is_finished(), "it waits");
                Ok::<_, coqui_db::Error>(starting)
            })
            .unwrap();
        starting.join().unwrap().expect("it starts then");
    });
}

/// A way to the PostgreSQL server at `location` over a link that holds each packet up for `delay`,
/// one way: the location through it.
#[cfg(feature = "postgres")]
fn over_a_slow_link(location: &str, delay: Duration) -> String {
    use std::io::{Read as _, Write as _};
    use std::net::{TcpListener, TcpStream};
    let (scheme, rest) = location.split_once("://").unwrap();
    let (authority, path) = rest.split_once('/').unwrap();
    let (user, server) = authority
        .rsplit_once('@')
        .map_or(("", authority), |(user, server)| (user, server));
    let server = server.to_owned();
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let carry = move |mut from: TcpStream, mut to: TcpStream| {
        let mut buffer = [0; 65_536];
        while let Ok(read) = from.read(&mut buffer)
            && read > 0
        {
            std::thread::sleep(delay);
            if to.write_all(&buffer[..read]).is_err() {
                break;
            }
        }
        let _ = to.shutdown(std::net::Shutdown::Both);
    };
    std::thread::spawn(move || {
        for near in listener.incoming().flatten() {
            let Ok(far) = TcpStream::connect(&server) else {
                continue;
            };
            let (from, to) = (near.try_clone().unwrap(), far.try_clone().unwrap());
            std::thread::spawn(move || carry(from, to));
            std::thread::spawn(move || carry(far, near));
        }
    });
    format!("{scheme}://{user}@127.0.0.1:{port}/{path}")
}

#[cfg(feature = "postgres")]
#[test]
fn a_process_far_from_the_database_leaves_the_rows_to_one_beside_it() {
    let Some(store) = crate::directorates::registry::suite::PostgresStore::new() else {
        eprintln!("skipped a PostgreSQL test");
        return;
    };
    let location = store.location();
    make_earlier(&location);
    let database = raw(&location);
    for n in 0..200 {
        insert_audit(&database, &entry(n));
    }
    let far = over_a_slow_link(&location, Duration::from_millis(10));
    std::thread::scope(|scope| {
        let starting =
            scope.spawn(|| SqlRegistry::open(&far).map(|registry| registry.audit_records()));
        // From there it is 200 rows of two statements of 20 ms, 8 seconds, once the start has
        // looked at the tables, some seconds more: in none of ten does it hold the clock.
        for _ in 0..100 {
            std::thread::sleep(Duration::from_millis(100));
            database
                .write(|tx| {
                    tx.query(
                        "SELECT 1 FROM ai6_clock WHERE name = 'registry' FOR UPDATE NOWAIT",
                        &[],
                    )
                })
                .expect("it holds nothing meanwhile");
        }
        assert!(!starting.is_finished(), "it waits");
        assert_unmoved(&location, 200);
        SqlRegistry::open(&location).unwrap();
        let read = starting.join().unwrap().expect("it starts once they moved");
        assert_eq!(read.unwrap().len(), 200);
    });
}

#[cfg(feature = "postgres")]
#[test]
fn a_process_far_from_the_database_moves_a_few_rows_and_all_when_told_to() {
    let Some(store) = crate::directorates::registry::suite::PostgresStore::new() else {
        eprintln!("skipped a PostgreSQL test");
        return;
    };
    let location = store.location();
    let far = over_a_slow_link(&location, Duration::from_millis(10));
    make_earlier(&location);
    insert_audit(&raw(&location), &entry(1));
    SqlRegistry::open(&far).unwrap();
    assert_eq!(
        int(&raw(&location), "SELECT count(*) FROM ai6_kept_audit"),
        1
    );

    SqlOptions::default().move_back(&location).unwrap();
    for n in 2..102 {
        insert_audit(&raw(&location), &entry(n));
    }
    SqlOptions::default().move_rows(&far).unwrap();
    assert_eq!(
        int(&raw(&location), "SELECT count(*) FROM ai6_rec_audit"),
        101
    );
}
