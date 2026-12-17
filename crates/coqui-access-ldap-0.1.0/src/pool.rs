//! A bounded set of connections for the search account.
//!
//! At most `size` connections exist at once, open or in use. A caller takes one with
//! [`Pool::lease`], waits a bounded time when all are in use, and gets a connection that
//! answered a cheap check just before. A connection that failed or is no longer bound as the
//! search account is closed instead of kept, and one idle past the limit is closed by a
//! reaper thread and by the next caller.

use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError, Weak};
use std::time::{Duration, Instant};

/// What the pool needs to know of a connection.
pub(crate) trait Link: Send + 'static {
    /// Whether the connection may be kept for the next caller: no failure was seen on it and
    /// it is bound as the search account.
    fn fit(&self) -> bool;
    /// A cheap read that proves the peer still answers. Takes as long as the step's limit at
    /// most.
    fn alive(&mut self) -> bool;
    /// Closes the connection.
    fn close(&mut self);
}

/// How many connections, how long to wait for one, how long one may sit unused.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Options {
    /// At least one.
    pub size: usize,
    /// How long [`Pool::lease`] waits for a free connection.
    pub wait: Duration,
    /// How long a connection may be kept unused; zero keeps none.
    pub idle: Duration,
}

/// Why [`Pool::lease`] gave no connection.
#[derive(Debug)]
pub(crate) enum Refused<E> {
    /// Every connection stayed in use for the whole wait.
    Waited,
    /// A new connection could not be opened.
    Open(E),
}

struct State<L> {
    /// Unused connections with the time they were put back; the last is the newest.
    idle: Vec<(Instant, L)>,
    /// Connections that exist or are being opened: idle, leased and reserved.
    open: usize,
    closed: bool,
}

struct Inner<L> {
    options: Options,
    state: Mutex<State<L>>,
    freed: Condvar,
    reaper: Condvar,
}

fn locked<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

impl<L: Link> Inner<L> {
    /// Takes the idle connections older than the limit out of `state`; the caller closes them
    /// once it has let go of the lock.
    fn expired(&self, state: &mut State<L>) -> Vec<L> {
        let idle = self.options.idle;
        let (stale, kept): (Vec<_>, Vec<_>) = std::mem::take(&mut state.idle)
            .into_iter()
            .partition(|(since, _)| since.elapsed() >= idle);
        state.idle = kept;
        state.open -= stale.len();
        stale.into_iter().map(|(_, link)| link).collect()
    }

    /// A connection that no longer counts.
    fn release_slot(&self) {
        locked(&self.state).open -= 1;
        self.freed.notify_one();
    }
}

fn close_all<L: Link>(links: Vec<L>) {
    for mut link in links {
        link.close();
    }
}

/// The pool.
pub(crate) struct Pool<L: Link> {
    inner: Arc<Inner<L>>,
}

impl<L: Link> std::fmt::Debug for Pool<L> {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let state = locked(&self.inner.state);
        formatter
            .debug_struct("Pool")
            .field("options", &self.inner.options)
            .field("open", &state.open)
            .field("idle", &state.idle.len())
            .finish()
    }
}

impl<L: Link> Pool<L> {
    pub(crate) fn new(options: Options) -> Self {
        let inner = Arc::new(Inner {
            options,
            state: Mutex::new(State {
                idle: Vec::new(),
                open: 0,
                closed: false,
            }),
            freed: Condvar::new(),
            reaper: Condvar::new(),
        });
        if !options.idle.is_zero() {
            let weak = Arc::downgrade(&inner);
            // Without the thread, idle connections are still closed by the next caller.
            let _ = std::thread::Builder::new()
                .name("ldap-pool-reaper".to_owned())
                .spawn(move || reap(&weak));
        }
        Self { inner }
    }

    /// A connection checked just now, taking an idle one if there is one and opening a new
    /// one with `open` if the pool has room; otherwise it waits for one to be put back.
    pub(crate) fn lease<E>(
        &self,
        open: impl FnOnce() -> Result<L, E>,
    ) -> Result<Lease<L>, Refused<E>> {
        let inner = &self.inner;
        let deadline = Instant::now() + inner.options.wait;
        let mut open = Some(open);
        loop {
            let mut state = locked(&inner.state);
            let stale = inner.expired(&mut state);
            let candidate = state.idle.pop().map(|(_, link)| link);
            let reserved = candidate.is_none() && state.open < inner.options.size;
            if reserved {
                state.open += 1;
            }
            if candidate.is_none() && !reserved {
                let now = Instant::now();
                if now >= deadline {
                    drop(state);
                    close_all(stale);
                    return Err(Refused::Waited);
                }
                let (state, _) = inner
                    .freed
                    .wait_timeout(state, deadline - now)
                    .unwrap_or_else(PoisonError::into_inner);
                drop(state);
                close_all(stale);
                continue;
            }
            drop(state);
            close_all(stale);
            if let Some(mut link) = candidate {
                if link.alive() {
                    return Ok(self.lease_of(link));
                }
                link.close();
                inner.release_slot();
                continue;
            }
            // A reserved slot is used by this call alone, and the call returns after it.
            let open = open.take().expect("a call opens one connection at most");
            return match open() {
                Ok(link) => Ok(self.lease_of(link)),
                Err(error) => {
                    inner.release_slot();
                    Err(Refused::Open(error))
                }
            };
        }
    }

    fn lease_of(&self, link: L) -> Lease<L> {
        Lease {
            link: Some(link),
            inner: Arc::clone(&self.inner),
        }
    }
}

impl<L: Link> Drop for Pool<L> {
    fn drop(&mut self) {
        let idle = {
            let mut state = locked(&self.inner.state);
            state.closed = true;
            state.open -= state.idle.len();
            std::mem::take(&mut state.idle)
        };
        self.inner.reaper.notify_all();
        close_all(idle.into_iter().map(|(_, link)| link).collect());
    }
}

/// The reaper thread: closes what sat idle too long, until the pool is dropped.
fn reap<L: Link>(weak: &Weak<Inner<L>>) {
    loop {
        let Some(inner) = weak.upgrade() else { return };
        let interval = (inner.options.idle / 2).max(Duration::from_millis(10));
        let state = locked(&inner.state);
        let (mut state, _) = inner
            .reaper
            .wait_timeout(state, interval)
            .unwrap_or_else(PoisonError::into_inner);
        if state.closed {
            return;
        }
        let stale = inner.expired(&mut state);
        drop(state);
        if !stale.is_empty() {
            inner.freed.notify_one();
        }
        close_all(stale);
    }
}

/// A connection taken from the pool; put back when dropped if it is still fit, closed if not.
pub(crate) struct Lease<L: Link> {
    link: Option<L>,
    inner: Arc<Inner<L>>,
}

impl<L: Link> std::ops::Deref for Lease<L> {
    type Target = L;

    fn deref(&self) -> &L {
        self.link.as_ref().expect("a lease holds its connection")
    }
}

impl<L: Link> std::ops::DerefMut for Lease<L> {
    fn deref_mut(&mut self) -> &mut L {
        self.link.as_mut().expect("a lease holds its connection")
    }
}

impl<L: Link> Drop for Lease<L> {
    fn drop(&mut self) {
        let Some(mut link) = self.link.take() else {
            return;
        };
        if link.fit() && !self.inner.options.idle.is_zero() {
            let mut state = locked(&self.inner.state);
            if !state.closed {
                state.idle.push((Instant::now(), link));
                drop(state);
                self.inner.freed.notify_one();
                return;
            }
        }
        link.close();
        self.inner.release_slot();
    }
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

    use super::*;

    /// What the fake connections report to a test.
    #[derive(Default)]
    struct Census {
        opened: AtomicUsize,
        live: AtomicUsize,
        peak: AtomicUsize,
    }

    struct Fake {
        census: Arc<Census>,
        answers: Arc<AtomicBool>,
        fit: bool,
        closed: bool,
    }

    impl Fake {
        fn open(census: &Arc<Census>, answers: &Arc<AtomicBool>) -> Result<Self, ()> {
            census.opened.fetch_add(1, Ordering::SeqCst);
            let live = census.live.fetch_add(1, Ordering::SeqCst) + 1;
            census.peak.fetch_max(live, Ordering::SeqCst);
            Ok(Self {
                census: Arc::clone(census),
                answers: Arc::clone(answers),
                fit: true,
                closed: false,
            })
        }
    }

    impl Link for Fake {
        fn fit(&self) -> bool {
            self.fit
        }

        fn alive(&mut self) -> bool {
            self.answers.load(Ordering::SeqCst)
        }

        fn close(&mut self) {
            if !self.closed {
                self.closed = true;
                self.census.live.fetch_sub(1, Ordering::SeqCst);
            }
        }
    }

    fn options(size: usize, wait_ms: u64, idle_ms: u64) -> Options {
        Options {
            size,
            wait: Duration::from_millis(wait_ms),
            idle: Duration::from_millis(idle_ms),
        }
    }

    fn fixtures() -> (Arc<Census>, Arc<AtomicBool>) {
        (Arc::default(), Arc::new(AtomicBool::new(true)))
    }

    #[test]
    fn concurrent_callers_never_open_more_than_the_size() {
        let (census, answers) = fixtures();
        let pool = Arc::new(Pool::<Fake>::new(options(3, 10_000, 60_000)));
        let workers: Vec<_> = (0..16)
            .map(|_| {
                let (pool, census, answers) =
                    (Arc::clone(&pool), Arc::clone(&census), Arc::clone(&answers));
                std::thread::spawn(move || {
                    for _ in 0..8 {
                        let lease = pool.lease(|| Fake::open(&census, &answers)).unwrap();
                        std::thread::sleep(Duration::from_millis(2));
                        drop(lease);
                    }
                })
            })
            .collect();
        for worker in workers {
            worker.join().unwrap();
        }
        let peak = census.peak.load(Ordering::SeqCst);
        assert!(peak <= 3, "the pool held {peak} connections at once");
        assert!(
            census.opened.load(Ordering::SeqCst) <= 3,
            "connections are reused, not reopened"
        );
    }

    #[test]
    fn a_dead_connection_is_closed_and_replaced() {
        let (census, answers) = fixtures();
        let pool = Pool::<Fake>::new(options(2, 1_000, 60_000));
        drop(pool.lease(|| Fake::open(&census, &answers)).unwrap());
        assert_eq!(census.opened.load(Ordering::SeqCst), 1);
        answers.store(false, Ordering::SeqCst);
        // The idle connection fails its check; the opener's connection is the replacement.
        let fresh = Arc::new(AtomicBool::new(true));
        let lease = pool.lease(|| Fake::open(&census, &fresh)).unwrap();
        assert_eq!(census.opened.load(Ordering::SeqCst), 2);
        assert_eq!(census.live.load(Ordering::SeqCst), 1, "the dead one closed");
        drop(lease);
    }

    #[test]
    fn a_connection_that_is_not_fit_is_closed_not_kept() {
        let (census, answers) = fixtures();
        let pool = Pool::<Fake>::new(options(1, 1_000, 60_000));
        let mut lease = pool.lease(|| Fake::open(&census, &answers)).unwrap();
        lease.fit = false;
        drop(lease);
        assert_eq!(census.live.load(Ordering::SeqCst), 0);
        drop(pool.lease(|| Fake::open(&census, &answers)).unwrap());
        assert_eq!(census.opened.load(Ordering::SeqCst), 2);
    }

    #[test]
    fn a_connection_idle_past_the_limit_is_closed_and_a_later_lease_opens_another() {
        let (census, answers) = fixtures();
        let pool = Pool::<Fake>::new(options(2, 1_000, 60));
        drop(pool.lease(|| Fake::open(&census, &answers)).unwrap());
        let until = Instant::now() + Duration::from_secs(5);
        while census.live.load(Ordering::SeqCst) > 0 && Instant::now() < until {
            std::thread::sleep(Duration::from_millis(10));
        }
        assert_eq!(
            census.live.load(Ordering::SeqCst),
            0,
            "the reaper closed it"
        );
        drop(pool.lease(|| Fake::open(&census, &answers)).unwrap());
        assert_eq!(census.opened.load(Ordering::SeqCst), 2);
    }

    #[test]
    fn the_wait_for_a_free_connection_is_bounded() {
        let (census, answers) = fixtures();
        let pool = Pool::<Fake>::new(options(1, 150, 60_000));
        let held = pool.lease(|| Fake::open(&census, &answers)).unwrap();
        let started = Instant::now();
        let refused = pool.lease(|| Fake::open(&census, &answers));
        assert!(matches!(refused, Err(Refused::Waited)));
        assert!(started.elapsed() >= Duration::from_millis(150));
        assert!(started.elapsed() < Duration::from_secs(5));
        drop(held);
        assert!(pool.lease(|| Fake::open(&census, &answers)).is_ok());
        assert_eq!(census.opened.load(Ordering::SeqCst), 1);
    }

    #[test]
    fn a_failed_open_gives_the_slot_back() {
        let pool = Pool::<Fake>::new(options(1, 100, 60_000));
        let refused = pool.lease(|| Err::<Fake, _>("no route"));
        assert!(matches!(refused, Err(Refused::Open("no route"))));
        let (census, answers) = fixtures();
        assert!(pool.lease(|| Fake::open(&census, &answers)).is_ok());
    }

    #[test]
    fn with_no_idle_time_nothing_is_kept() {
        let (census, answers) = fixtures();
        let pool = Pool::<Fake>::new(options(2, 100, 0));
        drop(pool.lease(|| Fake::open(&census, &answers)).unwrap());
        assert_eq!(census.live.load(Ordering::SeqCst), 0);
        drop(pool.lease(|| Fake::open(&census, &answers)).unwrap());
        assert_eq!(census.opened.load(Ordering::SeqCst), 2);
    }
}
