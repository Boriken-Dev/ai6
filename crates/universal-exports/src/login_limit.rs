//! How often a password or key may be tried at the login route.
//!
//! A secret is only as strong as the number of guesses allowed against it, whoever checks it.
//! Before an authenticator is asked anything, a try is counted twice: against the address it
//! came from and against the account name it is for. A try past either count is refused
//! without being judged, the right secret along with the wrong ones, and the caller is told
//! how long to wait.
//!
//! The counts above are one gateway's. A gateway that shares a Registry with others also counts
//! each try its own counts admit in the Registry (`login-tries/<digest>`, one document per address
//! and one per name, sealed under the relay key), against the same limits, so the budget is the
//! site's and not each process's. A Registry that cannot be written refuses the try.

use std::io;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};
use std::num::NonZeroU32;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use ai6::UnexRelayLimits;
use ai6::directorates::registry::backend::RegistryBackend;
use ai6::directorates::registry::factors::FactorChange;
use axum::http::{HeaderMap, HeaderName};
use governor::clock::{Clock, DefaultClock};
use governor::middleware::NoOpMiddleware;
use governor::state::keyed::DashMapStateStore;
use governor::{Quota, RateLimiter};
use serde::{Deserialize, Serialize};

use crate::forwarded::{ProxySecret, TrustedProxies, unmapped};
use crate::relay::{Driver, Relay, RelayError};

/// The family of the Registry's counts of tries.
pub(crate) const TRIES_FAMILY: &str = "login-tries";

/// One address's or one name's tries in the window that began at `window_start`.
#[derive(Serialize, Deserialize)]
struct TriesDoc {
    count: u32,
    window_start: f64,
    /// When the window ends and the count with it.
    expires: f64,
}

/// A document that lapses: what the sweep reads of every family it keeps, whatever else the
/// document says. `expires` is on the Registry's clock.
#[derive(Deserialize)]
struct Lapsing {
    expires: f64,
}

/// Counts one try in the Registry against `tries` in `window`, as one step: `Some(wait)` when the
/// window already holds `tries` and the try is one too many.
fn count_shared(
    relay: &Relay,
    key: &str,
    tries: u32,
    window: Duration,
) -> Result<Option<Duration>, RelayError> {
    let mut refusal = None;
    // The window and the wait are the Registry's, read in the same step, so gateways whose own
    // clocks differ agree on both.
    relay.doc_update_timed(TRIES_FAMILY, key, &mut |held, now| {
        refusal = None;
        let standing = held
            .and_then(|text| serde_json::from_str::<TriesDoc>(text).ok())
            .filter(|doc| doc.expires > now);
        let doc = match standing {
            Some(doc) if doc.count >= tries => {
                refusal = Some(Duration::from_secs_f64((doc.expires - now).max(0.0)));
                return Ok(FactorChange::Keep);
            }
            Some(doc) => TriesDoc {
                count: doc.count + 1,
                ..doc
            },
            None => TriesDoc {
                count: 1,
                window_start: now,
                expires: now + window.as_secs_f64(),
            },
        };
        serde_json::to_string(&doc)
            .map(FactorChange::Put)
            .map_err(io::Error::other)
    })?;
    Ok(refusal)
}

/// Removes, at each `resync`, the documents of the families it keeps whose `expires` has passed by
/// more than `presence_ttl` on the Registry's clock (counts of tries, proof nonces, Cable claims and
/// notes of links), and those that do not open (left under another key, or damaged), once this
/// gateway's key is checked against the Registry's so a gateway with the wrong key removes nothing.
pub(crate) struct Sweep {
    due: Mutex<Option<Instant>>,
    relay: std::sync::Weak<Relay>,
}

impl Sweep {
    /// The families this sweep keeps.
    const FAMILIES: [&'static str; 4] = [
        TRIES_FAMILY,
        crate::station_auth::PROOF_FAMILY,
        crate::liaison::CARRY_FAMILY,
        crate::liaison::LINK_FAMILY,
    ];

    pub(crate) fn start(relay: &Arc<Relay>) {
        relay.attach(Arc::new(Self {
            due: Mutex::new(None),
            relay: Arc::downgrade(relay),
        }));
    }
}

impl Driver for Sweep {
    fn every(&self, limits: &UnexRelayLimits) -> Duration {
        limits.resync.0
    }

    fn due(&self) -> &Mutex<Option<Instant>> {
        &self.due
    }

    fn wants(&self, _heads: Option<&ai6::RelayHeads>) -> bool {
        false
    }

    fn poll(&self, _registry: &dyn RegistryBackend, _page: usize) -> io::Result<bool> {
        Ok(false)
    }

    fn resync(&self, registry: &dyn RegistryBackend) -> io::Result<()> {
        let Some(relay) = self.relay.upgrade() else {
            return Ok(());
        };
        if !relay.shares() || relay.check_key().is_err() || !relay.key_verified() {
            return Ok(());
        }
        let now = registry.store_now()?;
        let margin = relay.limits().relay.presence_ttl.0.as_secs_f64();
        for family in Self::FAMILIES {
            let mut gone = std::collections::HashMap::new();
            for (key, text) in registry.factor_documents(family)? {
                let lapsed = relay
                    .open_doc(family, &key, &text)
                    .and_then(|plain| serde_json::from_str::<Lapsing>(&plain).ok())
                    .is_none_or(|doc| doc.expires + margin < now);
                if lapsed {
                    gone.insert(key, text);
                }
            }
            if !gone.is_empty() {
                // A document written again since it was read is not the one that was judged.
                registry.factor_retain(family, &mut |key, text| {
                    gone.get(key).is_none_or(|judged| judged != text)
                })?;
            }
        }
        Ok(())
    }
}

/// How many password or key tries the login route allows, and where it finds the address a
/// try came from. Every field has a default that is safe for a gateway on the public
/// internet; raise a count for an office behind one address.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LoginLimits {
    /// Tries a minute from one address (an IPv6 address counts as its /64 network). Default 5.
    pub per_address: NonZeroU32,
    /// Tries in ten minutes for one account name, from anywhere. Default 10.
    pub per_name: NonZeroU32,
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
    /// Every this many checks, the counts of addresses and names gone quiet are dropped, at
    /// least 1. Default 256.
    pub forget_every: u32,
    /// How long a try from one address is counted. Default one minute.
    pub address_window: Duration,
    /// How long a try for one account name is counted. Default ten minutes.
    pub name_window: Duration,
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
}

impl Default for LoginLimits {
    fn default() -> Self {
        let table = ai6::LoginTable::default();
        Self {
            per_address: NonZeroU32::new(5).unwrap_or(NonZeroU32::MIN),
            per_name: NonZeroU32::new(10).unwrap_or(NonZeroU32::MIN),
            address_header: None,
            trusted_proxies: TrustedProxies::default(),
            proxy_secret: None,
            name_bytes: table.name_bytes.or_max(),
            forget_every: u32::try_from(table.forget_every).unwrap_or(u32::MAX),
            address_window: table.address_window.0,
            name_window: table.name_window.0,
            pending_seconds: table.pending_seconds.0,
            pending_tries: u32::try_from(table.pending_tries).unwrap_or(u32::MAX),
            enrol_fresh_seconds: table.enrol_fresh_seconds.0,
            max_pins: usize::try_from(table.max_pins).unwrap_or(usize::MAX),
        }
    }
}

type Counted<K> = RateLimiter<K, DashMapStateStore<K>, DefaultClock, NoOpMiddleware>;

/// The counts of tries kept by a gateway.
pub(crate) struct LoginGuard {
    clock: DefaultClock,
    addresses: Counted<IpAddr>,
    names: Counted<String>,
    address_header: Option<HeaderName>,
    trusted_proxies: TrustedProxies,
    proxy_secret: Option<ProxySecret>,
    checks: AtomicU32,
    name_bytes: usize,
    forget_every: u32,
    /// What the Registry counts beside this gateway's own, when it shares one.
    site: Option<Site>,
    per_address: NonZeroU32,
    per_name: NonZeroU32,
    address_window: Duration,
    name_window: Duration,
}

/// The Registry's end of a guard: the relay it counts through, and which budget it is, so the
/// login and resume routes do not spend each other's tries.
struct Site {
    relay: Arc<Relay>,
    scope: &'static str,
}

impl LoginGuard {
    /// Counts the tries this guard admits in the Registry `relay` reaches too, as the budget
    /// named `scope`.
    #[must_use]
    pub(crate) fn at_site(mut self, relay: Option<Arc<Relay>>, scope: &'static str) -> Self {
        self.site = relay.map(|relay| Site { relay, scope });
        self
    }

    pub(crate) fn new(limits: &LoginLimits) -> Self {
        let clock = DefaultClock::default();
        Self {
            site: None,
            per_address: limits.per_address,
            per_name: limits.per_name,
            address_window: limits.address_window,
            name_window: limits.name_window,
            addresses: RateLimiter::dashmap_with_clock(
                quota(limits.address_window, limits.per_address),
                clock.clone(),
            ),
            names: RateLimiter::dashmap_with_clock(
                quota(limits.name_window, limits.per_name),
                clock.clone(),
            ),
            clock,
            address_header: limits.address_header.clone(),
            trusted_proxies: limits.trusted_proxies.clone(),
            proxy_secret: limits.proxy_secret.clone(),
            checks: AtomicU32::new(0),
            name_bytes: limits.name_bytes,
            forget_every: limits.forget_every.max(1),
        }
    }

    /// Whether the address header of this request is believed: the connection is a trusted proxy
    /// (or has no socket address) and, where a proxy secret is configured, the request carries it.
    fn believes(&self, headers: &HeaderMap, connection: Option<SocketAddr>) -> bool {
        self.trusted_proxies.trusts(connection)
            && self
                .proxy_secret
                .as_ref()
                .is_none_or(|secret| secret.sent_in(headers))
    }

    /// The address the proxy says the client has: only from a request that is believed (see
    /// `believes`), and then by the walk of `TrustedProxies::client`. From any other request a
    /// header is ignored, and noted once per address.
    fn forwarded(&self, headers: &HeaderMap, connection: Option<SocketAddr>) -> Option<IpAddr> {
        let name = self.address_header.as_ref()?;
        if !self.believes(headers, connection) {
            if let Some(peer) = connection.filter(|_| headers.contains_key(name)) {
                let why = if self.trusted_proxies.trusts(connection) {
                    "it does not carry the proxy secret"
                } else {
                    "it is not in unex.trusted_proxies"
                };
                self.trusted_proxies.note_untrusted(peer.ip(), name, why);
            }
            return None;
        }
        self.trusted_proxies.client(headers, name)
    }

    /// The address a request came from, for a sign-in policy: with a header configured and the
    /// connection a trusted proxy, what the header says (none when it says nothing readable);
    /// from any other connection, and with no header configured, the connection's own. An
    /// IPv4-mapped IPv6 address is the IPv4 address.
    pub(crate) fn address(
        &self,
        headers: &HeaderMap,
        connection: Option<SocketAddr>,
    ) -> Option<IpAddr> {
        let proxied = self.forwarded(headers, connection);
        let found = if self.address_header.is_some() && self.believes(headers, connection) {
            proxied
        } else {
            connection.map(|address| address.ip())
        };
        found.map(unmapped)
    }

    /// What a request is counted against: the client the proxy names, else the connection's
    /// address, else a single shared bucket for the unknown.
    pub(crate) fn source(&self, headers: &HeaderMap, connection: Option<SocketAddr>) -> IpAddr {
        self.forwarded(headers, connection)
            .or_else(|| connection.map(|address| address.ip()))
            .map(unmapped)
            .unwrap_or(IpAddr::V4(Ipv4Addr::UNSPECIFIED))
    }

    /// Counts a try from `source` for `name`. `Some(wait)` when it is one too many, and it is
    /// then not to be judged.
    pub(crate) fn tried(&self, source: IpAddr, name: &str) -> Option<Duration> {
        if self.checks.fetch_add(1, Ordering::Relaxed) % self.forget_every == self.forget_every - 1
        {
            self.forget();
        }
        let now = self.clock.now();
        if let Err(refused) = self.addresses.check_key(&network(source)) {
            return Some(refused.wait_time_from(now));
        }
        // Counted only for a try the address was allowed, so an address held off cannot use
        // up a name's tries.
        let refused = self.names.check_key(&called(name, self.name_bytes)).err()?;
        Some(refused.wait_time_from(now))
    }

    /// Counts a try for the account `name` alone, whatever address it came from: a try already
    /// counted against its address. `Some(wait)` when it is one too many.
    pub(crate) fn tried_name(&self, name: &str) -> Option<Duration> {
        if self.checks.fetch_add(1, Ordering::Relaxed) % self.forget_every == self.forget_every - 1
        {
            self.forget();
        }
        let now = self.clock.now();
        let refused = self.names.check_key(&called(name, self.name_bytes)).err()?;
        Some(refused.wait_time_from(now))
    }

    /// Counts a try from `source` that names no account, so no account pays for it. `Some(wait)`
    /// when it is one too many.
    pub(crate) fn tried_address(&self, source: IpAddr) -> Option<Duration> {
        if self.checks.fetch_add(1, Ordering::Relaxed) % self.forget_every == self.forget_every - 1
        {
            self.forget();
        }
        let now = self.clock.now();
        let refused = self.addresses.check_key(&network(source)).err()?;
        Some(refused.wait_time_from(now))
    }

    /// [`tried`](Self::tried), and then the Registry's count when this gateway's own admits the
    /// try: `Some(wait)` when either refuses.
    pub(crate) async fn counted(&self, source: IpAddr, name: &str) -> Option<Duration> {
        if let Some(wait) = self.tried(source, name) {
            return Some(wait);
        }
        self.counted_at_site(Some(source), Some(name)).await
    }

    /// [`tried_name`](Self::tried_name), and then the Registry's count.
    pub(crate) async fn counted_name(&self, name: &str) -> Option<Duration> {
        if let Some(wait) = self.tried_name(name) {
            return Some(wait);
        }
        self.counted_at_site(None, Some(name)).await
    }

    /// [`tried_address`](Self::tried_address), and then the Registry's count.
    pub(crate) async fn counted_address(&self, source: IpAddr) -> Option<Duration> {
        if let Some(wait) = self.tried_address(source) {
            return Some(wait);
        }
        self.counted_at_site(Some(source), None).await
    }

    /// Counts a try this gateway admitted in the Registry, the address first so a held-off
    /// address cannot use up a name's tries. `None` when it is within the site's budget, or when
    /// there is no site to count at (no Registry, or no relay key: the gateway counts for itself).
    /// A Registry that cannot be written refuses the try, waiting as long as one try takes to
    /// come back under the limits.
    async fn counted_at_site(
        &self,
        source: Option<IpAddr>,
        name: Option<&str>,
    ) -> Option<Duration> {
        let site = self.site.as_ref()?;
        if !site.relay.shares() {
            return None;
        }
        let scope = site.scope;
        let mut budgets = Vec::new();
        if let Some(source) = source {
            budgets.push((
                [scope, "address", &network(source).to_string()].map(str::to_owned),
                self.per_address.get(),
                self.address_window,
            ));
        }
        if let Some(name) = name {
            budgets.push((
                [scope, "name", &called(name, self.name_bytes)].map(str::to_owned),
                self.per_name.get(),
                self.name_window,
            ));
        }
        let counted = site
            .relay
            .within_wait(move |relay| {
                for (parts, tries, window) in budgets {
                    let key = relay.doc_name(
                        TRIES_FAMILY,
                        &parts.iter().map(String::as_str).collect::<Vec<_>>(),
                    )?;
                    if let Some(wait) = count_shared(relay, &key, tries, window)? {
                        return Ok(Some(wait));
                    }
                }
                Ok::<_, RelayError>(None)
            })
            .await;
        match counted {
            Ok(refusal) => refusal,
            Err(error) => {
                tracing::warn!("a login try was refused: the Registry cannot count it: {error}");
                Some((self.address_window / self.per_address.get()).max(Duration::from_secs(1)))
            }
        }
    }

    fn forget(&self) {
        self.addresses.retain_recent();
        self.addresses.shrink_to_fit();
        self.names.retain_recent();
        self.names.shrink_to_fit();
    }
}

/// `tries` allowed in `window`, all of them at once or spread evenly.
fn quota(window: Duration, tries: NonZeroU32) -> Quota {
    Quota::with_period(window / tries.get())
        .unwrap_or_else(|| Quota::per_minute(tries))
        .allow_burst(tries)
}

/// What a try is counted against for an address: itself, or for IPv6 the /64 network it is in,
/// since whoever has one address there has all of them.
pub(crate) fn network(address: IpAddr) -> IpAddr {
    match address {
        IpAddr::V6(v6) => match v6.to_ipv4_mapped() {
            Some(v4) => IpAddr::V4(v4),
            None => IpAddr::V6(Ipv6Addr::from(u128::from(v6) & !u128::from(u64::MAX))),
        },
        v4 => v4,
    }
}

/// What a try is counted against for a name: the name as accounts are told apart, and no
/// longer than is worth keeping.
fn called(name: &str, name_bytes: usize) -> String {
    let lowered = name.trim().to_lowercase();
    let mut end = lowered.len().min(name_bytes);
    while !lowered.is_char_boundary(end) {
        end -= 1;
    }
    lowered[..end].to_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn limits(per_address: u32, per_name: u32) -> LoginLimits {
        LoginLimits {
            per_address: NonZeroU32::new(per_address).unwrap(),
            per_name: NonZeroU32::new(per_name).unwrap(),
            address_header: None,
            ..LoginLimits::default()
        }
    }

    fn address(text: &str) -> IpAddr {
        text.parse().unwrap()
    }

    #[test]
    fn the_defaults_allow_five_a_minute_per_address_and_ten_per_name() {
        let defaults = LoginLimits::default();
        assert_eq!(defaults.per_address.get(), 5);
        assert_eq!(defaults.per_name.get(), 10);
        assert!(defaults.address_header.is_none());
    }

    #[test]
    fn an_address_is_refused_after_its_count_and_told_how_long_to_wait() {
        let guard = LoginGuard::new(&limits(3, 100));
        let source = address("192.0.2.1");
        for attempt in 0..3 {
            assert!(guard.tried(source, "alice").is_none(), "try {attempt}");
        }
        let wait = guard.tried(source, "alice").expect("the fourth is refused");
        assert!(wait > Duration::ZERO && wait <= Duration::from_secs(60));
        assert!(guard.tried(address("192.0.2.2"), "alice").is_none());
    }

    #[test]
    fn a_name_is_refused_after_its_count_from_any_address() {
        let guard = LoginGuard::new(&limits(100, 2));
        assert!(guard.tried(address("192.0.2.1"), "Alice").is_none());
        assert!(guard.tried(address("192.0.2.2"), " alice ").is_none());
        assert!(guard.tried(address("192.0.2.3"), "ALICE").is_some());
        assert!(guard.tried(address("192.0.2.3"), "bob").is_none());
    }

    #[test]
    fn an_address_held_off_does_not_use_up_a_names_tries() {
        let guard = LoginGuard::new(&limits(1, 2));
        assert!(guard.tried(address("192.0.2.1"), "alice").is_none());
        for _ in 0..10 {
            assert!(guard.tried(address("192.0.2.1"), "alice").is_some());
        }
        assert!(guard.tried(address("192.0.2.9"), "alice").is_none());
    }

    #[test]
    fn an_ipv6_address_counts_as_its_network() {
        let guard = LoginGuard::new(&limits(1, 100));
        assert!(guard.tried(address("2001:db8:1:2::1"), "a").is_none());
        assert!(guard.tried(address("2001:db8:1:2:ffff::9"), "b").is_some());
        assert!(guard.tried(address("2001:db8:1:3::1"), "c").is_none());
        assert_eq!(network(address("::ffff:192.0.2.1")), address("192.0.2.1"));
    }

    #[test]
    fn a_long_name_is_counted_by_its_first_bytes_without_splitting_a_character() {
        let long = "é".repeat(100);
        assert!(called(&long, 64).len() <= 64);
        assert!(called(&long, 64).chars().all(|character| character == 'é'));
        assert_eq!(
            called(&long, 5).len(),
            4,
            "the name_bytes setting bounds it"
        );
    }

    #[test]
    fn the_source_is_the_proxy_header_then_the_connection_then_one_shared_bucket() {
        let mut configured = limits(5, 10);
        configured.address_header = Some(HeaderName::from_static("x-forwarded-for"));
        let guard = LoginGuard::new(&configured);
        let connection: SocketAddr = "127.0.0.1:5000".parse().unwrap();
        let mut headers = HeaderMap::new();
        assert_eq!(
            guard.source(&headers, Some(connection)),
            address("127.0.0.1")
        );
        assert_eq!(guard.source(&headers, None), address("0.0.0.0"));
        // The trusted proxy appends the address it saw; what came before is the client's claim.
        headers.insert(
            "x-forwarded-for",
            "203.0.113.50, 198.51.100.7".parse().unwrap(),
        );
        assert_eq!(
            guard.source(&headers, Some(connection)),
            address("198.51.100.7")
        );
        headers.insert("x-forwarded-for", "not an address".parse().unwrap());
        assert_eq!(
            guard.source(&headers, Some(connection)),
            address("127.0.0.1")
        );
        // Without a configured header the claim is ignored.
        let plain = LoginGuard::new(&limits(5, 10));
        headers.insert("x-forwarded-for", "198.51.100.7".parse().unwrap());
        assert_eq!(
            plain.source(&headers, Some(connection)),
            address("127.0.0.1")
        );
    }

    #[test]
    fn the_policy_reads_the_last_line_and_rightmost_entry_of_the_address_header() {
        let guard = LoginGuard::new(&LoginLimits {
            address_header: Some(HeaderName::from_static("x-forwarded-for")),
            ..limits(5, 10)
        });
        let mut headers = HeaderMap::new();
        // The client's own line comes first; the proxy's, last, is the one that counts.
        headers.append("x-forwarded-for", "6.6.6.6".parse().unwrap());
        headers.append("x-forwarded-for", "203.0.113.7, 10.1.2.3".parse().unwrap());
        assert_eq!(guard.address(&headers, None), Some(address("10.1.2.3")));
    }

    #[test]
    fn a_missing_or_unreadable_header_is_no_address_to_the_policy_whatever_the_peer() {
        let guard = LoginGuard::new(&LoginLimits {
            address_header: Some(HeaderName::from_static("x-forwarded-for")),
            ..limits(5, 10)
        });
        let peer: SocketAddr = "127.0.0.1:5000".parse().unwrap();
        let mut headers = HeaderMap::new();
        assert_eq!(guard.address(&headers, Some(peer)), None);
        headers.insert("x-forwarded-for", "not an address".parse().unwrap());
        assert_eq!(guard.address(&headers, Some(peer)), None);
        // Counting keeps its shared bucket for the peer.
        assert_eq!(guard.source(&headers, Some(peer)), address("127.0.0.1"));
        // With no header configured the peer is the address.
        let plain = LoginGuard::new(&limits(5, 10));
        assert_eq!(
            plain.address(&headers, Some(peer)),
            Some(address("127.0.0.1"))
        );
    }

    fn behind(proxies: &[&str]) -> LoginGuard {
        LoginGuard::new(&LoginLimits {
            address_header: Some(HeaderName::from_static("x-forwarded-for")),
            trusted_proxies: TrustedProxies::new(proxies).unwrap(),
            ..limits(5, 10)
        })
    }

    #[test]
    fn the_header_is_ignored_from_a_connection_that_is_no_trusted_proxy() {
        let guard = behind(&["10.0.0.0/8"]);
        let mut headers = HeaderMap::new();
        headers.insert("x-forwarded-for", "198.51.100.7".parse().unwrap());
        let stranger: SocketAddr = "192.0.2.50:4000".parse().unwrap();
        // Both the policy's address and the limits' source are the connection's own.
        assert_eq!(
            guard.address(&headers, Some(stranger)),
            Some(address("192.0.2.50"))
        );
        assert_eq!(
            guard.source(&headers, Some(stranger)),
            address("192.0.2.50")
        );
        // Loopback is not trusted once the list names another network.
        let local: SocketAddr = "127.0.0.1:4000".parse().unwrap();
        assert_eq!(guard.source(&headers, Some(local)), address("127.0.0.1"));
        // A trusted proxy's header counts, and a connection with no socket address is trusted.
        let proxy: SocketAddr = "10.1.1.1:4000".parse().unwrap();
        assert_eq!(
            guard.address(&headers, Some(proxy)),
            Some(address("198.51.100.7"))
        );
        assert_eq!(guard.source(&headers, Some(proxy)), address("198.51.100.7"));
        assert_eq!(guard.address(&headers, None), Some(address("198.51.100.7")));
    }

    #[test]
    fn with_no_list_the_header_is_believed_from_loopback_only() {
        let guard = behind(&[]);
        let mut headers = HeaderMap::new();
        headers.insert("x-forwarded-for", "198.51.100.7".parse().unwrap());
        let local: SocketAddr = "[::1]:4000".parse().unwrap();
        assert_eq!(
            guard.address(&headers, Some(local)),
            Some(address("198.51.100.7"))
        );
        let mapped: SocketAddr = "[::ffff:127.0.0.1]:4000".parse().unwrap();
        assert_eq!(
            guard.address(&headers, Some(mapped)),
            Some(address("198.51.100.7"))
        );
        let stranger: SocketAddr = "192.0.2.50:4000".parse().unwrap();
        assert_eq!(
            guard.address(&headers, Some(stranger)),
            Some(address("192.0.2.50"))
        );
    }

    const PROXY_SECRET: &str = "proxy-secret-of-more-than-thirty-two-bytes";

    fn proven(proxies: &[&str]) -> LoginGuard {
        LoginGuard::new(&LoginLimits {
            address_header: Some(HeaderName::from_static("x-forwarded-for")),
            trusted_proxies: TrustedProxies::new(proxies).unwrap(),
            proxy_secret: Some(ProxySecret::new(PROXY_SECRET)),
            ..limits(5, 10)
        })
    }

    #[test]
    fn with_a_proxy_secret_the_header_is_believed_only_with_it_from_any_connection() {
        let guard = proven(&[]);
        let mut headers = HeaderMap::new();
        headers.insert("x-forwarded-for", "198.51.100.7".parse().unwrap());
        // Loopback is every process of the host: a header of its choosing names no address.
        let local: SocketAddr = "127.0.0.1:4000".parse().unwrap();
        assert_eq!(
            guard.address(&headers, Some(local)),
            Some(address("127.0.0.1"))
        );
        assert_eq!(guard.source(&headers, Some(local)), address("127.0.0.1"));
        assert_eq!(
            guard.address(&headers, None),
            None,
            "not even with no socket address"
        );
        // A wrong secret is no secret.
        headers.insert(
            crate::PROXY_SECRET_HEADER,
            "not-the-secret".parse().unwrap(),
        );
        assert_eq!(guard.source(&headers, Some(local)), address("127.0.0.1"));
        // With it, the proxy is believed as before.
        headers.insert(crate::PROXY_SECRET_HEADER, PROXY_SECRET.parse().unwrap());
        assert_eq!(
            guard.address(&headers, Some(local)),
            Some(address("198.51.100.7"))
        );
        assert_eq!(guard.source(&headers, Some(local)), address("198.51.100.7"));
        assert_eq!(guard.address(&headers, None), Some(address("198.51.100.7")));
        // The secret does not make a stranger a proxy.
        let stranger: SocketAddr = "192.0.2.50:4000".parse().unwrap();
        assert_eq!(
            guard.source(&headers, Some(stranger)),
            address("192.0.2.50")
        );
    }

    #[test]
    fn with_no_proxy_secret_the_header_is_believed_from_a_trusted_connection_as_before() {
        let guard = behind(&[]);
        let mut headers = HeaderMap::new();
        headers.insert("x-forwarded-for", "198.51.100.7".parse().unwrap());
        let local: SocketAddr = "127.0.0.1:4000".parse().unwrap();
        assert_eq!(guard.source(&headers, Some(local)), address("198.51.100.7"));
    }

    #[test]
    fn a_proxy_secret_is_never_printed() {
        let shown = format!("{:?}", ProxySecret::new(PROXY_SECRET));
        assert!(!shown.contains(PROXY_SECRET), "{shown}");
    }

    #[test]
    fn an_address_further_left_of_a_trusted_hop_is_the_clients_not_the_proxys() {
        let guard = behind(&["10.0.0.0/8"]);
        let proxy: SocketAddr = "10.1.1.1:4000".parse().unwrap();
        let mut headers = HeaderMap::new();
        headers.insert(
            "x-forwarded-for",
            "garbage, 203.0.113.9, 10.2.2.2".parse().unwrap(),
        );
        assert_eq!(
            guard.address(&headers, Some(proxy)),
            Some(address("203.0.113.9"))
        );
        // An unreadable hop met first is no address to the policy, and counts against the proxy's.
        headers.insert("x-forwarded-for", "203.0.113.9, garbage".parse().unwrap());
        assert_eq!(guard.address(&headers, Some(proxy)), None);
        assert_eq!(guard.source(&headers, Some(proxy)), address("10.1.1.1"));
    }
    #[test]
    fn an_ipv4_mapped_address_is_the_ipv4_address_to_the_policy() {
        let guard = LoginGuard::new(&LoginLimits {
            address_header: Some(HeaderName::from_static("x-forwarded-for")),
            ..limits(5, 10)
        });
        let mut headers = HeaderMap::new();
        headers.insert("x-forwarded-for", "::ffff:10.1.2.3".parse().unwrap());
        assert_eq!(guard.address(&headers, None), Some(address("10.1.2.3")));
        let plain = LoginGuard::new(&limits(5, 10));
        let peer: SocketAddr = "[::ffff:10.9.9.9]:5000".parse().unwrap();
        assert_eq!(
            plain.address(&HeaderMap::new(), Some(peer)),
            Some(address("10.9.9.9"))
        );
    }
}
