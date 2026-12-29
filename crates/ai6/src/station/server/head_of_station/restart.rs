//! `restart_source`: the Station charge makes the desk poll a failing Source again, now.
//!
//! A Source's and a Tracker's provider is built fresh for each poll, so there is no process to
//! restart: asking for a restart drops the wait to the next beat (the interval, a rate limit's
//! delay) and the next poll builds the provider again. The charge is told what that poll came to.
//! Only a Source this Station polls is accepted; the act is audited first as the charge's.

use std::time::{Duration, Instant};

use serde::Serialize;

use super::super::{DaemonState, unix_now};
use super::Desk;
use crate::directorates::registry::store::AuditRecord;

/// What a restart of a Source's polling came to.
#[derive(Debug, Serialize)]
pub(in crate::station::server) struct Restarted {
    /// The Source, `<operation>/<name>`.
    source: String,
    /// Whether a poll finished within the wait.
    polled: bool,
    /// What that poll failed with, as the provider said it; none when it succeeded or did not finish.
    #[serde(skip_serializing_if = "Option::is_none")]
    failed: Option<String>,
    /// When a poll of it last succeeded, as Unix seconds.
    #[serde(skip_serializing_if = "Option::is_none")]
    last_ok: Option<f64>,
}

impl Desk {
    /// Asks the desk to poll `source` now and waits for that poll, `[scheduler] interval` plus
    /// `[sources] poll_deadline` at most. Blocks; call from `spawn_blocking`.
    pub(in crate::station::server) fn restart_source(
        &self,
        source: &str,
    ) -> Result<Restarted, String> {
        self.admit()?;
        let state = &self.state;
        let board = &state.charges.polls;
        let follows: Vec<String> = board.snapshot().into_iter().map(|(name, _)| name).collect();
        if !follows.iter().any(|name| name == source) {
            return Err(format!(
                "this Station does not poll {source:?}; it polls: {}",
                if follows.is_empty() {
                    "no Source".to_owned()
                } else {
                    follows.join(", ")
                }
            ));
        }
        audit(state, source)?;
        let asked_at = unix_now();
        if !board.ask_restart(source) {
            return Err(format!("{source:?} is no longer polled here"));
        }
        let limits = state.station.limits();
        let interval = limits.scheduler.interval.0;
        let wait = interval + limits.sources.poll_deadline.get().unwrap_or(interval);
        let deadline = Instant::now() + wait;
        loop {
            // A poll is stamped in whole seconds, so one in the second of the ask counts.
            let health = board.health(source);
            let finished = health.as_ref().filter(|health| {
                health.started.is_none()
                    && health
                        .last_started
                        .is_some_and(|began| began >= asked_at.floor())
                    && health
                        .completed
                        .is_some_and(|done| done >= asked_at.floor())
            });
            if let Some(health) = finished {
                return Ok(Restarted {
                    source: source.to_owned(),
                    polled: true,
                    failed: health.failed.as_ref().map(ToString::to_string),
                    last_ok: health.last_ok,
                });
            }
            if Instant::now() >= deadline {
                return Ok(Restarted {
                    source: source.to_owned(),
                    polled: false,
                    failed: health
                        .and_then(|health| health.failed.as_ref().map(ToString::to_string)),
                    last_ok: board.health(source).and_then(|health| health.last_ok),
                });
            }
            std::thread::sleep(Duration::from_millis(20));
        }
    }
}

/// Writes the record of the restart before it is asked; without it nothing is asked.
fn audit(state: &DaemonState, source: &str) -> Result<(), String> {
    let record = AuditRecord {
        id: format!("source-restart-{}", uuid::Uuid::new_v4().simple()),
        actor: format!("charge:station:{}", state.station_id),
        action: "station.source.restart".to_owned(),
        operation: String::new(),
        resource: Some(format!("station:{}", state.station_id)),
        target: crate::bounds::one_line_cut(source, state.station.limits().audit.target_bytes),
        at: state.clock.now() as f64,
    };
    state.intake.record_audit(&record).map_err(|error| {
        format!("the act was not taken, since its audit record could not be written: {error}")
    })
}
