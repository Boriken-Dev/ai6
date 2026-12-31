//! Sleepers, AI6's recurring tasks, over the gateway: what each does next and did last, and the
//! operator verbs to authorize, revoke, renew and run one now.
//!
//! Reading needs `mission.read` on the Operation; every verb needs `mission.control` and is
//! audited, as disabling and enabling one is (`orders`). The definitions are the roster's; the
//! approvals, windows and Missions are the Registry's.

use ai6::Roster;
use ai6::directorates::registry::backend::*;
use ai6::{AuditRecord, RunNow, Sleeper};
use ai6_diptel::OperationId;
use axum::Json;
use axum::extract::{Path, State};
use axum::http::{HeaderMap, StatusCode};
use uuid::Uuid;

use crate::orders::{audit, valid_name};
use crate::refused::{Refused, refused};
use crate::{ApiError, Gateway, authorize_operation_action, bearer, resolve_user, unix_timestamp};
use ai6::wire::sleepers::{
    FireRequest, LastWindow, SleeperAuthorization, SleeperFired, SleeperFiring, SleeperList,
    SleeperState, SleeperTrigger, SleeperVerbState, SleeperView,
};

/// Why the Agent `sleeper` is pinned to cannot take its briefs, when it cannot: the words the
/// Station skips a window with and `ai6 sleeper authorize` refuses with.
fn pin_problem(roster: &Roster, operation: &str, sleeper: &Sleeper, now: i64) -> Option<String> {
    let agent = sleeper.agent.as_deref()?;
    roster
        .pin_problem(operation, agent, sleeper.role.as_deref(), now)
        .map(|reason| format!("its pin is unqualified: Agent {agent} {reason}"))
}

/// What the verbs need of one Sleeper as the roster defines it.
struct Defined {
    sleeper: Sleeper,
    /// Whether an open green ink decision pauses its Mission.
    pause_lane: bool,
    /// What keeps its pinned Agent from taking its briefs.
    pin: Option<String>,
    /// What keeps its loadouts from being given to its Missions.
    loadouts: Option<String>,
    /// That its standing Mission was deleted, when it was.
    deleted: Option<String>,
}

/// Why the loadouts of `sleeper` are refused, as a person's assignment of them to a Mission is.
/// `author_may_read` says whether the person who authors the order may read the loadouts.
fn loadout_problem(
    source: &dyn ai6::ConfigProvider,
    registry: &dyn RegistryBackend,
    snapshot: &ai6::ConfigSnapshot,
    ids: (&str, &str),
    (sleeper, author_may_read, now): (&Sleeper, bool, i64),
) -> Option<String> {
    sleeper.loadout_problem_via(
        ids,
        source,
        (&snapshot.roster, &snapshot.settings.loadouts),
        registry,
        (author_may_read, now),
    )
}

/// The Operation's Sleeper `name` as the roster defines it, its refusals judged for a person
/// who may, or may not, read loadouts.
async fn defined(
    gateway: &Gateway,
    operation: &OperationId,
    name: &str,
    author_may_read: bool,
) -> Result<Defined, ApiError> {
    let source = gateway.roster.clone().ok_or_else(ApiError::unavailable)?;
    let registry = gateway.registry.clone().ok_or_else(ApiError::unavailable)?;
    let key = operation.to_string();
    let now = unix_timestamp()? as i64;
    let held = source.clone();
    let snapshot = tokio::task::spawn_blocking(move || held.load(""))
        .await
        .map_err(|_| ApiError::internal())?
        .map_err(|_| ApiError::unavailable())?;
    let found = snapshot
        .roster
        .operation(&key)
        .map_err(|_| ApiError::not_found())?;
    let sleeper = found
        .sleepers
        .get(name)
        .cloned()
        .ok_or_else(ApiError::not_found)?;
    let pause_lane = found.green_ink.pause_lane();
    let pin = pin_problem(&snapshot.roster, &key, &sleeper, now);
    let named = name.to_owned();
    let (checked, loadouts, deleted) = tokio::task::spawn_blocking(move || {
        let loadouts = loadout_problem(
            source.as_ref(),
            registry.as_ref(),
            &snapshot,
            (&key, &named),
            (&sleeper, author_may_read, now),
        );
        let deleted = ai6::deleted_mission_problem(registry.as_ref(), &key, &named, &sleeper);
        (sleeper, loadouts, deleted)
    })
    .await
    .map_err(|_| ApiError::internal())?;
    Ok(Defined {
        sleeper: checked,
        pause_lane,
        pin,
        loadouts,
        deleted: deleted.map_err(|_| ApiError::internal())?,
    })
}

/// Whether the person may read the loadout catalog (`config.read` on `config:loadout`).
async fn may_read_loadouts(gateway: &Gateway, person: &ai6::Person) -> Result<bool, ApiError> {
    crate::resource_action_allowed(
        gateway,
        person.clone(),
        "config:loadout".to_owned(),
        "config.read",
    )
    .await
}

/// `GET /v1/user/operations/{operation_id}/sleepers`: every Sleeper of the Operation, under
/// `mission.read`.
pub(crate) async fn list_sleepers(
    State(gateway): State<Gateway>,
    headers: HeaderMap,
    Path(operation_id): Path<String>,
) -> Result<Json<SleeperList>, ApiError> {
    let person = resolve_user(&gateway, bearer(&headers)?).await?;
    let operation = OperationId::new(operation_id).map_err(|_| ApiError::bad_request())?;
    authorize_operation_action(&gateway, person, &operation, "mission.read").await?;
    let source = gateway.roster.clone().ok_or_else(ApiError::unavailable)?;
    let registry = gateway.registry.clone().ok_or_else(ApiError::unavailable)?;
    let (key, now) = (operation.to_string(), unix_timestamp()? as i64);
    let sleepers = tokio::task::spawn_blocking(move || -> std::io::Result<Vec<SleeperView>> {
        let snapshot = source.load("").map_err(std::io::Error::other)?;
        let Ok(operation) = snapshot.roster.operation(&key) else {
            return Ok(Vec::new());
        };
        let filed = registry.filed_briefs(&key, usize::MAX)?;
        let limits = registry.limits();
        operation
            .sleepers
            .iter()
            .map(|(name, sleeper)| {
                let approval = registry.sleeper_authorization(&key, name)?;
                let authorization = match &approval {
                    Some(approval) if approval.fingerprint == sleeper.fingerprint() => {
                        SleeperAuthorization::Authorized
                    }
                    Some(_) => SleeperAuthorization::Changed,
                    None => SleeperAuthorization::Waiting,
                };
                let newest = filed
                    .iter()
                    .filter(|filed| {
                        filed.brief.source == ai6::SLEEPER_BRIEF_SOURCE
                            && filed
                                .brief
                                .data
                                .sleeper
                                .as_ref()
                                .is_some_and(|origin| origin.name == *name)
                    })
                    .max_by_key(|filed| {
                        filed.brief.provenance.as_ref().map_or(0, |p| p.received_at)
                    });
                let untaken = match newest {
                    Some(filed) if filed.state == ai6::BriefState::New => {
                        ai6::unplaced_reason(registry.as_ref(), &filed.brief)?
                    }
                    _ => None,
                };
                let last = newest.map(|filed| LastWindow {
                    window: ai6::window_of(&filed.brief).unwrap_or_default().to_owned(),
                    fired_at: filed.brief.provenance.as_ref().map(|p| p.received_at),
                    mission_id: filed.brief.key(),
                    handle: filed.brief.shown_handle(),
                    state: filed.state.to_string(),
                    reason: filed
                        .outcome
                        .as_ref()
                        .and_then(ai6::MissionOutcome::reason)
                        .map(str::to_owned)
                        .or(untaken),
                });
                let mark = approval.as_ref().and_then(|a| a.mark.as_ref());
                let deleted_mission = if sleeper.standing {
                    registry.deleted_standing_mission(&key, name)?
                } else {
                    None
                };
                Ok(SleeperView {
                    name: name.clone(),
                    title: sleeper.title.clone(),
                    trigger: if sleeper.on.is_some() {
                        SleeperTrigger::Event
                    } else {
                        SleeperTrigger::Schedule
                    },
                    schedule: sleeper.schedule.clone(),
                    on: sleeper.on.clone(),
                    agent: sleeper.agent.clone(),
                    role: sleeper.role.clone(),
                    stations: sleeper.stations.clone(),
                    standing: sleeper.standing,
                    resume: sleeper.resume,
                    enabled: !approval.as_ref().is_some_and(|a| a.disabled),
                    authorization,
                    authorized_by: approval.as_ref().map(|a| a.authorized_by.clone()),
                    next_window: sleeper.next_window(now, &limits.sleepers),
                    last,
                    not_fired: mark
                        .filter(|mark| !mark.settled)
                        .and_then(|m| m.why.clone()),
                    pin_problem: pin_problem(&snapshot.roster, &key, sleeper, now),
                    loadouts: sleeper.loadouts.clone(),
                    sweep: sleeper.sweep.clone(),
                    deleted_mission: deleted_mission.map(|mission| mission.handle),
                    loadout_problem: loadout_problem(
                        source.as_ref(),
                        registry.as_ref(),
                        &snapshot,
                        (&key, name),
                        (sleeper, true, now),
                    ),
                    run_now_waiting: approval.as_ref().is_some_and(|a| a.fire_request.is_some()),
                })
            })
            .collect()
    })
    .await
    .map_err(|_| ApiError::internal())?
    .map_err(|_| ApiError::internal())?;
    Ok(Json(SleeperList {
        operation_id: operation.to_string(),
        sleepers,
    }))
}

/// What the verbs share: the person, the Operation and its Registry, after `mission.control`.
async fn controlled(
    gateway: &Gateway,
    headers: &HeaderMap,
    operation_id: String,
    name: &str,
) -> Result<
    (
        ai6::Person,
        OperationId,
        std::sync::Arc<dyn RegistryBackend>,
    ),
    ApiError,
> {
    valid_name(name)?;
    let person = resolve_user(gateway, bearer(headers)?).await?;
    let operation = OperationId::new(operation_id).map_err(|_| ApiError::bad_request())?;
    authorize_operation_action(gateway, person.clone(), &operation, "mission.control").await?;
    let registry = gateway.registry.clone().ok_or_else(ApiError::unavailable)?;
    Ok((person, operation, registry))
}

fn record(
    person: &ai6::Person,
    operation: &OperationId,
    action: &str,
    target: String,
    at: f64,
) -> AuditRecord {
    AuditRecord {
        id: Uuid::new_v4().to_string(),
        actor: crate::actor_of(person),
        action: action.to_owned(),
        operation: operation.to_string(),
        resource: None,
        target,
        at,
    }
}

/// `POST /v1/user/operations/{operation_id}/sleepers/{name}/authorize`: approves the Sleeper as
/// its roster defines it now, under `mission.control`; editing it later withdraws this.
pub(crate) async fn authorize_sleeper(
    State(gateway): State<Gateway>,
    headers: HeaderMap,
    Path((operation_id, name)): Path<(String, String)>,
) -> Result<Json<SleeperState>, Refused> {
    let (person, operation, registry) = controlled(&gateway, &headers, operation_id, &name).await?;
    let may_read = may_read_loadouts(&gateway, &person).await?;
    let Defined {
        sleeper,
        pin,
        loadouts,
        deleted,
        ..
    } = defined(&gateway, &operation, &name, may_read).await?;
    if let Some(problem) = deleted.or(pin).or(loadouts) {
        return Err(refused(
            StatusCode::UNPROCESSABLE_ENTITY,
            format!("sleeper {name} {problem}"),
        ));
    }
    let at = unix_timestamp()?;
    let (store, key, sleeper_name, by) = (
        registry.clone(),
        operation.to_string(),
        name.clone(),
        crate::actor_of(&person),
    );
    tokio::task::spawn_blocking(move || {
        store.authorize_sleeper(&key, &sleeper_name, &sleeper, &by, at as i64)
    })
    .await
    .map_err(|_| ApiError::internal())?
    .map_err(|error| match error.kind() {
        std::io::ErrorKind::InvalidData | std::io::ErrorKind::InvalidInput => {
            ApiError::refused(StatusCode::UNPROCESSABLE_ENTITY, error.to_string())
        }
        _ => ApiError::internal(),
    })?;
    audit(
        registry,
        record(&person, &operation, "sleeper.authorize", name.clone(), at),
    )
    .await?;
    Ok(Json(SleeperState {
        operation_id: operation.to_string(),
        name,
        state: SleeperVerbState::Authorized,
    }))
}

/// `POST /v1/user/operations/{operation_id}/sleepers/{name}/revoke`: withdraws the approval,
/// under `mission.control`; 404 when it had none.
pub(crate) async fn revoke_sleeper(
    State(gateway): State<Gateway>,
    headers: HeaderMap,
    Path((operation_id, name)): Path<(String, String)>,
) -> Result<Json<SleeperState>, Refused> {
    let (person, operation, registry) = controlled(&gateway, &headers, operation_id, &name).await?;
    let at = unix_timestamp()?;
    let (store, key, sleeper_name) = (registry.clone(), operation.to_string(), name.clone());
    let had = tokio::task::spawn_blocking(move || store.revoke_sleeper(&key, &sleeper_name))
        .await
        .map_err(|_| ApiError::internal())?
        .map_err(|_| ApiError::internal())?;
    if !had {
        return Err(ApiError::not_found().into());
    }
    audit(
        registry,
        record(&person, &operation, "sleeper.revoke", name.clone(), at),
    )
    .await?;
    Ok(Json(SleeperState {
        operation_id: operation.to_string(),
        name,
        state: SleeperVerbState::Revoked,
    }))
}

/// `POST /v1/user/operations/{operation_id}/sleepers/{name}/renew`: gives a standing Sleeper whose
/// Mission was deleted a new one, under `mission.control`; 409 when its Mission was not deleted.
/// Its approval stays as it is, the deleted Mission's record too, and the next window that is due
/// is the new Mission's first run.
pub(crate) async fn renew_sleeper(
    State(gateway): State<Gateway>,
    headers: HeaderMap,
    Path((operation_id, name)): Path<(String, String)>,
) -> Result<Json<SleeperState>, Refused> {
    let (person, operation, registry) = controlled(&gateway, &headers, operation_id, &name).await?;
    let Defined { deleted, .. } = defined(&gateway, &operation, &name, false).await?;
    let not_deleted = || {
        refused(
            StatusCode::CONFLICT,
            format!("Sleeper {name} was not renewed: it has no standing Mission that was deleted"),
        )
    };
    if deleted.is_none() {
        return Err(not_deleted());
    }
    let at = unix_timestamp()?;
    let (store, key, sleeper_name, by) = (
        registry.clone(),
        operation.to_string(),
        name.clone(),
        crate::actor_of(&person),
    );
    let (person_of, operation_of) = (person.clone(), operation.clone());
    let renewed = tokio::task::spawn_blocking(move || {
        let Some(gone) = store.deleted_standing_mission(&key, &sleeper_name)? else {
            return Ok(None);
        };
        // Audited first: a renewal that cannot be recorded is not made. The new Mission has no
        // handle until it is.
        let target = format!("{sleeper_name} in place of {}", gone.handle);
        store.record_audit(&record(
            &person_of,
            &operation_of,
            "sleeper.renew",
            target,
            at,
        ))?;
        store.renew_standing_mission(&key, &sleeper_name, &by, at as i64)
    })
    .await
    .map_err(|_| ApiError::internal())?
    .map_err(|_: std::io::Error| ApiError::internal())?;
    if renewed.is_none() {
        return Err(not_deleted());
    }
    Ok(Json(SleeperState {
        operation_id: operation.to_string(),
        name,
        state: SleeperVerbState::Renewed,
    }))
}

/// `POST /v1/user/operations/{operation_id}/sleepers/{name}/fire`, body `{"supersede": bool}`:
/// runs the Sleeper now, outside its schedule, under `mission.control`. Only its current
/// definition and only while authorized; a disabled one may be run by hand. A standing Sleeper
/// with a Run in flight is refused (409, naming its Mission) unless `supersede` is set, which
/// ends that Run first. An open green ink decision holds the Mission even with `supersede`.
pub(crate) async fn fire_sleeper(
    State(gateway): State<Gateway>,
    headers: HeaderMap,
    Path((operation_id, name)): Path<(String, String)>,
    request: Option<Json<FireRequest>>,
) -> Result<(StatusCode, Json<SleeperFired>), Refused> {
    let supersede = request.is_some_and(|Json(request)| request.supersede);
    let (person, operation, registry) = controlled(&gateway, &headers, operation_id, &name).await?;
    let may_read = may_read_loadouts(&gateway, &person).await?;
    let Defined {
        sleeper,
        pause_lane,
        loadouts,
        ..
    } = defined(&gateway, &operation, &name, may_read).await?;
    if let Some(problem) = loadouts {
        return Err(refused(
            StatusCode::CONFLICT,
            format!("Sleeper {name} was not run: {problem}"),
        ));
    }
    let at = unix_timestamp()?;
    let (store, key, sleeper_name, by) = (
        registry.clone(),
        operation.to_string(),
        name.clone(),
        crate::actor_of(&person),
    );
    let ran = tokio::task::spawn_blocking(move || {
        ai6::run_sleeper_now(
            store.as_ref(),
            (&key, &sleeper_name, &sleeper),
            (&by, at as i64, supersede),
            "universal-exports",
            pause_lane,
        )
    })
    .await
    .map_err(|_| ApiError::internal())?
    .map_err(|_| ApiError::internal())?;
    let (status, state, window) = match ran {
        RunNow::Fired(window) => (StatusCode::OK, SleeperFiring::Fired, window),
        RunNow::Requested(window) => (StatusCode::ACCEPTED, SleeperFiring::Waiting, window),
        RunNow::Refused(reason) => {
            return Err(refused(
                StatusCode::CONFLICT,
                format!("Sleeper {name} was not run: {reason}"),
            ));
        }
    };
    let target = if supersede {
        format!("{name} {window} supersede")
    } else {
        format!("{name} {window}")
    };
    audit(
        registry,
        record(&person, &operation, "sleeper.fire", target, at),
    )
    .await?;
    Ok((
        status,
        Json(SleeperFired {
            operation_id: operation.to_string(),
            name,
            state,
            window,
        }),
    ))
}
