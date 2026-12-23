//! The bound on password checks: every check of a password, and the making of a new hash, takes a
//! place here while it hashes.
//!
//! A hash costs the memory its parameters name (19 MiB for the default Argon2id), so the checks
//! that run together are the memory the gateway needs beyond what it holds at rest. The bound is
//! one for the whole process, whatever route asks, and is read live: [`HashBound::set`] changes it
//! under the places already taken.
//!
//! A hash's parameters are inside the provider that checks it, so the gateway counts a check as
//! one place whatever its hash names, and the bound is on the number.
//!
//! The checks run on threads of the bound's own, no more of them than places ([`Place::run`]). The C
//! library keeps the memory a thread freed for that thread's next use (glibc, for a block the size
//! of a hash), so checks spread over the runtime's blocking threads would in time hold a hash's
//! memory for each of those threads.
//!
//! **Who gets a turn.** A try is counted by the throttle first (an address, an account and a
//! device are held off there, and a slowed try sleeps there), and only a try that is let through
//! and has finished its sleep asks for a place, so a try that is waiting out its slowing holds none.
//! Of the `most` places, `kept` are never taken by a stranger: a browser that holds a device mark
//! of the account (a mark nobody can make for another account), a sign-in at its second step and an
//! administrator making a password ask as [`Who::Known`], which may take any place.

use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::{Arc, Mutex, PoisonError, Weak, mpsc};
use std::time::{Duration, Instant};

use crate::throttle::LoginLimits;

/// What the bound on password checks is made of: how many places, how long to wait for one, how many
/// are kept for people the gateway knows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Checks {
    /// The places: the checks that run at once. At least 1.
    pub most: usize,
    /// How long a check waits for a place before it is refused as busy.
    pub wait: Duration,
    /// The places no stranger takes.
    pub kept: usize,
}

impl Default for Checks {
    fn default() -> Self {
        let table = ai6::LoginTable::default();
        Self::from_table(&table)
    }
}

impl Checks {
    /// The bound `[login]` names.
    #[must_use]
    pub fn from_table(table: &ai6::LoginTable) -> Self {
        let count = |value: u64| usize::try_from(value).unwrap_or(usize::MAX);
        Self {
            most: count(table.checks_most).max(1),
            wait: table.checks_wait.0,
            kept: count(table.checks_kept),
        }
    }
}

/// Who asks for a place.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Who {
    /// Anybody: a try that holds no device mark of the account.
    Stranger,
    /// Somebody the gateway has reason to know (see the module).
    Known,
}

/// The gateway refused a check for want of a place: how long to tell the person to wait.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Busy {
    pub(crate) retry_after: Duration,
}

struct State {
    checks: Checks,
    taken: usize,
    strangers: usize,
}

/// The check ended without an answer: it panicked, or no thread could be made for it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Lost;

/// A check with its place, which it gives back with what tells the caller its answer.
type Job = Box<dyn FnOnce() -> (Place, Box<dyn FnOnce() + Send>) + Send>;

/// The places of a gateway process.
pub(crate) struct HashBound {
    state: Mutex<State>,
    /// The threads that wait for a check, the one that ran last at the end: a gateway that is
    /// asked for one check at a time uses one.
    idle: Mutex<Vec<mpsc::Sender<Job>>>,
    freed: tokio::sync::Notify,
}

/// A place, held for as long as the hash runs ([`run`](Self::run)): dropping it gives the place
/// back.
#[must_use = "a place is held until it is dropped"]
pub(crate) struct Place {
    bound: Arc<HashBound>,
    who: Who,
}

impl Drop for Place {
    fn drop(&mut self) {
        {
            let mut state = self.bound.lock();
            state.taken = state.taken.saturating_sub(1);
            if self.who == Who::Stranger {
                state.strangers = state.strangers.saturating_sub(1);
            }
        }
        self.bound.freed.notify_waiters();
    }
}

impl Place {
    /// Runs `work`, which hashes, on one of the bound's own threads and answers what it made. The
    /// place is given back when the work ends, whatever has become of the caller.
    ///
    /// # Errors
    ///
    /// [`Lost`] when the work panicked or no thread could be made.
    pub(crate) async fn run<T: Send + 'static>(
        self,
        work: impl FnOnce() -> T + Send + 'static,
    ) -> Result<T, Lost> {
        let bound = Arc::clone(&self.bound);
        let runtime = tokio::runtime::Handle::current();
        let (answer, told) = tokio::sync::oneshot::channel();
        bound.give(Box::new(move || {
            // A provider may ask the runtime for its handle, as it may on a blocking thread.
            let _entered = runtime.enter();
            let made = catch_unwind(AssertUnwindSafe(work));
            let tell = move || {
                if let Ok(made) = made {
                    let _ = answer.send(made);
                }
            };
            (self, Box::new(tell))
        }))?;
        told.await.map_err(|_| Lost)
    }
}

/// Runs `job`, then what `bound` gives this thread, until the bound is gone or has threads enough.
fn work_off(bound: &Weak<HashBound>, mut job: Job) {
    loop {
        let (place, tell) = job();
        let (sender, next) = mpsc::channel();
        // Waiting before its place is free, so that whoever takes the place finds this thread.
        let waits = bound.upgrade().is_some_and(|bound| {
            let most = bound.lock().checks.most;
            let mut idle = bound.idle.lock().unwrap_or_else(PoisonError::into_inner);
            let room = idle.len() < most;
            if room {
                idle.push(sender);
            }
            room
        });
        drop(place);
        tell();
        match next.recv() {
            Ok(given) if waits => job = given,
            _ => return,
        }
    }
}

impl HashBound {
    /// Hands `job` to a thread that waits, else to a new one.
    fn give(self: &Arc<Self>, mut job: Job) -> Result<(), Lost> {
        loop {
            let waiting = self
                .idle
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .pop();
            let Some(waiting) = waiting else { break };
            match waiting.send(job) {
                Ok(()) => return Ok(()),
                Err(mpsc::SendError(back)) => job = back,
            }
        }
        let bound = Arc::downgrade(self);
        std::thread::Builder::new()
            .name("password-check".to_owned())
            .spawn(move || work_off(&bound, job))
            .map(drop)
            .map_err(|_| Lost)
    }

    pub(crate) fn new(limits: &LoginLimits) -> Self {
        Self {
            state: Mutex::new(State {
                checks: limits.checks,
                taken: 0,
                strangers: 0,
            }),
            freed: tokio::sync::Notify::new(),
            idle: Mutex::default(),
        }
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Takes `limits` as the bound from now on. Places already taken stay taken; a bound made
    /// larger lets the checks that wait in at once.
    pub(crate) fn set(&self, limits: &LoginLimits) {
        self.lock().checks = limits.checks;
        self.freed.notify_waiters();
    }

    /// The places taken now.
    #[cfg(test)]
    pub(crate) fn taken(&self) -> usize {
        self.lock().taken
    }

    fn try_take(self: &Arc<Self>, who: Who) -> Option<Place> {
        let mut state = self.lock();
        let checks = state.checks;
        if state.taken >= checks.most {
            return None;
        }
        if who == Who::Stranger {
            let strangers_most = checks.most.saturating_sub(checks.kept).max(1);
            if state.strangers >= strangers_most {
                return None;
            }
            state.strangers += 1;
        }
        state.taken += 1;
        Some(Place {
            bound: Arc::clone(self),
            who,
        })
    }

    /// A place for one check, waiting for one for at most the bound's `wait`.
    ///
    /// # Errors
    ///
    /// [`Busy`], with how long to tell the person to wait, when none was free in time.
    pub(crate) async fn place(self: &Arc<Self>, who: Who) -> Result<Place, Busy> {
        let wait = self.lock().checks.wait;
        let until = Instant::now() + wait;
        loop {
            // Asked for before the places are looked at, so a place freed in between wakes us.
            let freed = self.freed.notified();
            tokio::pin!(freed);
            freed.as_mut().enable();
            if let Some(place) = self.try_take(who) {
                return Ok(place);
            }
            if tokio::time::timeout_at(until.into(), freed).await.is_err() {
                // One last look: a place freed as the time ran out is not refused.
                return self.try_take(who).ok_or(Busy {
                    retry_after: self.lock().checks.wait.max(Duration::from_secs(1)),
                });
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn bound(most: usize, kept: usize, wait_ms: u64) -> Arc<HashBound> {
        let limits = LoginLimits {
            checks: Checks {
                most,
                kept,
                wait: Duration::from_millis(wait_ms),
            },
            ..LoginLimits::default()
        };
        Arc::new(HashBound::new(&limits))
    }

    #[tokio::test]
    async fn a_place_given_back_goes_to_the_one_that_waits() {
        let bound = bound(1, 0, 5_000);
        let held = bound.place(Who::Stranger).await.unwrap();
        let waiting = tokio::spawn({
            let bound = Arc::clone(&bound);
            async move { bound.place(Who::Stranger).await.is_ok() }
        });
        tokio::time::sleep(Duration::from_millis(50)).await;
        assert_eq!(bound.taken(), 1);
        drop(held);
        assert!(waiting.await.unwrap());
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn many_checks_run_on_as_many_threads_as_there_are_places() {
        let bound = bound(4, 0, 60_000);
        let checks: Vec<_> = (0..200)
            .map(|_| {
                let bound = Arc::clone(&bound);
                tokio::spawn(async move {
                    let place = bound.place(Who::Stranger).await.unwrap();
                    // As the runtime's own blocking threads would be busy with each request.
                    let work = || {
                        std::thread::sleep(Duration::from_millis(2));
                        std::thread::current().id()
                    };
                    place.run(work).await.unwrap()
                })
            })
            .collect();
        let mut threads = std::collections::HashSet::new();
        for check in checks {
            threads.insert(check.await.unwrap());
        }
        assert!(threads.len() <= 4, "{} threads hashed", threads.len());
        // One check at a time stays on the thread that ran last.
        let mut alone = std::collections::HashSet::new();
        for _ in 0..10 {
            let place = bound.place(Who::Stranger).await.unwrap();
            alone.insert(place.run(|| std::thread::current().id()).await.unwrap());
        }
        assert_eq!(alone.len(), 1);
        assert_eq!(bound.taken(), 0);
    }

    #[tokio::test]
    async fn a_check_that_panics_or_is_not_waited_for_gives_its_place_back() {
        let bound = bound(1, 0, 5_000);
        let place = bound.place(Who::Stranger).await.unwrap();
        let lost = place.run(|| panic!("a provider's fault")).await;
        assert_eq!(lost, Err::<(), _>(Lost));
        let place = bound.place(Who::Stranger).await.unwrap();
        let left = tokio::spawn(place.run(|| std::thread::sleep(Duration::from_millis(100))));
        tokio::time::sleep(Duration::from_millis(30)).await;
        left.abort();
        let _ = left.await;
        assert_eq!(bound.taken(), 1, "the hash still runs");
        let place = bound.place(Who::Stranger).await.unwrap();
        assert_eq!(place.run(|| 7).await, Ok(7));
    }

    #[tokio::test]
    async fn strangers_leave_the_kept_places_to_the_known() {
        let bound = bound(3, 2, 20);
        let _one = bound.place(Who::Stranger).await.unwrap();
        assert!(bound.place(Who::Stranger).await.is_err());
        let _two = bound.place(Who::Known).await.unwrap();
        let _three = bound.place(Who::Known).await.unwrap();
        assert!(bound.place(Who::Known).await.is_err());
    }
}
