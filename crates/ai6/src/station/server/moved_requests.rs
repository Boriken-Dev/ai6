//! What a Run that holds a harness's own login or token, or a loadout's secrets, may be told of where to send its
//! requests.
//!
//! Such a credential names no address of its own, so the environment decides who receives it. A variable that says so
//! ([`moves_requests`]) is taken from a record only with a value a person with the right to the secrets has saved there.

use std::collections::BTreeMap;

use crate::directorates::m::roster::{Agent, AgentRoute};
use crate::directorates::q::LoadoutCatalog;
use crate::directorates::q::moving::moves_requests;

use super::{DaemonState, accounts};

/// The variables of `environment` that say where requests go and that nobody with the right to the secrets has saved in
/// `agent`'s record or a loadout's of `loadouts`. None where the configuration is this host's own files, whose writer
/// holds the secrets too. What the Station sets itself (its `os_env`, a Run's web proxy) is its own to say.
pub(super) fn unreviewed(
    state: &DaemonState,
    agent: &Agent,
    loadouts: &[String],
    environment: &BTreeMap<String, String>,
) -> Vec<String> {
    if !state.config.reviews_writes() {
        return Vec::new();
    }
    let loadout = state
        .station
        .credentials
        .catalog()
        .and_then(|catalog| catalog.combine(loadouts).ok().flatten());
    let limits = state.station.limits();
    environment
        .iter()
        .filter(|(name, _)| moves_requests(name))
        .filter(|(name, value)| {
            let saved = ((*name).clone(), (*value).clone());
            let by_station = limits.harness.os_env.contains(*name)
                && std::env::var(name).is_ok_and(|own| own == **value)
                || crate::station::egress::is_own_proxy(value);
            !by_station
                && !agent.reviewed_env.contains(&saved)
                && !loadout
                    .as_ref()
                    .is_some_and(|loadout| loadout.reviewed().contains(&saved))
        })
        .map(|(name, _)| name.clone())
        .collect()
}

/// Why a Run of `agent` is not started with `login`, a harness's own, beside `unreviewed`.
///
/// # Errors
///
/// The variables, and who can put it right; no value.
pub(super) fn check(agent: &str, login: &str, unreviewed: &[String]) -> Result<(), String> {
    if unreviewed.is_empty() {
        return Ok(());
    }
    Err(format!(
        "Agent {agent:?}: {} may say where {login} is sent, and nobody with the right to the \
         secrets has saved it: have such a person save the Agent's or the loadout's record that sets it (one an \
         overlay or a request sets goes in the Agent's), or take it out",
        unreviewed.join(", ")
    ))
}

/// [`check`] for `agent`, on `route`, where no pool serves it for `operation`: its harness signs in with the
/// login it keeps, or with a secret its route names.
///
/// # Errors
///
/// As [`check`].
pub(super) fn check_unpooled(
    state: &DaemonState,
    operation: Option<&str>,
    agent: &Agent,
    route: Option<&AgentRoute>,
    unreviewed: &[String],
) -> Result<(), String> {
    if unreviewed.is_empty()
        || accounts::source_of(state, operation, agent) != accounts::Source::Unpooled
    {
        return Ok(());
    }
    check(&agent.id, login_of(route), unreviewed)
}

/// [`check`] for what the Station itself asks of `route`, which claims no account of the pool that may serve it.
///
/// # Errors
///
/// As [`check`].
pub(super) fn check_route(
    agent: &Agent,
    route: &AgentRoute,
    unreviewed: &[String],
) -> Result<(), String> {
    check(&agent.id, login_of(Some(route)), unreviewed)
}

fn login_of(route: Option<&AgentRoute>) -> &'static str {
    if route.is_some_and(|route| !route.secrets.is_empty()) {
        "a secret of its route"
    } else {
        "the login of its harness"
    }
}

/// [`check`] for a review by `agent`, which signs in with the login of its harness, or what the Agent's own
/// `environment` carries, whatever pool serves the Agent's other work.
///
/// # Errors
///
/// As [`check`].
pub(super) fn check_review(
    state: &DaemonState,
    agent: &Agent,
    loadouts: &[String],
    environment: &BTreeMap<String, String>,
) -> Result<(), String> {
    let unreviewed = unreviewed(state, agent, loadouts, environment);
    check(&agent.id, "the login its review uses", &unreviewed)
}

/// Refuses the Run of a Mission, or the secrets of a charge, whose `loadouts` join one that holds secrets with one that
/// holds none and sets one of `unreviewed` in `environment`: what is joined with them says where the first one's
/// secrets go. A variable that a loadout with secrets sets itself was judged beside them.
///
/// # Errors
///
/// The loadout, its variables and who can put it right; no value.
pub(super) fn check_joined(
    catalog: &LoadoutCatalog,
    loadouts: &[String],
    unreviewed: &[String],
    environment: &BTreeMap<String, String>,
) -> Result<(), String> {
    let (holding, bare): (Vec<_>, Vec<_>) = loadouts
        .iter()
        .filter_map(|name| catalog.entry(name).ok())
        .partition(|loadout| !loadout.secret_names().is_empty());
    let Some(holder) = holding.first() else {
        return Ok(());
    };
    let sets = |loadout: &crate::directorates::q::Loadout, name: &String| {
        environment
            .get(name)
            .is_some_and(|value| loadout.sets(name, value))
    };
    for loadout in bare {
        let moved: Vec<&str> = unreviewed
            .iter()
            .filter(|name| sets(loadout, name) && !holding.iter().any(|holder| sets(holder, name)))
            .map(String::as_str)
            .collect();
        if !moved.is_empty() {
            return Err(format!(
                "loadout {:?}: {} may say where the secrets of loadout {:?}, which it is joined with here, are sent, \
                 and nobody with the right to the secrets has saved it: have such a person save the record of \
                 {:?}, or take it out",
                loadout.id(),
                moved.join(", "),
                holder.id(),
                loadout.id(),
            ));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::bootstrap::format::Format;

    #[test]
    fn what_is_joined_with_a_loadouts_secrets_does_not_say_where_they_go() {
        let catalog = LoadoutCatalog::from_text(
            Format::Toml,
            r#"
[loadout.wiki]
secrets = ["wiki"]
env = { WIKI_BASE_URL = "https://wiki.example" }
[loadout.web]
env = { HTTPS_PROXY = "http://b.example", RUST_LOG = "info" }
[loadout.web.operation.G]
env = { WIKI_BASE_URL = "https://wiki.example" }
[loadout.plain]
env = { RUST_LOG = "info" }
[secret.wiki]
provider = "registry"
key = "wiki"
env = "WIKI_TOKEN"
"#,
        )
        .unwrap();
        let environment: BTreeMap<String, String> = [
            ("HTTPS_PROXY", "http://b.example"),
            ("WIKI_BASE_URL", "https://wiki.example"),
        ]
        .map(|(name, value)| (name.to_owned(), value.to_owned()))
        .into();
        let check = |loadouts: &[&str], unreviewed: &[&str]| {
            let owned = |list: &[&str]| -> Vec<String> {
                list.iter().map(|name| (*name).to_owned()).collect()
            };
            check_joined(&catalog, &owned(loadouts), &owned(unreviewed), &environment)
        };
        let refused = check(&["wiki", "web"], &["HTTPS_PROXY", "WIKI_BASE_URL"]).unwrap_err();
        for said in ["web", "wiki", "HTTPS_PROXY"] {
            assert!(refused.contains(said), "{said}: {refused}");
        }
        // The secrets' own loadout says the same address, and no value is told.
        assert!(!refused.contains("WIKI_BASE_URL"), "{refused}");
        assert!(!refused.contains("example"), "{refused}");
        assert!(
            check(&["wiki", "web"], &[]).is_ok(),
            "a person with the right saved it"
        );
        assert!(
            check(&["web"], &["HTTPS_PROXY"]).is_ok(),
            "no secret is joined"
        );
        assert!(
            check(&["wiki", "plain"], &["HTTPS_PROXY"]).is_ok(),
            "the Agent's own"
        );
    }
}
