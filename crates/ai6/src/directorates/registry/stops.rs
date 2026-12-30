//! A Station stopped on purpose: a person or a deploy says "this Station is stopped until ...,
//! because ...", and until then nobody is woken for its silence.
//!
//! One mark for each Station; a later one replaces it. It ends by itself at its time, or when the
//! Station checks in again after it was silent ([`ends_with`]); a check-in just after the call,
//! from a Station that had not been silent, does not end it. Every time is the Registry's own
//! clock. The mark hides a Station's silence, so its length is bounded by `[registry.limits.stations]
//! stop_longest` and what it hides is always shown where the Station is.
//!
//! The file Registry keeps one file for each Station in `stops/`, named by the digest of its ID.

use std::fs;
use std::io;
use std::time::Duration;

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use super::limits::StationLimits;
use super::newer::{self, Kind};
use super::store::{FileRegistry, hex_digest, invalid_data, unix_time, validate_station_id};

/// The mark on one Station: stopped on purpose until `until`.
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct StationStop {
    /// The Station.
    pub station: String,
    /// When the mark ends, as Unix seconds of the Registry's clock.
    pub until: f64,
    /// Why it is stopped.
    pub reason: String,
    /// Who set it: a person, or the deploy's principal.
    pub by: String,
    /// When it was set, as Unix seconds of the Registry's clock.
    pub at: f64,
}

impl StationStop {
    /// A mark, as the Registry keeps one.
    pub fn new(
        station: impl Into<String>,
        until: f64,
        reason: impl Into<String>,
        by: impl Into<String>,
        at: f64,
    ) -> Self {
        Self {
            station: station.into(),
            until,
            reason: reason.into(),
            by: by.into(),
            at,
        }
    }
}

/// Checks what a call for a mark names against the limits.
///
/// # Errors
///
/// `InvalidInput` for a Station ID that is none, an empty or oversized reason or name, a control
/// character in one, or a `length` of nothing or past `stop_longest`, naming the limit.
pub fn check_call(
    station: &str,
    length: Duration,
    reason: &str,
    by: &str,
    limits: &StationLimits,
) -> io::Result<()> {
    validate_station_id(station)?;
    let refused = |what: String| io::Error::new(io::ErrorKind::InvalidInput, what);
    for (what, text) in [("reason", reason), ("name", by)] {
        if text.trim().is_empty()
            || text.contains(char::is_control)
            || !limits.stop_text_bytes.allows(text.len())
        {
            return Err(refused(format!(
                "a Station's stop needs a {what} of at most {} bytes, with no control character \
                 ([registry.limits.stations] stop_text_bytes)",
                limits.stop_text_bytes
            )));
        }
    }
    if length.is_zero() {
        return Err(refused(
            "a Station's stop needs a time above nothing".to_owned(),
        ));
    }
    if length > limits.stop_longest.0 {
        return Err(refused(format!(
            "a Station may be stopped on purpose for at most {} seconds \
             ([registry.limits.stations] stop_longest); {} were asked",
            limits.stop_longest.0.as_secs(),
            length.as_secs()
        )));
    }
    Ok(())
}

/// Whether a check-in at `now` ends a mark: the Station had no earlier check-in, or its last was
/// older than `dark_after`. A Station that checked in just after the call was never silent.
pub fn ends_with(previous_seen: Option<f64>, now: f64, dark_after: Duration) -> bool {
    previous_seen.is_none_or(|seen| now - seen > dark_after.as_secs_f64())
}

/// Stations stopped on purpose.
pub trait StationStopStore {
    /// Marks `station` stopped on purpose for `length` from the Registry's clock, replacing the
    /// mark it had, and answers what was kept.
    ///
    /// # Errors
    ///
    /// `InvalidInput` for what [`check_call`] refuses, a `length` past
    /// `[registry.limits.stations] stop_longest` included; I/O errors otherwise.
    fn stop_station(
        &self,
        station: &str,
        length: Duration,
        reason: &str,
        by: &str,
    ) -> io::Result<StationStop>;

    /// Ends `station`'s mark and answers it, when one was in force.
    ///
    /// # Errors
    ///
    /// `InvalidInput` for a Station ID that is none; I/O errors otherwise.
    fn resume_station(&self, station: &str) -> io::Result<Option<StationStop>>;

    /// `station`'s mark when it is in force now, on the Registry's clock.
    ///
    /// # Errors
    ///
    /// `InvalidInput` for a Station ID that is none; I/O errors otherwise.
    fn station_stop(&self, station: &str) -> io::Result<Option<StationStop>>;

    /// Every mark in force now, by Station.
    ///
    /// # Errors
    ///
    /// I/O errors.
    fn station_stops(&self) -> io::Result<Vec<StationStop>>;
}

impl FileRegistry {
    fn stops_root(&self) -> std::path::PathBuf {
        self.root.join("stops")
    }

    fn stop_path(&self, station: &str) -> std::path::PathBuf {
        self.stops_root().join(format!(
            "{}.json",
            hex_digest(&Sha256::digest(station.as_bytes()))
        ))
    }

    /// The mark of `station`, in force or not, as its file holds it.
    pub(super) fn stop_file(&self, station: &str) -> io::Result<Option<StationStop>> {
        let bytes = match fs::read(self.stop_path(station)) {
            Ok(bytes) => bytes,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
            Err(error) => return Err(error),
        };
        let stop: StationStop = newer::read(Kind::StationStop, station, &bytes)
            .map_err(|error| invalid_data(format!("invalid Station stop: {error}")))?;
        Ok((stop.station == station).then_some(stop))
    }

    /// Ends the mark of `station` when a check-in at `now` ends it. The caller holds the lock and
    /// read `previous_seen` before it wrote the check-in.
    pub(super) fn end_stop_on_check_in(
        &self,
        station: &str,
        previous_seen: Option<f64>,
        now: f64,
    ) -> io::Result<()> {
        if ends_with(
            previous_seen,
            now,
            self.current_limits().stations.gone_dark_after.0,
        ) {
            self.remove_stop(station)?;
        }
        Ok(())
    }

    /// Removes the mark of `station`, in force or not. The caller holds the lock.
    pub(super) fn remove_stop(&self, station: &str) -> io::Result<()> {
        match fs::remove_file(self.stop_path(station)) {
            Err(error) if error.kind() != io::ErrorKind::NotFound => Err(error),
            _ => Ok(()),
        }
    }
}

impl StationStopStore for FileRegistry {
    fn stop_station(
        &self,
        station: &str,
        length: Duration,
        reason: &str,
        by: &str,
    ) -> io::Result<StationStop> {
        check_call(station, length, reason, by, &self.current_limits().stations)?;
        let _lock = self.lock()?;
        let now = unix_time()?;
        let stop = StationStop::new(
            station,
            now + length.as_secs_f64(),
            reason.trim(),
            by.trim(),
            now,
        );
        let bytes = serde_json::to_vec(&stop).map_err(io::Error::other)?;
        self.write_atomic(&self.stop_path(station), &bytes)?;
        Ok(stop)
    }

    fn resume_station(&self, station: &str) -> io::Result<Option<StationStop>> {
        validate_station_id(station)?;
        let _lock = self.lock()?;
        let now = unix_time()?;
        let found = self.stop_file(station)?;
        if found.is_some() {
            fs::remove_file(self.stop_path(station))?;
        }
        Ok(found.filter(|stop| stop.until > now))
    }

    fn station_stop(&self, station: &str) -> io::Result<Option<StationStop>> {
        validate_station_id(station)?;
        let now = unix_time()?;
        Ok(self.stop_file(station)?.filter(|stop| stop.until > now))
    }

    fn station_stops(&self) -> io::Result<Vec<StationStop>> {
        let entries = match fs::read_dir(self.stops_root()) {
            Ok(entries) => entries,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
            Err(error) => return Err(error),
        };
        let now = unix_time()?;
        let mut stops = Vec::new();
        for entry in entries {
            let path = entry?.path();
            if let Some(stop) = newer::listed(Kind::StationStop, &path, |bytes| {
                Ok(newer::read::<StationStop>(
                    Kind::StationStop,
                    &newer::key_of(&path),
                    bytes,
                )?)
            }) && stop.until > now
            {
                stops.push(stop);
            }
        }
        stops.sort_by(|a, b| a.station.cmp(&b.station));
        Ok(stops)
    }
}

#[cfg(test)]
mod tests {
    use std::thread::sleep;

    use super::*;
    use crate::directorates::registry::suite::{Store, backend_tests};
    use crate::wire::CheckIn;

    backend_tests!(
        a_stop_is_kept_per_station_replaced_and_resumed,
        a_stop_is_bounded_and_needs_a_reason_and_a_name,
        a_stop_lapses_at_its_time,
        a_check_in_after_silence_ends_the_stop_and_one_just_after_the_call_does_not
    );

    const MINUTE: Duration = Duration::from_secs(60);

    fn a_stop_is_kept_per_station_replaced_and_resumed(store: &dyn Store) {
        let registry = store.handle();
        assert!(registry.station_stops().unwrap().is_empty());
        let first = registry
            .stop_station("station-a", 5 * MINUTE, "deploy 1", "alice")
            .unwrap();
        registry
            .stop_station("station-b", MINUTE, "disk swap", "bob")
            .unwrap();
        assert!((first.until - first.at - 300.0).abs() < 0.001);
        assert_eq!(registry.station_stop("station-a").unwrap(), Some(first));
        // A later one replaces it.
        let later = registry
            .stop_station("station-a", 10 * MINUTE, "deploy 2", "carol")
            .unwrap();
        let stops = registry.station_stops().unwrap();
        assert_eq!(
            stops.iter().map(|s| s.station.as_str()).collect::<Vec<_>>(),
            ["station-a", "station-b"]
        );
        assert_eq!(stops[0], later);
        assert_eq!(
            (stops[0].reason.as_str(), stops[0].by.as_str()),
            ("deploy 2", "carol")
        );
        assert_eq!(registry.resume_station("station-a").unwrap(), Some(later));
        assert_eq!(registry.resume_station("station-a").unwrap(), None);
        assert_eq!(registry.station_stop("station-a").unwrap(), None);
        assert!(registry.station_stop("station-b").unwrap().is_some());
        // A Station that is forgotten takes its mark along.
        registry.forget_station("station-b").unwrap();
        assert_eq!(registry.station_stop("station-b").unwrap(), None);
    }

    fn a_stop_is_bounded_and_needs_a_reason_and_a_name(store: &dyn Store) {
        let registry = store.handle();
        let longest = registry.limits().stations.stop_longest.0;
        let past = registry
            .stop_station(
                "station-a",
                longest + Duration::from_secs(1),
                "why",
                "alice",
            )
            .unwrap_err();
        assert_eq!(past.kind(), io::ErrorKind::InvalidInput);
        assert!(past.to_string().contains("stop_longest"), "{past}");
        registry
            .stop_station("station-a", longest, "why", "alice")
            .unwrap();
        for (station, length, reason, by) in [
            ("station-a", MINUTE, "", "alice"),
            ("station-a", MINUTE, "why", " "),
            ("station-a", MINUTE, "why\nnow", "alice"),
            ("station-a", Duration::ZERO, "why", "alice"),
            ("bad station", MINUTE, "why", "alice"),
        ] {
            let error = registry
                .stop_station(station, length, reason, by)
                .unwrap_err();
            assert_eq!(
                error.kind(),
                io::ErrorKind::InvalidInput,
                "{reason:?} {by:?}"
            );
        }
        assert_eq!(
            registry.station_stops().unwrap().len(),
            1,
            "nothing else was kept"
        );
    }

    fn a_stop_lapses_at_its_time(store: &dyn Store) {
        let registry = store.handle();
        registry
            .stop_station("station-a", Duration::from_millis(300), "short", "alice")
            .unwrap();
        assert!(registry.station_stop("station-a").unwrap().is_some());
        sleep(Duration::from_millis(900));
        assert_eq!(registry.station_stop("station-a").unwrap(), None);
        assert!(registry.station_stops().unwrap().is_empty());
    }

    fn a_check_in_after_silence_ends_the_stop_and_one_just_after_the_call_does_not(
        store: &dyn Store,
    ) {
        let registry = store.handle();
        let mut limits = (*registry.limits()).clone();
        limits.stations.gone_dark_after = crate::bounds::Seconds(Duration::from_millis(600));
        registry.set_limits(limits);
        let check_in = || CheckIn::default();
        registry.check_in("station-a", check_in()).unwrap();
        registry
            .stop_station("station-a", 10 * MINUTE, "deploy", "alice")
            .unwrap();
        // The Station's last check-ins just after the call: it was not silent.
        registry.check_in("station-a", check_in()).unwrap();
        assert!(registry.station_stop("station-a").unwrap().is_some());
        // Silent past the window, then back.
        sleep(Duration::from_millis(900));
        assert!(
            registry.station_stop("station-a").unwrap().is_some(),
            "silence ends nothing"
        );
        registry.check_in("station-a", check_in()).unwrap();
        assert_eq!(registry.station_stop("station-a").unwrap(), None);
        // A Station never heard from has been silent.
        registry
            .stop_station("station-c", 10 * MINUTE, "new", "alice")
            .unwrap();
        registry.check_in("station-c", check_in()).unwrap();
        assert_eq!(registry.station_stop("station-c").unwrap(), None);
    }
}
