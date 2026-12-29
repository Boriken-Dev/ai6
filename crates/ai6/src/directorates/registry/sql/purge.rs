//! Deleting a settled Mission or Run in SQL: every row kept by it, in one transaction.

use std::io;

use super::brief_rows::{self, brief_in};
use super::mission_book::{self, bury, tombstoned};
use super::runs::{mission_records, run_in};
use super::{SqlRegistry, approvals, contexts, final_reports, ledgers, mission_waits, runs, usage};
use crate::directorates::registry::purge::{
    PurgeError, PurgeStore, Removed, brief_revision, check_mission, check_run, kinds, run_revision,
};
use crate::directorates::registry::store::validate_registry_key;

impl PurgeStore for SqlRegistry {
    fn mission_deleted(&self, mission_id: &str) -> io::Result<bool> {
        validate_registry_key(mission_id)?;
        self.read_lone(|tx| tombstoned(tx, mission_id))
    }

    fn delete_mission(
        &self,
        mission_id: &str,
        expected_revision: Option<u64>,
    ) -> Result<Removed, PurgeError> {
        validate_registry_key(mission_id)?;
        self.write(|tx, _| {
            tx.records()?
                .hold(&[
                    &*runs::TABLE,
                    &*approvals::TABLE,
                    &*final_reports::TABLE,
                    &*contexts::TABLE,
                    &*ledgers::TABLE,
                    &*ledgers::LINE_TABLE,
                    &*brief_rows::TABLE,
                    &*brief_rows::TRANSCRIPTS,
                    &*mission_book::TOMBSTONES,
                    &*mission_waits::TABLE,
                ])
                .map_err(io::Error::from)?;
            let row = brief_in(tx, mission_id)?.ok_or(PurgeError::NotFound)?;
            let filed = row.filed(row.brief())?;
            let runs = mission_records(tx, mission_id)?;
            let revision = brief_revision(&filed.state, filed.runs, filed.outcome.as_ref());
            check_mission(&filed.state, revision, expected_revision, &runs)?;

            let mut removed = Removed::new(
                filed.brief.operation.as_deref(),
                filed.brief.handle.as_deref(),
            );
            let run_ids: Vec<String> = runs.iter().map(|run| run.id.clone()).collect();
            for run in &run_ids {
                removed.add(kinds::CONTEXTS, self.remove_context(tx, run)?);
            }
            removed.add(
                kinds::FINAL_REPORTS,
                self.remove_mission_final_reports(tx, mission_id)?,
            );
            removed.add(kinds::RUNS, self.remove_mission_runs(tx, mission_id)?);
            removed.add(
                kinds::APPROVALS,
                self.remove_mission_approvals(tx, mission_id)?,
            );
            removed.add(
                kinds::MISSION_WAITS,
                self.remove_mission_waits(tx, mission_id)?,
            );
            let (ledgers, lines) = self.remove_ledger(tx, mission_id)?;
            removed.add(kinds::LEDGER_LINES, lines);
            removed.add(kinds::LEDGERS, ledgers);
            for (kind, sql) in [
                (
                    kinds::REVIEWS,
                    "DELETE FROM ai6_mission_reviews WHERE mission_id = $1",
                ),
                (
                    kinds::ISSUE_LINKS,
                    "DELETE FROM ai6_mission_issues WHERE mission_id = $1",
                ),
                (
                    kinds::ISSUE_QUESTIONS,
                    "DELETE FROM ai6_issue_questions WHERE mission_id = $1",
                ),
                (
                    kinds::ISSUE_REPLIES,
                    "DELETE FROM ai6_issue_replies WHERE mission_id = $1",
                ),
                (
                    kinds::ISSUE_PROPOSALS,
                    "DELETE FROM ai6_issue_proposals WHERE mission_id = $1",
                ),
            ] {
                removed.add(kind, tx.execute(sql, &[mission_id.into()])?);
            }
            removed.add(kinds::LEASES, row.lease.is_some().into());
            removed.add(kinds::BRIEFS, self.remove_brief(tx, mission_id)?);
            let (operation, handle) = (&filed.brief.operation, &filed.brief.handle);
            removed.add(
                kinds::TOMBSTONES,
                bury(tx, mission_id, operation.as_deref(), handle.as_deref())?,
            );
            Ok(removed)
        })
    }

    fn delete_run(
        &self,
        run_id: &str,
        expected_revision: Option<u64>,
    ) -> Result<Removed, PurgeError> {
        validate_registry_key(run_id)?;
        self.write(|tx, _| {
            tx.records()?
                .hold(&[
                    &*runs::TABLE,
                    &*final_reports::TABLE,
                    &*usage::TABLE,
                    &*contexts::TABLE,
                ])
                .map_err(io::Error::from)?;
            let record = run_in(tx, run_id)?.ok_or(PurgeError::NotFound)?;
            check_run(&record, run_revision(&record)?, expected_revision)?;
            let mut removed = Removed::new(record.operation.as_deref(), record.handle.as_deref());
            let operation = record.operation.as_deref().unwrap_or("");
            if self.remove_run_usage(tx, operation, &record.mission_id, run_id)? {
                removed.add(kinds::USAGE, 1);
            }
            removed.add(kinds::CONTEXTS, self.remove_context(tx, run_id)?);
            removed.add(kinds::FINAL_REPORTS, self.remove_final_report(tx, run_id)?);
            removed.add(kinds::RUNS, self.remove_run(tx, run_id)?);
            Ok(removed)
        })
    }
}
