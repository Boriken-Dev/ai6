//! People attached to a charge's or a Mission's live Run, through the gateway.
//!
//! A person with `charge.converse` on a charge's scope (`operation:<codename>`, `station:<id>`,
//! or `config:charge` for M's), or `mission.control` on a Mission's Operation, attaches to the Run
//! the Station keeps: its history is replayed, its live stream follows, and the person may type
//! into it, answer what it asks and interrupt it, with others attached at once; detaching leaves
//! it running. The gateway authenticates and authorizes every request and audits it before it is
//! passed on; the Run itself, its history and its permission requests are the Station's
//! ([`ai6::directorates::section_00::hub`]), reached by the Station polling `GET
//! /v1/station/hub/next` and delivering frames to `POST /v1/station/hub/frames`.
//!
//! `GET /v1/socket/attach` is a WebSocket of text frames. The first, within `[attach]
//! hello_timeout`, is `{"type":"hello","token":ACCESS_TOKEN,"charge":SCOPE | "mission":
//! {"operation","mission"},"after"?:SEQ}`. Then the person sends `{"type":"prompt","text"}`,
//! `{"type":"answer","request","option"}`, `{"type":"interrupt"}` or `{"type":"detach"}`, and
//! receives `{"type":"attached","client","target"}`, `{"type":"frame","frame":HubFrame}` for
//! everything the Run shows, and `{"type":"error","code","message"}`.

use std::sync::Arc;
use std::time::Duration;

use ai6::directorates::m::charges::ChargeScope;
use ai6::directorates::section_00::hub::{HubDelivery, HubEvent, HubOp, RunTarget};
use ai6::wire::attach::{AttachmentInput as FromClient, AttachmentOutput};
use ai6::{AuditRecord, Person, UnexAttachLimits};
use axum::Json;
use axum::extract::ws::{CloseFrame, Message, WebSocketUpgrade};
use axum::extract::{Query, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use futures_util::{SinkExt, StreamExt};
use serde::Deserialize;
use uuid::Uuid;

use crate::{ApiError, Gateway, actor_of, bearer, resolve_user, resource_action_allowed};

pub(crate) mod shared;

/// Where M's charge is authorized.
const M_RESOURCE: &str = "config:charge";
/// The action that attaches to a charge's Run, types into it and answers it.
const CONVERSE: &str = "charge.converse";
const CONTROL: &str = "mission.control";
const STATION_CONTROL: &str = "station.configure";

/// What the gateway keeps of attached people: who is attached to which Run, and what waits for
/// each Station.
#[derive(Default)]
pub(crate) struct Relay {
    shared: Option<Arc<shared::Shared>>,
}

/// Why a request could not be taken.
enum Refused {
    /// The Run has all the people attached `[attach] clients` allows.
    Full,
    /// The person is not attached any more: their attachment ended.
    Gone,
    /// As many requests wait for the Station as `[attach] queue` allows.
    Busy,
    /// The relay or Registry cannot carry the request now.
    Unavailable,
}

impl Relay {
    pub(crate) fn with_relay(relay: Arc<crate::relay::Relay>) -> Arc<Self> {
        Arc::new(Self {
            shared: Some(shared::Shared::new(relay)),
        })
    }

    async fn connect(
        &self,
        limits: &UnexAttachLimits,
        station: &str,
        target: &RunTarget,
        person: &str,
        after: Option<u64>,
    ) -> Result<(String, shared::Client), Refused> {
        let shared = self.shared.as_ref().ok_or(Refused::Unavailable)?;
        let client = shared
            .open(
                limits,
                station.to_owned(),
                target.clone(),
                person.to_owned(),
                after,
            )
            .await?;
        Ok((client.id.clone(), client))
    }
}

/// What a person asked to attach to, and what it takes.
struct Subject {
    target: RunTarget,
    /// The scope the actions are held on.
    resource: String,
    /// What attaching, typing and answering take.
    converse: &'static str,
    /// What interrupting takes.
    control: &'static str,
    /// The Operation, when the Run belongs to one; the audit records it.
    operation: Option<String>,
    /// `charge` or `mission`: the audit action's family.
    family: &'static str,
}

impl Subject {
    fn of(request: (Option<String>, Option<ai6::wire::attach::AttachmentMission>)) -> Option<Self> {
        match request {
            (Some(scope), None) => {
                let scope: ChargeScope = scope.parse().ok()?;
                let target = RunTarget::Charge {
                    scope: scope.to_string(),
                };
                Some(match &scope {
                    ChargeScope::M => Self {
                        target,
                        resource: M_RESOURCE.to_owned(),
                        converse: CONVERSE,
                        control: STATION_CONTROL,
                        operation: None,
                        family: "charge",
                    },
                    ChargeScope::Operation(operation) => Self {
                        target,
                        resource: crate::tree::operation_resource(operation),
                        converse: CONVERSE,
                        control: CONTROL,
                        operation: Some(operation.clone()),
                        family: "charge",
                    },
                    ChargeScope::Station(station) => Self {
                        target,
                        resource: format!("station:{station}"),
                        converse: CONVERSE,
                        control: STATION_CONTROL,
                        operation: None,
                        family: "charge",
                    },
                    _ => return None,
                })
            }
            (None, Some(mission)) => Some(Self {
                resource: crate::tree::operation_resource(&mission.operation),
                converse: CONTROL,
                control: CONTROL,
                operation: Some(mission.operation.clone()),
                family: "mission",
                target: RunTarget::Mission {
                    operation: mission.operation,
                    mission: mission.mission,
                },
            }),
            _ => None,
        }
    }

    async fn allows(&self, gateway: &Gateway, person: &Person, action: &'static str) -> bool {
        resource_action_allowed(gateway, person.clone(), self.resource.clone(), action)
            .await
            .unwrap_or(false)
    }

    /// Records what `person` did, before it is done.
    async fn audit(&self, gateway: &Gateway, person: &Person, what: &str) -> Result<(), ApiError> {
        let registry = gateway.registry.clone().ok_or_else(ApiError::unavailable)?;
        let resource = (self.resource.starts_with("station:")
            || self.resource.starts_with("config:"))
        .then(|| self.resource.clone());
        let record = AuditRecord {
            id: Uuid::new_v4().to_string(),
            actor: actor_of(person),
            action: format!("{}.{what}", self.family),
            operation: self.operation.clone().unwrap_or_default(),
            resource,
            target: self.target.key(),
            at: crate::unix_timestamp()?,
        };
        tokio::task::spawn_blocking(move || registry.record_audit(&record))
            .await
            .map_err(|_| ApiError::internal())?
            .map_err(|_| ApiError::internal())
    }

    /// The Station that runs the Run now, from the Registry.
    async fn station(&self, gateway: &Gateway) -> Option<(String, RunTarget)> {
        let registry = gateway.registry.clone()?;
        let target = self.target.clone();
        tokio::task::spawn_blocking(move || {
            let now = crate::unix_timestamp().ok()?;
            match &target {
                RunTarget::Charge { scope } => {
                    let record = registry.charge(scope).ok()??;
                    (record.lease_expires > now).then(|| (record.station, target.clone()))
                }
                RunTarget::Mission { operation, mission } => {
                    let uid = registry
                        .resolve_mission(mission)
                        .ok()
                        .flatten()
                        .map_or_else(|| mission.clone(), |handle| handle.mission_id);
                    let run = registry
                        .mission_runs(&uid)
                        .ok()?
                        .into_iter()
                        .filter(|run| !run.status.is_closed())
                        .max_by_key(|run| run.number)?;
                    // The Operation is the Registry's word, never the client's: from the Run, else
                    // from the Mission's filed brief. A hello naming another is refused.
                    let filed = match run.operation.clone() {
                        Some(filed) => filed,
                        None => registry.filed_brief(&uid).ok().flatten()?.brief.operation?,
                    };
                    let station = run.station;
                    (filed == *operation).then_some((
                        station,
                        RunTarget::Mission {
                            operation: filed,
                            mission: uid,
                        },
                    ))
                }
                _ => None,
            }
        })
        .await
        .ok()
        .flatten()
    }
}

/// Records that `person` sent the charge of `scope` a message, as a prompt on the attach socket is.
pub(crate) async fn audit_message(
    gateway: &Gateway,
    person: &Person,
    scope: &str,
) -> Result<(), ApiError> {
    Subject::of((Some(scope.to_owned()), None))
        .ok_or_else(ApiError::not_found)?
        .audit(gateway, person, "prompt")
        .await
}

fn frame(message: &AttachmentOutput) -> Message {
    Message::Text(serde_json::to_string(message).unwrap_or_default().into())
}

fn problem(code: &str, message: &str) -> AttachmentOutput {
    AttachmentOutput::Error {
        code: code.to_owned(),
        message: message.to_owned(),
        id: None,
    }
}

fn close(code: u16, reason: &'static str) -> Message {
    Message::Close(Some(CloseFrame {
        code,
        reason: reason.into(),
    }))
}

/// The most a frame carrying a prompt of `[attach] prompt_bytes` takes: every byte written as a
/// six-byte JSON escape, and the slack.
fn frame_limit(limits: &UnexAttachLimits) -> usize {
    limits
        .prompt_bytes
        .or_max()
        .saturating_mul(6)
        .saturating_add(limits.frame_slack.or_max())
}

/// `GET /v1/socket/attach`: a person's attachment to a Run, as described in this module.
pub(crate) async fn socket(State(gateway): State<Gateway>, upgrade: WebSocketUpgrade) -> Response {
    let most = gateway.config.unex().attach.socket_bytes.or_max();
    upgrade.max_message_size(most).on_upgrade(move |socket| {
        attached(
            crate::browser_link::AppSocket::websocket(socket),
            gateway,
            None,
        )
    })
}

async fn refuse(sender: &mut crate::browser_link::AppSender, code: &str, message: &str) {
    let _ = sender.send(frame(&problem(code, message))).await;
    let _ = sender.send(close(1008, "refused")).await;
}

/// Who `token` is now, and that they still hold the right to attach to `subject`.
async fn still_holds(
    gateway: &Gateway,
    subject: &Subject,
    token: &str,
) -> Result<Person, (&'static str, String)> {
    let person = resolve_user(gateway, token)
        .await
        .map_err(|_| ("unauthorized", "Your sign-in has ended.".to_owned()))?;
    if subject.allows(gateway, &person, subject.converse).await {
        Ok(person)
    } else {
        Err((
            "forbidden",
            "You may no longer attach to that Run.".to_owned(),
        ))
    }
}

/// When `token`'s sign-in ends, as Unix seconds; `None` for one the Registry holds no record of
/// (a key).
async fn sign_in_ends(gateway: &Gateway, token: &str) -> Option<f64> {
    let registry = gateway.registry.clone()?;
    let digest = crate::access_token_digest(token);
    let record = tokio::task::spawn_blocking(move || registry.find_access_token(&digest))
        .await
        .ok()?
        .ok()??;
    Some(record.expires_at())
}

/// The next time to look at whether the person still holds what they attached with: after
/// `[attach] recheck_every`, or when their sign-in ends if that is sooner.
async fn next_check(gateway: &Gateway, token: &str) -> tokio::time::Instant {
    let every = gateway.config.unex().attach.recheck_every.0;
    let mut wait = every;
    if let (Some(ends), Ok(now)) = (sign_in_ends(gateway, token).await, crate::unix_timestamp()) {
        wait = wait.min(Duration::from_secs_f64((ends - now).max(0.0)));
    }
    tokio::time::Instant::now() + wait
}

pub(crate) async fn attached(
    socket: crate::browser_link::AppSocket,
    gateway: Gateway,
    binding: Option<&crate::browser_link::Binding>,
) {
    let limits = gateway.config.unex().attach.clone();
    let crate::browser_link::AppSocket {
        mut sender,
        mut receiver,
    } = socket;
    let hello = tokio::time::timeout(limits.hello_timeout.0, receiver.next()).await;
    let Ok(Some(Ok(Message::Text(hello)))) = hello else {
        let _ = sender.send(close(1008, "say hello first")).await;
        return;
    };
    let Ok(FromClient::Hello {
        token,
        charge,
        mission,
        after,
    }) = serde_json::from_str::<FromClient>(&hello)
    else {
        let _ = sender.send(close(1008, "say hello first")).await;
        return;
    };
    let person = match binding {
        Some(binding) => binding.resolve(&gateway, &token).await,
        None => resolve_user(&gateway, &token).await,
    };
    let Ok(person) = person else {
        refuse(&mut sender, "unauthorized", "Sign in again to attach.").await;
        return;
    };
    let Some(subject) = Subject::of((charge, mission)) else {
        refuse(
            &mut sender,
            "bad_request",
            "Name a charge (m, operation:CODENAME or station:ID) or a Mission.",
        )
        .await;
        return;
    };
    if !subject.allows(&gateway, &person, subject.converse).await {
        refuse(&mut sender, "forbidden", "You may not attach to that Run.").await;
        return;
    }
    let Some((station, target)) = subject.station(&gateway).await else {
        refuse(&mut sender, "no_run", "No Station runs that Run now.").await;
        return;
    };
    if !gateway.station_reachable(&station).await {
        refuse(&mut sender, "station_away", "Station away.").await;
        return;
    }
    if subject.audit(&gateway, &person, "attach").await.is_err() {
        refuse(
            &mut sender,
            "unavailable",
            "The attachment could not be recorded.",
        )
        .await;
        return;
    }
    let relay = gateway.attach.clone();
    let (client, mut frames) = match relay
        .connect(&limits, &station, &target, &person.id, after)
        .await
    {
        Ok(opened) => opened,
        Err(Refused::Busy | Refused::Gone) => {
            refuse(
                &mut sender,
                "busy",
                "The Station has too many requests waiting.",
            )
            .await;
            return;
        }
        Err(Refused::Full) => {
            refuse(
                &mut sender,
                "full",
                "The Run has all the people attached it allows.",
            )
            .await;
            return;
        }
        Err(Refused::Unavailable) => {
            refuse(
                &mut sender,
                "unavailable",
                "The attachment could not be relayed.",
            )
            .await;
            return;
        }
    };
    if sender
        .send(frame(&AttachmentOutput::Attached {
            client: client.clone(),
            target: target.clone(),
        }))
        .await
        .is_err()
    {
        frames.close(&person.id).await;
        return;
    }
    let widest = frame_limit(&limits);
    let mut check = next_check(&gateway, &token).await;
    let mut person = person;
    // Prompts the gateway passed on that the Station has not answered, by their order among the
    // prompts of this socket, and when a detach stops waiting for them (`None`: never).
    let mut sent = 0_u64;
    let mut awaiting = std::collections::BTreeSet::<u64>::new();
    let mut leaving: Option<Option<tokio::time::Instant>> = None;
    let mut run_closed = false;
    loop {
        let leave_by = leaving.flatten();
        tokio::select! {
            incoming = receiver.next(), if leaving.is_none() => match incoming {
                Some(Ok(Message::Text(text))) => {
                    let answer = if text.len() > widest {
                        Err(("bad_request", "That frame is larger than a prompt may be.".to_owned()))
                    } else {
                        request(&gateway, &subject, &token, &client, &text, &mut sent).await
                    };
                    match answer {
                        Ok(Step::Goes(acting, prompt)) => {
                            person = acting;
                            awaiting.extend(prompt);
                        }
                        Ok(Step::Ends) => {
                            if awaiting.is_empty() {
                                break;
                            }
                            leaving = Some(limits.detach_wait.get().map(|wait| tokio::time::Instant::now() + wait));
                        }
                        Err((code, message)) => {
                            let ended = matches!(code, "unauthorized");
                            if sender.send(frame(&problem(code, &message))).await.is_err() {
                                break;
                            }
                            if ended {
                                let _ = sender.send(close(1008, "sign-in ended")).await;
                                break;
                            }
                        }
                    }
                }
                Some(Ok(Message::Ping(payload))) => {
                    if sender.send(Message::Pong(payload)).await.is_err() {
                        break;
                    }
                }
                Some(Ok(Message::Pong(_))) => {}
                Some(Ok(Message::Binary(_))) => {
                    let _ = sender.send(close(1003, "text frames only")).await;
                    break;
                }
                Some(Ok(Message::Close(_))) | None | Some(Err(_)) => break,
            },
            () = async {
                match leave_by {
                    Some(at) => tokio::time::sleep_until(at).await,
                    None => std::future::pending().await,
                }
            } => {
                let missing: Vec<String> = awaiting.iter().map(u64::to_string).collect();
                let _ = sender
                    .send(frame(&problem(
                        "unacknowledged",
                        &format!(
                            "The Station did not answer prompt {} before the detach wait ended.",
                            missing.join(", ")
                        ),
                    )))
                    .await;
                break;
            },
            shown = frames.next() => match shown {
                Some(shown) => {
                    run_closed = shown.kind() == "closed";
                    let (id, refusal) = match &shown.event {
                        HubEvent::Accepted(accepted) => (Some(accepted.id), None),
                        HubEvent::Error(error) if error.refused.as_deref() == Some("prompt") => {
                            (error.id.flatten(), Some(error.reason.clone()))
                        }
                        _ => (None, None),
                    };
                    let answered = id.is_some_and(|id| awaiting.remove(&id));
                    // The Station's answer to a prompt this socket passed on.
                    let accepted = id.filter(|_| {
                        answered && matches!(&shown.event, HubEvent::Accepted(_))
                    });
                    if let Some(id) = accepted {
                        if sender.send(frame(&AttachmentOutput::Accepted { id })).await.is_err() {
                            break;
                        }
                    } else {
                        if sender.send(frame(&AttachmentOutput::Frame { frame: shown })).await.is_err() {
                            break;
                        }
                        if answered && let Some(why) = refusal {
                            let refused = AttachmentOutput::Error {
                                code: "refused".to_owned(),
                                message: why,
                                id,
                            };
                            if sender.send(frame(&refused)).await.is_err() {
                                break;
                            }
                        }
                    }
                    if run_closed || (leaving.is_some() && awaiting.is_empty()) {
                        break;
                    }
                }
                // The Station closed the Run, or this person fell too far behind.
                None => {
                    let _ = sender.send(close(1013, "the attachment ended; attach again")).await;
                    break;
                }
            },
            () = tokio::time::sleep_until(check) => {
                // A person whose sign-in ended or role was withdrawn stops receiving.
                match still_holds(&gateway, &subject, &token).await {
                    Ok(holder) => {
                        person = holder;
                        check = next_check(&gateway, &token).await;
                    }
                    Err((code, message)) => {
                        let _ = sender.send(frame(&problem(code, &message))).await;
                        let _ = sender.send(close(1008, "no longer allowed")).await;
                        break;
                    }
                }
            },
        }
    }
    frames.close(&person.id).await;
    // A person who detached and waited for the Station's answers is told the attachment is over.
    if leaving.is_some() {
        let _ = sender.send(close(1000, "detached")).await;
    } else if run_closed {
        let _ = sender
            .send(close(1013, "the attachment ended; attach again"))
            .await;
    }
    let _ = subject.audit(&gateway, &person, "detach").await;
}

/// What a frame of an attached person came to.
enum Step {
    /// The person detached.
    Ends,
    /// The attachment goes on as this person; a prompt passed to the Station has the order it was
    /// numbered by.
    Goes(Person, Option<u64>),
}

/// Applies one frame of an attached person, as who the token is now. `prompts` counts the
/// prompts of the socket, and numbers this one.
async fn request(
    gateway: &Gateway,
    subject: &Subject,
    token: &str,
    client: &str,
    text: &str,
    prompts: &mut u64,
) -> Result<Step, (&'static str, String)> {
    let limits = &gateway.config.unex().attach;
    let wrong = || ("bad_request", "That frame is not understood.".to_owned());
    let (what, action, op) = match serde_json::from_str::<FromClient>(text).map_err(|_| wrong())? {
        FromClient::Detach {} => return Ok(Step::Ends),
        FromClient::Hello { .. } => return Err(wrong()),
        FromClient::Prompt { text } => {
            *prompts += 1;
            if text.trim().is_empty() || !limits.prompt_bytes.allows(text.len()) {
                return Err((
                    "bad_request",
                    "A prompt is not blank and fits the limit.".to_owned(),
                ));
            }
            ("prompt", subject.converse, HubOp::Prompt { text })
        }
        FromClient::Answer { request, option } => (
            "answer",
            subject.converse,
            HubOp::Answer { request, option },
        ),
        FromClient::Interrupt {} => ("interrupt", subject.control, HubOp::Interrupt),
    };
    // Resolved again for every act: a sign-in ended or revoked, or a role withdrawn since
    // attaching, applies at once.
    let person = still_holds(gateway, subject, token).await?;
    if action != subject.converse && !subject.allows(gateway, &person, action).await {
        return Err(("forbidden", format!("You may not {what} that Run.")));
    }
    subject
        .audit(gateway, &person, what)
        .await
        .map_err(|_| ("unavailable", "That could not be recorded.".to_owned()))?;
    let order = (what == "prompt").then_some(*prompts);
    let Some(shared) = &gateway.attach.shared else {
        return Err((
            "unavailable",
            "That request could not be relayed.".to_owned(),
        ));
    };
    let result = shared.submit(limits, client, &person.id, op, order).await;
    result.map_err(|refused| match refused {
        Refused::Gone => (
            "gone",
            "You are no longer attached to that Run; attach again.".to_owned(),
        ),
        Refused::Busy | Refused::Full => (
            "busy",
            "The Station has too many requests waiting.".to_owned(),
        ),
        Refused::Unavailable => (
            "unavailable",
            "That request could not be relayed.".to_owned(),
        ),
    })?;
    let prompt = (what == "prompt").then_some(*prompts);
    Ok(Step::Goes(person, prompt))
}

#[derive(Deserialize)]
pub(crate) struct NextQuery {
    station: String,
    wait_ms: Option<u64>,
}

/// `GET /v1/station/hub/next?station=ID&wait_ms=N`: what attached people asked of the Runs the
/// Station keeps (`200` and a JSON array of [`HubCommand`]), or `204` after `wait_ms` (default
/// `[attach] poll_wait`, at most `[attach] max_wait`), also when the gateway has no Registry.
pub(crate) async fn next(
    State(gateway): State<Gateway>,
    headers: HeaderMap,
    axum::Extension(caller): axum::Extension<crate::station_auth::StationCaller>,
    Query(query): Query<NextQuery>,
) -> Result<Response, ApiError> {
    gateway.authenticate_station(bearer(&headers)?)?;
    if !ai6::directorates::section_00::assistant::valid_identity(&query.station) {
        return Err(ApiError::bad_request());
    }
    let limits = &gateway.config.unex().attach;
    let wait = query
        .wait_ms
        .map_or(limits.poll_wait.0, Duration::from_millis)
        .min(limits.max_wait.0);
    caller.admits(&query.station)?;
    // With no Registry nobody can attach, so the Station that asks is told there is nothing, after
    // the wait it asked for, and not refused at once (it would ask again every second).
    let Some(shared) = gateway.attach.shared.as_ref() else {
        tokio::time::sleep(wait).await;
        return Ok(StatusCode::NO_CONTENT.into_response());
    };
    let commands = shared
        .take(&query.station, wait, limits.queue)
        .await
        .map_err(|error| {
            tracing::warn!("an attach command cannot be taken: {error}");
            ApiError::unavailable()
        })?;
    if commands.is_empty() {
        Ok(StatusCode::NO_CONTENT.into_response())
    } else {
        Ok(Json(commands).into_response())
    }
}

/// `POST /v1/station/hub/frames`: frames a Station's Run shows, for the people attached to it
/// (`204`), or `404` when the client they are for is not attached.
pub(crate) async fn frames(
    State(gateway): State<Gateway>,
    headers: HeaderMap,
    axum::Extension(caller): axum::Extension<crate::station_auth::StationCaller>,
    Json(delivery): Json<HubDelivery>,
) -> Result<StatusCode, ApiError> {
    gateway.authenticate_station(bearer(&headers)?)?;
    caller.admits(&delivery.station)?;
    let shared = gateway
        .attach
        .shared
        .as_ref()
        .ok_or_else(ApiError::unavailable)?;
    let outcome = shared.deliver(delivery).await.map_err(|error| {
        tracing::warn!("attach frames cannot be relayed: {error}");
        ApiError::unavailable()
    })?;
    match outcome {
        shared::DeliveryOutcome::Taken => Ok(StatusCode::NO_CONTENT),
        shared::DeliveryOutcome::Missing => Err(ApiError::not_found()),
        shared::DeliveryOutcome::Retry => Err(ApiError::unavailable()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ai6::directorates::section_00::hub::HubFrame;
    use base64::Engine as _;
    use base64::engine::general_purpose::URL_SAFE_NO_PAD;
    use std::time::Instant;

    fn target() -> RunTarget {
        RunTarget::Charge {
            scope: "operation:G".to_owned(),
        }
    }

    fn test_shared(backlog: ai6::Limit) -> (crate::controls::tests::CaseDir, Arc<shared::Shared>) {
        let dir = crate::controls::tests::CaseDir::new();
        let registry: Arc<dyn ai6::RegistryBackend> = Arc::new(ai6::FileRegistry::open(dir.path()));
        let mut unex = ai6::UnexLimits::default();
        unex.attach.backlog = backlog;
        let config = Arc::new(
            crate::GatewayConfig::new(
                "https://localhost",
                crate::controls::tests::STATION_TOKEN,
                crate::GatewayLimits::default(),
                Duration::from_secs(30),
                Duration::from_secs(30),
            )
            .unwrap()
            .unex_limits(unex),
        );
        let relay = crate::relay::Relay::start(registry, config);
        relay.set_key(crate::relay::RelayKey::parse(&URL_SAFE_NO_PAD.encode([7u8; 32])).unwrap());
        (dir, shared::Shared::new(relay))
    }

    #[tokio::test]
    async fn a_request_for_a_client_already_let_go_is_gone_and_not_busy() {
        let (_dir, shared) = test_shared(ai6::Limit::at(8));
        let refused = shared
            .submit(
                &UnexAttachLimits::default(),
                "nobody",
                "p",
                HubOp::Interrupt,
                None,
            )
            .await;
        assert!(matches!(refused, Err(Refused::Gone)));
    }

    #[tokio::test]
    async fn a_person_further_behind_than_the_backlog_is_let_go() {
        let (_dir, shared) = test_shared(ai6::Limit::at(1));
        let limits = UnexAttachLimits::default();
        let mut client = shared
            .open(&limits, "worker".to_owned(), target(), "p".to_owned(), None)
            .await
            .ok()
            .unwrap();
        let frame = |text: &str| {
            HubFrame::new(
                1.0,
                ai6::directorates::section_00::hub::HubEvent::Event(
                    ai6::directorates::section_00::hub::HubHarnessEvent {
                        kind: "text".to_owned(),
                        text: Some(text.to_owned()),
                        tools: Vec::new(),
                    },
                ),
            )
            .to(&client.id)
        };
        let delivery = HubDelivery::new("worker", target(), vec![frame("a"), frame("b")]);
        // Room for one frame: the second overflows backlog and closes the client channel.
        assert!(shared.deliver(delivery).await.is_ok());
        let first = client.next().await.unwrap();
        assert!(
            matches!(&first.event, HubEvent::Event(event) if event.text.as_deref() == Some("a"))
        );
        assert!(client.next().await.is_none());
    }

    #[tokio::test]
    async fn hub_next_without_a_registry_waits_then_answers_204_and_frames_answer_503() {
        let gateway = Gateway::new(
            crate::GatewayConfig::new(
                "https://localhost",
                crate::controls::tests::STATION_TOKEN,
                crate::GatewayLimits::default(),
                Duration::from_secs(30),
                Duration::from_secs(30),
            )
            .unwrap(),
        );
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        let server = tokio::spawn(async move {
            let _ = axum::serve(listener, gateway.router()).await;
        });
        let started = Instant::now();
        let status = reqwest::Client::new()
            .get(format!(
                "{base}/v1/station/hub/next?station=worker&wait_ms=300"
            ))
            .bearer_auth(crate::controls::tests::STATION_TOKEN)
            .send()
            .await
            .unwrap()
            .status();
        assert_eq!(status, StatusCode::NO_CONTENT);
        assert!(
            started.elapsed() >= Duration::from_millis(250),
            "answered after {:?}, not after the wait it was asked to make",
            started.elapsed()
        );
        let delivery = HubDelivery::new("worker", target(), Vec::new());
        let status = reqwest::Client::new()
            .post(format!("{base}/v1/station/hub/frames"))
            .bearer_auth(crate::controls::tests::STATION_TOKEN)
            .json(&delivery)
            .send()
            .await
            .unwrap()
            .status();
        assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE);
        server.abort();
    }
}
