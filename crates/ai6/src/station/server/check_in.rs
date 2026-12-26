//! What a Station publishes about itself at each check-in.

use super::*;

/// The default Station identity, stable across restarts: read from `station-id` in the
/// AI6 state directory, or created there as `<host>-<random>` on first start. A restarted
/// daemon must keep its identity to renew its own Run leases and Registry records. The Station
/// asks for it as it starts, and so does the node it hosts in its own process, which starts first.
pub fn daemon_station_id(dir: &Path) -> String {
    let host = std::env::var("HOSTNAME")
        .or_else(|_| std::env::var("COMPUTERNAME"))
        .unwrap_or_else(|_| "localhost".to_owned());
    let fresh = || {
        let suffix = uuid::Uuid::new_v4().simple().to_string();
        format!("{host}-{}", &suffix[..8])
    };
    persisted_station_id(dir, fresh)
}

pub(super) fn persisted_station_id(dir: &Path, fresh: impl FnOnce() -> String) -> String {
    let path = dir.join("station-id");
    if let Ok(text) = fs::read_to_string(&path) {
        let id = text.trim().to_owned();
        if crate::directorates::registry::store::validate_station_id(&id).is_ok() {
            return id;
        }
    }
    let id = fresh();
    let _ = fs::create_dir_all(dir).and_then(|()| {
        fs::write(
            &path,
            format!(
                "{id}
"
            ),
        )
    });
    id
}

/// For each Operation in `served` with a checkout and no repository address (its `repository`,
/// or a Source's page), why its branches cannot be checked and the checkout's `origin`, redacted.
fn published_repository_notes(
    state: &DaemonState,
    served: &BTreeSet<&str>,
) -> BTreeMap<String, String> {
    use crate::station::source_reads::{RepositoryNote, operation_address};
    use crate::station::sources::build_source;
    let build = |provider: &str, settings: &crate::station::sources::SourceSettings| {
        build_source(&state.plugins, provider, settings)
    };
    state
        .roster
        .operations()
        .filter(|operation| served.contains(operation.id.as_str()))
        .filter_map(|operation| {
            let known = operation_address(operation, &build).is_ok();
            let note = RepositoryNote::of(operation, known)?;
            Some((operation.id.clone(), note.message))
        })
        .collect()
}

/// What the Source providers this Station loaded say of each instance of the Operations in
/// `served`: the page, the project and the intake labels, which a gateway cannot ask for.
fn published_source_facts(state: &DaemonState, served: &BTreeSet<&str>) -> crate::PublishedSources {
    use crate::station::limits::SourceLimits;
    use crate::station::sources::{build_source, source_facts, source_setups};
    let build = |provider: &str, settings: &crate::station::sources::SourceSettings| {
        build_source(&state.plugins, provider, settings)
    };
    state
        .roster
        .operations()
        .filter(|operation| served.contains(operation.id.as_str()))
        .map(|operation| {
            let instances = source_setups(operation, &SourceLimits::default())
                .into_iter()
                .filter_map(Result::ok)
                .filter_map(|setup| {
                    let facts = source_facts(&build, &setup.provider, &setup.settings);
                    // A provider this Station cannot build says nothing: the gateway falls back.
                    (facts != crate::SourceFacts::default())
                        .then(|| (setup.name, crate::published_source(&setup.provider, &facts)))
                })
                .collect();
            (operation.id.clone(), instances)
        })
        .filter(
            |(_, instances): &(String, BTreeMap<String, crate::PublishedSource>)| {
                !instances.is_empty()
            },
        )
        .collect()
}

pub(super) fn publish_station_check_in(state: &DaemonState) {
    let host = std::env::var("HOSTNAME")
        .or_else(|_| std::env::var("COMPUTERNAME"))
        .unwrap_or_else(|_| "localhost".to_owned());
    let active_runs = state.runs.lock().map(|runs| runs.len()).unwrap_or_default();
    let mut labels = BTreeMap::from([
        ("station".to_owned(), state.station_id.clone()),
        ("host".to_owned(), host.clone()),
        ("os".to_owned(), std::env::consts::OS.to_owned()),
    ]);
    labels.extend(state.station.labels.clone());
    let operations =
        crate::directorates::m::placement::present_checkouts(&state.roster, |operation| {
            local_theater_of(&state.station.theaters, operation).is_some()
        });
    // Every Operation this Station may place a Mission of: its `stations` list admits it and
    // any Theater it is bound to is one of this Station's. `operations` above is narrower (a
    // checkout here) and placement reads it as such.
    let runnable = if state.station.roles.contains(&StationRole::Execution) {
        state
            .roster
            .operations()
            .filter(|operation| {
                (operation.stations.is_empty() || operation.stations.contains(&state.station_id))
                    && operation
                        .theater
                        .as_deref()
                        .is_none_or(|id| state.station.theaters.find(id).is_some())
            })
            .map(|operation| operation.id.clone())
            .collect::<Vec<_>>()
    } else {
        Vec::new()
    };
    let roles = state
        .station
        .roles
        .iter()
        .map(|role| role.as_str())
        .collect::<Vec<_>>();
    let agent_roles = state.roster.roles().cloned().collect::<Vec<_>>();
    let mut check_in = crate::wire::CheckIn {
        common: ai6_diptel::station::CheckIn {
            host: Some(host.clone()),
            platform: Some(std::env::consts::OS.to_owned()),
            process_id: Some(std::process::id()),
            ..Default::default()
        },
        ..Default::default()
    };
    let catalog_bytes = state.station.limits().scheduler.role_catalog_bytes;
    match serde_json::to_vec(&agent_roles) {
        Ok(encoded) if catalog_bytes.allows(encoded.len()) => {
            check_in.agent_roles = Some(agent_roles);
        }
        Ok(_) => tracing::warn!(
            "Station role catalog exceeds the {catalog_bytes}-byte check-in budget \
             ([scheduler] role_catalog_bytes); Universal Exports role listing will omit the \
             global catalog"
        ),
        Err(error) => tracing::warn!(%error, "could not encode Station role catalog"),
    }
    // Another Station placing work here leaves these out of this Station's load.
    check_in.waiting_missions = Some(waiting_missions(state).unwrap_or_default());
    check_in.common.runnable_operations = runnable.clone();
    // Every roster Operation's ancestors, nearest first, so Universal Exports can authorize
    // down the tree of Operations without a roster of its own.
    let lineage: BTreeMap<String, Vec<String>> = state
        .roster
        .operations()
        .map(|operation| {
            (
                operation.id.clone(),
                state
                    .roster
                    .lineage(&operation.id)
                    .into_iter()
                    .map(str::to_owned)
                    .collect(),
            )
        })
        .collect();
    match serde_json::to_vec(&lineage) {
        Ok(encoded) if catalog_bytes.allows(encoded.len()) => {
            check_in.common.operation_lineage = Some(lineage);
        }
        Ok(_) => tracing::warn!(
            "the Operation tree exceeds the {catalog_bytes}-byte check-in budget \
             ([scheduler] role_catalog_bytes); Universal Exports will authorize each Operation \
             by its own rules and `*` alone"
        ),
        Err(error) => tracing::warn!(%error, "could not encode the Operation tree"),
    }
    // The names Operations are called by, for the people reading the board.
    check_in.common.operation_names = state
        .roster
        .operations()
        .filter_map(|operation| Some((operation.id.clone(), operation.name.clone()?)))
        .collect();
    // What each Source provider says of an instance, for the gateway, which loads none. Only the
    // Operations this Station serves; never a credential.
    let served: BTreeSet<&str> = operations
        .iter()
        .chain(runnable.iter())
        .map(String::as_str)
        .collect();
    check_in.common.repository_notes = published_repository_notes(state, &served);
    let sources = published_source_facts(state, &served);
    match serde_json::to_vec(&sources) {
        Ok(encoded) if catalog_bytes.allows(encoded.len()) => {
            check_in.common.source_facts = Some(sources);
        }
        Ok(_) => tracing::warn!(
            "the Source facts exceed the {catalog_bytes}-byte check-in budget \
             ([scheduler] role_catalog_bytes); Universal Exports will name no Source page"
        ),
        Err(error) => tracing::warn!(%error, "could not encode the Source facts"),
    }
    check_in.retirements = Some(agents::retirements(&state.roster, state.clock.now()));
    check_in.agent_clearances = agents::clearances(state);
    check_in.models = state.models.found();
    check_in.overlays = Some(overlay_desk::stored_report(state));
    check_in.config = Some(state.config.status());
    let policies: BTreeMap<String, OperationPolicy> = state
        .roster
        .operations()
        .filter_map(|operation| {
            OperationPolicy::from_roster(&state.roster, &operation.id)
                .ok()
                .map(|policy| (operation.id.clone(), policy))
        })
        .collect();
    match serde_json::to_vec(&policies) {
        Ok(encoded) if catalog_bytes.allows(encoded.len()) => {
            check_in.operation_policies = Some(policies);
        }
        Ok(_) => tracing::warn!(
            "Station placement policies exceed the {catalog_bytes}-byte check-in budget \
             ([scheduler] role_catalog_bytes); placement previews will be unavailable"
        ),
        Err(error) => tracing::warn!(%error, "could not encode Station placement policies"),
    }
    check_in.providers = provider_catalog(state);
    check_in.found_libraries = found_libraries(state);
    check_in.degraded = health::degradations(state);
    health::check_in_facts(state, &mut check_in);
    let mut theaters = state
        .transports
        .summaries(station_terminal(state, HarnessStdio::Terminal).is_ok());
    let running = runs_by_theater(state);
    for theater in &mut theaters {
        theater.runs = running.get(&theater.id).copied().unwrap_or_default();
    }
    check_in.theaters = Some(theaters);
    check_in.resources = Some(crate::station::resources::sample());
    check_in.resource_limits = Some(state.resource_limits());
    check_in.common.roles = roles.iter().map(|role| (*role).to_owned()).collect();
    check_in.common.capacity = if state.station.roles.contains(&StationRole::Execution) {
        state.mission_capacity()
    } else {
        0
    };
    check_in.common.running = active_runs;
    check_in.common.labels = labels;
    check_in.common.operations = operations;
    check_in.common.handlers = Some(available_handlers(state));
    check_in.common.settings = Some(
        state
            .config
            .wire_settings(settings_report::runtime_notices(state)),
    );
    check_in.queue = queue_entries(state);
    check_in.failed_starts = failed_start_entries(state);
    check_in.head_of_station = head_of_station::latest_report(state);
    check_in.intake_non_default = crate::station::sources::intake_non_defaults(&state.roster);
    check_in.node = state
        .station
        .node_hosting
        .map(|hosting| crate::wire::NodeReport {
            hosting: hosting.to_owned(),
        });
    match state.intake.check_in(&state.station_id, check_in) {
        Ok(()) => health::registry_answered(state),
        Err(error) => tracing::warn!(%error, "Station check-in failed"),
    }
}

#[cfg(test)]
mod tests {
    use super::super::test_support::*;
    use super::super::tests::*;
    use super::super::*;
    use crate::Source;
    use crate::directorates::m::config::MemoryProvider;
    use crate::directorates::q::safehouse::{
        ChangeLog, SafeHouseInfo, SafeHouseProvider, SafeHouseRun,
    };
    use crate::directorates::q::secret_kind::testing::revoked_for;
    use crate::directorates::q::terminal::{ExitInfo, Terminal, TerminalRun};
    use crate::directorates::registry::cables::{
        CableAction, CableGrant, CablePolicy, CableScope, CableTarget,
    };
    use crate::directorates::registry::store::FileRegistry;
    use crate::directorates::section_00::agent::{AgentHandler, AgentResume, AgentStart};
    use crate::guatiao::library::{Object, ProviderError, Registry};
    use crate::guatiao::{FromValue, Provider, Status, ToValue, Value};
    use coqui_acp_api::{LimitHit, LimitKind, Spend, UsageReport};
    use std::collections::VecDeque;
    use std::fs;
    use std::path::Path;
    use std::sync::Mutex;
    use std::sync::atomic::AtomicI64;

    #[test]
    fn the_default_station_id_survives_a_restart() {
        let dir = tempfile::tempdir().unwrap();
        let first = persisted_station_id(dir.path(), || "host-aaaa1111".to_owned());
        let second = persisted_station_id(dir.path(), || "host-bbbb2222".to_owned());
        assert_eq!(first, "host-aaaa1111");
        assert_eq!(second, first);
    }

    #[test]
    fn a_claim_that_failed_on_a_lost_link_is_tried_again_once_the_registry_answers() {
        let dir = tempfile::tempdir().unwrap();
        let state = control_only_state(dir.path(), "remote-harness");
        let lost = std::io::Error::from(std::io::ErrorKind::ConnectionAborted);
        for _ in 0..7 {
            health::claim_failed(&state, "lost-link", &lost);
        }
        assert!(health::claim_backed_off(&state, "lost-link"));
        // A claim the Registry refused is not forgiven by its answering something else.
        health::claim_failed(&state, "refused", &std::io::Error::other("a constraint"));
        // The next check-in that reaches the Registry: claims resume within one round.
        publish_station_check_in(&state);
        assert!(
            !health::claim_backed_off(&state, "lost-link"),
            "the wait the failures had grown to is not served after the Registry answers"
        );
        assert!(health::claim_backed_off(&state, "refused"));
    }

    #[test]
    fn the_check_in_lists_every_operation_the_station_may_place_a_mission_of() {
        use crate::directorates::m::theaters::{Theater, TheaterAccess, TransportAccess};
        let dir = tempfile::tempdir().unwrap();
        let mut state = test_state(
            dir.path(),
            "",
            "[agent.007]
handler = \"mock-agent\"
",
        );
        // G has a checkout here; R lives on a Theater this Station reaches; S names another
        // Station; T is bound to a Theater this Station does not have.
        let path = dir.path().join("operations.toml");
        let mut operations = fs::read_to_string(&path).unwrap();
        operations.push_str(
            "
[operation.R]
theater = \"freebsd-box\"
             [operation.S]
stations = [\"station-b\"]
             [operation.T]
theater = \"other-box\"
",
        );
        fs::write(&path, operations).unwrap();
        state.roster = Arc::new(Roster::read_dir(dir.path()).unwrap());
        state
            .station
            .theaters
            .insert(Theater::new(
                "freebsd-box",
                TheaterAccess::Transport(TransportAccess::new("mock-dir")),
            ))
            .unwrap();
        publish_station_check_in(&state);
        let stations = state.intake.stations(DEFAULT_LEASE).unwrap();
        let check_in = stations[0].check_in();
        assert_eq!(check_in.common.operations, ["G"]);
        assert_eq!(check_in.common.runnable_operations, ["G", "R"]);
    }

    const PUBLISHED_SOURCES: &str = "sources = { gh = { provider = \"github\", repo = \"o/r\", \
         site = \"https://github.example/o/r\", labels = [\"ai6:go\"], \
         token_env = \"AI6_TEST_SOURCE_FACTS_NAME\" } }\n";

    #[test]
    fn the_check_in_publishes_each_source_instances_page_and_intake_labels() {
        let dir = tempfile::tempdir().unwrap();
        let state = test_state(
            dir.path(),
            PUBLISHED_SOURCES,
            "[agent.007]
handler = \"mock-agent\"
",
        );
        publish_station_check_in(&state);
        let stations = state.intake.stations(DEFAULT_LEASE).unwrap();
        let check_in = stations[0].check_in();
        let published = check_in.common.source_facts.as_ref().unwrap();
        let instance = &published["G"]["gh"];
        assert_eq!(instance.provider, "github");
        assert_eq!(instance.web.as_deref(), Some("https://github.example/o/r"));
        assert_eq!(instance.intake_labels, ["ai6:go"]);
    }

    #[test]
    fn the_published_source_facts_carry_no_credential_name_or_value() {
        let dir = tempfile::tempdir().unwrap();
        let state = test_state(
            dir.path(),
            PUBLISHED_SOURCES,
            "[agent.007]
handler = \"mock-agent\"
",
        );
        publish_station_check_in(&state);
        let stations = state.intake.stations(DEFAULT_LEASE).unwrap();
        let check_in = stations[0].check_in();
        let text = serde_json::to_string(check_in.common.source_facts.as_ref().unwrap()).unwrap();
        assert!(text.contains("github.example"), "the facts were published");
        for secret in [
            "AI6_TEST_SOURCE_FACTS_NAME",
            "GH_TOKEN",
            "JIRA_TOKEN",
            "github.com",
        ] {
            assert!(!text.contains(secret), "{secret} leaked into {text}");
        }
    }
}
