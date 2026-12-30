//! Judging a Station's configuration as a whole: the snapshot, the bootstrap keys, the facts and the
//! provider library scan, against the effective policy the three layers make. A running Station
//! does it at start and at each revision; `ai6 config check` does it before a build is activated.

use std::path::Path;

use super::facts::{SealingFacts, SecretFacts, StationFacts};
use super::views::{BootstrapKeys, PluginScanKeys};
use super::{EffectivePolicy, Findings, Install, LimitsFile, PolicyLayers};
use crate::directorates::m::config::ConfigSnapshot;
use crate::directorates::m::theaters::Theaters;
use crate::directorates::q::LoadoutCatalog;
use crate::station::settings_status::SettingsNotice;

/// Everything a Station's configuration is judged with.
pub struct StationEvalInput<'a> {
    /// The Station's ID.
    pub station_id: &'a str,
    /// The configuration.
    pub snapshot: &'a ConfigSnapshot,
    /// The Theaters as they run (the record's and the ones set in code), when they differ from
    /// the snapshot's.
    pub effective_theaters: Option<&'a Theaters>,
    /// The loadouts as they run.
    pub catalog: Option<&'a LoadoutCatalog>,
    /// Where the secret files are kept.
    pub secrets_dir: Option<&'a Path>,
    /// The facts about the secrets of `catalog` as the loaded providers describe their settings
    /// ([`SecretFacts::described`]); without them the settings are judged by how they are written.
    pub secrets: Option<SecretFacts>,
    /// Whether the process runs elevated.
    pub elevated: bool,
    /// The sealing trust.
    pub sealing: SealingFacts,
    /// The inline credentials the account providers report.
    pub inline_pool_credentials: Vec<String>,
    /// The credentials written in secret providers' settings, as the loaded providers mark them.
    pub written_credentials: Vec<String>,
    /// The keys of the bootstrap file.
    pub bootstrap: Option<&'a BootstrapKeys>,
    /// What the provider library scan recorded.
    pub plugin_scan: Option<&'a PluginScanKeys>,
    /// The limits of the system file.
    pub system_limits: Option<&'a LimitsFile>,
}

/// What judging a Station's configuration made: the policy, the findings and the rules of the
/// `policies` record that were set aside.
#[derive(Debug, Clone)]
pub struct Evaluation {
    /// The policy the configuration was judged against.
    pub effective: EffectivePolicy,
    /// Every setting outside it.
    pub findings: Findings,
    /// A notice for each rule of the record that was not applied, and why.
    pub dropped: Vec<SettingsNotice>,
}

/// Judges `input` against the three layers' effective policy.
///
/// # Errors
///
/// A sentence when the layers do not make a policy, or a section does not read.
pub fn evaluate_candidate(
    input: &StationEvalInput<'_>,
) -> Result<(EffectivePolicy, Findings), String> {
    evaluate_with_notices(input).map(|evaluation| (evaluation.effective, evaluation.findings))
}

/// [`evaluate_candidate`], with what it set aside.
///
/// # Errors
///
/// As [`evaluate_candidate`].
pub fn evaluate_with_notices(input: &StationEvalInput<'_>) -> Result<Evaluation, String> {
    let install = Install::shipped()
        .map_err(|error| error.to_string())?
        .clone();
    let (layers, dropped) = PolicyLayers::new_setting_aside_held(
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
    let mut facts = StationFacts::of(
        &input.snapshot.roster,
        input.catalog,
        input.snapshot.settings.pins.as_ref(),
        input.secrets_dir,
        input.elevated,
    )
    .with_unex(&input.snapshot.settings.unex)
    .with_record_credentials(
        &input.snapshot.roster,
        input
            .effective_theaters
            .unwrap_or(&input.snapshot.settings.theaters),
        input.catalog,
    )
    .with_written_credentials(input.written_credentials.clone())
    .with_sealing(input.sealing.clone())
    .with_inline_pool_credentials(input.inline_pool_credentials.clone());
    if let Some(secrets) = &input.secrets {
        facts = facts.with_secrets(secrets.clone());
    }
    found.extend(effective.judge_facts(&facts)?.found);
    Ok(Evaluation {
        effective,
        findings: Findings { found },
        dropped,
    })
}

/// What judging a configuration before a program uses it found: the policy, the layers it was made
/// of, each finding and each reason it could not be judged at all.
///
/// A deployment reads it before it activates a build: [`refused`](Self::refused) is what a Station
/// or gateway starting on the same configuration would refuse to start on.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PolicyCheck {
    /// The policy in use, empty when no policy could be built.
    pub policy: String,
    /// The layers: `install`, `system FILE` or `no system file`, `record`.
    pub layers: Vec<String>,
    /// What was set aside without refusing (a rule of the record that a limit holds).
    pub notices: Vec<SettingsNotice>,
    /// Every setting outside the policy, each with its layer and whether it is refused.
    pub findings: Findings,
    /// Why the judging could not be done, or what it refused as a whole.
    pub errors: Vec<String>,
}

impl PolicyCheck {
    /// Whether the program would refuse to start, or to apply this configuration.
    #[must_use]
    pub fn refused(&self) -> bool {
        !self.errors.is_empty() || self.findings.refused().next().is_some()
    }

    /// The report, one line each: the policy and layers, `note`s, `error`s, then a `refuse` or
    /// `report` line per finding, then a count.
    #[must_use]
    pub fn lines(&self) -> Vec<String> {
        let mut lines = Vec::new();
        let policy = if self.policy.is_empty() {
            "none"
        } else {
            &self.policy
        };
        lines.push(format!(
            "policy {policy:?}: layers {}",
            self.layers.join(", ")
        ));
        lines.extend(
            self.notices
                .iter()
                .map(|notice| format!("note {}", notice.line())),
        );
        lines.extend(self.errors.iter().map(|error| format!("error {error}")));
        let mut refused = 0_usize;
        for finding in &self.findings {
            if finding.response == super::OnUnmet::Refuse {
                refused += 1;
                lines.push(format!("refuse {}", finding.refusal_line()));
            } else {
                lines.push(format!("report {}", finding.line()));
            }
        }
        let reported = self.findings.len() - refused;
        lines.push(format!(
            "{} refused, {reported} reported, {} errors",
            refused,
            self.errors.len()
        ));
        lines
    }
}
