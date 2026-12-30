//! How each sign-in stands, kept where every gateway reads it.
//!
//! One sealed document per sign-in. The gateway whose link carries it writes the document at each change; a change is
//! told to this gateway's connections through [`Moved`](super::Moved) and to the other gateways' through a relay
//! stream, neither of which says anything but that there is something new to read.

use std::io;
use std::sync::Arc;

use ai6::UnexAccountSignInLimits;
use ai6::directorates::registry::factors::FactorChange;
use ai6::wire::link::{decode, encode};
use ai6::wire::sign_in::{SignInStage, SignInState};
use serde::{Deserialize, Serialize};

use super::rights::Right;
use crate::Gateway;
use crate::relay::{Relay, RelayError, unix_now};

/// The family of the documents.
pub(super) const FAMILY: &str = "account-sign-in";

const NOT_TAKEN: &str =
    "The Station did not take the sign-in up in time, so it did not start. Try again.";

pub(super) const LOST: &str = "The link to the Station ended before the sign-in did. If the account is not in its \
                               pool, nothing was kept.";

/// The document of a sign-in. It has no `Debug`: its state names the page and the one-time code.
#[derive(Clone, Serialize, Deserialize)]
pub(super) struct Held {
    /// The ID of the person who started it, and the only one told of it.
    pub(super) by: String,
    /// The Station it runs at.
    pub(super) station: String,
    /// What it takes, which its person must hold until it ends.
    pub(super) rights: Vec<Right>,
    /// The gateway whose link carries it; none until one took it up.
    pub(super) gateway: Option<String>,
    /// When it was started, as Unix seconds.
    pub(super) since: f64,
    /// When it ended, as Unix seconds.
    pub(super) ended: Option<f64>,
    /// The [`SignInState`], in its wire form.
    #[serde(with = "crate::relay::frame_text")]
    state: Vec<u8>,
}

impl Held {
    pub(super) fn new(by: String, rights: Vec<Right>, state: &SignInState) -> Self {
        Self {
            by,
            station: state.station.clone(),
            rights,
            gateway: None,
            since: unix_now(),
            ended: None,
            state: encode(state).unwrap_or_default(),
        }
    }

    fn state(&self) -> Option<SignInState> {
        decode(&self.state)
    }

    fn set(&mut self, state: &SignInState) {
        self.state = encode(state).unwrap_or_default();
        if state.ended() {
            self.ended = Some(unix_now());
        }
    }
}

/// The relay stream that says the sign-in `id` changed.
pub(super) fn stream(id: &str) -> String {
    format!("{FAMILY}:{id}")
}

fn read(text: &str) -> Option<Held> {
    serde_json::from_str(text).ok()
}

fn write(held: &Held) -> io::Result<FactorChange> {
    serde_json::to_string(held)
        .map(FactorChange::Put)
        .map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error))
}

/// The documents, as this gateway reads and writes them. Every method asks the Registry, so none is called on the
/// runtime.
#[derive(Clone)]
pub(super) struct Shelf {
    relay: Arc<Relay>,
    moved: Arc<super::Moved>,
}

impl Shelf {
    /// `None` for a gateway with no Registry.
    pub(super) fn of(gateway: &Gateway) -> Option<Self> {
        Some(Self {
            relay: gateway.relay.clone()?,
            moved: Arc::clone(&gateway.account_sign_ins),
        })
    }

    fn limits(&self) -> UnexAccountSignInLimits {
        self.relay.limits().account_sign_ins.clone()
    }

    fn tell(&self, id: &str, revision: u64) {
        // Nobody listening is no failure.
        let _ = self.moved.0.send(id.to_owned());
        self.relay.publish(&stream(id), revision, Vec::new());
    }

    /// How `held` stands: as its document says, or failed when what would have written the next word of it is gone.
    fn standing(&self, held: &Held) -> Result<Option<SignInState>, RelayError> {
        let Some(mut state) = held.state() else {
            return Ok(None);
        };
        if state.ended() {
            return Ok(Some(state));
        }
        let limits = self.limits();
        let slack = limits.take_wait.0.as_secs_f64();
        let why = match &held.gateway {
            None => (unix_now() > held.since + slack).then_some(NOT_TAKEN),
            // The time limit is the Station's to keep; past it and some more, no word is coming.
            Some(_) if state.revision > 0 && unix_now() > state.ends + slack => Some(LOST),
            Some(gateway) => {
                (!self.relay.is_up(gateway) && !self.relay.up_in_registry(gateway)?).then_some(LOST)
            }
        };
        if let Some(why) = why {
            state.end(SignInStage::Failed {
                reason: why.to_owned(),
            });
        }
        Ok(Some(state))
    }

    /// The sign-in `id` and how it stands.
    pub(super) fn get(&self, id: &str) -> Result<Option<(Held, SignInState)>, RelayError> {
        let Some(held) = self.relay.doc_get(FAMILY, id)?.as_deref().and_then(read) else {
            return Ok(None);
        };
        Ok(self.standing(&held)?.map(|state| (held, state)))
    }

    /// The sign-ins of the person `by`. What ended longer ago than it is kept is cleared, whoever started it.
    pub(super) fn of_person(&self, by: &str) -> Result<Vec<SignInState>, RelayError> {
        let kept = self.limits().kept.0.as_secs_f64();
        let mut own = Vec::new();
        for (id, text) in self.relay.doc_list(FAMILY)? {
            let Some(held) = read(&text) else {
                continue;
            };
            let Some(state) = self.standing(&held)? else {
                continue;
            };
            let over = held.ended.or_else(|| {
                // What reads as failed has no time of its end: the latest it can have had stands in.
                state.ended().then(|| held.since.max(state.ends))
            });
            if over.is_some_and(|over| unix_now() > over + kept) {
                self.remove(&id)?;
            } else if held.by == by {
                own.push(state);
            }
        }
        Ok(own)
    }

    pub(super) fn put(&self, id: &str, held: &Held) -> Result<(), RelayError> {
        self.relay.doc_update(FAMILY, id, &mut |_| write(held))
    }

    pub(super) fn remove(&self, id: &str) -> Result<(), RelayError> {
        self.relay.unpublish(&stream(id));
        self.relay
            .doc_update(FAMILY, id, &mut |_| Ok(FactorChange::Remove))
    }

    /// Takes the sign-in up for this gateway's link; `None` when it is over, or was taken up, or waited too long.
    pub(super) fn take_up(&self, id: &str) -> Result<Option<Held>, RelayError> {
        let wait = self.limits().take_wait.0.as_secs_f64();
        let mut taken = None;
        self.relay.doc_update(FAMILY, id, &mut |text| {
            taken = None;
            let Some(mut held) = text.and_then(read) else {
                return Ok(FactorChange::Keep);
            };
            if held.gateway.is_some() || held.ended.is_some() || unix_now() > held.since + wait {
                return Ok(FactorChange::Keep);
            }
            held.gateway = Some(self.relay.instance().to_owned());
            let change = write(&held)?;
            taken = Some(held);
            Ok(change)
        })?;
        Ok(taken)
    }

    /// Writes how the sign-in stands, unless the document says something as new.
    pub(super) fn show(&self, state: &SignInState) -> Result<(), RelayError> {
        self.relay.doc_update(FAMILY, &state.id, &mut |text| {
            let Some(mut held) = text.and_then(read) else {
                return Ok(FactorChange::Keep);
            };
            let newer = held
                .state()
                .is_none_or(|known| !known.ended() && known.revision < state.revision);
            if !newer {
                return Ok(FactorChange::Keep);
            }
            held.set(state);
            write(&held)
        })?;
        self.tell(&state.id, state.revision);
        Ok(())
    }

    /// Ends the sign-in as failed for `why`, unless it ended.
    pub(super) fn fail(&self, id: &str, why: &str) -> Result<(), RelayError> {
        let mut revision = None;
        self.relay.doc_update(FAMILY, id, &mut |text| {
            revision = None;
            let Some((mut held, mut state)) = text
                .and_then(read)
                .and_then(|held| held.state().map(|state| (held, state)))
            else {
                return Ok(FactorChange::Keep);
            };
            if state.ended() {
                return Ok(FactorChange::Keep);
            }
            state.end(SignInStage::Failed {
                reason: why.to_owned(),
            });
            held.set(&state);
            revision = Some(state.revision);
            write(&held)
        })?;
        if let Some(revision) = revision {
            self.tell(id, revision);
        }
        Ok(())
    }
}
