//! What a Station's start asks of its database. A Station far from it pays a round trip for each
//! statement and for each transaction's own begin and end, so the count must not grow with the
//! number of families, pools or accounts the configuration holds.

use std::net::SocketAddr;
use std::sync::Arc;
use std::time::{Duration, Instant};

use crate::directorates::m::config::stored::json;
use tokio::sync::oneshot;

use super::{DEFAULT_LEASE, ServeConfig, StationConfig, serve_with_options};
use crate::bounds::Seconds;
use crate::directorates::m::config::{ConfigProvider as _, ConfigRecord, ConfigScope, SqlProvider};
use crate::directorates::registry::sql::{SqlDatabases, SqlOptions};
use crate::directorates::registry::store::StationStore as _;
use crate::station::limits::StationLimits;

/// A small configuration and a larger one, as (pools, accounts of each).
const SMALL: (usize, usize) = (1, 1);
const LARGE: (usize, usize) = (3, 5);

/// Stores a Station record and `pools` pools of `accounts` accounts each at `location`.
fn seed(location: &str, (pools, accounts): (usize, usize)) {
    let provider = SqlProvider::open(location).unwrap();
    let global = ConfigScope::Global;
    provider
        .put(
            ConfigRecord::Station,
            &global,
            ConfigRecord::SINGLETON_KEY,
            &json!({"roles": ["control"]}),
        )
        .unwrap();
    for pool in 0..pools {
        let accounts: serde_json::Map<String, serde_json::Value> = (0..accounts)
            .map(|account| {
                (
                    format!("acct{account}"),
                    serde_json::json!({"kind": "claude-oauth-token"}),
                )
            })
            .collect();
        provider
            .put(
                ConfigRecord::Pool,
                &global,
                &format!("pool{pool}"),
                &json!({"handler": "claude", "credential_scope": "global", "account": accounts}),
            )
            .unwrap();
    }
}

/// Past every wait of a test, so that a Station makes one scheduler round and asks its
/// configuration once: what it asks then does not depend on how long the test looks.
const NEVER_AGAIN: Duration = Duration::from_secs(3600);

/// How long the counts stand still before the start is taken to be over.
const QUIET: Duration = Duration::from_secs(2);

/// What a start of one Station at `location` asked of the database, up to the end of its first
/// scheduler round: its transactions and its statements, counted after the databases were open.
async fn start_at(location: &str) -> (u64, u64) {
    let root = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(root.path().join("config")).unwrap();
    std::fs::create_dir_all(root.path().join("state")).unwrap();
    let databases = SqlDatabases::new();
    let options = SqlOptions::builder(DEFAULT_LEASE)
        .databases(&databases)
        .build();
    let provider = Arc::new(options.open_sql_config(location).unwrap());
    let registry = Arc::new(options.open_sql_registry(location).unwrap());
    // The watcher is a handle of its own, so that looking for the check-in is not counted.
    let watcher = crate::SqlRegistry::open(location).unwrap();
    let before = watcher.stations(DEFAULT_LEASE).unwrap_or_default();
    let (opened_transactions, opened_statements) =
        (databases.transactions(), databases.statements());
    let (stop, stopped) = oneshot::channel::<()>();
    let mut limits = StationLimits::default();
    limits.scheduler.interval = Seconds(NEVER_AGAIN);
    let serving = tokio::spawn(serve_with_options(
        ServeConfig::new(SocketAddr::from(([127, 0, 0, 1], 0)))
            .config_dir(root.path().join("config"))
            .config_provider(provider)
            .registry(registry.clone())
            .station_id("far-start")
            .station_config(
                StationConfig::builder()
                    .state_dir(root.path().join("state"))
                    .config_poll(NEVER_AGAIN)
                    .limits(limits)
                    .build(),
            ),
        async move {
            let _ = stopped.await;
        },
    ));
    let deadline = Instant::now() + Duration::from_secs(60);
    let mut asked = None;
    while Instant::now() < deadline && !serving.is_finished() {
        // A check-in newer than the one an earlier start left.
        let now = watcher.stations(DEFAULT_LEASE).unwrap_or_default();
        if now != before
            && now
                .into_iter()
                .any(|record| record.into_check_in().common.settings.is_some())
        {
            // The rest of the round, and what the start does beside it, follow the check-in.
            asked = Some(settled(&databases, deadline).await);
            break;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    let _ = stop.send(());
    serving.await.unwrap().unwrap();
    let (transactions, statements) = asked.expect("the Station checked in");
    (
        transactions - opened_transactions,
        statements - opened_statements,
    )
}

/// The counts of `databases` once they have stood still for [`QUIET`].
async fn settled(databases: &SqlDatabases, deadline: Instant) -> (u64, u64) {
    let mut last = (databases.transactions(), databases.statements());
    let mut since = Instant::now();
    while since.elapsed() < QUIET {
        assert!(
            Instant::now() < deadline,
            "the counts never stood still: {last:?}"
        );
        tokio::time::sleep(Duration::from_millis(50)).await;
        let now = (databases.transactions(), databases.statements());
        if now != last {
            (last, since) = (now, Instant::now());
        }
    }
    last
}

/// What a second start of a Station asks of the database at `location`, which holds `size`.
async fn second_start_at(location: &str, size: (usize, usize)) -> (u64, u64) {
    seed(location, size);
    start_at(location).await; // the first start makes what a new database lacks
    start_at(location).await
}

#[tokio::test(flavor = "multi_thread")]
async fn a_start_asks_the_database_for_a_count_that_does_not_grow_with_the_configuration() {
    let mut pairs = Vec::new();
    // The stores stay open for the whole test: dropping one removes its database.
    #[cfg(feature = "sqlite")]
    let sqlite = (
        crate::directorates::registry::suite::SqliteStore::new(),
        crate::directorates::registry::suite::SqliteStore::new(),
    );
    #[cfg(feature = "sqlite")]
    pairs.push((sqlite.0.location(), sqlite.1.location()));
    #[cfg(feature = "postgres")]
    let postgres = (
        crate::directorates::registry::suite::PostgresStore::new(),
        crate::directorates::registry::suite::PostgresStore::new(),
    );
    #[cfg(feature = "postgres")]
    match &postgres {
        (Some(small), Some(large)) => pairs.push((small.location(), large.location())),
        _ => eprintln!("skipped the PostgreSQL run"),
    }
    for (small_at, large_at) in pairs {
        let small = second_start_at(&small_at, SMALL).await;
        let large = second_start_at(&large_at, LARGE).await;
        eprintln!(
            "a start: {small:?} for {SMALL:?}, {large:?} for {LARGE:?} (transactions, statements)"
        );
        assert!(large.1 <= START_STATEMENTS, "{} statements", large.1);
        assert!(large.0 <= START_TRANSACTIONS, "{} transactions", large.0);
        // 14 more accounts in 2 more pools cost no more than the few statements that name them.
        assert!(
            large.1 <= small.1 + GROWTH_STATEMENTS,
            "{} statements for {LARGE:?} and {} for {SMALL:?}",
            large.1,
            small.1
        );
        assert!(
            large.0 <= small.0 + GROWTH_TRANSACTIONS,
            "{} transactions for {LARGE:?} and {} for {SMALL:?}",
            large.0,
            small.0
        );
    }
}

/// The configuration the program read before the Station started may be behind by then: what
/// was written since is applied at the first poll.
#[cfg(feature = "sqlite")]
#[tokio::test(flavor = "multi_thread")]
async fn a_change_made_after_the_program_read_the_configuration_is_applied() {
    let store = crate::directorates::registry::suite::SqliteStore::new();
    let location = store.location();
    seed(&location, SMALL);
    let root = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(root.path().join("config")).unwrap();
    std::fs::create_dir_all(root.path().join("state")).unwrap();
    let provider = Arc::new(SqlProvider::open(&location).unwrap());
    let read = provider.load_degraded("far-start").unwrap();
    let behind = read.revision;
    seed(&location, LARGE);
    let written = provider.revision("far-start").unwrap();
    assert!(written > behind);
    let watcher = crate::SqlRegistry::open(&location).unwrap();
    let (stop, stopped) = oneshot::channel::<()>();
    let serving = tokio::spawn(serve_with_options(
        ServeConfig::new(SocketAddr::from(([127, 0, 0, 1], 0)))
            .config_dir(root.path().join("config"))
            .config_provider(provider)
            .config_read("far-start", read)
            .registry(Arc::new(crate::SqlRegistry::open(&location).unwrap()))
            .station_id("far-start")
            .station_config(
                StationConfig::builder()
                    .state_dir(root.path().join("state"))
                    .config_poll(Duration::from_millis(100))
                    .build(),
            ),
        async move {
            let _ = stopped.await;
        },
    ));
    let deadline = Instant::now() + Duration::from_secs(60);
    let mut told = None;
    while Instant::now() < deadline && !serving.is_finished() {
        told = watcher
            .stations(DEFAULT_LEASE)
            .unwrap_or_default()
            .into_iter()
            .find_map(|record| record.into_check_in().common.settings)
            .and_then(|settings| settings.revision);
        if told == Some(written.get().to_string()) {
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    let _ = stop.send(());
    serving.await.unwrap().unwrap();
    assert_eq!(told, Some(written.get().to_string()));
}

/// What a start may ask of the database once its configuration is read as one snapshot, its
/// accounts are declared in one write and what it read twice is read once. A second start with
/// 15 accounts in 3 pools measured 31 transactions and 123 to 128 statements (SQLite and
/// PostgreSQL); the bounds leave room for the timing of the Station's background work.
const START_STATEMENTS: u64 = 140;
const START_TRANSACTIONS: u64 = 36;
/// How many more a configuration of 15 accounts in 3 pools may ask than one of a single account.
const GROWTH_STATEMENTS: u64 = 8;
const GROWTH_TRANSACTIONS: u64 = 3;
