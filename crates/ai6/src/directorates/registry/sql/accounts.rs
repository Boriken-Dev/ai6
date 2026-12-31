//! Pool accounts in a table of records, and the Runs on each as `coqui_acp_seats`' seats.
//!
//! A seat is a claim: its run is the Mission (or whatever else holds an account under a name of
//! its own), its account `POOL/ACCOUNT`, its holder the Station, whose restarts it outlives, and
//! its project the Mission's Operation. A write here decides on accounts and seats alone, so it
//! holds their tables and takes no clock row; limits, resets and seats are judged at the
//! database's clock, read once the tables are held.
//!
//! Times are kept to the nanosecond: a limit is a permission, and a login's renewal lease is
//! compared with the one a Station was given.

use std::collections::{BTreeMap, BTreeSet};
use std::io;
use std::sync::LazyLock;
use std::time::Duration;

use coqui_acp_seats::{Error as SeatError, Held, Holder, Lifetime, Seat, Seats, TakeError};
use coqui_db::records::{AnyTable, Filter, Order, RecordTx, Table};
use guatiao::Timestamp;
use serde::{Deserialize, Serialize};

use super::db::{Row, Tx};
use super::moves::{Family, forget_gone};
use super::rows::{bounded, end, exact, seconds, unread};
use super::runs::{self, listed};
use super::{SqlRegistry, account_logins, login_reach, to_json};
use crate::directorates::q::login_standing::sealed_name;
use crate::directorates::registry::account_logins::{
    NamedLogin, beside, name, over_login_of, share,
};
use crate::directorates::registry::accounts::{
    AccountBook, AccountClaim, AccountClaimRequest, AccountProfile, AccountRef, AccountState,
    AccountStore, AccountUse, LoginRequest, LoginState, QuotaWindow, RenewalLease, UsageRequest,
    add_tokens, limited_until, report_in, validate_ref,
};
use crate::directorates::registry::limits::AccountLimits;
use crate::directorates::registry::renames::{HeldLogin, RenameError, RenameStore, Renaming};
use crate::directorates::registry::sealed::{parse_sealed, sealed_bytes};
use crate::directorates::registry::store::invalid_data;

/// The seats of this database.
pub(super) static SEATS: LazyLock<Seats> = LazyLock::new(Seats::new);

/// An [`AccountState`] as the database keeps it: without its claims, which are seats.
#[derive(Debug, Clone, PartialEq, guatiao::ToValue, guatiao::FromValue, guatiao::Schema)]
pub(super) struct AccountRow {
    pool: String,
    account: String,
    #[map(with = listed)]
    profiles: Vec<StationProfile>,
    #[map(with = listed)]
    windows: Vec<QuotaWindow>,
    limited_until: Option<Timestamp>,
    sign_in_needed: Option<String>,
    last_used: Option<Timestamp>,
    daily_tokens: Vec<DayRow>,
    login: Option<LoginRow>,
    usage_request: Option<UsageRequestRow>,
}

/// What one Station's configuration says of the account.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
struct StationProfile {
    station: String,
    profile: AccountProfile,
}

/// The tokens of a UTC day.
#[derive(Debug, Clone, PartialEq, guatiao::ToValue, guatiao::FromValue, guatiao::Schema)]
struct DayRow {
    day: String,
    tokens: u64,
}

/// A [`LoginState`].
#[derive(Debug, Clone, PartialEq, guatiao::ToValue, guatiao::FromValue, guatiao::Schema)]
struct LoginRow {
    stations: Vec<String>,
    revision: u64,
    expires_at: Option<Timestamp>,
    renewed_at: Option<Timestamp>,
    checked_at: Option<Timestamp>,
    lease: Option<LeaseRow>,
    failures: u32,
    next_try: Option<Timestamp>,
    warned_at: Option<Timestamp>,
    needs_person: Option<String>,
    last_result: Option<String>,
    last_attempt_at: Option<Timestamp>,
    #[map(with = listed)]
    requests: Vec<LoginRequest>,
}

/// A [`RenewalLease`].
#[derive(Debug, Clone, PartialEq, guatiao::ToValue, guatiao::FromValue, guatiao::Schema)]
struct LeaseRow {
    station: String,
    until: Timestamp,
}

/// A [`UsageRequest`].
#[derive(Debug, Clone, PartialEq, guatiao::ToValue, guatiao::FromValue, guatiao::Schema)]
struct UsageRequestRow {
    by: String,
    at: Timestamp,
    done_at: Option<Timestamp>,
    result: Option<String>,
    truncated: u64,
}

pub(super) static TABLE: LazyLock<Table<AccountRow>> = LazyLock::new(|| {
    Table::new::<AccountRow>(FAMILY.records)
        .key(&["pool", "account"])
        .flatten("login")
        .flatten("login_lease")
        .flatten("usage_request")
});

pub(super) const FAMILY: Family = Family {
    old: "ai6_accounts",
    kept: "ai6_kept_accounts",
    key: &["pool", "account"],
    columns: &["record"],
    records: "ai6_rec_accounts",
    table: || &*TABLE,
    beside: &[
        ("seat_accounts", || SEATS.tables()[0]),
        ("seats", || SEATS.tables()[1]),
    ],
    check: |row| old_row(row).map(|_| ()),
    take_in: |tx, row| {
        let (row, claims) = old_row(row)?;
        tx.records()?.insert(&TABLE, &row)?;
        Ok(1 + seat_claims(tx, &AccountRef::new(row.pool, row.account), claims)?)
    },
    give_back,
};

fn old_state(text: &str) -> io::Result<AccountState> {
    serde_json::from_str(text).map_err(|error| unread("a pool account", &error))
}

/// The record of an old row and the claims it held.
fn old_row(row: &Row) -> io::Result<(AccountRow, Vec<AccountClaim>)> {
    let mut state = old_state(&row.text(2)?)?;
    if state.account.pool != row.text(0)? || state.account.account != row.text(1)? {
        return Err(invalid_data("the account is another than its row's"));
    }
    let claims = std::mem::take(&mut state.active);
    for claim in &claims {
        end(claim.expires)?;
        if claim.mission.trim().is_empty() || claim.station.trim().is_empty() {
            return Err(invalid_data("a claim names no Mission or no Station"));
        }
    }
    Ok((AccountRow::of(&state)?, claims))
}

/// Seats the claims of `account` that are live, each for what is left of its time, and answers
/// how many. A Mission two Stations claimed for keeps the claim that lapses last.
fn seat_claims(
    tx: &mut Tx<'_>,
    account: &AccountRef,
    claims: Vec<AccountClaim>,
) -> io::Result<u64> {
    if claims.is_empty() {
        return Ok(0);
    }
    let now = tx.now()?;
    let mut kept: BTreeMap<String, f64> = SEATS
        .live(tx.records()?)
        .map_err(refused)?
        .into_iter()
        .map(|seat| (seat.run, seconds(seat.expires)))
        .collect();
    let account = account.to_string();
    tx.held_again(|records| {
        let mut held = SEATS.hold(records, &[]).map_err(refused)?;
        let mut seated = 0;
        for claim in claims {
            let later = kept
                .get(&claim.mission)
                .is_none_or(|expires| *expires < claim.expires);
            if claim.expires < now || !later {
                continue;
            }
            let left = Duration::try_from_secs_f64(claim.expires - now).unwrap_or(Duration::ZERO);
            held.keep(
                &claim.mission,
                &holder(&claim.station),
                claim.operation.as_deref(),
                &account,
                lifetime(left)?,
            )
            .map_err(refused)?;
            seated += u64::from(kept.insert(claim.mission, claim.expires).is_none());
        }
        Ok(seated)
    })
}

/// Writes the accounts with their live seats as claims over what the move kept.
fn give_back(tx: &mut Tx<'_>, revision: i64) -> io::Result<()> {
    forget_gone(tx, &FAMILY)?;
    for state in states_in(tx.records()?)? {
        let key = [
            state.account.pool.as_str().into(),
            state.account.account.as_str().into(),
        ];
        let kept = tx
            .query_opt(
                "SELECT record FROM ai6_kept_accounts WHERE pool = $1 AND account = $2",
                &key,
            )?
            .map(|row| row.text(0))
            .transpose()?;
        if kept.and_then(|text| old_state(&text).ok()).as_ref() == Some(&state) {
            continue;
        }
        let [pool, account] = key;
        tx.execute(
            "INSERT INTO ai6_kept_accounts (pool, account, record, revision) \
             VALUES ($1, $2, $3, $4) ON CONFLICT (pool, account) \
             DO UPDATE SET record = excluded.record, revision = excluded.revision",
            &[pool, account, to_json(&state)?.into(), revision.into()],
        )?;
    }
    Ok(())
}

/// Empties the tables of the accounts and of their seats, in a move back that holds them.
pub(super) fn empty(tx: &mut Tx<'_>) -> io::Result<()> {
    let records = tx.records()?;
    let accounts: Vec<String> = rows_in(records, &Filter::all())?
        .iter()
        .map(|row| row.reference().to_string())
        .collect();
    records.delete_all(&TABLE)?;
    let live = SEATS.live(records).map_err(refused)?;
    tx.held_again(|records| {
        let mut held = SEATS.hold(records, &[]).map_err(refused)?;
        for seat in &live {
            held.release(&seat.holder, &[&seat.run]).map_err(refused)?;
        }
        for account in &accounts {
            held.forget(account).map_err(refused)?;
        }
        Ok(())
    })
}

fn times(at: Option<f64>) -> io::Result<Option<Timestamp>> {
    at.map(exact).transpose()
}

fn ends(at: Option<f64>) -> io::Result<Option<Timestamp>> {
    at.map(end).transpose()
}

impl LoginRow {
    fn of(login: &LoginState) -> io::Result<Self> {
        Ok(Self {
            stations: login.stations.clone(),
            revision: login.revision,
            expires_at: ends(login.expires_at)?,
            renewed_at: times(login.renewed_at)?,
            checked_at: times(login.checked_at)?,
            lease: match &login.lease {
                Some(lease) => Some(LeaseRow {
                    station: lease.station.clone(),
                    until: end(lease.until)?,
                }),
                None => None,
            },
            failures: login.failures,
            next_try: ends(login.next_try)?,
            warned_at: times(login.warned_at)?,
            needs_person: login.needs_person.clone(),
            last_result: login.last_result.clone(),
            last_attempt_at: times(login.last_attempt_at)?,
            requests: login.requests.clone(),
        })
    }
}

impl From<LoginRow> for LoginState {
    fn from(row: LoginRow) -> Self {
        Self {
            stations: row.stations,
            revision: row.revision,
            expires_at: row.expires_at.map(seconds),
            renewed_at: row.renewed_at.map(seconds),
            checked_at: row.checked_at.map(seconds),
            lease: row.lease.map(|lease| RenewalLease {
                station: lease.station,
                until: seconds(lease.until),
            }),
            failures: row.failures,
            next_try: row.next_try.map(seconds),
            warned_at: row.warned_at.map(seconds),
            needs_person: row.needs_person,
            last_result: row.last_result,
            last_attempt_at: row.last_attempt_at.map(seconds),
            requests: row.requests,
        }
    }
}

impl AccountRow {
    fn of(state: &AccountState) -> io::Result<Self> {
        let request = |ask: &UsageRequest| {
            Ok::<_, io::Error>(UsageRequestRow {
                by: ask.by.clone(),
                at: exact(ask.at)?,
                done_at: times(ask.done_at)?,
                result: ask.result.clone(),
                truncated: ask.truncated,
            })
        };
        Ok(Self {
            pool: state.account.pool.clone(),
            account: state.account.account.clone(),
            profiles: state
                .profiles
                .iter()
                .map(|(station, profile)| StationProfile {
                    station: station.clone(),
                    profile: profile.clone(),
                })
                .collect(),
            windows: state.windows.clone(),
            limited_until: ends(state.limited_until)?,
            sign_in_needed: state.sign_in_needed.clone(),
            last_used: times(state.last_used)?,
            daily_tokens: state
                .daily_tokens
                .iter()
                .map(|(day, tokens)| DayRow {
                    day: day.clone(),
                    tokens: *tokens,
                })
                .collect(),
            login: state.login.as_ref().map(LoginRow::of).transpose()?,
            usage_request: state.usage_request.as_ref().map(request).transpose()?,
        })
    }

    fn reference(&self) -> AccountRef {
        AccountRef::new(&self.pool, &self.account)
    }
}

/// With no claim: they are seats.
impl From<AccountRow> for AccountState {
    fn from(row: AccountRow) -> Self {
        let mut state = Self::new(AccountRef::new(row.pool, row.account));
        state.profiles = row
            .profiles
            .into_iter()
            .map(|declared| (declared.station, declared.profile))
            .collect();
        state.windows = row.windows;
        state.limited_until = row.limited_until.map(seconds);
        state.sign_in_needed = row.sign_in_needed;
        state.last_used = row.last_used.map(seconds);
        state.daily_tokens = row
            .daily_tokens
            .into_iter()
            .map(|kept| (kept.day, kept.tokens))
            .collect();
        state.login = row.login.map(Into::into);
        state.usage_request = row.usage_request.map(|ask| UsageRequest {
            by: ask.by,
            at: seconds(ask.at),
            done_at: ask.done_at.map(seconds),
            result: ask.result,
            truncated: ask.truncated,
        });
        state
    }
}

/// An error of the seats as the Registry's: the database's own kind, or a refusal of what was
/// asked, which names no Run, Station or account.
fn refused(error: SeatError) -> io::Error {
    match error {
        SeatError::Database(error) => error.into(),
        error => invalid_data(error.to_string()),
    }
}

/// `station` as the holder of its Runs' seats. A seat outlives the Station's process, whose next
/// one takes it up again, so nothing asks whether the process named here is alive.
fn holder(station: &str) -> Holder {
    Holder::new(station, station, std::process::id(), 0)
}

/// How long a claim lasts: at least an instant, and within the years the database keeps. How often
/// it is renewed is the Station's check-in.
fn lifetime(ttl: Duration) -> io::Result<Lifetime> {
    const CENTURY: Duration = Duration::from_secs(100 * 365 * 86_400);
    let ttl = ttl.clamp(Duration::from_nanos(1), CENTURY);
    Lifetime::new(ttl, Duration::ZERO).map_err(refused)
}

fn rows_in(records: &mut RecordTx<'_>, which: &Filter) -> io::Result<Vec<AccountRow>> {
    let found = records.find(&TABLE, which, &Order::by_key(), usize::MAX)?;
    Ok(found.into_iter().map(|stored| stored.row).collect())
}

/// The claims on each account, by its name.
type Claims = BTreeMap<String, Vec<AccountClaim>>;

/// Every account with the seats that have not lapsed as its claims.
fn states_in(records: &mut RecordTx<'_>) -> io::Result<Vec<AccountState>> {
    let mut claims = Claims::new();
    for seat in SEATS.live(records).map_err(refused)? {
        let Seat {
            account,
            run,
            holder,
            project,
            since,
            expires,
            ..
        } = seat;
        claims.entry(account).or_default().push(AccountClaim {
            station: holder,
            mission: run,
            since: seconds(since),
            expires: seconds(expires),
            operation: project,
        });
    }
    Ok(with_claims(rows_in(records, &Filter::all())?, claims))
}

fn with_claims(rows: Vec<AccountRow>, mut claims: Claims) -> Vec<AccountState> {
    rows.into_iter()
        .map(|row| {
            let mut state = AccountState::from(row);
            if let Some(on_it) = claims.remove(&state.account.to_string()) {
                state.active = on_it;
            }
            state
        })
        .collect()
}

/// The database's clock, which `now` is the expression of, the claims that have not lapsed by it,
/// in the order [`Seats::live`] answers them, and, where the table is there (`named`), the logins
/// the Stations name: one statement, since a Station far from its database waits for each.
fn live_claims(
    tx: &mut Tx<'_>,
    now: &str,
    named: bool,
) -> io::Result<(f64, Claims, Vec<NamedLogin>)> {
    let logins = if named {
        "UNION ALL SELECT 0.0, NULL, account, station, login, 0, 0, 0, 0, pool \
         FROM ai6_rec_account_logins "
    } else {
        ""
    };
    // The names come last: they alone have a pool.
    let sql = format!(
        "SELECT clock.now, run, account, holder, project, since, since_nsec, expires, \
         expires_nsec, CAST(NULL AS TEXT) AS pool \
         FROM (SELECT {now} AS now) AS clock LEFT JOIN seats \
         ON CAST(expires AS DOUBLE PRECISION) + CAST(expires_nsec AS DOUBLE PRECISION) / 1e9 \
         >= clock.now {logins}ORDER BY 1 DESC, 3, 6, 7, 2"
    );
    let rows = tx.query(&sql, &[])?;
    let now = match rows.first() {
        Some(row) => row.real(0)?,
        None => return Err(invalid_data("the database does not tell its time")),
    };
    let mut claims = Claims::new();
    let mut logins = Vec::new();
    for row in &rows {
        if let Some(pool) = row.opt_text(9)? {
            logins.push(NamedLogin {
                account: AccountRef::new(pool, row.text(2)?),
                station: row.text(3)?,
                login: row.text(4)?,
            });
            continue;
        }
        // The one row of a database with no claim holds the clock alone.
        let Some(mission) = row.opt_text(1)? else {
            continue;
        };
        let at = |column: usize| -> io::Result<f64> {
            let nanos = u32::try_from(row.int(column + 1)?).unwrap_or_default();
            Timestamp::from_unix(row.int(column)?, nanos)
                .map(seconds)
                .map_err(|_| invalid_data("a claim has an invalid time"))
        };
        let claim = AccountClaim {
            station: row.text(3)?,
            mission,
            since: at(5)?,
            expires: at(7)?,
            operation: row.opt_text(4)?,
        };
        claims.entry(row.text(2)?).or_default().push(claim);
    }
    Ok((now, claims, logins))
}

fn put_account(
    records: &mut RecordTx<'_>,
    state: &AccountState,
    limits: &AccountLimits,
) -> io::Result<()> {
    if !bounded(state, limits.record_bytes)? {
        return Err(invalid_data("account record exceeds the size limit"));
    }
    records.put(&TABLE, &AccountRow::of(state)?)?;
    Ok(())
}

/// Holds the accounts' table, and that of the logins they lead to where it is there.
fn hold_accounts(records: &mut RecordTx<'_>, named: bool) -> io::Result<()> {
    let tables: [&dyn AnyTable; 2] = [&*TABLE, &*account_logins::TABLE];
    records.hold(if named { &tables } else { &tables[..1] })?;
    Ok(())
}

/// The record of `account`, or a new one, with no claim and no login in it.
fn kept(records: &mut RecordTx<'_>, account: &AccountRef) -> io::Result<AccountState> {
    let key = [
        account.pool.as_str().into(),
        account.account.as_str().into(),
    ];
    Ok(records
        .get(&TABLE, &key)?
        .map_or_else(|| AccountState::new(account.clone()), |row| row.row.into()))
}

/// Why a claim was not made: the Registry failed, or no account has room. Either rolls the
/// transaction back, so that a seat another Station holds for the Mission stays.
enum Unclaimed {
    Failed(io::Error),
    NoRoom,
}

impl From<io::Error> for Unclaimed {
    fn from(error: io::Error) -> Self {
        Self::Failed(error)
    }
}

impl SqlRegistry {
    /// [`AccountStore::declare_accounts`] in one write: the rows of the pools named are read in one
    /// statement, and only an account whose profile from `station` differs is written. When that
    /// write is refused each is declared by itself, so a stored account that does not read keeps
    /// none of the others out.
    fn declare_in_one_write(
        &self,
        station: &str,
        declared: &[(AccountRef, AccountProfile)],
    ) -> Vec<io::Result<()>> {
        let limits = &self.current_limits().accounts;
        let mut answers: Vec<io::Result<()>> = declared
            .iter()
            .map(|(account, _)| validate_ref(account))
            .collect();
        let wanted: Vec<usize> = (0..declared.len())
            .filter(|index| answers[*index].is_ok())
            .collect();
        if wanted.is_empty() {
            return answers;
        }
        let named = self.db.has(account_logins::TABLE_NAME);
        let written = self.db.write_records(|tx| {
            let records = tx.records()?;
            hold_accounts(records, named)?;
            let pools: BTreeSet<&str> = wanted
                .iter()
                .map(|index| declared[*index].0.pool.as_str())
                .collect();
            let mut states: Vec<AccountState> = rows_in(records, &Filter::in_list("pool", pools))?
                .into_iter()
                .map(Into::into)
                .collect();
            if named {
                let own = account_logins::read(records, &Filter::eq("station", station))?;
                name(&mut states, &own);
            }
            let mut held: BTreeMap<(String, String), AccountState> = states
                .into_iter()
                .map(|state| {
                    let AccountRef { pool, account } = state.account.clone();
                    ((pool, account), state)
                })
                .collect();
            let mut refused = Vec::new();
            for index in &wanted {
                let (account, profile) = &declared[*index];
                let key = (account.pool.clone(), account.account.clone());
                let mut state = held
                    .get(&key)
                    .cloned()
                    .unwrap_or_else(|| AccountState::new(account.clone()));
                if state.profiles.get(station) == Some(profile) {
                    continue;
                }
                let earlier = state.profiles.insert(station.to_owned(), profile.clone());
                if bounded(&state, limits.record_bytes)? {
                    put_account(records, &state, limits)?;
                    if named && earlier.and_then(|profile| profile.login) != profile.login {
                        let login = profile.login.as_deref();
                        account_logins::keep(records, account, station, login)?;
                    }
                    held.insert(key, state);
                } else {
                    refused.push(*index);
                }
            }
            Ok::<_, io::Error>(refused)
        });
        match written {
            Ok(refused) => {
                for index in refused {
                    answers[index] = Err(invalid_data("account record exceeds the size limit"));
                }
            }
            Err(_) => {
                for index in wanted {
                    let (account, profile) = &declared[index];
                    answers[index] = self.declare_account(account, station, profile);
                }
            }
        }
        answers
    }

    /// Changes the record of `account`, which has no claim in it, and answers what `change` does.
    fn update_account<T>(
        &self,
        account: &AccountRef,
        change: impl FnOnce(&mut AccountState) -> T,
    ) -> io::Result<T> {
        validate_ref(account)?;
        let limits = &self.current_limits().accounts;
        self.db.write_records(|tx| {
            let records = tx.records()?;
            records.hold(&[&*TABLE])?;
            let mut state = kept(records, account)?;
            let done = change(&mut state);
            put_account(records, &state, limits)?;
            Ok(done)
        })
    }

    /// Changes what `station` says of `account`, and which login it leads to; none withdraws it.
    fn set_profile(
        &self,
        account: &AccountRef,
        station: &str,
        profile: Option<&AccountProfile>,
    ) -> io::Result<()> {
        validate_ref(account)?;
        let limits = &self.current_limits().accounts;
        let named = self.db.has(account_logins::TABLE_NAME);
        self.db.write_records(|tx| {
            let records = tx.records()?;
            hold_accounts(records, named)?;
            let mut state = kept(records, account)?;
            match profile {
                Some(profile) => state.profiles.insert(station.to_owned(), profile.clone()),
                None => state.profiles.remove(station),
            };
            put_account(records, &state, limits)?;
            if named {
                let login = profile.and_then(|profile| profile.login.as_deref());
                account_logins::keep(records, account, station, login)?;
            }
            Ok(())
        })
    }

    /// Runs `work` with the seats held, and `also`.
    fn write_seats<T, E: From<io::Error>>(
        &self,
        also: &[&dyn AnyTable],
        work: impl FnOnce(&mut Held<'_, '_>) -> Result<T, E>,
    ) -> Result<T, E> {
        self.db.write_records(|tx| {
            let mut held = SEATS.hold(tx.records()?, also).map_err(refused)?;
            work(&mut held)
        })
    }

    /// Takes a seat for `request` on the account it chooses.
    fn claim_seat(
        &self,
        request: &AccountClaimRequest,
        accounts: &[AccountRef],
    ) -> Result<AccountRef, Unclaimed> {
        let limits = &self.current_limits().accounts;
        let lifetime = lifetime(request.ttl())?;
        let holder = holder(request.station());
        let (run, project) = (request.mission(), request.of_operation());
        // A Run on an account it uses already is counted there whatever its login's room.
        let named = self.db.has(account_logins::TABLE_NAME) && !request.is_in_use();
        let tables: [&dyn AnyTable; 2] = [&*TABLE, &*account_logins::TABLE];
        self.write_seats(if named { &tables } else { &tables[..1] }, |held| {
            let logins = if named {
                account_logins::read(held.tx(), &Filter::all())?
            } else {
                Vec::new()
            };
            // Whatever their pools, the others over a candidate's login count too.
            let others = beside(&logins, accounts);
            let which = if others.is_empty() {
                Filter::eq("pool", request.pool()).and(Filter::in_list(
                    "account",
                    accounts.iter().map(|account| account.account.as_str()),
                ))
            } else {
                let pools: BTreeSet<&str> = accounts
                    .iter()
                    .chain(&others)
                    .map(|account| account.pool.as_str())
                    .collect();
                Filter::in_list("pool", pools)
            };
            let states: Vec<AccountState> = rows_in(held.tx(), &which)?
                .into_iter()
                .map(AccountState::from)
                .filter(|state| {
                    accounts.contains(&state.account) || others.contains(&state.account)
                })
                .collect();
            let mut joined = states.clone();
            name(&mut joined, &logins);
            share(&mut joined);
            let of_pool: BTreeMap<&str, &AccountState> = joined
                .iter()
                .filter(|state| state.account.pool == request.pool())
                .map(|state| (state.account.account.as_str(), state))
                .collect();
            let counted: Vec<&AccountRef> = accounts.iter().chain(&others).collect();
            let names: Vec<String> = counted.iter().map(|each| each.to_string()).collect();
            let (index, at) = if request.is_in_use() {
                let name = names.first().ok_or(Unclaimed::NoRoom)?;
                let seat = held
                    .keep(run, &holder, project, name, lifetime)
                    .map_err(refused)?;
                (0, seat.since)
            } else {
                let taken = held.take(run, &holder, project, lifetime, &names, |room| {
                    let active: BTreeMap<&AccountRef, usize> = counted
                        .iter()
                        .zip(&room.accounts)
                        .map(|(account, on_it)| (*account, on_it.active as usize))
                        .collect();
                    let on = |account: &AccountRef| active.get(account).copied().unwrap_or(0);
                    let chosen = request.choose(
                        seconds(room.now),
                        |name| of_pool.get(name).copied(),
                        |name| {
                            let own = on(&AccountRef::new(request.pool(), name));
                            let shared = of_pool.get(name).map(|state| &state.shared.accounts);
                            own + shared.into_iter().flatten().map(on).sum::<usize>()
                        },
                    );
                    chosen
                        .and_then(|chosen| {
                            accounts
                                .iter()
                                .position(|account| account.account == chosen.account)
                        })
                        .ok_or(())
                });
                match taken {
                    Ok(taken) => (taken.index, taken.seat.since),
                    Err(TakeError::Refused(())) => return Err(Unclaimed::NoRoom),
                    Err(TakeError::Seats(error)) => return Err(refused(error).into()),
                    Err(_) => return Err(invalid_data("the claim was refused").into()),
                }
            };
            let account = &accounts[index];
            let mut state = states
                .into_iter()
                .find(|state| state.account == *account)
                .unwrap_or_else(|| AccountState::new(account.clone()));
            state.last_used = Some(seconds(at));
            put_account(held.tx(), &state, limits)?;
            Ok(account.clone())
        })
    }
}

impl AccountStore for SqlRegistry {
    fn declare_account(
        &self,
        account: &AccountRef,
        station: &str,
        profile: &AccountProfile,
    ) -> io::Result<()> {
        self.set_profile(account, station, Some(profile))
    }

    fn declare_accounts(
        &self,
        station: &str,
        declared: &[(AccountRef, AccountProfile)],
    ) -> Vec<io::Result<()>> {
        self.declare_in_one_write(station, declared)
    }

    fn withdraw_account(&self, account: &AccountRef, station: &str) -> io::Result<()> {
        self.set_profile(account, station, None)
    }

    fn claim_account(
        &self,
        request: &AccountClaimRequest,
        _now: f64,
    ) -> io::Result<Option<AccountRef>> {
        let accounts = request.accounts()?;
        let claimed = if accounts.is_empty() {
            Err(Unclaimed::NoRoom)
        } else {
            self.claim_seat(request, &accounts)
        };
        match claimed {
            Ok(account) => Ok(Some(account)),
            Err(Unclaimed::Failed(error)) => Err(error),
            Err(Unclaimed::NoRoom) => {
                self.release_account(request.station(), request.mission())?;
                Ok(None)
            }
        }
    }

    fn release_account(&self, station: &str, mission: &str) -> io::Result<bool> {
        self.write_seats(&[], |held| {
            Ok(held.release(station, &[mission]).map_err(refused)? > 0)
        })
    }

    fn renew_account_claims(
        &self,
        station: &str,
        held: &mut dyn FnMut() -> Vec<AccountUse>,
        ttl: Duration,
        _now: f64,
    ) -> io::Result<()> {
        let lifetime = lifetime(ttl)?;
        self.write_seats(&[], |seats| {
            let uses = held();
            let runs: Vec<&str> = uses.iter().map(|run| run.mission.as_str()).collect();
            let missed = seats.renew(station, &runs, lifetime).map_err(refused)?;
            let live = SEATS.live(seats.tx()).map_err(refused)?;
            let over: Vec<&str> = live
                .iter()
                .filter(|seat| seat.holder == station && !runs.contains(&seat.run.as_str()))
                .map(|seat| seat.run.as_str())
                .collect();
            seats.release(station, &over).map_err(refused)?;
            let mut seated: BTreeSet<&str> = live.iter().map(|seat| seat.run.as_str()).collect();
            for run in uses.iter().filter(|run| missed.contains(&run.mission)) {
                let Some(account) = &run.account else {
                    continue;
                };
                // Another Station has the Run now.
                if !seated.insert(&run.mission) {
                    continue;
                }
                let account = account.to_string();
                let project = run.operation.as_deref();
                seats
                    .keep(&run.mission, &holder(station), project, &account, lifetime)
                    .map_err(refused)?;
            }
            Ok(())
        })
    }

    fn report_quota(&self, account: &AccountRef, windows: &[QuotaWindow]) -> io::Result<()> {
        let limits = &self.current_limits().accounts;
        self.update_account(account, |state| report_in(state, windows, limits))
    }

    fn clear_account_limit(&self, account: &AccountRef) -> io::Result<bool> {
        validate_ref(account)?;
        let limits = &self.current_limits().accounts;
        let named = self.db.has(account_logins::TABLE_NAME);
        self.db.write_records(|tx| {
            let records = tx.records()?;
            hold_accounts(records, named)?;
            let logins = if named {
                account_logins::read(records, &Filter::all())?
            } else {
                Vec::new()
            };
            let mut pools: BTreeSet<String> = beside(&logins, std::slice::from_ref(account))
                .into_iter()
                .map(|other| other.pool)
                .collect();
            pools.insert(account.pool.clone());
            let which = Filter::in_list("pool", pools.iter().map(String::as_str));
            let mut states: Vec<AccountState> = rows_in(records, &which)?
                .into_iter()
                .map(Into::into)
                .collect();
            name(&mut states, &logins);
            let mut cleared = false;
            for mut state in over_login_of(states, account) {
                if state.limited_until.take().is_some() {
                    put_account(records, &state, limits)?;
                    cleared = true;
                }
            }
            Ok(cleared)
        })
    }

    fn mark_sign_in_needed(&self, account: &AccountRef, why: &str) -> io::Result<()> {
        self.update_account(account, |state| {
            state.sign_in_needed = Some(why.to_owned());
        })
    }

    fn clear_sign_in_needed(&self, account: &AccountRef) -> io::Result<bool> {
        self.update_account(account, |state| state.sign_in_needed.take().is_some())
    }

    fn limit_account(&self, account: &AccountRef, until: f64) -> io::Result<()> {
        self.update_account(account, |state| {
            state.limited_until = Some(state.limited_until.map_or(until, |own| own.max(until)));
        })
    }

    fn limit_account_for(
        &self,
        account: &AccountRef,
        reset: Option<f64>,
        fallback: std::time::Duration,
        horizon: std::time::Duration,
        _now: f64,
    ) -> io::Result<f64> {
        validate_ref(account)?;
        let limits = &self.current_limits().accounts;
        self.db.write_records(|tx| {
            let now = tx.now()?;
            let until = limited_until(reset, fallback, horizon, now);
            let records = tx.records()?;
            records.hold(&[&*TABLE])?;
            let mut state = kept(records, account)?;
            state.limited_until = Some(state.limited_until.map_or(until, |own| own.max(until)));
            put_account(records, &state, limits)?;
            Ok(until)
        })
    }

    fn record_account_usage(&self, account: &AccountRef, tokens: u64, now: i64) -> io::Result<()> {
        let limits = &self.current_limits().accounts;
        self.update_account(account, |state| add_tokens(state, tokens, now, limits))
    }

    /// Two questions with no transaction around them, asked at once on two connections: a Station
    /// asks before each Run, and one far from its database waits as long as for a single question.
    /// Only a claim decides, under a hold of both tables, so what is written between the two costs a
    /// claim that is refused.
    fn account_book(&self, _now: f64) -> io::Result<AccountBook> {
        let now = self.db.dialect().now_expr();
        let named = self.db.has(account_logins::TABLE_NAME);
        let (claims, accounts) = std::thread::scope(|scope| {
            let claims = scope.spawn(|| self.db.read_lone(|tx| live_claims(tx, now, named)));
            let accounts = self
                .db
                .read_lone(|tx| rows_in(tx.records()?, &Filter::all()));
            (claims.join(), accounts)
        });
        let (now, claims, logins) =
            claims.unwrap_or_else(|panic| std::panic::resume_unwind(panic))?;
        let mut accounts = with_claims(accounts?, claims);
        name(&mut accounts, &logins);
        share(&mut accounts);
        Ok(AccountBook { now, accounts })
    }

    fn registry_clock(&self, _station_now: f64) -> io::Result<f64> {
        let now = self.db.dialect().now_expr();
        self.db.read_lone(|tx| -> io::Result<f64> {
            let rows = tx.query(&format!("SELECT {now} AS now"), &[])?;
            match rows.first() {
                Some(row) => row.real(0),
                None => Err(invalid_data("the database does not tell its time")),
            }
        })
    }

    fn change_login(
        &self,
        account: &AccountRef,
        change: &mut dyn FnMut(&mut Option<LoginState>),
    ) -> io::Result<Option<LoginState>> {
        self.update_account(account, |state| {
            change(&mut state.login);
            state.login.clone()
        })
    }

    fn change_usage_request(
        &self,
        account: &AccountRef,
        change: &mut dyn FnMut(&mut Option<UsageRequest>),
    ) -> io::Result<Option<UsageRequest>> {
        self.update_account(account, |state| {
            change(&mut state.usage_request);
            state.usage_request.clone()
        })
    }
}

impl RenameStore for SqlRegistry {
    fn rename_accounts(&self, renaming: &Renaming, _now: f64) -> Result<(), RenameError> {
        renaming.validate()?;
        let limits = self.current_limits();
        let named = self.db.has(account_logins::TABLE_NAME);
        let reach = self.db.has(login_reach::TABLE_NAME);
        self.write(|tx, clock| {
            let mut tables: Vec<&dyn AnyTable> = vec![&*TABLE, &*runs::TABLE];
            if named {
                tables.push(&*account_logins::TABLE);
            }
            if reach {
                tables.push(&*login_reach::TABLE);
            }
            // The sealed names are read first: a text query takes no hold of the records.
            let sealed: BTreeSet<String> = tx
                .query("SELECT name FROM ai6_sealed_values", &[])?
                .into_iter()
                .map(|row| row.text(0))
                .collect::<io::Result<_>>()?;
            let moves = {
                let mut held = SEATS.hold(tx.records()?, &tables).map_err(refused)?;
                let records = held.tx();
                let states = states_in(records)?;
                let mut known: BTreeSet<AccountRef> =
                    states.iter().map(|state| state.account.clone()).collect();
                if let Renaming::Pool { from, .. } = renaming {
                    let prefix = format!("login/{from}/");
                    known.extend(sealed.iter().filter_map(|name| {
                        let account = name.strip_prefix(&prefix)?;
                        Some(AccountRef::new(from, account))
                    }));
                    if reach {
                        known.extend(login_reach::reached(records, from)?);
                    }
                }
                let moves = renaming.moves(&known);
                let state =
                    |account: &AccountRef| states.iter().find(|state| state.account == *account);
                let on_them: Vec<HeldLogin> = moves
                    .iter()
                    .filter_map(|(from, _)| state(from))
                    .flat_map(|state| {
                        state.active.iter().map(|claim| HeldLogin {
                            account: state.account.clone(),
                            station: claim.station.clone(),
                            mission: claim.mission.clone(),
                        })
                    })
                    .collect();
                if !on_them.is_empty() {
                    return Err(RenameError::Held(on_them));
                }
                for (_, to) in &moves {
                    let taken = state(to)
                        .is_some_and(|state| state.login.is_some() || !state.active.is_empty());
                    if taken || sealed.contains(&sealed_name(to)) {
                        return Err(RenameError::Kept(to.clone()));
                    }
                }
                for (from, to) in &moves {
                    if let Some(state) = state(from) {
                        let mut moved = state.clone();
                        moved.account = to.clone();
                        put_account(records, &moved, &limits.accounts)?;
                        let key = [from.pool.as_str().into(), from.account.as_str().into()];
                        records.delete(&TABLE, &key).map_err(io::Error::from)?;
                    }
                    if named {
                        let of_it = Filter::eq("pool", from.pool.as_str())
                            .and(Filter::eq("account", from.account.as_str()));
                        for login in account_logins::read(records, &of_it)? {
                            let station = &login.station;
                            account_logins::keep(records, to, station, Some(&login.login))?;
                            account_logins::keep(records, from, station, None)?;
                        }
                    }
                    if reach {
                        login_reach::move_reach(records, from, to)?;
                    }
                }
                runs::rename_in(records, renaming)?;
                moves
            };
            for (from, to) in &moves {
                let (old, new) = (sealed_name(from), sealed_name(to));
                if !sealed.contains(&old) {
                    continue;
                }
                let Some(row) = tx.query_opt(
                    "SELECT record FROM ai6_sealed_values WHERE name = $1",
                    &[old.as_str().into()],
                )?
                else {
                    continue;
                };
                let mut record = parse_sealed(row.text(0)?.as_bytes(), &limits.accounts)?;
                record.name.clone_from(&new);
                let text = String::from_utf8(sealed_bytes(&record, &limits.accounts)?)
                    .map_err(|_| invalid_data("a sealed value's record is not UTF-8"))?;
                tx.execute(
                    "INSERT INTO ai6_sealed_values (name, record, revision) VALUES ($1, $2, $3) \
                     ON CONFLICT (name) DO UPDATE SET record = excluded.record, \
                     revision = excluded.revision",
                    &[new.as_str().into(), text.into(), clock.into()],
                )?;
                tx.execute(
                    "DELETE FROM ai6_sealed_values WHERE name = $1",
                    &[old.as_str().into()],
                )?;
            }
            Ok(())
        })
    }
}

#[cfg(test)]
impl SqlRegistry {
    /// Moves the claims of `missions` back in time by `by`, in the database.
    pub(crate) fn age_claims(&self, missions: &[&str], by: Duration) {
        self.write_seats(&[], |held| held.age(missions, by).map_err(refused))
            .unwrap();
    }
}
