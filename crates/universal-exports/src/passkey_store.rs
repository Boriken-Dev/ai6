//! The passkey provider's tables, kept in the Registry so every gateway sharing it sees the same
//! accounts, registrations waiting and sign-in challenges: a ceremony one gateway begins is
//! finished by another.
//!
//! The tables are [`RegistryTable`]s, as the one-time code provider's are. What a passkey's
//! record keeps of the WebAuthn library (a credential's key, a registration's or a challenge's
//! state) is sealed before it is written and opened when it is read, so the Registry holds none
//! of it in the clear; with no key a record is neither written nor read.

use std::sync::Arc;

use ai6::RegistryBackend;
use coqui_access_kit::Table;
use coqui_access_passkey::{Ceremony, PasskeyAccount, PendingRegistration};

use crate::factor_seal::FactorSealer;
use crate::totp_store::{RegistryTable, Sealable};

/// The family of accounts and their passkeys.
pub(crate) const ACCOUNTS: &str = "passkey";
/// The family of registrations waiting for the browser's answer.
pub(crate) const REGISTRATIONS: &str = "passkey_registering";
/// The family of sign-in challenges waiting for an answer.
pub(crate) const CEREMONIES: &str = "passkey_ceremony";

impl Sealable for PasskeyAccount {
    fn name(&self) -> &str {
        &self.name
    }

    fn secrets_mut(&mut self) -> Vec<(String, &mut String)> {
        self.credentials
            .iter_mut()
            .map(|credential| (credential.id.clone(), &mut credential.key))
            .collect()
    }
}

impl Sealable for PendingRegistration {
    fn name(&self) -> &str {
        &self.name
    }

    fn secrets_mut(&mut self) -> Vec<(String, &mut String)> {
        vec![(String::new(), &mut self.state)]
    }
}

impl Sealable for Ceremony {
    fn name(&self) -> &str {
        &self.challenge
    }

    /// A challenge is what an answer must present, so a log says only what it is.
    fn described(&self) -> String {
        "a sign-in challenge".to_owned()
    }

    fn secrets_mut(&mut self) -> Vec<(String, &mut String)> {
        vec![(String::new(), &mut self.state)]
    }
}

/// The accounts table over `registry`.
pub(crate) fn accounts(
    registry: &Arc<dyn RegistryBackend>,
    sealer: &Arc<FactorSealer>,
) -> Arc<dyn Table<PasskeyAccount>> {
    Arc::new(RegistryTable::new(
        registry.clone(),
        ACCOUNTS,
        sealer.clone(),
    ))
}

/// The table of registrations waiting over `registry`.
pub(crate) fn registrations(
    registry: &Arc<dyn RegistryBackend>,
    sealer: &Arc<FactorSealer>,
) -> Arc<dyn Table<PendingRegistration>> {
    Arc::new(RegistryTable::new(
        registry.clone(),
        REGISTRATIONS,
        sealer.clone(),
    ))
}

/// The table of sign-in challenges waiting over `registry`.
pub(crate) fn ceremonies(
    registry: &Arc<dyn RegistryBackend>,
    sealer: &Arc<FactorSealer>,
) -> Arc<dyn Table<Ceremony>> {
    Arc::new(RegistryTable::new(
        registry.clone(),
        CEREMONIES,
        sealer.clone(),
    ))
}
