//! Which connections the gateway believes about a client's address.
//!
//! A reverse proxy tells the gateway the client's address in a header, but a request that
//! reaches the gateway without the proxy can write any header it likes. The header counts only
//! when the connection is from a trusted proxy (or has no socket address, as a Unix socket has);
//! from any other connection the address is the connection's own. Where a proxy secret is
//! configured the header counts only with it, whatever the connection: every process of the
//! gateway's own host is on loopback, and loopback is trusted when nothing else is named.

use std::collections::HashSet;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};
use std::sync::{Arc, Mutex};

use axum::http::{HeaderMap, HeaderName};

/// Addresses whose first notice is logged, at most; past it the set starts over.
const NOTED_MOST: usize = 1024;

/// What the reverse proxy sends in [`crate::PROXY_SECRET_HEADER`] with every request: with it
/// configured, the client-address header is believed only from a request that carries it.
#[derive(Clone, PartialEq, Eq)]
pub struct ProxySecret(String);

impl ProxySecret {
    /// The secret `secret` names.
    pub fn new(secret: impl Into<String>) -> Self {
        Self(secret.into())
    }

    /// Whether `headers` carry the secret, compared in constant time.
    pub(crate) fn sent_in(&self, headers: &HeaderMap) -> bool {
        let sent = headers
            .get(crate::PROXY_SECRET_HEADER)
            .and_then(|value| std::str::from_utf8(value.as_bytes()).ok())
            .unwrap_or_default();
        coqui_access_kit::secret::same(&self.0, sent)
    }
}

impl std::fmt::Debug for ProxySecret {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str("ProxySecret([REDACTED])")
    }
}

/// One address or network, with an IPv4-mapped IPv6 one held as IPv4.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Net {
    base: IpAddr,
    prefix: u8,
}

impl Net {
    fn parse(text: &str) -> Result<Self, String> {
        let text = text.trim();
        if text.eq_ignore_ascii_case("any") {
            return Err("`any` trusts every connection".to_owned());
        }
        let (address, prefix) = match text.split_once('/') {
            Some((address, prefix)) => (
                address,
                Some(prefix.parse::<u8>().map_err(|_| {
                    format!("`{text}`: the prefix length is not a number up to 128")
                })?),
            ),
            None => (text, None),
        };
        let address: IpAddr = address
            .parse()
            .map_err(|_| format!("`{text}` is not an address or a network"))?;
        let (base, prefix) = match (unmapped(address), address) {
            (IpAddr::V4(v4), IpAddr::V6(_)) => {
                (IpAddr::V4(v4), prefix.map(|p| p.saturating_sub(96)))
            }
            (base, _) => (base, prefix),
        };
        let width = if base.is_ipv4() { 32 } else { 128 };
        let prefix = prefix.unwrap_or(width);
        if prefix > width {
            return Err(format!("`{text}`: the prefix length is more than {width}"));
        }
        if prefix == 0 {
            return Err(format!("`{text}` trusts every connection"));
        }
        Ok(Self {
            base: masked(base, prefix),
            prefix,
        })
    }

    fn contains(&self, address: IpAddr) -> bool {
        let address = unmapped(address);
        address.is_ipv4() == self.base.is_ipv4() && masked(address, self.prefix) == self.base
    }
}

fn masked(address: IpAddr, prefix: u8) -> IpAddr {
    match address {
        IpAddr::V4(v4) => {
            let mask = u32::MAX.checked_shl(32 - u32::from(prefix)).unwrap_or(0);
            IpAddr::V4(Ipv4Addr::from(u32::from(v4) & mask))
        }
        IpAddr::V6(v6) => {
            let mask = u128::MAX.checked_shl(128 - u32::from(prefix)).unwrap_or(0);
            IpAddr::V6(Ipv6Addr::from(u128::from(v6) & mask))
        }
    }
}

/// An IPv4-mapped IPv6 address as the IPv4 address it stands for.
pub(crate) fn unmapped(address: IpAddr) -> IpAddr {
    match address {
        IpAddr::V6(v6) => v6.to_ipv4_mapped().map_or(address, IpAddr::V4),
        v4 => v4,
    }
}

/// The proxies whose connections are believed when they carry the client-address header.
///
/// Clones share the record of addresses already noted, so each guard of one gateway notes an
/// address once between them.
#[derive(Debug, Clone)]
pub struct TrustedProxies {
    nets: Vec<Net>,
    noted: Arc<Mutex<HashSet<IpAddr>>>,
}

impl PartialEq for TrustedProxies {
    fn eq(&self, other: &Self) -> bool {
        self.nets == other.nets
    }
}

impl Eq for TrustedProxies {}

impl Default for TrustedProxies {
    /// Loopback: what a proxy on the gateway's own host connects from.
    fn default() -> Self {
        Self::new(["127.0.0.0/8", "::1"]).unwrap_or_else(|_| Self {
            nets: Vec::new(),
            noted: Arc::default(),
        })
    }
}

impl TrustedProxies {
    /// The proxies `entries` name: addresses and networks. `any` and a network of every address
    /// (`0.0.0.0/0`, `::/0`) are refused, naming the entry. No entries is loopback.
    pub fn new<I, S>(entries: I) -> Result<Self, String>
    where
        I: IntoIterator<Item = S>,
        S: AsRef<str>,
    {
        let nets = entries
            .into_iter()
            .map(|entry| Net::parse(entry.as_ref()))
            .collect::<Result<Vec<_>, _>>()?;
        if nets.is_empty() {
            return Ok(Self::default());
        }
        Ok(Self {
            nets,
            noted: Arc::default(),
        })
    }

    /// Whether `address` is a trusted proxy (an IPv4-mapped one counts as IPv4).
    pub fn contains(&self, address: IpAddr) -> bool {
        self.nets.iter().any(|net| net.contains(address))
    }

    /// Whether a connection is believed: from a trusted proxy, or with no socket address (a Unix
    /// socket only the proxy can reach).
    pub(crate) fn trusts(&self, connection: Option<SocketAddr>) -> bool {
        connection.is_none_or(|peer| self.contains(peer.ip()))
    }

    /// The client's address by `header`, walking the hops from the right and stopping at the
    /// first that is not a trusted proxy: that hop is the client, or none when it does not read.
    /// What stands further left is the client's own text and is never looked at. None too when
    /// every hop is a trusted proxy, or there is no header.
    pub(crate) fn client(&self, headers: &HeaderMap, header: &HeaderName) -> Option<IpAddr> {
        let lines: Vec<_> = headers.get_all(header).iter().collect();
        for hop in lines
            .iter()
            .rev()
            .flat_map(|line| line.as_bytes().rsplit(|byte| *byte == b','))
        {
            let hop = std::str::from_utf8(hop)
                .ok()
                .and_then(|text| read(text.trim()))?;
            if !self.contains(hop) {
                return Some(hop);
            }
        }
        None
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
}

/// An address as a header writes it, with or without a port.
fn read(text: &str) -> Option<IpAddr> {
    text.parse::<IpAddr>()
        .or_else(|_| text.parse::<SocketAddr>().map(|address| address.ip()))
        .ok()
        .map(unmapped)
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
}
