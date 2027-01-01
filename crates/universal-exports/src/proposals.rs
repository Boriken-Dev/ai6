//! Placement previews and Mission proposals a person approves or rejects.

use super::*;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct PlacementPreviewQuery {
    agent: Option<String>,
    role: Option<String>,
    /// Comma-separated Station IDs the Mission would narrow placement to.
    stations: Option<String>,
    /// Comma-separated tags the Agent must carry.
    tags: Option<String>,
}

/// Where a Mission for the Operation would run, and why each other place would not.
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct PlacementPreview {
    /// The Operation previewed.
    pub operation_id: String,
    /// The Station whose copy of the Operation's policy was used: the Headquarters Station
    /// when it publishes one, otherwise the first Station that does.
    pub policy_station: String,
    /// Eligible (Station, Theater, Agent) choices, best first.
    pub choices: Vec<ai6::PlacementChoice>,
    /// Everything ruled out, each with its reason.
    pub rejections: Vec<ai6::PlacementRejection>,
}

fn comma_list(value: Option<String>) -> Vec<String> {
    value
        .iter()
        .flat_map(|list| list.split(','))
        .map(str::trim)
        .filter(|item| !item.is_empty())
        .map(str::to_owned)
        .collect()
}

/// What placement judges for `operation`: the Station whose published policy is used, that
/// policy, and every Station's facts. `NotFound` when no Station has published the Operation.
/// Nothing is placed or reserved.
fn placement_facts(
    registry: &dyn RegistryBackend,
    operation: &str,
) -> Result<(String, ai6::OperationPolicy, Vec<ai6::StationFacts>), ApiError> {
    let records = registry
        .stations(Duration::MAX)
        .map_err(|_| ApiError::internal())?;
    let headquarters = registry.headquarters().map_err(|_| ApiError::internal())?;
    let leases = registry.leases().map_err(|_| ApiError::internal())?;
    let stops = registry.station_stops().map_err(|_| ApiError::internal())?;
    let (source, policy) = published_policy(
        &records,
        headquarters.as_ref().map(|lease| lease.station()),
        operation,
    )
    .ok_or_else(|| ApiError::from(GatewayError::NotFound))?;
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_err(|_| ApiError::internal())?
        .as_secs_f64();
    let stations = records
        .iter()
        .map(|record| {
            let load = leases
                .iter()
                .filter(|lease| lease.station() == record.station())
                .count();
            ai6::StationFacts::from_record(
                record,
                now,
                registry.limits().stations.gone_dark_after.0,
                load,
            )
            .with_stops(&stops)
        })
        .collect();
    Ok((source.station().to_owned(), policy, stations))
}

/// Why the brief could not be placed on what the Stations published (its Agent, role, tags and
/// Stations against the posted Agents, quarantined ones left out), or `None` when it could, or
/// when no Station has published the Operation's policy and nothing can be judged. A dry run:
/// nothing is placed, and capacity is not judged, only whether anything could ever take it.
fn unplaceable_reason(
    registry: &dyn RegistryBackend,
    operation: &str,
    brief: &ai6::Brief,
) -> Result<Option<String>, ApiError> {
    let (_, mut policy, stations) = match placement_facts(registry, operation) {
        Ok(facts) => facts,
        Err(error) if error.status == StatusCode::NOT_FOUND => return Ok(None),
        Err(error) => return Err(error),
    };
    let quarantined = registry.quarantines().map_err(|_| ApiError::internal())?;
    policy.agents.retain(|agent| {
        !quarantined
            .iter()
            .any(|record| record.covers(&agent.id, Some(operation)))
    });
    let mut request = ai6::PlacementRequest::default();
    request.stations = brief.stations.clone();
    request.agent = brief.agent.clone();
    request.role = brief.role.clone();
    // A named Agent is taken as named; tags choose among the posted ones.
    if brief.agent.is_none() {
        request.tags = brief.tags.clone();
    }
    request.brief = Some(brief.key());
    let placed = ai6::place(&policy, &request, &stations);
    Ok(placed
        .choices
        .is_empty()
        .then(|| placed.why_none(&request, &stations)))
}

pub(super) async fn placement_preview(
    State(gateway): State<Gateway>,
    headers: HeaderMap,
    Path(operation_id): Path<String>,
    Query(query): Query<PlacementPreviewQuery>,
) -> Result<Json<PlacementPreview>, ApiError> {
    let person = resolve_user(&gateway, bearer(&headers)?).await?;
    let operation_id = OperationId::new(operation_id).map_err(|_| ApiError::bad_request())?;
    authorize_operation_action(&gateway, person, &operation_id, "mission.read").await?;
    let registry = gateway.registry.clone().ok_or_else(ApiError::unavailable)?;
    let mut request = ai6::PlacementRequest::default();
    request.stations = comma_list(query.stations);
    request.agent = query.agent.filter(|agent| !agent.trim().is_empty());
    request.role = query.role.filter(|role| !role.trim().is_empty());
    request.tags = comma_list(query.tags);
    if !valid_station_list(&request.stations) || request.tags.len() > 32 {
        return Err(ApiError::bad_request());
    }
    let operation = operation_id.to_string();
    let preview = tokio::task::spawn_blocking(move || {
        let (source, policy, stations) = placement_facts(registry.as_ref(), &operation)?;
        let placement = ai6::place(&policy, &request, &stations);
        Ok::<_, ApiError>(PlacementPreview {
            operation_id: operation,
            policy_station: source,
            choices: placement.choices,
            rejections: placement.rejections,
        })
    })
    .await
    .map_err(|_| ApiError::internal())??;
    Ok(Json(preview))
}

pub(super) async fn list_user_mission_proposals(
    State(gateway): State<Gateway>,
    headers: HeaderMap,
    Path(operation_id): Path<String>,
) -> Result<Json<Vec<MissionProposal>>, ApiError> {
    let person = resolve_user(&gateway, bearer(&headers)?).await?;
    let operation_id = OperationId::new(operation_id).map_err(|_| ApiError::bad_request())?;
    authorize_operation_action(&gateway, person, &operation_id, "mission.create").await?;
    let registry = gateway.registry.clone().ok_or_else(ApiError::unavailable)?;
    ensure_operation_registered(&registry, &operation_id).await?;
    let operation = operation_id.to_string();
    let proposals =
        tokio::task::spawn_blocking(move || registry.list_mission_proposals(&operation, 100))
            .await
            .map_err(|_| ApiError::internal())?
            .map_err(|_| ApiError::internal())?;
    Ok(Json(proposals))
}

pub(super) async fn approve_user_mission_proposal(
    State(gateway): State<Gateway>,
    headers: HeaderMap,
    Path((operation_id, proposal_id)): Path<(String, String)>,
    body: Option<Json<ai6::wire::mission_proposals::MissionProposalApprove>>,
) -> Result<Response, ApiError> {
    let allow_unplaceable = body.is_some_and(|Json(body)| body.allow_unplaceable);
    let person = resolve_user(&gateway, bearer(&headers)?).await?;
    let operation_id = OperationId::new(operation_id).map_err(|_| ApiError::bad_request())?;
    validate_proposal_path_id(&proposal_id)?;
    authorize_operation_action(&gateway, person.clone(), &operation_id, "mission.create").await?;
    let registry = gateway.registry.clone().ok_or_else(ApiError::unavailable)?;
    ensure_operation_registered(&registry, &operation_id).await?;
    let operation = operation_id.to_string();
    let requested_id = proposal_id.clone();
    // Placement is judged before the Mission is filed, so a brief nothing can take is explained
    // now and not left to wait unplaced. The approver may file it anyway.
    let unplaceable = {
        let (registry, operation, requested_id) =
            (registry.clone(), operation.clone(), requested_id.clone());
        tokio::task::spawn_blocking(move || {
            let proposals = registry
                .list_mission_proposals(&operation, 100)
                .map_err(|_| ApiError::internal())?;
            match proposals
                .iter()
                .find(|proposal| proposal.id == requested_id)
            {
                Some(proposal) => {
                    unplaceable_reason(registry.as_ref(), &operation, &proposal.brief)
                }
                None => Ok(None),
            }
        })
        .await
        .map_err(|_| ApiError::internal())??
    };
    if let Some(reason) = &unplaceable
        && !allow_unplaceable
    {
        return Ok((
            StatusCode::CONFLICT,
            Json(ai6::wire::refusal::Refusal {
                error: Some(format!(
                    "the Mission cannot be placed: {reason}; approve with allow_unplaceable to file it anyway"
                )),
            }),
        )
            .into_response());
    }
    let approver = person.id.clone();
    let now = unix_timestamp()?;
    // The operator saw the proposal's vetting: only a malformed brief is stopped again. The
    // brief is promoted and cleared in one step, so no intake round sees it uncleared.
    let cleared = ai6::FindingKind::ALL
        .into_iter()
        .filter(|kind| *kind != ai6::FindingKind::Malformed)
        .collect::<Vec<_>>();
    let brief = tokio::task::spawn_blocking(move || {
        registry.promote_cleared(
            &operation,
            &requested_id,
            GATEWAY_RECEIVER,
            &cleared,
            &approver,
            now,
        )
    })
    .await
    .map_err(|_| ApiError::internal())?
    .map_err(proposal_registry_error)?;
    let mission_id = MissionId::new(brief.key()).map_err(|_| ApiError::internal())?;
    record_proposal_audit(
        &gateway,
        person.clone(),
        &operation_id,
        &proposal_id,
        "mission.proposal.approved",
    )
    .await?;
    if unplaceable.is_some() {
        record_proposal_audit(
            &gateway,
            person,
            &operation_id,
            &proposal_id,
            "mission.proposal.placement_overridden",
        )
        .await?;
    }
    Ok((
        StatusCode::ACCEPTED,
        Json(ai6::wire::mission_proposals::MissionProposalDecision {
            operation_id: operation_id.to_string(),
            proposal_id,
            mission_id: Some(mission_id.to_string()),
            handle: Some(brief.shown_handle()),
            state: "queued".to_owned(),
            unplaceable,
        }),
    )
        .into_response())
}

pub(super) async fn reject_user_mission_proposal(
    State(gateway): State<Gateway>,
    headers: HeaderMap,
    Path((operation_id, proposal_id)): Path<(String, String)>,
) -> Result<Json<ai6::wire::mission_proposals::MissionProposalDecision>, ApiError> {
    let person = resolve_user(&gateway, bearer(&headers)?).await?;
    let operation_id = OperationId::new(operation_id).map_err(|_| ApiError::bad_request())?;
    validate_proposal_path_id(&proposal_id)?;
    authorize_operation_action(&gateway, person.clone(), &operation_id, "mission.create").await?;
    let registry = gateway.registry.clone().ok_or_else(ApiError::unavailable)?;
    ensure_operation_registered(&registry, &operation_id).await?;
    let operation = operation_id.to_string();
    let requested_id = proposal_id.clone();
    tokio::task::spawn_blocking(move || {
        registry.reject_mission_proposal(&operation, &requested_id)
    })
    .await
    .map_err(|_| ApiError::internal())?
    .map_err(proposal_registry_error)?;
    record_proposal_audit(
        &gateway,
        person,
        &operation_id,
        &proposal_id,
        "mission.proposal.rejected",
    )
    .await?;
    Ok(Json(
        ai6::wire::mission_proposals::MissionProposalDecision {
            operation_id: operation_id.to_string(),
            proposal_id,
            mission_id: None,
            handle: None,
            state: "rejected".to_owned(),
            unplaceable: None,
        },
    ))
}

fn validate_proposal_path_id(proposal_id: &str) -> Result<(), ApiError> {
    if proposal_id.is_empty()
        || proposal_id.len() > 128
        || proposal_id
            .chars()
            .any(|character| character.is_control() || matches!(character, '/' | '\\'))
    {
        return Err(ApiError::bad_request());
    }
    Ok(())
}

fn proposal_registry_error(error: std::io::Error) -> ApiError {
    match error.kind() {
        std::io::ErrorKind::NotFound => ApiError::not_found(),
        std::io::ErrorKind::AlreadyExists => ApiError::from(GatewayError::Conflict),
        std::io::ErrorKind::InvalidInput => ApiError::bad_request(),
        _ => ApiError::internal(),
    }
}

async fn record_proposal_audit(
    gateway: &Gateway,
    person: Person,
    operation_id: &OperationId,
    proposal_id: &str,
    action: &'static str,
) -> Result<(), ApiError> {
    let registry = gateway.registry.clone().ok_or_else(ApiError::unavailable)?;
    let entry = AuditRecord {
        id: Uuid::new_v4().to_string(),
        actor: crate::actor_of(&person),
        action: action.to_owned(),
        operation: operation_id.to_string(),
        resource: None,
        target: proposal_id.to_owned(),
        at: unix_timestamp()?,
    };
    tokio::task::spawn_blocking(move || registry.record_audit(&entry))
        .await
        .map_err(|_| ApiError::internal())?
        .map_err(|_| ApiError::internal())?;
    Ok(())
}
