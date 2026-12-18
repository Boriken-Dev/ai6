//! What a PostgreSQL server adds to the Registry's own rules: a stalled Station, writers whose
//! server defaults to serializable, and the TLS a location asks for. Each case passes without
//! running when no server is named (`AI6_TEST_POSTGRES_URL`, and for TLS
//! `AI6_TEST_POSTGRES_TLS_URL`). The connection's own behaviour is coqui-db's to test.

use std::io;
use std::sync::Arc;
use std::sync::mpsc;
use std::time::{Duration, Instant};

use super::super::backend::*;
use super::super::suite::{POSTGRES_URL_ENV, PostgresStore, until};
use super::db::Clock;
use super::{SqlOptions, SqlRegistry};

/// Names a server that takes TLS only, with `sslrootcert=` pointing at the CA its
/// certificate is signed by.
const TLS_URL_ENV: &str = "AI6_TEST_POSTGRES_TLS_URL";

fn store() -> Option<PostgresStore> {
    let store = PostgresStore::new();
    if store.is_none() {
        eprintln!("skipped a PostgreSQL test: {POSTGRES_URL_ENV} is not set");
    }
    store
}

#[test]
fn a_station_stalled_in_a_transaction_is_cut_off_and_another_is_elected_within_the_lease() {
    let Some(store) = store() else { return };
    let lease = Duration::from_secs(4);
    let options = SqlOptions::for_lease(lease);
    let frozen = Arc::new(options.open_sql_registry(&store.location()).unwrap());
    assert!(frozen.elect("station-a", lease).unwrap());
    let elected_at = Instant::now();

    // Station A freezes inside a write, holding the Registry's clock row, as a paused
    // VM or a half-open connection would.
    let (started, holding) = mpsc::channel();
    let station = frozen.clone();
    std::thread::spawn(move || {
        let _ = station.db.write(Clock::Registry, |_, _| {
            started.send(()).unwrap();
            std::thread::sleep(lease * 3);
            Ok::<_, io::Error>(())
        });
    });
    holding.recv().unwrap();

    let standby = options.open_sql_registry(&store.location()).unwrap();
    until(|| standby.elect("station-b", lease).ok().filter(|won| *won));
    let taken = elected_at.elapsed();
    assert!(
        taken < lease + Duration::from_secs(3),
        "the standby took over after {taken:?}"
    );
    assert_eq!(standby.headquarters().unwrap().unwrap().term(), 2);
}

#[test]
fn stations_writing_at_once_wait_their_turn_whatever_the_server_default() {
    let Some(store) = store() else { return };
    let location = store.location_with(&[("default_transaction_isolation", "serializable")]);
    let registry = SqlRegistry::open(&location).unwrap();

    // Under the server's serializable default, Stations writing at once would fail one
    // another; read committed behind the clock row lets each wait its turn.
    let writers = (0..6)
        .map(|index| {
            let location = location.clone();
            std::thread::spawn(move || {
                let station = SqlRegistry::open(&location).unwrap();
                for _ in 0..5 {
                    station
                        .check_in(&format!("station-{index}"), Default::default())
                        .unwrap();
                }
            })
        })
        .collect::<Vec<_>>();
    for writer in writers {
        writer.join().unwrap();
    }
    assert_eq!(registry.stations(Duration::from_secs(60)).unwrap().len(), 6);
}

#[test]
fn a_registry_opens_over_tls_checked_against_the_server_s_authority() {
    let Some(server) = std::env::var(TLS_URL_ENV)
        .ok()
        .filter(|url| !url.trim().is_empty())
    else {
        eprintln!("skipped the PostgreSQL TLS test: {TLS_URL_ENV} is not set");
        return;
    };
    let schema = coqui_db::testing::TestSchema::create(&server)
        .unwrap_or_else(|error| panic!("{TLS_URL_ENV} cannot be used: {error}"));
    let location = schema.location().as_str().to_owned();
    let registry = SqlRegistry::open(&location).unwrap();
    registry.check_in("station-a", Default::default()).unwrap();
    assert_eq!(registry.stations(Duration::from_secs(60)).unwrap().len(), 1);
    // The same server's certificate is not signed by a root the platform trusts.
    let (base, query) = location.split_once('?').unwrap();
    let without_ca = format!(
        "{base}?{}",
        query
            .split('&')
            .filter(|parameter| !parameter.starts_with("sslrootcert="))
            .collect::<Vec<_>>()
            .join("&")
    );
    let refused = SqlRegistry::open(&without_ca).unwrap_err();
    assert_ne!(
        refused.kind(),
        io::ErrorKind::ConnectionRefused,
        "a certificate nobody trusts is not worth trying again: {refused}"
    );
}
