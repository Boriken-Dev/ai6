//! Reports in SQL, over the tables of records of [`report_rows`](super::report_rows). What a list
//! filters and orders by, what a scope holds and which closed Reports go are asked of the database.

use std::collections::BTreeSet;
use std::io;

use coqui_db::records::{Expr, Filter, Order, Query, Stored};

use super::db::{Tx, Value};
use super::report_rows::{
    CLEARANCE_TABLE, ClearanceRow, FAMILY, LINK_TABLE, LINKS, LinkRow, ReportRow, SOURCE_TABLE,
    SourceRow, TABLE, VERSION_TABLE, VERSIONS,
};
use super::rows::{bounded, count, kept, place};
use super::runs::AT_ONCE;
use super::{SqlRegistry, referrals};
use crate::directorates::registry::knowledge::{Held, check_room, index_words};
use crate::directorates::registry::limits::ReportLimits;
use crate::directorates::registry::reports::{
    KNOWN_KINDS, Report, ReportChange, ReportClearance, ReportFilter, ReportSource, ReportState,
    ReportStore, SourceRating, apply_change, check_rate, closed_before, window_start,
};
use crate::directorates::registry::store::{invalid_data, validate_registry_key};

/// The Report `stored` holds, checked against the size limit and its bounds.
pub(super) fn checked(stored: Stored<ReportRow>, limits: &ReportLimits) -> io::Result<Report> {
    let report = Report::try_from(stored.row)?;
    within(&report, limits)?;
    report
        .validate(limits)
        .map_err(|error| invalid_data(error.to_string()))?;
    Ok(report)
}

fn within(report: &Report, limits: &ReportLimits) -> io::Result<()> {
    if !bounded(report, limits.record_bytes)? {
        return Err(invalid_data("the report exceeds the size limit"));
    }
    Ok(())
}

/// The Report `id` as it is stored.
pub(super) fn report_in(tx: &mut Tx<'_>, id: &str) -> io::Result<Option<Stored<ReportRow>>> {
    Ok(tx.records()?.get(&TABLE, &[id.into()])?)
}

fn links_of(report: &Report) -> BTreeSet<(String, &str)> {
    report
        .links
        .iter()
        .map(|link| (ai6_diptel::word_of(&link.kind), link.id.as_str()))
        .collect()
}

/// Writes `report` in place of `before`, with its links and its words. The caller holds the tables.
pub(super) fn put(
    tx: &mut Tx<'_>,
    report: &Report,
    before: Option<&Report>,
    limits: &ReportLimits,
) -> io::Result<()> {
    within(report, limits)?;
    let row = ReportRow::of(report, index_words(report, limits.index_bytes))?;
    let records = tx.records()?;
    records.put(&TABLE, &row)?;
    if before.is_some_and(|before| links_of(before) == links_of(report)) {
        return Ok(());
    }
    if before.is_some() {
        records.delete_where(&LINK_TABLE, &Filter::eq("report_id", report.id.as_str()))?;
    }
    for link in &report.links {
        let row = LinkRow {
            report_id: report.id.clone(),
            kind: link.kind,
            target: link.id.clone(),
        };
        // A Report may name one thing twice.
        records.put(&LINK_TABLE, &row)?;
    }
    Ok(())
}

/// Keeps `report` as the revision before the one that replaces it.
pub(super) fn put_version(tx: &mut Tx<'_>, report: &Report) -> io::Result<()> {
    let row = ReportRow::of(report, String::new())?;
    tx.records()?.insert(&VERSION_TABLE, &row)?;
    Ok(())
}

fn source_in(tx: &mut Tx<'_>, key: &str) -> io::Result<ReportSource> {
    let found = tx.records()?.get(&SOURCE_TABLE, &[key.into()])?;
    Ok(found.map_or_else(|| ReportSource::new(key), |stored| stored.row.into()))
}

/// What `scope` holds of the known kinds now, as this transaction sees it.
pub(super) fn known_held(tx: &mut Tx<'_>, scope: &str) -> io::Result<Held> {
    let standing = ai6_diptel::word_of(&ReportState::Standing);
    let states = [standing.clone(), ai6_diptel::word_of(&ReportState::Open)];
    let asked = Query::table(&TABLE)
        .select([
            Expr::column("state"),
            Expr::count().named("reports"),
            Expr::sum(Expr::column("size")).named("bytes"),
        ])
        .filter(
            Filter::eq("scope", scope)
                .and(Filter::in_list("kind", KNOWN_KINDS.iter().copied()))
                .and(Filter::in_list("state", states)),
        )
        .group_by(&["state"]);
    let found: Vec<(String, i64, i64)> = tx.records()?.select(&asked)?;
    let mut held = Held::default();
    for (state, reports, bytes) in found {
        if state == standing {
            (held.standing, held.bytes) = (count(reports)?, count(bytes)?);
        } else {
            held.waiting = count(reports)?;
        }
    }
    Ok(held)
}

/// The tables a move kept that hold a Report, its revisions and its links, with the column of each
/// that names the Report.
const KEPT: [(&str, &str); 3] = [
    (FAMILY.kept, "id"),
    (VERSIONS.kept, "id"),
    (LINKS.kept, "report_id"),
];

impl SqlRegistry {
    /// Removes the closed Reports last changed before `before`, with their revisions, their links,
    /// what a charge said of their questions and their copies in the tables the move kept.
    fn remove_closed_reports(&self, tx: &mut Tx<'_>, before: f64) -> io::Result<()> {
        let closed = Filter::eq("state", ai6_diptel::word_of(&ReportState::Closed))
            .and(Filter::lt("updated", place(before)));
        let of_closed = || Query::table(&TABLE).filter(closed.clone());
        let records = tx.records()?;
        records.delete_where(&VERSION_TABLE, &Filter::in_query("id", of_closed()))?;
        records.delete_where(&LINK_TABLE, &Filter::in_query("report_id", of_closed()))?;
        records.delete_where(&referrals::TABLE, &Filter::in_query("report", of_closed()))?;
        let opened = Filter::in_query("report", of_closed());
        records.delete_where(&referrals::OPENING_TABLE, &opened)?;
        let removed = records.delete_where(&TABLE, &closed)?;
        if removed > 0 && self.db.keeps(FAMILY.kept) {
            for (table, id) in KEPT {
                tx.execute(
                    &format!(
                        "DELETE FROM {table} WHERE NOT EXISTS (SELECT 1 FROM ai6_rec_reports r \
                         WHERE r.id = {table}.{id})"
                    ),
                    &[],
                )?;
            }
        }
        Ok(())
    }

    /// Removes the Report `id`, with its revisions, its links, what a charge said of its questions
    /// and its copies in the tables the move kept.
    pub(super) fn remove_report(&self, tx: &mut Tx<'_>, id: &str) -> io::Result<()> {
        let records = tx.records()?;
        records.delete_where(&VERSION_TABLE, &Filter::eq("id", id))?;
        records.delete_where(&LINK_TABLE, &Filter::eq("report_id", id))?;
        records.delete_where(&referrals::TABLE, &Filter::eq("report", id))?;
        records.delete(&referrals::OPENING_TABLE, &[id.into()])?;
        records.delete(&TABLE, &[id.into()])?;
        if self.db.keeps(FAMILY.kept) {
            for (table, column) in KEPT {
                tx.execute(
                    &format!("DELETE FROM {table} WHERE {column} = $1"),
                    &[id.into()],
                )?;
            }
        }
        Ok(())
    }

    /// Removes the revisions of the Report `id` but its newest `most`, with their copies in the
    /// table the move kept.
    pub(super) fn remove_versions_past(
        &self,
        tx: &mut Tx<'_>,
        id: &str,
        most: u64,
    ) -> io::Result<()> {
        let past = Query::table(&VERSION_TABLE)
            .columns(&["revision"])
            .filter(Filter::eq("id", id))
            .order(Order::desc("revision"))
            .offset(most)
            .limit(1);
        let past: Vec<(i64,)> = tx.records()?.select(&past)?;
        let Some((newest,)) = past.first() else {
            return Ok(());
        };
        let gone = Filter::eq("id", id).and(Filter::le("revision", *newest));
        tx.records()?.delete_where(&VERSION_TABLE, &gone)?;
        if self.db.keeps(VERSIONS.kept) {
            tx.execute(
                "DELETE FROM ai6_kept_report_versions WHERE id = $1 AND report_revision <= $2",
                &[id.into(), (*newest).into()],
            )?;
        }
        Ok(())
    }

    /// Files `report`. A historical filing is a recovery of past work, not an Agent filing now:
    /// it skips the rate window and prunes nothing, and the count and size bounds still apply.
    fn insert_report(&self, report: &Report, historical: bool) -> io::Result<()> {
        let limits = self.current_limits();
        let limits = &limits.reports;
        report.validate(limits)?;
        within(report, limits)?;
        let scope = report.scope.to_string();
        self.db.write_records(|tx| {
            let records = tx.records()?;
            records.hold(&[
                &*TABLE,
                &*VERSION_TABLE,
                &*LINK_TABLE,
                &*referrals::TABLE,
                &*referrals::OPENING_TABLE,
            ])?;
            if records.get(&TABLE, &[report.id.as_str().into()])?.is_some() {
                return Err(io::Error::new(
                    io::ErrorKind::AlreadyExists,
                    "a report with this ID exists",
                ));
            }
            if !historical {
                let since = place(window_start(limits, report.created));
                let filed = Query::table(&TABLE).columns(&["filer_run"]).filter(
                    Filter::eq("scope", scope.as_str())
                        .and(Filter::ge("created", since))
                        .and(Filter::not_null("filer_run")),
                );
                let recent: Vec<(Option<String>,)> = records.select(&filed)?;
                let recent: Vec<String> = recent.into_iter().filter_map(|(run,)| run).collect();
                check_rate(limits, report, &recent)?;
                if let Some(before) = closed_before(limits, report.created) {
                    self.remove_closed_reports(tx, before)?;
                }
            }
            let held = tx.records()?.count(&TABLE, &Filter::all())?;
            if !limits.reports.allows(held + 1) {
                return Err(invalid_data("too many reports"));
            }
            let held = known_held(tx, &scope)?;
            check_room(limits, report, held, None)?;
            put(tx, report, None, limits)
        })
    }
}

/// The SQL that answers the ids of the Reports `filter` names, in the order a charge reads them,
/// with its parameters. The order is by the deployment's own list of priorities and by the rating in
/// another table, which a query of records has no words for; this reads and writes nothing.
fn ordered(filter: &ReportFilter, limits: &ReportLimits) -> (String, Vec<Value>) {
    let mut clauses: Vec<String> = Vec::new();
    let mut params: Vec<Value> = Vec::new();
    let mut bind = |clause: &str, value: Value| {
        params.push(value);
        clauses.push(clause.replace('?', &format!("${}", params.len())));
    };
    if let Some(scope) = &filter.scope {
        bind("r.scope = ?", scope.to_string().into());
    }
    if let Some(state) = filter.state {
        bind("r.state = ?", ai6_diptel::word_of(&state).into());
    }
    if let Some(kind) = &filter.kind {
        bind("r.kind = ?", kind.as_str().into());
    }
    if let Some(source) = &filter.source {
        bind("r.source_key = ?", source.as_str().into());
    }
    if let Some(mission) = &filter.mission {
        bind(
            "r.id IN (SELECT report_id FROM ai6_rec_report_links \
             WHERE kind = 'mission' AND target = ?)",
            mission.as_str().into(),
        );
    }
    let filtered = if clauses.is_empty() {
        String::new()
    } else {
        format!("WHERE {} ", clauses.join(" AND "))
    };
    // The deployment's priorities, most urgent first; one not in the list, or none, last.
    let mut arms = String::new();
    for (rank, priority) in filter.priorities.iter().enumerate() {
        params.push(priority.as_str().into());
        arms.push_str(&format!("WHEN ${} THEN {rank} ", params.len()));
    }
    let priority = if arms.is_empty() {
        String::new()
    } else {
        format!(
            "CASE r.priority {arms}ELSE {} END, ",
            filter.priorities.len()
        )
    };
    params.push(kept(filter.page(limits) as u64).into());
    params.push(kept(filter.skip as u64).into());
    let sql = format!(
        "SELECT r.id FROM ai6_rec_reports r \
         LEFT JOIN ai6_rec_report_sources s ON s.key = r.source_key \
         {filtered}ORDER BY {priority}COALESCE(r.deadline, {none}), \
         COALESCE(r.deadline_nsec, 0), COALESCE(r.credibility, 7), \
         COALESCE(s.reliability, 'F'), r.created, r.created_nsec, r.id LIMIT ${} OFFSET ${}",
        params.len() - 1,
        params.len(),
        none = i64::MAX,
    );
    (sql, params)
}

impl ReportStore for SqlRegistry {
    fn file_report(&self, report: &Report) -> io::Result<()> {
        self.insert_report(report, false)
    }

    fn file_historical_report(&self, report: &Report) -> io::Result<()> {
        self.insert_report(report, true)
    }

    fn report(&self, id: &str) -> io::Result<Option<Report>> {
        validate_registry_key(id)?;
        self.read_lone(|tx| report_in(tx, id))?
            .map(|stored| stored.row.try_into())
            .transpose()
    }

    fn reports(&self, filter: &ReportFilter) -> io::Result<Vec<Report>> {
        let limits = self.current_limits();
        let limits = &limits.reports;
        let (sql, params) = ordered(filter, limits);
        let mut found = self.read(|tx| -> io::Result<_> {
            let ids = tx
                .query(&sql, &params)?
                .iter()
                .map(|row| row.text(0))
                .collect::<io::Result<Vec<String>>>()?;
            let mut found = Vec::with_capacity(ids.len());
            for some in ids.chunks(AT_ONCE) {
                let of = Filter::in_list("id", some.iter().map(String::as_str));
                let rows = tx
                    .records()?
                    .find(&TABLE, &of, &Order::by_key(), usize::MAX)?;
                for stored in rows {
                    found.push((ids.iter().position(|id| *id == stored.row.id), stored));
                }
            }
            Ok(found)
        })?;
        found.sort_by_key(|(place, _)| *place);
        Ok(found
            .into_iter()
            .filter_map(|(_, stored)| checked(stored, limits).ok())
            .collect())
    }

    fn change_report(&self, id: &str, change: ReportChange<'_>) -> io::Result<Report> {
        self.change_report_rated(id, change, &mut |_, _| false)
    }

    fn change_report_rated(
        &self,
        id: &str,
        change: ReportChange<'_>,
        rating: SourceRating<'_>,
    ) -> io::Result<Report> {
        validate_registry_key(id)?;
        let limits = self.current_limits();
        let limits = &limits.reports;
        self.db.write_records(|tx| {
            tx.records()?
                .hold(&[&*TABLE, &*LINK_TABLE, &*SOURCE_TABLE])?;
            let stored = report_in(tx, id)?
                .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "no such report"))?;
            let stored = checked(stored, limits)?;
            let changed = apply_change(limits, &stored, change)?;
            if stored.state != ReportState::Standing && changed.state == ReportState::Standing {
                let held = known_held(tx, &stored.scope.to_string())?;
                check_room(limits, &changed, held, None)?;
            }
            let mut source = source_in(tx, &changed.filer.source_key())?;
            let rated = rating(&changed, &mut source);
            if rated {
                source.validate(limits)?;
            }
            put(tx, &changed, Some(&stored), limits)?;
            if rated {
                let row = SourceRow::of(&source)?;
                tx.records()?.put(&SOURCE_TABLE, &row)?;
            }
            Ok(changed)
        })
    }

    fn report_source(&self, key: &str) -> io::Result<ReportSource> {
        ReportSource::new(key).validate(&self.current_limits().reports)?;
        self.read_lone(|tx| source_in(tx, key))
    }

    fn put_report_source(&self, source: &ReportSource) -> io::Result<()> {
        source.validate(&self.current_limits().reports)?;
        let row = SourceRow::of(source)?;
        self.db.write_records(|tx| {
            let records = tx.records()?;
            records.hold(&[&*SOURCE_TABLE])?;
            records.put(&SOURCE_TABLE, &row)?;
            Ok(())
        })
    }

    fn report_clearances(&self) -> io::Result<Vec<ReportClearance>> {
        let limits = self.current_limits();
        let rows = self.read_lone(|tx| -> io::Result<_> {
            let every = Query::table(&CLEARANCE_TABLE);
            Ok(tx.records()?.rows(&CLEARANCE_TABLE, &every)?)
        })?;
        Ok(rows
            .into_iter()
            .map(|stored| ReportClearance::from(stored.row))
            .filter(|clearance| clearance.validate(&limits.reports).is_ok())
            .collect())
    }

    fn put_report_clearance(&self, clearance: &ReportClearance) -> io::Result<()> {
        clearance.validate(&self.current_limits().reports)?;
        let row = ClearanceRow::of(clearance)?;
        self.db.write_records(|tx| {
            let records = tx.records()?;
            records.hold(&[&*CLEARANCE_TABLE])?;
            records.put(&CLEARANCE_TABLE, &row)?;
            Ok(())
        })
    }

    fn revoke_report_clearance(&self, subject: &str) -> io::Result<bool> {
        self.db.write_records(|tx| {
            let records = tx.records()?;
            records.hold(&[&*CLEARANCE_TABLE])?;
            Ok(records.delete(&CLEARANCE_TABLE, &[subject.into()])?)
        })
    }
}

#[cfg(test)]
impl SqlRegistry {
    /// Stores `report` as if it had long been there; `_raw_json` is how a store of files keeps it.
    pub(crate) fn drop_report(&self, report: &Report, _raw_json: &str) {
        let limits = self.current_limits();
        self.db
            .write_records(|tx| {
                tx.records()?.hold(&[&*TABLE, &*LINK_TABLE])?;
                put(tx, report, None, &limits.reports)
            })
            .expect("write a report row");
    }

    /// The Report `id` in the form a store of files keeps it.
    pub(crate) fn raw_report(
        &self,
        id: &str,
        _scope: &crate::directorates::registry::reports::ReportScope,
    ) -> Option<String> {
        let found = self
            .read_lone(|tx| report_in(tx, id))
            .expect("read a report row")?;
        let report = Report::try_from(found.row).expect("a report");
        Some(super::to_json(&report).expect("its text"))
    }
}
