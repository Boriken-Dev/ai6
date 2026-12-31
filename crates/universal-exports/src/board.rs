//! The board: stations, missions and their detail, as a signed-in person reads them.

use super::*;
use ai6::wire::{BoardPollFailure, BoardSourcePoll, SourcePollLiveness};

pub(super) async fn board(
    State(gateway): State<Gateway>,
    headers: HeaderMap,
) -> Result<Json<Vec<BoardRun>>, ApiError> {
    Ok(Json(authorized_board_runs(&gateway, &headers).await?))
}

/// What the settings report says of the gateway itself: the policy in force with what is outside
/// it, and the ceiling of `/v1/mcp` when it differs from the assistant settings (data, not a
/// judgement).
pub(super) fn gateway_settings(gateway: &Gateway) -> ai6_diptel::station::SettingsStatus {
    let ceiling: Vec<ai6_diptel::station::SettingsNotice> = gateway
        .assistant()
        .and_then(|assistant| {
            gateway
                .config
                .unex()
                .mcp_ceiling_differs(assistant.config().tool_calls_per_minute())
        })
        .into_iter()
        .collect();
    gateway.policy.status(ceiling)
}

/// The `kind` of the gateway's degradation for a revocation it cannot read.
pub(super) const REVOCATION: &str = "revocation";

/// A revocation record the gateway's trust cannot read, which stops every use of a sealed secret.
/// Stations are still believed by the revocations read before. It names the record and what ends
/// it, and holds no key.
fn revocation_degradation(name: String) -> ai6::Degradation {
    ai6::Degradation::new(
        REVOCATION,
        name.clone(),
        ai6::directorates::q::sealing::VaultError::RevocationUnread(name).to_string(),
        vec!["every login, key and value sealed in the Registry".to_owned()],
    )
}

pub(super) async fn stations(
    State(gateway): State<Gateway>,
    headers: HeaderMap,
) -> Result<Json<StationBoard>, ApiError> {
    let person = resolve_user(&gateway, bearer(&headers)?).await?;
    let registry = gateway.registry.clone().ok_or_else(ApiError::unavailable)?;
    let authorizer = gateway.authorizer()?;
    let (trust, now) = (gateway.secret_trust.clone(), crate::unix_timestamp()?);
    let (station_records, headquarters, dark, stops, unread) =
        tokio::task::spawn_blocking(move || {
            // A Registry that does not answer leaves what was read before; a record that reads again
            // ends what is said of it.
            let _ = trust.refresh_revocations(registry.as_ref(), now);
            let stations = registry
                .stations(Duration::MAX)
                .map_err(|_| ApiError::internal())?;
            let headquarters = registry.headquarters().map_err(|_| ApiError::internal())?;
            let dark = registry.limits().stations.gone_dark_after.0;
            let stops = registry.station_stops().map_err(|_| ApiError::internal())?;
            Ok::<_, ApiError>((
                stations,
                headquarters,
                dark,
                stops,
                trust.unread_revocation(),
            ))
        })
        .await
        .map_err(|_| ApiError::internal())??;
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_err(|_| ApiError::internal())?
        .as_secs_f64();
    let tree = OperationTree::from_check_ins(&station_records);
    let mut degraded = gateway.degraded.as_ref().clone();
    degraded.extend(unread.map(revocation_degradation));
    let gateway_settings = gateway_settings(&gateway);
    let visible = tokio::task::spawn_blocking(move || {
        let mut stations = Vec::new();
        // The gateway is read as a Station is: by a rule that reads Stations at `*`, which holds
        // when no Station has checked in.
        let mut reads_any_station = authorizer
            .authorize(AuthorizationRequest {
                person: person.clone(),
                action: "station.read".to_owned(),
                resource: "station:gateway".to_owned(),
                ancestors: Vec::new(),
            })
            .map_err(|_| ApiError::internal())?
            .allowed;
        let mut readable = BTreeSet::new();
        let reads = |operation: &str| {
            Ok::<_, ApiError>(
                authorizer
                    .authorize(operation_request(
                        person.clone(),
                        "mission.read",
                        operation,
                        &tree,
                    ))
                    .map_err(|_| ApiError::internal())?
                    .allowed,
            )
        };
        for station in station_records {
            let reads_station = authorizer
                .authorize(AuthorizationRequest {
                    person: person.clone(),
                    action: "station.read".to_owned(),
                    resource: format!("station:{}", station.station()),
                    ancestors: Vec::new(),
                })
                .map_err(|_| ApiError::internal())?
                .allowed;
            let mut operations = Vec::new();
            for operation_id in &station.check_in().common.operations {
                let Ok(operation_id) = OperationId::new(operation_id.clone()) else {
                    continue;
                };
                if reads(operation_id.as_str())? {
                    operations.push(operation_id.to_string());
                }
            }
            // A control Station holds no checkout, so an Operation alone would never show it.
            if operations.is_empty() && !reads_station {
                continue;
            }
            operations.sort();
            operations.dedup();
            reads_any_station |= reads_station;
            let polls = shown_polls(
                station
                    .check_in()
                    .source_polls
                    .as_deref()
                    .unwrap_or_default(),
                reads_station,
                reads,
            )?;
            let mut board = board_station(station, &operations, now, headquarters.as_ref(), dark);
            board.source_polls = polls;
            // Wherever the Station is shown, so is why nobody is woken for its silence.
            board.stopped = stops
                .iter()
                .find(|stop| stop.station == board.station_id)
                .cloned()
                .map(Into::into);
            // The report covers every Operation on the Station: it is the Station's to read.
            if !reads_station {
                board.head_of_station = None;
                board.degraded.clear();
                board.settings = None;
                for theater in &mut board.theaters {
                    theater.findings.clear();
                }
            }
            stations.push(board);
        }
        stations.sort_by(|left: &BoardStation, right| left.station_id.cmp(&right.station_id));
        // The tree's Operations the person may read, each under its nearest readable ancestor.
        let named: BTreeSet<String> = stations
            .iter()
            .flat_map(|station| station.operations.iter().cloned())
            .chain(tree.operations().map(str::to_owned))
            .collect();
        for operation in named {
            if reads(&operation)? {
                readable.insert(operation);
            }
        }
        let operations = readable
            .iter()
            .map(|operation| BoardOperation {
                operation_id: operation.clone(),
                name: tree.name(operation),
                parent: tree.visible_parent(operation, |id| readable.contains(id)),
            })
            .collect();
        let headquarters_station = headquarters
            .filter(|lease| {
                lease.expires() > now
                    && stations
                        .iter()
                        .any(|station| station.station_id == lease.station())
            })
            .map(|lease| lease.station().to_owned());
        let gateway_degraded = if reads_any_station {
            degraded
        } else {
            Vec::new()
        };
        Ok::<_, ApiError>(StationBoard {
            stations,
            headquarters_station,
            gateway_degraded,
            gateway_settings: reads_any_station.then_some(gateway_settings),
            operations,
        })
    })
    .await
    .map_err(|_| ApiError::internal())??;
    Ok(Json(visible))
}

fn board_station(
    record: ai6::StationRecord,
    operations: &[String],
    now: f64,
    headquarters: Option<&ai6::HeadquartersLease>,
    gone_dark_after: Duration,
) -> BoardStation {
    let station_id = record.station().to_owned();
    let seen = record.seen();
    let check_in = record.into_check_in();
    let common = check_in.common;
    // The findings of an Operation are for those who may read it.
    let settings = common.settings.map(|mut settings| {
        settings.findings.retain(|finding| {
            finding
                .section
                .strip_prefix("operation:")
                .is_none_or(|operation| operations.iter().any(|read| read == operation))
        });
        settings
    });
    BoardStation {
        healthy: now - seen <= gone_dark_after.as_secs_f64(),
        headquarters: headquarters
            .is_some_and(|lease| lease.station() == station_id && lease.expires() > now),
        station_id,
        seen,
        roles: common.roles,
        handlers: common.handlers.unwrap_or_default(),
        running: common.running,
        capacity: common.capacity,
        operations: operations.to_vec(),
        theaters: station_theaters(check_in.theaters, settings.as_ref()),
        resources: check_in.resources,
        config: check_in.config,
        settings,
        head_of_station: check_in.head_of_station,
        degraded: check_in.degraded,
        repository_notes: common
            .repository_notes
            .into_iter()
            .filter(|(operation, _)| operations.contains(operation))
            .collect(),
        queue: check_in
            .queue
            .into_iter()
            .filter(|entry| operations.contains(&entry.operation_id))
            .collect(),
        source_polls: Vec::new(),
        stopped: None,
    }
}

/// The polls of the Sources of each Operation that `reads` allows. A tracker's own words of a
/// failure can name an address, so they are for a person who reads the Station (`whole`).
fn shown_polls(
    polls: &[SourcePollLiveness],
    whole: bool,
    reads: impl Fn(&str) -> Result<bool, ApiError>,
) -> Result<Vec<BoardSourcePoll>, ApiError> {
    let mut shown = Vec::new();
    for poll in polls {
        let Some((operation, source)) = poll.source.split_once('/') else {
            continue;
        };
        if !reads(operation)? {
            continue;
        }
        shown.push(BoardSourcePoll {
            operation_id: operation.to_owned(),
            source: source.to_owned(),
            state: poll.state.name().to_owned(),
            every: poll.every,
            last_started: poll.last_started,
            last_completed: poll.last_completed,
            last_ok: poll.last_ok,
            deferred_until: poll.deferred_until,
            cursor_updated: poll.cursor_updated,
            failed: poll.failed.as_ref().map(|failed| BoardPollFailure {
                step: failed.step.name().to_owned(),
                error: whole.then(|| failed.error.clone()),
            }),
        });
    }
    Ok(shown)
}

/// The Theaters a Station published; one without the key reaches only its own host.
fn station_theaters(
    published: Option<Vec<ai6::TheaterSummary>>,
    settings: Option<&ai6::wire::SettingsStatus>,
) -> Vec<BoardTheater> {
    published
        .unwrap_or_else(|| vec![ai6::TheaterSummary::local()])
        .into_iter()
        .map(|theater| BoardTheater {
            findings: settings
                .into_iter()
                .flat_map(|settings| settings.findings.iter())
                .filter(|finding| {
                    finding
                        .section
                        .strip_prefix("theater:")
                        .is_some_and(|found| found == theater.id)
                })
                .cloned()
                .collect(),
            id: theater.id,
            access: ai6_diptel::word_of(&theater.access),
            host: theater.host,
            provider: theater.provider,
            labels: theater.labels,
            capabilities: theater.capabilities,
            agents: ai6_diptel::word_of(&theater.agents),
            egress: ai6_diptel::word_of(&theater.egress),
            harnesses: theater.harnesses,
            workdir: theater.workdir,
            unavailable: theater.unavailable,
            notices: theater.notices,
            requires: theater.requires,
            report: theater.report,
            made_for: theater.made_for,
            resources: theater.resources,
            runs: theater.runs,
        })
        .collect()
}

/// `GET /v1/missions` filters: one Operation, or with `subtree` that Operation and every
/// Operation under it.
#[derive(Debug, Default, Deserialize)]
pub(super) struct MissionsQuery {
    pub(super) operation: Option<String>,
    #[serde(default)]
    pub(super) subtree: bool,
    /// What one compartment covers, of what the person may read.
    pub(super) compartment: Option<String>,
    /// One Mission: its UID or any handle it had.
    pub(super) mission: Option<String>,
    /// Only Missions the caller asked for: typed, or confirmed from a proposal.
    #[serde(default)]
    pub(super) mine: bool,
    /// Only Missions queued through Moneypenny or through an assistant outside AI6.
    pub(super) via: Option<queued::Via>,
}

pub(super) async fn missions(
    State(gateway): State<Gateway>,
    headers: HeaderMap,
    Query(query): Query<MissionsQuery>,
) -> Result<Json<Vec<BoardMission>>, ApiError> {
    let person = resolve_user(&gateway, bearer(&headers)?).await?;
    let (missions, _) = listed_missions(&gateway, &headers, query).await?;
    let mut missions = gateway.enrich_missions(missions).await;
    queued::redact_missions(&mut missions, &person.id);
    Ok(Json(missions))
}

/// The Missions `query` names that the caller may read, as the board lists them (not yet
/// enriched), with how each came in when the query asked for `mine` or `via`.
pub(super) async fn listed_missions(
    gateway: &Gateway,
    headers: &HeaderMap,
    query: MissionsQuery,
) -> Result<(Vec<BoardMission>, HashMap<String, queued::Entry>), ApiError> {
    let (mine, via) = (query.mine, query.via);
    let mut runs = authorized_board_runs(gateway, headers).await?;
    // Missions no Run has been recorded for are listed beside the others, unless a
    // compartment narrows the list: it covers Missions by what they are, which these are not yet.
    let mut unstarted = if query.compartment.is_some() {
        Vec::new()
    } else {
        let person = resolve_user(gateway, bearer(headers)?).await?;
        unstarted::unstarted_missions(gateway, person).await?
    };
    if let Some(mission) = &query.mission {
        let uid = mission_key(gateway, mission).await?;
        runs.retain(|run| run.mission_id == uid);
        unstarted.retain(|pending| pending.mission_id == uid);
        // A Mission that a Station claimed and has not started, or whose brief ended before
        // any Run, is on neither list: its filed brief says where it stands.
        if runs.is_empty() && unstarted.is_empty() && query.compartment.is_none() {
            let person = resolve_user(gateway, bearer(headers)?).await?;
            unstarted.extend(unstarted::named_filed_mission(gateway, person, mission).await?);
        }
    }
    if let Some(operation) = &query.operation {
        let tree = if query.subtree {
            operation_tree(gateway).await?
        } else {
            OperationTree::default()
        };
        runs.retain(|run| tree.in_subtree(&run.operation_id, operation));
        unstarted.retain(|pending| tree.in_subtree(&pending.operation_id, operation));
    }
    if let Some(compartment) = query.compartment {
        let person = resolve_user(gateway, bearer(headers)?).await?;
        let access = gateway.probing_authorizer()?;
        runs = tokio::task::spawn_blocking(move || {
            let compiled = access.compiled();
            let readable = access
                .authorize(AuthorizationRequest {
                    person: person.clone(),
                    action: "compartment.read".to_owned(),
                    resource: format!("compartment:{compartment}"),
                    ancestors: Vec::new(),
                })
                .is_ok_and(|decision| decision.allowed);
            let holds =
                compiled.is_some_and(|compiled| compiled.person_holds(&compartment, &person));
            match compiled.filter(|_| readable || holds) {
                Some(compiled) => runs
                    .into_iter()
                    .filter(|run| {
                        compartments::in_compartment(
                            compiled,
                            &compartment,
                            &run.operation_id,
                            &run.mission_id,
                        )
                    })
                    .collect(),
                None => Vec::new(),
            }
        })
        .await
        .map_err(|_| ApiError::internal())?;
    }
    let mut missions = group_missions(runs);
    let started: BTreeSet<_> = missions
        .iter()
        .map(|mission| (mission.operation_id.clone(), mission.mission_id.clone()))
        .collect();
    missions.extend(unstarted.into_iter().filter(|pending| {
        !started.contains(&(pending.operation_id.clone(), pending.mission_id.clone()))
    }));
    if mine || via.is_some() {
        let person = resolve_user(gateway, bearer(headers)?).await?;
        return queued::narrow(gateway, &person, missions, mine, via).await;
    }
    Ok((missions, HashMap::new()))
}

pub(super) async fn mission_detail(
    State(gateway): State<Gateway>,
    headers: HeaderMap,
    Path((operation_id, mission_id)): Path<(String, String)>,
) -> Result<Json<BoardMission>, ApiError> {
    let operation_id = OperationId::new(operation_id).map_err(|_| ApiError::not_found())?;
    let named = named_mission(&gateway, &mission_id).await?;
    let mission_id = MissionId::new(named.mission_id).map_err(|_| ApiError::not_found())?;
    let visible = authorized_board_runs(&gateway, &headers).await?;
    let runs = visible
        .into_iter()
        .filter(|run| {
            run.operation_id == operation_id.as_str() && run.mission_id == mission_id.as_str()
        })
        .collect::<Vec<_>>();
    let mut mission = match group_missions(runs).into_iter().next() {
        Some(mission) => mission,
        // A Mission nobody has started has no Run to find it by.
        None => {
            let person = resolve_user(&gateway, bearer(&headers)?).await?;
            let queued = unstarted::unstarted_missions(&gateway, person.clone())
                .await?
                .into_iter()
                .find(|pending| {
                    pending.operation_id == operation_id.as_str()
                        && pending.mission_id == mission_id.as_str()
                });
            match queued {
                Some(queued) => queued,
                // A historical Mission can be past the board's window or have no Run record.
                None => unstarted::filed_mission(
                    &gateway,
                    person,
                    operation_id.as_str(),
                    mission_id.as_str(),
                )
                .await?
                .ok_or_else(ApiError::not_found)?,
            }
        }
    };
    mission.handle = named.handle;
    mission.brief = gateway
        .inner
        .lock()
        .await
        .missions
        .get(&(operation_id, mission_id))
        .cloned();
    if let Some(registry) = gateway.registry.clone() {
        let (operation, mission_id) = (mission.operation_id.clone(), mission.mission_id.clone());
        let now = unix_timestamp()?;
        let roster = gateway.roster.clone();
        let (usage, wait, mut attempts) = tokio::task::spawn_blocking(move || {
            let records: Vec<_> = registry
                .mission_runs(&mission_id)?
                .into_iter()
                .filter(|record| {
                    record
                        .operation
                        .as_deref()
                        .is_none_or(|scope| scope == operation)
                })
                .collect();
            let roster = roster.as_deref().and_then(crate::roster::roster_of);
            let wait = ai6::RunWaits::new(registry.as_ref(), now)
                .roster(roster.as_ref())
                .of(&records);
            let mut attempts = runs_by_mission(records);
            for attempt in attempts.get_mut(&mission_id).into_iter().flatten() {
                attempt.final_report = registry
                    .final_report(&attempt.run_id)?
                    .map(|report| report.text);
            }
            Ok::<_, std::io::Error>((
                registry.mission_usage(Some(&operation), &mission_id)?,
                wait,
                attempts,
            ))
        })
        .await
        .map_err(|_| ApiError::internal())?
        .map_err(|_| ApiError::internal())?;
        mission.usage = usage;
        mission.wait = wait;
        let (registry, operation, uid) = (
            gateway.registry.clone(),
            mission.operation_id.clone(),
            mission.mission_id.clone(),
        );
        mission.disposition = tokio::task::spawn_blocking(move || {
            registry.and_then(|registry| disposition_of(registry.as_ref(), &operation, &uid))
        })
        .await
        .map_err(|_| ApiError::internal())?;
        mission.history = attempts.remove(&mission.mission_id).unwrap_or_default();
        mission.conversation_tokens = conversation_tokens(&mission.history, mission.usage.as_ref());
        let (registry, roster, operation, uid) = (
            gateway.registry.clone(),
            gateway.roster.clone(),
            mission.operation_id.clone(),
            mission.mission_id.clone(),
        );
        mission.next_exposure = tokio::task::spawn_blocking(move || {
            next_exposure_of(registry?.as_ref(), roster?.as_ref(), &operation, &uid)
        })
        .await
        .map_err(|_| ApiError::internal())?;
        let (registry, uid) = (gateway.registry.clone(), mission.mission_id.clone());
        mission.revision = tokio::task::spawn_blocking(move || {
            registry.and_then(|registry| registry.mission_revision(&uid).ok().flatten())
        })
        .await
        .map_err(|_| ApiError::internal())?;
    }
    let caller = resolve_user(&gateway, bearer(&headers)?).await?;
    if let Some(provenance) = mission
        .brief
        .as_mut()
        .and_then(|brief| brief.provenance.as_mut())
    {
        queued::redact_reference(provenance, &caller.id);
    }
    Ok(Json(mission))
}

/// The exposure the next Run of the standing Mission `mission` will start under, read from the
/// roster now; `None` for a Mission that is not standing, one filed for another Operation, or a
/// roster that does not hold the Operation.
fn next_exposure_of(
    registry: &dyn RegistryBackend,
    roster: &dyn ConfigProvider,
    operation: &str,
    mission: &str,
) -> Option<ai6::wire::NextExposure> {
    let filed = registry.filed_brief(mission).ok().flatten()?;
    let standing = filed
        .brief
        .data
        .sleeper
        .as_ref()
        .is_some_and(|origin| origin.standing);
    if !standing || filed.brief.operation.as_deref() != Some(operation) {
        return None;
    }
    let snapshot = roster.load("").ok()?;
    ai6::wire::NextExposure::of(
        &snapshot.roster,
        operation,
        Some(snapshot.revision.get().to_string()),
    )
}

/// How the brief filed under `mission` stands, for a Mission of `operation`; `None` when the
/// Registry holds none, or holds it for another Operation. The owner is the Station holding its
/// claim, else the one that filed its end.
pub(super) fn disposition_of(
    registry: &dyn RegistryBackend,
    operation: &str,
    mission: &str,
) -> Option<BoardDisposition> {
    let filed = registry.filed_brief(mission).ok().flatten()?;
    if filed.brief.operation.as_deref() != Some(operation) {
        return None;
    }
    let ended = filed
        .outcome
        .as_ref()
        .and_then(ai6::MissionOutcome::as_ended);
    let owner = registry
        .lease(mission)
        .ok()
        .flatten()
        .map(|lease| lease.station().to_owned())
        .or_else(|| ended.and_then(|ended| ended.station.clone()));
    Some(BoardDisposition {
        state: filed.state.to_string(),
        outcome: filed
            .outcome
            .as_ref()
            .map(|outcome| outcome.state().to_owned()),
        verdict: ended
            .and_then(|ended| ended.verdict.as_ref())
            .map(|found| found.verdict),
        owner,
    })
}

/// What the conversation of the latest run's provider session holds: the tokens each run of the
/// session added, summed back along the runs that resumed it. None before a Run has a provider ID.
pub(super) fn conversation_tokens(
    history: &[MissionRun],
    usage: Option<&MissionUsage>,
) -> Option<u64> {
    let mut current = history.iter().max_by_key(|run| run.number)?;
    current.provider_id.as_ref()?;
    let mut total = 0_u64;
    let mut seen = std::collections::BTreeSet::new();
    while seen.insert(current.run_id.as_str()) {
        total = total.saturating_add(
            usage
                .and_then(|usage| usage.runs.get(&current.run_id))
                .map_or(0, ai6::UsageTotals::tokens),
        );
        let Some(previous) = current
            .predecessor
            .as_deref()
            .and_then(|id| history.iter().find(|run| run.run_id == id))
            .filter(|previous| previous.provider_id == current.provider_id)
        else {
            break;
        };
        current = previous;
    }
    Some(total)
}

/// Whether a title and instructions are written, and within `[text]`.
pub(super) fn mission_text_fits(title: &str, prompt: &str, limits: &ai6::TextLimits) -> bool {
    !title.trim().is_empty()
        && limits.mission_title_chars.allows(title.chars().count())
        && !prompt.trim().is_empty()
        && limits.mission_prompt_bytes.allows(prompt.len())
}

/// How many audit records a request gets: what it asks for, within `[timeline]`.
pub(super) fn audit_page(asked: Option<usize>, pages: &ai6::UnexTimelineLimits) -> Option<usize> {
    let limit = asked.unwrap_or(usize::try_from(pages.audit_page).unwrap_or(usize::MAX));
    (limit != 0 && pages.max_audit_page.allows(limit)).then_some(limit)
}

pub(super) async fn authorized_board_runs(
    gateway: &Gateway,
    headers: &HeaderMap,
) -> Result<Vec<BoardRun>, ApiError> {
    let person = resolve_user(gateway, bearer(headers)?).await?;
    let authorizer = gateway.authorizer()?;
    let runs = gateway.board_runs().await;
    let tree = operation_tree(gateway).await?;
    let visible = tokio::task::spawn_blocking(move || {
        let mut visible = Vec::new();
        // One decision per Operation, not per Run.
        let mut readable = HashMap::<String, bool>::new();
        for run in runs {
            let allowed = match readable.get(&run.operation_id) {
                Some(allowed) => *allowed,
                None => {
                    let decision = authorizer
                        .authorize(operation_request(
                            person.clone(),
                            "mission.read",
                            &run.operation_id,
                            &tree,
                        ))
                        .map_err(|_| ())?;
                    readable.insert(run.operation_id.clone(), decision.allowed);
                    decision.allowed
                }
            };
            // A compartment may cover this Mission alone, not its Operation.
            if allowed
                || authorizer.allows_mission(
                    &person,
                    ai6::CompartmentAction::MissionRead,
                    &run.mission_id,
                    &run.operation_id,
                )
            {
                visible.push(run);
            }
        }
        Ok::<_, ()>(visible)
    })
    .await
    .map_err(|_| ApiError::internal())?
    .map_err(|_| ApiError::internal())?;
    Ok(visible)
}

/// When a Run record last changed in a way the board shows, as Unix seconds: its close, or
/// else its opening; zero when it recorded neither.
pub(super) fn record_updated_at(record: &ai6::RunRecord) -> f64 {
    record.closed_at.or(record.opened_at).unwrap_or(0.0)
}

pub(super) fn board_run_from_record(
    record: &ai6::RunRecord,
    operation_id: String,
    agent: Option<String>,
) -> BoardRun {
    BoardRun {
        operation_id,
        mission_id: record.mission_id.clone(),
        run_id: record
            .provider_id
            .clone()
            .unwrap_or_else(|| record.id.clone()),
        state: record
            .result
            .as_ref()
            .map(|result| result.state.to_string()),
        reason: record
            .result
            .as_ref()
            .and_then(|result| result.reason.clone()),
        sequence: 0,
        updated_at: Some(record_updated_at(record)).filter(|at| *at > 0.0),
        exposure: record
            .exposure
            .iter()
            .map(|exposure| exposure.source.clone())
            .collect(),
        station_id: Some(record.station.clone()),
        number: Some(record.number),
        agent: agent.or_else(|| {
            record
                .launch
                .as_ref()
                .and_then(|launch| launch.agent.clone())
        }),
        attention: attention::run_attention(
            record
                .result
                .as_ref()
                .map(|result| result.state.to_string())
                .as_deref(),
            record
                .result
                .as_ref()
                .and_then(|result| result.reason.as_deref()),
        ),
    }
}

/// Looks up a single historical Run even when it has aged out of the board or was superseded.
pub(super) async fn filed_run(
    State(gateway): State<Gateway>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> Result<Json<BoardRun>, ApiError> {
    let person = resolve_user(&gateway, bearer(&headers)?).await?;
    RunId::new(id.clone()).map_err(|_| ApiError::not_found())?;
    let registry = gateway.registry.clone().ok_or_else(ApiError::not_found)?;
    let authorizer = gateway.authorizer()?;
    let tree = operation_tree(&gateway).await?;
    let run = tokio::task::spawn_blocking(move || -> std::io::Result<_> {
        let record = match registry.run(&id)? {
            Some(record) => record,
            None => {
                let mut matches = registry
                    .find_runs(&ai6::RunQuery::new().provider(id.as_str()))?
                    .into_iter();
                let Some(record) = matches.next().filter(|_| matches.next().is_none()) else {
                    return Ok(None);
                };
                record
            }
        };
        let filed = registry.filed_brief(&record.mission_id)?;
        let brief = filed.as_ref().map(|filed| &filed.brief);
        let Some(operation) = record
            .operation
            .as_deref()
            .or_else(|| brief.and_then(|brief| brief.operation.as_deref()))
        else {
            return Ok(None);
        };
        let allowed = authorizer
            .authorize(operation_request(
                person.clone(),
                "mission.read",
                operation,
                &tree,
            ))
            .is_ok_and(|decision| decision.allowed)
            || authorizer.allows_mission(
                &person,
                ai6::CompartmentAction::MissionRead,
                &record.mission_id,
                operation,
            );
        let agent = brief
            .filter(|brief| brief.operation.as_deref() == Some(operation))
            .and_then(|brief| brief.agent.clone());
        Ok(allowed.then(|| board_run_from_record(&record, operation.to_owned(), agent)))
    })
    .await
    .map_err(|_| ApiError::internal())?
    .map_err(|_| ApiError::internal())?;
    run.map(Json).ok_or_else(ApiError::not_found)
}

pub(super) fn group_missions(runs: Vec<BoardRun>) -> Vec<BoardMission> {
    let mut missions = BTreeMap::<(String, String), Vec<BoardRun>>::new();
    for run in runs {
        missions
            .entry((run.operation_id.clone(), run.mission_id.clone()))
            .or_default()
            .push(run);
    }
    missions
        .into_iter()
        .map(|((operation_id, mission_id), runs)| BoardMission {
            operation_id,
            handle: mission_id.clone(),
            mission_id,
            runs,
            brief: None,
            usage: None,
            history: Vec::new(),
            conversation_tokens: None,
            pending: None,
            revision: None,
            disposition: None,
            next_exposure: None,
            wait: None,
        })
        .collect()
}

/// The Mission a route names by `id`: its UID, the key of a brief dropped by hand, or any
/// handle it was ever given, compared without case, with the handle it goes by now. An ID the
/// Registry does not know, a Mission started on a Station rather than from the queue, is taken
/// as it is.
pub(crate) async fn named_mission(gateway: &Gateway, id: &str) -> Result<MissionHandle, ApiError> {
    let Some(registry) = gateway.registry.clone() else {
        return Ok(MissionHandle::new(id, id));
    };
    let wanted = id.to_owned();
    let found = tokio::task::spawn_blocking(move || registry.resolve_mission(&wanted))
        .await
        .map_err(|_| ApiError::internal())?
        .map_err(|_| ApiError::internal())?;
    Ok(found.unwrap_or_else(|| MissionHandle::new(id, id)))
}

/// The UID of the Mission a route names by `id`, as [`named_mission`] finds it.
pub(crate) async fn mission_key(gateway: &Gateway, id: &str) -> Result<String, ApiError> {
    Ok(named_mission(gateway, id).await?.mission_id)
}

/// Backfills the historical Mission Reports of one Operation for its configuration managers.
pub(super) async fn backfill_missions(
    State(gateway): State<Gateway>,
    headers: HeaderMap,
    Path(operation): Path<String>,
) -> Result<Json<ai6::directorates::registry::backfill::BackfillSummary>, ApiError> {
    let person = resolve_user(&gateway, bearer(&headers)?).await?;
    let operation = OperationId::new(operation).map_err(|_| ApiError::bad_request())?;
    authorize_operation_action(&gateway, person.clone(), &operation, "mission.control").await?;
    let registry = gateway.registry.clone().ok_or_else(ApiError::unavailable)?;
    let at = unix_timestamp()?;
    tokio::task::spawn_blocking(move || {
        ai6::directorates::registry::backfill::backfill(
            registry.as_ref(),
            operation.as_str(),
            &actor_of(&person),
            at,
        )
    })
    .await
    .map_err(|_| ApiError::internal())?
    .map(Json)
    .map_err(|_| ApiError::internal())
}

pub(super) async fn health() -> StatusCode {
    StatusCode::NO_CONTENT
}

/// `GET /ready`, unauthenticated: 204 when the Registry takes this build's writes, 503 with a
/// short reason when it does not (a newer build changed it, or it does not answer). The reason
/// names no address, table or version; the log keeps the detail. `/health` stays liveness.
pub(super) async fn ready(State(gateway): State<Gateway>) -> axum::response::Response {
    use axum::response::IntoResponse as _;
    let Some(registry) = gateway.registry.clone() else {
        return StatusCode::NO_CONTENT.into_response();
    };
    let within = gateway.config.unex().gateway.ready_answer_life.0;
    let answer = tokio::task::spawn_blocking(move || registry.ready(within)).await;
    match answer {
        Ok(Ok(())) => StatusCode::NO_CONTENT.into_response(),
        Ok(Err(not_ready)) => {
            tracing::warn!("the gateway is not ready: {}", not_ready.detail);
            (StatusCode::SERVICE_UNAVAILABLE, not_ready.kind.reason()).into_response()
        }
        Err(error) => {
            tracing::warn!("the readiness check did not finish: {error}");
            (
                StatusCode::SERVICE_UNAVAILABLE,
                ai6::NotReadyKind::Unanswered.reason(),
            )
                .into_response()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::*;
    use ai6::RoleAuthorizer;

    use super::super::test_support::*;

    #[tokio::test]
    async fn board_missions_group_provider_ids_by_station_and_mission() {
        let gateway = gateway();
        let (station, mission, _) = register(&gateway).await;
        gateway
            .register_run(
                "m-token-that-is-long-enough-for-testing",
                station,
                mission,
                RunId::new("provider-id-b").unwrap(),
            )
            .await
            .unwrap();

        let missions = gateway.board_missions().await;

        assert_eq!(missions.len(), 1);
        assert_eq!(missions[0].operation_id, "station-a");
        assert_eq!(missions[0].mission_id, "mission-a");
        assert_eq!(missions[0].runs.len(), 2);
    }

    #[test]
    fn what_a_gateway_accepts_of_a_mission_and_an_audit_page_are_settings() {
        let text = ai6::TextLimits::default();
        assert!(mission_text_fits(
            &"t".repeat(512),
            &"p".repeat(65_536),
            &text
        ));
        assert!(!mission_text_fits(&"t".repeat(513), "p", &text));
        assert!(!mission_text_fits("t", &"p".repeat(65_537), &text));
        assert!(!mission_text_fits(" ", "p", &text));
        let mut wider = text.clone();
        wider.mission_title_chars = ai6::Limit::UNBOUNDED;
        wider.mission_prompt_bytes = ai6::Limit::at(1);
        assert!(mission_text_fits(&"t".repeat(5_000), "p", &wider));
        assert!(!mission_text_fits("t", "pp", &wider));

        let mut pages = ai6::UnexTimelineLimits::default();
        assert_eq!(audit_page(None, &pages), Some(100));
        assert_eq!(audit_page(Some(500), &pages), Some(500));
        assert_eq!(audit_page(Some(501), &pages), None);
        assert_eq!(audit_page(Some(0), &pages), None);
        pages.audit_page = 7;
        pages.max_audit_page = ai6::Limit::UNBOUNDED;
        assert_eq!(audit_page(None, &pages), Some(7));
        assert_eq!(audit_page(Some(9_000), &pages), Some(9_000));
    }

    #[tokio::test]
    async fn a_gateway_whose_registry_moved_past_it_is_not_ready() {
        let directory = crate::controls::tests::CaseDir::new();
        not_ready_once_moved_past(format!(
            "sqlite:{}",
            directory.path().join("registry.db").display()
        ))
        .await;
        match crate::ha_tests::OwnSchema::new() {
            Some(schema) => not_ready_once_moved_past(schema.location()).await,
            None => eprintln!("skipped the PostgreSQL case: AI6_TEST_POSTGRES_URL is not set"),
        }
    }

    async fn not_ready_once_moved_past(location: String) {
        let registry = Arc::new(ai6::SqlRegistry::open(&location).unwrap());
        let mut limits = ai6::UnexLimits::default();
        // Every probe asks, so the test sees the change at once.
        limits.gateway.ready_answer_life = ai6::Seconds::new(0);
        let config = GatewayConfig::new(
            "https://localhost",
            "m-token-that-is-long-enough-for-testing",
            test_limits(),
            Duration::from_secs(30),
            Duration::from_secs(30),
        )
        .unwrap()
        .unex_limits(limits);
        let gone = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let people = Arc::new(Leaving { gone });
        let gateway = Gateway::with_registry(config, registry).access_providers(
            AccessProviders::new(people.clone(), people, Arc::new(RoleAuthorizer::default())),
        );
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        let server = tokio::spawn(async move {
            let _ = axum::serve(
                listener,
                gateway
                    .router()
                    .into_make_service_with_connect_info::<SocketAddr>(),
            )
            .await;
        });
        let client = reqwest::Client::new();
        let status = |path: &'static str| {
            let (client, base) = (client.clone(), base.clone());
            async move { client.get(format!("{base}{path}")).send().await.unwrap() }
        };
        let login = || {
            client
                .post(format!("{base}/v1/auth/login"))
                .json(&serde_json::json!({"name": "alice", "secret": "right"}))
                .send()
        };
        assert_eq!(status("/ready").await.status(), StatusCode::NO_CONTENT);
        assert!(login().await.unwrap().status().is_success());
        // A newer build moves the schema on while this gateway keeps running.
        let newer = coqui_db::Database::builder(coqui_db::Location::parse(&location).unwrap())
            .open()
            .unwrap();
        newer
            .write(|tx| tx.execute("INSERT INTO ai6_schema (version) VALUES (99)", &[]))
            .unwrap();
        let ready = status("/ready").await;
        assert_eq!(ready.status(), StatusCode::SERVICE_UNAVAILABLE);
        let reason = ready.text().await.unwrap();
        assert_eq!(reason, "the Registry was changed by a newer build");
        assert!(
            !reason.contains("99") && !reason.contains("ai6_"),
            "{reason}"
        );
        assert_eq!(status("/health").await.status(), StatusCode::NO_CONTENT);
        assert!(!login().await.unwrap().status().is_success());
        server.abort();
    }
}
