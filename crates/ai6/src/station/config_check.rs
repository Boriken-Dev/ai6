//! `ai6 config check`'s judgement of the policy: the stored configuration, the bootstrap file, the
//! standing facts and the provider libraries, against the three layers, as a Station starting on
//! them would judge them, with nothing started and nothing changed.

use super::elevation;
use super::plugins::{LibraryCheck, PluginPolicy, Plugins, check_libraries_under};
use crate::bootstrap::{Bootstrap, Located};
use crate::directorates::m::charges::{ChargeScope, EVERY_STATION_SCOPE, M_SCOPE, coverage_gaps};
use crate::directorates::m::config::ConfigSnapshot;
use crate::directorates::m::policies::check::{PolicyCheck, StationEvalInput, evaluate_candidate};
use crate::directorates::m::policies::{BootstrapKeys, SystemFile};
use crate::directorates::q::LoadoutCatalog;
use crate::station::settings_status::{NoticeKind, SettingsClass, SettingsNotice};

/// Judges `snapshot`, the stored configuration `located`'s Station would run as `station`.
///
/// The sealing trust and the inline credentials of account providers are known only to a running
/// Station, so their facts are not judged here.
#[must_use]
pub fn check_station(
    located: &Located<Bootstrap>,
    snapshot: &ConfigSnapshot,
    station: &str,
) -> PolicyCheck {
    let mut check = PolicyCheck::default();
    check.layers.push("install".to_owned());
    let system: Option<SystemFile> = match located.system_policies() {
        Ok(system) => system,
        Err(error) => {
            check.layers.push("system file unreadable".to_owned());
            check.errors.push(format!("system policy file: {error}"));
            return check;
        }
    };
    check.layers.push(match &system {
        Some(system) => format!("system {}", system.path().display()),
        None => "no system file".to_owned(),
    });
    check.layers.push("record".to_owned());
    let bootstrap = BootstrapKeys::of(located);
    let handle = handle_for(located, snapshot.settings.policies.clone());
    let plugins = {
        let builder = PluginPolicy::builder(snapshot.settings.pins.clone())
            .pin_origins(snapshot.settings.pin_origins.clone())
            .policy_handle(handle);
        match located.value.station.plugins.profile {
            Some(profile) => builder.profile(profile),
            None => builder,
        }
        .build()
    };
    let scan = check_libraries_under(&located.value.station.plugins.scan_paths(), &plugins);
    for line in scan.failed.iter().chain(&scan.unreadable) {
        check.notices.push(
            SettingsNotice::fallback(NoticeKind::Unavailable, "provider libraries")
                .detail(line.clone()),
        );
    }
    check_charge_coverage(&mut check, snapshot, station, &scan.checked);
    // What a harness needs of its installation is the handler's to say: the libraries are loaded as
    // a Station loads them (nothing is started).
    let loaded = plugins.scan(&located.value.station.plugins.scan_paths());
    // One that cannot be loaded here (another user, another machine) leaves what its harness needs
    // unjudged, which is said and is no error.
    let told: Vec<&String> = scan.failed.iter().chain(&scan.unreadable).collect();
    for line in &loaded.scan_summary().failed {
        if !told.contains(&line) {
            check.notices.push(
                SettingsNotice::fallback(NoticeKind::Unavailable, "provider libraries")
                    .detail(format!("not loaded for this check: {line}")),
            );
        }
    }
    check_harness_installations(&mut check, snapshot, &loaded);
    check_repositories(&mut check, snapshot);
    check_uncharged_operations(&mut check, snapshot);
    if let Some(note) = snapshot.settings.unex.enrols_nobody() {
        check.notices.push(
            SettingsNotice::fallback(NoticeKind::Unavailable, "unex.sign_in_policy").detail(note),
        );
    }
    let secrets_dir = located.secrets_dir().ok();
    let catalog = (snapshot.settings.loadouts != LoadoutCatalog::default())
        .then_some(&snapshot.settings.loadouts);
    let input = StationEvalInput {
        station_id: station,
        snapshot,
        effective_theaters: None,
        catalog,
        secrets_dir: secrets_dir.as_deref(),
        elevated: elevation::is_elevated().unwrap_or(true),
        sealing: Default::default(),
        inline_pool_credentials: Vec::new(),
        bootstrap: Some(&bootstrap),
        plugin_scan: Some(&scan.policy_keys),
        system_limits: system.as_ref().map(SystemFile::limits),
    };
    match evaluate_candidate(&input) {
        Ok((effective, findings)) => {
            check.policy = effective.name().to_owned();
            check.findings = findings;
        }
        Err(error) => check.errors.push(error),
    }
    check
}

/// A notice for each Operation with a checkout path and no `repository` address: its branches
/// cannot be checked. A Source's repository page counts as an address, which only a running
/// Station can read, so an Operation with Sources is left to it. The checkout's `origin` is shown
/// as a suggestion to confirm, never used.
fn check_repositories(check: &mut PolicyCheck, snapshot: &ConfigSnapshot) {
    for operation in snapshot.roster.operations() {
        let known = !operation.sources.is_empty();
        if let Some(note) = crate::station::source_reads::RepositoryNote::of(operation, known) {
            check.notices.push(
                SettingsNotice::fallback(NoticeKind::Unavailable, "repository")
                    .detail(note.message),
            );
        }
    }
}

/// A notice for each Operation with no charge of its own: one may be left so on purpose, or an
/// apply that set no ceiling of `00` left it so.
fn check_uncharged_operations(check: &mut PolicyCheck, snapshot: &ConfigSnapshot) {
    let charges = snapshot.roster.charges();
    for operation in snapshot.roster.operations() {
        let scope = ChargeScope::Operation(operation.id.clone()).to_string();
        if !charges.contains_key(&scope) {
            check.notices.push(
                SettingsNotice::fallback(NoticeKind::Unavailable, "charge").detail(format!(
                    "Operation {} has no charge of its own, so nobody keeps it: M only verifies its \
                     Missions, once one has waited M's `stuck_verifying_after`; add a \
                     `[charge.\"{scope}\"]` record, whose Agent holds `00` there, so the \
                     Operation's `clearance` must be `00` (it is {})",
                    operation.id, operation.clearance,
                )),
            );
        }
    }
}

/// Judges the rule that M and every Station always have a charge: an error for each of `m` and
/// `station` (the id checked, when there is one) with no charge, and a notice for a charge whose
/// Agent needs a handler no provider library found here looks like. The handlers a Station
/// serves are known only to a running one, so that part names a library by its file name and
/// is a notice, never an error.
fn check_charge_coverage(
    check: &mut PolicyCheck,
    snapshot: &ConfigSnapshot,
    station: &str,
    libraries: &[LibraryCheck],
) {
    let roster = &snapshot.roster;
    let gaps = coverage_gaps(
        roster.charges().keys(),
        (!station.is_empty()).then_some(station),
    );
    for gap in &gaps {
        check.errors.push(if gap == M_SCOPE {
            "charge: M has no charge; add a `[charge.m]` record".to_owned()
        } else {
            format!(
                "charge: Station {station} has no charge; add a `[charge.\"{gap}\"]` record, or a `[charge.\"{EVERY_STATION_SCOPE}\"]` template for every Station without its own"
            )
        });
    }
    let control = snapshot
        .settings
        .station
        .roles
        .as_ref()
        .is_none_or(|roles| roles.iter().any(|role| role == "control"));
    let mut judged = Vec::new();
    if !gaps.iter().any(|gap| gap == M_SCOPE) && control {
        judged.push(("m", roster.charges().get(M_SCOPE).cloned()));
    }
    if !station.is_empty() && !gaps.iter().any(|gap| gap != M_SCOPE) {
        judged.push(("Station", roster.station_charge(station)));
    }
    for (whose, charge) in judged {
        let Some(charge) = charge else { continue };
        let Ok(agent) = roster.agent(None, &charge.settings.agent) else {
            continue;
        };
        let handlers: Vec<String> = if agent.is_routed() {
            agent
                .routes
                .iter()
                .map(|route| route.handler.clone())
                .collect()
        } else {
            agent.handler.iter().cloned().collect()
        };
        if !handlers.is_empty()
            && !handlers
                .iter()
                .any(|handler| library_for(handler, libraries))
        {
            check.notices.push(
                SettingsNotice::fallback(NoticeKind::Unavailable, "charge").detail(format!(
                    "the Agent {} of {whose}'s charge needs the handler {} and no provider library found here is named for one (a running Station knows the handlers it has)",
                    charge.settings.agent,
                    handlers.join(" or "),
                )),
            );
        }
    }
}

/// Judges what the harnesses of the roster's Agents need from their installation, as a Station's
/// own health does: the handlers `scan` found are built (nothing is started), and each program or
/// file one needs that is not there is a notice naming its path. A handler no library here
/// provides is [`check_charge_coverage`]'s to say.
fn check_harness_installations(
    check: &mut PolicyCheck,
    snapshot: &ConfigSnapshot,
    plugins: &Plugins,
) {
    let roster = &snapshot.roster;
    let agents: Vec<_> = roster
        .agent_ids()
        .filter_map(|id| roster.agent(None, id).ok())
        .collect();
    let environment: std::collections::BTreeMap<String, String> = std::env::var("PATH")
        .map(|path| std::collections::BTreeMap::from([("PATH".to_owned(), path)]))
        .unwrap_or_default();
    let harnesses = crate::station::degraded::harnesses_of(plugins, &agents, &environment);
    for found in crate::station::degraded::missing_companions(&harnesses, &environment) {
        check.notices.push(
            SettingsNotice::fallback(NoticeKind::Unavailable, "harness")
                .detail(format!("{}: {}", found.subject, found.reason)),
        );
    }
}

/// Whether one of `libraries` is the handler `handler`'s: a file named for the `ai6-agent-<id>`
/// crate, either spelling of the separator.
fn library_for(handler: &str, libraries: &[LibraryCheck]) -> bool {
    let wanted = format!(
        "ai6_agent_{}",
        handler.to_ascii_lowercase().replace('-', "_")
    );
    libraries.iter().any(|library| {
        let name = library.path.rsplit(['/', '\\']).next().unwrap_or_default();
        name.to_ascii_lowercase()
            .replace('-', "_")
            .contains(&wanted)
    })
}

/// The effective policy a command acts under: the install's, the system file's limits and the stored
/// `policies` record `provider` holds, laid together as a Station starting here would, with a rule of
/// the record at a held key left out. With no provider, or one that cannot be read, or limits and a
/// record that make no policy, it is the shipped `default`: the command's own refusal says why it
/// could not do better.
#[must_use]
pub fn command_policy(
    located: &Located<Bootstrap>,
    provider: Option<&dyn crate::ConfigProvider>,
) -> crate::directorates::m::policies::PolicyHandle {
    let record = provider
        .and_then(|provider| provider.load_degraded("").ok())
        .map(|snapshot| snapshot.settings.policies)
        .unwrap_or_default();
    handle_for(located, record)
}

/// [`command_policy`] for the `policies` record `record`, which the caller has read.
#[must_use]
pub fn handle_for(
    located: &Located<Bootstrap>,
    record: crate::directorates::m::policies::PoliciesRecord,
) -> crate::directorates::m::policies::PolicyHandle {
    use crate::directorates::m::policies::{Install, PoliciesRecord, PolicyHandle, PolicyLayers};
    let limits = located
        .system_policies()
        .ok()
        .flatten()
        .map(|system| system.limits().clone());
    let made = Install::shipped().ok().and_then(|install| {
        PolicyLayers::new_setting_aside_held(install.clone(), limits.clone(), record)
            .and_then(|(layers, _)| layers.effective())
            .ok()
            .or_else(|| {
                PolicyLayers::new_setting_aside_held(
                    install.clone(),
                    limits,
                    PoliciesRecord::default(),
                )
                .and_then(|(layers, _)| layers.effective())
                .ok()
            })
    });
    made.map_or_else(PolicyHandle::default, |effective| {
        PolicyHandle::new(std::sync::Arc::new(effective))
    })
}

#[cfg(feature = "station-tls")]
/// The host an endpoint of a node names: `tcp://HOST:PORT`, `ws://`, `wss://` and the like. A pipe
/// or a serial line names none.
fn endpoint_host(endpoint: &str) -> Option<&str> {
    let (scheme, rest) = endpoint.split_once("://")?;
    if matches!(scheme, "pipe" | "serial" | "stdio") {
        return None;
    }
    let authority = rest.split(['/', '?']).next()?;
    let host = match authority.strip_prefix('[') {
        Some(inner) => inner.split(']').next()?,
        None => authority
            .rsplit_once(':')
            .map_or(authority, |(host, _)| host),
    };
    (!host.is_empty()).then_some(host)
}

/// A note for each Theater that reaches over ssh a host where a Station serves its node: that
/// Station's node record, which the caller has verified, names the host in one of its endpoints. The Theater
/// `access = { station = "<id>" }` reaches the same host through the node, with the grants AI6
/// keeps and the audit AI6 writes, so the note says which to use.
#[cfg(feature = "station-tls")]
#[must_use]
pub fn ssh_theaters_on_station_hosts(
    theaters: &crate::directorates::m::theaters::Theaters,
    nodes: &[crate::directorates::registry::node_grants::StationNode],
) -> Vec<SettingsNotice> {
    use crate::directorates::m::theaters::TheaterAccess;
    let mut notes = Vec::new();
    for theater in theaters.reachable() {
        let TheaterAccess::Ssh(ssh) = &theater.access else {
            continue;
        };
        for node in nodes {
            let there = node.endpoints.iter().any(|endpoint| {
                endpoint_host(endpoint).is_some_and(|host| host.eq_ignore_ascii_case(&ssh.host))
            });
            if there {
                notes.push(
                    SettingsNotice::new(
                        SettingsClass::Configured,
                        NoticeKind::Other("ssh_on_station_host".to_owned()),
                        format!("Theater {:?}", theater.id),
                    )
                    .value(&ssh.host)
                    .detail(format!(
                        "reaches that host over ssh, where Station {:?} serves a Bohio node: `access = {{ station = {:?} }}` reaches it through the node, with the grants and audit AI6 keeps",
                        node.station, node.station
                    )),
                );
            }
        }
    }
    notes
}

#[cfg(all(test, feature = "station-tls"))]
mod tests {
    use super::*;
    use crate::directorates::m::theaters::{SshAccess, Theater, TheaterAccess, Theaters};
    use crate::directorates::registry::node_grants::StationNode;

    fn node(station: &str, endpoint: &str) -> StationNode {
        StationNode::unsigned(
            station,
            format!("sha256:{}", "ab".repeat(32)),
            vec![endpoint.to_owned()],
            "ai6",
            "1",
            1.0,
        )
    }

    fn theaters() -> Theaters {
        let mut theaters = Theaters::default();
        for (id, host) in [("b-ssh", "HOST-B.example"), ("other", "elsewhere.example")] {
            theaters
                .insert(Theater::new(id, TheaterAccess::Ssh(SshAccess::new(host))))
                .unwrap();
        }
        theaters
    }

    #[test]
    fn an_ssh_theater_on_a_station_host_is_reported() {
        let notes =
            ssh_theaters_on_station_hosts(&theaters(), &[node("b", "tcp://host-b.example:0")]);
        assert_eq!(notes.len(), 1, "{notes:?}");
        let line = notes[0].line();
        assert!(
            line.contains("\"b-ssh\"") && line.contains("station = \"b\""),
            "{line}"
        );
    }

    #[test]
    fn a_node_on_a_pipe_names_no_host() {
        assert!(ssh_theaters_on_station_hosts(&theaters(), &[node("b", "pipe://node")]).is_empty());
    }

    #[test]
    fn an_endpoint_names_its_host() {
        assert_eq!(endpoint_host("tcp://192.0.2.1:0"), Some("192.0.2.1"));
        assert_eq!(
            endpoint_host("wss://node.example/path"),
            Some("node.example")
        );
        assert_eq!(endpoint_host("tcp://[::1]:0"), Some("::1"));
        assert_eq!(endpoint_host("pipe://x"), None);
        assert_eq!(endpoint_host("not an endpoint"), None);
    }
}
