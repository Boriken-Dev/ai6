//! What happens at the node, told to AI6's audit log: every link, stream, refusal, revocation,
//! pairing, stranger, forward and power act the node reports.
//!
//! Bohío hands each event to [`AuditEvents`] on the link's own thread, which only queues it; a
//! writer thread files `station.host.<event>` records, the actor being the peer's subject
//! (`station:<id>`, `headquarters:<id>`, `person:<id>`, else `unknown:sha256:…`) and the target
//! `station:<this Station>` followed by what Bohío says of the event. While the Registry cannot be
//! written the records wait in the node's directory ([`SPOOL_FILE`], owner-only) and go out first,
//! in order, once it can. Past `[node] spool_max` bytes the oldest are dropped, and one
//! `station.host.audit_dropped` record counts them.
//!
//! Bohío's events carry the peer and the protocol, not the command or path of a request; what a
//! node's peer ran with its own client is audited per stream until Bohío reports each request.

use std::io::{self, Write as _};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{self, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex, PoisonError};
use std::thread::JoinHandle;
use std::time::Duration;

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

/// The most bytes of an audit record's target.
pub const TARGET_BYTES: usize = 512;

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
        }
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
    Flush(Sender<()>),
}

/// The node's events as audit records: `event` only queues, and a thread of its own writes.
pub struct AuditEvents {
    station: String,
    actors: Arc<dyn Actors>,
    queue: Sender<Message>,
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
        let (queue, inbox) = mpsc::channel::<Message>();
        let AuditConfig {
            state_dir,
            station,
            spool_max,
            sink,
            actors,
            retry,
        } = config;
        let mut writer = Writer {
            sink,
            spool: Spool::new(&state_dir, &station, spool_max),
        };
        let handle = std::thread::Builder::new()
            .name("node-audit".to_owned())
            .spawn(move || {
                loop {
                    match inbox.recv_timeout(retry) {
                        Ok(Message::Record(record)) => writer.handle(&record),
                        Ok(Message::Flush(done)) => {
                            writer.retry();
                            let _ = done.send(());
                        }
                        Err(RecvTimeoutError::Timeout) => writer.retry(),
                        Err(RecvTimeoutError::Disconnected) => {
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
            writer: Mutex::new(Some(handle)),
        }))
    }

    /// Queues `record` for the writer. It never waits for the Registry.
    pub fn record(&self, record: AuditRecord) {
        let _ = self.queue.send(Message::Record(Box::new(record)));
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
        let (closed, _) = mpsc::channel();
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
            "host-{}-{}-{}",
            action.rsplit('.').next().unwrap_or("event"),
            (at * 1000.0) as u64,
            SEQUENCE.fetch_add(1, Ordering::SeqCst)
        ),
        actor: actor.to_owned(),
        action: action.to_owned(),
        operation: String::new(),
        resource: Some(format!("station:{station}")),
        target: cut(target, TARGET_BYTES),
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
}

impl Writer {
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
        let size = |held: &[AuditRecord], dropped: u64| -> u64 {
            let marker = (dropped > 0).then(|| self.marker(dropped));
            held.iter()
                .chain(marker.as_ref())
                .map(|held| line(held).map_or(0, |bytes| bytes.len() as u64))
                .sum()
        };
        while records.len() > 1 && size(&records, dropped.max(1)) > max {
            records.remove(0);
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
