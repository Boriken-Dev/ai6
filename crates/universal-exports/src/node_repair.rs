//! People's way to repair a Station's host: its status, its log, and the repairs of
//! `ai6 theater repair`, through the gateway.
//!
//! * `POST /v1/user/stations/{id}/host/{status,logs,repair}` need `station.host` on `station:<id>`.
//!   The gateway holds no node key and never reaches the target: each is mailed to the active
//!   Headquarters Station (`GET /v1/station/host/next`, `POST /v1/station/host/{id}/result`), which
//!   asks the target's node and judges the verb by the repair profile in force. A verb the profile
//!   holds for a decision answers `202` with the request a person decides.
//! * `GET /v1/user/stations/{id}/host/requests` lists the requests for the Station (`station.host`).
//! * `POST /v1/user/stations/{id}/host/requests/{request}/decide` approves or refuses one; it needs
//!   `approval.decide` on `station:<id>`, and M is woken `repair_decided:<request>`.
//!
//! Every route audits before it acts.

use std::sync::Arc;
use std::time::Duration;

use ai6::AuditRecord;
use ai6::RegistryBackend;
use ai6::directorates::registry::repair_requests::{
    Decided, RepairRequest, RepairRequestStore as _,
};
use ai6::station::node::host::{Ask, HostAnswer, HostRequest, LogRead};
use ai6::wire::refusal::Refusal;
use axum::Json;
use axum::body::{Body, Bytes};
use axum::extract::{Extension, Path, Query, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::relay::{MailBody, Relay, RelayError, Waiting};
use crate::station_auth::StationCaller;
use crate::stations_pairing::{authorize_relay, resolve_target};
use crate::{
    ApiError, Gateway, actor_of, authorize_resource_action, bearer, resolve_user, unix_timestamp,
};

/// The start of a Headquarters Station's post.
const POST: &str = "host:";

/// The kind of mail a request is, and the kind its answer is.
const REQUEST_KIND: &str = "host";
const ANSWER_KIND: &str = "host_answer";

/// What a person's ask audits as, on the Station whose host it is for.
const ASK_ACTION: &str = "station.host.ask";

/// The Station that takes the requests for a Headquarters of ID `station`.
fn post_of(station: &str) -> String {
    format!("{POST}{station}")
}

/// The requests this gateway has mailed and waits for.
#[derive(Default)]
pub(crate) struct HostActs {
    waiting: Waiting,
}

impl HostActs {
    /// Mails `request` and waits up to `wait` for the answer; `None` when too many wait or
    /// Headquarters did not answer in time.
    async fn ask(
        &self,
        relay: &Arc<Relay>,
        request: HostRequest,
        most: ai6::Limit,
        wait: Duration,
    ) -> Option<HostAnswer> {
        let _slot = self.waiting.admit(most)?;
        let id = request.id.clone();
        let post = post_of(&request.station);
        let body = MailBody::Host { request };
        match relay
            .ask_as(&id, &post, &body, most.or_max(), &[ANSWER_KIND], wait)
            .await
        {
            Ok(MailBody::HostAnswer { answer }) => Some(answer),
            Ok(_) => None,
            Err(RelayError::Timeout | RelayError::Full) => None,
            Err(error) => {
                tracing::warn!("a host request cannot be mailed: {error}");
                None
            }
        }
    }
}

/// What a person's repair asks.
#[derive(Debug, Clone, PartialEq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct RepairBody {
    /// What to do: `{"verb": "restart"}`, `{"verb": "install", "release": …}`.
    pub ask: Ask,
    /// Why; a verb that waits for a decision is asked with one.
    #[serde(default)]
    pub reason: String,
    /// The request a person approved for exactly this ask.
    #[serde(default)]
    pub request: Option<String>,
}

/// What a person asks for the Station's log.
#[derive(Debug, Clone, Default, PartialEq, Deserialize, Serialize)]
#[serde(default, deny_unknown_fields)]
pub struct LogsBody {
    /// How many lines, the end of the log.
    pub lines: Option<u32>,
}

/// What a person decides.
#[derive(Debug, Clone, PartialEq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct DecideBody {
    /// Approve it, or refuse it.
    pub approve: bool,
    /// What the person says with it.
    #[serde(default)]
    pub note: Option<String>,
}

/// The requests for one Station's host.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct HostRequestsView {
    /// The Station.
    pub station: String,
    /// Its requests, oldest first, each in the state it stands in now.
    pub requests: Vec<RepairRequest>,
}

fn registry_of(gateway: &Gateway) -> Result<Arc<dyn RegistryBackend>, ApiError> {
    gateway.registry.clone().ok_or_else(ApiError::unavailable)
}

async fn blocking<T: Send + 'static>(
    work: impl FnOnce() -> std::io::Result<T> + Send + 'static,
) -> Result<T, ApiError> {
    tokio::task::spawn_blocking(work)
        .await
        .map_err(|_| ApiError::internal())?
        .map_err(|_| ApiError::internal())
}

async fn audit(
    gateway: &Gateway,
    person: &ai6::Person,
    station: &str,
    action: &str,
    target: &str,
) -> Result<(), ApiError> {
    let registry = registry_of(gateway)?;
    let record = AuditRecord {
        id: format!("host-{}", Uuid::new_v4().simple()),
        actor: actor_of(person),
        action: action.to_owned(),
        operation: String::new(),
        resource: Some(format!("station:{station}")),
        target: ai6::bounds::one_line_cut(target, gateway.config.unex().text.roster_target_bytes),
        at: unix_timestamp()?,
    };
    blocking(move || registry.record_audit(&record)).await
}

/// The person `headers` names, once they hold `action` on `station:<id>`.
async fn person_with(
    gateway: &Gateway,
    headers: &HeaderMap,
    station: &str,
    action: &'static str,
) -> Result<ai6::Person, ApiError> {
    let person = resolve_user(gateway, bearer(headers)?).await?;
    authorize_resource_action(
        gateway,
        person.clone(),
        format!("station:{station}"),
        action,
    )
    .await?;
    if !ai6::ConfigScope::is_plain(station) {
        return Err(ApiError::bad_request());
    }
    Ok(person)
}

async fn ensure_known(gateway: &Gateway, station: &str) -> Result<(), ApiError> {
    let registry = registry_of(gateway)?;
    let wanted = station.to_owned();
    let known = blocking(move || {
        Ok(registry
            .stations(Duration::MAX)?
            .iter()
            .any(|held| held.station() == wanted))
    })
    .await?;
    if known {
        Ok(())
    } else {
        Err(ApiError::not_found())
    }
}

fn refusal(reason: impl Into<String>) -> Json<Refusal> {
    Json(Refusal {
        error: Some(reason.into()),
    })
}

/// Mails `ask` for `station`'s host to the active Headquarters and relays its answer.
async fn relayed(
    gateway: &Gateway,
    headers: &HeaderMap,
    station: String,
    ask: Ask,
    reason: String,
    request: Option<String>,
) -> Result<Response, ApiError> {
    let person = person_with(gateway, headers, &station, "station.host").await?;
    ask.check()
        .map_err(|reason| ApiError::refused(StatusCode::BAD_REQUEST, reason))?;
    ensure_known(gateway, &station).await?;
    let headquarters = resolve_target(gateway, None, None).await?;
    let detail = format!("verb={} args={}", ask.verb(), ask.args().join(" "));
    audit(gateway, &person, &station, ASK_ACTION, &detail).await?;
    let limits = gateway.config.unex().gateway.clone();
    let relay = gateway.relay().ok_or_else(ApiError::unavailable)?;
    let request = HostRequest {
        id: Uuid::new_v4().to_string(),
        station: headquarters,
        target: station,
        actor: format!("person:{}", person.id),
        ask,
        reason,
        request,
    };
    let answer = gateway
        .host_acts
        .ask(
            relay,
            request,
            limits.host_acts_waiting,
            limits.host_act_wait.0,
        )
        .await;
    let Some(answer) = answer else {
        return Ok((
            StatusCode::GATEWAY_TIMEOUT,
            refusal("Headquarters did not answer the request for the Station's host in time"),
        )
            .into_response());
    };
    let code = StatusCode::from_u16(answer.status).unwrap_or(StatusCode::BAD_GATEWAY);
    Ok(match (code.is_success(), answer.outcome, answer.error) {
        (true, Some(outcome), _) => (code, Json(outcome)).into_response(),
        (_, Some(outcome), _) => (code, Json(outcome)).into_response(),
        (_, None, error) => (
            code,
            refusal(
                error.unwrap_or_else(|| "the request for the Station's host failed".to_owned()),
            ),
        )
            .into_response(),
    })
}

/// `POST /v1/user/stations/{station_id}/host/status`: the Station's status, read on its host.
pub(crate) async fn status(
    State(gateway): State<Gateway>,
    headers: HeaderMap,
    Path(station): Path<String>,
) -> Result<Response, ApiError> {
    relayed(
        &gateway,
        &headers,
        station,
        Ask::Status,
        String::new(),
        None,
    )
    .await
}

/// `POST /v1/user/stations/{station_id}/host/logs`: the end of the Station's log. The body may be
/// `{"lines": N}`.
pub(crate) async fn logs(
    State(gateway): State<Gateway>,
    headers: HeaderMap,
    Path(station): Path<String>,
    body: Bytes,
) -> Result<Response, ApiError> {
    let body: LogsBody = if body.iter().all(u8::is_ascii_whitespace) {
        LogsBody::default()
    } else {
        serde_json::from_slice(&body).map_err(|_| ApiError::bad_request())?
    };
    let mut read = LogRead::default();
    read.lines = body.lines;
    relayed(
        &gateway,
        &headers,
        station,
        Ask::Logs(read),
        String::new(),
        None,
    )
    .await
}

/// `POST /v1/user/stations/{station_id}/host/repair`: `{"ask": {"verb": …}, "reason": …,
/// "request": …}`. `200` with the outcome when it ran, `202` with the request a person decides
/// when the profile holds it, `403` when the profile does not allow it.
pub(crate) async fn repair(
    State(gateway): State<Gateway>,
    headers: HeaderMap,
    Path(station): Path<String>,
    Json(body): Json<RepairBody>,
) -> Result<Response, ApiError> {
    relayed(
        &gateway,
        &headers,
        station,
        body.ask,
        body.reason,
        body.request,
    )
    .await
}

/// `GET /v1/user/stations/{station_id}/host/requests`: the requests for a decision on the
/// Station's host. Needs `station.host`.
pub(crate) async fn requests(
    State(gateway): State<Gateway>,
    headers: HeaderMap,
    Path(station): Path<String>,
) -> Result<Json<HostRequestsView>, ApiError> {
    person_with(&gateway, &headers, &station, "station.host").await?;
    let registry = registry_of(&gateway)?;
    let wanted = station.clone();
    let now = unix_timestamp()?;
    let held = blocking(move || {
        Ok(registry
            .repair_requests()?
            .into_iter()
            .filter(|request| request.station == wanted)
            .map(|mut request| {
                request.state = request.state_at(now);
                request
            })
            .collect::<Vec<_>>())
    })
    .await?;
    Ok(Json(HostRequestsView {
        station,
        requests: held,
    }))
}

/// `POST /v1/user/stations/{station_id}/host/requests/{request}/decide`: `{"approve": true}`.
/// Needs `approval.decide` and `station.host`, both on the Station: the one who decides what runs
/// on a host is one who may reach it. Nobody decides their own request. The decision is audited
/// first, covers exactly the arguments asked, and is used once; M is woken
/// `repair_decided:<request>`.
pub(crate) async fn decide(
    State(gateway): State<Gateway>,
    headers: HeaderMap,
    Path((station, id)): Path<(String, String)>,
    Json(body): Json<DecideBody>,
) -> Result<Response, ApiError> {
    person_with(&gateway, &headers, &station, "station.host").await?;
    let person = person_with(&gateway, &headers, &station, "approval.decide").await?;
    if id.is_empty() || id.len() > 128 || !id.chars().all(|c| c.is_ascii_alphanumeric() || c == '-')
    {
        return Err(ApiError::bad_request());
    }
    let registry = registry_of(&gateway)?;
    let (reading, wanted) = (Arc::clone(&registry), id.clone());
    let held = blocking(move || reading.repair_request(&wanted)).await?;
    match held {
        Some(request) if request.station == station => {}
        _ => return Err(ApiError::not_found()),
    }
    let by = format!("person:{}", person.id);
    let mut record = ai6::station::node::host::decision_record(&station, &by, &id, body.approve);
    record.actor = actor_of(&person);
    let writing = Arc::clone(&registry);
    blocking(move || writing.record_audit(&record)).await?;
    let now = unix_timestamp()?;
    let (deciding, wanted, note) = (Arc::clone(&registry), id.clone(), body.note.clone());
    let decision = {
        let by = by.clone();
        blocking(move || {
            deciding.decide_repair_request(&wanted, &by, body.approve, note.as_deref(), now)
        })
        .await?
    };
    match decision {
        Decided::Done(request) => {
            // M is told so it can ask again; a refusal or a lapse of the wake does not undo the
            // decision, which stands in the Registry.
            let waking = Arc::clone(&registry);
            let note = format!("repair_decided:{id}");
            let _ = blocking(move || {
                waking
                    .request_charge_wake("m", &by, &note)
                    .map(|_| ())
                    .or(Ok(()))
            })
            .await;
            Ok((StatusCode::OK, Json(*request)).into_response())
        }
        Decided::Unknown => Err(ApiError::not_found()),
        Decided::OwnRequest => Ok((
            StatusCode::FORBIDDEN,
            refusal("nobody decides their own request: another person with `approval.decide` does"),
        )
            .into_response()),
        Decided::Closed(state) => Ok((
            StatusCode::CONFLICT,
            refusal(format!("the request is {state}: it takes no decision")),
        )
            .into_response()),
        _ => Err(ApiError::internal()),
    }
}

#[derive(Deserialize)]
pub(crate) struct NextQuery {
    station: Option<String>,
    wait_ms: Option<u64>,
}

/// `GET /v1/station/host/next?station=&wait_ms=`: the oldest request for `station`, which is the
/// Headquarters Station, or `204` when none comes within `wait_ms`.
pub(crate) async fn next(
    State(gateway): State<Gateway>,
    headers: HeaderMap,
    Extension(caller): Extension<StationCaller>,
    Query(query): Query<NextQuery>,
) -> Result<Response, ApiError> {
    gateway
        .authenticate_station(bearer(&headers)?)
        .map_err(|_| ApiError::unauthorized())?;
    let station = query.station.ok_or_else(ApiError::bad_request)?;
    authorize_relay(&gateway, &caller, &station)?;
    if !ai6::ConfigScope::is_plain(&station) {
        return Err(ApiError::bad_request());
    }
    let most = crate::moneypenny::gateway_limits(&gateway).max_wait.0;
    let wait = Duration::from_millis(query.wait_ms.unwrap_or_default()).min(most);
    let relay = gateway.relay().ok_or_else(ApiError::unavailable)?;
    let taken = relay
        .take(&post_of(&station), &[REQUEST_KIND], wait)
        .await
        .map_err(|error| {
            tracing::warn!("a host request cannot be taken: {error}");
            ApiError::unavailable()
        })?;
    Ok(match taken.map(|delivered| delivered.body) {
        Some(MailBody::Host { request }) => Json(request).into_response(),
        _ => StatusCode::NO_CONTENT.into_response(),
    })
}

/// `POST /v1/station/host/{id}/result`: the Station's answer to request `id`; `404` when nobody
/// waits for it any more.
pub(crate) async fn result(
    State(gateway): State<Gateway>,
    headers: HeaderMap,
    Extension(caller): Extension<StationCaller>,
    Path(id): Path<String>,
    body: Body,
) -> Result<StatusCode, ApiError> {
    gateway
        .authenticate_station(bearer(&headers)?)
        .map_err(|_| ApiError::unauthorized())?;
    let most = crate::moneypenny::gateway_limits(&gateway).source_answer_bytes;
    let bytes = axum::body::to_bytes(body, most.or_max())
        .await
        .map_err(|_| ApiError::payload_too_large())?;
    let answer: HostAnswer = serde_json::from_slice(&bytes).map_err(|_| ApiError::bad_request())?;
    authorize_relay(&gateway, &caller, &answer.station_id)?;
    if id != answer.id {
        return Err(ApiError::forbidden());
    }
    let relay = gateway.relay().ok_or_else(ApiError::unavailable)?;
    relay
        .answer(&id, &MailBody::HostAnswer { answer })
        .await
        .map_err(|error| {
            tracing::warn!("a host answer cannot be mailed: {error}");
            ApiError::unavailable()
        })?;
    Ok(StatusCode::NO_CONTENT)
}

#[cfg(test)]
mod tests;
