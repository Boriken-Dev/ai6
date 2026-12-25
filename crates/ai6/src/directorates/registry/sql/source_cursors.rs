//! Where each Source was read to, in a table of records.

use std::io;
use std::sync::LazyLock;

use coqui_db::records::{Filter, Order, Table};
use guatiao::Timestamp;

use super::SqlRegistry;
use super::db::{Row, Tx, Value};
use super::moves::{Family, forget_gone};
use super::rows::{exact, seconds};

/// The cursor of a Source of an Operation, and when it was set: empty for one stored before its
/// time was kept.
#[derive(Debug, Clone, PartialEq, guatiao::ToValue, guatiao::FromValue, guatiao::Schema)]
pub(super) struct CursorRow {
    operation: String,
    provider: String,
    cursor: String,
    updated: Option<Timestamp>,
}

pub(super) static TABLE: LazyLock<Table<CursorRow>> =
    LazyLock::new(|| Table::new::<CursorRow>(FAMILY.records).key(&["operation", "provider"]));

pub(super) const FAMILY: Family = Family {
    old: "ai6_source_cursors",
    kept: "ai6_kept_source_cursors",
    key: &["operation", "provider"],
    columns: &["cursor", "updated"],
    records: "ai6_rec_source_cursors",
    table: || &*TABLE,
    beside: &[],
    check: |row| old_row(row).map(|_| ()),
    take_in: |tx, row| {
        let row = old_row(row)?;
        tx.records()?.insert(&TABLE, &row)?;
        Ok(1)
    },
    give_back: |tx, revision| {
        forget_gone(tx, &FAMILY)?;
        let cursors = tx.records()?.find(
            &TABLE,
            &coqui_db::records::Filter::all(),
            &coqui_db::records::Order::by_key(),
            usize::MAX,
        )?;
        for stored in cursors {
            let key: [Value; 2] = [
                stored.row.operation.as_str().into(),
                stored.row.provider.as_str().into(),
            ];
            let kept = tx
                .query_opt(
                    "SELECT operation, provider, cursor, updated FROM ai6_kept_source_cursors \
                     WHERE operation = $1 AND provider = $2",
                    &key,
                )?
                .and_then(|row| old_row(&row).ok());
            if kept.as_ref() == Some(&stored.row) {
                continue;
            }
            let [operation, provider] = key;
            tx.execute(
                "INSERT INTO ai6_kept_source_cursors \
                 (operation, provider, cursor, updated, revision) VALUES ($1, $2, $3, $4, $5) \
                 ON CONFLICT (operation, provider) DO UPDATE SET cursor = excluded.cursor, \
                 updated = excluded.updated, revision = excluded.revision",
                &[
                    operation,
                    provider,
                    stored.row.cursor.as_str().into(),
                    stored.row.updated.map_or(0.0, seconds).into(),
                    revision.into(),
                ],
            )?;
        }
        Ok(())
    },
};

fn old_row(row: &Row) -> io::Result<CursorRow> {
    let updated = row.real(3)?;
    Ok(CursorRow {
        operation: row.text(0)?,
        provider: row.text(1)?,
        cursor: row.text(2)?,
        updated: if updated > 0.0 {
            Some(exact(updated)?)
        } else {
            None
        },
    })
}

fn cursor_in(tx: &mut Tx<'_>, operation: &str, provider: &str) -> io::Result<Option<CursorRow>> {
    let found = tx
        .records()?
        .get(&TABLE, &[operation.into(), provider.into()])?;
    Ok(found.map(|stored| stored.row))
}

impl SqlRegistry {
    pub(super) fn cursor_of(&self, operation: &str, provider: &str) -> io::Result<Option<String>> {
        let found = self.read_lone(|tx| cursor_in(tx, operation, provider))?;
        Ok(found.map(|row| row.cursor))
    }

    /// The cursors of `providers` for `operation`, in the order named, read in one statement.
    pub(super) fn cursors_of(
        &self,
        operation: &str,
        providers: &[&str],
    ) -> io::Result<Vec<Option<String>>> {
        if providers.is_empty() {
            return Ok(Vec::new());
        }
        let wanted = Filter::eq("operation", operation)
            .and(Filter::in_list("provider", providers.iter().copied()));
        let found = self.read_lone(|tx| -> io::Result<_> {
            Ok(tx
                .records()?
                .find(&TABLE, &wanted, &Order::by_key(), usize::MAX)?)
        })?;
        Ok(providers
            .iter()
            .map(|provider| {
                found
                    .iter()
                    .find(|stored| stored.row.provider == *provider)
                    .map(|stored| stored.row.cursor.clone())
            })
            .collect())
    }

    /// When the cursor was set, `None` when there is none or nobody kept the time.
    pub(super) fn cursor_set_at(&self, operation: &str, provider: &str) -> io::Result<Option<f64>> {
        let found = self.read_lone(|tx| cursor_in(tx, operation, provider))?;
        Ok(found.and_then(|row| row.updated).map(seconds))
    }

    pub(super) fn set_cursor(
        &self,
        operation: &str,
        provider: &str,
        cursor: &str,
    ) -> io::Result<()> {
        self.db.write_records(|tx| {
            tx.records()?.hold(&[&*TABLE])?;
            let row = CursorRow {
                operation: operation.to_owned(),
                provider: provider.to_owned(),
                cursor: cursor.to_owned(),
                updated: Some(exact(tx.now()?)?),
            };
            tx.records()?.put(&TABLE, &row)?;
            Ok(())
        })
    }
}
