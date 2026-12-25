//! Factor documents in SQL: one row per family and key, each holding its text.

use std::io;

use super::SqlRegistry;
use crate::directorates::registry::factors::{
    FactorChange, FactorEdit, FactorKeep, FactorMutate, FactorStore, FactorTimedEdit,
    validate_factor_key,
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

    fn factor_documents_of(&self, families: &[&str]) -> io::Result<Vec<Vec<(String, String)>>> {
        for family in families {
            validate_registry_key(family)?;
        }
        if families.is_empty() {
            return Ok(Vec::new());
        }
        let marks: Vec<String> = (1..=families.len()).map(|n| format!("${n}")).collect();
        let sql = format!(
            "SELECT family, doc_key, text FROM ai6_factors WHERE family IN ({}) \
             ORDER BY doc_key",
            marks.join(", ")
        );
        let params: Vec<coqui_db::Value> = families.iter().map(|family| (*family).into()).collect();
        let mut found = vec![Vec::new(); families.len()];
        for row in self.read_one(&sql, &params)? {
            let family = row.text(0)?;
            for (index, wanted) in families.iter().enumerate() {
                if *wanted == family {
                    found[index].push((row.text(1)?, row.text(2)?));
                }
            }
        }
        Ok(found)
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

    fn factor_mutate(&self, family: &str, edit: &mut FactorMutate<'_>) -> io::Result<()> {
        validate_registry_key(family)?;
        self.write(|tx, revision| {
            let rows = tx.query(
                "SELECT doc_key, text FROM ai6_factors WHERE family = $1 ORDER BY doc_key",
                &[family.into()],
            )?;
            let held = rows
                .into_iter()
                .map(|row| Ok((row.text(0)?, row.text(1)?)))
                .collect::<io::Result<Vec<_>>>()?;
            let changes = edit(&held)?;
            for (key, change) in &changes {
                validate_factor_key(key)?;
                if let FactorChange::Put(text) = change
                    && !self.current_limits().tokens.record_bytes.allows(text.len())
                {
                    return Err(invalid_data("a factor document exceeds the size limit"));
                }
            }
            for (key, change) in changes {
                match change {
                    FactorChange::Keep => {}
                    FactorChange::Put(text) => {
                        tx.execute(
                            "INSERT INTO ai6_factors (family, doc_key, text, revision) \
                             VALUES ($1, $2, $3, $4) ON CONFLICT (family, doc_key) \
                             DO UPDATE SET text = excluded.text, revision = excluded.revision",
                            &[
                                family.into(),
                                key.as_str().into(),
                                text.into(),
                                revision.into(),
                            ],
                        )?;
                    }
                    FactorChange::Remove => {
                        tx.execute(
                            "DELETE FROM ai6_factors WHERE family = $1 AND doc_key = $2",
                            &[family.into(), key.as_str().into()],
                        )?;
                    }
                }
            }
            Ok(())
        })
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
        let now = if clock { tx.now()? } else { 0.0 };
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
