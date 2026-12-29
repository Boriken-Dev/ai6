//! How often a sign-in may be tried, asked before any account or directory is.
//!
//! The decisions are the kit's (`coqui_access_kit::throttle`): a try from an address at an
//! account, from a network, at an account from everywhere, from a device that has signed in as
//! the account, and at a later step of a person's sign-in. This module gives it what it leaves
//! to the host: a store shared by the gateways of one Registry, the keys that keep names and
//! device marks from being read or forged, the settings of `[login]`, and the cookie a device is
//! known by.
//!
//! **The store.** The tries are documents of the Registry, sealed under the relay key and named
//! by a keyed digest ([`RelayTable`]), one per address, network, account, device or person. A try
//! the Registry cannot count is counted in this gateway, so nothing is let by uncounted. A try
//! that is only read writes nothing, and what a guesser makes the Registry write is bounded by the
//! limits and by time, not by the number of tries (see [`SignInThrottle::begin`]).
//!
//! **Nobody keeps another person out.** Wrong tries from elsewhere use up the budgets of the
//! address, the network and, at worst, the account from everywhere; a browser that has signed in
//! as the account carries a device mark and has a budget of its own, which none of those touch.
//! The mark is never a factor and never a session: it gives a budget and nothing else.

use std::collections::HashMap;
use std::net::IpAddr;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use ai6::LoginTable;
use ai6::directorates::registry::factors::FactorChange;
use axum::http::{HeaderMap, HeaderName, HeaderValue, header::COOKIE};
use coqui_access::Person;
use coqui_access_kit::throttle::{
    Attempt, Device, Devices, Limit, Origin, Refused, Subject, Throttle, ThrottleLimits, Tries,
};
use coqui_access_kit::{Keyed, Revision, Snapshot, SourceError, Table, UpdateOne};
use guatiao_serde::{Presentation, Walked, from_deserializer};
use sha2::{Digest, Sha256};

use crate::forwarded::{Forwarding, ProxySecret, TrustedProxies, network};
use crate::relay::{Relay, RelayError};

/// The cookie that carries a device mark: the person it was made for, then the mark. Only the
/// sign-in routes read it, and it is never read as a session.
pub(crate) const DEVICE_COOKIE: &str = "__Secure-ai6_device";

/// The family of the requests that are no guesses: challenges asked for, factors begun.
const ASKED: &str = "throttle-asked";

/// The family of the ticket exchanges only begun, apart from [`ASKED`] so they cost nobody behind
/// the same address a passkey challenge.
const TICKETS_ASKED: &str = "throttle-ticket-asked";

/// The seconds over which requests that are no guesses are counted, attaches too.
pub(crate) const ASKED_WINDOW_S: u64 = 60;

/// The family of the generations of each person's device marks.
const GENERATIONS: &str = "device-generation";

/// What the names of tries are keyed under: a subkey of the relay key made for it.
const NAMES_LABEL: &str = "ai6 throttle names v1";

/// What the device marks are made under: a subkey of the relay key made for it.
const MARKS_LABEL: &str = "ai6 throttle device marks v1";

/// How password and key tries are counted, and where the address of a try is read. Every field
/// has a default that is safe for a gateway on the public internet.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LoginLimits {
    /// The kit's limits on tries: the window, what one address, network, account, device and
    /// person may fail, how tries slow and how many wait at once.
    pub tries: ThrottleLimits,
    /// How long a browser is known as the device of an account after a sign-in; zero marks none.
    pub device_lasts: Duration,
    /// A header the trusted reverse proxy sets to the client's address, such as
    /// `x-forwarded-for` (the last entry is used) or `x-real-ip`, believed only from `trusted_proxies`. The gateway listens on
    /// loopback behind that proxy, so without it every try comes from one address. Default none.
    pub address_header: Option<HeaderName>,
    /// The connections `address_header` is believed from; from any other the address is the
    /// connection's own. Default loopback.
    pub trusted_proxies: TrustedProxies,
    /// The proxy's secret, when one is configured (`[unex] proxy_secret`): `address_header` is then
    /// believed only from a request that carries it, whatever the connection. Default none.
    pub proxy_secret: Option<ProxySecret>,
    /// The longest an account name is told apart by; longer names count as one. Default 64.
    pub name_bytes: usize,
    /// How long a sign-in that has passed its first step waits for the next. Default five
    /// minutes.
    pub pending_seconds: Duration,
    /// Tries at the next step one waiting sign-in allows before it ends. Default 5.
    pub pending_tries: u32,
    /// How old a sign-in may be and still replace its person's second factor without a code from
    /// it. Default five minutes.
    pub enrol_fresh_seconds: Duration,
    /// The most certificate pins one account may hold, and the most certificate-field entries.
    /// Default 4.
    pub max_pins: usize,
    /// How many password checks run at once, how long one waits for a place, and the places kept
    /// for people the gateway knows: one bound for the whole process.
    pub checks: crate::hash_bound::Checks,
}

fn at_most_u32(value: u64) -> u32 {
    u32::try_from(value).unwrap_or(u32::MAX)
}

impl LoginLimits {
    /// Limits for a test: `per_address` wrong tries from one address and `per_account_all` at one
    /// account from everywhere, and the other counts out of the way.
    #[cfg(test)]
    pub(crate) fn tries(per_address: u32, per_account_all: u32) -> Self {
        let mut limits = Self::default();
        limits.tries.per_address = per_address;
        limits.tries.per_account_all = per_account_all;
        limits.tries.per_account = per_address.max(per_account_all);
        limits.tries.per_network = u32::MAX;
        limits.tries.per_device = u32::MAX;
        limits
    }

    /// The limits `[login]` names. `per_address` is the flat `login_tries_per_address` of the
    /// record, when it sets one.
    #[must_use]
    pub fn from_table(table: &LoginTable, per_address: Option<u32>) -> Self {
        let mut tries = ThrottleLimits::DEFAULT;
        tries.window_s = table.window.0.as_secs().max(1);
        if let Some(per_address) = per_address {
            tries.per_address = per_address;
        }
        tries.per_account = at_most_u32(table.per_account);
        tries.per_network = at_most_u32(table.per_network);
        tries.per_account_all = at_most_u32(table.per_account_all);
        tries.per_device = at_most_u32(table.per_device);
        tries.per_unknown = at_most_u32(table.per_unknown);
        tries.slow_after = at_most_u32(table.slow_after);
        tries.slow_s = table.slow.0.as_secs();
        tries.slow_most_s = table.slow_most.0.as_secs();
        tries.refusal_s = table.refusal.0.as_secs();
        tries.per_person = at_most_u32(table.per_person);
        tries.per_person_day = at_most_u32(table.per_person_day);
        tries.day_s = table.day.0.as_secs().max(tries.window_s);
        tries.held_most = at_most_u32(table.held_most);
        tries.records_most = at_most_u32(table.records_most);
        Self {
            tries,
            device_lasts: Duration::from_secs(table.device_days.saturating_mul(86_400)),
            address_header: None,
            trusted_proxies: TrustedProxies::default(),
            proxy_secret: None,
            name_bytes: table.name_bytes.or_max(),
            pending_seconds: table.pending_seconds.0,
            pending_tries: at_most_u32(table.pending_tries),
            enrol_fresh_seconds: table.enrol_fresh_seconds.0,
            max_pins: usize::try_from(table.max_pins).unwrap_or(usize::MAX),
            checks: crate::hash_bound::Checks::from_table(table),
        }
    }
}

impl Default for LoginLimits {
    fn default() -> Self {
        Self::from_table(&LoginTable::default(), None)
    }
}

/// Which budget a throttle keeps: the login routes', the resume route's, the attach routes', or
/// that of the tickets of single sign-on, which a computer sends by itself.
/// Each has a family of documents of its own, so one never spends another's tries.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Scope {
    Login,
    Resume,
    Attach,
    Ticket,
}

impl Scope {
    /// The family the scope's tries are kept under in the Registry.
    pub(crate) const fn family(self) -> &'static str {
        match self {
            Self::Login => "throttle-login",
            Self::Resume => "throttle-resume",
            Self::Attach => "throttle-attach",
            Self::Ticket => "throttle-ticket",
        }
    }

    /// The family of the scope's requests that are no guesses.
    const fn asked(self) -> &'static str {
        match self {
            Self::Ticket => TICKETS_ASKED,
            Self::Login | Self::Resume | Self::Attach => ASKED,
        }
    }
}

/// The families the gateway swept before the kit's throttle: the counts in them mean nothing
/// now, so the first gateway to start removes them.
pub(crate) const RETIRED_FAMILIES: [&str; 1] = ["login-tries"];

/// What a Registry failure says to the throttle: never the document.
fn unavailable(error: &RelayError) -> SourceError {
    tracing::debug!("the throttle's documents are not available: {error}");
    SourceError::unavailable("the Registry could not count the tries")
}

fn decode(text: &str) -> Option<Tries> {
    from_deserializer::<Tries, _>(
        &mut serde_json::Deserializer::from_str(text),
        Presentation::new(),
    )
    .ok()
}

fn encode(record: &Tries) -> Result<String, SourceError> {
    serde_json::to_string(&Walked::new(record, Presentation::new()))
        .map_err(|_| SourceError::invalid("a record of tries cannot be encoded"))
}

/// The tries of one scope as documents of the Registry, sealed under the relay key and named by a
/// keyed digest, so that a reader of the Registry learns no address and no name from them. With a
/// relay key that is not the others' every call says the table is not available, and the kit counts
/// in this gateway.
pub(crate) struct RelayTable {
    relay: Arc<Relay>,
    family: &'static str,
}

impl RelayTable {
    pub(crate) fn new(relay: Arc<Relay>, family: &'static str) -> Self {
        Self { relay, family }
    }

    fn name(&self, key: &str) -> Result<String, SourceError> {
        self.relay
            .doc_name(self.family, &[key])
            .map_err(|error| unavailable(&error))
    }
}

impl Table<Tries> for RelayTable {
    fn load(&self) -> Result<Snapshot<Tries>, SourceError> {
        let documents = self
            .relay
            .doc_list(self.family)
            .map_err(|error| unavailable(&error))?;
        let mut digest = Sha256::new();
        let mut records = Vec::with_capacity(documents.len());
        for (name, text) in &documents {
            digest.update(name.as_bytes());
            digest.update([0]);
            digest.update(text.as_bytes());
            digest.update([0]);
            if let Some(record) = decode(text) {
                records.push(record);
            }
        }
        let head: [u8; 8] = digest.finalize()[..8]
            .try_into()
            .map_err(|_| SourceError::invalid("a revision cannot be made"))?;
        Ok(Snapshot::new(
            Revision::new(u64::from_be_bytes(head)),
            records,
        ))
    }

    fn get(&self, key: &str) -> Result<Option<Tries>, SourceError> {
        let name = self.name(key)?;
        Ok(self
            .relay
            .doc_get(self.family, &name)
            .map_err(|error| unavailable(&error))?
            .and_then(|text| decode(&text)))
    }

    fn put(&self, record: Tries) -> Result<(), SourceError> {
        let text = encode(&record)?;
        let name = self.name(&record.key())?;
        self.relay
            .doc_update(self.family, &name, &mut |_| {
                Ok(FactorChange::Put(text.clone()))
            })
            .map_err(|error| unavailable(&error))
    }

    fn remove(&self, key: &str) -> Result<bool, SourceError> {
        let name = self.name(key)?;
        let mut found = false;
        self.relay
            .doc_update(self.family, &name, &mut |held| {
                found = held.is_some();
                Ok(if found {
                    FactorChange::Remove
                } else {
                    FactorChange::Keep
                })
            })
            .map_err(|error| unavailable(&error))?;
        Ok(found)
    }

    /// Reads the one document under `key` and writes it only when `make` puts something: a try
    /// that is refused, or a record that stays as it is, writes nothing. A plain read says so
    /// first, since a change takes the Registry's write lock even when it keeps what is there;
    /// one that is to be written is decided again under that lock.
    fn update_one(&self, key: &str, make: &mut UpdateOne<'_, Tries>) -> Result<(), SourceError> {
        let name = self.name(key)?;
        let held = self
            .relay
            .doc_get(self.family, &name)
            .map_err(|error| unavailable(&error))?;
        if make(held.as_deref().and_then(decode).as_ref())?.is_none() {
            return Ok(());
        }
        let mut refused: Option<SourceError> = None;
        self.relay
            .doc_update(self.family, &name, &mut |held| {
                refused = None;
                let current = held.and_then(decode);
                match make(current.as_ref()) {
                    Ok(Some(record)) => match encode(&record) {
                        Ok(text) => Ok(FactorChange::Put(text)),
                        Err(error) => {
                            refused = Some(error);
                            Ok(FactorChange::Keep)
                        }
                    },
                    Ok(None) => Ok(FactorChange::Keep),
                    Err(error) => {
                        refused = Some(error);
                        Ok(FactorChange::Keep)
                    }
                }
            })
            .map_err(|error| unavailable(&error))?;
        refused.map_or(Ok(()), Err)
    }

    fn remove_where(
        &self,
        condition: &mut dyn FnMut(&Tries) -> bool,
    ) -> Result<usize, SourceError> {
        let documents = self
            .relay
            .doc_list(self.family)
            .map_err(|error| unavailable(&error))?;
        let mut removed = 0;
        for (name, text) in documents {
            // An unreadable document is nobody's tries: it goes with the rest.
            let goes = decode(&text).is_none_or(|record| condition(&record));
            if !goes {
                continue;
            }
            // A document written again since it was read is not the one that was judged.
            self.relay
                .doc_update(self.family, &name, &mut |held| {
                    Ok(if held == Some(text.as_str()) {
                        removed += 1;
                        FactorChange::Remove
                    } else {
                        FactorChange::Keep
                    })
                })
                .map_err(|error| unavailable(&error))?;
        }
        Ok(removed)
    }
}

/// A try that was let through. It counts as a failure until it is settled: `succeeded` or
/// `not_judged` take it back, and one that is only dropped stays a failure.
#[must_use = "a try is a failure until it is said to have succeeded"]
pub(crate) struct Counted {
    attempt: Attempt,
    throttle: Arc<Throttle>,
}

impl Counted {
    /// How long to wait before asking the accounts: an account's failures from anywhere make each
    /// try slower.
    pub(crate) fn wait(&self) -> Duration {
        self.attempt.wait
    }

    /// The try was no failure: what it counted is taken back.
    pub(crate) async fn succeeded(self) {
        let Self { attempt, throttle } = self;
        let _ = tokio::task::spawn_blocking(move || throttle.succeeded(attempt)).await;
    }

    /// Nobody could judge the try (the directory, a provider or the Registry did not answer, or
    /// the sign-in it was counted at is gone): it is taken back, so an outage costs nobody their
    /// budget.
    pub(crate) async fn not_judged(self) {
        let Self { attempt, throttle } = self;
        let _ = tokio::task::spawn_blocking(move || throttle.not_judged(attempt)).await;
    }

    /// Settles by how the try ended: taken back when it succeeded or when what failed was the
    /// gateway's own (a server error, an unavailable store), and left a failure when it was
    /// refused.
    pub(crate) fn settle<T, E: Ended>(
        self,
        result: &Result<T, E>,
    ) -> impl std::future::Future<Output = ()> + Send + use<T, E> {
        // Read now, so that the future borrows nothing of the result.
        let ended = match result {
            Ok(_) => Some(true),
            Err(error) if error.is_the_gateways_own() => Some(false),
            Err(_) => None,
        };
        async move {
            match ended {
                Some(true) => self.succeeded().await,
                Some(false) => self.not_judged().await,
                None => {}
            }
        }
    }
}

/// How a request that was counted as a try ended without an answer.
pub(crate) trait Ended {
    /// Whether the gateway, a provider or the Registry failed, so that nothing was judged.
    fn is_the_gateways_own(&self) -> bool;
}

impl Ended for crate::ApiError {
    fn is_the_gateways_own(&self) -> bool {
        self.status.is_server_error()
    }
}

impl Ended for crate::access_admin::AdminError {
    fn is_the_gateways_own(&self) -> bool {
        matches!(self, Self::Api(error) if error.is_the_gateways_own())
    }
}

/// Whose try it is, owned so that it can be counted on a blocking thread.
enum Who {
    Account(String),
    /// A try that names no account: counted by its address alone.
    Address,
}

/// A throttle by `limits`, its records shared as `family` through the Registry `relay` reaches.
/// A gateway that holds no relay key can seal none, so it counts for itself, and an unlock there
/// has only its own counts to clear.
fn kept(limits: ThrottleLimits, family: &'static str, relay: Option<&Arc<Relay>>) -> Throttle {
    let Some((relay, key)) = relay.and_then(|relay| Some((relay, relay.subkey(NAMES_LABEL)?)))
    else {
        return Throttle::new(limits);
    };
    let throttle = match Throttle::new(limits).keyed(&key) {
        Ok(keyed) => keyed,
        Err(error) => {
            tracing::warn!("the sign-in counts keep names unkeyed: {error}");
            Throttle::new(limits)
        }
    };
    throttle.shared(Arc::new(RelayTable::new(Arc::clone(relay), family)))
}

/// The limits that refuse every new try of one kind, for as long as a refusal takes
/// (`[login] refusal`).
///
/// The kit counts a try against its address before it asks the account's count, and takes it back
/// when that refuses, which is two writes of the Registry for a try that nobody judges; and a try
/// refused for its address is a read. A flood is such a try each time, so what the counts said
/// last is remembered here and asked again by one try once it is over: a flood costs a few writes
/// a second at a gateway, however many tries it makes. An unlock at another gateway is seen as
/// soon.
struct Holds {
    lasts: Duration,
    standing: Mutex<HashMap<HeldFor, (Instant, Refused)>>,
}

/// What a refusal was for, with whether the try named an account: each has counts of its own.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
enum HeldFor {
    /// An account, from everywhere.
    Account(String),
    /// One address (an IPv6 /64), `None` for the unknown.
    Address(bool, Option<IpAddr>),
    /// One address at one account.
    AddressAt(Option<IpAddr>, String),
    /// An IPv6 /48 network.
    Network(bool, u128),
}

impl Holds {
    fn new(lasts: Duration) -> Self {
        Self {
            lasts,
            standing: Mutex::new(HashMap::new()),
        }
    }

    /// An account as the kit tells names apart.
    fn account(name: &str) -> String {
        name.trim().to_lowercase()
    }

    /// What a try may be held for. A known device of an account has a budget of its own, so a try
    /// from one is held for nothing here.
    fn keys(address: Option<IpAddr>, device: Option<&Device>, who: &Who) -> Vec<HeldFor> {
        if device.is_some() {
            return Vec::new();
        }
        let from = address.map(network);
        let named = matches!(who, Who::Account(_));
        let mut keys = vec![HeldFor::Address(named, from)];
        if let Who::Account(name) = who {
            let name = Self::account(name);
            keys.push(HeldFor::AddressAt(from, name.clone()));
            keys.push(HeldFor::Account(name));
        }
        if let Some(IpAddr::V6(v6)) = from {
            keys.push(HeldFor::Network(named, v6.to_bits() >> 80));
        }
        keys
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, HashMap<HeldFor, (Instant, Refused)>> {
        self.standing.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// The refusal that stands for one of `keys`. The first try after its end asks the counts
    /// again, and the rest are refused until that is answered.
    fn standing(&self, keys: &[HeldFor]) -> Option<Refused> {
        let now = Instant::now();
        let mut standing = self.lock();
        for key in keys {
            if let Some((until, refused)) = standing.get_mut(key) {
                if *until > now {
                    return Some(*refused);
                }
                *until = now + self.lasts;
            }
        }
        None
    }

    /// Remembers what the counts answered for `keys`.
    fn learn(&self, keys: &[HeldFor], refused: Option<Refused>) {
        let held = refused.and_then(|refused| {
            let key = keys.iter().find(|key| {
                matches!(
                    (refused.limit, key),
                    (Limit::AccountAll | Limit::Held, HeldFor::Account(_))
                        | (Limit::Address | Limit::Unknown, HeldFor::Address(..))
                        | (Limit::Account, HeldFor::AddressAt(..))
                        | (Limit::Network, HeldFor::Network(..))
                )
            })?;
            Some((key.clone(), refused))
        });
        let now = Instant::now();
        let mut standing = self.lock();
        for asked in keys {
            standing.remove(asked);
        }
        if let Some((key, refused)) = held {
            standing.retain(|_, (until, _)| *until + self.lasts > now);
            let lasts = self.lasts.min(refused.clears_in);
            standing.insert(key, (now + lasts, refused));
        }
    }

    /// Forgets what stands for `account`, from everywhere and from any one address.
    fn forget(&self, account: &str) {
        let account = Self::account(account);
        self.lock().retain(|key, _| match key {
            HeldFor::Account(held) | HeldFor::AddressAt(_, held) => *held != account,
            HeldFor::Address(..) | HeldFor::Network(..) => true,
        });
    }
}

/// The counts of one budget, and the rules for reading an address and a device mark with them.
pub(crate) struct SignInThrottle {
    throttle: Arc<Throttle>,
    /// Requests that are no guesses (see [`asked`](Self::asked)).
    asks: Arc<Throttle>,
    forwarding: Forwarding,
    /// What the counts refuse whoever asks, so a flood of it does not reach the Registry.
    holds: Holds,
    /// The settings all of it runs by, which a change of the record replaces with the throttle.
    login: LoginLimits,
    registry_wait: Option<Duration>,
    marks: Option<Marks>,
}

impl SignInThrottle {
    /// The counts of `scope`, shared through the Registry `relay` reaches when it holds a key.
    pub(crate) fn new(limits: &LoginLimits, scope: Scope, relay: Option<Arc<Relay>>) -> Self {
        let throttle = kept(limits.tries, scope.family(), relay.as_ref());
        let mut asked = limits.tries;
        asked.window_s = ASKED_WINDOW_S;
        let asks = kept(asked, scope.asked(), relay.as_ref());
        let registry_wait = relay
            .as_ref()
            .map(|relay| relay.limits().relay.registry_wait.0);
        let marks = (scope == Scope::Login)
            .then(|| Marks::new(limits, relay))
            .flatten();
        Self {
            throttle: Arc::new(throttle),
            asks: Arc::new(asks),
            forwarding: Forwarding::new(limits),
            holds: Holds::new(Duration::from_secs(limits.tries.refusal_s)),
            login: limits.clone(),
            registry_wait,
            marks,
        }
    }

    /// The `[login]` settings in force now.
    pub(crate) fn login(&self) -> &LoginLimits {
        &self.login
    }

    /// The address a request came from, for a sign-in policy (see [`Forwarding::address`]).
    pub(crate) fn address(
        &self,
        headers: &HeaderMap,
        connection: Option<std::net::SocketAddr>,
    ) -> Option<IpAddr> {
        self.forwarding.address(headers, connection)
    }

    /// What a request is counted against (see [`Forwarding::source`]).
    pub(crate) fn source(
        &self,
        headers: &HeaderMap,
        connection: Option<std::net::SocketAddr>,
    ) -> IpAddr {
        self.forwarding.source(headers, connection)
    }

    /// What a person is told to wait after a refusal. Where the limit is the person's own doing
    /// (their address, their own device, an account held off for how it was tried) it is when the
    /// kit says the limit clears, never less and at least a second. After a limit that counts
    /// other people's tries (the account from everywhere, a network, the unknown) or when the
    /// counts did not answer, it is the whole window, so the time shows nobody's tries.
    fn told(&self, refused: Option<&Refused>) -> Duration {
        let window = Duration::from_secs(self.login.tries.window_s.max(1));
        match refused {
            Some(refused)
                if matches!(refused.limit, Limit::Address | Limit::Device | Limit::Held) =>
            {
                refused.clears_in.max(Duration::from_secs(1))
            }
            _ => window,
        }
    }

    /// The name as it is counted: no longer than `name_bytes`, at a character boundary.
    fn cut<'a>(&self, name: &'a str) -> &'a str {
        let mut end = name.len().min(self.login.name_bytes);
        while !name.is_char_boundary(end) {
            end -= 1;
        }
        &name[..end]
    }

    /// Counts one try, on a blocking thread and for at most `registry_wait`, as the failure it is
    /// until it is settled.
    ///
    /// **What it costs the Registry.** A try that is let through writes one document for its
    /// address (and, for IPv6, one for its /48) and, naming an account, one for the account from
    /// everywhere; settling a try that was no failure writes the same ones again. A try refused for
    /// its address or its device reads one document and writes nothing; one refused for its account
    /// or its network counts at the address and is taken back, two writes. What refused it is then
    /// answered from [`Holds`] for the seconds of `refusal`, so neither is paid for each try of a
    /// flood. The tries let through are bounded by `per_address` for an address,
    /// `per_network` for a /48, `per_account_all` for an account and `records_most` documents in
    /// all, so a flood of any size writes at most about `3 × per_address` documents a window from
    /// one address (30 by default), and from many addresses no more than `3 × per_address` for
    /// each of the `records_most` addresses the throttle will keep: past that, new addresses share
    /// one record of `per_unknown` tries.
    ///
    /// # Errors
    ///
    /// How long to tell the person to wait, after the least time a refusal takes. A count that
    /// does not answer in time refuses too, as a Registry that hangs must not let tries through.
    async fn begin(
        &self,
        address: Option<IpAddr>,
        device: Option<Device>,
        who: Who,
    ) -> Result<Counted, Duration> {
        let holds = Holds::keys(address, device.as_ref(), &who);
        if let Some(refused) = self.holds.standing(&holds) {
            return Err(self.refuse(Some(refused)).await);
        }
        let throttle = Arc::clone(&self.throttle);
        let counted = self
            .counted_by(&self.throttle, move || {
                let mut origin = Origin::new(address);
                if let Some(device) = &device {
                    origin = origin.device(device);
                }
                let subject = match &who {
                    Who::Account(name) => Subject::Account(name),
                    Who::Address => Subject::Certificate,
                };
                throttle.begin(origin, subject)
            })
            .await;
        self.holds
            .learn(&holds, counted.as_ref().err().copied().flatten());
        match counted {
            Ok(counted) => Ok(counted),
            Err(refused) => Err(self.refuse(refused).await),
        }
    }

    /// Runs `work`, which counts a try on `throttle`, on a blocking thread and for at most
    /// `registry_wait`. The refusal, when there is one, is `None` where the counts did not answer.
    async fn counted_by(
        &self,
        throttle: &Arc<Throttle>,
        work: impl FnOnce() -> Result<Attempt, Refused> + Send + 'static,
    ) -> Result<Counted, Option<Refused>> {
        let throttle = Arc::clone(throttle);
        let mut work = tokio::task::spawn_blocking(work);
        let done = match self.registry_wait {
            Some(wait) => tokio::time::timeout(wait, &mut work).await.ok(),
            None => Some((&mut work).await),
        };
        match done {
            Some(Ok(Ok(attempt))) => Ok(Counted { attempt, throttle }),
            Some(Ok(Err(refused))) => Err(Some(refused)),
            Some(Err(_)) => Err(None),
            None => {
                tracing::warn!("a sign-in try was refused: the counts did not answer in time");
                // The count may still be written once the Registry answers. Nobody judged the
                // try, so it is taken back then.
                tokio::spawn(async move {
                    if let Ok(Ok(attempt)) = work.await {
                        Counted { attempt, throttle }.not_judged().await;
                    }
                });
                Err(None)
            }
        }
    }

    /// Takes the least time a refusal takes, and says how long to tell the person to wait.
    async fn refuse(&self, refused: Option<Refused>) -> Duration {
        if let Some(refused) = &refused {
            tracing::debug!(limit = ?refused.limit, "a sign-in try was held off");
            tokio::time::sleep(refused.answer_in).await;
        }
        self.told(refused.as_ref())
    }

    /// `None` for an address that is not known, so the unknown share one budget.
    fn known(source: IpAddr) -> Option<IpAddr> {
        (!source.is_unspecified()).then_some(source)
    }

    /// Counts a password (or key) try from `source` at the account `name`, from the `device` a
    /// mark names when there is one.
    ///
    /// # Errors
    ///
    /// How long to tell the person to wait.
    pub(crate) async fn password(
        &self,
        source: IpAddr,
        name: &str,
        device: Option<Device>,
    ) -> Result<Counted, Duration> {
        let name = self.cut(name).to_owned();
        self.begin(Self::known(source), device, Who::Account(name))
            .await
    }

    /// Counts a try at a later step of `person`'s sign-in, whoever it came from.
    ///
    /// # Errors
    ///
    /// How long to tell the person to wait.
    pub(crate) async fn step(&self, person: &str) -> Result<Counted, Duration> {
        let throttle = Arc::clone(&self.throttle);
        let person = person.to_owned();
        match self
            .counted_by(&self.throttle, move || throttle.begin_step(&person))
            .await
        {
            Ok(counted) => Ok(counted),
            Err(refused) => Err(self.refuse(refused).await),
        }
    }

    /// Counts a request that names a sign-in by a secret (a waiting sign-in's token, a passkey's
    /// answer) against its address. The caller settles it: naming one that stands is no failure,
    /// so many people behind one address sign in without using up its tries.
    ///
    /// # Errors
    ///
    /// How long to tell the person to wait.
    pub(crate) async fn probe(&self, source: IpAddr) -> Result<Counted, Duration> {
        self.begin(Self::known(source), None, Who::Address).await
    }

    /// [`probe`](Self::probe) for a request that was refused already, which stays a failure.
    /// `Some(wait)` when it is one too many.
    pub(crate) async fn counted_address(&self, source: IpAddr) -> Option<Duration> {
        self.probe(source).await.err()
    }

    /// Counts a request that is no guess and that nobody judges, but makes the gateway store
    /// something: a passkey challenge or a ticket exchange begun (no `person` yet), or a factor
    /// or passkey a signed-in `person` begins to set up. As many a minute as may fail in a
    /// window; the count stands whatever comes of it. `Some(wait)` when it is one too many.
    pub(crate) async fn asked(&self, source: IpAddr, person: Option<&str>) -> Option<Duration> {
        let throttle = Arc::clone(&self.asks);
        let address = Self::known(source);
        let person = person.map(str::to_owned);
        let counted = self
            .counted_by(&self.asks, move || {
                let subject = person.as_deref().map_or(Subject::Passkey, Subject::Account);
                throttle.begin(Origin::new(address), subject)
            })
            .await;
        match counted {
            Ok(_) => None,
            Err(refused) => {
                let wait = self.refuse(refused).await;
                Some(wait.min(Duration::from_secs(ASKED_WINDOW_S)))
            }
        }
    }

    /// Counts a try from `source` at a signed-in person's own account (a factor set up, a passkey
    /// changed), to be settled by how the request ends.
    ///
    /// # Errors
    ///
    /// How long to tell the person to wait.
    pub(crate) async fn own(&self, source: IpAddr, person: &str) -> Result<Counted, Duration> {
        let counted = self.password(source, person, None).await?;
        tokio::time::sleep(counted.wait()).await;
        Ok(counted)
    }

    /// Counts a try at a later step of `person`'s sign-in that nobody settles.
    pub(crate) async fn counted_name(&self, person: &str) -> Option<Duration> {
        self.step(person).await.err()
    }

    /// The same as [`counted_address`](Self::counted_address), for a caller that is not async.
    pub(crate) fn tried_address(&self, source: IpAddr) -> Option<Duration> {
        match self
            .throttle
            .begin(Origin::new(Self::known(source)), Subject::Certificate)
        {
            Ok(attempt) => {
                drop(attempt);
                None
            }
            Err(refused) => Some(self.told(Some(&refused))),
        }
    }

    /// The device `headers` carry a mark of, for a try at the account `name`.
    pub(crate) async fn device(&self, headers: &HeaderMap, name: &str) -> Option<Device> {
        let marks = self.marks.as_ref()?;
        let (person, mark) = device_cookie(headers)?;
        let generation = marks.generation(&person).await?;
        marks
            .devices
            .known(&mark, self.cut(name), generation, unix_now())
    }

    /// The cookie that marks the browser of `person`'s sign-in as their device; `None` when marks
    /// are off or the Registry does not say which generation of the account stands.
    pub(crate) async fn mark(&self, person: &Person) -> Option<HeaderValue> {
        let marks = self.marks.as_ref()?;
        let generation = marks.generation(&person.id).await?;
        let mark = marks
            .devices
            .mark(self.cut(&person.name), generation, unix_now());
        let value = format!(
            "{}.{mark}",
            data_encoding::BASE64URL_NOPAD.encode(person.id.as_bytes())
        );
        HeaderValue::from_str(&format!(
            "{DEVICE_COOKIE}={value}; Path=/v1/auth; HttpOnly; Secure; SameSite=Strict; \
             Max-Age={}",
            marks.lasts.as_secs()
        ))
        .ok()
    }

    /// Drops every mark of `person`'s: a password change, a sign-out everywhere and a removed
    /// account each call it, and a mark made before is nobody's from then on.
    pub(crate) async fn forget_devices(&self, person: &str) {
        if let Some(marks) = &self.marks {
            marks.bump(person).await;
        }
    }

    /// An administrator's unlock of `account`: what was counted against it from everywhere goes,
    /// and what was counted against `person`'s later steps. What one address or one device counted
    /// against it stays, and ends with the window.
    ///
    /// # Errors
    ///
    /// When the counts could not be cleared (the Registry could not be written): the account may
    /// still be held off at another gateway.
    pub(crate) async fn unlock(&self, account: &str, person: Option<&str>) -> Result<(), String> {
        self.holds.forget(self.cut(account));
        let throttle = Arc::clone(&self.throttle);
        let account = self.cut(account).to_owned();
        let person = person.map(str::to_owned);
        tokio::task::spawn_blocking(move || {
            if let Some(person) = &person {
                throttle
                    .clear_person(person)
                    .map_err(|error| error.to_string())?;
            }
            throttle
                .clear_account(&account)
                .map_err(|error| error.to_string())
        })
        .await
        .map_err(|_| "the unlock did not finish".to_owned())?
    }
}

fn unix_now() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .ok()
        .and_then(|elapsed| i64::try_from(elapsed.as_secs()).ok())
        .unwrap_or_default()
}

/// The person and the mark the one device cookie of the request holds. Two of the name count as
/// none, since which is the person's cannot be told.
fn device_cookie(headers: &HeaderMap) -> Option<(String, String)> {
    let mut named = headers
        .get_all(COOKIE)
        .iter()
        .filter_map(|value| value.to_str().ok())
        .flat_map(|cookie| cookie.split(';'))
        .filter_map(|part| part.trim().split_once('='))
        .filter(|(name, _)| *name == DEVICE_COOKIE)
        .map(|(_, value)| value);
    let only = named.next()?;
    if named.next().is_some() {
        return None;
    }
    let (person, mark) = only.split_once('.')?;
    let person = data_encoding::BASE64URL_NOPAD
        .decode(person.as_bytes())
        .ok()?;
    Some((String::from_utf8(person).ok()?, mark.to_owned()))
}

/// The device marks of one gateway: the kit's [`Devices`] under a key of the relay key's, and the
/// generation of each person's marks, which a password change, a sign-out everywhere and a removed
/// account raise.
struct Marks {
    devices: Devices,
    lasts: Duration,
    relay: Option<Arc<Relay>>,
    /// The generations of a gateway that has no Registry to keep them in.
    local: Mutex<HashMap<String, u64>>,
}

impl Marks {
    fn new(limits: &LoginLimits, relay: Option<Arc<Relay>>) -> Option<Self> {
        if limits.device_lasts.is_zero() {
            return None;
        }
        let key = relay
            .as_ref()
            .and_then(|relay| relay.subkey(MARKS_LABEL))
            .or_else(random_key)?;
        let devices = Devices::new(&key, limits.device_lasts).ok()?;
        Some(Self {
            devices,
            lasts: limits.device_lasts,
            relay,
            local: Mutex::new(HashMap::new()),
        })
    }

    /// The generation `person`'s marks stand at; `None` when the Registry does not say, and no
    /// mark is then known.
    async fn generation(&self, person: &str) -> Option<u64> {
        let Some(relay) = self.relay.as_ref().filter(|relay| relay.shares()) else {
            let held = self.local.lock().unwrap_or_else(PoisonError::into_inner);
            return Some(held.get(person).copied().unwrap_or_default());
        };
        let person = person.to_owned();
        let read = relay
            .within_wait(move |relay| {
                let name = relay.doc_name(GENERATIONS, &[&person])?;
                relay.doc_get(GENERATIONS, &name)
            })
            .await;
        match read {
            Ok(held) => Some(
                held.and_then(|text| text.parse::<u64>().ok())
                    .unwrap_or_default(),
            ),
            Err(error) => {
                tracing::warn!("a device mark is not known: the Registry cannot say: {error}");
                None
            }
        }
    }

    /// Raises `person`'s generation, so every mark made before is nobody's.
    async fn bump(&self, person: &str) {
        let Some(relay) = self.relay.as_ref().filter(|relay| relay.shares()) else {
            let mut held = self.local.lock().unwrap_or_else(PoisonError::into_inner);
            let next = held.get(person).copied().unwrap_or_default() + 1;
            held.insert(person.to_owned(), next);
            return;
        };
        let person = person.to_owned();
        let bumped = relay
            .within_wait(move |relay| {
                let name = relay.doc_name(GENERATIONS, &[&person])?;
                // Never back to a number a removed record held: at least the time.
                let floor = u64::try_from(unix_now()).unwrap_or_default();
                relay.doc_update(GENERATIONS, &name, &mut |held| {
                    let before = held
                        .and_then(|text| text.parse::<u64>().ok())
                        .unwrap_or_default();
                    Ok(FactorChange::Put(
                        before.saturating_add(1).max(floor).to_string(),
                    ))
                })
            })
            .await;
        if let Err(error) = bumped {
            tracing::error!("a person's device marks were not dropped: the Registry says {error}");
        }
    }
}

fn random_key() -> Option<[u8; 32]> {
    use ring::rand::SecureRandom as _;
    let mut key = [0u8; 32];
    ring::rand::SystemRandom::new().fill(&mut key).ok()?;
    Some(key)
}

/// What a notice says of the keys of `[login]` that no longer count anything: those whose value
/// is not the default they carried. `None` when none was set.
#[must_use]
pub fn retired_keys_notice(table: &LoginTable, per_name: Option<u32>) -> Option<String> {
    let defaults = LoginTable::default();
    let mut named = Vec::new();
    if per_name.is_some() {
        named.push(
            "login_tries_per_name (a name's tries from everywhere are `[login] per_account_all`, \
             and one address's at one account `[login] per_account`)",
        );
    }
    if table.address_window != defaults.address_window {
        named.push("[login] address_window (every try is counted over `[login] window`)");
    }
    if table.name_window != defaults.name_window {
        named.push("[login] name_window (every try is counted over `[login] window`)");
    }
    if table.forget_every != defaults.forget_every {
        named.push("[login] forget_every (what is old is swept by the clock)");
    }
    (!named.is_empty()).then(|| {
        format!(
            "the sign-in counts no longer use: {}; they are read and ignored",
            named.join("; ")
        )
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ip(text: &str) -> IpAddr {
        text.parse().unwrap()
    }

    #[tokio::test]
    async fn a_person_is_told_when_their_own_limit_clears_and_the_window_after_other_peoples() {
        // One address's own tries: told when they clear, which has begun to run.
        let own = SignInThrottle::new(&LoginLimits::tries(1, 100), Scope::Login, None);
        let first = own.password(ip("198.51.100.1"), "ana", None).await.unwrap();
        drop(first);
        tokio::time::sleep(Duration::from_secs(3)).await;
        let wait = own
            .password(ip("198.51.100.1"), "ana", None)
            .await
            .err()
            .expect("the second try is refused");
        assert!(
            wait >= Duration::from_secs(1) && wait <= Duration::from_secs(897),
            "{wait:?}"
        );
        // An account's tries from everywhere are other people's: the whole window, whenever.
        let others = SignInThrottle::new(&LoginLimits::tries(100, 1), Scope::Login, None);
        let first = others
            .password(ip("198.51.100.1"), "ana", None)
            .await
            .unwrap();
        drop(first);
        tokio::time::sleep(Duration::from_secs(3)).await;
        let wait = others
            .password(ip("198.51.100.2"), "ana", None)
            .await
            .err()
            .expect("the account is held off");
        assert_eq!(wait, Duration::from_secs(900));
    }

    #[tokio::test]
    async fn an_unlock_clears_an_accounts_tries_from_everywhere() {
        let guard = SignInThrottle::new(&LoginLimits::tries(100, 1), Scope::Login, None);
        let first = guard
            .password(ip("198.51.100.1"), "ana", None)
            .await
            .unwrap();
        drop(first);
        assert!(
            guard
                .password(ip("198.51.100.2"), "Ana ", None)
                .await
                .is_err()
        );
        guard.unlock("ana", None).await.unwrap();
        let again = guard
            .password(ip("198.51.100.3"), "ana", None)
            .await
            .unwrap();
        drop(again);
    }

    #[test]
    fn the_records_defaults_are_the_kits_defaults() {
        let defaults = LoginLimits::default();
        let kit = ThrottleLimits::DEFAULT;
        let own = defaults.tries;
        assert_eq!(own.window_s, kit.window_s);
        assert_eq!(own.per_account, kit.per_account);
        assert_eq!(own.per_address, kit.per_address);
        assert_eq!(own.per_network, kit.per_network);
        assert_eq!(own.per_account_all, kit.per_account_all);
        assert_eq!(own.per_device, kit.per_device);
        assert_eq!(own.per_unknown, kit.per_unknown);
        assert_eq!(own.slow_after, kit.slow_after);
        assert_eq!(own.slow_s, kit.slow_s);
        assert_eq!(own.slow_most_s, kit.slow_most_s);
        assert_eq!(own.refusal_s, kit.refusal_s);
        assert_eq!(own.per_person, kit.per_person);
        assert_eq!(own.per_person_day, kit.per_person_day);
        assert_eq!(own.day_s, kit.day_s);
        assert_eq!(own.held_most, kit.held_most);
        assert_eq!(own.records_most, kit.records_most);
    }

    #[test]
    fn the_flat_address_key_of_the_record_sets_the_tries_of_an_address() {
        let table = LoginTable::default();
        assert_eq!(
            LoginLimits::from_table(&table, Some(7)).tries.per_address,
            7
        );
        assert_eq!(
            LoginLimits::from_table(&table, None).tries.per_address,
            ThrottleLimits::DEFAULT.per_address
        );
    }

    #[test]
    fn retired_keys_are_named_only_when_a_record_set_them() {
        let table = LoginTable::default();
        assert!(retired_keys_notice(&table, None).is_none());
        let notice = retired_keys_notice(&table, Some(5)).unwrap();
        assert!(notice.contains("login_tries_per_name"), "{notice}");
        let mut old = LoginTable::default();
        old.name_window = ai6::Seconds::new(1);
        old.forget_every = 1;
        let notice = retired_keys_notice(&old, None).unwrap();
        assert!(notice.contains("name_window"), "{notice}");
        assert!(notice.contains("forget_every"), "{notice}");
        assert!(!notice.contains("address_window"), "{notice}");
    }

    #[test]
    fn a_device_cookie_names_a_person_and_a_mark_and_two_name_none() {
        let mut headers = HeaderMap::new();
        let person = data_encoding::BASE64URL_NOPAD.encode(b"alice-id");
        headers.append(
            COOKIE,
            HeaderValue::from_str(&format!("a=b; {DEVICE_COOKIE}={person}.mark")).unwrap(),
        );
        assert_eq!(
            device_cookie(&headers),
            Some(("alice-id".to_owned(), "mark".to_owned()))
        );
        headers.append(
            COOKIE,
            HeaderValue::from_str(&format!("{DEVICE_COOKIE}={person}.other")).unwrap(),
        );
        assert_eq!(device_cookie(&headers), None);
    }
}
