//! Every act AI6 starts over a node, audited before it runs.
//!
//! M's repair tools, the gateway's repair routes and a Theater's commands reach a host through its
//! node only by [`audited`]: the record, with the actor, the Station, the verb and the command,
//! is written first, and an act whose record cannot be written does not run. A command line holds
//! no secret: what must stay secret travels as a file or a handle, never as an argument.

use std::fmt;
use std::io;

use super::audit::{ACT_ACTION, AuditSink, record};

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
        }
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
    let detail = format!("verb={} argv={}", act.verb, act.argv.join(" "));
    sink.record(&record(act.station, act.actor, ACT_ACTION, &detail))
        .map_err(ActError::NotAudited)?;
    call().map_err(ActError::Failed)
}

#[cfg(test)]
mod tests;
