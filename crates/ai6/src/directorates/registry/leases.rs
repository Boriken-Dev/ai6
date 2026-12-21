//! Named leases: a name held by one holder at a time, renewed before it lapses, and judged on the
//! Registry's own clock so no holder's clock matters. The gateways keep the write lease of a Run
//! here, one name for each Run; Headquarters has its own contract
//! ([`StationStore::elect`](super::store::StationStore::elect)) on the same rule.
//!
//! In the SQL Registry a lease is a row of the one lease table (coqui-db's `Leases`), the same
//! that serves Headquarters; the file Registry keeps one small file for each name.

use std::io;
use std::time::Duration;

/// A lease on a name: who holds it, until when and which holding of the name it is.
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub struct NamedLease {
    /// The name leased.
    pub name: String,
    /// Who holds it.
    pub holder: String,
    /// When it lapses, in Unix seconds on the Registry's clock.
    pub expires: f64,
    /// How many times the name has changed hands: it grows each time a holder other than the
    /// last takes the lease.
    pub term: u64,
}

/// Leases kept in the shared Registry.
pub trait LeaseStore {
    /// Asks for the lease `name` for `holder` for `ttl` from now: the lease when `holder` now
    /// holds it (taken, or renewed with the same term), `None` while another holder's is live.
    ///
    /// A live lease is also taken from its holder when `replaceable` says so of that holder: the
    /// caller knows something the Registry does not (the holder's process is gone). The old holder
    /// is released and `holder` takes the name with the next term, in the same step.
    ///
    /// # Errors
    ///
    /// `InvalidInput` for an empty name or holder or a zero `ttl`; the store's own errors.
    fn lease_acquire(
        &self,
        name: &str,
        holder: &str,
        ttl: Duration,
        replaceable: &dyn Fn(&str) -> bool,
    ) -> io::Result<Option<NamedLease>>;

    /// Gives up `holder`'s lease on `name` so the next asker takes it at once, with the next
    /// term. `true` when `holder` held it.
    ///
    /// # Errors
    ///
    /// The store's own errors.
    fn lease_release(&self, name: &str, holder: &str) -> io::Result<bool>;

    /// The lease on `name` if it is held and has not lapsed.
    ///
    /// # Errors
    ///
    /// The store's own errors.
    fn lease_current(&self, name: &str) -> io::Result<Option<NamedLease>>;

    /// Forgets the leases whose names start with `prefix` and that have lapsed, and returns how
    /// many. A name asked for again starts over at term 1.
    ///
    /// # Errors
    ///
    /// The store's own errors.
    fn lease_sweep(&self, prefix: &str) -> io::Result<u64>;
}

/// Checks a request for a lease.
pub(super) fn check_lease(name: &str, holder: &str, ttl: Duration) -> io::Result<()> {
    if name.is_empty() || holder.is_empty() || ttl.is_zero() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "a lease needs a name, a holder and a duration",
        ));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::directorates::registry::suite::{Store, backend_tests};

    backend_tests!(
        headquarters_term_moves_only_on_a_new_holder,
        a_named_lease_is_held_renewed_released_and_taken_from_a_gone_holder,
        lapsed_leases_are_swept_by_prefix_and_only_those,
    );

    const SHORT: Duration = Duration::from_millis(300);
    const LONG: Duration = Duration::from_secs(60);

    fn lapse() {
        std::thread::sleep(SHORT + Duration::from_millis(400));
    }

    fn headquarters_of(
        registry: &dyn crate::directorates::registry::suite::TestRegistry,
    ) -> (String, u64) {
        let lease = registry.headquarters().unwrap().unwrap();
        (lease.station().to_owned(), lease.term())
    }

    fn headquarters_term_moves_only_on_a_new_holder(store: &dyn Store) {
        let (a, b) = (store.handle(), store.handle());
        assert!(a.headquarters().unwrap().is_none());

        assert!(a.elect("station-a", SHORT).unwrap());
        assert_eq!(headquarters_of(&*a), ("station-a".to_owned(), 1));
        // The holder asking again renews, and the term stays.
        assert!(a.elect("station-a", LONG).unwrap());
        assert_eq!(headquarters_of(&*a), ("station-a".to_owned(), 1));
        // Another Station is refused while the lease is live, and nothing moves.
        assert!(!b.elect("station-b", LONG).unwrap());
        assert_eq!(headquarters_of(&*b), ("station-a".to_owned(), 1));

        // A lapsed lease goes to the next Station that asks, with the next term.
        assert!(a.elect("station-a", SHORT).unwrap());
        lapse();
        assert_eq!(
            headquarters_of(&*b),
            ("station-a".to_owned(), 1),
            "a lapsed lease is still read, with its term, for the fence of a Run"
        );
        assert!(b.elect("station-b", LONG).unwrap());
        assert_eq!(headquarters_of(&*b), ("station-b".to_owned(), 2));
        assert!(b.elect("station-b", LONG).unwrap());
        assert_eq!(headquarters_of(&*a), ("station-b".to_owned(), 2));
        assert!(!a.elect("station-a", LONG).unwrap());

        // The same holder asking after its own lease lapsed keeps its term.
        assert!(b.elect("station-b", SHORT).unwrap());
        lapse();
        assert!(b.elect("station-b", SHORT).unwrap());
        assert_eq!(headquarters_of(&*b), ("station-b".to_owned(), 2));
        // And going back to the first Station is a new holder again.
        lapse();
        assert!(a.elect("station-a", LONG).unwrap());
        assert_eq!(headquarters_of(&*a), ("station-a".to_owned(), 3));
    }

    fn a_named_lease_is_held_renewed_released_and_taken_from_a_gone_holder(store: &dyn Store) {
        let registry = store.handle();
        let never = |_: &str| false;
        let first = registry
            .lease_acquire("run:1", "h1", LONG, &never)
            .unwrap()
            .unwrap();
        assert_eq!((first.holder.as_str(), first.term), ("h1", 1));
        // Asking again renews with the same term; another holder is refused while it is live.
        assert_eq!(
            registry
                .lease_acquire("run:1", "h1", LONG, &never)
                .unwrap()
                .unwrap()
                .term,
            1
        );
        assert!(
            registry
                .lease_acquire("run:1", "h2", LONG, &never)
                .unwrap()
                .is_none()
        );
        assert_eq!(
            registry.lease_current("run:1").unwrap().unwrap().holder,
            "h1"
        );
        // A holder the caller knows is gone loses it at once, and the term moves.
        let taken = registry
            .lease_acquire("run:1", "h2", LONG, &|held| held == "h1")
            .unwrap()
            .unwrap();
        assert_eq!((taken.holder.as_str(), taken.term), ("h2", 2));
        // Only the holder gives it up; the next asker takes it with the next term.
        assert!(!registry.lease_release("run:1", "h1").unwrap());
        assert!(registry.lease_release("run:1", "h2").unwrap());
        assert!(registry.lease_current("run:1").unwrap().is_none());
        assert_eq!(
            registry
                .lease_acquire("run:1", "h2", LONG, &never)
                .unwrap()
                .unwrap()
                .term,
            3
        );
        // The names are separate, and a request that names nothing is refused.
        assert!(
            registry
                .lease_acquire("run:2", "h1", LONG, &never)
                .unwrap()
                .is_some()
        );
        assert_eq!(
            registry
                .lease_acquire("", "h1", LONG, &never)
                .unwrap_err()
                .kind(),
            io::ErrorKind::InvalidInput
        );
        assert_eq!(
            registry
                .lease_acquire("run:3", "h1", Duration::ZERO, &never)
                .unwrap_err()
                .kind(),
            io::ErrorKind::InvalidInput
        );
    }

    fn lapsed_leases_are_swept_by_prefix_and_only_those(store: &dyn Store) {
        let registry = store.handle();
        let never = |_: &str| false;
        for (name, ttl) in [
            ("w_:lapsed", SHORT),
            ("w_:live", LONG),
            ("wa:lapsed", SHORT),
            ("other:lapsed", SHORT),
        ] {
            assert!(
                registry
                    .lease_acquire(name, "h", ttl, &never)
                    .unwrap()
                    .is_some()
            );
        }
        lapse();
        // `_` in a prefix is itself, not any character: `wa:` is not under `w_:`.
        assert_eq!(registry.lease_sweep("w_:").unwrap(), 1);
        assert!(registry.lease_current("w_:live").unwrap().is_some());
        assert_eq!(registry.lease_sweep("w_:").unwrap(), 0);
        assert_eq!(registry.lease_sweep("wa:").unwrap(), 1);
        assert_eq!(registry.lease_sweep("other:").unwrap(), 1);
        // A name swept starts over.
        assert_eq!(
            registry
                .lease_acquire("w_:lapsed", "h", LONG, &never)
                .unwrap()
                .unwrap()
                .term,
            1
        );
    }
}
