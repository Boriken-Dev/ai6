//! Knowledge in SQL: the revisions of a Report beside its row, and search through the text index of
//! the Reports' words.
//!
//! The index only narrows what a search looks at: nothing here ranks or counts, since a database's
//! statistics would rest on Reports the asker may not read. A Report with no words indexed (one
//! stored before the index existed) is always a candidate.

use std::io;

use coqui_db::records::{Filter, Order, Query, Words};

use super::report_rows::{LINK_TABLE, TABLE, VERSION_TABLE};
use super::reports::{checked, known_held, put, put_version, report_in};
use super::{SqlRegistry, referrals};
use crate::directorates::registry::knowledge::{
    KnowledgeStore, ReportQuery, ReportWriteError, check_room, replacing, unforgettable,
};
use crate::directorates::registry::reports::{Report, ReportScope};
use crate::directorates::registry::store::validate_registry_key;

impl KnowledgeStore for SqlRegistry {
    fn write_report(&self, next: &Report, base: u64) -> Result<Report, ReportWriteError> {
        let limits = self.current_limits();
        let limits = &limits.reports;
        next.validate(limits)?;
        self.db.write_records(|tx| {
            tx.records()?
                .hold(&[&*TABLE, &*VERSION_TABLE, &*LINK_TABLE])
                .map_err(io::Error::from)?;
            let current = report_in(tx, &next.id)?.ok_or(ReportWriteError::Missing)?;
            let current = checked(current, limits)?;
            let stored = replacing(limits, next, &current, base)?;
            let held = known_held(tx, &stored.scope.to_string())?;
            check_room(limits, &stored, held, Some(current.size()))?;
            if limits.versions.allows(1u64) {
                put_version(tx, &current)?;
            }
            if let Some(most) = limits.versions.get() {
                self.remove_versions_past(tx, &current.id, most)?;
            }
            put(tx, &stored, Some(&current), limits)?;
            Ok(stored)
        })
    }

    fn report_versions(&self, id: &str) -> io::Result<Vec<Report>> {
        if validate_registry_key(id).is_err() {
            return Ok(Vec::new());
        }
        let newest = Order::desc("revision");
        let rows = self.read_lone(|tx| -> io::Result<_> {
            let of_report = Filter::eq("id", id);
            Ok(tx
                .records()?
                .find(&VERSION_TABLE, &of_report, &newest, usize::MAX)?)
        })?;
        Ok(rows
            .into_iter()
            .filter_map(|stored| Report::try_from(stored.row).ok())
            .collect())
    }

    fn forget_report(&self, id: &str, base: Option<u64>) -> Result<Report, ReportWriteError> {
        if validate_registry_key(id).is_err() {
            return Err(ReportWriteError::Missing);
        }
        let limits = self.current_limits();
        self.db.write_records(|tx| {
            tx.records()?
                .hold(&[
                    &*TABLE,
                    &*VERSION_TABLE,
                    &*LINK_TABLE,
                    &*referrals::TABLE,
                    &*referrals::OPENING_TABLE,
                ])
                .map_err(io::Error::from)?;
            let found = report_in(tx, id)?.ok_or(ReportWriteError::Missing)?;
            let report = checked(found, &limits.reports)?;
            if let Some(refusal) = unforgettable(&report) {
                return Err(refusal);
            }
            if base.is_some_and(|base| base != report.revision) {
                return Err(ReportWriteError::Changed {
                    revision: report.revision,
                });
            }
            self.remove_report(tx, id)?;
            Ok(report)
        })
    }

    fn report_scopes(&self) -> io::Result<Vec<ReportScope>> {
        let scopes = Query::table(&TABLE).columns(&["scope"]).distinct();
        let found: Vec<(String,)> =
            self.read_lone(|tx| -> io::Result<_> { Ok(tx.records()?.select(&scopes)?) })?;
        Ok(found
            .into_iter()
            .filter_map(|(scope,)| scope.parse().ok())
            .collect())
    }

    fn report_candidates(
        &self,
        scopes: &[ReportScope],
        query: &ReportQuery,
    ) -> io::Result<Vec<Report>> {
        if scopes.is_empty() {
            return Ok(Vec::new());
        }
        let limits = self.current_limits();
        let mut candidates = Filter::in_list("scope", scopes.iter().map(ToString::to_string));
        if let Some(kind) = &query.kind {
            candidates = candidates.and(Filter::eq("kind", kind.as_str()));
        }
        if !query.terms.is_empty() {
            let any = Words::any(&query.terms).map_err(io::Error::from)?;
            candidates = candidates.and(Filter::matches("words", any).or(Filter::eq("words", "")));
        }
        let rows = self.read_lone(|tx| -> io::Result<_> {
            Ok(tx
                .records()?
                .find(&TABLE, &candidates, &Order::by_key(), usize::MAX)?)
        })?;
        Ok(rows
            .into_iter()
            .filter_map(|stored| checked(stored, &limits.reports).ok())
            .collect())
    }
}
