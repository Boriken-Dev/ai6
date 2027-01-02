//! Loadout catalog and read-only equipment previews.
use std::collections::{BTreeMap, BTreeSet};

use ai6::directorates::medical::exposure::brief_exposure;
use ai6::wire::quartermaster::{
    LoadoutEntry, LoadoutEquipment, LoadoutPreview, LoadoutPreviewAsk, LoadoutUse, LoadoutUseKind,
    LoadoutsListing, OpenLoadouts,
};
use ai6::{
    Authorizer as _, ConfigProvider, ConfigRecord, ConfigScope, ConfigSnapshot, LoadoutCatalog,
    RegistryBackend,
};
use ai6_diptel::OperationId;
use axum::{
    extract::{Path, State},
    http::{HeaderMap, StatusCode},
    response::Response,
};

use crate::answer::{Input, answer};

use crate::{
    ApiError, Gateway, bearer, known_operations, operation_tree, resolve_user,
    resource_action_allowed, unix_timestamp,
};

const RESOURCE: &str = "config:loadout";

/// Every catalog a Mission may be handed a loadout from: the shared one and each Station's own.
pub(crate) fn catalogs(source: &dyn ConfigProvider) -> Result<Vec<LoadoutCatalog>, ApiError> {
    source
        .scopes()
        .map_err(|_| ApiError::unavailable())?
        .into_iter()
        .filter_map(|scope| match scope {
            ConfigScope::Global => Some(String::new()),
            ConfigScope::Station(id) => Some(id),
            _ => None,
        })
        .map(|station| {
            source
                .load(&station)
                .map(|snapshot| snapshot.settings.loadouts)
                .map_err(|_| ApiError::unavailable())
        })
        .collect()
}

/// `operation` and its ancestors, as `source`'s roster has them.
pub(crate) fn lineage(
    source: &dyn ConfigProvider,
    operation: &str,
) -> Result<Vec<String>, ApiError> {
    let snapshot = source.load("").map_err(|_| ApiError::unavailable())?;
    Ok(snapshot
        .roster
        .lineage(operation)
        .into_iter()
        .map(str::to_owned)
        .collect())
}

/// `GET /v1/user/operations/{operation_id}/loadouts`: the loadouts the person may name in a Mission
/// they file there, by name and description. What one holds is the catalog's to say, to whoever may
/// read it.
pub(crate) async fn open(
    State(gateway): State<Gateway>,
    headers: HeaderMap,
    Path(operation_id): Path<String>,
) -> Result<Response, ApiError> {
    let person = resolve_user(&gateway, bearer(&headers)?).await?;
    let operation = OperationId::new(operation_id).map_err(|_| ApiError::bad_request())?;
    let resource = crate::tree::operation_resource(operation.as_str());
    if !resource_action_allowed(&gateway, person, resource.clone(), "mission.create").await? {
        return Err(ApiError::refused(
            StatusCode::FORBIDDEN,
            format!("this needs mission.create on {resource}"),
        ));
    }
    let source = gateway.roster.clone().ok_or_else(ApiError::unavailable)?;
    let operation_id = operation.to_string();
    let reply = tokio::task::spawn_blocking(move || {
        let lineage = lineage(source.as_ref(), &operation_id)?;
        let loadouts = ai6::open_loadouts(&catalogs(source.as_ref())?, (&operation_id, &lineage));
        Ok::<_, ApiError>(OpenLoadouts {
            operation_id,
            loadouts,
        })
    })
    .await
    .map_err(|_| ApiError::internal())??;
    Ok(answer(&headers, &reply))
}

/// Read the same equipment scope used by the record listings.
async fn reader(gateway: &Gateway, headers: &HeaderMap) -> Result<ai6::Person, ApiError> {
    crate::mcp_tools::reader(gateway, headers, RESOURCE.to_owned()).await
}

pub(crate) async fn list(
    State(gateway): State<Gateway>,
    headers: HeaderMap,
) -> Result<Response, ApiError> {
    let person = reader(&gateway, &headers).await?;
    let source = gateway.roster.clone().ok_or_else(ApiError::unavailable)?;
    let registry = gateway.registry.clone().ok_or_else(ApiError::unavailable)?;
    let operations = known_operations(&gateway).await;
    let tree = operation_tree(&gateway).await?;
    let authorizer = gateway.authorizer()?;
    let now = unix_timestamp()?;
    let listing = tokio::task::spawn_blocking(move || {
        let mut readable = BTreeSet::new();
        for operation in operations {
            let decision = authorizer
                .authorize(crate::tree::operation_request(
                    person.clone(),
                    "mission.read",
                    &operation,
                    &tree,
                ))
                .map_err(|_| ApiError::internal())?;
            if decision.allowed {
                readable.insert(operation);
            }
        }
        catalog(source.as_ref(), registry.as_ref(), &readable, now)
    })
    .await
    .map_err(|_| ApiError::internal())??;
    Ok(answer(&headers, &listing))
}

pub(crate) async fn preview(
    State(gateway): State<Gateway>,
    headers: HeaderMap,
    Input(asked): Input<LoadoutPreviewAsk>,
) -> Result<Response, ApiError> {
    let person = reader(&gateway, &headers).await?;
    if !resource_action_allowed(
        &gateway,
        person,
        crate::tree::operation_resource(&asked.operation),
        "mission.read",
    )
    .await?
    {
        return Err(ApiError::refused(
            StatusCode::FORBIDDEN,
            "this needs mission.read on the Operation".to_owned(),
        ));
    }
    if asked
        .station
        .as_deref()
        .is_some_and(|station| !ConfigScope::is_plain(station))
    {
        return Err(ApiError::bad_request());
    }
    let source = gateway.roster.clone().ok_or_else(ApiError::unavailable)?;
    let registry = gateway.registry.clone().ok_or_else(ApiError::unavailable)?;
    let now = unix_timestamp()?;
    let reply = tokio::task::spawn_blocking(move || {
        let snapshot = source
            .load(asked.station.as_deref().unwrap_or_default())
            .map_err(|_| ApiError::unavailable())?;
        // The reader of this route may read the catalog (`reader` above), so it is the same
        // check a Mission's loadouts and a Sleeper's get, at the Operation's intake role.
        let mut preview = ai6::check_loadouts(
            &snapshot.roster,
            Some(&snapshot.settings.loadouts),
            registry.as_ref(),
            &ai6::LoadoutAsk {
                operation: &asked.operation,
                role: None,
                agent: Some(&asked.agent),
                loadouts: &asked.loadouts,
                exposed: asked.exposed,
                author_may_name: true,
                now,
            },
        )
        .map_err(|refusal| match refusal {
            ai6::LoadoutRefusal::Unreadable
            | ai6::LoadoutRefusal::Closed { .. }
            | ai6::LoadoutRefusal::Secrets { .. } => {
                ApiError::refused(StatusCode::FORBIDDEN, refusal.to_string())
            }
            ai6::LoadoutRefusal::Role { .. } => ApiError::invalid(refusal.to_string()),
            ai6::LoadoutRefusal::Unavailable(reason) => {
                ApiError::refused(StatusCode::BAD_REQUEST, reason)
            }
        })?
        .ok_or_else(ApiError::internal)?;
        preview.station = asked.station;
        Ok::<_, ApiError>(preview)
    })
    .await
    .map_err(|_| ApiError::internal())??;
    Ok(answer(&headers, &reply))
}

fn catalog(
    source: &dyn ConfigProvider,
    registry: &dyn RegistryBackend,
    readable: &BTreeSet<String>,
    now: f64,
) -> Result<LoadoutsListing, ApiError> {
    let mut listing = LoadoutsListing::default();
    let mut snapshots = BTreeMap::new();
    for scope in source.scopes().map_err(|_| ApiError::unavailable())? {
        let station = match &scope {
            ConfigScope::Global => None,
            ConfigScope::Station(id) => Some(id.clone()),
            _ => continue,
        };
        let snapshot = source
            .load(station.as_deref().unwrap_or_default())
            .map_err(|_| ApiError::unavailable())?;
        let catalog = &snapshot.settings.loadouts;
        let definitions = source
            .definitions(ConfigRecord::Loadout, &scope)
            .map_err(|_| ApiError::unavailable())?;
        for (id, record) in definitions.records {
            let loadout = catalog.entry(&id).map_err(|_| ApiError::unavailable())?;
            let equipment = LoadoutEquipment::describe(catalog, loadout)
                .map_err(|_| ApiError::unavailable())?;
            listing.loadouts.push(LoadoutEntry {
                id,
                station: station.clone(),
                revision: crate::access_admin::token(Some(&record)),
                equipment,
            });
        }
        snapshots.insert(station, snapshot);
    }
    let global = snapshots.get(&None).ok_or_else(ApiError::unavailable)?;
    for role in global.roster.roles() {
        if let Some(loadouts) = &role.loadouts {
            listing.uses.push(usage(
                LoadoutUseKind::Role,
                role.id.clone(),
                None,
                None,
                None,
                loadouts.clone(),
            ));
        }
    }
    for charge in global.roster.charges().values() {
        let operation = charge.scope.operation().map(str::to_owned);
        if operation.as_ref().is_some_and(|id| !readable.contains(id)) {
            continue;
        }
        let mut usage = usage(
            LoadoutUseKind::Charge,
            charge.scope.to_string(),
            operation,
            charge.scope.station().map(str::to_owned),
            Some(charge.settings.agent.clone()),
            charge.settings.loadouts.clone(),
        );
        add_preview(&snapshots, registry, &mut usage, true, now);
        listing.uses.push(usage);
    }
    let assistant = global.roster.assistant().loadouts();
    if !assistant.is_empty() {
        let mut selected = usage(
            LoadoutUseKind::Assistant,
            "assistant".to_owned(),
            None,
            None,
            None,
            assistant.to_vec(),
        );
        selected.label = "Moneypenny [assistant]".to_owned();
        listing.uses.push(selected);
    }
    for operation in readable {
        let briefs = registry
            .filed_briefs(operation, usize::MAX)
            .map_err(|_| ApiError::internal())?;
        for filed in briefs {
            if filed.state.is_over() {
                continue;
            }
            let brief = filed.brief;
            let id = brief.key();
            let exposed = !brief_exposure(&brief, &registry.limits().runs).is_empty()
                || !registry
                    .mission_exposure(&id)
                    .map_err(|_| ApiError::internal())?
                    .is_empty();
            let held = if filed.state == ai6::BriefState::Claimed {
                registry.lease(&id).map_err(|_| ApiError::internal())?
            } else {
                None
            };
            let agent = held
                .as_ref()
                .and_then(|lease| lease.meta().agent.clone())
                .or_else(|| brief.agent.clone());
            let station = held
                .as_ref()
                .map(|lease| lease.station().to_owned())
                .or_else(|| match brief.stations.as_slice() {
                    [station] => Some(station.clone()),
                    _ => None,
                });
            let mut usage = usage(
                LoadoutUseKind::Mission,
                id,
                Some(operation.clone()),
                station,
                agent,
                brief.data.loadouts_for_mission().to_vec(),
            );
            usage.label = brief.shown_handle();
            if usage.agent.is_some() {
                add_preview(&snapshots, registry, &mut usage, exposed, now);
            }
            listing.uses.push(usage);
        }
    }
    Ok(listing)
}

fn usage(
    kind: LoadoutUseKind,
    id: String,
    operation: Option<String>,
    station: Option<String>,
    agent: Option<String>,
    loadouts: Vec<String>,
) -> LoadoutUse {
    LoadoutUse {
        kind,
        label: id.clone(),
        id,
        operation,
        station,
        agent,
        loadouts,
        preview: None,
        preview_error: None,
    }
}

fn add_preview(
    snapshots: &BTreeMap<Option<String>, ConfigSnapshot>,
    registry: &dyn RegistryBackend,
    usage: &mut LoadoutUse,
    exposed: bool,
    now: f64,
) {
    let selected = snapshots
        .get_key_value(&usage.station)
        .or_else(|| snapshots.get_key_value(&None));
    let selected = selected
        .filter(|(_, snapshot)| snapshot.settings.loadouts.resolve(&usage.loadouts).is_ok());
    let selected = if selected.is_none() && usage.station.is_none() {
        let mut candidates = snapshots
            .iter()
            .filter(|(_, snapshot)| snapshot.settings.loadouts.resolve(&usage.loadouts).is_ok());
        let first = candidates.next();
        if candidates.next().is_some() {
            usage.preview_error = Some("Choose a Station to preview these entries".to_owned());
            return;
        }
        first
    } else {
        selected
    };
    if let Some((station, snapshot)) = selected {
        match effective(snapshot, registry, usage, exposed, now) {
            Ok(mut preview) => {
                preview.station = station.clone();
                usage.preview = Some(preview);
            }
            Err(error) => usage.preview_error = Some(error),
        }
    } else {
        usage.preview_error =
            Some("These catalog entries are unavailable for the assignment".to_owned());
    }
}

fn effective(
    snapshot: &ConfigSnapshot,
    registry: &dyn RegistryBackend,
    usage: &LoadoutUse,
    exposed: bool,
    now: f64,
) -> Result<LoadoutPreview, String> {
    ai6::equipment_for(
        &snapshot.roster,
        &snapshot.settings.loadouts,
        registry,
        &ai6::Equip {
            operation: usage.operation.as_deref(),
            agent: usage.agent.as_deref().unwrap_or_default(),
            loadouts: &usage.loadouts,
            charge: usage.kind == LoadoutUseKind::Charge,
            exposed: exposed && usage.kind == LoadoutUseKind::Mission,
            now,
        },
    )
}
