//! What a person or M asks of a Station's host, and what comes back: the bodies Universal
//! Exports relays to the Headquarters Station and `ai6ctl stations host` reads.

use serde::{Deserialize, Serialize};

use crate::directorates::registry::repair_requests::RepairRequest;

/// The audit action of a repair request being filed.
pub const REQUEST_ACTION: &str = "station.host.repair.request";

/// The audit action of a person's decision on a repair request.
pub const DECIDE_ACTION: &str = "station.host.repair.decide";

/// The program `ai6 theater repair` runs as on the target when the target's node record names none:
/// found on the node's `PATH`.
pub(crate) const PROGRAM: &str = "ai6";

/// Which of a Station's two services a log is of.
#[non_exhaustive]
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum LogUnit {
    /// The Station's own.
    #[default]
    Station,
    /// Its Bohío node's.
    Node,
}

impl LogUnit {
    /// The unit's word, as an argument and a record have it.
    #[must_use]
    pub fn name(self) -> &'static str {
        match self {
            Self::Station => "station",
            Self::Node => "node",
        }
    }
}

impl std::str::FromStr for LogUnit {
    type Err = String;

    fn from_str(word: &str) -> Result<Self, String> {
        match word {
            "station" => Ok(Self::Station),
            "node" => Ok(Self::Node),
            other => Err(format!("{other:?} is not a unit here: station or node")),
        }
    }
}

/// How many lines a reading of a log answers with when it names no count.
pub const LOG_LINES: u32 = 100;

/// Which lines of a log to read: the newest that fit all of it.
#[non_exhaustive]
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct LogRead {
    /// How many lines at most; [`LOG_LINES`] when none.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub lines: Option<u32>,
    /// Whose log; the Station's when none.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub unit: Option<LogUnit>,
    /// Only what was written in the last so many seconds.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub since: Option<u64>,
    /// Only the lines that hold this text, in upper or lower case alike.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub contains: Option<String>,
}

impl LogRead {
    /// The last `lines` lines of the Station's log.
    #[must_use]
    pub fn last(lines: u32) -> Self {
        Self {
            lines: Some(lines),
            ..Self::default()
        }
    }

    /// Reads the log of `unit`.
    #[must_use]
    pub fn unit(mut self, unit: Option<LogUnit>) -> Self {
        self.unit = unit;
        self
    }

    /// Reads only what was written in the last `seconds`.
    #[must_use]
    pub fn since(mut self, seconds: Option<u64>) -> Self {
        self.since = seconds;
        self
    }

    /// Reads only the lines that hold `text`; every line when it is empty.
    #[must_use]
    pub fn contains(mut self, text: Option<String>) -> Self {
        self.contains = text.filter(|text| !text.is_empty());
        self
    }

    /// The arguments of `ai6 theater repair logs`, which are also what a record names.
    #[must_use]
    pub fn args(&self) -> Vec<String> {
        let mut args = Vec::new();
        if let Some(lines) = self.lines {
            args.extend(["--lines".to_owned(), lines.to_string()]);
        }
        if let Some(unit) = self.unit {
            args.extend(["--unit".to_owned(), unit.name().to_owned()]);
        }
        if let Some(since) = self.since {
            args.extend(["--since".to_owned(), since.to_string()]);
        }
        if let Some(contains) = &self.contains {
            // One argument, since the text may begin with a dash.
            args.push(format!("--contains={contains}"));
        }
        args
    }
}

/// The verbs of [`Ask`] a person is offered for a Station's host, in order: those that change or
/// check it. `status` and `logs` are read where they show, and `exec` is the command line's.
pub const REPAIR_VERBS: [&str; 4] = ["restart", "config-check", "rollback", "install"];

/// What is asked of a Station's host.
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "verb", rename_all = "kebab-case", deny_unknown_fields)]
pub enum Ask {
    /// `ai6 theater repair status`.
    Status,
    /// `ai6 theater repair logs`: the newest lines of the Station's log, or its node's.
    Logs(LogRead),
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
            Self::Logs(_) => "logs",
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
            Self::Logs(read) => read.args(),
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

    /// The command the host runs, with the program and bootstrap file the target's node record names.
    #[must_use]
    pub fn command_at(&self, program: Option<&str>, config: Option<&str>) -> Vec<String> {
        let mut argv = self.command();
        if matches!(self, Self::Exec { .. }) {
            return argv;
        }
        if let Some(program) = program {
            argv[0] = program.to_owned();
        }
        if let Some(config) = config {
            argv.extend(["--config".to_owned(), config.to_owned()]);
        }
        argv
    }

    /// The command the host runs when the node's record names no program.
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
            Self::Logs(read) => {
                let mut argv = repair(&["logs"]);
                argv.extend(read.args());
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
            Self::Logs(LogRead {
                contains: Some(text),
                ..
            }) if text.contains(['\0', '\n', '\r']) => {
                Err("the text looked for in a log is part of one line".to_owned())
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_offered_verb_is_one_a_host_is_asked() {
        let asks = [
            Ask::Restart,
            Ask::ConfigCheck,
            Ask::Rollback { release: None },
            Ask::Install {
                release: String::new(),
                manifest: String::new(),
                manifest_sha256: String::new(),
            },
        ];
        assert_eq!(asks.map(|ask| ask.verb()), REPAIR_VERBS);
    }
}
