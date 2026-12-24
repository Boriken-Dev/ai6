//! Station logbooks in a table of records: one row for each report, in the order they were filed.

use std::io;
use std::sync::LazyLock;

use coqui_db::records::{Filter, Order, Query, Table};
use guatiao::Timestamp;

use super::db::Row;
use super::moves::Family;
use super::{SqlRegistry, from_json, to_json};
use crate::directorates::registry::logbook::{LogbookStore, StationFinding, StationReport};
use crate::directorates::registry::store::{invalid_data, validate_station_id};

/// A [`StationReport`] as the database keeps it; its key, which the database assigns, orders a
/// logbook.
#[derive(Debug, Clone, PartialEq, guatiao::ToValue, guatiao::FromValue, guatiao::Schema)]
pub(super) struct ReportRow {
    station: String,
    at: Timestamp,
    summary: String,
    findings: Vec<StationFinding>,
    mission: Option<String>,
    agent: Option<String>,
}

pub(super) static TABLE: LazyLock<Table<ReportRow>> = LazyLock::new(|| {
    Table::new::<ReportRow>(FAMILY.records)
        .assigned_key("id")
        .native_timestamp("at")
        .index(&["station", "id"])
});

pub(super) const FAMILY: Family = Family {
    old: "ai6_logbooks",
    kept: "ai6_kept_logbooks",
    key: &["station"],
    columns: &["reports"],
    records: "ai6_rec_logbook",
    table: || &*TABLE,
    beside: &[],
    check: |row| old_rows(row).map(|_| ()),
    take_in: |tx, row| {
        let reports = old_rows(row)?;
        for report in &reports {
            tx.records()?.insert_assigned(&TABLE, report)?;
        }
        Ok(reports.len() as u64)
    },
    give_back: |tx, revision| {
        tx.execute("DELETE FROM ai6_kept_logbooks", &[])?;
        let stations: Vec<(String,)> = tx
            .records()?
            .select(&Query::table(&TABLE).columns(&["station"]).distinct())?;
        for (station,) in stations {
            let reports = to_json(&reports_of(tx.records()?, &station)?)?;
            tx.execute(
                "INSERT INTO ai6_kept_logbooks (station, reports, revision) VALUES ($1, $2, $3)",
                &[station.into(), reports.into(), revision.into()],
            )?;
        }
        Ok(())
    },
};

/// The reports an earlier build kept as one text for each Station, oldest first.
fn old_rows(row: &Row) -> io::Result<Vec<ReportRow>> {
    let station = row.text(0)?;
    let reports: Vec<StationReport> = from_json(&row.text(1)?, "Station logbook")?;
    if reports.iter().any(|report| report.station != station) {
        return Err(invalid_data("a report names another Station than its row"));
    }
    reports.iter().map(ReportRow::of).collect()
}

impl ReportRow {
    fn of(report: &StationReport) -> io::Result<Self> {
        Ok(Self {
            station: report.station.clone(),
            at: Timestamp::from_unix(report.at, 0)
                .map_err(|_| invalid_data("a report's time is outside the years 0000 to 9999"))?,
            summary: report.summary.clone(),
            findings: report.findings.clone(),
            mission: report.mission.clone(),
            agent: report.agent.clone(),
        })
    }
}

impl From<ReportRow> for StationReport {
    fn from(row: ReportRow) -> Self {
        let mut report =
            Self::new(row.station, row.summary, row.at.seconds()).findings(row.findings);
        report.mission = row.mission;
        report.agent = row.agent;
        report
    }
}

/// `station`'s reports, oldest first.
fn reports_of(
    records: &mut coqui_db::records::RecordTx<'_>,
    station: &str,
) -> io::Result<Vec<StationReport>> {
    let found = records.find(
        &TABLE,
        &Filter::eq("station", station),
        &Order::by_key(),
        usize::MAX,
    )?;
    Ok(found.into_iter().map(|stored| stored.row.into()).collect())
}

impl LogbookStore for SqlRegistry {
    fn file_station_report(&self, report: &StationReport) -> io::Result<()> {
        let limits = &self.current_limits().logbook;
        report.validate(limits)?;
        let row = ReportRow::of(report)?;
        self.db.write_records(|tx| {
            let records = tx.records()?;
            records.hold(&[&*TABLE])?;
            records.insert_assigned(&TABLE, &row)?;
            if let Some(kept) = limits.entries.get() {
                let own = Filter::eq("station", report.station.as_str());
                let past = Query::table(&TABLE)
                    .filter(own.clone())
                    .order(Order::desc("id"))
                    .offset(kept);
                records.delete_where(&TABLE, &own.and(Filter::in_query("id", past)))?;
            }
            // The logbook moves on, and a report it drops must not live on in what the move kept;
            // a move back writes the kept table from the records.
            if self.db.keeps(FAMILY.kept) {
                tx.execute(
                    "DELETE FROM ai6_kept_logbooks WHERE station = $1",
                    &[report.station.as_str().into()],
                )?;
            }
            Ok(())
        })
    }

    fn logbook(&self, station: &str) -> io::Result<Vec<StationReport>> {
        validate_station_id(station)?;
        self.read_lone(|tx| reports_of(tx.records()?, station))
    }
}
