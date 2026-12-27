//! A sign-in waiting between its steps: stored by token digest in a [`Table`], tried a
//! bounded number of times, and handed over as a [`SignedIn`] for [`crate::session::Sessions::issue`].

use std::borrow::Cow;
use std::fmt;
use std::sync::atomic::AtomicI64;
use std::sync::{Arc, Mutex, PoisonError};

use coqui_access::guatiao::{FromValue, Schema, ToValue, Value};
use coqui_access::{Factor, Offer, Person, SignInContext, SignInDecision, methods};
use coqui_builder::Describe;

use crate::secret;
pub use crate::session::{Marks, SignedIn};
use crate::standing::{
    CLOCK_SKEW_S, Clock, SWEEP_INTERVAL_S, add_secs, check_nonzero_limits, order_stamp,
    table_error_message, turn,
};
use crate::table::{Keyed, SourceError, Table, unix_now};

/// How long a waiting sign-in lasts from its first step by default, in seconds: 5 minutes.
pub const DEFAULT_LASTS_S: u64 = 300;

/// How many tries at steps after the first are allowed by default, right or wrong.
pub const DEFAULT_TRIES: u32 = 5;

/// How many waiting sign-ins one person may hold at once by default.
pub const DEFAULT_PER_PERSON: u32 = 8;

/// Domain separation for waiting sign-in token digests.
const SECRET_DOMAIN: &str = "flow";

/// Maximum length of a `what` label, in bytes.
const MAX_WHAT_BYTES: usize = 256;

/// Maximum length of a token passed to `find` or `end`, in bytes.
const MAX_TOKEN_BYTES: usize = 1024;

/// Bounds on a [`Flow`] store. As configuration each key is optional and takes the default
/// named, or `none` for no bound on `per_person`; `0` is refused.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Describe)]
#[non_exhaustive]
pub struct FlowLimits {
    /// How long a waiting sign-in lasts from the first step, in seconds: 300. Never moved on
    /// by a later step.
    #[map(default = DEFAULT_LASTS_S)]
    pub lasts_s: u64,
    /// How many tries at steps after the first, right or wrong: 5.
    #[map(default = DEFAULT_TRIES)]
    pub tries: u32,
    /// How many waiting sign-ins one person may hold at once: 8. The oldest goes when a new
    /// one would pass it; `none` for no bound.
    #[map(default = Some(DEFAULT_PER_PERSON), none = "none")]
    pub per_person: Option<u32>,
}

impl FlowLimits {
    /// The defaults: 300 seconds, 5 tries, 8 waiting sign-ins per person.
    pub const DEFAULT: Self = Self {
        lasts_s: DEFAULT_LASTS_S,
        tries: DEFAULT_TRIES,
        per_person: Some(DEFAULT_PER_PERSON),
    };

    /// These limits with `lasts_s`.
    #[must_use]
    pub const fn lasts_s(mut self, lasts_s: u64) -> Self {
        self.lasts_s = lasts_s;
        self
    }

    /// These limits with `tries`.
    #[must_use]
    pub const fn tries(mut self, tries: u32) -> Self {
        self.tries = tries;
        self
    }

    /// These limits with `per_person`.
    #[must_use]
    pub const fn per_person(mut self, per_person: Option<u32>) -> Self {
        self.per_person = per_person;
        self
    }
}

impl Default for FlowLimits {
    fn default() -> Self {
        Self::DEFAULT
    }
}

/// What a [`Table<WaitingRecord>`] stores for one waiting sign-in: never the token itself, only
/// its domain-separated digest as the key.
#[derive(Clone, PartialEq, Eq, ToValue, FromValue, Schema)]
#[map(crate = ::coqui_access::guatiao)]
pub struct WaitingRecord {
    digest: String,
    what: String,
    signed_in: SignedIn,
    #[map(default)]
    note: Value,
    tries_used: u32,
    begun: i64,
    ends: i64,
    #[map(default, skip_serializing_if = core::ops::Not::not)]
    closed: bool,
    /// Orders waiting sign-ins begun in one second: the later begun has the greater. Absent in
    /// a record written before it was, which comes before any that has it.
    order: Option<i64>,
}

impl fmt::Debug for WaitingRecord {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("WaitingRecord")
            .field("what", &self.what)
            .field("person", &self.signed_in.person)
            .field("tries_used", &self.tries_used)
            .field("begun", &self.begun)
            .field("ends", &self.ends)
            .finish_non_exhaustive()
    }
}

impl Keyed for WaitingRecord {
    fn key(&self) -> Cow<'_, str> {
        Cow::Borrowed(&self.digest)
    }

    fn account(&self) -> Option<Cow<'_, str>> {
        Some(Cow::Borrowed(&self.signed_in.person))
    }
}

/// Why a flow operation failed. Never holds a token, digest or note.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FlowError {
    /// The store could not be reached or read; ask the caller to try again, never treating it
    /// as gone.
    Unavailable(String),
    /// The configuration or request was refused.
    Refused(String),
}

impl fmt::Display for FlowError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Unavailable(reason) | Self::Refused(reason) => formatter.write_str(reason),
        }
    }
}

impl core::error::Error for FlowError {}

impl From<OtherPerson> for FlowError {
    fn from(error: OtherPerson) -> Self {
        Self::Refused(error.to_string())
    }
}

/// A step passed for a different person or naming nobody, refused by [`Trying::pass`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OtherPerson {
    _priv: (),
}

impl fmt::Display for OtherPerson {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("the step names another person or nobody")
    }
}

impl core::error::Error for OtherPerson {}

fn table_error(error: SourceError) -> FlowError {
    FlowError::Unavailable(table_error_message(
        error,
        "the waiting sign-in record cannot be read",
    ))
}

/// What [`Flow::find`] answers.
#[derive(Debug, Clone)]
#[must_use]
pub enum Found {
    /// A waiting sign-in was found for this `what`.
    Waits(Waiting),
    /// Unknown, wrong `what`, invalid token or expired.
    Gone,
}

/// What [`Flow::begin_try`] answers.
#[derive(Debug)]
#[must_use]
pub enum Tried {
    /// One try was counted and held for the provider check.
    Held(Trying),
    /// Gone, expired, or its tries are used up. A record whose tries are used up stays until its
    /// end, so that a last try still being judged can complete it.
    Ended,
}

/// A waiting sign-in read from the store.
#[derive(Clone)]
pub struct Waiting(Arc<WaitingInner>);

struct WaitingInner {
    digest: String,
    token: String,
    what: String,
    signed_in: SignedIn,
    note: Value,
    tries_left: u32,
    ends: i64,
}

impl fmt::Debug for Waiting {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("Waiting")
            .field("what", &self.0.what)
            .field("steps", &self.0.signed_in.steps)
            .field("tries_left", &self.0.tries_left)
            .field("ends", &self.0.ends)
            .finish_non_exhaustive()
    }
}

impl Waiting {
    /// Who is signing in and what has passed so far.
    pub fn who(&self) -> &SignedIn {
        &self.0.signed_in
    }

    /// How many tries remain under the [`Flow`] that read this record.
    pub fn tries_left(&self) -> u32 {
        self.0.tries_left
    }

    /// When this waiting sign-in ends, in Unix seconds.
    pub fn ends(&self) -> i64 {
        self.0.ends
    }

    /// The host's note on this waiting sign-in.
    pub fn note(&self) -> &Value {
        &self.0.note
    }

    /// `base` with this sign-in's passed steps as `done` and `person` set.
    pub fn context(&self, person: Person, base: SignInContext) -> SignInContext {
        SignInContext {
            done: self.0.signed_in.steps.clone(),
            person: Some(person),
            ..base
        }
    }
}

/// One counted try held while the host asks a provider. Dropping it leaves the try counted;
/// call [`Trying::pass`] on success or [`Flow::not_judged`] when the provider could not answer.
pub struct Trying(Box<TryingInner>);

struct TryingInner {
    digest: String,
    token: String,
    what: String,
    signed_in: SignedIn,
    note: Value,
    tries_left: u32,
    ends: i64,
}

impl fmt::Debug for Trying {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("Trying")
            .field("what", &self.0.what)
            .field("steps", &self.0.signed_in.steps)
            .field("tries_left", &self.0.tries_left)
            .field("ends", &self.0.ends)
            .finish_non_exhaustive()
    }
}

impl Trying {
    /// Who is signing in and what had passed before this try.
    pub fn who(&self) -> &SignedIn {
        &self.0.signed_in
    }

    /// How many tries remain after this one under the [`Flow`] that counted it.
    pub fn tries_left(&self) -> u32 {
        self.0.tries_left
    }

    /// When this waiting sign-in ends, in Unix seconds.
    pub fn ends(&self) -> i64 {
        self.0.ends
    }

    /// The host's note on this waiting sign-in.
    pub fn note(&self) -> &Value {
        &self.0.note
    }

    /// Records a step that passed, checking that `step` names the same person as the earlier
    /// steps.
    ///
    /// # Errors
    ///
    /// [`OtherPerson`] when `step.person` is absent, empty or differs from the earlier steps.
    pub fn pass(self, step: Factor, marks: Marks) -> Result<Stepped, OtherPerson> {
        let inner = *self.0;
        let Some(person) = step.person.as_deref().filter(|id| !id.is_empty()) else {
            return Err(OtherPerson { _priv: () });
        };
        if inner.signed_in.steps.is_empty()
            || inner
                .signed_in
                .steps
                .iter()
                .any(|prior| prior.person.as_deref() != Some(person))
        {
            return Err(OtherPerson { _priv: () });
        }
        let mut preview = inner.signed_in;
        preview.marks = merge_marks(&preview.steps, preview.marks, &step, marks.clone());
        merge_step(&mut preview.steps, step.clone());
        let seen_steps = preview.steps.clone();
        Ok(Stepped(Box::new(SteppedInner {
            what: inner.what,
            who: preview,
            set_note: None,
            lasts_s: None,
            kind: SteppedKind::Later(Box::new(LaterStep {
                digest: inner.digest,
                token: inner.token,
                new_step: Some((step, marks)),
                seen_steps,
            })),
        })))
    }
}

/// A step that has passed and is ready to be settled ([`Flow::settle`]) or stored
/// ([`Flow::keep`]).
pub struct Stepped(Box<SteppedInner>);

struct SteppedInner {
    what: String,
    who: SignedIn,
    set_note: Option<Value>,
    lasts_s: Option<u64>,
    kind: SteppedKind,
}

enum SteppedKind {
    First,
    Later(Box<LaterStep>),
}

struct LaterStep {
    digest: String,
    token: String,
    new_step: Option<(Factor, Marks)>,
    seen_steps: Vec<Factor>,
}

impl fmt::Debug for Stepped {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("Stepped")
            .field("what", &self.0.what)
            .field("steps", &self.0.who.steps)
            .finish_non_exhaustive()
    }
}

impl Stepped {
    /// Who is signing in and the steps passed including this one.
    pub fn who(&self) -> &SignedIn {
        &self.0.who
    }

    /// Sets the host's note to store (or return on completion). Never store a secret here.
    #[must_use]
    pub fn note(mut self, note: Value) -> Self {
        self.0.set_note = Some(note);
        self
    }

    /// Overrides how long a sign-in begun by [`Flow::first`] lasts, in seconds. Ignored on
    /// later steps, whose end time is fixed from the first step.
    #[must_use]
    pub fn lasts_s(mut self, secs: u64) -> Self {
        self.0.lasts_s = Some(secs);
        self
    }

    /// `base` with this sign-in's passed steps as `done` and `person` set.
    pub fn context(&self, person: Person, base: SignInContext) -> SignInContext {
        SignInContext {
            done: self.0.who.steps.clone(),
            person: Some(person),
            ..base
        }
    }
}

/// What [`Flow::settle`] answers.
#[allow(clippy::large_enum_variant)]
#[must_use]
pub enum Next {
    /// Enough steps have passed; pass `who` to [`crate::session::Sessions::issue`]. Only one
    /// caller ever receives this for a waiting sign-in.
    Complete {
        /// Who signed in and every step and mark recorded.
        who: SignedIn,
        /// The note stored on the record at the moment it was removed.
        note: Value,
    },
    /// More steps are needed; show `offers` to the caller with `token`.
    More {
        /// The waiting sign-in token (new after the first step, unchanged after a later one).
        token: String,
        /// The decision's offered methods.
        offers: Vec<Offer>,
        /// When this waiting sign-in ends, in Unix seconds.
        ends: i64,
    },
    /// Another step arrived in the meantime; decide again on all steps and call [`Flow::settle`].
    Again(Stepped),
    /// The policy offered nothing and was not complete; the waiting sign-in has ended.
    Refused,
    /// The waiting sign-in had already ended or expired.
    Ended,
}

impl fmt::Debug for Next {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Complete { who, note: _ } => formatter
                .debug_struct("Complete")
                .field("who", who)
                .field("note", &"…")
                .finish(),
            Self::More {
                token: _,
                offers,
                ends,
            } => formatter
                .debug_struct("More")
                .field("token", &"…")
                .field("offers", offers)
                .field("ends", ends)
                .finish(),
            Self::Again(step) => formatter.debug_tuple("Again").field(step).finish(),
            Self::Refused => formatter.write_str("Refused"),
            Self::Ended => formatter.write_str("Ended"),
        }
    }
}

/// Holds waiting sign-ins between their steps over a [`Table<WaitingRecord>`].
pub struct Flow {
    table: Arc<dyn Table<WaitingRecord>>,
    limits: FlowLimits,
    clock: Clock,
    store_lock: Mutex<()>,
    last_sweep: AtomicI64,
}

impl fmt::Debug for Flow {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("Flow")
            .field("limits", &self.limits)
            .finish_non_exhaustive()
    }
}

impl Flow {
    /// Opens a flow store over `table` with `limits`.
    ///
    /// # Errors
    ///
    /// [`FlowError::Refused`] when `lasts_s`, `tries` or `per_person` is `0`.
    pub fn new(
        table: Arc<dyn Table<WaitingRecord>>,
        limits: FlowLimits,
    ) -> Result<Self, FlowError> {
        check_nonzero_limits(&[
            ("lasts_s", limits.lasts_s == 0),
            ("tries", limits.tries == 0),
            ("per_person", limits.per_person == Some(0)),
        ])
        .map_err(FlowError::Refused)?;
        Ok(Self {
            table,
            limits,
            clock: Arc::new(unix_now),
            store_lock: Mutex::new(()),
            last_sweep: AtomicI64::new(i64::MIN),
        })
    }

    /// Uses `clock` (returning Unix seconds) instead of the system clock.
    #[must_use]
    pub fn clock(mut self, clock: impl Fn() -> i64 + Send + Sync + 'static) -> Self {
        self.clock = Arc::new(clock);
        self
    }

    /// Begins a sign-in whose first step (or initial steps) passed. Nothing is written until
    /// [`Flow::settle`] or [`Flow::keep`].
    ///
    /// # Errors
    ///
    /// [`FlowError::Refused`] when `what` is empty, over 256 bytes or contains NUL, when
    /// `who.person` contains NUL, or when `who.steps` is empty, names nobody or names more than
    /// one person.
    pub fn first(&self, what: &str, who: SignedIn) -> Result<Stepped, FlowError> {
        check_what(what)?;
        if who.person.contains('\0') {
            return Err(FlowError::Refused(
                "a person holds no NUL character".to_owned(),
            ));
        }
        let Some(first_step) = who.steps.first() else {
            return Err(FlowError::Refused(
                "at least one passed step is required".to_owned(),
            ));
        };
        let Some(person) = first_step.person.as_deref().filter(|id| !id.is_empty()) else {
            return Err(FlowError::Refused(
                "every step must name a person".to_owned(),
            ));
        };
        if who
            .steps
            .iter()
            .any(|step| step.person.as_deref() != Some(person))
        {
            return Err(FlowError::Refused(
                "every step must name the same person".to_owned(),
            ));
        }
        Ok(Stepped(Box::new(SteppedInner {
            what: what.to_owned(),
            who,
            set_note: None,
            lasts_s: None,
            kind: SteppedKind::First,
        })))
    }

    /// Looks up `token` for `what`, reading one record and never writing.
    ///
    /// # Errors
    ///
    /// [`FlowError::Unavailable`] when the table or the record cannot be read.
    pub fn find(&self, what: &str, token: &str) -> Result<Found, FlowError> {
        if !valid_what(what) || !valid_token(token) {
            return Ok(Found::Gone);
        }
        let digest = secret::hash(token, Some(SECRET_DOMAIN));
        let Some(record) = self.table.get(&digest).map_err(table_error)? else {
            return Ok(Found::Gone);
        };
        let now = (self.clock)();
        if record.what != what || !record_alive(&record, now) {
            return Ok(Found::Gone);
        }
        Ok(Found::Waits(Waiting(Arc::new(WaitingInner {
            digest,
            token: token.to_owned(),
            what: record.what,
            signed_in: record.signed_in,
            note: record.note,
            tries_left: self.limits.tries.saturating_sub(record.tries_used),
            ends: record.ends,
        }))))
    }

    /// Counts one try on `waiting` in a single atomic record update before any authenticator is
    /// asked.
    ///
    /// # Errors
    ///
    /// [`FlowError::Unavailable`] when the table cannot be read or written.
    pub fn begin_try(&self, waiting: Waiting) -> Result<Tried, FlowError> {
        let now = (self.clock)();
        let mut outcome: Option<Tried> = None;
        self.table
            .update_one(&waiting.0.digest, &mut |current| {
                outcome = None;
                let Some(record) = current else {
                    outcome = Some(Tried::Ended);
                    return Ok(None);
                };
                if record.what != waiting.0.what
                    || !record_alive(record, now)
                    || record.tries_used >= self.limits.tries
                {
                    outcome = Some(Tried::Ended);
                    return Ok(None);
                }
                let mut updated = record.clone();
                updated.tries_used += 1;
                outcome = Some(Tried::Held(Trying(Box::new(TryingInner {
                    digest: waiting.0.digest.clone(),
                    token: waiting.0.token.clone(),
                    what: updated.what.clone(),
                    signed_in: updated.signed_in.clone(),
                    note: updated.note.clone(),
                    tries_left: self.limits.tries.saturating_sub(updated.tries_used),
                    ends: updated.ends,
                }))));
                Ok(Some(updated))
            })
            .map_err(table_error)?;
        Ok(outcome.unwrap_or(Tried::Ended))
    }

    /// Gives back the try held by `trying` when the provider could not answer.
    ///
    /// # Errors
    ///
    /// [`FlowError::Unavailable`] when the table cannot be read or written.
    pub fn not_judged(&self, trying: Trying) -> Result<(), FlowError> {
        let now = (self.clock)();
        self.table
            .update_one(&trying.0.digest, &mut |current| {
                let Some(record) = current else {
                    return Ok(None);
                };
                if record.what != trying.0.what
                    || !record_alive(record, now)
                    || record.tries_used == 0
                {
                    return Ok(None);
                }
                let mut updated = record.clone();
                updated.tries_used -= 1;
                Ok(Some(updated))
            })
            .map_err(table_error)
    }

    /// Applies `decision` to `step`, updating or completing the waiting sign-in.
    ///
    /// # Errors
    ///
    /// [`FlowError::Refused`] when `lasts_s` was set to `0`, and [`FlowError::Unavailable`] when
    /// the random source or the table fails.
    pub fn settle(&self, step: Stepped, decision: &SignInDecision) -> Result<Next, FlowError> {
        let now = (self.clock)();
        if turn(&self.last_sweep, now, SWEEP_INTERVAL_S) {
            let _ = self.sweep_at(now);
        }
        let SteppedInner {
            what,
            who,
            set_note,
            lasts_s,
            kind,
        } = *step.0;
        match kind {
            SteppedKind::First => {
                if lasts_s == Some(0) {
                    return Err(FlowError::Refused("lasts_s must be at least 1".to_owned()));
                }
                let note = set_note.unwrap_or_else(Value::null);
                if decision.complete {
                    return Ok(Next::Complete { who, note });
                }
                if decision.methods.is_empty() {
                    return Ok(Next::Refused);
                }
                let lasts = lasts_s.unwrap_or(self.limits.lasts_s);
                let ends = add_secs(now, lasts);
                let token = self.store_new(what, who, note, 0, now, ends, None)?;
                Ok(Next::More {
                    token,
                    offers: decision.methods.clone(),
                    ends,
                })
            }
            SteppedKind::Later(later) => self.settle_later(
                what,
                later.digest,
                later.token,
                later.new_step,
                later.seen_steps,
                set_note,
                decision,
                now,
            ),
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn settle_later(
        &self,
        what: String,
        digest: String,
        token: String,
        new_step: Option<(Factor, Marks)>,
        seen_steps: Vec<Factor>,
        set_note: Option<Value>,
        decision: &SignInDecision,
        now: i64,
    ) -> Result<Next, FlowError> {
        // When removing on `Complete` or `Refused`, we mark `closed = true` inside `update_one`
        // before calling `Table::remove` so no concurrent `settle`, `keep` or `hand_over` can
        // add a step between reading the record and removing it.
        let mut outcome: Option<Next> = None;
        let mut close_and_remove = false;
        self.table
            .update_one(&digest, &mut |current| {
                outcome = None;
                close_and_remove = false;
                let Some(record) = current else {
                    outcome = Some(Next::Ended);
                    return Ok(None);
                };
                if record.what != what || !record_alive(record, now) {
                    outcome = Some(Next::Ended);
                    return Ok(None);
                }
                let mut updated = record.clone();
                if let Some((factor, marks)) = new_step.clone() {
                    updated.signed_in.marks = merge_marks(
                        &updated.signed_in.steps,
                        updated.signed_in.marks,
                        &factor,
                        marks,
                    );
                    merge_step(&mut updated.signed_in.steps, factor);
                }
                if let Some(note) = set_note.clone() {
                    updated.note = note;
                }

                if decision.complete {
                    updated.closed = true;
                    outcome = Some(Next::Complete {
                        who: updated.signed_in.clone(),
                        note: updated.note.clone(),
                    });
                    close_and_remove = true;
                    return Ok(Some(updated));
                }

                if updated
                    .signed_in
                    .steps
                    .iter()
                    .any(|step| !seen_steps.contains(step))
                {
                    let merged_who = updated.signed_in.clone();
                    let merged_what = updated.what.clone();
                    let merged_seen = merged_who.steps.clone();
                    outcome = Some(Next::Again(Stepped(Box::new(SteppedInner {
                        what: merged_what,
                        who: merged_who,
                        set_note: None,
                        lasts_s: None,
                        kind: SteppedKind::Later(Box::new(LaterStep {
                            digest: digest.clone(),
                            token: token.clone(),
                            new_step: None,
                            seen_steps: merged_seen,
                        })),
                    }))));
                    return Ok(Some(updated));
                }

                if decision.methods.is_empty() {
                    updated.closed = true;
                    outcome = Some(Next::Refused);
                    close_and_remove = true;
                    return Ok(Some(updated));
                }

                outcome = Some(Next::More {
                    token: token.clone(),
                    offers: decision.methods.clone(),
                    ends: updated.ends,
                });
                Ok(Some(updated))
            })
            .map_err(table_error)?;

        if close_and_remove && !self.table.remove(&digest).map_err(table_error)? {
            return Ok(Next::Ended);
        }

        Ok(outcome.unwrap_or(Next::Ended))
    }

    /// Stores `step` in the waiting record without deciding, returning the token.
    ///
    /// # Errors
    ///
    /// [`FlowError::Refused`] when `lasts_s` was set to `0` or when a later step's record had
    /// already ended, and [`FlowError::Unavailable`] when the random source or table fails.
    pub fn keep(&self, step: Stepped) -> Result<String, FlowError> {
        let now = (self.clock)();
        if turn(&self.last_sweep, now, SWEEP_INTERVAL_S) {
            let _ = self.sweep_at(now);
        }
        let SteppedInner {
            what,
            who,
            set_note,
            lasts_s,
            kind,
        } = *step.0;
        match kind {
            SteppedKind::First => {
                if lasts_s == Some(0) {
                    return Err(FlowError::Refused("lasts_s must be at least 1".to_owned()));
                }
                let lasts = lasts_s.unwrap_or(self.limits.lasts_s);
                let ends = add_secs(now, lasts);
                self.store_new(
                    what,
                    who,
                    set_note.unwrap_or_else(Value::null),
                    0,
                    now,
                    ends,
                    None,
                )
            }
            SteppedKind::Later(later) => {
                let LaterStep {
                    digest,
                    token,
                    new_step,
                    ..
                } = *later;
                let mut alive = false;
                self.table
                    .update_one(&digest, &mut |current| {
                        alive = false;
                        let Some(record) = current else {
                            return Ok(None);
                        };
                        if record.what != what || !record_alive(record, now) {
                            return Ok(None);
                        }
                        alive = true;
                        let mut updated = record.clone();
                        if let Some((factor, marks)) = new_step.clone() {
                            updated.signed_in.marks = merge_marks(
                                &updated.signed_in.steps,
                                updated.signed_in.marks,
                                &factor,
                                marks,
                            );
                            merge_step(&mut updated.signed_in.steps, factor);
                        }
                        if let Some(note) = set_note.clone() {
                            updated.note = note;
                        }
                        Ok(Some(updated))
                    })
                    .map_err(table_error)?;
                if !alive {
                    return Err(FlowError::Refused(
                        "the waiting sign-in has ended".to_owned(),
                    ));
                }
                Ok(token)
            }
        }
    }

    /// Ends `waiting` for one caller only and gives a new token for `what` carrying its steps,
    /// marks, note and `tries_used` so far, lasting `lasts_s` (or the default) from now.
    ///
    /// Returns `Ok(None)` when `waiting` is already gone.
    ///
    /// # Errors
    ///
    /// [`FlowError::Refused`] when `what` is invalid or `lasts_s` is `Some(0)`, and
    /// [`FlowError::Unavailable`] when the random source or table fails.
    pub fn hand_over(
        &self,
        waiting: Waiting,
        what: &str,
        lasts_s: Option<u64>,
    ) -> Result<Option<String>, FlowError> {
        check_what(what)?;
        if lasts_s == Some(0) {
            return Err(FlowError::Refused("lasts_s must be at least 1".to_owned()));
        }
        let now = (self.clock)();
        let mut taken: Option<WaitingRecord> = None;
        self.table
            .update_one(&waiting.0.digest, &mut |current| {
                taken = None;
                let Some(record) = current else {
                    return Ok(None);
                };
                if record.what != waiting.0.what || !record_alive(record, now) {
                    return Ok(None);
                }
                let mut closing = record.clone();
                closing.closed = true;
                taken = Some(record.clone());
                Ok(Some(closing))
            })
            .map_err(table_error)?;
        let Some(record) = taken else {
            return Ok(None);
        };
        if !self.table.remove(&waiting.0.digest).map_err(table_error)? {
            return Ok(None);
        }
        let ends = add_secs(now, lasts_s.unwrap_or(self.limits.lasts_s));
        let token = self.store_new(
            what.to_owned(),
            record.signed_in,
            record.note,
            record.tries_used,
            now,
            ends,
            None,
        )?;
        Ok(Some(token))
    }

    /// Creates a new token for `what` carrying `waiting`'s current steps, marks, note and
    /// `tries_used` so far, leaving the original waiting sign-in intact and never pushing it out
    /// on `per_person`.
    ///
    /// Returns `Ok(None)` when `waiting` is already gone.
    ///
    /// # Errors
    ///
    /// [`FlowError::Refused`] when `what` is invalid or `lasts_s` is `Some(0)`, and
    /// [`FlowError::Unavailable`] when the random source or table fails.
    pub fn copy(
        &self,
        waiting: &Waiting,
        what: &str,
        lasts_s: Option<u64>,
    ) -> Result<Option<String>, FlowError> {
        check_what(what)?;
        if lasts_s == Some(0) {
            return Err(FlowError::Refused("lasts_s must be at least 1".to_owned()));
        }
        let Some(record) = self.table.get(&waiting.0.digest).map_err(table_error)? else {
            return Ok(None);
        };
        let now = (self.clock)();
        if record.what != waiting.0.what || !record_alive(&record, now) {
            return Ok(None);
        }
        let ends = add_secs(now, lasts_s.unwrap_or(self.limits.lasts_s));
        let token = self.store_new(
            what.to_owned(),
            record.signed_in,
            record.note,
            record.tries_used,
            now,
            ends,
            Some(&waiting.0.digest),
        )?;
        Ok(Some(token))
    }

    /// Ends the waiting sign-in identified by `token`, returning `true` when it was present.
    ///
    /// # Errors
    ///
    /// [`FlowError::Unavailable`] when the table cannot be written.
    pub fn end(&self, token: &str) -> Result<bool, FlowError> {
        if !valid_token(token) {
            return Ok(false);
        }
        let digest = secret::hash(token, Some(SECRET_DOMAIN));
        self.table.remove(&digest).map_err(table_error)
    }

    /// Ends every waiting sign-in of `person`, unreadable records included on tables that track
    /// accounts on rows, returning how many went.
    ///
    /// # Errors
    ///
    /// [`FlowError::Unavailable`] when the table cannot be written.
    pub fn end_all(&self, person: &str) -> Result<usize, FlowError> {
        if person.contains('\0') {
            return Ok(0);
        }
        self.table.remove_account(person).map_err(table_error)
    }

    /// Removes expired waiting sign-in records in one `Table::remove_where` write.
    ///
    /// # Errors
    ///
    /// [`FlowError::Unavailable`] when the table cannot be read or written.
    pub fn sweep(&self) -> Result<usize, FlowError> {
        self.sweep_at((self.clock)())
    }

    fn sweep_at(&self, now: i64) -> Result<usize, FlowError> {
        self.table
            .remove_where(&mut |record| record_over(record, now))
            .map_err(table_error)
    }

    #[allow(clippy::too_many_arguments)]
    fn store_new(
        &self,
        what: String,
        signed_in: SignedIn,
        note: Value,
        tries_used: u32,
        begun: i64,
        ends: i64,
        exclude_keep: Option<&str>,
    ) -> Result<String, FlowError> {
        let _guard = self
            .store_lock
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        let token = secret::generate("").map_err(FlowError::Unavailable)?;
        let digest = secret::hash(&token, Some(SECRET_DOMAIN));
        let record = WaitingRecord {
            digest,
            what,
            signed_in,
            note,
            tries_used,
            begun,
            ends,
            closed: false,
            order: Some(order_stamp()),
        };
        // Store the new waiting sign-in before trimming older ones so a write failure drops
        // nobody's sign-in.
        self.table.put_new(record.clone()).map_err(table_error)?;
        let _ = self.trim(&record, exclude_keep, begun);
        Ok(token)
    }

    fn trim(
        &self,
        new: &WaitingRecord,
        exclude_keep: Option<&str>,
        now: i64,
    ) -> Result<(), SourceError> {
        let Some(limit) = self.limits.per_person else {
            return Ok(());
        };
        let max = usize::try_from(limit).unwrap_or(usize::MAX);
        let existing = self.table.of_account(&new.signed_in.person)?;
        let mut gone = Vec::new();
        let mut live_count = 0usize;
        let mut evictable: Vec<(i64, Option<i64>, String)> = Vec::new();
        for held in existing
            .into_iter()
            .filter(|held| held.digest != new.digest)
        {
            if record_over(&held, now) {
                gone.push(held.digest);
            } else if !held.closed {
                live_count += 1;
                if Some(held.digest.as_str()) != exclude_keep {
                    evictable.push((held.begun, held.order, held.digest));
                }
            }
        }
        evictable.sort();
        let over = (live_count + 1).saturating_sub(max);
        gone.extend(
            evictable
                .into_iter()
                .take(over)
                .map(|(_, _, digest)| digest),
        );
        for digest in gone {
            self.table.remove(&digest)?;
        }
        Ok(())
    }
}

fn valid_what(what: &str) -> bool {
    !what.is_empty() && what.len() <= MAX_WHAT_BYTES && !what.contains('\0')
}

fn check_what(what: &str) -> Result<(), FlowError> {
    if !valid_what(what) {
        return Err(FlowError::Refused(
            "what must be 1 to 256 bytes with no NUL character".to_owned(),
        ));
    }
    Ok(())
}

fn valid_token(token: &str) -> bool {
    !token.is_empty() && token.len() <= MAX_TOKEN_BYTES && !token.contains('\0')
}

fn record_alive(record: &WaitingRecord, now: i64) -> bool {
    !record.closed && !record_over(record, now)
}

/// Whether `record` may be swept: its time is up. A closed one inside its time is left for the
/// request that closed it, which completes only if it is the one that removes it.
fn record_over(record: &WaitingRecord, now: i64) -> bool {
    record.begun > now.saturating_add(CLOCK_SKEW_S) || now >= record.ends
}

fn merge_step(steps: &mut Vec<Factor>, new_step: Factor) {
    if let Some(pos) = steps.iter().position(|existing| {
        existing.method == new_step.method && existing.provider == new_step.provider
    }) {
        steps[pos] = new_step;
    } else {
        steps.push(new_step);
    }
}

fn merge_marks(
    earlier_steps: &[Factor],
    mut base: Marks,
    new_step: &Factor,
    new_marks: Marks,
) -> Marks {
    if let Some(password_at) = new_marks.password_at {
        base.password_at = Some(password_at);
    }
    // A certificate step's mark stays its own unless another certificate step replaces it, and
    // how that certificate was accepted goes with it.
    let had_cert_step = earlier_steps
        .iter()
        .any(|step| step.method == methods::CERTIFICATE);
    let is_cert_step = new_step.method == methods::CERTIFICATE;
    if (!had_cert_step || is_cert_step)
        && let Some(certificate) = new_marks.certificate
    {
        base.certificate = Some(certificate);
        base.certificate_pinned = new_marks.certificate_pinned;
    }
    if let Some(passkey) = new_marks.passkey {
        base.passkey = Some(passkey);
    }
    if let Some(code_made) = new_marks.code_made {
        base.code_made = Some(code_made);
    }
    if let Some(origin) = new_marks.origin {
        base.origin = Some(origin);
    }
    base
}

#[cfg(test)]
mod tests {
    use coqui_builder::Partial;

    use super::*;

    #[test]
    fn flow_limits_describe_defaults_and_none() {
        let defaults = Partial::<FlowLimits>::new().build().unwrap();
        assert_eq!(defaults, FlowLimits::DEFAULT);
        assert_eq!(defaults.lasts_s, 300);
        assert_eq!(defaults.tries, 5);
        assert_eq!(defaults.per_person, Some(8));

        let mut custom = Partial::<FlowLimits>::new();
        custom.set("lasts_s", "600").unwrap();
        custom.set("tries", "3").unwrap();
        custom.set("per_person", "none").unwrap();
        let built = custom.build().unwrap();
        assert_eq!(built.lasts_s, 600);
        assert_eq!(built.tries, 3);
        assert_eq!(built.per_person, None);
    }
}
