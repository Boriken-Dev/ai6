//! Repairing another Station's host through its node: what M's tools and a person's routes ask,
//! and the one place that judges it.
//!
//! Every act runs on the target's host over its node ([`StationHost`](super::theater::StationHost)),
//! never from the gateway. Each is judged by the profile in force
//! ([`EffectivePolicy::judge_station_repair`]): taken, held for a person's decision, or refused.
//! A held act files a [`RepairRequest`]; a person decides it, and the same act asked again with the
//! request's ID runs once, for exactly the arguments decided on. An act that runs is written to the
//! audit log first ([`act::audited`]) with the asker as actor, and does not run when the record
//! cannot be written.

use std::sync::Arc;
use std::time::Duration;

use serde::{Deserialize, Serialize};

use super::act::{self, Act};
use super::audit::{AuditSink, record};
use super::local::unix_now;
use crate::directorates::m::policies::{EffectivePolicy, RepairWay};
use crate::directorates::q::transport::{Output, RunSpec};
use crate::directorates::registry::backend::RegistryBackend;
use crate::directorates::registry::repair_requests::{
    RepairRequest, RepairRequestStore as _, Taken,
};
use crate::directorates::registry::store::AuditRecord;

/// The audit action of a repair request being filed.
pub const REQUEST_ACTION: &str = "station.host.repair.request";

/// The audit action of a person's decision on a repair request.
pub const DECIDE_ACTION: &str = "station.host.repair.decide";

/// The program `ai6 theater repair` runs as on the target: found on the node's `PATH`.
const PROGRAM: &str = "ai6";

/// Most seconds an act on a host may take when the asker names none.
const DEFAULT_WAIT_MS: u64 = 120_000;

/// Most bytes of each output stream an act keeps.
const MAX_OUTPUT: u64 = 256 * 1024;

/// What is asked of a Station's host.
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "verb", rename_all = "kebab-case", deny_unknown_fields)]
pub enum Ask {
    /// `ai6 theater repair status`.
    Status,
    /// `ai6 theater repair logs`: the Station's log, the last `lines` of it.
    Logs {
        /// How many lines; the command's own default when none.
        #[serde(default)]
        lines: Option<u32>,
    },
    /// `ai6 theater repair config-check`.
    ConfigCheck,
    /// `ai6 theater repair restart`.
    Restart,
    /// `ai6 theater repair rollback`.
    Rollback {
        /// The release to return to; the newest earlier one when none.
        #[serde(default)]
        release: Option<String>,
    },
    /// `ai6 theater repair install`: a release whose files are on the host already.
    Install {
        /// The release's name.
        release: String,
        /// The manifest's path on the host.
        manifest: String,
        /// SHA-256 of the manifest, as lowercase hex: what a decision approves.
        manifest_sha256: String,
    },
    /// A command of the asker's own, run on the host as the node's account.
    Exec {
        /// The program and its arguments.
        argv: Vec<String>,
        /// The working directory.
        #[serde(default)]
        cwd: Option<String>,
        /// Milliseconds before the program is killed; the default when 0.
        #[serde(default)]
        timeout_ms: u64,
    },
}

impl Ask {
    /// The verb a profile judges.
    #[must_use]
    pub fn verb(&self) -> &'static str {
        match self {
            Self::Status => "status",
            Self::Logs { .. } => "logs",
            Self::ConfigCheck => "config-check",
            Self::Restart => "restart",
            Self::Rollback { .. } => "rollback",
            Self::Install { .. } => "install",
            Self::Exec { .. } => "exec",
        }
    }

    /// The arguments a decision covers.
    #[must_use]
    pub fn args(&self) -> Vec<String> {
        match self {
            Self::Status | Self::ConfigCheck | Self::Restart => Vec::new(),
            Self::Logs { lines } => lines.map(|lines| lines.to_string()).into_iter().collect(),
            Self::Rollback { release } => release.iter().cloned().collect(),
            Self::Install {
                release,
                manifest,
                manifest_sha256,
            } => vec![release.clone(), manifest.clone(), manifest_sha256.clone()],
            Self::Exec { argv, cwd, .. } => {
                let mut args = argv.clone();
                if let Some(cwd) = cwd {
                    args.push(format!("cwd={cwd}"));
                }
                args
            }
        }
    }

    /// The command the host runs.
    #[must_use]
    pub fn command(&self) -> Vec<String> {
        let repair = |words: &[&str]| {
            let mut argv = vec![
                PROGRAM.to_owned(),
                "theater".to_owned(),
                "repair".to_owned(),
            ];
            argv.extend(words.iter().map(|word| (*word).to_owned()));
            argv
        };
        match self {
            Self::Status => repair(&["status"]),
            Self::Logs { lines } => {
                let mut argv = repair(&["logs"]);
                if let Some(lines) = lines {
                    argv.extend(["--lines".to_owned(), lines.to_string()]);
                }
                argv
            }
            Self::ConfigCheck => repair(&["config-check"]),
            Self::Restart => repair(&["restart"]),
            Self::Rollback { release } => {
                let mut argv = repair(&["rollback"]);
                argv.extend(release.iter().cloned());
                argv
            }
            Self::Install {
                release,
                manifest,
                manifest_sha256,
            } => {
                let mut argv = repair(&["install"]);
                argv.extend([
                    release.clone(),
                    "--manifest".to_owned(),
                    manifest.clone(),
                    "--manifest-sha256".to_owned(),
                    manifest_sha256.clone(),
                ]);
                argv
            }
            Self::Exec { argv, .. } => argv.clone(),
        }
    }

    /// Why the ask cannot be made, before any profile is read.
    ///
    /// # Errors
    ///
    /// A sentence naming what is missing or not well formed.
    pub fn check(&self) -> Result<(), String> {
        match self {
            Self::Exec { argv, .. } if argv.first().is_none_or(|program| program.is_empty()) => {
                Err("a command needs a program".to_owned())
            }
            Self::Install {
                release,
                manifest,
                manifest_sha256,
            } => {
                if release.is_empty() || manifest.is_empty() {
                    return Err("an install names its release and its manifest".to_owned());
                }
                if manifest_sha256.len() != 64
                    || !manifest_sha256.bytes().all(|byte| byte.is_ascii_hexdigit())
                {
                    return Err(
                        "an install carries the manifest's SHA-256 (64 hex digits): it is what a decision approves"
                            .to_owned(),
                    );
                }
                Ok(())
            }
            _ => Ok(()),
        }
    }
}

/// What a command on a host left behind.
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HostReply {
    /// The verb that ran.
    pub verb: String,
    /// Whether it ended with exit code 0.
    pub ok: bool,
    /// The exit code; none when a signal ended it or it was killed.
    pub code: Option<i64>,
    /// What it wrote to standard output.
    pub stdout: String,
    /// What it wrote to standard error.
    pub stderr: String,
    /// An output stream was longer than the limit.
    pub truncated: bool,
    /// The time ran out and it was killed.
    pub timed_out: bool,
}

impl HostReply {
    fn of(verb: &str, output: &Output) -> Self {
        Self {
            verb: verb.to_owned(),
            ok: output.code == Some(0) && !output.timed_out,
            code: output.code,
            stdout: String::from_utf8_lossy(&output.stdout.0).into_owned(),
            stderr: String::from_utf8_lossy(&output.stderr.0).into_owned(),
            truncated: output.truncated,
            timed_out: output.timed_out,
        }
    }
}

/// What asking came to.
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "outcome", rename_all = "snake_case")]
pub enum Outcome {
    /// It ran on the host.
    Ran(HostReply),
    /// The profile holds it for a person's decision, and a request was filed.
    Waiting {
        /// The request a person decides.
        request: Box<RepairRequest>,
        /// The profile's rule that asked for a decision, as a sentence.
        rule: String,
    },
    /// The profile does not allow it.
    Refused {
        /// The profile, layer and rule, as a sentence.
        reason: String,
    },
}

/// A request for another Station's host to run a command.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct HostRequest {
    /// The request's ID.
    pub id: String,
    /// The Station that takes it: the active Headquarters.
    pub station: String,
    /// The Station whose host is repaired.
    pub target: String,
    /// Who asks: `person:<id>`.
    pub actor: String,
    /// What is asked.
    pub ask: Ask,
    /// Why.
    #[serde(default)]
    pub reason: String,
    /// The request a person approved for this act, when it waited for one.
    #[serde(default)]
    pub request: Option<String>,
}

/// A Station's answer to a [`HostRequest`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct HostAnswer {
    /// The request's ID.
    pub id: String,
    /// The Station that answers.
    pub station_id: String,
    /// The HTTP status the gateway relays.
    pub status: u16,
    /// What came of it, when it was asked.
    #[serde(default)]
    pub outcome: Option<Outcome>,
    /// Why it was not asked.
    #[serde(default)]
    pub error: Option<String>,
}

/// Runs a command on another Station's host.
pub trait HostRun: Send + Sync {
    /// Runs `spec` on `station`'s host, through its node.
    ///
    /// # Errors
    ///
    /// Why the host cannot be reached or the command not started.
    fn run(&self, station: &str, spec: &RunSpec) -> Result<Output, String>;
}

/// [`HostRun`] over the Theater of the other Station's host.
pub struct NodeRun {
    plugins: Arc<crate::station::plugins::Plugins>,
}

impl NodeRun {
    /// Runs through `plugins`, which found the other Stations' nodes in the Registry.
    #[must_use]
    pub fn new(plugins: Arc<crate::station::plugins::Plugins>) -> Self {
        Self { plugins }
    }
}

impl HostRun for NodeRun {
    fn run(&self, station: &str, spec: &RunSpec) -> Result<Output, String> {
        let access = crate::directorates::m::theaters::TheaterAccess::Station(station.to_owned());
        let client = self
            .plugins
            .theater_transport(&format!("host-{station}"), &access)?;
        client.run(spec).map_err(|error| error.message().to_owned())
    }
}

/// An audit sink that files into a Registry.
struct RegistrySink(Arc<dyn RegistryBackend>);

impl AuditSink for RegistrySink {
    fn record(&self, record: &AuditRecord) -> std::io::Result<()> {
        self.0.record_audit(record)
    }
}

/// Asks other Stations' hosts to do things, as the profile in force allows.
pub struct HostService {
    run: Arc<dyn HostRun>,
    registry: Arc<dyn RegistryBackend>,
    policy: Arc<EffectivePolicy>,
    request_life: Duration,
}

impl HostService {
    /// A service that runs through `run`, files requests in `registry`, is judged by `policy` and
    /// lets a request for a decision stand for `request_life`.
    #[must_use]
    pub fn new(
        run: Arc<dyn HostRun>,
        registry: Arc<dyn RegistryBackend>,
        policy: Arc<EffectivePolicy>,
        request_life: Duration,
    ) -> Self {
        Self {
            run,
            registry,
            policy,
            request_life,
        }
    }

    /// `actor` asks for `ask` on `station`'s host, for `reason`. A verb the profile holds for a
    /// decision files a request unless `approved` names one a person approved for these arguments,
    /// which is used once.
    ///
    /// # Errors
    ///
    /// Why the ask cannot be made at all: not well formed, the Registry or the audit log cannot
    /// be written, the host cannot be reached. A refusal or a wait is an [`Outcome`].
    pub fn ask(
        &self,
        actor: &str,
        station: &str,
        ask: &Ask,
        reason: &str,
        approved: Option<&str>,
    ) -> Result<Outcome, String> {
        ask.check()?;
        if station.is_empty() || station.chars().any(char::is_control) {
            return Err("a Station ID is not empty and has no control characters".to_owned());
        }
        let verb = ask.verb();
        match self.policy.judge_station_repair(verb)? {
            RepairWay::Refuse(reason) => return Ok(Outcome::Refused { reason }),
            RepairWay::Take => {}
            RepairWay::Decide(finding) => {
                let Some(id) = approved else {
                    return self.wait(actor, station, ask, reason, finding.line());
                };
                let now = unix_now();
                let taken = self
                    .registry
                    .take_repair_approval(id, verb, &ask.args(), now)
                    .map_err(|error| error.to_string())?;
                match taken {
                    Taken::Done(request) if request.station == station => {}
                    Taken::Done(_) | Taken::Unknown => {
                        return Ok(Outcome::Refused {
                            reason: format!(
                                "request {id} is not an approval for Station {station}"
                            ),
                        });
                    }
                    Taken::NotApproved(state) => {
                        return Ok(Outcome::Refused {
                            reason: format!("request {id} is {state}, not approved"),
                        });
                    }
                    Taken::OtherArguments => {
                        return Ok(Outcome::Refused {
                            reason: format!(
                                "request {id} was decided for other arguments than these: ask again"
                            ),
                        });
                    }
                }
            }
        }
        self.run_on(actor, station, ask).map(Outcome::Ran)
    }

    /// Files a request for a person's decision, or finds the one already waiting for the same.
    fn wait(
        &self,
        actor: &str,
        station: &str,
        ask: &Ask,
        reason: &str,
        rule: String,
    ) -> Result<Outcome, String> {
        if reason.trim().is_empty() {
            return Err(format!(
                "a {} waits for a person's decision, which is asked with a reason: say why",
                ask.verb()
            ));
        }
        let now = unix_now();
        let digest = RepairRequest::digest(ask.verb(), &ask.args());
        let held = self
            .registry
            .repair_requests()
            .map_err(|error| error.to_string())?
            .into_iter()
            .find(|held| {
                held.station == station
                    && held.args_sha256 == digest
                    && held.asked_by == actor
                    && held.state_at(now)
                        == crate::directorates::registry::repair_requests::RepairState::Pending
            });
        if let Some(held) = held {
            return Ok(Outcome::Waiting {
                request: Box::new(held),
                rule,
            });
        }
        let request = RepairRequest::ask(
            format!("repair-{}", uuid::Uuid::new_v4().simple()),
            station,
            ask.verb(),
            ask.args(),
            actor,
            reason,
        )
        .at(now, self.request_life.as_secs_f64());
        let sink = RegistrySink(Arc::clone(&self.registry));
        let detail = format!(
            "request={} verb={} args={}",
            request.id,
            request.verb,
            request.args.join(" ")
        );
        sink.record(&record(station, actor, REQUEST_ACTION, &detail))
            .map_err(|error| format!("the request was not filed, since its audit record could not be written ({error})"))?;
        let made = self
            .registry
            .put_repair_request(&request)
            .map_err(|error| error.to_string())?;
        if !made {
            return Err("the request's ID was already in use".to_owned());
        }
        Ok(Outcome::Waiting {
            request: Box::new(request),
            rule,
        })
    }

    /// Runs `ask` on `station`'s host, its record written first.
    fn run_on(&self, actor: &str, station: &str, ask: &Ask) -> Result<HostReply, String> {
        let command = ask.command();
        let (cwd, timeout_ms) = match ask {
            Ask::Exec {
                cwd, timeout_ms, ..
            } => (cwd.clone(), *timeout_ms),
            _ => (None, 0),
        };
        let spec = RunSpec {
            argv: command.clone(),
            cwd,
            timeout_ms: if timeout_ms == 0 {
                DEFAULT_WAIT_MS
            } else {
                timeout_ms
            },
            max_output: MAX_OUTPUT,
            ..RunSpec::default()
        };
        let sink = RegistrySink(Arc::clone(&self.registry));
        let act = Act::new(actor, station, ask.verb(), &command);
        let output = act::audited(&sink, &act, || self.run.run(station, &spec))
            .map_err(|error| error.to_string())?;
        Ok(HostReply::of(ask.verb(), &output))
    }
}

/// The record of a person's decision on request `id` of `station`, written before it is made.
#[must_use]
pub fn decision_record(station: &str, by: &str, id: &str, approve: bool) -> AuditRecord {
    record(
        station,
        by,
        DECIDE_ACTION,
        &format!(
            "request={id} decision={}",
            if approve { "approved" } else { "denied" }
        ),
    )
}

#[cfg(test)]
pub(crate) mod tests;
