//! The Agent Overlay Specification's session variables: what a consumer that runs an agent
//! session provides in the session's base environment (`spec/v0/environment.md`, "Session
//! variables"), so an overlay written once adapts to any harness.
//!
//! A variable is set only when its value is known and never empty, and a value already in the
//! environment (the Agent's, a route's, a loadout's) is kept: it was decided outside. None of them
//! is a secret.

use std::collections::BTreeMap;

use super::{DaemonState, accounts};
use crate::directorates::q::{Account, AccountKind};

/// This consumer, as the spec asks it named: the product's id, never the machine's.
pub(crate) const HOST: &str = "ai6";

/// What a session is, as far as its variables go.
pub(super) struct Session<'a> {
    /// The handler provider the harness runs under (`claude`, `codex`, `acp`, ...).
    pub(super) handler: &'a str,
    /// The model the session starts on, when one is chosen.
    pub(super) model: Option<&'a str>,
    /// The directory the session works in.
    pub(super) project_root: Option<&'a str>,
}

/// Sets `name` to `value` unless the environment already holds that name (in any case, as a
/// platform that ignores case would) or `value` is empty.
fn provide(environment: &mut BTreeMap<String, String>, name: &str, value: &str) {
    if value.is_empty() || environment.keys().any(|key| key.eq_ignore_ascii_case(name)) {
        return;
    }
    environment.insert(name.to_owned(), value.to_owned());
}

/// Who makes a harness's models, for the harnesses the spec lists a vendor for. A harness that
/// runs the models of several, or one this table does not know, has none.
fn vendor_of(harness: &str) -> Option<&'static str> {
    match harness {
        "claude-code" => Some("anthropic"),
        "codex" => Some("openai"),
        "antigravity" => Some("google"),
        _ => None,
    }
}

/// The session's own variables: the host, the harness and its vendor, the model and the project
/// root. They go into the base environment before the overlays are applied.
pub(super) fn provide_session(environment: &mut BTreeMap<String, String>, session: &Session<'_>) {
    provide(environment, "AGENTS_HOST", HOST);
    let harness = crate::station::overlays::harness_id(session.handler);
    provide(environment, "AGENTS_HARNESS", harness);
    provide(environment, "AGENT", harness);
    if let Some(vendor) = vendor_of(harness) {
        provide(environment, "AGENTS_VENDOR", vendor);
    }
    provide(
        environment,
        "AGENTS_MODEL",
        session.model.unwrap_or_default(),
    );
    if let Some(root) = session
        .project_root
        .filter(|root| std::path::Path::new(root).is_absolute() || root.starts_with('/'))
    {
        provide(environment, "AGENTS_PROJECT_ROOT", root);
    }
}

/// How the account signs in, in the spec's words, for the kinds AI6 knows.
fn kind_of(account: &Account) -> Option<&'static str> {
    match account.kind() {
        AccountKind::Provided => match account.kind_id() {
            "anthropic-api-key" | "openai-api-key" => Some("api-key"),
            crate::directorates::q::GATEWAY_KIND
            | crate::directorates::q::LEGACY_AUTH_TOKEN
            | "litellm"
            | "openwebui" => Some("gateway"),
            _ => None,
        },
        // A login or a token of the harness's own plan.
        _ => Some("subscription"),
    }
}

/// Who serves the account's models: the vendor of an API key, and of a harness's own login the
/// harness's vendor. A gateway names none.
fn provider_of(account: &Account, harness: &str) -> Option<&'static str> {
    match account.kind() {
        AccountKind::Provided => match account.kind_id() {
            "anthropic-api-key" => Some("anthropic"),
            "openai-api-key" => Some("openai"),
            _ => None,
        },
        _ => vendor_of(harness),
    }
}

/// The account variables of the account `holder` holds, once it is leased: its name in its pool,
/// how it signs in and who serves its models. A route's own login (an implicit pool) has no
/// label a person gave it, so it sets none.
pub(super) fn provide_account(
    state: &DaemonState,
    holder: &str,
    handler: &str,
    environment: &mut BTreeMap<String, String>,
) {
    let Some(held) = accounts::held(state, holder) else {
        return;
    };
    if super::routes::is_implicit(&held.pool) {
        return;
    }
    let Some(catalog) = state.station.credentials.catalog() else {
        return;
    };
    let Some(account) = catalog
        .pool(&held.pool)
        .and_then(|pool| pool.get(&held.account))
    else {
        return;
    };
    let harness = crate::station::overlays::harness_id(handler);
    provide(environment, "AGENTS_ACCOUNT", account.name());
    if let Some(kind) = kind_of(account) {
        provide(environment, "AGENTS_ACCOUNT_KIND", kind);
    }
    if let Some(provider) = provider_of(account, harness) {
        provide(environment, "AGENTS_ACCOUNT_PROVIDER", provider);
    }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use super::super::tests::{RECORDED_STARTS, test_state};
    use super::super::*;
    use super::{Session, provide_session};

    /// Every variable the AOS "Session variables" section names.
    const NAMES: [&str; 9] = [
        "AGENTS_HOST",
        "AGENTS_HARNESS",
        "AGENTS_VENDOR",
        "AGENT",
        "AGENTS_MODEL",
        "AGENTS_PROJECT_ROOT",
        "AGENTS_ACCOUNT",
        "AGENTS_ACCOUNT_KIND",
        "AGENTS_ACCOUNT_PROVIDER",
    ];

    /// The session variables an environment holds: none empty, and none a secret.
    fn held(environment: &BTreeMap<String, String>) -> BTreeMap<&'static str, String> {
        NAMES
            .iter()
            .filter_map(|name| Some((*name, environment.get(*name)?.clone())))
            .inspect(|(name, value)| {
                assert!(!value.is_empty(), "{name} is set empty");
                assert!(!value.contains("fake-"), "{name} holds a credential");
            })
            .collect()
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_run_sees_the_aos_session_variables() {
        let root = tempfile::tempdir().unwrap();
        let mission = format!("session-variables-{}", std::process::id());
        let state = test_state(
            root.path(),
            "workspace = { provider = \"mock-plain\", settings = { isolate = false } }\n",
            "[agent.007]\nhandler = \"mock-recorder\"\nmodel = \"fixture-model\"\n",
        );
        state
            .missions
            .lock()
            .unwrap()
            .create(
                MissionId::try_new(&mission).unwrap(),
                Some("G".to_owned()),
                "work".to_owned(),
                Some("007".to_owned()),
                None,
            )
            .unwrap();
        start_mission(
            State(state.clone()),
            axum::extract::Path(mission.clone()),
            Json(StartMission {
                working_directory: None,
                initial_context: Vec::new(),
                environment: BTreeMap::new(),
            }),
        )
        .await
        .map(drop)
        .map_err(|error| error.1.0.error.clone())
        .unwrap();
        let request = RECORDED_STARTS
            .lock()
            .unwrap()
            .iter()
            .find(|request| request.mission_id.as_str() == mission)
            .cloned()
            .expect("the handler was started");
        // Each known value, and none the Run does not know: the recorder is no vendor's harness
        // and the Agent has no account.
        assert_eq!(
            held(&request.environment),
            BTreeMap::from([
                ("AGENTS_HOST", "ai6".to_owned()),
                ("AGENTS_HARNESS", "mock-recorder".to_owned()),
                ("AGENT", "mock-recorder".to_owned()),
                ("AGENTS_MODEL", "fixture-model".to_owned()),
                ("AGENTS_PROJECT_ROOT", request.working_directory.clone()),
            ])
        );
        // The recorder's Run stays live; without this its event pump keeps the runtime, and so the
        // test, from ending.
        state
            .stopping
            .store(true, std::sync::atomic::Ordering::Release);
    }

    #[test]
    fn a_value_already_in_the_environment_is_kept_and_an_unknown_one_is_not_set() {
        let mut environment = BTreeMap::from([("agents_host".to_owned(), "outer".to_owned())]);
        provide_session(
            &mut environment,
            &Session {
                handler: "claude",
                model: None,
                project_root: Some("relative/dir"),
            },
        );
        assert_eq!(environment["agents_host"], "outer");
        assert!(!environment.contains_key("AGENTS_HOST"));
        assert_eq!(environment["AGENTS_HARNESS"], "claude-code");
        assert_eq!(environment["AGENT"], "claude-code");
        assert_eq!(environment["AGENTS_VENDOR"], "anthropic");
        assert!(!environment.contains_key("AGENTS_MODEL"), "no model chosen");
        assert!(
            !environment.contains_key("AGENTS_PROJECT_ROOT"),
            "a root is absolute"
        );
    }
}
