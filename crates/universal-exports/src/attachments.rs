//! What a person's attached terminal is: the grant, the input an agent takes and the frames it reads.

use super::*;
use crate::run_share::SizeNote;

/// Whether an attachment may only charge or may send terminal input.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum AttachMode {
    /// Observe board state and terminal output.
    Read,
    /// Observe output and request terminal input through an expiring lease.
    Write,
}

/// An authorization grant scoped to one Station, Mission, Run and mode.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AttachGrant {
    /// The project that owns this work.
    pub operation_id: OperationId,
    /// The unit of work that groups Runs.
    pub mission_id: MissionId,
    /// The provider-issued resumable operation.
    pub run_id: RunId,
    /// Read or write rights granted by M.
    pub mode: AttachMode,
}

/// A queued terminal input frame sent by an attached viewer.
#[derive(Clone, PartialEq, Eq)]
pub struct AgentInput {
    /// The Operation containing the Mission.
    pub operation_id: OperationId,
    /// The unit of work that groups Runs.
    pub mission_id: MissionId,
    /// The provider-issued Agent Run receiving input.
    pub run_id: RunId,
    /// Validated guatiao channel frame, kept as bytes.
    pub frame: Vec<u8>,
}

impl fmt::Debug for AgentInput {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("AgentInput")
            .field("operation_id", &self.operation_id)
            .field("mission_id", &self.mission_id)
            .field("run_id", &self.run_id)
            .field(
                "frame",
                &format_args!("[REDACTED; {} bytes]", self.frame.len()),
            )
            .finish()
    }
}

/// A successfully consumed viewer attachment.
pub struct Attachment {
    /// Read or write access for this connection.
    pub mode: AttachMode,
    /// Schema frames and scrollback frames to send before live fanout.
    pub replay: Vec<Vec<u8>>,
    /// Live event stream. Use [`Attachment::next_frame`] to recover from lag.
    pub events: broadcast::Receiver<Vec<u8>>,
    pub(super) run_id: RunId,
    pub(super) connection_id: String,
    pub(super) expires: Instant,
    /// The highest sequence number this viewer was told.
    pub(super) position: u64,
    /// The schema frames the viewer was sent, to read its position from the frames after them.
    pub(super) schemas: Vec<Vec<u8>>,
    /// Frames to send before any more of `events`: what a viewer that fell behind is told again.
    pub(super) queued: VecDeque<Vec<u8>>,
    /// A consumed Lagged result that still needs a new subscription and replay.
    pub(super) lagged: bool,
    pub(super) _close: AttachmentClose,
}

/// Gives back the viewer's place even if the WebSocket upgrade never calls its handler.
pub(super) struct AttachmentClose {
    pub(super) gateway: Gateway,
    pub(super) run_id: RunId,
    pub(super) connection_id: String,
    pub(super) runtime: tokio::runtime::Handle,
}

impl Drop for AttachmentClose {
    fn drop(&mut self) {
        let gateway = self.gateway.clone();
        let run_id = self.run_id.clone();
        let connection_id = std::mem::take(&mut self.connection_id);
        self.runtime.spawn(async move {
            gateway.close_connection(&run_id, &connection_id).await;
        });
    }
}

impl Attachment {
    /// The next frame to send the viewer, or `None` when its Run is gone. A viewer that fell behind
    /// the bound of its queue is not dropped: it is subscribed again and told the frames after
    /// the last it was told, from the history held, with the gap if some were trimmed.
    pub async fn next_frame(&mut self, gateway: &Gateway) -> Option<Vec<u8>> {
        loop {
            if self.lagged {
                let (events, replay) = gateway
                    .resubscribe(&self.run_id, self.position, &self.schemas)
                    .await?;
                self.events = events;
                self.queued.extend(replay);
                self.lagged = false;
            }
            if let Some(frame) = self.queued.pop_front() {
                self.note(&frame);
                return Some(frame);
            }
            match self.events.recv().await {
                Ok(frame) => {
                    self.note(&frame);
                    return Some(frame);
                }
                Err(broadcast::error::RecvError::Lagged(_)) => {
                    self.lagged = true;
                }
                Err(broadcast::error::RecvError::Closed) => return None,
            }
        }
    }

    fn note(&mut self, frame: &[u8]) {
        let mut receiver = FrameReceiver::new();
        for schema in &self.schemas {
            let _ = receiver.accept(schema);
        }
        match receiver.accept(frame) {
            Ok(Some(IncomingFrame::Terminal(data))) => {
                self.position = self.position.max(data.sequence())
            }
            Ok(Some(IncomingFrame::Lifecycle(event))) => {
                self.position = self.position.max(event.sequence);
            }
            // A schema the viewer was sent.
            Ok(None) if !self.schemas.iter().any(|held| held == frame) => {
                self.schemas.push(frame.to_vec());
            }
            _ => {}
        }
    }
}

impl fmt::Debug for Attachment {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Attachment")
            .field("mode", &self.mode)
            .field("replay_frames", &self.replay.len())
            .field("run_id", &self.run_id)
            .field("connection_id", &"[REDACTED]")
            .field("expires", &self.expires)
            .finish()
    }
}

/// A bearer the gateway makes for itself to read, in this process, as a person who proved who
/// they are some other way (a page's viewer). It is never stored or sent anywhere, and it stops
/// working when dropped.
pub(crate) struct StandIn {
    pub(super) token: String,
    pub(super) digest: String,
    pub(super) stand_ins: Arc<std::sync::Mutex<HashMap<String, String>>>,
}

impl StandIn {
    pub(crate) fn token(&self) -> &str {
        &self.token
    }
}

impl Drop for StandIn {
    fn drop(&mut self) {
        self.stand_ins
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .remove(&self.digest);
    }
}

#[derive(Default)]
pub(super) struct Inner {
    pub(super) runs: HashMap<RunId, RunRecord>,
    pub(super) missions: HashMap<(OperationId, MissionId), LaunchManifest>,
    pub(super) attach_tokens: HashMap<String, TimedGrant>,
    pub(super) connection_tickets: HashMap<String, TimedGrant>,
    pub(super) connections: HashMap<String, ActiveConnection>,
}

pub(super) struct TimedGrant {
    pub(super) grant: AttachGrant,
    pub(super) expires: Instant,
}

pub(super) struct ActiveConnection {
    pub(super) run_id: RunId,
    pub(super) mode: AttachMode,
    pub(super) expires: Instant,
    pub(super) input_window_started: Instant,
    pub(super) input_window_count: u32,
    pub(super) last_input_sequence: u64,
}

pub(super) struct RunRecord {
    pub(super) operation_id: OperationId,
    pub(super) mission_id: MissionId,
    /// The Station that registered the Run, when the gateway knows which: its input goes to that
    /// Station alone.
    pub(super) station: Option<String>,
    pub(super) lifecycle_state: Option<String>,
    pub(super) lifecycle_reason: Option<String>,
    pub(super) lifecycle_sequence: u64,
    pub(super) lifecycle_at: Option<f64>,
    /// The value frames held, in sequence order: those ingested here and those other gateways did.
    pub(super) history: VecDeque<(u64, Vec<u8>)>,
    pub(super) schemas: HashMap<u64, Vec<u8>>,
    /// The size of the Run's terminal, when its Station has told it.
    pub(super) size: Option<SizeNote>,
    /// The highest sequence number held.
    pub(super) last_sequence: u64,
    /// The highest sequence number the viewers were told; frames after it wait for a missing one.
    pub(super) delivered: u64,
    /// Since when the first frame not told has waited for the one before it.
    pub(super) holding_since: Option<Instant>,
    pub(super) events: broadcast::Sender<Vec<u8>>,
    pub(super) lease: Option<WriteLease>,
    pub(super) active_clients: usize,
    /// Viewers connected or on their way to be, which keep the frames of other gateways coming.
    pub(super) watching: usize,
    /// Whether the task that brings those frames is running.
    pub(super) feeding: bool,
    /// The mirror version at which this gateway last announced its ingest.
    pub(super) announced: Option<(u64, u64)>,
    /// When the Registry's document was last read for a schema this copy lacks.
    pub(super) schema_looked: Option<Instant>,
}

/// What ingesting a frame made of a Run, for what happens after the Run's copy is let go.
#[derive(Default)]
pub(super) struct Ingested {
    pub(super) transition: Option<timeline::Transition>,
    /// Whether the frame was a value frame, which other gateways may be shown.
    pub(super) value: bool,
    pub(super) schema: Option<u64>,
    pub(super) lifecycle: bool,
}

pub(super) struct WriteLease {
    pub(super) connection_id: String,
    pub(super) expires: Instant,
}

pub(super) struct AttachGuard {
    pub(super) login: LoginLimits,
    pub(super) tries: u64,
    pub(super) counter: Arc<SignInThrottle>,
}

impl AttachGuard {
    pub(super) fn new(login: &LoginLimits, tries: u64) -> Self {
        Self {
            login: login.clone(),
            tries,
            counter: Arc::new(SignInThrottle::new(
                &attach_limits(login, tries),
                Scope::Attach,
                None,
            )),
        }
    }
}
