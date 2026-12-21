//! People's requests for another Station's host, taken from Universal Exports.
//!
//! The gateway mails a person's request to the Headquarters Station (`GET
//! /v1/station/host/next`), which asks the target's node itself: the gateway holds no node key and
//! never reaches the target. The answer goes back (`POST /v1/station/host/{id}/result`).

use std::sync::atomic::Ordering;

use super::DaemonState;
use crate::station::node::host::{HostAnswer, HostRequest, HostService, Outcome};
use crate::station::publisher::Agents;

/// Spawns the long-poll worker taking host requests queued at Universal Exports.
pub(super) fn spawn(state: &DaemonState) -> std::io::Result<()> {
    let Some(publisher) = &state.publisher else {
        return Ok(());
    };
    let (origin, token, tls) = publisher.link();
    let agents = Agents::new(tls);
    let base = state.clone();
    std::thread::Builder::new()
        .name("ai6-host-poll".to_owned())
        .spawn(move || {
            while !base.stopping.load(Ordering::Acquire) {
                let state = base.current();
                let wait = state.station.limits().sources.read_wait.0;
                let agent = agents.get(wait + wait);
                let Some(request) = next(&agent, &origin, &token, &state, wait) else {
                    continue;
                };
                if request.station != state.station_id {
                    continue;
                }
                let answered = answer(&state, &request);
                give(&agent, &origin, &token, &answered);
            }
        })?;
    Ok(())
}

/// What `request` comes to on this Station: asked of the target's host as the person, judged by
/// the profile in force.
pub(super) fn answer(state: &DaemonState, request: &HostRequest) -> HostAnswer {
    let service = HostService::new(
        state.plugins.host_run(),
        std::sync::Arc::clone(&state.intake),
        state.config.effective_policy(),
        state.station.limits().node.repair_request_life.0,
    )
    .limited(&state.station.limits().node);
    let mut answer = HostAnswer {
        id: request.id.clone(),
        station_id: state.station_id.clone(),
        status: 200,
        outcome: None,
        error: None,
    };
    match service.ask(
        &request.actor,
        &request.target,
        &request.ask,
        &request.reason,
        request.request.as_deref(),
    ) {
        Ok(outcome) => {
            answer.status = match &outcome {
                Outcome::Ran(_) => 200,
                Outcome::Waiting { .. } => 202,
                Outcome::Refused { .. } => 403,
            };
            answer.outcome = Some(outcome);
        }
        Err(error) => {
            answer.status = 502;
            answer.error = Some(error);
        }
    }
    answer
}

fn next(
    agent: &ureq::Agent,
    origin: &url::Url,
    token: &str,
    state: &DaemonState,
    wait: std::time::Duration,
) -> Option<HostRequest> {
    let pause = || std::thread::sleep(state.station.limits().scheduler.interval.0);
    let mut endpoint = origin.join("v1/station/host/next").ok()?;
    endpoint
        .query_pairs_mut()
        .append_pair("station", &state.station_id)
        .append_pair("wait_ms", &wait.as_millis().to_string());
    let response = agent
        .get(endpoint.as_str())
        .header("Authorization", &format!("Bearer {token}"))
        .call();
    let mut response = match response {
        Ok(response) if response.status().as_u16() == 200 => response,
        Ok(response) if response.status().as_u16() == 204 => return None,
        _ => {
            pause();
            return None;
        }
    };
    let body = response
        .body_mut()
        .with_config()
        .limit(
            state
                .station
                .limits()
                .sources
                .read_bytes
                .get()
                .unwrap_or(u64::MAX),
        )
        .read_to_vec()
        .ok()?;
    serde_json::from_slice(&body).ok()
}

fn give(agent: &ureq::Agent, origin: &url::Url, token: &str, answered: &HostAnswer) {
    let Ok(mut endpoint) = origin.join("v1/station/host/") else {
        return;
    };
    if let Ok(mut segments) = endpoint.path_segments_mut() {
        segments.pop_if_empty().push(&answered.id).push("result");
    }
    if let Err(error) = agent
        .post(endpoint.as_str())
        .header("Authorization", &format!("Bearer {token}"))
        .send_json(answered)
    {
        tracing::warn!(%error, "a host request could not be answered");
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;
    use std::time::Duration;

    use super::*;
    use crate::station::node::host::{Ask, HostRun};

    struct Down;

    impl HostRun for Down {
        fn run(
            &self,
            station: &str,
            _: &crate::directorates::q::transport::RunSpec,
        ) -> Result<crate::directorates::q::transport::Output, String> {
            Err(format!("Station {station:?} has published no node"))
        }
    }

    fn request(ask: Ask) -> HostRequest {
        HostRequest {
            id: "r1".to_owned(),
            station: "stn".to_owned(),
            target: "far".to_owned(),
            actor: "person:ana".to_owned(),
            ask,
            reason: "because".to_owned(),
            request: None,
        }
    }

    #[test]
    fn a_request_that_cannot_reach_its_host_is_answered_with_why_and_a_held_one_with_202() {
        let root = tempfile::tempdir().unwrap();
        let state = super::super::tests::test_state(root.path(), "", "");
        state.plugins.set_host_run(Arc::new(Down));
        // A profile a person chose that holds a rollback for a decision: the `default` takes it.
        state
            .config
            .set_effective_policy(crate::station::node::host::tests::holding_policy());
        let down = answer(&state, &request(Ask::Status));
        assert_eq!(down.status, 502);
        assert!(down.error.unwrap().contains("published no node"));
        assert!(down.outcome.is_none());
        let held = answer(&state, &request(Ask::Rollback { release: None }));
        assert_eq!(held.status, 202, "{held:?}");
        assert!(matches!(held.outcome, Some(Outcome::Waiting { .. })));
        let _ = Duration::ZERO;
    }
}
