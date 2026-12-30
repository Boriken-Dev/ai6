//! A person creating, renaming or acting on a Mission.

use super::*;

/// Whether a person may ask for `loadouts` for a Mission of `operation` asking `role`: they have to
/// be ones the person may read (`config.read` on `config:loadout`) or that are open to the
/// Operation ([`ai6::check_open`]), and a role that lists the
/// loadouts it accepts (the Operation's intake role when the request names none) refuses another,
/// naming the role. It is the check a Sleeper's loadouts get ([`ai6::check_loadouts`]); here no
/// catalog is judged, because the Station that claims the Mission is not known: the charge that
/// assigns the Mission and that Station check again.
async fn check_named_loadouts(
    gateway: &Gateway,
    person: &Person,
    operation: &str,
    (role, agent): (Option<&str>, Option<&str>),
    named: &[String],
) -> Result<(), ApiError> {
    let author_may_read = resource_action_allowed(
        gateway,
        person.clone(),
        "config:loadout".to_owned(),
        "config.read",
    )
    .await?;
    let (Some(source), Some(registry)) = (gateway.roster.clone(), gateway.registry.clone()) else {
        return if author_may_read {
            Ok(())
        } else {
            Err(forbidden_loadouts())
        };
    };
    let (operation, role, agent, named) = (
        operation.to_owned(),
        role.map(str::to_owned),
        agent.map(str::to_owned),
        named.to_vec(),
    );
    let now = unix_timestamp()?;
    tokio::task::spawn_blocking(move || {
        if !author_may_read {
            let lineage = loadouts::lineage(source.as_ref(), &operation)?;
            let catalogs = loadouts::catalogs(source.as_ref())?;
            ai6::check_open(&catalogs, (&operation, &lineage), &named).map_err(refusal_error)?;
        }
        let snapshot = source.load("").map_err(|_| ApiError::internal())?;
        ai6::check_loadouts(
            &snapshot.roster,
            None,
            registry.as_ref(),
            &ai6::LoadoutAsk {
                operation: &operation,
                role: role.as_deref(),
                agent: agent.as_deref(),
                loadouts: &named,
                exposed: false,
                author_may_name: true,
                now,
            },
        )
        .map(drop)
        .map_err(refusal_error)
    })
    .await
    .map_err(|_| ApiError::internal())?
}

fn forbidden_loadouts() -> ApiError {
    refusal_error(ai6::LoadoutRefusal::Unreadable)
}

/// The answer to a refused assignment of loadouts: 403 for one the person may not name, 400 for
/// the rest.
fn refusal_error(refusal: ai6::LoadoutRefusal) -> ApiError {
    match refusal {
        ai6::LoadoutRefusal::Unreadable
        | ai6::LoadoutRefusal::Closed { .. }
        | ai6::LoadoutRefusal::Secrets { .. } => {
            ApiError::refused(StatusCode::FORBIDDEN, refusal.to_string())
        }
        other => ApiError::invalid(other.to_string()),
    }
}

pub(super) async fn create_user_mission(
    State(gateway): State<Gateway>,
    headers: HeaderMap,
    Path(operation_id): Path<String>,
    // Set only by the gateway's own in-process request when the person confirms a proposal; a
    // client's request has no extensions, and the body takes no such field.
    through: Option<Extension<queued::QueuedThrough>>,
    Json(request): Json<CreateMission>,
) -> Result<(StatusCode, Json<MissionCreated>), ApiError> {
    let through = through.map(|Extension(through)| through);
    let person = resolve_user(&gateway, bearer(&headers)?).await?;
    let operation_id = OperationId::new(operation_id).map_err(|_| ApiError::bad_request())?;
    if !mission_text_fits(&request.title, &request.prompt, &gateway.config.unex().text)
        || request
            .agent_id
            .as_ref()
            .is_some_and(|value| value.trim().is_empty() || value.len() > 256)
        || request
            .role
            .as_ref()
            .is_some_and(|value| value.trim().is_empty() || value.len() > 128)
        || request.loadouts.len() > 32
        || request
            .loadouts
            .iter()
            .any(|value| value.trim().is_empty() || value.len() > 128)
        || request.tags.len() > 32
        || request
            .tags
            .iter()
            .any(|tag| tag.trim().is_empty() || tag.len() > 64)
        || !valid_station_list(&request.stations)
    {
        return Err(ApiError::bad_request());
    }
    let authorizer = gateway.authorizer()?;
    let actor_id = person.id.clone();
    let check = operation_request(
        person.clone(),
        "mission.create",
        operation_id.as_str(),
        &operation_tree(&gateway).await?,
    );
    let decision = tokio::task::spawn_blocking(move || authorizer.authorize(check))
        .await
        .map_err(|_| ApiError::internal())?
        .map_err(|_| ApiError::internal())?;
    if !decision.allowed {
        return Err(ApiError::forbidden());
    }
    if !request.loadouts.is_empty() {
        check_named_loadouts(
            &gateway,
            &person,
            operation_id.as_str(),
            (request.role.as_deref(), request.agent_id.as_deref()),
            &request.loadouts,
        )
        .await?;
    }
    // A person may name a review that asks for less than the base, so it takes the action that decides over reviews.
    if let Some(review) = &request.review {
        if review
            .named()
            .chain(
                review
                    .plan
                    .iter()
                    .chain(review.output.iter())
                    .map(String::as_str),
            )
            .any(|name| name.trim().is_empty() || name.len() > 128)
        {
            return Err(ApiError::bad_request());
        }
        authorize_operation_action(&gateway, person.clone(), &operation_id, "mission.review")
            .await?;
    }
    if request.deliverables.len() > 32 || request.deliverables.iter().any(|text| text.len() > 512) {
        return Err(ApiError::bad_request());
    }
    if let Err(invalid) = ai6::directorates::m::deliverables::parse_all(&request.deliverables) {
        return Err(ApiError::invalid(invalid.to_string()));
    }
    let reference = |text: &str| {
        !text.trim().is_empty() && text.len() <= 256 && !text.chars().any(char::is_control)
    };
    if (request.issue.is_some() && request.create_issue.is_some())
        || (request.handle.is_some() && (request.issue.is_some() || request.create_issue.is_some()))
        || request
            .issue
            .as_ref()
            .is_some_and(|issue| !reference(&issue.tracker) || !reference(&issue.item))
    {
        return Err(ApiError::bad_request());
    }

    let created = utc_timestamp()?;
    let received_at = unix_timestamp()? as i64;
    let registry = gateway.registry.clone().ok_or_else(ApiError::unavailable)?;
    if !request.stations.is_empty() {
        let (lookup, named, operation) = (
            registry.clone(),
            request.stations.clone(),
            operation_id.to_string(),
        );
        tokio::task::spawn_blocking(move || {
            let records = lookup
                .stations(Duration::MAX)
                .map_err(|_| ApiError::internal())?;
            let headquarters = lookup.headquarters().map_err(|_| ApiError::internal())?;
            let policy = published_policy(
                &records,
                headquarters.as_ref().map(|lease| lease.station()),
                &operation,
            )
            .map(|(_, policy)| policy);
            match station_pin_refusal(&named, &records, policy.as_ref(), &operation) {
                Some(refusal) => Err(ApiError::invalid(refusal)),
                None => Ok(()),
            }
        })
        .await
        .map_err(|_| ApiError::internal())??;
    }
    let mut data = ai6::BriefData {
        review: request.review.clone(),
        loadouts: (!request.loadouts.is_empty()).then(|| request.loadouts.clone()),
        ..ai6::BriefData::default()
    };
    if !request.deliverables.is_empty() {
        data.deliverables = Some(request.deliverables.clone());
    }
    if let Some(issue) = &request.issue {
        data.follow_up = Some(ai6::FollowUp {
            item: issue.item.clone(),
            tracker: issue.tracker.clone(),
        });
    }
    let mut brief = Brief {
        title: request.title,
        body: request.prompt,
        id: ai6::new_uid(),
        mission_id: None,
        handle: None,
        name: None,
        source: "universal-exports".to_owned(),
        operation: Some(operation_id.to_string()),
        agent: request.agent_id,
        role: request.role,
        tags: request.tags,
        stations: request.stations,
        web: None,
        priority: 0,
        url: None,
        data,
        created,
        version: 1,
        provenance: None,
    };
    if let Some(create) = request.create_issue {
        return create_with_issue(
            &gateway,
            registry,
            (&person, &operation_id),
            create,
            (brief, through.as_ref()),
        )
        .await;
    }
    let book = registry.clone();
    let entry = match &request.issue {
        Some(issue) => MissionEntry::follow_up(operation_id.as_str(), &issue.tracker, &issue.item),
        None => match &request.handle {
            Some(handle) => MissionEntry::person_named(Some(operation_id.as_str()), handle),
            None => MissionEntry::person(Some(operation_id.as_str())),
        },
    };
    let entered = tokio::task::spawn_blocking(move || book.allot_mission_id(&entry))
        .await
        .map_err(|_| ApiError::internal())?
        .map_err(|error| match (&request.issue, error.kind()) {
            _ if request.handle.is_some() && error.kind() == std::io::ErrorKind::InvalidInput => {
                ApiError::invalid(error.to_string())
            }
            _ if request.handle.is_some() && error.kind() == std::io::ErrorKind::AlreadyExists => {
                ApiError::refused(StatusCode::CONFLICT, error.to_string())
            }
            (Some(issue), std::io::ErrorKind::NotFound) => ApiError::invalid(format!(
                "item {:?} of {:?} has no Mission in Operation {operation_id}: only an item AI6 \
                 has taken in can be followed up",
                issue.item, issue.tracker
            )),
            _ => ApiError::internal(),
        })?;
    brief.id = entered.mission_id.clone();
    brief.mission_id = Some(entered.mission_id);
    brief.handle = Some(entered.handle.clone());
    brief.provenance = Some(operator_provenance(
        &brief,
        &actor_id,
        received_at,
        through.as_ref(),
    ));
    let mission_id = MissionId::new(brief.key()).map_err(|_| ApiError::internal())?;
    let audit = AuditRecord {
        id: Uuid::new_v4().to_string(),
        actor: actor_id,
        action: "mission.create.requested".to_owned(),
        operation: operation_id.to_string(),
        resource: None,
        target: mission_id.to_string(),
        at: unix_timestamp()?,
    };
    let audit_registry = registry.clone();
    tokio::task::spawn_blocking(move || audit_registry.record_audit(&audit))
        .await
        .map_err(|_| ApiError::internal())?
        .map_err(|_| ApiError::internal())?;
    let followed = request.issue.map(|issue| IssueLink {
        operation: operation_id.to_string(),
        mission_id: mission_id.to_string(),
        tracker: issue.tracker,
        item: issue.item,
        url: None,
        relation: LinkRelation::Related,
        state: LinkState::Active,
        linked_by: format!("person:{}", person.id),
        linked_at: received_at as f64,
        status_comment: None,
        phase: None,
        snapshot: None,
        branch: None,
    });
    tokio::task::spawn_blocking(move || {
        registry.submit_brief(&brief)?;
        if let Some(link) = followed {
            registry.link_issue(&link)?;
        }
        Ok::<_, std::io::Error>(())
    })
    .await
    .map_err(|_| ApiError::internal())?
    .map_err(|_| ApiError::internal())?;
    Ok((
        StatusCode::ACCEPTED,
        Json(MissionCreated {
            operation_id: operation_id.to_string(),
            mission_id: Some(mission_id.to_string()),
            handle: Some(entered.handle),
            proposal: None,
            state: "queued".to_owned(),
        }),
    ))
}

/// The provenance of a Mission the gateway takes from a person: who asked, and through
/// Moneypenny or an outside assistant when the gateway's own request says so.
fn operator_provenance(
    brief: &Brief,
    person: &str,
    received_at: i64,
    through: Option<&queued::QueuedThrough>,
) -> Provenance {
    let provenance = Provenance::new(Origin::Operator, brief, GATEWAY_RECEIVER, received_at)
        .principal(person.to_owned());
    match through {
        Some(through) => provenance.reference(through.reference()),
        None => provenance,
    }
}

/// The rest of a Mission create that asks for its issue: the issue goes to the Headquarters
/// Station as an approved creation carrying the brief, and the Mission enters, numbered by the
/// issue, once it exists. Needs `issue.create` as well.
async fn create_with_issue(
    gateway: &Gateway,
    registry: Arc<dyn RegistryBackend>,
    (person, operation_id): (&Person, &OperationId),
    create: NewMissionIssue,
    (mut brief, through): (Brief, Option<&queued::QueuedThrough>),
) -> Result<(StatusCode, Json<MissionCreated>), ApiError> {
    if create.tracker.trim().is_empty() || create.tracker.len() > 256 {
        return Err(ApiError::bad_request());
    }
    authorize_operation_action(gateway, person.clone(), operation_id, "issue.create").await?;
    let received_at = unix_timestamp()?;
    brief.provenance = Some(operator_provenance(
        &brief,
        &person.id,
        received_at as i64,
        through,
    ));
    let title = create.title.unwrap_or_else(|| brief.title.clone());
    let body = create.body.unwrap_or_else(|| brief.body.clone());
    let proposal = issues::create_for_mission(
        gateway,
        &registry,
        (person, operation_id),
        (&create.tracker, &title, &body),
        brief,
    )
    .await?;
    let audit = AuditRecord {
        id: Uuid::new_v4().to_string(),
        actor: crate::actor_of(person),
        action: "mission.create.requested".to_owned(),
        operation: operation_id.to_string(),
        resource: None,
        target: format!("issue-proposal {proposal}"),
        at: received_at,
    };
    tokio::task::spawn_blocking(move || registry.record_audit(&audit))
        .await
        .map_err(|_| ApiError::internal())?
        .map_err(|_| ApiError::internal())?;
    Ok((
        StatusCode::ACCEPTED,
        Json(MissionCreated {
            operation_id: operation_id.to_string(),
            mission_id: None,
            handle: None,
            proposal: Some(proposal),
            state: "awaiting_issue".to_owned(),
        }),
    ))
}

pub(super) fn valid_station_list(stations: &[String]) -> bool {
    stations.len() <= 64
        && stations.iter().all(|station| {
            !station.is_empty() && station.len() <= 256 && !station.chars().any(char::is_control)
        })
}

/// Why a Mission may not be pinned to `named`, if it may not: one names no Station that ever
/// checked in, or one the Operation's own `stations` leaves out. Pins match Station IDs exactly,
/// so an unknown one is told the IDs it equals ignoring case, and those of Stations on a host of
/// that name.
fn station_pin_refusal(
    named: &[String],
    records: &[ai6::StationRecord],
    policy: Option<&ai6::OperationPolicy>,
    operation: &str,
) -> Option<String> {
    for station in named {
        if !records.iter().any(|record| record.station() == station) {
            let near: Vec<&str> = records
                .iter()
                .filter(|record| {
                    record.station().eq_ignore_ascii_case(station)
                        || record
                            .check_in()
                            .common
                            .host
                            .as_deref()
                            .is_some_and(|host| host.eq_ignore_ascii_case(station))
                })
                .map(ai6::StationRecord::station)
                .collect();
            let hint = if near.is_empty() {
                String::new()
            } else {
                format!("; Stations it may mean: {}", near.join(", "))
            };
            return Some(format!(
                "no Station {station:?} has checked in (a pin is an exact Station ID){hint}"
            ));
        }
        if let Some(policy) = policy
            && !policy.stations.is_empty()
            && !policy.stations.contains(station)
        {
            return Some(format!(
                "Operation {operation:?} does not run on Station {station:?}: its stations are [{}]",
                policy.stations.join(", ")
            ));
        }
    }
    None
}

/// The Operation's placement policy as a Station published it at check-in: the Headquarters
/// Station's copy when it publishes one, else the first Station's that does.
pub(super) fn published_policy<'a>(
    records: &'a [ai6::StationRecord],
    headquarters: Option<&str>,
    operation: &str,
) -> Option<(&'a ai6::StationRecord, ai6::OperationPolicy)> {
    let published =
        |record: &ai6::StationRecord| record.check_in().operation_policy(operation).cloned();
    headquarters
        .and_then(|station| records.iter().find(|record| record.station() == station))
        .and_then(|record| published(record).map(|policy| (record, policy)))
        .or_else(|| {
            records
                .iter()
                .find_map(|record| published(record).map(|policy| (record, policy)))
        })
}

/// What the `{mission_id}` of a route that acts on a Mission names.
pub(crate) struct Acted {
    /// The Mission's UID.
    pub(crate) mission: String,
    /// The Run's UID when the ID was a Run's UID or handle: the Run the action is bound to.
    pub(crate) run: Option<String>,
}

/// The Mission, and the Run when the ID names one, that `id` names for an action. `id` is a
/// Mission's UID, key or handle, or a Run's UID or handle (`<handle>.<n>`); an ID that names a
/// Mission and a Run is a 409 naming both, and one that names neither, nor a Mission with Run
/// records, nor one on the board, a 404, where [`named_mission`] takes it as it is. Without a
/// Registry the ID is the Mission's.
pub(crate) async fn acted_mission(gateway: &Gateway, id: &str) -> Result<Acted, ApiError> {
    let Some(registry) = gateway.registry.clone() else {
        return Ok(Acted {
            mission: id.to_owned(),
            run: None,
        });
    };
    let wanted = id.to_owned();
    let (mission, run, with_runs) = tokio::task::spawn_blocking(move || {
        let mission = registry.resolve_mission(&wanted)?;
        let run = match registry.run(&wanted) {
            Ok(Some(run)) => Some(run),
            // Not the shape of a Run's UID: it may still be its handle.
            _ => match wanted.rsplit_once('.') {
                Some((handle, attempt)) => {
                    match (attempt.parse::<u32>(), registry.resolve_mission(handle)?) {
                        (Ok(attempt), Some(owner)) => registry
                            .mission_runs(&owner.mission_id)?
                            .into_iter()
                            .find(|run| run.number == attempt),
                        _ => None,
                    }
                }
                None => None,
            },
        };
        let with_runs = mission.is_none()
            && run.is_none()
            && !registry
                .mission_runs(&wanted)
                .unwrap_or_default()
                .is_empty();
        Ok::<_, std::io::Error>((mission, run, with_runs))
    })
    .await
    .map_err(|_| ApiError::internal())?
    .map_err(|_| ApiError::internal())?;
    match (mission, run) {
        (Some(mission), Some(run)) => Err(ApiError::refused(
            StatusCode::CONFLICT,
            format!(
                "{id:?} names the Mission {} and the Run {} of Mission {}; name one of them by its UID",
                mission.mission_id, run.id, run.mission_id
            ),
        )),
        (Some(mission), None) => Ok(Acted {
            mission: mission.mission_id,
            run: None,
        }),
        (None, Some(run)) => Ok(Acted {
            mission: run.mission_id,
            run: Some(run.id),
        }),
        (None, None) => {
            let on_board = {
                let (by_run, by_brief) = gateway.mission_claims(id).await?;
                !by_run.is_empty() || !by_brief.is_empty()
            };
            if with_runs || on_board {
                Ok(Acted {
                    mission: id.to_owned(),
                    run: None,
                })
            } else {
                Err(ApiError::not_found())
            }
        }
    }
}

/// `POST /v1/user/operations/{operation_id}/missions/{mission_id}/rename`: gives the Mission
/// the handle `{"handle": …}`, under `mission.control`. Its UID, and everything keyed by it,
/// stays; the old handle still names it. A refusal is `{"error": TEXT}`.
pub(super) async fn rename_user_mission(
    State(gateway): State<Gateway>,
    headers: HeaderMap,
    Path((operation_id, mission_id)): Path<(String, String)>,
    Json(request): Json<RenameMission>,
) -> Result<Json<RenamedMission>, refused::Refused> {
    let person = resolve_user(&gateway, bearer(&headers)?).await?;
    let operation_id = OperationId::new(operation_id).map_err(|_| ApiError::bad_request())?;
    authorize_operation_action(&gateway, person.clone(), &operation_id, "mission.control").await?;
    let registry = gateway.registry.clone().ok_or_else(ApiError::unavailable)?;
    let named = named_mission(&gateway, &mission_id).await?;
    let (store, uid, operation, handle) = (
        registry.clone(),
        named.mission_id.clone(),
        operation_id.to_string(),
        request.handle,
    );
    let renamed = tokio::task::spawn_blocking(move || {
        let filed = store.filed_brief(&uid)?;
        if filed.is_none_or(|filed| filed.brief.operation.as_deref() != Some(operation.as_str())) {
            return Err(std::io::Error::new(
                std::io::ErrorKind::NotFound,
                "the Operation has no such Mission",
            ));
        }
        store.rename_mission(&uid, &handle)
    })
    .await
    .map_err(|_| ApiError::internal())?
    .map_err(|error| {
        let status = match error.kind() {
            std::io::ErrorKind::NotFound => StatusCode::NOT_FOUND,
            std::io::ErrorKind::InvalidInput => StatusCode::BAD_REQUEST,
            std::io::ErrorKind::AlreadyExists => StatusCode::CONFLICT,
            _ => return refused::Refused::from(ApiError::internal()),
        };
        refused::refused(status, error.to_string())
    })?;
    let at = unix_timestamp()?;
    let audit = AuditRecord {
        id: Uuid::new_v4().to_string(),
        actor: crate::actor_of(&person),
        action: "mission.rename".to_owned(),
        operation: operation_id.to_string(),
        resource: Some(format!("mission:{}", renamed.mission_id)),
        target: renamed.mission_id.clone(),
        at,
    };
    let event = TimelineEvent::new("control", "rename.done", operation_id.to_string(), at)
        .mission(renamed.mission_id.clone())
        .actor(person.id)
        .detail(TimelineDetailKey::Handle, renamed.handle.clone())
        .detail(TimelineDetailKey::Previous, named.handle.clone());
    tokio::task::spawn_blocking(move || {
        registry.record_audit(&audit)?;
        registry.record_event(&event)
    })
    .await
    .map_err(|_| ApiError::internal())?
    .map_err(|_| ApiError::internal())?;
    Ok(Json(RenamedMission {
        operation_id: operation_id.to_string(),
        mission_id: renamed.mission_id,
        handle: renamed.handle,
        previous: named.handle,
    }))
}
