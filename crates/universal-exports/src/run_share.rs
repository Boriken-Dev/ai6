//! Runs across gateways: a Station registers, publishes and is controlled at whichever gateway its
//! link or poll lands on, and a person views, writes and reads the board at any other.
//!
//! What a gateway keeps in memory for a Run is its own copy: the history and the viewers'
//! broadcast. What the gateways must agree on is in the Registry, in documents:
//!
//! - `gateway-run/<run>` ([`RunDoc`]): whose Run it is, its Station, its lifecycle, the gateways
//!   that ingest its frames and its schema frames. Every gateway mirrors the family, so the board
//!   lists, and a viewer or a publish finds, a Run registered at another.
//! - `gateway-brief/<operation>~<mission>` ([`BriefDoc`]): the launch brief, mirrored the same way.
//! - `gateway-attach/<sha256 of the token>` and `gateway-ticket/<sha256 of the ticket>`
//!   ([`CredentialDoc`]): a credential is spent by the one removal that wins, at any gateway.
//! - the write lease of a Run, in the Registry's leases under [`write_lease_name`]: the one writer
//!   of a Run, whichever gateway holds the connection.
//!
//! Frames a gateway ingests are offered to the relay (`run:<run>`); a gateway that shows a Run
//! while another is up watches the stream, so frames that reached another gateway reach its
//! viewers, merged with its own by sequence number and told in order. A note a gateway left in a
//! document (an ingest marker, a lease) holds only while the gateway is up (`gateway-presence`).

use std::collections::{BTreeMap, HashMap, VecDeque};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use ai6::directorates::registry::backend::RegistryBackend;
use ai6::directorates::registry::factors::FactorChange;
use ai6::{BRIEF_FAMILY, RUN_FAMILY, UnexRelayLimits};
use ai6_diptel::{MissionId, OperationId, RunId, TerminalResize, resize_frames};
use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use serde::{Deserialize, Serialize};
use tokio::sync::broadcast;
use uuid::Uuid;

use crate::relay::{Driver, MailBody, Mirror, Relay, RelayError};
use crate::{
    ActiveConnection, AttachGrant, AttachMode, Attachment, AttachmentClose, BoardRun, Gateway,
    GatewayConfig, GatewayError, Inner, LaunchManifest, RunRecord, TimedGrant, WriteLease,
    gap_between, pending_credential_capacity,
};

/// The family attach tokens are kept in, each under the SHA-256 of the token.
pub(crate) const ATTACH_FAMILY: &str = "gateway-attach";

/// The family connection tickets are kept in, each under the SHA-256 of the ticket.
pub(crate) const TICKET_FAMILY: &str = "gateway-ticket";

/// What the name of every write lease starts with: the sweep of lapsed ones finds them by it.
pub(crate) const WRITE_LEASE_PREFIX: &str = "gateway-write:";

/// The name of the lease on the Run's write side.
pub(crate) fn write_lease_name(run: &str) -> String {
    format!("{WRITE_LEASE_PREFIX}{run}")
}

/// A write lease's holder as the Registry keeps it: `connection@gateway~expires~seal`, the
/// connection and the gateway (instance) it is at, the Unix second the holder stops counting, and
/// the seal over the lease name and those three, made under the key the gateways' documents are
/// sealed with.
struct WriteHolder<'a> {
    connection: &'a str,
    gateway: &'a str,
    expires: u64,
    seal: &'a str,
}

impl<'a> WriteHolder<'a> {
    /// What `holder` says it is made of; `None` for text that is not of this shape.
    fn parse(holder: &'a str) -> Option<Self> {
        let mut fields = holder.rsplitn(3, '~');
        let seal = fields.next()?;
        let expires = fields.next()?.parse().ok()?;
        let (connection, gateway) = fields.next()?.split_once('@')?;
        Some(Self {
            connection,
            gateway,
            expires,
            seal,
        })
    }

    /// Whether a gateway sealed this holder for the lease `name`, and it has not run out.
    fn verifies(&self, relay: &Relay, name: &str) -> bool {
        self.expires as f64 >= unix_now()
            && relay.lease_holder_sealed(
                &[
                    name,
                    self.connection,
                    self.gateway,
                    &self.expires.to_string(),
                ],
                self.seal,
            )
    }
}

/// The holder of the lease `name` for `connection` at this gateway, sealed, good for `lasts`.
fn write_lease_holder(
    relay: &Relay,
    name: &str,
    connection: &str,
    lasts: Duration,
) -> Result<String, RelayError> {
    let gateway = relay.instance();
    let expires = (unix_now() + lasts.as_secs_f64()).ceil() as u64;
    let seal = relay.seal_lease_holder(&[name, connection, gateway, &expires.to_string()])?;
    Ok(format!("{connection}@{gateway}~{expires}~{seal}"))
}

/// How many times a take of the write lease asks the Registry about the gateway that holds it,
/// when the holder changes between the asking and the take.
const LEASE_TRIES: usize = 3;

/// The kind of mail that asks a gateway for the frames it holds of a Run.
const WANTED_KIND: &str = "run_wanted";

fn locked<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

pub(crate) fn unix_now() -> f64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0.0, |elapsed| elapsed.as_secs_f64())
}

/// The relay stream the frames of a Run travel on.
pub(crate) fn stream_of(run: &str) -> String {
    format!("run:{run}")
}

/// The post a gateway takes requests addressed to it from.
fn post_of(instance: &str) -> String {
    format!("gateway:{instance}")
}

/// The key a credential is kept under: the secret itself is never written.
pub(crate) fn digest(secret: &str) -> String {
    coqui_access_kit::secret::hash(secret, None)
}

/// The key of a brief's document.
pub(crate) fn brief_key(operation: &str, mission: &str) -> String {
    format!("{operation}~{mission}")
}

/// The latest lifecycle event of a Run.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(crate) struct LifecycleNote {
    pub(crate) state: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) reason: Option<String>,
    pub(crate) sequence: u64,
    pub(crate) at: f64,
}

/// The size of a Run's terminal and when a gateway was told it, in Unix seconds.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub(crate) struct SizeNote {
    pub(crate) columns: u16,
    pub(crate) rows: u16,
    pub(crate) at: f64,
}

/// What every gateway knows of a Run.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(crate) struct RunDoc {
    pub(crate) operation: String,
    pub(crate) mission: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) station: Option<String>,
    pub(crate) registered_at: f64,
    /// The gateway (instance) that last took the Run's registration.
    #[serde(default)]
    pub(crate) registered_by: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) lifecycle: Option<LifecycleNote>,
    /// When the Mission's records were deleted: a Run with this is gone.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) ended_at: Option<f64>,
    /// The gateways (by instance) that ingested a frame of the Run.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(crate) ingest: Vec<String>,
    /// The schema frame of each channel, in base64.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub(crate) schemas: BTreeMap<String, String>,
    /// The highest sequence number the lifecycle events made known.
    #[serde(default)]
    pub(crate) high: u64,
    /// The size of the Run's terminal.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) size: Option<SizeNote>,
}

/// The published launch brief of a Mission.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(crate) struct BriefDoc {
    /// The brief; absent once the Mission is gone.
    pub(crate) brief: Option<LaunchManifest>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) ended_at: Option<f64>,
}

/// What an attach token or a connection ticket grants.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(crate) struct CredentialDoc {
    operation: String,
    mission: String,
    run: String,
    /// `read` or `write`.
    mode: String,
    /// When it stops holding, in Unix seconds.
    expires: f64,
}

/// What one gateway keeps beside its copy of the Runs: the mirrors of the Runs and briefs, and
/// what it has written.
pub(crate) struct RunShare {
    pub(crate) runs: Mirror<RunDoc>,
    pub(crate) briefs: Mirror<BriefDoc>,
    /// The credentials this gateway wrote and that have not expired, by digest and expiry: what
    /// bounds how many it keeps in the Registry at once.
    minted: Mutex<HashMap<String, f64>>,
    /// Whether the task that answers other gateways' requests for frames is running.
    serving: AtomicBool,
}

impl RunShare {
    pub(crate) fn start(relay: &Arc<Relay>, config: &Arc<GatewayConfig>) -> Arc<Self> {
        let runs = relay.mirror_by(RUN_FAMILY, None, Some(|heads| heads.runs), true);
        let briefs = relay.mirror_by(BRIEF_FAMILY, None, Some(|heads| heads.briefs), true);
        relay.attach(Arc::new(Sweep {
            due: Mutex::new(None),
            config: Arc::clone(config),
            relay: Arc::downgrade(relay),
        }));
        Arc::new(Self {
            runs,
            briefs,
            minted: Mutex::default(),
            serving: AtomicBool::new(false),
        })
    }
}

/// Removes expired credentials and leases, documents of Runs and briefs that ended long ago,
/// and documents whose Run record has closed. Documents that fail to open are left in place.
struct Sweep {
    due: Mutex<Option<Instant>>,
    config: Arc<GatewayConfig>,
    relay: std::sync::Weak<Relay>,
}

impl Driver for Sweep {
    fn every(&self, limits: &UnexRelayLimits) -> Duration {
        limits.resync.0
    }

    fn due(&self) -> &Mutex<Option<Instant>> {
        &self.due
    }

    fn wants(&self, _heads: Option<&ai6::RelayHeads>) -> bool {
        false
    }

    fn poll(&self, _registry: &dyn RegistryBackend, _page: usize) -> std::io::Result<bool> {
        Ok(false)
    }

    fn resync(&self, registry: &dyn RegistryBackend) -> std::io::Result<()> {
        let Some(relay) = self.relay.upgrade() else {
            return Ok(());
        };
        let limits = self.config.unex().relay.clone();
        let now = unix_now();
        let ended_for = 4.0 * limits.watch_ttl.0.as_secs_f64();
        let mut records: HashMap<String, Vec<ai6::RunRecord>> = HashMap::new();
        for family in [ATTACH_FAMILY, TICKET_FAMILY, RUN_FAMILY, BRIEF_FAMILY] {
            let mut gone: HashMap<String, String> = HashMap::new();
            for (key, text) in registry.factor_documents(family)? {
                let Some(plain) = relay.open_doc(family, &key, &text) else {
                    continue;
                };
                let stale = match family {
                    ATTACH_FAMILY | TICKET_FAMILY => serde_json::from_str::<CredentialDoc>(&plain)
                        .map_or(true, |doc| doc.expires < now),
                    RUN_FAMILY => serde_json::from_str::<RunDoc>(&plain).is_ok_and(|doc| {
                        doc.ended_at.is_some_and(|at| at + ended_for < now)
                            || (doc.ended_at.is_none() && {
                                let held =
                                    records.entry(doc.mission.clone()).or_insert_with(|| {
                                        registry.mission_runs(&doc.mission).unwrap_or_default()
                                    });
                                held.iter().any(|record| {
                                    record.provider_id.as_deref() == Some(key.as_str())
                                        && record.status.is_closed()
                                })
                            })
                    }),
                    _ => serde_json::from_str::<BriefDoc>(&plain)
                        .is_ok_and(|doc| doc.ended_at.is_some_and(|at| at + ended_for < now)),
                };
                if stale {
                    gone.insert(key, text);
                }
            }
            if !gone.is_empty() {
                // A document written again since it was read is not the one that was judged.
                registry.factor_retain(family, &mut |key, text| {
                    gone.get(key).is_none_or(|judged| judged != text)
                })?;
            }
        }
        // A lease lapses by the Registry's clock, so the Registry says which have.
        registry.lease_sweep(WRITE_LEASE_PREFIX)?;
        Ok(())
    }
}

/// Whether a gateway that registered or ingests the Run is up.
fn run_lives(relay: &Relay, doc: &RunDoc) -> bool {
    (!doc.registered_by.is_empty() && relay.is_up(&doc.registered_by))
        || doc.ingest.iter().any(|instance| relay.is_up(instance))
}

/// Why a document call failed, as the gateway says it.
fn unsaid(error: &RelayError) -> GatewayError {
    tracing::warn!("a Run's document cannot be kept in the Registry: {error}");
    match error {
        RelayError::NoKey | RelayError::KeyMismatch(_) => GatewayError::RelayUnavailable,
        _ => GatewayError::InvalidConfiguration,
    }
}

/// How the person's Run is told apart from another's across gateways.
struct Identity {
    operation: OperationId,
    mission: MissionId,
}

impl RunRecord {
    /// A copy of a Run with no frames.
    pub(crate) fn new(
        operation_id: OperationId,
        mission_id: MissionId,
        station: Option<String>,
        fanout: usize,
    ) -> Self {
        let (events, _) = broadcast::channel(fanout);
        Self {
            operation_id,
            mission_id,
            station,
            lifecycle_state: None,
            lifecycle_reason: None,
            lifecycle_sequence: 0,
            lifecycle_at: None,
            history: VecDeque::new(),
            schemas: HashMap::new(),
            size: None,
            last_sequence: 0,
            delivered: 0,
            holding_since: None,
            events,
            lease: None,
            active_clients: 0,
            watching: 0,
            feeding: false,
            announced: None,
            schema_looked: None,
        }
    }

    /// What this gateway can restore to the shared document from the frames it holds.
    pub(crate) fn ingest_doc(&self, instance: &str) -> RunDoc {
        RunDoc {
            operation: self.operation_id.to_string(),
            mission: self.mission_id.to_string(),
            station: self.station.clone(),
            registered_at: unix_now(),
            registered_by: instance.to_owned(),
            lifecycle: self
                .lifecycle_state
                .as_ref()
                .zip(self.lifecycle_at)
                .map(|(state, at)| LifecycleNote {
                    state: state.clone(),
                    reason: self.lifecycle_reason.clone(),
                    sequence: self.lifecycle_sequence,
                    at,
                }),
            ended_at: None,
            ingest: vec![instance.to_owned()],
            schemas: self
                .schemas
                .iter()
                .map(|(channel, frame)| (channel.to_string(), STANDARD.encode(frame)))
                .collect(),
            high: self.lifecycle_sequence,
            // Noted by the gateway its Station tells, never from a copy that may be behind.
            size: None,
        }
    }

    /// The frames that tell a viewer the size of the Run's terminal, none while it is not known.
    /// Their sequence is 0: no event of the Run, so no viewer's position moves.
    pub(crate) fn size_frames(&self, run_id: &RunId) -> Vec<Vec<u8>> {
        self.size
            .and_then(|size| TerminalResize::new(run_id.clone(), 0, size.columns, size.rows).ok())
            .and_then(|size| resize_frames(&size).ok())
            .map_or_else(Vec::new, |(schema, value)| vec![schema, value])
    }

    /// Takes `size` when it is newer than the one held, and tells the viewers of another one.
    pub(crate) fn resize(&mut self, run_id: &RunId, size: SizeNote) {
        if self.size.is_some_and(|held| held.at > size.at) {
            return;
        }
        let changed = self
            .size
            .is_none_or(|held| (held.columns, held.rows) != (size.columns, size.rows));
        self.size = Some(size);
        if changed {
            for frame in self.size_frames(run_id) {
                let _ = self.events.send(frame);
            }
        }
    }

    /// Takes the schema frames of `schemas` (by channel, in base64) that this copy lacks, and tells
    /// the viewers of them: a frame another gateway ingested is not understood without its schema.
    pub(crate) fn learn(&mut self, schemas: &BTreeMap<String, String>) {
        for (channel, frame) in schemas {
            if let (Ok(channel), Ok(frame)) = (channel.parse::<u64>(), STANDARD.decode(frame))
                && !self.schemas.contains_key(&channel)
            {
                self.schemas.insert(channel, frame.clone());
                let _ = self.events.send(frame);
            }
        }
    }

    /// Puts a value frame among the ones held, in sequence order; false when it was held already.
    pub(crate) fn insert(&mut self, sequence: u64, frame: Vec<u8>, keep: usize) -> bool {
        let at = self.history.partition_point(|(held, _)| *held < sequence);
        if self
            .history
            .get(at)
            .is_some_and(|(held, _)| *held == sequence)
        {
            return false;
        }
        self.history.insert(at, (sequence, frame));
        self.last_sequence = self.last_sequence.max(sequence);
        while self.history.len() > keep {
            self.history.pop_front();
        }
        true
    }

    /// Tells the viewers, in sequence order, the frames not told yet. A frame that leaves a gap
    /// after the last one told is held while `wait` is given and has not run out (the missing
    /// frame is on its way from another gateway); then it is told, with a gap before it.
    pub(crate) fn release(
        &mut self,
        run_id: &RunId,
        wait: Option<Duration>,
        now: Instant,
    ) -> Result<(), GatewayError> {
        loop {
            let at = self
                .history
                .partition_point(|(held, _)| *held <= self.delivered);
            let Some((sequence, frame)) = self.history.get(at).cloned() else {
                self.holding_since = None;
                return Ok(());
            };
            let contiguous = sequence == self.delivered.saturating_add(1);
            if !contiguous && let Some(wait) = wait {
                let since = *self.holding_since.get_or_insert(now);
                if now.saturating_duration_since(since) < wait {
                    return Ok(());
                }
            }
            if let Some(frames) = gap_between(run_id, self.delivered, sequence)? {
                for gap in frames {
                    let _ = self.events.send(gap);
                }
            }
            let _ = self.events.send(frame);
            self.delivered = sequence;
            self.holding_since = None;
        }
    }
}

impl Gateway {
    pub(crate) async fn require_run_relay(&self) -> Result<(), GatewayError> {
        if let Some(relay) = &self.relay {
            relay.ready().await.map_err(|error| unsaid(&error))?;
        }
        Ok(())
    }
    /// Says in the Registry that the gateway `instance` ingests frames of the Run, for a case.
    #[cfg(test)]
    pub(crate) async fn plant_ingestor(&self, run_id: &RunId, instance: &str) {
        let instance = instance.to_owned();
        self.update_doc(RUN_FAMILY, run_id.to_string(), move |held| {
            let Some(mut doc) = held.and_then(|text| serde_json::from_str::<RunDoc>(text).ok())
            else {
                return (FactorChange::Keep, ());
            };
            doc.ingest.push(instance.clone());
            match serde_json::to_string(&doc) {
                Ok(text) => (FactorChange::Put(text), ()),
                Err(_) => (FactorChange::Keep, ()),
            }
        })
        .await
        .unwrap();
    }

    /// The relay and the mirrors of this gateway, when it shares a Registry.
    pub(crate) fn sharing(&self) -> Option<(&Arc<Relay>, &Arc<RunShare>)> {
        Some((self.relay.as_ref()?, self.shared.as_ref()?))
    }

    /// How long a frame that leaves a gap waits for the one before it.
    fn gap_wait(&self) -> Duration {
        self.config.unex().relay.gap_wait.0
    }

    /// Runs `edit` on the document under `key`, as one step at the Registry, and returns what it
    /// made of it.
    async fn update_doc<R: Send + 'static>(
        &self,
        family: &'static str,
        key: String,
        edit: impl Fn(Option<&str>) -> (FactorChange, R) + Send + 'static,
    ) -> Result<R, GatewayError> {
        self.start_doc_update(family, key, edit)?
            .await
            .map_err(|_| GatewayError::InvalidConfiguration)?
    }

    fn start_doc_update<R: Send + 'static>(
        &self,
        family: &'static str,
        key: String,
        edit: impl Fn(Option<&str>) -> (FactorChange, R) + Send + 'static,
    ) -> Result<tokio::task::JoinHandle<Result<R, GatewayError>>, GatewayError> {
        let relay = self
            .relay
            .clone()
            .ok_or(GatewayError::InvalidConfiguration)?;
        Ok(tokio::task::spawn_blocking(move || {
            let mut made = None;
            relay
                .doc_update(family, &key, &mut |held| {
                    let (change, result) = edit(held);
                    made = Some(result);
                    Ok(change)
                })
                .map_err(|error| unsaid(&error))?;
            made.ok_or(GatewayError::InvalidConfiguration)
        }))
    }

    /// Reads the document under `key` from the Registry.
    async fn read_doc(&self, family: &'static str, key: String) -> Option<String> {
        self.read_doc_checked(family, key).await.ok().flatten()
    }

    async fn read_doc_checked(
        &self,
        family: &'static str,
        key: String,
    ) -> Result<Option<String>, GatewayError> {
        let relay = self.relay.clone().ok_or(GatewayError::RelayUnavailable)?;
        tokio::task::spawn_blocking(move || relay.doc_get(family, &key))
            .await
            .map_err(|_| GatewayError::RelayUnavailable)?
            .map_err(|error| {
                tracing::warn!("a Run's document cannot be read: {error}");
                GatewayError::RelayUnavailable
            })
    }

    /// What the Registry says of a Run: this gateway's mirror of it, then the document itself, so a
    /// Run registered a moment ago at another gateway is found.
    pub(crate) async fn run_doc(&self, run: &str) -> Option<RunDoc> {
        let (_, share) = self.sharing()?;
        if let Some(doc) = share.runs.get(run) {
            return Some(doc);
        }
        serde_json::from_str(&self.read_doc(RUN_FAMILY, run.to_owned()).await?).ok()
    }

    /// The Station the active registration names, if any. Read the shared
    /// document directly because a cached registration may predate a deletion or registration.
    pub(crate) async fn registered_station(
        &self,
        run: &RunId,
    ) -> Result<Option<String>, GatewayError> {
        if self.shared.is_some() {
            self.require_run_relay().await?;
            return self
                .read_doc_checked(RUN_FAMILY, run.to_string())
                .await?
                .and_then(|text| serde_json::from_str::<RunDoc>(&text).ok())
                .filter(|doc| doc.ended_at.is_none())
                .map(|doc| doc.station)
                .ok_or(GatewayError::NotFound);
        }
        self.inner
            .lock()
            .await
            .runs
            .get(run)
            .map(|held| held.station.clone())
            .ok_or(GatewayError::NotFound)
    }

    /// Whose Run this is, as this gateway's copy of it, or the Registry's, says.
    async fn identity_of(&self, run: &RunId) -> Option<Identity> {
        {
            let inner = self.inner.lock().await;
            if let Some(held) = inner.runs.get(run) {
                return Some(Identity {
                    operation: held.operation_id.clone(),
                    mission: held.mission_id.clone(),
                });
            }
        }
        let doc = self
            .run_doc(run.as_str())
            .await
            .filter(|doc| doc.ended_at.is_none())?;
        Some(Identity {
            operation: OperationId::new(doc.operation).ok()?,
            mission: MissionId::new(doc.mission).ok()?,
        })
    }

    /// Whose Run this is, for a caller that checks a grant against it.
    pub(crate) async fn run_identity(&self, run: &RunId) -> Option<(OperationId, MissionId)> {
        self.identity_of(run)
            .await
            .map(|identity| (identity.operation, identity.mission))
    }

    /// Has this gateway's own copy of the Run, made from the Registry's document when the Run was
    /// registered at another gateway.
    ///
    /// # Errors
    ///
    /// `NotFound` for a Run no gateway registered, or whose Mission is gone; `Conflict` when this
    /// gateway holds as many Runs as `[gateway] runs` allows.
    pub(crate) async fn ensure_run(&self, run_id: &RunId) -> Result<(), GatewayError> {
        let Some((_, share)) = self.sharing() else {
            return if self.inner.lock().await.runs.contains_key(run_id) {
                Ok(())
            } else {
                Err(GatewayError::NotFound)
            };
        };
        self.serve_history();
        let gone = share
            .runs
            .peek(run_id.as_str(), |doc| doc.ended_at.is_some())
            .unwrap_or(false);
        if gone {
            self.inner.lock().await.runs.remove(run_id);
            return Err(GatewayError::NotFound);
        }
        let held_schemas = {
            let inner = self.inner.lock().await;
            inner.runs.get(run_id).map(|held| held.schemas.len())
        };
        if held_schemas.is_some_and(|held| held >= 2) {
            return Ok(());
        }
        // A copy that lacks a schema may be given it by the document; one that is not there is made.
        let Some(doc) = self.run_doc(run_id.as_str()).await else {
            return if held_schemas.is_some() {
                Ok(())
            } else {
                Err(GatewayError::NotFound)
            };
        };
        if doc.ended_at.is_some() {
            return Err(GatewayError::NotFound);
        }
        let mut inner = self.inner.lock().await;
        if !inner.runs.contains_key(run_id) {
            if inner.runs.len() >= self.config.limits.max_runs {
                return Err(GatewayError::Conflict);
            }
            let operation =
                OperationId::new(doc.operation.clone()).map_err(|_| GatewayError::NotFound)?;
            let mission =
                MissionId::new(doc.mission.clone()).map_err(|_| GatewayError::NotFound)?;
            inner.runs.insert(
                run_id.clone(),
                RunRecord::new(
                    operation,
                    mission,
                    doc.station.clone(),
                    self.config.limits.fanout_capacity,
                ),
            );
        }
        if let Some(held) = inner.runs.get_mut(run_id) {
            held.learn(&doc.schemas);
            if let Some(size) = doc.size {
                held.resize(run_id, size);
            }
            if held.station.is_none() {
                held.station = doc.station;
            }
        }
        Ok(())
    }

    /// Registers the Run in the Registry, under the rules of one gateway: a Run is one Operation's
    /// and Mission's, and one Station's.
    pub(crate) async fn register_shared(
        &self,
        run_id: &RunId,
        operation: &OperationId,
        mission: &MissionId,
        station: Option<&str>,
        may_claim: bool,
    ) -> Result<(), GatewayError> {
        let (operation, mission) = (operation.to_string(), mission.to_string());
        let station = station.map(str::to_owned);
        let at = unix_now();
        let me = self
            .relay
            .as_ref()
            .map(|relay| relay.instance().to_owned())
            .unwrap_or_default();
        let conflict = self
            .update_doc(RUN_FAMILY, run_id.to_string(), move |held| {
                let fresh = || RunDoc {
                    operation: operation.clone(),
                    mission: mission.clone(),
                    station: station.clone(),
                    registered_at: at,
                    registered_by: me.clone(),
                    lifecycle: None,
                    ended_at: None,
                    ingest: Vec::new(),
                    schemas: BTreeMap::new(),
                    size: None,
                    high: 0,
                };
                let write = |doc: &RunDoc| match serde_json::to_string(doc) {
                    Ok(text) => FactorChange::Put(text),
                    Err(_) => FactorChange::Keep,
                };
                let Some(mut doc) = held.and_then(|text| serde_json::from_str::<RunDoc>(text).ok())
                else {
                    return (write(&fresh()), false);
                };
                if doc.ended_at.is_some() {
                    return (write(&fresh()), false);
                }
                if doc.operation != operation || doc.mission != mission {
                    return (FactorChange::Keep, true);
                }
                let by_me = doc.registered_by == me;
                doc.registered_by.clone_from(&me);
                match (&doc.station, &station) {
                    (Some(held), Some(named)) if held != named => (FactorChange::Keep, true),
                    (None, Some(_)) if !may_claim => (FactorChange::Keep, true),
                    (None, Some(named)) => {
                        doc.station = Some(named.clone());
                        (write(&doc), false)
                    }
                    _ if !by_me => (write(&doc), false),
                    _ => (FactorChange::Keep, false),
                }
            })
            .await?;
        if conflict {
            return Err(GatewayError::Conflict);
        }
        Ok(())
    }

    /// Leaves in the Registry what ingesting a frame made known: that this gateway ingests the Run,
    /// a schema, the lifecycle.
    pub(crate) async fn note_ingest(
        &self,
        run_id: &RunId,
        local: RunDoc,
        schema: Option<u64>,
    ) -> Result<(), GatewayError> {
        let schema = schema.map(|channel| channel.to_string());
        self.update_doc(RUN_FAMILY, run_id.to_string(), move |held| {
            let Some(mut doc) = held.and_then(|text| serde_json::from_str::<RunDoc>(text).ok())
            else {
                return (
                    serde_json::to_string(&local).map_or(FactorChange::Keep, FactorChange::Put),
                    (),
                );
            };
            if doc.ended_at.is_some()
                || doc.operation != local.operation
                || doc.mission != local.mission
                || (doc.station.is_some()
                    && local.station.is_some()
                    && doc.station != local.station)
            {
                return (FactorChange::Keep, ());
            }
            let mut changed = false;
            if doc.station.is_none() && local.station.is_some() {
                doc.station.clone_from(&local.station);
                changed = true;
            }
            if !doc.ingest.contains(&local.registered_by) {
                doc.ingest.push(local.registered_by.clone());
                changed = true;
            }
            for (channel, text) in &local.schemas {
                let held = doc.schemas.get(channel);
                if held.is_none() || (schema.as_ref() == Some(channel) && held != Some(text)) {
                    doc.schemas.insert(channel.clone(), text.clone());
                    changed = true;
                }
            }
            // A Station tells the same size again with each registration; only another is written.
            if let Some(size) = local.size
                && doc.size.is_none_or(|held| {
                    size.at >= held.at && (held.columns, held.rows) != (size.columns, size.rows)
                })
            {
                doc.size = Some(size);
                changed = true;
            }
            if let Some(lifecycle) = &local.lifecycle
                && doc
                    .lifecycle
                    .as_ref()
                    .is_none_or(|held| lifecycle.sequence > held.sequence)
            {
                doc.high = doc.high.max(lifecycle.sequence);
                doc.lifecycle = Some(lifecycle.clone());
                changed = true;
            }
            match (changed, serde_json::to_string(&doc)) {
                (true, Ok(text)) => (FactorChange::Put(text), ()),
                _ => (FactorChange::Keep, ()),
            }
        })
        .await
    }

    /// Keeps the launch brief of a Mission in the Registry for the other gateways.
    pub(crate) async fn note_brief(
        &self,
        operation: &OperationId,
        mission: &MissionId,
        brief: &LaunchManifest,
    ) -> Result<(), GatewayError> {
        // What the board shows of a brief at another gateway: the Agent, the name, the Station.
        // The prompt can be long and stays where the brief was published.
        let wanted = BriefDoc {
            brief: Some(LaunchManifest {
                prompt: String::new(),
                ..brief.clone()
            }),
            ended_at: None,
        };
        let Ok(text) = serde_json::to_string(&wanted) else {
            return Ok(());
        };
        self.update_doc(
            BRIEF_FAMILY,
            brief_key(operation.as_str(), mission.as_str()),
            move |held| {
                let same = held
                    .and_then(|text| serde_json::from_str::<BriefDoc>(text).ok())
                    .is_some_and(|held| held == wanted);
                (
                    if same {
                        FactorChange::Keep
                    } else {
                        FactorChange::Put(text.clone())
                    },
                    (),
                )
            },
        )
        .await
    }

    /// Ends the Runs and the brief of a Mission whose records were deleted, in the Registry: every
    /// gateway then leaves them off its board.
    pub(crate) async fn end_mission(&self, operation: &str, mission: &str) {
        let Some((relay, share)) = self.sharing() else {
            return;
        };
        // The Registry says which Runs the Mission has: this gateway's copy is fed by a poll, so it
        // may not hold a Run registered since (here or at another gateway). When the Registry does
        // not answer, the copy is what there is.
        let mut runs = Vec::new();
        let asked = Arc::clone(relay);
        match tokio::task::spawn_blocking(move || asked.doc_list(RUN_FAMILY)).await {
            Ok(Ok(documents)) => {
                for (run, text) in documents {
                    if serde_json::from_str::<RunDoc>(&text).is_ok_and(|doc| {
                        doc.operation == operation
                            && doc.mission == mission
                            && doc.ended_at.is_none()
                    }) {
                        runs.push(run);
                    }
                }
            }
            _ => {
                tracing::warn!(
                    "the Runs of a deleted Mission were read from this gateway's copy: the Registry \
                     did not answer"
                );
                share.runs.visit(|run, doc| {
                    if doc.operation == operation
                        && doc.mission == mission
                        && doc.ended_at.is_none()
                    {
                        runs.push(run.to_owned());
                    }
                });
            }
        }
        let at = unix_now();
        for run in runs {
            let ended = self
                .update_doc(RUN_FAMILY, run.clone(), move |held| {
                    let Some(mut doc) =
                        held.and_then(|text| serde_json::from_str::<RunDoc>(text).ok())
                    else {
                        return (FactorChange::Keep, ());
                    };
                    doc.ended_at = Some(at);
                    match serde_json::to_string(&doc) {
                        Ok(text) => (FactorChange::Put(text), ()),
                        Err(_) => (FactorChange::Keep, ()),
                    }
                })
                .await;
            if ended.is_err() {
                tracing::warn!("a deleted Mission's Run {run} was not ended in the Registry");
            }
            relay.unpublish(&stream_of(&run));
        }
        let gone = BriefDoc {
            brief: None,
            ended_at: Some(at),
        };
        if let Ok(text) = serde_json::to_string(&gone) {
            let _ = self
                .update_doc(BRIEF_FAMILY, brief_key(operation, mission), move |held| {
                    (
                        if held.is_some() {
                            FactorChange::Put(text.clone())
                        } else {
                            FactorChange::Keep
                        },
                        (),
                    )
                })
                .await;
        }
        // What was written is what the board reads next: the copy takes it before the answer goes
        // out, instead of at the next poll.
        let (relay, share) = (Arc::clone(relay), Arc::clone(share));
        let _ = tokio::task::spawn_blocking(move || {
            let runs = share.runs.sync(&relay);
            let briefs = share.briefs.sync(&relay);
            runs.and(briefs)
        })
        .await;
    }

    /// The Runs the other gateways registered, as the board lists them, and the Runs this gateway
    /// holds a copy of that were ended elsewhere: those are dropped.
    pub(crate) fn board_shared(&self, inner: &mut Inner) -> (Vec<(String, BoardRun)>, Vec<String>) {
        let Some((relay, share)) = self.sharing() else {
            return (Vec::new(), Vec::new());
        };
        let mut live = Vec::new();
        let mut ended = Vec::new();
        share.runs.visit(|run, doc| {
            if doc.ended_at.is_some() {
                ended.push(run.to_owned());
                return;
            }
            // Only while a gateway that registered or ingests the Run is up.
            if !run_lives(relay, doc) {
                return;
            }
            live.push((
                run.to_owned(),
                BoardRun {
                    operation_id: doc.operation.clone(),
                    mission_id: doc.mission.clone(),
                    run_id: run.to_owned(),
                    state: doc.lifecycle.as_ref().map(|note| note.state.clone()),
                    reason: doc.lifecycle.as_ref().and_then(|note| note.reason.clone()),
                    sequence: doc.lifecycle.as_ref().map_or(0, |note| note.sequence),
                    updated_at: doc.lifecycle.as_ref().map(|note| note.at),
                    exposure: Vec::new(),
                    station_id: None,
                    agent: None,
                    attention: None,
                },
            ));
        });
        inner
            .runs
            .retain(|run, _| !ended.iter().any(|gone| gone == run.as_str()));
        let mut gone_briefs = Vec::new();
        share.briefs.visit(|key, doc| {
            if doc.brief.is_none() {
                gone_briefs.push(key.to_owned());
            }
        });
        inner.missions.retain(|(operation, mission), _| {
            !gone_briefs
                .iter()
                .any(|key| *key == brief_key(operation.as_str(), mission.as_str()))
        });
        (live, ended)
    }

    /// The briefs the other gateways published, by Operation and Mission.
    pub(crate) fn briefs_shared(&self) -> Vec<((String, String), LaunchManifest)> {
        let Some((_, share)) = self.sharing() else {
            return Vec::new();
        };
        let mut briefs = Vec::new();
        share.briefs.visit(|key, doc| {
            if let (Some(brief), Some((operation, mission))) = (&doc.brief, key.split_once('~')) {
                briefs.push(((operation.to_owned(), mission.to_owned()), brief.clone()));
            }
        });
        briefs
    }

    /// The Run documents of the Registry, read now (not this gateway's copy, which a poll feeds):
    /// what a decision about another gateway's Run is taken from. One read.
    ///
    /// # Errors
    ///
    /// [`GatewayError::RelayUnavailable`] when the Registry does not answer: the copy is never what
    /// a decision is taken from.
    async fn registry_runs(&self) -> Result<Vec<(String, RunDoc)>, GatewayError> {
        let Some((relay, _)) = self.sharing() else {
            return Ok(Vec::new());
        };
        let asked = Arc::clone(relay);
        match tokio::task::spawn_blocking(move || asked.doc_list(RUN_FAMILY)).await {
            Ok(Ok(documents)) => Ok(documents
                .into_iter()
                .filter_map(|(run, text)| Some((run, serde_json::from_str::<RunDoc>(&text).ok()?)))
                .collect()),
            _ => Err(GatewayError::RelayUnavailable),
        }
    }

    /// The Operations that name the Mission by a Run, and those by a brief, on any gateway's board.
    /// The Runs are read from the Registry, so a Run another gateway registered and this one has not
    /// polled yet counts.
    ///
    /// # Errors
    ///
    /// [`GatewayError::RelayUnavailable`] when the Registry does not answer.
    pub(crate) async fn mission_claims(
        &self,
        mission: &str,
    ) -> Result<(Vec<String>, Vec<String>), GatewayError> {
        let registered = self.registry_runs().await?;
        let (mut by_run, mut by_brief) = (Vec::new(), Vec::new());
        {
            let inner = self.inner.lock().await;
            for run in inner.runs.values() {
                if run.mission_id.as_str() == mission {
                    by_run.push(run.operation_id.to_string());
                }
            }
            for (operation, held) in inner.missions.keys() {
                if held.as_str() == mission {
                    by_brief.push(operation.to_string());
                }
            }
        }
        if let Some((relay, share)) = self.sharing() {
            // A Run none of whose gateways the copy of presence says is up may name a gateway this
            // one has not read yet: the Registry is asked, and a Registry that does not answer
            // leaves the claim standing.
            let mut unsure: Vec<(String, Vec<String>)> = Vec::new();
            for (_, doc) in &registered {
                if doc.mission != mission || doc.ended_at.is_some() {
                    continue;
                }
                if run_lives(relay, doc) {
                    by_run.push(doc.operation.clone());
                } else {
                    let gateways = (!doc.registered_by.is_empty())
                        .then_some(doc.registered_by.as_str())
                        .into_iter()
                        .chain(doc.ingest.iter().map(String::as_str))
                        .map(str::to_owned)
                        .collect();
                    unsure.push((doc.operation.clone(), gateways));
                }
            }
            if !unsure.is_empty() {
                let relay = Arc::clone(relay);
                let found = tokio::task::spawn_blocking(move || {
                    unsure
                        .into_iter()
                        .filter(|(_, gateways)| {
                            gateways
                                .iter()
                                .any(|gateway| relay.up_in_registry(gateway).unwrap_or(true))
                        })
                        .map(|(operation, _)| operation)
                        .collect::<Vec<_>>()
                })
                .await
                .unwrap_or_default();
                by_run.extend(found);
            }
            share.briefs.visit(|key, doc| {
                if doc.brief.is_some()
                    && let Some((operation, held)) = key.split_once('~')
                    && held == mission
                {
                    by_brief.push(operation.to_owned());
                }
            });
        }
        Ok((by_run, by_brief))
    }

    /// Whether a Run of the Mission other than `run` is held by a Station other than `station`,
    /// on this gateway or in the Registry: such a Mission is that Station's to extend and to brief.
    pub(crate) async fn mission_held_by_another(
        &self,
        mission: &MissionId,
        run: &RunId,
        station: &str,
    ) -> Result<bool, GatewayError> {
        let other = |held: Option<&str>| held.is_some_and(|held| held != station);
        {
            let inner = self.inner.lock().await;
            if inner.runs.iter().any(|(id, record)| {
                id != run && record.mission_id == *mission && other(record.station.as_deref())
            }) {
                return Ok(true);
            }
        }
        Ok(self.registry_runs().await?.iter().any(|(id, doc)| {
            id != run.as_str()
                && doc.mission == mission.as_str()
                && doc.ended_at.is_none()
                && other(doc.station.as_deref())
        }))
    }

    /// The brief of a Mission: this gateway's, else one another published.
    pub(crate) fn brief_of(
        &self,
        inner: &Inner,
        operation: &str,
        mission: &str,
    ) -> Option<LaunchManifest> {
        if let Some(brief) = inner
            .missions
            .iter()
            .find_map(|((held_operation, held), brief)| {
                (held_operation.as_str() == operation && held.as_str() == mission)
                    .then(|| brief.clone())
            })
        {
            return Some(brief);
        }
        let (_, share) = self.sharing()?;
        share
            .briefs
            .peek(&brief_key(operation, mission), |doc| doc.brief.clone())
            .flatten()
    }

    // --- credentials ---

    /// Whether this gateway may write one more credential: those it wrote that have not expired
    /// are counted, and no others.
    fn room_for_credential(&self, share: &RunShare) -> bool {
        let now = unix_now();
        let mut minted = locked(&share.minted);
        minted.retain(|_, expires| *expires > now);
        minted.len() < pending_credential_capacity(&self.config)
    }

    async fn put_credential(
        &self,
        family: &'static str,
        secret: &str,
        doc: &CredentialDoc,
    ) -> Result<(), GatewayError> {
        let (_, share) = self.sharing().ok_or(GatewayError::InvalidConfiguration)?;
        let key = digest(secret);
        let text = serde_json::to_string(doc).map_err(|_| GatewayError::InvalidConfiguration)?;
        self.update_doc(family, key.clone(), move |_| {
            (FactorChange::Put(text.clone()), ())
        })
        .await?;
        locked(&share.minted).insert(key, doc.expires);
        Ok(())
    }

    /// Spends the credential: the one removal that wins gets its grant.
    async fn take_credential(
        &self,
        family: &'static str,
        secret: &str,
    ) -> Result<CredentialDoc, GatewayError> {
        self.require_run_relay().await?;
        let (_, share) = self.sharing().ok_or(GatewayError::InvalidConfiguration)?;
        let key = digest(secret);
        locked(&share.minted).remove(&key);
        let now = unix_now();
        // A guess that names nothing costs a read and no write: the removal is made only for a
        // credential that is there, and it looks again.
        let named = self
            .read_doc(family, key.clone())
            .await
            .and_then(|text| serde_json::from_str::<CredentialDoc>(&text).ok())
            .is_some_and(|doc| doc.expires > now);
        if !named {
            return Err(GatewayError::InvalidCredential);
        }
        let taken = self
            .update_doc(family, key, move |held| match held {
                Some(text) => (
                    FactorChange::Remove,
                    serde_json::from_str::<CredentialDoc>(text)
                        .ok()
                        .filter(|doc| doc.expires > now),
                ),
                None => (FactorChange::Keep, None),
            })
            .await?;
        taken.ok_or(GatewayError::InvalidCredential)
    }

    /// Writes an attach token for the grant to the Registry, so any gateway can exchange it.
    pub(crate) async fn store_attach_token_shared(
        &self,
        grant: AttachGrant,
    ) -> Result<String, GatewayError> {
        self.require_run_relay().await?;
        let (_, share) = self.sharing().ok_or(GatewayError::InvalidConfiguration)?;
        let identity = self
            .identity_of(&grant.run_id)
            .await
            .ok_or(GatewayError::NotFound)?;
        if identity.operation != grant.operation_id || identity.mission != grant.mission_id {
            return Err(GatewayError::Forbidden);
        }
        if !self.room_for_credential(share) {
            return Err(GatewayError::Conflict);
        }
        let token = Uuid::new_v4().simple().to_string();
        let doc = CredentialDoc {
            operation: grant.operation_id.to_string(),
            mission: grant.mission_id.to_string(),
            run: grant.run_id.to_string(),
            mode: mode_name(grant.mode).to_owned(),
            expires: unix_now() + self.config.attach_token_ttl().as_secs_f64(),
        };
        self.put_credential(ATTACH_FAMILY, &token, &doc).await?;
        Ok(token)
    }

    /// Spends an attach token, at whichever gateway, for a connection ticket.
    pub(crate) async fn exchange_attach_token_shared(
        &self,
        token: &str,
    ) -> Result<String, GatewayError> {
        let (_, share) = self.sharing().ok_or(GatewayError::InvalidConfiguration)?;
        if !self.room_for_credential(share) {
            return Err(GatewayError::Conflict);
        }
        let doc = self.take_credential(ATTACH_FAMILY, token).await?;
        let ticket = Uuid::new_v4().simple().to_string();
        self.put_credential(TICKET_FAMILY, &ticket, &doc).await?;
        Ok(ticket)
    }

    /// Spends a connection ticket, at whichever gateway, for the grant it carries.
    pub(crate) async fn take_ticket_shared(
        &self,
        ticket: &str,
    ) -> Result<TimedGrant, GatewayError> {
        let doc = self.take_credential(TICKET_FAMILY, ticket).await?;
        let grant = AttachGrant {
            operation_id: OperationId::new(doc.operation)
                .map_err(|_| GatewayError::InvalidCredential)?,
            mission_id: MissionId::new(doc.mission).map_err(|_| GatewayError::InvalidCredential)?,
            run_id: RunId::new(doc.run).map_err(|_| GatewayError::InvalidCredential)?,
            mode: mode_of(&doc.mode).ok_or(GatewayError::InvalidCredential)?,
        };
        let left = Duration::try_from_secs_f64((doc.expires - unix_now()).max(0.0))
            .map_err(|_| GatewayError::InvalidCredential)?;
        Ok(TimedGrant {
            grant,
            expires: Instant::now() + left,
        })
    }

    // --- the write lease ---

    /// Takes the write lease of the Run for the connection: refused while a connection of another
    /// gateway holds it, and the gateway that holds it is up. A lease of this gateway is the gateway's
    /// own to judge, from what it holds. A holder whose gateway the copy of presence does not say
    /// is up is held for the take; the Registry is then asked about that gateway, outside the take,
    /// and the take is tried again with the answer (a few times, then refused).
    async fn take_lease_shared(
        &self,
        run_id: &RunId,
        connection: &str,
        lasts: Duration,
        reservation: &mut Reservation,
    ) -> Result<(), GatewayError> {
        let relay = self
            .relay
            .clone()
            .ok_or(GatewayError::InvalidConfiguration)?;
        let name = write_lease_name(run_id.as_str());
        let connection = connection.to_owned();
        let take = tokio::task::spawn_blocking(move || {
            let holder = write_lease_holder(&relay, &name, &connection, lasts)
                .map_err(|error| unsaid(&error))?;
            let me = relay.instance();
            // The gateway whose presence the Registry was asked for, and what it said.
            let mut looked: Option<(String, bool)> = None;
            for _ in 0..LEASE_TRIES {
                // A gateway the copy of presence does not say is up: asked about after this try, so
                // the Registry is not read inside the take, which runs under its lock.
                let unknown = Mutex::new(None::<String>);
                // What is held is gone when no gateway of this Registry sealed it (text a writer of
                // the database planted, or a holder that was changed) or when it names a gateway that
                // is not up; this connection asking again is the same holder. Another connection of
                // this gateway, and one of a gateway that is up, hold it against this one.
                let gone = |held: &str| {
                    let Some(parsed) =
                        WriteHolder::parse(held).filter(|parsed| parsed.verifies(&relay, &name))
                    else {
                        tracing::warn!(
                            "the write lease {name} was held by text no gateway sealed: taken over"
                        );
                        return true;
                    };
                    if parsed.gateway == me {
                        return parsed.connection == connection;
                    }
                    if let Some((gateway, up)) = &looked
                        && gateway.as_str() == parsed.gateway
                    {
                        return !up;
                    }
                    if !relay.is_up(parsed.gateway) {
                        // Not up as far as this gateway has read, which a gateway that has just
                        // started has not read far: held for now, and asked about next.
                        *locked(&unknown) = Some(parsed.gateway.to_owned());
                    }
                    false
                };
                let taken = relay
                    .lease_acquire(&name, &holder, lasts, &gone)
                    .map_err(|error| unsaid(&error))?;
                if taken.is_some() {
                    return Ok(false);
                }
                let asked = unknown.into_inner().unwrap_or_else(PoisonError::into_inner);
                let Some(gateway) = asked else {
                    return Ok(true);
                };
                let up = relay
                    .up_in_registry(&gateway)
                    .map_err(|error| unsaid(&error))?;
                looked = Some((gateway, up));
            }
            // The holder changed under every try: it is held.
            Ok(true)
        });
        // Cleanup keeps the blocking take's handle until the Registry has answered.
        reservation.leased = true;
        let held_elsewhere = reservation.pending_take.insert(take).await;
        reservation.pending_take = None;
        let held_elsewhere = held_elsewhere.map_err(|_| GatewayError::InvalidConfiguration)??;
        if held_elsewhere {
            return Err(GatewayError::Conflict);
        }
        Ok(())
    }

    /// Gives the lease up, if the Registry still names this connection.
    async fn release_lease_shared(&self, run_id: &RunId, connection: &str) {
        let Some(relay) = self.relay.clone() else {
            return;
        };
        let name = write_lease_name(run_id.as_str());
        let connection = connection.to_owned();
        let released = tokio::task::spawn_blocking(move || {
            let Some(held) = relay.lease_current(&name)? else {
                return Ok(false);
            };
            let ours = WriteHolder::parse(&held.holder).is_some_and(|parsed| {
                parsed.connection == connection && parsed.gateway == relay.instance()
            });
            if ours {
                relay.lease_release(&name, &held.holder)
            } else {
                Ok(false)
            }
        })
        .await;
        if !matches!(released, Ok(Ok(_))) {
            tracing::warn!("a write lease of {run_id} could not be given up in the Registry");
        }
    }

    // --- attaching ---

    /// Opens a viewer on the Run for a grant: the ticket was spent, or the grant was checked, by the
    /// caller. The history comes from this gateway's copy, after the other gateways' frames
    /// of the Run were waited for. The place, and for a writer the lease, are taken before the
    /// Registry is asked anything and given back if the attach does not finish, whether it fails or
    /// is dropped.
    pub(crate) async fn open_attachment(
        &self,
        timed: TimedGrant,
        after_sequence: u64,
    ) -> Result<Attachment, GatewayError> {
        self.require_run_relay().await?;
        let run_id = timed.grant.run_id.clone();
        self.ensure_run(&run_id).await?;
        let shared = self.sharing().is_some();
        let write = timed.grant.mode == AttachMode::Write;
        let connection_id = Uuid::new_v4().simple().to_string();
        let now = Instant::now();
        let lease_expires = (now + self.config.write_lease_ttl()).min(timed.expires);
        let mut reservation = {
            let mut inner = self.inner.lock().await;
            prune_leases(&mut inner);
            let run = inner.runs.get_mut(&run_id).ok_or(GatewayError::NotFound)?;
            if run.operation_id != timed.grant.operation_id
                || run.mission_id != timed.grant.mission_id
            {
                return Err(GatewayError::Forbidden);
            }
            if run.watching >= self.config.limits.max_clients_per_run {
                return Err(GatewayError::Conflict);
            }
            if write && run.lease.as_ref().is_some_and(|lease| lease.expires > now) {
                return Err(GatewayError::Conflict);
            }
            run.watching += 1;
            if write {
                run.lease = Some(WriteLease {
                    connection_id: connection_id.clone(),
                    expires: lease_expires,
                });
            }
            if shared && !run.feeding {
                run.feeding = true;
                self.start_feeder(run_id.clone());
            }
            Reservation {
                gateway: self.clone(),
                run_id: run_id.clone(),
                connection_id: connection_id.clone(),
                leased: false,
                pending_take: None,
                armed: true,
            }
        };
        if shared && write {
            let lasts = lease_expires.saturating_duration_since(now);
            // An abandoned attachment gives back the lease after its in-flight take settles.
            if let Err(error) = self
                .take_lease_shared(&run_id, &connection_id, lasts, &mut reservation)
                .await
            {
                reservation.undo().await;
                return Err(error);
            }
        }
        if shared {
            self.catch_up(&run_id).await;
        }
        let opened = {
            let mut inner = self.inner.lock().await;
            self.open_locked(
                &mut inner,
                &timed,
                &connection_id,
                lease_expires,
                after_sequence,
            )
        };
        match opened {
            Ok(attachment) => {
                reservation.armed = false;
                Ok(attachment)
            }
            Err(error) => {
                reservation.undo().await;
                Err(error)
            }
        }
    }

    fn open_locked(
        &self,
        inner: &mut Inner,
        timed: &TimedGrant,
        connection_id: &str,
        lease_expires: Instant,
        after_sequence: u64,
    ) -> Result<Attachment, GatewayError> {
        let run_id = &timed.grant.run_id;
        let run = inner.runs.get_mut(run_id).ok_or(GatewayError::NotFound)?;
        if run.active_clients >= self.config.limits.max_clients_per_run {
            return Err(GatewayError::Conflict);
        }
        let now = Instant::now();
        // The lease was reserved for this connection before the Registry was asked.
        if timed.grant.mode == AttachMode::Write {
            if run
                .lease
                .as_ref()
                .is_none_or(|lease| lease.connection_id != connection_id)
            {
                return Err(GatewayError::Conflict);
            }
            run.lease = Some(WriteLease {
                connection_id: connection_id.to_owned(),
                expires: lease_expires,
            });
        }
        // The replay is what was told; what waits for a frame that is late is told in its turn, to
        // the subscription taken here.
        let told = run.delivered;
        let mut replay: Vec<_> = run.schemas.values().cloned().collect();
        // Ahead of the output, which was drawn for it.
        replay.extend(run.size_frames(run_id));
        let mut position = after_sequence;
        for (sequence, frame) in run
            .history
            .iter()
            .filter(|(sequence, _)| *sequence > after_sequence && *sequence <= told)
        {
            if let Some([schema, gap]) = gap_between(run_id, position, *sequence)? {
                replay.extend([schema, gap]);
            }
            replay.push(frame.clone());
            position = *sequence;
        }
        let events = run.events.subscribe();
        run.active_clients += 1;
        inner.connections.insert(
            connection_id.to_owned(),
            ActiveConnection {
                run_id: run_id.clone(),
                mode: timed.grant.mode,
                expires: timed.expires,
                input_window_started: now,
                input_window_count: 0,
                last_input_sequence: 0,
            },
        );
        let schemas: Vec<Vec<u8>> = run.schemas.values().cloned().collect();
        Ok(Attachment {
            mode: timed.grant.mode,
            replay,
            events,
            run_id: run_id.clone(),
            connection_id: connection_id.to_owned(),
            expires: timed.expires,
            position,
            schemas,
            queued: VecDeque::new(),
            lagged: false,
            _close: AttachmentClose {
                gateway: self.clone(),
                run_id: run_id.clone(),
                connection_id: connection_id.to_owned(),
                runtime: tokio::runtime::Handle::current(),
            },
        })
    }

    /// What a viewer that fell behind is told again: the frames after `after`, with the gaps, and
    /// a new subscription taken at the same moment, so it misses none and sees none twice.
    pub(crate) async fn resubscribe(
        &self,
        run_id: &RunId,
        after: u64,
        known: &[Vec<u8>],
    ) -> Option<(broadcast::Receiver<Vec<u8>>, Vec<Vec<u8>>)> {
        let mut inner = self.inner.lock().await;
        let run = inner.runs.get_mut(run_id)?;
        // What waits for an earlier frame is not told here: it is, in its turn, to the new
        // subscription.
        let told = run.delivered;
        // The schemas it missed along with the frames it lost come first.
        let mut replay: Vec<Vec<u8>> = run
            .schemas
            .values()
            .filter(|schema| !known.contains(schema))
            .cloned()
            .collect();
        // A change of size may be among what was lost.
        replay.extend(run.size_frames(run_id));
        let mut position = after;
        for (sequence, frame) in run
            .history
            .iter()
            .filter(|(sequence, _)| *sequence > after && *sequence <= told)
        {
            if let Ok(Some([schema, gap])) = gap_between(run_id, position, *sequence) {
                replay.extend([schema, gap]);
            }
            replay.push(frame.clone());
            position = *sequence;
        }
        Some((run.events.subscribe(), replay))
    }

    /// Closes a viewer's connection: its place, its lease here and the lease in the Registry.
    pub(crate) async fn close_connection(&self, run_id: &RunId, connection_id: &str) {
        let held_lease = {
            let mut inner = self.inner.lock().await;
            let Some(connection) = inner.connections.remove(connection_id) else {
                return;
            };
            if let Some(run) = inner.runs.get_mut(run_id) {
                run.active_clients = run.active_clients.saturating_sub(1);
                run.watching = run.watching.saturating_sub(1);
                if run
                    .lease
                    .as_ref()
                    .is_some_and(|lease| lease.connection_id == connection_id)
                {
                    run.lease = None;
                }
            }
            connection.mode == AttachMode::Write
        };
        if held_lease && self.sharing().is_some() {
            self.release_lease_shared(run_id, connection_id).await;
        }
    }

    // --- frames of other gateways ---

    /// Asks the gateways that ingest the Run for the frames they hold, and waits until this
    /// gateway holds them, or `catch_up` runs out.
    async fn catch_up(&self, run_id: &RunId) {
        let Some((relay, _)) = self.sharing() else {
            return;
        };
        let me = relay.instance().to_owned();
        // The document itself, not this gateway's copy of it, which may be a poll behind.
        let Some(doc) = self
            .read_doc(RUN_FAMILY, run_id.to_string())
            .await
            .and_then(|text| serde_json::from_str::<RunDoc>(&text).ok())
        else {
            return;
        };
        let others: Vec<String> = doc
            .ingest
            .into_iter()
            .filter(|instance| *instance != me && relay.is_up(instance))
            .collect();
        if others.is_empty() {
            return;
        }
        let wait = self.config.unex().relay.catch_up.0;
        let deadline = tokio::time::Instant::now() + wait;
        let asks = others.iter().map(|instance| {
            let relay = Arc::clone(relay);
            let (post, body) = (
                post_of(instance),
                MailBody::RunWanted {
                    run: run_id.to_string(),
                },
            );
            async move { relay.ask(&post, &body, wait).await }
        });
        let mut have = 0;
        for answer in futures_util::future::join_all(asks).await {
            if let Ok(MailBody::RunHave { last, .. }) = answer {
                have = have.max(last);
            }
        }
        while tokio::time::Instant::now() < deadline {
            let reached = self
                .inner
                .lock()
                .await
                .runs
                .get(run_id)
                .is_none_or(|run| run.last_sequence >= have);
            if reached {
                return;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        tracing::warn!("the frames of {run_id} held at other gateways did not all arrive in time");
    }

    /// Starts the task that brings the frames other gateways ingested into the copy of the Run, for as
    /// long as someone watches it and another gateway is up.
    fn start_feeder(&self, run_id: RunId) {
        let Ok(runtime) = tokio::runtime::Handle::try_current() else {
            return;
        };
        let gateway = self.clone();
        runtime.spawn(async move { gateway.feed(run_id).await });
    }

    async fn feed(self, run_id: RunId) {
        let Some(relay) = self.relay.clone() else {
            return;
        };
        let tick =
            (self.gap_wait() / 4).clamp(Duration::from_millis(10), Duration::from_millis(200));
        let stream = stream_of(run_id.as_str());
        let mut guard = None;
        loop {
            {
                let mut inner = self.inner.lock().await;
                let Some(run) = inner.runs.get_mut(&run_id) else {
                    return;
                };
                if run.watching == 0 {
                    run.feeding = false;
                    return;
                }
            }
            match (relay.others_up() > 0, guard.is_some()) {
                (true, false) => guard = Some(relay.watch(&stream)),
                (false, true) => guard = None,
                _ => {}
            }
            match guard.as_mut() {
                Some(watch) => {
                    tokio::select! {
                        row = watch.next() => match row {
                            Some(row) => self.apply_remote(&run_id, row.seq, row.frame).await,
                            None => return,
                        },
                        () = tokio::time::sleep(tick) => {}
                    }
                }
                None => tokio::time::sleep(tick).await,
            }
            self.learn_size(&run_id).await;
            self.release_due(&run_id).await;
        }
    }

    /// How long a frame past a gap is held for the one before it, when the Run is watched here and
    /// other gateways are up; otherwise none.
    pub(crate) fn hold_for(&self, run: &RunRecord) -> Option<Duration> {
        let relay = self.relay.as_ref()?;
        (run.watching > 0 && relay.others_up() > 0).then(|| self.gap_wait())
    }

    /// Takes the size another gateway was told, as the Registry's document has it here.
    async fn learn_size(&self, run_id: &RunId) {
        let Some((_, share)) = self.sharing() else {
            return;
        };
        let mut inner = self.inner.lock().await;
        let Some(run) = inner.runs.get_mut(run_id) else {
            return;
        };
        if let Some(size) = share.runs.peek(run_id.as_str(), |doc| doc.size).flatten() {
            run.resize(run_id, size);
        }
    }

    /// Takes the schema frames the Registry's document holds that this copy lacks, and tells the
    /// viewers of them: a frame another gateway ingested is not understood without its schema.
    async fn learn_schemas(&self, run_id: &RunId) {
        let Some((_, share)) = self.sharing() else {
            return;
        };
        let learn = |run: &mut RunRecord, schemas: &BTreeMap<String, String>| run.learn(schemas);
        {
            let mut inner = self.inner.lock().await;
            let Some(run) = inner.runs.get_mut(run_id) else {
                return;
            };
            if run.schemas.len() >= 2 {
                return;
            }
            share
                .runs
                .peek(run_id.as_str(), |doc| learn(run, &doc.schemas));
            let recent = run
                .schema_looked
                .is_some_and(|at| at.elapsed() < Duration::from_millis(100));
            if run.schemas.len() >= 2 || recent {
                return;
            }
            run.schema_looked = Some(Instant::now());
        }
        // The mirror may be a poll behind the schema's writer.
        let Some(doc) = self
            .read_doc(RUN_FAMILY, run_id.to_string())
            .await
            .and_then(|text| serde_json::from_str::<RunDoc>(&text).ok())
        else {
            return;
        };
        if let Some(run) = self.inner.lock().await.runs.get_mut(run_id) {
            learn(run, &doc.schemas);
        }
    }

    /// Puts a frame another gateway ingested among the ones held, and tells the viewers what can be told.
    async fn apply_remote(&self, run_id: &RunId, sequence: u64, frame: Vec<u8>) {
        if sequence == 0 {
            return;
        }
        self.learn_schemas(run_id).await;
        let mut inner = self.inner.lock().await;
        let Some(run) = inner.runs.get_mut(run_id) else {
            return;
        };
        if run.insert(sequence, frame, self.config.limits.scrollback_events) {
            let wait = self.hold_for(run);
            let _ = run.release(run_id, wait, Instant::now());
        }
    }

    /// Tells the viewers the frames that waited for a gap and have waited long enough.
    async fn release_due(&self, run_id: &RunId) {
        let mut inner = self.inner.lock().await;
        if let Some(run) = inner.runs.get_mut(run_id) {
            let wait = self.hold_for(run);
            let _ = run.release(run_id, wait, Instant::now());
        }
    }

    /// Starts the task that answers the other gateways' requests for what this one holds of a
    /// Run, once.
    pub(crate) fn serve_history(&self) {
        let Some((_, share)) = self.sharing() else {
            return;
        };
        if share.serving.swap(true, Ordering::SeqCst) {
            return;
        }
        let Ok(runtime) = tokio::runtime::Handle::try_current() else {
            share.serving.store(false, Ordering::SeqCst);
            return;
        };
        let gateway = self.clone();
        runtime.spawn(async move { gateway.answer_requests().await });
    }

    async fn answer_requests(self) {
        let Some(relay) = self.relay.clone() else {
            return;
        };
        let post = post_of(relay.instance());
        loop {
            match relay
                .take(&post, &[WANTED_KIND], Duration::from_secs(30))
                .await
            {
                Ok(Some(delivered)) => {
                    let reply = delivered.reply_to();
                    let MailBody::RunWanted { run } = &delivered.body else {
                        continue;
                    };
                    let (frames, last) = match RunId::new(run.clone()) {
                        Ok(run_id) => {
                            let inner = self.inner.lock().await;
                            inner.runs.get(&run_id).map_or((Vec::new(), 0), |held| {
                                (
                                    held.history.iter().cloned().collect::<Vec<_>>(),
                                    held.last_sequence,
                                )
                            })
                        }
                        Err(_) => (Vec::new(), 0),
                    };
                    relay.offer_history(&stream_of(run), frames);
                    let answer = MailBody::RunHave {
                        run: run.clone(),
                        last,
                    };
                    if let Err(error) = relay.send(&reply, &answer).await {
                        tracing::warn!(
                            "the frames of a Run were offered but not answered: {error}"
                        );
                    }
                }
                Ok(None) => {}
                Err(error) => {
                    tracing::warn!("requests for a Run's frames cannot be taken: {error}");
                    tokio::time::sleep(Duration::from_secs(1)).await;
                }
            }
        }
    }
}

/// The place and lease a viewer took on its way in: given back unless the attach finishes, also
/// when its future is dropped half way.
struct Reservation {
    gateway: Gateway,
    run_id: RunId,
    connection_id: String,
    /// Whether a Registry lease take started for this reservation.
    leased: bool,
    pending_take: Option<tokio::task::JoinHandle<Result<bool, GatewayError>>>,
    armed: bool,
}

impl Reservation {
    /// Gives back what was taken.
    async fn undo(&mut self) {
        if let Some(cleanup) = self.start_cleanup() {
            let _ = cleanup.await;
        }
    }

    fn start_cleanup(&mut self) -> Option<tokio::task::JoinHandle<()>> {
        let runtime = tokio::runtime::Handle::try_current().ok()?;
        if !std::mem::replace(&mut self.armed, false) {
            return None;
        }
        let gateway = self.gateway.clone();
        let run_id = self.run_id.clone();
        let connection_id = std::mem::take(&mut self.connection_id);
        let pending = self.pending_take.take();
        let leased = self.leased;
        Some(runtime.spawn(async move {
            if let Some(pending) = pending {
                let _ = pending.await;
            }
            if let Some(run) = gateway.inner.lock().await.runs.get_mut(&run_id) {
                run.watching = run.watching.saturating_sub(1);
                if run
                    .lease
                    .as_ref()
                    .is_some_and(|lease| lease.connection_id == connection_id)
                {
                    run.lease = None;
                }
            }
            if leased {
                gateway.release_lease_shared(&run_id, &connection_id).await;
            }
        }))
    }
}

impl Drop for Reservation {
    fn drop(&mut self) {
        let _ = self.start_cleanup();
    }
}

fn prune_leases(inner: &mut Inner) {
    let now = Instant::now();
    for run in inner.runs.values_mut() {
        if run.lease.as_ref().is_some_and(|lease| lease.expires <= now) {
            run.lease = None;
        }
    }
}

fn mode_name(mode: AttachMode) -> &'static str {
    match mode {
        AttachMode::Read => "read",
        AttachMode::Write => "write",
    }
}

fn mode_of(name: &str) -> Option<AttachMode> {
    match name {
        "read" => Some(AttachMode::Read),
        "write" => Some(AttachMode::Write),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_credential_is_kept_under_the_digest_earlier_gateways_wrote() {
        assert_eq!(
            super::digest("golden-session-token"),
            "7b04a398b6387420bedfd6bb5bf22e4e9c1956e66305a006064d6e2e0ae07141"
        );
    }
}
