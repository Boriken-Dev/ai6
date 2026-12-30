// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Requests for a person's decision on a repair of a Station's host, kept in the Registry so the
//! Station that asked, the gateway a person decides through and the Station that acts all read the
//! same answer.
//!
//! A request is not a Mission's approval: it names a Station, a verb and the SHA-256 of the
//! arguments it was asked with. A decision covers exactly those arguments and is used once; a
//! request nobody decided, or decided and nobody took, lapses at `expires_at`. Requests stay as
//! the record of what was asked and decided.

use std::fmt;
use std::io;

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use super::factors::{FactorChange, FactorStore};
use super::newer::{self, Kind};

/// The family the requests are kept in; each key is a request's ID.
const FAMILY: &str = "repair_requests";

/// Where a request stands.
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[derive(guatiao::ToValue, guatiao::FromValue, guatiao::Schema)]
#[map(rename_all = "snake_case")]
pub enum RepairState {
    /// Waiting for a person.
    Pending,
    /// A person approved it; nobody has taken it yet.
    Approved,
    /// A person refused it.
    Denied,
    /// The approved repair was taken: an approval is used once.
    Taken,
    /// Nobody decided it, or nobody took it, before it lapsed.
    Lapsed,
}

impl fmt::Display for RepairState {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&ai6_diptel::word_of(self))
    }
}

/// A request for a person's decision on one repair of one Station's host.
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RepairRequest {
    /// The request's ID.
    pub id: String,
    /// The Station whose host it is for.
    pub station: String,
    /// What it does: `install`, `rollback`, `power`, `account` or any other verb a profile holds
    /// for a decision.
    pub verb: String,
    /// The arguments the repair is asked with (a release, the manifest's SHA-256).
    pub args: Vec<String>,
    /// SHA-256 of the verb and arguments; a decision is for exactly this.
    pub args_sha256: String,
    /// Who asked: `charge:m`, or `person:<id>`.
    pub asked_by: String,
    /// Why, in the asker's words.
    pub reason: String,
    /// When it was asked, as Unix seconds.
    pub asked_at: f64,
    /// When it lapses if not decided and taken, as Unix seconds.
    pub expires_at: f64,
    /// Where it stood when last written; [`RepairRequest::state_at`] says where it stands now.
    pub state: RepairState,
    /// Who decided it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub decided_by: Option<String>,
    /// When it was decided, as Unix seconds.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub decided_at: Option<f64>,
    /// What the person said with the decision.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub decision_note: Option<String>,
    /// What the approver is shown of what the request changes, read from the host when the request
    /// was filed: for an install, the manifest's release, its SHA-256 and every file with its own.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub summary: Option<String>,
}

impl RepairRequest {
    /// A pending request that stands from second 0 to second 0: [`RepairRequest::at`] sets when.
    #[must_use]
    pub fn ask(
        id: impl Into<String>,
        station: impl Into<String>,
        verb: impl Into<String>,
        args: Vec<String>,
        asked_by: impl Into<String>,
        reason: impl Into<String>,
    ) -> Self {
        let (station, verb) = (station.into(), verb.into());
        Self {
            id: id.into(),
            args_sha256: Self::digest(&station, &verb, &args),
            station,
            verb,
            args,
            asked_by: asked_by.into(),
            reason: reason.into(),
            asked_at: 0.0,
            expires_at: 0.0,
            state: RepairState::Pending,
            decided_by: None,
            decided_at: None,
            decision_note: None,
            summary: None,
        }
    }

    /// The request with what the approver is shown of what it changes.
    #[must_use]
    pub fn summarised(mut self, summary: impl Into<String>) -> Self {
        self.summary = Some(summary.into());
        self
    }

    /// The request asked at `now`, lapsing after `life` seconds.
    #[must_use]
    pub fn at(mut self, now: f64, life: f64) -> Self {
        self.asked_at = now;
        self.expires_at = now + life;
        self
    }

    /// SHA-256 of `station`, `verb` and `args`, each preceded by its length in eight bytes, so an
    /// argument that holds a NUL or looks like the next one never reads as another list; as
    /// lowercase hex.
    #[must_use]
    pub fn digest(station: &str, verb: &str, args: &[String]) -> String {
        let mut hash = Sha256::new();
        let mut part = |bytes: &[u8]| {
            hash.update((bytes.len() as u64).to_be_bytes());
            hash.update(bytes);
        };
        part(station.as_bytes());
        part(verb.as_bytes());
        part(&(args.len() as u64).to_be_bytes());
        for argument in args {
            part(argument.as_bytes());
        }
        data_encoding::HEXLOWER.encode(&hash.finalize())
    }

    /// Where the request stands at `now`: a pending or approved one past its end has lapsed.
    #[must_use]
    pub fn state_at(&self, now: f64) -> RepairState {
        match self.state {
            RepairState::Pending | RepairState::Approved if now >= self.expires_at => {
                RepairState::Lapsed
            }
            state => state,
        }
    }
}

/// What deciding a request came to.
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq)]
pub enum Decided {
    /// The decision was written; the request as it now stands.
    Done(Box<RepairRequest>),
    /// No such request.
    Unknown,
    /// It was not waiting: it stood in this state.
    Closed(RepairState),
    /// The decider is who asked: nobody approves their own request.
    OwnRequest,
}

/// What taking an approved repair came to.
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq)]
pub enum Taken {
    /// The approval was used; the request as it now stands. It cannot be used again.
    Done(Box<RepairRequest>),
    /// No such request.
    Unknown,
    /// It was not approved, or no longer is: it stood in this state.
    NotApproved(RepairState),
    /// It was approved for other arguments than the ones now asked.
    OtherArguments,
    /// It is for another Station's host.
    OtherStation,
}

/// The requests for a person's decision the Registry keeps.
pub trait RepairRequestStore: FactorStore {
    /// Files `request` as pending; whether it was filed (an ID already used is kept as it was).
    ///
    /// # Errors
    ///
    /// `InvalidInput` for an empty verb, Station or asker, or an ID the Registry does not take;
    /// the store's own errors.
    fn put_repair_request(&self, request: &RepairRequest) -> io::Result<bool> {
        super::store::validate_station_id(&request.station)?;
        if request.verb.trim().is_empty() || request.asked_by.trim().is_empty() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "a repair request names its verb and who asked",
            ));
        }
        let text = serde_json::to_string(request).map_err(io::Error::other)?;
        let mut made = false;
        self.factor_update(FAMILY, &request.id, &mut |held| {
            made = held.is_none();
            Ok(if made {
                FactorChange::Put(text.clone())
            } else {
                FactorChange::Keep
            })
        })?;
        Ok(made)
    }

    /// The request `id`.
    ///
    /// # Errors
    ///
    /// `InvalidData` for a document this Registry did not write; the store's own errors.
    fn repair_request(&self, id: &str) -> io::Result<Option<RepairRequest>> {
        self.factor_get(FAMILY, id)?
            .map(|text| decode(&text))
            .transpose()
    }

    /// Every request, oldest first; one that cannot be read is left out and named in the log.
    ///
    /// # Errors
    ///
    /// The store's own errors.
    fn repair_requests(&self) -> io::Result<Vec<RepairRequest>> {
        let mut found = self
            .factor_documents(FAMILY)?
            .into_iter()
            .filter_map(|(id, text)| {
                newer::listed_as(Kind::Factor, &format!("{FAMILY}/{id}"), decode(&text))
            })
            .collect::<Vec<_>>();
        found.sort_by(|one, other| one.asked_at.total_cmp(&other.asked_at));
        Ok(found)
    }

    /// Writes `by`'s decision on the request `id` at `now`: approved or denied. Only a request
    /// still waiting, and not past its end, takes one.
    ///
    /// # Errors
    ///
    /// The store's own errors.
    fn decide_repair_request(
        &self,
        id: &str,
        by: &str,
        approve: bool,
        note: Option<&str>,
        now: f64,
    ) -> io::Result<Decided> {
        let mut outcome = Decided::Unknown;
        self.factor_update(FAMILY, id, &mut |held| {
            let Some(text) = held else {
                outcome = Decided::Unknown;
                return Ok(FactorChange::Keep);
            };
            let mut request = decode(text)?;
            let state = request.state_at(now);
            if state != RepairState::Pending {
                outcome = Decided::Closed(state);
                return Ok(FactorChange::Keep);
            }
            if request.asked_by == by {
                outcome = Decided::OwnRequest;
                return Ok(FactorChange::Keep);
            }
            request.state = if approve {
                RepairState::Approved
            } else {
                RepairState::Denied
            };
            request.decided_by = Some(by.to_owned());
            request.decided_at = Some(now);
            request.decision_note = note.map(str::to_owned);
            let written = serde_json::to_string(&request).map_err(io::Error::other)?;
            outcome = Decided::Done(Box::new(request));
            Ok(FactorChange::Put(written))
        })?;
        Ok(outcome)
    }

    /// Uses the approval of request `id` for the repair `verb` with `args` at `now`, once.
    ///
    /// # Errors
    ///
    /// The store's own errors.
    fn take_repair_approval(
        &self,
        id: &str,
        station: &str,
        verb: &str,
        args: &[String],
        now: f64,
    ) -> io::Result<Taken> {
        let digest = RepairRequest::digest(station, verb, args);
        let mut outcome = Taken::Unknown;
        self.factor_update(FAMILY, id, &mut |held| {
            let Some(text) = held else {
                outcome = Taken::Unknown;
                return Ok(FactorChange::Keep);
            };
            let mut request = decode(text)?;
            // The Station is compared before the approval is used up: asking for another Station's
            // host with this ID spends nothing.
            if request.station != station {
                outcome = Taken::OtherStation;
                return Ok(FactorChange::Keep);
            }
            let state = request.state_at(now);
            if state != RepairState::Approved {
                outcome = Taken::NotApproved(state);
                return Ok(FactorChange::Keep);
            }
            if request.args_sha256 != digest {
                outcome = Taken::OtherArguments;
                return Ok(FactorChange::Keep);
            }
            request.state = RepairState::Taken;
            let written = serde_json::to_string(&request).map_err(io::Error::other)?;
            outcome = Taken::Done(Box::new(request));
            Ok(FactorChange::Put(written))
        })?;
        Ok(outcome)
    }
}

impl<T: FactorStore + ?Sized> RepairRequestStore for T {}

fn decode(text: &str) -> io::Result<RepairRequest> {
    serde_json::from_str(text)
        .map_err(|_| io::Error::new(io::ErrorKind::InvalidData, "a repair request is unreadable"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::directorates::registry::suite::{Store, backend_tests};

    backend_tests!(
        a_decision_is_for_the_arguments_asked_and_is_used_once,
        a_request_nobody_decided_or_took_lapses,
        a_second_handle_reads_the_requests_the_first_filed,
        one_request_that_cannot_be_read_is_left_out_alone
    );

    fn one_request_that_cannot_be_read_is_left_out_alone(store: &dyn Store) {
        let registry = store.handle();
        registry
            .put_repair_request(&install("r-ours", 10.0))
            .unwrap();
        let newer = serde_json::to_string(&install("r-newer", 11.0))
            .unwrap()
            .replacen('{', r#"{"only_after":"a second approval","#, 1);
        registry
            .factor_update(FAMILY, "r-newer", &mut |_| {
                Ok(FactorChange::Put(newer.clone()))
            })
            .unwrap();
        let listed = registry.repair_requests().unwrap();
        assert_eq!(listed.len(), 1);
        assert_eq!(listed[0].id, "r-ours");
        // It is not acted on either.
        assert!(registry.repair_request("r-newer").is_err());
    }

    fn install(id: &str, now: f64) -> RepairRequest {
        RepairRequest::ask(
            id,
            "far-host",
            "install",
            vec!["r5".to_owned(), "abc".to_owned()],
            "charge:m",
            "the release fixes the check-in",
        )
        .at(now, 100.0)
    }

    fn args() -> Vec<String> {
        vec!["r5".to_owned(), "abc".to_owned()]
    }

    fn a_decision_is_for_the_arguments_asked_and_is_used_once(store: &dyn Store) {
        let registry = store.handle();
        assert!(registry.put_repair_request(&install("rr-1", 10.0)).unwrap());
        assert!(
            !registry.put_repair_request(&install("rr-1", 99.0)).unwrap(),
            "an ID in use is kept as it was"
        );
        assert_eq!(
            registry.repair_request("rr-1").unwrap().unwrap().asked_at,
            10.0
        );
        // Not decided: nothing to take.
        assert_eq!(
            registry
                .take_repair_approval("rr-1", "far-host", "install", &args(), 11.0)
                .unwrap(),
            Taken::NotApproved(RepairState::Pending)
        );
        let decided = registry
            .decide_repair_request("rr-1", "person:ana", true, Some("go"), 12.0)
            .unwrap();
        let Decided::Done(done) = decided else {
            panic!("{decided:?}");
        };
        assert_eq!(done.state, RepairState::Approved);
        assert_eq!(done.decided_by.as_deref(), Some("person:ana"));
        assert_eq!(
            registry
                .decide_repair_request("rr-1", "person:bo", false, None, 13.0)
                .unwrap(),
            Decided::Closed(RepairState::Approved),
            "a decision is made once"
        );
        // Other arguments than the ones decided on are not covered.
        assert_eq!(
            registry
                .take_repair_approval(
                    "rr-1",
                    "far-host",
                    "install",
                    &["r5".to_owned(), "def".to_owned()],
                    14.0
                )
                .unwrap(),
            Taken::OtherArguments
        );
        assert_eq!(
            registry
                .take_repair_approval("rr-1", "far-host", "rollback", &args(), 14.0)
                .unwrap(),
            Taken::OtherArguments
        );
        assert!(matches!(
            registry
                .take_repair_approval("rr-1", "far-host", "install", &args(), 15.0)
                .unwrap(),
            Taken::Done(_)
        ));
        assert_eq!(
            registry
                .take_repair_approval("rr-1", "far-host", "install", &args(), 16.0)
                .unwrap(),
            Taken::NotApproved(RepairState::Taken),
            "an approval is used once"
        );
        assert_eq!(
            registry
                .decide_repair_request("nope", "person:ana", true, None, 1.0)
                .unwrap(),
            Decided::Unknown
        );
        // A denied request is never taken.
        registry.put_repair_request(&install("rr-2", 20.0)).unwrap();
        registry
            .decide_repair_request("rr-2", "person:ana", false, Some("no"), 21.0)
            .unwrap();
        assert_eq!(
            registry
                .take_repair_approval("rr-2", "far-host", "install", &args(), 22.0)
                .unwrap(),
            Taken::NotApproved(RepairState::Denied)
        );
    }

    fn a_request_nobody_decided_or_took_lapses(store: &dyn Store) {
        let registry = store.handle();
        registry.put_repair_request(&install("rr-3", 10.0)).unwrap();
        assert_eq!(
            registry
                .decide_repair_request("rr-3", "person:ana", true, None, 110.0)
                .unwrap(),
            Decided::Closed(RepairState::Lapsed),
            "nobody decided it before it lapsed"
        );
        registry.put_repair_request(&install("rr-4", 10.0)).unwrap();
        registry
            .decide_repair_request("rr-4", "person:ana", true, None, 50.0)
            .unwrap();
        assert_eq!(
            registry
                .take_repair_approval("rr-4", "far-host", "install", &args(), 110.0)
                .unwrap(),
            Taken::NotApproved(RepairState::Lapsed),
            "an approval nobody took lapses with the request"
        );
    }

    fn a_second_handle_reads_the_requests_the_first_filed(store: &dyn Store) {
        store
            .handle()
            .put_repair_request(&install("rr-6", 30.0))
            .unwrap();
        store
            .handle()
            .put_repair_request(&install("rr-5", 20.0))
            .unwrap();
        let ids = store
            .handle()
            .repair_requests()
            .unwrap()
            .into_iter()
            .map(|request| request.id)
            .collect::<Vec<_>>();
        assert_eq!(ids, ["rr-5", "rr-6"], "oldest first");
        assert!(
            store
                .handle()
                .put_repair_request(&RepairRequest::ask("rr-7", "", "install", vec![], "m", "r"))
                .is_err()
        );
    }
}

#[cfg(test)]
mod vocabulary_tests {
    use super::*;
    use ai6_diptel::{from_word, word_of};

    #[test]
    fn repair_state_vocabulary() {
        for (variant, word) in [
            (RepairState::Pending, "pending"),
            (RepairState::Approved, "approved"),
            (RepairState::Denied, "denied"),
            (RepairState::Taken, "taken"),
            (RepairState::Lapsed, "lapsed"),
        ] {
            assert_eq!(word_of(&variant), word);
            assert_eq!(from_word::<RepairState>(word), Some(variant));
        }
        assert_eq!(from_word::<RepairState>("unknown-word"), None);
    }
}
