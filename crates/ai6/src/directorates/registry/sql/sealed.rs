//! Sealed values and Stations' sealing keys: one row each, written in the transaction that
//! serializes every Registry writer.

use std::collections::BTreeMap;
use std::io;

use super::SqlRegistry;
use crate::directorates::registry::sealed::{
    SealedCopy, SealedExpect, SealedRecord, SealedStore, SealedWriteError, StationSealingKey,
    next_revision, parse_sealed, sealed_bytes, validate_name,
};
use crate::directorates::registry::store::invalid_data;

/// The `LIKE` pattern of the names that begin with `prefix`, its own wildcards taken literally.
/// SQLite matches ASCII letters of either case, so what a query returns is checked again.
fn like_prefix(prefix: &str) -> String {
    let mut pattern = String::with_capacity(prefix.len() + 1);
    for character in prefix.chars() {
        if matches!(character, '\\' | '%' | '_') {
            pattern.push('\\');
        }
        pattern.push(character);
    }
    pattern.push('%');
    pattern
}

/// Whether `held` says what `new` says of the Station, its key and the identity that signed it,
/// and its own signature proves it: a signature made again differs and proves the same, while one
/// that somebody changed in the database proves nothing and is written over.
fn same_key_and_identity(held: &StationSealingKey, new: &StationSealingKey) -> bool {
    held.station == new.station
        && held.public_key == new.public_key
        && held.certificate == new.certificate
        && held.scheme == new.scheme
        && held.signature.is_some() == new.signature.is_some()
        && held.succession == new.succession
        && proves_its_key(held)
}

#[cfg(test)]
impl SqlRegistry {
    /// Leaves `name`'s record as text nobody can read, whether or not it was there.
    pub(crate) fn break_sealed_value(&self, name: &str) {
        self.write(|tx, revision| {
            tx.execute(
                "INSERT INTO ai6_sealed_values (name, record, revision) VALUES ($1, '{', $2) \
                 ON CONFLICT (name) DO UPDATE SET record = excluded.record",
                &[name.into(), revision.into()],
            )
        })
        .unwrap();
    }
}

/// Whether the signature `held` carries proves its key.
#[cfg(feature = "daemon")]
fn proves_its_key(held: &StationSealingKey) -> bool {
    crate::directorates::q::sealing::check_published(held, None).is_ok()
}

/// A build with no Station in it checks no signature, so it takes only a key that carries none.
#[cfg(not(feature = "daemon"))]
fn proves_its_key(held: &StationSealingKey) -> bool {
    held.signature.is_none()
}

impl SealedStore for SqlRegistry {
    fn publish_sealing_key(&self, key: &StationSealingKey) -> io::Result<()> {
        validate_name(&key.station)?;
        let text = serde_json::to_string(key).map_err(io::Error::other)?;
        // A Station that starts again publishes the key it published before: writing it moves the
        // Registry's clock, which every Station watches, for nothing. Its identity signs the key
        // anew each time and the signatures differ, though each proves the same key.
        if let Some(held) = self.sealing_key(&key.station).ok().flatten()
            && same_key_and_identity(&held, key)
        {
            return Ok(());
        }
        self.write(|tx, revision| {
            tx.execute(
                "INSERT INTO ai6_sealing_keys (station, record, revision) VALUES ($1, $2, $3) \
                 ON CONFLICT (station) DO UPDATE SET record = excluded.record, \
                 revision = excluded.revision",
                &[key.station.as_str().into(), text.into(), revision.into()],
            )?;
            Ok(())
        })
    }

    fn sealing_key(&self, station: &str) -> io::Result<Option<StationSealingKey>> {
        validate_name(station)?;
        self.read_lone(|tx| {
            tx.query_opt(
                "SELECT record FROM ai6_sealing_keys WHERE station = $1",
                &[station.into()],
            )?
            .map(|row| {
                serde_json::from_str(&row.text(0)?)
                    .map_err(|_| invalid_data("a sealing key's record cannot be read"))
            })
            .transpose()
        })
    }

    fn sealed_value(&self, name: &str) -> io::Result<Option<SealedRecord>> {
        validate_name(name)?;
        let limits = &self.current_limits().accounts;
        self.read_lone(|tx| {
            tx.query_opt(
                "SELECT record FROM ai6_sealed_values WHERE name = $1",
                &[name.into()],
            )?
            .map(|row| parse_sealed(row.text(0)?.as_bytes(), limits))
            .transpose()
        })
    }

    fn sealed_revisions(&self) -> io::Result<BTreeMap<String, u64>> {
        let limits = &self.current_limits().accounts;
        self.read_lone(|tx| {
            tx.query("SELECT record FROM ai6_sealed_values", &[])?
                .into_iter()
                .map(|row| {
                    let record = parse_sealed(row.text(0)?.as_bytes(), limits)?;
                    Ok((record.name, record.revision))
                })
                .collect()
        })
    }

    fn sealed_names_with_prefix(&self, prefix: &str) -> io::Result<Vec<String>> {
        let pattern = like_prefix(prefix);
        self.read_lone(|tx| {
            let mut names = Vec::new();
            for row in tx.query(
                "SELECT name FROM ai6_sealed_values WHERE name LIKE $1 ESCAPE '\\' ORDER BY name",
                &[pattern.as_str().into()],
            )? {
                let name = row.text(0)?.to_string();
                if name.starts_with(prefix) {
                    names.push(name);
                }
            }
            Ok(names)
        })
    }

    fn sealed_values_with_prefix(&self, prefix: &str) -> io::Result<Vec<SealedRecord>> {
        let pattern = like_prefix(prefix);
        let limits = &self.current_limits().accounts;
        self.read_lone(|tx| {
            let mut found = Vec::new();
            for row in tx.query(
                "SELECT name, record FROM ai6_sealed_values WHERE name LIKE $1 ESCAPE '\\' \
                 ORDER BY name",
                &[pattern.as_str().into()],
            )? {
                if row.text(0)?.starts_with(prefix) {
                    found.push(parse_sealed(row.text(1)?.as_bytes(), limits)?);
                }
            }
            Ok(found)
        })
    }

    fn store_sealed(
        &self,
        name: &str,
        copies: &BTreeMap<String, SealedCopy>,
        writer: &str,
        expect: SealedExpect,
        now: f64,
    ) -> Result<u64, SealedWriteError> {
        validate_name(name)?;
        let limits = &self.current_limits().accounts;
        self.write(|tx, clock| {
            let held = tx
                .query_opt(
                    "SELECT record FROM ai6_sealed_values WHERE name = $1",
                    &[name.into()],
                )?
                .map(|row| parse_sealed(row.text(0)?.as_bytes(), limits))
                .transpose()?
                .map(|record| record.revision);
            let revision = next_revision(held, expect)?;
            let record = SealedRecord {
                name: name.to_owned(),
                revision,
                copies: copies.clone(),
                written_by: writer.to_owned(),
                written_at: now,
            };
            let text = String::from_utf8(sealed_bytes(&record, limits)?)
                .map_err(|_| invalid_data("a sealed value's record is not UTF-8"))?;
            tx.execute(
                "INSERT INTO ai6_sealed_values (name, record, revision) VALUES ($1, $2, $3) \
                 ON CONFLICT (name) DO UPDATE SET record = excluded.record, \
                 revision = excluded.revision",
                &[name.into(), text.into(), clock.into()],
            )?;
            Ok(revision)
        })
    }

    fn remove_sealed(&self, name: &str) -> io::Result<bool> {
        validate_name(name)?;
        self.write(|tx, _| {
            Ok(tx.execute(
                "DELETE FROM ai6_sealed_values WHERE name = $1",
                &[name.into()],
            )? > 0)
        })
    }
}
