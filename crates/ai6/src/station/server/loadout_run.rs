//! What a Run's loadout hands its harness: decided here, applied by the handler.
//!
//! A part the handler cannot apply refuses the Run with the reason, and the Mission waits until
//! an operator's change lets it go on; the loadout may accept a part as unenforced, which is
//! reported, never done quietly.

use super::DaemonState;
use crate::AgentEvent;
use crate::TimelineDetailKey;
use crate::directorates::m::mission::Mission;
use crate::directorates::m::roster::Agent;
use crate::directorates::registry::brief_data::BriefData;
use crate::directorates::registry::runs::RanLoadout;
use crate::directorates::registry::timeline::TimelineEvent;
use crate::directorates::section_00::agent::{AgentHandler, clearance_runs_commands};
use crate::directorates::section_00::loadout::{
    LoadoutSupport, RunLoadout, SERVER_MISSING, SERVER_OPTIONAL_MISSING, SERVER_UNVERIFIED,
};

/// What the Station decided: the loadout to hand over and what to report.
#[derive(Debug, Default, PartialEq, Eq)]
pub(super) struct Decided {
    pub(super) loadout: RunLoadout,
    pub(super) unenforced: Vec<String>,
    /// The granted servers whose attachment the handler cannot report.
    pub(super) unverified: Vec<String>,
}

/// The timeline action of a loadout a Run below field clearance was not handed.
const LOADOUT_DROPPED: &str = "loadout-dropped";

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
    let unenforced = match support {
        Some(support) => declared.check(support, remote_hands)?,
        None => Vec::new(),
    };
    let unverified = support.map_or_else(Vec::new, |support| declared.unverified(support));
    Ok(Decided {
        loadout: declared,
        unenforced,
        unverified,
    })
}

/// What [`issue`] gave a Run.
#[derive(Debug, Default)]
pub(super) struct Issued {
    /// What the harness is handed.
    pub(super) loadout: RunLoadout,
    /// Each catalog entry the Run was handed, in the order they combined, at the revision it
    /// held, for the Run's record; empty when its Mission is assigned none.
    pub(super) ran: Vec<RanLoadout>,
    /// The handler cannot say which servers attached and the harness runs on this host: the
    /// Station asks each before the harness starts ([`super::mcp_server::check_run`]).
    pub(super) ask_servers: bool,
}

/// The loadout of a Run: the catalog entries its Mission is assigned, combined in the order
/// listed. Refused with the reason when an entry is not declared, when two conflict, when the
/// Mission's role does not accept one, or when its handler cannot apply a part they do not accept
/// as unenforced. Reports each part it accepts as unenforced to the log and the timeline.
pub(super) fn issue(
    state: &DaemonState,
    mission: &Mission,
    agent: &Agent,
    remote_hands: bool,
    harness_here: bool,
    handler: Option<&dyn AgentHandler>,
) -> Result<Issued, String> {
    let mission_id = mission.mission_id.as_str();
    let operation = mission.operation_id.as_deref();
    let Some(catalog) = state.station.credentials.catalog() else {
        return match mission.loadouts.first() {
            Some(asked) => Err(format!(
                "the loadout {asked:?} its assignment names is not declared on this Station"
            )),
            None => Ok(Issued::default()),
        };
    };
    let entries = catalog
        .resolve(&mission.loadouts)
        .map_err(|error| format!("the loadouts of Mission {mission_id:?}: {error}"))?;
    if entries.is_empty() {
        return Ok(Issued::default());
    }
    if let Some(role) = mission.role_id.as_deref()
        && let Ok(role) = state.roster.role(role)
        && let Some(refused) = entries
            .iter()
            .find(|entry| !role.accepts_loadout(entry.id()))
    {
        return Err(format!(
            "role {:?} does not accept the loadout {:?}",
            role.id,
            refused.id()
        ));
    }
    let combined = catalog
        .combine(&mission.loadouts)
        .map_err(|error| error.to_string())?
        .ok_or_else(|| "no loadout".to_owned())?;
    let id = combined.id();
    let declared = catalog
        .run_loadout(&combined)
        .map_err(|error| format!("the loadout {id:?}: {error}"))?;
    let ran = entries
        .iter()
        .map(|entry| {
            catalog
                .revision(entry)
                .map(|revision| RanLoadout::new(entry.id(), revision))
                .map_err(|error| format!("the loadout {:?}: {error}", entry.id()))
        })
        .collect::<Result<Vec<_>, _>>()?;
    let support = handler
        .map(|handler| handler.loadout_support())
        .transpose()
        .map_err(|error| {
            format!(
                "the handler of Agent {:?} did not declare its loadout support: {error}",
                agent.id
            )
        })?;
    let wanted = !declared.is_empty();
    let decided = decide(declared, &agent.clearance, remote_hands, support.as_ref())
        .map_err(|reason| format!("the loadout {id:?}: {reason}"))?;
    if wanted && decided.loadout.is_empty() {
        note(
            state,
            mission_id,
            operation,
            LOADOUT_DROPPED,
            format!(
                "the Agent works at clearance {:?}, which runs no command, so the Run gets none of \
                 its loadout {id:?} (MCP servers and sandbox profile)",
                agent.clearance
            ),
        );
    }
    for line in &decided.unenforced {
        note(
            state,
            mission_id,
            operation,
            "loadout_weakened",
            line.clone(),
        );
    }
    let ask_servers = harness_here
        && !decided.loadout.mcp_servers.is_empty()
        && support
            .as_ref()
            .is_some_and(|support| support.mcp.is_none() && support.mcp_attach.is_some());
    // A server the Station cannot ask, its harness being on another host, stays unverified.
    for line in decided.unverified.iter().filter(|_| !ask_servers) {
        note(
            state,
            mission_id,
            operation,
            SERVER_UNVERIFIED,
            line.clone(),
        );
    }
    Ok(Issued {
        loadout: decided.loadout,
        ran,
        ask_servers,
    })
}

/// Writes a line about a Run's loadout to the log and, for a Mission of an Operation, to its
/// timeline under `action`.
fn note(
    state: &DaemonState,
    mission_id: &str,
    operation: Option<&str>,
    action: &str,
    line: String,
) {
    tracing::warn!("Mission {mission_id:?} loadout: {line}");
    let Some(operation) = operation else {
        return;
    };
    let event = TimelineEvent::new("mission", action, operation, state.clock.now() as f64)
        .station(state.station_id.clone())
        .mission(mission_id)
        .detail(TimelineDetailKey::Reason, line);
    if let Err(error) = state.intake.record_event(&event) {
        tracing::warn!(%error, "timeline event of Mission {mission_id:?} was not written");
    }
}

/// Why the Agent and the loadouts a charge chose for a Mission of `operation` cannot be assigned:
/// the Agent is not on the roster, a loadout is not declared on this Station, two of them
/// conflict (the reason names both and the item), or the Mission's `role` (else the Operation's
/// intake role) does not accept one (the reason names the role). The Station checks again when
/// the Run starts.
#[cfg(feature = "cables-mcp")]
pub(super) fn check_assignment(
    state: &DaemonState,
    operation: &str,
    role: Option<&str>,
    agent: Option<&str>,
    loadouts: Option<&[String]>,
) -> Result<(), String> {
    if let Some(agent) = agent {
        state
            .roster
            .agent(Some(operation), agent)
            .map_err(|_| format!("no Agent {agent:?} is on the roster"))?;
    }
    let Some(loadouts) = loadouts.filter(|loadouts| !loadouts.is_empty()) else {
        return Ok(());
    };
    let Some(catalog) = state.station.credentials.catalog() else {
        return Err(format!(
            "the loadout {:?} is not declared on this Station",
            loadouts[0]
        ));
    };
    catalog
        .combine(loadouts)
        .map_err(|error| error.to_string())?;
    let role = role.map(str::to_owned).or_else(|| {
        state
            .roster
            .operation(operation)
            .ok()
            .and_then(|operation| operation.intake_role.clone())
    });
    if let Some(role) = role
        && let Ok(role) = state.roster.role(&role)
        && let Some(refused) = loadouts.iter().find(|name| !role.accepts_loadout(name))
    {
        return Err(format!(
            "role {:?} does not accept the loadout {refused:?}",
            role.id
        ));
    }
    Ok(())
}

/// The timeline action written when the charge assigned loadouts other than the ones the
/// Mission's creator asked for.
pub(super) const LOADOUTS_ASSIGNED: &str = "loadouts-assigned";

/// Writes on the Mission's timeline what the charge assigned, when that differs from what the
/// person who made the Mission asked for: the request is only a request, and the choice the
/// Mission runs with is never left unsaid.
pub(super) fn note_assignment(
    state: &DaemonState,
    mission_id: &str,
    operation: &str,
    data: &BriefData,
) {
    let Some(assigned) = &data.assigned_loadouts else {
        return;
    };
    let asked = data.loadouts.as_deref().unwrap_or_default();
    if assigned.as_slice() == asked {
        return;
    }
    let list = |names: &[String]| {
        if names.is_empty() {
            "none".to_owned()
        } else {
            names.join(", ")
        }
    };
    let reason = format!(
        "the charge assigned the loadouts [{}]; the Mission asked for [{}]",
        list(assigned),
        list(asked)
    );
    let event = TimelineEvent::new(
        "mission",
        LOADOUTS_ASSIGNED,
        operation,
        state.clock.now() as f64,
    )
    .station(state.station_id.clone())
    .mission(mission_id)
    .detail(TimelineDetailKey::Reason, reason);
    if let Err(error) = state.intake.record_event(&event) {
        tracing::warn!(%error, "timeline event of Mission {mission_id:?} was not written");
    }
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
    use super::super::placement_tests::{empty_book, pinned_brief};
    use super::super::tests::wait_for_verifying;
    use super::super::{schedule_intake_once, schedule_queued_once};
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
        assert!(decided.unenforced.is_empty());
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
    fn a_granted_server_a_handler_cannot_report_is_unverified() {
        let support = LoadoutSupport {
            mcp_attach: Some("it reports no server status".to_owned()),
            ..LoadoutSupport::full()
        };
        let decided = decide(declared(&[], &[]), "field", false, Some(&support)).unwrap();
        assert_eq!(decided.unverified.len(), 1, "{decided:?}");
        assert!(decided.unverified[0].contains("unverified"), "{decided:?}");
        let reporting = decide(
            declared(&[], &[]),
            "field",
            false,
            Some(&LoadoutSupport::full()),
        )
        .unwrap();
        assert!(
            reporting.unverified.is_empty(),
            "a harness that reports is verified"
        );
        // An optional server is not waited for, so nothing says it is unverified.
        let mut optional = declared(&[], &[]);
        optional.mcp_servers[0].optional = true;
        let decided = decide(optional, "field", false, Some(&support)).unwrap();
        assert!(decided.unverified.is_empty(), "{decided:?}");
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
        assert_eq!(decided.unenforced.len(), 1);
        assert!(
            decided.unenforced[0].contains("delete"),
            "{:?}",
            decided.unenforced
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

    // The Agent's record still carries the `loadout` key it once had: it reads, and means nothing.
    const AGENTS: &str = "[role.writer]\npurpose = \"Writes\"\npolicy = \"Write it.\"\n\
         [agent.007]\nhandler = \"mock-verdict\"\nmodel = \"clear\"\nroles = [\"writer\"]\n\
         loadout = \"review-tools\"\n";

    const CATALOG: &str = "[loadout.review-tools]\nenv = { REVIEW = \"1\" }\n\
         [loadout.read-only]\nenv = { READ_ONLY = \"1\" }\n\
         [loadout.locked]\nsandbox = \"tight\"\n\
         [loadout.writable]\nsandbox = \"wide\"\n\
         [loadout.served]\nmcp = [\"files\"]\n\
         [mcp.files]\ncommand = [\"mcp-files\"]\n\
         [sandbox.tight]\nread_only = [\"$WORKTREE\"]\n\
         [sandbox.wide]\nread_write = [\"$WORKTREE\"]\n";

    /// A Station with `CATALOG` and the brief `id`, which asks for the loadouts `asked` and which
    /// the charge assigned `assigned` (`None`: no charge decided), filed and queued.
    fn queued(
        root: &std::path::Path,
        agents: &str,
        (id, asked, assigned): (&str, &[&str], Option<&[&str]>),
    ) -> (DaemonState, String) {
        let mut state = empty_book(root, agents);
        state.station = state
            .station
            .clone()
            .into_builder()
            .loadouts(
                crate::directorates::q::LoadoutCatalog::from_text(
                    crate::bootstrap::format::Format::Toml,
                    CATALOG,
                )
                .unwrap(),
            )
            .build();
        let names =
            |list: &[&str]| -> Vec<String> { list.iter().map(|name| (*name).to_owned()).collect() };
        let mut brief = pinned_brief(&format!("loadout-{id}-{}", std::process::id()), &[]);
        brief.role = Some("writer".to_owned());
        brief.data.loadouts = (!asked.is_empty()).then(|| names(asked));
        brief.data.assigned_loadouts = assigned.map(names);
        state.intake.submit_brief(&brief).unwrap();
        schedule_intake_once(&state);
        (state, brief.key())
    }

    /// A handler that applies a loadout and cannot tell whether a server attached.
    struct Mute;

    impl AgentHandler for Mute {
        fn start(
            &self,
            _: crate::AgentStart,
            _: crate::guatiao::library::Object<dyn crate::AgentTerminal>,
        ) -> Result<
            crate::guatiao::library::Object<dyn crate::AgentSession>,
            crate::guatiao::library::ProviderError,
        > {
            unreachable!("only its loadout support is asked")
        }

        fn resume(
            &self,
            _: crate::AgentResume,
            _: crate::guatiao::library::Object<dyn crate::AgentTerminal>,
        ) -> Result<
            crate::guatiao::library::Object<dyn crate::AgentSession>,
            crate::guatiao::library::ProviderError,
        > {
            unreachable!("only its loadout support is asked")
        }

        fn loadout_support(
            &self,
        ) -> Result<LoadoutSupport, crate::guatiao::library::ProviderError> {
            Ok(LoadoutSupport {
                mcp_attach: Some("it reports no server status".to_owned()),
                ..LoadoutSupport::full()
            })
        }
    }

    impl crate::directorates::section_00::agent::AgentHandlerOffers for Mute {}

    #[tokio::test]
    async fn an_unverified_server_is_on_the_timeline() {
        let root = tempfile::tempdir().unwrap();
        // Queued under a loadout its own handler takes; what is issued is asked of `Mute`.
        let (state, key) = queued(root.path(), AGENTS, ("served", &["review-tools"], None));
        let mut mission = super::super::tests::mission_state(&state, &key);
        mission.loadouts = vec!["served".to_owned()];
        let mut agent = state.roster.agent(Some("G"), "007").unwrap().clone();
        let noted = |action: &str| -> Vec<String> {
            state
                .intake
                .timeline_events("G")
                .unwrap()
                .iter()
                .filter(|event| event.action == action)
                .filter_map(|event| event.detail.get(TimelineDetailKey::Reason).cloned())
                .collect()
        };
        agent.clearance = "field".to_owned();
        // A harness on another host: the Station cannot ask its servers.
        let issued = issue(&state, &mission, &agent, false, false, Some(&Mute)).unwrap();
        assert!(!issued.ask_servers);
        assert_eq!(
            issued.loadout.mcp_servers.len(),
            1,
            "the Run starts with it"
        );
        let said = noted(SERVER_UNVERIFIED);
        assert_eq!(said.len(), 1, "{said:?}");
        assert!(
            said[0].contains("\"files\"") && said[0].contains("it reports no server status"),
            "{said:?}"
        );
        assert!(noted(LOADOUT_DROPPED).is_empty());
        // A harness on this host: the Station asks the server, and does not call it unverified.
        let issued = issue(&state, &mission, &agent, false, true, Some(&Mute)).unwrap();
        assert!(issued.ask_servers);
        assert_eq!(noted(SERVER_UNVERIFIED).len(), 1);

        // An Agent whose clearance runs no command is handed none of it, and that is written too.
        agent.clearance = "desk".to_owned();
        let issued = issue(&state, &mission, &agent, false, false, Some(&Mute)).unwrap();
        assert!(issued.loadout.is_empty());
        let said = noted(LOADOUT_DROPPED);
        assert_eq!(said.len(), 1, "{said:?}");
        assert!(said[0].contains("served"), "{said:?}");
    }

    #[tokio::test]
    async fn a_run_records_every_loadout_revision() {
        let root = tempfile::tempdir().unwrap();
        let catalog = crate::directorates::q::LoadoutCatalog::from_text(
            crate::bootstrap::format::Format::Toml,
            CATALOG,
        )
        .unwrap();
        let revision = |id: &str| catalog.revision(catalog.entry(id).unwrap()).unwrap();
        let ran = |ids: &[&str]| -> Vec<RanLoadout> {
            ids.iter()
                .map(|id| RanLoadout::new(*id, revision(id)))
                .collect()
        };
        // A case's name, what the Mission asks for, the charge's assignment, and what runs.
        type Case = (
            &'static str,
            &'static [&'static str],
            Option<&'static [&'static str]>,
            &'static [&'static str],
        );
        let cases: [Case; 5] = [
            // What the Mission asked for, with no charge deciding, is what it runs with.
            ("asked", &["read-only"], None, &["read-only"]),
            // Several, in the order listed, each recorded with its own revision.
            (
                "several",
                &["review-tools", "read-only"],
                None,
                &["review-tools", "read-only"],
            ),
            // The charge's assignment is what runs, whatever was asked.
            (
                "assigned",
                &["review-tools"],
                Some(&["read-only"]),
                &["read-only"],
            ),
            // An assignment of none is none: the Agent's old `loadout` key gives nothing.
            ("none", &["review-tools"], Some(&[]), &[]),
            ("unasked", &[], None, &[]),
        ];
        for (id, asked, assigned, expected) in cases {
            let directory = root.path().join(id);
            std::fs::create_dir_all(&directory).unwrap();
            let (state, key) = queued(&directory, AGENTS, (id, asked, assigned));
            let kept: Vec<String> = expected.iter().map(|name| (*name).to_owned()).collect();
            assert_eq!(
                super::super::tests::mission_state(&state, &key).loadouts,
                kept,
                "{id}: the Mission keeps what it is assigned"
            );
            schedule_queued_once(&state).await;
            wait_for_verifying(&state, &key).await;
            let run = state.intake.latest_run(&key).unwrap().unwrap();
            assert_eq!(
                run.loadouts,
                ran(expected),
                "{id}: the Run says which entries, at which revisions, it was handed"
            );
        }
        assert_ne!(revision("read-only"), revision("review-tools"));
    }

    /// 2026-10-25T03:00:00Z, a window of the `0 3 * * *` Sleeper below.
    const WINDOW: i64 = 1_792_897_200;

    #[tokio::test]
    async fn a_sleepers_loadouts_reach_its_run() {
        let root = tempfile::tempdir().unwrap();
        let mut state = super::super::tests::test_state(
            root.path(),
            "[operation.G.sleepers.deps]\nschedule = \"0 3 * * *\"\ntitle = \"Deps\"\n\
             prompt = \"Update.\"\nagent = \"007\"\nrole = \"writer\"\n\
             loadouts = [\"review-tools\", \"read-only\"]\n",
            AGENTS,
        );
        state.missions = Default::default();
        super::super::publish_station_check_in(&state);
        let catalog = crate::directorates::q::LoadoutCatalog::from_text(
            crate::bootstrap::format::Format::Toml,
            CATALOG,
        )
        .unwrap();
        state.station = state
            .station
            .clone()
            .into_builder()
            .loadouts(catalog.clone())
            .build();
        let sleeper = state.roster.operation("G").unwrap().sleepers["deps"].clone();
        assert_eq!(sleeper.loadouts, ["review-tools", "read-only"]);
        state
            .intake
            .authorize_sleeper("G", "deps", &sleeper, "operator", WINDOW - 86_400)
            .unwrap();
        let fired = crate::station::sources::fire_due_sleepers_with(
            state.intake.as_ref(),
            (&state.roster, &catalog),
            "test",
            WINDOW + 60,
            &mut Default::default(),
        );
        assert_eq!(fired, 1, "the window fires: its loadouts are acceptable");
        let key = state.intake.list_new().unwrap().remove(0).key();
        schedule_intake_once(&state);
        assert_eq!(
            super::super::tests::mission_state(&state, &key).loadouts,
            ["review-tools", "read-only"],
            "the Mission is given the Sleeper's loadouts, in order"
        );
        schedule_queued_once(&state).await;
        wait_for_verifying(&state, &key).await;
        let revision = |id: &str| catalog.revision(catalog.entry(id).unwrap()).unwrap();
        let run = state.intake.latest_run(&key).unwrap().unwrap();
        assert_eq!(
            run.loadouts,
            [
                RanLoadout::new("review-tools", revision("review-tools")),
                RanLoadout::new("read-only", revision("read-only")),
            ],
            "the Run says which entries, at which revisions, it was handed"
        );
    }

    #[tokio::test]
    async fn a_choice_that_differs_from_the_request_is_written_on_the_timeline() {
        let root = tempfile::tempdir().unwrap();
        let (state, _) = queued(
            root.path(),
            AGENTS,
            ("differs", &["review-tools"], Some(&["read-only"])),
        );
        let events = state.intake.timeline_events("G").unwrap();
        let noted: Vec<String> = events
            .iter()
            .filter(|event| event.action == LOADOUTS_ASSIGNED)
            .filter_map(|event| event.detail.get(TimelineDetailKey::Reason).cloned())
            .collect();
        assert_eq!(noted.len(), 1, "{events:?}");
        assert!(
            noted[0].contains("read-only") && noted[0].contains("review-tools"),
            "{noted:?}"
        );
        // The request itself is not a choice: nothing is said when the two agree.
        let other = tempfile::tempdir().unwrap();
        let (state, _) = queued(
            other.path(),
            AGENTS,
            ("agrees", &["read-only"], Some(&["read-only"])),
        );
        assert!(
            state
                .intake
                .timeline_events("G")
                .unwrap()
                .iter()
                .all(|event| event.action != LOADOUTS_ASSIGNED)
        );
    }

    #[tokio::test]
    async fn a_role_that_lists_its_loadouts_refuses_another_at_the_start_naming_the_role() {
        let root = tempfile::tempdir().unwrap();
        let agents = AGENTS.replace(
            "policy = \"Write it.\"\n",
            "policy = \"Write it.\"\nloadouts = [\"review-tools\"]\n",
        );
        let (state, key) = queued(
            root.path(),
            &agents,
            (
                "refused",
                &["review-tools"],
                Some(&["review-tools", "read-only"]),
            ),
        );
        schedule_queued_once(&state).await;
        let mission = super::super::tests::mission_state(&state, &key);
        let waiting = mission.waiting.expect("the Mission waits with the reason");
        assert!(
            waiting.contains("role \"writer\"") && waiting.contains("\"read-only\""),
            "{waiting}"
        );
        assert!(
            state.intake.latest_run(&key).unwrap().is_none(),
            "no Run was opened"
        );
    }

    #[tokio::test]
    async fn a_loadout_an_assignment_names_that_is_not_declared_holds_the_brief_naming_it() {
        let root = tempfile::tempdir().unwrap();
        let (state, key) = queued(root.path(), AGENTS, ("absent", &["missing"], None));
        let reason = super::super::credentials::intake_gap(
            &state,
            "G",
            "007",
            &["read-only".to_owned(), "missing".to_owned()],
        )
        .expect("the brief waits");
        assert!(reason.contains("\"missing\""), "{reason}");
        assert!(state.intake.latest_run(&key).unwrap().is_none());
    }

    #[tokio::test]
    async fn loadouts_that_conflict_hold_the_brief_naming_both() {
        let root = tempfile::tempdir().unwrap();
        let (state, key) = queued(
            root.path(),
            AGENTS,
            ("conflict", &[], Some(&["locked", "writable"])),
        );
        let reason = super::super::credentials::intake_gap(
            &state,
            "G",
            "007",
            &["locked".to_owned(), "writable".to_owned()],
        )
        .expect("the brief waits");
        assert!(
            reason.contains("locked") && reason.contains("writable") && reason.contains("sandbox"),
            "{reason}"
        );
        assert!(state.intake.latest_run(&key).unwrap().is_none());
    }
}
