//! An account or a whole pool under a new name: what the Registry keeps of it (its record, its sealed
//! login and who may hold it, and the Runs that name it) moves as one change, or not at all.

use std::collections::BTreeSet;
use std::fmt;
use std::fs;
use std::io;

use super::accounts::{AccountRef, validate_ref};
use super::login_reach::LoginReachStore;
use super::runs::RunRecord;
use super::sealed::SealedStore;
use super::store::FileRegistry;
use crate::directorates::q::login_standing::sealed_name as sealed_login;

/// What takes a new name.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Renaming {
    /// One account, under another name, in another pool, or both.
    Account {
        /// The account as it is.
        from: AccountRef,
        /// The account as it will be.
        to: AccountRef,
    },
    /// A pool, with every account the Registry keeps under it.
    Pool {
        /// The pool as it is.
        from: String,
        /// The pool as it will be.
        to: String,
    },
}

impl Renaming {
    /// The change that puts back what this one did.
    pub fn reversed(&self) -> Self {
        match self {
            Self::Account { from, to } => Self::Account {
                from: to.clone(),
                to: from.clone(),
            },
            Self::Pool { from, to } => Self::Pool {
                from: to.clone(),
                to: from.clone(),
            },
        }
    }

    pub(super) fn validate(&self) -> io::Result<()> {
        match self {
            Self::Account { from, to } => validate_ref(from).and_then(|()| validate_ref(to)),
            Self::Pool { from, to } => validate_ref(&AccountRef::new(from, "a"))
                .and_then(|()| validate_ref(&AccountRef::new(to, "a"))),
        }
    }

    /// Each account that takes a new name, `known` being the accounts the Registry keeps anything of.
    pub(super) fn moves(&self, known: &BTreeSet<AccountRef>) -> Vec<(AccountRef, AccountRef)> {
        match self {
            Self::Account { from, to } if from == to => Vec::new(),
            Self::Account { from, to } => vec![(from.clone(), to.clone())],
            Self::Pool { from, to } if from == to => Vec::new(),
            Self::Pool { from, to } => known
                .iter()
                .filter(|account| account.pool == *from)
                .map(|account| (account.clone(), AccountRef::new(to, &account.account)))
                .collect(),
        }
    }

    /// Gives `run` the new names; whether it held an old one.
    pub(super) fn rename_run(&self, run: &mut RunRecord) -> bool {
        let mut renamed = false;
        match self {
            Self::Account { from, to } => {
                if run.account.as_ref() == Some(from) && from != to {
                    run.account = Some(to.clone());
                    renamed = true;
                }
            }
            Self::Pool { from, to } if from != to => {
                if let Some(account) = run.account.as_mut().filter(|held| held.pool == *from) {
                    account.pool = to.clone();
                    renamed = true;
                }
                let launched = run.launch.as_mut().and_then(|launch| launch.pool.as_mut());
                let ran = run.ran_on.as_mut().and_then(|ran| ran.route.pool.as_mut());
                for pool in [launched, ran].into_iter().flatten() {
                    if pool == from {
                        pool.clone_from(to);
                        renamed = true;
                    }
                }
            }
            Self::Pool { .. } => {}
        }
        renamed
    }
}

/// A login a Run holds, which keeps its account from taking a new name.
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HeldLogin {
    /// The account.
    pub account: AccountRef,
    /// The Station holding it.
    pub station: String,
    /// The Mission, or whatever else holds it under a name of its own.
    pub mission: String,
}

/// Why nothing took a new name.
#[non_exhaustive]
#[derive(Debug)]
pub enum RenameError {
    /// Runs hold these logins now.
    Held(Vec<HeldLogin>),
    /// The Registry still keeps a login, or a Run, under this new name.
    Kept(AccountRef),
    /// The Registry refused or failed the write.
    Io(io::Error),
}

impl fmt::Display for RenameError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Held(held) => {
                f.write_str("in use:")?;
                for (at, login) in held.iter().enumerate() {
                    let comma = if at == 0 { "" } else { "," };
                    write!(
                        f,
                        "{comma} {} by {} on {}",
                        login.account, login.mission, login.station
                    )?;
                }
                Ok(())
            }
            Self::Kept(account) => write!(f, "a login is still kept as {account}"),
            Self::Io(error) => error.fmt(f),
        }
    }
}

impl std::error::Error for RenameError {}

impl From<io::Error> for RenameError {
    fn from(error: io::Error) -> Self {
        Self::Io(error)
    }
}

/// Accounts and pools under new names.
pub trait RenameStore {
    /// Moves what the Registry keeps under the old names to the new ones, in one write. A sealed
    /// login keeps its ciphertext and its revision: every Station that holds it opens it under the
    /// new name. `now` is the time a Registry of files judges claims by.
    ///
    /// # Errors
    ///
    /// [`RenameError::Held`] while a Run holds one of the logins, [`RenameError::Kept`] when a new
    /// name keeps a login or a claim of its own, and [`RenameError::Io`] for an invalid name or a
    /// failed write. Nothing changes then.
    fn rename_accounts(&self, renaming: &Renaming, now: f64) -> Result<(), RenameError>;
}

impl RenameStore for FileRegistry {
    fn rename_accounts(&self, renaming: &Renaming, now: f64) -> Result<(), RenameError> {
        renaming.validate()?;
        let _lock = self.lock()?;
        let states = self.kept_accounts()?;
        let mut known: BTreeSet<AccountRef> =
            states.iter().map(|state| state.account.clone()).collect();
        known.extend(self.logins_of_every_station()?);
        if let Renaming::Pool { from, .. } = renaming {
            let prefix = format!("login/{from}/");
            for name in self.sealed_names_with_prefix(&prefix)? {
                if let Some(account) = name.strip_prefix(&prefix) {
                    known.insert(AccountRef::new(from, account));
                }
            }
        }
        let moves = renaming.moves(&known);
        let state = |account: &AccountRef| states.iter().find(|state| state.account == *account);
        let held: Vec<HeldLogin> = moves
            .iter()
            .filter_map(|(from, _)| state(from))
            .flat_map(|state| {
                state.live_claims(now).map(|claim| HeldLogin {
                    account: state.account.clone(),
                    station: claim.station.clone(),
                    mission: claim.mission.clone(),
                })
            })
            .collect();
        if !held.is_empty() {
            return Err(RenameError::Held(held));
        }
        for (_, to) in &moves {
            let taken = state(to)
                .is_some_and(|state| state.login.is_some() || state.live_claims(now).count() > 0);
            if taken || self.sealed_value(&sealed_login(to))?.is_some() {
                return Err(RenameError::Kept(to.clone()));
            }
        }
        for (from, to) in &moves {
            if let Some(state) = state(from) {
                let mut moved = state.clone();
                moved.account = to.clone();
                self.write_account(&moved)?;
            }
            self.move_beside(from, to)?;
            self.move_sealed(&sealed_login(from), &sealed_login(to))?;
            match fs::remove_file(self.account_path(from)) {
                Err(error) if error.kind() != io::ErrorKind::NotFound => return Err(error.into()),
                _ => {}
            }
        }
        for mut run in self.runs_locked()? {
            if renaming.rename_run(&mut run) {
                self.write_run(&self.run_path(&run.id), &run)?;
            }
        }
        if let Renaming::Pool { from, to } = renaming
            && from != to
        {
            // Only an empty folder goes.
            let _ = fs::remove_dir(self.accounts_dir().join(from));
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;
    use std::time::Duration;

    use super::*;
    use crate::directorates::q::{Account, AccountKind, AccountPool};
    use crate::directorates::registry::accounts::{AccountClaimRequest, AccountProfile};
    use crate::directorates::registry::sealed::{SealedCopy, SealedExpect};
    use crate::directorates::registry::suite::{Store, TestRegistry, backend_tests};

    backend_tests!(
        a_renamed_account_keeps_its_login_its_limit_and_its_standing,
        a_renamed_pool_takes_every_account_with_it,
        nothing_takes_a_new_name_while_a_run_holds_a_login,
        a_name_that_keeps_a_login_is_not_taken,
    );

    fn declare(registry: &Arc<dyn TestRegistry>, pool: &str, account: &str) -> AccountRef {
        let declared = AccountPool::new(pool, "claude")
            .account(Account::new(account, AccountKind::ClaudeOauthToken));
        let reference = AccountRef::new(pool, account);
        registry
            .declare_account(
                &reference,
                "worker",
                &AccountProfile::of(&declared, account, vec!["G".to_owned()]).unwrap(),
            )
            .unwrap();
        reference
    }

    fn seal(registry: &Arc<dyn TestRegistry>, account: &AccountRef) -> u64 {
        let copies = [(
            "worker".to_owned(),
            SealedCopy {
                key: "key".to_owned(),
                sealed: "ciphertext".to_owned(),
            },
        )]
        .into();
        let name = sealed_login(account);
        registry
            .store_sealed(&name, &copies, "worker", SealedExpect::Absent, 1.0)
            .unwrap()
    }

    fn held_state(
        registry: &Arc<dyn TestRegistry>,
        account: &AccountRef,
    ) -> Option<crate::directorates::registry::accounts::AccountState> {
        registry
            .accounts()
            .unwrap()
            .into_iter()
            .find(|state| state.account == *account)
    }

    fn a_renamed_account_keeps_its_login_its_limit_and_its_standing(store: &dyn Store) {
        let registry: Arc<dyn TestRegistry> = store.handle();
        let old = declare(&registry, "team", "one");
        let new = AccountRef::new("free", "two");
        let revision = seal(&registry, &old);
        registry.limit_account(&old, 4_000_000_000.0).unwrap();
        registry.mark_sign_in_needed(&old, "refused").unwrap();
        registry.let_every_station_hold(&old, true).unwrap();

        registry
            .rename_accounts(
                &Renaming::Account {
                    from: old.clone(),
                    to: new.clone(),
                },
                1.0,
            )
            .unwrap();

        assert!(held_state(&registry, &old).is_none());
        let state = held_state(&registry, &new).unwrap();
        assert_eq!(state.limited_until, Some(4_000_000_000.0));
        assert_eq!(state.sign_in_needed.as_deref(), Some("refused"));
        assert!(state.profiles.contains_key("worker"));
        assert!(
            registry
                .sealed_value(&sealed_login(&old))
                .unwrap()
                .is_none()
        );
        let sealed = registry.sealed_value(&sealed_login(&new)).unwrap().unwrap();
        assert_eq!(sealed.name, "login/free/two");
        assert_eq!(sealed.revision, revision);
        assert_eq!(sealed.copies["worker"].sealed, "ciphertext");
        assert_eq!(
            registry.logins_of_every_station().unwrap(),
            BTreeSet::from([new])
        );
    }

    fn a_renamed_pool_takes_every_account_with_it(store: &dyn Store) {
        let registry: Arc<dyn TestRegistry> = store.handle();
        let one = declare(&registry, "team", "one");
        let two = declare(&registry, "team", "two");
        let other = declare(&registry, "free", "one");
        seal(&registry, &two);

        registry
            .rename_accounts(
                &Renaming::Pool {
                    from: "team".to_owned(),
                    to: "crew".to_owned(),
                },
                1.0,
            )
            .unwrap();

        let kept: BTreeSet<AccountRef> = registry
            .accounts()
            .unwrap()
            .into_iter()
            .map(|state| state.account)
            .collect();
        assert_eq!(
            kept,
            BTreeSet::from([
                AccountRef::new("crew", "one"),
                AccountRef::new("crew", "two"),
                other
            ]),
            "{one}"
        );
        assert!(registry.sealed_value("login/crew/two").unwrap().is_some());
        assert!(registry.sealed_value("login/team/two").unwrap().is_none());
    }

    fn nothing_takes_a_new_name_while_a_run_holds_a_login(store: &dyn Store) {
        let registry: Arc<dyn TestRegistry> = store.handle();
        let pool = AccountPool::new("team", "claude")
            .account(Account::new("one", AccountKind::ClaudeOauthToken));
        let one = declare(&registry, "team", "one");
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_secs_f64();
        let claim = AccountClaimRequest::new(&pool, "worker", "bond-7", Duration::from_secs(600));
        registry.claim_account(&claim, now).unwrap().unwrap();

        for renaming in [
            Renaming::Account {
                from: one.clone(),
                to: AccountRef::new("team", "two"),
            },
            Renaming::Pool {
                from: "team".to_owned(),
                to: "crew".to_owned(),
            },
        ] {
            let Err(RenameError::Held(held)) = registry.rename_accounts(&renaming, now) else {
                panic!("a held login was renamed: {renaming:?}");
            };
            assert_eq!(held.len(), 1);
            assert_eq!(held[0].account, one);
            assert_eq!(held[0].station, "worker");
            assert_eq!(held[0].mission, "bond-7");
        }
        assert!(held_state(&registry, &one).is_some());
    }

    fn a_name_that_keeps_a_login_is_not_taken(store: &dyn Store) {
        let registry: Arc<dyn TestRegistry> = store.handle();
        let one = declare(&registry, "team", "one");
        let two = declare(&registry, "team", "two");
        seal(&registry, &two);
        let renaming = Renaming::Account {
            from: one.clone(),
            to: two.clone(),
        };
        assert!(matches!(
            registry.rename_accounts(&renaming, 1.0),
            Err(RenameError::Kept(account)) if account == two
        ));
        assert!(held_state(&registry, &one).is_some());
    }
}
