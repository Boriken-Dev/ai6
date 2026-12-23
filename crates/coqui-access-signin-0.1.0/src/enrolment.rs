//! Whether a person has a factor, asked of the provider that keeps it.

use coqui_access::guatiao::library::ProviderError;
use coqui_access::{AccountInfo, Accounts};

/// Whether a person has a factor ([`enrolment`]).
///
/// It is exhaustive and has no default: each answer asks for something else of a host.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[must_use = "a person whose factor cannot be told must not be let in without it"]
pub enum Enrolment {
    /// They have one: ask for it.
    Enrolled,
    /// An administrator took it away. They may set a new one up only once their first step has
    /// passed, as the policy says; who may take one away is the host's to decide.
    Reset,
    /// They have none.
    NotEnrolled,
    /// The provider holds something of theirs it cannot read, or could not be asked. Ask for
    /// the factor and refuse the sign-in: never let them in without it, and let nobody set a
    /// new one up in its place.
    CannotTell,
}

impl Enrolment {
    /// How strict the answer is, so of several accounts the strictest counts.
    fn rank(self) -> u8 {
        match self {
            Self::NotEnrolled => 0,
            Self::Reset => 1,
            Self::Enrolled => 2,
            Self::CannotTell => 3,
        }
    }

    fn of(account: &AccountInfo) -> Self {
        if account.reset == Some(true) {
            Self::Reset
        } else if account.credentials.as_ref().is_some_and(Vec::is_empty) {
            Self::NotEnrolled
        } else {
            Self::Enrolled
        }
    }
}

/// Whether a person has a factor at the provider `accounts`.
///
/// - `key`: the name their account is stored under there, which is the `AccountPut::name` the
///   host enrolled them with. It is all that is known of an account that cannot be read, so with
///   another name here such an account looks like nobody's. Empty, the answer is `CannotTell`.
/// - `also`: any other name or id an account of theirs that can be read may be listed under. Each,
///   and `key`, is compared with an account's name and its id.
/// - `theirs`: a further test of an account that was read, `|_| true` for none: a name given to
///   a new person is not theirs, and counts for nothing. It is never asked of an account that
///   could not be read, which is [`Enrolment::CannotTell`] by its name alone.
///
/// Of several accounts the strictest answer counts: `CannotTell`, then `Enrolled`, `Reset` and
/// `NotEnrolled`. A listing that fails is `CannotTell`. An account that holds a list of
/// credentials and none in it (passkeys) is `NotEnrolled`. A disabled account is `Enrolled`: its
/// provider refuses it.
///
/// An account that cannot be read and is under none of these names changes nothing here, or one
/// broken record would stop everybody: show those to an administrator ([`unreadable`]).
///
/// It reads the whole listing, so ask it off an async runtime's threads.
pub fn enrolment(
    accounts: &dyn Accounts,
    key: &str,
    also: &[&str],
    theirs: impl Fn(&AccountInfo) -> bool,
) -> Enrolment {
    if key.is_empty() {
        return Enrolment::CannotTell;
    }
    let Ok(listed) = accounts.accounts() else {
        return Enrolment::CannotTell;
    };
    listed
        .iter()
        .filter(|account| {
            also.iter()
                .chain([&key])
                .any(|known| !known.is_empty() && (account.name == *known || account.id == *known))
        })
        .filter_map(|account| {
            if account.is_unreadable() {
                Some(Enrolment::CannotTell)
            } else {
                theirs(account).then(|| Enrolment::of(account))
            }
        })
        .max_by_key(|answer| answer.rank())
        .unwrap_or(Enrolment::NotEnrolled)
}

/// The keys of the accounts the provider holds and cannot read, for the host's log and its
/// administrators: whoever they belong to is refused until one of them is reset, removed or
/// readable again.
///
/// # Errors
///
/// What the provider answers when it cannot list its accounts.
pub fn unreadable(accounts: &dyn Accounts) -> Result<Vec<String>, ProviderError> {
    Ok(accounts
        .accounts()?
        .into_iter()
        .filter(AccountInfo::is_unreadable)
        .map(|account| account.name)
        .collect())
}
