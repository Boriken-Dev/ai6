# `coqui-access-claims` — API header

Header-file-style reference for the `coqui-access-claims` crate: every public item with its
signature, contract and gotchas. It ships inside the package and is self-contained.
Development documentation lives with the source at
<https://github.com/Boriken-Dev/coqui-access>.

MSRV Rust 1.89. No Cargo features. Depends on `coqui-access`, `coqui-builder`, `coqui-net-acl`,
`coqui-peer-tls` (feature `fields`), `x509-parser`, `sha2`, `subtle`, `data-encoding`,
`percent-encoding` and `rustls-pki-types`. No `unsafe` code. Reads no file and no environment
variable.

```rust
pub fn of_certificate(der: &[u8]) -> Option<coqui_access::Claims>;
pub fn public_key_hash(der: &[u8]) -> Option<String>;        // "sha256:<hex>" of the SubjectPublicKeyInfo
pub fn public_key_info_hash(info: &[u8]) -> String;
```

- `of_certificate` returns the certificate's named fields as `coqui-peer-tls`'s
  `CertificateFields::to_map` writes them (`subject.cn`, `san.upn`, `san.email`, `san.dns`,
  `san.uri`, `san.ip`, `fingerprint`, ...) with `subject`, `issuer` and `serial` renamed
  `subject.dn`, `issuer.dn` and `serial.hex`, plus `serial.reversed` (the serial's bytes last
  first), `spki` and the DER in `Claims::certificate`. `None` when the DER does not parse.
- The claims are what the certificate says, not proof of anything: whoever builds a lookup from
  them must have had the transport prove the key (`secure`) or a trusted proxy vouch for it.

## `forwarded`: who a proxied request comes from

A reverse proxy in front of a server reports the client's address and, when it verified one, the
client's certificate, in headers. `forwarded` says which peers' headers are believed and reads them,
for a server with its own HTTP stack (the `coqui-access-proxy` provider is built on it).

```rust
pub const DEFAULT_MAX_CERTIFICATES: Limit;        // 8
pub const DEFAULT_MAX_CERTIFICATE_BYTES: Limit;   // 16 384
pub const DEFAULT_ADDRESS_HEADER: &str;           // "x-forwarded-for"
pub fn default_address_header() -> String;

pub enum CertificateEncoding { Auto /* default */, PemUrl, DerBase64, Xfcc }   // coqui_builder::Leaf: "auto" | "pem-url" | "der-base64" | "xfcc"

pub struct ProxyTrust {                    // coqui_builder::Describe, non_exhaustive; Default trusts nobody
    pub trusted: Vec<String>,              // addresses and networks; `any` and a /0 refused
    pub address_header: String,            // default "x-forwarded-for"; `forwarded` is read as RFC 7239
    pub scheme_header: Option<String>,     // e.g. "x-forwarded-proto"; default none; refused beside `forwarded`
    pub host_header: Option<String>,       // e.g. "x-forwarded-host"; default none; refused beside `forwarded`
    pub certificate_header: Option<String>,
    pub certificate_encoding: CertificateEncoding,
    pub certificate_verified: bool,        // default false: whether the proxy checks the certificate against an authority
    pub subject_header: Option<String>,    // for a proxy that forwards only the subject; needs certificate_verified
    pub secret_header: Option<String>,     // the proxy must also send one of the secrets given to `new`
    pub max_certificates: Limit,           // default 8; a count or `none`
    pub max_certificate_bytes: Limit,      // default 16 384; a count or `none`
}

pub struct Proxies;                        // a checked ProxyTrust; Clone; Debug shows no secret
impl Proxies {
    pub fn new(trust: &ProxyTrust, secrets: &[&[u8]]) -> Result<Proxies, TrustError>;
    pub fn forwards_certificates(&self) -> bool;    // a certificate header is set and somebody can be trusted
    pub fn read(&self, peer: PeerTrust, headers: &[(&str, &[u8])]) -> Caller;   // names compared without case
}

pub struct TrustError;                     // Debug, Clone, PartialEq, Eq, Display, std::error::Error
impl TrustError { pub fn key(&self) -> &str; pub fn entry(&self) -> Option<&str>; pub fn reason(&self) -> &str; }

pub enum PeerTrust { Address(IpAddr), Trusted, Untrusted }   // Trusted: a socket only the proxy can reach
impl PeerTrust { pub fn parse(peer: Option<&str>) -> PeerTrust; }   // "addr" or "addr:port"; else Untrusted

pub struct Caller { pub address: Option<IpAddr>, pub scheme: Option<Scheme>, pub host: Option<String>,
                    pub certificate: Forwarded, pub subject: Option<String>, pub believed: bool }
pub enum Scheme { Http, Https }            // Copy; fn as_str(self) -> &'static str: "http" | "https"
pub enum Forwarded { Absent /* default */, Unreadable, Certificate(Box<Presented>) }
pub struct Presented { pub chain: Vec<Vec<u8>>, pub leaf: CertificateFields, pub verified: bool }   // leaf first
impl Presented { pub fn fingerprint(&self) -> String; pub fn expired(&self, now: i64) -> bool; }
```

- **The front proxy must verify the certificate and must strip these headers from what a client
  sends.** A trusted peer vouches for what it forwards: no CA and no key proof is checked here. A
  proxy that accepts a certificate it did not verify, or that passes on a header a client wrote,
  makes a name that anyone chose. Set the headers the proxy overwrites, never ones it passes through.
- **Nothing is believed from a peer that is not trusted**, or from a trusted one that does not send
  one of the secrets when `secret_header` is set. `believed` is then false, `certificate` `Absent`,
  `scheme`, `host` and `subject` `None`, and `address` the peer's own (`None` for `Untrusted` and `Trusted`), which a caller
  may log beside a header such a peer sent. The secrets are compared in constant time, each against the
  header's value, whichever the first ones said; a secret header sent twice is not believed. A secret
  is any non-empty bytes, is kept as its SHA-256 and is never in a `Debug` output or an error.
- **The address** is read from `address_header` from the right, stopping at the first hop that is not a
  trusted proxy: that hop is `address`, or `None` when it does not read (not an address, empty, not
  text). A hop that does not read ends the walk and is **never skipped**: what stands left of it, as of
  the hop answered, is the client's own text and is never looked at. `None` when every hop is a trusted
  proxy or there is no header, never the proxy's own address. A repeated address header is one list, in
  order. A hop may carry a port, which is left out: `192.0.2.1:4711`, `[2001:db8::1]:4711`,
  `[2001:db8::1]`, or bare.
- **`address_header = "forwarded"`** (any case) is read as RFC 7239: elements by comma, pairs by `;`,
  names in any case, values as tokens or quoted strings with their escapes (a comma or `;` inside quotes
  separates nothing), several headers as one list; spaces and tabs may stand around `,` and `;`. The
  same walk goes over each element's `for`, from the right. It ends with no address at an element that
  is not well formed, names `for`, `by`, `proto` or `host` twice, has no `for`, or whose `for` is no
  address (`unknown`, `_hidden`). In `for`, an IPv6 address is bracketed, so quoted, and a port may be
  obfuscated (`_name`). The proxy must write or append its own element: a header it passes through
  untouched is what the client wrote.
- **Scheme and host.** From `forwarded`, they are `proto` and `host` of the **same element** whose `for`
  was answered, the one the outermost trusted proxy wrote, never another's; no address, no scheme and no
  host. Otherwise they are read from `scheme_header` and `host_header`, when named, whether or not there
  is an address: exactly one value is taken as it is, and a list or a header sent twice gives `None`.
  The proxy must overwrite these two, not pass a client's through. `scheme` is `http` or `https` in any
  case, else `None`. `host` is a name (dot-separated labels of ASCII letters, digits, `-`, `_`), an IPv4
  address or a bracketed IPv6 address, with an optional port, else `None`: no userinfo, path, space or
  control character. It is what the client asked for, not a name the server vouches for: check it
  against the server's own names before building an address or an origin from it.
- **A mapped address is the IPv4 address it maps** (`::ffff:a.b.c.d`) in `trusted` (an address or a
  network: `::ffff:10.0.0.0/120` is `10.0.0.0/24`), as the peer, as each hop and in the answer.
- **The certificate** is `Unreadable`, never `Absent`, when the certificate header is sent twice, is
  not text, is longer than `max_certificate_bytes`, holds more than `max_certificates`, or holds one
  that does not parse (every certificate of a chain must, not the leaf alone). It is `Absent` when no
  header is configured, none was sent, or the one sent is empty. Percent decoding leaves `+` alone
  and refuses a `%` without two hex digits. PEM may be folded onto one line by tabs or spaces and may
  hold several blocks with only white space between them.
- **Encodings.** `Auto` tells base64 DER (comma separated) from PEM, plain, percent-encoded or folded,
  by its content, and never reads Envoy's header. `PemUrl` is percent-encoded PEM (nginx
  `$ssl_client_escaped_cert`, AWS ALB); `DerBase64` base64 DER separated by commas (Traefik, HAProxy
  `ssl_c_der,base64`); `Xfcc` the `Cert` of the last element of Envoy's `x-forwarded-client-cert`,
  asked for by name only.
- **The subject** header sent twice, or not text, gives `subject` `None`; it is trimmed, and an empty one
  is `None`.
- **No CA is checked here, and TLS at the proxy proves only that the client holds the key.** Unless the
  proxy also checks the certificate against an authority, anyone can mint a certificate with any name in it.
  `certificate_verified` says the proxy does (default false) and is carried as `Presented::verified`. An
  unverified certificate is good for a pinned fingerprint only; a match by name refuses it. `coqui-access-proxy`
  answers by claims and requires a verifying proxy, so it sets it.
- `forwards_certificates()` is true when a certificate header is set and `trusted` is not empty: whether `read`
  can answer with a certificate for a peer known by its address. A host that passes `PeerTrust::Trusted` needs only
  the header.
- `subject_header` is refused without `certificate_verified`: a subject comes with no fingerprint to pin, and unverified it is
  a name anybody can choose.
- `Presented::fingerprint()` is the text `of_certificate`'s claims hold under `fingerprint`.
- When `address` is `None`, count failed tries against the connection's own address, or one shared
  bucket when it has none; a rule on networks never matches `None`.
- `Proxies::new` fails with a `TrustError`: `key()` is the setting (`trusted`, `address_header`, `scheme_header`,
  `host_header`, `certificate_header`, `subject_header`, `secret_header`), `entry()` the entry or name refused, `reason()` why; its text holds all three and never
  a secret (a missing or empty secret names the key only, `entry()` being `None`). It refuses: a `trusted` entry that is no address or network,
  `any`, a network of prefix 0 (`0.0.0.0/0`, `::/0`, `::ffff:0.0.0.0/96`) or a mapped network with a prefix
  under 96; a `scheme_header` or `host_header` beside an `address_header` of `forwarded`; a header
  name that is no header's name; a `secret_header` with no secret; a secret with no `secret_header`; an
  empty secret.
- `PeerTrust::parse` reads the peer as a socket reports it (`10.0.0.9`, `10.0.0.9:443`, `[::1]:443`).

```rust
use coqui_access_claims::forwarded::{Forwarded, PeerTrust, Proxies, ProxyTrust};

let mut trust = ProxyTrust::default();
trust.trusted = vec!["10.0.0.0/24".to_owned()];
trust.certificate_header = Some("x-client-cert".to_owned());
let proxies = Proxies::new(&trust, &[])?;
// From the request: the socket's peer address and the header pairs.
let caller = proxies.read(
    PeerTrust::Address("10.0.0.7".parse()?),
    &[("X-Forwarded-For", b"203.0.113.9"), ("x-client-cert", b"")],
);
assert_eq!(caller.address, Some("203.0.113.9".parse()?));
assert_eq!(caller.certificate, Forwarded::Absent);
```
