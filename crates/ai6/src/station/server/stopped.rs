//! Stations stopped on purpose, as the code that answers silence reads them.
//!
//! A person or a deploy said the Station is stopped until a time, for a reason
//! ([`StationStopStore`](crate::directorates::registry::stops::StationStopStore)), so until that
//! time nobody is woken for its silence: M's dark event, the notices of the charges it no longer
//! keeps, M's `station_heal`, the Headquarters' Report of a verifying Mission on it and the
//! recovery of a Mission's lapsed lease pass it over. Nothing else of the Station is passed over:
//! what went wrong before its last check-in is no silence ([`Stopped::silent_since`]). The mark ends
//! at its time or when the Station checks in after it was silent, and from that moment everything
//! is as it was. The Registry's clock decides what is in force. A mark or a check-in the Registry
//! cannot read is none, so a failure never hides a silence.

use std::collections::BTreeMap;
use std::time::Duration;

use super::recovery::another_could_take;
use super::{DaemonState, unix_now};
use crate::directorates::registry::stops::StationStop;
use crate::directorates::registry::store::Lease;

/// The marks in force, with when each marked Station last checked in.
#[derive(Default)]
pub(in crate::station::server) struct Stopped {
    marks: BTreeMap<String, StationStop>,
    seen: BTreeMap<String, f64>,
}

impl Stopped {
    /// Reads the marks, and the check-ins only when there is one.
    pub(in crate::station::server) fn read(state: &DaemonState) -> Self {
        let marks: BTreeMap<String, StationStop> = state
            .intake
            .station_stops()
            .unwrap_or_default()
            .into_iter()
            .map(|stop| (stop.station.clone(), stop))
            .collect();
        if marks.is_empty() {
            return Self::default();
        }
        let Ok(stations) = state.intake.stations(Duration::MAX) else {
            return Self::default();
        };
        let seen = stations
            .iter()
            .filter(|record| marks.contains_key(record.station()))
            .map(|record| (record.station().to_owned(), record.seen()))
            .collect();
        Self { marks, seen }
    }

    /// The mark of `station`, when it is in force.
    pub(in crate::station::server) fn mark(&self, station: &str) -> Option<&StationStop> {
        self.marks.get(station)
    }

    /// Whether what went wrong at `since` (Unix seconds) is the silence of a marked Station: it has
    /// not checked in after it. A Station that has is running, marked or not, and its faults are
    /// everybody's to see.
    pub(in crate::station::server) fn silent_since(&self, station: &str, since: f64) -> bool {
        self.marks.contains_key(station) && self.seen.get(station).is_none_or(|seen| *seen <= since)
    }

    /// Whether the lapsed `lease` stays with its Station, which is stopped on purpose: for
    /// `[registry.limits.stations] stop_keeps_work` after it lapsed, and past that for as long as no
    /// other Station could go on with its Mission.
    pub(in crate::station::server) fn keeps(&self, state: &DaemonState, lease: &Lease) -> bool {
        self.silent_since(lease.station(), lease.expires())
            && (state
                .intake
                .limits()
                .stations
                .stop_keeps_work
                .allows_secs(unix_now() - lease.expires())
                || !another_could_take(state, lease))
    }
}

/// Renews the Mission leases this Station still holds when it starts again within a stop on purpose,
/// before its first check-in: that check-in ends the mark, and the Headquarters, which left the
/// lapsed leases to this Station until then, would recover them before the first round here.
pub(in crate::station::server) fn take_up(state: &DaemonState) {
    let station = state.station_id.as_str();
    if !matches!(state.intake.station_stop(station), Ok(Some(_))) {
        return;
    }
    for lease in state.intake.expired().unwrap_or_default() {
        if lease.station() == station
            && let Err(error) = state
                .intake
                .renew(lease.key(), station, state.mission_lease())
        {
            tracing::warn!(%error, "Mission lease {:?} not taken up again", lease.key());
        }
    }
}

/// What a Station stopped on purpose is told, in the words every place uses.
#[cfg(feature = "cables-mcp")]
pub(in crate::station::server) fn said(stop: &StationStop) -> String {
    crate::wire::StationStopped::from(stop.clone()).line()
}
