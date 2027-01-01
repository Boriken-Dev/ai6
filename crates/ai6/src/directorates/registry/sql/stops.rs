//! Stations that are off, in a table of records: one row for each Station, a column for each
//! field. The end of a mark is kept to the nanosecond, since it limits how long a silence is
//! hidden; one without an end has the last second of the years kept there. Every comparison is on the database's own clock. A new family with no earlier table, so
//! nothing moves: an older database gets the empty table when this build opens it.

use std::io;
use std::sync::LazyLock;
use std::time::Duration;

use coqui_db::records::{Filter, Order, Table};
use guatiao::Timestamp;

use super::SqlRegistry;
use super::db::Tx;
use super::rows::{end, end_of, instant, never, seconds};
use crate::directorates::registry::stops::{StationStop, StationStopStore, check_call, ends_with};
use crate::directorates::registry::store::{StationRecord, validate_station_id};

/// A [`StationStop`] as the database keeps it.
#[derive(Debug, Clone, PartialEq, guatiao::ToValue, guatiao::FromValue, guatiao::Schema)]
pub(super) struct StopRow {
    station: String,
    until: Timestamp,
    reason: String,
    by: String,
    set_at: Timestamp,
}

pub(super) const TABLE_NAME: &str = "ai6_rec_station_stops";

pub(super) static TABLE: LazyLock<Table<StopRow>> = LazyLock::new(|| {
    Table::new::<StopRow>(TABLE_NAME)
        .key(&["station"])
        .native_timestamp("set_at")
});

impl StopRow {
    fn of(stop: &StationStop) -> io::Result<Self> {
        Ok(Self {
            station: stop.station.clone(),
            until: stop.until.map_or_else(never, end)?,
            reason: stop.reason.clone(),
            by: stop.by.clone(),
            set_at: instant(stop.at)?,
        })
    }
}

impl From<StopRow> for StationStop {
    fn from(row: StopRow) -> Self {
        Self::new(
            row.station,
            end_of(row.until),
            row.reason,
            row.by,
            seconds(row.set_at),
        )
    }
}

/// Whether `station` has a mark that a check-in can end: one with a time.
fn may_end(tx: &mut Tx<'_>, station: &str) -> io::Result<bool> {
    Ok(tx
        .records()?
        .get(&TABLE, &[station.into()])?
        .is_some_and(|stored| end_of(stored.row.until).is_some()))
}

impl SqlRegistry {
    /// Ends the mark of `station` when a check-in now ends it: called in the check-in's write,
    /// before it replaces the Station's record. A Station that checked in through this handle
    /// lately was not silent, and nothing is read for it. The table is held only when there is a
    /// mark with a time.
    pub(super) fn end_stop_on_check_in(
        &self,
        tx: &mut Tx<'_>,
        station: &str,
        now: f64,
    ) -> io::Result<()> {
        let dark_after = self.current_limits().stations.gone_dark_after.0;
        if let Some(seen) = self.db.checked_in(station)
            && !ends_with(Some(seen), now, dark_after)
        {
            return Ok(());
        }
        if !may_end(tx, station)? {
            return Ok(());
        }
        tx.records()?.hold(&[&*TABLE])?;
        if !may_end(tx, station)? {
            return Ok(());
        }
        let previous = tx
            .query_opt(
                "SELECT record FROM ai6_stations WHERE station = $1",
                &[station.into()],
            )?
            .and_then(|row| row.text(0).ok())
            .and_then(|text| serde_json::from_str::<StationRecord>(&text).ok())
            .map(|record| record.seen());
        if ends_with(previous, now, dark_after) {
            tx.records()?.delete(&TABLE, &[station.into()])?;
        }
        Ok(())
    }

    /// Removes the mark of a Station that is forgotten, in force or not.
    pub(super) fn forget_stop(&self, tx: &mut Tx<'_>, station: &str) -> io::Result<()> {
        tx.records()?.hold(&[&*TABLE])?;
        tx.records()?.delete(&TABLE, &[station.into()])?;
        Ok(())
    }
}

impl StationStopStore for SqlRegistry {
    fn stop_station(
        &self,
        station: &str,
        length: Option<Duration>,
        reason: &str,
        by: &str,
    ) -> io::Result<StationStop> {
        check_call(station, length, reason, by, &self.current_limits().stations)?;
        self.db.write_records(|tx| {
            tx.records()?.hold(&[&*TABLE])?;
            let now = tx.now()?;
            let stop = StationStop::new(
                station,
                length.map(|length| now + length.as_secs_f64()),
                reason.trim(),
                by.trim(),
                now,
            );
            let row = StopRow::of(&stop)?;
            tx.records()?.put(&TABLE, &row)?;
            Ok(row.into())
        })
    }

    fn resume_station(&self, station: &str) -> io::Result<Option<StationStop>> {
        validate_station_id(station)?;
        self.db.write_records(|tx| {
            tx.records()?.hold(&[&*TABLE])?;
            let now = tx.now()?;
            let Some(found) = tx.records()?.get(&TABLE, &[station.into()])? else {
                return Ok(None);
            };
            tx.records()?.delete(&TABLE, &[station.into()])?;
            let stop = StationStop::from(found.row);
            Ok(stop.in_force(now).then_some(stop))
        })
    }

    fn station_stop(&self, station: &str) -> io::Result<Option<StationStop>> {
        validate_station_id(station)?;
        if !self.db.has(TABLE_NAME) {
            return Ok(None);
        }
        self.read(|tx| -> io::Result<_> {
            let now = tx.now()?;
            let found = tx.records()?.get(&TABLE, &[station.into()])?;
            Ok(found
                .map(|stored| StationStop::from(stored.row))
                .filter(|stop| stop.in_force(now)))
        })
    }

    fn station_stops(&self) -> io::Result<Vec<StationStop>> {
        if !self.db.has(TABLE_NAME) {
            return Ok(Vec::new());
        }
        self.read(|tx| -> io::Result<_> {
            let now = tx.now()?;
            let rows = tx
                .records()?
                .find(&TABLE, &Filter::all(), &Order::by_key(), usize::MAX)?;
            Ok(rows
                .into_iter()
                .map(|stored| StationStop::from(stored.row))
                .filter(|stop| stop.in_force(now))
                .collect())
        })
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::super::moves_tests::{columns, has_table, int, make_earlier, make_version_3, raw};
    use super::super::tests::on_each_database;
    use super::super::{SqlOptions, SqlRegistry};
    use super::TABLE_NAME as TABLE;
    use crate::directorates::registry::stops::StationStopStore;

    const MINUTE: Duration = Duration::from_secs(60);

    /// A database of this schema before the table was added: the table and the record schema's
    /// own rows are gone, as an earlier build of schema 4 left it.
    fn make_without_table(location: &str) {
        SqlRegistry::open(location).unwrap();
        raw(location)
            .write(|tx| {
                tx.batch(&format!("DROP TABLE {TABLE}"))?;
                tx.batch("DELETE FROM coqui_db_schema WHERE name = 'ai6_records_stops'")?;
                tx.batch("DELETE FROM coqui_db_revisions WHERE owner = 'ai6_records_stops'")
            })
            .unwrap();
    }

    #[test]
    fn a_stop_has_a_column_for_each_field_and_no_text_of_a_record() {
        on_each_database(|location| {
            let registry = SqlRegistry::open(location).unwrap();
            let stop = registry
                .stop_station("station-a", Some(5 * MINUTE), "deploy \"é\"", "alice")
                .unwrap();
            let database = raw(location);
            let held = columns(&database, TABLE);
            for column in ["by", "reason", "set_at", "station", "until", "until_nsec"] {
                assert!(
                    held.iter().any(|name| name == column),
                    "{column} in {held:?}"
                );
            }
            assert!(
                !held.iter().any(|name| name == "record" || name == "data"),
                "{held:?}"
            );
            // The end is kept to the nanosecond, and answers the double it was given.
            assert_eq!(
                registry.station_stop("station-a").unwrap().unwrap().until,
                stop.until
            );
            assert_eq!(int(&database, &format!("SELECT count(*) FROM {TABLE}")), 1);
        });
    }

    #[test]
    fn an_older_database_simply_gets_the_empty_table_and_its_schema_version_stays() {
        on_each_database(|location| {
            make_earlier(location);
            assert!(!has_table(&raw(location), TABLE));
            let registry = SqlRegistry::open(location).unwrap();
            assert!(has_table(&raw(location), TABLE));
            assert!(registry.station_stops().unwrap().is_empty());
            drop(registry);
            assert_eq!(
                int(&raw(location), "SELECT max(version) FROM ai6_schema"),
                super::super::db::SCHEMA_VERSION
            );
        });
        on_each_database(|location| {
            make_version_3(location);
            let registry = SqlRegistry::open(location).unwrap();
            registry
                .stop_station("station-a", Some(MINUTE), "why", "alice")
                .unwrap();
        });
        on_each_database(|location| {
            make_without_table(location);
            assert!(!has_table(&raw(location), TABLE));
            let registry = SqlRegistry::open(location).unwrap();
            assert!(registry.station_stops().unwrap().is_empty());
            registry
                .stop_station("station-a", Some(MINUTE), "why", "alice")
                .unwrap();
            assert_eq!(registry.station_stops().unwrap().len(), 1);
        });
    }

    #[test]
    fn a_handle_that_only_reads_opens_a_database_no_start_has_given_the_table_yet() {
        on_each_database(|location| {
            make_without_table(location);
            // Options share the database they opened: another process has its own.
            let reading = || SqlOptions::default().into_builder().migrate(false).build();
            let first = reading();
            assert_eq!(first.schema_move(location).unwrap(), None);
            let registry = first.open_sql_registry(location).unwrap();
            assert!(registry.station_stops().unwrap().is_empty());
            assert_eq!(registry.station_stop("station-a").unwrap(), None);
            assert!(!has_table(&raw(location), TABLE), "a reader makes nothing");
            SqlRegistry::open(location)
                .unwrap()
                .stop_station("station-a", Some(MINUTE), "why", "alice")
                .unwrap();
            let registry = reading().open_sql_registry(location).unwrap();
            assert_eq!(registry.station_stops().unwrap().len(), 1);
        });
    }
}
