//! What a Station gives a Run for its secret tools: the relay its prompts travel by, green ink for
//! the person's word on each use, and an audit row for each thing that happens to a secret.

use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

use coqui_acp_secrets::{Approval, Decision, Settings, ToolDefinition};
use sha2::{Digest, Sha256};

use super::PromptRelay;
use super::runs::{AuditRow, RunSecretsConfig, UseApprover};
use crate::bounds::{Limit, one_line_cut};
use crate::directorates::registry::store::AuditRecord;
use crate::station::server::DaemonState;
use crate::station::server::cables_mcp::SecretDesk;
use crate::station::server::green_ink::{Desk, UseAsked, UseDecision};

/// Who a Run is, for what is asked and written about it.
#[derive(Clone)]
pub(in crate::station::server) struct RunFacts {
    pub(in crate::station::server) operation: String,
    pub(in crate::station::server) mission: String,
    pub(in crate::station::server) agent: String,
    /// The Run's working directory.
    pub(in crate::station::server) directory: PathBuf,
}

/// The one line of an [`Approval`] that names it and the whole of it, as the person is shown it.
///
/// The target is bounded by what green ink accepts, so it carries a short summary and the digest
/// of the whole text: two approvals that differ anywhere are two targets. The summary takes what the
/// digest leaves of `bound` (`[approvals] target_bytes`) and ends in `…` when it was cut.
#[must_use]
pub(in crate::station::server) fn describe(approval: &Approval, bound: Limit) -> (String, String) {
    use coqui_acp_secrets::Action;
    let mut text = format!("Secret {:?}", approval.secret);
    if let Some(handle) = &approval.handle {
        text.push_str(&format!(" (handle {handle})"));
    }
    text.push('\n');
    let summary = match &approval.action {
        Action::WriteFile {
            path,
            mode,
            mode_applied,
            overwrite,
            under_roots,
        } => {
            text.push_str(&format!(
                "Write it to the file {}\nmode {mode:o}{}; {}; {}\n",
                path.display(),
                if *mode_applied {
                    ""
                } else {
                    " (not applied here)"
                },
                if *overwrite {
                    "replacing an existing file"
                } else {
                    "a new file"
                },
                if *under_roots {
                    "under the Run's folders, which the Agent can read back"
                } else {
                    "outside the Run's folders"
                },
            ));
            format!("write to {}", path.display())
        }
        Action::RunCommand {
            variable,
            command,
            program,
            target,
            cwd,
        } => {
            text.push_str(&format!(
                "Run {command}\nwith the secret in ${variable}\nprogram {}{}\nin {}\n",
                program.display(),
                target
                    .as_ref()
                    .map_or_else(String::new, |t| format!(" (a link to {})", t.display())),
                cwd.display(),
            ));
            format!("run {command} with ${variable}")
        }
        Action::ShowCommand {
            command,
            program,
            target,
            cwd,
        } => {
            text.push_str(&format!(
                "Run {command} and show its output\nprogram {}{}\nin {}\n",
                program.display(),
                target
                    .as_ref()
                    .map_or_else(String::new, |t| format!(" (a link to {})", t.display())),
                cwd.display(),
            ));
            format!("show the output of {command}")
        }
        Action::ShowEnv { name } => {
            text.push_str(&format!("Show the Station's environment variable {name}\n"));
            format!("show ${name}")
        }
        _ => "use".to_owned(),
    };
    if let Some(notice) = approval.notice {
        text.push_str(notice);
        text.push('\n');
    }
    let digest = Sha256::digest(text.as_bytes());
    let digest = format!(" #{}", data_encoding::HEXLOWER.encode(&digest[..8]));
    let room = bound.get().map_or(Limit::UNBOUNDED, |most| {
        Limit::at(most.saturating_sub(digest.len() as u64))
    });
    let target = format!("{}{digest}", one_line_cut(&summary, room));
    (target, text)
}

/// Asks the person through green ink (kind `secret-use`) and reads their word back.
pub(in crate::station::server) struct GreenInkApprover {
    state: DaemonState,
    desk: Desk,
    facts: RunFacts,
    run: String,
    wait: Duration,
    poll: Duration,
}

impl UseApprover for GreenInkApprover {
    fn decide(&self, approval: &Approval) -> Result<Decision, String> {
        let bound = self.state.station.limits().approvals.target_bytes;
        let (target, reason) = describe(approval, bound);
        let id = self.desk.ask_secret_use(UseAsked {
            operation: self.facts.operation.clone(),
            mission: self.facts.mission.clone(),
            run: self.run.clone(),
            agent: self.facts.agent.clone(),
            target,
            reason,
            wait: self.wait,
        })?;
        let until = Instant::now() + self.wait + self.poll;
        loop {
            let decided = self
                .desk
                .secret_use_decision(&self.facts.operation, &id)
                .map_err(|error| error.to_string())?;
            match decided {
                Some(UseDecision::Once) => return Ok(Decision::Once),
                Some(UseDecision::Session) => return Ok(Decision::Session),
                Some(UseDecision::Refused) => return Ok(Decision::Deny),
                None if Instant::now() >= until => return Ok(Decision::Deny),
                None => std::thread::sleep(self.poll),
            }
        }
    }
}

fn audit_row(state: &DaemonState, facts: &RunFacts) -> AuditRow {
    let (state, operation, agent, clock) = (
        state.clone(),
        facts.operation.clone(),
        facts.agent.clone(),
        state.clock.clone(),
    );
    Arc::new(move |action: &str, target: String| {
        // What is cut here is a name or a path, never a value.
        let target = one_line_cut(&target, state.station.limits().audit.target_bytes);
        let record = AuditRecord {
            id: format!("{action}-{}", uuid::Uuid::new_v4().simple()),
            actor: format!("agent:{agent}"),
            action: action.to_owned(),
            operation: operation.clone(),
            resource: None,
            target,
            at: clock.now() as f64,
        };
        if let Err(error) = state.intake.record_audit(&record) {
            tracing::error!(%error, "audit record {action} was not written");
        }
    })
}

/// The secret tools of the Runs of `facts`, or none when this Station cannot carry prompts: no
/// sealing key, no prompt key or no certificate that names it.
#[must_use]
pub(in crate::station::server) fn desk_for(
    state: &DaemonState,
    facts: RunFacts,
) -> Option<SecretDesk> {
    let vault = state.station.credentials.accounts.logins.vault()?.clone();
    let limits = state.station.limits().secret_prompts.clone();
    let settings = state.station.secret_settings().clone();
    let roots = vec![facts.directory.clone()];
    let definitions = match definitions(&limits, &settings, &roots) {
        Ok(definitions) => definitions,
        Err(error) => {
            tracing::warn!(%error, "a Run of {:?} has no secret tools", facts.agent);
            return None;
        }
    };
    let (state, runs) = (state.clone(), state.secret_runs.clone());
    Some(SecretDesk::new(
        runs,
        move |run: &str| {
            let now = state.clock.now() as f64;
            let parts = vault.prompt_parts(now)?;
            let (registry, station, vault, limits_for_relay) = (
                state.intake.clone(),
                state.station_id.clone(),
                vault.clone(),
                limits.clone(),
            );
            Ok(RunSecretsConfig {
                run_id: run.to_owned(),
                roots: roots.clone(),
                relay: Box::new(move || {
                    let parts = vault.prompt_parts(unix_seconds())?;
                    Ok(Arc::new(
                        PromptRelay::builder(
                            registry.clone(),
                            parts.trust,
                            station.clone(),
                            parts.certificate,
                        )
                        .limits(limits_for_relay.clone())
                        .build(),
                    ))
                }),
                key: parts.key,
                approver: Arc::new(GreenInkApprover {
                    state: state.clone(),
                    desk: Desk::new(state.clone()),
                    facts: facts.clone(),
                    run: run.to_owned(),
                    wait: limits.longest_wait.0,
                    poll: limits.poll.0,
                }),
                limits: limits.clone(),
                settings: settings.clone(),
                audit: audit_row(&state, &facts),
            })
        },
        definitions,
    ))
}

fn unix_seconds() -> f64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0.0, |elapsed| elapsed.as_secs_f64())
}

/// The tools the crate offers a session with `limits`' longest wait, for listing before any Run
/// has a session.
///
/// # Errors
///
/// Why the crate offers none: `longest_wait` is not below its answer lifetime, or a root is
/// no directory.
pub(in crate::station::server) fn definitions(
    limits: &crate::station::limits::SecretPromptLimits,
    settings: &Settings,
    roots: &[PathBuf],
) -> Result<Vec<ToolDefinition>, String> {
    super::runs::probe(limits, settings, roots).map_err(|error| error.to_string())
}

/// Whether a Run of `clearance` is given secret tools: a `field` or `00` Run that is not held to
/// reading. A `desk` Run, which has no hands, gets none.
#[must_use]
pub(in crate::station::server) fn gets_secret_tools(
    clearance: &str,
    held_to_reading: bool,
) -> bool {
    !held_to_reading && matches!(clearance, "field" | "00")
}
