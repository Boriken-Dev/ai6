//! Operator peer-pairing routes (`/v1/user/stations/pairing/*`) and Station relay channels
//! (`/v1/station/pairing/*`).
//!
//! Universal Exports holds no Station peer key or pairing desk: authorized `station.enroll`
//! requests target the named Station (or the active Headquarters Station when omitted) over the
//! Station-to-gateway long-poll channel. Invitation secrets and pairing PINs returned by
//! `invite` / `pin` or sent to `submit` never enter audit logs or Moneypenny's chat tools.

use std::collections::BTreeMap;
use std::io;
use std::sync::Arc;
use std::time::Duration;

use ai6::directorates::registry::backend::RegistryBackend;
use ai6::directorates::registry::factors::FactorChange;
use ai6::wire::pairing::{ApproveBody, DeviceBody, InviteBody, SubmitBody};
use ai6::wire::refusal::Refusal;
use ai6::{
    AuditRecord, ConfigScope, PairingAction, PairingAnswer, PairingInviteRequest, PairingReply,
    PairingRequest, PairingSubmitRequest, UnexPairingLimits,
};
use axum::Json;
use axum::body::{Body, Bytes};
use axum::extract::{Extension, Path, Query, State};
use axum::http::{HeaderMap, HeaderValue, StatusCode, header::CACHE_CONTROL};
use axum::response::{IntoResponse, Response};
use serde::{Deserialize, Serialize};

use crate::relay::{MailBody, Relay, RelayError};
use crate::station_auth::StationCaller;
use crate::{ApiError, Gateway, bearer, resolve_user, resource_action_allowed};

/// The family of the one document that says which requests wait for an answer, whichever gateway
/// each came from.
const OPEN_FAMILY: &str = "pairing-open";
const OPEN_KEY: &str = "waiting";

/// The kind of mail a request is, and the kind its answer is.
const REQUEST_KIND: &str = "pairing";
const ANSWER_KIND: &str = "pairing_answer";

/// Seconds a request stays in the document past its wait, for a gateway that stopped before it
/// could take its request out.
const OPEN_GRACE: f64 = 10.0;

/// The post of the requests for `station`.
fn post_of(station: &str) -> String {
    format!("pairing:{station}")
}

/// The pairing requests waiting for an answer, in the Registry, so the bounds on them hold for
/// the site and not for one gateway. It holds who asked and of which Station, never a secret.
#[derive(Debug, Default, Serialize, Deserialize)]
struct Open {
    waiting: BTreeMap<String, Entry>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct Entry {
    station: String,
    person: String,
    action: String,
    /// Whether the Station took the request: only then is its answer accepted.
    delivered: bool,
    /// When the entry is dropped if nobody took it out, in Unix seconds.
    expires: f64,
}

impl Open {
    /// Drops the entries past their time, and says whether any was.
    fn prune(&mut self, now: f64) -> bool {
        let before = self.waiting.len();
        self.waiting.retain(|_, entry| entry.expires > now);
        self.waiting.len() != before
    }
}

/// Runs `change` on the document of waiting requests as one step in the Registry, from what is
/// held there now: it answers what to return and whether the document changed. The document is
/// the Registry's alone to keep; a gateway keeps no copy.
async fn with_open<T: Send + 'static>(
    relay: &Relay,
    registry: Arc<dyn RegistryBackend>,
    mut change: impl FnMut(&mut Open) -> (T, bool) + Send + 'static,
) -> io::Result<T> {
    relay.stats().write();
    tokio::task::spawn_blocking(move || {
        let mut outcome = None;
        registry.factor_update(OPEN_FAMILY, OPEN_KEY, &mut |held| {
            let mut open: Open = held
                .and_then(|text| serde_json::from_str(text).ok())
                .unwrap_or_default();
            let (value, changed) = change(&mut open);
            outcome = Some(value);
            if !changed {
                return Ok(FactorChange::Keep);
            }
            if open.waiting.is_empty() {
                return Ok(FactorChange::Remove);
            }
            serde_json::to_string(&open)
                .map(FactorChange::Put)
                .map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error))
        })?;
        outcome.ok_or_else(|| io::Error::other("the change did not run"))
    })
    .await
    .map_err(io::Error::other)?
}

fn action_label(action: &PairingAction) -> &'static str {
    match action {
        PairingAction::Status => "status",
        PairingAction::Invite(_) => "invite",
        PairingAction::ShowPin => "pin.show",
        PairingAction::ClearPin => "pin.clear",
        PairingAction::SubmitCode(_) => "pin.submit",
        PairingAction::Device { .. } => "device.inspect",
        PairingAction::Approve { .. } => "device.approve",
        PairingAction::Deny { .. } => "device.deny",
    }
}

/// The invitation or the peer a Station's reply is about.
fn subject_id(reply: &PairingReply) -> Option<&str> {
    match reply {
        PairingReply::Invitation(invitation) => Some(&invitation.id),
        PairingReply::Device(device) => Some(&device.id),
        PairingReply::Status(_) | PairingReply::Pin(_) | PairingReply::Submitted(_) => None,
    }
}

/// `reply`'s body alone, as the caller of a pairing route reads it.
fn reply_body(code: StatusCode, reply: Option<PairingReply>) -> Response {
    match reply {
        Some(PairingReply::Status(body)) => (code, Json(body)).into_response(),
        Some(PairingReply::Invitation(body)) => (code, Json(body)).into_response(),
        Some(PairingReply::Pin(body)) => (code, Json(body)).into_response(),
        Some(PairingReply::Submitted(body)) => (code, Json(body)).into_response(),
        Some(PairingReply::Device(body)) => (code, Json(body)).into_response(),
        None => (code, Json(())).into_response(),
    }
}

fn result_audit_target(action: &str, answer: &PairingAnswer) -> String {
    let id = &answer.id;
    let status = answer.status;
    if !(200..300).contains(&status) {
        return format!("id={id} {action} status={status} refused");
    }
    let Some(payload) = answer.payload.as_ref() else {
        return format!("id={id} {action} status={status}");
    };
    match action {
        "invite" => {
            if let Some(invitation) = subject_id(payload) {
                format!("id={id} {action} status={status} invitation={invitation}")
            } else {
                format!("id={id} {action} status={status}")
            }
        }
        "device.inspect" | "device.approve" | "device.deny" => {
            if let Some(peer) = subject_id(payload) {
                format!("id={id} {action} status={status} peer={peer}")
            } else {
                format!("id={id} {action} status={status}")
            }
        }
        _ => format!("id={id} {action} status={status}"),
    }
}

enum AskError {
    StationFull,
    PersonFull,
    Timeout,
    /// The Registry cannot carry the request, so it is not asked.
    Unavailable,
}

/// Takes the operator's request out of the Registry when its caller stops waiting without an
/// answer (its time ran out, or it was dropped): its place among the waiting, and the request
/// itself when no Station took it.
struct Pending {
    relay: Arc<Relay>,
    registry: Arc<dyn RegistryBackend>,
    id: String,
    armed: bool,
}

impl Drop for Pending {
    fn drop(&mut self) {
        if !self.armed {
            return;
        }
        let Ok(runtime) = tokio::runtime::Handle::try_current() else {
            return;
        };
        let (relay, registry, id) = (
            Arc::clone(&self.relay),
            Arc::clone(&self.registry),
            std::mem::take(&mut self.id),
        );
        // A failure leaves both to expire.
        drop(runtime.spawn(async move {
            let gone = id.clone();
            let _ = with_open(&relay, registry, move |open| {
                ((), open.waiting.remove(&gone).is_some())
            })
            .await;
            let _ = relay.withdraw(&id).await;
        }));
    }
}

/// Pairing requests: the waiting ones are in the Registry, the requests and answers are mail.
#[derive(Default)]
pub(crate) struct StationPairing;

impl StationPairing {
    /// Mails `request` to its Station and waits for the answer, which may come back through any
    /// gateway. At most `limits.pending_per_station` requests wait for one Station and
    /// `limits.pending_per_person` for one person, counted over every gateway.
    async fn ask(
        &self,
        gateway: &Gateway,
        request: PairingRequest,
        person_id: &str,
        limits: &UnexPairingLimits,
    ) -> Result<PairingAnswer, AskError> {
        let (Some(relay), Some(registry)) = (gateway.relay(), gateway.registry.clone()) else {
            return Err(AskError::Unavailable);
        };
        let id = request.id.clone();
        let now = crate::unix_timestamp().map_err(|_| AskError::Unavailable)?;
        let entry = Entry {
            station: request.station.clone(),
            person: person_id.to_owned(),
            action: action_label(&request.action).to_owned(),
            delivered: false,
            expires: now + limits.wait.0.as_secs_f64() + OPEN_GRACE,
        };
        let (station_most, person_most) = (limits.pending_per_station, limits.pending_per_person);
        let admitted = {
            let (id, entry) = (id.clone(), entry.clone());
            with_open(relay, registry.clone(), move |open| {
                let pruned = open.prune(now);
                let station_waiting = open
                    .waiting
                    .values()
                    .filter(|waiting| waiting.station == entry.station)
                    .count();
                if !station_most.allows(station_waiting + 1) {
                    return (Err(AskError::StationFull), pruned);
                }
                let person_waiting = open
                    .waiting
                    .values()
                    .filter(|waiting| waiting.person == entry.person)
                    .count();
                if !person_most.allows(person_waiting + 1) {
                    return (Err(AskError::PersonFull), pruned);
                }
                open.waiting.insert(id.clone(), entry.clone());
                (Ok(()), true)
            })
            .await
        };
        match admitted {
            Ok(Ok(())) => {}
            Ok(Err(refused)) => return Err(refused),
            Err(error) => {
                tracing::warn!("a pairing request cannot be kept in the Registry: {error}");
                return Err(AskError::Unavailable);
            }
        }
        let mut pending = Pending {
            relay: Arc::clone(relay),
            registry,
            id: id.clone(),
            armed: true,
        };
        let station = request.station.clone();
        let body = MailBody::Pairing { request };
        if let Err(error) = relay
            .send_as(&id, &post_of(&station), &body, usize::MAX)
            .await
        {
            tracing::warn!("a pairing request cannot be mailed: {error}");
            return Err(match error {
                RelayError::Full => AskError::StationFull,
                _ => AskError::Unavailable,
            });
        }
        match relay.wait_answer(&id, &[ANSWER_KIND], limits.wait.0).await {
            Ok(Some(MailBody::PairingAnswer { answer })) => {
                // The answer took the request's place among the waiting when it was accepted.
                pending.armed = false;
                Ok(answer)
            }
            Ok(_) => Err(AskError::Timeout),
            Err(error) => {
                tracing::warn!("a pairing answer cannot be awaited: {error}");
                Err(AskError::Unavailable)
            }
        }
    }

    /// The next request for `station`, waiting up to `wait` for one. It is marked as handed over
    /// before it is returned, so the Station's answer is accepted; a request whose caller gave
    /// up is left behind.
    async fn take(
        &self,
        gateway: &Gateway,
        station: &str,
        wait: Duration,
    ) -> Result<Option<PairingRequest>, ApiError> {
        let (Some(relay), Some(registry)) = (gateway.relay(), gateway.registry.clone()) else {
            return Err(ApiError::unavailable());
        };
        let post = post_of(station);
        let deadline = tokio::time::Instant::now() + wait;
        loop {
            let left = deadline.saturating_duration_since(tokio::time::Instant::now());
            let taken = relay
                .take(&post, &[REQUEST_KIND], left)
                .await
                .map_err(|error| {
                    tracing::warn!("a pairing request cannot be taken: {error}");
                    ApiError::unavailable()
                })?;
            let Some(MailBody::Pairing { request }) = taken.map(|delivered| delivered.body) else {
                return Ok(None);
            };
            let (id, wanted) = (request.id.clone(), station.to_owned());
            let delivered = with_open(relay, registry.clone(), move |open| {
                match open.waiting.get_mut(&id) {
                    Some(entry) if entry.station == wanted => {
                        entry.delivered = true;
                        (true, true)
                    }
                    _ => (false, false),
                }
            })
            .await
            .map_err(|error| {
                tracing::warn!("a pairing request cannot be marked handed over: {error}");
                ApiError::unavailable()
            })?;
            if delivered {
                return Ok(Some(request));
            }
        }
    }

    /// The action of the handed-over request `answer` answers, once `answer` comes from the Station
    /// it was handed to.
    async fn admits_answer(
        &self,
        gateway: &Gateway,
        answer: &PairingAnswer,
    ) -> Result<String, ApiError> {
        let registry = gateway.registry.clone().ok_or_else(ApiError::unavailable)?;
        if let Some(relay) = gateway.relay() {
            relay.stats().read();
        }
        let id = answer.id.clone();
        let held = tokio::task::spawn_blocking(move || registry.factor_get(OPEN_FAMILY, OPEN_KEY))
            .await
            .map_err(|_| ApiError::internal())?
            .map_err(|_| ApiError::unavailable())?;
        let entry = held
            .and_then(|text| serde_json::from_str::<Open>(&text).ok())
            .and_then(|mut open| open.waiting.remove(&id))
            .ok_or_else(ApiError::not_found)?;
        if entry.station != answer.station_id || !entry.delivered {
            return Err(ApiError::forbidden());
        }
        Ok(entry.action)
    }

    /// Takes `answer`'s request out of the waiting, and sends the answer to its caller. Of any
    /// number of answers to one request, at any gateways, one is sent. False when no request
    /// waits for it.
    async fn answer(&self, gateway: &Gateway, answer: PairingAnswer) -> Result<bool, ApiError> {
        let (Some(relay), Some(registry)) = (gateway.relay(), gateway.registry.clone()) else {
            return Err(ApiError::unavailable());
        };
        let (id, station) = (answer.id.clone(), answer.station_id.clone());
        let claimed = with_open(relay, registry, move |open| {
            let ours = open
                .waiting
                .get(&id)
                .is_some_and(|entry| entry.delivered && entry.station == station);
            if ours {
                open.waiting.remove(&id);
            }
            (ours, ours)
        })
        .await
        .map_err(|error| {
            tracing::warn!("a pairing answer cannot be claimed: {error}");
            ApiError::unavailable()
        })?;
        if !claimed {
            return Ok(false);
        }
        let id = answer.id.clone();
        relay
            .answer(&id, &MailBody::PairingAnswer { answer })
            .await
            .map_err(|error| {
                tracing::warn!("a pairing answer cannot be mailed: {error}");
                ApiError::unavailable()
            })?;
        Ok(true)
    }
}

#[derive(Deserialize, Default)]
pub(crate) struct StationSelectQuery {
    station: Option<String>,
}

#[derive(Deserialize, Default)]
#[serde(default, deny_unknown_fields)]
pub(crate) struct StationBody {
    station_id: Option<String>,
}

pub(crate) async fn resolve_target(
    gateway: &Gateway,
    query_station: Option<&str>,
    body_station: Option<&str>,
) -> Result<String, ApiError> {
    let explicit = match (query_station, body_station) {
        (Some(left), Some(right)) if left != right => return Err(ApiError::bad_request()),
        (Some(station), _) | (None, Some(station)) => Some(station),
        (None, None) => None,
    };
    if let Some(station) = explicit {
        if !ConfigScope::is_plain(station) {
            return Err(ApiError::bad_request());
        }
        return Ok(station.to_owned());
    }
    let registry = gateway.registry.clone().ok_or_else(ApiError::unavailable)?;
    let now = crate::unix_timestamp()?;
    let lease = tokio::task::spawn_blocking(move || registry.headquarters())
        .await
        .map_err(|_| ApiError::internal())?
        .map_err(|_| ApiError::internal())?;
    match lease {
        Some(lease) if lease.expires() > now => Ok(lease.station().to_owned()),
        _ => Err(ApiError::refused(
            StatusCode::SERVICE_UNAVAILABLE,
            "no Headquarters Station is active; name ?station=ID or start Headquarters".to_owned(),
        )),
    }
}

async fn write_audit(
    gateway: &Gateway,
    actor: String,
    station_id: &str,
    action: &str,
    target: &str,
) -> Result<(), ApiError> {
    let registry = gateway.registry.clone().ok_or_else(ApiError::unavailable)?;
    let record = AuditRecord {
        id: format!("station-enroll-{}", uuid::Uuid::new_v4().simple()),
        actor,
        action: action.to_owned(),
        operation: String::new(),
        resource: Some(format!("station:{station_id}")),
        target: ai6::bounds::one_line_cut(target, gateway.config.unex().text.roster_target_bytes),
        at: crate::unix_timestamp()?,
    };
    tokio::task::spawn_blocking(move || registry.record_audit(&record))
        .await
        .map_err(|_| ApiError::internal())?
        .map_err(|_| ApiError::internal())
}

async fn ensure_station_fresh(gateway: &Gateway, station: &str) -> Result<(), ApiError> {
    let registry = gateway.registry.clone().ok_or_else(ApiError::unavailable)?;
    let wanted = station.to_owned();
    let (known, fresh) = tokio::task::spawn_blocking(move || {
        let fresh_window = registry.limits().stations.gone_dark_after.0;
        let known = registry
            .stations(Duration::MAX)?
            .into_iter()
            .any(|entry| entry.station() == wanted);
        if !known {
            return Ok::<_, std::io::Error>((false, false));
        }
        let fresh = registry
            .stations(fresh_window)?
            .into_iter()
            .any(|entry| entry.station() == wanted);
        Ok((true, fresh))
    })
    .await
    .map_err(|_| ApiError::internal())?
    .map_err(|_| ApiError::internal())?;
    if !known {
        return Err(ApiError::refused(
            StatusCode::NOT_FOUND,
            format!("Station {station} is not in the Registry"),
        ));
    }
    if !fresh {
        return Err(ApiError::refused(
            StatusCode::CONFLICT,
            format!("Station {station} has not checked in recently"),
        ));
    }
    Ok(())
}

async fn authorize_enroll(
    gateway: &Gateway,
    headers: &HeaderMap,
    query_station: Option<&str>,
    body_station: Option<&str>,
    audit_target: &str,
) -> Result<(String, String), ApiError> {
    let person = resolve_user(gateway, bearer(headers)?).await?;
    let station_id = resolve_target(gateway, query_station, body_station).await?;
    let resource = format!("station:{station_id}");
    if !resource_action_allowed(gateway, person.clone(), resource.clone(), "station.enroll").await?
    {
        let _ = write_audit(
            gateway,
            crate::actor_of(&person),
            &station_id,
            "station.enroll.refused",
            audit_target,
        )
        .await;
        return Err(ApiError::refused(
            StatusCode::FORBIDDEN,
            format!("this needs station.enroll on {resource}"),
        ));
    }
    ensure_station_fresh(gateway, &station_id).await?;
    write_audit(
        gateway,
        crate::actor_of(&person),
        &station_id,
        "station.enroll",
        audit_target,
    )
    .await?;
    Ok((station_id, person.id))
}

/// The body of a refusal that gives its reason.
fn refusal(reason: impl Into<String>) -> Json<Refusal> {
    Json(Refusal {
        error: Some(reason.into()),
    })
}

fn no_store(response: impl IntoResponse) -> Response {
    let mut response = response.into_response();
    response
        .headers_mut()
        .insert(CACHE_CONTROL, HeaderValue::from_static("no-store"));
    response
}

async fn relay(
    gateway: &Gateway,
    station_id: String,
    person_id: String,
    action: PairingAction,
) -> Result<Response, ApiError> {
    let limits = gateway.config.unex().pairing.clone();
    let status_only = matches!(&action, PairingAction::Status);
    let request = PairingRequest {
        id: uuid::Uuid::new_v4().to_string(),
        station: station_id,
        actor: Some(person_id.clone()),
        action,
    };
    let answer = match gateway
        .pairing
        .ask(gateway, request, &person_id, &limits)
        .await
    {
        Ok(answer) => answer,
        Err(AskError::StationFull) => {
            return Ok((
                StatusCode::TOO_MANY_REQUESTS,
                refusal("too many pairing requests are already waiting for this Station"),
            )
                .into_response());
        }
        Err(AskError::PersonFull) => {
            return Ok((
                StatusCode::TOO_MANY_REQUESTS,
                refusal("too many pairing requests are already waiting for this person"),
            )
                .into_response());
        }
        Err(AskError::Timeout) => {
            return Ok((
                StatusCode::GATEWAY_TIMEOUT,
                refusal("the Station did not answer the pairing request in time"),
            )
                .into_response());
        }
        Err(AskError::Unavailable) => return Err(ApiError::unavailable()),
    };
    // This route is also read by Moneypenny. Accept only the non-secret status fields
    // from the Station and keep its arbitrary error text off that surface.
    if status_only {
        let status = answer
            .payload
            .filter(|_| answer.status == 200)
            .and_then(|reply| match reply {
                PairingReply::Status(status) => Some(status),
                _ => None,
            })
            .ok_or_else(|| {
                ApiError::refused(
                    StatusCode::BAD_GATEWAY,
                    "the Station returned an invalid pairing status".to_owned(),
                )
            })?;
        return Ok(no_store(Json(status)));
    }
    if answer.status == 204 {
        return Ok(StatusCode::NO_CONTENT.into_response());
    }
    let code = StatusCode::from_u16(answer.status).unwrap_or(StatusCode::BAD_GATEWAY);
    if code.is_success() {
        return Ok(no_store(reply_body(code, answer.payload)));
    }
    Ok((
        code,
        refusal(answer.error.unwrap_or_else(|| "pairing failed".to_owned())),
    )
        .into_response())
}

fn parse_optional_body<T: for<'de> Deserialize<'de> + Default>(
    body: &Bytes,
) -> Result<T, ApiError> {
    if body.iter().all(u8::is_ascii_whitespace) {
        Ok(T::default())
    } else {
        serde_json::from_slice(body).map_err(|_| ApiError::bad_request())
    }
}

fn valid_code(code: &str) -> Result<String, ApiError> {
    let trimmed = code.trim();
    if trimmed.is_empty()
        || trimmed.len() > 128
        || trimmed.chars().any(|ch| ch.is_control() || ch == '/')
    {
        return Err(ApiError::bad_request());
    }
    Ok(trimmed.to_owned())
}

/// `GET /v1/user/stations/pairing`: non-secret pairing options, active PIN flag (no secret) and
/// waiting PIN slots for a Station (Headquarters when `?station=` is omitted).
pub(crate) async fn status(
    State(gateway): State<Gateway>,
    headers: HeaderMap,
    Query(query): Query<StationSelectQuery>,
) -> Result<Response, ApiError> {
    let (station_id, person_id) = authorize_enroll(
        &gateway,
        &headers,
        query.station.as_deref(),
        None,
        "pairing.status",
    )
    .await?;
    relay(&gateway, station_id, person_id, PairingAction::Status).await
}

/// `POST /v1/user/stations/pairing/invite`: mints a new invitation secret and `ai6-join:` link.
pub(crate) async fn invite(
    State(gateway): State<Gateway>,
    headers: HeaderMap,
    Query(query): Query<StationSelectQuery>,
    body: Bytes,
) -> Result<Response, ApiError> {
    let body: InviteBody = parse_optional_body(&body)?;
    if let Some(valid_for) = body.valid_for.as_deref() {
        ai6::parse_pairing_duration(valid_for).map_err(|_| ApiError::bad_request())?;
    }
    if body.uses == Some(0) {
        return Err(ApiError::bad_request());
    }
    let audit_detail = format!(
        "pairing.invite uses={} valid_for={}",
        body.uses.unwrap_or(1),
        body.valid_for.as_deref().unwrap_or("1h")
    );
    let (station_id, person_id) = authorize_enroll(
        &gateway,
        &headers,
        query.station.as_deref(),
        body.station_id.as_deref(),
        &audit_detail,
    )
    .await?;
    relay(
        &gateway,
        station_id,
        person_id,
        PairingAction::Invite(PairingInviteRequest {
            uses: body.uses,
            valid_for: body.valid_for,
            label: body.label,
            address: body.address,
        }),
    )
    .await
}

/// `POST /v1/user/stations/pairing/pin`: shows a fresh pairing PIN on the Station.
pub(crate) async fn show_pin(
    State(gateway): State<Gateway>,
    headers: HeaderMap,
    Query(query): Query<StationSelectQuery>,
    body: Bytes,
) -> Result<Response, ApiError> {
    let body: StationBody = parse_optional_body(&body)?;
    let (station_id, person_id) = authorize_enroll(
        &gateway,
        &headers,
        query.station.as_deref(),
        body.station_id.as_deref(),
        "pairing.pin.show",
    )
    .await?;
    relay(&gateway, station_id, person_id, PairingAction::ShowPin).await
}

/// `DELETE /v1/user/stations/pairing/pin`: withdraws any shown pairing PIN on the Station.
pub(crate) async fn clear_pin(
    State(gateway): State<Gateway>,
    headers: HeaderMap,
    Query(query): Query<StationSelectQuery>,
) -> Result<Response, ApiError> {
    let (station_id, person_id) = authorize_enroll(
        &gateway,
        &headers,
        query.station.as_deref(),
        None,
        "pairing.pin.clear",
    )
    .await?;
    relay(&gateway, station_id, person_id, PairingAction::ClearPin).await
}

/// `POST /v1/user/stations/pairing/submit`: submits a joiner-shown PIN and optional slot.
pub(crate) async fn submit(
    State(gateway): State<Gateway>,
    headers: HeaderMap,
    Query(query): Query<StationSelectQuery>,
    body: Bytes,
) -> Result<Response, ApiError> {
    let body: SubmitBody = serde_json::from_slice(&body).map_err(|_| ApiError::bad_request())?;
    if body.pin.trim().is_empty() {
        return Err(ApiError::bad_request());
    }
    let (station_id, person_id) = authorize_enroll(
        &gateway,
        &headers,
        query.station.as_deref(),
        body.station_id.as_deref(),
        "pairing.pin.submit",
    )
    .await?;
    relay(
        &gateway,
        station_id,
        person_id,
        PairingAction::SubmitCode(PairingSubmitRequest {
            slot: body.slot,
            pin: body.pin,
        }),
    )
    .await
}

/// `POST /v1/user/stations/pairing/devices/inspect`: inspects a pending device-flow joiner.
pub(crate) async fn device(
    State(gateway): State<Gateway>,
    headers: HeaderMap,
    Query(query): Query<StationSelectQuery>,
    Json(body): Json<DeviceBody>,
) -> Result<Response, ApiError> {
    let code = valid_code(&body.code)?;
    let (station_id, person_id) = authorize_enroll(
        &gateway,
        &headers,
        query.station.as_deref(),
        body.station_id.as_deref(),
        "pairing.device.inspect",
    )
    .await?;
    relay(
        &gateway,
        station_id,
        person_id,
        PairingAction::Device { code },
    )
    .await
}

/// `POST /v1/user/stations/pairing/devices/approve`: approves a waiting device-flow joiner.
pub(crate) async fn approve(
    State(gateway): State<Gateway>,
    headers: HeaderMap,
    Query(query): Query<StationSelectQuery>,
    Json(body): Json<ApproveBody>,
) -> Result<Response, ApiError> {
    let code = valid_code(&body.code)?;
    let expected_peer_id = body.expected_peer_id.trim();
    if expected_peer_id.is_empty()
        || expected_peer_id.len() > 256
        || expected_peer_id.chars().any(char::is_control)
    {
        return Err(ApiError::bad_request());
    }
    let expected_peer_id = expected_peer_id.to_owned();
    let (station_id, person_id) = authorize_enroll(
        &gateway,
        &headers,
        query.station.as_deref(),
        body.station_id.as_deref(),
        "pairing.device.approve",
    )
    .await?;
    relay(
        &gateway,
        station_id,
        person_id,
        PairingAction::Approve {
            code,
            expected_peer_id,
        },
    )
    .await
}

/// `POST /v1/user/stations/pairing/devices/deny`: denies a waiting device-flow joiner.
pub(crate) async fn deny(
    State(gateway): State<Gateway>,
    headers: HeaderMap,
    Query(query): Query<StationSelectQuery>,
    Json(body): Json<DeviceBody>,
) -> Result<Response, ApiError> {
    let code = valid_code(&body.code)?;
    let (station_id, person_id) = authorize_enroll(
        &gateway,
        &headers,
        query.station.as_deref(),
        body.station_id.as_deref(),
        "pairing.device.deny",
    )
    .await?;
    relay(
        &gateway,
        station_id,
        person_id,
        PairingAction::Deny { code },
    )
    .await
}

#[derive(Deserialize)]
pub(crate) struct StationNextQuery {
    station: Option<String>,
    wait_ms: Option<u64>,
}

/// `GET /v1/station/pairing/next?station=&wait_ms=`: the oldest pairing request for `station`, or
/// `204` when none arrives within `wait_ms`.
pub(crate) async fn next(
    State(gateway): State<Gateway>,
    headers: HeaderMap,
    Extension(caller): Extension<StationCaller>,
    Query(query): Query<StationNextQuery>,
) -> Result<Response, ApiError> {
    gateway
        .authenticate_station(bearer(&headers)?)
        .map_err(|_| ApiError::unauthorized())?;
    let station = query.station.ok_or_else(ApiError::bad_request)?;
    authorize_relay(&gateway, &caller, &station)?;
    let most = crate::moneypenny::gateway_limits(&gateway).max_wait.0;
    let wait = Duration::from_millis(query.wait_ms.unwrap_or_default()).min(most);
    let Some(request) = gateway.pairing.take(&gateway, &station, wait).await? else {
        return Ok(StatusCode::NO_CONTENT.into_response());
    };
    audit_relay(
        &gateway,
        &caller,
        &station,
        "station.enroll.deliver",
        &request.id,
    )
    .await?;
    Ok(no_store(Json(request)))
}

/// `POST /v1/station/pairing/{id}/result?station=`: delivers a Station's [`PairingAnswer`].
pub(crate) async fn result(
    State(gateway): State<Gateway>,
    headers: HeaderMap,
    Extension(caller): Extension<StationCaller>,
    Path(id): Path<String>,
    Query(query): Query<StationSelectQuery>,
    body: Body,
) -> Result<StatusCode, ApiError> {
    gateway
        .authenticate_station(bearer(&headers)?)
        .map_err(|_| ApiError::unauthorized())?;
    let most = crate::moneypenny::gateway_limits(&gateway).source_answer_bytes;
    let bytes = axum::body::to_bytes(body, most.or_max())
        .await
        .map_err(|_| ApiError::payload_too_large())?;
    let answer: PairingAnswer = serde_json::from_slice(&bytes).map_err(|error| {
        tracing::warn!("a Station's pairing answer cannot be read: {error}");
        ApiError::bad_request()
    })?;
    authorize_relay(&gateway, &caller, &answer.station_id)?;
    if id != answer.id
        || query
            .station
            .as_deref()
            .is_some_and(|claimed| claimed != answer.station_id)
    {
        return Err(ApiError::forbidden());
    }
    let action = gateway.pairing.admits_answer(&gateway, &answer).await?;
    let outcome = result_audit_target(&action, &answer);
    audit_relay(
        &gateway,
        &caller,
        &answer.station_id,
        "station.enroll.result",
        &outcome,
    )
    .await?;
    if gateway.pairing.answer(&gateway, answer).await? {
        Ok(StatusCode::NO_CONTENT)
    } else {
        Err(ApiError::not_found())
    }
}

pub(crate) fn authorize_relay(
    gateway: &Gateway,
    caller: &StationCaller,
    station: &str,
) -> Result<(), ApiError> {
    if *caller == StationCaller::Shared
        && gateway.station_auth.shared() != crate::SharedStationToken::Allowed
    {
        return Err(ApiError::unauthorized());
    }
    caller.admits(station)
}

async fn audit_relay(
    gateway: &Gateway,
    caller: &StationCaller,
    station: &str,
    action: &str,
    id: &str,
) -> Result<(), ApiError> {
    let actor = match caller {
        StationCaller::Station { id, .. } => format!("station:{id}"),
        StationCaller::Shared => "shared-station-token".to_owned(),
    };
    write_audit(gateway, actor, station, action, id).await
}
