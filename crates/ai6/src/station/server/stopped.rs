//! Stations stopped on purpose, as the code that answers silence reads them.
//!
//! A person or a deploy said the Station is stopped until a time, for a reason
//! ([`StationStopStore`](crate::directorates::registry::stops::StationStopStore)), so until that
//! time nobody is woken for its silence: M's dark event, the stuck-charge notices of the charges
//! it held, M's `station_heal`, the Headquarters' Report of a verifying Mission on it and the
//! recovery of a Mission's lapsed lease all pass it over. The mark ends at its time or when the
//! Station checks in after it was silent, and from that moment everything is as it was. One clock:
//! the Registry's decides what is in force. A mark the Registry cannot read is none, so a failure
//! never hides a silence.

use std::collections::BTreeMap;

use super::DaemonState;
use crate::directorates::registry::stops::StationStop;

/// The marks in force, by Station.
pub(in crate::station::server) fn marks(state: &DaemonState) -> BTreeMap<String, StationStop> {
    state
        .intake
        .station_stops()
        .unwrap_or_default()
        .into_iter()
        .map(|stop| (stop.station.clone(), stop))
        .collect()
}

/// What a Station stopped on purpose is told, in the words every place uses.
pub(in crate::station::server) fn said(stop: &StationStop) -> String {
    crate::wire::StationStopped::from(stop.clone()).line()
}
