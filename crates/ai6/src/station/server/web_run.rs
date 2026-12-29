//! What a Mission Run's web tools may reach: decided from its Operation and its brief at every
//! launch and resume, so a change to either takes effect on the next Run.
//!
//! The Operation's `web` is the value. A Mission's brief may narrow it and never widen it, and the
//! Mission's timeline says when a brief asked for more and did not get it. `open` is reported at
//! each launch: the default is `denied`.

use super::{DaemonState, egress};
use crate::TimelineDetailKey;
use crate::directorates::m::roster::Roster;
use crate::directorates::m::web::narrowed;
use crate::directorates::registry::timeline::TimelineEvent;
use crate::directorates::section_00::agent::RunNetwork;

/// The policy a Run of `mission_id` in `operation` gets, as the roster and the filed brief read
/// now, and what to put on the Mission's timeline about it.
pub(super) fn decide(
    roster: &Roster,
    operation: Option<&str>,
    asked: Option<&crate::directorates::m::web::BriefWeb>,
) -> (RunNetwork, Vec<String>) {
    let Some((operation_id, operation)) =
        operation.and_then(|id| roster.operation(id).ok().map(|operation| (id, operation)))
    else {
        return (RunNetwork::default(), Vec::new());
    };
    let mut own = operation.web_network();
    own.locked = roster.locked_above(operation_id, "web");
    let resolved = narrowed(&own, asked);
    let mut notes: Vec<String> = resolved.refused.into_iter().collect();
    if resolved.network.open() {
        notes.push(
            "its web tools are open: WebFetch reaches any host the Station reaches, less \
             web_denied, and WebSearch is offered"
                .to_owned(),
        );
    }
    (resolved.network, notes)
}

/// The policy for the Run `mission_id` launches, with each note logged and put on the timeline.
pub(super) fn for_launch(
    state: &DaemonState,
    mission_id: &str,
    operation: Option<&str>,
) -> RunNetwork {
    let asked = match state.intake.filed_brief(mission_id) {
        Ok(Some(filed)) => filed.brief.web,
        Ok(None) => None,
        Err(error) => {
            // The brief may only narrow the Operation's value, so what it cannot say changes none.
            tracing::warn!(
                "Mission {mission_id:?} web: its brief could not be read ({error}); the Run \
                 gets the Operation's value"
            );
            None
        }
    };
    let (network, notes) = decide(&state.roster, operation, asked.as_ref());
    for note_text in notes {
        tracing::warn!("Mission {mission_id:?} web: {note_text}");
        note(state, mission_id, operation, &note_text);
    }
    network
}

/// Puts `text` on the Mission's timeline as a note about its web, when it has an Operation.
fn note(state: &DaemonState, mission_id: &str, operation: Option<&str>, text: &str) {
    let Some(operation) = operation else {
        return;
    };
    let event = TimelineEvent::new("mission", "web", operation, state.clock.now() as f64)
        .station(state.station_id.clone())
        .mission(mission_id)
        .detail(
            TimelineDetailKey::Reason,
            crate::directorates::m::review::one_line(
                text,
                state.intake.limits().timeline.text_bytes,
            ),
        );
    if let Err(error) = state.intake.record_event(&event) {
        tracing::warn!(%error, "timeline event of Mission {mission_id:?} was not written");
    }
}

/// The reporter of one Run's refusals: a timeline note and an audit record each, as often as
/// `[web_proxy] refusal_report_every` lets the proxy call it.
fn refusal_reporter(
    state: &DaemonState,
    mission_id: &str,
    operation: Option<&str>,
) -> egress::Reporter {
    let (state, mission_id, operation) = (
        state.clone(),
        mission_id.to_owned(),
        operation.map(str::to_owned),
    );
    std::sync::Arc::new(move |refused: egress::Refused| {
        let (state, mission_id, operation) = (state.clone(), mission_id.clone(), operation.clone());
        // The Registry's writes block: not on the proxy's task.
        let write = move || {
            let more = match refused.suppressed {
                0 => String::new(),
                n => format!(" ({n} more since the last report)"),
            };
            note(
                &state,
                &mission_id,
                operation.as_deref(),
                &format!("its web proxy refused a request: {}{more}", refused.why),
            );
            let record = crate::directorates::registry::store::AuditRecord {
                id: format!("web.refused-{}", uuid::Uuid::new_v4().simple()),
                actor: format!("station:{}", state.station_id),
                action: "web.refused".to_owned(),
                operation: operation.clone().unwrap_or_default(),
                resource: Some(format!("mission:{mission_id}")),
                target: crate::bounds::one_line_cut(
                    &refused.host,
                    state.station.limits().audit.target_bytes,
                ),
                at: state.clock.now() as f64,
            };
            if let Err(error) = state.intake.record_audit(&record) {
                tracing::error!(%error, "audit record web.refused was not written");
            }
        };
        if let Ok(runtime) = tokio::runtime::Handle::try_current() {
            drop(runtime.spawn_blocking(write));
        }
    })
}

/// Starts the proxy a Run's web tools go through, and points `environment` at it.
///
/// `None` (the harness keeps the `assistant web-gate` hook as its only check) when the Run's
/// web reaches no host, when its harness runs on another host than the Station's (a loopback
/// proxy is out of its reach), and for a handler whose web tool does not take the proxy
/// variables (`[web_proxy] handlers`). The hosts the proxy passes unchecked are listed on the
/// Mission's timeline.
///
/// # Errors
///
/// The reason the proxy could not start, which refuses the Run: a Run whose web policy reaches
/// hosts does not start with no proxy to keep it to that policy.
pub(super) async fn start_proxy(
    state: &DaemonState,
    handler_provider: &str,
    harness_on_station: bool,
    network: &RunNetwork,
    environment: &mut std::collections::BTreeMap<String, String>,
    mission: (&str, Option<&str>),
) -> Result<Option<egress::RunProxy>, String> {
    let limits = state.station.limits().web_proxy.clone();
    if !harness_on_station
        || network.reaches_nothing()
        || !limits
            .handlers
            .iter()
            .any(|handler| handler == handler_provider)
    {
        return Ok(None);
    }
    let (mission_id, operation) = mission;
    let mut own = egress::own_from_environment(environment);
    own.extend(
        limits
            .harness_hosts
            .iter()
            .map(|host| egress::Own::host(host)),
    );
    let exempt: Vec<String> = own.iter().map(ToString::to_string).collect();
    let policy = egress::Policy::new(network, own)
        .map_err(|reason| format!("the Run's web_denied is not readable: {reason}"))?;
    let services = egress::Services::system(
        egress::Capacity::station(&limits),
        refusal_reporter(state, mission_id, operation),
    );
    let proxy = egress::RunProxy::start(policy, limits, services)
        .await
        .map_err(|error| format!("the Run's web proxy could not start: {error}"))?;
    proxy.apply(environment);
    let report = format!(
        "its web goes through the Station's proxy; the hosts it passes unchecked are the \
         harness's own: {}",
        exempt.join(", ")
    );
    tracing::info!("Mission {mission_id:?} web: {report}");
    note(state, mission_id, operation, &report);
    Ok(Some(proxy))
}
