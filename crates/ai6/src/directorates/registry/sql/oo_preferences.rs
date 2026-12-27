//! Personal Outer Office preferences in SQL.

use std::io;

use super::SqlRegistry;
use super::db::Tx;
use crate::directorates::registry::oo_preferences::{OoPreferenceStore, OoPreferences};

fn text(tx: &mut Tx<'_>, person: &str) -> io::Result<Option<String>> {
    tx.query_opt(
        "SELECT record FROM ai6_oo_preferences WHERE person = $1",
        &[person.into()],
    )?
    .map(|row| row.text(0))
    .transpose()
}

fn read(tx: &mut Tx<'_>, person: &str) -> io::Result<Option<OoPreferences>> {
    text(tx, person)?
        .map(|text| OoPreferences::read(&text))
        .transpose()
}

fn write(
    tx: &mut Tx<'_>,
    revision: i64,
    person: &str,
    preferences: &OoPreferences,
) -> io::Result<()> {
    tx.execute(
        "INSERT INTO ai6_oo_preferences (person, record, revision) VALUES ($1, $2, $3) \
         ON CONFLICT (person) DO UPDATE SET record = excluded.record, \
         revision = excluded.revision",
        &[person.into(), preferences.text().into(), revision.into()],
    )?;
    Ok(())
}

impl OoPreferenceStore for SqlRegistry {
    fn oo_preferences(&self, person: &str) -> io::Result<Option<OoPreferences>> {
        self.read_lone(|tx| read(tx, person))
    }

    fn put_oo_preferences(&self, person: &str, preferences: &OoPreferences) -> io::Result<()> {
        self.write(|tx, revision| {
            let stored = text(tx, person)?.and_then(|text| OoPreferences::read(&text).ok());
            let saved = preferences.over(stored.as_ref());
            write(tx, revision, person, &saved)
        })
    }

    fn compare_oo_preferences(
        &self,
        person: &str,
        expected: Option<&OoPreferences>,
        preferences: &OoPreferences,
    ) -> io::Result<bool> {
        self.write(|tx, revision| {
            let stored = read(tx, person)?;
            if stored.as_ref() != expected {
                return Ok(false);
            }
            write(tx, revision, person, &preferences.over(stored.as_ref()))?;
            Ok(true)
        })
    }
}
