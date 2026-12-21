//! Every act AI6 starts over a node, audited before it runs.
//!
//! M's repair tools, the gateway's repair routes and a Theater's commands reach a host through its
//! node only by [`audited`]: the record, with the actor, the Station, the verb and the command,
//! is written first, and an act whose record cannot be written does not run. A command line holds
//! no secret: what must stay secret travels as a file or a handle, never as an argument.
//!
//! The command is recorded whole, as a JSON array so `["a b"]` and `["a","b"]` differ, up to
//! `[node] command_audit_bytes`; a longer one is cut there and the record carries the SHA-256 of all
//! of it with `truncated=true`. The working directory, the names of the environment variables the
//! request sets (never their values) and whether standard input is a pipe are recorded too.

use std::fmt;
use std::io;

use sha2::{Digest, Sha256};

use super::audit::{ACT_ACTION, AuditSink, record_with};

/// Bytes of the command an act's record keeps whole unless `[node] command_audit_bytes` says.
pub const COMMAND_BYTES: usize = 2048;

/// An act AI6 is about to start on `station`'s host.
#[non_exhaustive]
#[derive(Debug, Clone, Copy)]
pub struct Act<'a> {
    /// Who asked: `person:<id>`, `station:<id>`, `headquarters:<id>` or an Agent's name.
    pub actor: &'a str,
    /// The Station whose host it acts on.
    pub station: &'a str,
    /// What it does, in a word (`exec`, `restart`, `write`).
    pub verb: &'a str,
    /// The command: the program and its arguments, or the path a file act names.
    pub argv: &'a [String],
    /// The working directory it asks for.
    pub cwd: Option<&'a str>,
    /// The names of the environment variables it sets or removes.
    pub env: &'a [String],
    /// Whether standard input is a pipe.
    pub stdin: bool,
    /// The Theater it acts on, when it is not the host itself.
    pub target: Option<&'a str>,
    /// Bytes of the command the record keeps whole.
    pub limit: usize,
}

impl<'a> Act<'a> {
    /// An act of `actor`, doing `verb` with `argv` on `station`'s host.
    #[must_use]
    pub fn new(actor: &'a str, station: &'a str, verb: &'a str, argv: &'a [String]) -> Self {
        Self {
            actor,
            station,
            verb,
            argv,
            cwd: None,
            env: &[],
            stdin: false,
            target: None,
            limit: COMMAND_BYTES,
        }
    }

    /// The act is on the Theater `target` of the Station.
    #[must_use]
    pub fn target(mut self, target: Option<&'a str>) -> Self {
        self.target = target;
        self
    }

    /// The act asks for working directory `cwd`.
    #[must_use]
    pub fn cwd(mut self, cwd: Option<&'a str>) -> Self {
        self.cwd = cwd;
        self
    }

    /// The act sets or removes the variables `env` names.
    #[must_use]
    pub fn env(mut self, env: &'a [String]) -> Self {
        self.env = env;
        self
    }

    /// The act's standard input is a pipe.
    #[must_use]
    pub fn stdin(mut self, stdin: bool) -> Self {
        self.stdin = stdin;
        self
    }

    /// The record keeps `limit` bytes of the command whole.
    #[must_use]
    pub fn limit(mut self, limit: usize) -> Self {
        self.limit = limit.max(1);
        self
    }

    /// The words of the record: the verb, the command as a JSON array (and its hash when it is cut),
    /// and what else the act asks for.
    #[must_use]
    pub fn detail(&self) -> String {
        let json = serde_json::to_string(self.argv).unwrap_or_default();
        let sha: String = Sha256::digest(json.as_bytes())
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect();
        let truncated = json.len() > self.limit;
        let mut shown = json;
        if truncated {
            let mut end = self.limit;
            while !shown.is_char_boundary(end) {
                end -= 1;
            }
            shown.truncate(end);
        }
        let mut detail = format!(
            "verb={} argc={} argv={shown} argv_sha256={sha} truncated={truncated} cwd={} env={} stdin={}",
            self.verb,
            self.argv.len(),
            self.cwd.unwrap_or("-"),
            self.env.join(","),
            self.stdin,
        );
        if let Some(target) = self.target {
            detail.push_str(" theater=");
            detail.push_str(target);
        }
        detail
    }
}

/// Why an act did not give a result.
#[derive(Debug)]
pub enum ActError<E> {
    /// Its record could not be written, so it did not run.
    NotAudited(io::Error),
    /// It ran and failed.
    Failed(E),
}

impl<E: fmt::Display> fmt::Display for ActError<E> {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NotAudited(error) => write!(
                formatter,
                "the act was refused: its audit record could not be written ({error})"
            ),
            Self::Failed(error) => error.fmt(formatter),
        }
    }
}

impl<E: fmt::Debug + fmt::Display> std::error::Error for ActError<E> {}

/// Writes `act`'s record to `sink`, then runs `call`; `call` does not run when the record could
/// not be written.
///
/// # Errors
///
/// [`ActError::NotAudited`] when the record could not be written; otherwise what `call` failed
/// with.
pub fn audited<T, E>(
    sink: &dyn AuditSink,
    act: &Act<'_>,
    call: impl FnOnce() -> Result<T, E>,
) -> Result<T, ActError<E>> {
    sink.record(&record_with(
        act.station,
        act.actor,
        ACT_ACTION,
        &act.detail(),
        act.limit + 1024,
    ))
    .map_err(ActError::NotAudited)?;
    call().map_err(ActError::Failed)
}

#[cfg(test)]
mod tests;
