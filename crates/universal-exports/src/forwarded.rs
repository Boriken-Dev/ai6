//! Which connections the gateway believes about a client's address.
//!
//! A reverse proxy tells the gateway the client's address in a header, but a request that
//! reaches the gateway without the proxy can write any header it likes. The header counts only
//! when the connection is from a trusted proxy (or has no socket address, as a Unix socket has);
//! from any other connection the address is the connection's own. Where a proxy secret is
//! configured the header counts only with it, whatever the connection: every process of the
//! gateway's own host is on loopback, and loopback is trusted when nothing else is named.
//!
//! The rule itself, which hop is the client and what a header is believed from, is
//! `coqui_access_claims::forwarded`; this module chooses its inputs from the record.

use std::collections::HashSet;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};
use std::sync::{Arc, Mutex};

use axum::http::{HeaderMap, HeaderName};
use coqui_access_claims::forwarded::{Caller, PeerTrust, Proxies, ProxyTrust};

use crate::throttle::LoginLimits;

/// Addresses whose first notice is logged, at most; past it the set starts over.
const NOTED_MOST: usize = 1024;

/// What a proxy on the gateway's own host connects from, and what is trusted when the record
/// names no proxy.
const LOOPBACK: [&str; 2] = ["127.0.0.0/8", "::1"];

/// What the reverse proxy sends in [`crate::PROXY_SECRET_HEADER`] with every request: with it
/// configured, the client-address header is believed only from a request that carries it.
#[derive(Clone, PartialEq, Eq)]
pub struct ProxySecret(String);

impl ProxySecret {
    /// The secret `secret` names.
    pub fn new(secret: impl Into<String>) -> Self {
        Self(secret.into())
    }

    pub(crate) fn bytes(&self) -> &[u8] {
        self.0.as_bytes()
    }
}

impl std::fmt::Debug for ProxySecret {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str("ProxySecret([REDACTED])")
    }
}

/// An IPv4-mapped IPv6 address as the IPv4 address it stands for.
pub(crate) fn unmapped(address: IpAddr) -> IpAddr {
    address.to_canonical()
}

/// The trust the kit reads: `entries` the trusted proxies, `header` the one that holds the
/// client's address, and with `with_secret` a proxy must also send a secret in
/// [`crate::PROXY_SECRET_HEADER`].
fn trust(entries: &[String], header: &str, with_secret: bool) -> ProxyTrust {
    let mut trust = ProxyTrust::default();
    trust.trusted = entries.to_vec();
    trust.address_header = header.to_owned();
    if with_secret {
        trust.secret_header = Some(crate::PROXY_SECRET_HEADER.to_owned());
    }
    trust
}

/// The proxies whose connections are believed when they carry the client-address header.
///
/// Clones share the record of addresses already noted, so each guard of one gateway notes an
/// address once between them.
#[derive(Debug, Clone)]
pub struct TrustedProxies {
    entries: Vec<String>,
    by_address: Arc<Proxies>,
    noted: Arc<Mutex<HashSet<IpAddr>>>,
}

impl PartialEq for TrustedProxies {
    fn eq(&self, other: &Self) -> bool {
        self.entries == other.entries
    }
}

impl Eq for TrustedProxies {}

impl Default for TrustedProxies {
    /// Loopback: what a proxy on the gateway's own host connects from.
    fn default() -> Self {
        Self::new(Vec::<String>::new()).unwrap_or_else(|_| unreachable!("loopback is an address"))
    }
}

impl TrustedProxies {
    /// The proxies `entries` name: addresses and networks. `any` and a network of every address
    /// (`0.0.0.0/0`, `::/0`) are refused, naming the entry. No entries is loopback.
    ///
    /// # Errors
    ///
    /// The kit's reason, naming the entry.
    pub fn new<I, S>(entries: I) -> Result<Self, String>
    where
        I: IntoIterator<Item = S>,
        S: AsRef<str>,
    {
        let mut entries: Vec<String> = entries
            .into_iter()
            .map(|entry| entry.as_ref().trim().to_owned())
            .collect();
        if entries.is_empty() {
            entries = LOOPBACK.iter().map(|entry| (*entry).to_owned()).collect();
        }
        let by_address = Proxies::new(&trust(&entries, "x-forwarded-for", false), &[])
            .map_err(|error| error.to_string())?;
        Ok(Self {
            entries,
            by_address: Arc::new(by_address),
            noted: Arc::default(),
        })
    }

    /// Whether `address` is a trusted proxy (an IPv4-mapped one counts as IPv4).
    pub fn contains(&self, address: IpAddr) -> bool {
        self.by_address
            .read(PeerTrust::Address(address), &[])
            .believed
    }

    /// Whether a connection is a trusted proxy, or has no socket address (a Unix socket only the
    /// proxy can reach).
    pub(crate) fn trusts(&self, connection: Option<SocketAddr>) -> bool {
        connection.is_none_or(|peer| self.contains(peer.ip()))
    }

    /// Logs, once per connecting address (a bounded few), that `header` from it is ignored:
    /// `why` is what it lacks.
    pub(crate) fn note_untrusted(&self, peer: IpAddr, header: &HeaderName, why: &str) {
        let peer = unmapped(peer);
        let mut noted = self
            .noted
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if noted.len() >= NOTED_MOST {
            noted.clear();
        }
        if noted.insert(peer) {
            tracing::warn!("{header} from {peer} is ignored: {why}, so its own address is used");
        }
    }

    /// The client's address by `header` when every hop is read as a connection from one of these
    /// proxies would be: for a test of the rule.
    #[cfg(test)]
    fn client(&self, headers: &HeaderMap, header: &HeaderName) -> Option<IpAddr> {
        let proxies = Proxies::new(&trust(&self.entries, header.as_str(), false), &[]).ok()?;
        let pairs: Vec<(&str, &[u8])> = headers
            .get_all(header)
            .iter()
            .map(|value| (header.as_str(), value.as_bytes()))
            .collect();
        proxies.read(PeerTrust::Trusted, &pairs).address
    }
}

/// How a request's client address is read: the header a trusted proxy sets, the connections it
/// is believed from, and the secret that proxy must send.
#[derive(Debug, Clone)]
pub(crate) struct Forwarding {
    header: Option<HeaderName>,
    trusted: TrustedProxies,
    /// The kit's rule over these inputs; `None` with no header configured, and when the inputs
    /// are refused (nothing is then believed).
    proxies: Option<Arc<Proxies>>,
    secret: bool,
}

impl Forwarding {
    pub(crate) fn new(limits: &LoginLimits) -> Self {
        let header = limits.address_header.clone();
        let secret = limits.proxy_secret.is_some();
        let proxies = header.as_ref().and_then(|name| {
            let secrets: Vec<&[u8]> = limits
                .proxy_secret
                .iter()
                .map(crate::forwarded::ProxySecret::bytes)
                .collect();
            let checked = trust(&limits.trusted_proxies.entries, name.as_str(), secret);
            match Proxies::new(&checked, &secrets) {
                Ok(proxies) => Some(Arc::new(proxies)),
                Err(error) => {
                    tracing::error!("the client address header is not read: {error}");
                    None
                }
            }
        });
        Self {
            header,
            trusted: limits.trusted_proxies.clone(),
            proxies,
            secret,
        }
    }

    /// Who the proxy says sent a request, by the kit's rule over the address header and the
    /// proxy secret: `None` with no header configured.
    fn caller(&self, headers: &HeaderMap, connection: Option<SocketAddr>) -> Option<Caller> {
        let name = self.header.as_ref()?;
        let proxies = self.proxies.as_ref()?;
        let mut pairs: Vec<(&str, &[u8])> = headers
            .get_all(name)
            .iter()
            .map(|value| (name.as_str(), value.as_bytes()))
            .collect();
        if self.secret {
            pairs.extend(
                headers
                    .get_all(crate::PROXY_SECRET_HEADER)
                    .iter()
                    .map(|value| (crate::PROXY_SECRET_HEADER, value.as_bytes())),
            );
        }
        let peer = connection.map_or(PeerTrust::Trusted, |peer| PeerTrust::Address(peer.ip()));
        Some(proxies.read(peer, &pairs))
    }

    /// Notes, once per address, that the header of a request that is not believed is ignored.
    fn ignored(&self, headers: &HeaderMap, connection: Option<SocketAddr>) {
        let Some(name) = self.header.as_ref() else {
            return;
        };
        if let Some(peer) = connection.filter(|_| headers.contains_key(name)) {
            let why = if self.trusted.trusts(connection) {
                "it does not carry the proxy secret"
            } else {
                "it is not in unex.trusted_proxies"
            };
            self.trusted.note_untrusted(peer.ip(), name, why);
        }
    }

    /// The address the proxy says the client has: only from a request that is believed (a
    /// trusted proxy that sent its secret, where one is configured). From any other request a
    /// header is ignored, and noted once per address.
    fn forwarded(&self, headers: &HeaderMap, connection: Option<SocketAddr>) -> Option<IpAddr> {
        match self.caller(headers, connection) {
            Some(caller) if caller.believed => caller.address,
            Some(_) => {
                self.ignored(headers, connection);
                None
            }
            None => None,
        }
    }

    /// The address a request came from, for a sign-in policy: with a header configured and the
    /// request believed, what the header says (none when it says nothing readable); from any
    /// other request, and with no header configured, the connection's own. An IPv4-mapped IPv6
    /// address is the IPv4 address.
    pub(crate) fn address(
        &self,
        headers: &HeaderMap,
        connection: Option<SocketAddr>,
    ) -> Option<IpAddr> {
        let found = match self.caller(headers, connection) {
            Some(caller) if caller.believed => caller.address,
            Some(_) => {
                self.ignored(headers, connection);
                connection.map(|address| address.ip())
            }
            None => connection.map(|address| address.ip()),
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

#[cfg(test)]
mod tests {
    use super::*;

    fn address(text: &str) -> IpAddr {
        text.parse().unwrap()
    }

    fn walk(proxies: &[&str], lines: &[&str]) -> Option<IpAddr> {
        let mut headers = HeaderMap::new();
        for line in lines {
            headers.append("x-forwarded-for", line.parse().unwrap());
        }
        TrustedProxies::new(proxies)
            .unwrap()
            .client(&headers, &HeaderName::from_static("x-forwarded-for"))
    }

    #[test]
    fn any_and_a_network_of_every_address_are_refused() {
        for entry in [
            "any",
            "ANY",
            "0.0.0.0/0",
            "::/0",
            "::ffff:0.0.0.0/96",
            "10.0.0.0/33",
        ] {
            assert!(TrustedProxies::new([entry]).is_err(), "{entry}");
        }
        assert!(TrustedProxies::new(["not an address"]).is_err());
    }

    #[test]
    fn no_entries_is_loopback() {
        let proxies = TrustedProxies::new(Vec::<String>::new()).unwrap();
        assert!(proxies.contains(address("127.0.0.1")));
        assert!(proxies.contains(address("127.9.9.9")));
        assert!(proxies.contains(address("::1")));
        assert!(proxies.contains(address("::ffff:127.0.0.1")));
        assert!(!proxies.contains(address("192.0.2.1")));
        assert_eq!(proxies, TrustedProxies::default());
    }

    #[test]
    fn networks_and_mapped_addresses_match_as_ipv4() {
        let proxies =
            TrustedProxies::new(["10.1.0.0/16", "::ffff:192.0.2.7", "2001:db8::/32"]).unwrap();
        assert!(proxies.contains(address("10.1.200.3")));
        assert!(proxies.contains(address("::ffff:10.1.2.3")));
        assert!(!proxies.contains(address("10.2.0.1")));
        assert!(proxies.contains(address("192.0.2.7")));
        assert!(proxies.contains(address("::ffff:192.0.2.7")));
        assert!(!proxies.contains(address("192.0.2.8")));
        assert!(proxies.contains(address("2001:db8:1::1")));
        assert!(!proxies.contains(address("2001:db9::1")));
    }

    #[test]
    fn the_client_is_the_last_hop_that_is_not_a_trusted_proxy() {
        let proxies = ["10.0.0.0/8"];
        assert_eq!(
            walk(&proxies, &["203.0.113.5, 10.0.0.2, 10.0.0.1"]),
            Some(address("203.0.113.5"))
        );
        // The line the proxy added comes last; a line the client sent comes before it.
        assert_eq!(
            walk(&proxies, &["6.6.6.6", "198.51.100.7, 10.0.0.1"]),
            Some(address("198.51.100.7"))
        );
        // A client that names a trusted address as itself is the hop to its right's word only.
        assert_eq!(
            walk(&proxies, &["10.0.0.9, 198.51.100.7"]),
            Some(address("198.51.100.7"))
        );
        assert_eq!(walk(&proxies, &["10.0.0.2, 10.0.0.1"]), None);
        assert_eq!(walk(&proxies, &[]), None);
        assert_eq!(
            walk(&proxies, &["::ffff:203.0.113.5"]),
            Some(address("203.0.113.5"))
        );
    }

    #[test]
    fn garbage_left_of_a_readable_address_is_never_looked_at() {
        let proxies = ["10.0.0.0/8"];
        assert_eq!(
            walk(&proxies, &["garbage, ???, 203.0.113.5, 10.0.0.1"]),
            Some(address("203.0.113.5"))
        );
        assert_eq!(
            walk(&proxies, &["not an address", "198.51.100.7"]),
            Some(address("198.51.100.7"))
        );
    }

    #[test]
    fn an_unreadable_hop_met_first_gives_none() {
        let proxies = ["10.0.0.0/8"];
        assert_eq!(walk(&proxies, &["203.0.113.5, garbage"]), None);
        assert_eq!(walk(&proxies, &["203.0.113.5, garbage, 10.0.0.1"]), None);
        assert_eq!(walk(&proxies, &["203.0.113.5,"]), None);
    }

    #[test]
    fn a_header_that_is_not_text_gives_none() {
        let mut headers = HeaderMap::new();
        headers.append(
            "x-forwarded-for",
            axum::http::HeaderValue::from_bytes(b"203.0.113.5, \xff").unwrap(),
        );
        let proxies = TrustedProxies::default();
        assert_eq!(
            proxies.client(&headers, &HeaderName::from_static("x-forwarded-for")),
            None
        );
    }

    #[test]
    fn a_connection_with_no_socket_address_is_trusted() {
        let proxies = TrustedProxies::default();
        assert!(proxies.trusts(None));
        assert!(proxies.trusts(Some("127.0.0.1:5000".parse().unwrap())));
        assert!(proxies.trusts(Some("[::ffff:127.0.0.1]:5000".parse().unwrap())));
        assert!(!proxies.trusts(Some("192.0.2.1:5000".parse().unwrap())));
    }

    fn limits() -> LoginLimits {
        LoginLimits {
            address_header: None,
            ..LoginLimits::default()
        }
    }

    fn forwarding(limits: LoginLimits) -> Forwarding {
        Forwarding::new(&limits)
    }

    #[test]
    fn the_source_is_the_proxy_header_then_the_connection_then_one_shared_bucket() {
        let mut configured = limits();
        configured.address_header = Some(HeaderName::from_static("x-forwarded-for"));
        let guard = forwarding(configured);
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
        let plain = forwarding(limits());
        headers.insert("x-forwarded-for", "198.51.100.7".parse().unwrap());
        assert_eq!(
            plain.source(&headers, Some(connection)),
            address("127.0.0.1")
        );
    }

    #[test]
    fn the_policy_reads_the_last_line_and_rightmost_entry_of_the_address_header() {
        let guard = forwarding(LoginLimits {
            address_header: Some(HeaderName::from_static("x-forwarded-for")),
            ..limits()
        });
        let mut headers = HeaderMap::new();
        // The client's own line comes first; the proxy's, last, is the one that counts.
        headers.append("x-forwarded-for", "6.6.6.6".parse().unwrap());
        headers.append("x-forwarded-for", "203.0.113.7, 10.1.2.3".parse().unwrap());
        assert_eq!(guard.address(&headers, None), Some(address("10.1.2.3")));
    }

    #[test]
    fn a_missing_or_unreadable_header_is_no_address_to_the_policy_whatever_the_peer() {
        let guard = forwarding(LoginLimits {
            address_header: Some(HeaderName::from_static("x-forwarded-for")),
            ..limits()
        });
        let peer: SocketAddr = "127.0.0.1:5000".parse().unwrap();
        let mut headers = HeaderMap::new();
        assert_eq!(guard.address(&headers, Some(peer)), None);
        headers.insert("x-forwarded-for", "not an address".parse().unwrap());
        assert_eq!(guard.address(&headers, Some(peer)), None);
        // Counting keeps its shared bucket for the peer.
        assert_eq!(guard.source(&headers, Some(peer)), address("127.0.0.1"));
        // With no header configured the peer is the address.
        let plain = forwarding(limits());
        assert_eq!(
            plain.address(&headers, Some(peer)),
            Some(address("127.0.0.1"))
        );
    }

    fn behind(proxies: &[&str]) -> Forwarding {
        forwarding(LoginLimits {
            address_header: Some(HeaderName::from_static("x-forwarded-for")),
            trusted_proxies: TrustedProxies::new(proxies).unwrap(),
            ..limits()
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

    fn proven(proxies: &[&str]) -> Forwarding {
        forwarding(LoginLimits {
            address_header: Some(HeaderName::from_static("x-forwarded-for")),
            trusted_proxies: TrustedProxies::new(proxies).unwrap(),
            proxy_secret: Some(ProxySecret::new(PROXY_SECRET)),
            ..limits()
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
    fn a_request_with_the_secret_from_an_untrusted_address_is_not_believed() {
        let guard = proven(&["10.0.0.0/8"]);
        let mut headers = HeaderMap::new();
        headers.insert("x-forwarded-for", "198.51.100.7".parse().unwrap());
        headers.insert(crate::PROXY_SECRET_HEADER, PROXY_SECRET.parse().unwrap());
        let stranger: SocketAddr = "192.0.2.50:4000".parse().unwrap();
        assert_eq!(
            guard.address(&headers, Some(stranger)),
            Some(address("192.0.2.50"))
        );
        assert_eq!(
            guard.source(&headers, Some(stranger)),
            address("192.0.2.50")
        );
        // Loopback is no proxy either once the list names another network.
        let local: SocketAddr = "127.0.0.1:4000".parse().unwrap();
        assert_eq!(guard.source(&headers, Some(local)), address("127.0.0.1"));
        let proxy: SocketAddr = "10.1.1.1:4000".parse().unwrap();
        assert_eq!(guard.source(&headers, Some(proxy)), address("198.51.100.7"));
    }

    #[test]
    fn a_secret_sent_twice_is_not_the_secret() {
        let guard = proven(&[]);
        let mut headers = HeaderMap::new();
        headers.insert("x-forwarded-for", "198.51.100.7".parse().unwrap());
        headers.append(crate::PROXY_SECRET_HEADER, PROXY_SECRET.parse().unwrap());
        headers.append(crate::PROXY_SECRET_HEADER, PROXY_SECRET.parse().unwrap());
        let local: SocketAddr = "127.0.0.1:4000".parse().unwrap();
        assert_eq!(guard.source(&headers, Some(local)), address("127.0.0.1"));
    }

    #[test]
    fn a_configuration_the_kit_refuses_believes_nothing() {
        // The record is checked at start; a gateway built over what it refuses reads no header.
        let mut limits = limits();
        limits.address_header = Some(HeaderName::from_static("x-forwarded-for"));
        limits.proxy_secret = Some(ProxySecret::new(""));
        let guard = forwarding(limits);
        let mut headers = HeaderMap::new();
        headers.insert("x-forwarded-for", "198.51.100.7".parse().unwrap());
        let local: SocketAddr = "127.0.0.1:4000".parse().unwrap();
        assert_eq!(guard.source(&headers, Some(local)), address("127.0.0.1"));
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
        let guard = forwarding(LoginLimits {
            address_header: Some(HeaderName::from_static("x-forwarded-for")),
            ..limits()
        });
        let mut headers = HeaderMap::new();
        headers.insert("x-forwarded-for", "::ffff:10.1.2.3".parse().unwrap());
        assert_eq!(guard.address(&headers, None), Some(address("10.1.2.3")));
        let plain = forwarding(limits());
        let peer: SocketAddr = "[::ffff:10.9.9.9]:5000".parse().unwrap();
        assert_eq!(
            plain.address(&HeaderMap::new(), Some(peer)),
            Some(address("10.9.9.9"))
        );
    }

    #[test]
    fn an_ipv6_address_counts_as_its_network() {
        assert_eq!(
            network(address("2001:db8:1:2::1")),
            network(address("2001:db8:1:2:ffff::9"))
        );
        assert_ne!(
            network(address("2001:db8:1:2::1")),
            network(address("2001:db8:1:3::1"))
        );
        assert_eq!(network(address("::ffff:192.0.2.1")), address("192.0.2.1"));
    }
}
