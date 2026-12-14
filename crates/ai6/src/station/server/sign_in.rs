//! The credentials a provider's own sign-in made, as this Station reads them for a Run or a usage read.
//!
//! They are sealed in the Registry (`directorates::q::sign_in`) and renewed by the provider's own renewal round; this
//! is the Station's side of reading them: the value of one credential, opened from the vault when a Run or a read
//! asks and handed on to the one place that uses it. Nothing here keeps a value, and no message holds one.

use std::fmt;
use std::sync::Arc;

use crate::directorates::q::logins::LoginError;
use crate::directorates::q::sealing::{Vault, VaultError};
use crate::directorates::q::sign_in::{self, SignedIn};
use crate::directorates::q::{Account, AccountPool};
use crate::directorates::registry::accounts::AccountRef;

use super::DaemonState;

/// A sealed sign-in this Station may open, named by the account it is sealed as.
#[derive(Clone)]
pub(super) struct Sealed {
    vault: Arc<Vault>,
    account: AccountRef,
    /// The address the record names now, which the credentials must have been made for.
    record_base_url: Option<String>,
}

impl fmt::Debug for Sealed {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Sealed")
            .field("account", &self.account)
            .finish()
    }
}

impl PartialEq for Sealed {
    fn eq(&self, other: &Self) -> bool {
        self.account == other.account
    }
}

impl Eq for Sealed {}

impl Sealed {
    /// The sign-in `account` of `pool` holds, through this Station's vault.
    ///
    /// # Errors
    ///
    /// That this Station has no sealing key.
    pub(super) fn of(
        state: &DaemonState,
        pool: &AccountPool,
        account: &Account,
    ) -> Result<Self, String> {
        let vault = state
            .station
            .credentials
            .accounts
            .logins
            .vault()
            .cloned()
            .ok_or_else(|| {
                format!(
                    "account {}/{} takes its credentials from a sign-in sealed in the Registry, and this Station has no sealing key",
                    pool.id(),
                    account.name()
                )
            })?;
        Ok(Self {
            vault,
            account: AccountRef::new(pool.id(), account.name()),
            record_base_url: account
                .provided()
                .and_then(|provided| provided.base_url())
                .map(str::to_owned),
        })
    }

    /// Why the sign-in could not be opened, in words that name the account and no value.
    fn why(&self, error: &LoginError) -> String {
        let name = format!("{}/{}", self.account.pool, self.account.account);
        match error {
            LoginError::Vault(VaultError::NotFound) => format!(
                "account {name} has no sign-in sealed: run `ai6 pools sign-in {} {}`",
                self.account.pool, self.account.account
            ),
            LoginError::Vault(VaultError::NotNamed) => {
                format!("account {name}'s sign-in is not sealed to this Station")
            }
            other => format!("account {name}'s sign-in could not be opened: {other}"),
        }
    }

    /// Refuses credentials that were made for another address than the record names now.
    fn check(&self, signed: &SignedIn) -> Result<(), String> {
        if signed.made_for(self.record_base_url.as_deref()) {
            Ok(())
        } else {
            Err(sign_in::address_changed(&self.account))
        }
    }

    /// The keys the sealed sign-in holds, or `None` when it cannot be opened (it is not sealed yet, or not to this
    /// Station): then the kind's own credential keys are what the account is taken to hold, and a Run says why it
    /// cannot read one.
    ///
    /// # Errors
    ///
    /// That the sign-in was made for another address than the record names.
    pub(super) fn keys(&self) -> Result<Option<Vec<String>>, String> {
        let Ok((signed, _)) = sign_in::open(&self.vault, &self.account) else {
            return Ok(None);
        };
        self.check(&signed)?;
        Ok(Some(signed.keys().map(str::to_owned).collect()))
    }

    /// Runs `use_value` on the value of the credential `key`, which is overwritten when it returns.
    ///
    /// # Errors
    ///
    /// Why the sign-in cannot be opened, or that it holds no such credential.
    pub(super) fn expose<T>(
        &self,
        key: &str,
        use_value: impl FnOnce(&str) -> T,
    ) -> Result<T, String> {
        let (signed, _) = sign_in::open(&self.vault, &self.account).map_err(|e| self.why(&e))?;
        self.check(&signed)?;
        signed.get(key).map(use_value).ok_or_else(|| {
            format!(
                "account {}/{}'s sign-in holds no credential {key:?}",
                self.account.pool, self.account.account
            )
        })
    }
}
