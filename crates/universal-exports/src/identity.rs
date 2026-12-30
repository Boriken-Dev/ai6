//! Who a request is from and what that person may do: resolving a token, the profile and the operations and resources allowed.

use super::*;

#[derive(Serialize)]
pub(super) struct UserProfile {
    person_id: String,
    name: String,
    display_name: Option<String>,
    /// The two letters of the avatar, from the directory's given name and surname; absent
    /// when the directory gave neither, and the client derives them from the name.
    #[serde(skip_serializing_if = "Option::is_none")]
    initials: Option<String>,
    groups: Vec<String>,
    /// When the sign-in, or the personal API key, ends; absent for a key that does not.
    #[serde(skip_serializing_if = "Option::is_none")]
    expires_at: Option<f64>,
    operations: Vec<UserOperationAccess>,
    stations: Vec<UserStationAccess>,
    /// The actions the person holds on the roster (`config:roster`).
    roster: Vec<String>,
    /// For each configuration family the roster routes serve beyond the roster (`charges`), the
    /// actions the person holds on `config:<family>`; a family with none is absent.
    config: BTreeMap<String, Vec<String>>,
    /// The actions the person holds on the global access policy (`access.read`, `access.manage`),
    /// the accounts (`account.manage`), other people's memory (`assistant.memory.admin`) and the
    /// global memory (`memory.write`), and approving a provider library (`plugin.manage`).
    global_actions: Vec<String>,
    /// The actions the person holds on M's own Reports (`config:reports`): `station.read` and
    /// `station.configure`.
    reports: Vec<String>,
    /// Whether this gateway serves Moneypenny, whom Outer Office offers only when it does.
    moneypenny: bool,
}

#[derive(Serialize)]
struct UserOperationAccess {
    operation_id: String,
    /// What the Operation is called, when it has a name.
    #[serde(skip_serializing_if = "Option::is_none")]
    name: Option<String>,
    /// The nearest Operation above it the person may read; omitted for a root or when every
    /// ancestor is hidden from them.
    #[serde(skip_serializing_if = "Option::is_none")]
    parent: Option<String>,
    actions: Vec<String>,
    /// The compartments that give the person something here.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    compartments: Vec<String>,
}

#[derive(Serialize)]
struct UserStationAccess {
    station_id: String,
    actions: Vec<String>,
}

pub(super) async fn resolve_user(gateway: &Gateway, token: &str) -> Result<Person, ApiError> {
    let person = resolve_user_unnoted(gateway, token).await?;
    principals::note(gateway, &person);
    Ok(person)
}

async fn resolve_user_unnoted(gateway: &Gateway, token: &str) -> Result<Person, ApiError> {
    match resolve_digest(gateway, access_token_digest(token)).await {
        // Not a sign-in's token: a key provider may claim it as a key.
        Err(error)
            if error.status == StatusCode::UNAUTHORIZED
                && gateway
                    .access
                    .as_ref()
                    .is_some_and(|access| access.keys.is_some()) =>
        {
            keys::resolve(gateway, token)
                .await?
                .ok_or_else(ApiError::unauthorized)
        }
        other => other,
    }
}

/// The person a sign-in token belongs to, for what only that person's own sign-in may do: an API key
/// of any kind, a personal one or a service account's, is refused whatever it is narrowed to.
pub(super) async fn resolve_sign_in_token(
    gateway: &Gateway,
    token: &str,
) -> Result<Person, ApiError> {
    resolve_sign_in_digest(gateway, access_token_digest(token)).await
}

/// [`resolve_sign_in_token`] for a sign-in known by its digest.
pub(super) async fn resolve_sign_in_digest(
    gateway: &Gateway,
    digest: String,
) -> Result<Person, ApiError> {
    let person = resolve_digest(gateway, digest).await?;
    principals::note(gateway, &person);
    Ok(person)
}

/// [`resolve_user`] for what a key may not do for its person: it needs the person's own
/// sign-in, not a key narrowed to some of their grants.
pub(super) async fn resolve_signed_in(gateway: &Gateway, token: &str) -> Result<Person, ApiError> {
    let person = resolve_user(gateway, token).await?;
    if ai6::is_key_narrowed(&person) || ai6::key_id(&person).is_some() {
        return Err(needs_a_sign_in());
    }
    Ok(person)
}

/// The refusal of an API key, whoever it acts as, where a person's own sign-in is needed.
pub(super) fn needs_a_sign_in() -> ApiError {
    ApiError::refused(
        StatusCode::FORBIDDEN,
        "an API key cannot do this; sign in with a password or a sign-in token".to_owned(),
    )
}

/// The record of the sign-in `token` is of, `None` for an API key: `token` is one that already
/// named who asks.
pub(super) async fn sign_in_record(
    gateway: &Gateway,
    token: &str,
) -> Result<Option<ai6::AccessTokenRecord>, ApiError> {
    let registry = gateway.registry.clone().ok_or_else(ApiError::unavailable)?;
    let digest = access_token_digest(token);
    tokio::task::spawn_blocking(move || registry.find_access_token(&digest))
        .await
        .map_err(|_| ApiError::internal())?
        .map_err(|_| ApiError::internal())
}

/// When what `token` signs `person` in with ends: its sign-in, or a personal key with an end.
async fn access_ends(
    gateway: &Gateway,
    token: &str,
    person: &Person,
) -> Result<Option<f64>, ApiError> {
    if let Some(record) = sign_in_record(gateway, token).await? {
        return Ok(Some(record.expires_at()));
    }
    let Some(key) = ai6::key_id(person) else {
        return Ok(None);
    };
    let registry = gateway.registry.clone().ok_or_else(ApiError::unavailable)?;
    let record = tokio::task::spawn_blocking(move || registry.api_key(&key))
        .await
        .map_err(|_| ApiError::internal())?
        .map_err(|_| ApiError::internal())?;
    Ok(record.and_then(|record| record.expires_at))
}

/// Who an audit record names as acting: the person, and the key when they acted through one.
pub(crate) fn actor_of(person: &Person) -> String {
    match ai6::key_id(person) {
        Some(key) => format!("{} via key {key}", person.id),
        None => person.id.clone(),
    }
}

/// The person whose access token, or live [`StandIn`], has the digest `digest`.
async fn resolve_digest(gateway: &Gateway, digest: String) -> Result<Person, ApiError> {
    let standing_in = gateway
        .stand_ins
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .get(&digest)
        .cloned();
    let person_id = match standing_in {
        Some(person_id) => person_id,
        None => {
            let registry = gateway.registry.clone().ok_or_else(ApiError::unavailable)?;
            tokio::task::spawn_blocking(move || registry.find_access_token(&digest))
                .await
                .map_err(|_| ApiError::internal())?
                .map_err(|_| ApiError::internal())?
                .ok_or_else(ApiError::unauthorized)?
                .person_id()
                .to_owned()
        }
    };
    person_by_id(gateway, person_id).await
}

/// The person with ID `person_id` in the directory, now.
pub(super) async fn person_by_id(gateway: &Gateway, person_id: String) -> Result<Person, ApiError> {
    let directory = gateway
        .access
        .as_ref()
        .ok_or_else(ApiError::unavailable)?
        .directory
        .clone();
    let mut person = tokio::task::spawn_blocking(move || {
        directory.lookup(Lookup {
            by: "id".to_owned(),
            value: person_id,
            ..Default::default()
        })
    })
    .await
    .map_err(|_| ApiError::internal())?
    .map_err(|_| ApiError::internal())?
    .ok_or_else(ApiError::unauthorized)?;
    // Only a key's own sign-in narrows a person; a directory's attribute of that name does not.
    ai6::clear_key(&mut person);
    Ok(person)
}

pub(super) async fn issue_user_attach_token(
    State(gateway): State<Gateway>,
    headers: HeaderMap,
    Json(request): Json<GrantRequest>,
) -> Result<Json<TokenResponse>, ApiError> {
    let person = resolve_user(&gateway, bearer(&headers)?).await?;
    let mode = match request.mode.as_str() {
        "read" => AttachMode::Read,
        "write" => AttachMode::Write,
        _ => return Err(ApiError::bad_request()),
    };
    let grant = AttachGrant {
        operation_id: OperationId::new(request.operation_id)
            .map_err(|_| ApiError::bad_request())?,
        mission_id: MissionId::new(request.mission_id).map_err(|_| ApiError::bad_request())?,
        run_id: RunId::new(request.run_id).map_err(|_| ApiError::bad_request())?,
        mode,
    };
    authorize_attachment(&gateway, person, &grant).await?;
    Ok(Json(TokenResponse {
        token: gateway.store_attach_token(grant).await?,
    }))
}

pub(super) async fn authorize_attachment(
    gateway: &Gateway,
    person: Person,
    grant: &AttachGrant,
) -> Result<(), ApiError> {
    gateway.require_run_relay().await?;
    // A Run registered at another gateway is as much this one's to attach to.
    let run = gateway
        .run_identity(&grant.run_id)
        .await
        .ok_or_else(|| ApiError::from(GatewayError::NotFound))?;
    if run != (grant.operation_id.clone(), grant.mission_id.clone()) {
        return Err(ApiError::forbidden());
    }
    let providers = gateway.access.clone().ok_or_else(ApiError::unavailable)?;
    let action = match grant.mode {
        AttachMode::Read => "run.read",
        AttachMode::Write => "run.input",
    };
    let request = operation_request(
        person,
        action,
        grant.operation_id.as_str(),
        &operation_tree(gateway).await?,
    );
    let decision = tokio::task::spawn_blocking(move || providers.authorizer.authorize(request))
        .await
        .map_err(|_| ApiError::internal())?
        .map_err(|_| ApiError::internal())?;
    if !decision.allowed {
        return Err(ApiError::forbidden());
    }
    Ok(())
}

pub(super) async fn access_session(
    State(gateway): State<Gateway>,
    headers: HeaderMap,
) -> Result<Json<AccessSession>, ApiError> {
    let token = bearer(&headers)?;
    let Some(record) = sign_in_record(&gateway, token).await? else {
        // A key names somebody and has no sign-in; anything else names nobody.
        resolve_user(&gateway, token).await?;
        return Err(needs_a_sign_in());
    };
    Ok(Json(AccessSession {
        token_id: record.token_id().to_owned(),
        person_id: record.person_id().to_owned(),
        expires_at: record.expires_at(),
    }))
}

pub(super) async fn user_profile(
    State(gateway): State<Gateway>,
    headers: HeaderMap,
) -> Result<Json<UserProfile>, ApiError> {
    let token = bearer(&headers)?;
    let person = resolve_user(&gateway, token).await?;
    let expires_at = access_ends(&gateway, token, &person).await?;
    let registry = gateway.registry.clone().ok_or_else(ApiError::unavailable)?;
    let station_records = tokio::task::spawn_blocking(move || registry.stations(Duration::MAX))
        .await
        .map_err(|_| ApiError::internal())?
        .map_err(|_| ApiError::internal())?;
    let authorization_person = person.clone();
    let tree = OperationTree::from_check_ins(&station_records);
    observe_tree(&gateway, &tree);
    // The profile says what could be read and reads nothing.
    let authorizer = gateway.probing_authorizer()?;
    let (operations, stations, roster, config, global_actions, reports) =
        tokio::task::spawn_blocking(move || {
            let mut operation_ids: BTreeSet<String> =
                tree.operations().map(str::to_owned).collect();
            let mut stations = Vec::new();
            for station in &station_records {
                let station_id = station.station().to_owned();
                let mut actions = Vec::new();
                for &action in ai6::STATION_ACTIONS {
                    let allowed = authorizer
                        .authorize(AuthorizationRequest {
                            person: authorization_person.clone(),
                            action: action.to_owned(),
                            resource: format!("station:{station_id}"),
                            ancestors: Vec::new(),
                        })
                        .map_err(|_| ApiError::internal())?
                        .allowed;
                    if allowed {
                        actions.push(action.to_owned());
                    }
                }
                if !actions.is_empty() {
                    stations.push(UserStationAccess {
                        station_id,
                        actions,
                    });
                }
                for operation in &station.check_in().common.operations {
                    if let Ok(operation_id) = OperationId::new(operation.clone()) {
                        operation_ids.insert(operation_id.to_string());
                    }
                }
            }
            let mut operations = Vec::new();
            for operation_id in operation_ids {
                let mut actions = Vec::new();
                for &action in ai6::OPERATION_ACTIONS {
                    let allowed = authorizer
                        .authorize(operation_request(
                            authorization_person.clone(),
                            action,
                            &operation_id,
                            &tree,
                        ))
                        .map_err(|_| ApiError::internal())?
                        .allowed;
                    if allowed {
                        actions.push(action.to_owned());
                    }
                }
                let compartments: Vec<String> = authorizer
                    .compiled()
                    .map(|compiled| {
                        compiled
                            .person_compartments(&authorization_person, &operation_id)
                            .into_iter()
                            .map(str::to_owned)
                            .collect()
                    })
                    .unwrap_or_default();
                if !actions.is_empty() {
                    operations.push(UserOperationAccess {
                        name: tree.name(&operation_id),
                        operation_id,
                        parent: None,
                        actions,
                        compartments,
                    });
                }
            }
            // An ancestor is named only when the person may read its Missions.
            let readable: BTreeSet<String> = operations
                .iter()
                .filter(|access| access.actions.iter().any(|action| action == "mission.read"))
                .map(|access| access.operation_id.clone())
                .collect();
            for access in &mut operations {
                access.parent =
                    tree.visible_parent(&access.operation_id, |id| readable.contains(id));
            }
            stations.sort_by(|left, right| left.station_id.cmp(&right.station_id));
            let mut roster = Vec::new();
            for action in ["roster.read", "roster.manage", "audit.read"] {
                let allowed = authorizer
                    .authorize(AuthorizationRequest {
                        person: authorization_person.clone(),
                        action: action.to_owned(),
                        resource: roster::ROSTER_RESOURCE.to_owned(),
                        ancestors: Vec::new(),
                    })
                    .map_err(|_| ApiError::internal())?
                    .allowed;
                if allowed {
                    roster.push(action.to_owned());
                }
            }
            let mut config: BTreeMap<String, Vec<String>> = BTreeMap::new();
            for (kind, record) in roster::CONFIG_KINDS {
                for action in ["config.read", "config.manage"] {
                    let allowed = authorizer
                        .authorize(AuthorizationRequest {
                            person: authorization_person.clone(),
                            action: action.to_owned(),
                            resource: format!("config:{}", record.name()),
                            ancestors: Vec::new(),
                        })
                        .map_err(|_| ApiError::internal())?
                        .allowed;
                    // Changing the plugin family also takes plugin.manage.
                    let allowed = allowed
                        && (record != ai6::ConfigRecord::Plugin
                            || action != "config.manage"
                            || authorizer
                                .authorize(AuthorizationRequest {
                                    person: authorization_person.clone(),
                                    action: "plugin.manage".to_owned(),
                                    resource: libraries::RESOURCE.to_owned(),
                                    ancestors: Vec::new(),
                                })
                                .map_err(|_| ApiError::internal())?
                                .allowed);
                    if allowed {
                        config
                            .entry(kind.to_owned())
                            .or_default()
                            .push(action.to_owned());
                    }
                }
            }
            let mut global_actions = Vec::new();
            for (action, resource) in [
                ("access.read", ai6::CONFIG_ACCESS),
                ("access.manage", ai6::CONFIG_ACCESS),
                ("account.manage", ai6::CONFIG_ACCOUNTS),
                ("assistant.external", "config:assistant"),
                ("assistant.memory.admin", "config:assistant"),
                ("assistant.own_agent", "config:assistant"),
                ("compartment.manage", "compartment:*"),
                ("memory.write", "config:memory"),
                ("plugin.manage", "config:plugin"),
            ] {
                let allowed = authorizer
                    .authorize(AuthorizationRequest {
                        person: authorization_person.clone(),
                        action: action.to_owned(),
                        resource: resource.to_owned(),
                        ancestors: Vec::new(),
                    })
                    .map_err(|_| ApiError::internal())?
                    .allowed;
                if allowed {
                    global_actions.push(action.to_owned());
                }
            }
            // M's own Reports: `station.read` reads them, `station.configure` assesses them.
            let mut reports = Vec::new();
            for action in ["station.read", "station.configure"] {
                let allowed = authorizer
                    .authorize(AuthorizationRequest {
                        person: authorization_person.clone(),
                        action: action.to_owned(),
                        resource: reports::M_RESOURCE.to_owned(),
                        ancestors: Vec::new(),
                    })
                    .map_err(|_| ApiError::internal())?
                    .allowed;
                if allowed {
                    reports.push(action.to_owned());
                }
            }
            Ok::<_, ApiError>((
                operations,
                stations,
                roster,
                config,
                global_actions,
                reports,
            ))
        })
        .await
        .map_err(|_| ApiError::internal())??;
    Ok(Json(UserProfile {
        display_name: principals::shown_name(&person),
        initials: principals::shown_initials(&person),
        person_id: person.id,
        name: person.name,
        groups: person.groups,
        expires_at,
        operations,
        stations,
        roster,
        config,
        global_actions,
        reports,
        moneypenny: gateway.assistant().is_some(),
    }))
}

pub(super) async fn authorize_operation_action(
    gateway: &Gateway,
    person: Person,
    operation_id: &OperationId,
    action: &'static str,
) -> Result<(), ApiError> {
    authorize_resource_action(
        gateway,
        person,
        tree::operation_resource(operation_id.as_str()),
        action,
    )
    .await
}

/// The tree of Operations from the Stations' latest check-ins; empty without a Registry.
pub(super) async fn operation_tree(gateway: &Gateway) -> Result<OperationTree, ApiError> {
    let Some(registry) = gateway.registry.clone() else {
        return Ok(OperationTree::default());
    };
    let tree = tokio::task::spawn_blocking(move || registry.stations(Duration::MAX))
        .await
        .map_err(|_| ApiError::internal())?
        .map(|records| OperationTree::from_check_ins(&records))
        .map_err(|_| ApiError::internal())?;
    observe_tree(gateway, &tree);
    Ok(tree)
}

/// Every Operation the gateway knows of: from the Stations' check-ins and its roster.
pub(super) async fn known_operations(gateway: &Gateway) -> Vec<String> {
    let mut known: BTreeSet<String> = BTreeSet::new();
    if let Ok(tree) = operation_tree(gateway).await {
        known.extend(tree.operations().map(str::to_owned));
    }
    if let Some(registry) = gateway.registry.clone()
        && let Ok(Ok(stations)) =
            tokio::task::spawn_blocking(move || registry.stations(Duration::MAX)).await
    {
        for station in stations {
            known.extend(station.into_check_in().common.operations);
        }
    }
    if let Some(source) = gateway.roster.clone()
        && let Ok(Ok(definitions)) = tokio::task::spawn_blocking(move || {
            source.definitions(ai6::ConfigRecord::Operation, &ai6::ConfigScope::Global)
        })
        .await
    {
        known.extend(definitions.records.into_iter().map(|(id, _)| id));
    }
    known.into_iter().collect()
}

/// Tells the access policy the tree the Stations last published, so Operation policies are
/// checked against it.
fn observe_tree(gateway: &Gateway, tree: &OperationTree) {
    if let Some(access) = &gateway.access_admin {
        access.observe_lineage(access_admin::tree_lineage(tree));
    }
}

pub(super) async fn authorize_resource_action(
    gateway: &Gateway,
    person: Person,
    resource: String,
    action: &'static str,
) -> Result<(), ApiError> {
    if resource_action_allowed(gateway, person, resource, action).await? {
        Ok(())
    } else {
        Err(ApiError::forbidden())
    }
}

/// Whether `person` holds `action` on `resource`, for what a view only shows to who does.
pub(super) async fn resource_action_allowed(
    gateway: &Gateway,
    person: Person,
    resource: String,
    action: &'static str,
) -> Result<bool, ApiError> {
    let authorizer = gateway.authorizer()?;
    let request = resource_request(person, action, resource, &operation_tree(gateway).await?);
    let decision = tokio::task::spawn_blocking(move || authorizer.authorize(request))
        .await
        .map_err(|_| ApiError::internal())?
        .map_err(|_| ApiError::internal())?;
    Ok(decision.allowed)
}

pub(super) async fn ensure_station_registered(
    registry: &Arc<dyn RegistryBackend>,
    station_id: &str,
) -> Result<ai6::StationRecord, ApiError> {
    let registry = registry.clone();
    let station_id = station_id.to_owned();
    tokio::task::spawn_blocking(move || {
        registry
            .stations(Duration::MAX)
            .map_err(|_| ApiError::internal())?
            .into_iter()
            .find(|station| station.station() == station_id)
            .ok_or_else(|| ApiError::from(GatewayError::NotFound))
    })
    .await
    .map_err(|_| ApiError::internal())?
}

/// Refuses an Operation no Station lists, as a checkout (`operations`) or as one it may place
/// Missions of (`runnable_operations`, which covers Operations on a remote Theater).
pub(super) async fn ensure_operation_registered(
    registry: &Arc<dyn RegistryBackend>,
    operation_id: &OperationId,
) -> Result<(), ApiError> {
    if registered_operations(registry)
        .await?
        .contains(operation_id.as_str())
    {
        Ok(())
    } else {
        Err(ApiError::from(GatewayError::NotFound))
    }
}

/// The Operations some Station lists, as a checkout or as one it may place Missions of: the
/// ones a read of an Operation is answered for. A Mission or a grant may still name one a
/// Station no longer lists.
pub(crate) async fn registered_operations(
    registry: &Arc<dyn RegistryBackend>,
) -> Result<BTreeSet<String>, ApiError> {
    let registry = registry.clone();
    tokio::task::spawn_blocking(move || {
        registry
            .stations(Duration::MAX)
            .map(|stations| {
                stations
                    .iter()
                    .flat_map(|station| {
                        let common = &station.check_in().common;
                        common
                            .operations
                            .iter()
                            .chain(&common.runnable_operations)
                            .cloned()
                            .collect::<Vec<_>>()
                    })
                    .collect()
            })
            .map_err(|_| ApiError::internal())
    })
    .await
    .map_err(|_| ApiError::internal())?
}
