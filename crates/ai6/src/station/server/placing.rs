//! Where a Mission may run: capacity, placement requests, the brief's assignment and the agent it resolves to.

use super::*;
use crate::directorates::m::roster::{Agent, AgentRoute};
use crate::directorates::section_00::programs::HarnessSearch;

/// Whether the Operation's and the Agent's `max_concurrent` leave room for one more Mission,
/// counting this Station's active Missions and every Station's leases. The capacity of the
/// Station that would run it is placement's to judge, from what that Station published.
pub(super) fn has_assignment_capacity(
    state: &DaemonState,
    operation_id: &str,
    agent_id: &str,
) -> bool {
    let Ok(starting) = state.starting.lock() else {
        return false;
    };
    let Ok(runs) = state.runs.lock() else {
        return false;
    };
    let active_ids: BTreeSet<String> = starting
        .iter()
        .cloned()
        .chain(runs.keys().cloned())
        .collect();
    drop(runs);
    drop(starting);

    let Ok(operation) = state.roster.operation(operation_id) else {
        return false;
    };
    let Ok(agent) = state.roster.agent(Some(operation_id), agent_id) else {
        return false;
    };
    let active_missions = state
        .missions
        .lock()
        .map(|missions| {
            missions
                .list()
                .into_iter()
                .filter(|mission| active_ids.contains(mission.mission_id.as_str()))
                .collect::<Vec<_>>()
        })
        .unwrap_or_default();
    let Ok(leases) = state.intake.leases() else {
        return false;
    };
    // A Mission waiting for a person (a review, a hold) has no harness running: it takes no place.
    let waiting = waiting_everywhere(state);
    let active_mission_ids = active_missions
        .iter()
        .map(|mission| mission.mission_id.as_str())
        .collect::<BTreeSet<_>>();
    let leases: Vec<Lease> = leases
        .into_iter()
        .filter(|lease| {
            !lease
                .meta()
                .mission_id
                .as_deref()
                .is_some_and(|mission_id| waiting.contains(mission_id))
        })
        .collect();
    let station_leases = leases
        .iter()
        .filter(|lease| lease.meta().operation.as_deref() == Some(operation_id))
        .filter(|lease| {
            lease.station() != state.station_id
                || !lease
                    .meta()
                    .mission_id
                    .as_deref()
                    .is_some_and(|mission_id| active_mission_ids.contains(mission_id))
        })
        .count();
    if operation.max_concurrent.is_some_and(|limit| {
        active_missions
            .iter()
            .filter(|mission| mission.operation_id.as_deref() == Some(operation_id))
            .count()
            + station_leases
            >= limit
    }) {
        return false;
    }
    let agent_leases = leases
        .iter()
        .filter(|lease| lease.meta().agent.as_deref() == Some(agent_id))
        .filter(|lease| {
            lease.station() != state.station_id
                || !lease
                    .meta()
                    .mission_id
                    .as_deref()
                    .is_some_and(|mission_id| active_mission_ids.contains(mission_id))
        })
        .count();
    !agent.max_concurrent.is_some_and(|limit| {
        active_missions
            .iter()
            .filter(|mission| mission.agent_id.as_deref() == Some(agent_id))
            .count()
            + agent_leases
            >= limit
    })
}

/// Chooses the Station and Agent for a brief with M's placement, judged on what each Station
/// published: its capacity and running Runs, handlers, Theaters and resources. `agent` is
/// the Agent the brief names; without one, each Station is offered the posted Agents its own
/// handlers can run, quarantined and retired ones left out. The best choice whose Agent and Operation
/// still have room is taken; an error, why nothing can take it, leaves the brief queued.
pub(super) fn place_brief(
    state: &DaemonState,
    brief: &Brief,
    operation_id: &str,
    (agent, role): (Option<&str>, Option<&str>),
    leases: &[Lease],
) -> Result<PlacementChoice, String> {
    let request = request_of(state, brief, (agent, role));
    place_request(state, operation_id, request, leases)
}

/// What placement is asked for `brief`.
fn request_of(
    state: &DaemonState,
    brief: &Brief,
    (agent, role): (Option<&str>, Option<&str>),
) -> PlacementRequest {
    PlacementRequest {
        stations: brief.stations.clone(),
        agent: agent.map(str::to_owned),
        role: role.map(str::to_owned),
        // A named Agent is taken as named; tags choose among the posted ones.
        tags: if agent.is_some() {
            Vec::new()
        } else {
            brief.tags.clone()
        },
        deciding_station: Some(state.station_id.clone()),
        brief: Some(brief.key()),
    }
}

/// Whether a Station other than `holder` could take `brief` now. A dry run: nothing is placed,
/// reserved or counted, and what cannot be judged is a no.
pub(super) fn placeable_beside(state: &DaemonState, brief: &Brief, holder: &str) -> bool {
    let Ok((operation_id, agent, role)) = resolve_brief_assignment(state, brief) else {
        return false;
    };
    let Ok(leases) = state.intake.leases() else {
        return false;
    };
    let request = request_of(state, brief, (agent.as_deref(), role.as_deref()));
    placement_of(state, &operation_id, &request, &leases).is_ok_and(|(placed, _)| {
        placed.choices.iter().any(|choice| {
            choice.station != holder && has_assignment_capacity(state, &operation_id, &choice.agent)
        })
    })
}

/// Why nothing could ever take `brief` as the Operation's roster and the Stations' published
/// facts stand, or `None` when something could, or when that cannot be judged (no Station has
/// checked in, or the Registry or roster cannot be read). A dry run: capacity is not judged and
/// nothing is placed, reserved or counted.
pub(super) fn unplaceable_reason_of(state: &DaemonState, brief: &Brief) -> Option<String> {
    let (operation_id, agent, role) = match resolve_brief_assignment(state, brief) {
        Ok(assignment) => assignment,
        Err(reason) => return Some(reason),
    };
    let leases = state.intake.leases().ok()?;
    let request = request_of(state, brief, (agent.as_deref(), role.as_deref()));
    let (placed, stations) = placement_of(state, &operation_id, &request, &leases).ok()?;
    (!stations.is_empty() && placed.choices.is_empty())
        .then(|| placed.why_none(&request, &stations))
}

/// [`place_brief`] for any request: the best choice with room, or why there is none.
fn place_request(
    state: &DaemonState,
    operation_id: &str,
    request: PlacementRequest,
    leases: &[Lease],
) -> Result<PlacementChoice, String> {
    let (placed, stations) = placement_of(state, operation_id, &request, leases)?;
    if let Some(choice) = placed
        .choices
        .iter()
        .find(|choice| has_assignment_capacity(state, operation_id, &choice.agent))
    {
        return Ok(choice.clone());
    }
    Err(unplaced_reason(&placed, &request, &stations))
}

/// What M's placement makes of `request` for the Operation on what each Station published, and the
/// Stations it judged: every choice and every rejection, before any capacity is taken.
pub(super) fn placement_of(
    state: &DaemonState,
    operation_id: &str,
    request: &PlacementRequest,
    leases: &[Lease],
) -> Result<(placement::Placement, Vec<StationFacts>), String> {
    let mut policy = OperationPolicy::from_roster(&state.roster, operation_id)
        .map_err(|error| error.to_string())?;
    let mut unavailable = medical::quarantined_agents(state, Some(operation_id));
    unavailable.extend(agents::retired_agents(state, operation_id));
    let posted = &mut policy.agents;
    posted.retain(|agent| !unavailable.contains(&agent.id));
    if state.station.limits().placement.spread {
        routes::spread_facts(state, operation_id, posted);
    }
    policy.unknown_use_permille = Some(state.station.limits().accounts.unknown_use_permille);
    let records = state
        .intake
        .stations(Duration::MAX)
        .map_err(|error| format!("the Registry's Stations could not be read: {error}"))?;
    let stops = state
        .intake
        .station_stops()
        .map_err(|error| format!("which Stations are off could not be read: {error}"))?;
    let now = unix_now();
    let stations: Vec<StationFacts> = records
        .iter()
        .map(|record| {
            let load = station_load(state, leases, record);
            let mut facts = StationFacts::from_record(
                record,
                now,
                state.intake.limits().stations.gone_dark_after.0,
                load,
            )
            .with_stops(&stops);
            // This Station's own record is as fresh as its last give-back, not its last check-in.
            if record.station() == state.station_id {
                facts.declined = health::declined_here(state, now).into_keys().collect();
                facts.fetching_checkouts = checkouts::fetching(state);
            }
            facts
        })
        .collect();
    Ok((placement::place(&policy, request, &stations), stations))
}

/// How many of `leases` take up a place at `record`'s Station. A Mission whose harness is not
/// running (verifying, held, or blocked with its Run closed) waits for a person, not for a
/// place, so its lease does not count: this Station knows its own, and another Station names
/// its own in its check-in (`waiting_missions`).
pub(super) fn station_load(state: &DaemonState, leases: &[Lease], record: &StationRecord) -> usize {
    let station = record.station();
    let local;
    let waiting = if station == state.station_id {
        local = waiting_missions(state);
        local.as_ref()
    } else {
        record.check_in().waiting_missions.as_ref()
    };
    leases
        .iter()
        .filter(|lease| lease.station() == station)
        .filter(|lease| {
            lease
                .meta()
                .mission_id
                .as_deref()
                .is_none_or(|mission_id| !waiting.is_some_and(|keys| keys.contains(mission_id)))
        })
        .count()
}

/// The Missions waiting for a person with no harness running, on this Station and on every other
/// Station's last check-in.
pub(super) fn waiting_everywhere(state: &DaemonState) -> BTreeSet<String> {
    let mut waiting = waiting_missions(state).unwrap_or_default();
    for record in state.intake.stations(Duration::MAX).unwrap_or_default() {
        if record.station() == state.station_id {
            continue;
        }
        if let Some(waiting_here) = record.into_check_in().waiting_missions {
            waiting.extend(waiting_here);
        }
    }
    waiting
}

/// This Station's Missions that wait for a person with no harness running: verifying, held, or
/// blocked with its Run closed. None when its state cannot be read.
pub(super) fn waiting_missions(state: &DaemonState) -> Option<BTreeSet<String>> {
    let live: BTreeSet<String> = match (state.starting.lock(), state.runs.lock()) {
        (Ok(starting), Ok(runs)) => starting
            .iter()
            .cloned()
            .chain(runs.keys().cloned())
            .collect(),
        _ => return None,
    };
    let missions = state.missions.lock().ok()?;
    Some(
        missions
            .list()
            .into_iter()
            .filter(|mission| {
                matches!(
                    mission.state,
                    MissionState::Verifying | MissionState::Held | MissionState::Blocked
                )
            })
            .map(|mission| mission.mission_id.to_string())
            .filter(|mission_id| !live.contains(mission_id))
            .collect(),
    )
}

/// Why placement found nothing that can take a request, one clause per thing it ruled out. A
/// request that names Stations is told only about those, and about each it names that never
/// checked in: a Station ID matches exactly.
pub(super) fn unplaced_reason(
    placed: &placement::Placement,
    request: &PlacementRequest,
    stations: &[StationFacts],
) -> String {
    if !placed.choices.is_empty() {
        let mut agents: Vec<&str> = placed
            .choices
            .iter()
            .map(|choice| choice.agent.as_str())
            .collect();
        agents.dedup();
        return format!(
            "every place that fits is taken: the Operation or Agent ({}) is at its max_concurrent",
            agents.join(", ")
        );
    }
    placed.why_none(request, stations)
}

pub(crate) fn mission_id_for_brief(brief: &Brief) -> Result<MissionId, String> {
    let key = brief.key();
    let candidate = if key.len() <= MAX_ID_BYTES {
        key
    } else {
        let hash = key.bytes().fold(0xcbf29ce484222325_u64, |hash, byte| {
            (hash ^ u64::from(byte)).wrapping_mul(0x100000001b3)
        });
        let readable_bytes = MAX_ID_BYTES - "brief--".len() - 16;
        format!("brief-{}-{hash:016x}", &key[..readable_bytes])
    };
    MissionId::try_new(candidate)
        .map_err(|error| format!("brief identity cannot become a Mission ID: {error}"))
}

/// The brief's Operation, the Agent it names and its role. A brief that names no Agent gets
/// `None`: placement picks one per Station from that Station's handlers, so here it is only
/// checked that some posted, unquarantined Agent qualifies, wherever it can run.
pub(super) fn resolve_brief_assignment(
    state: &DaemonState,
    brief: &Brief,
) -> Result<(String, Option<String>, Option<String>), String> {
    let station_key = brief
        .operation
        .as_deref()
        .ok_or_else(|| "brief does not name a registered Operation".to_owned())?;
    let operation = state
        .roster
        .operation(station_key)
        .map_err(|error| error.to_string())?;
    let role = brief
        .role
        .as_deref()
        .map(|key| configured_agent_role(state, Some(&operation.id), key))
        .transpose()?;
    let Some(agent_key) = brief.agent.as_deref() else {
        brief_agent(state, brief, &operation.id, None)?;
        return Ok((operation.id.clone(), None, role.map(|role| role.id)));
    };
    let agent = state
        .roster
        .agent(Some(&operation.id), agent_key)
        .map_err(|error| error.to_string())?;
    if let Some(retired) = agents::retired(state, &agent) {
        return Err(retired);
    }
    if medical::is_quarantined(state, &agent.id, Some(&operation.id)) {
        // As at mint: a brief with a role goes to the next qualified Agent; one with none to
        // choose by fails naming the quarantine and why, never waits unsaid.
        if role.is_some() && operation.quarantine.reroute {
            brief_agent(state, brief, &operation.id, None)?;
            return Ok((operation.id.clone(), None, role.map(|role| role.id)));
        }
        let why = state
            .intake
            .quarantines()
            .unwrap_or_default()
            .into_iter()
            .find(|record| record.covers(&agent.id, Some(&operation.id)))
            .map(|record| format!(": {}", record.reason))
            .unwrap_or_default();
        return Err(format!("Agent {:?} is quarantined{why}", agent.id));
    }
    if let Some(role) = &role
        && !agent.has_role(&role.id)
    {
        return Err(format!(
            "Agent {:?} does not have role {:?}",
            agent.id, role.id
        ));
    }
    Ok((
        operation.id.clone(),
        Some(agent.id),
        role.map(|role| role.id),
    ))
}

/// What a decision that would end a brief or a Mission for a name its roster lacks came to.
pub(super) enum Undecided {
    /// Refused on the configuration read now: the Registry does not know it either.
    Refused(String),
    /// The roster may be behind its source, which cannot be read or whose newest revision is
    /// refused: absence proves nothing, so the caller waits and says why.
    Behind(String),
}

impl From<String> for Undecided {
    fn from(refusal: String) -> Self {
        Self::Refused(refusal)
    }
}

impl std::fmt::Display for Undecided {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Refused(reason) | Self::Behind(reason) => formatter.write_str(reason),
        }
    }
}

/// `decide` on `state`. A roster is read from the configuration at a poll, so a name the Registry
/// took a second ago (an Operation `set` just now) may not be in it yet: when `decide` says the
/// roster lacks a name, the configuration is read again and `decide` is made once more on it. The
/// state it was then made on comes back beside the answer, for what follows in the same step.
/// `since` is when the brief or claim was listed ([`DaemonState::read_again`]). Blocks on the source.
pub(super) fn decide_after_reading<T>(
    state: &DaemonState,
    since: std::time::Instant,
    decide: impl Fn(&DaemonState) -> Result<T, String>,
) -> (Result<T, Undecided>, Option<DaemonState>) {
    let first = match decide(state) {
        Ok(decided) => return (Ok(decided), None),
        Err(first) => first,
    };
    if !roster::lacks_a_name(&first) {
        return (Err(Undecided::Refused(first)), None);
    }
    match state.read_again(since) {
        Ok(fresh) => (decide(&fresh).map_err(Undecided::Refused), Some(fresh)),
        Err(why) => (Err(Undecided::Behind(format!("{first} ({why})"))), None),
    }
}

/// The posted, unquarantined Agent that best fits the brief's role and tags among those whose
/// handler is one of `handlers`, or any handler when `None`.
pub(super) fn brief_agent(
    state: &DaemonState,
    brief: &Brief,
    operation_id: &str,
    handlers: Option<&[String]>,
) -> Result<String, String> {
    agents::select(
        state,
        Some(operation_id),
        brief.role.as_deref(),
        &brief.tags,
        handlers,
        &[],
    )
    .map(|agent| agent.id)
    .map_err(|error| error.to_string())
}

/// The terminal provider this Station starts a harness that talks over `stdio` in: its pin, when
/// that suits the harness, else one chosen among the available providers.
pub(super) fn station_terminal(state: &DaemonState, stdio: HarnessStdio) -> Result<String, String> {
    state
        .plugins
        .choose_terminal(stdio, state.station.terminal.as_deref())
        .map_err(|refusal| format!("this Station cannot start the harness: {refusal}"))
}

/// The providers this Station has loaded, with the schema and form of each one's configuration.
/// Past `[scheduler] provider_catalog_bytes` the schemas and forms are left out and each entry
/// keeps its digest, so Universal Exports still lists what is loaded.
pub(super) fn provider_catalog(state: &DaemonState) -> Vec<crate::providers::ProviderEntry> {
    let budget = state.station.limits().scheduler.provider_catalog_bytes;
    let entries = state.plugins.catalog();
    match serde_json::to_vec(&entries) {
        Ok(encoded) if budget.allows(encoded.len()) => entries,
        Ok(_) => {
            tracing::info!(
                "the provider catalog exceeds the {budget}-byte check-in budget                  ([scheduler] provider_catalog_bytes); schemas and forms are left out"
            );
            entries
                .into_iter()
                .map(crate::providers::ProviderEntry::without_schema)
                .collect()
        }
        Err(error) => {
            tracing::warn!(%error, "could not encode the provider catalog");
            Vec::new()
        }
    }
}

/// The libraries this Station found and did not load, for a person to approve. Past
/// `[scheduler] found_libraries` the rest are left out.
pub(super) fn found_libraries(state: &DaemonState) -> Vec<crate::providers::FoundLibrary> {
    let limit = state.station.limits().scheduler.found_libraries;
    let found = &state.plugins.scan_summary().found;
    if !limit.allows(found.len()) {
        tracing::info!(
            "{} libraries were found and not loaded; the check-in lists {limit} \
             ([scheduler] found_libraries)",
            found.len()
        );
    }
    found.iter().take(limit.or_max()).cloned().collect()
}

pub(super) fn available_handlers(state: &DaemonState) -> Vec<String> {
    state
        .plugins
        .handlers()
        .into_iter()
        .filter(|provider| provider.unavailable.is_none())
        .map(|provider| provider.id)
        .collect()
}

/// Why `agent` on `route` cannot start on this Station's own host, where a charge and a
/// conversation run: it has no such handler, or not the program the handler starts. `None` when it
/// can, or when the handler names no program to look for.
pub(super) fn cannot_start_here(
    state: &DaemonState,
    agent: &Agent,
    route: &AgentRoute,
) -> Option<String> {
    if !available_handlers(state).contains(&route.handler) {
        return Some(format!("this Station has no {:?} handler", route.handler));
    }
    let program = state
        .plugins
        .handler_from_settings(&route.handler, &route.handler_settings)
        .ok()?
        .program()
        .ok()??;
    let environment = agent.on_route(route).env;
    HarnessSearch::own().missing(&agent.id, &program, &environment)
}

/// The part of a Run's start-up context that holds for its whole life: the Agent's own
/// context, then its role's purpose and policy. A resume passes it again
/// ([`AgentResume::initial_context`]).
pub(super) fn standing_context(agent_context: &str, role: Option<&AgentRole>) -> Vec<String> {
    let mut context = Vec::new();
    if !agent_context.trim().is_empty() {
        context.push(agent_context.to_owned());
    }
    if let Some(role) = role {
        context.push(format!("Role purpose: {}", role.purpose));
        context.push(format!("Role policy: {}", role.policy));
    }
    context
}

pub(super) fn configured_agent_role(
    state: &DaemonState,
    operation_id: Option<&str>,
    key: &str,
) -> Result<AgentRole, String> {
    if let Some(operation_id) = operation_id
        && let Some(role) = state
            .intake
            .agent_role(operation_id, key)
            .map_err(|error| error.to_string())?
    {
        return Ok(role);
    }
    state
        .roster
        .role(key)
        .cloned()
        .map_err(|error| error.to_string())
}

/// Whether `brief` is the next run of `existing`, a Mission of this Station's book that
/// ended: another brief for it, a reopened item or a standing Sleeper's next window. The same
/// brief claimed again is a lapse recovered, not a run. A Mission that records no brief
/// is judged by what it was told.
pub(super) fn is_next_run(existing: &Mission, operation_id: &str, brief: &Brief) -> bool {
    is_terminal_state(existing.state)
        && existing.operation_id.as_deref() == Some(operation_id)
        && match &existing.brief_digest {
            Some(ran) => *ran != content_digest(brief),
            None => existing.prompt != brief.prompt(),
        }
}

#[cfg(test)]
mod tests {
    use super::super::test_support::*;

    use super::super::*;

    use crate::directorates::registry::store::FileRegistry;

    use std::fs;

    use std::sync::Mutex;

    #[test]
    fn unpinned_station_uses_an_available_terminal() {
        let root = tempfile::tempdir().unwrap();
        let mut state = capacity_test_state(root.path(), 1, 1);
        state.station = StationConfig::default();
        let interactive = HarnessStdio::Terminal;
        assert_eq!(
            station_terminal(&state, interactive).unwrap(),
            "mock-terminal"
        );
        state.station = StationConfig::builder().terminal("pinned").build();
        assert_eq!(station_terminal(&state, interactive).unwrap(), "pinned");
        state.plugins = Arc::new(plugins::Plugins::scan(&[]));
        state.station = StationConfig::default();
        assert!(station_terminal(&state, interactive).is_err());
    }

    /// The terminal suits what the Agent's handler declares: a JSON handler gets `pipe` beside
    /// `pty`, an interactive one `pty`.
    #[test]
    fn a_station_gives_each_handler_a_terminal_that_suits_it() {
        let root = tempfile::tempdir().unwrap();
        let mut state = capacity_test_state(root.path(), 1, 1);
        state.station = StationConfig::default();
        state.plugins = Arc::new(plugins::testing::terminal_choice(true));
        let stdio = |handler: &str| {
            state
                .plugins
                .handler(handler, None)
                .unwrap()
                .stdio()
                .unwrap()
        };
        assert_eq!(
            station_terminal(&state, stdio("json-agent")).unwrap(),
            "pipe"
        );
        assert_eq!(station_terminal(&state, stdio("tty-agent")).unwrap(), "pty");
    }

    /// A Mission blocked at the review gate has no harness running, so its lease holds no
    /// Operation or Agent place: its reviewers can start when `max_concurrent` is 1.
    #[test]
    fn a_blocked_author_with_no_run_leaves_its_operation_and_agent_place_free() {
        let root = tempfile::tempdir().unwrap();
        let state = capacity_test_state(root.path(), 1, 1);
        let key = queue_brief(&state, "mission-1", Some("007"));
        let meta = crate::LeaseMeta {
            mission_id: Some(("mission-1").to_string()),
            operation: Some(("G").to_string()),
            agent: Some(("007").to_string()),
            ..crate::LeaseMeta::default()
        };
        state
            .intake
            .claim_with_lease(Some(&key), "test", state.mission_lease(), meta)
            .unwrap()
            .expect("the brief is claimed");
        assert!(
            !has_assignment_capacity(&state, "G", "007"),
            "a queued Mission's lease holds the place"
        );
        {
            let mut missions = state.missions.lock().unwrap();
            missions
                .transition("mission-1", MissionState::Working)
                .unwrap();
            missions.block_for("mission-1", "review-output").unwrap();
        }
        assert!(
            has_assignment_capacity(&state, "G", "007"),
            "a blocked author with its Run closed waits for its reviewers, not for a place"
        );
    }

    #[tokio::test]
    async fn scheduler_leases_briefs_and_files_terminal_mission_outcomes() {
        let scratch = tempfile::Builder::new()
            .prefix("ai6-intake-scheduler-")
            .tempdir()
            .unwrap();
        let dir = scratch.path().to_path_buf();
        let checkout = dir.join("checkout");
        let queued = dir.join("registry").join("new");
        fs::create_dir_all(&checkout).unwrap();
        fs::create_dir_all(&queued).unwrap();
        fs::write(
            dir.join("operations.toml"),
            format!(
                "[operation.G]\npath = {:?}\nmax_concurrent = 1\n",
                checkout.to_string_lossy()
            ),
        )
        .unwrap();
        fs::write(
            dir.join("agents.toml"),
            "[agent.007]\nhandler = \"mock-agent\"\nmax_concurrent = 1\n",
        )
        .unwrap();
        fs::write(
            queued.join("manual--brief-0.json"),
            r#"{"title":"Unassignable brief","id":"brief-0","source":"manual","operation":"G","agent":"missing"}"#,
        )
        .unwrap();
        fs::write(
            queued.join("manual--brief-1.json"),
            r#"{"title":"Inspect the operation","id":"brief-1","source":"manual","operation":"G","agent":"007"}"#,
        )
        .unwrap();
        let state = DaemonState {
            config: Default::default(),
            plugins: Arc::new(test_plugins()),
            roster: Arc::new(Roster::read_dir(&dir).unwrap()),
            intake: Arc::new(FileRegistry::open(dir.join("registry"))),
            missions: Arc::new(Mutex::new(MissionStore::default())),
            runs: Arc::new(Mutex::new(BTreeMap::new())),
            cables: no_op_cables(),
            station_id: "test".to_owned(),
            station: StationConfig::builder().terminal("mock-terminal").build(),
            transports: no_transports(),
            #[cfg(feature = "publisher")]
            publisher: None,
            starting: Arc::new(Mutex::new(BTreeSet::new())),
            max_concurrent_missions: DEFAULT_MAX_CONCURRENT_MISSIONS,
            watchdog: WatchdogConfig::default(),
            retry_after: Arc::new(Mutex::new(BTreeMap::new())),
            startup_recovery: Arc::new(Mutex::new(BTreeSet::new())),
            events: Arc::new(Mutex::new(BTreeMap::new())),
            event_ready: Arc::new(Notify::new()),
            stopping: Arc::new(AtomicBool::new(false)),
            event_pumps: Arc::new(Mutex::new(Vec::new())),
            clock: Clock::system(),
            vetting: Default::default(),
            models: Default::default(),
            checkouts: Default::default(),
            usage_reads: Default::default(),
            failed_routes: Default::default(),
            capacity_seen: Default::default(),
            charges: Default::default(),
            hub: Default::default(),
            ledgers: Default::default(),
            fenced_noted: Default::default(),
            #[cfg(feature = "cables-mcp")]
            secret_runs: Default::default(),
        };

        publish_station_check_in(&state);
        let stations = state.intake.stations(DEFAULT_LEASE).unwrap();
        assert_eq!(stations.len(), 1);
        assert_eq!(stations[0].station(), "test");
        let check_in = stations[0].check_in();
        assert_eq!(
            check_in.common.platform.as_deref(),
            Some(std::env::consts::OS)
        );
        assert_eq!(check_in.common.roles, ["control", "execution"]);
        assert_eq!(check_in.common.labels["station"], "test");
        assert_eq!(check_in.common.capacity, DEFAULT_MAX_CONCURRENT_MISSIONS);
        assert_eq!(check_in.common.running, 0);
        let resources = StationFacts::from_record(
            &stations[0],
            unix_now(),
            state.intake.limits().stations.gone_dark_after.0,
            0,
        )
        .resources
        .expect("the check-in carries the host's resources");
        assert!(
            resources.cpus.is_some_and(|cpus| cpus >= 1.0),
            "{resources:?}"
        );
        assert!(
            resources
                .memory_available_mb
                .zip(resources.memory_total_mb)
                .is_some_and(|(available, total)| available <= total),
            "{resources:?}"
        );
        assert_eq!(check_in.common.operations, ["G"]);
        let mut theaters = check_in.theaters.clone().unwrap();
        // Another test's check-in can sample in between, so only the host's total is compared.
        assert_eq!(
            theaters[0].resources.take().unwrap().memory_total_mb,
            resources.memory_total_mb,
            "the local Theater carries the Station's own sample"
        );
        assert_eq!(
            serde_json::to_value(theaters).unwrap(),
            serde_json::json!([{
                "id": "local", "access": "local", "labels": {},
                "agents": "auto", "egress": "direct",
                "capabilities": {
                    "terminal": true, "run": true, "files": true, "forward": false,
                    "os": std::env::consts::OS, "arch": std::env::consts::ARCH
                }
            }]),
            "a Station always reaches its own host as the local Theater, and says what it can do"
        );
        assert!(
            check_in.operation_policy("G").unwrap().checkout,
            "the check-in carries each Operation's placement policy for previews"
        );
        assert_eq!(
            check_in.common.handlers.as_ref().unwrap().as_slice(),
            [
                "mock-agent",
                "mock-author",
                "mock-cables",
                "mock-charge",
                "mock-charge-asking",
                "mock-charge-claude",
                "mock-charge-codex",
                "mock-charge-compact",
                "mock-charge-desk",
                "mock-charge-steer",
                "mock-decider",
                "mock-denied",
                "mock-drip",
                "mock-limit",
                "mock-lines",
                "mock-pooled",
                "mock-program",
                "mock-quoting",
                "mock-recorder",
                "mock-reviewer",
                "mock-spend",
                "mock-standing",
                "mock-stream",
                "mock-verdict",
                "mock-wake",
                "mock-window",
                "mock-window-compact",
            ]
        );

        schedule_intake_once(&state);
        let mission_id = "manual--brief-1";
        let claimed = dir
            .join("registry")
            .join("claimed")
            .join("manual--brief-1.json");
        assert!(claimed.is_file());
        assert_eq!(
            state
                .intake
                .lease("manual--brief-1")
                .unwrap()
                .unwrap()
                .station(),
            "test"
        );
        let lease = state.intake.lease("manual--brief-1").unwrap().unwrap();
        assert_eq!(lease.meta().operation.as_deref(), Some("G"));
        assert_eq!(lease.meta().agent.as_deref(), Some("007"));

        assert_eq!(
            state
                .missions
                .lock()
                .unwrap()
                .get(mission_id)
                .unwrap()
                .state,
            MissionState::Queued
        );
        assert!(
            !has_assignment_capacity(&state, "G", "007"),
            "a local queued lease must reserve Operation and Agent capacity"
        );
        let failed = dir.join("registry").join("failed");
        assert!(failed.join("manual--brief-0.json").is_file());
        schedule_queued_once(&state).await;
        tokio::time::timeout(Duration::from_secs(60), async {
            loop {
                if state
                    .missions
                    .lock()
                    .unwrap()
                    .get(mission_id)
                    .unwrap()
                    .state
                    == MissionState::Blocked
                {
                    break;
                }
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        })
        .await
        .expect("the leased brief should start its assigned Agent");

        {
            let mut missions = state.missions.lock().unwrap();
            missions
                .transition(mission_id, MissionState::Working)
                .unwrap();
            missions
                .note_denials(
                    mission_id,
                    vec![Denial::named("Write", Some("/w/a.txt".to_owned()), "rules")],
                )
                .unwrap();
            missions.transition(mission_id, MissionState::Done).unwrap();
        }
        schedule_intake_once(&state);
        let done = dir.join("registry").join("done");
        assert!(done.join("manual--brief-1.json").is_file());
        let outcome = MissionOutcome::from_text(
            &fs::read(done.join("manual--brief-1.outcome.json")).unwrap(),
        )
        .unwrap();
        assert_eq!(outcome.state(), "done");
        assert_eq!(outcome.mission_id(), Some(mission_id));
        assert_eq!(outcome.agent(), Some("007"));
        assert_eq!(
            outcome.as_ended().and_then(|ended| ended.denials.clone()),
            Some(vec![Denial::named(
                "Write",
                Some("/w/a.txt".to_owned()),
                "rules"
            )])
        );
        assert!(!claimed.exists());

        state.stopping.store(true, Ordering::Release);
        let event_pumps = std::mem::take(&mut *state.event_pumps.lock().unwrap());
        for event_pump in event_pumps {
            let _ = event_pump.await;
        }
    }

    const QUARANTINE_AGENTS: &str = "[role.case-officer]\npurpose = \"Review changes\"\npolicy = \"Report findings\"\n[agent.007]\nhandler = \"mock-spend\"\npriority = 5\nroles = [\"case-officer\"]\n[agent.008]\nhandler = \"mock-agent\"\nroles = [\"case-officer\"]\n";

    fn case_officer_brief() -> crate::Brief {
        crate::Brief {
            title: "Review".to_owned(),
            body: String::new(),
            id: "brief-q".to_owned(),
            mission_id: None,
            handle: None,
            name: None,
            source: "manual".to_owned(),
            operation: Some("G".to_owned()),
            agent: None,
            role: Some("case-officer".to_owned()),
            tags: Vec::new(),
            stations: Vec::new(),
            web: None,
            priority: 0,
            url: None,
            data: crate::BriefData::default(),
            created: String::new(),
            version: 1,
            provenance: None,
        }
    }

    /// The Agent placement gives a case-officer brief, judged on this Station's check-in.
    fn placed_agent(state: &DaemonState) -> String {
        publish_station_check_in(state);
        place_brief(
            state,
            &case_officer_brief(),
            "G",
            (None, Some("case-officer")),
            &[],
        )
        .expect("a place for the brief")
        .agent
    }

    #[tokio::test]
    async fn three_stalls_quarantine_the_agent_stop_its_other_mission_and_send_new_work_to_the_backup()
     {
        let root = tempfile::tempdir().unwrap();
        let state = test_state(root.path(), "", QUARANTINE_AGENTS);
        start_mission_one(&state).await;
        start_mission_by_id(&state, "mission-2").await;
        assert_eq!(placed_agent(&state), "007");

        for _ in 0..2 {
            medical::report_incident(&state, "mission-1", IncidentKind::Stall);
        }
        assert!(!state.intake.is_quarantined("007", Some("G")).unwrap());
        medical::report_incident(&state, "mission-1", IncidentKind::Loop);

        assert!(state.intake.is_quarantined("007", Some("G")).unwrap());
        let record = &state.intake.quarantines().unwrap()[0];
        assert!(
            record.reason.contains("3 stalls or loops"),
            "{}",
            record.reason
        );
        assert_eq!(record.by, "station:test");
        for id in ["mission-1", "mission-2"] {
            assert_eq!(
                mission_state(&state, id).state,
                MissionState::Quarantined,
                "{id}"
            );
        }
        assert!(
            state.runs.lock().unwrap().is_empty(),
            "the Agent's running Runs are stopped"
        );
        let mut kinds = Vec::new();
        while let Some(event) = pop_event(&state, "mission-2") {
            kinds.push(event.kind);
        }
        assert!(kinds.contains(&"quarantined".to_owned()), "{kinds:?}");
        let actions: Vec<_> = state
            .intake
            .list_audit(10)
            .unwrap()
            .into_iter()
            .map(|entry| entry.action)
            .collect();
        assert!(
            actions.contains(&"agent.quarantine".to_owned()),
            "{actions:?}"
        );

        // New work for the role goes to the backup, and a started Mission is refused.
        assert_eq!(placed_agent(&state), "008");
        let refused = start_mission(
            State(state.clone()),
            axum::extract::Path("mission-1".to_owned()),
            Json(StartMission {
                working_directory: None,
                initial_context: Vec::new(),
                environment: BTreeMap::new(),
            }),
        )
        .await;
        assert!(matches!(
            refused,
            Err(ApiErrorResponse(StatusCode::CONFLICT, _))
        ));

        // Releasing clears the record; the stopped Missions go back to the queue with the
        // backup Agent.
        assert_eq!(record.operation.as_deref(), Some("G"));
        assert!(state.intake.release_quarantine("007", Some("G")).unwrap());
        medical::enforce_quarantines(&state);
        for id in ["mission-1", "mission-2"] {
            let mission = mission_state(&state, id);
            assert_eq!(mission.state, MissionState::Queued, "{id}");
            assert_eq!(mission.agent_id.as_deref(), Some("008"), "{id}");
        }
        assert_eq!(placed_agent(&state), "007");
    }

    #[tokio::test]
    async fn a_lifted_quarantine_trips_again_at_one_incident_unless_the_lift_resets_the_count() {
        let root = tempfile::tempdir().unwrap();
        let (state, clock) = limited_state(root.path(), "", QUARANTINE_AGENTS, 1_000_000);
        start_mission_one(&state).await;
        let tick = || clock.fetch_add(10, Ordering::SeqCst);
        let incident = || {
            tick();
            medical::report_incident(&state, "mission-1", IncidentKind::Stall);
        };
        let quarantined = || state.intake.is_quarantined("007", Some("G")).unwrap();
        for _ in 0..3 {
            incident();
        }
        assert!(quarantined());

        // A lift that does not choose keeps the incidents (the strict default): the next one
        // quarantines again at once.
        tick();
        let at = state.clock.now() as f64;
        assert!(
            state
                .intake
                .lift_quarantine("007", Some("G"), None, at)
                .unwrap()
        );
        assert!(!quarantined());
        incident();
        assert!(quarantined());

        // A lift that resets starts the count again: two incidents are not enough.
        tick();
        let at = state.clock.now() as f64;
        assert!(
            state
                .intake
                .lift_quarantine("007", Some("G"), Some(true), at)
                .unwrap()
        );
        incident();
        incident();
        assert!(!quarantined());
        incident();
        assert!(quarantined());
    }

    #[tokio::test]
    async fn a_quarantine_lifts_by_itself_after_its_window_but_not_under_the_attended_profile() {
        use crate::directorates::m::policies::{PoliciesRecord, PolicyLayers};
        let day = crate::directorates::medical::quarantine::DEFAULT_WINDOW_SECS as i64;
        for (profile, lifts) in [("default", true), ("open", true), ("attended", false)] {
            let root = tempfile::tempdir().unwrap();
            let (state, clock) = limited_state(root.path(), "", QUARANTINE_AGENTS, 1_000_000);
            state.config.use_policy(
                PolicyLayers::fresh()
                    .unwrap()
                    .with_record(PoliciesRecord {
                        using: profile.to_owned(),
                        ..PoliciesRecord::default()
                    })
                    .unwrap()
                    .effective()
                    .unwrap(),
            );
            start_mission_one(&state).await;
            for _ in 0..3 {
                clock.fetch_add(10, Ordering::SeqCst);
                medical::report_incident(&state, "mission-1", IncidentKind::Stall);
            }
            let quarantined = || state.intake.is_quarantined("007", Some("G")).unwrap();
            assert!(quarantined(), "{profile}");

            // Within the window nothing lifts it.
            clock.fetch_add(day - 100, Ordering::SeqCst);
            medical::lift_expired_quarantines(&state);
            assert!(quarantined(), "{profile}: the window has not passed");

            // After it, with no new incident, the Station lifts it, audited as its own.
            clock.fetch_add(200, Ordering::SeqCst);
            medical::lift_expired_quarantines(&state);
            assert_eq!(!quarantined(), lifts, "{profile}");
            let lifted = state
                .intake
                .audit_records()
                .unwrap()
                .into_iter()
                .filter(|entry| entry.action == "agent.quarantine.lift")
                .count();
            assert_eq!(lifted, usize::from(lifts), "{profile}");
        }
    }

    /// A Mission of `case-officer` pinned to 007 and working, as a claimed standing lane is.
    fn working_lane(state: &DaemonState) {
        let mut missions = state.missions.lock().unwrap();
        missions
            .create(
                MissionId::try_new("lane-1").unwrap(),
                Some("G".to_owned()),
                "work".to_owned(),
                Some("007".to_owned()),
                Some("case-officer".to_owned()),
            )
            .unwrap();
        missions
            .transition("lane-1", MissionState::Working)
            .unwrap();
    }

    #[tokio::test]
    async fn a_working_mission_of_a_quarantined_agent_is_rerouted_to_the_next_qualified_agent_and_says_why()
     {
        let root = tempfile::tempdir().unwrap();
        let state = test_state(root.path(), "", QUARANTINE_AGENTS);
        working_lane(&state);
        medical::quarantine_agent(&state, "007", Some("G"), "turned", "operator");
        let lane = mission_state(&state, "lane-1");
        assert_eq!(lane.state, MissionState::Queued);
        assert_eq!(lane.agent_id.as_deref(), Some("008"));
        let told: Vec<_> = state
            .intake
            .timeline_events("G")
            .unwrap()
            .into_iter()
            .filter(|event| event.action == "rerouted")
            .collect();
        assert_eq!(told.len(), 1);
        assert_eq!(
            told[0].detail[TimelineDetailKey::Reason],
            "rerouted: Agent \"007\" quarantined (turned); moved to 008"
        );
    }

    #[tokio::test]
    async fn with_reroute_false_it_stays_quarantined_with_the_reason_on_the_mission() {
        let root = tempfile::tempdir().unwrap();
        let state = test_state(
            root.path(),
            "[operation.G.quarantine]\nreroute = false\n",
            QUARANTINE_AGENTS,
        );
        working_lane(&state);
        medical::quarantine_agent(&state, "007", Some("G"), "turned", "operator");
        let lane = mission_state(&state, "lane-1");
        assert_eq!(lane.state, MissionState::Quarantined);
        assert_eq!(lane.agent_id.as_deref(), Some("007"));
        assert_eq!(
            lane.blocked_reason.as_deref(),
            Some("Agent \"007\" quarantined: turned")
        );
        let held: Vec<_> = super::super::health::degradations(&state)
            .into_iter()
            .filter(|found| found.kind == "quarantine-held")
            .collect();
        assert_eq!(held.len(), 1);
        assert_eq!(held[0].subject, "lane-1");
        // Only an operator lifts it; the Mission goes back to the queue then.
        assert!(state.intake.release_quarantine("007", Some("G")).unwrap());
        medical::enforce_quarantines(&state);
        assert_eq!(mission_state(&state, "lane-1").state, MissionState::Queued);
    }

    #[tokio::test]
    async fn a_standing_brief_pinned_to_a_quarantined_agent_with_a_role_is_placed_on_the_next_agent()
     {
        let root = tempfile::tempdir().unwrap();
        let state = test_state(root.path(), "", QUARANTINE_AGENTS);
        medical::quarantine_agent(&state, "007", Some("G"), "turned", "operator");
        let pinned = |role: Option<&str>| -> crate::Brief {
            serde_json::from_value(serde_json::json!({
                "title": "Night", "id": "night", "operation": "G", "agent": "007", "role": role,
            }))
            .unwrap()
        };
        let (_, agent, role) = resolve_brief_assignment(&state, &pinned(Some("case-officer")))
            .expect("a brief with a role falls back as at mint");
        assert_eq!((agent, role.as_deref()), (None, Some("case-officer")));
        // With no role to choose by it fails, naming the quarantine and its reason.
        assert_eq!(
            resolve_brief_assignment(&state, &pinned(None)).unwrap_err(),
            "Agent \"007\" is quarantined: turned"
        );
    }

    #[tokio::test]
    async fn a_queued_mission_whose_agent_is_quarantined_moves_to_the_backup() {
        let root = tempfile::tempdir().unwrap();
        let state = test_state(root.path(), "", QUARANTINE_AGENTS);
        medical::quarantine_agent(&state, "007", Some("G"), "turned", "operator");
        let mission = mission_state(&state, "mission-1");
        assert_eq!(mission.state, MissionState::Queued);
        assert!(agents::reassign_if_unavailable(&state, &mission));
        assert_eq!(
            mission_state(&state, "mission-1").agent_id.as_deref(),
            Some("008")
        );

        // With no other qualified Agent the Mission waits.
        let alone = tempfile::tempdir().unwrap();
        let state = test_state(alone.path(), "", "[agent.007]\nhandler = \"mock-agent\"\n");
        medical::quarantine_agent(&state, "007", None, "turned", "operator");
        let mission = mission_state(&state, "mission-1");
        assert!(!agents::reassign_if_unavailable(&state, &mission));
        assert_eq!(
            mission_state(&state, "mission-1").agent_id.as_deref(),
            Some("007")
        );
    }
}
