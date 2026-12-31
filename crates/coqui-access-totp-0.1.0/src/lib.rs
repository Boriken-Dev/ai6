//! One-time codes (TOTP, RFC 6238) as a second factor, kept in any [`Table`].
//!
//! An account is enrolled through [`Accounts::put`]: the first call makes a secret and ten
//! one-time recovery codes and answers an `otpauth://` link and the codes once; the second,
//! with a code from the authenticator app, makes the secret the account's. From then on
//! [`Authenticator::authenticate`] takes a code (`method` `totp`) or a recovery code
//! (`method` `recovery_code`) for the account named by `name`, which is the
//! [`Person::id`](coqui_access::Person::id) an earlier step named.
//!
//! The provider does not throttle: a code is one in a million, so the consumer's throttle and
//! its pending sign-in's try cap are what bound guessing. Build it in code with
//! [`TotpAccounts::builder`].
#![forbid(unsafe_code)]
#![warn(missing_debug_implementations)]
#![warn(missing_docs)]

mod otp;

use std::borrow::Cow;
use std::fmt;
use std::sync::Arc;

use coqui_access::guatiao::library::ProviderError;
use coqui_access::guatiao::{FromValue, Schema, ToValue};
use coqui_access::{
    AccountInfo, AccountPut, Accounts, Attempt, Authenticator, Description, Lookup, PutOutcome,
    Verdict, Waiting, methods, takes,
};
use coqui_access_kit::{
    EnrolTarget, Keyed, MemoryTable, PutKind, RecordChecks, RecordLimits, Reloading, Sealable,
    SourceError, Table, TableChange, change_record, check_put, claim_record, plan_enrol, secret,
    unix_now,
};
use percent_encoding::{AsciiSet, NON_ALPHANUMERIC, utf8_percent_encode};

pub use otp::Algorithm;
use otp::{Check, base32, unbase32, verify};

/// The most accounts the tables may hold, each, unless the builder says otherwise.
pub const DEFAULT_MAX_RECORDS: usize = 10_000;
/// Digits of a code unless the builder says otherwise.
pub const DEFAULT_DIGITS: u32 = 6;
/// Seconds one code lasts unless the builder says otherwise.
pub const DEFAULT_PERIOD: u32 = 30;
/// Steps either side of the present one a code is still accepted in, unless the builder
/// says otherwise.
pub const DEFAULT_SKEW: u32 = 1;
/// Recovery codes made at enrolment unless the builder says otherwise.
pub const DEFAULT_RECOVERY_CODES: u32 = 10;
/// Seconds an enrolment waits for its first code unless the builder says otherwise.
pub const DEFAULT_ENROL_SECONDS: u32 = 600;

/// What a recovery code's digest is taken under, so one kept for this cannot be presented as
/// another secret.
const RECOVERY_DOMAIN: &str = "coqui-access-totp recovery code";
const RECOVERY_ALPHABET: &[u8; 32] = b"ABCDEFGHJKLMNPQRSTUVWXYZ23456789";
const RECOVERY_LENGTH: usize = 10;

/// An account's secret and what it has used, as a [`Table`] keeps it, keyed by
/// [`name`](TotpRecord::name).
///
/// It derives guatiao's `ToValue`, `FromValue` and `Schema`, so a [`Table`] may keep it in any
/// format. The secret is kept readable, as a time-based code needs it to be: keep the table
/// where only the service can read it.
#[derive(Clone, PartialEq, Eq, FromValue, Schema, ToValue)]
#[map(crate = ::coqui_access::guatiao, deny_unknown_fields)]
#[non_exhaustive]
pub struct TotpRecord {
    /// The account key: the `Person::id` a first factor named; unique in the table.
    pub name: String,
    /// The label the app shows, when the person gave one.
    pub label: Option<String>,
    /// The shared secret as unpadded base32.
    pub secret: String,
    /// `sha1`, `sha256` or `sha512`.
    pub algorithm: String,
    /// Digits of a code, 6 to 8.
    pub digits: u32,
    /// Seconds a code lasts.
    pub period: u32,
    /// The latest time step a code was accepted for; that step and earlier ones are refused.
    pub last_step: Option<i64>,
    /// Digests of the recovery codes not used yet.
    #[map(default, skip_serializing_if = Vec::is_empty)]
    pub codes: Vec<String>,
    /// A disabled account takes no code.
    #[map(default, skip_serializing_if = core::ops::Not::not)]
    pub disabled: bool,
    /// When it was enrolled, in seconds since the Unix epoch.
    pub made_unix: Option<i64>,
    /// Wrong codes since the last right one; not written while zero.
    #[map(default, skip_serializing_if = is_zero)]
    pub failures: u32,
    /// Until when the account takes no code, in seconds since the Unix epoch, after too many
    /// wrong ones ([`Lockout`]).
    pub locked_until_unix: Option<i64>,
    /// An administrator reset the account: its secret and recovery codes are gone (the secret
    /// is empty) and it takes no code until a new secret is confirmed.
    #[map(default, skip_serializing_if = core::ops::Not::not)]
    pub reset: bool,
    /// When an administrator last cleared the failure count, in seconds since the Unix epoch.
    pub unlocked_unix: Option<i64>,
    /// Who the account belongs to, given by the host (`AccountPut::owner`). `None` for a
    /// record made before owners existed, or by hand without one.
    pub owner: Option<String>,
}

fn is_zero(count: &u32) -> bool {
    *count == 0
}

impl Keyed for TotpRecord {
    fn key(&self) -> Cow<'_, str> {
        Cow::Borrowed(&self.name)
    }

    fn account(&self) -> Option<Cow<'_, str>> {
        Some(Cow::Borrowed(self.owner.as_deref().unwrap_or(&self.name)))
    }
}

/// The shared secret, part `secret`, so a `DbTable` sealed for the host keeps it sealed. A
/// reset record holds none and lists none.
impl Sealable for TotpRecord {
    fn secrets_mut(&mut self) -> Vec<(Cow<'_, str>, &mut String)> {
        if self.secret.is_empty() {
            return Vec::new();
        }
        vec![(Cow::Borrowed("secret"), &mut self.secret)]
    }
}

impl fmt::Debug for TotpRecord {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("TotpRecord")
            .field("name", &"[REDACTED]")
            .field("owner", &self.owner.as_ref().map(|_| "[REDACTED]"))
            .field("secret", &"[REDACTED]")
            .field("algorithm", &self.algorithm)
            .field("digits", &self.digits)
            .field("period", &self.period)
            .field("codes", &self.codes.len())
            .field("disabled", &self.disabled)
            .field("failures", &self.failures)
            .field("reset", &self.reset)
            .finish()
    }
}

/// How an account that is given wrong codes slows down: after `after` wrong ones in a row it
/// takes no code for `first_seconds`, and for twice as long with each further wrong one, up to
/// `longest_seconds`. A right code ends it; an administrator's `disabled` toggle resets it.
///
/// This bounds guessing per account whatever address the guesses come from. It also lets
/// anyone who can name an account keep that account's owner out for up to `longest_seconds` at
/// a time; the consumer's own throttle per address and account is what limits that.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub struct Lockout {
    /// Wrong codes in a row before the first delay; 0 never delays.
    pub after: u32,
    /// The first delay, in seconds.
    pub first_seconds: u32,
    /// The longest delay, in seconds.
    pub longest_seconds: u32,
}

impl Lockout {
    /// Five wrong codes, then 30 s, doubling to an hour: the default.
    pub const DEFAULT: Self = Self {
        after: 5,
        first_seconds: 30,
        longest_seconds: 3_600,
    };
    /// Never delays. The caller chooses it; the consumer must then count and limit
    /// second-factor failures itself.
    pub const OFF: Self = Self {
        after: 0,
        first_seconds: 0,
        longest_seconds: 0,
    };

    /// A lockout after `after` wrong codes in a row, delaying `first_seconds` and doubling up
    /// to `longest_seconds`. `after` 0 never delays.
    pub const fn new(after: u32, first_seconds: u32, longest_seconds: u32) -> Self {
        Self {
            after,
            first_seconds,
            longest_seconds,
        }
    }

    /// The delay once `failures` wrong codes have come in a row.
    fn delay(self, failures: u32) -> Option<i64> {
        if self.after == 0 || failures < self.after {
            return None;
        }
        let doublings = (failures - self.after).min(32);
        let seconds = u64::from(self.first_seconds)
            .saturating_mul(1u64 << doublings)
            .min(u64::from(self.longest_seconds));
        Some(i64::try_from(seconds).unwrap_or(i64::MAX))
    }
}

impl Default for Lockout {
    fn default() -> Self {
        Self::DEFAULT
    }
}

/// An enrolment waiting for its first code, keyed by [`name`](PendingTotp::name).
///
/// It derives guatiao's `ToValue`, `FromValue` and `Schema`. It holds the secret readable,
/// like [`TotpRecord`].
#[derive(Clone, PartialEq, Eq, FromValue, Schema, ToValue)]
#[map(crate = ::coqui_access::guatiao, deny_unknown_fields)]
#[non_exhaustive]
pub struct PendingTotp {
    /// The account key, as in [`TotpRecord`].
    pub name: String,
    /// The label the app shows.
    pub label: Option<String>,
    /// The shared secret as unpadded base32.
    pub secret: String,
    /// `sha1`, `sha256` or `sha512`.
    pub algorithm: String,
    /// Digits of a code.
    pub digits: u32,
    /// Seconds a code lasts.
    pub period: u32,
    /// Digests of the recovery codes made with it.
    #[map(default, skip_serializing_if = Vec::is_empty)]
    pub codes: Vec<String>,
    /// When it was begun, in seconds since the Unix epoch.
    pub created_unix: i64,
    /// Who the enrolment is for (`AccountPut::owner`).
    pub owner: Option<String>,
}

impl Keyed for PendingTotp {
    fn key(&self) -> Cow<'_, str> {
        Cow::Borrowed(&self.name)
    }

    fn account(&self) -> Option<Cow<'_, str>> {
        Some(Cow::Borrowed(self.owner.as_deref().unwrap_or(&self.name)))
    }
}

/// The shared secret, part `secret`, sealed as [`TotpRecord`]'s is.
impl Sealable for PendingTotp {
    fn secrets_mut(&mut self) -> Vec<(Cow<'_, str>, &mut String)> {
        vec![(Cow::Borrowed("secret"), &mut self.secret)]
    }
}

impl fmt::Debug for PendingTotp {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("PendingTotp")
            .field("name", &"[REDACTED]")
            .field("owner", &self.owner.as_ref().map(|_| "[REDACTED]"))
            .field("secret", &"[REDACTED]")
            .field("codes", &self.codes.len())
            .field("created_unix", &self.created_unix)
            .finish()
    }
}

type Clock = Arc<dyn Fn() -> i64 + Send + Sync>;

/// What presenting a code came to, and the record it leaves.
struct Judged {
    taken: bool,
    next: Option<TotpRecord>,
}

/// Options for [`TotpAccounts`]; every one has a default.
pub struct TotpBuilder {
    table: Option<Arc<dyn Table<TotpRecord>>>,
    pending: Option<Arc<dyn Table<PendingTotp>>>,
    issuer: Option<String>,
    algorithm: Algorithm,
    digits: u32,
    period: u32,
    skew: u32,
    recovery_codes: u32,
    enrol_seconds: u32,
    max_records: usize,
    owned_only: bool,
    limits: RecordLimits,
    lockout: Lockout,
    clock: Clock,
}

impl fmt::Debug for TotpBuilder {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("TotpBuilder")
            .field("algorithm", &self.algorithm)
            .field("digits", &self.digits)
            .field("period", &self.period)
            .field("skew", &self.skew)
            .finish_non_exhaustive()
    }
}

impl TotpBuilder {
    /// Keeps the enrolled accounts in `table` instead of in memory.
    #[must_use]
    pub fn table(mut self, table: Arc<dyn Table<TotpRecord>>) -> Self {
        self.table = Some(table);
        self
    }

    /// Keeps the enrolments waiting for a first code in `table` instead of in memory.
    #[must_use]
    pub fn pending(mut self, table: Arc<dyn Table<PendingTotp>>) -> Self {
        self.pending = Some(table);
        self
    }

    /// The name an authenticator app shows beside the account (`issuer` in the link).
    #[must_use]
    pub fn issuer(mut self, issuer: impl Into<String>) -> Self {
        self.issuer = Some(issuer.into());
        self
    }

    /// The hash new secrets use. Default [`Algorithm::Sha1`], which every app reads.
    #[must_use]
    pub fn algorithm(mut self, algorithm: Algorithm) -> Self {
        self.algorithm = algorithm;
        self
    }

    /// Digits of a new secret's codes, 6 to 8. Default [`DEFAULT_DIGITS`].
    #[must_use]
    pub fn digits(mut self, digits: u32) -> Self {
        self.digits = digits;
        self
    }

    /// Seconds a new secret's code lasts, at least 1. Default [`DEFAULT_PERIOD`].
    #[must_use]
    pub fn period(mut self, seconds: u32) -> Self {
        self.period = seconds;
        self
    }

    /// Steps either side of the present one a code is accepted in. Default
    /// [`DEFAULT_SKEW`]; 0 accepts the present step only. Each step widens the window a
    /// guess has to land in, and costs one code computed per attempt.
    #[must_use]
    pub fn skew(mut self, steps: u32) -> Self {
        self.skew = steps;
        self
    }

    /// Recovery codes made at enrolment. Default [`DEFAULT_RECOVERY_CODES`]; 0 makes none.
    #[must_use]
    pub fn recovery_codes(mut self, count: u32) -> Self {
        self.recovery_codes = count;
        self
    }

    /// Seconds an enrolment waits for its first code. Default [`DEFAULT_ENROL_SECONDS`].
    #[must_use]
    pub fn enrol_seconds(mut self, seconds: u32) -> Self {
        self.enrol_seconds = seconds;
        self
    }

    /// The most accounts, and the most enrolments waiting, the tables may hold. Default
    /// [`DEFAULT_MAX_RECORDS`].
    #[must_use]
    pub fn max_records(mut self, max: usize) -> Self {
        self.max_records = max;
        self
    }

    /// How large an account's name and label may be. Default [`RecordLimits::DEFAULT`].
    #[must_use]
    pub fn record_limits(mut self, limits: RecordLimits) -> Self {
        self.limits = limits;
        self
    }

    /// How an account slows down under wrong codes. Default [`Lockout::DEFAULT`];
    /// [`Lockout::OFF`] lifts it.
    #[must_use]
    pub fn lockout(mut self, lockout: Lockout) -> Self {
        self.lockout = lockout;
        self
    }

    /// Refuses codes for records without an [`owner`](TotpRecord::owner). Default false.
    #[must_use]
    pub fn owned_only(mut self, owned_only: bool) -> Self {
        self.owned_only = owned_only;
        self
    }

    /// The clock, in seconds since the Unix epoch. Default the system's; a test supplies its
    /// own.
    #[must_use]
    pub fn clock(mut self, clock: impl Fn() -> i64 + Send + Sync + 'static) -> Self {
        self.clock = Arc::new(clock);
        self
    }

    /// Loads the tables and makes the provider. An account that is invalid, or shares its name with
    /// another, is held and refused, as is such an enrolment waiting; the others sign in.
    ///
    /// # Errors
    ///
    /// When a setting means nothing (digits outside 6 to 8, a period of 0 seconds, no time to
    /// enrol), or a table cannot be loaded or holds too many accounts.
    pub fn build(self) -> Result<TotpAccounts, SourceError> {
        if !(6..=8).contains(&self.digits)
            || self.period == 0
            || self.enrol_seconds == 0
            || self
                .issuer
                .as_deref()
                .is_some_and(|issuer| issuer.is_empty() || issuer.chars().any(char::is_control))
        {
            return Err(SourceError::invalid(
                "a one-time code setting is out of range",
            ));
        }
        let table = self
            .table
            .unwrap_or_else(|| Arc::new(MemoryTable::<TotpRecord>::new()));
        let pending = self
            .pending
            .unwrap_or_else(|| Arc::new(MemoryTable::<PendingTotp>::new()));
        let (max, limits) = (self.max_records, self.limits);
        Ok(TotpAccounts {
            records: Reloading::checked(table, checks(max, limits))?,
            pending: Reloading::checked(pending, pending_checks(max, limits))?,
            limits,
            issuer: self.issuer,
            algorithm: self.algorithm,
            digits: self.digits,
            period: self.period,
            skew: self.skew,
            recovery_codes: self.recovery_codes,
            enrol_seconds: self.enrol_seconds,
            owned_only: self.owned_only,
            lockout: self.lockout,
            clock: self.clock,
        })
    }
}

/// One-time codes as an [`Authenticator`] and [`Accounts`] implementation.
///
/// ```
/// use coqui_access::{AccountPut, Accounts, Attempt, Authenticator, Verdict};
/// use coqui_access_totp::TotpAccounts;
///
/// let totp = TotpAccounts::builder().issuer("Example").build().unwrap();
/// let begun = totp
///     .put(AccountPut { name: "id-alice".into(), ..AccountPut::default() })
///     .unwrap();
/// assert!(begun.secret.unwrap().starts_with("otpauth://totp/"));
/// assert_eq!(begun.codes.unwrap().len(), 10);
/// // Nothing is a factor until the first code is confirmed.
/// let verdict = totp
///     .authenticate(Attempt {
///         name: Some("id-alice".into()),
///         secret: Some("123456".into()),
///         ..Attempt::default()
///     })
///     .unwrap();
/// assert_eq!(verdict, Verdict::Unknown);
/// ```
pub struct TotpAccounts {
    records: Reloading<TotpRecord>,
    pending: Reloading<PendingTotp>,
    limits: RecordLimits,
    issuer: Option<String>,
    algorithm: Algorithm,
    digits: u32,
    period: u32,
    skew: u32,
    recovery_codes: u32,
    enrol_seconds: u32,
    owned_only: bool,
    lockout: Lockout,
    clock: Clock,
}

impl fmt::Debug for TotpAccounts {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("TotpAccounts")
            .field("algorithm", &self.algorithm)
            .field("digits", &self.digits)
            .field("period", &self.period)
            .field("skew", &self.skew)
            .finish_non_exhaustive()
    }
}

/// `record` with an administrator's reset, unlock and disabled of `account` applied at `now`.
fn administered(mut record: TotpRecord, account: &AccountPut, now: i64) -> TotpRecord {
    if account.reset {
        record.reset = true;
        record.secret = String::new();
        record.codes = Vec::new();
        record.last_step = None;
    }
    if account.unlock {
        record.unlocked_unix = Some(now);
    }
    if account.unlock || account.reset {
        record.failures = 0;
        record.locked_until_unix = None;
    }
    if let Some(disabled) = account.disabled {
        record.disabled = disabled;
    }
    record
}

impl TotpAccounts {
    /// Options for the provider, kept in memory unless
    /// [`table`](TotpBuilder::table) says otherwise.
    pub fn builder() -> TotpBuilder {
        TotpBuilder {
            table: None,
            pending: None,
            issuer: None,
            algorithm: Algorithm::Sha1,
            digits: DEFAULT_DIGITS,
            period: DEFAULT_PERIOD,
            skew: DEFAULT_SKEW,
            recovery_codes: DEFAULT_RECOVERY_CODES,
            enrol_seconds: DEFAULT_ENROL_SECONDS,
            max_records: DEFAULT_MAX_RECORDS,
            owned_only: false,
            limits: RecordLimits::DEFAULT,
            lockout: Lockout::DEFAULT,
            clock: Arc::new(unix_now),
        }
    }

    fn now(&self) -> i64 {
        (self.clock)()
    }

    fn check_of(&self, algorithm: &str, digits: u32, period: u32) -> Option<Check> {
        Some(Check {
            algorithm: Algorithm::parse_word(algorithm)?,
            digits,
            period,
            skew: self.skew,
        })
    }

    /// Decides what presenting `presented` to `record` comes to, and the record it leaves:
    /// `None` when nothing is to be written.
    fn judge(&self, record: &TotpRecord, presented: &str, recovery: bool, now: i64) -> Judged {
        if record.disabled
            || record.reset
            || (self.owned_only && record.owner.is_none())
            || record.locked_until_unix.is_some_and(|until| now < until)
        {
            return Judged {
                taken: false,
                next: None,
            };
        }
        let mut next = record.clone();
        let taken = if recovery {
            self.use_recovery(&mut next, presented)
        } else {
            self.use_code(&mut next, presented, now)
        };
        if taken {
            next.failures = 0;
            next.locked_until_unix = None;
        } else if self.lockout.after > 0 {
            next.failures = next.failures.saturating_add(1);
            next.locked_until_unix = self
                .lockout
                .delay(next.failures)
                .map(|delay| now.saturating_add(delay));
        } else {
            return Judged {
                taken: false,
                next: None,
            };
        }
        Judged {
            taken,
            next: Some(next),
        }
    }

    /// Checks a time-based code and, if right, notes the step it was for in `record`.
    fn use_code(&self, record: &mut TotpRecord, presented: &str, now: i64) -> bool {
        let (Some(check), Some(key)) = (
            self.check_of(&record.algorithm, record.digits, record.period),
            unbase32(&record.secret),
        ) else {
            return false;
        };
        match verify(check, &key, presented, now, record.last_step) {
            Some(step) => {
                record.last_step = Some(step);
                true
            }
            None => false,
        }
    }

    /// Checks a recovery code and, if right, removes it from `record`. Every code is
    /// compared, none stopping the others.
    fn use_recovery(&self, record: &mut TotpRecord, presented: &str) -> bool {
        let Some(normal) = normal_recovery(presented) else {
            return false;
        };
        let digest = secret::hash(&normal, Some(RECOVERY_DOMAIN));
        let mut held = false;
        for code in &record.codes {
            held |= secret::same(code, &digest);
        }
        if held {
            record.codes.retain(|code| !secret::same(code, &digest));
        }
        held
    }

    /// Presents a code to `record`, written down before the answer.
    ///
    /// The judgement is made against the record read under the table's lock, so two requests
    /// with one code (here or in another process) cannot both succeed, and a wrong code is
    /// counted. Only this account's record is read and written. A write that fails is an
    /// error, never a success that could be replayed.
    fn present(
        &self,
        record: &TotpRecord,
        presented: &str,
        recovery: bool,
    ) -> Result<Verdict, ProviderError> {
        let now = self.now();
        // Nothing to write (a disabled or delayed account, a lifted lockout): no write.
        if self.judge(record, presented, recovery, now).next.is_none() {
            return Ok(Verdict::Invalid);
        }
        self.records
            .update_one(&record.name, |current| {
                let Some(current) = current else {
                    return Ok((None, Verdict::Unknown));
                };
                let judged = self.judge(current, presented, recovery, now);
                let verdict = verdict(judged.taken, &current.name, current.owner.clone());
                Ok((judged.next, verdict))
            })
            .map_err(|reason| reason.writing("one-time code table"))
    }

    /// An administrator's `reset` and `unlock` for an enrolled account, in one write under the
    /// table's lock. `disabled`, when given with them, is applied in the same write.
    ///
    /// A reset of a record that cannot be read replaces it with a reset mark (an unlock of one
    /// is "could not find out"): the way out for an administrator whose sealing key is gone.
    fn administer(&self, account: &AccountPut) -> Result<PutOutcome, ProviderError> {
        let now = self.now();
        let held = self.records.change_with(|records| {
            let current = match change_record(records, account, |held| held.owner.as_deref()) {
                Ok(record) => record,
                Err(SourceError::Missing) => return Ok((TableChange::none(), false)),
                Err(other) => return Err(other),
            };
            Ok((
                TableChange::put_one(administered(current.clone(), account, now)),
                true,
            ))
        });
        let found = match held {
            // One write, so the person is never seen without a record between the two.
            Err(SourceError::Unreadable) if account.reset && account.owner.is_none() => self
                .lost(&account.name)
                .and_then(|lost| self.records.replace(administered(lost, account, now)))
                .map(|()| true),
            held => held,
        }
        .map_err(|reason| reason.writing("one-time code table"))?;
        self.reset_pending(account, found)
    }

    /// What stands for a record that cannot be read while an administrator resets it. Of one set
    /// aside it keeps that it is disabled, which a reset does not lift, and whose it is.
    fn lost(&self, name: &str) -> Result<TotpRecord, SourceError> {
        let (disabled, owner) = self.records.read(|records| {
            let mut held = records
                .set_aside()
                .iter()
                .map(|aside| &aside.record)
                .filter(|record| record.name == name);
            let disabled = held.clone().any(|record| record.disabled);
            let owner = held.next().and_then(|first| {
                held.all(|other| other.owner == first.owner)
                    .then(|| first.owner.clone())
                    .flatten()
            });
            Ok((disabled, owner.filter(|owner| is_owner(Some(owner)))))
        })?;
        Ok(TotpRecord {
            name: name.to_owned(),
            label: None,
            secret: String::new(),
            algorithm: self.algorithm.as_str().to_owned(),
            digits: self.digits,
            period: self.period,
            last_step: None,
            codes: Vec::new(),
            disabled,
            made_unix: None,
            failures: 0,
            locked_until_unix: None,
            reset: true,
            unlocked_unix: None,
            owner,
        })
    }

    /// After an administrator's change: a reset takes any matching enrolment waiting away too.
    fn reset_pending(
        &self,
        account: &AccountPut,
        found: bool,
    ) -> Result<PutOutcome, ProviderError> {
        if account.reset {
            // An enrolment begun before the reset would let the person set the factor up
            // again without an administrator, whether or not there is an account yet. One that
            // cannot be read goes too, unless the caller names whose it should be.
            let theirs = match self.pending.get(&account.name) {
                Ok(entry) => entry
                    .is_some_and(|entry| account.owner.is_none() || entry.owner == account.owner),
                Err(SourceError::Unreadable) => account.owner.is_none(),
                Err(reason) => return Err(reason.reading("one-time code table")),
            };
            if theirs {
                self.pending
                    .remove(&account.name)
                    .map_err(|reason| reason.writing("one-time code table"))?;
            }
        }
        if found {
            Ok(PutOutcome::default())
        } else {
            Err(ProviderError::not_found("there is no such account"))
        }
    }

    fn begin(&self, account: &AccountPut) -> Result<PutOutcome, ProviderError> {
        // A factor held that cannot be read is never replaced, proved or not: could not find
        // out; nothing in `records` changes here, so another owner's gone record or a reset
        // mark stays intact until confirmation.
        let reset_existing = self
            .records
            .read(|records| {
                let target = plan_enrol(
                    records,
                    account,
                    |held| held.owner.as_deref(),
                    |held| held.disabled,
                )?;
                Ok(match target {
                    EnrolTarget::Existing { record, .. } => Some(record.reset),
                    EnrolTarget::Fresh => None,
                })
            })
            .map_err(|reason| reason.writing("one-time code table"))?;
        // Confirming replaces the factor the person holds, so beginning that replacement is
        // for a caller that has checked the current one.
        if let Some(reset) = reset_existing
            && !reset
            && !account.proved_current
        {
            return Err(ProviderError::bad_value(
                "replacing the one-time code secret needs the caller to prove the current one first",
            ));
        }
        let mut key = [0u8; 20];
        getrandom::fill(&mut key)
            .map_err(|_| ProviderError::internal("system random source is unavailable"))?;
        let mut codes = Vec::new();
        let mut shown = Vec::new();
        for _ in 0..self.recovery_codes {
            let code = recovery_code()?;
            codes.push(secret::hash(
                &normal_recovery(&code).unwrap_or_default(),
                Some(RECOVERY_DOMAIN),
            ));
            shown.push(code);
        }
        let label = account.display_name.clone();
        if label
            .as_deref()
            .is_some_and(|label| !self.limits.allows_display_name(label))
        {
            return Err(ProviderError::bad_value("that label is not valid"));
        }
        let entry = PendingTotp {
            name: account.name.clone(),
            label: label.clone(),
            secret: base32(&key),
            algorithm: self.algorithm.as_str().to_owned(),
            digits: self.digits,
            period: self.period,
            codes,
            created_unix: self.now(),
            owner: account.owner.clone(),
        };
        let link = self.link(label.as_deref().unwrap_or(&account.name), &entry);
        self.pending
            .put_with(|_| Ok((entry, ())))
            .map_err(|reason| reason.writing("one-time code table"))?;
        Ok(PutOutcome {
            secret: Some(link),
            codes: Some(shown),
        })
    }

    fn confirm(&self, account: &AccountPut, code: &str) -> Result<PutOutcome, ProviderError> {
        // A factor held that cannot be read is never replaced: could not find out.
        self.records
            .get(&account.name)
            .map_err(|reason| reason.reading("one-time code table"))?;
        let entry = self
            .pending
            .read(|entries| Ok(entries.key(&account.name)?.cloned()))
            .map_err(|reason| reason.reading("one-time code table"))?
            .ok_or_else(|| ProviderError::not_found("no enrolment is waiting for that account"))?;
        if entry.owner != account.owner {
            return Err(ProviderError::not_found(
                "no enrolment is waiting for that account",
            ));
        }
        let now = self.now();
        if now.saturating_sub(entry.created_unix) > i64::from(self.enrol_seconds) {
            let _ = self.pending.remove(&account.name);
            return Err(ProviderError::bad_value("the enrolment has expired"));
        }
        let (Some(check), Some(key)) = (
            self.check_of(&entry.algorithm, entry.digits, entry.period),
            unbase32(&entry.secret),
        ) else {
            return Err(ProviderError::internal(
                "an enrolment's secret cannot be read",
            ));
        };
        let Some(step) = verify(check, &key, code, now, None) else {
            return Err(ProviderError::bad_value("that code is not right"));
        };
        self.records
            .change_with(|records| {
                let target = plan_enrol(
                    records,
                    account,
                    |held| held.owner.as_deref(),
                    |held| held.disabled,
                )?;
                let remove = match &target {
                    EnrolTarget::Fresh => Vec::new(),
                    EnrolTarget::Existing { remove, .. } => remove.clone(),
                };
                let record = TotpRecord {
                    name: entry.name.clone(),
                    label: entry.label.clone(),
                    secret: entry.secret.clone(),
                    algorithm: entry.algorithm.clone(),
                    digits: entry.digits,
                    period: entry.period,
                    // The code that proved the secret is spent.
                    last_step: Some(step),
                    codes: entry.codes.clone(),
                    disabled: false,
                    made_unix: Some(now),
                    failures: 0,
                    locked_until_unix: None,
                    reset: false,
                    unlocked_unix: None,
                    owner: account.owner.clone(),
                };
                Ok((TableChange::replace_with(remove, vec![record]), ()))
            })
            .map_err(|reason| reason.writing("one-time code table"))?;
        self.pending
            .remove(&account.name)
            .map_err(|reason| reason.writing("one-time code table"))?;
        Ok(PutOutcome::default())
    }

    /// The `otpauth://` link an app reads, from the label and the enrolment's own settings.
    fn link(&self, label: &str, entry: &PendingTotp) -> String {
        let encode = |text: &str| utf8_percent_encode(text, LINK).to_string();
        let mut link = String::from("otpauth://totp/");
        if let Some(issuer) = &self.issuer {
            link.push_str(&encode(issuer));
            link.push(':');
        }
        link.push_str(&encode(label));
        link.push_str("?secret=");
        link.push_str(&entry.secret);
        if let Some(issuer) = &self.issuer {
            link.push_str("&issuer=");
            link.push_str(&encode(issuer));
        }
        let algorithm = Algorithm::parse_word(&entry.algorithm).unwrap_or_default();
        link.push_str(&format!(
            "&algorithm={}&digits={}&period={}",
            algorithm.uri_word(),
            entry.digits,
            entry.period
        ));
        link
    }
}

/// What a link leaves unescaped: letters, digits and `-._~`.
const LINK: &AsciiSet = &NON_ALPHANUMERIC
    .remove(b'-')
    .remove(b'.')
    .remove(b'_')
    .remove(b'~');

fn verdict(taken: bool, name: &str, owner: Option<String>) -> Verdict {
    if taken {
        Verdict::Valid(Lookup {
            by: "id".to_owned(),
            value: name.to_owned(),
            owner,
            ..Lookup::default()
        })
    } else {
        Verdict::Invalid
    }
}

/// A recovery code, `XXXXX-XXXXX`: the hyphen keeps its shape apart from a numeric code.
fn recovery_code() -> Result<String, ProviderError> {
    let mut random = [0u8; RECOVERY_LENGTH];
    getrandom::fill(&mut random)
        .map_err(|_| ProviderError::internal("system random source is unavailable"))?;
    let mut code = String::with_capacity(RECOVERY_LENGTH + 1);
    for (index, byte) in random.iter().enumerate() {
        if index == RECOVERY_LENGTH / 2 {
            code.push('-');
        }
        code.push(char::from(RECOVERY_ALPHABET[usize::from(byte & 31)]));
    }
    Ok(code)
}

/// A recovery code as it is compared: upper case, without the hyphen or spaces; `None` when
/// it cannot be one.
fn normal_recovery(text: &str) -> Option<String> {
    let normal: String = text
        .chars()
        .filter(|character| *character != '-' && !character.is_whitespace())
        .map(|character| character.to_ascii_uppercase())
        .collect();
    (normal.len() == RECOVERY_LENGTH
        && normal.bytes().all(|byte| RECOVERY_ALPHABET.contains(&byte)))
    .then_some(normal)
}

impl Authenticator for TotpAccounts {
    /// `name` is the account (a `Person::id`) and `secret` the code. `method` is absent or
    /// `totp` for a time-based code, `recovery_code` for a recovery code; any other method
    /// is `Unknown`, as is an account not enrolled. A disabled account, a wrong code and a
    /// step already used are `Invalid`. A success is written down before it is answered, and
    /// a write that fails is an error, never a success that could be used again.
    fn authenticate(&self, attempt: Attempt) -> Result<Verdict, ProviderError> {
        let (Some(name), Some(presented)) = (attempt.name, attempt.secret) else {
            return Ok(Verdict::Unknown);
        };
        let recovery = match attempt.method.as_deref() {
            None | Some(methods::TOTP) => false,
            Some(methods::RECOVERY_CODE) => true,
            Some(_) => return Ok(Verdict::Unknown),
        };
        // Only this account's record is read: another's, unreadable or not, is nothing to this
        // sign-in, and one that cannot be read fails its own account alone.
        let Some(record) = self
            .records
            .get(&name)
            .map_err(|reason| reason.reading("one-time code table"))?
        else {
            return Ok(Verdict::Unknown);
        };
        // A reset account holds no factor: it is not enrolled until a new secret is confirmed.
        if record.reset {
            return Ok(Verdict::Unknown);
        }
        self.present(&record, &presented, recovery)
    }

    fn describe(&self) -> Result<Description, ProviderError> {
        Ok(Description {
            name: Some("One-time codes".to_owned()),
            takes: Some(takes::OTP.to_owned()),
        })
    }
}

impl Accounts for TotpAccounts {
    fn accounts(&self) -> Result<Vec<AccountInfo>, ProviderError> {
        self.records
            .read(|records| {
                // An enrolment that cannot be read is listed too, enrolled and refused; its key
                // is the person's id.
                Ok(records
                    .readable()
                    .iter()
                    .map(|record| AccountInfo {
                        id: record.name.clone(),
                        name: record.name.clone(),
                        groups: Vec::new(),
                        disabled: Some(record.disabled),
                        made_unix: record.made_unix,
                        expires_unix: None,
                        reset: record.reset.then_some(true),
                        unlocked_unix: record.unlocked_unix,
                        owner: record.owner.clone(),
                        ..AccountInfo::default()
                    })
                    .chain(records.unreadable_accounts(|held| held.owner.as_deref()))
                    .collect())
            })
            .map_err(|reason| reason.reading("one-time code table"))
    }

    /// Enrols, confirms, or disables.
    ///
    /// - With no `secret` and no `disabled`: begins an enrolment, replacing one waiting for
    ///   the account. The answer's `secret` is the `otpauth://` link (its label the
    ///   `display_name`, else the name) and `codes` the recovery codes, both said once. For
    ///   an account that is already enrolled (a rotation) it needs `proved_current`, the
    ///   caller's statement that it checked the current secret, and is refused with
    ///   `GUATIAO_ERR_BAD_VALUE` without it.
    /// - With a `secret` that is a code from the app: confirms the enrolment waiting for the
    ///   account, within `enrol_seconds`. The new secret replaces any the account had, which
    ///   keeps working until then. A wrong code is `GUATIAO_ERR_BAD_VALUE`; no enrolment
    ///   waiting `GUATIAO_ERR_NOT_FOUND`.
    /// - With `disabled` and no `secret`: disables or enables the enrolled account.
    ///
    /// `groups` and `expires_unix` are refused.
    fn put(&self, account: AccountPut) -> Result<PutOutcome, ProviderError> {
        if !self.limits.allows_field(&account.name) {
            return Err(ProviderError::bad_value("an account has a name"));
        }
        if account.groups.is_some() || account.expires_unix.is_some() {
            return Err(ProviderError::bad_value(
                "one-time code accounts have no groups and do not expire",
            ));
        }
        let kind = if account.claim {
            PutKind::Claim
        } else if account.reset
            || account.unlock
            || (account.secret.is_none() && account.disabled.is_some())
        {
            PutKind::Change
        } else {
            PutKind::Enrol
        };
        check_put(&account, kind, self.limits.field_bytes.or_max())?;
        if kind == PutKind::Claim {
            return self
                .records
                .change_with(|records| {
                    let change = claim_record(
                        records,
                        &account,
                        |held| held.owner.as_deref(),
                        |held, owner| held.owner = Some(owner),
                    )?;
                    Ok((change, PutOutcome::default()))
                })
                .map_err(|reason| reason.writing("one-time code table"));
        }
        if account.reset || account.unlock {
            if account.secret.is_some() {
                return Err(ProviderError::bad_value(
                    "a reset or an unlock does not come with a secret",
                ));
            }
            return self.administer(&account);
        }
        match (&account.secret, account.disabled) {
            (Some(code), _) => self.confirm(&account, code),
            (None, Some(disabled)) => {
                self.records
                    .change_with(|records| {
                        let current =
                            change_record(records, &account, |held| held.owner.as_deref())?;
                        let mut next = current.clone();
                        next.disabled = disabled;
                        next.failures = 0;
                        next.locked_until_unix = None;
                        Ok((TableChange::put_one(next), ()))
                    })
                    .map_err(|reason| reason.writing("one-time code table"))?;
                Ok(PutOutcome::default())
            }
            (None, None) => self.begin(&account),
        }
    }

    /// Takes the account's secret and any enrolment waiting away: an administrator's reset.
    fn remove(&self, name: String) -> Result<(), ProviderError> {
        let enrolled = self
            .records
            .remove(&name)
            .map_err(|reason| reason.writing("one-time code table"))?;
        let waiting = self
            .pending
            .remove(&name)
            .map_err(|reason| reason.writing("one-time code table"))?;
        if enrolled || waiting {
            Ok(())
        } else {
            Err(ProviderError::not_found("there is no such account"))
        }
    }

    /// The enrolments that have not been confirmed, `shown` being the account name.
    fn waiting(&self) -> Result<Vec<Waiting>, ProviderError> {
        self.pending
            .read(|entries| {
                // An enrolment waiting that cannot be read is listed by its name, unseen.
                Ok(entries
                    .readable()
                    .iter()
                    .map(|entry| Waiting {
                        shown: entry.name.clone(),
                        label: None,
                        peer: None,
                        seen_unix: Some(entry.created_unix),
                    })
                    .chain(entries.unreadable().iter().map(|key| Waiting {
                        shown: key.clone(),
                        label: None,
                        peer: None,
                        seen_unix: None,
                    }))
                    .collect())
            })
            .map_err(|reason| reason.reading("one-time code table"))
    }
}

/// Whether `owner` could have been written by an enrolment.
fn is_owner(owner: Option<&str>) -> bool {
    owner.is_none_or(|owner| !owner.is_empty() && !owner.contains('\0'))
}

/// Whether a record's secret is one: base32 of at least a byte.
fn is_secret(secret: &str) -> bool {
    unbase32(secret).is_some_and(|key| !key.is_empty())
}

/// Whether codes can be computed under these settings.
fn is_setting(algorithm: &str, digits: u32, period: u32) -> bool {
    Algorithm::parse_word(algorithm).is_some() && (6..=8).contains(&digits) && period >= 1
}

/// What each account must be, and that no two have one name, which is the person's id.
fn checks(max: usize, limits: RecordLimits) -> RecordChecks<TotpRecord> {
    RecordChecks::new(max, move |record: &TotpRecord| {
        if !limits.allows_field(&record.name) {
            Some("the name is not valid")
        } else if !is_setting(&record.algorithm, record.digits, record.period) {
            Some("the algorithm, digits or period is not valid")
        } else if !record.reset && !is_secret(&record.secret) {
            Some("the secret is damaged")
        } else if !record.codes.iter().all(|code| secret::is_hash(code)) {
            Some("a recovery code's digest is damaged")
        } else if record
            .label
            .as_deref()
            .is_some_and(|label| !limits.allows_display_name(label))
        {
            Some("the label is not valid")
        } else if !is_owner(record.owner.as_deref()) {
            Some("the owner is not valid")
        } else {
            None
        }
    })
}

/// What each enrolment waiting must be, and that no two have one name.
fn pending_checks(max: usize, limits: RecordLimits) -> RecordChecks<PendingTotp> {
    RecordChecks::new(max, move |entry: &PendingTotp| {
        if !limits.allows_field(&entry.name) {
            Some("the name is not valid")
        } else if !is_setting(&entry.algorithm, entry.digits, entry.period) {
            Some("the algorithm, digits or period is not valid")
        } else if !is_secret(&entry.secret) {
            Some("the secret is damaged")
        } else if !entry.codes.iter().all(|code| secret::is_hash(code)) {
            Some("a recovery code's digest is damaged")
        } else if !is_owner(entry.owner.as_deref()) {
            Some("the owner is not valid")
        } else {
            None
        }
    })
}
