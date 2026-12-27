//! Shared clock, sweep-interval, limit and error helpers for standing sessions and waiting
//! sign-ins.

use std::sync::Arc;
use std::sync::atomic::{AtomicI64, Ordering};

use crate::table::SourceError;

/// Clock callback returning Unix seconds.
pub(crate) type Clock = Arc<dyn Fn() -> i64 + Send + Sync>;

/// Tolerance for clock differences between hosts, in seconds.
pub(crate) const CLOCK_SKEW_S: i64 = 60;

/// Interval between automatic sweeps during writes, in seconds (1 hour).
pub(crate) const SWEEP_INTERVAL_S: i64 = 3_600;

/// Returns `true` for at most one caller per `every` seconds since `last`.
pub(crate) fn turn(last: &AtomicI64, now: i64, every: i64) -> bool {
    let was = last.load(Ordering::SeqCst);
    (was == i64::MIN || now.saturating_sub(was) >= every)
        && last
            .compare_exchange(was, now, Ordering::SeqCst, Ordering::SeqCst)
            .is_ok()
}

/// The last [`order_stamp`] this process gave.
static LAST_ORDER: AtomicI64 = AtomicI64::new(i64::MIN);

/// What orders records written in one second: the system clock in nanoseconds since the Unix
/// epoch, never less than one more than the last stamp this process gave, so a record written
/// after another in this process always has the greater stamp, whatever the injected clock says.
pub(crate) fn order_stamp() -> i64 {
    let wall = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .ok()
        .and_then(|since| i64::try_from(since.as_nanos()).ok())
        .unwrap_or(0);
    let mut last = LAST_ORDER.load(Ordering::SeqCst);
    loop {
        let next = wall.max(last.saturating_add(1));
        match LAST_ORDER.compare_exchange_weak(last, next, Ordering::SeqCst, Ordering::SeqCst) {
            Ok(_) => return next,
            Err(seen) => last = seen,
        }
    }
}

/// Adds `secs` to `base`, saturating at `i64::MAX`.
pub(crate) fn add_secs(base: i64, secs: u64) -> i64 {
    base.saturating_add(i64::try_from(secs).unwrap_or(i64::MAX))
}

/// Formats a [`SourceError`] as an unavailability reason without revealing record contents.
pub(crate) fn table_error_message(error: SourceError, unreadable: &str) -> String {
    match error {
        SourceError::Unreadable => unreadable.to_owned(),
        SourceError::Unavailable(reason) | SourceError::Invalid(reason) => reason,
        other => other.to_string(),
    }
}

/// Checks that no named limit is `0`.
pub(crate) fn check_nonzero_limits(checks: &[(&str, bool)]) -> Result<(), String> {
    for &(name, is_zero) in checks {
        if is_zero {
            return Err(format!("{name} must be at least 1"));
        }
    }
    Ok(())
}
