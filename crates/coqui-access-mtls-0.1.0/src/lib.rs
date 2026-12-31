//! Maps peer certificates, verified by the transport, to directory identities.
//!
//! The transport (see `coqui-peer-tls`) proves a peer holds the key of its certificate and
//! hands the certificate's fingerprint in [`Attempt::certificate`]. This provider keeps the
//! fingerprints that were accepted in a [`Table`], each under a name and groups. A
//! certificate nobody accepted is not authenticated and is kept for a while as waiting, in a
//! second table, so whoever runs the service can accept it. Build the provider in code with
//! [`MtlsAccounts::builder`].
#![doc = include_str!("../README.md")]
#![forbid(unsafe_code)]
#![warn(missing_debug_implementations)]
#![warn(missing_docs)]

mod pin;
mod trust;

use std::borrow::Cow;
use std::fmt;
use std::net::SocketAddr;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use coqui_access::Limit;
use coqui_access::guatiao::library::ProviderError;
use coqui_access::guatiao::{FromValue, Schema, ToValue};
use coqui_access::{
    AccountInfo, AccountPut, Accounts, Attempt, Authenticator, Description, Directory, Lookup,
    Person, PutOutcome, Verdict, Waiting, takes,
};
use coqui_access_kit::pick::Pick;
use coqui_access_kit::{
    Keyed, MemoryTable, PutKind, RecordChecks, RecordLimits, Reloading, SourceError, Table,
    TableChange, change_record, check_put, claim_record, plan_enrol, secret, unix_now,
};
use coqui_peer::{WaitingLimits, WaitingQueue, WaitingSettings, WhenFull, WhenTotalFull};
use coqui_peer_tls::{CaPolicy, Digest, PeerId, Policy, Trust};

use pin::{Kind, Normal};

pub use pin::{Pin, PinError};
pub use trust::{TrustMode, default_account};

/// The most peers a table may hold unless the builder says otherwise.
pub const DEFAULT_MAX_RECORDS: usize = 10_000;
/// The most pins (fingerprints and keys together) one account may hold unless the builder
/// says otherwise.
pub const DEFAULT_MAX_PINS: usize = 4;
/// The most certificates a client may send, leaf included, unless the builder says
/// otherwise.
pub const DEFAULT_MAX_CHAIN: Limit = Limit::at(8);
/// The bounds on the waiting list unless the builder says otherwise: one place per source
/// (an IPv4 address, or an IPv6 /64), 16 in all, and a fingerprint from one source written
/// down again at most once a minute.
pub fn default_waiting_limits() -> WaitingLimits {
    let mut limits = WaitingLimits::default();
    limits.per_source = DEFAULT_WAITING_PER_SOURCE;
    limits.total = DEFAULT_WAITING_TOTAL;
    limits.rerecord = DEFAULT_WAITING_RERECORD;
    limits
}

/// How far ahead of [`Instant::now`] the waiting queue counts its time, about a thousand years:
/// on Windows an `Instant` cannot go back past the boot, and a waiting entry can be older. An
/// entry's age counts up to this much.
const QUEUE_AHEAD: Duration = Duration::from_secs(1 << 35);

/// Places one source holds on the waiting list unless the builder says otherwise.
pub const DEFAULT_WAITING_PER_SOURCE: usize = 1;
/// Places on the waiting list in all unless the builder says otherwise.
pub const DEFAULT_WAITING_TOTAL: usize = 16;
/// How soon one fingerprint from one source is written down again unless the builder says
/// otherwise.
pub const DEFAULT_WAITING_RERECORD: Duration = Duration::from_secs(60);

/// One accepted peer as a [`Table`] keeps it, keyed by [`name`](PeerRecord::name).
///
/// It derives guatiao's `ToValue`, `FromValue` and `Schema`, so a [`Table`] may keep it in
/// any format.
#[derive(Clone, PartialEq, Eq, FromValue, Schema, ToValue)]
#[map(crate = ::coqui_access::guatiao, deny_unknown_fields)]
#[non_exhaustive]
pub struct PeerRecord {
    /// Stable identity; what a [`Verdict::Valid`] lookup names.
    pub id: String,
    /// The peer's name; unique in the table.
    pub name: String,
    /// The SHA-256 fingerprint of a certificate it pins, in any spelling `coqui-peer-tls`
    /// reads; what the provider writes is canonical (`sha256:<hex>`). Text that is no such
    /// fingerprint sets this record aside, and no other. Absent for an account pinned by other
    /// means.
    pub certificate: Option<String>,
    /// Further pins, each naming its `kind` (`fingerprint` or `key`): with `certificate`,
    /// everything the account is known by. A certificate renewed on the same key keeps a
    /// `key` pin. An account holds at least one pin and at most the provider's `max_pins`.
    #[map(default, skip_serializing_if = Vec::is_empty)]
    pub pins: Vec<Pin>,
    /// Email address.
    pub email: Option<String>,
    /// Directory groups.
    #[map(default, skip_serializing_if = Vec::is_empty)]
    pub groups: Vec<String>,
    /// A disabled peer is refused.
    #[map(default, skip_serializing_if = core::ops::Not::not)]
    pub disabled: bool,
    /// When it was accepted, in seconds since the Unix epoch.
    pub made_unix: Option<i64>,
    /// Whose the record is: the host's own stable text that is never given to somebody else.
    pub owner: Option<String>,
}

impl PeerRecord {
    /// An enabled peer with no groups, accepted by this fingerprint.
    pub fn new(id: impl Into<String>, name: impl Into<String>, certificate: &PeerId) -> Self {
        Self {
            id: id.into(),
            name: name.into(),
            certificate: Some(certificate.canonical()),
            pins: Vec::new(),
            email: None,
            groups: Vec::new(),
            disabled: false,
            made_unix: None,
            owner: None,
        }
    }

    /// An enabled peer with no groups, accepted by `pin`: a public key, say, so a renewed
    /// certificate on the same key signs in.
    pub fn keyed(id: impl Into<String>, name: impl Into<String>, pin: Pin) -> Self {
        Self {
            id: id.into(),
            name: name.into(),
            certificate: None,
            pins: vec![pin],
            email: None,
            groups: Vec::new(),
            disabled: false,
            made_unix: None,
            owner: None,
        }
    }

    /// Sets the directory groups.
    #[must_use]
    pub fn groups(mut self, groups: impl IntoIterator<Item = impl Into<String>>) -> Self {
        self.groups = groups.into_iter().map(Into::into).collect();
        self
    }

    /// Sets the email address.
    #[must_use]
    pub fn email(mut self, email: impl Into<String>) -> Self {
        self.email = Some(email.into());
        self
    }

    /// Sets whether the peer is disabled.
    #[must_use]
    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }

    /// The pin `certificate` names; the inner `None` when its text is no SHA-256 fingerprint.
    fn own_pin(&self) -> Option<Option<Normal>> {
        self.certificate.as_deref().map(|text| {
            text.parse::<PeerId>()
                .ok()
                .filter(|id| id.digest() == Digest::Sha256)
                .map(|id| Normal::of_fingerprint(&id))
        })
    }

    /// Every pin the peer holds, in one spelling; `None` when one is not valid.
    fn held(&self) -> Option<Vec<Normal>> {
        self.own_pin()
            .into_iter()
            .chain(self.pins.iter().map(Pin::normal))
            .collect()
    }

    /// The pins of the peer that are valid, in one spelling, whatever the others are.
    fn valid_pins(&self) -> impl Iterator<Item = Normal> + '_ {
        self.own_pin()
            .flatten()
            .into_iter()
            .chain(self.pins.iter().filter_map(Pin::normal))
    }

    /// Whether `pin` is among [`valid_pins`](Self::valid_pins).
    fn holds(&self, pin: &Normal) -> bool {
        self.valid_pins().any(|held| held == *pin)
    }

    fn pin_count(&self) -> usize {
        usize::from(self.certificate.is_some()) + self.pins.len()
    }

    /// Adds a pin the peer does not hold yet, unless it holds `most` already.
    fn add_pin(&mut self, pin: &Pin, most: usize) -> Result<(), SourceError> {
        let normal = pin
            .normal()
            .ok_or_else(|| SourceError::invalid("that is not a certificate pin"))?;
        if self.holds(&normal) {
            return Ok(());
        }
        if self.pin_count() >= most {
            return Err(SourceError::Full);
        }
        match (normal.kind, self.certificate.is_some()) {
            (Kind::Fingerprint, false) => self.certificate = Some(normal.value),
            _ => self.pins.push(Pin {
                kind: pin.kind.clone(),
                value: normal.value,
            }),
        }
        Ok(())
    }

    /// Takes one pin away; when this is the last pin on a disabled record, the record keeps
    /// no pins.
    fn take_pin(&mut self, normal: &Normal) {
        if self.own_pin().flatten().as_ref() == Some(normal) {
            self.certificate = None;
        } else {
            self.pins
                .retain(|held| held.normal().as_ref() != Some(normal));
        }
    }
}

impl Keyed for PeerRecord {
    fn key(&self) -> Cow<'_, str> {
        Cow::Borrowed(&self.name)
    }

    fn account(&self) -> Option<Cow<'_, str>> {
        Some(Cow::Borrowed(self.owner.as_deref().unwrap_or(&self.name)))
    }
}

impl fmt::Debug for PeerRecord {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("PeerRecord")
            .field("id", &"[REDACTED]")
            .field("name", &"[REDACTED]")
            .field(
                "certificate",
                &self.certificate.as_ref().map(|_| "[REDACTED]"),
            )
            .field("pins", &self.pins.len())
            .field("email", &self.email.as_ref().map(|_| "[REDACTED]"))
            .field("groups", &self.groups.len())
            .field("disabled", &self.disabled)
            .field("owner", &self.owner.as_ref().map(|_| "[REDACTED]"))
            .finish()
    }
}

/// A fingerprint shown to the service that nobody has accepted, keyed by
/// [`fingerprint`](Unaccepted::fingerprint).
///
/// It derives guatiao's `ToValue`, `FromValue` and `Schema`, so a [`Table`] may keep it in
/// any format.
#[derive(Debug, Clone, PartialEq, Eq, FromValue, Schema, ToValue)]
#[map(crate = ::coqui_access::guatiao, deny_unknown_fields)]
#[non_exhaustive]
pub struct Unaccepted {
    /// The fingerprint: written in its canonical form, read in any spelling `coqui-peer-tls`
    /// reads.
    #[map(as_text)]
    pub fingerprint: PeerId,
    /// The address it was shown from, when known.
    pub peer: Option<String>,
    /// When it was last written down, in seconds since the Unix epoch.
    pub seen_unix: i64,
}

impl Unaccepted {
    /// A fingerprint seen at `seen_unix`, from `peer`.
    pub fn new(fingerprint: &PeerId, peer: Option<String>, seen_unix: i64) -> Self {
        Self {
            fingerprint: *fingerprint,
            peer,
            seen_unix,
        }
    }
}

impl Keyed for Unaccepted {
    fn key(&self) -> Cow<'_, str> {
        Cow::Owned(self.fingerprint.canonical())
    }
}

type Clock = Arc<dyn Fn() -> i64 + Send + Sync>;
type OwnerOf = Arc<dyn Fn(&Person) -> String + Send + Sync>;

/// Options for [`MtlsAccounts`]; every one has a default.
pub struct MtlsAccountsBuilder {
    table: Option<Arc<dyn Table<PeerRecord>>>,
    waiting: Option<Arc<dyn Table<Unaccepted>>>,
    max_records: usize,
    max_pins: usize,
    limits: RecordLimits,
    waiting_limits: WaitingLimits,
    when_full: WhenFull,
    when_total_full: WhenTotalFull,
    waits: Option<Duration>,
    owned_only: bool,
    owner_of: OwnerOf,
    clock: Clock,
    trust: TrustMode,
    ca: Option<CaPolicy>,
    account: Vec<Pick>,
    max_chain: Limit,
    policy: Policy,
}

impl fmt::Debug for MtlsAccountsBuilder {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("MtlsAccountsBuilder")
            .field("max_records", &self.max_records)
            .field("max_pins", &self.max_pins)
            .field("waiting_limits", &self.waiting_limits)
            .field("waiting_when_full", &self.when_full)
            .field("waiting_when_total_full", &self.when_total_full)
            .field("trust", &self.trust)
            .field("max_chain", &self.max_chain)
            .finish_non_exhaustive()
    }
}

impl MtlsAccountsBuilder {
    /// How client certificates are trusted. Default [`TrustMode::Pinned`].
    #[must_use]
    pub fn trust(mut self, trust: TrustMode) -> Self {
        self.trust = trust;
        self
    }

    /// The CA and name globs that [`TrustMode::Ca`] and [`TrustMode::PinnedOrCa`] check a
    /// chain against; `ip_in_dns` (on by default) lets an `ip:` glob match an address
    /// written as a DNS name.
    #[must_use]
    pub fn ca(mut self, ca: CaPolicy) -> Self {
        self.ca = Some(ca);
        self
    }

    /// How a CA-trusted certificate names its account: picks tried in order over its fields
    /// (`coqui-peer-tls`'s `CertificateFields::to_map`). Default: its `fingerprint`, by
    /// `certificate`.
    #[must_use]
    pub fn account(mut self, picks: Vec<Pick>) -> Self {
        self.account = picks;
        self
    }

    /// The most certificates a client may send, leaf included. Default 8.
    #[must_use]
    pub fn max_chain(mut self, most: Limit) -> Self {
        self.max_chain = most;
        self
    }

    /// The policy a chain is checked under (validity dates, algorithms). Default
    /// [`Policy::default`].
    #[must_use]
    pub fn policy(mut self, policy: Policy) -> Self {
        self.policy = policy;
        self
    }

    /// Keeps the accepted peers in `table` instead of in memory.
    #[must_use]
    pub fn table(mut self, table: Arc<dyn Table<PeerRecord>>) -> Self {
        self.table = Some(table);
        self
    }

    /// Keeps the waiting fingerprints in `table` instead of in memory. A table that cannot be
    /// written means nobody waits.
    #[must_use]
    pub fn waiting(mut self, table: Arc<dyn Table<Unaccepted>>) -> Self {
        self.waiting = Some(table);
        self
    }

    /// The most peers the table may hold. Default [`DEFAULT_MAX_RECORDS`].
    #[must_use]
    pub fn max_records(mut self, max: usize) -> Self {
        self.max_records = max;
        self
    }

    /// The most pins, fingerprints and keys together, one peer may hold. Default
    /// [`DEFAULT_MAX_PINS`].
    #[must_use]
    pub fn max_pins(mut self, max: usize) -> Self {
        self.max_pins = max;
        self
    }

    /// How large a peer's fields may be. Default [`RecordLimits::DEFAULT`].
    #[must_use]
    pub fn record_limits(mut self, limits: RecordLimits) -> Self {
        self.limits = limits;
        self
    }

    /// The bounds on the waiting list, applied by coqui-peer's [`WaitingQueue`]: places per
    /// source, places in all, and how soon one fingerprint from one source is written down
    /// again. Default [`default_waiting_limits`].
    #[must_use]
    pub fn waiting_limits(mut self, limits: WaitingLimits) -> Self {
        self.waiting_limits = limits;
        self
    }

    /// What a source holding its places does with another certificate. Default
    /// [`WhenFull::Refuse`]: it is not written down. [`WhenFull::ReplaceOldest`] writes it in
    /// place of the source's oldest, so that peers sharing a source can push each other out.
    #[must_use]
    pub fn waiting_when_full(mut self, when_full: WhenFull) -> Self {
        self.when_full = when_full;
        self
    }

    /// What a newcomer gets once every place on the list is taken. Default
    /// [`WhenTotalFull::Refuse`]: it is not written down, so strangers from enough sources shut
    /// everybody out until entries are accepted or expire.
    /// [`WhenTotalFull::ReplaceLargestSource`] writes it in place of the oldest entry of the
    /// source with the most, so that they push out those who wait instead.
    #[must_use]
    pub fn waiting_when_total_full(mut self, when_total_full: WhenTotalFull) -> Self {
        self.when_total_full = when_total_full;
        self
    }

    /// How long an unknown certificate stays on the waiting list. Default none (entries stay
    /// until accepted or evicted); zero keeps nothing on the waiting list.
    #[must_use]
    pub fn waits(mut self, duration: Duration) -> Self {
        self.waits = Some(duration);
        self
    }

    /// Whether records that name no owner open nothing. Default `false`.
    #[must_use]
    pub fn owned_only(mut self, owned_only: bool) -> Self {
        self.owned_only = owned_only;
        self
    }

    /// How [`PinSource::check`](coqui_access_kit::pins::PinSource::check) derives the owner
    /// text to compare from the directory's [`Person`]. Default: `Person::owner`, or `Person::id`
    /// where the directory gives none.
    #[must_use]
    pub fn owner_of(
        mut self,
        owner_of: impl Fn(&Person) -> String + Send + Sync + 'static,
    ) -> Self {
        self.owner_of = Arc::new(owner_of);
        self
    }

    /// The clock, in seconds since the Unix epoch. Default the system's; a test supplies its
    /// own.
    #[must_use]
    pub fn clock(mut self, clock: impl Fn() -> i64 + Send + Sync + 'static) -> Self {
        self.clock = Arc::new(clock);
        self
    }

    /// Loads the table and makes the provider. A peer that is invalid, or shares its name, its id
    /// or a pin with another, is held and refused; the others sign in.
    ///
    /// # Errors
    ///
    /// Returns an error when the table cannot be loaded or holds too many peers, or the trust
    /// needs a CA and none is given.
    pub fn build(self) -> Result<MtlsAccounts, SourceError> {
        if self.account.iter().any(|pick| pick.check().is_err()) {
            return Err(SourceError::invalid(
                "an account pick is looked up by an attribute, not by filter or claims",
            ));
        }
        let ca = match (self.trust.uses_ca(), self.ca) {
            (true, Some(ca)) => Some(Trust::Ca(ca)),
            (true, None) => {
                return Err(SourceError::invalid(
                    "trust by a certificate authority needs its ca_file",
                ));
            }
            (false, _) => None,
        };
        let table = self
            .table
            .unwrap_or_else(|| Arc::new(MemoryTable::<PeerRecord>::new()));
        let (max, limits, max_pins) = (self.max_records, self.limits, self.max_pins);
        let waiting_table = self
            .waiting
            .unwrap_or_else(|| Arc::new(MemoryTable::<Unaccepted>::new()));
        let mut waiting_settings = WaitingSettings::default();
        waiting_settings.limits = self.waiting_limits;
        waiting_settings.when_full = self.when_full;
        waiting_settings.when_total_full = self.when_total_full;
        Ok(MtlsAccounts {
            peers: Reloading::checked(table, checks(max, max_pins, limits))?,
            limits,
            max_pins,
            waiting_table,
            waiting_settings,
            waiting_lock: Mutex::new(()),
            waits: self.waits,
            owned_only: self.owned_only,
            owner_of: self.owner_of,
            clock: self.clock,
            trust: self.trust,
            ca,
            account: self.account,
            max_chain: self.max_chain,
            policy: self.policy,
        })
    }
}

/// MtlsAccounts as an Authenticator, Directory and Accounts implementation.
///
/// The table is read again whenever it reports a change.
///
/// ```
/// use coqui_access::{Attempt, Authenticator, Verdict};
/// use coqui_access_mtls::MtlsAccounts;
///
/// let peers = MtlsAccounts::builder().build().unwrap();
/// let seen = peers
///     .authenticate(Attempt {
///         certificate: Some(
///             "sha256:0000000000000000000000000000000000000000000000000000000000000000".into(),
///         ),
///         ..Attempt::default()
///     })
///     .unwrap();
/// // Nobody accepted it: not authenticated, and kept as waiting.
/// assert_eq!(seen, Verdict::Unknown);
/// ```
pub struct MtlsAccounts {
    peers: Reloading<PeerRecord>,
    waiting_table: Arc<dyn Table<Unaccepted>>,
    /// What the queue deciding who is written down as waiting is built under.
    waiting_settings: WaitingSettings,
    /// Held while accepted entries are taken off the list, and while it is listed.
    waiting_lock: Mutex<()>,
    limits: RecordLimits,
    max_pins: usize,
    waits: Option<Duration>,
    owned_only: bool,
    owner_of: OwnerOf,
    clock: Clock,
    trust: TrustMode,
    ca: Option<Trust>,
    account: Vec<Pick>,
    max_chain: Limit,
    policy: Policy,
}

impl fmt::Debug for MtlsAccounts {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("MtlsAccounts")
            .field("waiting_limits", &self.waiting_settings.limits)
            .field("waiting_when_full", &self.waiting_settings.when_full)
            .field(
                "waiting_when_total_full",
                &self.waiting_settings.when_total_full,
            )
            .field("trust", &self.trust)
            .finish_non_exhaustive()
    }
}

impl MtlsAccounts {
    /// Options for a peer table, kept in memory unless [`table`](MtlsAccountsBuilder::table) says
    /// otherwise.
    pub fn builder() -> MtlsAccountsBuilder {
        MtlsAccountsBuilder {
            table: None,
            waiting: None,
            max_records: DEFAULT_MAX_RECORDS,
            max_pins: DEFAULT_MAX_PINS,
            limits: RecordLimits::DEFAULT,
            trust: TrustMode::Pinned,
            ca: None,
            account: default_account(),
            max_chain: DEFAULT_MAX_CHAIN,
            policy: Policy::default(),
            waiting_limits: default_waiting_limits(),
            when_full: WhenFull::default(),
            when_total_full: WhenTotalFull::default(),
            waits: None,
            owned_only: false,
            owner_of: Arc::new(|person| person.owner.clone().unwrap_or_else(|| person.id.clone())),
            clock: Arc::new(unix_now),
        }
    }

    fn now(&self) -> i64 {
        (self.clock)()
    }

    /// Writes a fingerprint nobody accepted down as waiting, when coqui-peer's
    /// [`WaitingQueue`] admits it: one already waiting stays as it is.
    ///
    /// The decision is made inside the waiting table's own update, from the entries it holds
    /// then (a file table is locked for it), with a queue built from them. So entries another
    /// provider or process wrote count against their source and the total, and two racing
    /// providers cannot both take the last place. What the queue pushes out for it is removed
    /// in the same write.
    fn wait(&self, fingerprint: &PeerId, from: Option<String>) {
        if self.waits.is_some_and(|limit| limit.is_zero()) {
            return;
        }
        let source = source_of(from.as_deref());
        let now_unix = self.now();
        // Whether it could be written is not the peer's to be told.
        let _ = self.waiting_table.mutate(&mut |waits| {
            let mut expired = Vec::new();
            let clock = Instant::now();
            let now = clock.checked_add(QUEUE_AHEAD).unwrap_or(clock);
            let mut fresh = self.queue();
            let mut live = 0;
            let mut already = false;
            for had in waits {
                if is_expired_at(self.waits, had, now_unix) {
                    expired.push(had.fingerprint.canonical());
                    continue;
                }
                if had.fingerprint == *fingerprint {
                    already = true;
                }
                live += 1;
                let age = u64::try_from(now_unix.saturating_sub(had.seen_unix)).unwrap_or(0);
                let age = Duration::from_secs(age).min(QUEUE_AHEAD);
                let at = now.checked_sub(age).unwrap_or(now);
                fresh.remember(had.fingerprint, source_of(had.peer.as_deref()), at);
            }
            if already {
                return Ok(if expired.is_empty() {
                    TableChange::none()
                } else {
                    TableChange::replace_with(expired, Vec::new())
                });
            }
            let admission = fresh.admit(*fingerprint, source, live, now);
            for old in admission.evict {
                expired.push(old.canonical());
            }
            let put = if admission.record {
                vec![Unaccepted::new(fingerprint, from.clone(), now_unix)]
            } else {
                Vec::new()
            };
            Ok(TableChange::replace_with(expired, put))
        });
    }

    /// An empty waiting queue under the provider's settings.
    fn queue(&self) -> WaitingQueue {
        let settings = self.waiting_settings;
        WaitingQueue::builder()
            .limits(settings.limits)
            .when_full(settings.when_full)
            .when_total_full(settings.when_total_full)
            .build()
            .expect("a waiting queue requires no setting")
    }

    /// MtlsAccounts that are accepted wait no more.
    fn waited(&self, accepted: &[Normal]) {
        let _lock = self
            .waiting_lock
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        for had in self.waits() {
            if accepted.contains(&Normal::of_fingerprint(&had.fingerprint)) {
                let _ = self.waiting_table.remove(&had.fingerprint.canonical());
            }
        }
    }

    /// The waiting entries, oldest first, excluding any past `waits`. A table that cannot be
    /// read is nobody waiting.
    fn waits(&self) -> Vec<Unaccepted> {
        let now_unix = self.now();
        self.waiting_table
            .load()
            .map(|snapshot| {
                snapshot
                    .records
                    .into_iter()
                    .filter(|entry| !is_expired_at(self.waits, entry, now_unix))
                    .collect()
            })
            .unwrap_or_default()
    }
}

fn is_expired_at(limit: Option<Duration>, entry: &Unaccepted, now_unix: i64) -> bool {
    let Some(limit) = limit else {
        return false;
    };
    if limit.is_zero() {
        return true;
    }
    let secs = i64::try_from(limit.as_secs()).unwrap_or(i64::MAX);
    now_unix.saturating_sub(entry.seen_unix) > secs
}

impl Authenticator for MtlsAccounts {
    /// Pinned first (unless the trust is `ca`): a known, enabled record is `Valid` by `id`, a
    /// disabled one `Invalid`. Then the CA (unless the trust is `pinned`), for a `secure`
    /// attempt carrying `certificates`: a trusted chain is answered by the `account` picks,
    /// `Ambiguous` being `Invalid`. Anything else is `Unknown`, and under a pinning trust the
    /// fingerprint waits.
    fn authenticate(&self, attempt: Attempt) -> Result<Verdict, ProviderError> {
        let chain = attempt.certificates.as_deref().unwrap_or_default();
        if !self.max_chain.allows(chain.len()) {
            return Ok(Verdict::Unknown);
        }
        let fingerprint = attempt
            .certificate
            .as_deref()
            .and_then(|text| text.parse::<PeerId>().ok())
            .or_else(|| chain.first().map(|leaf| PeerId::of(leaf.as_ref())))
            .filter(|fingerprint| fingerprint.digest() == Digest::Sha256);
        if self.trust.pins() {
            let by_fingerprint = fingerprint.as_ref().map(Normal::of_fingerprint);
            let by_key = key_of_leaf(&attempt, chain).and_then(|pin| pin.normal());
            let found = self
                .peers
                .read(|records| {
                    // One set aside may be disabled, or pin the key of a certificate another peer
                    // pins: whoever else holds a pin of it does not answer for it.
                    if records.set_aside().iter().any(|aside| {
                        [&by_fingerprint, &by_key]
                            .into_iter()
                            .flatten()
                            .any(|pin| aside.record.holds(pin))
                    }) {
                        return Err(SourceError::Unreadable);
                    }
                    let fp_peer = by_fingerprint
                        .as_ref()
                        .and_then(|pin| records.readable().iter().find(|peer| peer.holds(pin)));
                    let key_peer = by_key
                        .as_ref()
                        .and_then(|pin| records.readable().iter().find(|peer| peer.holds(pin)));
                    // A certificate whose fingerprint and key belong to two different accounts is
                    // invalid: neither wins over the other.
                    let peer = match (fp_peer, key_peer) {
                        (Some(a), Some(b)) if a.name != b.name => {
                            return Ok(Some(PinnedMatch::Invalid));
                        }
                        (Some(peer), _) | (None, Some(peer)) => Some(peer),
                        (None, None) => None,
                    };
                    if let Some(peer) = peer {
                        if peer.disabled || (self.owned_only && peer.owner.is_none()) {
                            return Ok(Some(PinnedMatch::Invalid));
                        }
                        return Ok(Some(PinnedMatch::Valid(
                            peer.id.clone(),
                            peer.owner.clone(),
                        )));
                    }
                    // A peer that cannot be read may pin it (and be disabled): neither a CA
                    // nor the waiting list may answer for it then.
                    let presented = by_fingerprint.is_some() || by_key.is_some();
                    if presented && !records.unreadable().is_empty() {
                        return Err(SourceError::Unreadable);
                    }
                    Ok(None)
                })
                .map_err(|reason| reason.reading("peer table"))?;
            match found {
                Some(PinnedMatch::Invalid) => return Ok(Verdict::Invalid),
                Some(PinnedMatch::Valid(id, owner)) => {
                    return Ok(Verdict::Valid(Lookup {
                        by: "id".to_owned(),
                        value: id,
                        claims: chain
                            .first()
                            .and_then(|leaf| coqui_access_claims::of_certificate(leaf.as_ref())),
                        owner,
                    }));
                }
                None => {}
            }
        }
        if let Some(ca) = &self.ca
            && attempt.secure == Some(true)
            && let Some(verdict) = trust::by_ca(ca, &self.policy, &self.account, chain)?
        {
            return Ok(verdict);
        }
        if self.trust.pins()
            && let Some(fingerprint) = fingerprint
        {
            self.wait(&fingerprint, attempt.peer);
        }
        Ok(Verdict::Unknown)
    }

    fn describe(&self) -> Result<Description, ProviderError> {
        Ok(Description {
            name: Some("Client certificates".to_owned()),
            takes: Some(takes::REQUEST.to_owned()),
        })
    }
}

impl Directory for MtlsAccounts {
    fn lookup(&self, lookup: Lookup) -> Result<Option<Person>, ProviderError> {
        let by_certificate = if lookup.by == "certificate" {
            lookup
                .value
                .parse::<PeerId>()
                .ok()
                .map(|id| Normal::of_fingerprint(&id))
        } else {
            None
        };
        self.peers
            .read(|records| {
                let allowed = |peer: &&PeerRecord| {
                    !peer.disabled && (!self.owned_only || peer.owner.is_some())
                };
                // A record that cannot be read may be the one asked for: never `None` then.
                let found = match lookup.by.as_str() {
                    "name" => records.key(&lookup.value)?.filter(allowed),
                    "id" => records.find(|peer| allowed(&peer) && peer.id == lookup.value)?,
                    "certificate" => match &by_certificate {
                        Some(own) => records.find(|peer| allowed(&peer) && peer.holds(own))?,
                        None => None,
                    },
                    "email" => records.find(|peer| {
                        allowed(&peer) && peer.email.as_deref() == Some(&lookup.value)
                    })?,
                    _ => None,
                };
                Ok(found.map(|peer| Person {
                    id: peer.id.clone(),
                    name: peer.name.clone(),
                    display_name: None,
                    email: peer.email.clone(),
                    groups: peer.groups.clone(),
                    attributes: Default::default(),
                    owner: peer.owner.clone(),
                }))
            })
            .map_err(|reason| reason.reading("peer table"))
    }
}

impl Accounts for MtlsAccounts {
    fn accounts(&self) -> Result<Vec<AccountInfo>, ProviderError> {
        self.peers
            .read(|records| {
                // A peer that cannot be read is listed too, enrolled and refused.
                Ok(records
                    .readable()
                    .iter()
                    .map(|peer| AccountInfo {
                        id: peer.id.clone(),
                        name: peer.name.clone(),
                        groups: peer.groups.clone(),
                        disabled: Some(peer.disabled),
                        made_unix: peer.made_unix,
                        expires_unix: None,
                        owner: peer.owner.clone(),
                        ..AccountInfo::default()
                    })
                    .chain(records.unreadable_accounts(|peer| peer.owner.as_deref()))
                    .collect())
            })
            .map_err(|reason| reason.reading("peer table"))
    }

    /// Accepts a pin under a name, or changes what is said of a peer there is.
    ///
    /// The `secret` of a peer is a pin: a certificate fingerprint in any spelling
    /// `coqui-peer-tls` reads, or `key:sha256:<hex>` for a public key. For a new name it is
    /// the peer's first pin; for a peer there is it is one more, up to `max_pins`, and saying
    /// one the peer holds changes nothing. `remove:` before a pin takes that pin away alone,
    /// taking the record too when it was the last pin on an enabled peer, and leaving a
    /// disabled one with no pin.
    fn put(&self, account: AccountPut) -> Result<PutOutcome, ProviderError> {
        if !self.limits.allows_field(&account.name) {
            return Err(ProviderError::bad_value("a peer has a name"));
        }
        if account.reset || account.unlock {
            return Err(ProviderError::unsupported(
                "this provider keeps no reset mark or failure count",
            ));
        }
        if account.expires_unix.is_some() {
            return Err(ProviderError::bad_value("peers do not expire"));
        }
        let change = account
            .secret
            .as_deref()
            .map(|text| match text.strip_prefix(REMOVE_PREFIX) {
                Some(pin) => Pin::parse(pin).map(Change::Remove),
                None => Pin::parse(text).map(Change::Add),
            })
            .transpose()
            .map_err(|_| {
                ProviderError::bad_value("that is not a certificate fingerprint or key pin")
            })?;
        let kind = if account.claim {
            PutKind::Claim
        } else if matches!(change, Some(Change::Add(_))) {
            PutKind::Enrol
        } else {
            PutKind::Change
        };
        check_put(&account, kind, self.limits.field_bytes.or_max())?;
        if let Some(groups) = &account.groups
            && !self.limits.allows_groups(groups)
        {
            return Err(ProviderError::bad_value("those groups are not valid"));
        }
        let accepted = self
            .peers
            .change_with(|records| match kind {
                PutKind::Claim => {
                    let table_change = claim_record(
                        records,
                        &account,
                        |peer| peer.owner.as_deref(),
                        |peer, owner| peer.owner = Some(owner),
                    )?;
                    Ok((table_change, Vec::new()))
                }
                PutKind::Change => {
                    let current = change_record(records, &account, |peer| peer.owner.as_deref())?;
                    let mut peer = current.clone();
                    if let Some(Change::Remove(pin)) = &change {
                        let normal = pin
                            .normal()
                            .ok_or_else(|| SourceError::invalid("that is not a certificate pin"))?;
                        if !peer.holds(&normal) {
                            return Err(SourceError::invalid("that peer does not hold that pin"));
                        }
                        if peer.pin_count() == 1 && !peer.disabled && account.disabled != Some(true)
                        {
                            return Ok((TableChange::remove_one(&peer.name), Vec::new()));
                        }
                        peer.take_pin(&normal);
                    }
                    if let Some(groups) = account.groups.clone() {
                        peer.groups = groups;
                    }
                    if let Some(disabled) = account.disabled {
                        peer.disabled = disabled;
                    }
                    if !peer.disabled && peer.pin_count() == 0 {
                        return Ok((TableChange::remove_one(&peer.name), Vec::new()));
                    }
                    Ok((TableChange::put_one(peer), Vec::new()))
                }
                PutKind::Enrol => {
                    let Some(Change::Add(pin)) = &change else {
                        return Err(SourceError::invalid(
                            "a new peer is accepted by a certificate pin",
                        ));
                    };
                    let normal = pin
                        .normal()
                        .ok_or_else(|| SourceError::invalid("that is not a certificate pin"))?;
                    let target = plan_enrol(
                        records,
                        &account,
                        |peer| peer.owner.as_deref(),
                        |peer| peer.disabled,
                    )?;
                    let target_key = match &target {
                        coqui_access_kit::EnrolTarget::Existing { record, .. } => {
                            Some(record.key().into_owned())
                        }
                        coqui_access_kit::EnrolTarget::Fresh => None,
                    };
                    // With an owner, a record of somebody else's under this name is a gone
                    // account's, and gives way to this one.
                    if let Some(holder) = records.find(|peer| peer.holds(&normal))?
                        && target_key.as_deref() != Some(holder.key().as_ref())
                        && !(account.owner.is_some() && holder.name == account.name)
                    {
                        return Err(SourceError::Others);
                    }
                    let (mut peer, remove) = match target {
                        coqui_access_kit::EnrolTarget::Fresh => (
                            PeerRecord {
                                id: secret::identifier().map_err(SourceError::unavailable)?,
                                name: account.name.clone(),
                                owner: account.owner.clone(),
                                certificate: None,
                                pins: Vec::new(),
                                email: None,
                                groups: account.groups.clone().unwrap_or_default(),
                                disabled: account.disabled.unwrap_or(false),
                                made_unix: Some(self.now()),
                            },
                            Vec::new(),
                        ),
                        coqui_access_kit::EnrolTarget::Existing { record, remove } => {
                            let mut peer = record.clone();
                            peer.name = account.name.clone();
                            if account.only {
                                peer.certificate = None;
                                peer.pins.clear();
                            }
                            if let Some(groups) = account.groups.clone() {
                                peer.groups = groups;
                            }
                            if let Some(disabled) = account.disabled {
                                peer.disabled = disabled;
                            }
                            (peer, remove)
                        }
                    };
                    peer.add_pin(pin, self.max_pins)?;
                    let accepted = peer.held().unwrap_or_default();
                    Ok((TableChange::replace_with(remove, vec![peer]), accepted))
                }
            })
            .map_err(|reason| reason.writing("peer table"))?;
        self.waited(&accepted);
        Ok(PutOutcome::default())
    }

    fn remove(&self, name: String) -> Result<(), ProviderError> {
        self.peers
            .remove(&name)
            .map_err(|reason| reason.writing("peer table"))
            .and_then(|removed| {
                removed
                    .then_some(())
                    .ok_or_else(|| ProviderError::not_found("there is no such peer"))
            })
    }

    fn waiting(&self) -> Result<Vec<Waiting>, ProviderError> {
        let _lock = self
            .waiting_lock
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        Ok(self
            .waits()
            .into_iter()
            .rev()
            .map(|waits| Waiting {
                shown: waits.fingerprint.canonical(),
                label: Some(waits.fingerprint.to_base32_grouped()),
                peer: waits.peer,
                seen_unix: Some(waits.seen_unix),
            })
            .collect())
    }
}

/// The source a waiting entry counts against: `address:port`, or a bare address; anything
/// else shares the one bucket of peers whose address is not known.
fn source_of(peer: Option<&str>) -> Option<SocketAddr> {
    let peer = peer?;
    peer.parse::<SocketAddr>()
        .ok()
        .or_else(|| peer.parse().ok().map(|address| SocketAddr::new(address, 0)))
}

/// The records as a source of pins for a matcher: an enabled record named like the person
/// holds the fingerprint or the public key the certificate presented.
impl coqui_access_kit::pins::PinSource for MtlsAccounts {
    fn check(
        &self,
        person: &Person,
        pins: &coqui_access_kit::pins::PinSet,
    ) -> Result<coqui_access_kit::pins::PinCheck, ProviderError> {
        use coqui_access_kit::pins::PinCheck;
        let wanted: Vec<Normal> = pins
            .fingerprint
            .as_deref()
            .and_then(|text| text.parse::<PeerId>().ok())
            .map(|id| Normal::of_fingerprint(&id))
            .into_iter()
            .chain(pins.key.as_ref().and_then(|value| {
                Pin {
                    kind: Pin::KEY.to_owned(),
                    value: value.clone(),
                }
                .normal()
            }))
            .collect();
        let wanted_owner = (self.owner_of)(person);
        let held = self
            .peers
            .read(|records| {
                let matches =
                    |peer: &PeerRecord| !peer.disabled && wanted.iter().any(|pin| peer.holds(pin));
                if !wanted_owner.is_empty()
                    && let Some(owned) = records
                        .readable()
                        .iter()
                        .find(|peer| peer.owner.as_deref() == Some(wanted_owner.as_str()))
                {
                    return Ok(matches(owned));
                }
                match records.key(&person.name)? {
                    Some(peer) => {
                        if peer.owner.is_some() {
                            return Ok(false);
                        }
                        if self.owned_only {
                            return Ok(false);
                        }
                        Ok(matches(peer))
                    }
                    None => {
                        if !wanted_owner.is_empty() && !records.unreadable().is_empty() {
                            return Err(SourceError::Unreadable);
                        }
                        Ok(false)
                    }
                }
            })
            .map_err(|reason| reason.reading("peer table"))?;
        Ok(if held {
            PinCheck::Holds
        } else {
            PinCheck::Absent
        })
    }
}

enum PinnedMatch {
    Invalid,
    Valid(String, Option<String>),
}

/// What a `secret` asks of a peer's pins.
enum Change {
    Add(Pin),
    Remove(Pin),
}

/// Before a pin in a `secret`: take that pin away from the peer.
const REMOVE_PREFIX: &str = "remove:";

/// The public key pin of the certificate the transport proved the client holds the key of:
/// the first of the chain, and only when the attempt is `secure` and its fingerprint, if
/// it carries one, is that certificate's.
fn key_of_leaf(attempt: &Attempt, chain: &[coqui_access::guatiao::Bytes]) -> Option<Pin> {
    let leaf = chain.first()?;
    if attempt.secure != Some(true) {
        return None;
    }
    if let Some(text) = &attempt.certificate
        && text.parse::<PeerId>().ok() != Some(PeerId::of(leaf.as_ref()))
    {
        return None;
    }
    Pin::key_of_certificate(leaf.as_ref())
}

/// What each peer must be, and that no two have one name, one id or one pin.
fn checks(max: usize, max_pins: usize, limits: RecordLimits) -> RecordChecks<PeerRecord> {
    RecordChecks::new(max, move |peer: &PeerRecord| {
        if peer.own_pin() == Some(None) {
            return Some("the certificate is not identified by its SHA-256 fingerprint");
        }
        let Some(held) = peer.held() else {
            return Some("a pin is no SHA-256 fingerprint or public key");
        };
        if !peer.disabled && held.is_empty() {
            Some("the peer holds no pin")
        } else if held.len() > max_pins {
            Some("the peer holds too many pins")
        } else if held
            .iter()
            .enumerate()
            .any(|(at, pin)| held[..at].contains(pin))
        {
            Some("the peer holds one pin twice")
        } else if !limits.allows_field(&peer.id) {
            Some("the id is not valid")
        } else if !limits.allows_field(&peer.name) {
            Some("the name is not valid")
        } else if peer
            .owner
            .as_deref()
            .is_some_and(|owner| !limits.allows_field(owner))
        {
            Some("the owner is not valid")
        } else if !limits.allows_groups(&peer.groups) {
            Some("the groups are not valid")
        } else if peer
            .email
            .as_ref()
            .is_some_and(|email| !limits.allows_email(email))
        {
            Some("the email address is not valid")
        } else {
            None
        }
    })
    .unshared("another record has the same id", |peer| {
        vec![Cow::Borrowed(peer.id.as_str())]
    })
    .unshared("another record has the same pin", |peer| {
        peer.valid_pins()
            .map(|pin| Cow::Owned(format!("{:?} {}", pin.kind, pin.value)))
            .collect()
    })
}

#[cfg(test)]
mod tests {
    use coqui_peer_tls::Identity;

    use super::*;

    fn attempt(certificate: Option<&str>) -> Attempt {
        Attempt {
            name: Some("ignored".to_owned()),
            secret: Some("ignored".to_owned()),
            secure: Some(true),
            certificate: certificate.map(str::to_owned),
            peer: Some("192.0.2.7:4000".to_owned()),
            ..Attempt::default()
        }
    }

    fn fingerprint() -> PeerId {
        Identity::generate().unwrap().fingerprint()
    }

    #[test]
    fn create_of_a_held_name_re_keys_nothing_and_change_of_a_missing_one_makes_nothing() {
        use coqui_access::PutIntent;

        let table = Arc::new(MemoryTable::new());
        let peers = MtlsAccounts::builder()
            .table(table.clone())
            .build()
            .unwrap();
        let first = fingerprint();
        let put = |name: &str, pin: &PeerId, intent| AccountPut {
            name: name.to_owned(),
            secret: Some(pin.to_string()),
            intent: Some(intent),
            ..AccountPut::default()
        };
        peers.put(put("site-a", &first, PutIntent::Create)).unwrap();
        let before = table.load().unwrap().revision;
        let second = fingerprint();
        let refused = peers
            .put(put("site-a", &second, PutIntent::Create))
            .unwrap_err();
        assert!(coqui_access::error::is_taken(&refused), "{refused:?}");
        assert_eq!(table.load().unwrap().revision, before, "nothing written");
        assert_eq!(
            peers
                .authenticate(attempt(Some(&second.to_string())))
                .unwrap(),
            Verdict::Unknown
        );
        let refused = peers
            .put(put("site-b", &second, PutIntent::Change))
            .unwrap_err();
        assert_eq!(
            refused.status,
            coqui_access::guatiao::Status::GUATIAO_ERR_NOT_FOUND
        );
        assert_eq!(table.load().unwrap().revision, before, "nothing made");
        peers
            .put(put("site-a", &second, PutIntent::Change))
            .unwrap();
        assert!(matches!(
            peers
                .authenticate(attempt(Some(&second.to_string())))
                .unwrap(),
            Verdict::Valid(_)
        ));
    }

    #[test]
    fn authenticates_only_known_certificates_and_resolves_groups() {
        let known = fingerprint();
        let certificate = known.to_string();
        let peers = MtlsAccounts::builder()
            .table(Arc::new(MemoryTable::from_records([PeerRecord::new(
                "service-1",
                "site-a",
                &known,
            )
            .groups(["site-a"])])))
            .build()
            .unwrap();
        let Verdict::Valid(lookup) = peers.authenticate(attempt(Some(&certificate))).unwrap()
        else {
            panic!("known certificate was rejected");
        };
        let person = peers.lookup(lookup).unwrap().unwrap();
        assert_eq!(person.id, "service-1");
        assert_eq!(person.groups, vec!["site-a"]);
        // Any spelling of the fingerprint is the same certificate.
        let hex = known.canonical();
        assert!(matches!(
            peers.authenticate(attempt(Some(&hex))).unwrap(),
            Verdict::Valid(_)
        ));
        assert_eq!(peers.authenticate(attempt(None)).unwrap(), Verdict::Unknown);
        assert_eq!(
            peers
                .authenticate(attempt(Some("not-a-fingerprint")))
                .unwrap(),
            Verdict::Unknown
        );
        assert!(!format!("{peers:?}").contains(&certificate));
    }

    #[test]
    fn a_disabled_peer_is_refused_and_one_certificate_is_one_peer() {
        let known = fingerprint();
        let certificate = known.to_string();
        let build = |records: Vec<PeerRecord>| {
            MtlsAccounts::builder()
                .table(Arc::new(MemoryTable::from_records(records)))
                .build()
        };
        let peers = build(vec![
            PeerRecord::new("service-1", "site-a", &known).disabled(true),
        ])
        .unwrap();
        assert_eq!(
            peers.authenticate(attempt(Some(&certificate))).unwrap(),
            Verdict::Invalid
        );
        assert!(
            peers
                .lookup(Lookup {
                    by: "id".to_owned(),
                    value: "service-1".to_owned(),
                    ..Lookup::default()
                })
                .unwrap()
                .is_none()
        );
        let twice = vec![
            PeerRecord::new("1", "a", &known),
            PeerRecord::new("2", "b", &known),
        ];
        let peers = build(twice).unwrap();
        let answer = peers.authenticate(attempt(Some(&certificate)));
        let internal = coqui_access::guatiao::Status::GUATIAO_ERR_INTERNAL;
        assert_eq!(answer.unwrap_err().status, internal);
    }

    #[test]
    fn an_unknown_certificate_waits_and_is_accepted_by_putting_it() {
        let peers = MtlsAccounts::builder().build().unwrap();
        let fingerprint = fingerprint();
        let shown = fingerprint.to_string();
        assert_eq!(
            peers.authenticate(attempt(Some(&shown))).unwrap(),
            Verdict::Unknown
        );
        // Asking again from the same address does not write it again.
        peers.authenticate(attempt(Some(&shown))).unwrap();
        let waiting = peers.waiting().unwrap();
        assert_eq!(waiting.len(), 1);
        assert_eq!(waiting[0].shown, fingerprint.canonical());
        assert_eq!(waiting[0].label, Some(fingerprint.to_base32_grouped()));
        assert_eq!(waiting[0].peer.as_deref(), Some("192.0.2.7:4000"));

        peers
            .put(AccountPut {
                name: "site-b".to_owned(),
                secret: Some(waiting[0].shown.clone()),
                groups: Some(vec!["site-b".to_owned()]),
                ..AccountPut::default()
            })
            .unwrap();
        assert!(peers.waiting().unwrap().is_empty());
        assert!(matches!(
            peers.authenticate(attempt(Some(&shown))).unwrap(),
            Verdict::Valid(_)
        ));
        assert_eq!(peers.accounts().unwrap()[0].name, "site-b");
        // The same certificate cannot be two peers; a new peer needs a certificate.
        assert!(
            peers
                .put(AccountPut {
                    name: "site-c".to_owned(),
                    secret: Some(shown),
                    ..AccountPut::default()
                })
                .is_err()
        );
        assert!(
            peers
                .put(AccountPut {
                    name: "site-c".to_owned(),
                    ..AccountPut::default()
                })
                .is_err()
        );
        peers.remove("site-b".to_owned()).unwrap();
        assert!(peers.remove("site-b".to_owned()).is_err());
    }

    #[test]
    fn one_address_holds_one_waiting_place() {
        let peers = MtlsAccounts::builder().build().unwrap();
        for _ in 0..3 {
            let shown = fingerprint().to_string();
            peers.authenticate(attempt(Some(&shown))).unwrap();
        }
        assert_eq!(peers.waiting().unwrap().len(), 1);
    }

    fn from_source(last: u8, certificate: &PeerId) -> Attempt {
        Attempt {
            peer: Some(format!("192.0.2.{last}:4000")),
            certificate: Some(certificate.to_string()),
            ..Attempt::default()
        }
    }

    #[test]
    fn two_providers_over_one_waiting_table_share_a_sources_place() {
        let waiting = Arc::new(MemoryTable::<Unaccepted>::new());
        let build = || {
            MtlsAccounts::builder()
                .waiting(waiting.clone())
                .build()
                .unwrap()
        };
        let (first, second) = (build(), build());
        first.authenticate(from_source(9, &fingerprint())).unwrap();
        // The second provider has not seen the first one's entry in memory, only in the table.
        second.authenticate(from_source(9, &fingerprint())).unwrap();
        assert_eq!(
            waiting.load().unwrap().records.len(),
            1,
            "one place for 192.0.2.9"
        );
    }

    #[test]
    fn providers_racing_over_one_waiting_table_never_pass_its_total() {
        let waiting = Arc::new(MemoryTable::<Unaccepted>::new());
        let limits = {
            let mut limits = default_waiting_limits();
            limits.total = 3;
            limits
        };
        let providers: Vec<Arc<MtlsAccounts>> = (0..2)
            .map(|_| {
                Arc::new(
                    MtlsAccounts::builder()
                        .waiting(waiting.clone())
                        .waiting_limits(limits)
                        .build()
                        .unwrap(),
                )
            })
            .collect();
        let start = Arc::new(std::sync::Barrier::new(16));
        let threads: Vec<_> = (0..16u8)
            .map(|number| {
                let provider = providers[usize::from(number % 2)].clone();
                let start = start.clone();
                let from = from_source(number + 10, &fingerprint());
                std::thread::spawn(move || {
                    start.wait();
                    provider.authenticate(from).unwrap();
                })
            })
            .collect();
        for thread in threads {
            thread.join().unwrap();
        }
        assert_eq!(waiting.load().unwrap().records.len(), 3);
    }

    #[test]
    fn the_waiting_limits_and_the_waiting_table_are_the_callers() {
        let waiting = Arc::new(MemoryTable::<Unaccepted>::new());
        let peers = MtlsAccounts::builder()
            .waiting(waiting.clone())
            .waiting_limits({
                let mut limits = default_waiting_limits();
                limits.total = 2;
                limits
            })
            .build()
            .unwrap();
        for last in 1..=3 {
            let from = Attempt {
                peer: Some(format!("192.0.2.{last}:4000")),
                certificate: Some(fingerprint().to_string()),
                ..Attempt::default()
            };
            peers.authenticate(from).unwrap();
        }
        // Full: the newcomer is not written down, and nobody is pushed out for it.
        let kept = waiting.load().unwrap().records;
        assert_eq!(kept.len(), 2);
        assert_eq!(kept[0].peer.as_deref(), Some("192.0.2.1:4000"));
        assert_eq!(peers.waiting().unwrap().len(), 2);
    }

    /// The addresses the waiting table holds entries from, in the table's order.
    fn sources(waiting: &MemoryTable<Unaccepted>) -> Vec<String> {
        waiting
            .load()
            .unwrap()
            .records
            .into_iter()
            .map(|entry| entry.peer.unwrap())
            .collect()
    }

    fn replacing(waiting: &Arc<MemoryTable<Unaccepted>>, places: usize) -> MtlsAccountsBuilder {
        let mut limits = default_waiting_limits();
        limits.total = places;
        MtlsAccounts::builder()
            .waiting(waiting.clone())
            .waiting_limits(limits)
            .waiting_when_total_full(WhenTotalFull::ReplaceLargestSource)
    }

    #[test]
    fn a_full_list_that_replaces_drops_the_oldest_in_the_write_that_adds_the_newcomer() {
        let waiting = Arc::new(MemoryTable::<Unaccepted>::new());
        let peers = replacing(&waiting, 2).build().unwrap();
        for last in 1..=2 {
            peers
                .authenticate(from_source(last, &fingerprint()))
                .unwrap();
        }
        let before = waiting.load().unwrap().revision.get();
        peers.authenticate(from_source(3, &fingerprint())).unwrap();
        assert_eq!(sources(&waiting), ["192.0.2.2:4000", "192.0.2.3:4000"]);
        assert_eq!(
            waiting.load().unwrap().revision.get(),
            before + 1,
            "one write"
        );
    }

    #[test]
    fn a_full_list_gives_up_the_older_entry_however_old_and_however_ordered() {
        // Centuries old, so older than any machine's uptime; the older one second in the table.
        let seen = |address: &str, seen_unix| {
            Unaccepted::new(&fingerprint(), Some(address.to_owned()), seen_unix)
        };
        let waiting = Arc::new(MemoryTable::from_records([
            seen("192.0.2.1:4000", -8_000_000_000),
            seen("192.0.2.2:4000", -9_000_000_000),
        ]));
        let peers = replacing(&waiting, 2).build().unwrap();
        peers.authenticate(from_source(3, &fingerprint())).unwrap();
        assert_eq!(sources(&waiting), ["192.0.2.1:4000", "192.0.2.3:4000"]);
    }

    #[test]
    fn the_largest_source_of_a_table_another_wrote_gives_way() {
        let entry = |address: &str, seen: i64| {
            Unaccepted::new(&fingerprint(), Some(address.to_owned()), seen)
        };
        let waiting = Arc::new(MemoryTable::from_records([
            entry("192.0.2.1:4000", 100),
            entry("192.0.2.2:4000", 200),
            entry("192.0.2.2:4001", 300),
        ]));
        let mut limits = default_waiting_limits();
        limits.per_source = 2;
        limits.total = 3;
        let peers = replacing(&waiting, 3)
            .waiting_limits(limits)
            .build()
            .unwrap();
        peers.authenticate(from_source(3, &fingerprint())).unwrap();
        assert_eq!(
            sources(&waiting),
            ["192.0.2.1:4000", "192.0.2.2:4001", "192.0.2.3:4000"]
        );
    }

    #[test]
    fn a_source_holding_its_place_can_be_told_to_replace_it() {
        let waiting = Arc::new(MemoryTable::<Unaccepted>::new());
        let peers = MtlsAccounts::builder()
            .waiting(waiting.clone())
            .waiting_when_full(WhenFull::ReplaceOldest)
            .build()
            .unwrap();
        let [first, second] = [(); 2].map(|()| fingerprint());
        // The table keeps whole seconds, and a source records one new peer a second.
        waiting
            .put(Unaccepted::new(
                &first,
                Some("192.0.2.9:4000".to_owned()),
                unix_now() - 5,
            ))
            .unwrap();
        peers.authenticate(from_source(9, &second)).unwrap();
        let kept = waiting.load().unwrap().records;
        assert_eq!(kept.len(), 1);
        assert_eq!(kept[0].fingerprint, second);
    }

    #[test]
    fn a_full_list_refuses_by_default_and_says_what_it_was_told() {
        let peers = MtlsAccounts::builder().build().unwrap();
        let text = format!("{peers:?}");
        assert!(text.contains("waiting_when_full: Refuse"), "{text}");
        assert!(text.contains("waiting_when_total_full: Refuse"), "{text}");
    }

    #[test]
    fn two_addresses_in_one_ipv6_64_share_one_place() {
        let peers = MtlsAccounts::builder().build().unwrap();
        for (address, expected) in [
            ("[2001:db8:1:2::1]:4000", 1),
            ("[2001:db8:1:2:ffff::9]:4000", 1),
            ("[2001:db8:1:3::1]:4000", 2),
            ("[::ffff:192.0.2.1]:4000", 3),
            ("192.0.2.1:5000", 3),
        ] {
            let from = Attempt {
                peer: Some(address.to_owned()),
                certificate: Some(fingerprint().to_string()),
                ..Attempt::default()
            };
            peers.authenticate(from).unwrap();
            assert_eq!(peers.waiting().unwrap().len(), expected, "{address}");
        }
    }

    #[test]
    fn a_provider_built_over_a_waiting_table_counts_what_is_there() {
        let waiting = Arc::new(MemoryTable::<Unaccepted>::new());
        let one = fingerprint();
        let shown = one.to_string();
        let first = MtlsAccounts::builder()
            .waiting(waiting.clone())
            .build()
            .unwrap();
        first.authenticate(attempt(Some(&shown))).unwrap();
        // A provider built over the same table counts the entry against its source: the
        // source's one place stays with the first fingerprint, and a newcomer is not written down.
        let again = MtlsAccounts::builder()
            .waiting(waiting.clone())
            .build()
            .unwrap();
        again.authenticate(attempt(Some(&shown))).unwrap();
        assert_eq!(waiting.load().unwrap().records.len(), 1, "already waiting");
        let other = fingerprint();
        again
            .authenticate(attempt(Some(&other.to_string())))
            .unwrap();
        let kept = waiting.load().unwrap().records;
        assert_eq!(kept.len(), 1, "one place for 192.0.2.7");
        assert_eq!(kept[0].fingerprint, one);
    }

    #[test]
    fn fingerprints_are_kept_in_their_canonical_form_and_read_in_any() {
        let known = fingerprint();
        let record = PeerRecord::new("1", "a", &known);
        let value = record.to_value().unwrap();
        let map = coqui_access::guatiao::Map::try_from(value.clone()).unwrap();
        assert_eq!(
            map.get("certificate")
                .map(|text| String::from_value(text).unwrap()),
            Some(known.canonical())
        );
        assert_eq!(PeerRecord::from_value(&value).unwrap(), record);
        let mut grouped = map.clone();
        grouped.set("certificate", known.to_base32_grouped());
        let read = PeerRecord::from_value(&grouped.into()).unwrap();
        assert!(read.holds(&Normal::of_fingerprint(&known)));
        let mut bad = map;
        bad.set("certificate", "bad");
        let read = PeerRecord::from_value(&bad.into()).unwrap();
        assert!(read.held().is_none());
    }

    #[test]
    fn a_waiting_table_that_cannot_be_written_means_nobody_waits() {
        struct Fixed;
        impl Table<Unaccepted> for Fixed {
            fn load(&self) -> Result<coqui_access_kit::Snapshot<Unaccepted>, SourceError> {
                Ok(coqui_access_kit::Snapshot::new(
                    coqui_access_kit::Revision::default(),
                    Vec::new(),
                ))
            }
        }
        let peers = MtlsAccounts::builder()
            .waiting(Arc::new(Fixed))
            .build()
            .unwrap();
        assert_eq!(
            peers
                .authenticate(attempt(Some(&fingerprint().to_string())))
                .unwrap(),
            Verdict::Unknown
        );
        assert!(peers.waiting().unwrap().is_empty());
    }
}
