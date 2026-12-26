//! Moneypenny on a Station: the assistant Runs of Universal Exports conversations.
//!
//! Universal Exports queues an [`AssistantJob`] for a Station each time a person writes to
//! Moneypenny. The desk keeps one harness per conversation, started with the roster's
//! assistant Agent (its handler, model, effort and the model credentials its environment
//! carries) in [`AssistantMode`]: no built-in tool and exactly one MCP server, Universal
//! Exports' endpoint, reached with the job's token. A running harness takes the next message
//! as it is; one idle for `[assistant.desk] idle` is closed, and the next message resumes its
//! provider
//! Run. What the harness says is reported back as [`AssistantReport`]s. A harness that
//! fails or exits is reported `failed`, with its handler's reason, and closed at once, which
//! frees its slot; so is one that writes nothing for that long while answering. A resume that
//! fails, when asked or before the resumed harness confirms its Run, goes to the
//! Station's log and the conversation starts afresh with its recap. A route that reports a
//! limit before the turn showed text or called a tool hands the same message to the next route
//! with room ([`relay`]); after either, the turn ends and the next message takes another route.
//!
//! An assistant Run is not a Mission: it has no Operation, and is never on the board. A
//! job that grants the person Cable actions in some Operations gives the harness a further
//! MCP server, this Station's Cable endpoint for the conversation
//! ([`super::cables_mcp::AssistantEndpoint`]), which holds every Cable she sends until the
//! person confirms it, and then sends it as the assistant for the person. A harness that closes
//! leaves what is held with the desk: the person's confirmation needs no harness, and the Cable
//! waits its hour whether or not one runs.
//! It works in a directory of its own, named for its conversation inside
//! one the desk made readable by the Station's user only: the same directory each time the
//! conversation's harness starts, because Claude Code finds a Run to resume only from the
//! directory it was recorded in. The directory goes when the harness closes. A job that names
//! a workspace fills it with the person's repositories and saves her work after each answer
//! ([`workspace`]); one that gives skills has them installed there from this Station's own
//! catalog, each checked against its pin ([`skills`]).
//!
//! A Station running elevated (root, or an administrator's elevated token) refuses every job
//! unless the roster's `assistant.allow_elevated` is set, which is reported each time a
//! harness starts. A Station that also runs Missions on its own host judges
//! `facts.assistant.beside_local_missions` against the effective policy (reported by `default`, refused by `attended`).

mod link;
mod pump;
mod lifecycle;
mod cables;
mod begin;
mod checks;
mod harness;
mod exports;
mod outbox;
mod relay;
mod roots;
mod skills;
#[cfg(test)]
mod test_support;
mod workspace;

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, OnceLock, RwLock};
use std::time::{Duration, Instant};

#[cfg(test)]
use crate::http::Network;
use tokio::sync::mpsc;
use tokio::task::JoinHandle;
use url::Url;

use super::accounts::{self, Holder, Site};
#[cfg(feature = "cables-mcp")]
use super::cables_mcp::{AssistantEndpoint, AssistantIdentity, CableGate, Standing};
use super::routes::{self, OnRoute};
use super::{DaemonState, credentials, medical, station_terminal, unix_now, vetting};
use crate::bounds::TimeLimit;
use crate::directorates::m::assistant::{
    AssistantDeskLimits, AssistantLimits, AssistantSettings, skill_ref,
};
use crate::directorates::m::identity::{MissionId, RunId};
use crate::directorates::m::policies::facts::{NetworkReach, StationFacts};
use crate::directorates::m::roster::{Agent, RouteRef};
use crate::directorates::medical::usage::UsageTracker;
use crate::directorates::q::terminal::TerminalBridge;
use crate::directorates::registry::contexts::ContextOwner;
use crate::directorates::section_00::agent::{
    AgentHandler, AgentResume, AgentStart, AssistantMode, RunRecordFile, RunRecordQuery,
    checked_run_id,
};
use crate::directorates::section_00::assistant::{
    ASSISTANT_MCP_PATH, ASSISTANT_MCP_TOKEN_ENV, ASSISTANT_MCP_URL_ENV, AssistantEvent,
    AssistantEventKind, AssistantJob, AssistantPageFile, AssistantReach, AssistantReport,
    AssistantRun, AssistantSharedBase, page_call_digest,
};
use crate::directorates::section_00::content::{CONTENT_PREFIX, MessageContent, MessageImage};
use crate::guatiao::library::Object;
use crate::station::publisher::Agents;
use coqui_acp_provider::{
    AgentEvent, AgentMessage, AgentSession, CANCELLED_EVENT, DENIED_EVENT, LIMIT_EVENT,
    TURN_CANCELLED,
};
use workspace::{Houses, PERSONAL, SCRATCH, Workspace, sha256_hex};

use self::begin::*;
use self::cables::*;
use self::checks::*;
pub(super) use self::exports::*;
pub(super) use self::harness::*;
use self::lifecycle::*;
pub(super) use self::link::*;
pub(super) use self::outbox::*;
use self::pump::*;
use self::roots::*;
#[cfg(test)]
use self::test_support::*;

/// How long one read of a harness's events waits, so a message never waits long for the lock.
const READ_SLICE_MS: i64 = 250;
/// The prefix of the directory that holds the assistants' working directories.
const AREA_PREFIX: &str = "ai6-assistant-";
/// How long a stopping desk waits between looks at its queue.
const STOP_CHECK: Duration = Duration::from_millis(250);

/// The `[assistant]` tables the desk works by, read afresh each time they are asked for:
/// `[assistant.limits]` and `[assistant.desk]`.
type Tables = Arc<dyn Fn() -> (AssistantLimits, AssistantDeskLimits) + Send + Sync>;

/// [`Tables`] read from the Station's roster as it is now.
fn roster_tables(state: &DaemonState) -> Tables {
    let state = state.clone();
    Arc::new(move || {
        let current = state.current();
        let settings = current.roster.assistant();
        (settings.limits().clone(), settings.desk().clone())
    })
}

/// A harness, shared by the desk (to send it messages) and its pump (to read it).
// A read lock serves the pump while it waits on the harness's output: an exclusive one, taken
// again the moment it is let go, keeps a message or a Stop waiting for as long as the harness
// is silent. Only replacing the harness takes the write lock.
type SharedRun = Arc<RwLock<Object<dyn AgentSession>>>;

/// What a running harness's pump and the desk share.
struct Flags {
    /// The harness is answering a message.
    busy: AtomicBool,
    /// The pump is reading the harness; cleared when it ends.
    alive: AtomicBool,
    /// Asks the pump to close the harness.
    stop: AtomicBool,
    /// The person stopped the answer: the harness's next `completed` is reported as
    /// `interrupted`.
    interrupting: AtomicBool,
    last_active: Mutex<Instant>,
    /// The handler that started the harness.
    handler: String,
    /// The message the turn under way answers, while only that one has reached the harness: what
    /// a limit before the turn did anything sends to another route.
    turn: Mutex<Option<AssistantJob>>,
    /// The pump is moving the turn's message to another route; a message waits for that.
    moving: AtomicBool,
}

struct Live {
    run: SharedRun,
    token_expires_at: f64,
    flags: Arc<Flags>,
    /// What the running harness started under ([`Desk::started_under`]): a later job under
    /// anything else restarts the harness rather than reach it warm with what it began with.
    started: String,
    workspace: Option<SharedWorkspace>,
    /// The conversation's Cable endpoint, while its harness runs.
    #[cfg(feature = "cables-mcp")]
    cables: Option<Arc<AssistantEndpoint>>,
}

/// The endpoints of closed harnesses whose Cables still wait for their person, by conversation.
#[cfg(feature = "cables-mcp")]
type LeftHeld = Arc<Mutex<BTreeMap<String, Arc<AssistantEndpoint>>>>;

/// Why a Station that also runs Missions on its own host refuses her jobs when the policy is
/// unavailable.
const BESIDE_MISSIONS: &str = "This Station also runs Missions on its own host, as the same OS user \
     as Moneypenny's harness: a command in one can read her tokens from her harness's environment \
     and act as the person she serves. Run her on a Station with no local Theater, one without \
     the `execution` role, or configure the effective policy for facts.assistant.beside_local_missions";

/// The Run each conversation last ran, and on which route, by conversation.
type Known = Arc<Mutex<BTreeMap<String, (String, Option<RouteRef>)>>>;

/// Frees what was issued to a harness unless it comes to run, when its pump frees it instead.
struct Issued {
    state: DaemonState,
    run: String,
    running: bool,
}

impl Drop for Issued {
    fn drop(&mut self) {
        if !self.running {
            credentials::release(&self.state, &self.run);
        }
    }
}

/// The name a conversation's harness, its claims and its leases go under.
fn run_name(conversation: &str) -> String {
    format!("assistant--{}", conversation_digest(conversation))
}

/// The assistant Runs of one Station.
pub(super) struct Desk {
    state: DaemonState,
    harness: Arc<dyn Harness>,
    outbox: Outbox,
    mcp_url: String,
    /// `[assistant.limits]` and `[assistant.desk]`, read at each job and harness start.
    tables: Tables,
    live: Arc<Mutex<BTreeMap<String, Live>>>,
    #[cfg(feature = "cables-mcp")]
    left_held: LeftHeld,
    /// Harnesses being started, not yet in `live`.
    starting: AtomicUsize,
    known: Known,
    /// Where the conversations' working directories go, made at the first start.
    areas: Mutex<Option<Root>>,
    /// Opens the safe houses of the workspaces' repositories.
    houses: Houses,
    elevated: ElevationProbe,
    /// Whether this Station also runs Missions on its own host; asked at each job, as its roster
    /// can change.
    beside_missions: Arc<dyn Fn() -> bool + Send + Sync>,
    /// The probe's answer, asked once; an error counts as elevated.
    elevation: OnceLock<bool>,
    /// Lists her tools before a harness starts; none checks nothing.
    tools: Option<Arc<dyn ToolLister>>,
    log: Logger,
    /// The conversation's standing at Universal Exports, and where pages are uploaded.
    exports: Arc<dyn Exports>,
    /// The conversations whose message is moving to another route after a limit.
    moves: Arc<relay::Moves>,
}

impl Desk {
    pub(super) fn new(
        state: DaemonState,
        harness: Arc<dyn Harness>,
        report: Reporter,
        mcp_url: String,
    ) -> Self {
        let plugins = state.plugins.clone();
        let tables = roster_tables(&state);
        let beside_missions: Arc<dyn Fn() -> bool + Send + Sync> = {
            let state = state.clone();
            Arc::new(move || runs_local_missions(&state.current()))
        };
        Self {
            state,
            harness,
            outbox: Outbox::new(report).with_tables(tables.clone()),
            mcp_url,
            tables,
            live: Arc::default(),
            starting: AtomicUsize::new(0),
            known: Arc::default(),
            areas: Mutex::default(),
            houses: Arc::new(move || {
                plugins
                    .safehouse(workspace::PROVIDER, None)
                    .map_err(|error| error.to_string())
            }),
            elevated: Arc::new(crate::station::elevation::is_elevated),
            beside_missions,
            elevation: OnceLock::new(),
            tools: None,
            log: Arc::new(|line| tracing::info!("{line}")),
            exports: Arc::new(Unreachable),
            moves: Arc::default(),
            #[cfg(feature = "cables-mcp")]
            left_held: Arc::default(),
        }
    }

    /// Works by `tables` in place of the roster's.
    #[cfg(test)]
    fn with_tables(mut self, tables: Tables) -> Self {
        self.outbox = self.outbox.clone().with_tables(tables.clone());
        self.tables = tables;
        self
    }

    /// Closes a harness idle for `idle` and runs at most `max_live`, the rest of the
    /// roster's tables kept.
    #[cfg(test)]
    fn limits(self, idle: Duration, max_live: u64) -> Self {
        let tables = self.tables.clone();
        self.with_tables(Arc::new(move || {
            let (limits, mut desk) = tables();
            desk.idle = TimeLimit::at(idle);
            desk.live = crate::bounds::Limit::at(max_live);
            (limits, desk)
        }))
    }

    /// Bounds one turn's spend at `bound` millionths of a dollar, the rest of the roster's
    /// tables kept; the default sets none.
    #[cfg(test)]
    fn cap_turn_cost(&mut self, bound: u64) {
        let tables = self.tables.clone();
        let capped: Tables = Arc::new(move || {
            let (mut limits, desk) = tables();
            limits.turn_cost_micro_usd = crate::bounds::Limit::at(bound);
            (limits, desk)
        });
        self.outbox = self.outbox.clone().with_tables(capped.clone());
        self.tables = capped;
    }

    #[cfg(test)]
    fn with_beside_missions(mut self, beside: bool) -> Self {
        self.beside_missions = Arc::new(move || beside);
        self
    }

    #[cfg(test)]
    fn with_elevation(mut self, probe: ElevationProbe, log: Logger) -> Self {
        self.elevated = probe;
        self.log = log;
        self
    }

    /// Asks Universal Exports through `exports`.
    fn with_exports(mut self, exports: Arc<dyn Exports>) -> Self {
        self.exports = exports;
        self
    }

    /// Lists her tools through `tools` before each harness start or resume; without it none is
    /// checked.
    fn with_tools(mut self, tools: Arc<dyn ToolLister>) -> Self {
        self.tools = Some(tools);
        self
    }

    /// The address her tools are served at for a harness of this Station: the `station`
    /// record's `assistant_tools_url`, else the address the Station publishes to.
    fn tools_url(&self, state: &DaemonState) -> Result<String, String> {
        let Some(base) = &state.station.assistant_tools_url else {
            return Ok(self.mcp_url.clone());
        };
        Url::parse(base)
            .and_then(|base| base.join(ASSISTANT_MCP_PATH))
            .map(String::from)
            .map_err(|error| format!("the station record's assistant_tools_url: {error}"))
    }
}

impl Drop for Desk {
    /// Removes the directory of working directories once its harnesses have removed theirs,
    /// then its lock; a harness still closing leaves both behind, for [`sweep_stale_roots`].
    fn drop(&mut self) {
        if let Ok(mut areas) = self.areas.lock()
            && let Some(root) = areas.take()
            && std::fs::remove_dir(&root.path).is_ok()
        {
            let lock = root.lock.clone();
            drop(root);
            let _ = std::fs::remove_file(lock);
        }
    }
}

/// Whether a report queued with `answered` is ordinary: one the reporter may drop for room.
fn is_ordinary(report: &AssistantReport, answered: Option<&Answered>) -> bool {
    answered.is_none() && !must_deliver(report)
}


#[cfg(test)]
mod tests {
    pub(crate) use super::test_support::*;
}
