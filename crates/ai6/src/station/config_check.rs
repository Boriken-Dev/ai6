//! `ai6 config check`'s judgement of the policy: the stored configuration, the bootstrap file, the
//! standing facts and the provider libraries, against the three layers, as a Station starting on
//! them would judge them, with nothing started and nothing changed.

use super::elevation;
use super::plugins::{PluginPolicy, check_libraries_under};
use crate::bootstrap::{Bootstrap, Located};
use crate::directorates::m::config::ConfigSnapshot;
use crate::directorates::m::policies::check::{PolicyCheck, StationEvalInput, evaluate_candidate};
use crate::directorates::m::policies::{BootstrapKeys, SystemFile};
use crate::directorates::q::LoadoutCatalog;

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
        let builder = PluginPolicy::builder(snapshot.settings.pins.clone()).policy_handle(handle);
        match located.value.station.plugins.profile {
            Some(profile) => builder.profile(profile),
            None => builder,
        }
        .build()
    };
    let scan = check_libraries_under(&located.value.station.plugins.paths, &plugins);
    for line in scan.failed.iter().chain(&scan.unreadable) {
        check.notices.push(format!("provider libraries: {line}"));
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
