//! Why Missions wait in a table of records: one row for each Mission and kind of wait, a column
//! for each field. A new family with no earlier table, so nothing moves: an older database gets
//! the empty table when this build opens it.

use std::io;
use std::sync::LazyLock;

use coqui_db::records::{Filter, Order, Table};
use guatiao::Timestamp;

use super::SqlRegistry;
use super::db::Tx;
use super::rows::{end, instant, seconds};
use crate::directorates::registry::mission_waits::{
    MissionWait, MissionWaitKind, MissionWaitStore,
};
use crate::directorates::registry::store::{validate_registry_key, validate_station_id};

/// A [`MissionWait`] as the database keeps it.
#[derive(Debug, Clone, PartialEq, guatiao::ToValue, guatiao::FromValue, guatiao::Schema)]
pub(super) struct MissionWaitRow {
    mission_id: String,
    kind: String,
    station: String,
    round: String,
    reason: String,
    failures: i64,
    until: Option<Timestamp>,
    set_at: Timestamp,
}

pub(super) const TABLE_NAME: &str = "ai6_rec_mission_waits";

pub(super) static TABLE: LazyLock<Table<MissionWaitRow>> = LazyLock::new(|| {
    Table::new::<MissionWaitRow>(TABLE_NAME)
        .key(&["mission_id", "kind"])
        .native_timestamp("set_at")
});

impl MissionWaitRow {
    fn of(wait: MissionWait, now: f64) -> io::Result<Self> {
        Ok(Self {
            mission_id: wait.mission_id,
            kind: wait.kind.as_str().to_owned(),
            station: wait.station,
            round: wait.round,
            reason: wait.reason,
            failures: i64::from(wait.failures),
            until: wait.until.map(end).transpose()?,
            set_at: instant(now)?,
        })
    }

    fn wait(self) -> io::Result<MissionWait> {
        let kind = MissionWaitKind::named(&self.kind)?;
        let mut wait =
            MissionWait::new(self.mission_id, kind, self.station, self.round, self.reason);
        wait.failures = u32::try_from(self.failures).unwrap_or(u32::MAX);
        wait.until = self.until.map(seconds);
        wait.at = seconds(self.set_at);
        Ok(wait)
    }
}

impl SqlRegistry {
    /// Removes what is kept of why `mission_id` waited, in its delete's transaction, which holds
    /// the table.
    pub(super) fn remove_mission_waits(
        &self,
        tx: &mut Tx<'_>,
        mission_id: &str,
    ) -> io::Result<u64> {
        Ok(tx
            .records()?
            .delete_where(&TABLE, &Filter::eq("mission_id", mission_id))?)
    }
}

impl MissionWaitStore for SqlRegistry {
    fn keep_mission_wait(&self, wait: &MissionWait) -> io::Result<()> {
        let kept = wait.checked(self.current_limits().timeline.text_bytes)?;
        self.db.write_records(|tx| {
            tx.records()?.hold(&[&*TABLE])?;
            let now = tx.now()?;
            let row = MissionWaitRow::of(kept.clone(), now)?;
            tx.records()?.put(&TABLE, &row)?;
            Ok(())
        })
    }

    fn mission_wait(
        &self,
        mission_id: &str,
        kind: MissionWaitKind,
    ) -> io::Result<Option<MissionWait>> {
        validate_registry_key(mission_id)?;
        if !self.db.has(TABLE_NAME) {
            return Ok(None);
        }
        self.read(|tx| -> io::Result<_> {
            let key = [mission_id.into(), kind.as_str().into()];
            let found = tx.records()?.get(&TABLE, &key)?;
            found.map(|stored| stored.row.wait()).transpose()
        })
    }

    fn station_mission_waits(
        &self,
        station: &str,
        kind: MissionWaitKind,
    ) -> io::Result<Vec<MissionWait>> {
        validate_station_id(station)?;
        if !self.db.has(TABLE_NAME) {
            return Ok(Vec::new());
        }
        self.read(|tx| -> io::Result<_> {
            let own = Filter::eq("station", station).and(Filter::eq("kind", kind.as_str()));
            let rows = tx
                .records()?
                .find(&TABLE, &own, &Order::by_key(), usize::MAX)?;
            rows.into_iter().map(|stored| stored.row.wait()).collect()
        })
    }

    fn end_mission_wait(
        &self,
        mission_id: &str,
        kind: MissionWaitKind,
        station: &str,
    ) -> io::Result<bool> {
        validate_registry_key(mission_id)?;
        validate_station_id(station)?;
        self.db.write_records(|tx| {
            tx.records()?.hold(&[&*TABLE])?;
            let key = [mission_id.into(), kind.as_str().into()];
            let own = tx
                .records()?
                .get(&TABLE, &key)?
                .is_some_and(|found| found.row.station == station);
            if own {
                tx.records()?.delete(&TABLE, &key)?;
            }
            Ok(own)
        })
    }
}

#[cfg(test)]
mod tests {
    use super::super::moves_tests::{columns, has_table, make_earlier, make_version_3, raw};
    use super::super::tests::on_each_database;
    use super::super::{SqlOptions, SqlRegistry};
    use super::TABLE_NAME as TABLE;
    use crate::directorates::registry::mission_waits::{
        MissionWait, MissionWaitKind, MissionWaitStore,
    };

    const START: MissionWaitKind = MissionWaitKind::Start;

    fn wait() -> MissionWait {
        MissionWait::new("m-1", START, "a", "deps@1", "why").tried(2, 1_800_000_000.25)
    }

    #[test]
    fn a_wait_has_a_column_for_each_field_and_no_text_of_a_record() {
        on_each_database(|location| {
            let registry = SqlRegistry::open(location).unwrap();
            registry.keep_mission_wait(&wait()).unwrap();
            let held = columns(&raw(location), TABLE);
            for column in [
                "failures",
                "kind",
                "mission_id",
                "reason",
                "round",
                "set_at",
                "station",
                "until",
            ] {
                assert!(held.iter().any(|name| name == column), "{column}: {held:?}");
            }
            assert!(
                !held.iter().any(|name| name == "record" || name == "data"),
                "{held:?}"
            );
        });
    }

    #[test]
    fn an_older_database_gets_the_empty_table_and_a_reader_does_without() {
        for older in [make_earlier, make_version_3] {
            on_each_database(|location| {
                older(location);
                assert!(!has_table(&raw(location), TABLE));
                let registry = SqlRegistry::open(location).unwrap();
                assert_eq!(registry.mission_wait("m-1", START).unwrap(), None);
                registry.keep_mission_wait(&wait()).unwrap();
                assert!(registry.mission_wait("m-1", START).unwrap().is_some());
            });
        }
        on_each_database(|location| {
            SqlRegistry::open(location).unwrap();
            raw(location)
                .write(|tx| {
                    tx.batch(&format!("DROP TABLE {TABLE}"))?;
                    tx.batch(
                        "DELETE FROM coqui_db_schema WHERE name = 'ai6_records_mission_waits'",
                    )?;
                    tx.batch(
                        "DELETE FROM coqui_db_revisions WHERE owner = 'ai6_records_mission_waits'",
                    )
                })
                .unwrap();
            let reading = SqlOptions::default().into_builder().migrate(false).build();
            let registry = reading.open_sql_registry(location).unwrap();
            assert_eq!(registry.mission_wait("m-1", START).unwrap(), None);
            assert!(
                registry
                    .station_mission_waits("a", START)
                    .unwrap()
                    .is_empty()
            );
            assert!(!has_table(&raw(location), TABLE), "a reader makes nothing");
        });
    }
}
