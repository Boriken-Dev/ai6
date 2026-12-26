//! A Registry reached over a slow link: a TCP relay that delays every byte stands between a
//! Station and PostgreSQL, so a transaction held across anything but the database's own
//! answers shows in `pg_stat_activity` as `idle in transaction`.

use std::io::{self, Read, Write};
use std::net::{Shutdown, TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, AtomicU8, AtomicU64, Ordering};
use std::sync::{Arc, mpsc};
use std::time::{Duration, Instant};

/// A TCP relay to `target` that delivers each chunk `one_way` after it was read, in order, so
/// the link has that delay each way and keeps its bandwidth.
struct DelayRelay {
    port: u16,
    stop: Arc<AtomicBool>,
    /// The round trips a client made: each time it spoke after the server had (or after nobody
    /// had), counted at the socket.
    trips: Arc<AtomicU64>,
    /// The connections the relay carried.
    connections: Arc<AtomicU64>,
}

/// Who spoke last on a connection.
const NOBODY: u8 = 0;
const CLIENT: u8 = 1;
const SERVER: u8 = 2;

impl DelayRelay {
    fn start(target: &str, one_way: Duration) -> io::Result<Self> {
        let listener = TcpListener::bind(("127.0.0.1", 0))?;
        let port = listener.local_addr()?.port();
        let stop = Arc::new(AtomicBool::new(false));
        let stopped = stop.clone();
        let trips = Arc::new(AtomicU64::new(0));
        let connections = Arc::new(AtomicU64::new(0));
        let (counted, carried) = (trips.clone(), connections.clone());
        let target = target.to_owned();
        std::thread::spawn(move || {
            for client in listener.incoming() {
                if stopped.load(Ordering::SeqCst) {
                    break;
                }
                let Ok(client) = client else { continue };
                let Ok(server) = TcpStream::connect(target.as_str()) else {
                    continue;
                };
                let _ = client.set_nodelay(true);
                let _ = server.set_nodelay(true);
                let (Ok(client_in), Ok(server_in)) = (client.try_clone(), server.try_clone())
                else {
                    continue;
                };
                carried.fetch_add(1, Ordering::SeqCst);
                let last = Arc::new(AtomicU8::new(NOBODY));
                pump(client_in, server, one_way, (CLIENT, &last, &counted));
                pump(server_in, client, one_way, (SERVER, &last, &counted));
            }
        });
        Ok(Self {
            port,
            stop,
            trips,
            connections,
        })
    }

    /// The round trips the clients made once the link has been quiet for a moment.
    fn trips(&self) -> u64 {
        let mut last = self.trips.load(Ordering::SeqCst);
        loop {
            std::thread::sleep(Duration::from_millis(150));
            let now = self.trips.load(Ordering::SeqCst);
            if now == last {
                return now;
            }
            last = now;
        }
    }

    /// The connections made so far.
    fn connections(&self) -> u64 {
        self.connections.load(Ordering::SeqCst)
    }
}

impl Drop for DelayRelay {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        // Wakes the acceptor so it sees the flag.
        let _ = TcpStream::connect(("127.0.0.1", self.port));
    }
}

/// Copies `from` to `to`, each chunk written `delay` after it was read. `who` says which side
/// `from` is, and the last speaker of the connection, so a client's turn after the server's
/// counts as a round trip.
fn pump(
    mut from: TcpStream,
    mut to: TcpStream,
    delay: Duration,
    who: (u8, &Arc<AtomicU8>, &Arc<AtomicU64>),
) {
    let (side, last, trips) = (who.0, who.1.clone(), who.2.clone());
    let (chunks, queue) = mpsc::channel::<(Instant, Vec<u8>)>();
    std::thread::spawn(move || {
        let mut buffer = vec![0u8; 16 * 1024];
        while let Ok(read) = from.read(&mut buffer) {
            if read > 0 {
                let before = last.swap(side, Ordering::SeqCst);
                if side == CLIENT && before != CLIENT {
                    trips.fetch_add(1, Ordering::SeqCst);
                }
            }
            if read == 0
                || chunks
                    .send((Instant::now(), buffer[..read].to_vec()))
                    .is_err()
            {
                break;
            }
        }
    });
    std::thread::spawn(move || {
        for (read_at, bytes) in queue {
            let due = read_at + delay;
            if let Some(wait) = due.checked_duration_since(Instant::now()) {
                std::thread::sleep(wait);
            }
            if to.write_all(&bytes).is_err() {
                break;
            }
        }
        let _ = to.shutdown(Shutdown::Both);
    });
}

/// `host:port` of a `postgres://` location.
fn authority(location: &str) -> String {
    let rest = location.split_once("://").expect("a URL").1;
    let rest = rest.split_once('@').map_or(rest, |(_, host)| host);
    let host = rest.split(['/', '?']).next().expect("a host");
    if host.contains(':') {
        host.to_owned()
    } else {
        format!("{host}:5432")
    }
}

/// `location` with its host and port replaced by `127.0.0.1:port`.
fn through(location: &str, port: u16) -> String {
    let (scheme, rest) = location.split_once("://").expect("a URL");
    let (login, host_and_more) = rest
        .split_once('@')
        .map_or(("", rest), |(login, more)| (login, more));
    let after = host_and_more
        .find(['/', '?'])
        .map_or("", |at| &host_and_more[at..]);
    let login = if login.is_empty() {
        String::new()
    } else {
        format!("{login}@")
    };
    format!("{scheme}://{login}127.0.0.1:{port}{after}")
}

#[cfg(feature = "postgres")]
mod on_postgres {
    use std::time::Duration;

    use super::super::SqlRegistry;
    use super::{DelayRelay, authority, through};
    use crate::directorates::registry::backend::*;
    use crate::directorates::registry::suite::{self, POSTGRES_URL_ENV, PostgresStore};

    /// Each way; a round trip is twice this.
    const ONE_WAY: Duration = Duration::from_millis(135);

    /// The round trips an open of a database at this build's schema may take: 7 measured, and a
    /// few to spare. An open that attaches its schemas one after another takes 14.
    const OPEN_TRIPS: u64 = 10;

    /// What the Station's connection looked like from the server while it ran its rounds.
    #[derive(Debug, Default)]
    struct Idle {
        samples: usize,
        /// Samples that found the connection idle in a transaction.
        idle: usize,
        /// The longest a sample found it idle in one, in seconds.
        longest: f64,
        /// Samples that found it idle longer than one round trip and the sampler's own slack.
        beyond: usize,
    }

    /// Runs `rounds` of `round` on `station`, which reaches the server through the delaying
    /// relay, and samples from `observer`, which does not, what the server says the
    /// Station's connection is doing.
    fn watched(observer: &SqlRegistry, name: &str, rounds: usize, round: impl Fn() + Sync) -> Idle {
        // A round trip, and the 100 ms the relay's threads and the sampler may add.
        let limit = 2.0 * ONE_WAY.as_secs_f64() + 0.1;
        let sql = format!(
            "SELECT coalesce(extract(epoch FROM clock_timestamp() - state_change), 0)::float8 \
             FROM pg_stat_activity WHERE application_name = '{name}' \
             AND state LIKE 'idle in transaction%'"
        );
        let mut seen = Idle::default();
        std::thread::scope(|scope| {
            let run = scope.spawn(|| {
                for _ in 0..rounds {
                    round();
                }
            });
            while !run.is_finished() {
                let rows = observer.db.read_one(&sql, &[]).unwrap();
                seen.samples += 1;
                if let Some(age) = rows.first().map(|row| row.real(0).unwrap()) {
                    seen.idle += 1;
                    seen.longest = seen.longest.max(age);
                    if age > limit {
                        seen.beyond += 1;
                    }
                }
                std::thread::sleep(Duration::from_millis(5));
            }
            run.join().unwrap();
        });
        seen
    }

    /// A Station twice as far from its database as a 70 ms link, running its check-in loop.
    ///
    /// What it only reads takes no transaction at all, so the server never sees its
    /// connection idle in one; what it writes holds one open for the statements it needs and
    /// no longer than a round trip between two of them.
    #[test]
    fn no_transaction_is_held_across_a_wait() {
        let Some(store) = PostgresStore::new() else {
            eprintln!("skipped a PostgreSQL test: {POSTGRES_URL_ENV} is not set");
            return;
        };
        let direct = store.location();
        // Opened here first: creating the tables is not the Station's round.
        let observer = SqlRegistry::open(&direct).unwrap();
        // Leases other Stations hold: what the loop asks about each round.
        let ttl = Duration::from_secs(600);
        for n in 0..8 {
            observer
                .submit_brief(&suite::brief(&format!("held-{n}")))
                .unwrap();
            observer
                .claim_with_lease(None, "other", ttl, Default::default())
                .unwrap()
                .unwrap();
        }
        let relay = DelayRelay::start(&authority(&direct), ONE_WAY).unwrap();
        let name = format!("slowlink-{}", uuid::Uuid::new_v4().simple());
        let slow = format!("{}&application_name={name}", through(&direct, relay.port));
        let station = SqlRegistry::open(&slow).unwrap();
        station.check_in("slow", Default::default()).unwrap();

        let reads = watched(&observer, &name, 4, || {
            station.station_settings("slow").unwrap();
            station.headquarters().unwrap();
            assert_eq!(station.stations(ttl).unwrap().len(), 1);
            assert!(station.expired().unwrap().is_empty());
            assert_eq!(station.leases().unwrap().len(), 8);
            station.lease("held-0").unwrap();
        });
        eprintln!("reads: {reads:?}");
        let writes = watched(&observer, &name, 4, || {
            station.check_in("slow", Default::default()).unwrap();
            station.elect("slow", ttl).unwrap();
            station.claim_new(None).unwrap();
        });
        eprintln!("writes: {writes:?}");

        assert!(reads.samples > 20, "the reads were sampled: {reads:?}");
        assert!(writes.samples > 20, "the writes were sampled: {writes:?}");
        assert!(
            writes.idle > 0,
            "the sampler sees a write's transaction: {writes:?}"
        );
        assert_eq!(
            reads.idle,
            0,
            "a read held a transaction open over a {:?} link: {reads:?}",
            ONE_WAY * 2
        );
        assert_eq!(
            writes.beyond, 0,
            "a write sat idle in its transaction longer than a round trip: {writes:?}"
        );
    }

    /// The relay's numbers for opening `location` through it with `options`.
    fn opened_through(direct: &str, options: &super::super::SqlOptions) -> (SqlRegistry, u64, u64) {
        let relay = DelayRelay::start(&authority(direct), Duration::ZERO).unwrap();
        let registry = options
            .open_sql_registry(&through(direct, relay.port))
            .unwrap();
        let trips = relay.trips();
        let connections = relay.connections();
        (registry, trips, connections)
    }

    /// A check of a database that is far away connects once for each database it looks at: the
    /// connection that read the stored version is the one the tables are checked over.
    #[test]
    fn a_reading_open_makes_one_connection() {
        let Some(store) = PostgresStore::new() else {
            eprintln!("skipped a PostgreSQL test: {POSTGRES_URL_ENV} is not set");
            return;
        };
        let direct = store.location();
        // Made and moved to this build's schema first: the check looks at a database as it is.
        drop(SqlRegistry::open(&direct).unwrap());
        let reading = super::super::SqlOptions::builder(Duration::from_secs(30))
            .migrate(false)
            .build();
        let (_registry, trips, connections) = opened_through(&direct, &reading);
        eprintln!("a reading open: {connections} connection(s), {trips} round trip(s)");
        assert_eq!(connections, 1, "a reading open connected more than once");
    }

    /// The Registry's seven schemas of records are opened with one question, so opening a
    /// database that is there already costs the trips of its connections and a few questions, not
    /// a question for each schema.
    #[test]
    fn opening_a_registry_that_is_there_takes_the_trips_it_is_held_to() {
        let Some(store) = PostgresStore::new() else {
            eprintln!("skipped a PostgreSQL test: {POSTGRES_URL_ENV} is not set");
            return;
        };
        let direct = store.location();
        drop(SqlRegistry::open(&direct).unwrap());
        let migrating = super::super::SqlOptions::builder(Duration::from_secs(30)).build();
        let (_registry, trips, connections) = opened_through(&direct, &migrating);
        eprintln!("an open: {connections} connection(s), {trips} round trip(s)");
        assert!(
            trips <= OPEN_TRIPS,
            "an open of a current database took {trips} round trips on {connections} connections; held to {OPEN_TRIPS}"
        );
    }
}
