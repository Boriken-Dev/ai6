//! The logbooks' move and their table.

use coqui_db::Value;

use super::moves_tests::{
    columns, has_table, insert, int, is_instant, make_earlier, plan_of, raw, text,
};
use super::tests::on_each_database;
use super::{SqlOptions, SqlRegistry};
use crate::directorates::registry::backend::*;
use crate::directorates::registry::logbook::{
    Severity, StationFinding, StationFindingKind, StationReport,
};

fn report(station: &str, at: i64) -> StationReport {
    StationReport::new(station, format!("round at {at}"), at)
        .findings([StationFinding::new(
            StationFindingKind::Disk,
            Severity::Warning,
            "40 GB free",
        )])
        .filed_by(format!("round-{at}"), "M")
}

fn fill_earlier(location: &str) {
    for station in ["s-1", "s/2"] {
        let reports: Vec<StationReport> = (0..3).map(|at| report(station, at)).collect();
        insert(
            &raw(location),
            "INSERT INTO ai6_logbooks (station, reports, revision) VALUES ($1, $2, 1)",
            &[
                station.into(),
                serde_json::to_string(&reports).unwrap().into(),
            ],
        );
    }
}

#[test]
fn a_logbook_kept_as_one_text_moves_to_a_row_for_each_report_and_back() {
    on_each_database(|location| {
        make_earlier(location);
        fill_earlier(location);
        let registry = SqlRegistry::open(location).unwrap();
        for station in ["s-1", "s/2"] {
            assert_eq!(
                registry.logbook(station).unwrap(),
                (0..3).map(|at| report(station, at)).collect::<Vec<_>>()
            );
        }
        let database = raw(location);
        assert!(!has_table(&database, "ai6_logbooks"));
        assert_eq!(int(&database, "SELECT count(*) FROM ai6_rec_logbook"), 6);

        // A report the logbook drops is in no kept copy of it either.
        registry.file_station_report(&report("s-1", 50)).unwrap();
        assert_eq!(int(&database, "SELECT count(*) FROM ai6_kept_logbooks"), 1);
        drop(registry);

        SqlOptions::default().move_back(location).unwrap();
        let kept = text(
            location,
            "SELECT reports FROM ai6_logbooks WHERE station = 's-1'",
        );
        let kept: Vec<StationReport> = serde_json::from_str(&kept).unwrap();
        assert_eq!(kept.len(), 4);
        assert_eq!(kept.last(), Some(&report("s-1", 50)));
        let again = SqlRegistry::open(location).unwrap();
        assert_eq!(again.logbook("s-1").unwrap(), kept);
    });
}

#[test]
fn a_report_has_a_column_for_each_field() {
    on_each_database(|location| {
        SqlRegistry::open(location).unwrap();
        let database = raw(location);
        assert_eq!(
            columns(&database, "ai6_rec_logbook"),
            [
                "agent", "at", "findings", "id", "mission", "station", "summary"
            ]
        );
        assert!(is_instant(&database, "ai6_rec_logbook", "at"));
    });
}

#[cfg(feature = "sqlite")]
#[test]
fn a_logbook_is_read_by_its_station() {
    let store = crate::directorates::registry::suite::SqliteStore::new();
    let location = store.location();
    SqlRegistry::open(&location).unwrap();
    let plan = plan_of(
        &location,
        "SELECT id FROM ai6_rec_logbook WHERE station = ?1 ORDER BY id",
        &[Value::from("s")],
    );
    assert!(
        plan.contains("SEARCH") && plan.contains("(station=?)"),
        "{plan}"
    );
}
