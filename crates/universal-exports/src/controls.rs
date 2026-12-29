//! Operator controls: typed Mission and Run actions, queued for the Station that holds
//! the Mission and reported back when it has acted.
//!
//! The gateway decides who may ask and which Station is asked; the Station decides whether
//! the Mission can take the control, because only it holds the Mission's book and lease.

use std::collections::{HashMap, VecDeque};
use std::time::{Duration, Instant};

use ai6::directorates::registry::backend::*;
pub use ai6::wire::controls::ControlStatus;
use ai6::wire::controls::{ControlRequest, ENDED_RUN, PassedOver};
use ai6::{AuditRecord, ControlChange, ControlRecord, StationSettings};
use ai6_diptel::{
    ControlAction, ControlId, MissionControl, MissionId, OperationId, RunId, control_frames,
};
use axum::Json;
use axum::body::Body;
use axum::extract::{Path, Query, State};
use axum::http::{HeaderMap, HeaderValue, StatusCode};
use axum::response::Response;
use serde::Deserialize;
use uuid::Uuid;

use crate::{
    ApiError, Gateway, GatewayError, authorize_operation_action, bearer, resolve_user,
    unix_timestamp,
};

/// The Mission states a Station may report after a control.
const MISSION_STATES: [&str; 12] = [
    "queued",
    "working",
    "blocked",
    "stalled",
    "parked",
    "quarantined",
    "held",
    "verifying",
    "done",
    "failed",
    "blown",
    "abandoned",
];

#[derive(Clone, PartialEq, Eq, Hash)]
struct IdempotencyKey {
    actor: String,
    operation: String,
    mission: String,
    key: String,
}

/// What two requests with the same idempotency key must agree on.
#[derive(Clone, PartialEq, Eq)]
struct Asked {
    action: ControlAction,
    agent: Option<String>,
    message: Option<String>,
    run: Option<String>,
}

struct Entry {
    status: ControlStatus,
    control: MissionControl,
    asked: Asked,
    key: IdempotencyKey,
    created: Instant,
    /// The revision of the Registry write this entry last took from, 0 for one not yet read back.
    revision: u64,
}

/// The gateway's bounded copy of the controls in the Registry: one queue per Station, plus every
/// control's status. The Registry is the truth: every change is made there first, as a
/// compare-and-swap on the record, and the book follows what the Registry says by a read of what
/// is newer than the revision it last saw (`controls_since`), so a control asked at one gateway is
/// offered by another to its Station, and the Station's answer there is what a status read here
/// shows.
pub(crate) struct ControlBook {
    /// `[controls]`: controls retained for status reads and idempotent replays (the oldest
    /// finished go first), controls waiting for one Station before new ones are refused, and how
    /// long a control no Station finished is open before it expires.
    limits: ai6::ControlLimits,
    entries: HashMap<String, Entry>,
    order: VecDeque<String>,
    pending: HashMap<String, VecDeque<String>>,
    keys: HashMap<IdempotencyKey, String>,
    /// Whether the Registry's controls have been read into the book.
    loaded: bool,
    /// The revision the Registry's controls were last read up to.
    cursor: u64,
}

impl Default for ControlBook {
    fn default() -> Self {
        Self::new(ai6::ControlLimits::default())
    }
}

impl ControlBook {
    pub(crate) fn new(limits: ai6::ControlLimits) -> Self {
        Self {
            limits,
            entries: HashMap::new(),
            order: VecDeque::new(),
            pending: HashMap::new(),
            keys: HashMap::new(),
            loaded: false,
            cursor: 0,
        }
    }

    /// The stored form of control `id`.
    fn record(&self, id: &str) -> Option<ControlRecord> {
        let entry = self.entries.get(id)?;
        let status = &entry.status;
        Some(ControlRecord {
            control_id: status.control_id.clone(),
            operation: status.operation_id.clone(),
            mission: status.mission_id.clone(),
            run: status.run_id.clone(),
            asked_run: entry.asked.run.clone(),
            action: status.action.clone(),
            agent: entry.asked.agent.clone(),
            message: entry.asked.message.clone(),
            station: status.station_id.clone(),
            status: status.status.clone(),
            state: status.state.clone(),
            reason: status.reason.clone(),
            requested_by: status.requested_by.clone(),
            requested_at: status.requested_at,
            finished_at: status.finished_at,
            delivered_at: status.delivered_at,
            applied_at: status.applied_at,
            idempotency_key: entry.key.key.clone(),
            actor: entry.key.actor.clone(),
        })
    }

    /// Takes up what the Registry says of control `record`, written at `revision`: a control this
    /// book does not know is added, and one it knows changes to what the newer write says. An
    /// older write than the one the entry holds changes nothing, so a status reached once is not
    /// undone by a read that arrives late (a Station that restarted asks for what it took again:
    /// that is a newer write). Returns whether anything changed, so a caller can wake the takers.
    fn apply(&mut self, record: ControlRecord, revision: u64, wall: f64) -> Result<bool, String> {
        let id = record.control_id.clone();
        let Some(entry) = self.entries.get_mut(&id) else {
            let mut entry = entry_of(record, wall, self.limits.ttl.0)?;
            entry.revision = revision;
            while !self.limits.controls.allows(self.entries.len() + 1) && self.forget_finished() {}
            // Every control held is open, so none can give way: this one is left in the Registry,
            // where a gateway with room (and a status read here, by id) still finds it. The book
            // never holds more than `[controls] controls`.
            if !self.limits.controls.allows(self.entries.len() + 1) {
                tracing::warn!(
                    "control {id} is not copied: this gateway already holds as many open controls as [controls] controls allows"
                );
                return Ok(false);
            }
            self.keys.insert(entry.key.clone(), id.clone());
            self.order.push_back(id.clone());
            if entry.status.status == "queued" {
                self.pending
                    .entry(entry.status.station_id.clone())
                    .or_default()
                    .push_back(id.clone());
            }
            self.entries.insert(id, entry);
            return Ok(true);
        };
        if revision <= entry.revision {
            return Ok(false);
        }
        entry.revision = revision;
        let station = entry.status.station_id.clone();
        let was = entry.status.status.clone();
        entry.status.status = record.status;
        entry.status.state = record.state;
        entry.status.reason = record.reason;
        entry.status.finished_at = record.finished_at;
        entry.status.delivered_at = record.delivered_at;
        entry.status.applied_at = record.applied_at;
        let now = entry.status.status.clone();
        if was != now {
            let queue = self.pending.entry(station).or_default();
            queue.retain(|queued| *queued != id);
            if now == "queued" {
                // Handed again: it goes ahead of the ones still waiting.
                queue.push_front(id);
            }
        }
        Ok(was != now)
    }

    /// The oldest control queued for `station`, left where it is until it is taken.
    fn peek_queued(&mut self, station: &str) -> Option<String> {
        let queue = self.pending.get_mut(station)?;
        while let Some(id) = queue.front() {
            if self
                .entries
                .get(id)
                .is_some_and(|entry| entry.status.status == "queued")
            {
                return Some(id.clone());
            }
            queue.pop_front();
        }
        None
    }

    /// Takes a control back out, as when it could not be stored.
    fn remove(&mut self, id: &str) {
        if let Some(entry) = self.entries.remove(id) {
            self.keys.remove(&entry.key);
        }
        self.order.retain(|known| known != id);
        for queue in self.pending.values_mut() {
            queue.retain(|known| known != id);
        }
    }

    /// Marks controls no Station finished in time as expired: `expired_undelivered` when none took
    /// it, `expired_unanswered` when one did.
    fn expire(&mut self, now: Instant, wall: f64) -> Vec<ControlRecord> {
        let mut expired = Vec::new();
        let waited: Vec<String> = self
            .entries
            .values()
            .filter(|entry| {
                entry.status.is_open() && now.duration_since(entry.created) > self.limits.ttl.0
            })
            .map(|entry| entry.status.control_id.clone())
            .collect();
        for id in waited {
            let Some(done) = self.record(&id).and_then(|open| open.expired(wall, None)) else {
                continue;
            };
            if let Some(entry) = self.entries.get_mut(&id) {
                entry.status.status = done.status.clone();
                entry.status.reason = done.reason.clone();
                entry.status.finished_at = done.finished_at;
                expired.push(id);
            }
        }
        for queue in self.pending.values_mut() {
            queue.retain(|id| {
                self.entries
                    .get(id)
                    .is_some_and(|entry| entry.status.status == "queued")
            });
        }
        expired.iter().filter_map(|id| self.record(id)).collect()
    }

    /// Forgets the oldest finished control; `false` when every control is still open.
    fn forget_finished(&mut self) -> bool {
        let finished = self.order.iter().position(|id| {
            self.entries
                .get(id)
                .is_none_or(|entry| !entry.status.is_open())
        });
        let Some(index) = finished else {
            return false;
        };
        if let Some(id) = self.order.remove(index)
            && let Some(old) = self.entries.remove(&id)
        {
            self.keys.remove(&old.key);
        }
        true
    }

    fn insert(&mut self, entry: Entry) -> Result<ControlStatus, GatewayError> {
        let station = entry.status.station_id.clone();
        if self
            .pending
            .get(&station)
            .is_some_and(|queue| !self.limits.pending_per_station.allows(queue.len() + 1))
        {
            return Err(GatewayError::Backpressure);
        }
        while !self.limits.controls.allows(self.entries.len() + 1) {
            if !self.forget_finished() {
                return Err(GatewayError::Backpressure);
            }
        }
        let id = entry.status.control_id.clone();
        let status = entry.status.clone();
        self.keys.insert(entry.key.clone(), id.clone());
        self.order.push_back(id.clone());
        self.pending
            .entry(station)
            .or_default()
            .push_back(id.clone());
        self.entries.insert(id, entry);
        Ok(status)
    }

    /// Keeps a control the gateway settled itself, for status reads and replays; no Station is
    /// asked.
    fn settled(&mut self, entry: Entry) {
        while !self.limits.controls.allows(self.entries.len() + 1) && self.forget_finished() {}
        let id = entry.status.control_id.clone();
        self.keys.insert(entry.key.clone(), id.clone());
        self.order.push_back(id.clone());
        self.entries.insert(id, entry);
    }

    /// Queues again the controls handed to `station` that it never reported on, as when it
    /// restarted after taking them; each goes ahead of the ones still waiting.
    fn redeliver(&mut self, station: &str) -> Vec<ControlRecord> {
        let mut back: Vec<&String> = self
            .order
            .iter()
            .filter(|id| {
                self.entries.get(*id).is_some_and(|entry| {
                    entry.status.station_id == station && entry.status.status == "delivered"
                })
            })
            .collect();
        back.reverse();
        let back: Vec<String> = back.into_iter().cloned().collect();
        let mut records = Vec::new();
        for id in back {
            if let Some(entry) = self.entries.get_mut(&id) {
                entry.status.status = "queued".to_owned();
                entry.status.delivered_at = None;
            }
            records.extend(self.record(&id));
            self.pending
                .entry(station.to_owned())
                .or_default()
                .push_front(id);
        }
        records
    }

    /// Hands the oldest queued control for `station` over and marks it delivered.
    fn take(&mut self, station: &str) -> Option<MissionControl> {
        let queue = self.pending.get_mut(station)?;
        while let Some(id) = queue.pop_front() {
            if let Some(entry) = self.entries.get_mut(&id)
                && entry.status.status == "queued"
            {
                entry.status.status = "delivered".to_owned();
                entry.status.delivered_at = unix_timestamp().ok();
                return Some(entry.control.clone());
            }
        }
        None
    }

    fn finish(
        &mut self,
        control_id: &str,
        station: &str,
        report: &ControlReport,
        wall: f64,
    ) -> Result<ControlStatus, GatewayError> {
        let entry = self
            .entries
            .get_mut(control_id)
            .ok_or(GatewayError::NotFound)?;
        if entry.status.station_id != station {
            return Err(GatewayError::Forbidden);
        }
        if !entry.status.is_open() {
            return Err(GatewayError::Conflict);
        }
        entry.status.status = report.outcome.clone();
        entry.status.state = report.state.clone();
        entry.status.reason = report.reason.clone();
        entry.status.finished_at = Some(wall);
        entry.status.applied_at = (report.outcome == "applied").then_some(wall);
        if let Some(queue) = self.pending.get_mut(station) {
            queue.retain(|id| id != control_id);
        }
        Ok(entry.status.clone())
    }
}

/// Reads what the Registry says of the controls since the book last looked, into the book: one
/// page, true when it was a full one. The first look also forgets the controls finished before
/// `[controls] ttl`, as a gateway that starts does.
fn read_controls(
    book: &std::sync::Mutex<ControlBook>,
    registry: &dyn RegistryBackend,
    page: usize,
    wall: f64,
) -> std::io::Result<(bool, bool)> {
    let (since, first, ttl) = {
        let book = book.lock().map_err(|_| std::io::Error::other("poisoned"))?;
        (book.cursor, !book.loaded, book.limits.ttl.0)
    };
    if first {
        registry.forget_controls(wall - ttl.as_secs_f64())?;
    }
    let rows = registry.controls_since(since, page)?;
    let full = rows.len() >= page;
    let mut book = book.lock().map_err(|_| std::io::Error::other("poisoned"))?;
    let mut changed = false;
    for (record, revision) in rows {
        let id = record.control_id.clone();
        match book.apply(record, revision, wall) {
            Ok(did) => changed |= did,
            Err(error) => tracing::warn!(%error, "control {id} in the Registry could not be read"),
        }
        book.cursor = book.cursor.max(revision);
    }
    book.loaded = true;
    Ok((full, changed))
}

/// Keeps a gateway's [`ControlBook`] current: the relay's poller asks the Registry for the controls
/// written since the last look, every `[unex.relay] poll`, and wakes the Stations waiting for one.
pub(crate) struct ControlsDriver {
    book: std::sync::Arc<std::sync::Mutex<ControlBook>>,
    ready: std::sync::Arc<tokio::sync::Notify>,
    due: std::sync::Mutex<Option<Instant>>,
}

impl ControlsDriver {
    pub(crate) fn new(
        book: std::sync::Arc<std::sync::Mutex<ControlBook>>,
        ready: std::sync::Arc<tokio::sync::Notify>,
    ) -> Self {
        Self {
            book,
            ready,
            due: std::sync::Mutex::new(None),
        }
    }
}

impl crate::relay::Driver for ControlsDriver {
    fn every(&self, limits: &ai6::UnexRelayLimits) -> Duration {
        limits.poll.0
    }

    fn due(&self) -> &std::sync::Mutex<Option<Instant>> {
        &self.due
    }

    fn wants(&self, heads: Option<&ai6::RelayHeads>) -> bool {
        heads.is_none_or(|heads| {
            self.book
                .lock()
                .map_or(true, |book| heads.controls > book.cursor)
        })
    }

    fn poll(&self, registry: &dyn RegistryBackend, page: usize) -> std::io::Result<bool> {
        let wall =
            unix_timestamp().map_err(|_| std::io::Error::other("the clock is unreadable"))?;
        let (full, changed) = read_controls(&self.book, registry, page, wall)?;
        if changed {
            self.ready.notify_waiters();
        }
        Ok(full)
    }

    /// What was written is read by revision, and a control is never removed but by its age, so a
    /// full read finds nothing a delta read missed.
    fn resync(&self, _registry: &dyn RegistryBackend) -> std::io::Result<()> {
        Ok(())
    }
}

/// What claiming a queued control came to.
enum Claim {
    /// This gateway handed it over: it is `delivered` now.
    Won(MissionControl),
    /// Another gateway had it, or it is no longer queued.
    Lost,
}

impl Gateway {
    fn with_controls<T>(&self, act: impl FnOnce(&mut ControlBook) -> T) -> Result<T, ApiError> {
        let now = Instant::now();
        let wall = unix_timestamp()?;
        if let Some(registry) = &self.registry {
            let first = !self
                .controls
                .lock()
                .map_err(|_| ApiError::internal())?
                .loaded;
            if first {
                let page =
                    usize::try_from(self.config.unex().relay.mail_page).unwrap_or(usize::MAX);
                let read = loop {
                    match read_controls(&self.controls, registry.as_ref(), page, wall) {
                        Ok((true, _)) => {}
                        other => break other,
                    }
                };
                if let Err(error) = read {
                    tracing::warn!(%error, "the queued controls could not be read from the Registry");
                    return Err(store_unavailable());
                }
            }
        }
        let mut book = self.controls.lock().map_err(|_| ApiError::internal())?;
        // A control that expired here is expired in the Registry only if no Station finished it
        // first; what the Registry holds is what the book takes up.
        for record in book.expire(now, wall) {
            self.expire_control(&mut book, record, wall);
        }
        Ok(act(&mut book))
    }

    /// Expires `record` in the Registry unless it is no longer open there, and takes up what the
    /// Registry then holds. Whether it was ever taken is what the Registry holds when the write is
    /// made, not what this gateway's copy says: another gateway may have handed it over.
    fn expire_control(&self, book: &mut ControlBook, record: ControlRecord, wall: f64) {
        let Some(registry) = &self.registry else {
            return;
        };
        let id = record.control_id.clone();
        // A Station that is not on record has never checked in.
        let seen = registry.stations(Duration::MAX).ok().and_then(|stations| {
            stations
                .iter()
                .find(|known| known.station() == record.station)
                .map(ai6::StationRecord::seen)
        });
        let written = registry.update_control(&id, &mut |held| {
            Ok(match held.and_then(|held| held.expired(wall, seen)) {
                Some(expired) => ControlChange::Put(Box::new(expired)),
                None => ControlChange::Keep,
            })
        });
        match written {
            Ok(Some((held, revision))) => {
                if let Err(error) = book.apply(held, revision, wall) {
                    tracing::warn!(%error, "control {id} in the Registry could not be read");
                }
            }
            Ok(None) => {}
            // It expires again when the gateway next looks.
            Err(error) => {
                tracing::error!("control {id} could not be stored in the Registry: {error}")
            }
        }
    }

    /// Writes the control `id` the book holds to the Registry, only when the Registry holds none: the
    /// id comes from the idempotency key, so the same key asked at two gateways at once is one
    /// control, whichever writes first. When one is held already, this gateway's copy gives way to
    /// it, and the answer is that control's status (the same ask) or a conflict (another ask).
    /// `None` when this control is the new one.
    fn store_new(&self, id: &str) -> Result<Option<ControlStatus>, ApiError> {
        let Some(registry) = &self.registry else {
            return Ok(None);
        };
        let (record, asked) = self.with_controls(|book| {
            (
                book.record(id),
                book.entries.get(id).map(|entry| entry.asked.clone()),
            )
        })?;
        let (Some(record), Some(asked)) = (record, asked) else {
            return Ok(None);
        };
        let mut created = false;
        let held = registry
            .update_control(id, &mut |held| {
                created = false;
                Ok(match held {
                    None => {
                        created = true;
                        ControlChange::Put(Box::new(record.clone()))
                    }
                    Some(_) => ControlChange::Keep,
                })
            })
            .map_err(|error| {
                tracing::error!("control {id} could not be stored in the Registry: {error}");
                store_unavailable()
            })?;
        let Some((held, revision)) = held.filter(|_| !created) else {
            return Ok(None);
        };
        let wall = unix_timestamp()?;
        let same = asked_of(&held).is_some_and(|held| held == asked);
        let status = status_of(held.clone(), self.config.unex().controls.ttl.0);
        self.with_controls(|book| {
            book.remove(id);
            if let Err(error) = book.apply(held, revision, wall) {
                tracing::warn!(%error, "control {id} in the Registry could not be read");
            }
        })?;
        if same {
            Ok(Some(status))
        } else {
            Err(ApiError::from(GatewayError::Conflict))
        }
    }

    /// As `store_control`, for a change the next read repeats if it is lost.
    fn keep_control(&self, record: &ControlRecord) {
        if let Some(registry) = &self.registry
            && let Err(error) = registry.put_control(record)
        {
            tracing::error!(
                "control {} could not be stored in the Registry: {error}",
                record.control_id
            );
        }
    }

    /// Changes the record of control `id` in the Registry from what it holds, as the only writer,
    /// and takes up what it holds afterwards. `edit` says what to do with the record; it sees
    /// `None` for a control the Registry does not know.
    fn change_control(
        &self,
        id: &str,
        edit: &mut ai6::ControlEdit<'_>,
    ) -> Result<Option<ControlRecord>, ApiError> {
        let registry = self.registry.as_ref().ok_or_else(store_unavailable)?;
        let wall = unix_timestamp()?;
        let held = registry.update_control(id, edit).map_err(|error| {
            tracing::error!("control {id} could not be changed in the Registry: {error}");
            store_unavailable()
        })?;
        let Some((record, revision)) = held else {
            return Ok(None);
        };
        let mut book = self.controls.lock().map_err(|_| ApiError::internal())?;
        if let Err(error) = book.apply(record.clone(), revision, wall) {
            tracing::warn!(%error, "control {id} in the Registry could not be read");
        }
        Ok(Some(record))
    }

    /// Takes the control `id`, queued for `station`, from the Registry: of every gateway asking at
    /// once, one wins.
    fn claim_control(&self, id: &str, station: &str) -> Result<Claim, ApiError> {
        let at = unix_timestamp()?;
        let mut won = false;
        self.change_control(id, &mut |held| {
            won = false;
            Ok(match held {
                Some(held) if held.status == "queued" && held.station == station => {
                    won = true;
                    ControlChange::Put(Box::new(ControlRecord {
                        status: "delivered".to_owned(),
                        delivered_at: Some(at),
                        ..held.clone()
                    }))
                }
                _ => ControlChange::Keep,
            })
        })?;
        if !won {
            // The Registry does not know it, or says it is taken: the book does not offer it.
            self.with_controls(|book| {
                if book
                    .entries
                    .get(id)
                    .is_some_and(|entry| entry.status.status == "queued")
                {
                    book.remove(id);
                }
            })?;
            return Ok(Claim::Lost);
        }
        Ok(self
            .with_controls(|book| book.entries.get(id).map(|entry| entry.control.clone()))?
            .map_or(Claim::Lost, Claim::Won))
    }

    /// Queues again the controls handed to `station` that it never reported on, as when it
    /// restarted after taking them; each goes ahead of the ones still waiting.
    fn redeliver_controls(&self, station: &str) -> Result<(), ApiError> {
        if self.registry.is_none() {
            for record in self.with_controls(|book| book.redeliver(station))? {
                self.keep_control(&record);
            }
            return Ok(());
        }
        // What the Station was handed and never reported on is what the Registry says, which this
        // gateway's copy may not yet (it was handed at another gateway a moment ago): one read of the
        // Station's open controls.
        let registry = self.registry.clone().ok_or_else(store_unavailable)?;
        let named = station.to_owned();
        let open = registry.open_controls(&named).map_err(|error| {
            tracing::error!("the open controls of {station} could not be read: {error}");
            store_unavailable()
        })?;
        // Each goes to the head of the queue, so the oldest is put there last. One bound to a Run
        // its Mission has since left is answered as rejected and not handed out again: it would
        // act on the Run that came after.
        let handed: Vec<ControlRecord> = open
            .into_iter()
            .filter(|record| record.status == "delivered")
            .collect();
        let registry = self.registry.clone().ok_or_else(store_unavailable)?;
        let superseded: Vec<String> = handed
            .iter()
            .filter(|record| {
                record.run.as_deref().is_some_and(|bound| {
                    registry
                        .mission_runs(&record.mission)
                        .ok()
                        .and_then(|runs| {
                            runs.into_iter().max_by(|left, right| {
                                left.number
                                    .cmp(&right.number)
                                    .then(left.lease_expires.total_cmp(&right.lease_expires))
                            })
                        })
                        .is_some_and(|current| {
                            current.id != bound && current.provider_id.as_deref() != Some(bound)
                        })
                })
            })
            .map(|record| record.control_id.clone())
            .collect();
        let at = unix_timestamp()?;
        for id in handed.into_iter().map(|record| record.control_id).rev() {
            let gone = superseded.contains(&id);
            self.change_control(&id, &mut |held| {
                Ok(match held {
                    Some(held) if held.status == "delivered" && held.station == station => {
                        ControlChange::Put(Box::new(if gone {
                            ControlRecord {
                                status: "rejected".to_owned(),
                                reason: Some(ENDED_RUN.to_owned()),
                                finished_at: Some(at),
                                ..held.clone()
                            }
                        } else {
                            ControlRecord {
                                status: "queued".to_owned(),
                                delivered_at: None,
                                ..held.clone()
                            }
                        }))
                    }
                    _ => ControlChange::Keep,
                })
            })?;
        }
        Ok(())
    }

    /// Waits up to `wait` for a control queued for `station`, and hands it over.
    pub(crate) async fn next_control(
        &self,
        station: &str,
        wait: Duration,
        fresh: bool,
    ) -> Result<Option<MissionControl>, ApiError> {
        if fresh {
            self.redeliver_controls(station)?;
        }
        let deadline = tokio::time::Instant::now() + wait;
        loop {
            let notified = self.control_ready.notified();
            tokio::pin!(notified);
            notified.as_mut().enable();
            if self.registry.is_none() {
                if let Some(control) = self.with_controls(|book| book.take(station))? {
                    return Ok(Some(control));
                }
            } else if let Some(id) = self.with_controls(|book| book.peek_queued(station))? {
                if let Claim::Won(control) = self.claim_control(&id, station)? {
                    return Ok(Some(control));
                }
                continue;
            }
            if tokio::time::timeout_at(deadline, notified).await.is_err() {
                return Ok(None);
            }
        }
    }
}

/// The id of the control an idempotency key asks for: the same person's same key for the same
/// Mission is the same control at every gateway, which is how a request sent to two gateways at once
/// makes one control.
fn control_id_of(key: &IdempotencyKey) -> String {
    use sha2::{Digest, Sha256};
    let mut hash = Sha256::new();
    for part in [&key.actor, &key.operation, &key.mission, &key.key] {
        hash.update((part.len() as u64).to_be_bytes());
        hash.update(part.as_bytes());
    }
    data_encoding::HEXLOWER.encode(&hash.finalize()[..16])
}

/// What a control's record says was asked of it.
fn asked_of(record: &ControlRecord) -> Option<Asked> {
    Some(Asked {
        action: ai6_diptel::from_word::<ControlAction>(&record.action)?,
        agent: record.agent.clone(),
        message: record.message.clone(),
        run: record.asked_run.clone(),
    })
}

/// Where a control goes: the Station holding the Mission, and its current Run.
struct Target {
    station: String,
    /// The provider's ID for the Mission's current Run, when it has one.
    run: Option<String>,
    /// The UID of the Mission's current Run record, when it has one.
    current: Option<String>,
}

impl Target {
    /// Whether `expected` is the Mission's current Run: a Run's UID (`by_uid`) is the current
    /// record's, a provider's ID the current one's when it has one. True when nothing says which
    /// it is.
    fn is_current(&self, expected: &str, by_uid: bool) -> bool {
        if self.current.as_deref() == Some(expected) {
            return true;
        }
        match (&self.run, &self.current) {
            (_, None) => true,
            (Some(run), _) if !by_uid => run == expected,
            (None, _) if !by_uid => true,
            _ => false,
        }
    }
}

/// Where a control for a Mission goes.
enum Routing {
    To(Target),
    /// Nothing in the Registry or on the board knows the Mission.
    Unknown,
    /// The Mission is known, but no Station that could act on it is checking in.
    NoStation,
    /// As `NoStation`, and its brief is filed in this state: it has already ended.
    Ended(String),
}

/// A Registry read the routing could not make: which, and why. The reason goes to the log; the
/// answer names the source only.
#[derive(Debug)]
struct SourceFailed {
    source: &'static str,
    error: std::io::Error,
}

impl SourceFailed {
    fn of(source: &'static str) -> impl FnOnce(std::io::Error) -> Self {
        move |error| Self { source, error }
    }
}

/// The answer for a control whose routing could not read `failed`: a 500 that names the source,
/// with the error in the log.
fn read_failed(action: ControlAction, mission: &str, failed: SourceFailed) -> ApiError {
    tracing::error!(
        "{} of Mission {mission:?}: the {} could not be read: {}",
        audit_action(action),
        failed.source,
        failed.error
    );
    ApiError::refused(
        StatusCode::INTERNAL_SERVER_ERROR,
        format!(
            "the Registry's {} could not be read; the gateway's log says why",
            failed.source
        ),
    )
}

/// The Station that should act on a Mission: the one holding its latest Run record, else
/// the one holding its brief's lease, else the Headquarters Station. A Station that has gone
/// dark is passed over. The Mission is known only when something names `operation` as its
/// Operation (a Run record, its lease, its brief in any state, or the board: `on_board`) and
/// nothing names another; otherwise it is unknown, so nothing about a Mission of another
/// Operation is routed to, counted or told.
///
/// A cancel ends work and starts none, so it must not depend on a record it can do without: an
/// unreadable Run record, lease or Headquarters record is passed over (and logged), and Stations
/// that cannot be listed are all taken to be reachable, since the control waits in the queue for
/// its Station and expires. Any other action refuses, naming the source.
fn control_target(
    registry: &dyn RegistryBackend,
    operation: &str,
    mission_id: &str,
    on_board: bool,
    action: ControlAction,
    passed: &mut Vec<PassedOver>,
) -> Result<Routing, SourceFailed> {
    let noted = std::cell::RefCell::new(Vec::new());
    let routing = route_control(registry, operation, mission_id, on_board, action, &noted);
    passed.extend(noted.into_inner());
    routing
}

/// What a read that failed says of the record it failed on: its family, its key when the read
/// names it, and where decoding stopped; never a value.
fn passed_over(family: &str, error: &std::io::Error) -> PassedOver {
    PassedOver::of(family, error)
}

fn route_control(
    registry: &dyn RegistryBackend,
    operation: &str,
    mission_id: &str,
    on_board: bool,
    action: ControlAction,
    noted: &std::cell::RefCell<Vec<PassedOver>>,
) -> Result<Routing, SourceFailed> {
    let cancel = action == ControlAction::Cancel;
    // What a cancel does without: the read's error is logged and the source passed over.
    let optional = |failed: SourceFailed| -> Result<(), SourceFailed> {
        if cancel {
            noted
                .borrow_mut()
                .push(passed_over(failed.source, &failed.error));
            tracing::warn!(
                "cancel of Mission {mission_id:?}: the {} could not be read ({}); routed without it",
                failed.source,
                failed.error
            );
            Ok(())
        } else {
            Err(failed)
        }
    };
    let live = match registry
        .stations(registry.limits().stations.gone_dark_after.0)
        .map_err(SourceFailed::of("Station records"))
    {
        Ok(stations) => Some(
            stations
                .into_iter()
                .map(|record| record.station().to_owned())
                .collect::<Vec<_>>(),
        ),
        Err(failed) => {
            optional(failed)?;
            None
        }
    };
    let is_live = |station: &str| {
        live.as_ref()
            .is_none_or(|live| live.iter().any(|s| s == station))
    };
    // Only this Mission's records are read: a control request does not read every Run.
    let records: Vec<_> = match registry.mission_runs(mission_id) {
        Ok(runs) => runs,
        // A cancel ends work and starts none, so it must not depend on the record that wedged
        // the Mission; it goes by the brief's claim.
        Err(error) if action == ControlAction::Cancel => {
            noted.borrow_mut().push(passed_over("Run record", &error));
            tracing::warn!(
                "cancel of Mission {mission_id:?}: Run records unreadable ({error}); routed by its claim"
            );
            Vec::new()
        }
        Err(error) => return Err(SourceFailed::of("Run records")(error)),
    };
    let leased = match registry.leases().map_err(SourceFailed::of("leases")) {
        Ok(leases) => leases
            .into_iter()
            .find(|lease| lease.meta().mission_id.as_deref() == Some(mission_id)),
        Err(failed) => {
            optional(failed)?;
            None
        }
    };
    let leased_for = leased
        .as_ref()
        .and_then(|lease| lease.meta().operation.as_deref().map(str::to_owned));
    // A brief's key is its Mission ID; one a Mission ID cannot name has none.
    let filed = registry.filed_brief(mission_id).ok().flatten();
    let named: Vec<&str> = records
        .iter()
        .filter_map(|record| record.operation.as_deref())
        .chain(leased_for.as_deref())
        .chain(
            filed
                .as_ref()
                .and_then(|filed| filed.brief.operation.as_deref()),
        )
        .collect();
    if !(on_board || named.contains(&operation)) || named.iter().any(|named| *named != operation) {
        return Ok(Routing::Unknown);
    }
    let latest = records.into_iter().max_by(|left, right| {
        left.number
            .cmp(&right.number)
            .then(left.lease_expires.total_cmp(&right.lease_expires))
    });
    let run = latest
        .as_ref()
        .and_then(|record| record.provider_id.clone());
    let current = latest.as_ref().map(|record| record.id.clone());
    if let Some(record) = &latest
        && is_live(&record.station)
    {
        return Ok(Routing::To(Target {
            station: record.station.clone(),
            run,
            current,
        }));
    }
    if let Some(lease) = &leased
        && is_live(lease.station())
    {
        return Ok(Routing::To(Target {
            station: lease.station().to_owned(),
            run,
            current,
        }));
    }
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0.0, |elapsed| elapsed.as_secs_f64());
    let nobody = match filed {
        Some(filed) if matches!(filed.state.as_str(), "done" | "failed") => {
            Routing::Ended(filed.state)
        }
        _ => Routing::NoStation,
    };
    let headquarters = match current_headquarters(registry, now)
        .map_err(SourceFailed::of("Headquarters record"))
    {
        Ok(lease) => lease,
        Err(failed) => {
            optional(failed)?;
            None
        }
    };
    Ok(headquarters
        .filter(|lease| is_live(lease.station()))
        .map_or(nobody, |lease| {
            Routing::To(Target {
                station: lease.station().to_owned(),
                run,
                current,
            })
        }))
}

/// Reads the Headquarters lease that still stands at `now`.
pub(crate) fn current_headquarters(
    registry: &dyn StationStore,
    now: f64,
) -> std::io::Result<Option<ai6::HeadquartersLease>> {
    Ok(registry
        .headquarters()?
        .filter(|lease| lease.expires() > now))
}

/// Records a cancel of the claimed brief whose lease names `mission`; a Mission no lease names
/// has nothing to settle.
fn note_cancel(registry: &dyn RegistryBackend, mission: &str, at: f64) -> std::io::Result<()> {
    // The cancel is already routed: a lease that cannot be read only costs the note that lets
    // Headquarters settle the brief should its Station never confirm.
    let leased = match registry.leases() {
        Ok(leases) => leases
            .into_iter()
            .find(|lease| lease.meta().mission_id.as_deref() == Some(mission)),
        Err(error) => {
            tracing::warn!(
                "cancel of Mission {mission:?}: the leases could not be read ({error}); the cancel is not noted on its claim"
            );
            None
        }
    };
    if let Some(lease) = leased {
        registry.request_cancel(lease.key(), at)?;
    }
    Ok(())
}

fn audit_action(action: ControlAction) -> &'static str {
    match action {
        ControlAction::Cancel => "mission.cancel",
        ControlAction::Retry => "mission.retry",
        ControlAction::Resume => "mission.resume",
        ControlAction::Interrupt => "run.interrupt",
        ControlAction::Drop => "station.queue.drop",
        ControlAction::Reload => "station.queue.reload",
        // The Station that acts on it writes `mission.retaken`.
        ControlAction::Retake => "mission.retake",
        _ => "mission.control",
    }
}

fn valid_key(key: &str, limit: ai6::Limit) -> bool {
    !key.trim().is_empty() && limit.allows(key.len()) && !key.contains(char::is_control)
}

/// What a request for a new control found in this gateway's copy.
enum Inserted {
    /// Nothing: the control was put in the copy.
    New(Box<ControlStatus>),
    /// The same ask is held already (a request that came in twice).
    Replay(Box<ControlStatus>),
    /// Another ask under the same key is held.
    Other,
    /// The copy refused it.
    Refused(GatewayError),
}

pub(crate) async fn request_control(
    State(gateway): State<Gateway>,
    headers: HeaderMap,
    Path((operation_id, mission_id)): Path<(String, String)>,
    Json(request): Json<ControlRequest>,
) -> Result<(StatusCode, Json<ControlStatus>), ApiError> {
    // A Run's UID or handle acts on its Mission, with that Run the one expected.
    // An entry of a Station's own queue (`drop`, `reload`) is named as that Station knows it,
    // which the Registry may not.
    let acted = match ai6_diptel::from_word::<ControlAction>(&request.action) {
        Some(ControlAction::Drop | ControlAction::Reload) => crate::Acted {
            mission: crate::mission_key(&gateway, &mission_id).await?,
            run: None,
        },
        _ => crate::acted_mission(&gateway, &mission_id).await?,
    };
    let person = resolve_user(&gateway, bearer(&headers)?).await?;
    let operation = OperationId::new(operation_id).map_err(|_| ApiError::bad_request())?;
    let mission = MissionId::new(acted.mission).map_err(|_| ApiError::bad_request())?;
    let action = ai6_diptel::from_word::<ControlAction>(&request.action)
        .ok_or_else(ApiError::bad_request)?;
    if !valid_key(
        &request.idempotency_key,
        gateway.config.unex().controls.idempotency_key_bytes,
    ) || (request.agent.is_some() && action != ControlAction::Retry)
        || (request.message.is_some() && action != ControlAction::Resume)
        || (request.station.is_some()
            && !matches!(action, ControlAction::Drop | ControlAction::Reload))
        || request
            .station
            .as_deref()
            .is_some_and(|station| StationSettings::try_new(station.to_owned(), 1).is_err())
    {
        return Err(ApiError::bad_request());
    }
    if let (Some(named), Some(asked)) = (&acted.run, &request.run_id)
        && named != asked
    {
        return Err(ApiError::refused(
            StatusCode::CONFLICT,
            format!("the route names Run {named} and the request names Run {asked}"),
        ));
    }
    let bound_run = acted.run.clone().or_else(|| request.run_id.clone());
    let expected_run = bound_run
        .clone()
        .map(RunId::new)
        .transpose()
        .map_err(|_| ApiError::bad_request())?;
    let asked = Asked {
        action,
        agent: request.agent.clone(),
        message: request.message.clone(),
        run: bound_run,
    };
    // A retake makes a new run of a Source's item, as creating the Mission did.
    let needed = match action {
        ControlAction::Retake => "mission.create",
        _ => "mission.control",
    };
    authorize_operation_action(&gateway, person.clone(), &operation, needed).await?;
    let key = IdempotencyKey {
        actor: crate::actor_of(&person),
        operation: operation.to_string(),
        mission: mission.to_string(),
        key: request.idempotency_key.clone(),
    };
    let replay = gateway.with_controls(|book| {
        book.keys
            .get(&key)
            .and_then(|id| book.entries.get(id))
            .map(|entry| (entry.asked == asked).then(|| entry.status.clone()))
    })?;
    match replay {
        Some(Some(status)) => return Ok((StatusCode::OK, Json(status))),
        Some(None) => return Err(ApiError::from(GatewayError::Conflict)),
        None => {}
    }
    // A Mission no Station has taken yet is withdrawn from the queue in its place.
    if action == ControlAction::Cancel
        && let crate::held::Withdrawal::Done(withdrawn) =
            crate::held::withdraw_queued(&gateway, &person, &operation, mission.as_str(), None)
                .await?
    {
        let control_id = ControlId::new(control_id_of(&key)).map_err(|_| ApiError::internal())?;
        let status = ControlStatus {
            control_id: control_id.to_string(),
            operation_id: operation.to_string(),
            mission_id: mission.to_string(),
            run_id: None,
            action: ai6_diptel::word_of(&action),
            agent: None,
            station_id: String::new(),
            status: "applied".to_owned(),
            state: Some("failed".to_owned()),
            reason: Some(withdrawn.reason),
            requested_by: person.id.clone(),
            requested_at: withdrawn.at,
            finished_at: Some(withdrawn.at),
            delivered_at: None,
            applied_at: Some(withdrawn.at),
            expires_at: withdrawn.at,
            station_seen: None,
            queued_ahead: 0,
            passed_over: Vec::new(),
        };
        let entry = Entry {
            status: status.clone(),
            control: MissionControl::new(control_id, operation.clone(), mission.clone(), action),
            asked,
            key,
            created: Instant::now(),
            revision: 0,
        };
        let id = status_id(&entry);
        gateway.with_controls(|book| book.settled(entry))?;
        if let Some(replayed) = gateway.store_new(&id)? {
            return Ok((StatusCode::OK, Json(replayed)));
        }
        return Ok((StatusCode::ACCEPTED, Json(status)));
    }
    let on_board = {
        // Whichever gateway a Station registered the Run at, it is on this one's board.
        let (by_run, by_brief) = gateway.mission_claims(mission.as_str()).await?;
        if by_run.iter().any(|held| held != operation.as_str()) {
            return Err(ApiError::not_found());
        }
        !by_run.is_empty() || by_brief.iter().any(|held| held == operation.as_str())
    };
    let registry = gateway.registry.clone().ok_or_else(ApiError::unavailable)?;
    let lookup = registry.clone();
    let (wanted_operation, wanted) = (operation.to_string(), mission.to_string());
    let named = request.station.clone();
    let (routing, skipped) = tokio::task::spawn_blocking(move || match named {
        Some(station) => {
            let known = lookup
                .stations(std::time::Duration::MAX)
                .map_err(SourceFailed::of("Station records"))?
                .iter()
                .any(|record| record.station() == station);
            Ok((
                if known {
                    Routing::To(Target {
                        station,
                        run: None,
                        current: None,
                    })
                } else {
                    Routing::Unknown
                },
                Vec::new(),
            ))
        }
        None => {
            let mut skipped = Vec::new();
            control_target(
                lookup.as_ref(),
                &wanted_operation,
                &wanted,
                on_board,
                action,
                &mut skipped,
            )
            .map(|routing| (routing, skipped))
        }
    })
    .await
    .map_err(|_| ApiError::internal())?
    .map_err(|failed| read_failed(action, mission.as_str(), failed))?;
    // Refused before anything is audited or queued.
    let target = match routing {
        Routing::To(target) => target,
        Routing::Unknown => return Err(ApiError::not_found()),
        // Nothing runs it and nothing can: the cancel is what the Registry already says.
        Routing::Ended(ended) if action == ControlAction::Cancel => {
            let at = unix_timestamp()?;
            let control_id =
                ControlId::new(control_id_of(&key)).map_err(|_| ApiError::internal())?;
            let audit = AuditRecord {
                id: Uuid::new_v4().to_string(),
                actor: crate::actor_of(&person),
                action: audit_action(action).to_owned(),
                operation: operation.to_string(),
                resource: None,
                target: mission.to_string(),
                at,
            };
            tokio::task::spawn_blocking(move || registry.record_audit(&audit))
                .await
                .map_err(|_| ApiError::internal())?
                .map_err(|_| ApiError::internal())?;
            let status = ControlStatus {
                control_id: control_id.to_string(),
                operation_id: operation.to_string(),
                mission_id: mission.to_string(),
                run_id: None,
                action: ai6_diptel::word_of(&action),
                agent: None,
                station_id: String::new(),
                status: "applied".to_owned(),
                state: Some(ended),
                reason: Some("the Mission had already ended".to_owned()),
                requested_by: person.id.clone(),
                requested_at: at,
                finished_at: Some(at),
                delivered_at: None,
                applied_at: Some(at),
                expires_at: at,
                station_seen: None,
                queued_ahead: 0,
                passed_over: skipped.clone(),
            };
            let entry = Entry {
                status: status.clone(),
                control: MissionControl::new(
                    control_id,
                    operation.clone(),
                    mission.clone(),
                    action,
                ),
                asked,
                key,
                created: Instant::now(),
                revision: 0,
            };
            let id = status_id(&entry);
            gateway.with_controls(|book| book.settled(entry))?;
            if let Some(replayed) = gateway.store_new(&id)? {
                return Ok((StatusCode::OK, Json(replayed)));
            }
            crate::timeline::record_control(&gateway, &status).await;
            return Ok((StatusCode::ACCEPTED, Json(status)));
        }
        Routing::NoStation | Routing::Ended(_) => return Err(no_station()),
    };
    // The Run current now is the one the control is bound to when the caller named none, so a
    // control that outlives it is never taken for its successor's.
    let run = match expected_run {
        Some(expected) if !target.is_current(expected.as_str(), acted.run.is_some()) => {
            return Err(ApiError::refused(
                StatusCode::CONFLICT,
                format!("Run {expected} is not the Mission's current Run: {ENDED_RUN}"),
            ));
        }
        Some(expected) => Some(expected),
        None => target
            .run
            .clone()
            .or_else(|| target.current.clone())
            .and_then(|current| RunId::new(current).ok()),
    };
    let control_id = ControlId::new(control_id_of(&key)).map_err(|_| ApiError::internal())?;
    let mut control = MissionControl::builder(
        control_id.clone(),
        operation.clone(),
        mission.clone(),
        action,
    );
    if let Some(run) = &run {
        control = control.run(run.clone());
    }
    if let Some(agent) = &request.agent {
        control = control
            .agent(agent.clone())
            .map_err(|_| ApiError::bad_request())?;
    }
    if let Some(message) = &request.message {
        control = control
            .message(message.clone())
            .map_err(|_| ApiError::bad_request())?;
    }
    let control = control.build();
    let requested_at = unix_timestamp()?;
    let audit = AuditRecord {
        id: Uuid::new_v4().to_string(),
        actor: crate::actor_of(&person),
        action: audit_action(action).to_owned(),
        operation: operation.to_string(),
        resource: None,
        target: mission.to_string(),
        at: requested_at,
    };
    let cancelled = (action == ControlAction::Cancel).then(|| mission.to_string());
    tokio::task::spawn_blocking(move || {
        registry.record_audit(&audit)?;
        // The time a cancel was first asked lets Headquarters settle the brief should its
        // Station never confirm.
        if let Some(mission) = cancelled {
            note_cancel(registry.as_ref(), &mission, requested_at)?;
        }
        Ok::<_, std::io::Error>(())
    })
    .await
    .map_err(|_| ApiError::internal())?
    .map_err(|_| ApiError::internal())?;
    let status = ControlStatus {
        control_id: control_id.to_string(),
        operation_id: operation.to_string(),
        mission_id: mission.to_string(),
        run_id: run.map(|run| run.to_string()),
        action: ai6_diptel::word_of(&action),
        agent: request.agent,
        station_id: target.station,
        status: "queued".to_owned(),
        state: None,
        reason: None,
        requested_by: person.id,
        requested_at,
        finished_at: None,
        delivered_at: None,
        applied_at: None,
        expires_at: requested_at + gateway.config.unex().controls.ttl.0.as_secs_f64(),
        station_seen: None,
        queued_ahead: 0,
        passed_over: skipped,
    };
    let entry = Entry {
        status,
        control,
        asked,
        key,
        created: Instant::now(),
        revision: 0,
    };
    let id = status_id(&entry);
    // A request that came in twice at this gateway meets itself here; one that came in at another
    // meets it in the Registry, below.
    let inserted = gateway.with_controls(|book| match book.entries.get(&id) {
        Some(held) if held.asked == entry.asked => Inserted::Replay(Box::new(held.status.clone())),
        Some(_) => Inserted::Other,
        None => match book.insert(entry) {
            Ok(status) => Inserted::New(Box::new(status)),
            Err(error) => Inserted::Refused(error),
        },
    })?;
    let status = match inserted {
        Inserted::New(status) => *status,
        Inserted::Replay(status) => return Ok((StatusCode::OK, Json(*status))),
        Inserted::Other => return Err(ApiError::from(GatewayError::Conflict)),
        Inserted::Refused(error) => return Err(ApiError::from(error)),
    };
    match gateway.store_new(&id) {
        Ok(Some(replayed)) => return Ok((StatusCode::OK, Json(replayed))),
        Ok(None) => {}
        Err(error) => {
            gateway.with_controls(|book| book.remove(&id))?;
            return Err(error);
        }
    }
    gateway.control_ready.notify_waiters();
    Ok((StatusCode::ACCEPTED, Json(gateway.describe(status).await?)))
}

pub(crate) async fn control_status(
    State(gateway): State<Gateway>,
    headers: HeaderMap,
    Path((operation_id, mission_id, control_id)): Path<(String, String, String)>,
) -> Result<Json<ControlStatus>, ApiError> {
    let mission_id = crate::mission_key(&gateway, &mission_id).await?;
    let person = resolve_user(&gateway, bearer(&headers)?).await?;
    let operation = OperationId::new(operation_id).map_err(|_| ApiError::bad_request())?;
    authorize_operation_action(&gateway, person, &operation, "mission.read").await?;
    let known = gateway.with_controls(|book| {
        book.entries
            .get(&control_id)
            .map(|entry| entry.status.clone())
    })?;
    // One this gateway has not read yet (it was asked at another a moment ago) is read from the
    // Registry, by its id.
    let known = match (known, gateway.registry.clone()) {
        (None, Some(registry)) => {
            let id = control_id.clone();
            tokio::task::spawn_blocking(move || registry.control(&id))
                .await
                .map_err(|_| ApiError::internal())?
                .ok()
                .flatten()
                .map(|record| status_of(record, gateway.config.unex().controls.ttl.0))
        }
        (known, _) => known,
    };
    let status = known
        .filter(|status| {
            status.operation_id == operation.as_str() && status.mission_id == mission_id
        })
        .ok_or_else(ApiError::not_found)?;
    Ok(Json(gateway.describe(status).await?))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct ControlPoll {
    station: String,
    wait_ms: Option<u64>,
    /// Set by a Station on its first ask after starting: what it was handed before and never
    /// reported on is handed to it again.
    #[serde(default)]
    fresh: bool,
}

pub(crate) async fn next_station_control(
    State(gateway): State<Gateway>,
    headers: HeaderMap,
    Query(poll): Query<ControlPoll>,
) -> Result<Response, ApiError> {
    gateway.authenticate_station(bearer(&headers)?)?;
    StationSettings::try_new(poll.station.clone(), 1).map_err(|_| ApiError::bad_request())?;
    let table = &gateway.config.unex().controls;
    let wait = poll
        .wait_ms
        .map_or(table.poll_wait.0, Duration::from_millis);
    let wait = table
        .max_poll_wait
        .get()
        .map_or(wait, |most| wait.min(most));
    let Some(control) = gateway
        .next_control(&poll.station, wait, poll.fresh)
        .await?
    else {
        return Response::builder()
            .status(StatusCode::NO_CONTENT)
            .body(Body::empty())
            .map_err(|_| ApiError::internal());
    };
    let (_, frame) = control_frames(&control).map_err(|_| ApiError::internal())?;
    let mut response = Response::new(Body::from(frame));
    response.headers_mut().insert(
        "content-type",
        HeaderValue::from_static("application/vnd.ai6.guatiao"),
    );
    Ok(response)
}

/// The body a Station reports a control's outcome with.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct ControlReport {
    station: String,
    outcome: String,
    state: Option<String>,
    reason: Option<String>,
}

impl From<ai6_diptel::station::ControlReport> for ControlReport {
    /// What a Station reported on its link, read as the HTTP route reads it.
    fn from(report: ai6_diptel::station::ControlReport) -> Self {
        Self {
            station: report.station,
            outcome: report.outcome,
            state: report.state,
            reason: report.reason,
        }
    }
}

pub(crate) async fn report_station_control(
    State(gateway): State<Gateway>,
    headers: HeaderMap,
    Path(control_id): Path<String>,
    axum::Extension(caller): axum::Extension<crate::station_auth::StationCaller>,
    Json(report): Json<ControlReport>,
) -> Result<StatusCode, ApiError> {
    gateway.authenticate_station(bearer(&headers)?)?;
    caller.admits(&report.station)?;
    gateway.finish_station_control(&control_id, report).await?;
    Ok(StatusCode::NO_CONTENT)
}

impl Gateway {
    /// Records `report` as the outcome of control `control_id`, which the Station it names was
    /// handed. The HTTP route and the Station's link both come here.
    pub(crate) async fn finish_station_control(
        &self,
        control_id: &str,
        mut report: ControlReport,
    ) -> Result<(), ApiError> {
        StationSettings::try_new(report.station.clone(), 1).map_err(|_| ApiError::bad_request())?;
        if !matches!(report.outcome.as_str(), "applied" | "rejected")
            || report
                .state
                .as_deref()
                .is_some_and(|state| !MISSION_STATES.contains(&state))
        {
            return Err(ApiError::bad_request());
        }
        report.reason = report.reason.map(|reason| {
            reason
                .chars()
                .filter(|character| !character.is_control())
                .take(self.config.unex().controls.reason_chars.or_max())
                .collect()
        });
        let wall = unix_timestamp()?;
        let station = report.station.clone();
        if self.registry.is_none() {
            let finished = self
                .with_controls(|book| book.finish(control_id, &station, &report, wall))?
                .map_err(ApiError::from)?;
            crate::timeline::record_control(self, &finished).await;
            return Ok(());
        }
        // Decided on the record the Registry holds, which no other gateway can change at the same
        // time: a control is finished once, by the Station it was handed to.
        let mut refused = Some(GatewayError::NotFound);
        let held = self.change_control(control_id, &mut |held| {
            let Some(held) = held else {
                refused = Some(GatewayError::NotFound);
                return Ok(ControlChange::Keep);
            };
            if held.station != station {
                refused = Some(GatewayError::Forbidden);
                return Ok(ControlChange::Keep);
            }
            if !held.is_open() {
                refused = Some(GatewayError::Conflict);
                return Ok(ControlChange::Keep);
            }
            refused = None;
            Ok(ControlChange::Put(Box::new(ControlRecord {
                status: report.outcome.clone(),
                state: report.state.clone(),
                reason: report.reason.clone(),
                finished_at: Some(wall),
                applied_at: (report.outcome == "applied").then_some(wall),
                ..held.clone()
            })))
        })?;
        if let Some(refused) = refused {
            return Err(ApiError::from(refused));
        }
        let finished = held.map(|record| status_of(record, self.config.unex().controls.ttl.0));
        if let Some(finished) = finished {
            crate::timeline::record_control(self, &finished).await;
        }
        Ok(())
    }
}

impl Gateway {
    /// `status` with what an operator needs to tell a queued control from a lost one: how many
    /// wait ahead of it and when its Station last checked in.
    async fn describe(&self, mut status: ControlStatus) -> Result<ControlStatus, ApiError> {
        if !status.is_open() {
            return Ok(status);
        }
        let (id, station) = (status.control_id.clone(), status.station_id.clone());
        status.queued_ahead = self.with_controls(|book| {
            book.pending
                .get(&station)
                .and_then(|queue| queue.iter().position(|queued| *queued == id))
                .unwrap_or(0)
        })?;
        if let Some(registry) = self.registry.clone() {
            let station = status.station_id.clone();
            status.station_seen = tokio::task::spawn_blocking(move || {
                registry
                    .stations(Duration::MAX)
                    .ok()?
                    .iter()
                    .find(|record| record.station() == station)
                    .map(ai6::StationRecord::seen)
            })
            .await
            .map_err(|_| ApiError::internal())?;
        }
        Ok(status)
    }
}

fn status_id(entry: &Entry) -> String {
    entry.status.control_id.clone()
}

fn store_unavailable() -> ApiError {
    ApiError {
        status: StatusCode::SERVICE_UNAVAILABLE,
        message: std::borrow::Cow::Borrowed("the control queue could not be stored"),
        retry_after_seconds: Some(5),
        reason: None,
    }
}

/// The status a control's record says it has.
fn status_of(record: ControlRecord, ttl: Duration) -> ControlStatus {
    ControlStatus {
        control_id: record.control_id,
        operation_id: record.operation,
        mission_id: record.mission,
        run_id: record.run,
        action: record.action,
        agent: record.agent,
        station_id: record.station,
        status: record.status,
        state: record.state,
        reason: record.reason,
        requested_by: record.requested_by,
        requested_at: record.requested_at,
        finished_at: record.finished_at,
        delivered_at: record.delivered_at,
        applied_at: record.applied_at,
        expires_at: record.requested_at + ttl.as_secs_f64(),
        station_seen: None,
        queued_ahead: 0,
        passed_over: Vec::new(),
    }
}

/// A control read back from the Registry, with the time it has already waited.
fn entry_of(record: ControlRecord, wall: f64, ttl: Duration) -> Result<Entry, String> {
    let action = ai6_diptel::from_word::<ControlAction>(&record.action)
        .ok_or_else(|| format!("control {} names an unknown action", record.control_id))?;
    let bad = |what: &str| format!("control {} has an invalid {what}", record.control_id);
    let mut control = MissionControl::builder(
        ControlId::new(record.control_id.clone()).map_err(|_| bad("id"))?,
        OperationId::new(record.operation.clone()).map_err(|_| bad("Operation"))?,
        MissionId::new(record.mission.clone()).map_err(|_| bad("Mission"))?,
        action,
    );
    if let Some(run) = &record.run {
        control = control.run(RunId::new(run.clone()).map_err(|_| bad("Run"))?);
    }
    if let Some(agent) = &record.agent {
        control = control.agent(agent.clone()).map_err(|_| bad("Agent"))?;
    }
    if let Some(message) = &record.message {
        control = control
            .message(message.clone())
            .map_err(|_| bad("message"))?;
    }
    let control = control.build();
    let waited = Duration::try_from_secs_f64((wall - record.requested_at).max(0.0))
        .unwrap_or(Duration::ZERO);
    let status = status_of(record.clone(), ttl);
    Ok(Entry {
        asked: Asked {
            action,
            agent: record.agent.clone(),
            message: record.message.clone(),
            run: record.asked_run.clone(),
        },
        key: IdempotencyKey {
            actor: record.actor,
            operation: record.operation.clone(),
            mission: record.mission.clone(),
            key: record.idempotency_key,
        },
        created: Instant::now()
            .checked_sub(waited)
            .unwrap_or_else(Instant::now),
        revision: 0,
        control,
        status,
    })
}

fn no_station() -> ApiError {
    ApiError {
        status: StatusCode::SERVICE_UNAVAILABLE,
        message: std::borrow::Cow::Borrowed("no Station can take the control now"),
        retry_after_seconds: Some(15),
        reason: None,
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use std::collections::BTreeMap;
    use std::net::SocketAddr;
    use std::sync::Arc;

    use ai6::FileRegistry;
    use ai6::guatiao::library::ProviderError;
    use ai6::{
        Attempt, Authenticator, Directory, Lookup, NewRun, Person, Verdict, access_from_text,
    };
    use ai6_diptel::{FrameReceiver, IncomingFrame};

    use super::*;
    use crate::{AccessProviders, GatewayConfig, GatewayLimits, issue_access_token_record};

    pub(crate) const STATION_TOKEN: &str = "m-token-that-is-long-enough-for-testing";

    pub(crate) struct People;

    impl Authenticator for People {
        fn authenticate(&self, _attempt: Attempt) -> Result<Verdict, ProviderError> {
            Ok(Verdict::Invalid)
        }
    }

    impl Directory for People {
        fn lookup(&self, lookup: Lookup) -> Result<Option<Person>, ProviderError> {
            Ok(["operator-007", "viewer-007", "ortiz-007"]
                .contains(&lookup.value.as_str())
                .then(|| Person {
                    id: lookup.value.clone(),
                    display_name: match lookup.value.as_str() {
                        "operator-007" => Some("Ada Lovelace".to_owned()),
                        "ortiz-007" => Some("Ortiz Vega, Ana M".to_owned()),
                        _ => None,
                    },
                    attributes: if lookup.value == "ortiz-007" {
                        [
                            ("givenName", "Ana"),
                            ("initials", "M"),
                            ("sn", "Ortiz Vega"),
                        ]
                        .into_iter()
                        .map(|(key, value)| {
                            (
                                key.to_owned(),
                                guatiao_serde::from_serde(serde_json::json!(value)).unwrap(),
                            )
                        })
                        .collect()
                    } else {
                        BTreeMap::new()
                    },
                    email: (lookup.value == "ortiz-007").then(|| "ana@example.org".to_owned()),
                    name: lookup.value,
                    ..Person::default()
                }))
        }
    }

    /// A served gateway over a Registry where Station `worker` holds `mission-g`'s Run
    /// `run-g` in Operation G and `hq` is the Headquarters Station.
    pub(crate) struct Served {
        pub(crate) base: String,
        pub(crate) registry: FileRegistry,
        pub(crate) operator: String,
        pub(crate) viewer: String,
        server: tokio::task::JoinHandle<()>,
        pub(crate) directory: CaseDir,
        /// What else a case's gateway reads, which goes with it.
        pub(crate) roster: Option<CaseDir>,
    }

    impl Drop for Served {
        fn drop(&mut self) {
            self.server.abort();
        }
    }

    /// A case's temporary directory. A gateway may be in the middle of a write as the case ends, which
    /// keeps a directory from being empty or makes it again, so the removal is repeated until the
    /// directory has stayed away for a moment; a file Registry whose directory is gone starts no
    /// further write.
    pub(crate) struct CaseDir(tempfile::TempDir);

    impl CaseDir {
        pub(crate) fn new() -> Self {
            Self(tempfile::tempdir().unwrap())
        }
    }

    impl std::ops::Deref for CaseDir {
        type Target = tempfile::TempDir;

        fn deref(&self) -> &tempfile::TempDir {
            &self.0
        }
    }

    /// The text of every file below `directory`.
    #[cfg(feature = "cli")]
    pub(crate) fn text_below(directory: &std::path::Path) -> String {
        let mut text = String::new();
        for entry in std::fs::read_dir(directory).into_iter().flatten().flatten() {
            let path = entry.path();
            if path.is_dir() {
                text.push_str(&text_below(&path));
            } else if let Ok(bytes) = std::fs::read(&path) {
                text.push_str(&String::from_utf8_lossy(&bytes));
            }
        }
        text
    }

    impl Drop for CaseDir {
        fn drop(&mut self) {
            let mut away = 0;
            for _ in 0..200 {
                if self.path().exists() {
                    away = 0;
                    let _ = std::fs::remove_dir_all(self.path());
                } else {
                    away += 1;
                    if away > 5 {
                        return;
                    }
                }
                std::thread::sleep(std::time::Duration::from_millis(15));
            }
        }
    }

    /// The relay key the gateways of these cases share.
    pub(crate) fn test_relay_key() -> crate::relay::RelayKey {
        crate::relay::RelayKey::parse(&base64::Engine::encode(
            &base64::engine::general_purpose::URL_SAFE_NO_PAD,
            [7u8; 32],
        ))
        .unwrap()
    }

    /// Operator 007 may read, control and audit Operation G, and audit Station `worker`;
    /// viewer 007 may read and audit G.
    pub(crate) const ROLES: &str = r#"
        [role.viewer]
        actions = ["mission.read", "audit.read"]

        [role.operator]
        actions = ["mission.read", "mission.control", "audit.read"]

        [[rule]]
        subject = "person:viewer-007"
        scope = "operation:G"
        role = "viewer"

        [[rule]]
        subject = "person:operator-007"
        scope = "operation:G"
        role = "operator"

        [role.station-auditor]
        actions = ["audit.read"]

        [[rule]]
        subject = "person:operator-007"
        scope = "station:worker"
        role = "station-auditor"
    "#;

    pub(crate) async fn served() -> Served {
        served_with(ROLES).await
    }

    /// As [`served`], with another role policy for `operator-007` and `viewer-007`.
    pub(crate) async fn served_with(roles: &str) -> Served {
        served_with_roster(roles, None).await
    }

    /// As [`served_with`], serving roster administration from `roster`.
    pub(crate) async fn served_with_roster(
        roles: &str,
        roster: Option<Arc<dyn ai6::ConfigProvider>>,
    ) -> Served {
        served_with_unex(roles, roster, None).await
    }

    /// As [`served_with_roster`], with the `unex` record's limits when given.
    pub(crate) async fn served_with_unex(
        roles: &str,
        roster: Option<Arc<dyn ai6::ConfigProvider>>,
        unex: Option<ai6::UnexLimits>,
    ) -> Served {
        served_configured(roles, roster, unex, |gateway| gateway).await
    }

    /// As [`served_with_unex`], with `configure` applied to the gateway before it serves.
    pub(crate) async fn served_configured(
        roles: &str,
        roster: Option<Arc<dyn ai6::ConfigProvider>>,
        unex: Option<ai6::UnexLimits>,
        configure: impl FnOnce(Gateway) -> Gateway,
    ) -> Served {
        let directory = CaseDir::new();
        let registry = FileRegistry::open(directory.path());
        for (station, operations) in [("hq", vec![]), ("worker", vec!["G", "L"])] {
            registry
                .check_in(
                    station,
                    serde_json::from_value(serde_json::json!({ "operations": operations }))
                        .unwrap(),
                )
                .unwrap();
        }
        registry.elect("hq", Duration::from_secs(120)).unwrap();
        registry
            .open_run(
                NewRun::builder("record-g", "mission-g", "worker")
                    .operation("G")
                    .provider_id("run-g")
                    .build(),
                Duration::from_secs(60),
            )
            .unwrap();
        let authorizer = access_from_text(
            ai6::bootstrap::format::Format::Toml,
            roles,
            ai6::Limit::UNBOUNDED,
        )
        .unwrap();
        let gateway = Gateway::with_registry(
            GatewayConfig::new(
                "https://localhost",
                STATION_TOKEN,
                GatewayLimits::default(),
                Duration::from_secs(30),
                Duration::from_secs(30),
            )
            .unwrap()
            .unex_limits(unex.unwrap_or_default()),
            Arc::new(registry.clone()),
        )
        .access_providers(AccessProviders::new(
            Arc::new(People),
            Arc::new(People),
            Arc::new(authorizer),
        ))
        .relay_key(test_relay_key());
        let gateway = match roster {
            Some(roster) => gateway.roster(roster),
            None => gateway,
        };
        let gateway = configure(gateway);
        for (operation, mission, run) in [("G", "mission-g", "run-g"), ("L", "mission-l", "run-l")]
        {
            gateway
                .register_run(
                    STATION_TOKEN,
                    OperationId::new(operation).unwrap(),
                    MissionId::new(mission).unwrap(),
                    RunId::new(run).unwrap(),
                )
                .await
                .unwrap();
        }
        let operator = issue_access_token_record(
            Arc::new(registry.clone()),
            "operator-007".to_owned(),
            Duration::from_secs(600),
            ai6::TimeLimit::UNBOUNDED,
        )
        .await
        .ok()
        .unwrap()
        .token;
        let viewer = issue_access_token_record(
            Arc::new(registry.clone()),
            "viewer-007".to_owned(),
            Duration::from_secs(600),
            ai6::TimeLimit::UNBOUNDED,
        )
        .await
        .ok()
        .unwrap()
        .token;
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        let router = gateway.router();
        let server = tokio::spawn(async move {
            let _ = axum::serve(
                listener,
                router.into_make_service_with_connect_info::<SocketAddr>(),
            )
            .await;
        });
        Served {
            base,
            registry,
            operator,
            viewer,
            server,
            directory,
            roster: None,
        }
    }

    /// A gateway started afresh over the Registry of `served`: it has received no lifecycle
    /// frame, as after a restart.
    pub(crate) struct Restarted {
        pub(crate) base: String,
        pub(crate) gateway: Gateway,
        server: tokio::task::JoinHandle<()>,
    }

    impl Drop for Restarted {
        fn drop(&mut self) {
            self.server.abort();
        }
    }

    pub(crate) async fn restarted(served: &Served) -> Restarted {
        restarted_with(served, ai6::UnexLimits::default()).await
    }

    /// As [`restarted`], under `limits`.
    pub(crate) async fn restarted_with(served: &Served, limits: ai6::UnexLimits) -> Restarted {
        restarted_configured(served, limits, |gateway| gateway).await
    }

    /// As [`restarted_with`], with `configure` applied to the gateway before it serves.
    pub(crate) async fn restarted_configured(
        served: &Served,
        limits: ai6::UnexLimits,
        configure: impl FnOnce(Gateway) -> Gateway,
    ) -> Restarted {
        let authorizer = access_from_text(
            ai6::bootstrap::format::Format::Toml,
            ROLES,
            ai6::Limit::UNBOUNDED,
        )
        .unwrap();
        let gateway = Gateway::with_registry(
            GatewayConfig::new(
                "https://localhost",
                STATION_TOKEN,
                GatewayLimits::default(),
                Duration::from_secs(30),
                Duration::from_secs(30),
            )
            .unwrap()
            .unex_limits(limits),
            Arc::new(served.registry.clone()),
        )
        .access_providers(AccessProviders::new(
            Arc::new(People),
            Arc::new(People),
            Arc::new(authorizer),
        ))
        .relay_key(test_relay_key());
        let gateway = configure(gateway);
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        let router = gateway.clone().router();
        let server = tokio::spawn(async move {
            let _ = axum::serve(
                listener,
                router.into_make_service_with_connect_info::<SocketAddr>(),
            )
            .await;
        });
        Restarted {
            base,
            gateway,
            server,
        }
    }

    pub(crate) async fn ask(
        served: &Served,
        token: &str,
        operation: &str,
        mission: &str,
        body: serde_json::Value,
    ) -> reqwest::Response {
        reqwest::Client::new()
            .post(format!(
                "{}/v1/user/operations/{operation}/missions/{mission}/actions",
                served.base
            ))
            .bearer_auth(token)
            .json(&body)
            .send()
            .await
            .unwrap()
    }

    pub(crate) async fn take(served: &Served, station: &str) -> Option<MissionControl> {
        take_at(&served.base, station).await
    }

    /// As [`take`], from the gateway serving at `base`.
    pub(crate) async fn take_at(base: &str, station: &str) -> Option<MissionControl> {
        let response = reqwest::Client::new()
            .get(format!(
                "{base}/v1/station/controls/next?station={station}&wait_ms=50"
            ))
            .bearer_auth(STATION_TOKEN)
            .send()
            .await
            .unwrap();
        if response.status() == StatusCode::NO_CONTENT {
            return None;
        }
        assert_eq!(response.status(), StatusCode::OK);
        let frame = response.bytes().await.unwrap();
        let template = MissionControl::new(
            ControlId::new("schema").unwrap(),
            OperationId::new("schema").unwrap(),
            MissionId::new("schema").unwrap(),
            ControlAction::Cancel,
        );
        let mut receiver = FrameReceiver::new();
        receiver
            .accept(&control_frames(&template).unwrap().0)
            .unwrap();
        match receiver.accept(&frame).unwrap() {
            Some(IncomingFrame::Control(control)) => Some(control),
            other => panic!("expected a control, got {other:?}"),
        }
    }

    pub(crate) async fn report(
        served: &Served,
        control_id: &str,
        body: serde_json::Value,
    ) -> StatusCode {
        report_at(&served.base, control_id, body).await
    }

    /// As [`report`], to the gateway serving at `base`.
    pub(crate) async fn report_at(
        base: &str,
        control_id: &str,
        body: serde_json::Value,
    ) -> StatusCode {
        reqwest::Client::new()
            .post(format!("{base}/v1/station/controls/{control_id}/result"))
            .bearer_auth(STATION_TOKEN)
            .json(&body)
            .send()
            .await
            .unwrap()
            .status()
    }

    async fn status(served: &Served, control_id: &str) -> serde_json::Value {
        reqwest::Client::new()
            .get(format!(
                "{}/v1/user/operations/G/missions/mission-g/actions/{control_id}",
                served.base
            ))
            .bearer_auth(&served.viewer)
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap()
    }

    #[tokio::test]
    async fn a_control_reaches_the_station_holding_the_run_and_reports_its_outcome() {
        let served = served().await;
        let asked = ask(
            &served,
            &served.operator,
            "G",
            "mission-g",
            serde_json::json!({"action": "cancel", "idempotency_key": "cancel-1"}),
        )
        .await;
        assert_eq!(asked.status(), StatusCode::ACCEPTED);
        let queued: serde_json::Value = asked.json().await.unwrap();
        assert_eq!(queued["status"], "queued");
        assert_eq!(queued["station_id"], "worker");
        assert_eq!(queued["run_id"], "run-g");
        assert_eq!(queued["requested_by"], "operator-007");
        let control_id = queued["control_id"].as_str().unwrap().to_owned();

        // A retried request returns the same control; a different one under the key is refused.
        let replay = ask(
            &served,
            &served.operator,
            "G",
            "mission-g",
            serde_json::json!({"action": "cancel", "idempotency_key": "cancel-1"}),
        )
        .await;
        assert_eq!(replay.status(), StatusCode::OK);
        let replayed: serde_json::Value = replay.json().await.unwrap();
        assert_eq!(replayed["control_id"], control_id.as_str());
        let reused = ask(
            &served,
            &served.operator,
            "G",
            "mission-g",
            serde_json::json!({"action": "retry", "idempotency_key": "cancel-1"}),
        )
        .await;
        assert_eq!(reused.status(), StatusCode::CONFLICT);

        // Only the Station holding the Run is handed the control, once.
        assert!(take(&served, "hq").await.is_none());
        let control = take(&served, "worker").await.unwrap();
        assert!(take(&served, "worker").await.is_none());
        assert_eq!(control.control_id().as_str(), control_id);
        assert_eq!(control.action(), ControlAction::Cancel);
        assert_eq!(control.operation_id().as_str(), "G");
        assert_eq!(control.mission_id().as_str(), "mission-g");
        assert_eq!(control.run_id().unwrap().as_str(), "run-g");
        assert_eq!(status(&served, &control_id).await["status"], "delivered");

        let wrong_station = report(
            &served,
            &control_id,
            serde_json::json!({"station": "hq", "outcome": "applied", "state": "abandoned", "reason": null}),
        )
        .await;
        assert_eq!(wrong_station, StatusCode::FORBIDDEN);
        let reported = report(
            &served,
            &control_id,
            serde_json::json!({"station": "worker", "outcome": "applied", "state": "abandoned", "reason": null}),
        )
        .await;
        assert_eq!(reported, StatusCode::NO_CONTENT);
        let finished = status(&served, &control_id).await;
        assert_eq!(finished["status"], "applied");
        assert_eq!(finished["state"], "abandoned");
        assert!(finished["finished_at"].as_f64().is_some());
        let again = report(
            &served,
            &control_id,
            serde_json::json!({"station": "worker", "outcome": "rejected", "state": null, "reason": "late"}),
        )
        .await;
        assert_eq!(again, StatusCode::CONFLICT);

        let audit = served.registry.list_audit(10).unwrap();
        assert!(audit.iter().any(|record| record.action == "mission.cancel"
            && record.actor == "operator-007"
            && record.target == "mission-g"
            && record.operation == "G"));
    }

    #[tokio::test]
    async fn queued_controls_survive_a_gateway_restart() {
        let served = served().await;
        let asked = ask(
            &served,
            &served.operator,
            "G",
            "mission-g",
            serde_json::json!({"action": "cancel", "idempotency_key": "cancel-r"}),
        )
        .await;
        assert_eq!(asked.status(), StatusCode::ACCEPTED);
        let queued: serde_json::Value = asked.json().await.unwrap();
        let control_id = queued["control_id"].as_str().unwrap().to_owned();
        let handed = take(&served, "worker").await.unwrap();
        assert_eq!(handed.control_id().as_str(), control_id);
        let waiting = ask(
            &served,
            &served.operator,
            "G",
            "mission-g",
            serde_json::json!({"action": "interrupt", "idempotency_key": "interrupt-r"}),
        )
        .await;
        let waiting: serde_json::Value = waiting.json().await.unwrap();
        let waiting_id = waiting["control_id"].as_str().unwrap().to_owned();

        // The gateway restarts with a control delivered and one still queued.
        let restarted = restarted(&served).await;
        let first = take_at(&restarted.base, "worker").await.unwrap();
        assert_eq!(
            first.control_id().as_str(),
            waiting_id,
            "the queued one is kept"
        );
        assert!(take_at(&restarted.base, "worker").await.is_none());
        // The Station restarts too and asks afresh: what it never reported on comes again.
        let again = reqwest::Client::new()
            .get(format!(
                "{}/v1/station/controls/next?station=worker&wait_ms=50&fresh=true",
                restarted.base
            ))
            .bearer_auth(STATION_TOKEN)
            .send()
            .await
            .unwrap();
        assert_eq!(again.status(), StatusCode::OK);
        let outcome = serde_json::json!({"station": "worker", "outcome": "applied", "state": "abandoned", "reason": null});
        assert_eq!(
            report_at(&restarted.base, &control_id, outcome).await,
            StatusCode::NO_CONTENT,
            "a control taken before the restart still reports"
        );
        // A repeated request is still the same control.
        let replay = reqwest::Client::new()
            .post(format!(
                "{}/v1/user/operations/G/missions/mission-g/actions",
                restarted.base
            ))
            .bearer_auth(&served.operator)
            .json(&serde_json::json!({"action": "cancel", "idempotency_key": "cancel-r"}))
            .send()
            .await
            .unwrap();
        assert_eq!(replay.status(), StatusCode::OK);
        let replayed: serde_json::Value = replay.json().await.unwrap();
        assert_eq!(replayed["control_id"], control_id.as_str());
    }

    #[tokio::test]
    async fn a_queued_control_reports_when_it_expires_and_how_many_wait_ahead() {
        let served = served().await;
        let mut asked = Vec::new();
        for (action, key) in [("cancel", "first"), ("interrupt", "second")] {
            let response = ask(
                &served,
                &served.operator,
                "G",
                "mission-g",
                serde_json::json!({"action": action, "idempotency_key": key}),
            )
            .await;
            assert_eq!(response.status(), StatusCode::ACCEPTED);
            asked.push(response.json::<serde_json::Value>().await.unwrap());
        }
        let ttl = ai6::ControlLimits::default().ttl.0.as_secs_f64();
        assert_eq!(asked[0]["queued_ahead"], 0);
        assert_eq!(asked[1]["queued_ahead"], 1);
        for status in &asked {
            let requested = status["requested_at"].as_f64().unwrap();
            assert_eq!(status["expires_at"].as_f64().unwrap(), requested + ttl);
            assert!(
                status["station_seen"].as_f64().is_some(),
                "worker checked in"
            );
        }
        // Read again, the second still has one ahead; once the first is taken, none.
        let second = asked[1]["control_id"].as_str().unwrap();
        assert_eq!(status(&served, second).await["queued_ahead"], 1);
        take(&served, "worker").await.unwrap();
        assert_eq!(status(&served, second).await["queued_ahead"], 0);
    }

    /// Limits under which an open control expires after a second.
    fn quick_expiry() -> ai6::UnexLimits {
        let mut limits = ai6::UnexLimits::default();
        limits.controls.ttl = ai6::Seconds(Duration::from_secs(1));
        limits
    }

    async fn ask_cancel(served: &Served, key: &str) -> serde_json::Value {
        let asked = ask(
            served,
            &served.operator,
            "G",
            "mission-g",
            serde_json::json!({"action": "cancel", "idempotency_key": key}),
        )
        .await;
        assert_eq!(asked.status(), StatusCode::ACCEPTED);
        asked.json().await.unwrap()
    }

    #[tokio::test]
    async fn an_undelivered_control_expires_as_undelivered_naming_the_station() {
        let served = served_with_unex(ROLES, None, Some(quick_expiry())).await;
        let queued = ask_cancel(&served, "undelivered").await;
        let id = queued["control_id"].as_str().unwrap().to_owned();
        tokio::time::sleep(Duration::from_millis(1_500)).await;

        let expired = status(&served, &id).await;
        assert_eq!(expired["status"], "expired_undelivered", "{expired}");
        let reason = expired["reason"].as_str().unwrap();
        assert!(reason.contains("worker"), "{reason}");
        assert!(reason.contains("never took it"), "{reason}");
        assert!(reason.contains("last check-in"), "{reason}");
        assert!(expired["delivered_at"].is_null(), "{expired}");
        assert!(expired["applied_at"].is_null(), "{expired}");
        assert!(expired["finished_at"].as_f64().is_some(), "{expired}");
        let held = served.registry.control(&id).unwrap().unwrap();
        assert_eq!(held.status, "expired_undelivered");
        assert!(held.reason.unwrap().contains("worker"));
        assert!(
            take(&served, "worker").await.is_none(),
            "an expired control is not handed out"
        );
    }

    #[tokio::test]
    async fn a_delivered_unanswered_control_expires_as_unanswered() {
        let served = served_with_unex(ROLES, None, Some(quick_expiry())).await;
        let queued = ask_cancel(&served, "unanswered").await;
        let id = queued["control_id"].as_str().unwrap().to_owned();
        take(&served, "worker").await.unwrap();
        tokio::time::sleep(Duration::from_millis(1_500)).await;

        let expired = status(&served, &id).await;
        assert_eq!(expired["status"], "expired_unanswered", "{expired}");
        let reason = expired["reason"].as_str().unwrap();
        assert!(reason.contains("worker"), "{reason}");
        assert!(reason.contains("never answered"), "{reason}");
        assert!(expired["delivered_at"].as_f64().is_some(), "{expired}");
        assert!(expired["applied_at"].is_null(), "{expired}");
        let held = served.registry.control(&id).unwrap().unwrap();
        assert_eq!(held.status, "expired_unanswered");
    }

    #[tokio::test]
    async fn a_control_taken_at_another_gateway_expires_as_unanswered_not_undelivered() {
        let served = served_with_unex(ROLES, None, Some(quick_expiry())).await;
        let queued = ask_cancel(&served, "elsewhere").await;
        let id = queued["control_id"].as_str().unwrap().to_owned();
        // Another gateway hands it to the Station: the Registry says delivered whatever this
        // gateway's copy still says.
        served
            .registry
            .update_control(&id, &mut |held| {
                Ok(held.map_or(ControlChange::Keep, |held| {
                    ControlChange::Put(Box::new(ControlRecord {
                        status: "delivered".to_owned(),
                        ..held.clone()
                    }))
                }))
            })
            .unwrap();
        tokio::time::sleep(Duration::from_millis(1_500)).await;

        let expired = status(&served, &id).await;
        assert_eq!(expired["status"], "expired_unanswered", "{expired}");
        let held = served.registry.control(&id).unwrap().unwrap();
        assert_eq!(held.status, "expired_unanswered");
    }

    #[tokio::test]
    async fn a_control_reports_when_it_was_delivered_and_when_it_was_applied() {
        let served = served().await;
        let queued = ask_cancel(&served, "times").await;
        let id = queued["control_id"].as_str().unwrap().to_owned();
        assert!(queued["delivered_at"].is_null(), "{queued}");
        assert!(queued["applied_at"].is_null(), "{queued}");
        let requested = queued["requested_at"].as_f64().unwrap();

        take(&served, "worker").await.unwrap();
        let delivered = status(&served, &id).await;
        assert_eq!(delivered["status"], "delivered");
        let delivered_at = delivered["delivered_at"].as_f64().unwrap();
        assert!(delivered_at >= requested, "{delivered}");
        assert!(delivered["applied_at"].is_null(), "{delivered}");

        let reported = report(
            &served,
            &id,
            serde_json::json!({"station": "worker", "outcome": "applied", "state": "abandoned", "reason": null}),
        )
        .await;
        assert_eq!(reported, StatusCode::NO_CONTENT);
        let applied = status(&served, &id).await;
        assert_eq!(applied["status"], "applied");
        assert_eq!(applied["delivered_at"].as_f64().unwrap(), delivered_at);
        assert!(applied["applied_at"].as_f64().unwrap() >= delivered_at);

        // A rejected control was delivered and never applied.
        let queued = ask_cancel(&served, "times-rejected").await;
        let id = queued["control_id"].as_str().unwrap().to_owned();
        take(&served, "worker").await.unwrap();
        let reported = report(
            &served,
            &id,
            serde_json::json!({"station": "worker", "outcome": "rejected", "state": null, "reason": "no"}),
        )
        .await;
        assert_eq!(reported, StatusCode::NO_CONTENT);
        let rejected = status(&served, &id).await;
        assert_eq!(rejected["status"], "rejected");
        assert!(rejected["delivered_at"].as_f64().is_some(), "{rejected}");
        assert!(rejected["applied_at"].is_null(), "{rejected}");
    }

    #[tokio::test]
    async fn a_cancel_of_a_mission_with_an_unreadable_run_record_is_queued() {
        let served = served().await;
        std::fs::write(served.directory.path().join("runs/record-g.json"), "{").unwrap();
        let retry = ask(
            &served,
            &served.operator,
            "G",
            "mission-g",
            serde_json::json!({"action": "retry", "idempotency_key": "retry-u"}),
        )
        .await;
        assert!(
            retry.status().is_server_error(),
            "other actions keep refusing: {}",
            retry.status()
        );
        let cancel = ask(
            &served,
            &served.operator,
            "G",
            "mission-g",
            serde_json::json!({"action": "cancel", "idempotency_key": "cancel-u"}),
        )
        .await;
        assert_eq!(cancel.status(), StatusCode::ACCEPTED);
        let queued: serde_json::Value = cancel.json().await.unwrap();
        assert_eq!(queued["status"], "queued");
    }

    #[tokio::test]
    async fn a_cancel_past_an_unreadable_run_names_it_in_the_answer() {
        let served = served().await;
        let record = served.directory.path().join("runs/record-g.json");
        std::fs::write(&record, "{\"number\": \"secret-value\"").unwrap();
        let cancel = ask(
            &served,
            &served.operator,
            "G",
            "mission-g",
            serde_json::json!({"action": "cancel", "idempotency_key": "cancel-n"}),
        )
        .await;
        assert_eq!(cancel.status(), StatusCode::ACCEPTED);
        let text = cancel.text().await.unwrap();
        let queued: serde_json::Value = serde_json::from_str(&text).unwrap();
        let passed = &queued["passed_over"];
        assert_eq!(passed.as_array().map(Vec::len), Some(1), "{text}");
        assert_eq!(passed[0]["family"], "Run record", "{text}");
        assert_eq!(passed[0]["key"], "record-g", "{text}");
        assert!(passed[0]["position"].as_str().is_some(), "{text}");
        assert!(!text.contains("secret-value"), "never a value: {text}");
        assert_eq!(
            std::fs::read_to_string(&record).unwrap(),
            "{\"number\": \"secret-value\"",
            "the record stays stored unchanged"
        );
    }

    #[tokio::test]
    async fn an_unreadable_lease_is_named_in_the_refusal_and_does_not_stop_a_cancel() {
        let served = served().await;
        // A claim whose lease nothing can read.
        for directory in ["claimed", "leases"] {
            std::fs::create_dir_all(served.directory.path().join(directory)).unwrap();
            std::fs::write(
                served
                    .directory
                    .path()
                    .join(directory)
                    .join("lease-stale.json"),
                "{",
            )
            .unwrap();
        }
        let retry = ask(
            &served,
            &served.operator,
            "G",
            "mission-g",
            serde_json::json!({"action": "retry", "idempotency_key": "retry-l"}),
        )
        .await;
        assert_eq!(retry.status(), StatusCode::INTERNAL_SERVER_ERROR);
        let body = retry.text().await.unwrap();
        assert!(
            body.contains("leases could not be read"),
            "the answer names the source: {body}"
        );
        assert!(!body.contains("lease-stale"), "and no record: {body}");
        let cancel = ask(
            &served,
            &served.operator,
            "G",
            "mission-g",
            serde_json::json!({"action": "cancel", "idempotency_key": "cancel-l"}),
        )
        .await;
        assert_eq!(cancel.status(), StatusCode::ACCEPTED);
        let queued: serde_json::Value = cancel.json().await.unwrap();
        assert_eq!(queued["status"], "queued");
        assert_eq!(queued["station_id"], "worker", "routed by its Run record");
    }

    #[test]
    fn a_cancel_is_routed_without_the_stations_leases_or_headquarters_it_cannot_read() {
        let root = CaseDir::new();
        let registry = FileRegistry::open(root.path());
        let route =
            |action| control_target(&registry, "G", "mission-g", true, action, &mut Vec::new());
        let failed = |action| route(action).err().map(|failed| failed.source);

        // The Headquarters record.
        std::fs::create_dir_all(root.path().join("headquarters")).unwrap();
        std::fs::write(root.path().join("headquarters/lease.json"), "{").unwrap();
        assert_eq!(failed(ControlAction::Retry), Some("Headquarters record"));
        assert!(matches!(
            route(ControlAction::Cancel).unwrap(),
            Routing::NoStation
        ));

        // A lease.
        for directory in ["claimed", "leases"] {
            std::fs::create_dir_all(root.path().join(directory)).unwrap();
            std::fs::write(root.path().join(directory).join("lease-stale.json"), "{").unwrap();
        }
        assert_eq!(failed(ControlAction::Retry), Some("leases"));
        assert!(matches!(
            route(ControlAction::Cancel).unwrap(),
            Routing::NoStation
        ));

        // The Station records, which cannot be listed at all.
        std::fs::write(root.path().join("stations"), "not a directory").unwrap();
        assert_eq!(failed(ControlAction::Retry), Some("Station records"));
        assert!(matches!(
            route(ControlAction::Cancel).unwrap(),
            Routing::NoStation
        ));
    }

    #[tokio::test]
    async fn an_idle_input_poll_is_held_and_answers_no_content() {
        let served = served().await;
        let started = std::time::Instant::now();
        let response = reqwest::Client::new()
            .get(format!(
                "{}/v1/station/inputs/next?wait_ms=200",
                served.base
            ))
            .bearer_auth(STATION_TOKEN)
            .send()
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::NO_CONTENT);
        assert!(started.elapsed() >= Duration::from_millis(200));
    }

    #[tokio::test]
    async fn controls_need_mission_control_and_stay_in_their_operation() {
        let served = served().await;
        let cancel = serde_json::json!({"action": "cancel", "idempotency_key": "k"});
        let viewer = ask(&served, &served.viewer, "G", "mission-g", cancel.clone()).await;
        assert_eq!(viewer.status(), StatusCode::FORBIDDEN);
        let elsewhere = ask(&served, &served.operator, "L", "mission-l", cancel.clone()).await;
        assert_eq!(elsewhere.status(), StatusCode::FORBIDDEN);
        // A Mission of another Operation is not reachable through one the caller holds.
        let crossed = ask(&served, &served.operator, "G", "mission-l", cancel.clone()).await;
        assert_eq!(crossed.status(), StatusCode::NOT_FOUND);
        let anonymous = reqwest::Client::new()
            .post(format!(
                "{}/v1/user/operations/G/missions/mission-g/actions",
                served.base
            ))
            .json(&cancel)
            .send()
            .await
            .unwrap();
        assert_eq!(anonymous.status(), StatusCode::UNAUTHORIZED);
        for invalid in [
            serde_json::json!({"action": "pause", "idempotency_key": "k"}),
            serde_json::json!({"action": "cancel", "agent": "008", "idempotency_key": "k"}),
            serde_json::json!({"action": "interrupt", "message": "stop", "idempotency_key": "k"}),
            serde_json::json!({"action": "resume", "message": " ", "idempotency_key": "k"}),
            serde_json::json!({"action": "cancel", "idempotency_key": ""}),
        ] {
            let refused = ask(&served, &served.operator, "G", "mission-g", invalid).await;
            assert_eq!(refused.status(), StatusCode::BAD_REQUEST);
        }
        let stale = ask(
            &served,
            &served.operator,
            "G",
            "mission-g",
            serde_json::json!({"action": "interrupt", "run_id": "run-old", "idempotency_key": "k"}),
        )
        .await;
        assert_eq!(stale.status(), StatusCode::CONFLICT);
        assert!(served.registry.list_audit(10).unwrap().is_empty());

        let unauthenticated_station = reqwest::Client::new()
            .get(format!(
                "{}/v1/station/controls/next?station=worker",
                served.base
            ))
            .send()
            .await
            .unwrap();
        assert_eq!(unauthenticated_station.status(), StatusCode::UNAUTHORIZED);
    }

    #[tokio::test]
    async fn a_retake_needs_mission_create_and_is_audited_before_it_is_queued() {
        let retake = serde_json::json!({"action": "retake", "idempotency_key": "again"});
        // `mission.control` alone does not retake, and nothing is audited or queued.
        let served = served().await;
        let refused = ask(&served, &served.operator, "G", "mission-g", retake.clone()).await;
        assert_eq!(refused.status(), StatusCode::FORBIDDEN);
        assert!(served.registry.list_audit(10).unwrap().is_empty());
        assert!(take(&served, "worker").await.is_none());

        // `mission.create` without `mission.control` does.
        let roles = ROLES.replace(
            "actions = [\"mission.read\", \"mission.control\", \"audit.read\"]",
            "actions = [\"mission.read\", \"mission.create\", \"audit.read\"]",
        );
        let served = served_with(&roles).await;
        let queued = ask(&served, &served.operator, "G", "mission-g", retake.clone()).await;
        assert_eq!(queued.status(), StatusCode::ACCEPTED);
        let status: serde_json::Value = queued.json().await.unwrap();
        assert_eq!(status["action"], "retake");
        let audit = served.registry.list_audit(10).unwrap();
        assert_eq!(audit.len(), 1);
        assert_eq!(audit[0].action, "mission.retake");
        let control = take(&served, "worker").await.unwrap();
        assert_eq!(control.action(), ControlAction::Retake);
        // The same request sent twice is one control.
        let again = ask(&served, &served.operator, "G", "mission-g", retake).await;
        assert_eq!(again.status(), StatusCode::OK);
        assert_eq!(served.registry.list_audit(10).unwrap().len(), 1);
        // Another action still needs `mission.control`.
        let cancel = serde_json::json!({"action": "cancel", "idempotency_key": "stop"});
        let lacking = ask(&served, &served.operator, "G", "mission-g", cancel).await;
        assert_eq!(lacking.status(), StatusCode::FORBIDDEN);
    }

    #[tokio::test]
    async fn two_gateways_on_one_registry_number_their_missions_together() {
        let roles = ROLES.replace(
            "\"mission.control\"",
            "\"mission.control\", \"mission.create\"",
        );
        let served = served_with(&roles).await;
        let second = Gateway::with_registry(
            GatewayConfig::new(
                "https://localhost",
                STATION_TOKEN,
                GatewayLimits::default(),
                Duration::from_secs(30),
                Duration::from_secs(30),
            )
            .unwrap(),
            Arc::new(served.registry.clone()),
        )
        .access_providers(AccessProviders::new(
            Arc::new(People),
            Arc::new(People),
            Arc::new(
                access_from_text(
                    ai6::bootstrap::format::Format::Toml,
                    &roles,
                    ai6::Limit::UNBOUNDED,
                )
                .unwrap(),
            ),
        ));
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let other = format!("http://{}", listener.local_addr().unwrap());
        let server = tokio::spawn(async move {
            let _ = axum::serve(listener, second.router()).await;
        });
        let client = reqwest::Client::new();
        let mut asked = Vec::new();
        for base in [&served.base, &other] {
            for _ in 0..10 {
                let request = client
                    .post(format!("{base}/v1/user/operations/G/missions"))
                    .bearer_auth(&served.operator)
                    .json(&serde_json::json!({"title": "Look", "prompt": "Look around."}))
                    .send();
                asked.push(tokio::spawn(request));
            }
        }
        let mut ids = std::collections::BTreeSet::new();
        for request in asked {
            let created = request.await.unwrap().unwrap();
            let status = created.status();
            let body = created.text().await.unwrap();
            assert_eq!(status, StatusCode::ACCEPTED, "{body}");
            let created: serde_json::Value = serde_json::from_str(&body).unwrap();
            assert!(ai6::is_uid(created["mission_id"].as_str().unwrap()));
            assert!(ids.insert(created["handle"].as_str().unwrap().to_owned()));
        }
        server.abort();
        let expected: std::collections::BTreeSet<_> =
            (1..=20).map(|number| format!("G-{number}")).collect();
        assert_eq!(ids, expected);
        let queued = served.registry.list_new().unwrap();
        assert_eq!(queued.len(), 20);
        for brief in queued {
            assert!(expected.contains(&brief.shown_handle()));
            assert_eq!(brief.source, "universal-exports");
            assert_eq!(
                brief.provenance.unwrap().principal.as_deref(),
                Some("operator-007")
            );
        }
    }

    #[tokio::test]
    async fn a_mission_pinned_to_no_station_its_operation_may_use_is_refused_by_name() {
        let roles = ROLES.replace(
            "\"mission.control\"",
            "\"mission.control\", \"mission.create\"",
        );
        let served = served_with(&roles).await;
        served
            .registry
            .check_in(
                "host-1a2b3c4d",
                serde_json::from_value(serde_json::json!({
                    "host": "host",
                    "operation_policies": {"G": {
                            "operation": "G", "stations": ["host-1a2b3c4d", "worker"]
                    }}
                }))
                .unwrap(),
            )
            .unwrap();
        let create = |stations: serde_json::Value| {
            reqwest::Client::new()
                .post(format!("{}/v1/user/operations/G/missions", served.base))
                .bearer_auth(&served.operator)
                .json(&serde_json::json!({
                    "title": "Pinned", "prompt": "Work here.", "stations": stations
                }))
                .send()
        };
        for (stations, says) in [
            (
                serde_json::json!(["HOST"]),
                "no Station \"HOST\" has checked in (a pin is an exact Station ID); \
                 Stations it may mean: host-1a2b3c4d",
            ),
            (
                serde_json::json!(["Host-1A2B3C4D"]),
                "Stations it may mean: host-1a2b3c4d",
            ),
            (
                serde_json::json!(["worker", "hq"]),
                "Operation \"G\" does not run on Station \"hq\": its stations are \
                 [host-1a2b3c4d, worker]",
            ),
        ] {
            let refused = create(stations.clone()).await.unwrap();
            assert_eq!(refused.status(), StatusCode::BAD_REQUEST, "{stations}");
            let body = refused.text().await.unwrap();
            assert!(body.contains(says), "{stations}: {body}");
        }
        assert!(served.registry.list_new().unwrap().is_empty());
        let placed = create(serde_json::json!(["host-1a2b3c4d"])).await.unwrap();
        assert_eq!(placed.status(), StatusCode::ACCEPTED);
        assert_eq!(
            served.registry.list_new().unwrap()[0].stations,
            ["host-1a2b3c4d"]
        );
    }

    #[tokio::test]
    async fn a_mission_without_a_run_goes_to_the_headquarters_station() {
        let served = served().await;
        let brief = ai6::Brief {
            title: "Queued".to_owned(),
            body: "Not placed yet.".to_owned(),
            id: "mission-new".to_owned(),
            mission_id: None,
            handle: None,
            name: None,
            source: "universal-exports".to_owned(),
            operation: Some("G".to_owned()),
            agent: None,
            role: None,
            tags: Vec::new(),
            stations: Vec::new(),
            web: None,
            priority: 0,
            url: None,
            data: ai6::BriefData::default(),
            created: String::new(),
            version: 1,
            provenance: None,
        };
        served.registry.submit_brief(&brief).unwrap();
        let asked = ask(
            &served,
            &served.operator,
            "G",
            &brief.key(),
            serde_json::json!({"action": "retry", "agent": "008", "idempotency_key": "r"}),
        )
        .await;
        assert_eq!(asked.status(), StatusCode::ACCEPTED);
        let queued: serde_json::Value = asked.json().await.unwrap();
        assert_eq!(queued["station_id"], "hq");
        assert_eq!(queued["agent"], "008");
        let control = take(&served, "hq").await.unwrap();
        assert_eq!(control.agent(), Some("008"));
        assert_eq!(control.run_id(), None);

        let empty = CaseDir::new();
        let alone = Gateway::with_registry(
            GatewayConfig::new(
                "https://localhost",
                STATION_TOKEN,
                GatewayLimits::default(),
                Duration::from_secs(30),
                Duration::from_secs(30),
            )
            .unwrap(),
            Arc::new(FileRegistry::open(empty.path())),
        );
        let registry = alone.registry.as_deref().unwrap();
        assert!(matches!(
            control_target(
                registry,
                "G",
                "mission-g",
                true,
                ControlAction::Cancel,
                &mut Vec::new()
            )
            .unwrap(),
            Routing::NoStation
        ));
        assert!(matches!(
            control_target(
                registry,
                "G",
                "mission-g",
                false,
                ControlAction::Cancel,
                &mut Vec::new()
            )
            .unwrap(),
            Routing::Unknown
        ));
    }

    #[tokio::test]
    async fn an_unknown_mission_is_refused_before_it_is_audited_or_queued() {
        let served = served().await;
        for mission in ["mission-nobody-knows", "mission-l"] {
            let asked = ask(
                &served,
                &served.operator,
                "G",
                mission,
                serde_json::json!({"action": "cancel", "idempotency_key": "c"}),
            )
            .await;
            assert_eq!(asked.status(), StatusCode::NOT_FOUND, "{mission}");
        }
        assert!(served.registry.list_audit(10).unwrap().is_empty());
        assert!(take(&served, "hq").await.is_none());
        assert!(take(&served, "worker").await.is_none());
    }

    #[tokio::test]
    async fn a_mission_the_registry_holds_for_another_operation_is_not_found() {
        let served = served().await;
        // Off the board, so only the Registry knows them: one of Operation L, one whose
        // Operation nothing names, and one claimed by G and by L.
        for (record, mission, operation, attempt) in [
            ("record-x", "mission-x", Some("L"), 1),
            ("record-y", "mission-y", None, 1),
            ("record-z1", "mission-z", Some("G"), 1),
            ("record-z2", "mission-z", Some("L"), 2),
        ] {
            let mut new = NewRun::builder(record, mission, "worker")
                .provider_id("p-1")
                .number(attempt, None)
                .build();
            if let Some(operation) = operation {
                new = new.into_builder().operation(operation).build();
            }
            served
                .registry
                .open_run(new, Duration::from_secs(60))
                .unwrap();
        }
        for mission in ["mission-x", "mission-y", "mission-z"] {
            let asked = ask(
                &served,
                &served.operator,
                "G",
                mission,
                serde_json::json!({"action": "cancel", "idempotency_key": "c"}),
            )
            .await;
            assert_eq!(asked.status(), StatusCode::NOT_FOUND, "{mission}");
            let body = asked.text().await.unwrap();
            assert!(
                !body.contains("worker") && !body.contains("p-1"),
                "{mission}: {body}"
            );
        }
        assert!(served.registry.list_audit(10).unwrap().is_empty());
        assert!(take(&served, "worker").await.is_none());

        // The Registry naming the Operation asked about is enough.
        served
            .registry
            .open_run(
                NewRun::builder("record-w", "mission-w", "worker")
                    .operation("G")
                    .build(),
                Duration::from_secs(60),
            )
            .unwrap();
        let asked = ask(
            &served,
            &served.operator,
            "G",
            "mission-w",
            serde_json::json!({"action": "cancel", "idempotency_key": "c"}),
        )
        .await;
        assert_eq!(asked.status(), StatusCode::ACCEPTED);
    }

    fn entry(id: usize) -> Entry {
        Entry {
            status: ControlStatus {
                control_id: format!("control-{id}"),
                operation_id: "G".to_owned(),
                mission_id: "mission-g".to_owned(),
                run_id: None,
                action: "cancel".to_owned(),
                agent: None,
                station_id: format!("station-{}", id % 32),
                status: "queued".to_owned(),
                state: None,
                reason: None,
                requested_by: "operator-007".to_owned(),
                requested_at: 1.0,
                finished_at: None,
                delivered_at: None,
                applied_at: None,
                expires_at: 121.0,
                station_seen: None,
                queued_ahead: 0,
                passed_over: Vec::new(),
            },
            control: MissionControl::new(
                ControlId::new(format!("control-{id}")).unwrap(),
                OperationId::new("G").unwrap(),
                MissionId::new("mission-g").unwrap(),
                ControlAction::Cancel,
            ),
            asked: Asked {
                action: ControlAction::Cancel,
                agent: None,
                message: None,
                run: None,
            },
            key: IdempotencyKey {
                actor: "operator-007".to_owned(),
                operation: "G".to_owned(),
                mission: "mission-g".to_owned(),
                key: format!("key-{id}"),
            },
            created: Instant::now(),
            revision: 0,
        }
    }

    #[tokio::test]
    async fn a_queue_control_names_the_station_that_acts_on_it() {
        let served = served().await;
        // No claim, Run or board entry ties this Mission to `worker`.
        let asked = ask(
            &served,
            &served.operator,
            "G",
            "mission-queued-only",
            serde_json::json!({"action": "drop", "station": "worker", "idempotency_key": "d"}),
        )
        .await;
        assert_eq!(asked.status(), StatusCode::ACCEPTED);
        let status: serde_json::Value = asked.json().await.unwrap();
        assert_eq!(status["station_id"], "worker");
        assert_eq!(status["action"], "drop");
        let taken = take(&served, "worker").await.unwrap();
        assert_eq!(taken.action(), ControlAction::Drop);
        let unknown = ask(
            &served,
            &served.operator,
            "G",
            "mission-queued-only",
            serde_json::json!({"action": "reload", "station": "nowhere", "idempotency_key": "r"}),
        )
        .await;
        assert_eq!(unknown.status(), StatusCode::NOT_FOUND);
        let wrong = ask(
            &served,
            &served.operator,
            "G",
            "mission-g",
            serde_json::json!({"action": "cancel", "station": "worker", "idempotency_key": "c"}),
        )
        .await;
        assert_eq!(
            wrong.status(),
            StatusCode::BAD_REQUEST,
            "only queue controls name one"
        );
    }

    #[test]
    fn a_control_handed_to_a_station_that_restarted_is_handed_again() {
        let mut book = ControlBook::default();
        // Ids 0 and 32 are for station-0, id 1 for station-1.
        for id in [0, 32, 1] {
            book.insert(entry(id)).unwrap();
        }
        let first = book.take("station-0").unwrap();
        assert_eq!(first.control_id().as_str(), "control-0");
        // The Station never reports on it and starts again.
        book.redeliver("station-0");
        assert_eq!(
            book.take("station-0").unwrap().control_id().as_str(),
            "control-0",
            "the one it took goes first"
        );
        assert_eq!(
            book.take("station-0").unwrap().control_id().as_str(),
            "control-32"
        );
        assert!(book.take("station-0").is_none());
        assert_eq!(
            book.take("station-1").unwrap().control_id().as_str(),
            "control-1"
        );
        // A control already reported on is not handed again.
        let report = ControlReport {
            station: "station-1".to_owned(),
            outcome: "applied".to_owned(),
            state: None,
            reason: None,
        };
        book.finish("control-1", "station-1", &report, 2.0).unwrap();
        book.redeliver("station-1");
        assert!(book.take("station-1").is_none());
    }

    #[test]
    fn open_controls_expire_and_the_book_stays_bounded() {
        let mut book = ControlBook::default();
        const MAX_CONTROLS: usize = 1_024;
        const CONTROL_TTL: Duration = Duration::from_secs(120);
        for id in 0..MAX_CONTROLS {
            book.insert(entry(id)).unwrap();
        }
        // Every control is still open, so none can make room.
        assert_eq!(
            book.insert(entry(MAX_CONTROLS)),
            Err(GatewayError::Backpressure)
        );
        book.expire(Instant::now() + CONTROL_TTL + Duration::from_secs(1), 2.0);
        assert!(
            book.take("station-0").is_none(),
            "expired controls are not handed out"
        );
        assert_eq!(
            book.entries["control-0"].status.status,
            "expired_undelivered"
        );
        book.insert(entry(MAX_CONTROLS)).unwrap();
        assert_eq!(book.entries.len(), MAX_CONTROLS);
        assert!(!book.entries.contains_key("control-0"));
        assert!(!book.keys.values().any(|id| id == "control-0"));
    }
    fn limited(pending: ai6::Limit) -> ai6::ControlLimits {
        let mut limits = ai6::ControlLimits::default();
        limits.pending_per_station = pending;
        limits
    }

    #[test]
    fn a_station_with_its_limit_of_open_controls_has_the_next_refused() {
        let mut book = ControlBook::new(limited(ai6::Limit::at(1)));
        book.insert(entry(0)).unwrap();
        assert_eq!(book.insert(entry(32)), Err(GatewayError::Backpressure));
        book.insert(entry(1)).unwrap();
        let mut roomy = ControlBook::new(limited(ai6::Limit::UNBOUNDED));
        roomy.insert(entry(0)).unwrap();
        roomy.insert(entry(32)).unwrap();
    }

    fn record(id: &str, station: &str, status: &str) -> ControlRecord {
        ControlRecord {
            control_id: id.to_owned(),
            operation: "G".to_owned(),
            mission: "mission-g".to_owned(),
            run: None,
            asked_run: None,
            action: "cancel".to_owned(),
            agent: None,
            message: None,
            station: station.to_owned(),
            status: status.to_owned(),
            state: None,
            reason: None,
            requested_by: "operator-007".to_owned(),
            requested_at: 1.0,
            finished_at: None,
            delivered_at: None,
            applied_at: None,
            idempotency_key: format!("key-{id}"),
            actor: "operator-007".to_owned(),
        }
    }

    #[test]
    fn the_book_follows_the_registry_by_revision_and_a_late_read_undoes_nothing() {
        let mut book = ControlBook::default();
        // A control asked at another gateway is queued here for its Station.
        assert!(
            book.apply(record("c1", "worker", "queued"), 5, 2.0)
                .unwrap()
        );
        assert_eq!(book.peek_queued("worker").as_deref(), Some("c1"));
        // What another gateway did to it is what this one shows: it is no longer offered here.
        assert!(
            book.apply(record("c1", "worker", "delivered"), 6, 2.0)
                .unwrap()
        );
        assert_eq!(book.peek_queued("worker"), None);
        let mut finished = record("c1", "worker", "applied");
        finished.finished_at = Some(3.0);
        assert!(book.apply(finished, 7, 3.0).unwrap());
        assert_eq!(book.entries["c1"].status.status, "applied");
        // A read of an older write, arriving late, changes nothing.
        assert!(
            !book
                .apply(record("c1", "worker", "queued"), 5, 4.0)
                .unwrap()
        );
        assert!(
            !book
                .apply(record("c1", "worker", "delivered"), 6, 4.0)
                .unwrap()
        );
        assert_eq!(book.entries["c1"].status.status, "applied");
        assert_eq!(
            book.peek_queued("worker"),
            None,
            "and it is not queued again"
        );
        // A Station that restarted is handed what it took again: a newer write, which goes first.
        assert!(
            book.apply(record("c2", "worker", "queued"), 8, 4.0)
                .unwrap()
        );
        assert!(
            book.apply(record("c3", "worker", "delivered"), 9, 4.0)
                .unwrap()
        );
        assert!(
            book.apply(record("c3", "worker", "queued"), 10, 4.0)
                .unwrap()
        );
        assert_eq!(book.peek_queued("worker").as_deref(), Some("c3"));
    }

    #[test]
    fn a_control_the_registry_holds_that_is_not_one_is_left_out_and_said() {
        let mut book = ControlBook::default();
        let mut bad = record("c1", "worker", "queued");
        bad.action = "frobnicate".to_owned();
        assert!(book.apply(bad, 1, 2.0).is_err());
        assert!(book.entries.is_empty());
    }

    #[test]
    fn the_book_keeps_to_its_limit_by_dropping_the_oldest_finished_or_leaving_an_open_control_out()
    {
        let mut limits = ai6::ControlLimits::default();
        limits.controls = ai6::Limit::at(2);
        let mut book = ControlBook::new(limits);
        assert!(
            book.apply(record("c1", "worker", "queued"), 1, 2.0)
                .unwrap()
        );
        assert!(
            book.apply(record("c2", "worker", "queued"), 2, 2.0)
                .unwrap()
        );
        // Every control held is open and none can give way: the third is not copied.
        assert!(
            !book
                .apply(record("c3", "worker", "queued"), 3, 2.0)
                .unwrap()
        );
        assert_eq!(book.entries.len(), 2);
        assert!(!book.entries.contains_key("c3"));
        // Once one is finished, it is the one that gives way.
        let mut done = record("c1", "worker", "applied");
        done.finished_at = Some(3.0);
        assert!(book.apply(done, 4, 3.0).unwrap());
        assert!(
            book.apply(record("c3", "worker", "queued"), 5, 3.0)
                .unwrap()
        );
        assert_eq!(book.entries.len(), 2);
        assert!(
            !book.entries.contains_key("c1"),
            "the finished one was dropped"
        );
        assert!(book.entries.contains_key("c2") && book.entries.contains_key("c3"));
    }

    /// Opens Mission `mission-g`'s next Run record at `worker`, which the one before is no longer
    /// the current of.
    fn open_successor(served: &Served) {
        served
            .registry
            .open_run(
                NewRun::builder("record-g2", "mission-g", "worker")
                    .operation("G")
                    .provider_id("run-g2")
                    .number(2, Some("record-g".to_owned()))
                    .build(),
                Duration::from_secs(60),
            )
            .unwrap();
    }

    #[tokio::test]
    async fn a_run_uid_on_a_mission_route_binds_that_run() {
        let served = served().await;
        let asked = ask(
            &served,
            &served.operator,
            "G",
            "record-g",
            serde_json::json!({"action": "interrupt", "idempotency_key": "by-run"}),
        )
        .await;
        assert_eq!(asked.status(), StatusCode::ACCEPTED);
        let queued: serde_json::Value = asked.json().await.unwrap();
        assert_eq!(queued["mission_id"], "mission-g");
        assert_eq!(queued["run_id"], "record-g");
        let control = take(&served, "worker").await.unwrap();
        assert_eq!(control.mission_id().as_str(), "mission-g");
        assert_eq!(control.run_id().map(|run| run.as_str()), Some("record-g"));

        // The Run the route names is not the one the request names.
        let disagreeing = ask(
            &served,
            &served.operator,
            "G",
            "record-g",
            serde_json::json!({"action": "interrupt", "run_id": "run-g", "idempotency_key": "two"}),
        )
        .await;
        assert_eq!(disagreeing.status(), StatusCode::CONFLICT);

        // Once its Mission has a newer Run, the Run named is not the current one: nothing is
        // queued for the successor in its place.
        open_successor(&served);
        let stale = ask(
            &served,
            &served.operator,
            "G",
            "record-g",
            serde_json::json!({"action": "interrupt", "idempotency_key": "late"}),
        )
        .await;
        assert_eq!(stale.status(), StatusCode::CONFLICT);
        let body = stale.text().await.unwrap();
        assert!(body.contains(ENDED_RUN), "{body}");
        assert!(take(&served, "worker").await.is_none());
    }

    #[tokio::test]
    async fn an_unknown_id_is_refused_not_taken_as_a_mission() {
        let served = served().await;
        for action in ["cancel", "retry", "resume", "interrupt"] {
            let body = serde_json::json!({"action": action, "idempotency_key": "nobody"});
            let asked = ask(&served, &served.operator, "G", "run-nobody-knows", body).await;
            assert_eq!(asked.status(), StatusCode::NOT_FOUND, "{action}");
        }
        assert!(served.registry.list_audit(10).unwrap().is_empty());
        assert!(take(&served, "worker").await.is_none());
    }

    #[tokio::test]
    async fn an_id_naming_a_mission_and_a_run_is_refused_naming_both() {
        let served = served().await;
        let brief = ai6::Brief {
            title: "Same name".to_owned(),
            body: "A Mission keyed like a Run.".to_owned(),
            id: "mission-same".to_owned(),
            mission_id: None,
            handle: None,
            name: None,
            source: "universal-exports".to_owned(),
            operation: Some("G".to_owned()),
            agent: None,
            role: None,
            tags: Vec::new(),
            stations: Vec::new(),
            web: None,
            priority: 0,
            url: None,
            data: ai6::BriefData::default(),
            created: String::new(),
            version: 1,
            provenance: None,
        };
        served.registry.submit_brief(&brief).unwrap();
        // A Run whose UID is the Mission's key.
        let key = brief.key();
        served
            .registry
            .open_run(
                NewRun::builder(key.as_str(), "mission-g", "worker")
                    .operation("G")
                    .provider_id("run-same")
                    .number(2, Some("record-g".to_owned()))
                    .build(),
                Duration::from_secs(60),
            )
            .unwrap();
        let asked = ask(
            &served,
            &served.operator,
            "G",
            &key,
            serde_json::json!({"action": "interrupt", "idempotency_key": "both"}),
        )
        .await;
        assert_eq!(asked.status(), StatusCode::CONFLICT);
        let body = asked.text().await.unwrap();
        assert!(
            body.contains(&format!("Mission {key}")) && body.contains(&format!("Run {key}")),
            "{body}"
        );
        assert!(take(&served, "worker").await.is_none());
    }

    #[tokio::test]
    async fn a_redelivered_control_for_an_ended_run_is_rejected_not_handed_out_again() {
        let served = served().await;
        let asked = ask(
            &served,
            &served.operator,
            "G",
            "mission-g",
            serde_json::json!({"action": "cancel", "idempotency_key": "cancel-late"}),
        )
        .await;
        let queued: serde_json::Value = asked.json().await.unwrap();
        let control_id = queued["control_id"].as_str().unwrap().to_owned();
        assert_eq!(queued["run_id"], "run-g");
        take(&served, "worker").await.unwrap();

        // The Mission goes on to another Run while the Station restarts.
        open_successor(&served);
        let restarted = restarted(&served).await;
        let again = reqwest::Client::new()
            .get(format!(
                "{}/v1/station/controls/next?station=worker&wait_ms=50&fresh=true",
                restarted.base
            ))
            .bearer_auth(STATION_TOKEN)
            .send()
            .await
            .unwrap();
        assert_eq!(again.status(), StatusCode::NO_CONTENT);
        let settled = served.registry.control(&control_id).unwrap().unwrap();
        assert_eq!(settled.status, "rejected");
        assert_eq!(settled.reason.as_deref(), Some(ENDED_RUN));
        assert!(settled.finished_at.is_some());
    }
}
