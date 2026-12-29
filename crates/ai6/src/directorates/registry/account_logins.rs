//! Pool accounts that lead to one login: a limit is the login's, and so is `max_concurrent`,
//! whichever account a Run was given it through.
//!
//! A Station says which login an account leads to
//! ([`AccountProfile::login`](super::accounts::AccountProfile::login)), and the Registry joins the
//! accounts that say the same whenever it reads them, so nothing of one account is written into
//! another's record. The names are kept beside the records, which stay as an earlier build reads
//! them.

use std::collections::{BTreeMap, BTreeSet};

use super::accounts::{AccountClaim, AccountRef, AccountState, QuotaWindow};

/// What the other accounts over an account's login say of it.
#[non_exhaustive]
#[derive(Debug, Clone, Default, PartialEq)]
pub struct SharedLogin {
    /// The other accounts, by pool and name.
    pub accounts: Vec<AccountRef>,
    /// The Runs on the login through them.
    pub active: Vec<AccountClaim>,
    /// The least `max_concurrent` one of them sets.
    pub max_concurrent: Option<usize>,
}

/// The login a Station says an account leads to.
#[cfg(any(feature = "sqlite", feature = "postgres"))]
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct NamedLogin {
    pub(super) account: AccountRef,
    pub(super) station: String,
    pub(super) login: String,
}

/// Puts each name with the profile of the Station that gave it. One whose Station has no profile
/// of the account any more (an earlier build withdrew it) counts for nothing.
#[cfg(any(feature = "sqlite", feature = "postgres"))]
pub(super) fn name(states: &mut [AccountState], named: &[NamedLogin]) {
    let mut by_account: BTreeMap<&AccountRef, Vec<&NamedLogin>> = BTreeMap::new();
    for each in named {
        by_account.entry(&each.account).or_default().push(each);
    }
    for state in states {
        for each in by_account.remove(&state.account).unwrap_or_default() {
            if let Some(profile) = state.profiles.get_mut(&each.station) {
                profile.login = Some(each.login.clone());
            }
        }
    }
}

/// The accounts beside `accounts` that share a login with one of them, by `named` alone.
#[cfg(any(feature = "sqlite", feature = "postgres"))]
pub(super) fn beside(named: &[NamedLogin], accounts: &[AccountRef]) -> BTreeSet<AccountRef> {
    let logins: BTreeSet<&str> = named
        .iter()
        .filter(|each| accounts.contains(&each.account))
        .map(|each| each.login.as_str())
        .collect();
    named
        .iter()
        .filter(|each| logins.contains(each.login.as_str()) && !accounts.contains(&each.account))
        .map(|each| each.account.clone())
        .collect()
}

/// For each of `states` whose login another of them leads to as well, the positions of those
/// others.
fn others(states: &[AccountState]) -> BTreeMap<usize, BTreeSet<usize>> {
    let mut by_login: BTreeMap<&str, BTreeSet<usize>> = BTreeMap::new();
    for (at, state) in states.iter().enumerate() {
        for login in state.logins() {
            by_login.entry(login).or_default().insert(at);
        }
    }
    let mut others: BTreeMap<usize, BTreeSet<usize>> = BTreeMap::new();
    for over_it in by_login.values().filter(|over_it| over_it.len() > 1) {
        for at in over_it {
            let beside = over_it.iter().copied().filter(|other| other != at);
            others.entry(*at).or_default().extend(beside);
        }
    }
    others
}

/// `account` as `states` hold it, and every other account over its login.
pub(super) fn over_login_of(states: Vec<AccountState>, account: &AccountRef) -> Vec<AccountState> {
    let Some(own) = states.iter().position(|state| state.account == *account) else {
        return Vec::new();
    };
    let beside = others(&states).remove(&own).unwrap_or_default();
    states
        .into_iter()
        .enumerate()
        .filter(|(at, _)| *at == own || beside.contains(at))
        .map(|(_, state)| state)
        .collect()
}

/// Tells each of `states` what the others over its login say: it is limited while one of them is,
/// its windows are the latest any of them reported, and their Runs and `max_concurrent` are in
/// [`AccountState::shared`]. What comes of it is for judging an account and is never stored.
pub(super) fn share(states: &mut [AccountState]) {
    let told: Vec<(usize, SharedLogin, Option<f64>, Vec<QuotaWindow>)> = others(states)
        .into_iter()
        .map(|(at, beside)| {
            let own = &states[at];
            let mut shared = SharedLogin::default();
            let mut limited_until = own.limited_until;
            let mut windows = own.windows.clone();
            for other in beside.into_iter().map(|other| &states[other]) {
                shared.accounts.push(other.account.clone());
                shared.active.extend(other.active.iter().cloned());
                shared.max_concurrent = least(shared.max_concurrent, cap_on_login_of(other, own));
                limited_until = match (limited_until, other.limited_until) {
                    (Some(own), Some(theirs)) => Some(own.max(theirs)),
                    (own, theirs) => own.or(theirs),
                };
                merge_windows(&mut windows, &other.windows);
            }
            (at, shared, limited_until, windows)
        })
        .collect();
    for (at, shared, limited_until, windows) in told {
        let state = &mut states[at];
        state.shared = shared;
        state.limited_until = limited_until;
        state.windows = windows;
    }
}

/// Keeps, of each window named in `windows` or `theirs`, the report made last, by name.
fn merge_windows(windows: &mut Vec<QuotaWindow>, theirs: &[QuotaWindow]) {
    for window in theirs {
        match windows.iter_mut().find(|held| held.name == window.name) {
            Some(held) if held.observed_at < window.observed_at => held.clone_from(window),
            Some(_) => {}
            None => windows.push(window.clone()),
        }
    }
    windows.sort_by(|left, right| left.name.cmp(&right.name));
}

/// The least `max_concurrent` set for `other` by the Stations that lead it to a login of `own`.
fn cap_on_login_of(other: &AccountState, own: &AccountState) -> Option<usize> {
    let logins: BTreeSet<&str> = own.logins().collect();
    other
        .profiles
        .values()
        .filter(|profile| {
            let login = profile.login.as_deref();
            login.is_some_and(|login| logins.contains(login))
        })
        .fold(None, |cap, profile| least(cap, profile.max_concurrent))
}

/// The smaller of two caps, where none is no cap.
pub(super) fn least(one: Option<usize>, other: Option<usize>) -> Option<usize> {
    match (one, other) {
        (Some(one), Some(other)) => Some(one.min(other)),
        (one, other) => one.or(other),
    }
}
