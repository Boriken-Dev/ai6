//! How often a sign-in may be tried, asked before any account or directory is: a wrong
//! password asked of a directory counts toward locking that account there, so a try past a
//! limit never reaches it.
//!
//! A try counts as a failure from the moment it is let through until it is said to have
//! succeeded ([`Throttle::succeeded`]) or not to have been judged ([`Throttle::not_judged`]),
//! so tries made at once cannot pass together. The counts are this process's own
//! ([`Throttle::new`]) or every process's on one table ([`Throttle::shared`]).
//!
//! **Nobody locks another person out.** Guessing from elsewhere uses up `per_address`,
//! `per_account` and at worst `per_account_all`; a device that has signed in as the account
//! ([`Devices`]) has its own budget, which none of those touch, and is not slowed. A stolen
//! mark buys `per_device` tries a window at one account, no more. An account's owner on a new
//! device while `per_account_all` is used up waits for the window: that is what the limit
//! costs.

use std::borrow::Cow;
use std::collections::{BTreeSet, HashMap};
use std::fmt;
use std::net::{IpAddr, Ipv6Addr};
use std::sync::atomic::{AtomicI64, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use coqui_access::guatiao::{FromValue, Schema, ToValue};
use coqui_builder::Describe;
use zeroize::Zeroizing;

use crate::seal::{LEAST_KEY_BYTES, SealError};
use crate::secret;
use crate::table::{Keyed, Revision, Snapshot, SourceError, Table, UpdateOne, unix_now};

/// How many tries one address may fail at one account in a window, by default.
pub const DEFAULT_PER_ACCOUNT: u32 = 5;

/// The limits a [`Throttle`] holds tries to. As configuration each key is optional and takes
/// the default named.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Describe)]
#[non_exhaustive]
pub struct ThrottleLimits {
    /// How long a failure counts, in seconds: 900.
    #[map(default = 900)]
    pub window_s: u64,
    /// The failures one address may make at one account, by one method, before it is refused:
    /// 5. Keep it below a directory's own lockout threshold.
    #[map(default = DEFAULT_PER_ACCOUNT)]
    pub per_account: u32,
    /// The failures one address may make at any account, by one method: 10.
    #[map(default = 10)]
    pub per_address: u32,
    /// The failures one IPv6 /48 may make at any account, by one method: 50. One /48 holds
    /// 65,536 /64s, each counted as an address.
    #[map(default = 50)]
    pub per_network: u32,
    /// The failures at one account from everywhere, known devices apart: 100.
    #[map(default = 100)]
    pub per_account_all: u32,
    /// The failures one known device may make at its account: 5. The limits above do not
    /// touch it.
    #[map(default = 5)]
    pub per_device: u32,
    /// The failures every visitor of unknown address may make together, by one method: 100.
    #[map(default = 100)]
    pub per_unknown: u32,
    /// The failures at an account, from anywhere, after which each further try waits longer: 4.
    #[map(default = 4)]
    pub slow_after: u32,
    /// How much longer each such try waits, in seconds: 2.
    #[map(default = 2)]
    pub slow_s: u64,
    /// The longest a try waits, in seconds: 30.
    #[map(default = 30)]
    pub slow_most_s: u64,
    /// The least time a refusal takes to be answered, in seconds: 2.
    #[map(default = 2)]
    pub refusal_s: u64,
    /// The failures of steps after the first one person may make in a window: 5.
    #[map(default = 5)]
    pub per_person: u32,
    /// The failures of steps after the first one person may make in a day: 20.
    #[map(default = 20)]
    pub per_person_day: u32,
    /// How long that day is, in seconds: 86400.
    #[map(default = 86_400)]
    pub day_s: u64,
    /// The tries that may wait at once in this process, each holding a connection: 64. A try
    /// past it is refused ([`Limit::Held`]) and not counted.
    #[map(default = 64)]
    pub held_most: u32,
    /// The records of addresses, networks and accounts kept: 10,000. The oldest goes first (on a
    /// shared table the oldest tenth, at most every ten seconds), never one that is refusing
    /// somebody; when only such are left, new addresses share one
    /// record with `per_unknown`'s budget. The records of known devices, of people's later
    /// steps, and the shared ones of the unknown and the overflow come on top.
    #[map(default = 10_000)]
    pub records_most: u32,
}

impl ThrottleLimits {
    /// The defaults named on each field.
    pub const DEFAULT: Self = Self {
        window_s: 900,
        per_account: DEFAULT_PER_ACCOUNT,
        per_address: 10,
        per_network: 50,
        per_account_all: 100,
        per_device: 5,
        per_unknown: 100,
        slow_after: 4,
        slow_s: 2,
        slow_most_s: 30,
        refusal_s: 2,
        per_person: 5,
        per_person_day: 20,
        day_s: 86_400,
        held_most: 64,
        records_most: 10_000,
    };

    fn window(&self) -> i64 {
        i64::try_from(self.window_s).unwrap_or(i64::MAX)
    }

    fn day(&self) -> i64 {
        i64::try_from(self.day_s).unwrap_or(i64::MAX)
    }

    /// How long a try waits after `failures` at its account from anywhere.
    fn wait(&self, failures: usize) -> Duration {
        let past = (failures + 1).saturating_sub(usize::try_from(self.slow_after).unwrap_or(0));
        let seconds = u64::try_from(past)
            .unwrap_or(u64::MAX)
            .saturating_mul(self.slow_s);
        Duration::from_secs(seconds.min(self.slow_most_s))
    }
}

impl Default for ThrottleLimits {
    fn default() -> Self {
        Self::DEFAULT
    }
}

/// Whose try it is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum Subject<'a> {
    /// A password (or any secret typed with a name) for the account of this name; trimmed and
    /// lower-cased here.
    Account(&'a str),
    /// A client certificate: it names no account, and is counted by its address alone.
    Certificate,
    /// A passkey: it names its account only once it is right, and is counted by its address.
    Passkey,
}

impl Subject<'_> {
    fn method(self) -> &'static str {
        match self {
            Self::Account(_) => "password",
            Self::Certificate => "certificate",
            Self::Passkey => "passkey",
        }
    }
}

/// Where a try came from.
#[derive(Debug, Clone, Copy, Default)]
#[non_exhaustive]
pub struct Origin<'a> {
    /// The client's address, as the host trusts it; `None` when it is not known (a proxy not
    /// listed as trusted).
    pub address: Option<IpAddr>,
    /// The device's mark, when [`Devices::known`] knows it for the account tried.
    pub device: Option<&'a Device>,
}

impl<'a> Origin<'a> {
    /// A try from `address`.
    pub fn new(address: Option<IpAddr>) -> Self {
        Self {
            address,
            device: None,
        }
    }

    /// The same, from a known `device`.
    #[must_use]
    pub fn device(self, device: &'a Device) -> Self {
        Self {
            device: Some(device),
            ..self
        }
    }
}

/// Which limit refused a try. For the log only: showing it tells a guesser the name exists.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum Limit {
    /// `per_account`: one address at one account.
    Account,
    /// `per_address`: one address at any account.
    Address,
    /// `per_network`: one IPv6 /48 at any account.
    Network,
    /// `per_account_all`: one account from everywhere.
    AccountAll,
    /// `per_device`: one known device at its account.
    Device,
    /// `per_unknown`: every visitor of unknown address together, and new addresses while the
    /// records are full of ones refusing somebody.
    Unknown,
    /// `per_person`: one person's later steps in a window.
    Person,
    /// `per_person_day`: one person's later steps in a day.
    PersonDay,
    /// `held_most`: too many tries wait at once in this process.
    Held,
}

/// A try that was refused. The visitor is told the same whatever the limit.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub struct Refused {
    /// Which limit refused it, for the log.
    pub limit: Limit,
    /// How long to wait before answering: `refusal_s`, or nothing for [`Limit::Held`], whose
    /// point is that nothing more waits.
    pub answer_in: Duration,
    /// How long until the limit lets a try through again if nobody makes one before: until
    /// enough of the failures it counted have left their window, never zero. For
    /// [`Limit::Held`], which counts nothing, the longest a held try waits. Another limit may
    /// still refuse then.
    ///
    /// Unless [`own_tries`](Refused::own_tries), it tells when tries were made that may be
    /// other people's: a visitor is told [`tell_in`](Refused::tell_in).
    pub clears_in: Duration,
    /// Whether nothing but tries from the visitor's own address or device was counted, so
    /// that `clears_in` tells them nothing about others (whoever shares the address counts as
    /// the visitor). `true` for [`Limit::Held`] too, which counts nobody's tries.
    ///
    /// `false` for [`Limit::Network`], [`Limit::AccountAll`], [`Limit::Unknown`],
    /// [`Limit::Person`] and [`Limit::PersonDay`], and for [`Limit::Account`] on a record
    /// visitors share: no address known, or no room for one.
    pub own_tries: bool,
}

impl Refused {
    /// The `Retry-After` a visitor may be told: `clears_in` when
    /// [`own_tries`](Refused::own_tries), else `None`, for which a host sends none or a fixed
    /// time such as the whole window.
    pub fn tell_in(&self) -> Option<Duration> {
        self.own_tries.then_some(self.clears_in)
    }
}

/// A try that was let through. It counts as a failure until it is given to
/// [`Throttle::succeeded`] or [`Throttle::not_judged`]; dropped, it stays one.
#[must_use = "an attempt is a failure until it is said to have succeeded"]
pub struct Attempt {
    /// How long to wait before asking the accounts: an account's failures from anywhere make
    /// each try slower.
    pub wait: Duration,
    counted: Vec<Counted>,
    held: Option<Arc<AtomicUsize>>,
}

impl fmt::Debug for Attempt {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("Attempt")
            .field("wait", &self.wait)
            .field("counted", &self.counted.len())
            .finish_non_exhaustive()
    }
}

impl Drop for Attempt {
    fn drop(&mut self) {
        if let Some(held) = self.held.take() {
            held.fetch_sub(1, Ordering::SeqCst);
        }
    }
}

/// One try as one record keeps it.
#[derive(Debug, Clone)]
struct Counted {
    key: String,
    id: i64,
    shared: bool,
}

/// One failure a record holds.
#[derive(Debug, Clone, PartialEq, Eq, ToValue, FromValue, Schema)]
#[map(crate = ::coqui_access::guatiao)]
struct Tried {
    /// Which try it is, so it alone is taken back.
    id: i64,
    /// When, in seconds since the Unix epoch on the throttle's clock.
    at: i64,
    /// The digest of the account tried, for a record of an address or a known device.
    account: Option<String>,
}

/// The tries one address, network, account, device or person made: digests and times, no
/// names. What a shared table keeps.
#[derive(Debug, Clone, PartialEq, Eq, ToValue, FromValue, Schema)]
#[map(crate = ::coqui_access::guatiao)]
pub struct Tries {
    key: String,
    #[map(default)]
    tries: Vec<Tried>,
}

impl Keyed for Tries {
    fn key(&self) -> Cow<'_, str> {
        Cow::Borrowed(&self.key)
    }

    /// Nobody's: a record of tries names no account, so removing one takes none.
    fn account(&self) -> Option<Cow<'_, str>> {
        None
    }
}

impl Tries {
    /// Whether no try was made after `since`.
    pub(crate) fn all_before(&self, since: i64) -> bool {
        self.tries.iter().all(|tried| tried.at <= since)
    }

    fn last(&self) -> i64 {
        self.tries
            .iter()
            .map(|tried| tried.at)
            .max()
            .unwrap_or(i64::MIN)
    }
}

/// A device that has signed in as an account, as [`Devices::known`] found its mark. It proves
/// nothing but that.
#[derive(Clone, PartialEq, Eq)]
pub struct Device {
    id: String,
    account: String,
}

impl fmt::Debug for Device {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.debug_struct("Device").finish_non_exhaustive()
    }
}

const MARK_DOMAIN: &str = "coqui-access-kit device mark";
const NAME_DOMAIN: &str = "coqui-access-kit throttle name";
const DEVICE_ACCOUNT_DOMAIN: &str = "coqui-access-kit device account";
const CODE_PERSON_DOMAIN: &str = "coqui-access-kit code person";
const MARK_ID_BYTES: usize = 16;

/// Marks a device that has signed in as an account: a token the host keeps in a cookie of its
/// own. A mark names the account's generation, which the host raises when the password
/// changes, on a sign-out everywhere and on removal, so every mark made before is nobody's.
/// Keeps no table: a mark is an HMAC-SHA256 tag ([`secret::mac`]) under the host's key.
pub struct Devices {
    key: Zeroizing<Vec<u8>>,
    lasts: Duration,
    made: AtomicU64,
}

impl fmt::Debug for Devices {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("Devices")
            .field("lasts", &self.lasts)
            .finish_non_exhaustive()
    }
}

/// An account's name as the throttle and the marks compare it.
fn normal(name: &str) -> String {
    name.trim().to_lowercase()
}

/// The digest an account's name is kept as: people type passwords into the name field. Keyed
/// (HMAC-SHA256 under `key`) when the throttle is ([`Throttle::keyed`]), else a plain SHA-256.
fn digest(key: Option<&[u8]>, name: &str) -> String {
    let name = normal(name);
    match key {
        Some(key) => {
            data_encoding::HEXLOWER.encode(&secret::mac(key, NAME_DOMAIN, &[name.as_bytes()]))[..32]
                .to_owned()
        }
        None => secret::hash(&name, Some(NAME_DOMAIN))[..32].to_owned(),
    }
}

/// The account a [`Device`] was marked for, as it compares it: a digest of its own, kept only
/// in memory, so a keyed throttle still knows the device.
fn device_account(name: &str) -> String {
    secret::hash(&normal(name), Some(DEVICE_ACCOUNT_DOMAIN))
}

impl Devices {
    /// Marks made and checked under `key`, each good for `lasts` from when it was made.
    ///
    /// # Errors
    ///
    /// [`SealError::WeakKey`] for a key under [`LEAST_KEY_BYTES`]: with a weak key anybody
    /// forges marks, each a fresh budget outside the other limits.
    pub fn new(key: &[u8], lasts: Duration) -> Result<Self, SealError> {
        if key.len() < LEAST_KEY_BYTES {
            return Err(SealError::WeakKey {
                least: LEAST_KEY_BYTES,
            });
        }
        Ok(Self {
            key: Zeroizing::new(key.to_vec()),
            lasts,
            made: AtomicU64::new(0),
        })
    }

    fn tag(&self, id: &[u8], made: i64, account: &str, generation: u64) -> [u8; secret::MAC_BYTES] {
        secret::mac(
            &self.key,
            MARK_DOMAIN,
            &[
                id,
                &made.to_be_bytes(),
                normal(account).as_bytes(),
                &generation.to_be_bytes(),
            ],
        )
    }

    /// A mark for this device, after a full sign-in as `account` at its `generation`, `now`
    /// in seconds since the Unix epoch.
    pub fn mark(&self, account: &str, generation: u64, now: i64) -> String {
        let mut id = [0u8; MARK_ID_BYTES];
        if getrandom::fill(&mut id).is_err() {
            // Without a random source the id is still one of a kind in this process.
            let count = self.made.fetch_add(1, Ordering::SeqCst);
            let made = secret::mac(
                &self.key,
                "coqui-access-kit device id",
                &[&count.to_be_bytes(), &now.to_be_bytes()],
            );
            id.copy_from_slice(&made[..MARK_ID_BYTES]);
        }
        let tag = self.tag(&id, now, account, generation);
        let mut bytes = id.to_vec();
        bytes.extend_from_slice(&now.to_be_bytes());
        bytes.extend_from_slice(&tag);
        data_encoding::BASE64URL_NOPAD.encode(&bytes)
    }

    /// The device `token` marks, when it was made by these keys for `account` at
    /// `generation` and has not lasted past `lasts` at `now`; `None` otherwise.
    pub fn known(&self, token: &str, account: &str, generation: u64, now: i64) -> Option<Device> {
        let bytes = data_encoding::BASE64URL_NOPAD
            .decode(token.as_bytes())
            .ok()
            .filter(|bytes| bytes.len() == MARK_ID_BYTES + 8 + secret::MAC_BYTES)?;
        let (id, rest) = bytes.split_at(MARK_ID_BYTES);
        let (made, tag) = rest.split_at(8);
        let made = i64::from_be_bytes(made.try_into().ok()?);
        let name = normal(account);
        let parts: [&[u8]; 4] = [
            id,
            &made.to_be_bytes(),
            name.as_bytes(),
            &generation.to_be_bytes(),
        ];
        if !secret::verify_mac(&self.key, MARK_DOMAIN, &parts, tag) {
            return None;
        }
        let lasts = i64::try_from(self.lasts.as_secs()).unwrap_or(i64::MAX);
        if now.saturating_sub(made) >= lasts {
            return None;
        }
        Some(Device {
            id: data_encoding::HEXLOWER.encode(id),
            account: device_account(account),
        })
    }
}

/// How long a full shared table is left before its oldest records are looked for again, in
/// seconds: each look reads the whole table.
const TRIM_EVERY: i64 = 10;

/// Whether the record `key` counts against `records_most`.
fn bounded(key: &str) -> bool {
    ["addr:", "net:", "all:"]
        .iter()
        .any(|kind| key.starts_with(kind))
}

/// The tries of this process, by key, with the oldest found first.
#[derive(Default)]
struct Local {
    state: Mutex<LocalState>,
}

#[derive(Default)]
struct LocalState {
    records: HashMap<String, Tries>,
    /// The bounded ones, by their last try.
    by_age: BTreeSet<(i64, String)>,
    revision: u64,
}

impl LocalState {
    fn set(&mut self, record: Tries) {
        if let Some(old) = self.records.get(&record.key) {
            self.by_age.remove(&(old.last(), old.key.clone()));
        }
        if bounded(&record.key) {
            self.by_age.insert((record.last(), record.key.clone()));
        }
        self.records.insert(record.key.clone(), record);
        self.revision += 1;
    }

    fn take(&mut self, key: &str) -> bool {
        match self.records.remove(key) {
            Some(old) => {
                self.by_age.remove(&(old.last(), old.key));
                self.revision += 1;
                true
            }
            None => false,
        }
    }
}

impl Local {
    fn lock(&self) -> std::sync::MutexGuard<'_, LocalState> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn len(&self) -> usize {
        self.lock().records.len()
    }

    /// Makes room for one more record under `most`, taking the oldest that `keep` does not
    /// hold to; `false` when every record is kept.
    fn make_room(&self, most: usize, keep: &dyn Fn(&Tries) -> bool) -> bool {
        let mut state = self.lock();
        if state.by_age.len() < most {
            return true;
        }
        let oldest = state
            .by_age
            .iter()
            .map(|(_, key)| key)
            .find(|key| state.records.get(*key).is_some_and(|record| !keep(record)))
            .cloned();
        match oldest {
            Some(key) => state.take(&key),
            None => false,
        }
    }
}

impl Table<Tries> for Local {
    fn load(&self) -> Result<Snapshot<Tries>, SourceError> {
        let state = self.lock();
        Ok(Snapshot::new(
            Revision::new(state.revision),
            state.records.values().cloned().collect(),
        ))
    }

    fn put(&self, record: Tries) -> Result<(), SourceError> {
        self.lock().set(record);
        Ok(())
    }

    fn get(&self, key: &str) -> Result<Option<Tries>, SourceError> {
        Ok(self.lock().records.get(key).cloned())
    }

    fn update_one(&self, key: &str, make: &mut UpdateOne<'_, Tries>) -> Result<(), SourceError> {
        let mut state = self.lock();
        if let Some(record) = make(state.records.get(key))? {
            state.set(record);
        }
        Ok(())
    }

    fn remove(&self, key: &str) -> Result<bool, SourceError> {
        Ok(self.lock().take(key))
    }

    fn remove_where(
        &self,
        condition: &mut dyn FnMut(&Tries) -> bool,
    ) -> Result<usize, SourceError> {
        let mut state = self.lock();
        let going: Vec<String> = state
            .records
            .values()
            .filter(|record| condition(record))
            .map(|record| record.key.clone())
            .collect();
        for key in &going {
            state.take(key);
        }
        Ok(going.len())
    }
}

type Clock = Box<dyn Fn() -> i64 + Send + Sync>;

/// A limit that refuses a try, and the second it stops to.
#[derive(Clone, Copy)]
struct Reached {
    limit: Limit,
    until: i64,
    /// [`Refused::own_tries`], as the record's [`Rule`] says.
    own_tries: bool,
}

impl Reached {
    /// `limit` when the tries made `at` these seconds, each counting for `horizon`, reach
    /// `most`.
    fn of(limit: Limit, at: impl Iterator<Item = i64>, most: usize, horizon: i64) -> Option<Self> {
        let mut at: Vec<i64> = at.collect();
        let over = at.len().checked_sub(most)?;
        at.sort_unstable();
        // A limit of none has no try whose end would let one through.
        let last = at.get(over).copied().unwrap_or(i64::MAX);
        Some(Self {
            limit,
            until: last.saturating_add(horizon),
            own_tries: false,
        })
    }

    /// `limit`, reached for a whole `horizon` from `now`.
    fn for_all_of(limit: Limit, now: i64, horizon: i64, own_tries: bool) -> Self {
        Self {
            limit,
            until: now.saturating_add(horizon),
            own_tries,
        }
    }

    /// The first of two limits on one record, until both let a try through.
    fn both(first: Option<Self>, second: Option<Self>) -> Option<Self> {
        match (first, second) {
            (Some(first), Some(second)) => Some(Self {
                until: first.until.max(second.until),
                ..first
            }),
            (first, second) => first.or(second),
        }
    }
}

fn times(tries: &[Tried]) -> impl Iterator<Item = i64> {
    tries.iter().map(|tried| tried.at)
}

/// What one record answered.
enum Step {
    Counted(Counted),
    Refused(Reached),
    /// The record is not there and there is no room to make it.
    Full,
}

/// Which tries of a record a limit counts, and against what.
struct Rule<'a> {
    /// How far back a try counts.
    horizon: i64,
    /// The limit refusing a try, given the live tries of the record.
    check: &'a dyn Fn(&[Tried]) -> Option<Reached>,
    /// Whether the record counts against `records_most`.
    bounded: bool,
    /// Whether the record holds the tries of the visitor's own address or device alone.
    own_tries: bool,
}

/// The failures inside a window, and the limits they are held to. See the module.
pub struct Throttle {
    limits: ThrottleLimits,
    /// The key names are digested under, when [`Throttle::keyed`] gave one.
    names: Option<Zeroizing<Vec<u8>>>,
    local: Local,
    shared: Option<Arc<dyn Table<Tries>>>,
    /// The shared table's bounded records as last counted, and those made since.
    shared_len: AtomicUsize,
    last_sweep: AtomicI64,
    last_trim: AtomicI64,
    held: Arc<AtomicUsize>,
    next: AtomicU64,
    clock: Clock,
}

impl fmt::Debug for Throttle {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("Throttle")
            .field("limits", &self.limits)
            .field("shared", &self.shared.is_some())
            .field("keyed", &self.names.is_some())
            .finish_non_exhaustive()
    }
}

fn count(value: u32) -> usize {
    usize::try_from(value).unwrap_or(usize::MAX)
}

/// The key an address is counted by: IPv4 as it is (an IPv4-mapped IPv6 address too), IPv6 by
/// its /64; and, for IPv6, the /48 it is in.
pub(crate) fn addresses(address: IpAddr) -> (String, Option<String>) {
    match address.to_canonical() {
        IpAddr::V6(ip) => {
            let bits = ip.to_bits();
            let net64 = Ipv6Addr::from_bits(bits & !u128::from(u64::MAX));
            let net48 = Ipv6Addr::from_bits(bits & !((1u128 << 80) - 1));
            (format!("{net64}/64"), Some(format!("{net48}/48")))
        }
        ip => (ip.to_string(), None),
    }
}

impl Throttle {
    /// A throttle under `limits`, counting in this process, on the system clock.
    pub fn new(limits: ThrottleLimits) -> Self {
        let mut seed = [0u8; 8];
        let _ = getrandom::fill(&mut seed);
        Self {
            limits,
            names: None,
            local: Local::default(),
            shared: None,
            shared_len: AtomicUsize::new(0),
            last_sweep: AtomicI64::new(i64::MIN),
            last_trim: AtomicI64::new(i64::MIN),
            held: Arc::new(AtomicUsize::new(0)),
            next: AtomicU64::new(u64::from_be_bytes(seed)),
            clock: Box::new(unix_now),
        }
    }

    /// The same, counting on `tries`, so every process sharing the table counts together. A
    /// try the table cannot count is counted in this process: nothing is let by uncounted.
    #[must_use]
    pub fn shared(self, tries: Arc<dyn Table<Tries>>) -> Self {
        Self {
            shared: Some(tries),
            ..self
        }
    }

    /// The same, keeping names as HMAC-SHA256 digests under `key` (through [`secret::mac`]).
    ///
    /// Without a key a name is kept as its plain SHA-256 digest, so whoever steals a shared
    /// table can guess a password typed as a name from it. Every process sharing a table needs
    /// the same key, or each counts under names the others do not know. A device marked by
    /// [`Devices`] is known whether or not the throttle is keyed.
    ///
    /// # Errors
    ///
    /// [`SealError::WeakKey`] for a key under [`LEAST_KEY_BYTES`].
    pub fn keyed(self, key: &[u8]) -> Result<Self, SealError> {
        if key.len() < LEAST_KEY_BYTES {
            return Err(SealError::WeakKey {
                least: LEAST_KEY_BYTES,
            });
        }
        Ok(Self {
            names: Some(Zeroizing::new(key.to_vec())),
            ..self
        })
    }

    /// The digest `name` is kept as.
    fn digest(&self, name: &str) -> String {
        digest(self.names.as_deref().map(Vec::as_slice), name)
    }

    /// The same, reading the time from `clock`, in seconds since the Unix epoch.
    #[must_use]
    pub fn clock(self, clock: impl Fn() -> i64 + Send + Sync + 'static) -> Self {
        Self {
            clock: Box::new(clock),
            ..self
        }
    }

    /// The limits.
    pub fn limits(&self) -> &ThrottleLimits {
        &self.limits
    }

    fn refused(&self, reached: Reached, now: i64) -> Refused {
        let limits = &self.limits;
        let (answer_s, clears_s) = match (reached.limit, reached.until) {
            (Limit::Held, _) => (0, limits.slow_most_s),
            // A limit of none never clears: the window is the longest wait that says anything.
            (_, i64::MAX) => (limits.refusal_s, limits.window_s),
            (_, until) => (
                limits.refusal_s,
                u64::try_from(until.saturating_sub(now)).unwrap_or(0),
            ),
        };
        Refused {
            limit: reached.limit,
            answer_in: Duration::from_secs(answer_s),
            clears_in: Duration::from_secs(clears_s.max(1)),
            own_tries: reached.own_tries,
        }
    }

    fn id(&self) -> i64 {
        i64::from_be_bytes(self.next.fetch_add(1, Ordering::SeqCst).to_be_bytes())
    }

    /// Whether a record is refusing somebody now, so the bound never drops it.
    fn refusing(&self, record: &Tries, now: i64) -> bool {
        let limits = &self.limits;
        let live: Vec<&Tried> = record
            .tries
            .iter()
            .filter(|tried| tried.at > now.saturating_sub(limits.window()))
            .collect();
        let key = record.key.as_str();
        if key.starts_with("all:") {
            return live.len() >= count(limits.per_account_all);
        }
        if key.starts_with("net:") {
            return live.len() >= count(limits.per_network);
        }
        if key.starts_with("addr:") {
            if live.len() >= count(limits.per_address) {
                return true;
            }
            let mut by_account: HashMap<&str, usize> = HashMap::new();
            for tried in &live {
                if let Some(account) = &tried.account {
                    *by_account.entry(account).or_default() += 1;
                }
            }
            return by_account.values().any(|n| *n >= count(limits.per_account));
        }
        // Devices, people, the unknown and the overflow records are never dropped.
        true
    }

    /// Takes the turn `last` keeps when `every` seconds have passed since it was taken.
    fn turn(last: &AtomicI64, now: i64, every: i64) -> bool {
        let was = last.load(Ordering::SeqCst);
        (was == i64::MIN || now.saturating_sub(was) >= every)
            && last
                .compare_exchange(was, now, Ordering::SeqCst, Ordering::SeqCst)
                .is_ok()
    }

    /// Clears old tries, at most once a window, and counts a shared table's records again.
    fn sweep(&self, now: i64) {
        if !Self::turn(&self.last_sweep, now, self.limits.window()) {
            return;
        }
        let window = self.limits.window();
        let day = self.limits.day().max(window);
        let mut stale = |record: &Tries| {
            let horizon = if record.key.starts_with("person:") {
                day
            } else {
                window
            };
            record
                .tries
                .iter()
                .all(|tried| tried.at <= now.saturating_sub(horizon))
        };
        let _ = self.local.remove_where(&mut stale);
        if let Some(shared) = &self.shared {
            let _ = shared.remove_where(&mut stale);
            self.trim(&**shared, now, count(self.limits.records_most));
        }
    }

    /// Brings a shared table's bounded records down to `to`, the oldest first, never one
    /// refusing somebody, and counts them again.
    fn trim(&self, shared: &dyn Table<Tries>, now: i64, to: usize) {
        let Ok(snapshot) = shared.load() else {
            return;
        };
        let mut records = snapshot.records;
        records.retain(|record| bounded(&record.key));
        let mut kept = records.len();
        if kept > to {
            records.sort_by_key(Tries::last);
            for record in records {
                if kept <= to {
                    break;
                }
                if !self.refusing(&record, now) && shared.remove(&record.key).is_ok() {
                    kept -= 1;
                }
            }
        }
        self.shared_len.store(kept, Ordering::SeqCst);
    }

    /// Whether one more bounded record may be made on `table`.
    fn has_room(&self, now: i64, table: Option<&dyn Table<Tries>>) -> bool {
        let most = count(self.limits.records_most);
        let Some(shared) = table else {
            return self
                .local
                .make_room(most, &|record| self.refusing(record, now));
        };
        // A full table gives up its oldest tenth at once, so the next records find room without a
        // read of the table each.
        if self.shared_len.load(Ordering::SeqCst) >= most
            && Self::turn(&self.last_trim, now, TRIM_EVERY)
        {
            self.trim(shared, now, most - most.div_ceil(10));
        }
        if self.shared_len.load(Ordering::SeqCst) >= most {
            return false;
        }
        self.shared_len.fetch_add(1, Ordering::SeqCst);
        true
    }

    /// Counts a try on the record `key`, unless `rule` refuses it, on the shared table when
    /// there is one and it answers, else in this process.
    fn count_on(&self, now: i64, key: &str, account: Option<&str>, rule: &Rule<'_>) -> Step {
        if let Some(shared) = &self.shared
            && let Ok(step) = self.count_in(&**shared, true, now, key, account, rule)
        {
            return step;
        }
        self.count_in(&self.local, false, now, key, account, rule)
            .unwrap_or(Step::Refused(Reached::for_all_of(
                Limit::Held,
                now,
                0,
                true,
            )))
    }

    fn count_in(
        &self,
        table: &dyn Table<Tries>,
        shared: bool,
        now: i64,
        key: &str,
        account: Option<&str>,
        rule: &Rule<'_>,
    ) -> Result<Step, SourceError> {
        let tried = Tried {
            id: self.id(),
            at: now,
            account: account.map(str::to_owned),
        };
        let mut may_make = !rule.bounded;
        loop {
            let mut step = None;
            table.update_one(key, &mut |current| {
                if current.is_none() && !may_make {
                    step = Some(Step::Full);
                    return Ok(None);
                }
                let mut tries: Vec<Tried> = current
                    .map(|record| {
                        record
                            .tries
                            .iter()
                            .filter(|tried| tried.at > now.saturating_sub(rule.horizon))
                            .cloned()
                            .collect()
                    })
                    .unwrap_or_default();
                if let Some(reached) = (rule.check)(&tries) {
                    step = Some(Step::Refused(Reached {
                        own_tries: rule.own_tries,
                        ..reached
                    }));
                    return Ok(None);
                }
                tries.push(tried.clone());
                step = Some(Step::Counted(Counted {
                    key: key.to_owned(),
                    id: tried.id,
                    shared,
                }));
                Ok(Some(Tries {
                    key: key.to_owned(),
                    tries,
                }))
            })?;
            match step {
                Some(Step::Full) if !may_make => {
                    if !self.has_room(now, shared.then_some(table)) {
                        return Ok(Step::Full);
                    }
                    may_make = true;
                }
                Some(step) => return Ok(step),
                None => return Err(SourceError::invalid("the table did not update")),
            }
        }
    }

    /// Takes back one counted try.
    fn take_back(&self, counted: &Counted) {
        let mut forget = |current: Option<&Tries>| {
            Ok(current.and_then(|record| {
                record
                    .tries
                    .iter()
                    .any(|tried| tried.id == counted.id)
                    .then(|| Tries {
                        key: record.key.clone(),
                        tries: record
                            .tries
                            .iter()
                            .filter(|tried| tried.id != counted.id)
                            .cloned()
                            .collect(),
                    })
            }))
        };
        match (&self.shared, counted.shared) {
            (Some(shared), true) => {
                let _ = shared.update_one(&counted.key, &mut forget);
            }
            _ => {
                let _ = self.local.update_one(&counted.key, &mut forget);
            }
        }
    }

    fn give_back(&self, counted: &[Counted]) {
        for each in counted {
            self.take_back(each);
        }
    }

    /// Lets a try from `from` at `who` through, counted as a failure in the same step that
    /// checked the limits, or says which limit refused it. Asked before the accounts are, so
    /// a refused try costs the directory nothing. May be called from a request thread holding
    /// no other lock of the host's.
    ///
    /// # Errors
    ///
    /// [`Refused`], with the limit for the log and how long to wait before answering.
    pub fn begin(&self, from: Origin<'_>, who: Subject<'_>) -> Result<Attempt, Refused> {
        let now = (self.clock)();
        self.sweep(now);
        let limits = self.limits;
        let window = limits.window();
        let method = who.method();
        let account = match who {
            Subject::Account(name) => Some(self.digest(name)),
            _ => None,
        };
        let device_of = match who {
            Subject::Account(name) => Some(device_account(name)),
            _ => None,
        };
        let mut counted = Vec::new();

        // A device known for this account has its own budget, and nothing else counts it.
        if let (Some(its), Some(device)) = (&device_of, from.device)
            && device.account == *its
        {
            let per_device = count(limits.per_device);
            let check =
                |tries: &[Tried]| Reached::of(Limit::Device, times(tries), per_device, window);
            let rule = Rule {
                horizon: window,
                check: &check,
                bounded: false,
                own_tries: true,
            };
            // With the account, so its unlock finds the record.
            let key = format!("device:{}", device.id);
            return match self.count_on(now, &key, account.as_deref(), &rule) {
                Step::Counted(one) => Ok(Attempt {
                    wait: Duration::ZERO,
                    counted: vec![one],
                    held: None,
                }),
                Step::Refused(reached) => Err(self.refused(reached, now)),
                Step::Full => {
                    Err(self.refused(Reached::for_all_of(Limit::Device, now, window, true), now))
                }
            };
        }

        let per_account = count(limits.per_account);
        let by_account = |tries: &[Tried], most: usize, limit: Limit| {
            let at_account = account.as_ref().and_then(|account| {
                let its = tries
                    .iter()
                    .filter(|tried| tried.account.as_ref() == Some(account))
                    .map(|tried| tried.at);
                Reached::of(Limit::Account, its, per_account, window)
            });
            Reached::both(at_account, Reached::of(limit, times(tries), most, window))
        };
        let per_unknown = count(limits.per_unknown);
        let shared_budget = |tries: &[Tried]| by_account(tries, per_unknown, Limit::Unknown);
        let shared_rule = Rule {
            horizon: window,
            check: &shared_budget,
            bounded: false,
            own_tries: false,
        };

        // The address, by method: one record decides and counts `per_account` and
        // `per_address`.
        let (address, network) = match from.address {
            Some(address) => {
                let (address, network) = addresses(address);
                (Some(address), network)
            }
            None => (None, None),
        };
        let step = match &address {
            Some(address) => {
                let per_address = count(limits.per_address);
                let check = |tries: &[Tried]| by_account(tries, per_address, Limit::Address);
                let rule = Rule {
                    horizon: window,
                    check: &check,
                    bounded: true,
                    own_tries: true,
                };
                match self.count_on(
                    now,
                    &format!("addr:{method}:{address}"),
                    account.as_deref(),
                    &rule,
                ) {
                    Step::Full => self.count_on(
                        now,
                        &format!("overflow:{method}"),
                        account.as_deref(),
                        &shared_rule,
                    ),
                    step => step,
                }
            }
            None => self.count_on(
                now,
                &format!("unknown:{method}"),
                account.as_deref(),
                &shared_rule,
            ),
        };
        match step {
            Step::Counted(one) => counted.push(one),
            Step::Refused(reached) => return Err(self.refused(reached, now)),
            Step::Full => {
                let reached = Reached::for_all_of(Limit::Unknown, now, window, false);
                return Err(self.refused(reached, now));
            }
        }

        // An IPv6 client's /48 too, with a budget of its own.
        if let Some(network) = network {
            let per_network = count(limits.per_network);
            let check =
                |tries: &[Tried]| Reached::of(Limit::Network, times(tries), per_network, window);
            let rule = Rule {
                horizon: window,
                check: &check,
                bounded: true,
                own_tries: false,
            };
            match self.count_on(now, &format!("net:{method}:{network}"), None, &rule) {
                Step::Counted(one) => counted.push(one),
                Step::Refused(reached) => {
                    self.give_back(&counted);
                    return Err(self.refused(reached, now));
                }
                // No room for a new network: the address was counted where room was left.
                Step::Full => {}
            }
        }

        // The account from everywhere: refuses past `per_account_all`, and slows each try.
        let mut wait = Duration::ZERO;
        if let Some(account) = &account {
            let per_all = count(limits.per_account_all);
            let failures = AtomicUsize::new(0);
            let check = |tries: &[Tried]| {
                failures.store(tries.len(), Ordering::SeqCst);
                Reached::of(Limit::AccountAll, times(tries), per_all, window)
            };
            let rule = Rule {
                horizon: window,
                check: &check,
                bounded: true,
                own_tries: false,
            };
            match self.count_on(now, &format!("all:{account}"), None, &rule) {
                Step::Counted(one) => {
                    counted.push(one);
                    wait = limits.wait(failures.load(Ordering::SeqCst));
                }
                Step::Refused(reached) => {
                    self.give_back(&counted);
                    return Err(self.refused(reached, now));
                }
                Step::Full => {}
            }
        }

        // What waits holds a connection: past `held_most` a try is refused and not counted.
        let mut held = None;
        if !wait.is_zero() {
            if self.held.fetch_add(1, Ordering::SeqCst) >= count(limits.held_most) {
                self.held.fetch_sub(1, Ordering::SeqCst);
                self.give_back(&counted);
                return Err(self.refused(Reached::for_all_of(Limit::Held, now, 0, true), now));
            }
            held = Some(self.held.clone());
        }
        Ok(Attempt {
            wait,
            counted,
            held,
        })
    }

    /// Lets a try at a step after the first through for `person` (an account's id), or says
    /// which limit refused it: `per_person` in a window or `per_person_day` in a day. Counted as
    /// [`begin`](Throttle::begin) counts, whoever it came from.
    ///
    /// # Errors
    ///
    /// [`Refused`] with [`Limit::Person`] or [`Limit::PersonDay`].
    pub fn begin_step(&self, person: &str) -> Result<Attempt, Refused> {
        let now = (self.clock)();
        self.sweep(now);
        let limits = self.limits;
        let window = limits.window();
        let day = limits.day().max(window);
        let window_from = now.saturating_sub(window);
        let per_person = count(limits.per_person);
        let per_day = count(limits.per_person_day);
        let check = |tries: &[Tried]| {
            let lately = times(tries).filter(|at| *at > window_from);
            Reached::both(
                Reached::of(Limit::Person, lately, per_person, window),
                Reached::of(Limit::PersonDay, times(tries), per_day, day),
            )
        };
        let rule = Rule {
            horizon: day,
            check: &check,
            bounded: false,
            own_tries: false,
        };
        match self.count_on(now, &format!("person:{}", self.digest(person)), None, &rule) {
            Step::Counted(one) => Ok(Attempt {
                wait: Duration::ZERO,
                counted: vec![one],
                held: None,
            }),
            Step::Refused(reached) => Err(self.refused(reached, now)),
            Step::Full => {
                Err(self.refused(Reached::for_all_of(Limit::Person, now, window, false), now))
            }
        }
    }

    /// Lets one typed code of a pairing through for `person`, asking from `address`: each holds
    /// `per_person` (the person) and `per_address` (the address, when known) in a window. The
    /// person's id is taken as it is written, so two ids never share a budget.
    pub(crate) fn begin_code(
        &self,
        person: &str,
        address: Option<IpAddr>,
    ) -> Result<Attempt, Refused> {
        let now = (self.clock)();
        self.sweep(now);
        let window = self.limits.window();
        let person = secret::hash(person, Some(CODE_PERSON_DOMAIN));
        let mut budgets = vec![(
            format!("person:code:{}", &person[..32]),
            Limit::Person,
            count(self.limits.per_person),
            false,
        )];
        if let Some(address) = address {
            budgets.push((
                format!("addr:code:{}", addresses(address).0),
                Limit::Address,
                count(self.limits.per_address),
                true,
            ));
        }
        let mut counted = Vec::new();
        for (key, limit, most, own_tries) in budgets {
            let check = |tries: &[Tried]| Reached::of(limit, times(tries), most, window);
            let rule = Rule {
                horizon: window,
                check: &check,
                bounded: false,
                own_tries,
            };
            let reached = match self.count_on(now, &key, None, &rule) {
                Step::Counted(one) => {
                    counted.push(one);
                    continue;
                }
                Step::Refused(reached) => reached,
                Step::Full => Reached::for_all_of(limit, now, window, own_tries),
            };
            self.give_back(&counted);
            return Err(self.refused(reached, now));
        }
        Ok(Attempt {
            wait: Duration::ZERO,
            counted,
            held: None,
        })
    }

    /// The try was no failure: what it counted is taken back.
    pub fn succeeded(&self, attempt: Attempt) {
        self.give_back(&attempt.counted);
    }

    /// Nobody could judge the try (a directory down, a table that refused): it is taken back,
    /// so an outage costs nobody their budget.
    pub fn not_judged(&self, attempt: Attempt) {
        self.give_back(&attempt.counted);
    }

    /// Forgets what was counted against `person`'s later steps: an administrator's unlock.
    ///
    /// # Errors
    ///
    /// The shared table's, when it could not be cleared: the person may still be refused.
    pub fn clear_person(&self, person: &str) -> Result<(), SourceError> {
        let key = format!("person:{}", self.digest(person));
        self.local.remove(&key)?;
        if let Some(shared) = &self.shared {
            shared.remove(&key)?;
        }
        Ok(())
    }

    /// Forgets what was counted against the account of this name, from everywhere: an
    /// administrator's unlock. The failures any one address and any known device made at it no
    /// longer hold it, nor do they slow it.
    ///
    /// What an address, a network or the visitors of unknown address failed in all stays
    /// counted: an unlock gives nobody a new budget at other accounts. Reads the whole table.
    ///
    /// # Errors
    ///
    /// The shared table's, when it could not be cleared: the account may still be refused.
    pub fn clear_account(&self, name: &str) -> Result<(), SourceError> {
        let account = self.digest(name);
        Self::clear_account_in(&self.local, &account)?;
        match &self.shared {
            Some(shared) => Self::clear_account_in(&**shared, &account),
            None => Ok(()),
        }
    }

    fn clear_account_in(table: &dyn Table<Tries>, account: &str) -> Result<(), SourceError> {
        table.remove(&format!("all:{account}"))?;
        let its = |tried: &Tried| tried.account.as_deref() == Some(account);
        for record in table.load()?.records {
            if !record.tries.iter().any(its) {
                continue;
            }
            // A known device's record is this account's alone; any other keeps the try, no
            // longer as one at the account.
            let device = record.key.starts_with("device:");
            table.update_one(&record.key, &mut |current| {
                Ok(current.map(|record| Tries {
                    key: record.key.clone(),
                    tries: record
                        .tries
                        .iter()
                        .filter(|tried| !(device && its(tried)))
                        .cloned()
                        .map(|mut tried| {
                            if its(&tried) {
                                tried.account = None;
                            }
                            tried
                        })
                        .collect(),
                }))
            })?;
        }
        Ok(())
    }

    /// How many records this process holds, of every kind: those `records_most` bounds and
    /// those that come on top.
    pub fn records(&self) -> usize {
        self.local.len()
    }
}

#[cfg(test)]
mod tests;
