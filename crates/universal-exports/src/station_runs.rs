//! The Station-facing run endpoints: registering a Run, its lifecycle, terminal output, attach tokens and agent input.

use super::*;

/// The run a Run record says.
fn mission_run(record: &ai6::RunRecord) -> MissionRun {
    MissionRun {
        route: record
            .ran_on
            .as_ref()
            .map(|ran_on| ran_on.route.clone())
            .or_else(|| {
                record.launch.as_ref().map(|launch| {
                    ai6::RouteRef::new(
                        launch.handler.clone(),
                        launch.model.clone(),
                        launch.pool.clone(),
                    )
                })
            }),
        roster_revision: record
            .ran_on
            .as_ref()
            .and_then(|ran_on| ran_on.revision.clone()),
        restrictions: record.restrictions.clone(),
        loadouts: record.loadouts.clone(),
        input: record.input.clone(),
        account: record.account.clone(),
        state: record
            .result
            .as_ref()
            .map(|result| result.state.to_string()),
        changes: record.result.as_ref().and_then(|result| result.changes),
        verdict: record.verdict.clone(),
        deliverables: record
            .deliverables
            .iter()
            .map(ToString::to_string)
            .collect(),
        evidence: record.evidence.clone(),
        open_deliverables: if record.result.as_ref().is_some_and(|result| {
            result.state == ai6::directorates::m::mission::MissionState::Verifying
        }) {
            ai6::wire::missions::Undelivered::of(&ai6::directorates::m::deliverables::open(
                record,
                &record.evidence,
            ))
            .open
        } else {
            Vec::new()
        },
        evidence_flags: record.evidence_flags(),
        probe_requested: record.probe_requested,
        recommendation: record.recommendation.clone(),
        starts: record.starts.clone(),
        final_report: None,
        number: record.number,
        run_id: record.id.clone(),
        handle: record.handle.clone(),
        provider_id: record.provider_id.clone(),
        predecessor: record.predecessor.clone(),
        station: record.station.clone(),
        theater: record.theater.clone(),
        status: serde_json::to_value(record.status)
            .ok()
            .and_then(|status| status.as_str().map(str::to_owned))
            .unwrap_or_default(),
        lost: record.lost.clone(),
        ended_by: record.ended_by.clone(),
        last_activity_at: record.last_activity_at,
        checkpoint_branch: record
            .checkpoint
            .as_ref()
            .map(|checkpoint| checkpoint.branch.clone()),
    }
}

/// The runs at each Mission among `records`, in run order.
pub(super) fn runs_by_mission(records: Vec<ai6::RunRecord>) -> BTreeMap<String, Vec<MissionRun>> {
    let mut attempts = BTreeMap::<String, Vec<MissionRun>>::new();
    for record in &records {
        attempts
            .entry(record.mission_id.clone())
            .or_default()
            .push(mission_run(record));
    }
    for list in attempts.values_mut() {
        list.sort_by_key(|attempt| attempt.number);
    }
    attempts
}

#[derive(Deserialize)]
pub(super) struct GrantRequest {
    pub(super) operation_id: String,
    pub(super) mission_id: String,
    pub(super) run_id: String,
    pub(super) mode: String,
}

#[derive(Serialize)]
pub(super) struct TokenResponse {
    pub(super) token: String,
}

#[derive(Deserialize)]
pub(super) struct ExchangeRequest {
    token: String,
}

#[derive(Debug, Deserialize)]
pub(super) struct AfterQuery {
    after: Option<u64>,
}

pub(super) async fn register_run(
    State(gateway): State<Gateway>,
    headers: HeaderMap,
    Extension(caller): Extension<StationCaller>,
    Json(request): Json<ai6::wire::RunRegistration>,
) -> Result<(StatusCode, Json<ai6_diptel::station::RunRegistered>), ApiError> {
    let registered = register_for_station(&gateway, &caller, bearer(&headers)?, request).await?;
    Ok((StatusCode::CREATED, Json(registered)))
}

/// Registers the Run a Station names, and says which event it takes next and how much output.
/// The HTTP route and the Station's link both come here, so a Run is registered one way.
pub(crate) async fn register_for_station(
    gateway: &Gateway,
    caller: &StationCaller,
    token: &str,
    request: ai6::wire::RunRegistration,
) -> Result<ai6_diptel::station::RunRegistered, ApiError> {
    let station = match caller {
        StationCaller::Station { id, .. } => {
            if let Some(named) = &request.station {
                caller.admits(named)?;
            }
            Some(id.clone())
        }
        StationCaller::Shared => request.station,
    };
    if let Some(station) = &station {
        ai6::StationSettings::try_new(station.clone(), 1).map_err(|_| ApiError::bad_request())?;
    }
    let run_id = RunId::new(request.run_id).map_err(|_| ApiError::bad_request())?;
    let operation_id =
        OperationId::new(request.operation_id).map_err(|_| ApiError::bad_request())?;
    let mission_id = MissionId::new(request.mission_id).map_err(|_| ApiError::bad_request())?;
    gateway
        .register_run_as(
            token,
            caller,
            operation_id.clone(),
            mission_id.clone(),
            run_id.clone(),
            station.as_deref(),
        )
        .await?;
    if let Some(brief) = request.mission {
        gateway
            .publish_mission_brief(token, operation_id, mission_id, brief)
            .await?;
    }
    let next_sequence = gateway.next_sequence(token, &run_id).await?;
    let terminal_bytes = gateway.terminal_bytes(&run_id);
    Ok(ai6_diptel::station::RunRegistered::new(
        next_sequence,
        u64::try_from(terminal_bytes).ok(),
    ))
}

pub(super) async fn publish_lifecycle(
    State(gateway): State<Gateway>,
    headers: HeaderMap,
    Extension(caller): Extension<StationCaller>,
    Path((run, sequence)): Path<(String, u64)>,
    Json(request): Json<ai6_diptel::station::LifecycleReport>,
) -> Result<StatusCode, ApiError> {
    lifecycle_for_station(&gateway, &caller, bearer(&headers)?, run, sequence, request).await?;
    Ok(StatusCode::ACCEPTED)
}

/// Publishes one lifecycle event of a Run for a Station; the HTTP route and the link both come
/// here.
pub(crate) async fn lifecycle_for_station(
    gateway: &Gateway,
    caller: &StationCaller,
    token: &str,
    run: String,
    sequence: u64,
    request: ai6_diptel::station::LifecycleReport,
) -> Result<(), ApiError> {
    let run_id = RunId::new(run).map_err(|_| ApiError::bad_request())?;
    caller
        .admits_run(
            gateway,
            &run_id,
            "POST /v1/station/runs/{run_id}/lifecycle/{sequence}",
        )
        .await?;
    let state =
        ai6_diptel::from_word::<RunState>(&request.state).ok_or_else(ApiError::bad_request)?;
    if request
        .reason
        .as_deref()
        .is_some_and(|reason| !ai6_diptel::valid_reason(reason))
    {
        return Err(ApiError::bad_request());
    }
    gateway
        .publish_lifecycle(
            token,
            LifecycleEvent {
                operation_id: OperationId::new(request.operation_id)
                    .map_err(|_| ApiError::bad_request())?,
                mission_id: MissionId::new(request.mission_id)
                    .map_err(|_| ApiError::bad_request())?,
                run_id,
                state,
                reason: request.reason,
                sequence,
            },
        )
        .await?;
    Ok(())
}

pub(super) async fn publish_terminal_output(
    State(gateway): State<Gateway>,
    headers: HeaderMap,
    Extension(caller): Extension<StationCaller>,
    Path((run, sequence)): Path<(String, u64)>,
    body: Bytes,
) -> Result<StatusCode, ApiError> {
    terminal_for_station(
        &gateway,
        &caller,
        bearer(&headers)?,
        run,
        sequence,
        body.to_vec(),
    )
    .await?;
    Ok(StatusCode::ACCEPTED)
}

/// Publishes terminal output of a Run for a Station; the HTTP route and the link both come here.
pub(crate) async fn terminal_for_station(
    gateway: &Gateway,
    caller: &StationCaller,
    token: &str,
    run: String,
    sequence: u64,
    bytes: Vec<u8>,
) -> Result<(), ApiError> {
    let run_id = RunId::new(run).map_err(|_| ApiError::bad_request())?;
    caller
        .admits_run(
            gateway,
            &run_id,
            "POST /v1/station/runs/{run_id}/terminal/{sequence}",
        )
        .await?;
    gateway
        .publish_terminal_output(token, run_id, sequence, bytes)
        .await?;
    Ok(())
}

pub(super) async fn publish_terminal_size(
    State(gateway): State<Gateway>,
    headers: HeaderMap,
    Extension(caller): Extension<StationCaller>,
    Path((run, columns, rows)): Path<(String, u16, u16)>,
) -> Result<StatusCode, ApiError> {
    size_for_station(&gateway, &caller, bearer(&headers)?, run, (columns, rows)).await?;
    Ok(StatusCode::ACCEPTED)
}

/// Takes the size of a Run's terminal from a Station; the HTTP route and the link both come here.
pub(crate) async fn size_for_station(
    gateway: &Gateway,
    caller: &StationCaller,
    token: &str,
    run: String,
    (columns, rows): (u16, u16),
) -> Result<(), ApiError> {
    let run_id = RunId::new(run).map_err(|_| ApiError::bad_request())?;
    caller
        .admits_run(
            gateway,
            &run_id,
            "POST /v1/station/runs/{run_id}/size/{columns}/{rows}",
        )
        .await?;
    gateway
        .publish_terminal_size(token, &run_id, columns, rows)
        .await?;
    Ok(())
}

pub(super) async fn ingest_event(
    State(gateway): State<Gateway>,
    headers: HeaderMap,
    Extension(caller): Extension<StationCaller>,
    Path((run, sequence)): Path<(String, u64)>,
    body: Bytes,
) -> Result<StatusCode, ApiError> {
    let run_id = RunId::new(run).map_err(|_| ApiError::bad_request())?;
    caller
        .admits_run(
            &gateway,
            &run_id,
            "POST /v1/station/runs/{run_id}/events/{sequence}",
        )
        .await?;
    gateway
        .ingest(bearer(&headers)?, &run_id, sequence, body.to_vec())
        .await?;
    Ok(StatusCode::ACCEPTED)
}

pub(super) async fn issue_attach_token(
    State(gateway): State<Gateway>,
    headers: HeaderMap,
    Extension(caller): Extension<StationCaller>,
    Json(request): Json<GrantRequest>,
) -> Result<Json<TokenResponse>, ApiError> {
    let run_id = RunId::new(request.run_id).map_err(|_| ApiError::bad_request())?;
    caller
        .admits_run(&gateway, &run_id, "POST /v1/station/attach-grants")
        .await?;
    let mode = match request.mode.as_str() {
        "read" => AttachMode::Read,
        "write" => AttachMode::Write,
        _ => return Err(ApiError::bad_request()),
    };
    let token = gateway
        .issue_attach_token(
            bearer(&headers)?,
            AttachGrant {
                operation_id: OperationId::new(request.operation_id)
                    .map_err(|_| ApiError::bad_request())?,
                mission_id: MissionId::new(request.mission_id)
                    .map_err(|_| ApiError::bad_request())?,
                run_id,
                mode,
            },
        )
        .await?;
    Ok(Json(TokenResponse { token }))
}

pub(super) async fn exchange_attach_token(
    State(gateway): State<Gateway>,
    connection: Option<Extension<ConnectInfo<SocketAddr>>>,
    headers: HeaderMap,
    Json(request): Json<ExchangeRequest>,
) -> Result<Response, ApiError> {
    require_origin(&gateway, &headers)?;
    gateway.attach_try(
        &headers,
        connection.map(|Extension(ConnectInfo(address))| address),
    )?;
    let ticket = gateway.exchange_attach_token(&request.token).await?;
    let cookie = format!(
        "ai6_attach={ticket}; Path=/v1/socket; HttpOnly; Secure; SameSite=Strict; Max-Age={}",
        gateway.config.attach_token_ttl().as_secs().max(1)
    );
    let mut response = StatusCode::NO_CONTENT.into_response();
    response.headers_mut().insert(
        SET_COOKIE,
        HeaderValue::from_str(&cookie).map_err(|_| ApiError::internal())?,
    );
    Ok(response)
}

/// How long an input poll is held: `wait_ms`, else the `controls` table's wait.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct InputPoll {
    wait_ms: Option<u64>,
    /// The Station asking, which a Station that holds the shared token names itself; a certified
    /// one is its certificate's.
    station: Option<String>,
}

pub(super) async fn next_agent_input(
    State(gateway): State<Gateway>,
    headers: HeaderMap,
    Extension(caller): Extension<crate::station_auth::StationCaller>,
    Query(poll): Query<InputPoll>,
) -> Result<Response, ApiError> {
    gateway.authenticate_station(bearer(&headers)?)?;
    // A Station takes the input of its own Runs and no other's; a caller that names none takes
    // only the input of Runs no Station is known to hold.
    let named = match (&caller, poll.station) {
        (crate::station_auth::StationCaller::Station { id, .. }, _) => Some(id.clone()),
        (crate::station_auth::StationCaller::Shared, named) => named,
    };
    if let Some(named) = &named {
        caller.admits(named)?;
        // The name is part of a mail address, so only one a Station can have is taken.
        ai6::StationSettings::try_new(named.clone(), 1).map_err(|_| ApiError::bad_request())?;
    }
    let table = &gateway.config.unex().controls;
    let wait = poll
        .wait_ms
        .map_or(table.poll_wait.0, Duration::from_millis);
    let wait = table
        .max_poll_wait
        .get()
        .map_or(wait, |most| wait.min(most));
    // A certified Station takes its own post and no other: only a caller of the shared token also
    // drains what is left of the Runs no Station holds.
    let shared = matches!(caller, crate::station_auth::StationCaller::Shared);
    let input = match gateway
        .take_agent_input(named.as_deref(), shared, wait)
        .await
    {
        Ok(input) => input,
        Err(error) => {
            tracing::warn!("terminal input cannot be taken: {error}");
            return Err(ApiError::unavailable());
        }
    };
    let Some(input) = input else {
        return Response::builder()
            .status(StatusCode::NO_CONTENT)
            .body(Body::empty())
            .map_err(|_| ApiError::internal());
    };
    let mut response = Response::new(Body::from(input.frame));
    *response.status_mut() = StatusCode::OK;
    response.headers_mut().insert(
        "content-type",
        HeaderValue::from_static("application/vnd.ai6.guatiao"),
    );
    response.headers_mut().insert(
        "x-ai6-operation-id",
        HeaderValue::from_str(input.operation_id.as_str()).map_err(|_| ApiError::internal())?,
    );
    response.headers_mut().insert(
        "x-ai6-mission-id",
        HeaderValue::from_str(input.mission_id.as_str()).map_err(|_| ApiError::internal())?,
    );
    response.headers_mut().insert(
        "x-ai6-run-id",
        HeaderValue::from_str(input.run_id.as_str()).map_err(|_| ApiError::internal())?,
    );
    Ok(response)
}

pub(super) async fn websocket_attach(
    State(gateway): State<Gateway>,
    connection: Option<Extension<ConnectInfo<SocketAddr>>>,
    Path(run): Path<String>,
    Query(after): Query<AfterQuery>,
    headers: HeaderMap,
    upgrade: WebSocketUpgrade,
) -> Result<Response, ApiError> {
    require_origin(&gateway, &headers)?;
    gateway.attach_try(
        &headers,
        connection.map(|Extension(ConnectInfo(address))| address),
    )?;
    let cookie = headers
        .get(COOKIE)
        .and_then(|value| value.to_str().ok())
        .and_then(attach_cookie)
        .ok_or_else(ApiError::unauthorized)?;
    let run_id = RunId::new(run).map_err(|_| ApiError::bad_request())?;
    let attachment = gateway
        .attach(&run_id, cookie, after.after.unwrap_or(0))
        .await?;
    let max_write_buffer = gateway
        .config
        .limits
        .max_frame_bytes
        .saturating_mul(2)
        .max(gateway.config.limits.socket_buffer_bytes);
    Ok(upgrade
        .max_message_size(gateway.config.limits.max_frame_bytes)
        .max_frame_size(gateway.config.limits.max_frame_bytes)
        .max_write_buffer_size(max_write_buffer)
        .protocols(["ai6.guatiao"])
        .on_upgrade(move |socket| {
            serve_socket(
                browser_link::AppSocket::websocket(socket),
                gateway,
                attachment,
                run_id,
            )
        }))
}

pub(super) async fn serve_socket(
    socket: browser_link::AppSocket,
    gateway: Gateway,
    attachment: Attachment,
    run_id: RunId,
) {
    let mut attachment = attachment;
    let replay = std::mem::take(&mut attachment.replay);
    let (mode, connection_id, expires) = (
        attachment.mode,
        attachment.connection_id.clone(),
        attachment.expires,
    );
    let browser_link::AppSocket {
        mut sender,
        mut receiver,
    } = socket;
    for frame in replay {
        if sender.send(Message::Binary(frame.into())).await.is_err() {
            gateway.disconnect_connection(&run_id, &connection_id).await;
            return;
        }
    }
    loop {
        tokio::select! {
            _ = tokio::time::sleep_until(tokio::time::Instant::from_std(expires)) => {
                let _ = sender.send(Message::Close(Some(CloseFrame {
                    code: 1008,
                    reason: "attachment credential expired".into(),
                }))).await;
                break;
            }
            message = receiver.next() => match message {
                Some(Ok(Message::Binary(frame))) if mode == AttachMode::Write => {
                    if let Err(error) = gateway.submit_input(&run_id, &connection_id, frame.to_vec()).await {
                        // The viewer shows why the input did not go, when it is no fault of its own.
                        let close = match error {
                            GatewayError::NoStation | GatewayError::StationAway => {
                                Message::Close(Some(CloseFrame {
                                    code: 1013,
                                    reason: error.to_string().into(),
                                }))
                            }
                            _ => close_policy(),
                        };
                        let _ = sender.send(close).await;
                        break;
                    }
                }
                Some(Ok(Message::Binary(_))) | Some(Ok(Message::Text(_))) => {
                    let _ = sender.send(close_policy()).await;
                    break;
                }
                Some(Ok(Message::Close(_))) | None | Some(Err(_)) => break,
                Some(Ok(Message::Ping(payload))) => {
                    if sender.send(Message::Pong(payload)).await.is_err() { break; }
                }
                Some(Ok(Message::Pong(_))) => {}
            },
            event = attachment.next_frame(&gateway) => match event {
                Some(frame) => {
                    if sender.send(Message::Binary(frame.into())).await.is_err() { break; }
                }
                None => break,
            }
        }
    }
    gateway.disconnect_connection(&run_id, &connection_id).await;
}
