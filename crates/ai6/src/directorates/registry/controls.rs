//! Controls: the operator's cancel, retry, resume and interrupt requests, queued for the
//! Station that acts on them.
//!
//! The gateway keeps the queue in memory for speed and writes every change here, so a gateway
//! that restarts takes up the queue where it stood: `controls/CONTROL_ID.json`.

use std::fs;
use std::io;
use std::path::PathBuf;

use serde::{Deserialize, Serialize};

use super::newer::{self, Kind};
use super::store::{FileRegistry, invalid_data, validate_registry_key};

/// One control and what became of it, as the gateway keeps it. Times are Unix seconds.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ControlRecord {
    /// Identity of the control.
    pub control_id: String,
    /// The Operation the requester was authorized for.
    pub operation: String,
    /// The Mission acted on.
    pub mission: String,
    /// The Run the Station was told to expect, when known.
    #[serde(default)]
    pub run: Option<String>,
    /// The Run the requester named, which a repeated request must name again.
    #[serde(default)]
    pub asked_run: Option<String>,
    /// `cancel`, `retry`, `resume`, `interrupt`, `drop`, `reload` or `retake`.
    pub action: String,
    /// The Agent a retry is given to.
    #[serde(default)]
    pub agent: Option<String>,
    /// The message a resume carries.
    #[serde(default)]
    pub message: Option<String>,
    /// The Station asked to act.
    pub station: String,
    /// `queued`, `delivered`, `applied`, `rejected`, `expired_undelivered` or
    /// `expired_unanswered`.
    pub status: String,
    /// The Mission's state the Station reported afterwards.
    #[serde(default)]
    pub state: Option<String>,
    /// Why the Station rejected it.
    #[serde(default)]
    pub reason: Option<String>,
    /// The person who asked.
    pub requested_by: String,
    /// When it was asked for.
    pub requested_at: f64,
    /// When it was applied, rejected or expired.
    #[serde(default)]
    pub finished_at: Option<f64>,
    /// When the Station took it; `None` while it is queued, and again once a restart handed it
    /// back to the queue.
    #[serde(default)]
    pub delivered_at: Option<f64>,
    /// When the Station reported it applied.
    #[serde(default)]
    pub applied_at: Option<f64>,
    /// The requester's idempotency key.
    pub idempotency_key: String,
    /// The requester as the gateway identifies them, the scope of the idempotency key.
    pub actor: String,
}

impl ControlRecord {
    /// Whether no Station has finished it: queued or delivered.
    pub fn is_open(&self) -> bool {
        is_open_status(&self.status)
    }

    /// This control as it stands once it waited out `[controls] ttl` at `at`, or `None` when a
    /// Station has finished it already. A control still `queued` was never taken
    /// (`expired_undelivered`, naming the Station and when it last checked in, `station_seen`);
    /// one `delivered` was taken and never answered (`expired_unanswered`). Decide it from the
    /// record the Registry holds, inside the change that writes it, so a control taken at
    /// another gateway is not called undelivered.
    pub fn expired(&self, at: f64, station_seen: Option<f64>) -> Option<ControlRecord> {
        use crate::wire::controls::{EXPIRED_UNANSWERED, EXPIRED_UNDELIVERED};
        if !self.is_open() {
            return None;
        }
        let (status, reason) = if self.status == "queued" {
            let seen = station_seen.map_or_else(
                || "it has no check-in on record".to_owned(),
                |seen| {
                    format!(
                        "its last check-in was {:.0} s before it expired",
                        (at - seen).max(0.0)
                    )
                },
            );
            (
                EXPIRED_UNDELIVERED,
                format!("Station {} never took it; {seen}", self.station),
            )
        } else {
            let after = self.delivered_at.map_or_else(String::new, |taken| {
                format!(
                    " {:.0} s after it was asked",
                    (taken - self.requested_at).max(0.0)
                )
            });
            (
                EXPIRED_UNANSWERED,
                format!("Station {} took it{after} and never answered", self.station),
            )
        };
        Some(ControlRecord {
            status: status.to_owned(),
            reason: Some(reason),
            finished_at: Some(at),
            ..self.clone()
        })
    }

    /// Checks the record is storable.
    ///
    /// # Errors
    ///
    /// `InvalidInput` for a control id that is not a Registry key, or a time that is not
    /// finite.
    pub fn validate(&self) -> io::Result<()> {
        validate_registry_key(&self.control_id)?;
        if !self.requested_at.is_finite()
            || self.finished_at.is_some_and(|at| !at.is_finite())
            || self.delivered_at.is_some_and(|at| !at.is_finite())
            || self.applied_at.is_some_and(|at| !at.is_finite())
        {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "a control needs finite times",
            ));
        }
        Ok(())
    }
}

pub(super) fn is_open_status(status: &str) -> bool {
    matches!(status, "queued" | "delivered")
}

/// What a change made to a control comes to.
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub enum ControlChange {
    /// Leave the control as it is.
    Keep,
    /// Write this record in its place.
    Put(Box<ControlRecord>),
}

/// A change to one control: sees the record held under the id, if any, and says what to do.
pub type ControlEdit<'a> = dyn FnMut(Option<&ControlRecord>) -> io::Result<ControlChange> + 'a;

/// Controls: the operator's requests of Stations, kept across a gateway restart and shared by the
/// gateways on one Registry.
pub trait ControlStore {
    /// Runs `edit` on the control `id` as the only writer, and writes what it answers: a status
    /// change made from what was read is never made from a record already replaced, whichever
    /// gateway replaced it. Returns the record now held and the revision of the write that made
    /// it (`None` when there is none). `edit` may be asked more than once for one call (a change that
    /// leaves the record as it is writes nothing, and one to make is decided again under the write), so
    /// what it reports it reports on every call.
    ///
    /// # Errors
    ///
    /// `InvalidInput` for an id that is not a Registry key or a record that is not storable;
    /// what `edit` answers; I/O errors otherwise.
    fn update_control(
        &self,
        id: &str,
        edit: &mut ControlEdit<'_>,
    ) -> io::Result<Option<(ControlRecord, u64)>>;

    /// The controls, of any status, written after the revision `since` (0 for every one), as the
    /// record and the revision of the write that made it, oldest write first, at most `limit` of
    /// them. A reader that keeps a copy asks again with the greatest revision it was given.
    ///
    /// # Errors
    ///
    /// I/O errors.
    fn controls_since(&self, since: u64, limit: usize) -> io::Result<Vec<(ControlRecord, u64)>>;

    /// Stores a control, replacing the one with the same `control_id`.
    ///
    /// # Errors
    ///
    /// `InvalidInput` for a record that is not storable ([`ControlRecord::validate`]); I/O
    /// errors otherwise.
    fn put_control(&self, control: &ControlRecord) -> io::Result<()>;

    /// The controls `station` has not finished (`queued` or `delivered`), oldest first.
    /// Unreadable records are skipped.
    ///
    /// # Errors
    ///
    /// I/O errors.
    fn open_controls(&self, station: &str) -> io::Result<Vec<ControlRecord>>;

    /// Every control no Station has finished, oldest first.
    ///
    /// # Errors
    ///
    /// I/O errors.
    fn all_open_controls(&self) -> io::Result<Vec<ControlRecord>>;

    /// One control by id.
    ///
    /// # Errors
    ///
    /// `InvalidInput` for an id that is not a Registry key; I/O errors otherwise.
    fn control(&self, id: &str) -> io::Result<Option<ControlRecord>>;

    /// Forgets the controls finished before `finished_before` (Unix seconds) and returns how
    /// many.
    ///
    /// # Errors
    ///
    /// I/O errors.
    fn forget_controls(&self, finished_before: f64) -> io::Result<usize>;
}

pub(super) fn parse_control(bytes: &[u8]) -> io::Result<ControlRecord> {
    let control: ControlRecord = serde_json::from_slice(bytes)
        .map_err(|error| invalid_data(format!("invalid control: {error}")))?;
    control
        .validate()
        .map_err(|error| invalid_data(error.to_string()))?;
    Ok(control)
}

pub(super) fn oldest_first(controls: &mut [ControlRecord]) {
    controls.sort_by(|left, right| {
        left.requested_at
            .total_cmp(&right.requested_at)
            .then_with(|| left.control_id.cmp(&right.control_id))
    });
}

/// A control as the file Registry writes it, with the revision of the write that made it.
#[derive(Serialize, Deserialize)]
struct Stored {
    revision: u64,
    record: ControlRecord,
}

/// A control file read as a record and its revision; one written without a revision has 0.
fn parse_stored(bytes: &[u8]) -> io::Result<(ControlRecord, u64)> {
    match serde_json::from_slice::<Stored>(bytes) {
        Ok(stored) => {
            stored
                .record
                .validate()
                .map_err(|error| invalid_data(error.to_string()))?;
            Ok((stored.record, stored.revision))
        }
        Err(_) => parse_control(bytes).map(|record| (record, 0)),
    }
}

impl FileRegistry {
    fn controls_root(&self) -> PathBuf {
        self.root.join("controls")
    }

    fn control_path(&self, id: &str) -> PathBuf {
        self.controls_root().join(format!("{id}.json"))
    }

    fn read_stored_controls(&self) -> io::Result<Vec<(ControlRecord, u64)>> {
        let entries = match fs::read_dir(self.controls_root()) {
            Ok(entries) => entries,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
            Err(error) => return Err(error),
        };
        let mut controls = Vec::new();
        for entry in entries {
            let path = entry?.path();
            if let Some((control, revision)) = newer::listed(Kind::Control, &path, parse_stored)
                && path.file_stem().and_then(|stem| stem.to_str())
                    == Some(control.control_id.as_str())
            {
                controls.push((control, revision));
            }
        }
        Ok(controls)
    }

    fn read_controls(&self) -> io::Result<Vec<ControlRecord>> {
        let mut controls: Vec<ControlRecord> = self
            .read_stored_controls()?
            .into_iter()
            .map(|(control, _)| control)
            .collect();
        oldest_first(&mut controls);
        Ok(controls)
    }

    /// Writes `control` under the next revision; the caller holds the directory lock.
    fn write_control(&self, control: &ControlRecord) -> io::Result<u64> {
        control.validate()?;
        let revision = self.next_revision()?;
        let bytes = serde_json::to_vec(&Stored {
            revision,
            record: control.clone(),
        })
        .map_err(io::Error::other)?;
        self.write_atomic(&self.control_path(&control.control_id), &bytes)?;
        Ok(revision)
    }
}

impl ControlStore for FileRegistry {
    fn update_control(
        &self,
        id: &str,
        edit: &mut ControlEdit<'_>,
    ) -> io::Result<Option<(ControlRecord, u64)>> {
        validate_registry_key(id)?;
        let _lock = self.lock()?;
        let held = match fs::read(self.control_path(id)) {
            Ok(bytes) => parse_stored(&bytes).ok(),
            Err(error) if error.kind() == io::ErrorKind::NotFound => None,
            Err(error) => return Err(error),
        };
        match edit(held.as_ref().map(|(record, _)| record))? {
            ControlChange::Keep => Ok(held),
            ControlChange::Put(record) => {
                if record.control_id != id {
                    return Err(io::Error::new(
                        io::ErrorKind::InvalidInput,
                        "a control is written under its own id",
                    ));
                }
                let revision = self.write_control(&record)?;
                Ok(Some((*record, revision)))
            }
        }
    }

    fn controls_since(&self, since: u64, limit: usize) -> io::Result<Vec<(ControlRecord, u64)>> {
        // Records are replaced whole, so the scan needs no lock; it reads the directory, which
        // serves gateways on one host.
        let mut moved = self.read_stored_controls()?;
        moved.retain(|(_, revision)| *revision > since || since == 0);
        moved.sort_by(|(left, a), (right, b)| {
            a.cmp(b)
                .then_with(|| left.control_id.cmp(&right.control_id))
        });
        moved.truncate(limit);
        Ok(moved)
    }

    fn put_control(&self, control: &ControlRecord) -> io::Result<()> {
        control.validate()?;
        let _lock = self.lock()?;
        self.write_control(control).map(|_| ())
    }

    fn open_controls(&self, station: &str) -> io::Result<Vec<ControlRecord>> {
        let mut controls = self.read_controls()?;
        controls.retain(|control| control.is_open() && control.station == station);
        Ok(controls)
    }

    fn all_open_controls(&self) -> io::Result<Vec<ControlRecord>> {
        let mut controls = self.read_controls()?;
        controls.retain(ControlRecord::is_open);
        Ok(controls)
    }

    fn control(&self, id: &str) -> io::Result<Option<ControlRecord>> {
        validate_registry_key(id)?;
        match fs::read(self.controls_root().join(format!("{id}.json"))) {
            Ok(bytes) => parse_stored(&bytes).map(|(record, _)| Some(record)),
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
            Err(error) => Err(error),
        }
    }

    fn forget_controls(&self, finished_before: f64) -> io::Result<usize> {
        let _lock = self.lock()?;
        let mut forgotten = 0;
        for control in self.read_controls()? {
            if control.finished_at.is_some_and(|at| at < finished_before) {
                fs::remove_file(
                    self.controls_root()
                        .join(format!("{}.json", control.control_id)),
                )?;
                forgotten += 1;
            }
        }
        Ok(forgotten)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::directorates::registry::suite::{Store, TestRegistry, backend_tests};

    backend_tests!(
        a_control_is_kept_until_finished_and_then_forgotten,
        controls_are_read_by_revision_and_a_status_changes_by_compare,
        of_many_claimants_of_one_control_exactly_one_wins,
        a_control_expires_as_the_registry_holds_it_when_the_write_is_made,
        an_unreadable_control_is_refused_by_the_parser
    );

    fn control(id: &str, station: &str, status: &str, at: f64) -> ControlRecord {
        ControlRecord {
            control_id: id.to_owned(),
            operation: "G".to_owned(),
            mission: "m-1".to_owned(),
            run: Some("run-1".to_owned()),
            asked_run: None,
            action: "cancel".to_owned(),
            agent: None,
            message: None,
            station: station.to_owned(),
            status: status.to_owned(),
            state: None,
            reason: None,
            requested_by: "ada".to_owned(),
            requested_at: at,
            finished_at: (!is_open_status(status)).then_some(at + 1.0),
            delivered_at: None,
            applied_at: None,
            idempotency_key: format!("key-{id}"),
            actor: "person:ada".to_owned(),
        }
    }

    fn a_control_is_kept_until_finished_and_then_forgotten(store: &dyn Store) {
        let registry = store.handle();
        assert!(registry.all_open_controls().unwrap().is_empty());
        registry
            .put_control(&control("c2", "worker", "queued", 20.0))
            .unwrap();
        registry
            .put_control(&control("c1", "worker", "delivered", 10.0))
            .unwrap();
        registry
            .put_control(&control("c3", "other", "queued", 30.0))
            .unwrap();
        registry
            .put_control(&control("c4", "worker", "applied", 5.0))
            .unwrap();

        let ids = |controls: Vec<ControlRecord>| {
            controls
                .into_iter()
                .map(|control| control.control_id)
                .collect::<Vec<_>>()
        };
        assert_eq!(ids(registry.open_controls("worker").unwrap()), ["c1", "c2"]);
        assert_eq!(
            ids(registry.all_open_controls().unwrap()),
            ["c1", "c2", "c3"]
        );
        // The same id again replaces the record.
        registry
            .put_control(&control("c2", "worker", "applied", 20.0))
            .unwrap();
        assert_eq!(registry.control("c2").unwrap().unwrap().status, "applied");
        assert_eq!(ids(registry.open_controls("worker").unwrap()), ["c1"]);
        assert_eq!(registry.control("nope").unwrap(), None);

        assert_eq!(registry.forget_controls(22.0).unwrap(), 2);
        assert!(registry.control("c4").unwrap().is_none());
        assert!(registry.control("c1").unwrap().is_some(), "still open");
        assert!(
            registry
                .put_control(&control("../x", "w", "queued", 1.0))
                .is_err()
        );
    }

    fn controls_are_read_by_revision_and_a_status_changes_by_compare(store: &dyn Store) {
        let registry = store.handle();
        assert!(registry.controls_since(0, 10).unwrap().is_empty());
        registry
            .put_control(&control("c1", "worker", "queued", 10.0))
            .unwrap();
        registry
            .put_control(&control("c2", "worker", "queued", 20.0))
            .unwrap();
        let all = registry.controls_since(0, 10).unwrap();
        let ids: Vec<_> = all.iter().map(|(c, _)| c.control_id.as_str()).collect();
        assert_eq!(ids, ["c1", "c2"], "in the order they were written");
        assert!(all[0].1 < all[1].1);
        let seen = all[1].1;
        assert!(registry.controls_since(seen, 10).unwrap().is_empty());
        assert_eq!(registry.controls_since(0, 1).unwrap().len(), 1, "a page");

        // A finished control is read as well: a reader learns an outcome by the same read.
        let claim = |handle: &dyn TestRegistry| {
            let mut won = false;
            let held = handle
                .update_control("c1", &mut |held| {
                    let Some(held) = held else {
                        return Ok(ControlChange::Keep);
                    };
                    if held.status != "queued" {
                        return Ok(ControlChange::Keep);
                    }
                    won = true;
                    let mut next = held.clone();
                    next.status = "delivered".to_owned();
                    Ok(ControlChange::Put(Box::new(next)))
                })
                .unwrap();
            (won, held)
        };
        let (won, held) = claim(registry.as_ref());
        assert!(won);
        let (record, revision) = held.unwrap();
        assert_eq!(record.status, "delivered");
        assert!(revision > seen, "a change is a newer write");
        let moved = registry.controls_since(seen, 10).unwrap();
        assert_eq!(moved.len(), 1);
        assert_eq!(moved[0].0.control_id, "c1");
        assert_eq!(moved[0].1, revision);
        let (again, held) = claim(registry.as_ref());
        assert!(!again, "what was taken is not taken twice");
        assert_eq!(
            held.unwrap().1,
            revision,
            "and a kept record keeps its revision"
        );
        assert_eq!(registry.controls_since(seen, 10).unwrap().len(), 1);
        assert!(
            registry
                .update_control("nope", &mut |held| {
                    assert!(held.is_none());
                    Ok(ControlChange::Keep)
                })
                .unwrap()
                .is_none()
        );
        assert!(
            registry
                .update_control("c1", &mut |_| {
                    Ok(ControlChange::Put(Box::new(control(
                        "c2", "worker", "applied", 1.0,
                    ))))
                })
                .is_err(),
            "a record goes under its own id"
        );
    }

    fn of_many_claimants_of_one_control_exactly_one_wins(store: &dyn Store) {
        let registry = store.handle();
        registry
            .put_control(&control("c1", "worker", "queued", 10.0))
            .unwrap();
        let wins: usize = std::thread::scope(|scope| {
            let claimants: Vec<_> = (0..8)
                .map(|_| {
                    let handle = store.handle();
                    scope.spawn(move || {
                        let mut won = false;
                        handle
                            .update_control("c1", &mut |held| {
                                // An SQL backend decides on a read, then asks again inside its
                                // write: only the last answer says whether this claimant won.
                                won = false;
                                let held = held.unwrap();
                                if held.status != "queued" {
                                    return Ok(ControlChange::Keep);
                                }
                                won = true;
                                let mut next = held.clone();
                                next.status = "delivered".to_owned();
                                Ok(ControlChange::Put(Box::new(next)))
                            })
                            .unwrap();
                        usize::from(won)
                    })
                })
                .collect();
            claimants.into_iter().map(|c| c.join().unwrap()).sum()
        });
        assert_eq!(wins, 1);
        assert_eq!(registry.control("c1").unwrap().unwrap().status, "delivered");
    }

    fn a_control_expires_as_the_registry_holds_it_when_the_write_is_made(store: &dyn Store) {
        let registry = store.handle();
        registry
            .put_control(&control("never", "worker", "queued", 10.0))
            .unwrap();
        let mut taken = control("taken", "worker", "queued", 10.0);
        registry.put_control(&taken).unwrap();
        let expire = |id: &str, seen: Option<f64>| {
            registry
                .update_control(id, &mut |held| {
                    Ok(match held.and_then(|held| held.expired(200.0, seen)) {
                        Some(expired) => ControlChange::Put(Box::new(expired)),
                        None => ControlChange::Keep,
                    })
                })
                .unwrap()
                .unwrap()
                .0
        };

        // Nobody took it: it says which Station, and when that Station last checked in.
        let never = expire("never", Some(80.0));
        assert_eq!(never.status, "expired_undelivered");
        assert_eq!(never.finished_at, Some(200.0));
        let reason = never.reason.unwrap();
        assert!(reason.contains("Station worker never took it"), "{reason}");
        assert!(reason.contains("120 s before it expired"), "{reason}");
        assert_eq!(
            registry.control("never").unwrap().unwrap().status,
            "expired_undelivered"
        );

        // A copy that read it queued is decided by what is held when the write is made: another
        // gateway handed it over between.
        taken.status = "delivered".to_owned();
        taken.delivered_at = Some(15.0);
        registry.put_control(&taken).unwrap();
        let unanswered = expire("taken", None);
        assert_eq!(unanswered.status, "expired_unanswered");
        assert_eq!(unanswered.delivered_at, Some(15.0));
        let reason = unanswered.reason.unwrap();
        assert!(
            reason.contains("took it 5 s after it was asked"),
            "{reason}"
        );
        assert!(reason.contains("never answered"), "{reason}");

        // One a Station finished is left as it is, and no write is made.
        registry
            .put_control(&control("done", "worker", "applied", 10.0))
            .unwrap();
        let before = registry.control("done").unwrap().unwrap();
        assert_eq!(expire("done", None), before);
        let none_seen = control("lost", "worker", "queued", 10.0)
            .expired(200.0, None)
            .unwrap();
        assert!(none_seen.reason.unwrap().contains("no check-in on record"));
    }

    #[test]
    fn a_control_file_written_without_a_revision_reads_as_revision_zero() {
        let record = control("c1", "worker", "queued", 10.0);
        let bare = serde_json::to_vec(&record).unwrap();
        assert_eq!(parse_stored(&bare).unwrap(), (record.clone(), 0));
        let stored = serde_json::to_vec(&Stored {
            revision: 7,
            record: record.clone(),
        })
        .unwrap();
        assert_eq!(parse_stored(&stored).unwrap(), (record, 7));
        assert!(parse_stored(b"{").is_err());
    }

    fn an_unreadable_control_is_refused_by_the_parser(_store: &dyn Store) {
        assert!(parse_control(b"{").is_err());
        assert!(parse_control(br#"{"control_id":"x","unknown":1}"#).is_err());
    }
}
