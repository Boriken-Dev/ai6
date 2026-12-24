//! The Runs' final reports in a table of records: an Agent's last message, apart from its Run so
//! that a read of the Runs stays small.

use std::io;
use std::sync::LazyLock;

use coqui_db::records::{Filter, Table};
use guatiao::Timestamp;

use super::db::{Row, Tx};
use super::moves::{Family, GiveBack};
use super::rows::{instant, seconds, unread};
use super::{SqlRegistry, runs, to_json};
use crate::directorates::registry::runs::{FinalReport, RunError, check_taken_by};
use crate::directorates::registry::store::invalid_data;

/// A [`FinalReport`] as the database keeps it.
#[derive(Debug, Clone, PartialEq, guatiao::ToValue, guatiao::FromValue, guatiao::Schema)]
pub(super) struct FinalReportRow {
    run_id: String,
    mission_id: String,
    text: String,
    at: Timestamp,
}

pub(super) static TABLE: LazyLock<Table<FinalReportRow>> = LazyLock::new(|| {
    Table::new::<FinalReportRow>(FAMILY.records)
        .key(&["run_id"])
        .native_timestamp("at")
        .index(&["mission_id"])
});

pub(super) const FAMILY: Family = Family {
    old: "ai6_final_reports",
    kept: "ai6_kept_final_reports",
    key: &["run_id"],
    columns: &["mission_id", "record"],
    records: "ai6_rec_final_reports",
    table: || &*TABLE,
    beside: &[],
    check: |row| old_row(row).map(|_| ()),
    take_in: |tx, row| {
        let row = old_row(row)?;
        tx.records()?.insert(&TABLE, &row)?;
        Ok(1)
    },
    give_back: |tx, revision| {
        GiveBack {
            table: &TABLE,
            kept: ("ai6_kept_final_reports", &["run_id"], "record"),
            same: |text, row| {
                old_report(text)
                    .and_then(|report| FinalReportRow::of(&report))
                    .is_ok_and(|kept| kept == *row)
            },
            write: &|tx, row| {
                let report = FinalReport::from(row.clone());
                tx.execute(
                    "INSERT INTO ai6_kept_final_reports (run_id, mission_id, record, revision) \
                     VALUES ($1, $2, $3, $4) ON CONFLICT (run_id) \
                     DO UPDATE SET mission_id = excluded.mission_id, record = excluded.record, \
                     revision = excluded.revision",
                    &[
                        report.run_id.as_str().into(),
                        report.mission_id.as_str().into(),
                        to_json(&report)?.into(),
                        revision.into(),
                    ],
                )
                .map(|_| ())
            },
        }
        .run(tx)
    },
};

fn old_report(text: &str) -> io::Result<FinalReport> {
    serde_json::from_str(text).map_err(|error| unread("a final report", &error))
}

fn old_row(row: &Row) -> io::Result<FinalReportRow> {
    let report = old_report(&row.text(2)?)?;
    if report.run_id != row.text(0)? || report.mission_id != row.text(1)? {
        return Err(invalid_data(
            "the report has another Run or Mission than its row",
        ));
    }
    FinalReportRow::of(&report)
}

impl FinalReportRow {
    fn of(report: &FinalReport) -> io::Result<Self> {
        Ok(Self {
            run_id: report.run_id.clone(),
            mission_id: report.mission_id.clone(),
            text: report.text.clone(),
            at: instant(report.at)?,
        })
    }
}

impl From<FinalReportRow> for FinalReport {
    fn from(row: FinalReportRow) -> Self {
        Self {
            run_id: row.run_id,
            mission_id: row.mission_id,
            text: row.text,
            at: seconds(row.at),
        }
    }
}

impl SqlRegistry {
    /// Keeps `report` in place of the one its Run has, when `station` was the last to take the Run,
    /// with `fence`. The Runs are held too, so nobody takes it meanwhile.
    pub(super) fn put_final_report(
        &self,
        report: &FinalReport,
        station: &str,
        fence: u64,
    ) -> Result<(), RunError> {
        let row = FinalReportRow::of(report)?;
        self.db.write_records(|tx| {
            tx.records()?
                .hold(&[&*runs::TABLE, &*TABLE])
                .map_err(io::Error::from)?;
            let run = runs::run_in(tx, &report.run_id)?;
            check_taken_by(run.as_ref(), station, fence)?;
            tx.records()?.put(&TABLE, &row).map_err(io::Error::from)?;
            Ok(())
        })
    }

    /// The report of the Run `run`.
    pub(super) fn find_final_report(&self, run: &str) -> io::Result<Option<FinalReport>> {
        let found = self
            .read_lone(|tx| -> io::Result<_> { Ok(tx.records()?.get(&TABLE, &[run.into()])?) })?;
        Ok(found.map(|stored| stored.row.into()))
    }

    /// Removes the reports of the Runs of `mission`, with their copies in the table the move kept,
    /// and answers how many there were. The caller holds the table.
    pub(super) fn remove_mission_final_reports(
        &self,
        tx: &mut Tx<'_>,
        mission: &str,
    ) -> io::Result<u64> {
        if self.db.keeps(FAMILY.kept) {
            tx.execute(
                "DELETE FROM ai6_kept_final_reports WHERE mission_id = $1",
                &[mission.into()],
            )?;
        }
        Ok(tx
            .records()?
            .delete_where(&TABLE, &Filter::eq("mission_id", mission))?)
    }

    /// As [`remove_mission_final_reports`](Self::remove_mission_final_reports), for the one Run
    /// `run`.
    pub(super) fn remove_final_report(&self, tx: &mut Tx<'_>, run: &str) -> io::Result<u64> {
        if self.db.keeps(FAMILY.kept) {
            tx.execute(
                "DELETE FROM ai6_kept_final_reports WHERE run_id = $1",
                &[run.into()],
            )?;
        }
        Ok(tx.records()?.delete(&TABLE, &[run.into()])?.into())
    }
}
