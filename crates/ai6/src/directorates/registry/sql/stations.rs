//! Station check-ins and settings, and the Headquarters lease.

use std::io;
use std::time::Duration;

use super::db::{HEADQUARTERS_LEASE, Row, Tx};
use super::{SqlRegistry, row_limit};
use crate::directorates::m::placement::ResourceLimits;
use crate::directorates::registry::newer::{self, Kind};
use crate::directorates::registry::store::{
    HeadquartersLease, StationRecord, StationSettings, StationStore, check_election,
    check_in_record, check_settings, invalid_data, validate_station_id,
};

/// The Headquarters lease as its row stands, held or lapsed, read in the transaction that may
/// replace it. Leases::current answers only a live lease, and the term of a lapsed one is the
/// fence a Run is stamped with.
const HEADQUARTERS: &str =
    "SELECT holder, expires, term FROM ai6_leases WHERE name = $1 AND holder <> ''";

pub(super) fn headquarters_in(tx: &mut Tx<'_>) -> io::Result<Option<HeadquartersLease>> {
    tx.query_opt(HEADQUARTERS, &[HEADQUARTERS_LEASE.into()])?
        .map(|row| headquarters_row(&row))
        .transpose()
}

fn headquarters_row(row: &Row) -> io::Result<HeadquartersLease> {
    let station = row.text(0)?;
    let expires = row.real(1)?;
    validate_station_id(&station)?;
    if !expires.is_finite() {
        return Err(invalid_data("invalid Headquarters lease expiry"));
    }
    Ok(HeadquartersLease {
        station,
        expires,
        term: u64::try_from(row.int(2)?).map_err(|_| invalid_data("invalid Headquarters term"))?,
    })
}

#[cfg(test)]
impl SqlRegistry {
    /// Puts what `change` makes of each stored text of `kind` in the place of it, given the row's
    /// key; how many there are.
    pub(in crate::directorates::registry) fn change_stored(
        &self,
        kind: Kind,
        change: &mut dyn FnMut(&str, &str) -> String,
    ) -> usize {
        let entry = newer::KINDS.iter().find(|entry| entry.kind == kind);
        let Some(table) = entry.and_then(|entry| entry.tables.first()) else {
            return 0;
        };
        let (key, column) = match kind {
            Kind::AgentRecord => ("agent", "record"),
            Kind::IssueLinks => ("mission_id", "links"),
            Kind::IssueQuestions => ("mission_id", "questions"),
            Kind::IssueReplies => ("mission_id", "replies"),
            Kind::MissionReview => ("mission_id", "record"),
            Kind::Station => ("station", "record"),
            Kind::OoPreferences => ("person", "record"),
            Kind::AgentLink => ("link_id", "record"),
            _ => ("id", "record"),
        };
        self.write(|tx, _| {
            let rows = tx.query(&format!("SELECT {key}, {column} FROM {table}"), &[])?;
            let count = rows.len();
            for row in rows {
                let place = row.text(0)?;
                let text = change(&place, &row.text(1)?);
                tx.execute(
                    &format!("UPDATE {table} SET {column} = $1 WHERE {key} = $2"),
                    &[text.into(), place.into()],
                )?;
            }
            Ok::<_, io::Error>(count)
        })
        .unwrap()
    }

    pub(crate) fn drop_station_row(&self, station: &str, record: &str) {
        self.write(|tx, revision| {
            tx.execute(
                "INSERT INTO ai6_stations (station, record, revision) VALUES ($1, $2, $3) \
                 ON CONFLICT (station) DO UPDATE SET record = excluded.record, \
                 revision = excluded.revision",
                &[station.into(), record.into(), revision.into()],
            )?;
            Ok::<_, io::Error>(())
        })
        .unwrap();
    }
}

impl StationStore for SqlRegistry {
    /// Takes no clock: the record is a few hundred KB, and a Station far from the database would
    /// hold every other writer off while it sends it. The row is its Station's alone, and a
    /// reader goes by the time in the record.
    fn check_in(&self, station: &str, check_in: crate::wire::CheckIn) -> io::Result<()> {
        validate_station_id(station)?;
        let now = self.db.write_records(|tx| -> io::Result<f64> {
            let now = tx.now()?;
            self.end_stop_on_check_in(tx, station, now)?;
            let record = String::from_utf8(check_in_record(
                station,
                check_in,
                now,
                &self.current_limits().stations,
            )?)
            .map_err(|_| invalid_data("station record is not UTF-8"))?;
            tx.execute(
                "INSERT INTO ai6_stations (station, record, revision) VALUES ($1, $2, \
                 (SELECT revision FROM ai6_clock WHERE name = 'registry')) \
                 ON CONFLICT (station) DO UPDATE SET record = excluded.record, \
                 revision = excluded.revision",
                &[station.into(), record.into()],
            )?;
            Ok(now)
        })?;
        self.db.note_check_in(station, now);
        Ok(())
    }

    fn stations(&self, within: Duration) -> io::Result<Vec<StationRecord>> {
        // The time comes with the rows: one statement, no transaction held while a second
        // is asked.
        let now = self.db.dialect().now_expr();
        let rows = self.read_one(
            &format!("SELECT record, {now}, station FROM ai6_stations ORDER BY station LIMIT $1"),
            &[row_limit(self.current_limits().stations.records)
                .saturating_add(1)
                .into()],
        )?;
        let now = rows.first().map(|row| row.real(1)).transpose()?;
        if !self.current_limits().stations.records.allows(rows.len()) {
            return Err(invalid_data(format!(
                "Registry has more than {} station records",
                self.current_limits().stations.records
            )));
        }
        let window = within.as_secs_f64();
        let mut stations = Vec::with_capacity(rows.len());
        for row in rows {
            let text = row.text(0)?;
            if !self
                .current_limits()
                .stations
                .record_bytes
                .allows(text.len())
            {
                continue;
            }
            let Ok(record) = serde_json::from_str::<StationRecord>(&text) else {
                newer::left_out(Kind::Station, &row.text(2)?);
                continue;
            };
            if now.is_some_and(|now| now - record.seen() <= window) {
                stations.push(record);
            }
        }
        Ok(stations)
    }

    fn forget_station(&self, station: &str) -> io::Result<bool> {
        validate_station_id(station)?;
        self.write(|tx, _| {
            self.forget_stop(tx, station)?;
            Ok(tx.execute(
                "DELETE FROM ai6_stations WHERE station = $1",
                &[station.into()],
            )? > 0)
        })
    }

    fn station_settings(&self, station: &str) -> io::Result<Option<StationSettings>> {
        validate_station_id(station)?;
        let rows = self.read_one(
            "SELECT max_concurrent_missions, min_free_memory_mb, max_cpu_percent \
             FROM ai6_station_settings WHERE station = $1",
            &[station.into()],
        )?;
        let Some(row) = rows.first() else {
            return Ok(None);
        };
        let memory = u64::try_from(row.int(1)?).ok();
        let cpu = u32::try_from(row.int(2)?).ok();
        usize::try_from(row.int(0)?)
            .ok()
            .zip(memory.zip(cpu))
            .and_then(|(capacity, (memory, cpu))| {
                StationSettings::try_new(station, capacity)
                    .and_then(|settings| {
                        settings
                            .into_builder()
                            .resource_limits(ResourceLimits::new(memory, cpu))
                            .map(|builder| builder.build())
                    })
                    .ok()
            })
            .map(Some)
            .ok_or_else(|| invalid_data("Station settings are invalid"))
    }

    fn set_station_settings(&self, station: &str, settings: &StationSettings) -> io::Result<()> {
        check_settings(station, settings, &self.current_limits().stations)?;
        let limits = settings.resource_limits();
        self.write(|tx, revision| {
            tx.execute(
                "INSERT INTO ai6_station_settings \
                 (station, max_concurrent_missions, min_free_memory_mb, max_cpu_percent, revision) \
                 VALUES ($1, $2, $3, $4, $5) ON CONFLICT (station) DO UPDATE SET \
                 max_concurrent_missions = excluded.max_concurrent_missions, \
                 min_free_memory_mb = excluded.min_free_memory_mb, \
                 max_cpu_percent = excluded.max_cpu_percent, \
                 revision = excluded.revision",
                &[
                    station.into(),
                    settings.max_concurrent_missions().into(),
                    i64::try_from(limits.min_free_memory_mb)
                        .map_err(|_| invalid_data("minimum free memory is too large"))?
                        .into(),
                    limits.max_cpu_percent.into(),
                    revision.into(),
                ],
            )?;
            Ok(())
        })
    }

    fn elect(&self, station: &str, ttl: Duration) -> io::Result<bool> {
        check_election(station, ttl)?;
        self.write(|tx, _| {
            Ok(tx
                .acquire_lease(HEADQUARTERS_LEASE, station, ttl)?
                .is_some())
        })
    }

    fn headquarters(&self) -> io::Result<Option<HeadquartersLease>> {
        self.read_one(HEADQUARTERS, &[HEADQUARTERS_LEASE.into()])?
            .first()
            .map(headquarters_row)
            .transpose()
    }
}
