//! What a Mission Run's web tools may reach: decided from its Operation and its brief at every
//! launch and resume, so a change to either takes effect on the next Run.
//!
//! The Operation's `web` is the value. A Mission's brief may narrow it and never widen it, and the
//! Mission's timeline says when a brief asked for more and did not get it. `open` is reported at
//! each launch, a weakening of the strict default (`denied`).

use super::DaemonState;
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
    for note in notes {
        tracing::warn!("Mission {mission_id:?} web: {note}");
        if let Some(operation) = operation {
            let event = TimelineEvent::new("mission", "web", operation, state.clock.now() as f64)
                .station(state.station_id.clone())
                .mission(mission_id)
                .detail(
                    TimelineDetailKey::Reason,
                    crate::directorates::m::review::one_line(
                        &note,
                        state.intake.limits().timeline.text_bytes,
                    ),
                );
            if let Err(error) = state.intake.record_event(&event) {
                tracing::warn!(%error, "timeline event of Mission {mission_id:?} was not written");
            }
        }
    }
    network
}
