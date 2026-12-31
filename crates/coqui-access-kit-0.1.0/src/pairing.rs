//! Signing a device in from another one, without typing a password on it. Either the device
//! asks and shows a code that a signed-in person approves, or a signed-in person shows an
//! offer that the device takes and then approves what took it. The device is signed in as the
//! person who approved, by that approval and nothing else.
//!
//! The host issues the session itself: [`Pairings::poll`] answers [`Polled::Approved`] once,
//! with the [`SignedIn`] to ask the sign-in policy about and hand to
//! [`Sessions::issue`](crate::session::Sessions::issue).
//!
//! Whoever starts on their own device can send somebody else the link (RFC 8628, section
//! 5.4). The page a person approves on shows the device's name, address and code, and asks
//! whether that code is on their own screen. The name is what the device says of itself.
//!
//! `find`, `approve`, `deny` and `offer` change what is held for the person: a host checks
//! each request's origin ([`crate::cookie::own_page`]), and so does the route a device polls
//! when it sets a cookie.
//!
//! An offer can be taken by whoever sees it, so a device that takes one gets a comparison
//! code ([`Asked::compare`]) and shows it. The approving page shows [`Request::compare`] and
//! asks whether the device in the person's hand shows the same. A device whose
//! [`Pairings::take`] answers `None` tells the person that somebody else may have taken the
//! offer, and to refuse it. An offer's link ([`offer_link`]) is a secret until the offer
//! ends.
//!
//! ```
//! use std::sync::Arc;
//!
//! use coqui_access::{Factor, methods};
//! use coqui_access_kit::MemoryTable;
//! use coqui_access_kit::pairing::{
//!     About, Approver, Asking, Lookup, PairingLimits, Pairings, Polled, link, offer_link,
//! };
//! use coqui_access_kit::session::{Checked, SessionLimits, Sessions, SignedIn};
//!
//! let sessions = Sessions::new(Arc::new(MemoryTable::new()), SessionLimits::default())?;
//! let pairings = Pairings::new(Arc::new(MemoryTable::new()), PairingLimits::default())?;
//!
//! // Ana is signed in on a page.
//! let password = Factor {
//!     method: methods::PASSWORD.into(),
//!     provider: None,
//!     person: Some("ana".into()),
//! };
//! let cookie = sessions.issue(SignedIn::new("ana", vec![password]))?.token;
//! let Checked::Stands(session) = sessions.check(&cookie)? else { unreachable!() };
//! let ana = Approver::Session(&session);
//!
//! // A television asks and shows a code, with a QR code of the page.
//! let television = About { name: "Living room", address: Some("192.0.2.7".parse()?) };
//! let Asking::Asked(asked) = pairings.ask(television)? else { unreachable!() };
//! let code = asked.code.expect("a device that asks has a code");
//! let qr = link("https://host.example/pair", code.as_str());
//! assert_eq!(qr, format!("https://host.example/pair#code={code}"));
//!
//! // Ana types the code, sees who asks, and approves.
//! let Lookup::Found(request) = pairings.find(&ana, None, code.as_str())? else { unreachable!() };
//! assert_eq!(request.device, "Living room");
//! assert!(pairings.approve(&ana, &request)?);
//!
//! // The television fetches the approval, once.
//! let Polled::Approved(approved) = pairings.poll(&asked.token, &sessions)? else { unreachable!() };
//! let issued = sessions.issue(approved.signed_in)?.session;
//! assert!(pairings.signed_in(&asked.token, &issued.id)?);
//!
//! // The other direction: Ana's page offers, a telephone scans and takes, the page approves.
//! let offered = pairings.offer(&ana)?;
//! let qr = offer_link("https://host.example/pair", &offered.offer);
//! assert!(qr.starts_with("https://host.example/pair#offer="));
//! let telephone = About { name: "Ana's telephone", address: None };
//! let asked = pairings.take(&offered.offer, telephone)?.expect("nobody took it yet");
//! let request = pairings.request(&ana, &offered.id)?.expect("it is Ana's offer");
//! assert_eq!(request.device, "Ana's telephone");
//! // The telephone shows this code and the page asks whether it does.
//! assert!(asked.compare.is_some());
//! assert_eq!(request.compare, asked.compare);
//! assert!(pairings.approve(&ana, &request)?);
//! let Polled::Approved(_) = pairings.poll(&asked.token, &sessions)? else { unreachable!() };
//! # Ok::<(), Box<dyn std::error::Error>>(())
//! ```

use std::borrow::Cow;
use std::cmp::Reverse;
use std::collections::{HashMap, HashSet};
use std::fmt;
use std::net::IpAddr;
use std::sync::Arc;
use std::time::Duration;

use coqui_access::guatiao::{FromValue, Schema, ToValue};
use coqui_access::{Factor, methods};
use coqui_builder::{Describe, Leaf};

use crate::secret;
use crate::session::{Checked, Marks, Sessions, SignedIn, StandingSession};
use crate::standing::{
    CLOCK_SKEW_S, Clock, add_secs, check_nonzero_limits, order_stamp, table_error_message,
};
use crate::table::{Keyed, Snapshot, SourceError, Table, TableChange, UpdateOne, unix_now};
use crate::throttle::{Throttle, ThrottleLimits, Tries, addresses};

/// How long a request lasts by default, in seconds: 5 minutes.
pub const DEFAULT_LASTS_S: u64 = 300;

/// How many characters a code has by default.
pub const DEFAULT_CODE_LENGTH: u32 = 6;

/// How many wrong codes one person may type in a window by default.
pub const DEFAULT_WRONG_CODES: u32 = 5;

/// How many wrong codes may be typed from one address in a window by default.
pub const DEFAULT_WRONG_CODES_ADDRESS: u32 = 50;

/// How long a wrong code counts by default, in seconds: 15 minutes.
pub const DEFAULT_WINDOW_S: u64 = 900;

/// How many requests may wait from one address by default.
pub const DEFAULT_PER_ADDRESS: u32 = 16;

/// How many requests may wait in all by default.
pub const DEFAULT_WAITING_MOST: u32 = 10_000;

/// How often a waiting device is told to ask by default, in seconds.
pub const DEFAULT_AGAIN_S: u32 = 3;

/// The most characters a device's name holds.
pub const MAX_NAME_CHARS: usize = 64;

/// The provider of the [`methods::APPROVED`] step when the device asked.
pub const ASKED: &str = "asked";

/// The provider of the [`methods::APPROVED`] step when the device took an offer.
pub const OFFERED: &str = "offered";

/// How far ahead of the clock a record is before it is taken for wrong and removed, in seconds:
/// a day. Nearer ones are ignored until the clock is back.
const AHEAD_KEPT_S: i64 = 86_400;

/// How long a request from no known address is safe from being pushed out, in seconds.
const SHELTERED_S: i64 = 60;

/// How many of the requests one person looked at or approved are safe from being pushed out.
const SHELTERED_PER_PERSON: usize = 4;

/// Crockford's base 32: no I, L, O or U.
const CODE_ALPHABET: &[u8; 32] = b"0123456789ABCDEFGHJKMNPQRSTVWXYZ";

/// How many codes are drawn before the codes are taken to be used up.
const CODE_DRAWS: usize = 100;

/// How many characters a comparison code has.
const COMPARE_LENGTH: u32 = 4;

/// Longer texts are not read as a token, offer or code.
const MAX_TEXT_BYTES: usize = 256;

/// A longer code would not be read back.
const MAX_CODE_LENGTH: u32 = 256;

const TOKEN_DOMAIN: &str = "coqui-access-kit pairing token";
const OFFER_DOMAIN: &str = "coqui-access-kit pairing offer";
const CODE_DOMAIN: &str = "coqui-access-kit pairing code";

/// Which sessions that were themselves made by pairing may approve and offer in turn.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Leaf)]
#[map(rename_all = "lowercase")]
pub enum Approvers {
    /// None of them. The default.
    #[default]
    Never,
    /// Those whose device took an offer ([`OFFERED`]): a telephone that scanned a page's code
    /// approves the next television, while a television never does.
    Offered,
    /// All of them.
    Any,
}

/// Bounds on [`Pairings`]. As configuration each key is optional and takes the default named;
/// `0` is refused, as is a `code_length` past 256.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Describe)]
#[non_exhaustive]
pub struct PairingLimits {
    /// How long a request lasts, used or not, in seconds: 300.
    #[map(default = DEFAULT_LASTS_S)]
    pub lasts_s: u64,
    /// How many characters a code has, of 32 that do not look alike: 6. Each one fewer makes
    /// a guess 32 times as likely to hit a waiting request; under 4 a few tries do.
    #[map(default = DEFAULT_CODE_LENGTH)]
    pub code_length: u32,
    /// How many wrong codes one person may type in `window_s`: 5.
    #[map(default = DEFAULT_WRONG_CODES)]
    pub wrong_codes: u32,
    /// How many wrong codes may be typed from one address (an IPv6 /64) in `window_s`,
    /// whoever types them: 50.
    #[map(default = DEFAULT_WRONG_CODES_ADDRESS)]
    pub wrong_codes_address: u32,
    /// How long a wrong code counts, in seconds: 900.
    #[map(default = DEFAULT_WINDOW_S)]
    pub window_s: u64,
    /// How many requests are held from one address (an IPv6 /64): 16. One more takes the
    /// place of a finished one, else of that address's oldest. Also how many offers one person
    /// holds: one more ends a finished one, else their oldest nobody approved, else their
    /// oldest.
    #[map(default = DEFAULT_PER_ADDRESS)]
    pub per_address: u32,
    /// How many requests are held in all: 10,000. One more takes the place of a finished one,
    /// else of the oldest of the address with the most, where an IPv6 /48 is one address.
    #[map(default = DEFAULT_WAITING_MOST)]
    pub waiting_most: u32,
    /// How often a waiting device should ask, in seconds: 3.
    #[map(default = DEFAULT_AGAIN_S)]
    pub again_s: u32,
    /// Which sessions made by pairing may approve and offer in turn: `never`.
    #[map(default = Approvers::Never)]
    pub approvers: Approvers,
}

impl PairingLimits {
    /// The defaults named on each field.
    pub const DEFAULT: Self = Self {
        lasts_s: DEFAULT_LASTS_S,
        code_length: DEFAULT_CODE_LENGTH,
        wrong_codes: DEFAULT_WRONG_CODES,
        wrong_codes_address: DEFAULT_WRONG_CODES_ADDRESS,
        window_s: DEFAULT_WINDOW_S,
        per_address: DEFAULT_PER_ADDRESS,
        waiting_most: DEFAULT_WAITING_MOST,
        again_s: DEFAULT_AGAIN_S,
        approvers: Approvers::Never,
    };

    /// These limits with `lasts_s`.
    #[must_use]
    pub const fn lasts_s(mut self, lasts_s: u64) -> Self {
        self.lasts_s = lasts_s;
        self
    }

    /// These limits with `code_length`.
    #[must_use]
    pub const fn code_length(mut self, code_length: u32) -> Self {
        self.code_length = code_length;
        self
    }

    /// These limits with `wrong_codes`.
    #[must_use]
    pub const fn wrong_codes(mut self, wrong_codes: u32) -> Self {
        self.wrong_codes = wrong_codes;
        self
    }

    /// These limits with `wrong_codes_address`.
    #[must_use]
    pub const fn wrong_codes_address(mut self, wrong_codes_address: u32) -> Self {
        self.wrong_codes_address = wrong_codes_address;
        self
    }

    /// These limits with `window_s`.
    #[must_use]
    pub const fn window_s(mut self, window_s: u64) -> Self {
        self.window_s = window_s;
        self
    }

    /// These limits with `per_address`.
    #[must_use]
    pub const fn per_address(mut self, per_address: u32) -> Self {
        self.per_address = per_address;
        self
    }

    /// These limits with `waiting_most`.
    #[must_use]
    pub const fn waiting_most(mut self, waiting_most: u32) -> Self {
        self.waiting_most = waiting_most;
        self
    }

    /// These limits with `again_s`.
    #[must_use]
    pub const fn again_s(mut self, again_s: u32) -> Self {
        self.again_s = again_s;
        self
    }

    /// These limits with `approvers`.
    #[must_use]
    pub const fn approvers(mut self, approvers: Approvers) -> Self {
        self.approvers = approvers;
        self
    }
}

impl Default for PairingLimits {
    fn default() -> Self {
        Self::DEFAULT
    }
}

/// Why a pairing operation failed. Never holds a token, offer, code or digest.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PairingError {
    /// The store could not be reached or read; ask the caller to try again, never treating it
    /// as gone, not found or approved.
    Unavailable(String),
    /// The configuration or request was refused.
    Refused(String),
}

impl fmt::Display for PairingError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Unavailable(reason) | Self::Refused(reason) => formatter.write_str(reason),
        }
    }
}

impl core::error::Error for PairingError {}

const UNREADABLE: &str = "the pairing record cannot be read";

fn table_error(error: SourceError) -> PairingError {
    PairingError::Unavailable(table_error_message(error, UNREADABLE))
}

/// A code as the device shows it and a person types it. `Debug` shows none of it.
#[derive(Clone, PartialEq, Eq, ToValue, FromValue, Schema)]
#[map(crate = ::coqui_access::guatiao)]
pub struct Code(String);

impl Code {
    /// The code's characters, without spaces or dashes.
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for Code {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.0)
    }
}

impl fmt::Debug for Code {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("Code(..)")
    }
}

/// What a device says of itself, and where the host saw it come from.
#[derive(Debug, Clone, Copy)]
pub struct About<'a> {
    /// 1 to [`MAX_NAME_CHARS`] characters, at least one that shows something, none a control,
    /// bidirectional, line-separator or tag one.
    pub name: &'a str,
    /// The client's address, as the host trusts it; `None` when it is not known.
    pub address: Option<IpAddr>,
}

/// Who approves or offers.
#[derive(Debug, Clone, Copy)]
pub enum Approver<'a> {
    /// A signed-in person with their session.
    Session(&'a StandingSession),
    /// The person alone, for a host that makes no sessions, since a proxy in front names the
    /// person.
    Person(&'a str),
}

/// Whether the one who approved still stands when the device fetches.
pub trait Stands {
    /// Whether `person`, who approved from `session` (none for [`Approver::Person`]), still
    /// stands.
    ///
    /// # Errors
    ///
    /// [`PairingError::Unavailable`] when that could not be found out.
    fn stands(&self, person: &str, session: Option<&str>) -> Result<bool, PairingError>;
}

/// An approver stands while their session does. A person without a session does not: a host
/// with such people brings its own [`Stands`].
impl Stands for Sessions {
    fn stands(&self, person: &str, session: Option<&str>) -> Result<bool, PairingError> {
        let Some(id) = session else {
            return Ok(false);
        };
        match self
            .standing(id)
            .map_err(|error| PairingError::Unavailable(error.to_string()))?
        {
            Checked::Stands(standing) => Ok(standing.person() == person),
            Checked::Gone => Ok(false),
        }
    }
}

/// What the waiting device holds.
#[derive(Clone, PartialEq, Eq, ToValue, FromValue, Schema)]
#[map(crate = ::coqui_access::guatiao)]
pub struct Asked {
    /// The device's alone, never shown: it fetches the approval with it.
    pub token: String,
    /// What the device shows; `None` for a device that took an offer.
    pub code: Option<Code>,
    /// What a device that took an offer shows, for the person to compare with the approving
    /// page; `None` for a device that asked.
    pub compare: Option<Code>,
    /// When the request ends, in Unix seconds.
    pub ends: i64,
    /// How many seconds the request lasts from when this was answered, `ends` less the
    /// server's clock. The device's clock may be wrong, so it counts from this.
    pub left_s: u64,
    /// How often to ask, in seconds.
    pub again_s: u32,
}

impl fmt::Debug for Asked {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("Asked")
            .field("ends", &self.ends)
            .field("left_s", &self.left_s)
            .field("again_s", &self.again_s)
            .finish_non_exhaustive()
    }
}

/// What [`Pairings::ask`] answers.
#[derive(Debug, Clone, PartialEq, Eq, ToValue, FromValue, Schema)]
#[map(crate = ::coqui_access::guatiao, tag = "kind", rename_all = "snake_case")]
pub enum Asking {
    /// The request waits.
    Asked(Asked),
    /// Nothing that waits may be pushed out yet.
    Full {
        /// How long until asking again may work.
        again_in: Duration,
    },
}

/// What a signed-in person shows for a device to take.
#[derive(Clone, PartialEq, Eq, ToValue, FromValue, Schema)]
#[map(crate = ::coqui_access::guatiao)]
pub struct Offered {
    /// Names the request, for [`Pairings::request`].
    pub id: String,
    /// 256 random bits, for a QR code.
    pub offer: String,
    /// When the offer ends, in Unix seconds.
    pub ends: i64,
    /// How many seconds the offer lasts from when this was answered, `ends` less the
    /// server's clock. The page's clock may be wrong, so it counts from this.
    pub left_s: u64,
}

impl fmt::Debug for Offered {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("Offered")
            .field("id", &self.id)
            .field("ends", &self.ends)
            .field("left_s", &self.left_s)
            .finish_non_exhaustive()
    }
}

/// Where a request has got to.
#[derive(Debug, Clone, Copy, PartialEq, Eq, ToValue, FromValue, Schema)]
#[map(crate = ::coqui_access::guatiao, rename_all = "snake_case")]
pub enum State {
    /// Nobody approved or denied it yet.
    Waiting,
    /// Approved, and the device has not fetched the approval.
    Approved,
    /// The device fetched the approval, and the host has not said it signed in.
    Fetched,
    /// The host said the device signed in ([`Pairings::signed_in`]).
    SignedIn,
    /// Denied, or whoever approved no longer stood when the device fetched.
    Denied,
    /// Its time is over before the device fetched an approval, or the device cancelled it.
    Ended,
}

/// A request as a signed-in person sees it.
#[derive(Debug, Clone, PartialEq, Eq, ToValue, FromValue, Schema)]
#[map(crate = ::coqui_access::guatiao)]
pub struct Request {
    /// Names the request; opens nothing on its own.
    pub id: String,
    /// The device's name; empty while nobody has taken an offer.
    pub device: String,
    /// The address the device asked from.
    pub address: Option<IpAddr>,
    /// The code that was typed, from [`Pairings::find`] only.
    pub code: Option<Code>,
    /// The comparison code of the device that took the offer: show it, and ask whether the
    /// device in the person's hand shows the same. `None` until an offer is taken, and for a
    /// request the device asked.
    pub compare: Option<Code>,
    /// When it was made, in Unix seconds.
    pub made: i64,
    /// When it ends, in Unix seconds.
    pub ends: i64,
    /// How many seconds are left from when this was answered, `ends` less the server's clock,
    /// 0 once past it. The page's clock may be wrong, so it counts from this.
    /// [`Pairings::approve`] and [`Pairings::deny`] do not read it.
    pub left_s: u64,
    /// Where it has got to.
    pub state: State,
}

/// What [`Pairings::find`] answers.
#[derive(Debug, Clone, PartialEq, Eq, ToValue, FromValue, Schema)]
#[map(crate = ::coqui_access::guatiao, tag = "kind", rename_all = "snake_case")]
pub enum Lookup {
    /// The request this code stands for.
    Found(Request),
    /// A wrong code and an ended one alike.
    NotFound,
    /// Too many wrong codes from this person or this address.
    Refused {
        /// How long until a code is looked at again.
        clears_in: Duration,
    },
}

/// What [`Pairings::poll`] answers.
#[derive(Debug, Clone, PartialEq, Eq, ToValue, FromValue, Schema)]
#[map(crate = ::coqui_access::guatiao, tag = "kind", rename_all = "snake_case")]
#[allow(clippy::large_enum_variant)]
pub enum Polled {
    /// Ask again.
    Waiting {
        /// When the request ends, in Unix seconds.
        ends: i64,
        /// How many seconds the request lasts from when this was answered, `ends` less the
        /// server's clock. The device's clock may be wrong, so it counts from this.
        left_s: u64,
        /// How often to ask, in seconds.
        again_s: u32,
    },
    /// Approved. Answered once: look the person up again and ask the sign-in policy before
    /// issuing a session, since the account may have been disabled after the approval.
    Approved(Approved),
    /// Denied.
    Denied,
    /// Unknown, ended, cancelled or already fetched.
    Gone,
}

/// An approval, as the device's host fetches it.
#[derive(Debug, Clone, PartialEq, Eq, ToValue, FromValue, Schema)]
#[map(crate = ::coqui_access::guatiao)]
pub struct Approved {
    /// Who approved, and whom the device signs in as.
    pub person: String,
    /// The session they approved from, if they had one.
    pub by_session: Option<String>,
    /// The device's name.
    pub device: String,
    /// The sign-in to hand to [`Sessions::issue`]: one [`methods::APPROVED`] step whose
    /// provider is [`ASKED`] or [`OFFERED`], named after the device.
    pub signed_in: SignedIn,
}

/// The one who offered or approved.
#[derive(Clone, PartialEq, Eq, ToValue, FromValue, Schema)]
#[map(crate = ::coqui_access::guatiao)]
struct By {
    person: String,
    session: Option<String>,
}

/// One request as the table holds it: digests of its secrets, never the secrets.
#[derive(Clone, PartialEq, Eq, ToValue, FromValue, Schema)]
#[map(crate = ::coqui_access::guatiao)]
struct Held {
    token: Option<String>,
    offer: Option<String>,
    code: Option<String>,
    /// The comparison code of the device that took the offer, as text: it opens nothing.
    compare: Option<String>,
    device: Option<String>,
    address: Option<IpAddr>,
    offered_by: Option<By>,
    approved_by: Option<By>,
    /// `Ended` here is a request the device cancelled.
    state: State,
    /// The signed-in person who typed its code last.
    looked_by: Option<String>,
    /// The session the host opened for the device.
    session: Option<String>,
    made: i64,
    ends: i64,
    /// Orders requests made in one second.
    order: i64,
}

impl Held {
    fn new(state: State, now: i64, lasts_s: u64) -> Self {
        Self {
            token: None,
            offer: None,
            code: None,
            compare: None,
            device: None,
            address: None,
            offered_by: None,
            approved_by: None,
            state,
            looked_by: None,
            session: None,
            made: now,
            ends: add_secs(now, lasts_s),
            order: order_stamp(),
        }
    }

    fn made_ahead(&self, now: i64) -> bool {
        self.made > now.saturating_add(CLOCK_SKEW_S)
    }

    /// Whether it answers nothing at `now`: ended, or from ahead of the clock.
    fn over(&self, now: i64) -> bool {
        now >= self.ends || self.made_ahead(now)
    }

    /// Whether it may be removed. A clock that jumped back and returns finds its requests.
    fn removable(&self, now: i64) -> bool {
        now >= self.ends || self.made > now.saturating_add(AHEAD_KEPT_S)
    }

    /// Whether `person` may see and answer the request by its id: it is their own offer, or
    /// they were the last to type its code.
    fn is_for(&self, person: &str) -> bool {
        match &self.offered_by {
            Some(by) => by.person == person,
            None => self.looked_by.as_deref() == Some(person),
        }
    }

    /// Where the request has got to at `now`: what was settled stays, the rest ends with time.
    fn state_at(&self, now: i64) -> State {
        match self.state {
            State::Fetched | State::SignedIn | State::Denied => self.state,
            _ if self.over(now) => State::Ended,
            state => state,
        }
    }

    fn shown(&self, id: &str, code: Option<Code>, now: i64) -> Request {
        Request {
            id: id.to_owned(),
            device: self.device.clone().unwrap_or_default(),
            address: self.address,
            code,
            compare: self.compare.clone().map(Code),
            made: self.made,
            ends: self.ends,
            left_s: seconds_left(self.ends, now),
            state: self.state_at(now),
        }
    }
}

/// What a [`Table<PairingRecord>`] stores: one request, or the wrong codes one person or
/// address typed. Never a token, offer or the code that finds a request, only their digests;
/// a comparison code, which opens nothing, is kept as text.
#[derive(Clone, PartialEq, Eq, ToValue, FromValue, Schema)]
#[map(crate = ::coqui_access::guatiao)]
pub struct PairingRecord {
    key: String,
    held: Option<Held>,
    tries: Option<Tries>,
}

impl PairingRecord {
    fn request(key: String, held: Held) -> Self {
        Self {
            key,
            held: Some(held),
            tries: None,
        }
    }

    fn counting(tries: Tries) -> Self {
        Self {
            key: tries.key().into_owned(),
            held: None,
            tries: Some(tries),
        }
    }
}

impl fmt::Debug for PairingRecord {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        let mut debug = formatter.debug_struct("PairingRecord");
        if let Some(held) = &self.held {
            debug
                .field("id", &self.key)
                .field("state", &held.state)
                .field("ends", &held.ends);
        }
        debug.finish_non_exhaustive()
    }
}

impl Keyed for PairingRecord {
    fn key(&self) -> Cow<'_, str> {
        Cow::Borrowed(&self.key)
    }

    /// Whoever offered or approved; nobody's until then.
    fn account(&self) -> Option<Cow<'_, str>> {
        let held = self.held.as_ref()?;
        let by = held.offered_by.as_ref().or(held.approved_by.as_ref())?;
        Some(Cow::Borrowed(&by.person))
    }
}

/// The wrong codes, on the table the requests are on, so every process counts them together.
struct CodeTries(Arc<dyn Table<PairingRecord>>);

impl Table<Tries> for CodeTries {
    fn load(&self) -> Result<Snapshot<Tries>, SourceError> {
        let snapshot = self.0.load()?;
        Ok(Snapshot::new(
            snapshot.revision,
            snapshot
                .records
                .into_iter()
                .filter_map(|record| record.tries)
                .collect(),
        ))
    }

    fn put(&self, tries: Tries) -> Result<(), SourceError> {
        self.0.put(PairingRecord::counting(tries))
    }

    fn get(&self, key: &str) -> Result<Option<Tries>, SourceError> {
        Ok(self.0.get(key)?.and_then(|record| record.tries))
    }

    fn update_one(&self, key: &str, make: &mut UpdateOne<'_, Tries>) -> Result<(), SourceError> {
        self.0.update_one(key, &mut |current| {
            let tries = current.and_then(|record| record.tries.as_ref());
            Ok(make(tries)?.map(PairingRecord::counting))
        })
    }

    fn remove(&self, key: &str) -> Result<bool, SourceError> {
        self.0.remove(key)
    }

    fn remove_where(
        &self,
        condition: &mut dyn FnMut(&Tries) -> bool,
    ) -> Result<usize, SourceError> {
        self.0
            .remove_where(&mut |record| record.tries.as_ref().is_some_and(&mut *condition))
    }
}

/// A request that holds a place under `per_address` and `waiting_most`.
struct Queued {
    key: String,
    /// What `per_address` counts it under: its address, an IPv6 one by its /64.
    group: Option<String>,
    /// What it is counted under to find who holds the most: an IPv6 address by its /48, of
    /// which one client may hold every /64.
    network: Option<String>,
    made: i64,
    order: i64,
    ends: i64,
    looked_by: Option<String>,
    /// Nothing waits on it any more.
    finished: bool,
    /// Among the newest [`SHELTERED_PER_PERSON`] its person looked at or approved.
    sheltered: bool,
}

impl Queued {
    /// Whether it may be pushed out for a newcomer.
    fn may_go(&self, now: i64) -> bool {
        self.finished
            || (!self.sheltered
                && (self.group.is_some() || now.saturating_sub(self.made) >= SHELTERED_S))
    }
}

/// Marks the newest [`SHELTERED_PER_PERSON`] of each person's that somebody still waits on.
fn shelter(queued: &mut [Queued]) {
    queued.sort_by_key(|held| Reverse((held.made, held.order)));
    let mut kept: HashMap<String, usize> = HashMap::new();
    for held in queued {
        if let Some(person) = held.looked_by.as_ref().filter(|_| !held.finished) {
            let count = kept.entry(person.clone()).or_default();
            held.sheltered = *count < SHELTERED_PER_PERSON;
            *count += 1;
        }
    }
}

/// How long until the first of `queued` may go or ends.
fn until_room<'a>(queued: impl Iterator<Item = &'a Queued>, now: i64) -> Duration {
    let at = queued
        .map(|held| {
            if !held.sheltered && held.group.is_none() {
                held.ends.min(held.made.saturating_add(SHELTERED_S))
            } else {
                held.ends
            }
        })
        .min()
        .unwrap_or(now);
    Duration::from_secs(u64::try_from(at.saturating_sub(now)).unwrap_or(0).max(1))
}

/// The requests to take away so that one more from `group` fits, or how long until it may.
fn make_room(
    limits: &PairingLimits,
    now: i64,
    mut queued: Vec<Queued>,
    group: Option<&str>,
) -> Result<Vec<String>, Duration> {
    shelter(&mut queued);
    // The finished go first, then the oldest.
    queued.sort_by_key(|held| (!held.finished, held.made, held.order));
    let mut gone = Vec::new();
    let most = usize::try_from(limits.per_address).unwrap_or(usize::MAX);
    if let Some(group) = group {
        let its = |held: &Queued| held.group.as_deref() == Some(group);
        while queued.iter().filter(|held| its(held)).count() >= most {
            let Some(at) = queued.iter().position(|held| its(held) && held.may_go(now)) else {
                return Err(until_room(queued.iter().filter(|held| its(held)), now));
            };
            gone.push(queued.remove(at).key);
        }
    }
    let most = usize::try_from(limits.waiting_most).unwrap_or(usize::MAX);
    while queued.len() >= most {
        let mut held_by: HashMap<Option<&str>, usize> = HashMap::new();
        for held in &queued {
            *held_by.entry(held.network.as_deref()).or_default() += 1;
        }
        // A finished one if there is one, else one of the address with the most; of equals,
        // the one that sorts first.
        let at = queued
            .iter()
            .enumerate()
            .filter(|(_, held)| held.may_go(now))
            .max_by_key(|(at, held)| {
                let most = held_by[&held.network.as_deref()];
                (held.finished, most, Reverse(*at))
            })
            .map(|(at, _)| at);
        let Some(at) = at else {
            return Err(until_room(queued.iter(), now));
        };
        gone.push(queued.remove(at).key);
    }
    Ok(gone)
}

/// Draws a code of as many characters as asked.
type Draw = Arc<dyn Fn(u32) -> Result<String, SourceError> + Send + Sync>;

/// Requests to sign a device in, over a [`Table<PairingRecord>`].
pub struct Pairings {
    table: Arc<dyn Table<PairingRecord>>,
    limits: PairingLimits,
    clock: Clock,
    wrong: Throttle,
    /// [`draw_code`]; a test draws the codes it needs to collide.
    draw: Draw,
}

impl fmt::Debug for Pairings {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("Pairings")
            .field("limits", &self.limits)
            .finish_non_exhaustive()
    }
}

/// The count of wrong codes, on `table` and `clock`.
fn counter(
    table: &Arc<dyn Table<PairingRecord>>,
    limits: &PairingLimits,
    clock: &Clock,
) -> Throttle {
    let mut throttle = ThrottleLimits::DEFAULT;
    throttle.window_s = limits.window_s;
    throttle.day_s = limits.window_s;
    throttle.per_person = limits.wrong_codes;
    throttle.per_address = limits.wrong_codes_address;
    let clock = clock.clone();
    Throttle::new(throttle)
        .shared(Arc::new(CodeTries(table.clone())))
        .clock(move || clock())
}

impl Pairings {
    /// Opens the requests held in `table` under `limits`.
    ///
    /// # Errors
    ///
    /// [`PairingError::Refused`] when a limit is `0` or `code_length` is past 256.
    pub fn new(
        table: Arc<dyn Table<PairingRecord>>,
        limits: PairingLimits,
    ) -> Result<Self, PairingError> {
        check_nonzero_limits(&[
            ("lasts_s", limits.lasts_s == 0),
            ("code_length", limits.code_length == 0),
            ("wrong_codes", limits.wrong_codes == 0),
            ("wrong_codes_address", limits.wrong_codes_address == 0),
            ("window_s", limits.window_s == 0),
            ("per_address", limits.per_address == 0),
            ("waiting_most", limits.waiting_most == 0),
            ("again_s", limits.again_s == 0),
        ])
        .map_err(PairingError::Refused)?;
        if limits.code_length > MAX_CODE_LENGTH {
            return Err(PairingError::Refused(
                "code_length must be at most 256".to_owned(),
            ));
        }
        let clock: Clock = Arc::new(unix_now);
        Ok(Self {
            wrong: counter(&table, &limits, &clock),
            table,
            limits,
            clock,
            draw: Arc::new(draw_code),
        })
    }

    /// Uses `clock` (returning Unix seconds) instead of the system clock.
    #[must_use]
    pub fn clock(mut self, clock: impl Fn() -> i64 + Send + Sync + 'static) -> Self {
        self.clock = Arc::new(clock);
        self.wrong = counter(&self.table, &self.limits, &self.clock);
        self
    }

    /// A device asks to be signed in, and gets a token to fetch the answer with and a code
    /// to show. Needs no account. Reads and writes the whole table in one atomic change.
    ///
    /// # Errors
    ///
    /// [`PairingError::Refused`] for a name [`About::name`] does not allow, and
    /// [`PairingError::Unavailable`] when the random source or the table fails.
    pub fn ask(&self, device: About<'_>) -> Result<Asking, PairingError> {
        check_name(device.name)?;
        let now = (self.clock)();
        let id = secret::identifier().map_err(PairingError::Unavailable)?;
        let token = secret::generate("").map_err(PairingError::Unavailable)?;
        let address = device.address.map(|address| address.to_canonical());
        let group = address.map(|address| addresses(address).0);
        let mut outcome = None;
        self.table
            .mutate(&mut |records| {
                outcome = None;
                let mut remove = Vec::new();
                let mut codes = HashSet::new();
                let mut queued = Vec::new();
                let mut first_end = None;
                for record in records {
                    let Some(held) = &record.held else {
                        continue;
                    };
                    if held.removable(now) {
                        remove.push(record.key.clone());
                        continue;
                    }
                    if let Some(code) = &held.code {
                        codes.insert(code.as_str());
                        first_end =
                            Some(first_end.map_or(held.ends, |end: i64| end.min(held.ends)));
                    }
                    // Its code stays taken, and it holds no place.
                    if held.made_ahead(now) {
                        continue;
                    }
                    if held.offered_by.is_none() {
                        let counted = held.address.map(addresses);
                        queued.push(Queued {
                            key: record.key.clone(),
                            group: counted.as_ref().map(|(address, _)| address.clone()),
                            network: counted.map(|(address, network)| network.unwrap_or(address)),
                            made: held.made,
                            order: held.order,
                            ends: held.ends,
                            looked_by: held.looked_by.clone(),
                            finished: !matches!(held.state, State::Waiting | State::Approved),
                            sheltered: false,
                        });
                    }
                }
                let mut drawn = None;
                for _ in 0..CODE_DRAWS {
                    let code = (self.draw)(self.limits.code_length)?;
                    let digest = secret::hash(&code, Some(CODE_DOMAIN));
                    if !codes.contains(digest.as_str()) {
                        drawn = Some((code, digest));
                        break;
                    }
                }
                let Some((code, digest)) = drawn else {
                    let end = first_end.unwrap_or(now).saturating_sub(now);
                    outcome = Some(Asking::Full {
                        again_in: Duration::from_secs(u64::try_from(end).unwrap_or(0).max(1)),
                    });
                    return Ok(TableChange {
                        remove,
                        put: Vec::new(),
                    });
                };
                match make_room(&self.limits, now, queued, group.as_deref()) {
                    Ok(gone) => remove.extend(gone),
                    Err(again_in) => {
                        outcome = Some(Asking::Full { again_in });
                        return Ok(TableChange {
                            remove,
                            put: Vec::new(),
                        });
                    }
                }
                let mut held = Held::new(State::Waiting, now, self.limits.lasts_s);
                held.token = Some(secret::hash(&token, Some(TOKEN_DOMAIN)));
                held.code = Some(digest);
                held.device = Some(device.name.to_owned());
                held.address = address;
                outcome = Some(Asking::Asked(Asked {
                    token: format!("{id}.{token}"),
                    code: Some(Code(code)),
                    compare: None,
                    ends: held.ends,
                    left_s: seconds_left(held.ends, now),
                    again_s: self.limits.again_s,
                }));
                Ok(TableChange {
                    remove,
                    put: vec![PairingRecord::request(id.clone(), held)],
                })
            })
            .map_err(table_error)?;
        outcome.ok_or_else(|| PairingError::Unavailable("the table did not change".to_owned()))
    }

    /// A signed-in person offers to sign a device in as them. Signs nothing in: the person
    /// still approves whoever takes the offer. One person holds at most
    /// [`PairingLimits::per_address`] offers, whatever their state: one more ends a finished
    /// one (denied, cancelled, fetched or signed in), else their oldest nobody approved, else
    /// their oldest approved. Reads and writes the whole table in one atomic change.
    ///
    /// # Errors
    ///
    /// [`PairingError::Refused`] when `by` may not approve, and
    /// [`PairingError::Unavailable`] when the random source or the table fails.
    pub fn offer(&self, by: &Approver<'_>) -> Result<Offered, PairingError> {
        let by = self.may_approve(by)?;
        let person = by.person.clone();
        let now = (self.clock)();
        let id = secret::identifier().map_err(PairingError::Unavailable)?;
        let offer = secret::generate("").map_err(PairingError::Unavailable)?;
        let mut held = Held::new(State::Waiting, now, self.limits.lasts_s);
        held.offer = Some(secret::hash(&offer, Some(OFFER_DOMAIN)));
        held.offered_by = Some(by);
        let ends = held.ends;
        let most = usize::try_from(self.limits.per_address).unwrap_or(usize::MAX);
        self.table
            .mutate(&mut |records| {
                let mut remove = Vec::new();
                let mut theirs = Vec::new();
                for record in records {
                    if self.spent(record, now) {
                        remove.push(record.key.clone());
                        continue;
                    }
                    let Some(other) = &record.held else {
                        continue;
                    };
                    let mine = other.offered_by.as_ref();
                    if mine.is_some_and(|by| by.person == person) && !other.made_ahead(now) {
                        // Which of them goes first.
                        let rank = match other.state {
                            State::Waiting => 1,
                            State::Approved => 2,
                            State::Fetched | State::SignedIn | State::Denied | State::Ended => 0,
                        };
                        theirs.push((rank, other.made, other.order, record.key.clone()));
                    }
                }
                theirs.sort();
                let over = theirs.len().saturating_add(1).saturating_sub(most);
                remove.extend(theirs.into_iter().take(over).map(|(.., key)| key));
                Ok(TableChange {
                    remove,
                    put: vec![PairingRecord::request(id.clone(), held.clone())],
                })
            })
            .map_err(table_error)?;
        Ok(Offered {
            offer: format!("{id}.{offer}"),
            id,
            ends,
            left_s: seconds_left(ends, now),
        })
    }

    /// A device takes an offer, once, and gets the comparison code it shows. `None` when the
    /// offer ended, is unknown or was already taken.
    ///
    /// # Errors
    ///
    /// [`PairingError::Refused`] for a name [`About::name`] does not allow, and
    /// [`PairingError::Unavailable`] when the random source or the table fails.
    pub fn take(&self, offer: &str, device: About<'_>) -> Result<Option<Asked>, PairingError> {
        check_name(device.name)?;
        let Some((id, offer)) = parts(offer) else {
            return Ok(None);
        };
        let now = (self.clock)();
        let token = secret::generate("").map_err(PairingError::Unavailable)?;
        let compare = draw_code(COMPARE_LENGTH).map_err(table_error)?;
        let ends = self.change(id, |held| {
            if held.state_at(now) != State::Waiting
                || !opens(held.offer.as_ref(), offer, OFFER_DOMAIN)
            {
                return None;
            }
            held.offer = None;
            held.token = Some(secret::hash(&token, Some(TOKEN_DOMAIN)));
            held.device = Some(device.name.to_owned());
            held.address = device.address.map(|address| address.to_canonical());
            held.compare = Some(compare.clone());
            Some(held.ends)
        })?;
        Ok(ends.map(|ends| Asked {
            token: format!("{id}.{token}"),
            code: None,
            compare: Some(Code(compare.clone())),
            ends,
            left_s: seconds_left(ends, now),
            again_s: self.limits.again_s,
        }))
    }

    /// The device asks what became of its request. [`Polled::Approved`] is answered once; an
    /// approval whose approver no longer `stands` is [`Polled::Denied`]. A request that waits,
    /// or a wrong token, costs one read.
    ///
    /// # Errors
    ///
    /// [`PairingError::Unavailable`] when the table cannot be read or written, or `stands`
    /// could not find out.
    pub fn poll(&self, token: &str, stands: &dyn Stands) -> Result<Polled, PairingError> {
        let Some((id, token)) = parts(token) else {
            return Ok(Polled::Gone);
        };
        let now = (self.clock)();
        let Some(held) = self.read(id, now)? else {
            return Ok(Polled::Gone);
        };
        if !opens(held.token.as_ref(), token, TOKEN_DOMAIN) {
            return Ok(Polled::Gone);
        }
        match held.state_at(now) {
            State::Waiting => Ok(Polled::Waiting {
                ends: held.ends,
                left_s: seconds_left(held.ends, now),
                again_s: self.limits.again_s,
            }),
            State::Denied => Ok(Polled::Denied),
            State::Approved => self.fetch(id, &held, stands),
            State::Fetched | State::SignedIn | State::Ended => Ok(Polled::Gone),
        }
    }

    /// Hands the approval of `held` to the one poll that moves it to fetched.
    fn fetch(&self, id: &str, held: &Held, stands: &dyn Stands) -> Result<Polled, PairingError> {
        let (Some(by), Some(device)) = (&held.approved_by, &held.device) else {
            return Err(PairingError::Unavailable(UNREADABLE.to_owned()));
        };
        let standing = stands.stands(&by.person, by.session.as_deref())?;
        // Asking may have taken long: an approval is not handed out after the end.
        let now = (self.clock)();
        let moved = self.change(id, |held| {
            if held.state_at(now) != State::Approved {
                return None;
            }
            held.state = if standing {
                State::Fetched
            } else {
                State::Denied
            };
            Some(())
        })?;
        if moved.is_none() {
            // Another request got there first.
            let denied = self
                .read(id, now)?
                .is_some_and(|held| held.state == State::Denied);
            return Ok(if denied { Polled::Denied } else { Polled::Gone });
        }
        if !standing {
            return Ok(Polled::Denied);
        }
        let direction = if held.offered_by.is_some() {
            OFFERED
        } else {
            ASKED
        };
        let step = Factor {
            method: methods::APPROVED.to_owned(),
            provider: Some(direction.to_owned()),
            person: Some(by.person.clone()),
        };
        let signed_in = SignedIn::new(by.person.clone(), vec![step])
            .name(device.clone())
            .marks(Marks::default().origin(device.clone()));
        Ok(Polled::Approved(Approved {
            person: by.person.clone(),
            by_session: by.session.clone(),
            device: device.clone(),
            signed_in,
        }))
    }

    /// The host says it issued `session` for the device that fetched, so the approver's page
    /// may say it is done. `false` when this token's request has no fetched approval.
    ///
    /// # Errors
    ///
    /// [`PairingError::Unavailable`] when the table cannot be read or written.
    pub fn signed_in(&self, token: &str, session: &str) -> Result<bool, PairingError> {
        let Some((id, token)) = parts(token) else {
            return Ok(false);
        };
        let now = (self.clock)();
        // Also past `ends`: what was fetched just before it did happen.
        let changed = self.change(id, |held| {
            if held.state != State::Fetched
                || held.made_ahead(now)
                || !opens(held.token.as_ref(), token, TOKEN_DOMAIN)
            {
                return None;
            }
            held.state = State::SignedIn;
            held.session = Some(session.to_owned());
            Some(())
        })?;
        Ok(changed.is_some())
    }

    /// The device gives up. `false` when there is nothing left to give up: the request is
    /// unknown, over, denied or already fetched.
    ///
    /// # Errors
    ///
    /// [`PairingError::Unavailable`] when the table cannot be read or written.
    pub fn cancel(&self, token: &str) -> Result<bool, PairingError> {
        let Some((id, token)) = parts(token) else {
            return Ok(false);
        };
        let now = (self.clock)();
        let changed = self.change(id, |held| {
            if !matches!(held.state_at(now), State::Waiting | State::Approved)
                || !opens(held.token.as_ref(), token, TOKEN_DOMAIN)
            {
                return None;
            }
            held.state = State::Ended;
            Some(())
        })?;
        Ok(changed.is_some())
    }

    /// Looks up the request a typed code stands for, and approves nothing. It writes (who
    /// looked, a wrong code), so a host checks the request's origin as it does for
    /// [`approve`](Self::approve). Case, spaces and dashes are ignored, I and L read as 1 and O
    /// as 0. The newest 4 requests one person looked at are not pushed out. `from` is the
    /// address of the person typing; wrong codes are counted against it and against the person.
    /// Reads the whole table.
    ///
    /// A request somebody else approved or denied is [`Lookup::NotFound`], and so is one the
    /// table holds and cannot read, which a new code replaces. A table that fails whole is
    /// [`PairingError::Unavailable`], and the try is not counted.
    ///
    /// # Errors
    ///
    /// [`PairingError::Refused`] when `by` names nobody, and [`PairingError::Unavailable`]
    /// when the table cannot be read or written.
    pub fn find(
        &self,
        by: &Approver<'_>,
        from: Option<IpAddr>,
        code: &str,
    ) -> Result<Lookup, PairingError> {
        let person = person_of(by)?;
        let attempt = match self.wrong.begin_code(person, from) {
            Ok(attempt) => attempt,
            Err(refused) => {
                return Ok(Lookup::Refused {
                    clears_in: refused.clears_in,
                });
            }
        };
        match self.look(person, code) {
            Ok(Some(request)) => {
                self.wrong.succeeded(attempt);
                Ok(Lookup::Found(request))
            }
            // Dropped, the attempt stays counted.
            Ok(None) => Ok(Lookup::NotFound),
            Err(error) => {
                self.wrong.not_judged(attempt);
                Err(error)
            }
        }
    }

    fn look(&self, person: &str, typed: &str) -> Result<Option<Request>, PairingError> {
        let Some(code) = normal_code(typed) else {
            return Ok(None);
        };
        let digest = secret::hash(&code, Some(CODE_DOMAIN));
        let now = (self.clock)();
        let its = |held: &Held| {
            held.code
                .as_deref()
                .is_some_and(|held| secret::same(held, &digest))
        };
        let snapshot = self.table.load().map_err(table_error)?;
        let found = snapshot
            .records
            .iter()
            .find(|record| record.held.as_ref().is_some_and(its));
        // A request held and not read can never be approved, so its code is as good as wrong:
        // answered otherwise, one such record would leave every wrong code uncounted.
        let Some(record) = found else {
            return Ok(None);
        };
        self.change(&record.key, |held| {
            let mine = held
                .approved_by
                .as_ref()
                .is_some_and(|by| by.person == person);
            let shown = match held.state_at(now) {
                State::Waiting => true,
                State::Ended => false,
                _ => mine,
            };
            if !shown || held.over(now) || !its(held) {
                return None;
            }
            held.looked_by = Some(person.to_owned());
            Some(held.shown(&record.key, Some(Code(code.clone())), now))
        })
    }

    /// What became of the request `id`, also of one approved. `None` when it is unknown, is
    /// somebody else's offer, or is a device's own request whose code `by` was not the last to
    /// type ([`find`](Self::find)): the id alone opens nothing.
    ///
    /// # Errors
    ///
    /// [`PairingError::Refused`] when `by` names nobody, and [`PairingError::Unavailable`]
    /// when the table cannot be read.
    pub fn request(&self, by: &Approver<'_>, id: &str) -> Result<Option<Request>, PairingError> {
        let person = person_of(by)?;
        if !is_id(id) {
            return Ok(None);
        }
        let now = (self.clock)();
        let Some(held) = self.read(id, now)? else {
            return Ok(None);
        };
        if !held.is_for(person) {
            return Ok(None);
        }
        Ok(Some(held.shown(id, None, now)))
    }

    /// Signs the device of `request` in as `by`. `false` when the request no longer waits, is
    /// somebody else's offer, is a device's own whose code `by` was not the last to type, or is
    /// not the device `request` shows. Somebody who typed the code since takes it over, until
    /// `by` types it again.
    ///
    /// # Errors
    ///
    /// [`PairingError::Refused`] when `by` may not approve (a program's session, or one made
    /// by pairing that [`PairingLimits::approvers`] leaves out), and
    /// [`PairingError::Unavailable`] when the table cannot be read or written.
    pub fn approve(&self, by: &Approver<'_>, request: &Request) -> Result<bool, PairingError> {
        let by = self.may_approve(by)?;
        if !is_id(&request.id) {
            return Ok(false);
        }
        let now = (self.clock)();
        let changed = self.change(&request.id, |held| {
            if held.state_at(now) != State::Waiting
                || !held.is_for(&by.person)
                || held.device.as_deref() != Some(request.device.as_str())
                || held.address != request.address
            {
                return None;
            }
            held.approved_by = Some(by.clone());
            held.state = State::Approved;
            Some(())
        })?;
        Ok(changed.is_some())
    }

    /// Refuses the request, also takes back an approval of one's own that was not fetched.
    /// `false` when it is past that, is not `by`'s to answer (as for
    /// [`approve`](Self::approve)), or is not the device `request` shows.
    ///
    /// # Errors
    ///
    /// As [`approve`](Self::approve).
    pub fn deny(&self, by: &Approver<'_>, request: &Request) -> Result<bool, PairingError> {
        let by = self.may_approve(by)?;
        if !is_id(&request.id) {
            return Ok(false);
        }
        let now = (self.clock)();
        let changed = self.change(&request.id, |held| {
            if !matches!(held.state_at(now), State::Waiting | State::Approved)
                || !held.is_for(&by.person)
                || held.device.as_deref().unwrap_or_default() != request.device
                || held.address != request.address
            {
                return None;
            }
            held.approved_by = Some(by.clone());
            held.state = State::Denied;
            Some(())
        })?;
        Ok(changed.is_some())
    }

    /// Removes the requests that ended and the counts of wrong codes that no longer count, in
    /// one `Table::remove_where` write, and answers how many records went. A record from ahead
    /// of the clock goes only when it is more than a day ahead.
    ///
    /// # Errors
    ///
    /// [`PairingError::Unavailable`] when the table cannot be read or written.
    pub fn sweep(&self) -> Result<usize, PairingError> {
        let now = (self.clock)();
        self.table
            .remove_where(&mut |record| self.spent(record, now))
            .map_err(table_error)
    }

    /// Whether `record` counts for nothing any more: a request that ended, or wrong codes all
    /// past the window.
    fn spent(&self, record: &PairingRecord, now: i64) -> bool {
        let window = i64::try_from(self.limits.window_s).unwrap_or(i64::MAX);
        let since = now.saturating_sub(window);
        record.held.as_ref().is_some_and(|held| held.removable(now))
            || record
                .tries
                .as_ref()
                .is_some_and(|tries| tries.all_before(since))
    }

    /// The request held under `id`, unless it is from the future.
    fn read(&self, id: &str, now: i64) -> Result<Option<Held>, PairingError> {
        let record = self.table.get(id).map_err(table_error)?;
        Ok(record
            .and_then(|record| record.held)
            .filter(|held| !held.made_ahead(now)))
    }

    /// Changes the request held under `id` in one atomic write: `change` answers what to
    /// return when what it left is to be written, `None` to write nothing.
    fn change<R>(
        &self,
        id: &str,
        mut change: impl FnMut(&mut Held) -> Option<R>,
    ) -> Result<Option<R>, PairingError> {
        let mut answer = None;
        self.table
            .update_one(id, &mut |current| {
                answer = None;
                let Some(mut held) = current.and_then(|record| record.held.clone()) else {
                    return Ok(None);
                };
                answer = change(&mut held);
                Ok(answer
                    .is_some()
                    .then(|| PairingRecord::request(id.to_owned(), held)))
            })
            .map_err(table_error)?;
        Ok(answer)
    }

    /// `by` as the one who offers or approves, when they may.
    fn may_approve(&self, by: &Approver<'_>) -> Result<By, PairingError> {
        let person = person_of(by)?.to_owned();
        let Approver::Session(session) = by else {
            return Ok(By {
                person,
                session: None,
            });
        };
        let mut paired = session
            .steps()
            .iter()
            .filter(|step| step.method == methods::APPROVED)
            .peekable();
        let allowed = !session.program()
            && (paired.peek().is_none()
                || match self.limits.approvers {
                    Approvers::Never => false,
                    Approvers::Offered => {
                        paired.all(|step| step.provider.as_deref() == Some(OFFERED))
                    }
                    Approvers::Any => true,
                });
        if !allowed {
            return Err(PairingError::Refused(
                "this session may not sign another device in".to_owned(),
            ));
        }
        Ok(By {
            person,
            session: Some(session.id().to_owned()),
        })
    }
}

/// The address of the page a person approves on, carrying `code` in its fragment, which no
/// server or proxy is sent. `page` is the application's own address, path and query included;
/// one with a fragment keeps it, and `code` joins it.
pub fn link(page: &str, code: &str) -> String {
    in_fragment(page, "code", code)
}

/// What the QR code of an offer holds: `page` carrying the text of [`Pairings::offer`] in its
/// fragment, by the rules of [`link`]. The link is a secret until the offer ends.
pub fn offer_link(page: &str, offer: &str) -> String {
    in_fragment(page, "offer", offer)
}

fn in_fragment(page: &str, name: &str, value: &str) -> String {
    let joint = match page.split_once('#') {
        None => "#",
        Some((_, fragment)) if fragment.is_empty() || fragment.ends_with(['?', '&']) => "",
        Some((_, fragment)) if fragment.contains('?') => "&",
        Some(_) => "?",
    };
    format!("{page}{joint}{name}={value}")
}

/// Whole seconds from `now` to `ends`; none once it is past.
fn seconds_left(ends: i64, now: i64) -> u64 {
    u64::try_from(ends.saturating_sub(now)).unwrap_or(0)
}

fn person_of<'a>(by: &Approver<'a>) -> Result<&'a str, PairingError> {
    let person = match by {
        Approver::Session(session) => session.person(),
        Approver::Person(person) => person,
    };
    if person.is_empty() || person.contains('\0') {
        return Err(PairingError::Refused(
            "a person is not empty and holds no NUL character".to_owned(),
        ));
    }
    Ok(person)
}

fn check_name(name: &str) -> Result<(), PairingError> {
    // These reorder or break the text around the name, or hide text in it.
    let forbidden = |c: char| {
        c.is_control()
            || matches!(
                c,
                '\u{061c}' | '\u{200e}' | '\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}'
                    | '\u{2028}' | '\u{2029}' | '\u{e0000}'..='\u{e007f}'
            )
    };
    if name.chars().all(shows_nothing)
        || name.chars().count() > MAX_NAME_CHARS
        || name.chars().any(forbidden)
    {
        return Err(PairingError::Refused(
            "a device's name is 1 to 64 characters that show something, none a control, \
             bidirectional, line-separator or tag one"
                .to_owned(),
        ));
    }
    Ok(())
}

/// Whether `c` is white space, a filler, a joiner or a selector: nothing on its own.
fn shows_nothing(c: char) -> bool {
    c.is_whitespace()
        || matches!(
            c,
            '\u{00ad}'
                | '\u{034f}'
                | '\u{115f}'
                | '\u{1160}'
                | '\u{17b4}'
                | '\u{17b5}'
                | '\u{180b}'..='\u{180f}'
                | '\u{200b}'..='\u{200f}'
                | '\u{2060}'..='\u{2064}'
                | '\u{2800}'
                | '\u{3164}'
                | '\u{fe00}'..='\u{fe0f}'
                | '\u{feff}'
                | '\u{ffa0}'
        )
}

/// The record's key and the secret of a token or offer.
fn parts(text: &str) -> Option<(&str, &str)> {
    if text.len() > MAX_TEXT_BYTES {
        return None;
    }
    let (id, secret) = text.split_once('.')?;
    (is_id(id) && !secret.is_empty()).then_some((id, secret))
}

/// Whether `key` names a request, as [`secret::identifier`] makes it.
fn is_id(key: &str) -> bool {
    key.len() == 32 && key.bytes().all(|byte| byte.is_ascii_hexdigit())
}

/// Whether `secret` is the one `digest` was kept of, compared in constant time.
fn opens(digest: Option<&String>, secret: &str, domain: &str) -> bool {
    digest.is_some_and(|digest| secret::same(digest, &secret::hash(secret, Some(domain))))
}

fn draw_code(length: u32) -> Result<String, SourceError> {
    let mut bytes = vec![0u8; usize::try_from(length).unwrap_or(usize::MAX)];
    getrandom::fill(&mut bytes)
        .map_err(|_| SourceError::unavailable("no random source for a code"))?;
    // 256 is eight times 32, so every character is as likely.
    Ok(bytes
        .iter()
        .map(|byte| char::from(CODE_ALPHABET[usize::from(byte & 31)]))
        .collect())
}

/// The code a person typed, as it was drawn; `None` for what no code is.
fn normal_code(typed: &str) -> Option<String> {
    if typed.len() > MAX_TEXT_BYTES {
        return None;
    }
    let mut code = String::with_capacity(typed.len());
    for c in typed.chars() {
        if c.is_whitespace() || matches!(c, '-' | '\u{2010}'..='\u{2015}' | '\u{2212}') {
            continue;
        }
        let c = match c.to_ascii_uppercase() {
            'I' | 'L' => '1',
            'O' => '0',
            c => c,
        };
        let drawn = u8::try_from(c).is_ok_and(|byte| CODE_ALPHABET.contains(&byte));
        if !drawn {
            return None;
        }
        code.push(c);
    }
    Some(code)
}

#[cfg(test)]
mod tests;
