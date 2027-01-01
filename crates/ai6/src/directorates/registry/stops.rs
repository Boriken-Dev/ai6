//! A Station is on unless a person or a deploy turned it off. One that is on and silent is down,
//! and is repaired; one that is off takes no new Mission, and nobody is woken for its silence.
//!
//! One mark for each Station that is off; a later one replaces it. Without a time it holds until
//! the Station is turned on again, whatever the Station does. With one it ends by itself at that
//! time, or when the Station checks in again after it was silent ([`ends_with`]); a check-in just
//! after the call, from a Station that had not been silent, does not end it. Every time is the
//! Registry's own clock.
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

/// The mark on one Station that is off.
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct StationStop {
    /// The Station.
    pub station: String,
    /// When the mark ends, as Unix seconds of the Registry's clock; `None` until the Station is
    /// turned on.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub until: Option<f64>,
    /// Why it is off.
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
        until: Option<f64>,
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

    /// Whether the mark holds at `now`.
    #[must_use]
    pub fn in_force(&self, now: f64) -> bool {
        self.until.is_none_or(|until| until > now)
    }
}

/// Checks what a call for a mark names against the limits.
///
/// # Errors
///
/// `InvalidInput` for a Station ID that is none, an empty or oversized reason or name, a control
/// character in one, or a `length` of nothing.
pub fn check_call(
    station: &str,
    length: Option<Duration>,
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
                "turning a Station off needs a {what} of at most {} bytes, with no control character \
                 ([registry.limits.stations] stop_text_bytes)",
                limits.stop_text_bytes
            )));
        }
    }
    if length.is_some_and(|length| length.is_zero()) {
        return Err(refused(
            "a Station is turned off for a time above nothing, or for none: until it is turned on"
                .to_owned(),
        ));
    }
    Ok(())
}

/// Whether a Station that checks in at `now` was silent: it had no earlier check-in, or its last was
/// older than `dark_after`.
pub fn ends_with(previous_seen: Option<f64>, now: f64, dark_after: Duration) -> bool {
    previous_seen.is_none_or(|seen| now - seen > dark_after.as_secs_f64())
}

/// What the audit log says of turning `station` off: for how long and why, the reason cut to fit an
/// entry's 512 bytes.
pub fn audit_target(station: &str, length: Option<Duration>, reason: &str) -> String {
    let mut reason = reason.trim().to_owned();
    while reason.len() > 300 {
        reason.pop();
    }
    match length {
        Some(length) => format!("{station} for {}s: {reason}", length.as_secs()),
        None => format!("{station} until it is turned on: {reason}"),
    }
}

/// Stations that are off.
pub trait StationStopStore {
    /// Turns `station` off for `length` from the Registry's clock, or with `None` until it is
    /// turned on, replacing the mark it had, and answers what was kept.
    ///
    /// # Errors
    ///
    /// `InvalidInput` for what [`check_call`] refuses; I/O errors otherwise.
    fn stop_station(
        &self,
        station: &str,
        length: Option<Duration>,
        reason: &str,
        by: &str,
    ) -> io::Result<StationStop>;

    /// Turns `station` on, and answers the mark it had when one was in force.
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
        let dark_after = self.current_limits().stations.gone_dark_after.0;
        // One that does not read is over as soon as its Station is back.
        if ends_with(previous_seen, now, dark_after)
            && self
                .stop_file(station)
                .map_or(true, |stop| stop.is_some_and(|stop| stop.until.is_some()))
        {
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
        length: Option<Duration>,
        reason: &str,
        by: &str,
    ) -> io::Result<StationStop> {
        check_call(station, length, reason, by, &self.current_limits().stations)?;
        let _lock = self.lock()?;
        let now = unix_time()?;
        let stop = StationStop::new(
            station,
            length.map(|length| now + length.as_secs_f64()),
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
        Ok(found.filter(|stop| stop.in_force(now)))
    }

    fn station_stop(&self, station: &str) -> io::Result<Option<StationStop>> {
        validate_station_id(station)?;
        let now = unix_time()?;
        Ok(self.stop_file(station)?.filter(|stop| stop.in_force(now)))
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
            }) && stop.in_force(now)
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
        a_stop_needs_a_reason_and_a_name_and_takes_any_time_or_none,
        a_stop_lapses_at_its_time,
        a_check_in_after_silence_ends_the_stop_and_one_just_after_the_call_does_not,
        a_station_turned_off_without_a_time_stays_off_until_it_is_turned_on
    );

    const MINUTE: Duration = Duration::from_secs(60);

    fn a_stop_is_kept_per_station_replaced_and_resumed(store: &dyn Store) {
        let registry = store.handle();
        assert!(registry.station_stops().unwrap().is_empty());
        let first = registry
            .stop_station("station-a", Some(5 * MINUTE), "deploy 1", "alice")
            .unwrap();
        registry
            .stop_station("station-b", Some(MINUTE), "disk swap", "bob")
            .unwrap();
        assert!((first.until.unwrap() - first.at - 300.0).abs() < 0.001);
        assert_eq!(registry.station_stop("station-a").unwrap(), Some(first));
        // A later one replaces it.
        let later = registry
            .stop_station("station-a", Some(10 * MINUTE), "deploy 2", "carol")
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

    fn a_stop_needs_a_reason_and_a_name_and_takes_any_time_or_none(store: &dyn Store) {
        let registry = store.handle();
        let weeks = Duration::from_secs(90 * 86_400);
        let kept = registry
            .stop_station("station-a", Some(weeks), "why", "alice")
            .unwrap();
        assert!((kept.until.unwrap() - kept.at - weeks.as_secs_f64()).abs() < 0.001);
        for (station, length, reason, by) in [
            ("station-a", MINUTE, "", "alice"),
            ("station-a", MINUTE, "why", " "),
            ("station-a", MINUTE, "why\nnow", "alice"),
            ("station-a", Duration::ZERO, "why", "alice"),
            ("bad station", MINUTE, "why", "alice"),
        ] {
            let error = registry
                .stop_station(station, Some(length), reason, by)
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
            .stop_station(
                "station-a",
                Some(Duration::from_millis(300)),
                "short",
                "alice",
            )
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
            .stop_station("station-a", Some(10 * MINUTE), "deploy", "alice")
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
            .stop_station("station-c", Some(10 * MINUTE), "new", "alice")
            .unwrap();
        registry.check_in("station-c", check_in()).unwrap();
        assert_eq!(registry.station_stop("station-c").unwrap(), None);
    }

    fn a_station_turned_off_without_a_time_stays_off_until_it_is_turned_on(store: &dyn Store) {
        let registry = store.handle();
        let mut limits = (*registry.limits()).clone();
        limits.stations.gone_dark_after = crate::bounds::Seconds(Duration::from_millis(600));
        registry.set_limits(limits);
        registry.check_in("station-a", CheckIn::default()).unwrap();
        let off = registry
            .stop_station("station-a", None, "a new disk", "alice")
            .unwrap();
        assert_eq!(off.until, None);
        assert_eq!(
            registry.station_stop("station-a").unwrap(),
            Some(off.clone())
        );
        // It restarts while it is worked on: silent past the window, then back.
        sleep(Duration::from_millis(900));
        registry.check_in("station-a", CheckIn::default()).unwrap();
        assert_eq!(
            registry.station_stops().unwrap(),
            std::slice::from_ref(&off)
        );
        assert_eq!(registry.resume_station("station-a").unwrap(), Some(off));
        assert_eq!(registry.station_stop("station-a").unwrap(), None);
    }
}
