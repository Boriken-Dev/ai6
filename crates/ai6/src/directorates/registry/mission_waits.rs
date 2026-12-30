//! Why a Mission waits, and until when: kept beside its brief, so that a Station started again
//! holds a failed start back as long as it would have, and whoever reads the Registry can say why
//! nothing took a queued brief.
//!
//! One wait for each Mission and [kind](MissionWaitKind); a later one replaces it. It is of one
//! round of the Mission (its brief's `created`): a standing Mission's next window is another, and
//! what an earlier one waited for is not said of it. A wait goes with its Mission.
//!
//! The file Registry keeps one file for each in `mission-waits/`, named by the Mission's ID and the
//! kind.

use std::fs;
use std::io;

use serde::{Deserialize, Serialize};

use super::newer::{self, Kind};
use super::store::{
    Brief, FileRegistry, invalid_data, unix_time, validate_registry_key, validate_station_id,
};
use crate::bounds::Limit;

/// What a Mission waits for.
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MissionWaitKind {
    /// A Station to take its brief: Headquarters says why none did.
    Placement,
    /// The next try of a start that failed, on the Station that holds it.
    Start,
}

impl MissionWaitKind {
    /// Every kind.
    pub const ALL: [Self; 2] = [Self::Placement, Self::Start];

    /// The kind's name, as the Registry keeps it.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Placement => "placement",
            Self::Start => "start",
        }
    }

    #[cfg(any(feature = "sqlite", feature = "postgres"))]
    pub(super) fn named(name: &str) -> io::Result<Self> {
        Self::ALL
            .into_iter()
            .find(|kind| kind.as_str() == name)
            .ok_or_else(|| invalid_data(format!("{name:?} is no kind of Mission wait")))
    }
}

/// Why one Mission waits.
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MissionWait {
    /// The Mission.
    pub mission_id: String,
    /// What it waits for.
    pub kind: MissionWaitKind,
    /// The Station that said so.
    pub station: String,
    /// Its brief's `created`, which tells this wait from one of an earlier window.
    pub round: String,
    /// The reason, for a person who may read the Mission: no secret, and nothing of an Operation
    /// other than its own.
    pub reason: String,
    /// Failed tries in a row.
    pub failures: u32,
    /// When it is tried again, in Unix seconds of the Station's clock; `None` when no time is set.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub until: Option<f64>,
    /// When it was last said, in Unix seconds of the Registry's clock, which stamps it.
    pub at: f64,
}

impl MissionWait {
    /// A wait of `mission_id` for `reason`, as `station` says.
    pub fn new(
        mission_id: impl Into<String>,
        kind: MissionWaitKind,
        station: impl Into<String>,
        round: impl Into<String>,
        reason: impl Into<String>,
    ) -> Self {
        Self {
            mission_id: mission_id.into(),
            kind,
            station: station.into(),
            round: round.into(),
            reason: reason.into(),
            failures: 0,
            until: None,
            at: 0.0,
        }
    }

    /// The failed tries in a row, and when the next one is: `None` when a person has to act first.
    #[must_use]
    pub fn tried(mut self, failures: u32, until: impl Into<Option<f64>>) -> Self {
        self.failures = failures;
        self.until = until.into();
        self
    }

    /// Checks what names it, and cuts its reason to `text`.
    pub(super) fn checked(&self, text: Limit) -> io::Result<Self> {
        validate_registry_key(&self.mission_id)?;
        validate_station_id(&self.station)?;
        let mut kept = self.clone();
        let mut end = text.or_max().min(kept.reason.len());
        while !kept.reason.is_char_boundary(end) {
            end -= 1;
        }
        kept.reason.truncate(end);
        Ok(kept)
    }
}

/// Why Missions wait.
pub trait MissionWaitStore {
    /// Keeps `wait` in place of the one its Mission had of that kind. Its reason is cut to
    /// `[registry.limits.timeline] text_bytes`.
    ///
    /// # Errors
    ///
    /// `InvalidInput` for a Mission or Station ID that is none; I/O errors otherwise.
    fn keep_mission_wait(&self, wait: &MissionWait) -> io::Result<()>;

    /// The wait of `kind` of `mission_id`.
    ///
    /// # Errors
    ///
    /// `InvalidInput` for a Mission ID that is none; I/O errors otherwise.
    fn mission_wait(
        &self,
        mission_id: &str,
        kind: MissionWaitKind,
    ) -> io::Result<Option<MissionWait>>;

    /// The waits of `kind` that `station` said, by Mission.
    ///
    /// # Errors
    ///
    /// `InvalidInput` for a Station ID that is none; I/O errors otherwise.
    fn station_mission_waits(
        &self,
        station: &str,
        kind: MissionWaitKind,
    ) -> io::Result<Vec<MissionWait>>;

    /// Ends the wait of `kind` of `mission_id` that `station` said, and answers whether there was
    /// one: what another Station has said since stays.
    ///
    /// # Errors
    ///
    /// `InvalidInput` for a Mission or Station ID that is none; I/O errors otherwise.
    fn end_mission_wait(
        &self,
        mission_id: &str,
        kind: MissionWaitKind,
        station: &str,
    ) -> io::Result<bool>;
}

/// Why no Station has taken `brief`, as Headquarters last said of this round of it: `None` when
/// nothing is kept, or only what an earlier window waited for.
///
/// # Errors
///
/// Returns an error when the Registry cannot be read.
pub fn unplaced_reason<R: MissionWaitStore + ?Sized>(
    registry: &R,
    brief: &Brief,
) -> io::Result<Option<String>> {
    Ok(registry
        .mission_wait(&brief.key(), MissionWaitKind::Placement)?
        .filter(|wait| wait.round == brief.created)
        .map(|wait| wait.reason))
}

impl FileRegistry {
    fn mission_waits_root(&self) -> std::path::PathBuf {
        self.root.join("mission-waits")
    }

    fn mission_wait_path(&self, mission_id: &str, kind: MissionWaitKind) -> std::path::PathBuf {
        self.mission_waits_root()
            .join(format!("{mission_id}.{}.json", kind.as_str()))
    }

    fn mission_wait_file(
        &self,
        mission_id: &str,
        kind: MissionWaitKind,
    ) -> io::Result<Option<MissionWait>> {
        match fs::read(self.mission_wait_path(mission_id, kind)) {
            Ok(bytes) => newer::read(Kind::MissionWait, mission_id, &bytes)
                .map(Some)
                .map_err(|error| invalid_data(format!("invalid Mission wait: {error}"))),
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
            Err(error) => Err(error),
        }
    }

    /// Removes what is kept of why `mission_id` waited. The caller holds the lock.
    pub(super) fn purge_mission_waits_locked(&self, mission_id: &str) -> io::Result<u64> {
        let mut removed = 0;
        for kind in MissionWaitKind::ALL {
            match fs::remove_file(self.mission_wait_path(mission_id, kind)) {
                Ok(()) => removed += 1,
                Err(error) if error.kind() == io::ErrorKind::NotFound => {}
                Err(error) => return Err(error),
            }
        }
        Ok(removed)
    }
}

impl MissionWaitStore for FileRegistry {
    fn keep_mission_wait(&self, wait: &MissionWait) -> io::Result<()> {
        let mut kept = wait.checked(self.current_limits().timeline.text_bytes)?;
        let _lock = self.lock()?;
        kept.at = unix_time()?;
        let bytes = serde_json::to_vec(&kept).map_err(io::Error::other)?;
        self.write_atomic(&self.mission_wait_path(&kept.mission_id, kept.kind), &bytes)
    }

    fn mission_wait(
        &self,
        mission_id: &str,
        kind: MissionWaitKind,
    ) -> io::Result<Option<MissionWait>> {
        validate_registry_key(mission_id)?;
        self.mission_wait_file(mission_id, kind)
    }

    fn station_mission_waits(
        &self,
        station: &str,
        kind: MissionWaitKind,
    ) -> io::Result<Vec<MissionWait>> {
        validate_station_id(station)?;
        let entries = match fs::read_dir(self.mission_waits_root()) {
            Ok(entries) => entries,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
            Err(error) => return Err(error),
        };
        let mut waits = Vec::new();
        for entry in entries {
            // One that ended since the listing, or cannot be read, hides no other.
            let path = entry?.path();
            if let Some(wait) = newer::listed(Kind::MissionWait, &path, |bytes| {
                Ok(newer::read::<MissionWait>(
                    Kind::MissionWait,
                    &newer::key_of(&path),
                    bytes,
                )?)
            }) && wait.kind == kind
                && wait.station == station
            {
                waits.push(wait);
            }
        }
        waits.sort_by(|a, b| a.mission_id.cmp(&b.mission_id));
        Ok(waits)
    }

    fn end_mission_wait(
        &self,
        mission_id: &str,
        kind: MissionWaitKind,
        station: &str,
    ) -> io::Result<bool> {
        validate_registry_key(mission_id)?;
        validate_station_id(station)?;
        let _lock = self.lock()?;
        let own = self
            .mission_wait_file(mission_id, kind)?
            .is_some_and(|wait| wait.station == station);
        if own {
            fs::remove_file(self.mission_wait_path(mission_id, kind))?;
        }
        Ok(own)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::directorates::registry::suite::{Store, backend_tests};

    backend_tests!(
        a_wait_is_kept_per_mission_and_kind_replaced_and_ended_by_who_said_it,
        a_wait_outlives_the_handle_that_wrote_it,
        a_wait_is_bounded_and_names_a_mission_and_a_station
    );

    const START: MissionWaitKind = MissionWaitKind::Start;
    const PLACEMENT: MissionWaitKind = MissionWaitKind::Placement;

    fn wait(mission: &str, kind: MissionWaitKind, station: &str, reason: &str) -> MissionWait {
        MissionWait::new(mission, kind, station, "deps@1", reason)
    }

    fn a_wait_is_kept_per_mission_and_kind_replaced_and_ended_by_who_said_it(store: &dyn Store) {
        let registry = store.handle();
        assert_eq!(registry.mission_wait("m-1", START).unwrap(), None);
        assert!(
            registry
                .station_mission_waits("a", START)
                .unwrap()
                .is_empty()
        );
        let until = 1_800_000_123.456_789;
        for (mission, station) in [("m-2", "a"), ("m-1", "a"), ("m-3", "b")] {
            registry
                .keep_mission_wait(&wait(mission, START, station, "no harness").tried(3, until))
                .unwrap();
        }
        registry
            .keep_mission_wait(&wait("m-1", PLACEMENT, "hq", "no Station has Agent 007"))
            .unwrap();

        let start = registry.mission_wait("m-1", START).unwrap().unwrap();
        assert_eq!((start.failures, start.until), (3, Some(until)));
        assert_eq!(
            (start.reason.as_str(), start.round.as_str()),
            ("no harness", "deps@1")
        );
        assert!(start.at > 1_700_000_000.0, "the Registry stamps it");
        let placement = registry.mission_wait("m-1", PLACEMENT).unwrap().unwrap();
        assert_eq!((placement.failures, placement.until), (0, None));
        let of = |station| {
            let waits = registry.station_mission_waits(station, START).unwrap();
            waits.into_iter().map(|w| w.mission_id).collect::<Vec<_>>()
        };
        assert_eq!(of("a"), ["m-1", "m-2"]);
        assert_eq!(of("b"), ["m-3"]);

        // A later one replaces it, another Station's too.
        registry
            .keep_mission_wait(&wait("m-1", START, "b", "no PATH").tried(1, until + 9.0))
            .unwrap();
        assert!(!registry.end_mission_wait("m-1", START, "a").unwrap());
        let later = registry.mission_wait("m-1", START).unwrap().unwrap();
        assert_eq!((later.reason.as_str(), later.failures), ("no PATH", 1));
        assert!(registry.end_mission_wait("m-1", START, "b").unwrap());
        assert!(!registry.end_mission_wait("m-1", START, "b").unwrap());
        assert_eq!(registry.mission_wait("m-1", START).unwrap(), None);
        assert!(registry.mission_wait("m-1", PLACEMENT).unwrap().is_some());
    }

    fn a_wait_outlives_the_handle_that_wrote_it(store: &dyn Store) {
        let kept = wait("m-1", START, "a", "no harness").tried(2, 1_800_000_000.5);
        store.handle().keep_mission_wait(&kept).unwrap();
        let read = store.handle().mission_wait("m-1", START).unwrap().unwrap();
        assert_eq!(MissionWait { at: 0.0, ..read }, kept);
    }

    fn a_wait_is_bounded_and_names_a_mission_and_a_station(store: &dyn Store) {
        let registry = store.handle();
        let room = registry.limits().timeline.text_bytes.or_max();
        registry
            .keep_mission_wait(&wait("m-1", START, "a", &"é".repeat(room)))
            .unwrap();
        let kept = registry.mission_wait("m-1", START).unwrap().unwrap();
        assert!(kept.reason.len() <= room && kept.reason.len() + 2 > room);
        for bad in [
            wait("../m", START, "a", "why"),
            wait("m-2", START, "bad station", "why"),
        ] {
            let error = registry.keep_mission_wait(&bad).unwrap_err();
            assert_eq!(error.kind(), io::ErrorKind::InvalidInput);
        }
    }
}
