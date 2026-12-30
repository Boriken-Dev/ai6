//! Signing in to a pool account from a person's screen: this gateway's part of it.
//!
//! The sign-in runs on a Station (`ai6::wire::sign_in` has the messages). A person starts one over `GET
//! /v1/socket/sign-in` or a `sign-in/1` stream of their link, at any gateway; the gateway the Station is linked to takes
//! it up ([`station`]), keeps how it stands as a sealed document ([`held`]) and carries what the person says. So a
//! person whose connection drops comes back to it at whichever gateway, and it goes on meanwhile, until it ends or they
//! have been away longer than `[unex.account_sign_ins] away`.
//!
//! What a person types travels in sealed mail alone and is in no document. The page to open and its one-time code are in
//! the document until the sign-in ends, and only the person who started it is told them.

use std::time::Duration;

use tokio::sync::broadcast;

use crate::ApiError;

mod held;
mod offers;
mod person;
mod rights;
mod start;
mod station;

pub(crate) use offers::services;
pub(crate) use person::{converse, message_limit, socket};
pub(crate) use station::{KINDS, Said, hold, post};

/// Tells this gateway's connections that a sign-in stands otherwise than it did, by its ID.
pub(crate) struct Moved(broadcast::Sender<String>);

impl Default for Moved {
    fn default() -> Self {
        // A connection that falls behind reads the document again, so nothing is lost with the oldest.
        Self(broadcast::channel(256).0)
    }
}

/// Why a person is not given what they asked for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Refusal {
    /// The word for a program, of those `SignInTold::Refused` lists.
    code: &'static str,
    /// Why, for people.
    message: String,
}

impl Refusal {
    fn new(code: &'static str, message: impl Into<String>) -> Self {
        Self {
            code,
            message: message.into(),
        }
    }

    fn unavailable() -> Self {
        Self::new(
            "unavailable",
            "The gateway cannot reach its Registry or its records now.",
        )
    }
}

impl From<ApiError> for Refusal {
    fn from(error: ApiError) -> Self {
        match error.status.as_u16() {
            401 => Self::new("unauthorized", "Your sign-in has ended."),
            403 => Self::new("forbidden", "You may not do that."),
            404 => Self::new("not_found", "That is not there."),
            400 => Self::new("bad_request", error.message.into_owned()),
            _ => Self::unavailable(),
        }
    }
}

/// How often a connected person's gateway says they are there, for a sign-in that ends once they have been away for
/// `away`: often enough that two notes may be lost.
fn here_every(away: Option<Duration>) -> Option<Duration> {
    away.map(|away| (away / 3).max(Duration::from_millis(50)))
}

#[cfg(test)]
mod tests;
