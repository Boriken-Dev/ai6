//! The Station's side of recovery ("extraction"): what the Headquarters does with a Mission
//! whose Station went dark, how a Station adopts a Run it is handed, and the notes and
//! checkpoints a later run's hand-off is made of.
//!
//! A Run a runner supervises on a Theater other Stations reach is adopted: another
//! Station takes its lease and re-attaches, so nothing is launched twice. Any other Run
//! ended with its Station, so it is marked lost and its brief is queued again; the next
//! run links to it, starts from its last checkpoint and is told what it was doing.
//!
//! A live Station gives up a Run the same way when its runner, or wrapped harness, stays
//! out of reach past the Operation's `lost_after_secs` and a last probe fails, or when a
//! re-attach keeps failing for that long ([`give_up`], [`reattach_failed`]).

use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use super::{
    DaemonState, credentials, ensure_leased_mission, queue_event, run_hold, runner_link, unix_now,
};
use crate::TimelineDetailKey;
use crate::directorates::m::mission::{LaunchManifest, MissionState, RunHold};
use crate::directorates::m::placement::{OperationPolicy, PlacementRequest, StationFacts};
use crate::directorates::m::recovery::{DEFAULT_LOST_AFTER_SECS, adopter, reattach_delay};
use crate::directorates::m::roster::OnLost;
use crate::directorates::m::theaters::TheaterAccess;
use crate::directorates::q::safehouse::{CheckpointSpec, SafeHouseCheckpoint};
#[cfg(feature = "cables-mcp")]
use crate::directorates::q::transport::TransportClient;
use crate::directorates::registry::brief_data::LeaseMeta;
use crate::directorates::registry::limits::RunLimits;
use crate::directorates::registry::logbook::Severity;
use crate::directorates::registry::outcome::{Ended, MissionOutcome};
use crate::directorates::registry::reports::ReportFiler;
use crate::directorates::registry::runs::{
    RunEnd, RunEndKind, RunError, RunLaunch, RunRecord, RunResult, RunStatus, RunUpdate,
};
use crate::directorates::registry::store::{Lease, LeaseRecovery, window_run};
use crate::directorates::registry::timeline::TimelineEvent;
use crate::station::reach::ReachWatch;
#[cfg(feature = "cables-mcp")]
use crate::station::runner::client::RunnerLink;
use crate::{MissionId, RunId};
use coqui_acp_provider::{AgentEvent, AgentSession, COMPLETED_EVENT, TEXT_EVENT};

/// How long a lease this Station gives up is renewed for: it lapses at once, so the
/// Registry treats the Run or brief like one whose Station stopped renewing it.
const LAPSE: Duration = Duration::from_nanos(1);

/// How far past now a lease this Station gave up may expire and still be the lapsed one it made;
/// beyond it, another Station's or a concurrent renewal moved it on.
const MOVED_ON: f64 = 1.0;

/// What the Headquarters does with an expired brief lease of another Station.
pub(super) enum Extraction {
    /// Nothing ran for the brief, or its last Run already ended: queue it again.
    Requeue,
    /// The lease went to a Station that re-attaches to the Run.
    HandedOver,
    /// The Run's own lease is still live; decide once it lapses too.
    Wait,
    /// The Run was lost; queue the brief again for a new run, or file it as failed
    /// when the Operation says so.
    Lost {
        /// The Operation's response.
        on_lost: OnLost,
    },
}

impl Extraction {
    /// The run limit to recover the brief lease with, `intake_runs` when it is queued
    /// again, or `None` to leave it alone.
    pub(super) fn max_runs(&self, intake_runs: u32) -> Option<u32> {
        match self {
            Self::Requeue
            | Self::Lost {
                on_lost: OnLost::Retry,
            } => Some(intake_runs),
            // Recovering at a limit of zero files the brief as lost.
            Self::Lost { .. } => Some(0),
            Self::HandedOver | Self::Wait => None,
        }
    }
}

/// Whether the run ended and its Mission waits for a person: it is being verified or held.
fn waits_for_verdict(record: &RunRecord) -> bool {
    record.result.as_ref().is_some_and(|result| {
        matches!(
            result.state.known(),
            Some(MissionState::Verifying | MissionState::Held)
        )
    })
}

/// Decides what happens to the Mission behind an expired brief lease whose Station stopped
/// renewing it: hand it to a Station that adopts its Run, or mark the Run lost.
pub(super) fn extract(state: &DaemonState, lease: &Lease) -> Extraction {
    let Some(mission_id) = lease.meta().mission_id.as_deref() else {
        return Extraction::Requeue;
    };
    let record = match window_run(state.intake.as_ref(), lease.key(), mission_id) {
        // A Mission waiting on a person has no harness to lose, so its Station going dark spends
        // no run; the verdict settles it once the Station is back.
        Ok(Some(record)) if waits_for_verdict(&record) => return Extraction::Wait,
        Ok(Some(record)) if !record.status.is_closed() => record,
        // A live Station that gave its Run up lets the brief lease lapse as well.
        Ok(Some(record)) if record.status == RunStatus::Lost => {
            return Extraction::Lost {
                on_lost: operation_on_lost(state, lease),
            };
        }
        Ok(Some(_)) => return Extraction::Requeue,
        Ok(None) => {
            lose_earlier_window(state, mission_id);
            return Extraction::Requeue;
        }
        Err(error) => {
            tracing::warn!(%error, "Mission {mission_id:?} not recovered yet");
            return Extraction::Wait;
        }
    };
    if record.leased_at(unix_now()) {
        return Extraction::Wait;
    }
    let why = match adoption_choice(state, lease, &record) {
        Ok(station) => {
            // Names the Run record's ID: the Run the adopting Station takes over.
            let meta = LeaseMeta {
                adopt: Some(record.id.to_string()),
                ..LeaseMeta::default()
            };
            match state
                .intake
                .hand_over(lease, &station, state.mission_lease(), meta)
            {
                Ok(Some(_)) => tracing::info!(
                    "Station {:?} went dark; Station {station:?} adopts Mission \
                     {mission_id:?} and re-attaches to its Run",
                    record.station
                ),
                Ok(None) => {}
                Err(error) => tracing::warn!(%error, "Mission {mission_id:?} not handed over"),
            }
            return Extraction::HandedOver;
        }
        Err(why) => why,
    };
    let reason = format!(
        "Station {:?} went dark{}; {why}",
        record.station,
        record
            .theater
            .as_deref()
            .map(|theater| format!(" with Theater {theater:?}"))
            .unwrap_or_default()
    );
    match state.intake.lose_run(&record.id, &reason) {
        Ok(_) => tracing::info!("Mission {mission_id:?} lost its Run: {reason}"),
        Err(RunError::Ended) => {}
        Err(RunError::HeldBy(_)) => return Extraction::Wait,
        Err(error) => {
            tracing::warn!(%error, "Mission {mission_id:?} not recovered yet");
            return Extraction::Wait;
        }
    }
    Extraction::Lost {
        on_lost: operation_on_lost(state, lease),
    }
}

/// Marks the last window's Run lost when nothing holds it any more, though its Mission's claim is
/// for a later window: the claim's Station died before that window had a Run.
fn lose_earlier_window(state: &DaemonState, mission_id: &str) {
    let Ok(Some(record)) = state.intake.latest_run(mission_id) else {
        return;
    };
    if record.status.is_closed() || record.leased_at(unix_now()) {
        return;
    }
    match state
        .intake
        .lose_run(&record.id, "a later window took its place")
    {
        Ok(_) | Err(RunError::Ended | RunError::HeldBy(_)) => {}
        Err(error) => tracing::warn!("Run {:?} not marked lost: {error}", record.id),
    }
}

/// Whether a Station other than the holder of the lapsed `lease` could go on with its Mission now:
/// adopt its Run, or take it as the new run its Operation and the run limit still allow. Nothing is
/// placed or counted.
pub(super) fn another_could_take(state: &DaemonState, lease: &Lease) -> bool {
    let run = lease.meta().mission_id.as_deref().and_then(|mission_id| {
        window_run(state.intake.as_ref(), lease.key(), mission_id)
            .ok()
            .flatten()
    });
    if let Some(record) = run.filter(|record| !record.status.is_closed())
        && adoption_choice(state, lease, &record).is_ok_and(|station| station != lease.station())
    {
        return true;
    }
    if operation_on_lost(state, lease) != OnLost::Retry
        || lease.number() >= state.station.limits().scheduler.intake_runs
    {
        return false;
    }
    matches!(state.intake.read_claimed(lease.key()), Ok(Some(brief))
        if super::placeable_beside(state, &brief, lease.station()))
}

/// The `on_lost` of the Operation a brief lease names.
fn operation_on_lost(state: &DaemonState, lease: &Lease) -> OnLost {
    lease
        .meta()
        .operation
        .as_deref()
        .and_then(|operation| state.roster.operation(operation).ok())
        .map_or(OnLost::default(), |operation| operation.on_lost)
}

/// The charge for a Run of `operation_id`, with that Operation's `lost_after_secs`.
pub(super) fn reach_watch(state: &DaemonState, operation_id: Option<&str>) -> ReachWatch {
    let secs = operation_id
        .and_then(|id| state.roster.operation(id).ok())
        .map_or(DEFAULT_LOST_AFTER_SECS, |operation| {
            operation.lost_after_secs
        });
    ReachWatch::new(Duration::from_secs(secs))
}

/// Why a trial in flight at a restart is not resumed.
pub(super) const TRIAL_RESTARTED: &str = "the Station restarted during a trial";

/// Gives up a trial that was running when the Station stopped: its Run on a runner is closed,
/// its container destroyed, and the Mission fails with no grade. A trial's meter and workspace
/// live in the Station that ran it, so it is never resumed.
pub(super) fn give_up_trial(state: &DaemonState, mission_id: &str) {
    let held = state
        .missions
        .lock()
        .ok()
        .and_then(|missions| missions.operation(mission_id))
        .and_then(|manifest| Some((manifest.theater_id.clone()?, manifest.runner.clone()?)));
    if let Some((theater, key)) = held
        && let Ok(Some(link)) = runner_link(state, &theater)
        && let Err(error) = link.close_run(&key)
    {
        tracing::warn!(%error, "the runner Run of trial {mission_id:?} was not closed");
    }
    super::ephemeral::destroy_for_mission(state, mission_id, TRIAL_RESTARTED);
    give_up_with(
        state,
        mission_id,
        None,
        TRIAL_RESTARTED,
        RunEnd::new(RunEndKind::Stopped),
    );
}

/// Gives up a Run this Station holds whose harness is gone or stayed out of reach.
///
/// The Station stops acting on it and lets its leases lapse: the Run is marked lost with
/// `reason`, and the Mission's brief goes back to the Registry, which queues it again as a new
/// run or files it under the Operation's `on_lost`, as for a Run lost with its
/// Station. A Mission that came from no brief has nothing to queue again and fails. `run`
/// is the harness the caller reads, when it reads one; another one is left alone.
pub(super) fn give_up(
    state: &DaemonState,
    mission_id: &str,
    run: Option<&Arc<Mutex<guatiao::library::Object<dyn AgentSession>>>>,
    reason: &str,
) {
    let end = RunEnd::from_reason(reason, RunEndKind::Unknown);
    give_up_with(state, mission_id, run, reason, end);
}

/// [`give_up`] with what was seen of how the harness ended, kept on the Run record and in the
/// Mission's timeline beside `reason`.
pub(super) fn give_up_with(
    state: &DaemonState,
    mission_id: &str,
    run: Option<&Arc<Mutex<guatiao::library::Object<dyn AgentSession>>>>,
    reason: &str,
    end: RunEnd,
) {
    let operation = state.runs.lock().ok().and_then(|mut runs| {
        let current = runs
            .get(mission_id)
            .is_some_and(|operation| run.is_none_or(|run| Arc::ptr_eq(&operation.run, run)));
        if current {
            runs.remove(mission_id)
        } else {
            None
        }
    });
    if run.is_some() && operation.is_none() {
        return;
    }
    tracing::info!("Mission {mission_id:?} lost its Run: {reason} ({end})");
    let last_activity = operation
        .as_ref()
        .and_then(|operation| operation.watchdog.quiet_for())
        .map(|quiet| state.clock.now() as f64 - quiet.as_secs_f64());
    if let Some(operation) = &operation {
        operation.gate.close();
        // A runner that comes back keeps nothing for this Station; the next run ends it.
        if let Some(runner) = &operation.runner {
            runner
                .detached
                .store(true, std::sync::atomic::Ordering::Release);
        }
        if let Ok(run) = operation.run.lock() {
            let _ = run.close();
        }
    }
    credentials::release(state, mission_id);

    // The hold goes first, so nothing renews the Run lease this Station lets lapse.
    let hold = state.missions.lock().ok().and_then(|mut missions| {
        let mut manifest = missions.operation(mission_id)?;
        let hold = manifest.run.take();
        manifest.runner = None;
        let _ = missions.set_operation(mission_id, manifest);
        hold
    });
    if let Some(hold) = &hold {
        if lose_held(state, hold, reason, &end, last_activity) {
            note_cause(
                state,
                mission_id,
                "lost",
                Some(&hold.id),
                [
                    (TimelineDetailKey::Reason, reason.to_owned()),
                    (TimelineDetailKey::Kind, end.to_string()),
                ]
                .into_iter()
                .chain(
                    last_activity.map(|at| (TimelineDetailKey::LastActivityAt, format!("{at:.0}"))),
                ),
            );
        } else {
            // Another Station holds the Run, or the Registry would not close it: it is not
            // lost on record, and the timeline says so instead.
            note_cause(
                state,
                mission_id,
                "fenced",
                Some(&hold.id),
                [(
                    TimelineDetailKey::Reason,
                    format!(
                        "this Station gave the Run up ({reason}), but the Registry did not mark \
                         it lost: it held fence {}",
                        hold.fence
                    ),
                )],
            );
        }
    }
    let to = hand_back(state, mission_id);
    if to == MissionState::Failed {
        // A Mission with no brief to queue again fails here, so its Runs say so.
        let run = hold.as_ref().map(|hold| hold.id.as_str());
        super::standing::fail_runs(state, mission_id, run, Some(reason.to_owned()));
    }
    if let Some(hold) = &hold {
        super::agents::count_lost(state, mission_id, hold.number);
    }
    // The loss is counted and its reason queued before the Mission ends, so whoever sees it
    // ended also sees why.
    queue_event(
        state,
        mission_id,
        AgentEvent {
            kind: "lost".to_owned(),
            text: Some(reason.to_owned()),
            data: None,
            limit: None,
            report: None,
            tools: Vec::new(),
        },
    );
    if let Ok(mut missions) = state.missions.lock()
        && let Err(error) = missions.transition(mission_id, to)
    {
        tracing::error!(?error, "Mission {mission_id:?} could not be marked {to:?}");
    }
    #[cfg(feature = "publisher")]
    if let Some(telemetry) = operation.and_then(|operation| operation.telemetry)
        && let Some(name) = super::lifecycle_name(to)
    {
        telemetry.publish_lifecycle_for(name, None);
    }
    state.event_ready.notify_waiters();
}

/// `text` as a timeline detail: control characters dropped, cut to `max` bytes on a character
/// boundary, and never empty, since the timeline refuses a value that is any of those.
pub(super) fn timeline_text(text: &str, max: usize) -> String {
    let mut clean = String::new();
    for character in text.chars().filter(|character| !character.is_control()) {
        if clean.len() + character.len_utf8() > max {
            break;
        }
        clean.push(character);
    }
    if clean.trim().is_empty() {
        "-".to_owned()
    } else {
        clean
    }
}

/// Writes what ended or stopped a Mission's Run to its Operation's timeline, with the Run
/// and the details that name the cause. A Mission with no Operation has no timeline; the
/// cause is only logged. Each value is cut to what the timeline takes, so the event is
/// written whatever the cause says.
pub(super) fn note_cause(
    state: &DaemonState,
    mission_id: &str,
    action: &str,
    run: Option<&str>,
    details: impl IntoIterator<Item = (TimelineDetailKey, String)>,
) {
    let Some(operation) = state
        .missions
        .lock()
        .ok()
        .and_then(|missions| missions.get(mission_id)?.operation_id.clone())
    else {
        return;
    };
    let max = state.intake.limits().timeline.text_bytes.or_max();
    let mut event = TimelineEvent::new("run", action, operation, state.clock.now() as f64)
        .station(state.station_id.clone())
        .mission(mission_id);
    if let Some(run) = run {
        event = event.run(run);
    }
    for (key, value) in details {
        event = event.detail(key, timeline_text(&value, max));
    }
    if let Err(error) = state.intake.record_event(&event) {
        tracing::warn!(%error, "timeline event of Mission {mission_id:?} was not written");
    }
}

/// How the harness of a re-attached Run reaches its gate.
#[cfg(feature = "cables-mcp")]
#[derive(Clone)]
pub(super) enum GatePath {
    /// The Station's own endpoint, which a harness in this process reaches directly.
    Local { url: String, token: String },
    /// A runner's relay: the runner sends the check through it to the Station attached to the
    /// Run.
    Runner { link: Arc<RunnerLink>, key: String },
    /// The reverse forward on the Theater of a wrapped harness, and the endpoint behind it.
    Wrapped {
        url: String,
        token: String,
        theater: Arc<TransportClient>,
        port: u16,
        /// What opens the forward again on `port` when the probe finds it closed.
        reopen: ForwardReopen,
    },
    /// No way there is open; the reason.
    Down(String),
}

/// The Cable endpoint a wrapped harness's forward carries, and the slot that holds the forward.
#[cfg(feature = "cables-mcp")]
#[derive(Clone)]
pub(super) struct ForwardReopen {
    pub(super) target: String,
    pub(super) forward: Arc<Mutex<Option<crate::directorates::q::transport::Forward>>>,
}

/// What a re-attached Run's gate is checked by and how far the check may go.
#[cfg(feature = "cables-mcp")]
pub(super) struct GateCheck {
    /// How the harness reaches the gate; `None` for a Run with no Cable endpoint.
    pub(super) path: Option<GatePath>,
    /// Tries at the round trip; `0` skips it.
    pub(super) tries: u32,
    /// Wait between tries.
    pub(super) wait: Duration,
    /// How long one round trip may take (`[green_ink] gate_timeout`).
    pub(super) timeout: Duration,
    /// How long the whole check may take, below `[scheduler] control_timeout`.
    pub(super) budget: Duration,
}

#[cfg(feature = "cables-mcp")]
impl GateCheck {
    /// The check of `path`, held to the Station's limits.
    pub(super) fn new(state: &DaemonState, path: Option<GatePath>) -> Self {
        let limits = state.station.limits();
        Self {
            path,
            tries: limits.recovery.gate_check_tries,
            wait: limits.recovery.first_reattach_delay.0,
            timeout: limits.green_ink.gate_timeout.0,
            budget: limits
                .scheduler
                .control_timeout
                .get()
                .map_or(Duration::MAX, |limit| limit / 4 * 3),
        }
    }
}

/// Why a round trip over a gate path did not answer.
#[cfg(feature = "cables-mcp")]
enum Probe {
    /// The gate, or the way to it, is down: the reason.
    Down(String),
    /// The endpoint answers but the forward the harness reaches it through does not.
    Forward(String),
    /// Nothing on the Theater can make the probe (no `curl` or `nc` to reach the forwarded
    /// port): the gate was not tested, so it is not known to be down.
    Unprobeable(String),
}

#[cfg(feature = "cables-mcp")]
impl From<String> for Probe {
    fn from(why: String) -> Self {
        Self::Down(why)
    }
}

/// One round trip over `path`: the gate answered, or why it did not.
#[cfg(feature = "cables-mcp")]
fn gate_answers(path: &GatePath, timeout: Duration) -> Result<(), Probe> {
    use crate::directorates::q::transport::{RunSpec, describe};
    use crate::directorates::section_00::gate::GateClient;
    use guatiao::Bytes;

    match path {
        GatePath::Local { url, token } => Ok(GateClient::for_endpoint(url, token, timeout)
            .check(&[])
            .map(drop)?),
        GatePath::Runner { link, key } => Ok(link.probe_cable(key, timeout)?),
        GatePath::Down(why) => Err(Probe::Down(why.clone())),
        GatePath::Wrapped {
            url,
            token,
            theater,
            port,
            ..
        } => {
            // The endpoint's desks, then the forward the harness reaches them through.
            GateClient::for_endpoint(url, token, timeout)
                .check(&[])
                .map(drop)?;
            let output = theater
                .run(&RunSpec {
                    argv: vec!["sh".to_owned(), "-s".to_owned()],
                    // On standard input, so the bearer is not in the Theater's process list.
                    stdin: Some(Bytes(forward_probe(*port, token, timeout).into_bytes())),
                    timeout_ms: u64::try_from(timeout.as_millis()).unwrap_or(u64::MAX),
                    ..RunSpec::default()
                })
                .map_err(|error| Probe::Forward(describe(&error)))?;
            read_probe(
                output.code,
                &String::from_utf8_lossy(&output.stdout.0),
                *port,
            )
            .map_err(|probe| match probe {
                Probe::Down(why) => Probe::Forward(why),
                other => other,
            })
        }
    }
}

/// What a Theater's probe script said: the endpoint answered, the way to it is down, or the
/// Theater could not make the request.
#[cfg(feature = "cables-mcp")]
fn read_probe(code: Option<i64>, said: &str, port: u16) -> Result<(), Probe> {
    let first = said.lines().next().unwrap_or_default();
    if first.starts_with(NO_PROBE) {
        Err(Probe::Unprobeable(
            "neither `curl` nor `nc` is on the Theater".to_owned(),
        ))
    } else if code == Some(0)
        && (first.starts_with("HTTP 200") || first.starts_with("HTTP/1.1 200"))
    {
        Ok(())
    } else {
        Err(Probe::Down(format!(
            "the forwarded port {port} on the Theater did not reach the Cable endpoint \
             (exit {code:?}, answer {first:?})"
        )))
    }
}

/// What a Theater's probe script prints when it has no way to make the request.
#[cfg(feature = "cables-mcp")]
const NO_PROBE: &str = "NOPROBE";

/// A POSIX `sh` script that posts an MCP `initialize` to the Cable endpoint through the
/// forwarded `port` on a Theater, with `curl` or else `nc`, and prints the first line of the
/// answer; `NOPROBE` when it has neither. The bearer reaches `curl` through a private file, not
/// its arguments.
#[cfg(feature = "cables-mcp")]
fn forward_probe(port: u16, token: &str, timeout: Duration) -> String {
    const BODY: &str = r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-06-18","capabilities":{},"clientInfo":{"name":"ai6","version":"0"}}}"#;
    r#"body='@BODY@'
if command -v curl >/dev/null 2>&1; then
  t=$(mktemp) || exit 5
  chmod 600 "$t"
  trap 'rm -f "$t"' EXIT
  printf 'header = "Authorization: Bearer %s"\n' '@TOKEN@' > "$t"
  code=$(curl -s -o /dev/null -m @SECS@ -w '%{http_code}' -K "$t" -H 'Content-Type: application/json' -H 'Accept: application/json, text/event-stream' --data "$body" http://127.0.0.1:@PORT@/mcp)
  echo "HTTP $code"
elif command -v nc >/dev/null 2>&1; then
  printf 'POST /mcp HTTP/1.1\r\nHost: 127.0.0.1\r\nAuthorization: Bearer %s\r\nContent-Type: application/json\r\nAccept: application/json, text/event-stream\r\nContent-Length: %s\r\nConnection: close\r\n\r\n%s' '@TOKEN@' "${#body}" "$body" | nc 127.0.0.1 @PORT@ | head -n 1
else
  echo NOPROBE
fi
"#
    .replace("@BODY@", BODY)
    .replace("@TOKEN@", token)
    .replace("@PORT@", &port.to_string())
    .replace("@SECS@", &timeout.as_secs().max(1).to_string())
}

/// Checks, before a re-attached Run goes on, that its gate (`check_approval`, which carries
/// green ink and approvals) answers for it by the way its harness reaches it: one round trip
/// with no steps. The outcome is on the Mission's timeline. An `Err` says why the channel is
/// not there, and the caller refuses to continue the Run; the gate fails closed meanwhile.
/// Blocks.
///
/// A Run with no Cable endpoint has no gate channel to check. `tries == 0` skips the check, which the timeline
/// reports. A Theater that cannot make the probe (`gate-unprobeable`)
/// is refused like a gate that is down, since the gate was not seen to answer: the operator
/// relaxes it with `gate_check_tries = 0`, which is reported. The tries stop once the budget
/// would be passed; a wrapped Run's attempt makes two round trips and is counted as two.
#[cfg(feature = "cables-mcp")]
pub(super) fn check_gate_after_reattach(
    state: &DaemonState,
    mission_id: &str,
    run: Option<&str>,
    check: GateCheck,
) -> Result<(), String> {
    let Some(path) = &check.path else {
        return Ok(());
    };
    if check.tries == 0 {
        tracing::warn!("Mission {mission_id:?}: the gate check after re-attach is switched off");
        note_cause(
            state,
            mission_id,
            "gate-check-skipped",
            run,
            [(
                TimelineDetailKey::Reason,
                "the gate channel was not checked after re-attach: gate_check_tries is 0"
                    .to_owned(),
            )],
        );
        return Ok(());
    }
    let round_trips: u32 = if matches!(path, GatePath::Wrapped { .. }) {
        2
    } else {
        1
    };
    let started = Instant::now();
    let mut why = String::new();
    let mut reopened = false;
    for attempt in 1..=check.tries {
        let mut probed = gate_answers(path, check.timeout);
        // A forward found closed is opened once more, on the port the harness already holds.
        if let (
            Err(Probe::Forward(closed)),
            GatePath::Wrapped {
                port,
                reopen,
                theater,
                ..
            },
            false,
        ) = (&probed, path, reopened)
        {
            reopened = true;
            let closed = closed.clone();
            probed = match super::reopen_forward_on(theater, reopen, *port) {
                Ok(()) => match gate_answers(path, check.timeout) {
                    Ok(()) => {
                        note_cause(
                            state,
                            mission_id,
                            "gate-renewed",
                            run,
                            [(
                                TimelineDetailKey::Reason,
                                format!(
                                    "the Cable forward was closed ({closed}) and was opened \
                                     again on port {port}"
                                ),
                            )],
                        );
                        Ok(())
                    }
                    Err(Probe::Forward(why) | Probe::Down(why)) => Err(Probe::Down(format!(
                        "{closed}; opened again on port {port}, it still did not answer: {why}"
                    ))),
                    other => other,
                },
                Err(error) => Err(Probe::Down(format!(
                    "{closed}; it could not be opened again on port {port}: {error}"
                ))),
            };
        }
        match probed {
            Ok(()) => {
                note_cause(
                    state,
                    mission_id,
                    "gate-checked",
                    run,
                    [(
                        TimelineDetailKey::Reason,
                        "the gate channel answered after re-attach".to_owned(),
                    )],
                );
                return Ok(());
            }
            Err(Probe::Unprobeable(reason)) => {
                let cause = format!(
                    "the gate channel cannot be probed from this Theater ({reason}); \
                     `[recovery] gate_check_tries = 0` goes on without the check"
                );
                tracing::warn!("Mission {mission_id:?}: {cause}");
                note_cause(
                    state,
                    mission_id,
                    "gate-unprobeable",
                    run,
                    [(TimelineDetailKey::Reason, cause.clone())],
                );
                return Err(cause);
            }
            Err(Probe::Down(error) | Probe::Forward(error)) => why = error,
        }
        let next = started
            .elapsed()
            .saturating_add(check.wait)
            .saturating_add(check.timeout.saturating_mul(round_trips));
        if attempt == check.tries || next > check.budget {
            break;
        }
        std::thread::sleep(check.wait);
    }
    let cause = format!("the gate channel is unavailable after re-attach: {why}");
    tracing::warn!("Mission {mission_id:?}: {cause}");
    note_cause(
        state,
        mission_id,
        "gate-unavailable",
        run,
        [(TimelineDetailKey::Reason, cause.clone())],
    );
    Err(cause)
}

/// Gives a Run up after its gate check refused it, unless it has finished meanwhile: the check
/// runs while the pump reads the Run, so the Run's last event may have been read, its Mission
/// ended and its harness closed by the time the refusal comes. An ended Mission is left as it
/// ended. Whether the Run was given up.
#[cfg(feature = "cables-mcp")]
pub(super) fn give_up_after_gate_check(
    state: &DaemonState,
    mission_id: &str,
    run: &Arc<Mutex<guatiao::library::Object<dyn AgentSession>>>,
    cause: &str,
) -> bool {
    let ended = state
        .missions
        .lock()
        .ok()
        .and_then(|missions| {
            missions
                .get(mission_id)
                .map(|mission| super::is_terminal_state(mission.state))
        })
        .unwrap_or(true);
    let live = state.runs.lock().ok().is_some_and(|runs| {
        runs.get(mission_id)
            .is_some_and(|operation| Arc::ptr_eq(&operation.run, run))
    });
    if ended || !live {
        return false;
    }
    give_up_with(
        state,
        mission_id,
        Some(run),
        cause,
        RunEnd::new(RunEndKind::Stopped),
    );
    true
}

/// Lets the Run lease `hold` names lapse and marks the Run lost. Whether the Run was marked
/// lost: it is not when it ended or another Station holds it now, which are not this Station's
/// to lose.
fn lose_held(
    state: &DaemonState,
    hold: &RunHold,
    reason: &str,
    end: &RunEnd,
    last_activity: Option<f64>,
) -> bool {
    let station = state.station_id.as_str();
    // Written while the lease is still live, so it is on the record `lose_run` closes.
    if let Err(error) = state.intake.update_run(
        &hold.id,
        station,
        hold.fence,
        RunUpdate::default().ended(end.clone(), last_activity),
    ) {
        tracing::warn!("Run {:?} end not recorded: {error}", hold.id);
    }
    for _ in 0..state.station.limits().recovery.give_up_tries {
        match state.intake.renew_run(&hold.id, station, hold.fence, LAPSE) {
            Ok(_) => {}
            Err(
                RunError::Ended
                | RunError::Stale
                | RunError::HeldBy(_)
                | RunError::BriefMoved { .. },
            ) => return false,
            Err(error) => {
                tracing::warn!("Run {:?} not marked lost: {error}", hold.id);
                return false;
            }
        }
        match state.intake.lose_run(&hold.id, reason) {
            Ok(_) => return true,
            Err(RunError::Ended) => return false,
            // Within the clock tick it lapsed in, the lease reads as live.
            Err(RunError::HeldBy(holder)) if holder == station => {
                std::thread::sleep(Duration::from_millis(5));
            }
            Err(error) => {
                tracing::warn!("Run {:?} not marked lost: {error}", hold.id);
                return false;
            }
        }
    }
    tracing::info!("Run {:?} not marked lost yet", hold.id);
    false
}

/// Lets this Station's brief lease on the Mission lapse and recovers it under the
/// Operation's `on_lost`. Answers the state the Mission ends in here: `Abandoned` when its
/// brief is queued again, `Failed` when it is filed or there was no brief.
fn hand_back(state: &DaemonState, mission_id: &str) -> MissionState {
    let station = state.station_id.as_str();
    let ours = || {
        state.intake.leases().ok().and_then(|leases| {
            leases.into_iter().find(|lease| {
                lease.station() == station && lease.meta().mission_id.as_deref() == Some(mission_id)
            })
        })
    };
    let Some(first) = ours() else {
        return MissionState::Failed;
    };
    // A trial is given up, never queued again: repeating it would spend the budget twice.
    let trial = state
        .missions
        .lock()
        .ok()
        .and_then(|missions| {
            missions
                .get(mission_id)
                .map(|mission| mission.trial.is_some())
        })
        .unwrap_or(false);
    let on_lost = if trial {
        OnLost::Fail
    } else {
        operation_on_lost(state, &first)
    };
    let handed = match on_lost {
        OnLost::Retry => MissionState::Abandoned,
        OnLost::Fail => MissionState::Failed,
    };
    let limits = state.station.limits();
    let max_runs = Extraction::Lost { on_lost }
        .max_runs(limits.scheduler.intake_runs)
        .unwrap_or(limits.scheduler.intake_runs);
    for _ in 0..limits.recovery.give_up_tries {
        let Some(lease) = ours() else {
            // Another Headquarters recovered it once it lapsed.
            return handed;
        };
        // The lease is made to lapse once. A Registry whose clock counts milliseconds (SQLite)
        // has not yet moved past a lease that lapsed a microsecond ago, so renewing it again at
        // every try would keep it from ever lapsing: only a renewal that moved it on (a concurrent
        // one) is made to lapse again.
        if lease.expires() > unix_now() + MOVED_ON
            && let Err(error) = state.intake.renew(lease.key(), station, LAPSE)
        {
            tracing::warn!(%error, "Mission {mission_id:?} brief not handed back yet");
        }
        // Read back: recovering compares the lease as stored.
        if let Ok(Some(lapsed)) = state.intake.lease(lease.key())
            && lapsed.station() == station
        {
            match state.intake.recover(&lapsed, max_runs, station) {
                Ok(Some(LeaseRecovery::Requeued)) => return MissionState::Abandoned,
                Ok(Some(_)) => {
                    super::standing::recovered_failed(state, lapsed.key());
                    return MissionState::Failed;
                }
                Ok(None) => {}
                Err(error) => {
                    tracing::warn!(%error, "Mission {mission_id:?} brief not handed back yet")
                }
            }
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    tracing::info!(
        "Mission {mission_id:?} brief not handed back; Headquarters recovers it once its \
         lease lapses"
    );
    handed
}

/// Whether a lost run at a Mission this Station had left behind is what a new brief lease
/// asks it to run: the Mission ended here, holds no Run, and its latest Run is lost. One
/// AI6 failed itself ended for a reason trying again will not change.
pub(super) fn retries_lost_run(state: &DaemonState, mission_id: &str) -> bool {
    let failed_here = state.missions.lock().ok().is_some_and(|missions| {
        missions
            .get(mission_id)
            .is_some_and(|mission| mission.failure.is_some())
    });
    !failed_here
        && run_hold(state, mission_id).is_none()
        && state
            .intake
            .latest_run(mission_id)
            .ok()
            .flatten()
            .is_some_and(|record| record.status == RunStatus::Lost)
}

/// Re-attach tries that failed in a row, and since when, by Station and Mission.
static REATTACHING: Mutex<BTreeMap<(String, String), (u32, Instant)>> = Mutex::new(BTreeMap::new());

/// A try at re-attaching to (or resuming) a Mission's Run after a restart or adoption
/// failed. Answers when to try again; once the tries have failed for the Operation's
/// `lost_after_secs`, the Run's runner or Theater is probed once more, and if that fails
/// too the Run is given up as lost and `None` is answered.
pub(super) fn reattach_failed(state: &DaemonState, mission_id: &str) -> Option<Instant> {
    let key = (state.station_id.clone(), mission_id.to_owned());
    let now = Instant::now();
    let (failures, since) = {
        let mut tries = REATTACHING.lock().unwrap_or_else(|e| e.into_inner());
        let entry = tries.entry(key.clone()).or_insert((0, now));
        entry.0 += 1;
        *entry
    };
    let operation_id = state
        .missions
        .lock()
        .ok()
        .and_then(|missions| missions.get(mission_id)?.operation_id.clone());
    let grace = reach_watch(state, operation_id.as_deref()).grace();
    if now.duration_since(since) >= grace {
        match probe_harness(state, mission_id) {
            Some(Err(why)) => {
                reattached(state, mission_id);
                give_up_with(
                    state,
                    mission_id,
                    None,
                    &format!(
                        "its Run could not be re-attached for {}s and a probe through the \
                         Theater's transport failed: {why}",
                        grace.as_secs()
                    ),
                    RunEnd::new(RunEndKind::StationGone),
                );
                return None;
            }
            // It answers, or there is nothing remote to probe: keep trying, from a new grace.
            _ => {
                if let Ok(mut tries) = REATTACHING.lock() {
                    tries.insert(key, (failures, Instant::now()));
                }
            }
        }
    }
    Some(now + reattach_delay(failures, &state.station.limits().recovery))
}

/// Forgets the failed re-attach tries of a Mission, once one succeeds or it is given up.
pub(super) fn reattached(state: &DaemonState, mission_id: &str) {
    if let Ok(mut tries) = REATTACHING.lock() {
        tries.remove(&(state.station_id.clone(), mission_id.to_owned()));
    }
}

/// Probes what a Mission's Run ran on: its runner when one supervised it, else the
/// Theater's transport. `None` when the harness ran on this Station's own host.
fn probe_harness(state: &DaemonState, mission_id: &str) -> Option<Result<(), String>> {
    let manifest = state.missions.lock().ok()?.operation(mission_id)?;
    let theater_id = manifest.theater_id.clone()?;
    if let Some(key) = &manifest.runner {
        let link = match runner_link(state, &theater_id) {
            Ok(Some(link)) => link,
            Ok(None) => return Some(Err(format!("Theater {theater_id:?} has no runner now"))),
            Err(why) => return Some(Err(why)),
        };
        return Some(match link.status(key) {
            Ok(Some(_)) => Ok(()),
            Ok(None) => Err(format!("the runner no longer has Run {key:?}")),
            Err(why) => Err(why),
        });
    }
    let theater = state.transports.theater(&theater_id)?;
    if theater.access == TheaterAccess::Local {
        return None;
    }
    let client = match state.transports.client(&theater_id) {
        Ok(client) => client,
        Err(why) => return Some(Err(why)),
    };
    let limit = state.station.limits().recovery.probe_timeout.0;
    Some(
        client
            .run(&crate::directorates::q::transport::RunSpec {
                argv: vec!["true".to_owned()],
                timeout_ms: u64::try_from(limit.as_millis()).unwrap_or(u64::MAX),
                ..Default::default()
            })
            .map_err(|error| crate::directorates::q::transport::describe(&error))
            .and_then(|output| match output.code {
                Some(0) => Ok(()),
                code => Err(format!("`true` exited with {code:?} on the Theater")),
            }),
    )
}

/// The Station that should adopt `record`, or why none may.
fn adoption_choice(
    state: &DaemonState,
    lease: &Lease,
    record: &RunRecord,
) -> Result<String, String> {
    let operation = lease
        .meta()
        .operation
        .as_deref()
        .ok_or("its brief names no Operation")?;
    let policy =
        OperationPolicy::from_roster(&state.roster, operation).map_err(|e| e.to_string())?;
    let stations = state
        .intake
        .stations(Duration::MAX)
        .map_err(|error| error.to_string())?;
    let stops = state
        .intake
        .station_stops()
        .map_err(|error| error.to_string())?;
    let leases = state.intake.leases().unwrap_or_default();
    let now = unix_now();
    let facts: Vec<StationFacts> = stations
        .iter()
        .map(|station| {
            let load = super::station_load(state, &leases, station);
            StationFacts::from_record(
                station,
                now,
                state.intake.limits().stations.gone_dark_after.0,
                load,
            )
            .with_stops(&stops)
        })
        .collect();
    let request = PlacementRequest {
        stations: state
            .intake
            .read_claimed(lease.key())
            .ok()
            .flatten()
            .map(|brief| brief.stations)
            .unwrap_or_default(),
        agent: lease.meta().agent.as_deref().map(str::to_owned),
        deciding_station: Some(state.station_id.clone()),
        ..PlacementRequest::default()
    };
    adopter(&policy, &request, &facts, record).map(|choice| choice.station)
}

/// How the Registry's record of a Run says it ended its Mission, when it did. A Run another
/// replaced (after a limit, a full window, a verdict or a later window) ended nothing.
pub(super) fn ended_mission(record: &RunRecord) -> Option<MissionState> {
    if record.status != RunStatus::Ended {
        return None;
    }
    let result = record.result.as_ref()?;
    match result.state.known() {
        Some(MissionState::Done) => Some(MissionState::Done),
        Some(MissionState::Failed) => Some(MissionState::Failed),
        Some(MissionState::Blown) => Some(MissionState::Blown),
        Some(MissionState::Abandoned)
            if !matches!(
                result.reason.as_deref(),
                Some(
                    RunResult::HANDED_OFF
                        | RunResult::WINDOW_FULL
                        | RunResult::SUPERSEDED
                        | RunResult::REDISPATCHED
                )
            ) =>
        {
            Some(MissionState::Abandoned)
        }
        _ => None,
    }
}

/// The Station-book sweep's first half: a brief of another Station whose claim ran out, though
/// the Registry already holds that its latest Run ended the Mission, is filed from that Run's
/// record, as a verdict files one, and not queued for a second run. A Run of an earlier window of
/// a standing Mission settles nothing: its Station died before the claimed window had a Run.
/// Answers how the Mission ended when it was filed.
pub(super) fn settle_ended_run(state: &DaemonState, lease: &Lease) -> Option<MissionState> {
    let mission_id = lease.meta().mission_id.as_deref().unwrap_or(lease.key());
    let record = window_run(state.intake.as_ref(), lease.key(), mission_id).ok()??;
    let ended = ended_mission(&record)?;
    let reason =
        (ended != MissionState::Done).then(|| {
            record.result.as_ref().and_then(|result| result.reason.clone()).unwrap_or_else(|| {
            format!(
                "its Run {} ended {} on Station {:?}, which went away before filing the brief",
                record.id,
                ai6_diptel::word_of(&ended),
                lease.station()
            )
        })
        });
    let outcome = MissionOutcome::ended(
        ended,
        Ended {
            mission_id: Some(mission_id.to_owned()),
            reason,
            verdict: record.verdict.clone(),
            station: Some(lease.station().to_owned()),
            ..Ended::default()
        },
    );
    super::finish_intake_claim_for(
        state,
        lease,
        &outcome,
        ended == MissionState::Done,
        Some(record.id.as_str()),
    )?;
    tracing::info!(
        "Mission {mission_id:?} ended {} on Station {:?}, which did not file it; filed from the \
         Registry's record of Run {}",
        ai6_diptel::word_of(&ended),
        lease.station(),
        record.id
    );
    Some(ended)
}

/// A claim this Station holds whose Mission its own book still keeps live, though the Registry's
/// record of the Run that answered the claim's window already ended the Mission (a verdict, a
/// filing another path made, a Run closed elsewhere). The claim is filed from that record, and
/// the stale book entry is dropped, so a standing Mission's next window is not blocked by a
/// claim nothing works on. A Run still verifying is live work and is not touched, nor is a
/// Mission with a harness running here. Answers whether the claim was settled.
pub(super) fn settle_ended_own_claim(state: &DaemonState, lease: &Lease) -> bool {
    let mission_id = lease.meta().mission_id.as_deref().unwrap_or(lease.key());
    let live = state
        .missions
        .lock()
        .ok()
        .and_then(|missions| missions.get(mission_id).map(|mission| mission.state))
        .is_some_and(|mission| !super::is_terminal_state(mission));
    if !live
        || state
            .runs
            .lock()
            .is_ok_and(|runs| runs.contains_key(mission_id))
    {
        return false;
    }
    let Some(ended) = settle_ended_run(state, lease) else {
        return false;
    };
    if let Ok(mut missions) = state.missions.lock() {
        let reason = format!("its Run ended {}", ai6_diptel::word_of(&ended));
        if missions.transition(mission_id, ended).is_err() {
            let _ = missions.fail_for(mission_id, &reason);
        }
        let _ = missions.forget_settled(mission_id);
    }
    true
}

/// The Station-book sweep's second half: a Mission verifying on a Station that has been away
/// longer than `[registry.limits.stations] verifying_gone_after` is put in front of a person
/// in a Report naming the Station and since when. The Mission is never failed by it, and its
/// Run is not given up: it holds its Operation's place until the Station is back or a person
/// settles it. One Report per Mission, so a sweep seen again files nothing.
pub(super) fn report_gone_verifying(state: &DaemonState) {
    let limits = state.intake.limits();
    let (dark, after) = (
        limits.stations.gone_dark_after.0,
        limits.stations.verifying_gone_after,
    );
    let Some(bound) = after.get() else {
        return;
    };
    let Ok(stations) = state.intake.stations(Duration::MAX) else {
        return;
    };
    let now = unix_now();
    // A Station that is off is not gone until it is on; then the silence counts as it always did,
    // from its last check-in.
    let stopped = super::stopped::Stopped::read(state);
    let gone: BTreeMap<&str, f64> = stations
        .iter()
        .filter(|record| record.station() != state.station_id)
        .filter(|record| stopped.mark(record.station()).is_none())
        .filter(|record| {
            let away = now - record.seen();
            away > dark.as_secs_f64() && !after.allows_secs(away)
        })
        .map(|record| (record.station(), record.seen()))
        .collect();
    if gone.is_empty() {
        return;
    }
    let Ok(leases) = state.intake.leases() else {
        return;
    };
    for lease in &leases {
        let Some(&seen) = gone.get(lease.station()) else {
            continue;
        };
        let mission_id = lease.meta().mission_id.as_deref().unwrap_or(lease.key());
        let Ok(Some(record)) = window_run(state.intake.as_ref(), lease.key(), mission_id) else {
            continue;
        };
        let Some(result) = record
            .result
            .as_ref()
            .filter(|result| result.state == MissionState::Verifying)
        else {
            continue;
        };
        let Some(operation) = lease
            .meta()
            .operation
            .as_deref()
            .or(record.operation.as_deref())
        else {
            continue;
        };
        let filer = ReportFiler::Watchdog;
        if super::observations::observed(state, operation, &filer, GONE_VERIFYING, mission_id) {
            continue;
        }
        let began = record.closed_at.or(result.since.map(|since| since as f64));
        let verifying = match began {
            Some(_) => format!("verifying since {}", utc_text(began)),
            None => format!("verifying; its Run opened {}", utc_text(record.opened_at)),
        };
        super::observations::observe(
            state,
            super::observations::Observed {
                operation,
                filer,
                kind: GONE_VERIFYING,
                severity: Severity::Warning,
                about: mission_id,
                title: format!(
                    "Mission {mission_id} is verifying on Station {}, which has not been back",
                    lease.station()
                ),
                text: format!(
                    "Mission {mission_id} of Operation {operation} is {verifying} (Run {}). \
                     Station {:?}, which holds its claim, last checked in at {}, longer ago than \
                     `verifying_gone_after` ({} seconds). The Mission was not failed and its Run \
                     was not given up: it holds its Operation's place until the Station returns \
                     and takes the verdict, or a person settles it.",
                    record.id,
                    lease.station(),
                    utc_text(Some(seen)),
                    bound.as_secs(),
                ),
                mission: Some(mission_id),
                links: Vec::new(),
            },
        );
    }
}

/// A Mission that has stayed verifying longer than `[registry.limits.stations]
/// verifying_report_after`, on whichever Station holds it, is put in front of a person in a Report
/// naming it, since when, its Operation's charge's Agent and that charge's last turn. Nothing is
/// failed or given up by it. One Report per Mission, so a sweep seen again files nothing.
pub(super) fn report_stuck_verifying(state: &DaemonState) {
    let after = state.intake.limits().stations.verifying_report_after;
    let Some(bound) = after.get() else {
        return;
    };
    let Ok(leases) = state.intake.leases() else {
        return;
    };
    let now = unix_now();
    for lease in &leases {
        let mission_id = lease.meta().mission_id.as_deref().unwrap_or(lease.key());
        let Ok(Some(record)) = window_run(state.intake.as_ref(), lease.key(), mission_id) else {
            continue;
        };
        let Some(result) = record
            .result
            .as_ref()
            .filter(|result| result.state == MissionState::Verifying)
        else {
            continue;
        };
        let Some(since) = result.since.map(|since| since as f64) else {
            continue;
        };
        if after.allows_secs(now - since) {
            continue;
        }
        let Some(operation) = lease
            .meta()
            .operation
            .as_deref()
            .or(record.operation.as_deref())
        else {
            continue;
        };
        let filer = ReportFiler::Watchdog;
        if super::observations::observed(state, operation, &filer, STUCK_VERIFYING, mission_id) {
            continue;
        }
        let charge = state
            .intake
            .charge(&format!("operation:{operation}"))
            .ok()
            .flatten();
        let charge_said = match &charge {
            Some(charge) => {
                let last = charge.logbook.iter().rev().find(|entry| {
                    matches!(entry.kind.as_str(), "turn" | "turn-refused" | "unacted")
                });
                let last = match last {
                    Some(entry) => format!(
                        "its last turn, at {}: {}",
                        utc_text(Some(entry.at)),
                        entry.text
                    ),
                    None => "it has recorded no turn".to_owned(),
                };
                format!(
                    "The Operation's charge is kept by Agent {:?}; {last}.",
                    charge.agent
                )
            }
            None => "The Operation has no charge on record.".to_owned(),
        };
        super::observations::observe(
            state,
            super::observations::Observed {
                operation,
                filer,
                kind: STUCK_VERIFYING,
                severity: Severity::Warning,
                about: mission_id,
                title: format!(
                    "Mission {mission_id} has been verifying for more than {} seconds",
                    bound.as_secs()
                ),
                text: format!(
                    "Mission {mission_id} of Operation {operation} is verifying since {} (Run {}),                      held by Station {:?}, longer than `verifying_report_after` ({} seconds). {charge_said}                      The Mission was not failed and its Run was not given up: it holds its                      Operation's place until a verdict is written.",
                    utc_text(Some(since)),
                    record.id,
                    lease.station(),
                    bound.as_secs(),
                ),
                mission: Some(mission_id),
                links: Vec::new(),
            },
        );
    }
}

/// The kind of Report that names a Mission verifying longer than `verifying_report_after`.
const STUCK_VERIFYING: &str = "verifying_stuck";

/// `at` as an RFC 3339 time, or `-` when there is none.
fn utc_text(at: Option<f64>) -> String {
    at.and_then(|at| time::OffsetDateTime::from_unix_timestamp(at as i64).ok())
        .and_then(|at| {
            at.format(&time::format_description::well_known::Rfc3339)
                .ok()
        })
        .unwrap_or_else(|| "-".to_owned())
}

/// The kind of Report that names a verifying Mission on a Station that has not been back.
const GONE_VERIFYING: &str = "verifying_gone";

/// What became of a brief lease that may ask this Station to adopt a Run.
pub(super) enum Adoption {
    /// The lease asks for nothing to be adopted, or the Mission is already here.
    NotAsked,
    /// The Run cannot be taken yet; try again on the next pass.
    Pending,
    /// The Run is now this Station's and is queued to re-attach.
    Adopted,
}

/// Takes over the Run a brief lease handed to this Station: takes its lease, records the
/// Mission as its last Station launched it, and queues the re-attach. A Run that ended
/// in the meantime is not adopted, so the Mission starts as a new run instead.
pub(super) fn adopt(state: &DaemonState, lease: &Lease) -> Adoption {
    let (Some(run_id), Some(mission_id)) = (
        lease.meta().adopt.as_deref(),
        lease.meta().mission_id.as_deref(),
    ) else {
        return Adoption::NotAsked;
    };
    let here = state
        .missions
        .lock()
        .map(|missions| missions.get(mission_id).is_some())
        .unwrap_or(true);
    if here {
        return Adoption::NotAsked;
    }
    let launch = match state.intake.run(run_id) {
        Ok(Some(record)) if !record.status.is_closed() => match record.launch {
            Some(launch) => launch,
            None => return Adoption::NotAsked,
        },
        Ok(_) => return Adoption::NotAsked,
        Err(error) => {
            tracing::warn!(%error, "Run {run_id:?} not adopted yet");
            return Adoption::Pending;
        }
    };
    let record = match state
        .intake
        .take_run(run_id, &state.station_id, state.mission_lease())
    {
        Ok(record) => record,
        Err(RunError::Ended | RunError::NotFound) => return Adoption::NotAsked,
        Err(error) => {
            tracing::warn!(%error, "Run {run_id:?} not adopted yet");
            return Adoption::Pending;
        }
    };
    if let Err(error) = ensure_leased_mission(state, lease, Instant::now()) {
        tracing::warn!(%error, "Mission {mission_id:?} not adopted");
        return Adoption::Pending;
    }
    match record_adopted(state, mission_id, &record, launch) {
        Ok(()) => {
            tracing::info!(
                "adopted Mission {mission_id:?}; re-attaching to its Run on Theater {:?}",
                record.theater.as_deref().unwrap_or_default()
            );
            Adoption::Adopted
        }
        Err(error) => {
            tracing::warn!(%error, "Mission {mission_id:?} not adopted");
            Adoption::Pending
        }
    }
}

/// Records an adopted Run in this Station's Mission book as its last Station launched
/// it, and queues the re-attach (or the resume, for a parked Run).
fn record_adopted(
    state: &DaemonState,
    mission_id: &str,
    record: &RunRecord,
    launch: RunLaunch,
) -> Result<(), String> {
    let manifest = LaunchManifest {
        handler_provider: launch.handler,
        terminal_provider: launch.terminal,
        working_directory: launch.working_directory,
        model: launch.model,
        effort: launch.effort,
        pool: launch.pool,
        cover: None,
        station_id: Some(state.station_id.clone()),
        theater_id: record.theater.clone(),
        mode: launch.mode,
        run: Some(RunHold {
            id: record.id.clone(),
            number: record.number,
            fence: record.fence,
        }),
        runner: launch.runner,
        clearance: launch.clearance,
        overlays: launch.overlays,
        history: None,
    };
    let mut missions = state
        .missions
        .lock()
        .map_err(|_| "Mission book lock was poisoned".to_owned())?;
    missions
        .set_operation(mission_id, manifest)
        .map_err(|error| format!("{error:?}"))?;
    if let Some(provider) = record
        .provider_id
        .as_deref()
        .and_then(|id| RunId::try_new(id).ok())
    {
        missions
            .attach_run(mission_id, provider)
            .map_err(|error| format!("{error:?}"))?;
    }
    missions
        .transition(mission_id, MissionState::Working)
        .map_err(|error| format!("{error:?}"))?;
    match (record.status, record.parked_until) {
        (RunStatus::Parked, Some(until)) => {
            missions
                .park(mission_id, until as i64)
                .map_err(|error| format!("{error:?}"))?;
        }
        _ => {
            missions
                .transition(mission_id, MissionState::Blocked)
                .map_err(|error| format!("{error:?}"))?;
            drop(missions);
            if let Ok(mut pending) = state.startup_recovery.lock() {
                pending.insert(mission_id.to_owned());
            }
        }
    }
    Ok(())
}

/// The latest earlier run at a Mission recorded in the shared Registry, which a new
/// run replaces.
pub(super) fn predecessor(state: &DaemonState, mission_id: &MissionId) -> Option<RunRecord> {
    state
        .intake
        .latest_run(mission_id.as_str())
        .unwrap_or_else(|error| {
            tracing::warn!(%error, "earlier run at Mission {mission_id} unreadable");
            None
        })
}

/// Where a new run finds the work of the lost run it replaces.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum WorkFrom {
    /// Its working directory starts from the lost run's last checkpoint.
    Checkpoint,
    /// It works in the directory the lost run worked in, as that run left it.
    Place,
    /// Nothing of the lost run's work is here.
    Nothing,
}

/// The brief a new run is given about the lost run it replaces.
pub(super) fn hand_off(lost: &RunRecord, work: WorkFrom) -> String {
    let mut lines = vec![format!(
        "This Mission continues run {}, which was lost: {}.",
        lost.number,
        lost.lost
            .as_deref()
            .unwrap_or("its Station went dark")
            .trim_end_matches('.')
    )];
    match (&lost.checkpoint, work) {
        (Some(checkpoint), WorkFrom::Checkpoint) => lines.push(format!(
            "Its work was last saved as commit {} on branch {} of {}; your working directory \
             starts from it. Inspect it before you continue: changes made after that save are \
             gone.",
            short(&checkpoint.commit),
            checkpoint.branch,
            checkpoint.remote
        )),
        (_, WorkFrom::Place) => lines.push(
            "You work in the directory it worked in, as it left it. Inspect it before you \
             continue: it may have stopped in the middle of a change."
                .to_owned(),
        ),
        _ => lines.push(
            "None of its work could be recovered here: start from the brief, and check \
             whether any of it was already published."
                .to_owned(),
        ),
    }
    if !lost.recent.is_empty() {
        lines.push("What it was last seen doing, oldest first:".to_owned());
        lines.extend(lost.recent.iter().map(|line| format!("- {line}")));
    }
    lines.join("\n")
}

fn short(commit: &str) -> &str {
    commit.get(..12).unwrap_or(commit)
}

/// How this Station launched a Mission's Run, as another Station needs it to re-attach.
pub(super) fn launch_of(manifest: &LaunchManifest, agent: Option<&str>) -> RunLaunch {
    let mut launch = RunLaunch::new(
        manifest.handler_provider.clone(),
        manifest.terminal_provider.clone(),
        manifest.working_directory.clone(),
    )
    .model(manifest.model.clone(), manifest.effort.clone())
    .pool(manifest.pool.clone())
    .mode(manifest.mode)
    .clearance(manifest.clearance.clone())
    .overlays(manifest.overlays.clone())
    .agent(agent.map(str::to_owned));
    if let Some(runner) = &manifest.runner {
        launch = launch.runner(runner.clone());
    }
    launch
}

/// Writes how the Mission's Run is launched now into its record, after a resume or a
/// re-attach changed it.
pub(super) fn record_launch(state: &DaemonState, mission_id: &str) {
    let Some(manifest) = state
        .missions
        .lock()
        .ok()
        .and_then(|missions| missions.operation(mission_id))
    else {
        return;
    };
    let Some(hold) = manifest.run.clone() else {
        return;
    };
    let agent = state
        .missions
        .lock()
        .ok()
        .and_then(|missions| missions.get(mission_id)?.agent_id.clone());
    let update = RunUpdate::default().launch(launch_of(&manifest, agent.as_deref()));
    if let Err(error) = state
        .intake
        .update_run(&hold.id, &state.station_id, hold.fence, update)
    {
        tracing::warn!("Run record {:?} launch not recorded: {error}", hold.id);
    }
}

/// What a Run has recently done, kept in its record so a later run can be told if
/// this one is lost. The event pump owns one per Run.
#[derive(Default)]
pub(super) struct Notes {
    lines: VecDeque<String>,
    /// What the agent says in the last line, which its next piece continues.
    saying: Option<String>,
    changed: bool,
    written: Option<Instant>,
    limits: RunLimits,
}

impl Notes {
    /// Notes kept within the Registry's Run `limits`.
    pub(super) fn new(limits: &RunLimits) -> Self {
        Self {
            limits: limits.clone(),
            ..Self::default()
        }
    }

    /// Notes what `event` said or did, one line each. The pieces of one answer are one line, and
    /// what repeats the last line, as the end of a turn repeats its answer, is not noted again.
    pub(super) fn record(&mut self, event: &AgentEvent) {
        let words = |text: &str| text.split_whitespace().collect::<Vec<_>>().join(" ");
        let shown = self.limits.recent_event_chars.or_max();
        if event.kind == TEXT_EVENT {
            let Some(piece) = event.text.as_deref().filter(|text| !text.is_empty()) else {
                return;
            };
            let continued = self.saying.is_some();
            let mut said = self.saying.take().unwrap_or_default();
            let room = shown.saturating_sub(said.chars().count());
            said.extend(piece.chars().take(room));
            let line = words(&said);
            self.saying = Some(said);
            if line.is_empty() {
                return;
            }
            let line = format!("{TEXT_EVENT}: {line}");
            if continued
                && let Some(last) = self
                    .lines
                    .back_mut()
                    .filter(|last| last.starts_with(TEXT_EVENT))
            {
                let line: String = line.chars().take(shown).collect();
                self.changed |= *last != line;
                *last = line;
                return;
            }
            self.note(line);
            return;
        }
        let text = event
            .text
            .as_deref()
            .map(words)
            .filter(|text| !text.is_empty());
        if event.kind == COMPLETED_EVENT
            && let (Some(text), Some(last)) = (&text, self.lines.back())
        {
            let said: String = format!("{TEXT_EVENT}: {text}")
                .chars()
                .take(shown)
                .collect();
            if *last == said {
                self.saying = None;
                return;
            }
        }
        let line = match (text, event.tools.is_empty()) {
            (Some(text), _) => format!("{}: {text}", event.kind),
            (None, false) => format!("{}: {}", event.kind, event.tools.join(", ")),
            // A bare kind says something only when it is a state the Run stopped in.
            (None, true) if matches!(event.kind.as_str(), "blocked" | "stalled") => {
                event.kind.clone()
            }
            (None, true) => return,
        };
        self.saying = None;
        self.note(line);
    }

    /// Adds `line`, unless it is the last one again.
    fn note(&mut self, line: String) {
        let line: String = line
            .chars()
            .take(self.limits.recent_event_chars.or_max())
            .collect();
        if self.lines.back() == Some(&line) {
            return;
        }
        while self.lines.len() >= self.limits.recent_events.or_max()
            && self.lines.pop_front().is_some()
        {}
        self.lines.push_back(line);
        self.changed = true;
    }

    /// The lines noted, oldest first.
    pub(super) fn lines(&self) -> Vec<String> {
        self.lines.iter().cloned().collect()
    }

    /// Writes the notes to the Run record when they changed and the last write is old
    /// enough, so a busy Run costs a Registry write every few seconds at most.
    pub(super) fn write_if_due(&mut self, state: &DaemonState, mission_id: &str) {
        let every = state.station.limits().recovery.notes_every.0;
        if self.written.is_some_and(|at| at.elapsed() < every) {
            return;
        }
        self.write_now(state, mission_id);
    }

    /// Writes the notes to the Run record now if they changed, as before it is given up.
    pub(super) fn write_now(&mut self, state: &DaemonState, mission_id: &str) {
        if !self.changed {
            return;
        }
        let Some(hold) = run_hold(state, mission_id) else {
            return;
        };
        let update = RunUpdate::default().recent(self.lines.iter().cloned().collect());
        match state
            .intake
            .update_run(&hold.id, &state.station_id, hold.fence, update)
        {
            Ok(_) | Err(RunError::Ended) => {}
            Err(error) => tracing::warn!("Run record {:?} notes not written: {error}", hold.id),
        }
        self.changed = false;
        self.written = Some(Instant::now());
    }
}

/// The Run record of each Mission whose person was told its work is not saved, since no address
/// is known to save it to.
static UNSAVED: Mutex<BTreeMap<String, String>> = Mutex::new(BTreeMap::new());

/// Runs whose checkpoint is being saved now, by Run record ID.
static CHECKPOINTING: Mutex<BTreeSet<String>> = Mutex::new(BTreeSet::new());

/// Saves a checkpoint of every running Run's safe house whose Operation pushes them
/// and whose last one is older than the Operation's interval. Each runs on a blocking
/// worker; one Run never has two at once.
pub(super) fn checkpoint_due(state: &DaemonState) {
    let houses = state
        .runs
        .lock()
        .map(|runs| {
            runs.iter()
                .filter_map(|(mission_id, operation)| {
                    let house = operation.safe_house.clone()?;
                    house.is_isolated().then(|| (mission_id.clone(), house))
                })
                .collect::<Vec<_>>()
        })
        .unwrap_or_default();
    let now = unix_now();
    for (mission_id, house) in houses {
        let Some(operation) = state
            .missions
            .lock()
            .ok()
            .and_then(|missions| missions.get(&mission_id)?.operation_id.clone())
            .and_then(|id| state.roster.operation(&id).ok())
        else {
            continue;
        };
        let Some(remote) = operation.workspace.checkpoint_remote.clone() else {
            continue;
        };
        let Some(hold) = run_hold(state, &mission_id) else {
            continue;
        };
        let due = state
            .intake
            .run(&hold.id)
            .ok()
            .flatten()
            .is_some_and(|record| {
                record
                    .checkpointed_at
                    .is_none_or(|at| now - at >= operation.workspace.checkpoint_secs as f64)
            });
        if !due {
            continue;
        }
        // The address the Station keeps, never a remote name the copy resolves.
        let build = |provider: &str, settings: &crate::station::sources::SourceSettings| {
            crate::station::sources::build_source(&state.plugins, provider, settings)
        };
        let remote =
            match crate::station::source_reads::checkpoint_address(operation, &remote, &build) {
                Ok(address) => address,
                Err(why) => {
                    tell_unsaved_once(state, &operation.id, &mission_id, &hold.id, why);
                    continue;
                }
            };
        let Ok(cover) = state.roster.cover(&operation.cover) else {
            continue;
        };
        if !CHECKPOINTING
            .lock()
            .is_ok_and(|mut running| running.insert(hold.id.clone()))
        {
            continue;
        }
        let spec = CheckpointSpec {
            remote,
            message: cover.checkpoint_message(),
            author_name: operation.cover_identity.as_ref().map(|i| i.name.clone()),
            author_email: operation.cover_identity.as_ref().map(|i| i.email.clone()),
            branch: None,
            fallback: None,
            files: None,
            exclude: None,
            max_bytes: None,
        };
        let operation_id = operation.id.clone();
        let state = state.clone();
        tokio::task::spawn_blocking(move || {
            checkpoint_to(&state, &hold, &mission_id, &operation_id, &house, spec);
            if let Ok(mut running) = CHECKPOINTING.lock() {
                running.remove(&hold.id);
            }
        });
    }
}

/// Tells the Mission's person once for each Run that its work is not saved, and why.
fn tell_unsaved_once(
    state: &DaemonState,
    operation: &str,
    mission_id: &str,
    run: &str,
    why: String,
) {
    // Asked again at every tick, since the address may be set meanwhile; told once.
    let first = UNSAVED.lock().is_ok_and(|mut told| {
        told.insert(mission_id.to_owned(), run.to_owned())
            .as_deref()
            != Some(run)
    });
    if first {
        super::workspace_notes::tell_unsaved(state, operation, mission_id, why);
    }
}

/// Saves one checkpoint to `spec.remote`: an address, or `station:ID`, which is a pipe to that
/// Station's node for this one push. The record keeps the word.
fn checkpoint_to(
    state: &DaemonState,
    hold: &RunHold,
    mission_id: &str,
    operation_id: &str,
    house: &crate::station::safehouse::SafeHouse,
    mut spec: CheckpointSpec,
) {
    let word = spec.remote.clone();
    let lend = match crate::station::made_address::station_named(&word) {
        Some(station) => {
            let asked = crate::station::share::Asked::Kept {
                operation: operation_id.to_owned(),
                push: true,
            };
            match super::sharing::lend(state, station, &asked) {
                Ok(lend) => {
                    spec.remote = lend.address().to_owned();
                    Some(lend)
                }
                Err(why) => {
                    tell_unsaved_once(state, operation_id, mission_id, &hold.id, why);
                    return;
                }
            }
        }
        None => None,
    };
    match house.checkpoint(&spec) {
        Ok(mut checkpoint) => {
            checkpoint.remote = word;
            save_checkpoint(state, hold, checkpoint);
        }
        Err(error) => {
            let said =
                crate::directorates::m::repository::said_of(&spec.remote, &error.to_string());
            let error = lend.as_ref().map_or(said.clone(), |lend| lend.said(&said));
            tracing::warn!(%error, "Mission {mission_id:?} checkpoint not saved");
        }
    }
}

fn save_checkpoint(state: &DaemonState, hold: &RunHold, mut checkpoint: SafeHouseCheckpoint) {
    // The record is read by people and told to the next Run: it holds no password.
    checkpoint.remote = crate::directorates::m::repository::without_secret(&checkpoint.remote);
    let update = RunUpdate::default().checkpoint(checkpoint, unix_now());
    if let Err(error) = state
        .intake
        .update_run(&hold.id, &state.station_id, hold.fence, update)
    {
        tracing::warn!("Run record {:?} checkpoint not recorded: {error}", hold.id);
    }
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::path::{Path, PathBuf};
    use std::sync::atomic::Ordering;
    use std::sync::{Arc, Mutex};

    use super::super::test_support::credential_loadouts;
    use super::super::tests::{
        DRIP_HOLDS, DRIP_INTERVAL, DRIP_TICKS, RECORDED_STARTS, SAFE_HOUSE_OPENS,
        start_test_runner, test_state, ticks, wait_for_done, wait_for_state,
    };
    use super::super::{
        StationConfig, mission_id_for_brief, plugins, pop_event, publish_station_check_in,
        schedule_intake_once, schedule_queued_once, schedule_recovered_once,
    };
    use super::*;
    use crate::directorates::m::mission::MissionStore;
    use crate::directorates::m::theaters::{Theater, TheaterAccess, Theaters};
    use crate::directorates::registry::backend::*;
    use crate::directorates::registry::store::{Brief, FileRegistry};
    use crate::station::runner::client::RunnerLink;
    use crate::station::transports::Transports;

    /// Station `id`, one of several sharing the Registry at `registry`, with an empty Mission
    /// book, Operation `G` (`operation` adds its settings) and the Theater `theater`.
    fn station(
        root: &Path,
        id: &str,
        registry: &Path,
        operation: &str,
        agents: &str,
        theater: Option<Theater>,
    ) -> DaemonState {
        let dir = root.join(id);
        fs::create_dir_all(&dir).unwrap();
        let mut state = test_state(&dir, operation, agents);
        state.station_id = id.to_owned();
        state.intake = Arc::new(FileRegistry::open(registry));
        state.missions = Arc::new(Mutex::new(MissionStore::default()));
        let mut theaters = Theaters::default();
        if let Some(theater) = theater {
            theaters.insert(theater).unwrap();
        }
        state.station = StationConfig::builder().terminal("mock-terminal").build();
        state.station.theaters = theaters.clone();
        state.transports = Arc::new(Transports::build(&theaters, &plugins::Plugins::scan(&[])));
        state
    }

    /// Queues a brief for Agent 007 of Operation G and answers its Mission ID.
    fn submit(registry: &dyn RegistryBackend, id: &str) -> String {
        let brief: Brief = serde_json::from_value(serde_json::json!({
            "title": "say every tick",
            "id": id,
            "source": "manual",
            "operation": "G",
            "agent": "007",
        }))
        .unwrap();
        registry.submit_brief(&brief).unwrap();
        mission_id_for_brief(&brief).unwrap().to_string()
    }

    /// The Station dies: it lets go of nothing and tells no one, and its leases run out.
    fn go_dark(state: &DaemonState, mission_id: &str) {
        let crashed = state.runs.lock().unwrap().remove(mission_id);
        drop(crashed);
        let gone = Duration::from_nanos(1);
        let station = state.station_id.as_str();
        let hold = run_hold(state, mission_id).unwrap();
        state
            .intake
            .renew_run(&hold.id, station, hold.fence, gone)
            .unwrap();
        for lease in state.intake.leases().unwrap() {
            if lease.station() == station {
                state.intake.renew(lease.key(), station, gone).unwrap();
            }
        }
        state.intake.elect(station, gone).unwrap();
        std::thread::sleep(Duration::from_millis(20));
    }

    /// The Theater `field`: this host, supervised by the runner serving `runner_dir`.
    fn field_theater(root: &Path, runner_dir: &Path) -> Theater {
        Theater::new("field", TheaterAccess::Local).runner(
            crate::RunnerSettings::default()
                .state_dir(runner_dir.to_string_lossy().into_owned())
                // The test's own runner serves; never start this test binary as one.
                .command(root.join("no-runner-command").to_string_lossy()),
        )
    }

    /// The runner serving `runner_dir` dies as far as any Station can tell: its record points
    /// at a port nothing listens on. Answers the record that brings it back.
    fn kill_runner(runner_dir: &Path) -> Vec<u8> {
        let path = runner_dir.join("runner.json");
        let saved = fs::read(&path).unwrap();
        let port = std::net::TcpListener::bind("127.0.0.1:0")
            .unwrap()
            .local_addr()
            .unwrap()
            .port();
        let mut info: serde_json::Value = serde_json::from_slice(&saved).unwrap();
        info["address"] = serde_json::json!(format!("127.0.0.1:{port}"));
        fs::write(&path, serde_json::to_vec(&info).unwrap()).unwrap();
        // The connections a Station already holds die with a host that dies.
        crate::station::runner::sever_connections(runner_dir);
        saved
    }

    fn mission_state(state: &DaemonState, mission_id: &str) -> Option<MissionState> {
        Some(state.missions.lock().unwrap().get(mission_id)?.state)
    }

    /// The hand-off the latest start of `mission_id` was briefed with.
    fn latest_hand_off(mission_id: &str) -> Option<String> {
        RECORDED_STARTS
            .lock()
            .unwrap()
            .iter()
            .rev()
            .find(|start| start.mission_id.as_str() == mission_id)?
            .initial_context
            .iter()
            .find(|text| text.starts_with("This Mission continues run 1, which was lost"))
            .cloned()
    }

    async fn until(what: &str, mut done: impl FnMut() -> bool) {
        tokio::time::timeout(Duration::from_secs(180), async {
            while !done() {
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        })
        .await
        .unwrap_or_else(|_| panic!("timed out waiting for {what}"));
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_harness_a_runner_kept_is_stopped_on_re_attach_when_its_agents_clearance_fell() {
        use crate::directorates::registry::clearance::ClearanceGrant;

        let root = tempfile::tempdir().unwrap();
        let registry = root.path().join("registry");
        let runner_dir = root.path().join("runner");
        let _runner = start_test_runner(&runner_dir).await;
        let field = field_theater(root.path(), &runner_dir);
        // Left alone the drip harness completes three seconds after its start, which Station B
        // may well need to take the Run up: held, it is still running when B looks.
        let hold = root.path().to_string_lossy().into_owned();
        DRIP_HOLDS.lock().unwrap().insert(hold.clone(), 8);
        let agents = &format!(
            "[agent.007]\nhandler = \"mock-drip\"\nclearance = \"field\"\n\
             [agent.007.env]\nAI6_DRIP_HOLD = {hold:?}\n"
        );
        let operation = "theater = \"field\"\n";
        let a = station(
            root.path(),
            "station-a",
            &registry,
            operation,
            agents,
            Some(field.clone()),
        );
        let b = station(
            root.path(),
            "station-b",
            &registry,
            operation,
            agents,
            Some(field),
        );
        let mission_id = submit(a.intake.as_ref(), &format!("fallen-{}", std::process::id()));
        publish_station_check_in(&a);
        publish_station_check_in(&b);
        assert!(schedule_intake_once(&a));
        schedule_queued_once(&a).await;
        let mut seen = Vec::new();
        until("ticks on station-a", || {
            while let Some(event) = pop_event(&a, &mission_id) {
                seen.push(event);
            }
            ticks(&seen).0.len() >= 2
        })
        .await;
        let first = run_hold(&a, &mission_id).unwrap();
        let record = a.intake.run(&first.id).unwrap().unwrap();
        let launch = record.launch.as_ref().unwrap();
        assert_eq!(launch.clearance.as_deref(), Some("field"));
        let key = launch.runner.clone().unwrap();

        // Station A goes dark with the harness at work; meanwhile the Agent is held to `desk`.
        go_dark(&a, &mission_id);
        let now = a.clock.now() as f64;
        b.intake
            .put_clearance_grant(&ClearanceGrant::lower("007", "G", "desk", "ops", now))
            .unwrap();
        // However long Station B takes: it looks when the harness has said all it ever will.
        let link = RunnerLink::local(runner_dir.clone(), PathBuf::from("unused"));
        until("the harness to have got as far as it goes", || {
            let may = DRIP_HOLDS.lock().unwrap().get(&hold).copied();
            link.status(&key).unwrap().is_some_and(|report| {
                report.ended || may.is_some_and(|may| report.last >= u64::from(may))
            })
        })
        .await;
        publish_station_check_in(&b);
        assert!(schedule_intake_once(&b));
        schedule_queued_once(&b).await;
        schedule_recovered_once(&b).await;

        until("the harness on the runner to be stopped", || {
            link.status(&key).unwrap().is_none_or(|report| report.ended)
        })
        .await;
        until("the Mission to wait with the reason", || {
            b.missions
                .lock()
                .unwrap()
                .get(&mission_id)
                .is_some_and(|mission| {
                    mission.state == MissionState::Blocked
                        && mission.blocked_reason.as_deref()
                            == Some(crate::station::server::CLEARANCE_REASON)
                })
        })
        .await;
        assert!(!b.runs.lock().unwrap().contains_key(&mission_id));
        assert!(
            b.intake
                .audit_records()
                .unwrap()
                .iter()
                .any(|record| record.action == "agent.clearance.stop"
                    && record.target.starts_with(&mission_id)),
            "the stop is audited"
        );

        // A resume starts the harness again under the new clearance, instead of taking up the
        // stopped one, which would hold what it was launched with and be stopped again.
        let launched = |state: &DaemonState| {
            state
                .missions
                .lock()
                .unwrap()
                .operation(&mission_id)
                .and_then(|manifest| manifest.clearance)
        };
        assert_eq!(launched(&b).as_deref(), Some("field"));
        let _ = super::super::resume_mission(
            axum::extract::State(b.clone()),
            axum::extract::Path(mission_id.clone()),
            axum::Json(super::super::ResumeMission {
                message: Some("carry on".to_owned()),
                environment: BTreeMap::new(),
            }),
        )
        .await
        .unwrap_or_else(|error| panic!("resume failed: {:?}", error.1.0.error));
        assert_eq!(launched(&b).as_deref(), Some("desk"));
        assert_eq!(
            mission_state(&b, &mission_id),
            Some(MissionState::Working),
            "it runs under what its Agent may now use"
        );
        a.stopping.store(true, Ordering::Release);
        b.stopping.store(true, Ordering::Release);
    }

    /// The adopting Station never issued what the harness holds.
    #[tokio::test(flavor = "multi_thread")]
    async fn an_adopted_runs_secrets_are_masked_by_the_station_that_adopts_it() {
        const SECRET: &str = "fake-forge-token-0451";
        let root = tempfile::tempdir().unwrap();
        let registry = root.path().join("registry");
        let runner_dir = root.path().join("runner");
        let _runner = start_test_runner(&runner_dir).await;
        let field = field_theater(root.path(), &runner_dir);
        let hold = root.path().to_string_lossy().into_owned();
        DRIP_HOLDS.lock().unwrap().insert(hold.clone(), 8);
        let agents = format!(
            "[agent.007]\nhandler = \"mock-drip\"\n[agent.007.env]\n\
             AI6_DRIP_HOLD = {hold:?}\nAI6_DRIP_SAYS = \"FORGE_TOKEN\"\n"
        );
        let station = |id: &str| {
            let mut state = station(
                root.path(),
                id,
                &registry,
                "theater = \"field\"\n",
                &agents,
                Some(field.clone()),
            );
            state.station = state
                .station
                .clone()
                .into_builder()
                .loadouts(credential_loadouts())
                .build();
            state
        };
        let (a, b) = (station("station-a"), station("station-b"));
        let mut brief: Brief = serde_json::from_value(serde_json::json!({
            "title": "say every tick", "id": format!("masked-{}", std::process::id()),
            "source": "manual", "operation": "G", "agent": "007", "data": {"loadouts": ["007"]},
        }))
        .unwrap();
        // One that nobody is known to have written is given no secret.
        brief.provenance = Some(
            crate::Provenance::new(crate::Origin::Operator, &brief, "universal-exports", 1)
                .principal("person-m"),
        );
        a.intake.submit_brief(&brief).unwrap();
        let mission_id = mission_id_for_brief(&brief).unwrap().to_string();
        publish_station_check_in(&a);
        publish_station_check_in(&b);
        assert!(schedule_intake_once(&a));
        schedule_queued_once(&a).await;
        let mut seen = Vec::new();
        until("ticks on station-a", || {
            while let Some(event) = pop_event(&a, &mission_id) {
                seen.push(event);
            }
            ticks(&seen).0.len() >= 2
        })
        .await;
        let says = |event: &AgentEvent| {
            let text = event.text.as_ref();
            text.is_some_and(|text| text.contains(SECRET))
        };
        assert!(seen.iter().any(says), "the harness was given it: {seen:?}");
        go_dark(&a, &mission_id);
        publish_station_check_in(&b);
        assert!(schedule_intake_once(&b));
        schedule_queued_once(&b).await;
        schedule_recovered_once(&b).await;
        assert!(
            b.runs.lock().unwrap().contains_key(&mission_id),
            "it is adopted"
        );
        assert_eq!(
            super::super::credentials::mask(&b, &mission_id, &format!("refused: {SECRET}")),
            "refused: [redacted]"
        );
        DRIP_HOLDS.lock().unwrap().remove(&hold);
        wait_for_done(&b, &mission_id).await;
        let ledger = b.intake.run_ledger(&mission_id).unwrap().unwrap().text();
        assert!(ledger.contains("tick 60"), "{ledger}");
        assert!(!ledger.contains(SECRET), "{ledger}");
        a.stopping.store(true, Ordering::Release);
        b.stopping.store(true, Ordering::Release);
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_runner_run_of_a_station_that_goes_dark_is_adopted_by_another_without_a_second_launch()
     {
        let root = tempfile::tempdir().unwrap();
        let registry = root.path().join("registry");
        let runner_dir = root.path().join("runner");
        let _runner = start_test_runner(&runner_dir).await;
        // Both Stations reach the same runner as Theater `field`.
        let field = field_theater(root.path(), &runner_dir);
        let agents = "[agent.007]\nhandler = \"mock-drip\"\n";
        let operation = "theater = \"field\"\n";
        let a = station(
            root.path(),
            "station-a",
            &registry,
            operation,
            agents,
            Some(field.clone()),
        );
        let b = station(
            root.path(),
            "station-b",
            &registry,
            operation,
            agents,
            Some(field),
        );
        let mission_id = submit(a.intake.as_ref(), &format!("adopt-{}", std::process::id()));

        // Station A is Headquarters, places the brief on itself and starts the harness.
        publish_station_check_in(&a);
        publish_station_check_in(&b);
        assert!(schedule_intake_once(&a));
        schedule_queued_once(&a).await;
        let mut seen = Vec::new();
        until("ticks on station-a", || {
            while let Some(event) = pop_event(&a, &mission_id) {
                seen.push(event);
            }
            ticks(&seen).0.len() >= 5
        })
        .await;
        let first = run_hold(&a, &mission_id).unwrap();
        let record = a.intake.run(&first.id).unwrap().unwrap();
        let key = record
            .launch
            .as_ref()
            .and_then(|launch| launch.runner.clone())
            .expect("the runner Run is in the shared record");
        assert_eq!(record.theater.as_deref(), Some("field"));

        go_dark(&a, &mission_id);
        // What station-a took counts as seen, though the test had not read all of it yet.
        tokio::time::sleep(DRIP_INTERVAL * 2).await;
        while let Some(event) = pop_event(&a, &mission_id) {
            seen.push(event);
        }
        let link = RunnerLink::local(runner_dir.clone(), PathBuf::from("unused"));
        let at_dark = link.status(&key).unwrap().unwrap().last;
        until("the runner to keep ticking while station-a is dark", || {
            link.status(&key).unwrap().unwrap().last >= at_dark + 5
        })
        .await;

        // Station B becomes Headquarters, is handed the brief and adopts the Run.
        publish_station_check_in(&b);
        assert!(schedule_intake_once(&b));
        let lease = b.intake.leases().unwrap().pop().unwrap();
        assert_eq!(lease.station(), "station-b");
        assert_eq!(lease.meta().adopt.as_deref(), Some(first.id.as_str()));
        let adopted = run_hold(&b, &mission_id).expect("station-b holds the Run");
        assert_eq!(
            (adopted.id.as_str(), adopted.number),
            (first.id.as_str(), 1)
        );
        assert!(adopted.fence > first.fence, "station-a is fenced out");
        // The queue starts nothing for it: the adopted Mission only re-attaches.
        schedule_queued_once(&b).await;
        schedule_recovered_once(&b).await;
        assert!(
            b.runs
                .lock()
                .unwrap()
                .get(&mission_id)
                .and_then(|operation| operation.runner.as_ref().map(|r| r.key.clone()))
                == Some(key.clone()),
            "station-b re-attached to the same runner Run"
        );

        let mut replayed = Vec::new();
        until("the rest of the Run on station-b", || {
            while let Some(event) = pop_event(&b, &mission_id) {
                replayed.push(event);
            }
            ticks(&replayed).1
        })
        .await;
        wait_for_done(&b, &mission_id).await;
        let (before, _) = ticks(&seen);
        let (after, completed) = ticks(&replayed);
        assert!(completed);
        let last_before = *before.last().unwrap();
        assert!(
            after[0] >= last_before && after[0] <= last_before + 1,
            "the replay starts after the last tick station-a took ({last_before}): {after:?}"
        );
        assert_eq!(after, (after[0]..=DRIP_TICKS).collect::<Vec<_>>());

        // One harness ran from start to end: nothing was launched again.
        let launched = std::fs::read_dir(runner_dir.join("runs")).unwrap().count();
        assert_eq!(launched, 1, "the runner kept one Run");
        assert!(link.status(&key).unwrap().unwrap().ended);
        let record = b.intake.run(&first.id).unwrap().unwrap();
        assert_eq!(record.station, "station-b");
        assert_eq!(record.status, RunStatus::Ended);
        // The Run ended by itself, so no later cancel has a runner Run to stop and confirm.
        assert_eq!(
            b.missions
                .lock()
                .unwrap()
                .operation(&mission_id)
                .and_then(|manifest| manifest.runner),
            None,
            "a Run that ended normally leaves no runner key on its Mission"
        );
        // The adopting Station checked the Run's gate through the runner before it went on.
        #[cfg(feature = "cables-mcp")]
        assert!(
            b.intake
                .timeline_events("G")
                .unwrap()
                .iter()
                .any(|event| event.kind == "run"
                    && event.action == "gate-checked"
                    && event.run.as_deref() == Some(first.id.as_str())),
            "the re-attach was checked through the runner's relay"
        );
        a.stopping.store(true, Ordering::Release);
        b.stopping.store(true, Ordering::Release);
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_run_lost_with_its_station_is_tried_again_elsewhere_from_its_checkpoint() {
        let root = tempfile::tempdir().unwrap();
        let registry = root.path().join("registry");
        let operation = "workspace = { provider = \"mock-safehouse\", settings = { checkpoint_remote = \"https://git.example.invalid/team/g\", checkpoint_secs = 1 } }\n";
        // Each Station posts 007 on its own handler, so the runs get distinct provider IDs.
        let a = station(
            root.path(),
            "station-a",
            &registry,
            operation,
            "[agent.007]\nhandler = \"mock-agent\"\n",
            None,
        );
        let b = station(
            root.path(),
            "station-b",
            &registry,
            operation,
            "[agent.007]\nhandler = \"mock-recorder\"\n",
            None,
        );
        let mission_id = submit(a.intake.as_ref(), &format!("retry-{}", std::process::id()));
        publish_station_check_in(&a);
        publish_station_check_in(&b);
        assert!(schedule_intake_once(&a));
        schedule_queued_once(&a).await;
        wait_for_state(&a, &mission_id, MissionState::Blocked).await;
        let first = run_hold(&a, &mission_id).unwrap();
        assert_eq!(first.number, 1);
        let handle = |id: &str| a.intake.run(id).unwrap().unwrap().handle;
        assert_eq!(handle(&first.id), Some(format!("{mission_id}.1")));

        // What the Run did and where its work is saved reach the shared record.
        until("station-a's notes", || {
            a.intake
                .run(&first.id)
                .unwrap()
                .is_some_and(|record| record.recent == ["blocked"])
        })
        .await;
        checkpoint_due(&a);
        until("station-a's checkpoint", || {
            a.intake
                .run(&first.id)
                .unwrap()
                .is_some_and(|record| record.checkpoint.is_some())
        })
        .await;
        let saved = a
            .intake
            .run(&first.id)
            .unwrap()
            .unwrap()
            .checkpoint
            .unwrap();
        assert_eq!(saved.remote, "https://git.example.invalid/team/g");

        // Station A was also the Theater: nothing can re-attach, so the Run is lost and
        // the brief goes to Station B as a second run.
        go_dark(&a, &mission_id);
        publish_station_check_in(&b);
        assert!(schedule_intake_once(&b));
        let lost = b.intake.run(&first.id).unwrap().unwrap();
        assert_eq!(lost.status, RunStatus::Lost);
        let reason = lost.lost.clone().unwrap();
        assert!(
            reason.contains("Station \"station-a\" went dark with Theater \"local\"")
                && reason.contains("own host"),
            "{reason}"
        );
        // The lost Run no longer reports work: its Mission is queued for another run.
        assert_eq!(
            lost.result.as_ref().map(|r| r.state.as_str()),
            Some("queued")
        );
        let lease = b.intake.leases().unwrap().pop().unwrap();
        assert_eq!((lease.station(), lease.number()), ("station-b", 2));
        assert!(lease.meta().adopt.is_none());

        schedule_queued_once(&b).await;
        wait_for_state(&b, &mission_id, MissionState::Blocked).await;
        let second = run_hold(&b, &mission_id).unwrap();
        assert_eq!(second.number, 2);
        assert_eq!(handle(&second.id), Some(format!("{mission_id}.2")));
        let record = b.intake.run(&second.id).unwrap().unwrap();
        assert_eq!(
            (record.number, record.predecessor.as_deref()),
            (2, Some(first.id.as_str()))
        );
        assert_eq!(record.station, "station-b");
        let opened = SAFE_HOUSE_OPENS
            .lock()
            .unwrap()
            .iter()
            .filter(|(mission, _)| *mission == mission_id)
            .map(|(_, checkpoint)| checkpoint.clone())
            .collect::<Vec<_>>();
        assert_eq!(opened, [None, Some(saved.clone())]);
        let started = RECORDED_STARTS
            .lock()
            .unwrap()
            .iter()
            .find(|start| start.mission_id.as_str() == mission_id)
            .cloned()
            .expect("station-b started the second attempt");
        let hand_off = started
            .initial_context
            .iter()
            .find(|text| text.starts_with("This Mission continues run 1, which was lost"))
            .expect("the second attempt is briefed on the first");
        assert!(hand_off.contains(&reason), "{hand_off}");
        assert!(hand_off.contains(&saved.branch), "{hand_off}");
        assert!(hand_off.contains("starts from it"), "{hand_off}");
        assert!(hand_off.ends_with("- blocked"), "{hand_off}");
        a.stopping.store(true, Ordering::Release);
        b.stopping.store(true, Ordering::Release);
    }

    /// Station `id` of an Operation that checkpoints to the name `origin`, whose record names
    /// `repository` when there is one.
    fn saving_to_origin(
        root: &Path,
        id: &str,
        registry: &Path,
        handler: &str,
        repository: Option<&str>,
    ) -> DaemonState {
        let address = repository.map_or(String::new(), |address| {
            format!("repository = {address:?}\n")
        });
        station(
            root,
            id,
            registry,
            &format!(
                "{address}workspace = {{ provider = \"mock-safehouse\", settings = {{ \
                 checkpoint_remote = \"origin\", checkpoint_secs = 1 }} }}\n"
            ),
            &format!("[agent.007]\nhandler = \"{handler}\"\n"),
            None,
        )
    }

    const REPOSITORY: &str = "ssh://git@git.example.invalid/team/g";

    #[tokio::test(flavor = "multi_thread")]
    async fn work_with_no_address_to_save_to_is_told_once_and_saved_when_one_is_set() {
        let root = tempfile::tempdir().unwrap();
        let registry = root.path().join("registry");
        let mut a = saving_to_origin(root.path(), "station-a", &registry, "mock-agent", None);
        let mission_id = submit(
            a.intake.as_ref(),
            &format!("unsaved-{}", std::process::id()),
        );
        publish_station_check_in(&a);
        assert!(schedule_intake_once(&a));
        schedule_queued_once(&a).await;
        wait_for_state(&a, &mission_id, MissionState::Blocked).await;
        let run = run_hold(&a, &mission_id).unwrap();
        for _ in 0..3 {
            checkpoint_due(&a);
        }
        let told: Vec<String> = a
            .intake
            .timeline_events("G")
            .unwrap()
            .into_iter()
            .filter(|event| event.action == "safe-house.not-checkpointed")
            .map(|event| format!("{:?}", event.detail))
            .collect();
        assert_eq!(told.len(), 1, "{told:?}");
        assert!(told[0].contains("set its `repository`"), "{told:?}");
        let checkpoint = |state: &DaemonState| {
            let record = state.intake.run(&run.id).unwrap().unwrap();
            record.checkpoint
        };
        assert_eq!(checkpoint(&a), None);

        // A person sets the address: the Run that is on is saved there, with no restart.
        let named = saving_to_origin(
            root.path(),
            "station-a",
            &registry,
            "mock-agent",
            Some(REPOSITORY),
        );
        a.roster = named.roster.clone();
        checkpoint_due(&a);
        until("the checkpoint", || checkpoint(&a).is_some()).await;
        assert_eq!(checkpoint(&a).unwrap().remote, REPOSITORY);
        a.stopping.store(true, Ordering::Release);
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_checkpoint_an_older_build_recorded_by_name_is_continued_at_the_operations_address() {
        let root = tempfile::tempdir().unwrap();
        let registry = root.path().join("registry");
        let address = Some(REPOSITORY);
        let a = saving_to_origin(root.path(), "station-a", &registry, "mock-agent", address);
        let b = saving_to_origin(
            root.path(),
            "station-b",
            &registry,
            "mock-recorder",
            address,
        );
        let mission_id = submit(a.intake.as_ref(), &format!("older-{}", std::process::id()));
        publish_station_check_in(&a);
        publish_station_check_in(&b);
        assert!(schedule_intake_once(&a));
        schedule_queued_once(&a).await;
        wait_for_state(&a, &mission_id, MissionState::Blocked).await;
        let run = run_hold(&a, &mission_id).unwrap();
        let saved = SafeHouseCheckpoint {
            remote: "origin".to_owned(),
            branch: "the-branch".to_owned(),
            commit: "the-commit".to_owned(),
            base: None,
        };
        save_checkpoint(&a, &run, saved.clone());
        go_dark(&a, &mission_id);
        publish_station_check_in(&b);
        assert!(schedule_intake_once(&b));
        schedule_queued_once(&b).await;
        wait_for_state(&b, &mission_id, MissionState::Blocked).await;
        let opened = SAFE_HOUSE_OPENS
            .lock()
            .unwrap()
            .iter()
            .rfind(|(mission, _)| *mission == mission_id)
            .and_then(|(_, checkpoint)| checkpoint.clone());
        let expected = SafeHouseCheckpoint {
            remote: REPOSITORY.to_owned(),
            ..saved
        };
        assert_eq!(opened, Some(expected));
        a.stopping.store(true, Ordering::Release);
        b.stopping.store(true, Ordering::Release);
    }

    /// The context the latest start of `mission_id` was given.
    fn latest_context(mission_id: &str) -> Vec<String> {
        RECORDED_STARTS
            .lock()
            .unwrap()
            .iter()
            .rev()
            .find(|start| start.mission_id.as_str() == mission_id)
            .map(|start| start.initial_context.clone())
            .unwrap_or_default()
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_run_lost_with_its_station_continues_on_another_from_its_ledger_and_says_what_did_not_carry()
     {
        let root = tempfile::tempdir().unwrap();
        let registry = root.path().join("registry");
        let a = station(
            root.path(),
            "station-a",
            &registry,
            "",
            "[agent.007]\nhandler = \"mock-drip\"\n",
            None,
        );
        let b = station(
            root.path(),
            "station-b",
            &registry,
            "",
            "[agent.007]\nhandler = \"mock-recorder\"\n",
            None,
        );
        let mission_id = submit(
            a.intake.as_ref(),
            &format!("dark-ledger-{}", std::process::id()),
        );
        publish_station_check_in(&a);
        publish_station_check_in(&b);
        assert!(schedule_intake_once(&a));
        schedule_queued_once(&a).await;
        let mut seen = Vec::new();
        until("ticks said by station-a's Run", || {
            while let Some(event) = pop_event(&a, &mission_id) {
                seen.push(event);
            }
            ticks(&seen).0.len() >= 3
        })
        .await;
        let first = run_hold(&a, &mission_id).unwrap();
        // What the Run said reaches the shared ledger, then the Station dies with the rest of it.
        until("station-a's ledger to hold its ticks", || {
            a.ledgers.flush(&a, &mission_id, true);
            a.intake
                .run_ledger(&mission_id)
                .unwrap()
                .is_some_and(|ledger| ledger.lines.iter().any(|line| line.contains("tick 3")))
        })
        .await;
        go_dark(&a, &mission_id);
        publish_station_check_in(&b);
        assert!(schedule_intake_once(&b));
        let lost = b.intake.run(&first.id).unwrap().unwrap();
        assert_eq!(lost.status, RunStatus::Lost);

        // Station B starts the Mission's next Run from the ledger Station A kept.
        schedule_queued_once(&b).await;
        until("station-b's start", || {
            RECORDED_STARTS
                .lock()
                .unwrap()
                .iter()
                .any(|start| start.mission_id.as_str() == mission_id)
        })
        .await;
        let second = run_hold(&b, &mission_id).unwrap();
        assert_eq!(second.number, 2);
        let context = latest_context(&mission_id);
        assert!(
            context.iter().any(|text| text
                .lines()
                .any(|line| line.starts_with('|') && line.contains("tick 3"))),
            "what Station A's Run said is quoted: {context:?}"
        );
        let note = context
            .iter()
            .find(|text| text.starts_with("The history above is what this Mission's earlier Runs"))
            .unwrap_or_else(|| panic!("the history is introduced: {context:?}"));
        assert!(
            note.contains("Not carried over:") && note.contains("replayed_as_prompt"),
            "the Run is told what did not carry: {note}"
        );
        let said = b
            .intake
            .timeline_events("G")
            .unwrap()
            .into_iter()
            .find(|event| event.kind == "ledger" && event.action == "seeded")
            .expect("the timeline says the Run started from the ledger");
        assert!(
            said.detail[crate::TimelineDetailKey::Detail]
                .contains("not carried: replayed_as_prompt"),
            "{said:?}"
        );
        a.stopping.store(true, Ordering::Release);
        b.stopping.store(true, Ordering::Release);
    }

    #[tokio::test]
    async fn a_run_lost_with_its_station_is_filed_failed_when_its_operation_says_so() {
        let root = tempfile::tempdir().unwrap();
        let registry = root.path().join("registry");
        let operation = "on_lost = \"fail\"\n";
        let agents = "[agent.007]\nhandler = \"mock-agent\"\n";
        let a = station(root.path(), "station-a", &registry, operation, agents, None);
        let b = station(root.path(), "station-b", &registry, operation, agents, None);
        let mission_id = submit(a.intake.as_ref(), &format!("fail-{}", std::process::id()));
        publish_station_check_in(&a);
        publish_station_check_in(&b);
        assert!(schedule_intake_once(&a));
        schedule_queued_once(&a).await;
        wait_for_state(&a, &mission_id, MissionState::Blocked).await;
        let first = run_hold(&a, &mission_id).unwrap();

        go_dark(&a, &mission_id);
        publish_station_check_in(&b);
        assert!(schedule_intake_once(&b));
        let lost = b.intake.run(&first.id).unwrap().unwrap();
        assert_eq!(lost.status, RunStatus::Lost);
        // Filed failed: the Run reports it, not `working` or `queued` for a run that will not come.
        assert_eq!(
            lost.result.as_ref().map(|r| r.state.as_str()),
            Some("failed")
        );
        assert!(b.intake.leases().unwrap().is_empty());
    }

    /// Pops `mission_id`'s events on `state` until it completes, and answers its ticks.
    async fn finish(state: &DaemonState, mission_id: &str) -> Vec<u32> {
        let mut events = Vec::new();
        until("the Run completes", || {
            while let Some(event) = pop_event(state, mission_id) {
                events.push(event);
            }
            ticks(&events).1
        })
        .await;
        wait_for_done(state, mission_id).await;
        ticks(&events).0
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_runner_that_dies_under_a_live_station_loses_its_run_and_the_mission_is_tried_again()
    {
        let root = tempfile::tempdir().unwrap();
        let registry = root.path().join("registry");
        let runner_dir = root.path().join("runner");
        let _runner = start_test_runner(&runner_dir).await;
        let a = station(
            root.path(),
            "station-a",
            &registry,
            "theater = \"field\"\nlost_after_secs = 1\n",
            "[agent.007]\nhandler = \"mock-drip\"\n",
            Some(field_theater(root.path(), &runner_dir)),
        );
        let mission_id = submit(
            a.intake.as_ref(),
            &format!("runner-loss-{}", std::process::id()),
        );
        publish_station_check_in(&a);
        assert!(schedule_intake_once(&a));
        schedule_queued_once(&a).await;
        let mut seen = Vec::new();
        until("ticks before the runner dies", || {
            while let Some(event) = pop_event(&a, &mission_id) {
                seen.push(event);
            }
            ticks(&seen).0.len() >= 3
        })
        .await;
        let first = run_hold(&a, &mission_id).unwrap();

        // The runner dies and the Station lives: it waits out the grace, probes, gives up.
        let saved = kill_runner(&runner_dir);
        until("the Mission handed back", || {
            mission_state(&a, &mission_id) == Some(MissionState::Abandoned)
        })
        .await;
        let lost = a.intake.run(&first.id).unwrap().unwrap();
        assert_eq!(lost.status, RunStatus::Lost);
        let reason = lost.lost.clone().unwrap();
        assert!(reason.contains("out of reach for 1s"), "{reason}");
        assert!(
            lost.recent
                .iter()
                .any(|line| line.starts_with("text: tick")),
            "its last events are kept for the next run: {:?}",
            lost.recent
        );
        assert!(!a.runs.lock().unwrap().contains_key(&mission_id));
        while let Some(event) = pop_event(&a, &mission_id) {
            seen.push(event);
        }
        assert!(
            seen.iter()
                .any(|event| event.kind == "lost" && event.text.as_deref() == Some(&reason)),
            "the operator is told why"
        );
        assert!(a.intake.leases().unwrap().is_empty(), "the brief went back");
        assert_eq!(a.intake.list_new().unwrap().len(), 1);

        // The runner answers again; Headquarters posts the brief anew as a second run.
        fs::write(runner_dir.join("runner.json"), saved).unwrap();
        publish_station_check_in(&a);
        assert!(schedule_intake_once(&a));
        let lease = a.intake.leases().unwrap().pop().unwrap();
        assert_eq!((lease.station(), lease.number()), ("station-a", 2));
        schedule_queued_once(&a).await;
        let second = run_hold(&a, &mission_id).expect("the second attempt holds a Run");
        let record = a.intake.run(&second.id).unwrap().unwrap();
        assert_eq!(
            (record.number, record.predecessor.as_deref()),
            (2, Some(first.id.as_str()))
        );
        let hand_off = latest_hand_off(&mission_id).expect("the second attempt is briefed");
        assert!(hand_off.contains(&reason), "{hand_off}");
        assert!(hand_off.contains("- text: tick"), "{hand_off}");
        // What the first Run said went into the ledger as it ran, not only the prompts.
        let ledger = a
            .intake
            .run_ledger(&mission_id)
            .unwrap()
            .expect("the Mission has a ledger");
        assert!(
            ledger
                .lines
                .iter()
                .any(|line| line.contains("agent_message_chunk") && line.contains("tick")),
            "{:?}",
            ledger.lines
        );
        // The second attempt starts from the Mission's ledger too: the first Run's events,
        // replayed and quoted, and the timeline says so.
        let seeded = RECORDED_STARTS
            .lock()
            .unwrap()
            .iter()
            .rev()
            .find(|start| start.mission_id.as_str() == mission_id.as_str())
            .map(|start| start.initial_context.clone())
            .unwrap();
        assert!(
            seeded.iter().any(|text| text
                .lines()
                .any(|line| line.starts_with('|') && line.contains("tick"))),
            "{seeded:?}"
        );
        assert!(
            seeded
                .iter()
                .any(|text| text
                    .starts_with("The history above is what this Mission's earlier Runs")),
            "{seeded:?}"
        );
        assert_eq!(finish(&a, &mission_id).await.len(), DRIP_TICKS as usize);
        a.stopping.store(true, Ordering::Release);
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_station_that_adopts_a_run_whose_runner_is_gone_gives_it_up_instead_of_waiting() {
        let root = tempfile::tempdir().unwrap();
        let registry = root.path().join("registry");
        let runner_dir = root.path().join("runner");
        let _runner = start_test_runner(&runner_dir).await;
        let operation = "theater = \"field\"\nlost_after_secs = 1\n";
        let agents = "[agent.007]\nhandler = \"mock-drip\"\n";
        let [a, b] = ["station-a", "station-b"].map(|id| {
            station(
                root.path(),
                id,
                &registry,
                operation,
                agents,
                Some(field_theater(root.path(), &runner_dir)),
            )
        });
        let mission_id = submit(
            a.intake.as_ref(),
            &format!("adopt-loss-{}", std::process::id()),
        );
        publish_station_check_in(&a);
        publish_station_check_in(&b);
        assert!(schedule_intake_once(&a));
        schedule_queued_once(&a).await;
        let mut seen = Vec::new();
        until("ticks on station-a", || {
            while let Some(event) = pop_event(&a, &mission_id) {
                seen.push(event);
            }
            ticks(&seen).0.len() >= 3
        })
        .await;
        let first = run_hold(&a, &mission_id).unwrap();

        // Station A goes dark and its runner dies with it; Station B adopts the Run.
        go_dark(&a, &mission_id);
        let saved = kill_runner(&runner_dir);
        publish_station_check_in(&b);
        assert!(schedule_intake_once(&b));
        assert_eq!(run_hold(&b, &mission_id).unwrap().id, first.id);

        // The re-attach fails; the next try waits the first backoff, not a fixed 5 s loop.
        let tried = tokio::time::Instant::now();
        schedule_recovered_once(&b).await;
        let retry_at = b.retry_after.lock().unwrap().get(&mission_id).copied();
        assert!(
            retry_at.is_some_and(|at| at >= tried + Duration::from_secs(4)),
            "{retry_at:?}"
        );
        assert_eq!(mission_state(&b, &mission_id), Some(MissionState::Blocked));

        // Past the grace, a failed try probes the runner, finds it gone and gives up.
        tokio::time::sleep(Duration::from_millis(1_100)).await;
        b.retry_after.lock().unwrap().clear();
        schedule_recovered_once(&b).await;
        let lost = b.intake.run(&first.id).unwrap().unwrap();
        assert_eq!(lost.status, RunStatus::Lost);
        let reason = lost.lost.clone().unwrap();
        assert!(
            reason.contains("could not be re-attached for 1s"),
            "{reason}"
        );
        assert_eq!(
            mission_state(&b, &mission_id),
            Some(MissionState::Abandoned)
        );
        assert!(!b.startup_recovery.lock().unwrap().contains(&mission_id));
        assert_eq!(b.intake.list_new().unwrap().len(), 1, "the brief went back");
        while pop_event(&b, &mission_id).is_some() {}

        // With its runner back, the Mission runs again as a second run on Station B.
        fs::write(runner_dir.join("runner.json"), saved).unwrap();
        publish_station_check_in(&b);
        assert!(schedule_intake_once(&b));
        let lease = b.intake.leases().unwrap().pop().unwrap();
        assert_eq!((lease.station(), lease.number()), ("station-b", 2));
        schedule_queued_once(&b).await;
        let second = run_hold(&b, &mission_id).expect("the second attempt holds a Run");
        let record = b.intake.run(&second.id).unwrap().unwrap();
        assert_eq!(
            (record.number, record.predecessor.as_deref()),
            (2, Some(first.id.as_str()))
        );
        assert!(
            latest_hand_off(&mission_id).is_some_and(|hand_off| hand_off.contains(&reason)),
            "the second attempt is briefed on the first"
        );
        assert_eq!(finish(&b, &mission_id).await.len(), DRIP_TICKS as usize);
        a.stopping.store(true, Ordering::Release);
        b.stopping.store(true, Ordering::Release);
    }

    #[cfg(feature = "cables-mcp")]
    #[cfg(unix)]
    #[test]
    fn the_probe_script_reaches_an_endpoint_with_curl_or_nc_and_says_when_it_has_neither() {
        use std::io::{Read, Write};
        use std::process::{Command, Stdio};

        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let served = std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let mut request = [0_u8; 2048];
            let read = stream.read(&mut request).unwrap();
            stream
                .write_all(b"HTTP/1.1 200 OK\r\ncontent-length: 0\r\nconnection: close\r\n\r\n")
                .unwrap();
            String::from_utf8_lossy(&request[..read]).into_owned()
        });
        let run = |path: Option<&str>| {
            let script = forward_probe(port, "bearer-secret", Duration::from_secs(5));
            let mut shell = Command::new("/bin/sh");
            shell
                .arg("-s")
                .stdin(Stdio::piped())
                .stdout(Stdio::piped())
                .stderr(Stdio::null());
            if let Some(path) = path {
                shell.env("PATH", path);
            }
            let mut child = shell.spawn().unwrap();
            child
                .stdin
                .take()
                .unwrap()
                .write_all(script.as_bytes())
                .unwrap();
            let output = child.wait_with_output().unwrap();
            String::from_utf8_lossy(&output.stdout).into_owned()
        };

        // With no `curl` or `nc` on the path the script says it cannot probe.
        let bare = run(Some(""));
        assert!(bare.starts_with(NO_PROBE), "{bare:?}");
        assert!(matches!(
            read_probe(Some(0), &bare, port),
            Err(Probe::Unprobeable(_))
        ));

        // Otherwise it reaches the endpoint, the bearer on the request and not in a process list.
        let said = run(None);
        if said.starts_with(NO_PROBE) {
            // A host with neither tool cannot show the rest.
            drop(std::net::TcpStream::connect(("127.0.0.1", port)));
            let _ = served.join();
            return;
        }
        assert!(read_probe(Some(0), &said, port).is_ok(), "{said:?}");
        let request = served.join().unwrap();
        assert!(request.contains("Bearer bearer-secret"), "{request}");
        assert!(request.contains("\"method\":\"initialize\""), "{request}");
    }

    #[cfg(feature = "cables-mcp")]
    #[test]
    fn a_probe_answer_is_told_from_a_down_gate_and_from_no_way_to_probe() {
        assert!(read_probe(Some(0), "HTTP 200\n", 1).is_ok());
        assert!(read_probe(Some(0), "HTTP/1.1 200 OK\n", 1).is_ok());
        for down in ["HTTP 000", "HTTP 503", "", "HTTP/1.1 401 Unauthorized"] {
            assert!(
                matches!(read_probe(Some(0), down, 1), Err(Probe::Down(_))),
                "{down}"
            );
        }
        assert!(matches!(
            read_probe(Some(1), "HTTP 200", 1),
            Err(Probe::Down(_))
        ));
        assert!(matches!(
            read_probe(Some(0), "NOPROBE\n", 1),
            Err(Probe::Unprobeable(_))
        ));
    }

    #[tokio::test]
    async fn a_run_given_up_with_no_brief_to_queue_again_reports_its_mission_failed() {
        let root = tempfile::tempdir().unwrap();
        let registry = root.path().join("registry");
        let agents = "[agent.007]\nhandler = \"mock-agent\"\n";
        let a = station(root.path(), "station-a", &registry, "", agents, None);
        let mission_id = submit(
            a.intake.as_ref(),
            &format!("nobrief-{}", std::process::id()),
        );
        publish_station_check_in(&a);
        assert!(schedule_intake_once(&a));
        schedule_queued_once(&a).await;
        wait_for_state(&a, &mission_id, MissionState::Blocked).await;
        let first = run_hold(&a, &mission_id).unwrap();
        // Its brief is filed, so nothing is left to queue again.
        for lease in a.intake.leases().unwrap() {
            let brief = a.intake.read_claimed(lease.key()).unwrap().unwrap();
            a.intake
                .finish(
                    &brief,
                    &crate::MissionOutcome::bare(false),
                    false,
                    None,
                    Some(lease.station()),
                )
                .unwrap();
        }

        give_up(&a, &mission_id, None, "its harness exited with code 3");
        let run = a.intake.run(&first.id).unwrap().unwrap();
        assert_eq!(run.status, RunStatus::Lost);
        assert_eq!(run.result.unwrap().state, MissionState::Failed);
        assert_eq!(
            run.ended_by,
            Some(RunEnd::exit_code(3)),
            "the Run record says how the harness ended"
        );
        assert!(
            run.last_activity_at.is_some(),
            "and when it was last seen active"
        );
        let lost = a
            .intake
            .timeline_events("G")
            .unwrap()
            .into_iter()
            .find(|event| event.kind == "run" && event.action == "lost")
            .expect("the Mission's timeline has the loss");
        assert_eq!(lost.run.as_deref(), Some(first.id.as_str()));
        assert_eq!(lost.detail[TimelineDetailKey::Kind], "exit-code 3");
        assert!(lost.detail[TimelineDetailKey::Reason].contains("code 3"));
        a.stopping.store(true, Ordering::Release);
    }

    #[tokio::test]
    async fn a_mission_that_finishes_ends_the_earlier_runs_a_loss_left_queued() {
        let root = tempfile::tempdir().unwrap();
        let registry = root.path().join("registry");
        let agents = "[agent.007]\nhandler = \"mock-agent\"\n";
        let a = station(root.path(), "station-a", &registry, "", agents, None);
        let mission_id = submit(
            a.intake.as_ref(),
            &format!("earlier-{}", std::process::id()),
        );
        // An earlier run was lost with its Station and the Mission queued again.
        a.intake
            .open_run(
                crate::NewRun::builder("earlier-run", &mission_id, "station-x")
                    .operation("G")
                    .number(1, None)
                    .build(),
                Duration::from_millis(1),
            )
            .unwrap();
        std::thread::sleep(Duration::from_millis(20));
        a.intake.lose_run("earlier-run", "gone dark").unwrap();
        assert_eq!(
            a.intake
                .run("earlier-run")
                .unwrap()
                .unwrap()
                .result
                .unwrap()
                .state,
            MissionState::Queued
        );

        publish_station_check_in(&a);
        assert!(schedule_intake_once(&a));
        schedule_queued_once(&a).await;
        wait_for_state(&a, &mission_id, MissionState::Blocked).await;
        let second = run_hold(&a, &mission_id).unwrap();
        assert_eq!(second.number, 2);
        a.missions
            .lock()
            .unwrap()
            .transition(&mission_id, MissionState::Failed)
            .unwrap();
        super::super::sync_run_record(&a, &mission_id);

        let earlier = a
            .intake
            .run("earlier-run")
            .unwrap()
            .unwrap()
            .result
            .unwrap();
        assert_eq!(
            earlier.state,
            MissionState::Abandoned,
            "no Run is left reporting `queued`"
        );
        let last = a.intake.run(&second.id).unwrap().unwrap().result.unwrap();
        assert_eq!(last.state, MissionState::Failed);
        a.stopping.store(true, Ordering::Release);
    }

    #[test]
    fn an_operation_that_fails_lost_work_files_the_brief() {
        let fail = Extraction::Lost {
            on_lost: OnLost::Fail,
        };
        assert_eq!(fail.max_runs(3), Some(0));
        let retry = Extraction::Lost {
            on_lost: OnLost::Retry,
        };
        assert_eq!(retry.max_runs(3), Some(3));
        assert_eq!(Extraction::Wait.max_runs(3), None);
        assert_eq!(Extraction::HandedOver.max_runs(3), None);
    }

    #[test]
    fn notes_keep_the_last_events_once_each() {
        let event = |kind: &str, text: Option<&str>, tools: &[&str]| AgentEvent {
            kind: kind.to_owned(),
            text: text.map(str::to_owned),
            data: None,
            limit: None,
            tools: tools.iter().map(|tool| (*tool).to_owned()).collect(),
            report: None,
        };
        let mut notes = Notes::default();
        notes.record(&event("text", Some("  editing\n the   par"), &[]));
        notes.record(&event("text", Some("ser "), &[]));
        notes.record(&event("completed", Some("editing the parser"), &[]));
        notes.record(&event("tool", None, &["Edit", "Bash"]));
        notes.record(&event("blocked", None, &[]));
        notes.record(&event("system", None, &[]));
        assert_eq!(
            notes.lines,
            ["text: editing the parser", "tool: Edit, Bash", "blocked"]
        );
        for index in 0..20 {
            notes.record(&event("notice", Some(&format!("line {index}")), &[]));
        }
        assert_eq!(notes.lines.len(), 20);
        assert_eq!(notes.lines[0], "notice: line 0");
        let limits = RunLimits {
            recent_events: crate::bounds::Limit::at(2),
            ..RunLimits::default()
        };
        let mut short = Notes::new(&limits);
        for index in 0..5 {
            short.record(&event("notice", Some(&format!("line {index}")), &[]));
        }
        assert_eq!(short.lines, ["notice: line 3", "notice: line 4"]);
        let mut cut = Notes::new(&RunLimits {
            recent_event_chars: crate::bounds::Limit::at(12),
            ..RunLimits::default()
        });
        for piece in ["A long ", "answer ", "that goes on"] {
            cut.record(&event("text", Some(piece), &[]));
        }
        cut.record(&event("completed", Some("A long answer that goes on"), &[]));
        assert_eq!(cut.lines, ["text: A long"]);
    }

    #[tokio::test]
    async fn a_mission_verifying_past_the_limit_on_a_live_station_files_one_report() {
        use super::super::lease_tests::left_behind;
        use crate::bounds::TimeLimit;
        use crate::directorates::registry::charges::{ChargeLogEntry, ChargeUpdate};
        use crate::directorates::registry::limits::RegistryLimits;
        use crate::directorates::registry::reports::ReportFilter;
        use crate::directorates::registry::runs::RunResult;

        let root = tempfile::tempdir().unwrap();
        let mut state = super::super::placement_tests::empty_book(root.path(), "");
        let registry = |after: TimeLimit| -> Arc<FileRegistry> {
            let mut limits = RegistryLimits::default();
            limits.stations.verifying_report_after = after;
            Arc::new(
                FileRegistry::builder(root.path().join("registry"))
                    .limits(limits)
                    .build(),
            )
        };
        state.intake = registry(TimeLimit::secs(3_600));
        let key = left_behind(
            &state,
            "stuck",
            RunResult::new(MissionState::Verifying),
            false,
        );
        // The Station that holds it is up: it checks in, so it is not gone.
        state.intake.check_in("away", Default::default()).unwrap();
        let charge = state
            .intake
            .claim_charge("operation:G", "0014", "away", Duration::from_secs(600))
            .unwrap();
        state
            .intake
            .update_charge(
                "operation:G",
                "away",
                charge.fence,
                None,
                ChargeUpdate::default().log(
                    ChargeLogEntry::new(
                        "turn",
                        "woke for verifying; the turn ended completed. It said: the tool host is unavailable",
                        1.0,
                    )
                    .by("0014"),
                ),
            )
            .unwrap();
        let reports = |state: &DaemonState| {
            state
                .intake
                .reports(&ReportFilter::default())
                .unwrap()
                .into_iter()
                .filter(|report| report.kind == "verifying_stuck")
                .collect::<Vec<_>>()
        };

        // Verifying for less than the setting says.
        schedule_intake_once(&state);
        assert!(reports(&state).is_empty());

        state.intake = registry(TimeLimit::secs(0));
        schedule_intake_once(&state);
        let found = reports(&state);
        assert_eq!(found.len(), 1, "{found:?}");
        let text = &found[0].text;
        assert!(found[0].title.contains(&key), "{}", found[0].title);
        assert!(text.contains("verifying since"), "{text}");
        assert!(text.contains("the tool host is unavailable"), "{text}");
        assert!(text.contains("0014"), "{text}");
        schedule_intake_once(&state);
        assert_eq!(reports(&state).len(), 1, "one Report for the Mission");
        let filed = state.intake.filed_brief(&key).unwrap().unwrap();
        assert_eq!(
            filed.state,
            crate::BriefState::Claimed,
            "never failed by the report"
        );

        // And `none` files none.
        let other = left_behind(
            &state,
            "never",
            RunResult::new(MissionState::Verifying),
            false,
        );
        state.intake = registry(TimeLimit::UNBOUNDED);
        schedule_intake_once(&state);
        assert_eq!(reports(&state).len(), 1, "{other} was not reported");
        state
            .stopping
            .store(true, std::sync::atomic::Ordering::Release);
    }
}
