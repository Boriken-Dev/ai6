//! The errors the Station's endpoints answer with.

use super::*;

pub(super) async fn start_failure(
    state: &DaemonState,
    mission_id: &str,
    error: impl std::fmt::Display,
    safe_house: Option<SafeHouse>,
) -> ApiErrorResponse {
    credentials::release(state, mission_id);
    let mut message = error.to_string();
    if let Some(safe_house) = safe_house.filter(SafeHouse::is_isolated) {
        match tokio::task::spawn_blocking(move || safe_house.finish()).await {
            Ok(Ok(report)) if report.kept => {
                if let Ok(mut missions) = state.missions.lock() {
                    let _ = missions.set_safe_house(mission_id, report);
                }
            }
            Ok(Ok(_)) => {}
            Ok(Err(cleanup)) => {
                message.push_str(&format!("; safe-house cleanup failed: {cleanup}"));
            }
            Err(join_error) => {
                message.push_str(&format!("; safe-house cleanup worker failed: {join_error}"));
            }
        }
    }
    provider_error(message)
}

pub(super) async fn start_failure_with_run(
    state: &DaemonState,
    mission_id: &str,
    error: impl std::fmt::Display,
    run: guatiao::library::Object<dyn AgentSession>,
    safe_house: Option<SafeHouse>,
) -> ApiErrorResponse {
    let mut message = error.to_string();
    match tokio::task::spawn_blocking(move || run.close().map_err(|error| error.to_string())).await
    {
        Ok(Ok(())) => {}
        Ok(Err(error)) => message.push_str(&format!("; provider close failed: {error}")),
        Err(error) => message.push_str(&format!("; provider close worker failed: {error}")),
    }
    start_failure(state, mission_id, message, safe_house).await
}

#[derive(Debug, Serialize)]
pub(super) struct StartedMission {
    pub(super) mission: Mission,
    pub(super) handler_provider: String,
    pub(super) terminal_provider: String,
    pub(super) provider_id: Option<RunId>,
}

#[derive(Debug)]
pub(super) struct ApiErrorResponse(pub(super) StatusCode, pub(super) Json<ApiError>);

impl axum::response::IntoResponse for ApiErrorResponse {
    fn into_response(self) -> axum::response::Response {
        (self.0, self.1).into_response()
    }
}

pub(super) fn mission_error(error: MissionError) -> ApiErrorResponse {
    let status = match error {
        MissionError::NotFound => StatusCode::NOT_FOUND,
        MissionError::AlreadyExists
        | MissionError::InvalidTransition { .. }
        | MissionError::TerminalMission
        | MissionError::RunAlreadyAttached => StatusCode::CONFLICT,
        MissionError::EmptyPrompt | MissionError::InvalidOperation => StatusCode::BAD_REQUEST,
        MissionError::Persistence => StatusCode::INTERNAL_SERVER_ERROR,
    };
    ApiErrorResponse(
        status,
        Json(ApiError {
            error: format!("{error:?}"),
        }),
    )
}

pub(super) fn internal_error() -> ApiErrorResponse {
    ApiErrorResponse(
        StatusCode::INTERNAL_SERVER_ERROR,
        Json(ApiError {
            error: "internal state lock failed".to_owned(),
        }),
    )
}

pub(super) fn provider_error(error: impl std::fmt::Display) -> ApiErrorResponse {
    ApiErrorResponse(
        StatusCode::BAD_GATEWAY,
        Json(ApiError {
            error: error.to_string(),
        }),
    )
}

pub(super) fn runtime_error(error: impl std::fmt::Display) -> ApiErrorResponse {
    ApiErrorResponse(
        StatusCode::INTERNAL_SERVER_ERROR,
        Json(ApiError {
            error: error.to_string(),
        }),
    )
}

/// A start refusal no later try changes: the Mission fails with the reason, once.
pub(super) fn unstartable(reason: impl std::fmt::Display) -> ApiErrorResponse {
    ApiErrorResponse(
        StatusCode::UNPROCESSABLE_ENTITY,
        Json(ApiError {
            error: reason.to_string(),
        }),
    )
}

pub(super) fn configuration_error(error: impl std::fmt::Display) -> ApiErrorResponse {
    ApiErrorResponse(
        StatusCode::BAD_REQUEST,
        Json(ApiError {
            error: error.to_string(),
        }),
    )
}

pub(super) fn conflict(message: &str) -> ApiErrorResponse {
    ApiErrorResponse(
        StatusCode::CONFLICT,
        Json(ApiError {
            error: message.to_owned(),
        }),
    )
}

pub(super) fn bad_request(message: &str) -> ApiErrorResponse {
    ApiErrorResponse(
        StatusCode::BAD_REQUEST,
        Json(ApiError {
            error: message.to_owned(),
        }),
    )
}

pub(super) fn forbidden(message: &str) -> ApiErrorResponse {
    ApiErrorResponse(
        StatusCode::FORBIDDEN,
        Json(ApiError {
            error: message.to_owned(),
        }),
    )
}

pub(super) fn unavailable(message: &str) -> ApiErrorResponse {
    ApiErrorResponse(
        StatusCode::SERVICE_UNAVAILABLE,
        Json(ApiError {
            error: message.to_owned(),
        }),
    )
}

pub(super) fn capacity_error(message: impl Into<String>) -> ApiErrorResponse {
    ApiErrorResponse(
        StatusCode::TOO_MANY_REQUESTS,
        Json(ApiError {
            error: message.into(),
        }),
    )
}

#[cfg(test)]
mod tests {
    use std::collections::VecDeque;
    use std::fs;
    use std::path::Path;
    use std::sync::Mutex;
    use super::super::*;
    use crate::directorates::registry::store::FileRegistry;
    use crate::directorates::m::config::MemoryProvider;
    use crate::directorates::q::safehouse::{
        ChangeLog, SafeHouseInfo, SafeHouseProvider, SafeHouseRun,
    };
    use crate::directorates::q::terminal::{ExitInfo, Terminal, TerminalRun};
    use crate::directorates::registry::cables::{
        CableAction, CableGrant, CablePolicy, CableScope, CableTarget,
    };
    use crate::directorates::section_00::agent::{AgentHandler, AgentResume, AgentStart};
    use crate::guatiao::library::{Object, ProviderError, Registry};
    use crate::guatiao::{FromValue, Provider, Status, ToValue, Value};
    use coqui_acp_api::{LimitHit, LimitKind, Spend, UsageReport};
    use std::sync::atomic::AtomicI64;
    use crate::Source;
    use crate::directorates::q::secret_kind::testing::revoked_for;
    use super::super::tests::*;
    use super::super::test_support::*;

    async fn start_json_mission(state: &DaemonState) -> ApiErrorResponse {
        let started = start_mission(
            State(state.clone()),
            axum::extract::Path("mission-1".to_owned()),
            Json(StartMission {
                working_directory: None,
                initial_context: Vec::new(),
                environment: BTreeMap::new(),
            }),
        )
        .await;
        match started {
            Ok(_) => panic!("the Mission is refused before its harness starts"),
            Err(error) => error,
        }
    }

    /// A Mission whose handler speaks JSON is refused, with the reason, when the only terminal
    /// provider gives it a terminal, or when the Station pins one that does.
    #[tokio::test]
    async fn a_json_harness_is_refused_a_terminal_at_mission_start() {
        let root = tempfile::tempdir().unwrap();
        let mut state = test_state(root.path(), "", "[agent.007]\nhandler = \"json-agent\"\n");
        state.station = StationConfig::default();
        state.plugins = Arc::new(plugins::testing::terminal_choice(false));
        let ApiErrorResponse(status, Json(error)) = start_json_mission(&state).await;
        assert_eq!(status, StatusCode::BAD_REQUEST);
        assert!(
            error.error.contains("without a terminal (`pipe`)"),
            "{}",
            error.error
        );

        state.station = StationConfig::builder().terminal("pty").build();
        state.plugins = Arc::new(plugins::testing::terminal_choice(true));
        let ApiErrorResponse(status, Json(error)) = start_json_mission(&state).await;
        assert_eq!(status, StatusCode::BAD_REQUEST);
        assert!(error.error.contains("`pty` is pinned"), "{}", error.error);
        assert_eq!(
            mission_state(&state, "mission-1").state,
            MissionState::Queued,
            "a refused start leaves the Mission queued"
        );
    }
}
