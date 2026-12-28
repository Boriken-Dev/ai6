// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The HTTPS trust of an AI6 client: the operating system's roots, and a deployment's own
//! authorities besides.

use std::path::Path;

use coqui_syshttp::tls::Trust;
use rustls_pki_types::CertificateDer;
#[cfg(feature = "http")]
use ureq::tls::{Certificate, RootCerts, TlsConfig};

/// The system's trust; with `certificates` (DER), the system's roots and those authorities.
///
/// The operating system's own verifier cannot be handed an extra root, so a trust with added
/// authorities checks the chain against the roots the system lists and those authorities.
#[must_use]
pub fn trust(certificates: &[Vec<u8>]) -> Trust {
    if certificates.is_empty() {
        return Trust::System;
    }
    let mut roots = rustls_native_certs::load_native_certs().certs;
    roots.extend(certificates.iter().cloned().map(CertificateDer::from));
    Trust::Roots(roots)
}

/// The certificates (DER) in the PEM file `ca_file`.
///
/// # Errors
///
/// A message naming `ca_file` when the path is relative (Stations share the records that name
/// it) or the file cannot be read as certificates.
pub fn authorities(ca_file: &Path) -> Result<Vec<Vec<u8>>, String> {
    if !ca_file.is_absolute() {
        return Err(format!(
            "ca_file must be an absolute path, since Stations share this record: {}",
            ca_file.display()
        ));
    }
    crate::bootstrap::read_ca_file(ca_file).map_err(|e| format!("ca_file: {e}"))
}

/// A ureq TLS configuration that trusts the system's roots, for a client that makes its own
/// connections (a fetch with an address guard cannot go through the system's connector). Read
/// once.
#[cfg(feature = "http")]
#[must_use]
pub fn system_roots() -> TlsConfig {
    static ROOTS: std::sync::OnceLock<TlsConfig> = std::sync::OnceLock::new();
    ROOTS
        .get_or_init(|| {
            let roots: Vec<Certificate<'static>> = rustls_native_certs::load_native_certs()
                .certs
                .iter()
                .map(|root| Certificate::from_der(root.as_ref()).to_owned())
                .collect();
            TlsConfig::builder()
                .root_certs(RootCerts::Specific(std::sync::Arc::new(roots)))
                .unversioned_rustls_crypto_provider(std::sync::Arc::new(
                    rustls::crypto::ring::default_provider(),
                ))
                .build()
        })
        .clone()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_ca_file_must_be_absolute_and_readable() {
        let relative = authorities(Path::new("ca.pem")).unwrap_err();
        assert!(relative.contains("absolute"), "{relative}");
        let missing = std::env::temp_dir().join("ai6-tls-no-such-ca.pem");
        let error = authorities(&missing).unwrap_err();
        assert!(error.starts_with("ca_file: "), "{error}");
    }

    #[test]
    fn no_added_authority_is_the_systems_own_trust() {
        assert!(matches!(trust(&[]), Trust::System));
    }

    #[test]
    fn an_added_authority_stays_beside_the_roots_the_system_lists() {
        let Trust::Roots(roots) = trust(&[vec![1, 2, 3]]) else {
            panic!("a list of roots");
        };
        assert_eq!(roots.last().map(AsRef::as_ref), Some(&[1u8, 2, 3][..]));
        assert_eq!(
            roots.len(),
            rustls_native_certs::load_native_certs().certs.len() + 1
        );
    }
}
