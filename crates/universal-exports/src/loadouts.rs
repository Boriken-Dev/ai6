//! Loadout catalog and read-only equipment previews.
use std::collections::{BTreeMap, BTreeSet};

use ai6::directorates::m::promotion::grant_is_backed;
use ai6::directorates::medical::exposure::{Restriction, brief_exposure};
use ai6::directorates::section_00::agent::clearance_runs_commands;
use ai6::wire::quartermaster::{
    LoadoutEntry, LoadoutEquipment, LoadoutPreview, LoadoutPreviewAsk, LoadoutUse, LoadoutUseKind,
    LoadoutsListing,
};
use ai6::{
    Authorizer as _, ConfigProvider, ConfigRecord, ConfigScope, ConfigSnapshot, RegistryBackend,
};
use axum::{
    Json,
    extract::State,
    http::{HeaderMap, StatusCode},
};

use crate::{
    ApiError, Gateway, known_operations, operation_tree, resource_action_allowed, unix_timestamp,
};

const RESOURCE: &str = "config:loadout";

/// Read the same equipment scope used by the record listings.
async fn reader(gateway: &Gateway, headers: &HeaderMap) -> Result<ai6::Person, ApiError> {
    crate::mcp_tools::reader(gateway, headers, RESOURCE.to_owned()).await
}

pub(crate) async fn list(
    State(gateway): State<Gateway>,
    headers: HeaderMap,
) -> Result<Json<LoadoutsListing>, ApiError> {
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
    Ok(Json(listing))
}

pub(crate) async fn preview(
    State(gateway): State<Gateway>,
    headers: HeaderMap,
    Json(asked): Json<LoadoutPreviewAsk>,
) -> Result<Json<LoadoutPreview>, ApiError> {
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
    let answer = tokio::task::spawn_blocking(move || {
        let snapshot = source
            .load(asked.station.as_deref().unwrap_or_default())
            .map_err(|_| ApiError::unavailable())?;
        if let Ok(operation) = snapshot.roster.operation(&asked.operation)
            && let Some(role) = operation.intake_role.as_deref()
            && let Ok(role) = snapshot.roster.role(role)
            && let Some(refused) = asked.loadouts.iter().find(|id| !role.accepts_loadout(id))
        {
            return Err(ApiError::invalid(format!(
                "role {:?} does not accept the loadout {refused:?}",
                role.id
            )));
        }
        let assignment = LoadoutUse {
            kind: LoadoutUseKind::Mission,
            id: String::new(),
            label: String::new(),
            operation: Some(asked.operation),
            station: asked.station.clone(),
            agent: Some(asked.agent),
            loadouts: asked.loadouts,
            preview: None,
            preview_error: None,
        };
        let mut preview = effective(
            &snapshot,
            registry.as_ref(),
            &assignment,
            asked.exposed,
            now,
        )
        .map_err(|error| ApiError::refused(StatusCode::BAD_REQUEST, error))?;
        preview.station = asked.station;
        Ok::<_, ApiError>(preview)
    })
    .await
    .map_err(|_| ApiError::internal())??;
    Ok(Json(answer))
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
            if !matches!(filed.state.as_str(), "new" | "held" | "claimed") {
                continue;
            }
            let brief = filed.brief;
            let id = brief.key();
            let exposed = !brief_exposure(&brief, &registry.limits().runs).is_empty()
                || !registry
                    .mission_exposure(&id)
                    .map_err(|_| ApiError::internal())?
                    .is_empty();
            let held = if filed.state == "claimed" {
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
    let operation = usage
        .operation
        .as_deref()
        .map(|id| snapshot.roster.operation(id))
        .transpose()
        .map_err(|_| "Operation is not on the roster".to_owned())?;
    let agent = snapshot
        .roster
        .agent(
            usage.operation.as_deref(),
            usage.agent.as_deref().unwrap_or_default(),
        )
        .map_err(|_| "The assigned Agent is not on the roster".to_owned())?;
    let clearance = if usage.kind == LoadoutUseKind::Charge {
        // A charge's own harness works at its configured clearance and carries the
        // charge tools. It is not launched with the Mission loadout tool adapter.
        agent.clearance.clone()
    } else if let Some(operation) = operation {
        let grant = registry.clearance_grant(&operation.id, &agent.id);
        match grant {
            Ok(grant) => {
                let grant =
                    grant.filter(|grant| grant_is_backed(registry, grant, now).unwrap_or(false));
                agent.effective_clearance(operation, grant.as_ref(), now as i64)
            }
            Err(error) if error.kind() == std::io::ErrorKind::InvalidInput => {
                agent.effective_clearance(operation, None, now as i64)
            }
            Err(_) => "desk".to_owned(),
        }
    } else {
        agent.clearance
    };
    let catalog = &snapshot.settings.loadouts;
    let combined = catalog
        .combine(&usage.loadouts)
        .map_err(|error| error.to_string())?;
    let mut equipment = combined
        .as_ref()
        .map(|loadout| LoadoutEquipment::describe(catalog, loadout))
        .transpose()
        .map_err(|_| "The loadout's equipment is unavailable".to_owned())?
        .unwrap_or_default();
    if usage.kind == LoadoutUseKind::Charge {
        equipment = LoadoutEquipment::default();
    } else if !clearance_runs_commands(&clearance) {
        equipment.mcp.clear();
        equipment.sandbox = None;
    }
    let lineage = operation
        .map(|operation| snapshot.roster.lineage(&operation.id))
        .unwrap_or_default();
    let lineage: Vec<String> = lineage.into_iter().map(str::to_owned).collect();
    let restrictions: Vec<Restriction> = if exposed && usage.kind == LoadoutUseKind::Mission {
        operation
            .into_iter()
            .flat_map(|operation| operation.exposure.restrictions())
            .collect()
    } else {
        Vec::new()
    };
    let restricted = restrictions.contains(&Restriction::Secrets);
    equipment.secrets.retain(|reference| {
        let secret = catalog.secret(&reference.name);
        secret.serves(usage.operation.as_deref(), &lineage)
            && (!restricted
                || (!secret.green_ink()
                    && ai6::CREDENTIAL_VARIABLES
                        .iter()
                        .any(|name| name == secret.env())))
    });
    Ok(LoadoutPreview {
        station: None,
        clearance,
        exposed,
        restrictions,
        equipment,
    })
}
