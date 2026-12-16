//! Station settings reports at startup, after a live revision, and in check-in.

use std::collections::BTreeSet;
use std::path::Path;

use super::DaemonState;
use crate::directorates::m::config::ConfigSnapshot;
use crate::directorates::m::policies::facts::{SealingFacts, StationFacts};
use crate::directorates::m::policies::views::{BootstrapKeys, PluginScanKeys};
use crate::directorates::m::policies::{
    EffectivePolicy, Findings, Install, LimitsFile, PolicyLayers,
};
use crate::directorates::m::theaters::Theaters;
use crate::directorates::q::LoadoutCatalog;
use crate::station::settings_status::{SettingsNotice, log};

pub(super) struct StationEvalInput<'a> {
    pub(super) station_id: &'a str,
    pub(super) snapshot: &'a ConfigSnapshot,
    pub(super) effective_theaters: Option<&'a Theaters>,
    pub(super) catalog: Option<&'a LoadoutCatalog>,
    pub(super) secrets_dir: Option<&'a Path>,
    pub(super) elevated: bool,
    pub(super) sealing: SealingFacts,
    pub(super) inline_pool_credentials: Vec<String>,
    pub(super) bootstrap: Option<&'a BootstrapKeys>,
    pub(super) plugin_scan: Option<&'a PluginScanKeys>,
    pub(super) system_limits: Option<&'a LimitsFile>,
}

#[cfg(test)]
pub(super) fn evaluate_for_test(
    input: StationEvalInput<'_>,
) -> Result<(EffectivePolicy, Findings), String> {
    evaluate_candidate(&input)
}

pub(super) fn evaluate_candidate(
    input: &StationEvalInput<'_>,
) -> Result<(EffectivePolicy, Findings), String> {
    let install = Install::shipped()
        .map_err(|error| error.to_string())?
        .clone();
    let layers = PolicyLayers::new(
        install,
        input.system_limits.cloned(),
        input.snapshot.settings.policies.clone(),
    )
    .map_err(|error| error.to_string())?;
    let effective = layers.effective().map_err(|error| error.to_string())?;
    let mut found = Vec::new();
    found.extend(
        effective
            .judge_snapshot(
                input.snapshot,
                Some(input.station_id),
                input.effective_theaters,
            )?
            .found,
    );
    if let Some(bootstrap) = input.bootstrap {
        found.extend(effective.judge_bootstrap(bootstrap)?.found);
    }
    if let Some(scan) = input.plugin_scan {
        found.extend(effective.judge_plugin_scan(scan)?.found);
    }
    let facts = StationFacts::of(
        &input.snapshot.roster,
        input.catalog,
        input.snapshot.settings.pins.as_ref(),
        input.secrets_dir,
        input.elevated,
    )
    .with_unex(&input.snapshot.settings.unex)
    .with_sealing(input.sealing.clone())
    .with_inline_pool_credentials(input.inline_pool_credentials.clone());
    found.extend(effective.judge_facts(&facts)?.found);
    Ok((effective, Findings { found }))
}

pub(super) fn runtime_notices(state: &DaemonState) -> Vec<String> {
    let mut notices = Vec::new();
    for item in &state.station.bootstrap_refused {
        notices.push(format!("{}: {}", item.subject, item.reason));
    }
    for line in &state.station.key_file_notices {
        notices.push(line.clone());
    }
    if let Some(vault) = state.station.credentials.accounts.logins.vault() {
        let now = super::unix_now();
        if let Err(why) = vault.own_certificate(now)
            && !vault.trust().accepts_uncertified_stations()
        {
            notices.push(format!(
                "this Station is not certified ({why}): no Station wraps a scope key or seals a harness login for it"
            ));
        }
    }
    notices
}

pub(super) fn log_finding_changes(previous: &Findings, current: &Findings) {
    let seen: BTreeSet<String> = previous.found.iter().map(|f| f.line()).collect();
    for finding in &current.found {
        let line = finding.line();
        if !seen.contains(&line) {
            tracing::info!("ai6: {line}");
        }
    }
}

pub(super) fn refresh(state: &DaemonState) {
    let notices: BTreeSet<SettingsNotice> = runtime_notices(state)
        .into_iter()
        .map(SettingsNotice::fallback)
        .collect();
    state.config.update_settings_status(notices);
}

pub(super) fn log_changes(previous: &BTreeSet<SettingsNotice>, current: &BTreeSet<SettingsNotice>) {
    for notice in current {
        if !previous.contains(notice) {
            log("ai6", notice.clone());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::tests::test_state;
    use super::*;

    fn operation_fact_keys(operation_settings: &str) -> Vec<String> {
        let root = tempfile::tempdir().unwrap();
        let state = test_state(root.path(), operation_settings, "");
        let facts = StationFacts::of(&state.roster, None, None, None, false);
        EffectivePolicy::shipped_default()
            .judge_facts(&facts)
            .unwrap()
            .found
            .into_iter()
            .filter(|finding| finding.key.contains("rewritten_base"))
            .map(|finding| finding.key)
            .collect()
    }

    #[test]
    fn publishing_work_on_a_rewritten_base_is_outside_default_policy() {
        assert!(
            operation_fact_keys("").is_empty(),
            "the default leaves allow_rewritten_base false"
        );
        assert!(
            operation_fact_keys("workspace = { settings = { allow_rewritten_base = false } }\n")
                .is_empty()
        );
        let keys =
            operation_fact_keys("workspace = { settings = { allow_rewritten_base = true } }\n");
        assert_eq!(keys, ["operations.rewritten_base_allowed"]);
    }
}
