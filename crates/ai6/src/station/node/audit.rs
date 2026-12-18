//! What happens at the node, told to AI6's audit log: every link, stream, refusal, revocation,
//! pairing, stranger, forward and power act the node reports.
//!
//! Bohío hands each event to [`AuditEvents`] on the link's own thread, which only queues it; a
//! writer thread files `station.host.<event>` records, the actor being the peer's subject
//! (`station:<id>`, `headquarters:<id>`, `person:<id>`, else `unknown:sha256:…`) and the target
//! `station:<this Station>` followed by what Bohío says of the event. While the Registry cannot be
//! written the records wait in the node's directory ([`SPOOL_FILE`], owner-only) and go out first,
//! in order, once it can. Past `[node] spool_max` bytes the oldest are dropped, the records of keys
//! that were refused and of links coming and going first, and one `station.host.audit_dropped`
//! record counts them: an act, an opened stream or a grant is dropped only when nothing else is
//! left to. Keys that prove themselves and are refused are counted per source over
//! `[node] stranger_window`, one record for the first and one with the count at the window's end,
//! so traffic that anyone can send never fills the log; the queue holds `[node] audit_queue`
//! records and counts what it had no room for.
//!
//! Bohío's events carry the peer and the protocol, not the command or path of a request; what a
//! node's peer ran with its own client is audited per stream until Bohío reports each request.

use std::collections::{BTreeSet, HashMap};
use std::io::{self, Write as _};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::mpsc::{self, RecvTimeoutError, Sender, SyncSender, TrySendError};
use std::sync::{Arc, Mutex, PoisonError};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use bohio::node::{LogEvents, NodeEvent, NodeEvents};

use super::local::unix_now;
use super::settings;
use crate::bounds::Limit;
use crate::directorates::registry::store::AuditRecord;

/// The spooled records, one JSON document a line, in the node's directory.
pub const SPOOL_FILE: &str = "audit-spool.jsonl";

/// The audit action that counts the records the spool dropped.
pub const DROPPED_ACTION: &str = "station.host.audit_dropped";

/// The audit action of an act AI6 started over a node.
pub const ACT_ACTION: &str = "station.host.act";

/// The most bytes of the target of an audit record of an event; an act's record keeps its command
/// as `[node] command_audit_bytes` says.
pub const TARGET_BYTES: usize = 512;

/// The audit action of keys that proved themselves and were refused, counted over a window.
pub const STRANGER_ACTION: &str = "station.host.stranger";

/// The audit action that counts the records the queue had no room for.
pub const QUEUE_DROPPED_ACTION: &str = "station.host.audit_queue_dropped";

/// Where audit records go.
pub trait AuditSink: Send + Sync {
    /// Files `record`.
    ///
    /// # Errors
    ///
    /// The record cannot be written.
    fn record(&self, record: &AuditRecord) -> io::Result<()>;
}

/// Who a peer is, for the audit log.
pub trait Actors: Send + Sync {
    /// The peer's subject as an audit actor: `station:<id>`, `headquarters:<id>`, `person:<id>`,
    /// else `unknown:` and its id.
    fn actor_of(&self, peer: &str) -> String;
}

/// What the audit of a node's events is made from.
#[non_exhaustive]
pub struct AuditConfig {
    /// The Station's state directory; the spool is under the node's directory in it.
    pub state_dir: PathBuf,
    /// The Station whose node it is.
    pub station: String,
    /// Bytes the spool may hold; none keeps every record.
    pub spool_max: Limit,
    /// Where records go.
    pub sink: Arc<dyn AuditSink>,
    /// Who a peer is.
    pub actors: Arc<dyn Actors>,
    /// How long the writer waits for the Registry to return before it tries the spool again.
    pub retry: Duration,
    /// Records the queue holds before it counts what it has no room for.
    pub queue: usize,
    /// How long refused keys from one source are counted into one record.
    pub stranger_window: Duration,
}

impl AuditConfig {
    /// The audit of `station`'s node in `state_dir`, into `sink`.
    #[must_use]
    pub fn new(
        state_dir: impl Into<PathBuf>,
        station: impl Into<String>,
        sink: Arc<dyn AuditSink>,
        actors: Arc<dyn Actors>,
    ) -> Self {
        Self {
            state_dir: state_dir.into(),
            station: station.into(),
            spool_max: Limit::UNBOUNDED,
            sink,
            actors,
            retry: Duration::from_secs(5),
            queue: 1024,
            stranger_window: Duration::from_secs(60),
        }
    }

    /// The queue holds `records` before it drops.
    #[must_use]
    pub fn queue(mut self, records: usize) -> Self {
        self.queue = records.max(1);
        self
    }

    /// Refused keys from one source are counted over `window`.
    #[must_use]
    pub fn stranger_window(mut self, window: Duration) -> Self {
        self.stranger_window = window;
        self
    }

    /// The spool holds at most `spool_max` bytes.
    #[must_use]
    pub fn spool_max(mut self, spool_max: Limit) -> Self {
        self.spool_max = spool_max;
        self
    }

    /// The writer tries the spool again every `retry`.
    #[must_use]
    pub fn retry(mut self, retry: Duration) -> Self {
        self.retry = retry;
        self
    }
}

enum Message {
    Record(Box<AuditRecord>),
    Stranger { source: String, peer: String },
    Flush(Sender<()>),
}

/// The node's events as audit records: `event` only queues, and a thread of its own writes.
pub struct AuditEvents {
    station: String,
    actors: Arc<dyn Actors>,
    queue: SyncSender<Message>,
    capacity: usize,
    pending: Arc<AtomicUsize>,
    lost: Arc<AtomicU64>,
    writer: Mutex<Option<JoinHandle<()>>>,
}

impl std::fmt::Debug for AuditEvents {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("AuditEvents")
            .field("station", &self.station)
            .finish_non_exhaustive()
    }
}

impl AuditEvents {
    /// Starts the writer.
    ///
    /// # Errors
    ///
    /// The writer's thread cannot be started.
    pub fn start(config: AuditConfig) -> io::Result<Arc<Self>> {
        let AuditConfig {
            state_dir,
            station,
            spool_max,
            sink,
            actors,
            retry,
            queue: capacity,
            stranger_window,
        } = config;
        let (queue, inbox) = mpsc::sync_channel::<Message>(capacity);
        let lost = Arc::new(AtomicU64::new(0));
        let pending = Arc::new(AtomicUsize::new(0));
        let queued = Arc::clone(&pending);
        let retry = retry.min(stranger_window);
        let mut writer = Writer {
            sink,
            spool: Spool::new(&state_dir, &station, spool_max),
            strangers: Strangers::new(stranger_window),
            station: station.clone(),
            lost: Arc::clone(&lost),
        };
        let handle = std::thread::Builder::new()
            .name("node-audit".to_owned())
            .spawn(move || {
                loop {
                    let received = inbox.recv_timeout(retry);
                    if matches!(received, Ok(Message::Record(_) | Message::Stranger { .. })) {
                        queued.fetch_sub(1, Ordering::SeqCst);
                    }
                    match received {
                        Ok(Message::Record(record)) => writer.handle(&record),
                        Ok(Message::Stranger { source, peer }) => writer.stranger(&source, &peer),
                        Ok(Message::Flush(done)) => {
                            writer.expire(true);
                            writer.retry();
                            let _ = done.send(());
                        }
                        Err(RecvTimeoutError::Timeout) => {
                            writer.expire(false);
                            writer.retry();
                        }
                        Err(RecvTimeoutError::Disconnected) => {
                            writer.expire(true);
                            writer.retry();
                            return;
                        }
                    }
                }
            })?;
        Ok(Arc::new(Self {
            station,
            actors,
            queue,
            capacity,
            pending,
            lost,
            writer: Mutex::new(Some(handle)),
        }))
    }

    /// Queues `record` for the writer. It never waits for the Registry nor for room: a record the
    /// queue has no room for is counted, and the count is filed with the next one that fits.
    pub fn record(&self, record: AuditRecord) {
        self.offer(Message::Record(Box::new(record)));
    }

    /// Queues `message` unless the queue has no room for one of its rank: a refused key may fill
    /// half of it and a link three quarters, so a flood of them never leaves an act, an opened
    /// stream or a grant without a place.
    fn offer(&self, message: Message) {
        let limit = match &message {
            Message::Stranger { .. } => self.capacity / 2,
            Message::Record(record) => match keep_rank(record) {
                0 => self.capacity / 2,
                1 => self.capacity * 3 / 4,
                _ => self.capacity,
            },
            Message::Flush(_) => self.capacity,
        };
        if self.pending.fetch_add(1, Ordering::SeqCst) >= limit.max(1) {
            self.pending.fetch_sub(1, Ordering::SeqCst);
            self.lost.fetch_add(1, Ordering::SeqCst);
            return;
        }
        match self.queue.try_send(message) {
            Ok(()) => {}
            Err(TrySendError::Disconnected(_)) => {
                self.pending.fetch_sub(1, Ordering::SeqCst);
            }
            Err(TrySendError::Full(_)) => {
                self.pending.fetch_sub(1, Ordering::SeqCst);
                self.lost.fetch_add(1, Ordering::SeqCst);
            }
        }
    }

    /// Waits until the writer has handled everything queued before this call, and tried the
    /// spool once more.
    pub fn flush(&self) {
        let (done, wait) = mpsc::channel();
        if self.queue.send(Message::Flush(done)).is_ok() {
            let _ = wait.recv();
        }
    }

    /// The audit record of `event`, or none for an event that is not audited (the node's own
    /// dialing and its forwards kept, which are links the node makes and keeps up).
    #[must_use]
    pub fn record_of(&self, event: &NodeEvent) -> Option<AuditRecord> {
        let (kind, peer, detail) = describe(event)?;
        let actor = match &peer {
            Some(peer) => self.actors.actor_of(peer),
            None => "unknown:no-peer".to_owned(),
        };
        Some(record(
            &self.station,
            &actor,
            &format!("station.host.{kind}"),
            &detail,
        ))
    }
}

impl NodeEvents for AuditEvents {
    fn event(&self, event: &NodeEvent) {
        LogEvents.event(event);
        if let NodeEvent::Stranger { peer, source } = event {
            // Anyone who can reach the port can send these: they are counted, never one record each.
            self.offer(Message::Stranger {
                source: source
                    .map_or_else(|| "unknown".to_owned(), |address| address.ip().to_string()),
                peer: peer.to_string(),
            });
            return;
        }
        if let Some(record) = self.record_of(event) {
            self.record(record);
        }
    }
}

impl Drop for AuditEvents {
    fn drop(&mut self) {
        // The writer drains what is queued and ends once the queue is closed.
        let handle = self
            .writer
            .get_mut()
            .unwrap_or_else(PoisonError::into_inner)
            .take();
        let (closed, _) = mpsc::sync_channel(1);
        drop(std::mem::replace(&mut self.queue, closed));
        if let Some(handle) = handle {
            let _ = handle.join();
        }
    }
}

/// What an event says, as `(kind, peer, detail)`.
fn describe(event: &NodeEvent) -> Option<(&'static str, Option<String>, String)> {
    let some = |peer: &coqui_peer::PeerId| Some(peer.to_string());
    Some(match event {
        NodeEvent::LinkUp { peer, side } => ("link_up", some(peer), format!("side={side:?}")),
        NodeEvent::LinkDown { peer } => ("link_down", some(peer), String::new()),
        NodeEvent::Opened { peer, protocol } => {
            ("opened", some(peer), format!("protocol={protocol}"))
        }
        NodeEvent::Refused { peer, protocol } => {
            ("refused", some(peer), format!("protocol={protocol}"))
        }
        NodeEvent::Revoked { peer, protocol } => {
            ("revoked", some(peer), format!("protocol={protocol}"))
        }
        NodeEvent::Paired { peer } => ("paired", some(peer), String::new()),
        NodeEvent::PairingRefused {
            source,
            attempts,
            reason,
        } => (
            "pairing_refused",
            None,
            format!(
                "source={} attempts={attempts} reason={reason}",
                source.map_or_else(|| "unknown".to_owned(), |address| address.to_string())
            ),
        ),
        NodeEvent::Stranger { peer, source } => (
            "stranger",
            some(peer),
            format!(
                "source={}",
                source.map_or_else(|| "unknown".to_owned(), |address| address.to_string())
            ),
        ),
        NodeEvent::Forwarded {
            peer,
            kind,
            target,
            outcome,
        } => (
            "forwarded",
            some(peer),
            format!("kind={kind:?} to={target} outcome={outcome:?}"),
        ),
        NodeEvent::Power {
            peer,
            source,
            action,
            outcome,
        } => (
            "power",
            some(peer),
            format!("source={source} action={action} outcome={outcome}"),
        ),
        NodeEvent::Media {
            peer,
            source,
            op,
            outcome,
            ..
        } => (
            "media",
            some(peer),
            format!("source={source} op={op} outcome={outcome}"),
        ),
        NodeEvent::Vscode {
            peer, op, outcome, ..
        } => ("vscode", some(peer), format!("op={op} outcome={outcome}")),
        _ => return None,
    })
}

static SEQUENCE: AtomicU64 = AtomicU64::new(0);

/// An audit record about `station`'s node: `detail` follows the target `station:<id>`, cut at
/// [`TARGET_BYTES`] and with no control characters.
#[must_use]
pub fn record(station: &str, actor: &str, action: &str, detail: &str) -> AuditRecord {
    record_with(station, actor, action, detail, TARGET_BYTES)
}

/// As [`record`], cut at `bytes`. The ID names the Station and carries a random part, so two nodes
/// that record the same moment never share one.
#[must_use]
pub fn record_with(
    station: &str,
    actor: &str,
    action: &str,
    detail: &str,
    bytes: usize,
) -> AuditRecord {
    let station = if station.is_empty() {
        "unknown"
    } else {
        station
    };
    let at = unix_now();
    let mut target = format!("station:{station}");
    if !detail.is_empty() {
        target.push(' ');
        target.extend(detail.chars().map(|c| if c.is_control() { ' ' } else { c }));
    }
    AuditRecord {
        id: format!(
            "host-{}-{station}-{}-{}-{}",
            action.rsplit('.').next().unwrap_or("event"),
            (at * 1000.0) as u64,
            SEQUENCE.fetch_add(1, Ordering::SeqCst),
            uuid::Uuid::new_v4().simple()
        ),
        actor: actor.to_owned(),
        action: action.to_owned(),
        operation: String::new(),
        resource: Some(format!("station:{station}")),
        target: cut(target, bytes),
        at,
    }
}

fn cut(mut text: String, bytes: usize) -> String {
    if text.len() > bytes {
        let mut end = bytes;
        while !text.is_char_boundary(end) {
            end -= 1;
        }
        text.truncate(end);
    }
    text
}

/// Delivers records, keeping the spool in order behind a Registry that cannot be written.
struct Writer {
    sink: Arc<dyn AuditSink>,
    spool: Spool,
    strangers: Strangers,
    station: String,
    lost: Arc<AtomicU64>,
}

/// Refused keys counted per source over a window.
struct Strangers {
    window: Duration,
    held: HashMap<String, Window>,
}

struct Window {
    since: Instant,
    count: u64,
    keys: BTreeSet<String>,
}

/// The most sources counted at once; more are counted together as `other`.
const STRANGER_SOURCES: usize = 256;

/// The most keys of one window a record names.
const STRANGER_KEYS_NAMED: usize = 4;

impl Strangers {
    fn new(window: Duration) -> Self {
        Self {
            window,
            held: HashMap::new(),
        }
    }
}

impl Writer {
    /// A refused key from `source`: the first of a window is recorded, the rest counted.
    fn stranger(&mut self, source: &str, peer: &str) {
        let source = if self.strangers.held.contains_key(source)
            || self.strangers.held.len() < STRANGER_SOURCES
        {
            source
        } else {
            "other"
        };
        if let Some(window) = self.strangers.held.get_mut(source) {
            window.count += 1;
            if window.keys.len() < STRANGER_KEYS_NAMED {
                window.keys.insert(peer.to_owned());
            }
            return;
        }
        self.strangers.held.insert(
            source.to_owned(),
            Window {
                since: Instant::now(),
                count: 1,
                keys: BTreeSet::from([peer.to_owned()]),
            },
        );
        let first = record(
            &self.station,
            &format!("unknown:{peer}"),
            STRANGER_ACTION,
            &format!("source={source} count=1 first=true"),
        );
        self.handle(&first);
    }

    /// Files the count of each window that ended (all of them when `all`), and what the queue
    /// had no room for.
    fn expire(&mut self, all: bool) {
        let window = self.strangers.window;
        let ended: Vec<String> = self
            .strangers
            .held
            .iter()
            .filter(|(_, held)| all || held.since.elapsed() >= window)
            .map(|(source, _)| source.clone())
            .collect();
        for source in ended {
            let Some(held) = self.strangers.held.remove(&source) else {
                continue;
            };
            if held.count > 1 {
                let keys: Vec<&str> = held.keys.iter().map(String::as_str).collect();
                let summary = record(
                    &self.station,
                    &format!("station:{}", self.station),
                    STRANGER_ACTION,
                    &format!(
                        "source={source} count={} window_seconds={} keys={}",
                        held.count,
                        window.as_secs(),
                        keys.join(",")
                    ),
                );
                self.handle(&summary);
            }
        }
        let lost = self.lost.swap(0, Ordering::SeqCst);
        if lost > 0 {
            let marker = record(
                &self.station,
                &format!("station:{}", self.station),
                QUEUE_DROPPED_ACTION,
                &format!("dropped={lost}"),
            );
            self.handle(&marker);
        }
    }

    fn handle(&mut self, record: &AuditRecord) {
        if self.spool.pending() {
            self.retry();
        }
        if !self.spool.pending() {
            match self.sink.record(record) {
                Ok(()) => return,
                Err(error) => tracing::warn!(%error, "the node's audit record was kept for later"),
            }
        }
        if let Err(error) = self.spool.push(record) {
            tracing::error!(%error, "the node's audit record could not be kept");
        }
    }

    /// Sends the spooled records in order, up to the first the Registry refuses.
    fn retry(&mut self) {
        let sink = Arc::clone(&self.sink);
        if let Err(error) = self.spool.drain(&mut |record| sink.record(record)) {
            tracing::warn!(%error, "the node's spooled audit records were not sent");
        }
    }
}

/// The records waiting for a Registry, in a file of the node's directory.
struct Spool {
    path: PathBuf,
    station: String,
    max: Limit,
}

impl Spool {
    fn new(state_dir: &Path, station: &str, max: Limit) -> Self {
        Self {
            path: settings::dir(state_dir).join(SPOOL_FILE),
            station: station.to_owned(),
            max,
        }
    }

    fn pending(&self) -> bool {
        std::fs::metadata(&self.path).is_ok_and(|meta| meta.len() > 0)
    }

    fn read(&self) -> io::Result<Vec<AuditRecord>> {
        let text = match std::fs::read_to_string(&self.path) {
            Ok(text) => text,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
            Err(error) => return Err(error),
        };
        Ok(text
            .lines()
            .filter_map(|line| serde_json::from_str(line).ok())
            .collect())
    }

    fn write(&self, records: &[AuditRecord]) -> io::Result<()> {
        if records.is_empty() {
            return match std::fs::remove_file(&self.path) {
                Err(error) if error.kind() != io::ErrorKind::NotFound => Err(error),
                _ => Ok(()),
            };
        }
        let mut bytes = Vec::new();
        for record in records {
            bytes.extend(line(record)?);
        }
        crate::private_file::replace(&self.path, &bytes)
    }

    fn push(&self, record: &AuditRecord) -> io::Result<()> {
        let bytes = line(record)?;
        if let Some(parent) = self.path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        match crate::private_file::create_new(&self.path, &bytes) {
            Ok(()) => {}
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {
                std::fs::OpenOptions::new()
                    .append(true)
                    .open(&self.path)?
                    .write_all(&bytes)?;
            }
            Err(error) => return Err(error),
        }
        self.trim()
    }

    /// Past the limit the oldest records go, and one record counts them.
    fn trim(&self) -> io::Result<()> {
        let Some(max) = self.max.get() else {
            return Ok(());
        };
        if std::fs::metadata(&self.path)?.len() <= max {
            return Ok(());
        }
        let mut records = self.read()?;
        let mut dropped = 0u64;
        if records
            .first()
            .is_some_and(|first| first.action == DROPPED_ACTION)
        {
            dropped = counted(&records.remove(0));
        }
        let length = |held: &AuditRecord| line(held).map_or(0, |bytes| bytes.len() as u64);
        // Each record is measured once; the marker, which counts the ones that went, always stays.
        let mut sizes: Vec<u64> = records.iter().map(length).collect();
        let mut total: u64 = sizes.iter().sum();
        // The oldest of the least that matters goes first: a refused key before a link, a link
        // before an act, an opened stream or a grant, which go only when nothing else is left.
        while records.len() > 1 && total + length(&self.marker(dropped.max(1))) > max {
            let victim = (0..=2)
                .find_map(|rank| records.iter().position(|held| keep_rank(held) == rank))
                .unwrap_or(0);
            records.remove(victim);
            total -= sizes.remove(victim);
            dropped += 1;
        }
        if dropped > 0 {
            records.insert(0, self.marker(dropped));
        }
        self.write(&records)
    }

    fn marker(&self, dropped: u64) -> AuditRecord {
        record(
            &self.station,
            &format!("station:{}", self.station),
            DROPPED_ACTION,
            &format!("dropped={dropped}"),
        )
    }

    /// Hands each record to `send` in order, stopping at the first it refuses; what was sent is
    /// taken out of the spool.
    fn drain(&self, send: &mut dyn FnMut(&AuditRecord) -> io::Result<()>) -> io::Result<()> {
        let records = self.read()?;
        let mut sent = 0;
        let mut failure = None;
        for held in &records {
            match send(held) {
                Ok(()) => sent += 1,
                Err(error) if error.kind() == io::ErrorKind::AlreadyExists => sent += 1,
                Err(error) => {
                    failure = Some(error);
                    break;
                }
            }
        }
        if sent > 0 {
            self.write(&records[sent..])?;
        }
        failure.map_or(Ok(()), Err)
    }
}

/// How much a spooled record matters when the spool is full: 0 goes first.
fn keep_rank(record: &AuditRecord) -> u8 {
    const NOISE: [&str; 3] = [
        STRANGER_ACTION,
        "station.host.refused",
        "station.host.pairing_refused",
    ];
    const LINKS: [&str; 3] = [
        "station.host.link_up",
        "station.host.link_down",
        "station.host.forwarded",
    ];
    if NOISE.contains(&record.action.as_str()) {
        0
    } else if LINKS.contains(&record.action.as_str()) {
        1
    } else {
        2
    }
}

/// How many records a drop marker counts.
fn counted(marker: &AuditRecord) -> u64 {
    marker
        .target
        .split_once("dropped=")
        .and_then(|(_, count)| count.split_whitespace().next())
        .and_then(|count| count.parse().ok())
        .unwrap_or(1)
}

fn line(record: &AuditRecord) -> io::Result<Vec<u8>> {
    let mut bytes = serde_json::to_vec(record).map_err(io::Error::other)?;
    bytes.push(b'\n');
    Ok(bytes)
}

#[cfg(test)]
mod tests;
