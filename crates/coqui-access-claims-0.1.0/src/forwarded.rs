//! Who a proxied request comes from, read in one place.
//!
//! A reverse proxy in front of a server reports the client's address and, when it verified
//! one, its certificate, in headers. [`Proxies`] says which peers' headers are believed and
//! reads them: the client's address (the first hop from the right that is no trusted proxy),
//! the scheme and host the client asked with, the certificate chain, and a subject. The address
//! comes from a list of addresses such as `x-forwarded-for`, or from the `forwarded` header of
//! RFC 7239. No CA is checked here: the proxy must verify the certificate, and must drop these
//! headers from what a client sends.

use std::fmt;
use std::net::{IpAddr, Ipv6Addr, SocketAddr};

use coqui_access::Limit;
use coqui_builder::{Describe, Partial};
use coqui_net_acl::IpNet;
use coqui_peer_tls::CertificateFields;
use sha2::{Digest, Sha256};
use subtle::{Choice, ConstantTimeEq};

mod encoding;
mod rfc7239;

pub use encoding::CertificateEncoding;

/// The most certificates a forwarded chain may hold, the client's included, unless configured
/// otherwise.
pub const DEFAULT_MAX_CERTIFICATES: Limit = Limit::at(8);

/// The most bytes a certificate header may hold unless configured otherwise.
pub const DEFAULT_MAX_CERTIFICATE_BYTES: Limit = Limit::at(16_384);

/// The header a proxy reports the client's address in unless another is named.
pub const DEFAULT_ADDRESS_HEADER: &str = "x-forwarded-for";

/// The address header's default, for a settings type that names it.
pub fn default_address_header() -> String {
    DEFAULT_ADDRESS_HEADER.to_owned()
}

/// Which proxies are believed and which of their headers are read. The default trusts nobody.
#[derive(Debug, Clone, Describe)]
#[non_exhaustive]
pub struct ProxyTrust {
    /// Addresses and CIDR networks of the proxies; an empty list trusts nobody. `any` and a
    /// network of prefix 0 are refused. An IPv4-mapped IPv6 address or network is the IPv4 one
    /// it maps.
    #[map(default)]
    pub trusted: Vec<String>,
    /// The header holding the client's address, one hop per comma (`x-forwarded-for`), each an
    /// address with or without a port. `forwarded` is read as RFC 7239: each element's `for`,
    /// and the scheme and host of the element the address is taken from.
    #[map(default = default_address_header())]
    pub address_header: String,
    /// The header holding the scheme the client asked with (`x-forwarded-proto`), as one
    /// value. None by default; refused beside `address_header = "forwarded"`.
    pub scheme_header: Option<String>,
    /// The header holding the host the client asked for (`x-forwarded-host`), as one value.
    /// None by default; refused beside `address_header = "forwarded"`.
    pub host_header: Option<String>,
    /// The header holding the client certificate the proxy verified.
    pub certificate_header: Option<String>,
    /// How `certificate_header` is written.
    #[map(default)]
    pub certificate_encoding: CertificateEncoding,
    /// Whether the proxy checks the certificate against an authority before it forwards it. TLS
    /// at the proxy alone proves only that the client holds the key: anyone can mint a
    /// certificate with any name in it. Unverified, a certificate is good for a pinned
    /// fingerprint only, and a match by name refuses it.
    #[map(default)]
    pub certificate_verified: bool,
    /// The header holding a client certificate's subject, for a proxy that forwards only that.
    /// Refused without `certificate_verified`: a subject comes with no fingerprint to pin.
    pub subject_header: Option<String>,
    /// A header the proxy must also send, holding one of the secrets given to
    /// [`Proxies::new`]: for a socket that more than the proxy can reach.
    pub secret_header: Option<String>,
    /// The most certificates a chain may hold; `none` for no bound.
    #[map(default = DEFAULT_MAX_CERTIFICATES)]
    pub max_certificates: Limit,
    /// The most bytes the certificate header may hold; `none` for no bound.
    #[map(default = DEFAULT_MAX_CERTIFICATE_BYTES)]
    pub max_certificate_bytes: Limit,
}

impl Default for ProxyTrust {
    /// What an empty configuration reads as: nobody trusted, every other default.
    fn default() -> Self {
        Partial::new()
            .build()
            .expect("an empty configuration reads, every key having a default")
    }
}

/// Why a [`ProxyTrust`] was refused: the key, the entry in it that was wrong (when one was), and
/// the reason. The text holds all three and never a secret.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TrustError {
    key: &'static str,
    entry: Option<String>,
    reason: String,
}

impl TrustError {
    fn at(key: &'static str, entry: &str, reason: &str) -> Self {
        Self {
            key,
            entry: Some(entry.to_owned()),
            reason: reason.to_owned(),
        }
    }

    fn of(key: &'static str, reason: &str) -> Self {
        Self {
            key,
            entry: None,
            reason: reason.to_owned(),
        }
    }

    /// The setting that was refused: `trusted`, `address_header`, `scheme_header`,
    /// `host_header`, `certificate_header`, `subject_header` or `secret_header`.
    pub fn key(&self) -> &str {
        self.key
    }

    /// The entry or header name that was refused; `None` when the whole setting is at fault, as
    /// for a missing or empty secret, which is never quoted.
    pub fn entry(&self) -> Option<&str> {
        self.entry.as_deref()
    }

    /// Why it was refused.
    pub fn reason(&self) -> &str {
        &self.reason
    }
}

impl fmt::Display for TrustError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match &self.entry {
            Some(entry) => write!(formatter, "`{}`: `{entry}`: {}", self.key, self.reason),
            None => write!(formatter, "`{}`: {}", self.key, self.reason),
        }
    }
}

impl std::error::Error for TrustError {}

/// What is known of the peer that sent a request.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PeerTrust {
    /// The peer's address, for [`Proxies`] to find among the trusted proxies.
    Address(IpAddr),
    /// A peer with no address that only the proxy can reach, such as a socket the proxy and
    /// nobody else may open.
    Trusted,
    /// A peer that is no proxy, or not known.
    Untrusted,
}

impl PeerTrust {
    /// The peer written as an address or as `address:port` (`[::1]:443`), or
    /// [`PeerTrust::Untrusted`] when absent or neither.
    pub fn parse(peer: Option<&str>) -> Self {
        peer.and_then(|text| {
            text.parse::<IpAddr>()
                .ok()
                .or_else(|| text.parse::<SocketAddr>().ok().map(|socket| socket.ip()))
        })
        .map_or(Self::Untrusted, Self::Address)
    }
}

/// A client certificate a trusted proxy forwarded.
#[derive(Clone, PartialEq, Eq)]
pub struct Presented {
    /// The chain as DER, the client's certificate first. Every one parses.
    pub chain: Vec<Vec<u8>>,
    /// The client's certificate's fields.
    pub leaf: CertificateFields,
    /// Whether the proxy said it checks certificates against an authority
    /// ([`ProxyTrust::certificate_verified`]). When false, only a pinned fingerprint may be
    /// trusted, never a name in the certificate.
    pub verified: bool,
}

impl Presented {
    /// `sha256:<hex>` of the client's certificate: the text [`crate::of_certificate`]'s claims
    /// hold under `fingerprint`.
    pub fn fingerprint(&self) -> String {
        self.leaf.fingerprint.canonical()
    }

    /// Whether `now` (seconds since the Unix epoch) is outside the certificate's dates.
    pub fn expired(&self, now: i64) -> bool {
        now < self.leaf.not_before || now > self.leaf.not_after
    }
}

impl fmt::Debug for Presented {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("Presented")
            .field("fingerprint", &self.fingerprint())
            .field("certificates", &self.chain.len())
            .finish()
    }
}

/// What a request said of a client certificate.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub enum Forwarded {
    /// None was forwarded or none is believed: no header is configured, none was sent, or the
    /// one sent was empty.
    #[default]
    Absent,
    /// The header is there and is not one chain of certificates within the limits: sent twice,
    /// not text, too long, too many certificates, or one that does not parse.
    Unreadable,
    /// A certificate.
    Certificate(Box<Presented>),
}

/// The scheme a client asked with.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Scheme {
    /// `http`.
    Http,
    /// `https`.
    Https,
}

impl Scheme {
    /// `http` or `https`.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Http => "http",
            Self::Https => "https",
        }
    }

    fn parse(text: &str) -> Option<Self> {
        [Self::Http, Self::Https]
            .into_iter()
            .find(|scheme| text.eq_ignore_ascii_case(scheme.as_str()))
    }
}

/// Who a request comes from, as far as it can be told.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Caller {
    /// The client's address; `None` when it is not known. For a peer that is not believed, the
    /// peer's own address.
    pub address: Option<IpAddr>,
    /// The scheme the client asked with, as the proxy reported it; `None` when it reported none
    /// or neither `http` nor `https`.
    pub scheme: Option<Scheme>,
    /// The host the client asked for, with its port if one was sent, as the proxy reported it:
    /// a name, an IPv4 address or a bracketed IPv6 address. `None` when it reported none or
    /// text that is no host. It is what the client asked for, not a name the server vouches for.
    pub host: Option<String>,
    /// The client certificate forwarded with the request.
    pub certificate: Forwarded,
    /// The subject a proxy forwarded.
    pub subject: Option<String>,
    /// Whether the peer is a trusted proxy that sent its secret, if one is required. Nothing
    /// else here is more than the peer's own address when it is not.
    pub believed: bool,
}

/// The proxies whose headers are believed, and which headers those are: a checked
/// [`ProxyTrust`].
#[derive(Clone)]
pub struct Proxies {
    trusted: Vec<IpNet>,
    address_header: String,
    scheme_header: Option<String>,
    host_header: Option<String>,
    certificate_header: Option<String>,
    certificate_encoding: CertificateEncoding,
    certificate_verified: bool,
    subject_header: Option<String>,
    secret_header: Option<String>,
    // SHA-256 of each secret: the digests compare in one length whatever a header holds.
    secrets: Vec<[u8; 32]>,
    max_certificates: Limit,
    max_certificate_bytes: Limit,
}

impl fmt::Debug for Proxies {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("Proxies")
            .field("trusted", &self.trusted)
            .field("address_header", &self.address_header)
            .field("scheme_header", &self.scheme_header)
            .field("host_header", &self.host_header)
            .field("certificate_header", &self.certificate_header)
            .field("certificate_encoding", &self.certificate_encoding)
            .field("certificate_verified", &self.certificate_verified)
            .field("subject_header", &self.subject_header)
            .field("secret_header", &self.secret_header)
            .field("secrets", &self.secrets.len())
            .finish_non_exhaustive()
    }
}

impl Proxies {
    /// Checks `trust`, with `secrets` the values the proxy may send in `secret_header` (several
    /// while one is being replaced by another).
    ///
    /// # Errors
    ///
    /// A [`TrustError`] naming the key and the entry: a `trusted` entry that is no address or network, is
    /// `any` or a network of prefix 0, or is an IPv4-mapped network whose prefix is under 96; a
    /// `scheme_header` or `host_header` beside an `address_header` of `forwarded`; a header name
    /// no header has; `secret_header` with no secret, a secret with no `secret_header`, or an
    /// empty secret; a `subject_header` without `certificate_verified`. A secret is never
    /// quoted.
    pub fn new(trust: &ProxyTrust, secrets: &[&[u8]]) -> Result<Proxies, TrustError> {
        let trusted = trust
            .trusted
            .iter()
            .map(|entry| network(entry))
            .collect::<Result<Vec<_>, _>>()?;
        let address_header = header_name("address_header", &trust.address_header)?;
        let optional = |key: &'static str, name: &Option<String>| {
            name.as_deref()
                .map(|name| header_name(key, name))
                .transpose()
        };
        let scheme_header = optional("scheme_header", &trust.scheme_header)?;
        let host_header = optional("host_header", &trust.host_header)?;
        if address_header == "forwarded" {
            for (key, given) in [
                ("scheme_header", &trust.scheme_header),
                ("host_header", &trust.host_header),
            ] {
                if let Some(name) = given {
                    return Err(TrustError::at(
                        key,
                        name,
                        "`forwarded` carries the scheme and the host itself",
                    ));
                }
            }
        }
        let subject_header = optional("subject_header", &trust.subject_header)?;
        if let (Some(name), false) = (&trust.subject_header, trust.certificate_verified) {
            return Err(TrustError::at(
                "subject_header",
                name,
                "a subject is only a name, which anybody can put in a certificate: it needs a proxy \
                 that verifies certificates, and `certificate_verified` to say so",
            ));
        }
        let secret_header = optional("secret_header", &trust.secret_header)?;
        match (&secret_header, secrets.is_empty()) {
            (Some(_), true) => {
                return Err(TrustError::of(
                    "secret_header",
                    "set, and no secret was given",
                ));
            }
            (None, false) => {
                return Err(TrustError::of(
                    "secret_header",
                    "not set, and a secret was given",
                ));
            }
            _ => {}
        }
        if secrets.iter().any(|secret| secret.is_empty()) {
            return Err(TrustError::of("secret_header", "a secret is empty"));
        }
        Ok(Proxies {
            trusted,
            address_header,
            scheme_header,
            host_header,
            certificate_header: optional("certificate_header", &trust.certificate_header)?,
            certificate_encoding: trust.certificate_encoding,
            certificate_verified: trust.certificate_verified,
            subject_header,
            secret_header,
            secrets: secrets
                .iter()
                .map(|secret| Sha256::digest(secret).into())
                .collect(),
            max_certificates: trust.max_certificates,
            max_certificate_bytes: trust.max_certificate_bytes,
        })
    }

    /// Whether a certificate header is set and `trusted` names somebody: whether
    /// [`read`](Self::read) can answer with a certificate for a peer known by its address. A host
    /// that passes [`PeerTrust::Trusted`] knows that one itself: it needs only the header.
    pub fn forwards_certificates(&self) -> bool {
        self.certificate_header.is_some() && !self.trusted.is_empty()
    }

    /// Who sent a request with `headers` (names compared without case, values as sent) over a
    /// connection from `peer`.
    ///
    /// Nothing is believed from a peer that is not trusted, or that does not send one of the
    /// secrets when `secret_header` is set: the caller then has `believed` false, no scheme,
    /// host, certificate or subject, and as address the peer's own (`None` for
    /// [`PeerTrust::Untrusted`] and [`PeerTrust::Trusted`]). A caller may log a header that came
    /// from a peer it does not believe.
    pub fn read(&self, peer: PeerTrust, headers: &[(&str, &[u8])]) -> Caller {
        let own = match peer {
            PeerTrust::Address(address) => Some(address.to_canonical()),
            PeerTrust::Trusted | PeerTrust::Untrusted => None,
        };
        let trusted = match peer {
            PeerTrust::Address(_) => own.is_some_and(|address| self.trusts(address)),
            PeerTrust::Trusted => true,
            PeerTrust::Untrusted => false,
        };
        if !trusted || !self.sent_secret(headers) {
            return Caller {
                address: own,
                ..Caller::default()
            };
        }
        let Reported {
            address,
            scheme,
            host,
        } = self.reported(headers);
        Caller {
            address,
            scheme,
            host,
            certificate: self.certificate(headers),
            subject: self.subject(headers),
            believed: true,
        }
    }

    fn trusts(&self, address: IpAddr) -> bool {
        self.trusted.iter().any(|network| network.contains(address))
    }

    /// Whether the one value of the secret header is one of the secrets, or none is required.
    /// Every secret is compared, whichever the first ones said.
    fn sent_secret(&self, headers: &[(&str, &[u8])]) -> bool {
        let Some(name) = &self.secret_header else {
            return true;
        };
        let values = named(headers, name);
        let [given] = values.as_slice() else {
            return false;
        };
        let given: [u8; 32] = Sha256::digest(given.trim_ascii()).into();
        let mut found = Choice::from(0);
        for secret in &self.secrets {
            found |= secret.ct_eq(&given);
        }
        found.into()
    }

    /// What a believed proxy reported of the client.
    fn reported(&self, headers: &[(&str, &[u8])]) -> Reported {
        if self.address_header == "forwarded" {
            return self.forwarded(headers).unwrap_or_default();
        }
        Reported {
            address: self.client_address(headers),
            scheme: one_value(headers, self.scheme_header.as_deref()).and_then(Scheme::parse),
            host: one_value(headers, self.host_header.as_deref()).and_then(checked_host),
        }
    }

    /// The walk of [`client_address`](Self::client_address) over each `for` of the `forwarded`
    /// header, with the scheme and host of the element it stops at: the one the outermost
    /// trusted proxy wrote. An element that is not well formed or whose `for` is no address ends
    /// the walk, never skipped, for what stands left of it is the client's own text.
    fn forwarded(&self, headers: &[(&str, &[u8])]) -> Option<Reported> {
        for value in named(headers, &self.address_header).into_iter().rev() {
            let mut rest = Some(value);
            while let Some(text) = rest {
                let (element, before) = rfc7239::last_element(text)?;
                let node = std::str::from_utf8(element.node.as_deref()?).ok()?;
                let address = node_address(node, Syntax::Forwarded)?;
                if !self.trusts(address) {
                    return Some(Reported {
                        address: Some(address),
                        scheme: as_text(&element.proto).and_then(Scheme::parse),
                        host: as_text(&element.host).and_then(checked_host),
                    });
                }
                rest = before;
            }
        }
        None
    }

    /// The first hop from the right of the address header that is no trusted proxy. A header
    /// sent twice is one list, in order. What stands left of that hop is the client's own text
    /// and is not read.
    fn client_address(&self, headers: &[(&str, &[u8])]) -> Option<IpAddr> {
        for value in named(headers, &self.address_header).into_iter().rev() {
            for hop in std::str::from_utf8(value).ok()?.rsplit(',') {
                let hop = node_address(hop.trim(), Syntax::List)?;
                if !self.trusts(hop) {
                    return Some(hop);
                }
            }
        }
        None
    }

    fn certificate(&self, headers: &[(&str, &[u8])]) -> Forwarded {
        let Some(name) = &self.certificate_header else {
            return Forwarded::Absent;
        };
        let value = match named(headers, name).as_slice() {
            [] => return Forwarded::Absent,
            [one] => *one,
            _ => return Forwarded::Unreadable,
        };
        if !self.max_certificate_bytes.allows(value.len()) {
            return Forwarded::Unreadable;
        }
        let Ok(text) = std::str::from_utf8(value) else {
            return Forwarded::Unreadable;
        };
        let text = text.trim();
        if text.is_empty() {
            return Forwarded::Absent;
        }
        self.certificate_encoding
            .decode(text, self.max_certificates)
            .and_then(|chain| presented(chain, self.certificate_verified))
            .map_or(Forwarded::Unreadable, |presented| {
                Forwarded::Certificate(Box::new(presented))
            })
    }

    fn subject(&self, headers: &[(&str, &[u8])]) -> Option<String> {
        let name = self.subject_header.as_ref()?;
        let values = named(headers, name);
        let [value] = values.as_slice() else {
            return None;
        };
        let subject = std::str::from_utf8(value).ok()?.trim();
        (!subject.is_empty()).then(|| subject.to_owned())
    }
}

/// The part of a [`Caller`] that the address, scheme and host headers give.
#[derive(Default)]
struct Reported {
    address: Option<IpAddr>,
    scheme: Option<Scheme>,
    host: Option<String>,
}

/// How a header writes a hop.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Syntax {
    /// One of a list of addresses: `192.0.2.1`, `2001:db8::1`, or either with a port, the IPv6
    /// one in brackets then.
    List,
    /// The `for` of RFC 7239: an IPv6 address only in brackets, and a port may be obfuscated
    /// (`_name`).
    Forwarded,
}

/// The address of a hop, its port left out.
fn node_address(node: &str, syntax: Syntax) -> Option<IpAddr> {
    if let Ok(address) = node.parse::<IpAddr>() {
        let bare = syntax == Syntax::List || address.is_ipv4();
        return bare.then(|| address.to_canonical());
    }
    let (address, port) = match node.strip_prefix('[') {
        Some(rest) => {
            let (address, port) = bracketed(rest)?;
            (IpAddr::V6(address), port)
        }
        None => {
            let (address, port) = node.split_once(':')?;
            (IpAddr::V4(address.parse().ok()?), Some(port))
        }
    };
    let obfuscated = |port: &str| {
        syntax == Syntax::Forwarded
            && port.strip_prefix('_').is_some_and(|name| {
                !name.is_empty()
                    && name
                        .bytes()
                        .all(|byte| byte.is_ascii_alphanumeric() || b"._-".contains(&byte))
            })
    };
    port.is_none_or(|port| is_port(port) || obfuscated(port))
        .then(|| address.to_canonical())
}

/// An IPv6 address and the port after it, from the text following the `[`.
fn bracketed(rest: &str) -> Option<(Ipv6Addr, Option<&str>)> {
    let (address, rest) = rest.split_once(']')?;
    let port = match rest {
        "" => None,
        _ => Some(rest.strip_prefix(':')?),
    };
    Some((address.parse().ok()?, port))
}

fn is_port(text: &str) -> bool {
    text.bytes().all(|byte| byte.is_ascii_digit()) && text.parse::<u16>().is_ok()
}

/// `text` when it is a host with an optional port: dot-separated labels of ASCII letters, digits,
/// `-` and `_` (an IPv4 address among them), or an IPv6 address in brackets.
fn checked_host(text: &str) -> Option<String> {
    let port = match text.strip_prefix('[') {
        Some(rest) => bracketed(rest)?.1,
        None => {
            let (name, port) = match text.split_once(':') {
                Some((name, port)) => (name, Some(port)),
                None => (text, None),
            };
            let label = |label: &str| {
                !label.is_empty()
                    && label
                        .bytes()
                        .all(|byte| byte.is_ascii_alphanumeric() || b"-_".contains(&byte))
            };
            let name = name.strip_suffix('.').unwrap_or(name);
            if !name.split('.').all(label) {
                return None;
            }
            port
        }
    };
    port.is_none_or(is_port).then(|| text.to_owned())
}

/// A value of a `forwarded` element, when it has one that is text.
fn as_text(value: &Option<Vec<u8>>) -> Option<&str> {
    std::str::from_utf8(value.as_deref()?).ok()
}

/// The value of the header called `name` when it is sent once and is text.
fn one_value<'a>(headers: &[(&str, &'a [u8])], name: Option<&str>) -> Option<&'a str> {
    let values = named(headers, name?);
    let [value] = values.as_slice() else {
        return None;
    };
    Some(std::str::from_utf8(value).ok()?.trim())
}

/// The values of every header called `name`, in the order sent.
fn named<'a>(headers: &[(&str, &'a [u8])], name: &str) -> Vec<&'a [u8]> {
    headers
        .iter()
        .filter(|(key, _)| key.eq_ignore_ascii_case(name))
        .map(|(_, value)| *value)
        .collect()
}

/// A chain every certificate of which parses, the first as the leaf.
fn presented(chain: Vec<Vec<u8>>, verified: bool) -> Option<Presented> {
    let leaf = CertificateFields::parse(chain.first()?).ok()?;
    chain
        .iter()
        .skip(1)
        .all(|der| CertificateFields::parse(der).is_ok())
        .then_some(Presented {
            chain,
            leaf,
            verified,
        })
}

/// A `trusted` entry as a network that is not every address.
fn network(entry: &str) -> Result<IpNet, TrustError> {
    let refused = |why: &str| TrustError::at("trusted", entry, why);
    let network = entry
        .parse::<IpNet>()
        .map_err(|why| refused(&why.to_string()))?;
    match network {
        IpNet::Any | IpNet::V4(_, 0) | IpNet::V6(_, 0) => {
            return Err(refused("that would trust every address"));
        }
        IpNet::V4(..) if entry.contains(':') => {
            // `::ffff:a.b.c.d/N` is read as the IPv4 network of prefix N - 96, and a prefix under 96
            // would be read as an IPv4 one of that length.
            let prefix = entry
                .split_once('/')
                .and_then(|(_, prefix)| prefix.trim().parse::<u8>().ok());
            if prefix.is_some_and(|prefix| prefix < 96) {
                return Err(refused("a mapped network's prefix is 96 or more"));
            }
        }
        _ => {}
    }
    Ok(network)
}

/// Whether `byte` may be in a token as RFC 9110 section 5.6.2 has it.
fn is_token_byte(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || b"!#$%&'*+-.^_`|~".contains(&byte)
}

/// A header name in lower case, which is a token.
fn header_name(key: &'static str, given: &str) -> Result<String, TrustError> {
    let name = given.trim();
    if name.is_empty() || !name.bytes().all(is_token_byte) {
        return Err(TrustError::at(key, given, "not a header's name"));
    }
    Ok(name.to_ascii_lowercase())
}
