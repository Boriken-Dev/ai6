//! The Registry in a SQL database: [`SqlRegistry`], a
//! [`RegistryBackend`](super::backend::RegistryBackend) kept in SQLite (one Station, tests)
//! or PostgreSQL (every Station of an HA deployment, with no shared filesystem).
//!
//! Each record family has its own table. A family that has moved keeps its records in columns,
//! one for each field, through `coqui_db::records` (`ai6_rec_*`); one that has not holds the
//! record as JSON text in the shape the file Registry writes, beside the columns a lookup needs.
//! A write transaction first advances the Registry's clock row, a row lock that serializes
//! writers across Stations as the file Registry's directory lock does; the brief leases, the
//! Headquarters election and Run fencing therefore keep the file Registry's guarantees, terms
//! and fences. A write of moved families alone holds their tables' counters instead. Each
//! row carries the revision of the write that last changed it. Leases expire on the
//! database's clock, read in the transaction that writes them, so the Stations' own clocks
//! do not decide who holds a lease.
//!
//! The schema, version 7, is created on first use, and the rows of a database of version 2 to 6
//! move once, when this build first opens it (`moves`); a database whose schema version is newer
//! is refused, when it is opened and on every write. Secrets are never stored: access
//! tokens are kept by digest, and credentials stay in Q's secret backends.
//!
//! A PostgreSQL location takes, besides the server's own parameters: `sslmode`
//! (`verify-full`, the default: TLS with the server's certificate checked against the
//! platform's roots, or only `sslrootcert=PATH` when given; `require`: TLS without checking
//! the certificate; `disable`: no TLS). A password not in the location comes from
//! [`SqlOptionsBuilder::password`]. `coqui_db::location::redact` hides its password for
//! messages.

mod access_tokens;
#[cfg(test)]
mod access_tokens_tests;
mod account_logins;
mod accounts;
#[cfg(test)]
mod accounts_tests;
mod agent_links;
mod agents;
mod api_keys;
mod approvals;
#[cfg(test)]
mod approvals_tests;
mod assistant_log;
mod audit;
#[cfg(test)]
mod audit_batch_tests;
mod brief_rows;
mod briefs;
#[cfg(test)]
mod briefs_tests;
mod cables;
#[cfg(test)]
mod cables_tests;
#[cfg(test)]
mod catalog;
mod charges;
#[cfg(test)]
mod charges_tests;
mod contexts;
mod controls;
#[cfg(test)]
mod cursor_reads_tests;
pub(crate) mod db;
#[cfg(test)]
mod declare_tests;
#[cfg(test)]
mod factor_reads_tests;
mod factors;
mod final_reports;
#[cfg(test)]
mod final_reports_tests;
mod gateway_relay;
mod holds;
mod knowledge;
mod leases;
mod ledgers;
mod lifetimes;
mod logbook;
#[cfg(test)]
mod logbook_tests;
mod login_reach;
mod mend;
#[cfg(test)]
mod mend_tests;
mod mission_book;
mod mission_issues;
mod mission_waits;
mod moves;
#[cfg(test)]
mod moves_tests;
mod oo_preferences;
#[cfg(all(test, feature = "postgres"))]
mod postgres_tests;
mod principals;
mod proposals;
mod purge;
mod quarantines;
#[cfg(test)]
mod quarantines_tests;
mod records;
mod referrals;
mod report_rows;
mod reports;
#[cfg(test)]
mod reports_tests;
mod reviews;
mod rows;
mod runs;
#[cfg(test)]
mod runs_tests;
mod sealed;
#[cfg(test)]
mod sealed_reads_tests;
mod sleepers;
#[cfg(all(test, feature = "postgres"))]
mod slow_link;
#[cfg(test)]
mod small_tests;
mod source_cursors;
mod stations;
mod stops;
mod timeline;
#[cfg(test)]
mod timeline_tests;
#[cfg(test)]
mod transcripts_tests;
mod trials;
mod usage;
#[cfg(test)]
mod usage_tests;

use std::fmt;
use std::io;
use std::sync::Arc;
use std::time::Duration;

use coqui_db::records::{RecordSchema, Step};
use serde::Serialize;
use serde::de::DeserializeOwned;
use zeroize::Zeroizing;

use super::ready::{NotReady, Readiness, SchemaMove};
pub use db::SqlDatabases;
use db::{Clock, Database, Tx};
pub use moves::{DroppedTable, RowsToMove, UnmovableRow};

use super::backend::Limited;
use super::limits::{LiveLimits, RegistryLimits};
use crate::bootstrap::DEFAULT_POOL_SIZE;
use crate::bounds::Limit;

/// How a SQL Registry or roster connects to PostgreSQL: a password kept out of the location,
/// and timeouts derived from the Headquarters lease, so a Station that stalls inside a
/// transaction is cut off well before the others need to take over from it.
///
/// From a lease `L`: a statement, a wait for a lock and an idle open transaction are ended
/// after `L/4` (`statement_timeout`, `lock_timeout`, `idle_in_transaction_session_timeout`,
/// set on each run); connecting gives up and TCP keepalives start after `L/6`
/// (`connect_timeout`, `keepalives_idle`), probe every `L/60` (`keepalives_interval`; both in
/// whole seconds, one at least, as Linux takes no less), and
/// unacknowledged data drops the connection after `L/4` (`tcp_user_timeout`, where the
/// platform has it). A location that sets one of them
/// itself (a parameter, or `-c` in `options`) keeps its own. SQLite ignores these, and waits
/// for another connection's lock for its busy timeout instead.
///
/// The options also carry the [`RegistryLimits`] the opened Registry applies, whichever store
/// the location names.
#[derive(Clone)]
pub struct SqlOptions {
    lease: Duration,
    password: Option<Zeroizing<String>>,
    busy_timeout: Duration,
    pool: Pool,
    databases: SqlDatabases,
    limits: RegistryLimits,
    migrate: bool,
    /// Whether an open moves the rows of an earlier schema however far the database is.
    anywhere: bool,
}

/// The connections of a database and how long each statement may take on them. A timeout left
/// unset is a share of the Headquarters lease.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Pool {
    size: usize,
    statement_timeout: Option<Duration>,
    lock_timeout: Option<Duration>,
    idle_in_transaction_timeout: Option<Duration>,
    checkout_timeout: Option<Duration>,
}

impl Default for Pool {
    fn default() -> Self {
        Self {
            size: DEFAULT_POOL_SIZE,
            statement_timeout: None,
            lock_timeout: None,
            idle_in_transaction_timeout: None,
            checkout_timeout: None,
        }
    }
}

impl fmt::Debug for SqlOptions {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("SqlOptions")
            .field("lease", &self.lease)
            .field("password", &self.password.as_ref().map(|_| "***"))
            .field("busy_timeout", &self.busy_timeout)
            .field("pool", &self.pool)
            .field("limits", &self.limits)
            .field("migrate", &self.migrate)
            .field("anywhere", &self.anywhere)
            .finish()
    }
}

impl Default for SqlOptions {
    /// Timeouts for the default Headquarters lease, [`DEFAULT_LEASE`](super::store::DEFAULT_LEASE).
    fn default() -> Self {
        Self::for_lease(super::store::DEFAULT_LEASE)
    }
}

impl SqlOptions {
    /// Timeouts derived from a Headquarters lease of `lease`.
    pub fn for_lease(lease: Duration) -> Self {
        Self {
            lease,
            password: None,
            busy_timeout: crate::bootstrap::DEFAULT_SQLITE_BUSY_TIMEOUT,
            pool: Pool::default(),
            databases: SqlDatabases::new(),
            limits: RegistryLimits::default(),
            migrate: true,
            anywhere: false,
        }
    }

    /// The limits the opened Registry applies.
    pub fn limits(&self) -> &RegistryLimits {
        &self.limits
    }

    /// Whether opening a Registry rewrites the records an earlier build wrote in a shape this one
    /// does not read ([`ApprovalStore::migrate_approvals`](super::approvals::ApprovalStore::migrate_approvals)).
    pub fn migrates(&self) -> bool {
        self.migrate
    }

    /// The databases these options open through.
    pub(crate) fn databases_of(&self) -> &SqlDatabases {
        &self.databases
    }

    pub(crate) fn password(&self) -> Option<&str> {
        self.password.as_deref().map(String::as_str)
    }

    fn fraction(&self, divisor: u32) -> Duration {
        self.lease / divisor
    }

    /// The database layer's settings: the timeouts above, one connection for each handle. The
    /// layer rounds a keepalive up to whole seconds.
    #[cfg_attr(
        not(any(feature = "sqlite", feature = "postgres")),
        allow(dead_code, reason = "only a database that can be opened reads these")
    )]
    pub(crate) fn settings(&self) -> coqui_db::Settings {
        let mut settings = coqui_db::Settings::default();
        settings.statement_timeout = self.pool.statement_timeout.unwrap_or(self.fraction(4));
        settings.lock_timeout = self.pool.lock_timeout.unwrap_or(self.fraction(4));
        settings.idle_in_transaction_timeout = self
            .pool
            .idle_in_transaction_timeout
            .unwrap_or(self.fraction(4));
        settings.connect_timeout = self.fraction(6);
        settings.keepalives_idle = self.fraction(6);
        settings.keepalives_interval = self.fraction(60);
        settings.tcp_user_timeout = self.fraction(4);
        settings.busy_timeout = self.busy_timeout;
        settings.pool_size = self.pool.size;
        settings.checkout_timeout = self.pool.checkout_timeout;
        settings
    }
}

/// Builds a [`SqlOptions`]: set what differs from the defaults, then [`build`](Self::build).
#[derive(Debug, Clone)]
#[must_use]
pub struct SqlOptionsBuilder(SqlOptions);

impl SqlOptions {
    /// A builder over what [`SqlOptions::for_lease`] makes.
    pub fn builder(lease: Duration) -> SqlOptionsBuilder {
        SqlOptionsBuilder(Self::for_lease(lease))
    }

    /// A builder over this value, to change what it holds.
    pub fn into_builder(self) -> SqlOptionsBuilder {
        SqlOptionsBuilder(self)
    }
}

impl Default for SqlOptionsBuilder {
    /// A builder over [`SqlOptions::default`].
    fn default() -> Self {
        Self(SqlOptions::default())
    }
}

impl SqlOptionsBuilder {
    /// The finished [`SqlOptions`].
    #[must_use]
    pub fn build(self) -> SqlOptions {
        self.0
    }

    /// The limits the opened Registry applies. Default [`RegistryLimits::default`].
    pub fn limits(mut self, limits: RegistryLimits) -> Self {
        self.0.limits = limits;
        self
    }

    /// How long a SQLite connection waits for a lock another connection holds. Default 30 s.
    pub fn busy_timeout(mut self, timeout: Duration) -> Self {
        self.0.busy_timeout = timeout;
        self
    }

    /// Whether opening a Registry rewrites, in place, the records an earlier build wrote in a
    /// shape this one does not read. Default `true`, what a Station and the gateway open with; a
    /// reader that must change nothing, such as `ai6 config check`, opens with `false`.
    pub fn migrate(mut self, migrate: bool) -> Self {
        self.0.migrate = migrate;
        self
    }

    /// How many connections the database keeps, at least one. Default
    /// [`DEFAULT_POOL_SIZE`].
    pub fn pool_size(mut self, size: usize) -> Self {
        self.0.pool.size = size;
        self
    }

    /// How long one statement may run on PostgreSQL. Default a quarter of the lease.
    pub fn statement_timeout(mut self, timeout: Duration) -> Self {
        self.0.pool.statement_timeout = Some(timeout);
        self
    }

    /// How long a statement waits for a lock on PostgreSQL. Default a quarter of the lease.
    pub fn lock_timeout(mut self, timeout: Duration) -> Self {
        self.0.pool.lock_timeout = Some(timeout);
        self
    }

    /// How long PostgreSQL leaves a transaction open and idle. Default a quarter of the lease.
    pub fn idle_in_transaction_timeout(mut self, timeout: Duration) -> Self {
        self.0.pool.idle_in_transaction_timeout = Some(timeout);
        self
    }

    /// How long a call waits for a free connection; `None` waits as long as it takes, which is the
    /// default.
    pub fn checkout_timeout(mut self, timeout: Option<Duration>) -> Self {
        self.0.pool.checkout_timeout = timeout;
        self
    }

    /// What `[registry]` sets: the lock wait of SQLite, the connections of a database and the
    /// timeouts of PostgreSQL.
    pub fn registry(self, settings: &crate::bootstrap::RegistrySettings) -> Self {
        self.busy_timeout(settings.sqlite_busy_timeout())
            .pool_size(settings.pool_size())
            .statement_timeout(settings.statement_timeout())
            .lock_timeout(settings.lock_timeout())
            .idle_in_transaction_timeout(settings.idle_in_transaction_timeout())
            .checkout_timeout(settings.checkout_timeout())
    }

    /// Opens through `databases`: a location another open of it already holds is shared, not
    /// opened again.
    pub fn databases(mut self, databases: &SqlDatabases) -> Self {
        self.0.databases = databases.clone();
        self
    }

    /// The password to connect with when the location gives none.
    pub fn password(mut self, password: impl Into<String>) -> Self {
        self.0.password = Some(Zeroizing::new(password.into()));
        self
    }
}

/// The tables of records of schema version 3. A later version's tables get a schema of their
/// own. This one's version grows with a column of one of its tables: version 2 added what a
/// Run was given.
fn records_1() -> io::Result<RecordSchema> {
    Ok(RecordSchema::builder("ai6_records_1", 2)
        .table(&audit::TABLE)
        .table(&logbook::TABLE)
        .table(&runs::TABLE)
        .step(2, Step::add_column("ai6_rec_runs", "input"))
        .require_hold()
        .build()?)
}

/// The tables of records schema version 4 added. This one's version grows with a column of one of
/// its tables: version 2 added what a charge's turns took.
fn records_2() -> io::Result<RecordSchema> {
    Ok(RecordSchema::builder("ai6_records_2", 2)
        .table(&approvals::TABLE)
        .table(&approvals::CLASS_TABLE)
        .table(&final_reports::TABLE)
        .table(&charges::TABLE)
        .step(2, Step::add_column("ai6_rec_charges", "spent"))
        .require_hold()
        .build()?)
}

/// The tables of records a later build added to schema version 4 without moving a row: a table
/// with no earlier table is made empty where it is missing, and an earlier build, which does not
/// know the schema, leaves it alone.
fn records_stops() -> io::Result<RecordSchema> {
    Ok(RecordSchema::builder("ai6_records_stops", 1)
        .table(&stops::TABLE)
        .require_hold()
        .build()?)
}

/// The lifetimes access tokens were asked for: as [`records_stops`], a table a later build added
/// without moving a row, which an earlier build leaves alone.
fn records_lifetimes() -> io::Result<RecordSchema> {
    Ok(RecordSchema::builder("ai6_records_lifetimes", 1)
        .table(&lifetimes::TABLE)
        .require_hold()
        .build()?)
}

/// The logins pool accounts lead to: as [`records_stops`], a table a later build added without
/// moving a row, which an earlier build leaves alone.
fn records_account_logins() -> io::Result<RecordSchema> {
    Ok(RecordSchema::builder("ai6_records_account_logins", 1)
        .table(&account_logins::TABLE)
        .require_hold()
        .build()?)
}

/// The logins every certified Station may hold: as [`records_stops`], a table a later build added
/// without moving a row, which an earlier build leaves alone.
fn records_login_reach() -> io::Result<RecordSchema> {
    Ok(RecordSchema::builder("ai6_records_login_reach", 1)
        .table(&login_reach::TABLE)
        .require_hold()
        .build()?)
}

/// Why Missions wait: as [`records_stops`], a table a later build added without moving a row,
/// which an earlier build leaves alone.
fn records_mission_waits() -> io::Result<RecordSchema> {
    Ok(RecordSchema::builder("ai6_records_mission_waits", 1)
        .table(&mission_waits::TABLE)
        .require_hold()
        .build()?)
}

/// What charges said of the questions they referred, and when a person last opened a Report: as
/// [`records_stops`], tables a later build added without moving a row, which an earlier build
/// leaves alone.
fn records_referrals() -> io::Result<RecordSchema> {
    Ok(RecordSchema::builder("ai6_records_referrals", 1)
        .table(&referrals::TABLE)
        .table(&referrals::OPENING_TABLE)
        .require_hold()
        .build()?)
}

/// The tables of records schema version 5 added.
fn records_3() -> io::Result<RecordSchema> {
    Ok(RecordSchema::builder("ai6_records_3", 1)
        .table(&usage::TABLE)
        .table(&timeline::TABLE)
        .table(&assistant_log::TABLE)
        .table(&contexts::TABLE)
        .table(&ledgers::TABLE)
        .table(&ledgers::LINE_TABLE)
        .table(&access_tokens::TABLE)
        .table(&cables::TABLE)
        .table(&cables::RECIPIENTS)
        .table(&cables::QUOTA_TABLE)
        .table(&report_rows::TABLE)
        .table(&report_rows::VERSION_TABLE)
        .table(&report_rows::LINK_TABLE)
        .table(&report_rows::SOURCE_TABLE)
        .table(&report_rows::CLEARANCE_TABLE)
        .table(&quarantines::TABLE)
        .table(&quarantines::INCIDENT_TABLE)
        .table(&agents::TABLE)
        .table(&holds::TABLE)
        .table(&api_keys::TABLE)
        .table(&sleepers::TABLE)
        .require_hold()
        .build()?)
}

/// The tables of records schema version 6 added.
fn records_4() -> io::Result<RecordSchema> {
    Ok(RecordSchema::builder("ai6_records_4", 1)
        .table(&brief_rows::TABLE)
        .table(&brief_rows::TRANSCRIPTS)
        .table(&mission_book::IDS)
        .table(&mission_book::COUNTERS)
        .table(&mission_book::TOMBSTONES)
        .table(&proposals::TABLE)
        .table(&source_cursors::TABLE)
        .require_hold()
        .build()?)
}

/// The table of records schema version 7 added; the seats beside it are a schema of
/// `coqui_acp_seats`' own ([`accounts::SEATS`]).
fn records_5() -> io::Result<RecordSchema> {
    Ok(RecordSchema::builder("ai6_records_5", 1)
        .table(&accounts::TABLE)
        .require_hold()
        .build()?)
}

/// The Registry kept in a SQLite or PostgreSQL database.
///
/// Open one per Station with [`SqlRegistry::open`]; every handle on the same database sees
/// the same records.
#[derive(Debug)]
pub struct SqlRegistry {
    db: Arc<Database>,
    limits: LiveLimits,
}

impl SqlRegistry {
    /// Opens the Registry at `location` with the default [`SqlOptions`].
    ///
    /// # Errors
    ///
    /// As [`SqlOptions::open_sql_registry`].
    pub fn open(location: &str) -> io::Result<Self> {
        SqlOptions::default().open_sql_registry(location)
    }
}

impl SqlOptions {
    /// Opens the Registry at `location` with these options, creating or upgrading its tables
    /// and, unless [`SqlOptionsBuilder::migrate`] said `false`, rewriting the records an earlier
    /// build wrote in a shape this one does not read.
    ///
    /// `location` is `sqlite:PATH` (or `sqlite://PATH`) for a SQLite file, or a PostgreSQL
    /// connection URL (`postgres://` or `postgresql://`), whose parameters (such as
    /// `options=-c search_path=…` for a schema) pass to the server, besides those this module
    /// reads (`sslmode`, `sslrootcert`).
    ///
    /// # Errors
    ///
    /// `InvalidInput` for a location that is neither or an unsupported `sslmode`,
    /// `Unsupported` when this build lacks that database's cargo feature (`sqlite`,
    /// `postgres`) or the schema is newer than this build, and the database's own error when
    /// it cannot be reached or its certificate is not trusted.
    pub fn open_sql_registry(&self, location: &str) -> io::Result<SqlRegistry> {
        let registry = SqlRegistry {
            db: self.databases.open(location, self)?,
            limits: LiveLimits::new(self.limits.clone()),
        };
        if self.migrate {
            super::approvals::migrate_at_open(&registry);
        }
        Ok(registry)
    }
}

impl SqlRegistry {
    /// The transactions this handle has made, and the statements it ran.
    #[cfg(test)]
    pub(crate) fn tally(&self) -> (u64, u64) {
        let stats = self.db.tally();
        (stats.transactions, stats.statements)
    }

    fn read<T, E: From<io::Error>>(
        &self,
        work: impl FnOnce(&mut Tx<'_>) -> Result<T, E>,
    ) -> Result<T, E> {
        self.db.read(work)
    }

    /// A read of one statement, without a transaction around it.
    fn read_lone<T, E: From<io::Error>>(
        &self,
        work: impl FnOnce(&mut Tx<'_>) -> Result<T, E>,
    ) -> Result<T, E> {
        self.db.read_lone(work)
    }

    /// One query that writes nothing, without a transaction around it.
    fn read_one(&self, sql: &str, params: &[db::Value]) -> io::Result<Vec<db::Row>> {
        self.db.read_one(sql, params)
    }

    fn write<T, E: From<io::Error>>(
        &self,
        work: impl FnOnce(&mut Tx<'_>, i64) -> Result<T, E>,
    ) -> Result<T, E> {
        self.db.write(Clock::Registry, work)
    }
}

impl SqlRegistry {
    /// The limits in force now.
    fn current_limits(&self) -> Arc<RegistryLimits> {
        self.limits.get()
    }
}

impl Readiness for SqlRegistry {
    fn ready(&self, within: Duration) -> Result<(), NotReady> {
        self.db.ready(within)
    }
}

impl SqlOptions {
    /// What a migrating open of the database at `location` would move in its schema, when these
    /// options do not migrate (`migrate(false)`): `None` when the schema is the one this build
    /// writes, and for options that migrate, which have moved it already.
    ///
    /// # Errors
    ///
    /// As [`open_sql_registry`](Self::open_sql_registry); a schema newer than this build is
    /// refused naming both versions.
    pub fn schema_move(&self, location: &str) -> io::Result<Option<SchemaMove>> {
        Ok(self.databases.open(location, self)?.schema_move())
    }

    /// The rows the first start of this build would move into its own tables at `location`, with
    /// the first ten it would refuse and the tables of an earlier move it would drop; `None` when
    /// the database is of this build's schema. Reads each of them and changes nothing, for options
    /// that do not migrate (`migrate(false)`).
    ///
    /// # Errors
    ///
    /// As [`schema_move`](Self::schema_move).
    pub fn rows_to_move(&self, location: &str) -> io::Result<Option<RowsToMove>> {
        let database = self.databases.open(location, self)?;
        database
            .schema_move()
            .map(|moved| moves::check(&database, moved.from, 10))
            .transpose()
    }

    /// What the tables of records at `location` lack of what this build declares or keep otherwise
    /// (a column changed by hand, an index that was dropped), in the database's words; `None` when
    /// they are whole, or are of an earlier schema, whose tables the first start makes. No start
    /// looks for it: a start takes the word of the last whole look. Changes nothing, for options
    /// that do not migrate (`migrate(false)`).
    ///
    /// # Errors
    ///
    /// As [`schema_move`](Self::schema_move).
    pub fn tables_at_fault(&self, location: &str) -> io::Result<Option<String>> {
        self.databases.open(location, self)?.at_fault()
    }

    /// Moves the rows of an earlier schema at `location` into this build's tables, from wherever
    /// this runs: an open that is far from its database, by the time its statements take, waits up
    /// to an hour for a process beside it when the move would hold the database over a minute.
    /// Does nothing when the database is of this build's schema.
    ///
    /// # Errors
    ///
    /// As [`open_sql_registry`](Self::open_sql_registry); `InvalidData` naming the table and key of
    /// a row that cannot move, with nothing changed.
    pub fn move_rows(&self, location: &str) -> io::Result<()> {
        let options = Self {
            migrate: true,
            anywhere: true,
            ..self.clone()
        };
        Database::open(location, &options).map(drop)
    }

    /// Gives the database at `location` back to the build that ran on it before this one: the tables
    /// that build wrote, kept since the rows moved, are brought up to date with what was written
    /// since and take their names again. The schema is then the one the database came from: 3, or 2
    /// when it never held 3. What a build before that one kept went with the move. Every Station and
    /// gateway must be stopped first. The next start of this build moves the rows again.
    ///
    /// # Errors
    ///
    /// `ResourceBusy` naming the Stations that checked in within the last minute, `InvalidInput`
    /// for a database that is not of this build's schema, `NotFound` when it holds no kept
    /// tables (this build made it), and the database's own error.
    pub fn move_back(&self, location: &str) -> io::Result<()> {
        use super::store::StationStore as _;
        let registry = SqlRegistry {
            db: Arc::new(Database::open_moved(location, self)?),
            limits: LiveLimits::new(self.limits.clone()),
        };
        let running: Vec<String> = registry
            .stations(Duration::from_secs(60))?
            .iter()
            .map(|station| station.station().to_owned())
            .collect();
        if !running.is_empty() {
            return Err(io::Error::new(
                io::ErrorKind::ResourceBusy,
                format!(
                    "{} checked in within the last minute: stop every Station and the gateway, \
                     then try again a minute later",
                    running.join(", ")
                ),
            ));
        }
        moves::move_back(&registry.db)
    }
}

impl Limited for SqlRegistry {
    fn limits(&self) -> Arc<RegistryLimits> {
        self.limits.get()
    }

    fn set_limits(&self, limits: RegistryLimits) {
        self.limits.set(limits);
    }
}

/// A record as stored: compact JSON.
fn to_json(value: &impl Serialize) -> io::Result<String> {
    serde_json::to_string(value).map_err(io::Error::other)
}

/// A record as stored, refused past `limit` bytes as the file Registry refuses it.
fn bounded_json(value: &impl Serialize, limit: Limit, what: &str) -> io::Result<String> {
    let text = to_json(value)?;
    if !limit.allows(text.len()) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            format!("{what} exceeds the size limit"),
        ));
    }
    Ok(text)
}

/// `limit` as a SQL row count: `i64::MAX` when there is none.
fn row_limit(limit: Limit) -> i64 {
    limit
        .get()
        .and_then(|bound| i64::try_from(bound).ok())
        .unwrap_or(i64::MAX)
}

/// Reads a stored record; a malformed one is `InvalidData`.
fn from_json<T: DeserializeOwned>(text: &str, what: &str) -> io::Result<T> {
    serde_json::from_str(text).map_err(|error| {
        io::Error::new(
            io::ErrorKind::InvalidData,
            format!("invalid {what}: {error}"),
        )
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::directorates::registry::backend::*;
    use crate::directorates::registry::suite;

    #[cfg(feature = "sqlite")]
    #[test]
    fn a_sqlite_file_in_a_directory_that_is_not_there_yet_is_opened_and_makes_it() {
        let root = tempfile::tempdir().unwrap();
        let file = root.path().join("config").join("ai6").join("ai6.db");
        let location = format!("sqlite:{}", file.display());
        SqlOptions::default().open_sql_registry(&location).unwrap();
        assert!(file.is_file());
        SqlOptions::default().open_sql_config(&location).unwrap();
    }

    #[test]
    fn a_password_never_reaches_a_message_and_sql_tls_is_classified() {
        use crate::directorates::m::policies::views::SqlTls;
        assert_eq!(
            SqlTls::of(Some("postgres://ai6@db/ai6")),
            SqlTls::NoneOrVerified
        );
        assert_eq!(
            SqlTls::of(Some(
                "postgres://ai6@db/ai6?sslmode=verify-full&sslrootcert=ca.pem"
            )),
            SqlTls::NoneOrVerified
        );
        assert_eq!(
            SqlTls::of(Some("sqlite:registry.db")),
            SqlTls::NoneOrVerified
        );
        assert_eq!(
            SqlTls::of(Some("postgres://ai6:pw@db/ai6?sslmode=disable")),
            SqlTls::Disable
        );
        assert_eq!(
            SqlTls::of(Some("postgres://ai6@db/ai6?sslmode=require")),
            SqlTls::Require
        );
        assert_eq!(
            SqlTls::of(Some("postgres://ai6@db/ai6?sslmode=prefer")),
            SqlTls::NoneOrVerified,
            "a mode the layer refuses is not a downgrade"
        );
        assert!(
            !format!(
                "{:?}",
                SqlOptions::default()
                    .into_builder()
                    .password("s3cret")
                    .build()
            )
            .contains("s3cret")
        );
    }

    #[test]
    fn the_database_settings_follow_the_headquarters_lease() {
        let settings = SqlOptions::for_lease(Duration::from_secs(60)).settings();
        assert_eq!(settings.statement_timeout, Duration::from_secs(15));
        assert_eq!(settings.lock_timeout, Duration::from_secs(15));
        assert_eq!(
            settings.idle_in_transaction_timeout,
            Duration::from_secs(15)
        );
        assert_eq!(settings.tcp_user_timeout, Duration::from_secs(15));
        assert_eq!(settings.connect_timeout, Duration::from_secs(10));
        assert_eq!(settings.keepalives_idle, Duration::from_secs(10));
        assert_eq!(settings.keepalives_interval, Duration::from_secs(1));
        assert_eq!(
            settings.pool_size, DEFAULT_POOL_SIZE,
            "the Registry and the roster one each"
        );
        assert_eq!(
            settings.busy_timeout,
            crate::bootstrap::DEFAULT_SQLITE_BUSY_TIMEOUT
        );
        let short = SqlOptions::for_lease(Duration::from_secs(2)).settings();
        assert_eq!(
            short.lock_timeout,
            Duration::from_millis(500),
            "a short lease gives short timeouts"
        );
        let busy = SqlOptions::default()
            .into_builder()
            .busy_timeout(Duration::from_secs(7))
            .build()
            .settings();
        assert_eq!(busy.busy_timeout, Duration::from_secs(7));
    }

    /// Runs `case` on SQLite and, when a server is named, on PostgreSQL, with the location.
    pub(super) fn on_each_database(case: impl Fn(&str)) {
        #[cfg(feature = "sqlite")]
        case(&suite::SqliteStore::new().location());
        #[cfg(feature = "postgres")]
        match suite::PostgresStore::new() {
            Some(store) => case(&store.location()),
            None => eprintln!("skipped the PostgreSQL run: {}", suite::POSTGRES_URL_ENV),
        }
    }

    #[test]
    fn a_station_older_than_the_schema_stops_writing() {
        on_each_database(|location| {
            let station = SqlRegistry::open(location).unwrap();
            station.check_in("station-a", Default::default()).unwrap();
            // A newer ai6 migrates the database while this Station keeps running.
            station
                .db
                .write(Clock::Registry, |tx, _| {
                    tx.execute(
                        "INSERT INTO ai6_schema (version) VALUES ($1)",
                        &[Value::Int(db::SCHEMA_VERSION + 1)],
                    )
                })
                .unwrap();
            let refused = station
                .check_in("station-a", Default::default())
                .unwrap_err();
            assert_eq!(refused.kind(), io::ErrorKind::Unsupported, "{refused}");
            assert!(
                station.stations(Duration::from_secs(60)).is_ok(),
                "reading goes on"
            );
            assert_eq!(
                SqlRegistry::open(location).unwrap_err().kind(),
                io::ErrorKind::Unsupported
            );
        });
    }

    fn table_answers(registry: &SqlRegistry, table: &str) -> bool {
        registry
            .db
            .read(|tx| tx.query_opt(&format!("SELECT count(*) FROM {table}"), &[]))
            .is_ok()
    }

    /// Takes away one table and one index, as a database a newer build first opens lacks them.
    fn lose_a_table_and_an_index(registry: &SqlRegistry) {
        registry
            .db
            .write(Clock::Registry, |tx, _| {
                tx.execute("DROP TABLE ai6_issue_proposals", &[])?;
                tx.execute("DROP INDEX ai6_controls_station", &[])
            })
            .unwrap();
    }

    fn clock_revision(registry: &SqlRegistry) -> i64 {
        registry
            .db
            .read(|tx| {
                tx.query_opt(
                    "SELECT revision FROM ai6_clock WHERE name = $1",
                    &["registry".into()],
                )?
                .ok_or_else(|| io::Error::other("no clock row"))?
                .int(0)
            })
            .unwrap()
    }

    #[test]
    fn a_factor_read_leaves_the_registry_clock_alone_and_a_change_does_not() {
        use crate::directorates::registry::factors::{FactorChange, FactorStore};
        on_each_database(|location| {
            let registry = SqlRegistry::open(location).unwrap();
            registry
                .factor_update("pending", "k", &mut |_| {
                    Ok(FactorChange::Put("v".to_owned()))
                })
                .unwrap();
            let revision = clock_revision(&registry);
            for key in ["k", "nobody"] {
                registry.factor_get("pending", key).unwrap();
            }
            assert_eq!(clock_revision(&registry), revision, "reads write nothing");
            registry
                .factor_update("pending", "nobody", &mut |_| Ok(FactorChange::Keep))
                .unwrap();
            assert!(
                clock_revision(&registry) > revision,
                "a change that keeps what is held is still a write"
            );
        });
    }

    #[test]
    fn an_enrolment_of_the_key_already_held_writes_nothing() {
        use crate::directorates::registry::station_links::StationLinkStore;
        on_each_database(|location| {
            let registry = SqlRegistry::open(location).unwrap();
            registry
                .enrol_station_link("worker", "sha256:aa", Some(7), 10.0)
                .unwrap();
            let revision = clock_revision(&registry);
            let again = registry
                .enrol_station_link("worker", "sha256:aa", Some(7), 20.0)
                .unwrap();
            assert!(!again.changed);
            assert_eq!(
                clock_revision(&registry),
                revision,
                "the same key is read, not written"
            );
            let changed = registry
                .enrol_station_link("worker", "sha256:bb", Some(7), 30.0)
                .unwrap();
            assert!(changed.changed);
            assert!(clock_revision(&registry) > revision);
        });
    }

    #[test]
    fn a_factor_read_is_one_statement_and_no_transaction() {
        use crate::directorates::registry::factors::FactorStore;
        on_each_database(|location| {
            let registry = SqlRegistry::open(location).unwrap();
            let (calls, statements) = registry.tally();
            registry.factor_get("station-links", "worker").unwrap();
            let (after_calls, after_statements) = registry.tally();
            assert_eq!(after_calls, calls, "a lone read is no transaction");
            assert_eq!(after_statements, statements + 1, "and one statement");
        });
    }

    #[test]
    fn what_a_database_lacks_is_made_when_it_is_opened_and_nothing_else_changes() {
        on_each_database(|location| {
            let station = SqlRegistry::open(location).unwrap();
            station.check_in("station-a", Default::default()).unwrap();
            lose_a_table_and_an_index(&station);
            assert!(!table_answers(&station, "ai6_issue_proposals"));
            let revision = clock_revision(&station);

            let again = SqlRegistry::open(location).unwrap();
            assert!(table_answers(&again, "ai6_issue_proposals"));
            let objects = again.db.read(|tx| again.db.objects(tx)).unwrap();
            assert!(objects.contains("ai6_controls_station"), "{objects:?}");
            assert_eq!(clock_revision(&again), revision, "the clock keeps counting");
            assert_eq!(again.stations(Duration::from_secs(60)).unwrap().len(), 1);
            let (rows, version) = again
                .db
                .read(|tx| {
                    let row = tx
                        .query_opt("SELECT count(*), max(version) FROM ai6_schema", &[])?
                        .ok_or_else(|| io::Error::other("no row"))?;
                    Ok::<_, io::Error>((row.int(0)?, row.int(1)?))
                })
                .unwrap();
            assert_eq!(
                (rows, version),
                (1, db::SCHEMA_VERSION),
                "still one row, of this version"
            );
        });
    }

    #[test]
    fn a_database_from_before_the_gateway_relay_gains_its_tables_and_keeps_the_rest() {
        use crate::directorates::registry::factors::{FactorChange, FactorStore};
        use crate::directorates::registry::gateway_relay::{GatewayMail, GatewayRelayStore};
        on_each_database(|location| {
            let old = SqlRegistry::open(location).unwrap();
            old.check_in("station-a", Default::default()).unwrap();
            old.factor_update("watch", "k", &mut |_| Ok(FactorChange::Put("v".to_owned())))
                .unwrap();
            for statement in [
                "DROP TABLE ai6_gateway_mail",
                "DROP TABLE ai6_gateway_frames",
                "DROP INDEX ai6_factors_revision",
            ] {
                alter(&old, statement);
            }
            assert!(!table_answers(&old, "ai6_gateway_mail"));
            assert!(!table_answers(&old, "ai6_gateway_frames"));
            let revision = clock_revision(&old);

            let again = SqlRegistry::open(location).unwrap();
            assert!(table_answers(&again, "ai6_gateway_mail"));
            assert!(table_answers(&again, "ai6_gateway_frames"));
            let objects = again.db.read(|tx| again.db.objects(tx)).unwrap();
            for name in [
                "ai6_factors_revision",
                "ai6_gateway_mail_revision",
                "ai6_gateway_mail_addressee",
                "ai6_gateway_mail_expires",
                "ai6_gateway_frames_at",
                "ai6_gateway_frames_revision",
            ] {
                assert!(objects.contains(name), "{name} in {objects:?}");
            }
            assert_eq!(clock_revision(&again), revision, "the clock keeps counting");
            assert_eq!(again.stations(Duration::from_secs(60)).unwrap().len(), 1);
            assert_eq!(
                again.factor_get("watch", "k").unwrap().as_deref(),
                Some("v"),
                "what was kept is kept"
            );
            again
                .mail_put(&GatewayMail::new("m", "a", "note", "x", 1.0e12), 4)
                .unwrap();
            assert_eq!(again.mail_since(0, 4).unwrap().len(), 1);
        });
    }

    #[test]
    fn a_database_from_before_controls_were_read_by_revision_gains_the_index() {
        use crate::directorates::registry::controls::{ControlRecord, ControlStore};
        on_each_database(|location| {
            let old = SqlRegistry::open(location).unwrap();
            let record = ControlRecord {
                control_id: "c1".to_owned(),
                operation: "G".to_owned(),
                mission: "m-1".to_owned(),
                run: None,
                asked_run: None,
                action: "cancel".to_owned(),
                agent: None,
                message: None,
                station: "worker".to_owned(),
                status: "queued".to_owned(),
                state: None,
                reason: None,
                requested_by: "ada".to_owned(),
                requested_at: 1.0,
                finished_at: None,
                delivered_at: None,
                applied_at: None,
                idempotency_key: "k".to_owned(),
                actor: "person:ada".to_owned(),
            };
            old.put_control(&record).unwrap();
            alter(&old, "DROP INDEX ai6_controls_revision");
            alter(&old, "DROP INDEX ai6_controls_station");
            let revision = clock_revision(&old);

            let again = SqlRegistry::open(location).unwrap();
            let objects = again.db.read(|tx| again.db.objects(tx)).unwrap();
            assert!(objects.contains("ai6_controls_revision"), "{objects:?}");
            assert!(objects.contains("ai6_controls_station"), "{objects:?}");
            assert_eq!(clock_revision(&again), revision, "the clock keeps counting");
            let read = again.controls_since(0, 10).unwrap();
            assert_eq!(read.len(), 1, "what was kept is kept");
            assert_eq!(read[0].0, record);
        });
    }

    #[test]
    fn a_change_of_a_control_that_changes_nothing_opens_no_write_and_moves_no_clock() {
        use crate::directorates::registry::controls::{ControlChange, ControlRecord, ControlStore};
        on_each_database(|location| {
            let registry = SqlRegistry::open(location).unwrap();
            let record = ControlRecord {
                control_id: "c1".to_owned(),
                operation: "G".to_owned(),
                mission: "m-1".to_owned(),
                run: None,
                asked_run: None,
                action: "cancel".to_owned(),
                agent: None,
                message: None,
                station: "worker".to_owned(),
                status: "queued".to_owned(),
                state: None,
                reason: None,
                requested_by: "ada".to_owned(),
                requested_at: 1.0,
                finished_at: None,
                delivered_at: None,
                applied_at: None,
                idempotency_key: "k".to_owned(),
                actor: "person:ada".to_owned(),
            };
            registry.put_control(&record).unwrap();
            let revision = clock_revision(&registry);
            let (calls, _) = registry.tally();
            // Kept, of a control that is there and of one that is not.
            for id in ["c1", "nothing"] {
                registry
                    .update_control(id, &mut |_| Ok(ControlChange::Keep))
                    .unwrap();
            }
            let (after, _) = registry.tally();
            assert_eq!(after, calls, "no transaction opened");
            assert_eq!(clock_revision(&registry), revision, "and no clock moved");
            // A change to make is made, and moves it.
            let mut delivered = record.clone();
            delivered.status = "delivered".to_owned();
            registry
                .update_control("c1", &mut |_| {
                    Ok(ControlChange::Put(Box::new(delivered.clone())))
                })
                .unwrap();
            assert!(clock_revision(&registry) > revision);
            assert_eq!(registry.control("c1").unwrap().unwrap().status, "delivered");
        });
    }

    #[test]
    fn an_empty_mail_post_and_a_poll_of_new_mail_write_nothing() {
        use crate::directorates::registry::gateway_relay::GatewayRelayStore;
        on_each_database(|location| {
            let registry = SqlRegistry::open(location).unwrap();
            let revision = clock_revision(&registry);
            let (calls, _) = registry.tally();
            assert_eq!(registry.mail_take_next("nobody", &["note"]).unwrap(), None);
            assert_eq!(registry.mail_take("nothing").unwrap(), None);
            assert_eq!(registry.mail_sweep(1.0e12).unwrap(), 0);
            assert!(registry.mail_since(0, 10).unwrap().is_empty());
            assert_eq!(registry.relay_heads().unwrap(), Default::default());
            assert!(registry.frames_since(&["s"], 0, 10).unwrap().is_empty());
            let (after, _) = registry.tally();
            assert_eq!(after, calls, "no transaction opened");
            assert_eq!(clock_revision(&registry), revision, "and no clock moved");
        });
    }

    #[test]
    fn stations_opening_together_each_find_the_schema_whole() {
        on_each_database(|location| {
            let open_together = || {
                std::thread::scope(|scope| {
                    let opening: Vec<_> = (0..6)
                        .map(|_| scope.spawn(|| SqlRegistry::open(location).map(|_| ())))
                        .collect();
                    for one in opening {
                        one.join().unwrap().unwrap();
                    }
                });
            };
            open_together();
            let station = SqlRegistry::open(location).unwrap();
            lose_a_table_and_an_index(&station);
            open_together();
            assert!(table_answers(&station, "ai6_issue_proposals"));
        });
    }

    fn alter(registry: &SqlRegistry, sql: &str) {
        registry
            .db
            .write(Clock::Registry, |tx, _| tx.execute(sql, &[]))
            .unwrap();
    }

    #[test]
    fn a_registry_from_before_agent_link_codes_gains_the_table() {
        use crate::bounds::Limit;
        use crate::directorates::registry::agent_links::{
            AgentLinkRecord, AgentLinkStore, CodeBind,
        };

        on_each_database(|location| {
            let old = SqlRegistry::open(location).unwrap();
            old.check_in("worker", Default::default()).unwrap();
            old.bind_agent_link(
                &AgentLinkRecord::new("l1", "alice", "laptop", "sha256:aa", 10.0),
                Limit::at(4),
            )
            .unwrap();
            alter(&old, "DROP TABLE ai6_agent_link_codes");

            let upgraded = SqlRegistry::open(location).unwrap();
            assert_eq!(upgraded.agent_links(None).unwrap().len(), 1, "links kept");
            upgraded
                .put_agent_link_code("d1", "alice", 1_000.0, 10.0)
                .unwrap();
            let reopened = SqlRegistry::open(location).unwrap();
            assert!(matches!(
                reopened
                    .bind_agent_link_by_code("d1", "l2", "x", "sha256:bb", 20.0, Limit::at(4))
                    .unwrap(),
                CodeBind::Bound(_)
            ));
        });
    }

    #[test]
    fn a_wrong_agent_link_code_moves_no_clock_and_writes_nothing() {
        use crate::bounds::Limit;
        use crate::directorates::registry::agent_links::{AgentLinkStore, CodeBind};

        fn clocks(registry: &SqlRegistry) -> Vec<i64> {
            registry
                .db
                .read(|tx| tx.query("SELECT revision FROM ai6_clock ORDER BY name", &[]))
                .unwrap()
                .iter()
                .map(|row| row.int(0).unwrap())
                .collect()
        }

        on_each_database(|location| {
            let registry = SqlRegistry::open(location).unwrap();
            registry
                .put_agent_link_code("held", "alice", 1_000.0, 10.0)
                .unwrap();
            let before = clocks(&registry);
            for guess in 0..20 {
                assert_eq!(
                    registry
                        .bind_agent_link_by_code(
                            &format!("guess{guess}"),
                            "l1",
                            "x",
                            "sha256:aa",
                            20.0,
                            Limit::at(4),
                        )
                        .unwrap(),
                    CodeBind::UnknownCode
                );
            }
            assert_eq!(clocks(&registry), before, "a wrong code is not a write");
            assert_eq!(
                registry.agent_link_code_person("held", 20.0).unwrap(),
                Some("alice".to_owned())
            );
        });
    }

    #[test]
    fn an_unreadable_agent_link_row_still_counts_as_standing_for_its_key_and_person() {
        use crate::bounds::Limit;
        use crate::directorates::registry::agent_links::{
            AgentLinkBind, AgentLinkRecord, AgentLinkStore,
        };

        on_each_database(|location| {
            let registry = SqlRegistry::open(location).unwrap();
            alter(
                &registry,
                "INSERT INTO ai6_agent_links (link_id, person, peer, record, revision) \
                 VALUES ('broken', 'alice', 'sha256:aa', 'not json', 1)",
            );
            let bind = |id: &str, person: &str, peer: &str, per_person: u64| {
                registry
                    .bind_agent_link(
                        &AgentLinkRecord::new(id, person, "laptop", peer, 10.0),
                        Limit::at(per_person),
                    )
                    .unwrap()
            };
            assert_eq!(
                bind("l1", "bob", "sha256:aa", 4),
                AgentLinkBind::PeerTaken,
                "its key is taken"
            );
            assert_eq!(
                bind("l2", "alice", "sha256:bb", 1),
                AgentLinkBind::PersonFull,
                "and it counts against its person"
            );
            assert_eq!(bind("l3", "bob", "sha256:cc", 1), AgentLinkBind::Bound);
        });
    }

    #[test]
    fn a_registry_from_before_agent_links_gains_the_table() {
        use crate::bounds::Limit;
        use crate::directorates::registry::agent_links::{
            AgentLinkBind, AgentLinkRecord, AgentLinkStore,
        };

        on_each_database(|location| {
            let old = SqlRegistry::open(location).unwrap();
            old.check_in("worker", Default::default()).unwrap();
            alter(&old, "DROP TABLE ai6_agent_links");

            let upgraded = SqlRegistry::open(location).unwrap();
            assert_eq!(upgraded.stations(Duration::from_secs(60)).unwrap().len(), 1);
            assert!(upgraded.agent_links(None).unwrap().is_empty());
            let link = AgentLinkRecord::new("l1", "alice", "laptop", "sha256:aa", 10.0);
            assert_eq!(
                upgraded.bind_agent_link(&link, Limit::at(4)).unwrap(),
                AgentLinkBind::Bound
            );
            let reopened = SqlRegistry::open(location).unwrap();
            assert_eq!(reopened.agent_link("l1").unwrap(), Some(link));
        });
    }

    #[test]
    fn a_registry_from_before_trials_gains_the_suite_table() {
        use crate::directorates::registry::trials::{TrialStore, example_suite};

        on_each_database(|location| {
            let old = SqlRegistry::open(location).unwrap();
            old.check_in("worker", Default::default()).unwrap();
            alter(&old, "DROP TABLE ai6_trial_suites");

            let upgraded = SqlRegistry::open(location).unwrap();
            assert_eq!(upgraded.stations(Duration::from_secs(60)).unwrap().len(), 1);
            let suite = example_suite();
            upgraded.put_trial_suite("G", &suite).unwrap();
            let reopened = SqlRegistry::open(location).unwrap();
            assert_eq!(reopened.trial_suite("G", &suite.id).unwrap(), Some(suite));
        });
    }

    #[test]
    fn a_registry_from_before_the_cache_record_gains_its_table() {
        on_each_database(|location| {
            let old = SqlRegistry::open(location).unwrap();
            old.check_in("worker", Default::default()).unwrap();
            alter(&old, "DROP TABLE ai6_config_cache");
            assert!(!table_answers(&old, "ai6_config_cache"));

            let upgraded = SqlRegistry::open(location).unwrap();
            assert_eq!(upgraded.stations(Duration::from_secs(60)).unwrap().len(), 1);
            assert!(table_answers(&upgraded, "ai6_config_cache"));
        });
    }

    #[test]
    fn a_registry_from_before_the_policies_record_gains_its_table() {
        on_each_database(|location| {
            let old = SqlRegistry::open(location).unwrap();
            old.check_in("worker", Default::default()).unwrap();
            alter(&old, "DROP TABLE ai6_config_policies");
            assert!(!table_answers(&old, "ai6_config_policies"));

            let upgraded = SqlRegistry::open(location).unwrap();
            assert_eq!(upgraded.stations(Duration::from_secs(60)).unwrap().len(), 1);
            assert!(table_answers(&upgraded, "ai6_config_policies"));
        });
    }

    #[test]
    fn a_registry_from_before_oo_preferences_gains_the_table() {
        use crate::directorates::registry::oo_preferences::{OoPreferenceStore, OoPreferences};

        on_each_database(|location| {
            let old = SqlRegistry::open(location).unwrap();
            old.check_in("worker", Default::default()).unwrap();
            alter(&old, "DROP TABLE ai6_oo_preferences");

            let upgraded = SqlRegistry::open(location).unwrap();
            assert_eq!(upgraded.stations(Duration::from_secs(60)).unwrap().len(), 1);
            assert!(upgraded.oo_preferences("viewer").unwrap().is_none());
            let preferences = OoPreferences::from_json(serde_json::json!({})).unwrap();
            upgraded.put_oo_preferences("viewer", &preferences).unwrap();
            let reopened = SqlRegistry::open(location).unwrap();
            assert_eq!(
                reopened.oo_preferences("viewer").unwrap(),
                Some(preferences)
            );
        });
    }

    /// A table's columns as the catalog has them: name, type, whether it is NOT NULL and its
    /// default's text, in the order the table has them.
    fn column_facts(
        registry: &SqlRegistry,
        table: &str,
    ) -> Vec<(String, String, bool, Option<String>)> {
        let sql = match registry.db.dialect() {
            #[cfg(feature = "sqlite")]
            db::Dialect::Sqlite => format!(
                "SELECT name, type, \"notnull\", dflt_value FROM pragma_table_xinfo('{table}') \
                 WHERE hidden <> 1"
            ),
            #[cfg(feature = "postgres")]
            db::Dialect::Postgres => format!(
                "SELECT column_name::text, data_type::text, \
                 (CASE WHEN is_nullable = 'NO' THEN 1 ELSE 0 END)::bigint, column_default::text \
                 FROM information_schema.columns \
                 WHERE table_schema = current_schema() AND table_name = '{table}' \
                 ORDER BY ordinal_position"
            ),
        };
        registry
            .db
            .read(|tx| {
                tx.query(&sql, &[])?
                    .into_iter()
                    .map(|row| {
                        Ok((
                            row.text(0)?,
                            row.text(1)?,
                            row.int(2)? != 0,
                            row.opt_text(3)?,
                        ))
                    })
                    .collect::<io::Result<Vec<_>>>()
            })
            .unwrap()
    }

    /// Each column and table a schema step used to add to a database that lacked it, as a
    /// database this build makes holds it: what a database that ran the step has, and what
    /// `\d TABLE` shows of it on PostgreSQL.
    #[test]
    fn a_fresh_database_holds_what_the_folded_steps_added() {
        // (table, column, SQLite type, PostgreSQL type, NOT NULL, has a default)
        const COLUMNS: &[(&str, &str, &str, &str, bool, bool)] = &[
            ("ai6_oo_preferences", "person", "TEXT", "text", true, false),
            ("ai6_oo_preferences", "record", "TEXT", "text", true, false),
            (
                "ai6_oo_preferences",
                "revision",
                "INTEGER",
                "bigint",
                true,
                false,
            ),
            ("ai6_agent_links", "link_id", "TEXT", "text", true, false),
            ("ai6_agent_links", "person", "TEXT", "text", true, false),
            ("ai6_agent_links", "peer", "TEXT", "text", true, false),
            ("ai6_agent_links", "record", "TEXT", "text", true, false),
            (
                "ai6_agent_links",
                "revision",
                "INTEGER",
                "bigint",
                true,
                false,
            ),
            (
                "ai6_agent_link_codes",
                "digest",
                "TEXT",
                "text",
                true,
                false,
            ),
            (
                "ai6_agent_link_codes",
                "person",
                "TEXT",
                "text",
                true,
                false,
            ),
            (
                "ai6_agent_link_codes",
                "expires",
                "REAL",
                "double precision",
                true,
                false,
            ),
            (
                "ai6_agent_link_codes",
                "revision",
                "INTEGER",
                "bigint",
                true,
                false,
            ),
            ("ai6_trial_suites", "operation", "TEXT", "text", true, false),
            ("ai6_trial_suites", "id", "TEXT", "text", true, false),
            ("ai6_trial_suites", "record", "TEXT", "text", true, false),
        ];
        // Tables a step made whole: how many columns each has.
        const WHOLE: &[(&str, usize)] = &[
            ("ai6_oo_preferences", 3),
            ("ai6_agent_links", 5),
            ("ai6_agent_link_codes", 4),
            ("ai6_trial_suites", 3),
        ];
        on_each_database(|location| {
            let registry = SqlRegistry::open(location).unwrap();
            let postgres = location.starts_with("postgres");
            for &(table, column, sqlite, pg, not_null, has_default) in COLUMNS {
                let facts = column_facts(&registry, table);
                let found = facts.iter().find(|fact| fact.0 == column);
                let found = found.unwrap_or_else(|| panic!("{table} lacks {column}: {facts:?}"));
                let wanted = if postgres { pg } else { sqlite };
                assert!(
                    found.1.eq_ignore_ascii_case(wanted),
                    "{table}.{column} is {}, not {wanted}",
                    found.1
                );
                assert_eq!(found.2, not_null, "{table}.{column} NOT NULL");
                assert_eq!(found.3.is_some(), has_default, "{table}.{column} default");
            }
            for &(table, count) in WHOLE {
                assert_eq!(column_facts(&registry, table).len(), count, "{table}");
            }
            let objects = registry.db.read(|tx| registry.db.objects(tx)).unwrap();
            for index in [
                "ai6_agent_links_person",
                "ai6_agent_links_peer",
                "ai6_controls_station",
            ] {
                assert!(objects.contains(index), "{index}: {objects:?}");
            }
        });
    }

    /// A table that lacks a column its schema file makes it with is refused by name; nothing adds it.
    #[test]
    fn a_table_without_a_folded_column_is_refused_by_name_and_left_as_it_is() {
        on_each_database(|location| {
            let old = SqlRegistry::open(location).unwrap();
            alter(
                &old,
                "ALTER TABLE ai6_station_settings DROP COLUMN max_cpu_percent",
            );
            alter(&old, "ALTER TABLE ai6_oo_preferences DROP COLUMN record");
            let refused = SqlRegistry::open(location).unwrap_err();
            assert_eq!(refused.kind(), io::ErrorKind::InvalidData, "{refused}");
            let said = refused.to_string();
            for lacking in [
                "table ai6_station_settings lacks column max_cpu_percent",
                "table ai6_oo_preferences lacks column record",
            ] {
                assert!(said.contains(lacking), "{said}");
            }
            assert!(said.contains("nothing in this build adds it"), "{said}");
            assert!(
                column_facts(&old, "ai6_station_settings")
                    .iter()
                    .all(|fact| fact.0 != "max_cpu_percent"),
                "nothing was added"
            );
        });
    }

    /// A database made before the Session-to-Run rename counts a brief's claims as `attempts`. Nothing
    /// moves it: the start is refused by the column, and the rows stay where they are.
    #[test]
    fn a_table_in_the_old_run_shape_is_refused_by_name_and_its_rows_stay() {
        on_each_database(|location| {
            moves_tests::make_earlier(location);
            let old = moves_tests::raw(location);
            for sql in [
                "INSERT INTO ai6_briefs (key, state, brief, revision) VALUES ('b', 'new', '{}', 1)",
                "ALTER TABLE ai6_briefs DROP COLUMN claims",
                "ALTER TABLE ai6_briefs ADD COLUMN attempts BIGINT NOT NULL DEFAULT 0",
                "UPDATE ai6_briefs SET attempts = 4",
            ] {
                moves_tests::insert(&old, sql, &[]);
            }
            let refused = SqlRegistry::open(location).unwrap_err();
            assert!(refused.to_string().contains("claims"), "{refused}");
            assert_eq!(
                moves_tests::int(&old, "SELECT attempts FROM ai6_briefs WHERE key = 'b'"),
                4
            );
        });
    }

    /// A new database holds no table of steps, and an old one keeps the table it has.
    #[test]
    fn the_table_of_recorded_steps_is_not_made_and_not_dropped() {
        on_each_database(|location| {
            let fresh = SqlRegistry::open(location).unwrap();
            assert!(!table_answers(&fresh, "ai6_schema_steps"));
            alter(
                &fresh,
                "CREATE TABLE ai6_schema_steps (name TEXT PRIMARY KEY, applied_micros BIGINT NOT NULL)",
            );
            let again = SqlRegistry::open(location).unwrap();
            assert!(table_answers(&again, "ai6_schema_steps"));
        });
    }

    #[test]
    fn a_column_dropped_by_hand_is_refused_by_name_and_an_extra_one_is_not() {
        on_each_database(|location| {
            let station = SqlRegistry::open(location).unwrap();
            alter(
                &station,
                "ALTER TABLE ai6_stations ADD COLUMN added_later TEXT",
            );
            let again = SqlRegistry::open(location).expect("an extra column opens");
            again.check_in("station-a", Default::default()).unwrap();

            alter(
                &station,
                "ALTER TABLE ai6_oo_preferences DROP COLUMN record",
            );
            let refused = SqlRegistry::open(location).unwrap_err();
            assert_eq!(refused.kind(), io::ErrorKind::InvalidData, "{refused}");
            assert!(
                refused
                    .to_string()
                    .contains("table ai6_oo_preferences lacks column record"),
                "{refused}"
            );
        });
    }

    /// The server role a deployment runs under when someone else owns the schema: it may read
    /// and write every table and create nothing. Dropped with the value.
    #[cfg(feature = "postgres")]
    struct UnprivilegedRole<'a> {
        store: &'a suite::PostgresStore,
        name: String,
    }

    #[cfg(feature = "postgres")]
    impl<'a> UnprivilegedRole<'a> {
        /// `None` when the server's user may not make roles.
        fn new(store: &'a suite::PostgresStore) -> Option<Self> {
            let name = format!("ai6_role_{}", uuid::Uuid::new_v4().simple());
            match store.admin(&format!("CREATE ROLE {name} LOGIN PASSWORD 'unprivileged'")) {
                Ok(()) => Some(Self { store, name }),
                Err(error) => {
                    eprintln!("skipped: the server's user cannot create a role: {error}");
                    None
                }
            }
        }

        fn grant(&self) {
            let (schema, name) = (self.store.schema(), &self.name);
            self.store
                .admin(&format!(
                    "GRANT USAGE ON SCHEMA {schema} TO {name}; \
                     GRANT SELECT, INSERT, UPDATE, DELETE ON ALL TABLES IN SCHEMA {schema} TO {name}"
                ))
                .unwrap();
        }

        fn location(&self) -> String {
            self.store.location_as(&self.name, "unprivileged")
        }
    }

    #[cfg(feature = "postgres")]
    impl Drop for UnprivilegedRole<'_> {
        fn drop(&mut self) {
            let name = &self.name;
            let _ = self
                .store
                .admin(&format!("DROP OWNED BY {name} CASCADE; DROP ROLE {name}"));
        }
    }

    #[cfg(feature = "postgres")]
    #[test]
    fn a_role_that_cannot_create_starts_on_a_whole_database_and_is_told_what_is_missing() {
        let Some(store) = suite::PostgresStore::new() else {
            eprintln!("skipped a PostgreSQL test: {}", suite::POSTGRES_URL_ENV);
            return;
        };
        let owner = SqlRegistry::open(&store.location()).unwrap();
        let Some(role) = UnprivilegedRole::new(&store) else {
            return;
        };
        role.grant();

        let station = SqlRegistry::open(&role.location())
            .expect("nothing is missing, so no DDL right is needed");
        station.check_in("station-a", Default::default()).unwrap();
        crate::directorates::m::config::SqlProvider::open(&role.location())
            .expect("the roster on the same database too");

        lose_a_table_and_an_index(&owner);
        let refused = SqlRegistry::open(&role.location()).unwrap_err();
        assert_eq!(refused.kind(), io::ErrorKind::PermissionDenied, "{refused}");
        let said = refused.to_string();
        assert!(said.contains(&role.name), "names the role: {said}");
        assert!(
            said.contains("ai6_issue_proposals"),
            "names the table: {said}"
        );
        assert!(
            said.contains("ai6_controls_station"),
            "names the index: {said}"
        );
        assert!(said.contains(store.schema()), "names the schema: {said}");

        // The owner makes them; the role then only needs its grants on what is new.
        let again = SqlRegistry::open(&store.location()).unwrap();
        assert!(table_answers(&again, "ai6_issue_proposals"));
        role.grant();
        SqlRegistry::open(&role.location()).unwrap();

        SqlRegistry::open(&role.location()).unwrap();
    }

    /// The statements coqui-db makes of its own beside the schema files: a database made by an
    /// earlier build holds these tables, and `IF NOT EXISTS` never changes one.
    #[test]
    fn the_tables_the_library_writes_are_the_ones_earlier_builds_made() {
        for (dialect, seconds, version) in [
            (coqui_db::Dialect::Sqlite, "REAL", "INTEGER"),
            (coqui_db::Dialect::Postgres, "double precision", "BIGINT"),
        ] {
            let schema = db::schema_of(dialect).unwrap();
            let statements = schema.statements(dialect);
            assert_eq!(
                statements[0],
                format!("CREATE TABLE IF NOT EXISTS ai6_schema (version {version} NOT NULL)")
            );
            let leases = statements
                .iter()
                .find(|statement| statement.contains(" ai6_leases "))
                .unwrap();
            assert_eq!(
                *leases,
                format!(
                    "CREATE TABLE IF NOT EXISTS ai6_leases (name TEXT PRIMARY KEY, \
                     holder TEXT NOT NULL, expires {seconds} NOT NULL, term BIGINT NOT NULL)"
                )
            );
        }
    }

    #[test]
    fn the_two_schemas_name_the_same_tables_and_indexes() {
        let named = |dialect: coqui_db::Dialect| -> Vec<String> {
            let schema = db::schema_of(dialect).unwrap();
            let names: Vec<String> = schema
                .statements(dialect)
                .iter()
                .map(|statement| {
                    // `CREATE [VIRTUAL|UNIQUE] TABLE|INDEX IF NOT EXISTS NAME ...`
                    let (_, rest) = statement.split_once(" IF NOT EXISTS ").unwrap();
                    rest.split_whitespace().next().unwrap().to_owned()
                })
                .collect();
            assert_eq!(names[0], "ai6_schema", "the version table comes first");
            assert!(
                schema
                    .statements(dialect)
                    .iter()
                    .all(|statement| statement.starts_with("CREATE ")),
                "the clock's rows are the seed, not the schema file's"
            );
            names
        };
        let postgres = named(coqui_db::Dialect::Postgres);
        let sqlite = named(coqui_db::Dialect::Sqlite);
        assert_eq!(
            postgres.iter().collect::<std::collections::BTreeSet<_>>(),
            sqlite.iter().collect::<std::collections::BTreeSet<_>>()
        );
        assert!(
            postgres.contains(&"ai6_controls_station".to_owned()),
            "{postgres:?}"
        );
    }

    #[test]
    fn frames_append_if_that_the_watch_does_not_admit_opens_no_write_transaction() {
        use crate::directorates::registry::factors::{FactorChange, FactorStore};
        use crate::directorates::registry::gateway_relay::GatewayRelayStore;
        on_each_database(|location| {
            let registry = SqlRegistry::open(location).unwrap();
            let built = std::cell::Cell::new(0);
            let append = |key: &str, admitted: bool| {
                registry
                    .frames_append_if(
                        "attach:c1",
                        ("watch", key),
                        10,
                        1024,
                        &mut |_, _| Ok(admitted),
                        &mut |_, seq, _| {
                            built.set(built.get() + 1);
                            Ok(Some(vec![(seq, b"x".to_vec())]))
                        },
                    )
                    .unwrap()
            };
            assert!(!append("missing", true), "no watch");
            registry
                .factor_update("watch", "present", &mut |_| {
                    Ok(FactorChange::Put("v".to_owned()))
                })
                .unwrap();
            let revision_after_put = clock_revision(&registry);
            let (after_put, _) = registry.tally();
            assert!(
                !append("present", false),
                "a watch that is lapsed or not the one"
            );
            assert_eq!(built.get(), 0, "nothing was built for it");
            let (after, _) = registry.tally();
            assert_eq!(after, after_put, "no write transaction opened");
            assert_eq!(
                clock_revision(&registry),
                revision_after_put,
                "and no clock moved"
            );
            assert!(append("present", true));
            assert_eq!(built.get(), 1);
        });
    }

    #[test]
    fn a_database_from_before_the_lease_table_moves_its_headquarters_lease_and_term() {
        use crate::directorates::registry::store::StationStore;
        on_each_database(|location| {
            let station = SqlRegistry::open(location).unwrap();
            station.check_in("station-a", Default::default()).unwrap();
            // Make it a version 1 database: the old table holds the lease, term 7, held far
            // into the future by station-a, and there is no lease table. The old table's name
            // is spelled out here only; the step that drops it is its one other home.
            let old = ["ai6", "headquarters"].join("_");
            station
                .db
                .write(Clock::Registry, |tx, _| {
                    for statement in [
                        "DROP TABLE ai6_leases".to_owned(),
                        format!(
                            "CREATE TABLE {old} (id BIGINT PRIMARY KEY CHECK (id = 1), \
                             station TEXT NOT NULL, expires DOUBLE PRECISION NOT NULL, \
                             term BIGINT NOT NULL, revision BIGINT NOT NULL)"
                        ),
                        format!(
                            "INSERT INTO {old} (id, station, expires, term, revision) \
                             VALUES (1, 'station-a', 4102444800.0, 7, 3)"
                        ),
                        "UPDATE ai6_schema SET version = 1".to_owned(),
                    ] {
                        tx.execute(&statement, &[])?;
                    }
                    Ok::<_, io::Error>(())
                })
                .unwrap();
            assert!(table_answers(&station, &old));

            let upgraded = SqlRegistry::open(location).unwrap();
            assert!(!table_answers(&upgraded, &old), "the old table is gone");
            let lease = upgraded.headquarters().unwrap().unwrap();
            assert_eq!((lease.station(), lease.term()), ("station-a", 7));
            assert!(
                !upgraded
                    .elect("station-b", Duration::from_secs(60))
                    .unwrap()
            );
            assert!(
                upgraded
                    .elect("station-a", Duration::from_secs(60))
                    .unwrap()
            );
            assert_eq!(upgraded.headquarters().unwrap().unwrap().term(), 7);
            let version = upgraded
                .db
                .read(|tx| {
                    tx.query_opt("SELECT max(version) FROM ai6_schema", &[])?
                        .map(|row| row.int(0))
                        .transpose()
                })
                .unwrap();
            assert_eq!(version, Some(db::SCHEMA_VERSION));
            // A second open runs no step again.
            SqlRegistry::open(location).unwrap();
        });
    }

    #[test]
    fn the_registry_and_the_roster_of_a_station_open_their_location_once() {
        on_each_database(|location| {
            let databases = SqlDatabases::new();
            let options = SqlOptions::default()
                .into_builder()
                .databases(&databases)
                .build();
            let registry = options.open_sql_registry(location).unwrap();
            let roster = options.open_sql_config(location).unwrap();
            assert_eq!(db::opens::of(location), 1, "one open for the Station");
            assert_eq!(databases.opened(), 1);
            // One handle: what the Registry wrote is on the roster's connection pool too.
            assert!(Arc::ptr_eq(&registry.db, &roster.database()));
            // A second Station is its own.
            SqlOptions::default().open_sql_registry(location).unwrap();
            assert_eq!(db::opens::of(location), 2);
        });
    }

    #[test]
    fn the_pool_and_the_timeouts_are_settings_of_the_registry_section() {
        use crate::bootstrap::RegistrySettings;
        let settings = SqlOptions::default().settings();
        assert_eq!(settings.pool_size, DEFAULT_POOL_SIZE);
        assert_eq!(settings.checkout_timeout, None, "waits for a connection");
        use guatiao::FromValue as _;
        let set = RegistrySettings::from_value(
            &crate::bootstrap::format::parse(
                std::path::Path::new("a.toml"),
                "headquarters_lease = 40\npool_size = 5\nstatement_timeout = 3\n\
                 lock_timeout = 4\nidle_in_transaction_timeout = 6\ncheckout_timeout = 8\n",
            )
            .unwrap(),
        )
        .unwrap();
        let settings = SqlOptions::builder(set.headquarters_lease())
            .registry(&set)
            .build()
            .settings();
        assert_eq!(settings.pool_size, 5);
        assert_eq!(settings.statement_timeout, Duration::from_secs(3));
        assert_eq!(settings.lock_timeout, Duration::from_secs(4));
        assert_eq!(settings.idle_in_transaction_timeout, Duration::from_secs(6));
        assert_eq!(settings.checkout_timeout, Some(Duration::from_secs(8)));
        // Unset, the timeouts are a quarter of the lease, as they were.
        let unset = SqlOptions::builder(Duration::from_secs(40))
            .registry(&RegistrySettings::default())
            .build()
            .settings();
        assert_eq!(unset.statement_timeout, Duration::from_secs(15));
        assert_eq!(unset.pool_size, DEFAULT_POOL_SIZE);
    }

    use db::Value;
}
