//! What a Run that holds a harness's own login or token may be told of where to send its requests.
//!
//! Such a credential names no address of its own, so the environment decides who receives it. A variable that says so
//! ([`moves_requests`]) is taken from a record only with a value a person with the right to the secrets has saved there.

use std::collections::BTreeMap;

use crate::directorates::m::roster::Agent;
use crate::directorates::q::moving::moves_requests;

use super::DaemonState;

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

/// Why a Run of `agent` is not given the harness's own login of `account` beside `unreviewed`.
///
/// # Errors
///
/// The variables, and who can put it right; no value.
pub(super) fn check(agent: &str, account: &str, unreviewed: &[String]) -> Result<(), String> {
    if unreviewed.is_empty() {
        return Ok(());
    }
    Err(format!(
        "Agent {agent:?}: {} may say where the login of account {account} is sent, and nobody with the right to the \
         secrets has saved it: have such a person save the Agent's or the loadout's record that sets it (one an \
         overlay or a request sets goes in the Agent's), or take it out",
        unreviewed.join(", ")
    ))
}
