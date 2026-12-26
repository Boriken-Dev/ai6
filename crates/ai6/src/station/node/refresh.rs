//! What runs beside the listeners: reading the Registry's grants again, and keeping the links the
//! node dials.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use super::dial::{Dialer, targets};
use super::serve::Running;
use super::trust::{Snapshot, Trust};

/// Reads the grants every `every` and keeps the links to the `dial` entries, on a thread of the
/// node's own that ends with it. The first read is made at once.
pub fn keep_fresh(
    running: &mut Running,
    trust: Arc<Trust>,
    every: Duration,
    dial: Vec<String>,
    station: String,
) {
    keep_fresh_from(running, trust, every, true, dial, station);
}

/// [`keep_fresh`], whose first read waits `every` when the caller has just read the grants
/// (`read_at_once` false), so that a start asks the Registry once.
pub(crate) fn keep_fresh_from(
    running: &mut Running,
    trust: Arc<Trust>,
    every: Duration,
    read_at_once: bool,
    dial: Vec<String>,
    station: String,
) {
    let node = Arc::clone(running.node());
    running.spawn(move |stop| {
        let mut dialer = Dialer::new(node);
        rounds(stop, &trust, every, read_at_once, |snapshot| {
            dialer.follow(&targets(snapshot, &dial, &station));
        });
    });
}

/// The rounds of [`keep_fresh_from`]: each reads the grants, but the first when the caller has, and
/// hands `follow` what is held.
fn rounds(
    stop: &AtomicBool,
    trust: &Trust,
    every: Duration,
    mut read: bool,
    mut follow: impl FnMut(&Snapshot),
) {
    while !stop.load(Ordering::SeqCst) {
        if read && let Err(error) = trust.refresh() {
            tracing::warn!(%error, "the node's grants could not be read; it answers from the last it read");
        }
        read = true;
        if let Some(snapshot) = trust.current() {
            follow(&snapshot);
        }
        sleep_until(stop, every);
    }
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

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;
    use std::io;
    use std::sync::atomic::AtomicU64;

    use super::super::trust::{LocalGrantNotice, Source, TrustConfig};
    use super::*;

    /// A Registry that counts the reads asked of it and gives none.
    #[derive(Default)]
    struct Counted(AtomicU64);

    impl Source for Counted {
        fn snapshot(&self, _now: f64, _floors: &BTreeMap<String, f64>) -> io::Result<Snapshot> {
            self.0.fetch_add(1, Ordering::SeqCst);
            Err(io::Error::other("nothing to read"))
        }

        fn audit_local_grant(&self, _station: &str, _notice: &LocalGrantNotice) -> io::Result<()> {
            Ok(())
        }
    }

    /// The reads made by rounds `every` apart that ran for `watched`.
    fn reads(every: Duration, read_at_once: bool, watched: Duration) -> u64 {
        let state = tempfile::tempdir().unwrap();
        let source = Arc::new(Counted::default());
        let trust = Trust::new(TrustConfig::new(state.path(), "me", source.clone()));
        let stop = AtomicBool::new(false);
        std::thread::scope(|scope| {
            scope.spawn(|| rounds(&stop, &trust, every, read_at_once, |_| {}));
            std::thread::sleep(watched);
            stop.store(true, Ordering::SeqCst);
        });
        source.0.load(Ordering::SeqCst)
    }

    #[test]
    fn grants_just_read_are_read_again_only_after_the_wait() {
        let long = Duration::from_secs(3600);
        let watched = Duration::from_millis(200);
        assert_eq!(reads(long, false, watched), 0, "read again at once");
        assert_eq!(reads(long, true, watched), 1);
        assert!(reads(Duration::from_millis(10), false, watched) > 1);
    }
}
