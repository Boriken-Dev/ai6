//! What runs beside the listeners: reading the Registry's grants again, and keeping the links the
//! node dials.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use super::dial::{Dialer, targets};
use super::serve::Running;
use super::trust::Trust;

/// Reads the grants every `every` and keeps the links to the `dial` entries, on a thread of the
/// node's own that ends with it. The first read is made at once.
pub fn keep_fresh(
    running: &mut Running,
    trust: Arc<Trust>,
    every: Duration,
    dial: Vec<String>,
    station: String,
) {
    let node = Arc::clone(running.node());
    running.spawn(move |stop| {
        let mut dialer = Dialer::new(node);
        while !stop.load(Ordering::SeqCst) {
            if let Err(error) = trust.refresh() {
                tracing::warn!(%error, "the node's grants could not be read; it answers from the last it read");
            }
            if let Some(snapshot) = trust.current() {
                dialer.follow(&targets(&snapshot, &dial, &station));
            }
            sleep_until(stop, every);
        }
    });
}

/// Sleeps `every`, or until `stop` is set.
fn sleep_until(stop: &AtomicBool, every: Duration) {
    let until = Instant::now() + every;
    while !stop.load(Ordering::SeqCst) {
        let left = until.saturating_duration_since(Instant::now());
        if left.is_zero() {
            return;
        }
        std::thread::sleep(left.min(Duration::from_millis(50)));
    }
}
