//! The audit log in a table of records: one column a field, read by index newest first.

use std::io;
use std::sync::LazyLock;

use coqui_db::records::{Filter, Order, Query, Table};
use guatiao::Timestamp;

use super::db::{Row, Tx, Value};
use super::moves::{Family, GiveBack};
use super::rows::{bounded, instant, moment, seconds};
use super::{SqlRegistry, to_json};
use crate::directorates::registry::store::{
    AuditCursor, AuditPage, AuditQuery, AuditRecord, AuditStore, invalid_data, validate_audit_limit,
};

/// An [`AuditRecord`] as the database keeps it.
#[derive(Debug, Clone, PartialEq, guatiao::ToValue, guatiao::FromValue, guatiao::Schema)]
pub(super) struct AuditRow {
    id: String,
    actor: String,
    action: String,
    operation: String,
    resource: Option<String>,
    target: String,
    at: Timestamp,
}

/// Newest first is [`newest`]; an Operation's page reads the entries it authorized and those
/// whose resource names it, each by its own index.
pub(super) static TABLE: LazyLock<Table<AuditRow>> = LazyLock::new(|| {
    Table::new::<AuditRow>(FAMILY.records)
        .key(&["id"])
        .native_timestamp("at")
        .index(&["at", "id"])
        .index(&["operation", "at", "id"])
        .index(&["resource", "at", "id"])
});

pub(super) const FAMILY: Family = Family {
    old: "ai6_audit",
    kept: "ai6_kept_audit",
    key: &["id"],
    columns: &["record"],
    records: "ai6_rec_audit",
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
            kept: ("ai6_kept_audit", &["id"], "record"),
            same: |text, row| {
                serde_json::from_str(text)
                    .is_ok_and(|entry| AuditRow::of(&entry).is_ok_and(|kept| kept == *row))
            },
            write: &|tx, row| {
                let entry = AuditRecord::from(row.clone());
                tx.execute(
                    "INSERT INTO ai6_kept_audit (id, at, record, revision) \
                     VALUES ($1, $2, $3, $4) ON CONFLICT (id) DO UPDATE SET at = excluded.at, \
                     record = excluded.record, revision = excluded.revision",
                    &[
                        entry.id.as_str().into(),
                        entry.at.into(),
                        to_json(&entry)?.into(),
                        revision.into(),
                    ],
                )
                .map(|_| ())
            },
        }
        .run(tx)
    },
};

/// The entry an earlier build kept as text, under the key it is found by.
fn old_row(row: &Row) -> io::Result<AuditRow> {
    let entry: AuditRecord = serde_json::from_str(&row.text(1)?)
        .map_err(|error| invalid_data(format!("invalid audit entry: {error}")))?;
    entry
        .validate()
        .map_err(|error| invalid_data(error.to_string()))?;
    if entry.id != row.text(0)? {
        return Err(invalid_data("the entry has another id than its row"));
    }
    AuditRow::of(&entry)
}

impl AuditRow {
    pub(super) fn of(entry: &AuditRecord) -> io::Result<Self> {
        Ok(Self {
            id: entry.id.clone(),
            actor: entry.actor.clone(),
            action: entry.action.clone(),
            operation: entry.operation.clone(),
            resource: entry.resource.clone(),
            target: entry.target.clone(),
            at: instant(entry.at)?,
        })
    }
}

impl From<AuditRow> for AuditRecord {
    fn from(row: AuditRow) -> Self {
        Self {
            id: row.id,
            actor: row.actor,
            action: row.action,
            operation: row.operation,
            resource: row.resource,
            target: row.target,
            at: seconds(row.at),
        }
    }
}

/// The log's own order: newest first, the greater id first among entries of one instant.
fn newest() -> Order {
    Order::desc("at").then_desc("id")
}

/// The place of `cursor` in [`newest`].
fn place(cursor: &AuditCursor) -> io::Result<Vec<Value>> {
    Ok(vec![
        moment(cursor.at)?.into(),
        Value::from(cursor.id.as_str()),
    ])
}

/// What a page asks of the log.
fn asked(query: &AuditQuery) -> io::Result<Filter> {
    let mut filter = Filter::all();
    if let Some(prefix) = &query.action_prefix {
        filter = filter.and(Filter::prefix("action", prefix));
    }
    if let Some(station) = &query.station {
        filter = filter.and(Filter::eq("resource", format!("station:{station}")));
    }
    if let Some(before) = &query.before {
        filter = filter.and(Filter::past(&newest(), &place(before)?));
    }
    Ok(filter)
}

/// Writes the entry of an act in the transaction of the act, unless one of its ID is there.
pub(super) fn say(tx: &mut Tx<'_>, said: &AuditRow) -> io::Result<()> {
    let records = tx.records()?;
    if records.get(&TABLE, &[said.id.as_str().into()])?.is_none() {
        records.insert(&TABLE, said)?;
    }
    Ok(())
}

impl SqlRegistry {
    /// `entry` as a row, checked against the bounds of the log.
    pub(super) fn audit_row(&self, entry: &AuditRecord) -> io::Result<AuditRow> {
        let entry = entry.within_bound();
        entry.validate()?;
        if !bounded(entry.as_ref(), self.current_limits().audit.record_bytes)? {
            return Err(invalid_data("audit entry exceeds the size limit"));
        }
        AuditRow::of(&entry)
    }

    /// Removes the entries before `before`, their copies in the table the move kept with them,
    /// and answers how many entries went.
    fn remove_audit_before(&self, tx: &mut Tx<'_>, before: Timestamp) -> io::Result<u64> {
        let removed = tx
            .records()?
            .delete_where(&TABLE, &Filter::lt("at", before))?;
        // The kept table holds copies of entries only, so it has one to remove when the log had.
        if removed > 0 && self.db.keeps(FAMILY.kept) {
            tx.execute(
                "DELETE FROM ai6_kept_audit WHERE at < $1",
                &[seconds(before).into()],
            )?;
        }
        Ok(removed)
    }

    fn find_audit(&self, filter: &Filter, limit: usize) -> io::Result<Vec<AuditRecord>> {
        let rows = self.read_lone(|tx| -> io::Result<_> {
            Ok(tx.records()?.find(&TABLE, filter, &newest(), limit)?)
        })?;
        Ok(rows.into_iter().map(|stored| stored.row.into()).collect())
    }

    /// The place of the oldest entry read when the log holds more than `kept`: the `kept` newest
    /// are read, as the file Registry reads them. `None` when it holds no more than that.
    fn oldest_audit_read(&self, kept: u64) -> io::Result<Option<Vec<Value>>> {
        let query = Query::table(&TABLE)
            .columns(&["at", "id"])
            .order(newest())
            .offset(kept.saturating_sub(1))
            .limit(2);
        let places: Vec<(Timestamp, String)> =
            self.read_lone(|tx| -> io::Result<_> { Ok(tx.records()?.select(&query)?) })?;
        let more = places.len() > usize::from(kept > 0);
        Ok(places
            .into_iter()
            .next()
            .filter(|_| more)
            .map(|(at, id)| vec![at.into(), id.into()]))
    }
}

impl AuditStore for SqlRegistry {
    fn record_audit(&self, entry: &AuditRecord) -> io::Result<()> {
        self.record_audits(std::slice::from_ref(entry))
    }

    fn record_audits(&self, entries: &[AuditRecord]) -> io::Result<()> {
        if entries.is_empty() {
            return Ok(());
        }
        let limits = &self.current_limits().audit;
        let mut rows = Vec::with_capacity(entries.len());
        for entry in entries {
            rows.push(self.audit_row(entry)?);
        }
        // The retention is counted from the newest entry; an instant before the year 0 has
        // nothing before it to remove.
        let newest_at = entries
            .iter()
            .map(|entry| entry.at)
            .fold(f64::NEG_INFINITY, f64::max);
        let kept_from = limits
            .retention
            .get()
            .and_then(|keep| moment(newest_at - keep.as_secs_f64()).ok());
        self.db.write_records(|tx| {
            let records = tx.records()?;
            records.hold(&[&*TABLE])?;
            for row in &rows {
                records.insert(&TABLE, row).map_err(|error| {
                    if error.kind() == coqui_db::ErrorKind::Conflict {
                        io::Error::new(
                            io::ErrorKind::AlreadyExists,
                            "audit entry ID already exists",
                        )
                    } else {
                        error.into()
                    }
                })?;
            }
            if let Some(before) = kept_from {
                self.remove_audit_before(tx, before)?;
            }
            Ok(())
        })
    }

    fn list_audit(&self, limit: usize) -> io::Result<Vec<AuditRecord>> {
        Ok(self.audit_page(&AuditQuery::new(limit))?.records)
    }

    fn list_audit_by_action(&self, prefix: &str, limit: usize) -> io::Result<Vec<AuditRecord>> {
        Ok(self
            .audit_page(&AuditQuery::new(limit).action(prefix))?
            .records)
    }

    fn audit_page(&self, query: &AuditQuery) -> io::Result<AuditPage> {
        let limits = self.current_limits();
        validate_audit_limit(limits.audit.results, query.limit)?;
        let mut filter = asked(query)?;
        let bound = limits.audit.records.get();
        let oldest = bound
            .map(|kept| self.oldest_audit_read(kept))
            .transpose()?
            .flatten();
        let cut = oldest.is_some();
        if let Some(oldest) = oldest {
            if bound == Some(0) {
                return Ok(AuditPage {
                    records: Vec::new(),
                    next: None,
                    cut,
                });
            }
            filter = filter.and(Filter::at_or_past(&newest().reversed(), &oldest));
        }
        let wanted = query.limit.saturating_add(1);
        let mut records = match &query.operation {
            None => self.find_audit(&filter, wanted)?,
            // Each read is a range of its own index, and what both find is one entry.
            Some(operation) => {
                let named = [
                    Filter::eq("operation", operation.as_str()),
                    Filter::eq("resource", format!("operation:{operation}")),
                ];
                let mut found = Vec::new();
                for named in named {
                    found.extend(self.find_audit(&named.and(filter.clone()), wanted)?);
                }
                found.sort_by(|a: &AuditRecord, b| {
                    b.at.total_cmp(&a.at).then_with(|| b.id.cmp(&a.id))
                });
                found.dedup_by(|a, b| a.id == b.id);
                found
            }
        };
        let more = records.len() > query.limit;
        records.truncate(query.limit);
        let next = more
            .then(|| records.last().map(AuditCursor::after))
            .flatten();
        Ok(AuditPage { records, next, cut })
    }

    fn audit_records(&self) -> io::Result<Vec<AuditRecord>> {
        let bound = self.current_limits().audit.records.get();
        let most = bound.map_or(usize::MAX, |bound| {
            usize::try_from(bound).unwrap_or(usize::MAX)
        });
        self.find_audit(&Filter::all(), most)
    }

    fn prune_audit(&self, before: f64) -> io::Result<usize> {
        let before = moment(before)?;
        let removed = self.db.write_records(|tx| -> io::Result<u64> {
            tx.records()?.hold(&[&*TABLE])?;
            self.remove_audit_before(tx, before)
        })?;
        Ok(usize::try_from(removed).unwrap_or(usize::MAX))
    }
}
