//! The work whose Agent no account pool serves: what a saved record leaves unable to start.

use std::collections::{BTreeMap, BTreeSet};

use crate::directorates::m::charges::ChargeScope;
use crate::directorates::m::config::StoredRecord;
use crate::directorates::m::roster::Roster;

use super::{AccountPool, PoolChoice, RawPool, choose_pools};

/// The account pools of `records`, `[pool.<id>]` tables as a record holds them; one that is no
/// readable pool is left out.
pub fn pools_of_records(
    records: impl IntoIterator<Item = (String, StoredRecord)>,
) -> Vec<AccountPool> {
    records
        .into_iter()
        .filter_map(|(id, definition)| definition.read::<RawPool>().ok()?.into_pool(id).ok())
        .collect()
}

/// A sentence for each Agent of `roster` and place it works in where every route it has is refused
/// by `pools`, so nothing of it can start there. The places are Moneypenny's conversations for the
/// Agent `assistant`, the charges, and the Operations that list the Agent in `roster`. A route
/// through a pool that is not in `pools` counts as served: a Station may have it in its own records.
pub fn unserved_work(
    roster: &Roster,
    pools: &[AccountPool],
    assistant: Option<&str>,
) -> Vec<String> {
    let mut work: BTreeMap<(String, Option<String>), BTreeSet<String>> = BTreeMap::new();
    let mut does = |agent: &str, operation: Option<&str>, what: String| {
        work.entry((agent.to_owned(), operation.map(str::to_owned)))
            .or_default()
            .insert(what);
    };
    if let Some(agent) = assistant {
        does(agent, None, "Moneypenny's conversations".to_owned());
    }
    for (scope, charge) in roster.charges() {
        let operation = match &charge.scope {
            ChargeScope::Operation(operation) => Some(operation.as_str()),
            _ => None,
        };
        does(
            &charge.settings.agent,
            operation,
            format!("the charge {scope}"),
        );
    }
    for operation in roster.operations() {
        for agent in &operation.roster {
            does(
                agent,
                Some(&operation.id),
                format!("the Missions of Operation {}", operation.id),
            );
        }
    }
    work.into_iter()
        .filter_map(|((agent, operation), what)| {
            let operation = operation.as_deref();
            let refused = refused_everywhere(roster, pools, operation, &agent)?;
            let what = what.into_iter().collect::<Vec<_>>().join(", ");
            Some(format!(
                "Agent {agent} has no account it may use for {what}: {}",
                refused.join("; ")
            ))
        })
        .collect()
}

/// Why each route of `agent` is refused in `operation`; `None` when one is served, and for an
/// Agent the roster does not have or that has no route, which are told elsewhere.
fn refused_everywhere(
    roster: &Roster,
    pools: &[AccountPool],
    operation: Option<&str>,
    agent: &str,
) -> Option<Vec<String>> {
    let routes = roster.agent(operation, agent).ok()?.route_list();
    let ancestors: Vec<String> = operation
        .map(|id| roster.lineage(id).into_iter().map(str::to_owned).collect())
        .unwrap_or_default();
    let allowed = operation
        .and_then(|id| roster.operation(id).ok())
        .and_then(|operation| operation.pools.as_deref());
    let mut reasons = Vec::new();
    for route in &routes {
        let pinned = route.pool.as_deref();
        if pinned.is_some_and(|pinned| !pools.iter().any(|pool| pool.id() == pinned)) {
            return None;
        }
        let handler = Some(route.handler.as_str());
        match choose_pools(pools, handler, operation, &ancestors, allowed, pinned) {
            PoolChoice::Refused(reason) if !reasons.contains(&reason) => reasons.push(reason),
            PoolChoice::Refused(_) => {}
            PoolChoice::Unpooled | PoolChoice::Pools(_) => return None,
        }
    }
    (!reasons.is_empty()).then_some(reasons)
}

#[cfg(test)]
mod tests {
    use super::*;

    const AGENTS: &str = r#"
[agent.penny]
roles = ["assistant"]
handler = "acp"
pool = "grok"

[agent.keeper]
roles = ["charge"]
handler = "claude"

[agent.both]
roles = ["case-officer"]
[[agent.both.route]]
handler = "acp"
pool = "grok"
[[agent.both.route]]
handler = "claude"
"#;

    fn roster(operations: &str, charges: &str) -> Roster {
        let root = tempfile::tempdir().unwrap();
        for (file, text) in [
            ("agents.toml", AGENTS),
            ("operations.toml", operations),
            ("charges.toml", charges),
        ] {
            std::fs::write(root.path().join(file), text).unwrap();
        }
        Roster::read_dir(root.path()).unwrap()
    }

    fn grok() -> AccountPool {
        AccountPool::new("grok", "acp").operations(["boriken"])
    }

    #[test]
    fn moneypenny_on_a_pool_for_operations_alone_is_told() {
        let roster = roster("", "");
        let told = unserved_work(&roster, &[grok()], Some("penny"));
        assert_eq!(told.len(), 1, "{told:?}");
        assert!(
            told[0].starts_with(
                "Agent penny has no account it may use for Moneypenny's conversations: "
            ) && told[0].contains("\"grok\""),
            "{told:?}"
        );
        let open = grok().outside_operations(true);
        assert!(unserved_work(&roster, &[open], Some("penny")).is_empty());
        assert!(unserved_work(&roster, &[grok()], None).is_empty());
        assert!(
            unserved_work(&roster, &[], Some("penny")).is_empty(),
            "a pool that is not read may be a Station's own"
        );
    }

    #[test]
    fn a_charge_and_an_operations_agents_are_judged_where_they_work() {
        let roster = roster(
            "[operation.boriken]\nroster = [\"both\", \"penny\"]\n[operation.other]\nroster = [\"both\", \"penny\"]\n",
            "[charge.m]\nagent = \"keeper\"\n[charge.\"station:s1\"]\nagent = \"keeper\"\n",
        );
        let claude = AccountPool::new("claude", "claude");
        let told = unserved_work(&roster, &[grok(), claude], None);
        assert_eq!(told.len(), 1, "one served route is enough: {told:?}");
        assert!(
            told[0].starts_with(
                "Agent penny has no account it may use for the Missions of Operation other: "
            ),
            "{told:?}"
        );

        let claude = AccountPool::new("claude", "claude").operations(["boriken"]);
        let told = unserved_work(&roster, &[grok(), claude], None);
        assert_eq!(told.len(), 3, "{told:?}");
        assert!(
            told.iter().any(|line| line.starts_with(
                "Agent keeper has no account it may use for the charge m, the charge station:s1: "
            )),
            "{told:?}"
        );
    }
}
