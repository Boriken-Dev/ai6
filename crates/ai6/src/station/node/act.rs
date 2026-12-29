//! Every act AI6 starts over a node, audited before it runs.
//!
//! M's repair tools, the gateway's repair routes and a Theater's commands reach a host through its
//! node only by [`audited`]: the record, with the actor, the Station, the verb and the command,
//! is written first, and an act whose record cannot be written does not run. A command line holds
//! no secret: what must stay secret travels as a file or a handle, never as an argument.
//!
//! The command is recorded as a JSON array, so `["a b"]` and `["a","b"]` differ, up to
//! `[node] command_audit_bytes` and to what the rest of the record leaves of the Registry's bound
//! ([`AUDIT_TARGET_BYTES`]); a longer one is cut there with `truncated=true`, and the record always
//! carries the SHA-256 of all of it. The working directory, the names of the environment variables
//! the request sets (never their values) and whether standard input is a pipe are recorded too, each
//! ending in `…` when it is cut.

use std::fmt;
use std::io;

use sha2::{Digest, Sha256};

use super::audit::{ACT_ACTION, AuditSink, record};
use crate::bounds::{Limit, one_line_cut};
use crate::directorates::registry::store::AUDIT_TARGET_BYTES;

/// Bytes of the command an act's record keeps whole unless `[node] command_audit_bytes` says.
pub const COMMAND_BYTES: usize = 2048;

/// Bytes a record keeps of the working directory, of the variables' names and of the Theater, each:
/// together they leave the command room beside its hash.
const FIELD_BYTES: Limit = Limit::at(48);

/// Bytes of the command a long decision and its reason leave room for.
const COMMAND_ROOM: usize = 96;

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

    /// The words of the record: the verb, the hash of the command, what else the act asks for, and
    /// the command as a JSON array.
    #[must_use]
    pub fn detail(&self) -> String {
        self.detail_beside("")
    }

    /// As [`detail`](Self::detail), with `beside` (a decision and why) before the command. The
    /// command comes last and is cut to the room the others leave, so no cut takes the hash or the
    /// decision; `beside` is cut only where the command would keep less than [`COMMAND_ROOM`].
    #[must_use]
    pub(crate) fn detail_beside(&self, beside: &str) -> String {
        let json = serde_json::to_string(self.argv).unwrap_or_default();
        let sha: String = data_encoding::HEXLOWER.encode(&Sha256::digest(json.as_bytes()));
        let mut rest = format!(
            "cwd={} env={} stdin={}",
            one_line_cut(self.cwd.unwrap_or("-"), FIELD_BYTES),
            one_line_cut(&self.env.join(","), FIELD_BYTES),
            self.stdin,
        );
        if let Some(target) = self.target {
            rest.push_str(" theater=");
            rest.push_str(&one_line_cut(target, FIELD_BYTES));
        }
        let head = |truncated: bool, rest: &str| {
            format!(
                "verb={} argc={} argv_sha256={sha} truncated={truncated} {rest} argv=",
                self.verb,
                self.argv.len(),
            )
        };
        // `false` is the longer word: what fits beside it fits beside `true`.
        let left = |rest: &str| {
            let before = "station: ".len() + self.station.len() + head(false, rest).len();
            AUDIT_TARGET_BYTES.saturating_sub(before)
        };
        if !beside.is_empty() {
            let command = json.len().min(self.limit).min(COMMAND_ROOM);
            let most = left(&rest).saturating_sub(command + 1);
            rest.push(' ');
            rest.push_str(&one_line_cut(beside, Limit::at(most as u64)));
        }
        let mut end = left(&rest).min(self.limit).min(json.len());
        while !json.is_char_boundary(end) {
            end -= 1;
        }
        format!("{}{}", head(end < json.len(), &rest), &json[..end])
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
    sink.record(&record(act.station, act.actor, ACT_ACTION, &act.detail()))
        .map_err(ActError::NotAudited)?;
    call().map_err(ActError::Failed)
}

#[cfg(test)]
mod tests;
