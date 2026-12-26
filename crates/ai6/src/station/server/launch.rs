//! Where and how a Run's harness is launched: the plan, the Theater link, the forwards and the terminal.

use super::*;

/// How many of this Station's running Runs are on each Theater, from their Registry
/// records.
pub(super) fn runs_by_theater(state: &DaemonState) -> BTreeMap<String, usize> {
    let running = state
        .runs
        .lock()
        .map(|runs| runs.keys().cloned().collect::<Vec<_>>())
        .unwrap_or_default();
    let mut counts = BTreeMap::new();
    for mission_id in running {
        let theater = run_hold(state, &mission_id)
            .and_then(|hold| state.intake.run(&hold.id).ok().flatten())
            .and_then(|record| record.theater);
        if let Some(theater) = theater {
            *counts.entry(theater).or_default() += 1;
        }
    }
    counts
}

/// The Theater an Operation's Runs run in when that Theater is this Station's own host:
/// the Operation's `theater`, or `local` when it names none. `None` when the named Theater
/// is not reached with local access, so this Station cannot run the Operation itself.
pub(super) fn local_theater_of(
    theaters: &Theaters,
    operation: &roster::Operation,
) -> Option<String> {
    let id = operation.theater.as_deref().unwrap_or(LOCAL_THEATER);
    theaters
        .find(id)
        .filter(|theater| theater.access == TheaterAccess::Local)
        .map(|theater| theater.id)
}

/// Where a Run runs and how, decided from the Theater's capabilities.
pub(super) struct LaunchPlan {
    pub(super) theater_id: String,
    pub(super) mode: ExecutionMode,
    /// Why automatic placement chose remote hands, if it did.
    pub(super) auto_reason: Option<String>,
    /// The Theater is the Station's own host.
    pub(super) own_host: bool,
    /// The Mission's working directory on a Theater other than the Station's own host, or
    /// in remote-hands mode.
    pub(super) root: Option<String>,
    /// The Theater as this Station publishes it.
    summary: crate::directorates::m::theaters::TheaterSummary,
}

impl LaunchPlan {
    /// Why an Agent with `handler` cannot start here: the Theater's requirements are unmet
    /// or, in field mode, its harness is missing there.
    pub(super) fn refuses(&self, handler: Option<&str>) -> Option<String> {
        placement::fitness(&self.summary)
            .and_then(|()| {
                placement::harness_verdict(&self.summary, self.mode, handler.unwrap_or_default())
            })
            .err()
            .map(|reason| {
                format!(
                    "Theater {:?} cannot host this Run: {reason}",
                    self.theater_id
                )
            })
    }
}

/// The Theater a Run for `operation_id` runs in on this Station and the mode it runs in,
/// or why it cannot run.
pub(super) fn launch_plan(
    state: &DaemonState,
    operation_id: Option<&str>,
) -> Result<LaunchPlan, String> {
    launch_plan_in(state, operation_id, None)
}

/// [`launch_plan`] in `theater`, such as the Theater made for the Mission from the ephemeral
/// template its Operation is bound to, instead of the Operation's own.
pub(super) fn launch_plan_in(
    state: &DaemonState,
    operation_id: Option<&str>,
    theater: Option<&str>,
) -> Result<LaunchPlan, String> {
    let operation = operation_id.and_then(|id| state.roster.operation(id).ok());
    let terminal_available = station_terminal(state, HarnessStdio::Terminal).is_ok();
    // No path, Theater or workspace source: the Mission works in the `workdir` of a Theater here.
    let workdir_only = theater.is_none() && operation.is_some_and(|op| op.has_nowhere_to_work());
    let theater_id = theater
        .map(str::to_owned)
        .or_else(|| operation.and_then(|operation| operation.theater.clone()))
        .or_else(|| {
            workdir_only
                .then(|| workdir_theater(state, terminal_available))
                .flatten()
        })
        .unwrap_or_else(|| LOCAL_THEATER.to_owned());
    let summary = state
        .transports
        .summary(&theater_id, terminal_available)
        .ok_or_else(|| format!("this Station does not reach a Theater {theater_id:?}"))?;
    let (mode, auto_reason) = placement::execution_choice(&summary)
        .map_err(|reason| format!("Theater {theater_id:?} cannot host this Run: {reason}"))?;
    let own_host = state
        .transports
        .theater(&theater_id)
        .is_none_or(|theater| theater.access == TheaterAccess::Local);
    let root = match mode {
        ExecutionMode::Field if own_host && !workdir_only => None,
        _ => remote_root(state, operation, &theater_id),
    };
    Ok(LaunchPlan {
        theater_id,
        mode,
        auto_reason,
        own_host,
        root,
        summary,
    })
}

/// The Theater of this Station that an Operation with no place of its own works in: the Station's
/// own host first, then by id, among those that can host a Run and name a `workdir`.
fn workdir_theater(state: &DaemonState, terminal_available: bool) -> Option<String> {
    let mut summaries = state.transports.summaries(terminal_available);
    summaries.sort_by_key(|summary| (summary.id != LOCAL_THEATER, summary.id.clone()));
    summaries
        .into_iter()
        .filter(|summary| summary.made_for.is_none() && summary.workdir.is_some())
        .find(|summary| placement::execution_choice(summary).is_ok())
        .map(|summary| summary.id)
}

/// The runner that supervises harnesses on a Theater; `None` when the Theater declares none.
pub(super) fn runner_link(
    state: &DaemonState,
    theater_id: &str,
) -> Result<Option<Arc<RunnerLink>>, String> {
    let Some(theater) = state.transports.theater(theater_id) else {
        return Ok(None);
    };
    if theater.runner.is_none() {
        return Ok(None);
    }
    let transport = match theater.access {
        TheaterAccess::Local => None,
        _ => Some(state.transports.client(theater_id)?),
    };
    let station_state = state
        .station
        .state_dir()
        .map_err(|error| error.to_string())?;
    let link = RunnerLink::for_theater(&theater, transport, &station_state)?
        .map(|link| link.station(state.station_id.clone()));
    let limits = state.station.limits();
    let settings =
        crate::station::runner::RunnerHandoff::new(limits.runner.clone(), limits.providers.clone());
    Ok(link
        .map(|link| link.settings(settings))
        .map(|link| match &state.station.runner_pins {
            Some((pins, profile)) => link.pins(pins.clone(), *profile),
            None => link,
        })
        .map(Arc::new))
}

/// Checks a Theater's runner against this Station's build before a Run goes to it: a runner on
/// another wire is refused, naming the command that installs this Station's, and one of another
/// build is reported as the policy in force says, or refused by a policy that refuses it.
pub(super) fn verify_runner(state: &DaemonState, link: &RunnerLink) -> Result<(), String> {
    if let Some(finding) = link.verify(&state.config.effective_policy())? {
        tracing::warn!("{}", finding.line());
    }
    Ok(())
}

/// The working directory of a Mission whose harness runs on a Theater other than the
/// Station's own host: the Operation's path there, or the Theater's `workdir`.
pub(super) fn theater_area(
    requested: Option<&str>,
    root: Option<&str>,
    theater_id: &str,
) -> Result<WorkingArea, String> {
    if requested.is_some_and(|path| !path.trim().is_empty()) {
        return Err(format!(
            "a Mission on Theater {theater_id:?} works in the Theater's directory, not in a \
             working_directory on the Station"
        ));
    }
    let path = root.ok_or_else(|| {
        format!(
            "Theater {theater_id:?} has no `workdir` and the Operation is not bound to it, so \
             there is no directory to work in there"
        )
    })?;
    if !crate::directorates::m::mission::is_absolute_anywhere(path) {
        return Err(format!(
            "the directory a Mission works in on Theater {theater_id:?} must be absolute, not {path:?}"
        ));
    }
    Ok(WorkingArea {
        path: path.to_owned(),
        safe_house: None,
    })
}

/// A Run a runner supervises. The Station's side of it can go away without stopping it.
pub(super) struct RunnerAttachment {
    pub(super) key: String,
    /// Set when this Station lets go: closing its side then leaves the harness running.
    pub(super) detached: Arc<AtomicBool>,
}

/// How the harness of the detached wrapper reaches this Station's Cable endpoint: a reverse
/// forward from a loopback port on its Theater, re-opened on the same port when the link
/// comes back.
#[cfg(feature = "cables-mcp")]
pub(super) struct CableRoute {
    pub(super) transport: Arc<TransportClient>,
    pub(super) target: String,
}

/// Opens the reverse forward that carries the wrapped harness's Cable requests on `theater_id`
/// to `endpoint`, and points `environment` at it.
#[cfg(feature = "cables-mcp")]
pub(super) async fn route_cables(
    state: &DaemonState,
    theater_id: &str,
    endpoint: Option<&cables_mcp::Endpoint>,
    forward: &Arc<Mutex<Option<crate::directorates::q::transport::Forward>>>,
    environment: &mut BTreeMap<String, String>,
) -> Result<Option<CableRoute>, ApiErrorResponse> {
    let Some(endpoint) = endpoint else {
        return Ok(None);
    };
    let target = endpoint.address().to_string();
    let (worker_state, worker_forward, theater_id) =
        (state.clone(), forward.clone(), theater_id.to_owned());
    let (route, url) = tokio::task::spawn_blocking(move || {
        let transport = worker_state.transports.client(&theater_id)?;
        let url = reopen_forward(&transport, &target, &worker_forward, None)?;
        Ok::<_, String>((CableRoute { transport, target }, url))
    })
    .await
    .map_err(|error| runtime_error(format!("Cable forward worker failed: {error}")))?
    .map_err(configuration_error)?;
    environment.insert(crate::station::runner::CABLE_URL_KEY.to_owned(), url);
    Ok(Some(route))
}

/// What answers a runner Run's Cable requests: this Station's endpoint for the Run.
/// The endpoint's own address and bearer stay here; the harness is given the runner's relay.
#[cfg(feature = "cables-mcp")]
pub(super) fn runner_cables(
    state: &DaemonState,
    endpoint: Option<&cables_mcp::Endpoint>,
    environment: &mut BTreeMap<String, String>,
) -> Option<(String, String, crate::station::limits::RunnerLimits)> {
    let endpoint = endpoint?;
    environment.remove(crate::station::runner::CABLE_URL_KEY);
    environment.remove(crate::station::runner::CABLE_TOKEN_KEY);
    Some((
        endpoint.url().to_owned(),
        endpoint.token().to_owned(),
        state.station.limits().runner.clone(),
    ))
}

/// The tunnel that answers runner Run `key`'s Cable requests, if it has an endpoint.
#[cfg(feature = "cables-mcp")]
pub(super) fn cable_tunnel(
    key: &str,
    endpoint: Option<&(String, String, crate::station::limits::RunnerLimits)>,
) -> Option<Arc<dyn crate::directorates::section_00::acp::ExtensionHandler>> {
    endpoint.map(|(url, token, limits)| {
        Arc::new(crate::station::runner::CableTunnel::new(
            key, url, token, limits,
        )) as Arc<dyn crate::directorates::section_00::acp::ExtensionHandler>
    })
}

/// Opens the reverse forward to `target` on `port` (any port when `None`), replacing the one
/// in `slot`, and answers the URL the Theater reaches the Cable endpoint at.
#[cfg(feature = "cables-mcp")]
fn reopen_forward(
    client: &TransportClient,
    target: &str,
    slot: &Mutex<Option<crate::directorates::q::transport::Forward>>,
    port: Option<u16>,
) -> Result<String, String> {
    let mut slot = slot
        .lock()
        .map_err(|_| "forward lock was poisoned".to_owned())?;
    if let Some(old) = slot.take() {
        let _ = old.close();
    }
    let open = |remote_port: u16| open_forward(client, target, remote_port);
    // The same port keeps a URL the harness already holds valid.
    let forward = match port {
        Some(port) => open(port).or_else(|_| open(0)),
        None => open(0),
    }
    .map_err(|error| {
        format!(
            "the Cable endpoint could not be forwarded to the Theater: {}",
            crate::directorates::q::transport::describe(&error)
        )
    })?;
    let url = format!("http://127.0.0.1:{}/mcp", forward.info().remote_port);
    *slot = Some(forward);
    Ok(url)
}

#[cfg(feature = "cables-mcp")]
fn open_forward(
    client: &TransportClient,
    target: &str,
    remote_port: u16,
) -> Result<crate::directorates::q::transport::Forward, guatiao::library::ProviderError> {
    use crate::directorates::q::transport::ForwardSpec;
    client.forward(&ForwardSpec {
        remote_host: "127.0.0.1".to_owned(),
        remote_port,
        target: target.to_owned(),
    })
}

/// Opens the closed forward of a wrapped harness again on `port` and nowhere else: the harness
/// holds that URL, so another port would not reach it.
#[cfg(feature = "cables-mcp")]
pub(super) fn reopen_forward_on(
    client: &TransportClient,
    reopen: &recovery::ForwardReopen,
    port: u16,
) -> Result<(), String> {
    let mut slot = reopen
        .forward
        .lock()
        .map_err(|_| "forward lock was poisoned".to_owned())?;
    if let Some(old) = slot.take() {
        let _ = old.close();
    }
    let forward = open_forward(client, &reopen.target, port)
        .map_err(|error| crate::directorates::q::transport::describe(&error))?;
    *slot = Some(forward);
    Ok(())
}

/// The Station's side of a Run on a runner; `cables` answers the harness's Cable requests
/// on every connection to the runner.
pub(super) fn runner_run(
    link: Arc<RunnerLink>,
    key: &str,
    run_id: Option<RunId>,
    run: Option<AcpRun>,
    attachment: &RunnerAttachment,
    reach: ReachWatch,
    cables: Option<Arc<dyn crate::directorates::section_00::acp::ExtensionHandler>>,
) -> guatiao::library::Object<dyn AgentSession> {
    RemoteRun::drive(link, key, run, run_id, attachment.detached.clone(), reach)
        .cables(cables)
        .into_object()
}

/// Why a wrapped Run starts without a Cable endpoint under the Theater's optional policy.
#[cfg(feature = "cables-mcp")]
pub(super) fn optional_cables_reason(
    state: &DaemonState,
    theater_id: &str,
    wrapped: bool,
) -> Option<String> {
    let summary = wrapped
        .then(|| state.transports.summary(theater_id, false))
        .flatten()?;
    let forwards = summary
        .capabilities
        .as_ref()
        .is_some_and(|capabilities| capabilities.forward);
    (!forwards && summary.cables == crate::directorates::m::theaters::CableReach::Optional).then(
        || {
            format!(
                "The Run starts without Cables because Theater {theater_id:?} has no runner, its \
             transport has no `forward` and cables = \"optional\"."
            )
        },
    )
}

pub(super) fn record_configured_start(
    state: &DaemonState,
    mission: &Mission,
    action: &str,
    theater: &str,
    reason: Option<String>,
) {
    let (Some(operation), Some(reason)) = (mission.operation_id.as_deref(), reason) else {
        return;
    };
    let reason = crate::directorates::m::review::one_line(
        &reason,
        state.intake.limits().timeline.text_bytes,
    );
    let event = TimelineEvent::new("configured", action, operation, state.clock.now() as f64)
        .station(state.station_id.clone())
        .mission(mission.mission_id.as_str())
        .detail(TimelineDetailKey::Theater, theater)
        .detail(TimelineDetailKey::Reason, reason);
    if let Err(error) = state.intake.record_event(&event) {
        tracing::warn!(
            "timeline event of Mission {:?} was not written: {error}",
            mission.mission_id
        );
    }
}

/// Tells the harness gate of a Run with a Cable endpoint how long to wait for this
/// Station and how deep to read commands, as the `station` record says.
#[cfg(feature = "cables-mcp")]
pub(super) fn gate_environment(state: &DaemonState, environment: &mut BTreeMap<String, String>) {
    let limits = state.station.limits();
    environment.extend(crate::directorates::section_00::gate::settings_environment(
        &limits.green_ink,
        &limits.approvals,
    ));
}

/// The terminal a harness the Station supervises itself starts in.
pub(super) enum HarnessTerminal {
    /// The Station's Terminal provider, on its own host.
    Provider(Box<dyn Terminal>),
    /// The detached wrapper on another POSIX host, over its transport, within the
    /// `[detached]` table.
    Detached(Arc<TransportClient>, crate::station::limits::DetachedLimits),
}

pub(super) fn harness_terminal(
    state: &DaemonState,
    theater_id: &str,
    wrapped: bool,
    terminal_provider: &str,
) -> Result<HarnessTerminal, ApiErrorResponse> {
    if wrapped {
        return state
            .transports
            .client(theater_id)
            .map(|client| {
                HarnessTerminal::Detached(client, state.station.limits().detached.clone())
            })
            .map_err(configuration_error);
    }
    state
        .plugins
        .terminal(terminal_provider, None)
        .map(HarnessTerminal::Provider)
        .map_err(provider_error)
}

impl HarnessTerminal {
    /// The provider to hand the handler. A wrapped harness re-opens its Cable forward, on the
    /// port its harness was given, when the link comes back.
    pub(super) fn build(
        self,
        mission_id: &str,
        forward: &Arc<Mutex<Option<crate::directorates::q::transport::Forward>>>,
        reach: &ReachWatch,
        #[cfg(feature = "cables-mcp")] route: Option<&CableRoute>,
    ) -> Box<dyn Terminal> {
        let (client, limits) = match self {
            Self::Provider(terminal) => return terminal,
            Self::Detached(client, limits) => (client, limits),
        };
        let wrapper = crate::station::detached::DetachedTerminal::new(client, mission_id, limits)
            .watched_by(reach.clone());
        #[cfg(feature = "cables-mcp")]
        if let Some(CableRoute {
            transport: client,
            target,
        }) = route
        {
            let (client, target, forward) = (client.clone(), target.clone(), forward.clone());
            return Box::new(wrapper.on_relink(move || {
                let port = forward
                    .lock()
                    .ok()
                    .and_then(|slot| slot.as_ref().map(|open| open.info().remote_port));
                if let Err(error) = reopen_forward(&client, &target, &forward, port) {
                    // The harness keeps its old URL and its gate calls fail closed until it is back.
                    tracing::warn!("the gate channel of a wrapped harness is down: {error}");
                }
            }));
        }
        let _ = forward;
        Box::new(wrapper)
    }
}

/// Notes in the Station's log the handler and terminal provider a harness started with, as
/// `ai6: WHO: HOW the HANDLER harness in the TERMINAL terminal`. A Mission's Run record
/// also keeps them (`RunLaunch`); an assistant Run has no record.
pub(in super::super) fn log_harness_start(who: &str, how: &str, handler: &str, terminal: &str) {
    tracing::info!("{}", harness_start_line(who, how, handler, terminal));
}

/// The line [`log_harness_start`] writes. A runner reports the handler and terminal, so a value
/// outside the provider-ID characters (letters, digits, `-`, `_`, `.`) is quoted and escaped,
/// and cannot start a line of its own in the Station's log.
pub(super) fn harness_start_line(who: &str, how: &str, handler: &str, terminal: &str) -> String {
    let shown = |value: &str| {
        let plain = !value.is_empty()
            && value
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'));
        if plain {
            value.to_owned()
        } else {
            format!("{value:?}")
        }
    };
    format!(
        "ai6: {who}: {how} the {} harness in the {} terminal",
        shown(handler),
        shown(terminal)
    )
}

/// Records which runner Run a Mission's harness is, and the terminal the runner chose.
pub(super) fn record_runner_run(state: &DaemonState, mission_id: &str, report: &RunReport) {
    log_harness_start(
        &format!("Mission {mission_id:?}"),
        &format!("runner Run {:?} runs", report.key),
        &report.handler,
        &report.terminal,
    );
    let Ok(mut missions) = state.missions.lock() else {
        return;
    };
    if let Some(mut manifest) = missions.operation(mission_id) {
        manifest.runner = Some(report.key.clone());
        manifest.terminal_provider = report.terminal.clone();
        if let Err(error) = missions.set_operation(mission_id, manifest) {
            tracing::error!(?error, "Mission {mission_id:?} runner Run not recorded");
        }
    }
}

/// The Mission's working directory on a Theater it works on through its transport: the
/// Operation's path when the Operation is bound to the Theater (that is where its checkout
/// is), else the Theater's `workdir`.
pub(super) fn remote_root(
    state: &DaemonState,
    operation: Option<&roster::Operation>,
    theater_id: &str,
) -> Option<String> {
    operation
        .filter(|operation| operation.theater.as_deref() == Some(theater_id))
        .and_then(|operation| operation.path.as_ref())
        .map(|path| path.to_string_lossy().replace('\\', "/"))
        .or_else(|| {
            state
                .transports
                .theater(theater_id)
                .and_then(|theater| theater.workdir.clone())
        })
}

/// Starts the MCP endpoint that serves a Theater's tools to the harness and puts its URL
/// and token in `environment`; answers the instructions the harness is given.
#[cfg(feature = "cables-mcp")]
pub(super) async fn start_theater_tools(
    state: &DaemonState,
    theater_id: &str,
    root: Option<&str>,
    environment: &mut BTreeMap<String, String>,
    (mission, agent): (&Mission, &str),
    commands_get: Option<BTreeMap<String, String>>,
    (way, rooted): (theater_mcp::OwnWay, bool),
) -> Result<(theater_mcp::Hands, Option<String>), String> {
    let client = state.transports.client(theater_id)?;
    let capabilities = client
        .capabilities()
        .map_err(|error| crate::directorates::q::transport::describe(&error))?;
    let check = green_ink::step_check(state, mission, agent);
    let limits = state.station.limits();
    let endpoint = theater_mcp::Hands::open(
        (client, capabilities.clone()),
        root.map(str::to_owned),
        check,
        (
            limits.theater_tools.clone(),
            limits.approvals.classify_nesting,
        ),
        commands_get,
        way,
        rooted,
    )
    .await
    .map_err(|error| format!("Theater MCP listener failed: {error}"))?;
    endpoint.add_environment(environment);
    // An agent served by a link is told what it has by the link, in its first prompt.
    let instructions = endpoint
        .served()
        .is_none()
        .then(|| theater_mcp::instructions(root, &capabilities));
    Ok((endpoint, instructions))
}

/// A start or resume request's environment without what only an Agent's roster may set: the
/// program the green ink hook runs.
pub(super) fn requested_environment(
    mut environment: BTreeMap<String, String>,
) -> BTreeMap<String, String> {
    let gate = crate::directorates::section_00::gate::GATE_PROGRAM_ENV;
    if environment.remove(gate).is_some() {
        tracing::warn!(
            "a start or resume request set {gate}, which only an Agent's roster may; it was dropped"
        );
    }
    environment
}

/// The Theater a Run for `operation_id` runs in on this Station, or why it cannot.
pub(super) fn run_theater(
    state: &DaemonState,
    operation_id: Option<&str>,
) -> Result<String, String> {
    launch_plan(state, operation_id).map(|plan| plan.theater_id)
}

/// The Station-side scratch directory of a remote-hands Mission. The harness runs here, but
/// its shell and file tools are off and the Theater's work never touches it.
pub(super) fn remote_hands_area(
    requested: Option<&str>,
    mission: &Mission,
    state_dir: &Path,
) -> Result<WorkingArea, String> {
    if requested.is_some_and(|path| !path.trim().is_empty()) {
        return Err(
            "a Mission on a remote-hands Theater works in the Theater's directory, not in a \
             working_directory on the Station"
                .to_owned(),
        );
    }
    let path = state_dir
        .join("remote-hands")
        .join(mission.mission_id.as_str());
    fs::create_dir_all(&path).map_err(|error| format!("{}: {error}", path.display()))?;
    Ok(WorkingArea {
        path: path.to_string_lossy().into_owned(),
        safe_house: None,
    })
}

#[cfg(test)]
mod tests {
    use super::super::test_support::*;
    use super::super::tests::*;
    use super::super::*;
    use crate::Source;
    use crate::directorates::m::config::MemoryProvider;
    use crate::directorates::q::safehouse::{
        ChangeLog, SafeHouseInfo, SafeHouseProvider, SafeHouseRun,
    };
    use crate::directorates::q::secret_kind::testing::revoked_for;
    use crate::directorates::q::terminal::{ExitInfo, Terminal, TerminalRun};
    use crate::directorates::registry::cables::{
        CableAction, CableGrant, CablePolicy, CableScope, CableTarget,
    };
    use crate::directorates::registry::store::FileRegistry;
    use crate::directorates::section_00::agent::{AgentHandler, AgentResume, AgentStart};
    use crate::guatiao::library::{Object, ProviderError, Registry};
    use crate::guatiao::{FromValue, Provider, Status, ToValue, Value};
    use coqui_acp_api::{LimitHit, LimitKind, Spend, UsageReport};
    use std::collections::VecDeque;
    use std::fs;
    use std::path::Path;
    use std::sync::Mutex;
    use std::sync::atomic::AtomicI64;

    #[test]
    fn a_runner_reported_provider_cannot_forge_a_log_line() {
        assert_eq!(
            harness_start_line("Mission \"m\"", "started", "claude", "pipe"),
            "ai6: Mission \"m\": started the claude harness in the pipe terminal"
        );
        let forged = harness_start_line(
            "Mission \"m\"",
            "runner Run \"k\" runs",
            "claude\nai6: notice: none",
            "pty\r",
        );
        assert!(!forged.contains(['\n', '\r']), "{forged}");
        assert!(
            forged.contains(r#"the "claude\nai6: notice: none" harness in the "pty\r""#),
            "{forged}"
        );
    }

    #[cfg(feature = "cables-mcp")]
    #[tokio::test]
    async fn a_remote_hands_mission_edits_a_file_on_the_theater_and_the_stations_disk_is_untouched()
    {
        let root = tempfile::tempdir().unwrap();
        let theater_root = tempfile::tempdir().unwrap();
        fs::create_dir_all(theater_root.path().join("work")).unwrap();
        let (state, mission_id) = remote_hands_state(root.path(), theater_root.path(), phone());

        // The Theater cannot run a harness (a transport only), so `auto` chooses remote hands.
        let plan = launch_plan(&state, Some("G")).unwrap();
        assert_eq!(plan.mode, ExecutionMode::RemoteHands);
        assert_eq!(plan.root.as_deref(), Some("/work"));

        let _ = start_mission(
            State(state.clone()),
            axum::extract::Path(mission_id.clone()),
            Json(StartMission {
                working_directory: None,
                initial_context: Vec::new(),
                environment: BTreeMap::new(),
            }),
        )
        .await
        .unwrap_or_else(|error| panic!("start failed: {:?}", error.1.0.error));
        wait_for_state(&state, &mission_id, MissionState::Blocked).await;
        let started = RECORDED_STARTS
            .lock()
            .unwrap()
            .iter()
            .find(|request| request.mission_id.as_str() == mission_id)
            .cloned()
            .expect("the handler was started");
        let scratch = PathBuf::from(&started.working_directory);
        assert!(scratch.ends_with(Path::new("remote-hands").join(&mission_id)));
        assert!(
            started
                .initial_context
                .iter()
                .any(|text| text.contains("remote Theater") && text.contains("/work"))
        );
        assert!(!started.environment.contains_key("AI6_CABLE_MCP_URL_UNSET"));
        // The longest command (an hour) and the transport margin, with the default limits.
        assert_eq!(started.environment["AI6_THEATER_MCP_TIMEOUT_MS"], "3630000");
        let manifest = state
            .missions
            .lock()
            .unwrap()
            .operation(&mission_id)
            .expect("the launch is recorded");
        assert_eq!(manifest.mode, ExecutionMode::RemoteHands);
        assert_eq!(manifest.theater_id.as_deref(), Some("phone"));

        // The harness's only way to act on the Theater is the tool endpoint it was handed.
        let (failed, written) = call_theater_tool(
            &started.environment,
            "fs_write",
            serde_json::json!({"path": "hello.txt", "content": "edited on the theater\n"}),
        )
        .await;
        assert!(!failed, "{written}");
        assert_eq!(
            crate::station::transports::testing::memory_of(theater_root.path())
                .file("/work/hello.txt")
                .as_deref(),
            Some(b"edited on the theater\n".as_slice())
        );
        assert_eq!(
            fs::read_dir(&scratch).unwrap().count(),
            0,
            "nothing landed in the Station's scratch directory"
        );
        assert!(!root.path().join("checkout").join("hello.txt").exists());

        // A resumed Run gets the same tools again.
        let _ = resume_mission(
            State(state.clone()),
            axum::extract::Path(mission_id.clone()),
            Json(ResumeMission {
                message: Some("carry on".to_owned()),
                environment: BTreeMap::new(),
            }),
        )
        .await
        .unwrap_or_else(|error| panic!("resume failed: {:?}", error.1.0.error));
        let resumed = RECORDED_RESUMES
            .lock()
            .unwrap()
            .iter()
            .find(|request| request.mission_id.as_str() == mission_id)
            .cloned()
            .expect("the handler was resumed");
        let (failed, listing) = call_theater_tool(
            &resumed.environment,
            "fs_list",
            serde_json::json!({"path": "."}),
        )
        .await;
        assert!(!failed && listing.contains("hello.txt"), "{listing}");

        // Ending the Mission closes the Run, which stops its event pump.
        finalize_mission_resources(&state, &mission_id, true, false)
            .await
            .unwrap_or_else(|error| panic!("finalize failed: {:?}", error.1.0.error));
        let _ = fs::remove_dir_all(&scratch);

        let events = state.intake.timeline_events("G").unwrap();
        let placed = events
            .iter()
            .find(|event| event.kind == "configured" && event.action == "placement")
            .expect("automatic placement records its decision");
        assert!(
            placed.detail[TimelineDetailKey::Reason].contains("remote-hands"),
            "{placed:?}"
        );
        assert!(
            placed.detail[TimelineDetailKey::Reason].contains("declared harness"),
            "{placed:?}"
        );
    }

    #[test]
    fn the_launch_plan_follows_the_theaters_declared_facts() {
        let root = tempfile::tempdir().unwrap();
        let theater_root = tempfile::tempdir().unwrap();

        // `agents = "local"` is never silently downgraded.
        let (state, _) = remote_hands_state(
            root.path(),
            theater_root.path(),
            phone().agents(crate::AgentMode::Local),
        );
        let reason = launch_plan(&state, Some("G")).err().unwrap();
        assert!(
            reason.contains("Theater \"phone\" cannot host this Run"),
            "{reason}"
        );
        assert!(
            reason.contains("agents = \"local\" needs a runner on the Theater"),
            "{reason}"
        );

        // An Operation that names a Theater the Station does not reach cannot start.
        fs::write(
            root.path().join("operations.toml"),
            "[operation.G]\ntheater = \"elsewhere\"\n",
        )
        .unwrap();
        let mut state = state;
        state.roster = Arc::new(Roster::read_dir(root.path()).unwrap());
        let reason = launch_plan(&state, Some("G")).err().unwrap();
        assert!(
            reason.contains("does not reach a Theater \"elsewhere\""),
            "{reason}"
        );

        // No Operation, or one with no Theater, runs on the Station's own host in field mode.
        let plan = launch_plan(&state, None).unwrap();
        assert_eq!(
            (plan.theater_id.as_str(), plan.mode),
            ("local", ExecutionMode::Field)
        );
        assert!(plan.root.is_none());
    }

    #[test]
    fn an_operation_without_a_path_works_in_the_theater_workdir() {
        let root = tempfile::tempdir().unwrap();
        let theater_root = tempfile::tempdir().unwrap();
        let (mut state, _) = remote_hands_state(root.path(), theater_root.path(), phone());
        // Nothing but an id: no path, no Theater, no workspace source.
        fs::write(root.path().join("operations.toml"), "[operation.G]\n").unwrap();
        state.roster = Arc::new(Roster::read_dir(root.path()).unwrap());
        assert!(state.roster.operation("G").unwrap().has_nowhere_to_work());

        let plan = launch_plan(&state, Some("G")).unwrap();
        assert_eq!(plan.theater_id, "phone");
        assert_eq!(plan.root.as_deref(), Some("/work"));
        let area = theater_area(None, plan.root.as_deref(), &plan.theater_id).unwrap();
        assert_eq!(area.path, "/work");
    }

    /// Lines a [`MockLinesHandler`] harness prints, one every 50 ms.
    #[cfg(unix)]
    const LINES: u32 = 40;

    #[cfg(unix)]
    #[tokio::test(flavor = "multi_thread")]
    async fn a_wrapped_harness_on_a_remote_host_survives_a_dropped_link_and_is_read_again() {
        let root = tempfile::tempdir().unwrap();
        let work = root.path().join("work");
        fs::create_dir_all(&work).unwrap();
        let theater = Theater::new(
            "box",
            TheaterAccess::Transport(crate::TransportAccess::new("shell")),
        )
        .harness("mock-lines")
        .workdir(work.to_string_lossy().into_owned());
        let (state, link, forwards) = shell_station(root.path(), theater, "mock-lines", None);

        let plan = launch_plan(&state, Some("G")).unwrap();
        assert_eq!((plan.mode, plan.own_host), (ExecutionMode::Field, false));
        let _ = start_mission(
            State(state.clone()),
            axum::extract::Path("mission-1".to_owned()),
            Json(StartMission {
                working_directory: None,
                initial_context: Vec::new(),
                environment: BTreeMap::new(),
            }),
        )
        .await
        .unwrap_or_else(|error| panic!("start failed: {:?}", error.1.0.error));
        let manifest = state
            .missions
            .lock()
            .unwrap()
            .operation("mission-1")
            .unwrap();
        assert_eq!(manifest.terminal_provider, "detached");
        assert_eq!(manifest.working_directory, work.to_string_lossy());

        let (ticks, completed) =
            ticks_across_a_dropped_link(&state, &link, 5, Duration::from_millis(800)).await;
        assert!(completed);
        assert_eq!(
            ticks,
            (1..=LINES).collect::<Vec<_>>(),
            "every line the harness printed while the link was down is read after it"
        );
        wait_for_done(&state, "mission-1").await;
        // The harness ran detached, in its own directory under the login user's home.
        let wrapped: Vec<_> = fs::read_dir(root.path().join("home/.ai6/detached"))
            .unwrap()
            .collect();
        assert_eq!(wrapped.len(), 1);
        #[cfg(feature = "cables-mcp")]
        assert!(
            forwards.load(Ordering::Acquire) >= 2,
            "the Cable forward was opened again after the link came back"
        );
        #[cfg(not(feature = "cables-mcp"))]
        let _ = forwards;
    }
}
