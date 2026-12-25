//! The accounts of the pools a Station's configuration declares, written to the Registry together.

use std::io;

use crate::directorates::registry::accounts::{AccountProfile, AccountRef, AccountStore};

/// Declares `batch` as `station`'s profiles, in one write where the Registry takes one, and
/// names each account the Registry refused with `refused`'s line; the others are declared.
pub(super) fn declare_together<S: AccountStore + ?Sized>(
    intake: &S,
    station: &str,
    batch: &[(AccountRef, AccountProfile)],
    refused: impl Fn(&AccountRef, &io::Error) -> String,
) {
    let answers = intake.declare_accounts(station, batch);
    for ((account, _), answer) in batch.iter().zip(answers) {
        if let Err(error) = answer {
            tracing::warn!("{}", refused(account, &error));
        }
    }
}
