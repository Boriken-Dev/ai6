// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Who signs what a node answers by, and who checks it: the roots a Station pins.
//!
//! The gateway signs grants, people's answers and enrolled keys with a key a root certified for
//! `host-grants` ([`SignerSealer`]). A Station signs its own node record and a key's proof with the
//! key its Station certificate names ([`VaultSealer`]). A node checks both against the roots in its
//! own trust file and the revocations it has read ([`TrustChecker`]); the Registry is only where
//! the documents are kept.

use std::sync::Arc;

use super::node_grants::{Checker, Role, Sealer, Signed};
use crate::directorates::q::sealing::{
    Certificate, Purpose, Signer, StationCertificate, Trust, Vault,
};

/// The gateway's key as the signer of host documents.
pub struct SignerSealer(pub Signer);

impl Sealer for SignerSealer {
    fn sign(&self, statement: &[u8], _at: f64) -> Result<(String, String), String> {
        self.0.sign_host_statement(statement)
    }
}

/// A Station's own key and certificate as the signer of its documents.
pub struct VaultSealer(pub Arc<Vault>);

impl Sealer for VaultSealer {
    fn sign(&self, statement: &[u8], at: f64) -> Result<(String, String), String> {
        self.0.sign_as_station(statement, at)
    }
}

/// Checks signatures against the roots of a Station's trust.
pub struct TrustChecker(pub Trust);

impl Checker for TrustChecker {
    fn check(
        &self,
        role: &Role,
        signer: &str,
        statement: &[u8],
        signature: &str,
        now: f64,
    ) -> Result<Signed, String> {
        match role {
            Role::Gateway => {
                let certificate = Certificate::from_json(signer)
                    .ok_or("its signer's certificate is unreadable")?;
                self.0
                    .verify_host_statement(&certificate, statement, signature, now)?;
                Ok(Signed {
                    headquarters_eligible: false,
                    subject: certificate.subject,
                    serial: certificate.serial,
                })
            }
            Role::Station(station) => {
                let held = StationCertificate::from_json(signer)
                    .ok_or("its signer's certificate is unreadable")?;
                let purposes = self
                    .0
                    .verify_station_statement(station, &held, statement, signature, now)?;
                Ok(Signed {
                    headquarters_eligible: purposes.contains(&Purpose::Headquarters),
                    subject: held.certificate.subject.clone(),
                    serial: held.certificate.serial,
                })
            }
        }
    }
}

/// The checker of a Station's vault: its trust, as the revocations it has read stand.
pub struct VaultChecker(pub Arc<Vault>);

impl Checker for VaultChecker {
    fn check(
        &self,
        role: &Role,
        signer: &str,
        statement: &[u8],
        signature: &str,
        now: f64,
    ) -> Result<Signed, String> {
        TrustChecker(self.0.trust().clone()).check(role, signer, statement, signature, now)
    }
}

/// A Station's own key as the signer of its documents, where there is no vault: what a test or a
/// tool that holds the key and certificate itself signs with.
pub struct StationSealer(pub crate::directorates::q::sealing::StationSigner);

impl Sealer for StationSealer {
    fn sign(&self, statement: &[u8], _at: f64) -> Result<(String, String), String> {
        Ok(self.0.sign_statement(statement))
    }
}

/// A root, a gateway key and Stations certified by it: the authority a node's documents are made
/// under, for tests.
#[doc(hidden)]
pub mod fixtures {
    use std::sync::Arc;

    use super::{SignerSealer, StationSealer, TrustChecker};
    use crate::directorates::q::sealing::{
        Certificate, Purpose, SealingKey, Signer, SigningKey, StationCertificate, StationSigner,
        Trust,
    };

    /// A root and what it certified.
    pub struct Authority {
        root: SigningKey,
    }

    impl Default for Authority {
        fn default() -> Self {
            Self::new()
        }
    }

    impl Authority {
        /// A new root.
        #[must_use]
        pub fn new() -> Self {
            Self {
                root: SigningKey::generate(),
            }
        }

        /// The trust a Station that pins this root holds.
        #[must_use]
        pub fn trust(&self) -> Trust {
            Trust::strict(vec![self.root.public_key()])
        }

        /// A checker over [`trust`](Self::trust).
        #[must_use]
        pub fn checker(&self) -> TrustChecker {
            TrustChecker(self.trust())
        }

        /// A gateway key this root certified for host grants.
        #[must_use]
        pub fn gateway(&self) -> SignerSealer {
            SignerSealer(self.gateway_signer(Purpose::HostGrants))
        }

        /// A gateway key certified for `purpose` alone.
        #[must_use]
        pub fn gateway_signer(&self, purpose: Purpose) -> Signer {
            let key = SigningKey::generate();
            let certificate = Certificate::issue(
                &self.root,
                "gateway",
                &key.public_key(),
                [purpose].into(),
                1,
                (0.0, 4_000_000_000.0),
            );
            Signer::new(Arc::new(key), certificate)
        }

        /// `station`, certified by this root; Headquarters-eligible when `headquarters`.
        #[must_use]
        pub fn station(&self, station: &str, headquarters: bool) -> StationSealer {
            self.station_with(Arc::new(SigningKey::generate()), station, headquarters, 1)
        }

        /// `station` with `key` and certificate serial `serial`.
        #[must_use]
        pub fn station_with(
            &self,
            key: Arc<SigningKey>,
            station: &str,
            headquarters: bool,
            serial: u64,
        ) -> StationSealer {
            let certificate = StationCertificate {
                certificate: Certificate::issue_station(
                    &self.root,
                    station,
                    &SealingKey::generate().public_key().to_text(),
                    &key.public_key(),
                    headquarters,
                    serial,
                    (0.0, 4_000_000_000.0),
                ),
                issuer: None,
            };
            StationSealer(StationSigner::new(key, certificate))
        }
    }
}
