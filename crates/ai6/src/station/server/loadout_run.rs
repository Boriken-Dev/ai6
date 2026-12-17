//! What a Run's loadout hands its harness: decided here, applied by the handler.
//!
//! A part the handler cannot apply refuses the Run with the reason, and the Mission waits until
//! an operator's change lets it go on; the loadout may accept a part as unenforced, which is
//! reported as a weakening, never done quietly.

use super::DaemonState;
use crate::AgentEvent;
use crate::TimelineDetailKey;
use crate::directorates::registry::timeline::TimelineEvent;
use crate::directorates::section_00::agent::{AgentHandler, clearance_runs_commands};
use crate::directorates::section_00::loadout::{
    LoadoutSupport, RunLoadout, SERVER_MISSING, SERVER_OPTIONAL_MISSING,
};

/// What the Station decided: the loadout to hand over and the weakenings to report.
#[derive(Debug, Default, PartialEq, Eq)]
pub(super) struct Decided {
    pub(super) loadout: RunLoadout,
    pub(super) weakened: Vec<String>,
}

/// Decides one Run's loadout from the catalog's, the clearance it works at, whether it works
/// through a Theater's tools from the Station, and what its handler declares (`None` when the
/// harness is a runner's, which holds the same check at its own start).
///
/// A Run below `field` runs no command, and a loadout's servers are commands, so it is handed
/// nothing.
pub(super) fn decide(
    declared: RunLoadout,
    clearance: &str,
    remote_hands: bool,
    support: Option<&LoadoutSupport>,
) -> Result<Decided, String> {
    if declared.is_empty() || !clearance_runs_commands(clearance) {
        return Ok(Decided::default());
    }
    let weakened = match support {
        Some(support) => declared.check(support, remote_hands)?,
        None => Vec::new(),
    };
    Ok(Decided {
        loadout: declared,
        weakened,
    })
}

/// The loadout of a Run of `agent`, refused with the reason when its handler cannot apply a part
/// the loadout does not accept as unenforced. Reports each weakening to the log and the timeline.
pub(super) fn issue(
    state: &DaemonState,
    mission_id: &str,
    operation: Option<&str>,
    agent: &str,
    clearance: &str,
    remote_hands: bool,
    handler: Option<&dyn AgentHandler>,
) -> Result<RunLoadout, String> {
    let Some(catalog) = state.station.credentials.catalog() else {
        return Ok(RunLoadout::default());
    };
    let Ok(loadout) = catalog.for_agent(agent) else {
        return Ok(RunLoadout::default());
    };
    let declared = catalog
        .run_loadout(loadout)
        .map_err(|error| format!("the loadout of Agent {agent:?}: {error}"))?;
    let support = handler
        .map(|handler| handler.loadout_support())
        .transpose()
        .map_err(|error| {
            format!("the handler of Agent {agent:?} did not declare its loadout support: {error}")
        })?;
    let wanted = !declared.is_empty();
    let decided = decide(declared, clearance, remote_hands, support.as_ref())
        .map_err(|reason| format!("the loadout of Agent {agent:?}: {reason}"))?;
    if wanted && decided.loadout.is_empty() {
        tracing::warn!(
            "Mission {mission_id:?} works at clearance {clearance:?}, which runs no command, \
             so it gets none of its Agent's loadout (MCP servers and sandbox profile)"
        );
    }
    for line in &decided.weakened {
        tracing::warn!("Mission {mission_id:?} loadout: {line}");
        if let Some(operation) = operation {
            let event = TimelineEvent::new(
                "mission",
                "loadout_weakened",
                operation,
                state.clock.now() as f64,
            )
            .station(state.station_id.clone())
            .mission(mission_id)
            .detail(TimelineDetailKey::Reason, line.clone());
            if let Err(error) = state.intake.record_event(&event) {
                tracing::warn!(%error, "timeline event of Mission {mission_id:?} was not written");
            }
        }
    }
    Ok(decided.loadout)
}

/// What a handler's event says of a granted MCP server that did not attach.
#[derive(Debug, PartialEq, Eq)]
pub(super) enum ServerEvent<'a> {
    /// A granted server did not attach: the Run failed at its start with these words
    /// ([`SERVER_MISSING`]) before its model was asked anything.
    Missing(&'a str),
    /// An `optional` server did not attach; the Run goes on ([`SERVER_OPTIONAL_MISSING`]).
    OptionalMissing(&'a str),
}

impl ServerEvent<'_> {
    /// The timeline action the event is written under.
    fn action(&self) -> &'static str {
        match self {
            Self::Missing(_) => SERVER_MISSING,
            Self::OptionalMissing(_) => SERVER_OPTIONAL_MISSING,
        }
    }

    fn words(&self) -> &str {
        match self {
            Self::Missing(words) | Self::OptionalMissing(words) => words,
        }
    }
}

/// Reads a handler's event for a granted server that did not attach.
pub(super) fn server_event(event: &AgentEvent) -> Option<ServerEvent<'_>> {
    let words = event.text.as_deref()?;
    match event.kind.as_str() {
        "failed" if words.starts_with(SERVER_MISSING) => Some(ServerEvent::Missing(words)),
        SERVER_OPTIONAL_MISSING => Some(ServerEvent::OptionalMissing(words)),
        _ => None,
    }
}

/// Writes what a handler said of a granted server that did not attach on the Run's timeline, so
/// an absent server is never silent.
pub(super) fn note_server_event(state: &DaemonState, mission_id: &str, event: &AgentEvent) {
    let Some(told) = server_event(event) else {
        return;
    };
    tracing::warn!("Mission {mission_id:?} loadout: {}", told.words());
    let Some(operation) = state.missions.lock().ok().and_then(|missions| {
        missions
            .get(mission_id)
            .and_then(|mission| mission.operation_id.clone())
    }) else {
        return;
    };
    let entry = TimelineEvent::new(
        "mission",
        told.action(),
        &operation,
        state.clock.now() as f64,
    )
    .station(state.station_id.clone())
    .mission(mission_id)
    .detail(TimelineDetailKey::Reason, told.words().to_owned());
    if let Err(error) = state.intake.record_event(&entry) {
        tracing::warn!(%error, "timeline event of Mission {mission_id:?} was not written");
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::directorates::section_00::loadout::{
        ACCEPT_MCP_DENY, LoadoutMcp, LoadoutSandbox, ServerReport,
    };

    fn declared(deny: &[&str], accepted: &[&str]) -> RunLoadout {
        RunLoadout {
            mcp_servers: vec![LoadoutMcp {
                name: "files".to_owned(),
                command: vec!["server".to_owned()],
                deny: deny.iter().map(|tool| (*tool).to_owned()).collect(),
                optional: false,
            }],
            sandbox: Some(LoadoutSandbox {
                name: "tight".to_owned(),
                read_write: vec!["$WORKTREE".to_owned()],
                read_only: Vec::new(),
                network: Vec::new(),
            }),
            accepted: accepted.iter().map(|part| (*part).to_owned()).collect(),
        }
    }

    #[test]
    fn a_run_that_runs_commands_is_handed_the_whole_loadout() {
        let decided = decide(
            declared(&[], &[]),
            "field",
            false,
            Some(&LoadoutSupport::full()),
        )
        .unwrap();
        assert_eq!(decided.loadout, declared(&[], &[]));
        assert!(decided.weakened.is_empty());
    }

    #[test]
    fn a_run_below_field_is_handed_none_of_it() {
        for clearance in ["desk", "read", "unknown"] {
            let decided = decide(
                declared(&[], &[]),
                clearance,
                false,
                Some(&LoadoutSupport::full()),
            )
            .unwrap();
            assert!(decided.loadout.is_empty(), "{clearance}");
        }
    }

    #[test]
    fn a_handler_that_cannot_apply_a_part_refuses_the_run_unless_the_loadout_accepts_it() {
        let support = LoadoutSupport {
            mcp_deny: Some("it has no tool filter".to_owned()),
            ..LoadoutSupport::full()
        };
        let refused =
            decide(declared(&["delete"], &[]), "field", false, Some(&support)).unwrap_err();
        assert!(refused.contains("no tool filter"), "{refused}");
        let decided = decide(
            declared(&["delete"], &[ACCEPT_MCP_DENY]),
            "field",
            false,
            Some(&support),
        )
        .unwrap();
        assert_eq!(decided.weakened.len(), 1);
        assert!(
            decided.weakened[0].contains("delete"),
            "{:?}",
            decided.weakened
        );
    }

    #[test]
    fn a_runners_harness_is_checked_where_it_starts() {
        let decided = decide(declared(&["delete"], &[]), "field", false, None).unwrap();
        assert_eq!(decided.loadout, declared(&["delete"], &[]));
    }

    fn said(kind: &str, text: &str) -> AgentEvent {
        AgentEvent {
            kind: kind.to_owned(),
            text: Some(text.to_owned()),
            data: None,
            limit: None,
            tools: Vec::new(),
            report: None,
        }
    }

    fn failed_server() -> [ServerReport; 1] {
        [ServerReport {
            name: "files".to_owned(),
            attached: false,
            said: "failed".to_owned(),
        }]
    }

    #[test]
    fn a_run_whose_granted_server_did_not_attach_never_receives_its_brief() {
        // What the harness's own report decides: a granted server that is not attached is a
        // start failure naming it, and the handler ends the harness on it.
        let reason = declared(&[], &[])
            .verify_attached(&failed_server())
            .unwrap_err();
        assert!(reason.starts_with(SERVER_MISSING), "{reason}");
        // The Station reads that end as a missing server, which it writes on the Run's timeline,
        // and never as a turn that finished: nothing is sent to the harness after it.
        match server_event(&said("failed", &reason)) {
            Some(ServerEvent::Missing(words)) => {
                assert!(
                    words.contains("\"files\"") && words.contains("failed"),
                    "{words}"
                );
            }
            other => panic!("not read as a missing server: {other:?}"),
        }
        assert_eq!(server_event(&said("failed", "the model refused")), None);
        assert_eq!(server_event(&said("completed", &reason)), None);
    }

    #[test]
    fn an_optional_server_that_did_not_attach_is_written_on_the_timeline_and_does_not_end_the_run()
    {
        let mut loadout = declared(&[], &[]);
        loadout.mcp_servers[0].optional = true;
        let lines = loadout.verify_attached(&failed_server()).unwrap();
        assert_eq!(lines.len(), 1, "{lines:?}");
        let told = said(SERVER_OPTIONAL_MISSING, &lines[0]);
        assert!(matches!(
            server_event(&told),
            Some(ServerEvent::OptionalMissing(words)) if words.contains("\"files\"")
        ));
        assert_eq!(told.kind, SERVER_OPTIONAL_MISSING);
    }
}
