//! What a host answers a sign-in with: one shape for the first question and for every step,
//! so one client reads every host.

use std::fmt;

use coqui_access::Offer;
use coqui_access::guatiao::{FromValue, Schema, ToValue, Value};

use crate::{Offered, Refusal};

/// What a host answers to the first question of a sign-in and to every step of it.
///
/// In any format it is a map tagged by `kind`: `done`, `more` or `refused`. A host keeps its
/// routes, its status codes and its wire format. `Debug` shows no token and none of the
/// host's data.
#[derive(Clone, PartialEq, ToValue, FromValue, Schema)]
#[map(crate = coqui_access::guatiao, tag = "kind", rename_all = "snake_case")]
pub enum SignInReply {
    /// Signed in; also the answer to the first question when somebody already is.
    Done {
        /// What the host sends with it, such as its own session or a ticket, handed to the
        /// client as it is. Any value; left out when there is none, and a null reads as none.
        data: Option<Value>,
    },
    /// The sign-in goes on with what is offered. The first step is offered with `next` false;
    /// a sign-in that waits, with `next` true and `ends_in_s`.
    More {
        /// What may be used now; its fields stand beside `kind`.
        #[map(flatten)]
        offered: Offered,
        /// The waiting sign-in, for the client to send with the next step. Left out by a host
        /// that keeps it otherwise, as in a cookie, and while no sign-in waits.
        token: Option<String>,
    },
    /// A step, or the first question, was not accepted or cannot be answered now.
    Refused {
        /// Why: a word a program compares, one of [`Refusal`]'s or the host's own.
        reason: String,
        /// The waiting sign-in went with it: the next step begins again.
        #[map(default)]
        ended: bool,
        /// Seconds to wait before trying again; left out when there is no wait to say.
        again_in_s: Option<u64>,
    },
}

impl SignInReply {
    /// Signed in, with nothing of the host's own.
    pub const fn done() -> Self {
        Self::Done { data: None }
    }

    /// Signed in, with what the host sends beside it.
    pub const fn done_with(data: Value) -> Self {
        Self::Done { data: Some(data) }
    }

    /// The sign-in goes on with `offered`, with no token: the first step, or a host that keeps
    /// the waiting sign-in itself.
    pub const fn more(offered: Offered) -> Self {
        Self::More {
            offered,
            token: None,
        }
    }

    /// A sign-in that waits, from the parts of `Next::More` of `coqui-access-kit`: its `token`,
    /// the `offers` that `usable` accepts, and `ends` with `now` in Unix seconds, as
    /// [`Offered::next`] reads them.
    pub fn waiting(
        token: impl Into<String>,
        offers: &[Offer],
        ends: i64,
        now: i64,
        usable: impl Fn(&Offer) -> bool,
    ) -> Self {
        Self::More {
            offered: Offered::next(offers, ends, now, usable),
            token: Some(token.into()),
        }
    }

    /// Refused for a [`Refusal`], with no wait. [`Refusal::Ended`] says the waiting sign-in
    /// went; for any other word [`refused_with`](Self::refused_with) says it.
    pub fn refused(refusal: Refusal) -> Self {
        Self::refused_with(refusal.as_str(), refusal == Refusal::Ended, None)
    }

    /// Refused for `reason`, a [`Refusal`]'s word or the host's own; `ended` when the waiting
    /// sign-in went with it, `again_in_s` the seconds to wait.
    pub fn refused_with(reason: impl Into<String>, ended: bool, again_in_s: Option<u64>) -> Self {
        Self::Refused {
            reason: reason.into(),
            ended,
            again_in_s,
        }
    }
}

impl fmt::Debug for SignInReply {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Done { data: _ } => formatter.debug_struct("Done").finish_non_exhaustive(),
            Self::More { offered, token: _ } => formatter
                .debug_struct("More")
                .field("offered", offered)
                .finish_non_exhaustive(),
            Self::Refused {
                reason,
                ended,
                again_in_s,
            } => formatter
                .debug_struct("Refused")
                .field("reason", reason)
                .field("ended", ended)
                .field("again_in_s", again_in_s)
                .finish(),
        }
    }
}

/// What a host answers to a request for a passkey challenge. A request it refuses is answered
/// with [`SignInReply::Refused`] instead, which has a `kind`; this has none.
///
/// `Debug` shows neither field.
#[derive(Clone, PartialEq, Eq, ToValue, FromValue, Schema)]
#[map(crate = coqui_access::guatiao)]
#[non_exhaustive]
pub struct PasskeyChallenge {
    /// WebAuthn's request options as the provider gave them (`Challenge::options`): JSON text,
    /// handed through whole and unread.
    pub options: String,
    /// What the host wants sent back with the browser's answer.
    pub handle: Option<String>,
}

impl PasskeyChallenge {
    /// The challenge with these `options` and no handle.
    pub fn new(options: impl Into<String>) -> Self {
        Self {
            options: options.into(),
            handle: None,
        }
    }

    /// With what the host wants sent back.
    #[must_use]
    pub fn handle(mut self, handle: impl Into<String>) -> Self {
        self.handle = Some(handle.into());
        self
    }
}

impl fmt::Debug for PasskeyChallenge {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("PasskeyChallenge")
            .finish_non_exhaustive()
    }
}
