# coqui-access-claims

[![Version](https://img.shields.io/badge/version-0.1.0--dev-blue.svg)](https://github.com/Boriken-Dev/coqui-access/blob/main/CHANGELOG.md#unreleased)
[![Rust version](https://img.shields.io/badge/rust-1.89%2B-blue.svg)](https://github.com/Boriken-Dev/coqui-access/blob/main/Cargo.toml)
[![License: MPL-2.0](https://img.shields.io/badge/license-MPL--2.0-blue.svg)](https://github.com/Boriken-Dev/coqui-access/blob/main/LICENSE)
[![Docs](https://img.shields.io/badge/docs-latest-blue.svg)](https://boriken-dev.github.io/coqui-access/rust/coqui_access_claims/)
[![CI](https://img.shields.io/github/actions/workflow/status/Boriken-Dev/coqui-access/test.yml)](https://github.com/Boriken-Dev/coqui-access/actions/workflows/test.yml)

The **claims a client certificate carries**: subject and issuer names, serial, the subject
alternative names (UPN, email, DNS, URI, IP), the fingerprint, the hash of the public key and
the DER itself. The TLS provider (`coqui-access-mtls`) and the one behind a reverse proxy that
forwards the certificate (`coqui-access-proxy`) both build them here, so a matcher sees the
same names whichever way the certificate arrived.

`forwarded` reads the other half of a proxied request: which peers' headers are believed, the
client's address (the first hop from the right that is no trusted proxy, from `x-forwarded-for` or
the RFC 7239 `forwarded` header), the scheme and host the client asked with, and the certificate chain
a proxy forwards, in the encodings nginx, AWS ALB, Traefik, HAProxy and Envoy write it.

**The front proxy must verify the client certificate and must strip these headers from what a client
sends.** A trusted peer vouches for what it forwards; no CA is checked here. TLS at the proxy proves only that the client holds the key: unless the proxy checks the certificate against an authority (`certificate_verified`, carried as `Presented::verified`), the certificate is good for a pinned fingerprint only, never for a match by name.

## Installation

```bash
cargo add coqui-access-claims --git https://github.com/Boriken-Dev/coqui-access
```

## Quick start

```rust
let der: Vec<u8> = Vec::new(); // a DER certificate
assert!(coqui_access_claims::of_certificate(&der).is_none());
```

A server with its own HTTP stack:

```rust
use coqui_access_claims::forwarded::{Forwarded, PeerTrust, Proxies, ProxyTrust};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut trust = ProxyTrust::default();
    trust.trusted = vec!["10.0.0.0/24".to_owned()];
    trust.certificate_header = Some("x-client-cert".to_owned());
    let proxies = Proxies::new(&trust, &[])?;

    // The socket's peer address and the request's headers, as the stack hands them over.
    let caller = proxies.read(
        PeerTrust::Address("10.0.0.7".parse()?),
        &[("X-Forwarded-For", b"203.0.113.9")],
    );
    assert_eq!(caller.address, Some("203.0.113.9".parse()?));
    assert_eq!(caller.certificate, Forwarded::Absent);
    Ok(())
}
```

## API overview

| Item | Purpose |
| --- | --- |
| `of_certificate(der)` | The `Claims` of a leaf certificate; `None` when it does not parse. |
| `public_key_hash(der)` | `sha256:<hex>` of the SubjectPublicKeyInfo. |
| `public_key_info_hash(info)` | The same for a DER `SubjectPublicKeyInfo`. |
| `forwarded::ProxyTrust`, `Proxies`, `TrustError` | Which proxies are believed (`new` checks and says why not, `read` reads a request's headers, `forwards_certificates` says whether a certificate can arrive). |
| `forwarded::Caller`, `Scheme`, `Forwarded`, `Presented`, `PeerTrust` | The answer: address, scheme, host, certificate chain (`Absent`, `Unreadable` or a certificate), subject, `believed`. |
| `forwarded::CertificateEncoding` | `auto` (default), `pem-url`, `der-base64`, `xfcc`. |

## Development

```bash
cargo test -p coqui-access-claims
cargo clippy -p coqui-access-claims --all-targets -- -D warnings
```

### Releasing

This project follows [Semantic Versioning](https://semver.org/) and keeps a
[`CHANGELOG.md`](https://github.com/Boriken-Dev/coqui-access/blob/main/CHANGELOG.md).

## License

MPL-2.0 — see [LICENSE](https://github.com/Boriken-Dev/coqui-access/blob/main/LICENSE).
