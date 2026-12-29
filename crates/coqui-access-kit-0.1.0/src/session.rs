//! Sessions a sign-in leaves behind: issued once as `<id>.<secret>`, checked by reading
//! one record without writing, and ended by timeout, sign-out or cause. A token made
//! elsewhere is carried over by its SHA-256 ([`Sessions::import`]).
//!
//! **A session that stands is not yet a sign-in that stands.** [`Sessions::check`] answers
//! only that the token was issued, has not ended and has not run out. A consumer still looks
//! the person up again and asks the sign-in policy again through [`StandingSession::resume`].

use std::borrow::Cow;
use std::collections::{HashMap, HashSet};
use std::fmt;
use std::sync::atomic::AtomicI64;
use std::sync::{Arc, Mutex, PoisonError};

use coqui_access::guatiao::{FromValue, Schema, ToValue};
use coqui_access::{Factor, Person, SignInContext, methods, purposes};
use coqui_builder::Describe;
use data_encoding::HEXLOWER;

use crate::secret;
use crate::standing::{
    CLOCK_SKEW_S, Clock, SWEEP_INTERVAL_S, add_secs, check_nonzero_limits, order_stamp,
    table_error_message, turn,
};
use crate::table::{Keyed, SourceError, Table, unix_now};

/// How long a session lasts from sign-in by default, in seconds: 12 hours.
pub const DEFAULT_LASTS_S: u64 = 43_200;

/// How many sessions of one kind (page or program) one person may hold at once by default.
pub const DEFAULT_PER_PERSON: u32 = 20;

/// Domain separation for session secret digests.
const SECRET_DOMAIN: &str = "session";

/// Domain separation for the id of an imported session, derived from its token's digest.
const IMPORTED_ID_DOMAIN: &str = "session-imported-id";

/// Domain separation for what an imported session keeps of its token's digest. It is not
/// [`SECRET_DOMAIN`], so neither kind of record opens the way the other does.
const IMPORTED_SECRET_DOMAIN: &str = "session-imported";

/// Minimum seconds between touch retries after a failed or dropped touch, and minimum
/// interval when `idle_s` is set.
const MIN_TOUCH_INTERVAL_S: i64 = 60;

/// Interval between touches when `idle_s` is `None`, in seconds (1 hour), so `seen` still
/// updates for [`Sessions::list`].
const LIST_TOUCH_INTERVAL_S: i64 = 3_600;

/// Bounds on a [`Sessions`] store. As configuration each key is optional and takes the
/// default named, or `none` for no bound.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Describe)]
#[non_exhaustive]
pub struct SessionLimits {
    /// How long a session lasts from sign-in, in seconds, never moved on by use: 43,200 (12
    /// hours); `none` for no fixed end.
    #[map(default = Some(DEFAULT_LASTS_S), none = "none")]
    pub lasts_s: Option<u64>,
    /// How long a session lasts without use, in seconds; `none` for no idle timeout.
    #[map(default = None, none = "none")]
    pub idle_s: Option<u64>,
    /// How many sessions of one kind (page or program) one person may hold at once: 20. The
    /// one unused longest goes when a new one would pass it; `none` for no bound.
    #[map(default = Some(DEFAULT_PER_PERSON), none = "none")]
    pub per_person: Option<u32>,
}

impl SessionLimits {
    /// The defaults: 12 hours fixed end, no idle timeout, 20 sessions per person.
    pub const DEFAULT: Self = Self {
        lasts_s: Some(DEFAULT_LASTS_S),
        idle_s: None,
        per_person: Some(DEFAULT_PER_PERSON),
    };

    /// These limits with `lasts_s`.
    #[must_use]
    pub const fn lasts_s(mut self, lasts_s: Option<u64>) -> Self {
        self.lasts_s = lasts_s;
        self
    }

    /// These limits with `idle_s`.
    #[must_use]
    pub const fn idle_s(mut self, idle_s: Option<u64>) -> Self {
        self.idle_s = idle_s;
        self
    }

    /// These limits with `per_person`.
    #[must_use]
    pub const fn per_person(mut self, per_person: Option<u32>) -> Self {
        self.per_person = per_person;
        self
    }

    fn touch_interval_s(self) -> i64 {
        match self.idle_s {
            Some(idle) => i64::try_from(idle / 10)
                .unwrap_or(i64::MAX)
                .max(MIN_TOUCH_INTERVAL_S),
            None => LIST_TOUCH_INTERVAL_S,
        }
    }
}

impl Default for SessionLimits {
    fn default() -> Self {
        Self::DEFAULT
    }
}

/// What the sign-in leaned on, so that a session can be ended when that credential goes or
/// checked for recency.
#[derive(Debug, Clone, Default, PartialEq, Eq, ToValue, FromValue, Schema)]
#[map(crate = ::coqui_access::guatiao)]
#[non_exhaustive]
pub struct Marks {
    /// When a password was typed (Unix seconds), for a host that asks again before a
    /// sensitive action.
    pub password_at: Option<i64>,
    /// Fingerprint (`sha256:<hex>`) of the client certificate the request carried, whether or
    /// not it was a sign-in step.
    pub certificate: Option<String>,
    /// Whether the `certificate` step was accepted by a pin of this very fingerprint, as the
    /// host found at sign-in: `Some(true)` when it was, `Some(false)` when it was accepted
    /// otherwise (a pin of its public key, a certificate authority), `None` when the host did
    /// not say, as in every record written before this mark was. A host that checks a session
    /// again by the fingerprint alone does so only when this is `Some(true)`. It goes with
    /// `certificate`: when a step's certificate replaces the one held, its mark does too.
    pub certificate_pinned: Option<bool>,
    /// Credential id of the passkey that signed in.
    pub passkey: Option<String>,
    /// Creation timestamp (Unix seconds) of the one-time-code enrolment that passed.
    pub code_made: Option<i64>,
    /// Free text for a list: a browser name, an address.
    pub origin: Option<String>,
}

impl Marks {
    /// These marks with `password_at`.
    #[must_use]
    pub fn password_at(mut self, at: i64) -> Self {
        self.password_at = Some(at);
        self
    }

    /// These marks with `certificate`.
    #[must_use]
    pub fn certificate(mut self, fingerprint: impl Into<String>) -> Self {
        self.certificate = Some(fingerprint.into());
        self
    }

    /// These marks with `certificate_pinned`.
    #[must_use]
    pub fn certificate_pinned(mut self, pinned: bool) -> Self {
        self.certificate_pinned = Some(pinned);
        self
    }

    /// These marks with `passkey`.
    #[must_use]
    pub fn passkey(mut self, id: impl Into<String>) -> Self {
        self.passkey = Some(id.into());
        self
    }

    /// These marks with `code_made`.
    #[must_use]
    pub fn code_made(mut self, made: i64) -> Self {
        self.code_made = Some(made);
        self
    }

    /// These marks with `origin`.
    #[must_use]
    pub fn origin(mut self, origin: impl Into<String>) -> Self {
        self.origin = Some(origin.into());
        self
    }
}

/// What the host found out when a sign-in finished.
#[derive(Debug, Clone, PartialEq, Eq, ToValue, FromValue, Schema)]
#[map(crate = ::coqui_access::guatiao)]
#[non_exhaustive]
pub struct SignedIn {
    /// Whose session it is: any text without a NUL that the host picks and never gives to somebody
    /// else.
    pub person: String,
    /// Display name for a person to read in a list; never compared.
    #[map(default, skip_serializing_if = String::is_empty)]
    pub name: String,
    /// Every step that passed, in order.
    #[map(default, skip_serializing_if = Vec::is_empty)]
    pub steps: Vec<Factor>,
    /// Credentials and context the sign-in leaned on.
    #[map(default)]
    pub marks: Marks,
    /// Signed in by a program rather than a page; `per_person` counts programs and pages
    /// apart.
    #[map(default, skip_serializing_if = core::ops::Not::not)]
    pub program: bool,
}

impl SignedIn {
    /// A completed sign-in for `person` with `steps`.
    pub fn new(person: impl Into<String>, steps: Vec<Factor>) -> Self {
        Self {
            person: person.into(),
            name: String::new(),
            steps,
            marks: Marks::default(),
            program: false,
        }
    }

    /// The same sign-in with display `name`.
    #[must_use]
    pub fn name(mut self, name: impl Into<String>) -> Self {
        self.name = name.into();
        self
    }

    /// The same sign-in with `marks`.
    #[must_use]
    pub fn marks(mut self, marks: Marks) -> Self {
        self.marks = marks;
        self
    }

    /// The same sign-in marked as a program (`true`) or page (`false`).
    #[must_use]
    pub fn program(mut self, program: bool) -> Self {
        self.program = program;
        self
    }
}

/// A session as [`Sessions::issue`], [`Sessions::import`] and [`Sessions::list`] answer it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Session {
    /// Random identifier, safe in a log or a list, opening nothing on its own.
    pub id: String,
    /// Who signed in and how.
    pub signed_in: SignedIn,
    /// When the session was issued, in Unix seconds.
    pub issued: i64,
    /// When the session was last seen, in Unix seconds.
    pub seen: i64,
    /// Fixed end in Unix seconds, if it has one: the earlier of the one it was recorded with and
    /// `issued` plus the `lasts_s` of the [`Sessions`] answering.
    pub until: Option<i64>,
    /// Orders sessions issued in one second: the later issued has the greater, so
    /// `(issued, order)` is the order of issue, which `per_person` trims by among sessions last
    /// used together. `None` for a session recorded without it, which comes before any that
    /// has it.
    pub order: Option<i64>,
}

/// What [`Sessions::issue`] did. `Debug` hides the token.
#[derive(Clone)]
#[non_exhaustive]
pub struct Issued {
    /// The token, `<id>.<secret>`, given out this once.
    pub token: String,
    /// The session the token opens.
    pub session: Session,
    /// The sessions of the person that stood until now and `per_person` ended to make room for
    /// this one, the first to go first: a host closes what it holds open for them. Those that had
    /// run out by themselves are removed too and are not among them.
    pub ended: Vec<Session>,
    /// Why the older sessions could not all be read or removed, when they could not: the new
    /// session stands all the same, more than `per_person` may stand until the next
    /// [`Sessions::issue`] tries again, and `ended` holds those that did go.
    pub trim_error: Option<SessionError>,
}

impl fmt::Debug for Issued {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("Issued")
            .field("token", &"[REDACTED]")
            .field("id", &self.session.id)
            .field("ended", &self.ended.len())
            .field("trim_error", &self.trim_error)
            .finish()
    }
}

/// What a [`Table<SessionRecord>`] stores for one session: never the secret itself, only its
/// domain-separated digest.
#[derive(Clone, PartialEq, Eq, ToValue, FromValue, Schema)]
#[map(crate = ::coqui_access::guatiao)]
pub struct SessionRecord {
    id: String,
    secret_hash: String,
    signed_in: SignedIn,
    issued: i64,
    seen: i64,
    until: Option<i64>,
    /// Orders sessions issued in one second: the later issued has the greater. Absent in a
    /// record written before it was, which comes before any that has it.
    order: Option<i64>,
}

impl SessionRecord {
    /// The end under a lifetime of `lasts_s`: the one recorded, or `issued + lasts_s` when that
    /// is earlier.
    fn until_under(&self, lasts_s: Option<u64>) -> Option<i64> {
        let longest = lasts_s.map(|lasts| add_secs(self.issued, lasts));
        [self.until, longest].into_iter().flatten().min()
    }

    fn into_session(self, seen: i64, lasts_s: Option<u64>) -> Session {
        let until = self.until_under(lasts_s);
        Session {
            id: self.id,
            signed_in: self.signed_in,
            issued: self.issued,
            seen,
            until,
            order: self.order,
        }
    }
}

impl fmt::Debug for SessionRecord {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("SessionRecord")
            .field("id", &self.id)
            .field("person", &self.signed_in.person)
            .field("issued", &self.issued)
            .field("seen", &self.seen)
            .field("until", &self.until)
            .finish_non_exhaustive()
    }
}

impl Keyed for SessionRecord {
    fn key(&self) -> Cow<'_, str> {
        Cow::Borrowed(&self.id)
    }

    fn account(&self) -> Option<Cow<'_, str>> {
        Some(Cow::Borrowed(&self.signed_in.person))
    }
}

/// Why a session operation failed. Never holds a token or secret.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SessionError {
    /// The store could not be reached or read; refuse the request and ask to try again, never
    /// treating it as signed out.
    Unavailable(String),
    /// The configuration or request was refused.
    Refused(String),
}

impl fmt::Display for SessionError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Unavailable(reason) | Self::Refused(reason) => formatter.write_str(reason),
        }
    }
}

impl core::error::Error for SessionError {}

fn table_error(error: SourceError) -> SessionError {
    SessionError::Unavailable(table_error_message(
        error,
        "the session record cannot be read",
    ))
}

/// Which sessions of a person [`Sessions::end_all`] ends.
///
/// A session with an `approved` step (a device signed in from another one) also matches
/// [`Password`](Self::Password), [`Certificate`](Self::Certificate),
/// [`Passkey`](Self::Passkey) and [`Code`](Self::Code), whatever `keep` or id they name: which
/// credential its approver had used is not recorded.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Which<'a> {
    /// Every session of that person, unreadable records included.
    Every,
    /// Every session of that person except the one with this session id.
    EveryBut(&'a str),
    /// Sessions that passed a `password` step.
    Password,
    /// Sessions that passed a `certificate` step, sparing those whose `certificate` mark
    /// matches `keep`.
    Certificate {
        /// Fingerprint to keep, if any.
        keep: Option<&'a str>,
    },
    /// Sessions that passed a `passkey` step; when `Some(id)`, only those whose `passkey`
    /// mark matches `id`.
    Passkey(Option<&'a str>),
    /// Sessions that passed a `totp` or `recovery_code` step.
    Code,
}

impl Which<'_> {
    fn matches(&self, record: &SessionRecord) -> bool {
        let has = |method: &str| {
            record
                .signed_in
                .steps
                .iter()
                .any(|step| step.method == method)
        };
        match self {
            Self::Every => true,
            Self::EveryBut(keep_id) => record.id != *keep_id,
            // Whoever approved it may have used the credential that changed.
            _ if has(methods::APPROVED) => true,
            Self::Password => has(methods::PASSWORD),
            Self::Certificate { keep } => {
                has(methods::CERTIFICATE)
                    && keep.is_none_or(|kept| {
                        record.signed_in.marks.certificate.as_deref() != Some(kept)
                    })
            }
            Self::Passkey(id) => {
                has(methods::PASSKEY)
                    && id.is_none_or(|target| {
                        record.signed_in.marks.passkey.as_deref() == Some(target)
                    })
            }
            Self::Code => has(methods::TOTP) || has(methods::RECOVERY_CODE),
        }
    }
}

/// What [`Sessions::check`] and [`Sessions::standing`] answer.
#[derive(Debug, Clone)]
#[must_use]
pub enum Checked {
    /// The session stands. Look the person up and ask the policy again with
    /// [`StandingSession::resume`].
    Stands(StandingSession),
    /// Never issued, ended or expired.
    Gone,
}

#[derive(Debug, Clone)]
struct SeenEntry {
    person: String,
    last_used: i64,
    last_touched: Option<i64>,
    next_due: Option<i64>,
}

/// A session that stands at the moment it was checked.
#[derive(Clone)]
pub struct StandingSession(Arc<StandingInner>);

struct StandingInner {
    id: String,
    signed_in: SignedIn,
    issued: i64,
    record_seen: i64,
    ends: Option<i64>,
    limits: SessionLimits,
    clock: Clock,
    state: Arc<Mutex<HashMap<String, SeenEntry>>>,
}

impl fmt::Debug for StandingSession {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("StandingSession")
            .field("id", &self.0.id)
            .field("steps", &self.0.signed_in.steps)
            .field("ends", &self.0.ends)
            .finish_non_exhaustive()
    }
}

impl StandingSession {
    /// Whose session this is ([`SignedIn::person`]).
    pub fn person(&self) -> &str {
        &self.0.signed_in.person
    }

    /// The session's identifier.
    pub fn id(&self) -> &str {
        &self.0.id
    }

    /// Their name to read in a list ([`SignedIn::name`]); empty when the sign-in gave none.
    pub fn name(&self) -> &str {
        &self.0.signed_in.name
    }

    /// When the session was issued, in Unix seconds.
    pub fn issued(&self) -> i64 {
        self.0.issued
    }

    /// Whether a program signed in ([`SignedIn::program`]).
    pub(crate) fn program(&self) -> bool {
        self.0.signed_in.program
    }

    /// The sign-in steps that opened the session.
    pub fn steps(&self) -> &[Factor] {
        &self.0.signed_in.steps
    }

    /// The marks recorded when the session opened.
    pub fn marks(&self) -> &Marks {
        &self.0.signed_in.marks
    }

    /// When this session will end if unused (Unix seconds).
    pub fn ends(&self) -> Option<i64> {
        self.0.ends
    }

    /// Builds a `resume` [`SignInContext`] for `person` with this session's steps, to ask the
    /// sign-in policy again.
    pub fn resume(&self, person: Person) -> SignInContext {
        SignInContext {
            purpose: purposes::RESUME.to_owned(),
            done: self.0.signed_in.steps.clone(),
            time_unix: Some((self.0.clock)()),
            person: Some(person),
            ..SignInContext::default()
        }
    }

    /// Whether a password was typed within `secs` seconds of now; `false` when none was typed
    /// or `password_at` is in the future.
    pub fn password_within(&self, secs: u64) -> bool {
        let Some(at) = self.0.signed_in.marks.password_at else {
            return false;
        };
        let now = (self.0.clock)();
        if at > now {
            return false;
        }
        u64::try_from(now - at).is_ok_and(|age| age <= secs)
    }

    /// Whether `seen` is due to be written via [`Sessions::touch`].
    ///
    /// Returns `true` for at most one caller in this process until the next interval (or one
    /// minute later if `touch` fails or is never called).
    ///
    /// A host that never calls [`Sessions::touch`] when `is_due()` returns `true` keeps the
    /// session alive in this process, but another process on the same table—or this process
    /// after a restart—ends it at `idle_s`.
    pub fn is_due(&self) -> bool {
        let now = (self.0.clock)();
        let interval = self.0.limits.touch_interval_s();
        let mut map = self.0.state.lock().unwrap_or_else(PoisonError::into_inner);
        let entry = map.entry(self.0.id.clone()).or_insert_with(|| SeenEntry {
            person: self.0.signed_in.person.clone(),
            last_used: now,
            last_touched: None,
            next_due: None,
        });
        let latest_seen = entry.last_touched.map_or(self.0.record_seen, |touched| {
            touched.max(self.0.record_seen)
        });
        if now.saturating_sub(latest_seen) < interval {
            return false;
        }
        if entry.next_due.is_some_and(|due| now < due) {
            return false;
        }
        entry.next_due = Some(now.saturating_add(MIN_TOUCH_INTERVAL_S));
        true
    }
}

/// Issues, checks and ends sessions over a [`Table<SessionRecord>`].
pub struct Sessions {
    table: Arc<dyn Table<SessionRecord>>,
    limits: SessionLimits,
    clock: Clock,
    state: Arc<Mutex<HashMap<String, SeenEntry>>>,
    issue_lock: Mutex<()>,
    last_sweep: AtomicI64,
}

impl fmt::Debug for Sessions {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("Sessions")
            .field("limits", &self.limits)
            .finish_non_exhaustive()
    }
}

impl Sessions {
    /// Opens a session store over `table` with `limits`.
    ///
    /// # Errors
    ///
    /// [`SessionError::Refused`] when both `lasts_s` and `idle_s` are `None` (a session must
    /// end some day), or when any limit is `Some(0)`.
    pub fn new(
        table: Arc<dyn Table<SessionRecord>>,
        limits: SessionLimits,
    ) -> Result<Self, SessionError> {
        if limits.lasts_s.is_none() && limits.idle_s.is_none() {
            return Err(SessionError::Refused(
                "either lasts_s or idle_s must be set".to_owned(),
            ));
        }
        check_nonzero_limits(&[
            ("lasts_s", limits.lasts_s == Some(0)),
            ("idle_s", limits.idle_s == Some(0)),
            ("per_person", limits.per_person == Some(0)),
        ])
        .map_err(SessionError::Refused)?;
        Ok(Self {
            table,
            limits,
            clock: Arc::new(unix_now),
            state: Arc::new(Mutex::new(HashMap::new())),
            issue_lock: Mutex::new(()),
            last_sweep: AtomicI64::new(i64::MIN),
        })
    }

    /// Uses `clock` (returning Unix seconds) instead of the system clock.
    #[must_use]
    pub fn clock(mut self, clock: impl Fn() -> i64 + Send + Sync + 'static) -> Self {
        self.clock = Arc::new(clock);
        self
    }

    /// Issues a new session for `who`: the token, given out this once, and what the session
    /// displaced.
    ///
    /// The new session is stored first; the person's older ones of its kind are then trimmed to
    /// `per_person`. A trim that fails is told in [`Issued::trim_error`] and does not fail the
    /// issue: the session is stored by then, so an error would leave one that stands and that
    /// nobody holds the token of, and one bad write would keep the person signed out.
    ///
    /// # Errors
    ///
    /// [`SessionError::Refused`] when [`SignedIn::person`] holds a NUL, and
    /// [`SessionError::Unavailable`] if the random source fails or the session cannot be stored.
    pub fn issue(&self, who: SignedIn) -> Result<Issued, SessionError> {
        check_person(&who.person)?;
        let _guard = self
            .issue_lock
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        let now = (self.clock)();
        if turn(&self.last_sweep, now, SWEEP_INTERVAL_S) {
            let _ = self.sweep_at(now);
        }
        let id = secret::identifier().map_err(SessionError::Unavailable)?;
        let secret = secret::generate("").map_err(SessionError::Unavailable)?;
        let secret_hash = secret::hash(&secret, Some(SECRET_DOMAIN));
        let token = format!("{id}.{secret}");
        let until = self.limits.lasts_s.map(|lasts| add_secs(now, lasts));
        let record = SessionRecord {
            id: id.clone(),
            secret_hash,
            signed_in: who,
            issued: now,
            seen: now,
            until,
            order: Some(order_stamp()),
        };

        // Store the new session before removing older ones so a write failure costs nobody a
        // live session.
        self.table.put_new(record.clone()).map_err(table_error)?;
        {
            let mut map = self.state.lock().unwrap_or_else(PoisonError::into_inner);
            map.insert(
                id.clone(),
                SeenEntry {
                    person: record.signed_in.person.clone(),
                    last_used: now,
                    last_touched: Some(now),
                    next_due: None,
                },
            );
        }

        let mut ended = Vec::new();
        let trim_error = self.trim(&record, now, &mut ended).err().map(table_error);

        Ok(Issued {
            token,
            session: record.into_session(now, self.limits.lasts_s),
            ended,
            trim_error,
        })
    }

    /// Carries over a session whose token was made elsewhere and of which `token_sha256`, the
    /// SHA-256 of the whole token, is what is held. [`Sessions::check`] and [`Sessions::end`]
    /// then take that token.
    ///
    /// **Only for tokens of at least 128 random bits.** The digest is neither salted nor slow,
    /// and the session's id, which is written in logs and lists, is derived from it: a token
    /// that can be guessed can be found from the id.
    ///
    /// The session ends at the earlier of `until` and `issued + lasts_s`. `seen` is when the
    /// token was last used, held between `issued` and now: the idle timeout runs from it, and
    /// `per_person` orders by it. No session of the person is evicted; the next
    /// [`Sessions::issue`] counts this one towards `per_person`.
    ///
    /// A digest whose session is held is answered with that session unchanged, whatever the
    /// other arguments say of it, so a carry-over that stopped half way can be run again. A
    /// session signed out or swept is not remembered: importing its digest again brings it
    /// back, so import once and then drop the old store.
    ///
    /// # Errors
    ///
    /// [`SessionError::Refused`] when [`SignedIn::person`] holds a NUL, `issued` is more than
    /// 60 s ahead of the clock, or no session is held and this one has already run out, by its
    /// end or by `idle_s` since `seen`; [`SessionError::Unavailable`] when the table cannot be
    /// read or written.
    pub fn import(
        &self,
        token_sha256: [u8; 32],
        who: SignedIn,
        issued: i64,
        seen: i64,
        until: Option<i64>,
    ) -> Result<Session, SessionError> {
        let (record, run_out) = self.imported(token_sha256, who, issued, seen, until)?;
        let mut held = None;
        self.table
            .update_one(&record.id, &mut |current| {
                held = current.cloned();
                Ok((current.is_none() && !run_out).then(|| record.clone()))
            })
            .map_err(table_error)?;
        // A held session is answered whatever this call says of its age.
        if held.is_none() && run_out {
            return Err(run_out_already());
        }
        let record = held.unwrap_or(record);
        let seen = record.seen;
        Ok(record.into_session(seen, self.limits.lasts_s))
    }

    /// The record [`Sessions::import`] would add, for a host that adds it itself, with records
    /// of other kinds in one transaction (`AccessTables::change`). Nothing is read or written:
    /// add it with `put_new`, whose [`SourceError::Taken`] is a session already held, to be left
    /// as it is.
    ///
    /// # Errors
    ///
    /// [`SessionError::Refused`] as [`Sessions::import`], and for a session that has already run
    /// out whether or not one is held.
    pub fn import_record(
        &self,
        token_sha256: [u8; 32],
        who: SignedIn,
        issued: i64,
        seen: i64,
        until: Option<i64>,
    ) -> Result<SessionRecord, SessionError> {
        let (record, run_out) = self.imported(token_sha256, who, issued, seen, until)?;
        if run_out {
            return Err(run_out_already());
        }
        Ok(record)
    }

    /// The record a carried-over token is kept as, and whether it has run out already.
    fn imported(
        &self,
        token_sha256: [u8; 32],
        who: SignedIn,
        issued: i64,
        seen: i64,
        until: Option<i64>,
    ) -> Result<(SessionRecord, bool), SessionError> {
        check_person(&who.person)?;
        let now = (self.clock)();
        if issued > now.saturating_add(CLOCK_SKEW_S) {
            return Err(SessionError::Refused(
                "a session is not issued in the future".to_owned(),
            ));
        }
        let longest = self.limits.lasts_s.map(|lasts| add_secs(issued, lasts));
        let until = [until, longest].into_iter().flatten().min();
        // A use is neither before the issue nor after now.
        let seen = seen.max(issued).min(now);
        let (id, secret_hash) = imported_keys(&HEXLOWER.encode(&token_sha256));
        let record = SessionRecord {
            id,
            secret_hash,
            signed_in: who,
            issued,
            seen,
            until,
            order: Some(order_stamp()),
        };
        let run_out = !record_alive_with(&record, now, None, self.limits);
        Ok((record, run_out))
    }

    /// Removes what has run out of the person `new` belongs to, and their sessions of its kind past
    /// `per_person`, the one unused longest first and, of those last used in one second, the
    /// first issued. Those removed for `per_person` are added to `ended`.
    fn trim(
        &self,
        new: &SessionRecord,
        now: i64,
        ended: &mut Vec<Session>,
    ) -> Result<(), SourceError> {
        let Some(limit) = self.limits.per_person else {
            return Ok(());
        };
        let max = usize::try_from(limit).unwrap_or(usize::MAX);
        let mut run_out = Vec::new();
        let mut same_kind: Vec<(i64, SessionRecord)> = Vec::new();
        let existing = self.table.of_account(&new.signed_in.person)?;
        {
            let map = self.state.lock().unwrap_or_else(PoisonError::into_inner);
            for held in existing.into_iter().filter(|held| held.id != new.id) {
                let mem_used = map.get(&held.id).map(|entry| entry.last_used);
                if !record_alive_with(&held, now, mem_used, self.limits) {
                    run_out.push(held.id);
                } else if held.signed_in.program == new.signed_in.program {
                    let used = mem_used.map_or(held.seen, |used| used.max(held.seen));
                    same_kind.push((used, held));
                }
            }
        }
        same_kind.sort_by(|(used, held), (other_used, other)| {
            (used, held.issued, held.order, &held.id).cmp(&(
                other_used,
                other.issued,
                other.order,
                &other.id,
            ))
        });
        let over = (same_kind.len() + 1).saturating_sub(max);
        for id in run_out {
            self.remove_record(&id)?;
        }
        for (used, held) in same_kind.into_iter().take(over) {
            // One that another process removed meanwhile was not ended here.
            if self.remove_record(&held.id)? {
                ended.push(held.into_session(used, self.limits.lasts_s));
            }
        }
        Ok(())
    }

    /// Removes the record of session `id` and what this process holds of it; whether the table
    /// held it.
    fn remove_record(&self, id: &str) -> Result<bool, SourceError> {
        let removed = self.table.remove(id)?;
        self.state
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .remove(id);
        Ok(removed)
    }

    /// Checks `token`, an issued `<id>.<secret>` or an imported one, reading at most two
    /// records and never writing.
    ///
    /// # Errors
    ///
    /// [`SessionError::Unavailable`] when the table or the session record cannot be read.
    pub fn check(&self, token: &str) -> Result<Checked, SessionError> {
        Ok(match self.opened_by(token)? {
            Some(record) => self.evaluate(record),
            None => Checked::Gone,
        })
    }

    /// The record `token` opens: the one its `<id>.<secret>` form names or, when it has not
    /// that form or no record has that id, the one imported under its digest.
    fn opened_by(&self, token: &str) -> Result<Option<SessionRecord>, SessionError> {
        if let Some((id, presented)) = parse_token(token)
            && let Some(record) = self.table.get(id).map_err(table_error)?
        {
            let presented = secret::hash(presented, Some(SECRET_DOMAIN));
            return Ok(secret::same(&record.secret_hash, &presented).then_some(record));
        }
        if token.is_empty() {
            return Ok(None);
        }
        let (id, expected) = imported_keys(&secret::hash_bytes(token.as_bytes()));
        let record = self.table.get(&id).map_err(table_error)?;
        Ok(record.filter(|record| secret::same(&record.secret_hash, &expected)))
    }

    /// Checks session `id` without a secret, for a host that already verified who asks.
    ///
    /// Never call this with an identifier a request merely claims.
    ///
    /// # Errors
    ///
    /// [`SessionError::Unavailable`] when the table or the session record cannot be read.
    pub fn standing(&self, id: &str) -> Result<Checked, SessionError> {
        if id.is_empty() || id.len() > 256 {
            return Ok(Checked::Gone);
        }
        let Some(record) = self.table.get(id).map_err(table_error)? else {
            return Ok(Checked::Gone);
        };
        Ok(self.evaluate(record))
    }

    fn evaluate(&self, record: SessionRecord) -> Checked {
        let now = (self.clock)();
        let mem_used = self
            .state
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .get(&record.id)
            .map(|entry| entry.last_used);
        if !record_alive_with(&record, now, mem_used, self.limits) {
            self.state
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .remove(&record.id);
            return Checked::Gone;
        }
        let ends = self.ends_at(record.until_under(self.limits.lasts_s), now);
        {
            let mut map = self.state.lock().unwrap_or_else(PoisonError::into_inner);
            let entry = map.entry(record.id.clone()).or_insert_with(|| SeenEntry {
                person: record.signed_in.person.clone(),
                last_used: record.seen.max(now),
                last_touched: None,
                next_due: None,
            });
            entry.last_used = entry.last_used.max(record.seen).max(now);
            if entry.last_touched.is_some_and(|t| record.seen > t) {
                entry.last_touched = Some(record.seen);
            }
        }
        Checked::Stands(StandingSession(Arc::new(StandingInner {
            id: record.id,
            signed_in: record.signed_in,
            issued: record.issued,
            record_seen: record.seen,
            ends,
            limits: self.limits,
            clock: self.clock.clone(),
            state: self.state.clone(),
        })))
    }

    fn ends_at(&self, until: Option<i64>, last_used: i64) -> Option<i64> {
        let idle_end = self.limits.idle_s.map(|idle| add_secs(last_used, idle));
        match (until, idle_end) {
            (Some(u), Some(i)) => Some(u.min(i)),
            (a, b) => a.or(b),
        }
    }

    /// Updates `seen` for session `id` belonging to `person`, meant to run off the request
    /// when [`StandingSession::is_due`] returns `true`.
    ///
    /// Moves a record that stands and never creates one, so it never revives an ended session.
    ///
    /// # Errors
    ///
    /// [`SessionError::Unavailable`] when the table cannot be written.
    pub fn touch(&self, id: &str, person: &str) -> Result<(), SessionError> {
        if id.is_empty() || id.len() > 256 {
            return Ok(());
        }
        let now = (self.clock)();
        let mem_used = self
            .state
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .get(id)
            .map(|entry| entry.last_used);
        let mut alive = false;
        self.table
            .update_one(id, &mut |current| {
                let Some(record) = current else {
                    return Ok(None);
                };
                if record.signed_in.person != person
                    || !record_alive_with(record, now, mem_used, self.limits)
                {
                    return Ok(None);
                }
                alive = true;
                if now <= record.seen {
                    return Ok(None);
                }
                let mut updated = record.clone();
                updated.seen = now;
                Ok(Some(updated))
            })
            .map_err(table_error)?;

        let mut map = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        if alive {
            let interval = self.limits.touch_interval_s();
            let entry = map.entry(id.to_owned()).or_insert_with(|| SeenEntry {
                person: person.to_owned(),
                last_used: now,
                last_touched: Some(now),
                next_due: Some(now.saturating_add(interval)),
            });
            entry.last_used = entry.last_used.max(now);
            entry.last_touched = Some(now);
            entry.next_due = Some(now.saturating_add(interval));
        } else {
            map.remove(id);
        }
        Ok(())
    }

    /// Removes records past their fixed end or idle time from the table in one write, forgets
    /// them in this process, and forgets what this process holds of sessions no longer in the
    /// table.
    ///
    /// # Errors
    ///
    /// [`SessionError::Unavailable`] when the table cannot be read or written; the in-process
    /// state is unchanged on failure.
    pub fn sweep(&self) -> Result<usize, SessionError> {
        self.sweep_at((self.clock)())
    }

    fn sweep_at(&self, now: i64) -> Result<usize, SessionError> {
        // Snapshot before calling the table so we never hold `self.state` across a table write,
        // and so entries added concurrently after this point are not dropped.
        let known_before: HashMap<String, i64> = {
            let map = self.state.lock().unwrap_or_else(PoisonError::into_inner);
            map.iter()
                .map(|(id, entry)| (id.clone(), entry.last_used))
                .collect()
        };
        let mut swept = Vec::new();
        let mut kept = HashSet::new();
        let removed = self
            .table
            .remove_where(&mut |record| {
                let mem_used = known_before.get(&record.id).copied();
                if record_alive_with(record, now, mem_used, self.limits) {
                    kept.insert(record.id.clone());
                    false
                } else {
                    swept.push(record.id.clone());
                    true
                }
            })
            .map_err(table_error)?;

        let mut map = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        for id in swept {
            map.remove(&id);
        }
        for id in known_before.keys() {
            if !kept.contains(id) {
                map.remove(id);
            }
        }
        Ok(removed)
    }

    /// Lists standing sessions for `person`; unreadable records are omitted.
    ///
    /// # Errors
    ///
    /// [`SessionError::Unavailable`] when the table cannot be read.
    pub fn list(&self, person: &str) -> Result<Vec<Session>, SessionError> {
        let now = (self.clock)();
        let records = self.table.of_account(person).map_err(table_error)?;
        let map = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        let mut standing = Vec::new();
        for record in records {
            let mem_used = map.get(&record.id).map(|entry| entry.last_used);
            if !record_alive_with(&record, now, mem_used, self.limits) {
                continue;
            }
            let seen = mem_used.map_or(record.seen, |used| used.max(record.seen));
            standing.push(record.into_session(seen, self.limits.lasts_s));
        }
        Ok(standing)
    }

    /// Of the session ids `ids`, those that no longer stand, in the order given, from one read
    /// of the whole table: for a host that holds streams open and closes those of sessions that
    /// ended. It counts as no use of any session.
    ///
    /// An id whose record cannot be read is answered with the rest, since nothing says it
    /// stands. That is not a sign-out: [`Sessions::check`] of its token stays
    /// [`SessionError::Unavailable`].
    ///
    /// # Errors
    ///
    /// [`SessionError::Unavailable`] when the table cannot be read.
    pub fn gone<'a, I: AsRef<str>>(&self, ids: &'a [I]) -> Result<Vec<&'a str>, SessionError> {
        if ids.is_empty() {
            return Ok(Vec::new());
        }
        let now = (self.clock)();
        let records = self.table.load().map_err(table_error)?.records;
        let asked: HashSet<&str> = ids.iter().map(AsRef::as_ref).collect();
        let map = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        let mut standing = HashMap::new();
        for record in &records {
            let Some(id) = asked.get(record.id.as_str()) else {
                continue;
            };
            let mem_used = map.get(&record.id).map(|entry| entry.last_used);
            let alive = record_alive_with(record, now, mem_used, self.limits);
            // Two records of one id open nothing, as `check` finds.
            standing
                .entry(*id)
                .and_modify(|stands| *stands = false)
                .or_insert(alive);
        }
        Ok(ids
            .iter()
            .map(AsRef::as_ref)
            .filter(|id| standing.get(id) != Some(&true))
            .collect())
    }

    /// Signs out the session identified by `token`, issued or imported, returning `true` when
    /// it existed and the secret matched.
    ///
    /// # Errors
    ///
    /// [`SessionError::Unavailable`] when the table cannot be read or written.
    pub fn end(&self, token: &str) -> Result<bool, SessionError> {
        let Some(record) = self.opened_by(token)? else {
            return Ok(false);
        };
        let removed = self.table.remove(&record.id).map_err(table_error)?;
        if removed {
            self.state
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .remove(&record.id);
        }
        Ok(removed)
    }

    /// Ends session `id` only if it belongs to `person`.
    ///
    /// # Errors
    ///
    /// [`SessionError::Unavailable`] when the table cannot be read or written.
    pub fn end_id(&self, person: &str, id: &str) -> Result<bool, SessionError> {
        if id.is_empty() || id.len() > 256 {
            return Ok(false);
        }
        let Some(record) = self.table.get(id).map_err(table_error)? else {
            return Ok(false);
        };
        if record.signed_in.person != person {
            return Ok(false);
        }
        let removed = self.table.remove(id).map_err(table_error)?;
        if removed {
            self.state
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .remove(id);
        }
        Ok(removed)
    }

    /// Ends every session of `person` matching `which`, returning how many went.
    ///
    /// [`Which::Every`] removes unreadable records of `person` as well when the table tracks
    /// accounts on rows.
    ///
    /// # Errors
    ///
    /// [`SessionError::Unavailable`] when the table cannot be read or written.
    pub fn end_all(&self, person: &str, which: Which<'_>) -> Result<usize, SessionError> {
        if matches!(which, Which::Every) {
            let removed = self.table.remove_account(person).map_err(table_error)?;
            let mut map = self.state.lock().unwrap_or_else(PoisonError::into_inner);
            map.retain(|_, entry| entry.person != person);
            return Ok(removed);
        }
        let records = self.table.of_account(person).map_err(table_error)?;
        let mut removed_ids = Vec::new();
        for record in records {
            if which.matches(&record) && self.table.remove(&record.id).map_err(table_error)? {
                removed_ids.push(record.id);
            }
        }
        let removed = removed_ids.len();
        if removed > 0 {
            let mut map = self.state.lock().unwrap_or_else(PoisonError::into_inner);
            for id in removed_ids {
                map.remove(&id);
            }
        }
        Ok(removed)
    }
}

/// Whether `record` stands at `now` under `limits`, last used in this process at `mem_used`.
fn record_alive_with(
    record: &SessionRecord,
    now: i64,
    mem_used: Option<i64>,
    limits: SessionLimits,
) -> bool {
    if record.issued > now.saturating_add(CLOCK_SKEW_S)
        || record.seen > now.saturating_add(CLOCK_SKEW_S)
    {
        return false;
    }
    if let Some(until) = record.until_under(limits.lasts_s)
        && now >= until
    {
        return false;
    }
    if let Some(idle_s) = limits.idle_s {
        let idle_s = i64::try_from(idle_s).unwrap_or(i64::MAX);
        let last_used = mem_used.map_or(record.seen, |used| used.max(record.seen));
        if now.saturating_sub(last_used) >= idle_s {
            return false;
        }
    }
    true
}

fn run_out_already() -> SessionError {
    SessionError::Refused("the session has already run out".to_owned())
}

fn check_person(person: &str) -> Result<(), SessionError> {
    if person.contains('\0') {
        return Err(SessionError::Refused(
            "a person holds no NUL character".to_owned(),
        ));
    }
    Ok(())
}

/// The id of the session imported under a token's digest (written as lowercase hex), and what
/// its record keeps in place of a secret's hash.
fn imported_keys(digest: &str) -> (String, String) {
    (
        secret::hash(digest, Some(IMPORTED_ID_DOMAIN)),
        secret::hash(digest, Some(IMPORTED_SECRET_DOMAIN)),
    )
}

fn parse_token(token: &str) -> Option<(&str, &str)> {
    if token.len() > 1024 {
        return None;
    }
    let (id, secret) = token.split_once('.')?;
    if id.is_empty() || secret.is_empty() {
        return None;
    }
    Some((id, secret))
}

#[cfg(test)]
mod tests {
    use coqui_builder::Partial;

    use super::*;
    use crate::table::MemoryTable;

    #[test]
    fn an_issued_record_is_not_opened_the_way_an_imported_one_is() {
        // An issued record sitting under the very id a token imports to, holding the hash of
        // that token or of its digest as issued ones do.
        let token = "0123456789abcdef0123456789abcdef";
        let digest = secret::hash_bytes(token.as_bytes());
        let (id, _) = imported_keys(&digest);
        for held in [token, digest.as_str()] {
            let table = Arc::new(MemoryTable::<SessionRecord>::new());
            table
                .put(SessionRecord {
                    id: id.clone(),
                    secret_hash: secret::hash(held, Some(SECRET_DOMAIN)),
                    signed_in: SignedIn::new("ana", Vec::new()),
                    issued: 100,
                    seen: 100,
                    until: Some(200),
                    order: None,
                })
                .unwrap();
            let sessions = Sessions::new(table, SessionLimits::DEFAULT)
                .unwrap()
                .clock(|| 150);
            assert!(matches!(sessions.check(token).unwrap(), Checked::Gone));
            assert!(!sessions.end(token).unwrap());
        }
    }

    #[test]
    fn session_limits_describe_defaults_and_none() {
        let defaults = Partial::<SessionLimits>::new().build().unwrap();
        assert_eq!(defaults, SessionLimits::DEFAULT);
        assert_eq!(defaults.lasts_s, Some(43_200));
        assert_eq!(defaults.idle_s, None);
        assert_eq!(defaults.per_person, Some(20));

        let mut custom = Partial::<SessionLimits>::new();
        custom.set("lasts_s", "none").unwrap();
        custom.set("idle_s", "600").unwrap();
        custom.set("per_person", "none").unwrap();
        let built = custom.build().unwrap();
        assert_eq!(built.lasts_s, None);
        assert_eq!(built.idle_s, Some(600));
        assert_eq!(built.per_person, None);
    }
}
