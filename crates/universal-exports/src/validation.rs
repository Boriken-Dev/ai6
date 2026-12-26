//! Limits and checks on what a client or Station sends.

use super::*;

pub(super) fn prune_expired(inner: &mut Inner) {
    let now = Instant::now();
    inner.attach_tokens.retain(|_, timed| timed.expires > now);
    inner
        .connection_tickets
        .retain(|_, timed| timed.expires > now);
    for run in inner.runs.values_mut() {
        if run.lease.as_ref().is_some_and(|lease| lease.expires <= now) {
            run.lease = None;
        }
    }
}

/// The login limits with the tries one address may make at an attach route in a minute: every
/// attach counts, a right one too, so they are not held against an address for a sign-in's window.
pub(super) fn attach_limits(limits: &LoginLimits, tries: u64) -> LoginLimits {
    let mut attach = limits.clone();
    attach.tries.window_s = throttle::ASKED_WINDOW_S;
    attach.tries.per_address = u32::try_from(tries).unwrap_or(u32::MAX).max(1);
    attach
}

pub(super) fn pending_credential_capacity(config: &GatewayConfig) -> usize {
    config
        .limits
        .max_runs
        .saturating_mul(config.limits.max_clients_per_run)
        .clamp(16, 65_536)
}

pub(super) fn client_slots_or_max(limits: GatewayLimits) -> usize {
    limits.max_runs.saturating_mul(limits.max_clients_per_run)
}

pub(super) fn validate_input_frame(run_id: &RunId, frame: &[u8]) -> Result<u64, GatewayError> {
    let template = TerminalData::new(run_id.clone(), 1, TerminalDirection::Input, Vec::new())
        .map_err(|_| GatewayError::InvalidFrame)?;
    let resize_template =
        TerminalResize::new(run_id.clone(), 1, 80, 24).map_err(|_| GatewayError::InvalidFrame)?;
    let (terminal_schema, _) =
        terminal_frames(&template).map_err(|_| GatewayError::InvalidFrame)?;
    let (resize_schema, _) =
        resize_frames(&resize_template).map_err(|_| GatewayError::InvalidFrame)?;
    let mut receiver = FrameReceiver::new();
    receiver
        .accept(&terminal_schema)
        .map_err(|_| GatewayError::InvalidFrame)?;
    receiver
        .accept(&resize_schema)
        .map_err(|_| GatewayError::InvalidFrame)?;
    match receiver
        .accept(frame)
        .map_err(|_| GatewayError::InvalidFrame)?
        .ok_or(GatewayError::InvalidFrame)?
    {
        IncomingFrame::Terminal(data)
            if data.run_id() == run_id
                && data.direction() == TerminalDirection::Input
                && data.sequence() > 0 =>
        {
            Ok(data.sequence())
        }
        IncomingFrame::Resize(resize) if resize.run_id() == run_id && resize.sequence() > 0 => {
            Ok(resize.sequence())
        }
        IncomingFrame::Terminal(_) | IncomingFrame::Resize(_) => Err(GatewayError::Forbidden),
        IncomingFrame::Lifecycle(_)
        | IncomingFrame::Control(_)
        | IncomingFrame::Gap(_)
        | IncomingFrame::Closed(_) => Err(GatewayError::InvalidFrame),
    }
}

pub(super) fn validate_lifecycle_value(
    value: &guatiao::Value,
    operation_id: &OperationId,
    mission_id: &MissionId,
    run_id: &RunId,
    expected_sequence: u64,
) -> Result<(), GatewayError> {
    let map: &Map = value.try_as_ref().ok_or(GatewayError::InvalidFrame)?;
    let station = read_text(map, "operation_id")?;
    let mission = read_text(map, "mission_id")?;
    let run = read_text(map, "run_id")?;
    let state = read_text(map, "state")?;
    let sequence = read_sequence(map)?;
    if station != operation_id.as_str()
        || mission != mission_id.as_str()
        || run != run_id.as_str()
        || ai6_diptel::from_word::<RunState>(state).is_none()
        || sequence != expected_sequence
    {
        return Err(GatewayError::Forbidden);
    }
    Ok(())
}

/// The schema and value of a gap, when a sequence lies between `after` and `before`.
pub(super) fn gap_between(
    run_id: &RunId,
    after: u64,
    before: u64,
) -> Result<Option<[Vec<u8>; 2]>, GatewayError> {
    let Ok(gap) = ai6_diptel::TerminalGap::new(run_id.clone(), after, before) else {
        return Ok(None);
    };
    let (schema, value) = ai6_diptel::gap_frames(&gap).map_err(|_| GatewayError::InvalidFrame)?;
    Ok(Some([schema, value]))
}

pub(super) fn validate_terminal_output(
    value: &guatiao::Value,
    run_id: &RunId,
    expected_sequence: u64,
    max_frame_bytes: usize,
) -> Result<(), GatewayError> {
    let map: &Map = value.try_as_ref().ok_or(GatewayError::InvalidFrame)?;
    let run = read_text(map, "run_id")?;
    let direction = read_text(map, "direction")?;
    let sequence = read_sequence(map)?;
    let bytes: &[u8] = map
        .required("bytes")
        .map_err(|_| GatewayError::InvalidFrame)?
        .try_into()
        .map_err(|_| GatewayError::InvalidFrame)?;
    if run != run_id.as_str() || direction != "output" || sequence != expected_sequence {
        return Err(GatewayError::Forbidden);
    }
    if bytes.len() > max_frame_bytes {
        return Err(GatewayError::TooLarge);
    }
    Ok(())
}

pub(super) fn read_text<'a>(map: &'a Map, key: &str) -> Result<&'a str, GatewayError> {
    <&str>::try_from(map.required(key).map_err(|_| GatewayError::InvalidFrame)?)
        .map_err(|_| GatewayError::InvalidFrame)
}

fn read_sequence(map: &Map) -> Result<u64, GatewayError> {
    u64::try_from(
        map.required("sequence")
            .map_err(|_| GatewayError::InvalidFrame)?,
    )
    .map_err(|_| GatewayError::InvalidFrame)
}

#[cfg(test)]
mod tests {
    use super::super::*;
    use ai6::{FileRegistry, RoleAuthorizer};
    use ai6_diptel::{
        LifecycleEvent, RunState, TerminalData, TerminalDirection, TerminalResize,
        lifecycle_frames, resize_frames, terminal_frames,
    };
    use guatiao::library::ProviderError;
    use tokio_tungstenite::tungstenite::client::IntoClientRequest;
    use super::super::test_support::*;

    #[tokio::test]
    async fn typed_m_publisher_encodes_failed_state_and_binary_terminal_output() {
        let gateway = gateway();
        let (station, mission, run) = register(&gateway).await;
        assert_eq!(gateway.board_runs().await[0].updated_at, None);
        gateway
            .publish_lifecycle(
                "m-token-that-is-long-enough-for-testing",
                LifecycleEvent {
                    operation_id: station,
                    mission_id: mission,
                    run_id: run.clone(),
                    state: RunState::Failed,
                    reason: None,
                    sequence: 1,
                },
            )
            .await
            .unwrap();
        let board = gateway.board_runs().await;
        assert_eq!(board[0].state.as_deref(), Some("failed"));
        assert!(board[0].updated_at.is_some_and(|at| at > 0.0));
        gateway
            .publish_terminal_output(
                "m-token-that-is-long-enough-for-testing",
                run.clone(),
                2,
                vec![0xff, 0x00, 0x80],
            )
            .await
            .unwrap();

        let token = grant(&gateway, AttachMode::Read).await;
        let ticket = gateway.exchange_attach_token(&token).await.unwrap();
        let attachment = gateway.attach(&run, &ticket, 0).await.unwrap();
        assert_eq!(attachment.replay.len(), 4);
        let mut receiver = guatiao::value::wire::channel::Receiver::new();
        for frame in &attachment.replay {
            match receiver.accept(frame).unwrap() {
                guatiao::value::wire::channel::Received::Value { channel: 1, value } => {
                    let map: &Map = value.try_as_ref().unwrap();
                    assert_eq!(read_text(map, "state").unwrap(), "failed");
                    assert_eq!(read_text(map, "mission_id").unwrap(), "mission-a");
                }
                guatiao::value::wire::channel::Received::Value { channel: 2, value } => {
                    let map: &Map = value.try_as_ref().unwrap();
                    let bytes: &[u8] = map.required("bytes").unwrap().try_into().unwrap();
                    assert_eq!(bytes, [0xff, 0x00, 0x80]);
                }
                _ => {}
            }
        }
    }

    #[test]
    fn the_gateway_s_own_limits_default_to_the_record_s() {
        let limits = GatewayLimits::default();
        assert_eq!(limits.max_runs, 16);
        assert_eq!(limits.max_clients_per_run, 12);
        assert_eq!(limits.scrollback_events, 64);
        assert_eq!(limits.max_frame_bytes, 256 * 1024);
        assert_eq!(limits.max_input_frames_per_second, 40);
        assert_eq!(limits.input_queue_capacity, 64);
        assert_eq!(limits.fanout_capacity, 8);
        assert_eq!(
            limits.buffer_budget_bytes,
            ai6::Limit::at(512 * 1024 * 1024)
        );
        assert_eq!(limits.client_slots, ai6::Limit::at(100_000));
        assert_eq!(limits.socket_buffer_bytes, 256 * 1024);
        assert_eq!(limits.station_token_min_bytes, 32);
        assert_eq!(limits.origin_bytes, ai6::Limit::at(2048));
        let login = LoginLimits::default();
        assert_eq!(login.name_bytes, 64);
        assert_eq!(login.tries.window_s, 900);
        // An attach counts whatever comes of it, so an address gets its tries back in a minute.
        let attach = attach_limits(&login, 60);
        assert_eq!((attach.tries.per_address, attach.tries.window_s), (60, 60));
    }
}
