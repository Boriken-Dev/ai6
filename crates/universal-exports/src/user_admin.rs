//! What a person with the right may change: a Station's settings, agent roles, quarantines and the audit they read.

use super::*;

#[derive(Serialize)]
pub(super) struct StationSettingsResponse {
    station_id: String,
    max_concurrent_missions: usize,
    min_free_memory_mb: u64,
    max_cpu_percent: u32,
    configured: bool,
    execution_enabled: bool,
}

/// A settings change; an absent resource limit keeps its current value.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct UpdateStationSettings {
    max_concurrent_missions: usize,
    #[serde(default)]
    min_free_memory_mb: Option<u64>,
    #[serde(default)]
    max_cpu_percent: Option<u32>,
}

#[derive(Serialize)]
pub(super) struct AgentRoleResponse {
    #[serde(flatten)]
    role: AgentRole,
    operation_override: bool,
}

pub(super) async fn get_user_station_settings(
    State(gateway): State<Gateway>,
    headers: HeaderMap,
    Path(station_id): Path<String>,
) -> Result<Json<StationSettingsResponse>, ApiError> {
    let person = resolve_user(&gateway, bearer(&headers)?).await?;
    StationSettings::try_new(station_id.clone(), 1).map_err(|_| ApiError::bad_request())?;
    authorize_resource_action(
        &gateway,
        person,
        format!("station:{station_id}"),
        "station.read",
    )
    .await?;
    let registry = gateway.registry.clone().ok_or_else(ApiError::unavailable)?;
    let station = ensure_station_registered(&registry, &station_id).await?;
    let execution_enabled = station
        .check_in()
        .common
        .roles
        .iter()
        .any(|role| role == "execution");
    let station_key = station_id.clone();
    let registry = registry.clone();
    let settings = tokio::task::spawn_blocking(move || registry.station_settings(&station_key))
        .await
        .map_err(|_| ApiError::internal())?
        .map_err(|_| ApiError::internal())?;
    let (max_concurrent_missions, limits, configured) = match settings {
        Some(settings) => (
            settings.max_concurrent_missions(),
            settings.resource_limits(),
            true,
        ),
        None => (
            station.check_in().common.capacity,
            ai6::ResourceLimits::default(),
            false,
        ),
    };
    Ok(Json(StationSettingsResponse {
        station_id,
        max_concurrent_missions,
        min_free_memory_mb: limits.min_free_memory_mb,
        max_cpu_percent: limits.max_cpu_percent,
        configured,
        execution_enabled,
    }))
}

pub(super) async fn put_user_station_settings(
    State(gateway): State<Gateway>,
    headers: HeaderMap,
    Path(station_id): Path<String>,
    Json(request): Json<UpdateStationSettings>,
) -> Result<StatusCode, ApiError> {
    let person = resolve_user(&gateway, bearer(&headers)?).await?;
    let settings = StationSettings::try_new(station_id.clone(), request.max_concurrent_missions)
        .map_err(|_| ApiError::bad_request())?;
    authorize_resource_action(
        &gateway,
        person.clone(),
        format!("station:{station_id}"),
        "station.configure",
    )
    .await?;
    let registry = gateway.registry.clone().ok_or_else(ApiError::unavailable)?;
    let station = ensure_station_registered(&registry, &station_id).await?;
    let execution_enabled = station
        .check_in()
        .common
        .roles
        .iter()
        .any(|role| role == "execution");
    if !execution_enabled {
        return Err(ApiError::from(GatewayError::Conflict));
    }
    let station = station_id.clone();
    let write_registry = registry.clone();
    let mut changed = vec!["max_concurrent_missions"];
    if request.min_free_memory_mb.is_some() {
        changed.push("min_free_memory_mb");
    }
    if request.max_cpu_percent.is_some() {
        changed.push("max_cpu_percent");
    }
    tokio::task::spawn_blocking(move || {
        let current = write_registry
            .station_settings(&station)?
            .map(|settings| settings.resource_limits())
            .unwrap_or_default();
        let limits = ai6::ResourceLimits::new(
            request
                .min_free_memory_mb
                .unwrap_or(current.min_free_memory_mb),
            request.max_cpu_percent.unwrap_or(current.max_cpu_percent),
        );
        write_registry.set_station_settings(
            &station,
            &settings.into_builder().resource_limits(limits)?.build(),
        )
    })
    .await
    .map_err(|_| ApiError::internal())?
    .map_err(|_| ApiError::bad_request())?;
    let audit = AuditRecord {
        id: Uuid::new_v4().to_string(),
        actor: crate::actor_of(&person),
        action: "station.settings.update".to_owned(),
        operation: String::new(),
        resource: Some(format!("station:{station_id}")),
        target: changed.join(", "),
        at: unix_timestamp()?,
    };
    tokio::task::spawn_blocking(move || registry.record_audit(&audit))
        .await
        .map_err(|_| ApiError::internal())?
        .map_err(|_| ApiError::internal())?;
    Ok(StatusCode::NO_CONTENT)
}

pub(super) async fn list_user_agent_roles(
    State(gateway): State<Gateway>,
    headers: HeaderMap,
    Path(operation_id): Path<String>,
) -> Result<Json<Vec<AgentRoleResponse>>, ApiError> {
    let person = resolve_user(&gateway, bearer(&headers)?).await?;
    let operation_id = OperationId::new(operation_id).map_err(|_| ApiError::bad_request())?;
    authorize_operation_action(&gateway, person, &operation_id, "agent.read").await?;
    let registry = gateway.registry.clone().ok_or_else(ApiError::unavailable)?;
    ensure_operation_registered(&registry, &operation_id).await?;
    let operation = operation_id.to_string();
    let roles = tokio::task::spawn_blocking(move || {
        let mut roles = BTreeMap::new();
        let headquarters = registry.headquarters().map_err(|_| ApiError::internal())?;
        if let Some(headquarters) = headquarters {
            let stations = registry
                .stations(Duration::MAX)
                .map_err(|_| ApiError::internal())?;
            if let Some(station) = stations
                .iter()
                .find(|station| station.station() == headquarters.station())
            {
                for role in station.check_in().agent_roles.iter().flatten() {
                    if role.validate().is_ok() {
                        roles.insert(role.id.clone(), (role.clone(), false));
                    }
                }
            }
        }
        for role in registry
            .list_agent_roles(&operation)
            .map_err(|_| ApiError::internal())?
        {
            roles.insert(role.id.clone(), (role, true));
        }
        Ok::<_, ApiError>(
            roles
                .into_values()
                .map(|(role, operation_override)| AgentRoleResponse {
                    role,
                    operation_override,
                })
                .collect::<Vec<_>>(),
        )
    })
    .await
    .map_err(|_| ApiError::internal())??;
    Ok(Json(roles))
}

pub(super) async fn user_agent_role_form(
    State(gateway): State<Gateway>,
    headers: HeaderMap,
    Path(operation_id): Path<String>,
) -> Result<Json<ai6::RecordForm>, ApiError> {
    let person = resolve_user(&gateway, bearer(&headers)?).await?;
    let operation_id = OperationId::new(operation_id).map_err(|_| ApiError::bad_request())?;
    authorize_operation_action(&gateway, person, &operation_id, "agent.configure").await?;
    let registry = gateway
        .registry
        .as_ref()
        .ok_or_else(ApiError::unavailable)?;
    ensure_operation_registered(registry, &operation_id).await?;
    ai6::directorates::m::records::EditorForm::AgentRole
        .form()
        .map(Json)
        .map_err(|_| ApiError::internal())
}

pub(super) async fn put_user_agent_role(
    State(gateway): State<Gateway>,
    headers: HeaderMap,
    Path((operation_id, role_id)): Path<(String, String)>,
    Json(role): Json<AgentRole>,
) -> Result<StatusCode, ApiError> {
    let person = resolve_user(&gateway, bearer(&headers)?).await?;
    let operation_id = OperationId::new(operation_id).map_err(|_| ApiError::bad_request())?;
    if role.id != role_id || role.validate().is_err() {
        return Err(ApiError::bad_request());
    }
    authorize_operation_action(&gateway, person.clone(), &operation_id, "agent.configure").await?;
    let registry = gateway.registry.clone().ok_or_else(ApiError::unavailable)?;
    ensure_operation_registered(&registry, &operation_id).await?;
    let operation = operation_id.to_string();
    let audit = AuditRecord {
        id: Uuid::new_v4().to_string(),
        actor: crate::actor_of(&person),
        action: "agent.role.update".to_owned(),
        operation: operation.clone(),
        resource: None,
        target: role.id.clone(),
        at: unix_timestamp()?,
    };
    tokio::task::spawn_blocking(move || registry.put_agent_role(&operation, &role))
        .await
        .map_err(|_| ApiError::internal())?
        .map_err(|_| ApiError::bad_request())?;
    let registry = gateway.registry.clone().ok_or_else(ApiError::unavailable)?;
    tokio::task::spawn_blocking(move || registry.record_audit(&audit))
        .await
        .map_err(|_| ApiError::internal())?
        .map_err(|_| ApiError::internal())?;
    Ok(StatusCode::NO_CONTENT)
}

pub(super) async fn delete_user_agent_role(
    State(gateway): State<Gateway>,
    headers: HeaderMap,
    Path((operation_id, role_id)): Path<(String, String)>,
) -> Result<StatusCode, ApiError> {
    let person = resolve_user(&gateway, bearer(&headers)?).await?;
    let operation_id = OperationId::new(operation_id).map_err(|_| ApiError::bad_request())?;
    if role_id.is_empty()
        || role_id.len() > 128
        || !role_id
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || b"._-".contains(&byte))
    {
        return Err(ApiError::bad_request());
    }
    authorize_operation_action(&gateway, person.clone(), &operation_id, "agent.configure").await?;
    let registry = gateway.registry.clone().ok_or_else(ApiError::unavailable)?;
    ensure_operation_registered(&registry, &operation_id).await?;
    let operation = operation_id.to_string();
    let role = role_id.clone();
    let removed =
        tokio::task::spawn_blocking(move || registry.remove_agent_role(&operation, &role))
            .await
            .map_err(|_| ApiError::internal())?
            .map_err(|_| ApiError::internal())?;
    if !removed {
        return Err(ApiError::from(GatewayError::NotFound));
    }
    let audit = AuditRecord {
        id: Uuid::new_v4().to_string(),
        actor: crate::actor_of(&person),
        action: "agent.role.remove".to_owned(),
        operation: operation_id.to_string(),
        resource: None,
        target: role_id,
        at: unix_timestamp()?,
    };
    let registry = gateway.registry.clone().ok_or_else(ApiError::unavailable)?;
    tokio::task::spawn_blocking(move || registry.record_audit(&audit))
        .await
        .map_err(|_| ApiError::internal())?
        .map_err(|_| ApiError::internal())?;
    Ok(StatusCode::NO_CONTENT)
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct QuarantineRequest {
    reason: String,
}

pub(super) fn valid_agent_id(agent_id: &str) -> bool {
    !agent_id.is_empty()
        && agent_id.len() <= 128
        && agent_id
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || b"._-".contains(&byte))
}

pub(super) async fn list_user_quarantines(
    State(gateway): State<Gateway>,
    headers: HeaderMap,
    Path(operation_id): Path<String>,
) -> Result<Json<Vec<Quarantine>>, ApiError> {
    let person = resolve_user(&gateway, bearer(&headers)?).await?;
    let operation_id = OperationId::new(operation_id).map_err(|_| ApiError::bad_request())?;
    authorize_operation_action(&gateway, person, &operation_id, "agent.read").await?;
    let registry = gateway.registry.clone().ok_or_else(ApiError::unavailable)?;
    let operation = operation_id.to_string();
    let records = tokio::task::spawn_blocking(move || registry.quarantines())
        .await
        .map_err(|_| ApiError::internal())?
        .map_err(|_| ApiError::internal())?;
    Ok(Json(
        records
            .into_iter()
            .filter(|record| {
                record
                    .operation
                    .as_deref()
                    .is_none_or(|own| own == operation)
            })
            .collect(),
    ))
}

pub(super) async fn quarantine_user_agent(
    State(gateway): State<Gateway>,
    headers: HeaderMap,
    Path((operation_id, agent_id)): Path<(String, String)>,
    Json(request): Json<QuarantineRequest>,
) -> Result<StatusCode, ApiError> {
    let person = resolve_user(&gateway, bearer(&headers)?).await?;
    let operation_id = OperationId::new(operation_id).map_err(|_| ApiError::bad_request())?;
    let reason = request.reason.trim().to_owned();
    if !valid_agent_id(&agent_id)
        || reason.is_empty()
        || reason.chars().count() > 512
        || reason.chars().any(char::is_control)
    {
        return Err(ApiError::bad_request());
    }
    authorize_operation_action(&gateway, person.clone(), &operation_id, "agent.configure").await?;
    let registry = gateway.registry.clone().ok_or_else(ApiError::unavailable)?;
    ensure_operation_registered(&registry, &operation_id).await?;
    let at = unix_timestamp()?;
    let record = Quarantine::new(
        agent_id.clone(),
        Some(operation_id.to_string()),
        reason,
        person.id.clone(),
        at,
    );
    let audit = AuditRecord {
        id: Uuid::new_v4().to_string(),
        actor: crate::actor_of(&person),
        action: "agent.quarantine".to_owned(),
        operation: operation_id.to_string(),
        resource: None,
        target: agent_id,
        at,
    };
    tokio::task::spawn_blocking(move || {
        registry.quarantine_agent(&record)?;
        registry.record_audit(&audit)
    })
    .await
    .map_err(|_| ApiError::internal())?
    .map_err(|_| ApiError::internal())?;
    Ok(StatusCode::CREATED)
}

/// An audit record with the name of the person who acted, when the gateway has seen them sign in.
#[derive(Serialize)]
pub(super) struct AuditEntry {
    #[serde(flatten)]
    pub(super) record: AuditRecord,
    #[serde(skip_serializing_if = "Option::is_none")]
    actor_name: Option<String>,
}

/// One read of the audit log: what the person may read, and where to go on from.
pub(super) struct AuditListing {
    pub(super) entries: Vec<AuditEntry>,
    /// Where the next page starts, when there are older records to look at.
    next: Option<ai6::AuditCursor>,
    /// Whether the log held more than the Registry reads, so the oldest were not looked at.
    cut: bool,
}

pub(super) async fn user_audit(
    State(gateway): State<Gateway>,
    headers: HeaderMap,
    Query(query): Query<UserAuditQuery>,
) -> Result<Response, ApiError> {
    let listing = audit_listing(gateway, headers, query).await?;
    let mut response = Json(listing.entries).into_response();
    // Where the next page starts, and whether the log held more than the Registry reads.
    if let Some(cursor) = listing
        .next
        .and_then(|cursor| HeaderValue::from_str(&cursor.to_string()).ok())
    {
        response
            .headers_mut()
            .insert(HeaderName::from_static("x-audit-next"), cursor);
    }
    if listing.cut {
        response.headers_mut().insert(
            HeaderName::from_static("x-audit-cut"),
            HeaderValue::from_static("true"),
        );
    }
    Ok(response)
}

pub(super) async fn audit_listing(
    gateway: Gateway,
    headers: HeaderMap,
    query: UserAuditQuery,
) -> Result<AuditListing, ApiError> {
    let person = resolve_user(&gateway, bearer(&headers)?).await?;
    let operation_filter = query
        .operation_id
        .map(OperationId::new)
        .transpose()
        .map_err(|_| ApiError::bad_request())?
        .map(|operation| operation.to_string());
    if operation_filter.is_some() && query.station_id.is_some() {
        return Err(ApiError::bad_request());
    }
    let station_filter = query
        .station_id
        .map(|station_id| {
            StationSettings::try_new(station_id.clone(), 1)
                .map(|_| station_id)
                .map_err(|_| ApiError::bad_request())
        })
        .transpose()?;
    let limit = audit_page(query.limit, &gateway.config.unex().timeline)
        .ok_or_else(ApiError::bad_request)?;
    let action_filter = match query.action {
        Some(prefix) if prefix.is_empty() || prefix.chars().any(char::is_control) => {
            return Err(ApiError::bad_request());
        }
        other => other,
    };
    let registry = gateway.registry.clone().ok_or_else(ApiError::unavailable)?;
    let authorizer = gateway.authorizer()?;
    let tree = operation_tree(&gateway).await?;
    if let Some(operation_id) = &operation_filter {
        let scoped_authorizer = authorizer.clone();
        let request = operation_request(person.clone(), "audit.read", operation_id, &tree);
        let allowed = tokio::task::spawn_blocking(move || scoped_authorizer.authorize(request))
            .await
            .map_err(|_| ApiError::internal())?
            .map_err(|_| ApiError::internal())?
            .allowed;
        if !allowed {
            return Err(ApiError::forbidden());
        }
    } else if let Some(station_id) = &station_filter {
        let registry_check = registry.clone();
        ensure_station_registered(&registry_check, station_id).await?;
        let scoped_authorizer = authorizer.clone();
        let scoped_person = person.clone();
        let resource = format!("station:{station_id}");
        let allowed = tokio::task::spawn_blocking(move || {
            scoped_authorizer.authorize(AuthorizationRequest {
                person: scoped_person,
                action: "audit.read".to_owned(),
                resource,
                ancestors: Vec::new(),
            })
        })
        .await
        .map_err(|_| ApiError::internal())?
        .map_err(|_| ApiError::internal())?
        .allowed;
        if !allowed {
            return Err(ApiError::forbidden());
        }
    }
    let before = query
        .before
        .as_deref()
        .map(|text| ai6::AuditCursor::parse(text).ok_or_else(ApiError::bad_request))
        .transpose()?;
    let timeline = &gateway.config.unex().timeline;
    let page_size = timeline
        .max_audit_page
        .get()
        .and_then(|most| usize::try_from(most).ok())
        .unwrap_or(500);
    let scan = timeline.audit_scan;
    let (entries, next, cut) = tokio::task::spawn_blocking(move || {
        // The Operation and the Station are asked of the Registry, so a record is found however
        // many newer ones there are; what the person may read is judged here, page after page,
        // until `limit` of them are found, the records run out or `scan` records were read.
        let mut asked = ai6::AuditQuery::new(page_size);
        if let Some(prefix) = action_filter {
            asked = asked.action(prefix);
        }
        if let Some(operation_id) = &operation_filter {
            asked = asked.operation(operation_id.clone());
        }
        if let Some(station_id) = &station_filter {
            asked = asked.station(station_id.clone());
        }
        asked.before = before;
        let mut visible = Vec::new();
        let (mut scanned, mut next, mut cut) = (0_u64, None, false);
        'pages: loop {
            let page = registry
                .audit_page(&asked)
                .map_err(|_| ApiError::internal())?;
            cut |= page.cut;
            let held = page.records.len();
            for (index, record) in page.records.into_iter().enumerate() {
                scanned += 1;
                let after = ai6::AuditCursor::after(&record);
                // A crossing belongs to both sides: the reader's Operation and what it read.
                let crossed = record
                    .resource
                    .as_deref()
                    .and_then(|resource| resource.strip_prefix("operation:"));
                let resource = tree::audit_resource(record.resource.as_deref(), &record.operation);
                let allowed = authorizer
                    .authorize(resource_request(
                        person.clone(),
                        "audit.read",
                        resource,
                        &tree,
                    ))
                    .map_err(|_| ApiError::internal())?
                    .allowed
                    || (crossed.is_some()
                        && authorizer
                            .authorize(operation_request(
                                person.clone(),
                                "audit.read",
                                &record.operation,
                                &tree,
                            ))
                            .map_err(|_| ApiError::internal())?
                            .allowed);
                if allowed {
                    visible.push(record);
                }
                let spent = scan.get().is_some_and(|most| scanned >= most);
                if visible.len() == limit || spent {
                    if index + 1 < held || page.next.is_some() {
                        next = Some(after);
                    }
                    break 'pages;
                }
            }
            match page.next {
                Some(cursor) => asked.before = Some(cursor),
                None => break,
            }
        }
        Ok::<_, ApiError>((visible, next, cut))
    })
    .await
    .map_err(|_| ApiError::internal())??;
    let people = principals::named(
        &gateway,
        entries
            .iter()
            .map(|record| principals::actor_person(&record.actor).to_owned())
            .collect(),
    )
    .await?;
    let entries = entries
        .into_iter()
        .map(|record| AuditEntry {
            actor_name: people
                .get(principals::actor_person(&record.actor))
                .map(|person| person.label().to_owned()),
            record,
        })
        .collect();
    Ok(AuditListing { entries, next, cut })
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct UserAuditQuery {
    pub(super) operation_id: Option<String>,
    pub(super) station_id: Option<String>,
    /// Only the records whose action starts with this (`run.context`, `internal.read`).
    pub(super) action: Option<String>,
    /// Only the records older than the one whose `AT~ID` this is: what the `x-audit-next` header of
    /// the answer before gave.
    pub(super) before: Option<String>,
    pub(super) limit: Option<usize>,
}
