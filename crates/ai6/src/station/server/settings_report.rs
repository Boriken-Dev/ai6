//! Station settings reports at startup, after a live revision, and in check-in.

use std::collections::BTreeSet;

use super::DaemonState;
use crate::directorates::m::policies::Findings;
pub(super) use crate::directorates::m::policies::check::{
    Evaluation, StationEvalInput, evaluate_with_notices,
};
use crate::directorates::q::sealing::UNSET_FACTS;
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
        {
            notices.push(
                SettingsNotice::fallback(NoticeKind::Unavailable, STATION_CERTIFICATE).detail(
                    format!(
                        "this Station is not certified ({why}): no Station wraps a scope key or seals a harness login for it"
                    ),
                ),
            );
        }
    }
    notices
}

/// The subject of the notice that this Station holds no certificate.
const STATION_CERTIFICATE: &str = "station certificate";

/// Whether the log has said in one line that this Station has not set sealed secrets up, so the
/// lines that follow from it are left out of the log. They stay in the findings, the audit and
/// the status.
pub(super) fn sealing_is_unset(station: &super::StationConfig) -> bool {
    station
        .credentials
        .accounts
        .logins
        .vault()
        .is_some_and(|vault| vault.sealing_is_unset())
}

pub(super) fn log_finding_changes(previous: &Findings, current: &Findings, sealing_unset: bool) {
    for line in finding_changes(previous, current, sealing_unset) {
        tracing::info!("ai6: {line}");
    }
}

/// The lines of `current` that `previous` did not have, without those a Station with no sealing
/// set up has said in one line.
fn finding_changes(previous: &Findings, current: &Findings, sealing_unset: bool) -> Vec<String> {
    let seen: BTreeSet<String> = previous.found.iter().map(|f| f.line()).collect();
    current
        .found
        .iter()
        .filter(|finding| {
            !(sealing_unset
                && finding.section == "facts"
                && UNSET_FACTS.contains(&finding.key.as_str()))
        })
        .map(|finding| finding.line())
        .filter(|line| !seen.contains(line))
        .collect()
}

pub(super) fn refresh(state: &DaemonState) {
    let notices: BTreeSet<SettingsNotice> = runtime_notices(state).into_iter().collect();
    state
        .config
        .update_settings_status(notices, sealing_is_unset(&state.station));
}

pub(super) fn log_changes(
    previous: &BTreeSet<SettingsNotice>,
    current: &BTreeSet<SettingsNotice>,
    sealing_unset: bool,
) {
    for notice in current {
        let said_already = sealing_unset && notice.path == STATION_CERTIFICATE;
        if !said_already && !previous.contains(notice) {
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
    fn a_station_with_no_root_leaves_two_lines_out_of_the_log_and_nothing_out_of_the_findings() {
        let root = tempfile::tempdir().unwrap();
        let state = test_state(root.path(), "", "");
        let sealing = crate::directorates::m::policies::facts::SealingFacts {
            pins_no_root: true,
            station_not_certified: true,
            uncertified_stations: true,
            ..Default::default()
        };
        let facts = StationFacts::of(&state.roster, None, None, None, false).with_sealing(sealing);
        let found = EffectivePolicy::shipped_default()
            .judge_facts(&facts)
            .unwrap();
        let about = |lines: &[String], key: &str| lines.iter().any(|line| line.contains(key));
        let unset = super::finding_changes(&Default::default(), &found, true);
        let set = super::finding_changes(&Default::default(), &found, false);
        for key in super::UNSET_FACTS {
            assert!(
                found.found.iter().any(|finding| finding.key == key),
                "the profile is told of {key}"
            );
            assert!(!about(&unset, key), "{unset:?}");
            assert!(about(&set, key), "{set:?}");
        }
        assert!(about(&unset, "sealing.uncertified_stations"), "{unset:?}");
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
