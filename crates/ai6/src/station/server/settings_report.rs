//! Station settings reports at startup, after a live revision, and in check-in.

use std::collections::BTreeSet;

use super::DaemonState;
use crate::directorates::m::policies::Findings;
pub(super) use crate::directorates::m::policies::check::{
    Evaluation, StationEvalInput, evaluate_with_notices,
};
use crate::station::settings_status::{NoticeKind, SettingsNotice, log};

#[cfg(test)]
pub(super) fn evaluate_for_test(
    input: StationEvalInput<'_>,
) -> Result<(crate::directorates::m::policies::EffectivePolicy, Findings), String> {
    evaluate_with_notices(&input).map(|evaluation| (evaluation.effective, evaluation.findings))
}

pub(super) fn runtime_notices(state: &DaemonState) -> Vec<SettingsNotice> {
    let mut notices = Vec::new();
    for item in &state.station.bootstrap_refused {
        notices.push(
            SettingsNotice::fallback(NoticeKind::NotApplied, item.subject.clone())
                .detail(item.reason.clone()),
        );
    }
    notices.extend(state.station.key_file_notices.iter().cloned());
    notices.extend(state.config.policy_dropped());
    #[cfg(feature = "cables-mcp")]
    notices.extend(super::secret_prompts::non_defaults(
        state.station.secret_settings(),
    ));
    if let Some(vault) = state.station.credentials.accounts.logins.vault() {
        let now = super::unix_now();
        if let Err(why) = vault.own_certificate(now)
            && !vault.trust().accepts_uncertified_stations()
            && !vault.sealing_is_unset()
        {
            notices.push(
                SettingsNotice::fallback(NoticeKind::Unavailable, "station certificate").detail(
                    format!(
                        "this Station is not certified ({why}): no Station wraps a scope key or seals a harness login for it"
                    ),
                ),
            );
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
    let notices: BTreeSet<SettingsNotice> = runtime_notices(state).into_iter().collect();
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
    use crate::directorates::m::policies::EffectivePolicy;
    use crate::directorates::m::policies::facts::StationFacts;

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
