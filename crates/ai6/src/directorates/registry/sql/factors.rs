//! Factor documents in SQL: one row per family and key, each holding its text.

use std::io;

use super::SqlRegistry;
use super::db::{Dialect, Tx};
use crate::directorates::registry::factors::{
    FactorChange, FactorEdit, FactorKeep, FactorStore, FactorTimedEdit, validate_factor_key,
};
use crate::directorates::registry::store::{invalid_data, validate_registry_key};

impl FactorStore for SqlRegistry {
    fn factor_get(&self, family: &str, key: &str) -> io::Result<Option<String>> {
        validate_registry_key(family)?;
        validate_factor_key(key)?;
        // One statement with no transaction around it: a lone read is one round trip.
        self.read_one(
            "SELECT text FROM ai6_factors WHERE family = $1 AND doc_key = $2",
            &[family.into(), key.into()],
        )?
        .into_iter()
        .next()
        .map(|row| row.text(0))
        .transpose()
    }

    fn factor_since(
        &self,
        family: &str,
        since: u64,
        limit: usize,
    ) -> io::Result<Vec<(String, String, u64)>> {
        validate_registry_key(family)?;
        let from = i64::try_from(since).map_err(|_| invalid_data("a revision out of range"))?;
        self.read_one(
            "SELECT doc_key, text, revision FROM ai6_factors \
             WHERE family = $1 AND revision > $2 ORDER BY revision LIMIT $3",
            &[family.into(), from.into(), limit.into()],
        )?
        .iter()
        .map(|row| {
            Ok((
                row.text(0)?,
                row.text(1)?,
                u64::try_from(row.int(2)?).unwrap_or(0),
            ))
        })
        .collect()
    }

    fn factor_documents(&self, family: &str) -> io::Result<Vec<(String, String)>> {
        validate_registry_key(family)?;
        let rows = self.read_lone(|tx| {
            tx.query(
                "SELECT doc_key, text FROM ai6_factors WHERE family = $1 ORDER BY doc_key",
                &[family.into()],
            )
        })?;
        rows.into_iter()
            .map(|row| Ok((row.text(0)?, row.text(1)?)))
            .collect()
    }

    fn factor_update(&self, family: &str, key: &str, edit: &mut FactorEdit<'_>) -> io::Result<()> {
        update_factor(self, family, key, false, &mut |held, _| edit(held))
    }

    fn factor_update_timed(
        &self,
        family: &str,
        key: &str,
        edit: &mut FactorTimedEdit<'_>,
    ) -> io::Result<()> {
        update_factor(self, family, key, true, edit)
    }

    fn factor_retain(&self, family: &str, keep: &mut FactorKeep<'_>) -> io::Result<usize> {
        validate_registry_key(family)?;
        self.write(|tx, _| {
            let rows = tx.query(
                "SELECT doc_key, text FROM ai6_factors WHERE family = $1",
                &[family.into()],
            )?;
            let mut removed = 0;
            for row in rows {
                let (key, text) = (row.text(0)?, row.text(1)?);
                if !keep(&key, &text) {
                    tx.execute(
                        "DELETE FROM ai6_factors WHERE family = $1 AND doc_key = $2",
                        &[family.into(), key.as_str().into()],
                    )?;
                    removed += 1;
                }
            }
            Ok(removed)
        })
    }
}

/// The step behind both updates; `clock` reads the database's time for `edit`.
fn update_factor(
    registry: &SqlRegistry,
    family: &str,
    key: &str,
    clock: bool,
    edit: &mut FactorTimedEdit<'_>,
) -> io::Result<()> {
    validate_registry_key(family)?;
    validate_factor_key(key)?;
    registry.write(|tx, revision| {
        let now = if clock {
            database_time(registry, tx)?
        } else {
            0.0
        };
        let held = tx
            .query_opt(
                "SELECT text FROM ai6_factors WHERE family = $1 AND doc_key = $2",
                &[family.into(), key.into()],
            )?
            .map(|row| row.text(0))
            .transpose()?;
        match edit(held.as_deref(), now)? {
            FactorChange::Keep => Ok(()),
            FactorChange::Put(text) => {
                if !registry
                    .current_limits()
                    .tokens
                    .record_bytes
                    .allows(text.len())
                {
                    return Err(invalid_data("a factor document exceeds the size limit"));
                }
                tx.execute(
                    "INSERT INTO ai6_factors (family, doc_key, text, revision) \
                     VALUES ($1, $2, $3, $4) ON CONFLICT (family, doc_key) \
                     DO UPDATE SET text = excluded.text, revision = excluded.revision",
                    &[family.into(), key.into(), text.into(), revision.into()],
                )?;
                Ok(())
            }
            FactorChange::Remove => {
                tx.execute(
                    "DELETE FROM ai6_factors WHERE family = $1 AND doc_key = $2",
                    &[family.into(), key.into()],
                )?;
                Ok(())
            }
        }
    })
}

/// The database's own clock in Unix seconds, read inside `tx`: the SQL server's for PostgreSQL,
/// the host's for SQLite.
fn database_time(registry: &SqlRegistry, tx: &mut Tx<'_>) -> io::Result<f64> {
    let sql = match registry.db.dialect() {
        #[cfg(feature = "sqlite")]
        Dialect::Sqlite => "SELECT (julianday('now') - 2440587.5) * 86400.0",
        #[cfg(feature = "postgres")]
        Dialect::Postgres => "SELECT extract(epoch from clock_timestamp())::float8",
    };
    tx.query_opt(sql, &[])?
        .map(|row| row.real(0))
        .transpose()?
        .ok_or_else(|| invalid_data("the database gave no time"))
}
