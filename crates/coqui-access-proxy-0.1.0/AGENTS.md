# `coqui-access-proxy` — API header

Header-file-style reference for the `coqui-access-proxy` crate: every public item with its
signature, contract and gotchas, so the crate can be used without reading its source. It
ships inside the package and is self-contained. Development documentation lives with the
source at <https://github.com/Boriken-Dev/coqui-access>.

MSRV Rust 1.89. No Cargo features. Depends on `coqui-access`, `coqui-builder`, `guatiao-builder`, `coqui-access-kit` (picks) and
`coqui-access-claims` (`forwarded`: the trusted proxies, the address and the certificate chain, and the certificate's claims). No `unsafe`
code. The loadable library is the separate crate `coqui-access-proxy-plugin`.

```rust
pub struct ProxyWordConfig {               // coqui_builder::Describe; the provider config is guatiao_builder::Described<ProxyWordConfig>
    pub trusted: Vec<String>,            // addresses and CIDR networks (coqui-net-acl IpNet); empty trusts nobody; `any` refused
    pub user_header: Option<String>,     // account name header
    pub certificate_header: Option<String>,          // the client certificate the proxy verified
    pub certificate_encoding: CertificateEncoding,   // default PemUrl (`pem-url`); `auto` tells the encodings apart
    pub subject_header: Option<String>,  // client-certificate subject header
    pub account: Vec<Pick>,              // default default_account(): none, so a forwarded certificate answers by claims
    pub max_certificate_bytes: Limit,    // default 16 384; a count or `none`
}                                        // non_exhaustive; Default = an empty configuration
pub use coqui_access_claims::forwarded::CertificateEncoding;   // Auto, PemUrl, DerBase64, Xfcc: "auto" | "pem-url" | "der-base64" | "xfcc"
pub use coqui_access_claims::forwarded::DEFAULT_MAX_CERTIFICATE_BYTES;   // Limit
pub fn default_account() -> Vec<Pick>;
pub struct ProxyWord;                    // provider id "coqui_access_proxy", kind Authenticator
impl ProxyWord { pub fn new(config: ProxyWordConfig) -> Result<Self, String>; }   // also TryFrom<ProxyWordConfig> and TryFrom<Described<ProxyWordConfig>>
impl Authenticator for ProxyWord { /* name "Trusted reverse proxy", takes::REQUEST */ }
pub fn field_of(subject: &str, field: &str) -> Option<String>;
```

## Behaviour

- `new` returns why a policy is refused, naming the key and the entry (`` `trusted`: `10.0.0.0/33`: ... ``): a `trusted` entry that
  is no address or network, `any` or a network of prefix 0, or a header name that is no header's name.
- `authenticate` looks at `Attempt::peer` (an address or `address:port`), through `coqui_access_claims::forwarded::Proxies`: not
  inside a trusted network gives `Unknown`. For a trusted peer the account comes from `user_header`
  (default `x-remote-user` unless another header is set), as `Lookup { by: "name" }`; else from
  `certificate_header`; else from `subject_header`. A header present more than once, in any
  case, is `Invalid`. Header names match case-insensitively over the ordered `headers` pairs.
- A certificate header longer than `max_certificate_bytes`, with more than 8 certificates, that does not decode, or whose chain holds
  a certificate that does not parse (any of them, not the leaf alone) is `Invalid`. Decoded, the leaf's fields (coqui-peer-tls `CertificateFields::to_map`) go
  through `coqui_access_kit::pick::pick(.., account)`: `Found { by, value }` is
  `Valid(Lookup { by, value })`, `Ambiguous` is `Invalid`, `Absent` falls through to the
  subject header. The proxy verified the certificate; this provider trusts it by the
  proxy's address and checks no CA.
- `pem-url` is URL-encoded PEM (leaf first); `der-base64` comma-separated base64 DER; `xfcc`
  the `Cert` (URL-encoded PEM, quoted or not) of the last comma-separated element, the one
  the nearest proxy wrote; `auto` tells base64 DER from PEM (plain, URL-encoded or folded onto one line by tabs or spaces) by its
  content and never reads Envoy's header.
- **Claims.** A forwarded certificate's leaf is answered with the same claims `coqui-access-mtls`
  gives (`coqui_access_claims::of_certificate`). With `account` picks the lookup is as picked and carries
  `claims`; with `account` **empty** it is `Valid(Lookup { by: "claims", value: "sha256:<fingerprint>",
  claims })`, for the consumer's matcher to tie to a directory account. The certificate is what the proxy
  vouches for (it checked the key; this provider checks no CA). An unreadable certificate is `Invalid`. A
  subject header carries no claims.
- The forwarded certificate is read with `certificate_verified` true: this provider answers by claims and requires a proxy that
  verifies the certificate against its CA.
- **The front proxy must verify the client certificate and must strip these headers from what a client sends** (the account,
  certificate and subject headers it overwrites). This provider trusts what a trusted
  proxy forwards and checks no CA and no key proof. A proxy set to accept certificates it did not
  verify (nginx `ssl_verify_client optional_no_ca`, HAProxy `verify optional` with
  `ca-ignore-err all` or `crt-ignore-err all`, Envoy without a validation context) forwards a
  certificate anyone can mint, and a name read from it names whoever the sender chose. Configure
  the proxy to verify against the CA and to refuse or drop the header otherwise, or have the
  consumer pin the certificate afterwards (`coqui-access-mtls` pins, or an `AuthorizedFile` pin
  source asked after the match), so that the forwarded certificate alone is never enough.
- The default `account` is empty: a forwarded certificate answers `by: "claims"` and the consumer's matcher
  (default: the UPN, then the email address) ties it to an account. A subject header, which has no
  certificate to make claims of, then names its common name, by `name`. Set `account` picks to name the
  account in the provider as before.
- A pick whose `by` is `filter` or `claims` is refused when the provider is built (`ProxyWord::new`
  returns `Err`): a pick names a directory attribute; only a matcher rule makes a filter.
- A subject header becomes the fields `subject` (the whole text) and `subject.<attribute>` in
  lower case (`emailAddress` as `subject.email`), read by the same picks. No usable identity
  is `Unknown`.
- An IP address a certificate carries as a DNS name counts as an IP for a `san.ip` pick
  (`Pick::ip_in_dns`, on by default), compared in one spelling.
- IPv4-mapped IPv6 peers match IPv4 networks, and a mapped network (`::ffff:10.0.0.0/120`)
  is the IPv4 network it maps (`10.0.0.0/24`). `any` is refused: trusting every address is
  not a reverse proxy. Groups are never read from headers.
- `field_of` honours escaped commas and also reads slash-separated subjects.
