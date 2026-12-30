//! A Run of a route that names no account runs on the login its harness keeps for the Station's
//! user, and the profile in force says whether that is accepted.

use std::collections::BTreeMap;
use std::fs;
use std::path::Path;

use super::DaemonState;
use super::accounts::{self, Holder, Site};
use super::credentials;
use super::policies_tests::refusing_fact;
use super::routes::{OnRoute, implicit_pool};
use super::tests::test_state;
use crate::directorates::m::policies::OnUnmet;
use crate::directorates::m::roster::AgentRoute;

const AGENTS: &str = "[agent.007]\nhandler = \"mock-agent\"\n";
const HERE: Site = Site {
    resuming: false,
    on_station: true,
};

/// A Station whose user keeps a Codex login when `login` is given.
fn station(root: &Path, login: Option<&str>) -> DaemonState {
    let home = root.join("home");
    fs::create_dir_all(home.join(".codex")).unwrap();
    if let Some(login) = login {
        fs::write(home.join(".codex").join("auth.json"), login).unwrap();
    }
    let mut state = test_state(root, "", AGENTS);
    state.station = state
        .station
        .clone()
        .into_builder()
        .ambient_home(home)
        .build();
    state
}

/// A Codex route with no pool, holding the loadout secrets `secrets`.
fn route(secrets: &[&str]) -> OnRoute {
    let mut route = AgentRoute::new("codex");
    route.model = Some("m".to_owned());
    route.secrets = secrets.iter().map(|name| (*name).to_owned()).collect();
    let implicit = Some(implicit_pool("007", &route));
    OnRoute { route, implicit }
}

fn issue(state: &DaemonState, mission: &str, on: &OnRoute) -> Result<(), String> {
    let agent = state.roster.agent(Some("G"), "007").unwrap();
    credentials::issue_for_charge(
        state,
        Holder {
            id: mission,
            operation: Some("G"),
        },
        &agent,
        Some(on),
        (&[], true),
        HERE,
        &mut BTreeMap::new(),
    )
    .map(drop)
}

#[test]
fn a_route_without_an_account_uses_an_ambient_login_only_as_the_profile_allows() {
    let root = tempfile::tempdir().unwrap();
    let state = station(root.path(), Some("{}"));
    let on = route(&[]);

    // The shipped default reports it, naming the file, and the Run goes on.
    let finding = accounts::ambient_login(&state, "007", &on, HERE)
        .expect("the default profile does not refuse it")
        .expect("and reports it");
    assert_eq!(finding.key, "route.ambient_login");
    assert_eq!(finding.response, OnUnmet::Report);
    assert_eq!(finding.policy, "default");
    assert!(
        finding.line().contains(".codex/auth.json"),
        "{}",
        finding.line()
    );
    issue(&state, "mission-1", &on).expect("a Run on an ambient login starts under `default`");

    // A stricter profile, written as a `policies` record layer, refuses it, naming the file.
    state
        .config
        .use_policy(refusing_fact("route.ambient_login"));
    let refused = issue(&state, "mission-2", &on).unwrap_err();
    assert!(
        refused.contains("route.ambient_login")
            && refused.contains("\"strict\"")
            && refused.contains(".codex/auth.json"),
        "{refused}"
    );

    // Nothing is judged for a route that holds a credential of its own, or when the Station's
    // user keeps no login.
    assert_eq!(
        accounts::ambient_login(&state, "007", &route(&["key"]), HERE),
        Ok(None)
    );
    let bare = tempfile::tempdir().unwrap();
    let none = station(bare.path(), None);
    none.config.use_policy(refusing_fact("route.ambient_login"));
    assert_eq!(accounts::ambient_login(&none, "007", &on, HERE), Ok(None));
    issue(&none, "mission-1", &on).expect("no login, nothing to refuse");
}
