//! The logins a person let every certified Station hold: the choice itself, kept beside the account, so that
//! a Station certified later is sealed to as well. A login that is not here is sealed to the Stations its
//! [`LoginState`](super::accounts::LoginState) names and to no other.

use std::collections::BTreeSet;
use std::fs;
use std::io;
use std::path::PathBuf;

use super::accounts::{AccountRef, validate_ref};
use super::store::FileRegistry;

/// Which logins every certified Station may hold.
pub trait LoginReachStore {
    /// The accounts whose login every certified Station may hold.
    ///
    /// # Errors
    ///
    /// Returns an error when the Registry cannot be read.
    fn logins_of_every_station(&self) -> io::Result<BTreeSet<AccountRef>>;

    /// Says whether every certified Station may hold `account`'s login; whether that changed.
    ///
    /// # Errors
    ///
    /// Returns an error for an invalid name or when the Registry cannot be written.
    fn let_every_station_hold(&self, account: &AccountRef, every: bool) -> io::Result<bool>;
}

/// The extension of the empty file that says so of an account, beside its record.
const EXTENSION: &str = "every";

impl FileRegistry {
    fn reach_path(&self, account: &AccountRef) -> PathBuf {
        self.accounts_dir()
            .join(&account.pool)
            .join(format!("{}.{EXTENSION}", account.account))
    }
}

impl LoginReachStore for FileRegistry {
    fn logins_of_every_station(&self) -> io::Result<BTreeSet<AccountRef>> {
        let mut found = BTreeSet::new();
        let pools = match fs::read_dir(self.accounts_dir()) {
            Ok(pools) => pools,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(found),
            Err(error) => return Err(error),
        };
        for pool in pools {
            let pool = pool?;
            if !pool.path().is_dir() {
                continue;
            }
            for entry in fs::read_dir(pool.path())? {
                let name = entry?.file_name().to_string_lossy().into_owned();
                if let Some(account) = name.strip_suffix(&format!(".{EXTENSION}")) {
                    found.insert(AccountRef::new(pool.file_name().to_string_lossy(), account));
                }
            }
        }
        Ok(found)
    }

    fn let_every_station_hold(&self, account: &AccountRef, every: bool) -> io::Result<bool> {
        validate_ref(account)?;
        let _lock = self.lock()?;
        let path = self.reach_path(account);
        if path.exists() == every {
            return Ok(false);
        }
        if every {
            self.write_atomic(&path, b"")?;
        } else {
            fs::remove_file(&path)?;
        }
        Ok(true)
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use super::*;
    use crate::directorates::registry::suite::{Store, TestRegistry, backend_tests};

    backend_tests!(the_choice_is_kept_until_it_is_taken_back,);

    fn the_choice_is_kept_until_it_is_taken_back(store: &dyn Store) {
        let registry: Arc<dyn TestRegistry> = store.handle();
        let (one, other) = (AccountRef::new("team", "a.b"), AccountRef::new("free", "a"));
        assert!(registry.logins_of_every_station().unwrap().is_empty());
        assert!(registry.let_every_station_hold(&one, true).unwrap());
        assert!(!registry.let_every_station_hold(&one, true).unwrap());
        assert!(registry.let_every_station_hold(&other, true).unwrap());
        assert_eq!(
            store.handle().logins_of_every_station().unwrap(),
            BTreeSet::from([one.clone(), other.clone()])
        );
        assert!(registry.let_every_station_hold(&one, false).unwrap());
        assert!(!registry.let_every_station_hold(&one, false).unwrap());
        assert_eq!(
            registry.logins_of_every_station().unwrap(),
            BTreeSet::from([other])
        );
    }
}
