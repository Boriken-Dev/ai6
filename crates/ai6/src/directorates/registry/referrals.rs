//! What a charge says of a question it refers to a person: what it recommends, why, and what
//! becomes of the question if no one decides it before it expires.
//!
//! One referral for each green ink request a `decision` assessment filed, kept beside the request
//! under its ID and as long as it. A question with none, filed by a person or by an earlier build,
//! opens its Report again when it expires.
//!
//! The recommendation is a charge's text: data for the person who decides, never an instruction.
//!
//! Beside them stands when a person last opened a Report ([`Opening`]): what a person rejected
//! before that is no longer in the way of what a charge asks again.
//!
//! The file Registry keeps one file for each in `referrals/`, named by the request's ID, and in
//! `report-openings/`, named by the Report's. Both go with their Report.

use std::fs;
use std::io;

use serde::{Deserialize, Serialize};

use super::approvals::{
    Approval, ApprovalStatus, Decision, EXPIRY_SIGNER, OnExpiry, validate_note,
};
use super::assessments::DECISION_KIND;
use super::limits::ApprovalLimits;
use super::reports::{Report, ReportLinkKind};
use super::store::{AuditRecord, FileRegistry, invalid_data, validate_registry_key};

/// What a charge recommends the person who decides its question to do.
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Recommended {
    /// Approve it.
    Approve,
    /// Reject it.
    Reject,
}

impl Recommended {
    /// `approve` or `reject`.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Approve => "approve",
            Self::Reject => "reject",
        }
    }
}

impl std::str::FromStr for Recommended {
    type Err = String;

    /// `approve` or `reject`, in any case.
    fn from_str(text: &str) -> Result<Self, Self::Err> {
        [Self::Approve, Self::Reject]
            .into_iter()
            .find(|each| each.as_str().eq_ignore_ascii_case(text.trim()))
            .ok_or_else(|| "a recommendation is approve or reject".to_owned())
    }
}

/// How a charge refers a question, before it is filed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Referring<'a> {
    pub(super) recommended: Option<Recommended>,
    pub(super) reason: Option<&'a str>,
    pub(super) on_expiry: OnExpiry,
    pub(super) parks_because: Option<String>,
}

impl<'a> Referring<'a> {
    /// The charge recommends `recommended` for `reason`, and asks `asked` of the question's
    /// expiry; `switch` is the `default_on_expiry` of its Operation's charge, which is what expiry
    /// does when `asked` says nothing and the only thing that lets a recommendation be enacted.
    /// Where it does not, the question is parked, and [`parks_because`](Self::parks_because) says
    /// so: the person reads what expiry will do, and a switch changed later enacts nothing they
    /// were not told of.
    ///
    /// # Errors
    ///
    /// Why it is refused: a reason with no recommendation, or `enact_recommendation` asked with
    /// nothing to enact.
    pub fn new(
        recommended: Option<Recommended>,
        reason: Option<&'a str>,
        asked: Option<OnExpiry>,
        switch: OnExpiry,
    ) -> Result<Self, String> {
        let reason = reason.map(str::trim).filter(|reason| !reason.is_empty());
        if reason.is_some() && recommended.is_none() {
            return Err("recommended_reason goes with recommended: approve or reject".to_owned());
        }
        let (on_expiry, parks_because) = match (asked, recommended) {
            (Some(OnExpiry::EnactRecommendation), None) => {
                return Err(
                    "on_expiry enact_recommendation needs recommended: approve or reject"
                        .to_owned(),
                );
            }
            (Some(OnExpiry::EnactRecommendation), Some(_)) => match not_enacted_under(switch) {
                Some(why) => (OnExpiry::Park, Some(why)),
                None => (OnExpiry::EnactRecommendation, None),
            },
            (Some(mode), _) => (mode, None),
            (None, None) if switch == OnExpiry::EnactRecommendation => (
                OnExpiry::Park,
                Some("it carries no recommendation to enact".to_owned()),
            ),
            (None, _) => (switch, None),
        };
        Ok(Self {
            recommended,
            reason,
            on_expiry,
            parks_because,
        })
    }

    /// What expiry will do.
    pub fn on_expiry(&self) -> OnExpiry {
        self.on_expiry
    }

    /// Why expiry parks the question, when something else was asked for.
    pub fn parks_because(&self) -> Option<&str> {
        self.parks_because.as_deref()
    }
}

/// Why a recommendation is not enacted where the charge's `default_on_expiry` is `switch`.
pub fn not_enacted_under(switch: OnExpiry) -> Option<String> {
    (switch != OnExpiry::EnactRecommendation).then(|| {
        format!(
            "default_on_expiry of the Operation's charge is {}, so its recommendation is not \
             enacted without a person",
            ai6_diptel::word_of(&switch)
        )
    })
}

/// A person's rejection of a question about a Report.
#[non_exhaustive]
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Rejection {
    /// The rejected request's ID.
    pub request: String,
    /// Who rejected it.
    pub by: String,
    /// When, as Unix seconds.
    pub at: f64,
    /// Their note.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
}

impl Rejection {
    /// The rejection `approval` is, when a person made it.
    pub fn of(approval: &Approval) -> Option<Self> {
        (approval.decision == Decision::Rejected && approval.signer != EXPIRY_SIGNER).then(|| {
            Self {
                request: approval.request.id.clone(),
                by: approval.signer.clone(),
                at: approval.at,
                note: approval.note.clone(),
            }
        })
    }
}

/// When a person last opened a Report again.
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Opening {
    /// The Report.
    pub report: String,
    /// Who opened it.
    pub by: String,
    /// When, as Unix seconds.
    pub at: f64,
}

impl Opening {
    /// `report`, opened by the person `by` at `at`.
    pub fn new(report: impl Into<String>, by: impl Into<String>, at: f64) -> Self {
        Self {
            report: report.into(),
            by: by.into(),
            at,
        }
    }

    pub(super) fn validate(&self) -> io::Result<()> {
        validate_registry_key(&self.report)
    }
}

/// What a charge said of the question of one green ink request.
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Referral {
    /// The request's ID.
    pub request: String,
    /// Its Operation.
    pub operation: String,
    /// The Report the question is about.
    pub report: String,
    /// Who refers it, such as `charge:operation:ID`.
    pub by: String,
    /// What they recommend.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub recommended: Option<Recommended>,
    /// Why, in their words.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
    /// What becomes of the question if no one decides it before it expires.
    pub on_expiry: OnExpiry,
    /// Why it is parked then, when something else was asked for.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parks_because: Option<String>,
    /// When the expiry last parked it, as Unix seconds.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parked_at: Option<f64>,
    /// Why it was parked then.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parked_because: Option<String>,
    /// What a person last rejected about the same Report before this was asked.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rejected: Option<Rejection>,
}

impl Referral {
    /// What `by` says, as `referring`, of the question that request `request` of `operation` asks
    /// about `report`.
    pub fn new(
        request: impl Into<String>,
        operation: impl Into<String>,
        report: impl Into<String>,
        by: impl Into<String>,
        referring: &Referring<'_>,
    ) -> Self {
        Self {
            request: request.into(),
            operation: operation.into(),
            report: report.into(),
            by: by.into(),
            recommended: referring.recommended,
            reason: referring.reason.map(str::to_owned),
            on_expiry: referring.on_expiry,
            parks_because: referring.parks_because.clone(),
            parked_at: None,
            parked_because: None,
            rejected: None,
        }
    }

    /// The same question with its expiry only parking it, because of `why`.
    #[must_use]
    pub fn parking(mut self, why: impl Into<String>) -> Self {
        self.on_expiry = OnExpiry::Park;
        self.parks_because = Some(why.into());
        self
    }

    /// Why the question is parked since `expired`, its request's expiry; `None` while it is not,
    /// and when it was only parked at an earlier one.
    pub fn parked_since(&self, expired: &Approval) -> Option<&str> {
        self.parked_at
            .is_some_and(|parked| parked >= expired.at)
            .then_some(self.parked_because.as_deref())
            .flatten()
    }

    pub(super) fn validate(&self, limits: &ApprovalLimits) -> io::Result<()> {
        validate_registry_key(&self.request)?;
        validate_registry_key(&self.operation)?;
        check_reason(self.reason.as_deref(), limits)
    }
}

/// Refuses the reason of a recommendation that is past its bound or carries control characters.
pub(super) fn check_reason(reason: Option<&str>, limits: &ApprovalLimits) -> io::Result<()> {
    validate_note(reason, limits).map_err(|_| {
        io::Error::new(
            io::ErrorKind::InvalidInput,
            format!(
                "the reason of a recommendation is 1 to {} bytes without control characters other \
                 than newlines",
                limits.note_bytes
            ),
        )
    })
}

/// What charges said of the questions they referred.
pub trait ReferralStore {
    /// Keeps `referral` in place of the one its request had.
    ///
    /// # Errors
    ///
    /// `InvalidInput` for a request or Operation that is not a Registry key, or a reason past
    /// `[registry.limits.approvals] note_bytes`; I/O errors otherwise.
    fn keep_referral(&self, referral: &Referral) -> io::Result<()>;

    /// What the charge said of request `request` of `operation`; `None` for a request no charge
    /// referred.
    ///
    /// # Errors
    ///
    /// `InvalidInput` for a request that is not a Registry key; `InvalidData` for a stored
    /// referral that does not decode; I/O errors otherwise.
    fn referral(&self, operation: &str, request: &str) -> io::Result<Option<Referral>>;

    /// Says that the request, which expired at `expired_at`, was parked at `at` and why. Answers
    /// whether this call is the one that did: `false` when it was parked since that expiry, or no
    /// charge referred it. The audit entry `said` is written with it, as in
    /// [`rearm_approval_said`](super::approvals::ApprovalStore::rearm_approval_said).
    ///
    /// # Errors
    ///
    /// As [`referral`](Self::referral).
    fn park_referral(
        &self,
        operation: &str,
        request: &str,
        expired_at: f64,
        at: f64,
        why: &str,
        said: Option<&AuditRecord>,
    ) -> io::Result<bool>;

    /// Keeps that a person opened a Report again, in place of the last time one did.
    ///
    /// # Errors
    ///
    /// `InvalidInput` for a Report that is not a Registry key; I/O errors otherwise.
    fn keep_opening(&self, opening: &Opening) -> io::Result<()>;

    /// When a person last opened `report` again; `None` while none has.
    ///
    /// # Errors
    ///
    /// `InvalidInput` for a Report that is not a Registry key; `InvalidData` for a stored record
    /// that does not decode; I/O errors otherwise.
    fn opening(&self, report: &str) -> io::Result<Option<Opening>>;
}

/// What the charge said of the question `status` is about, as it stands: a parking is part of it
/// only while the question is still expired since then. `None` for a request no charge referred.
///
/// # Errors
///
/// As [`ReferralStore::referral`].
pub fn referral_of<R: ReferralStore + ?Sized>(
    registry: &R,
    status: &ApprovalStatus,
) -> io::Result<Option<Referral>> {
    let request = status.request();
    if request.scope.kind != DECISION_KIND {
        return Ok(None);
    }
    let mut found = registry.referral(&request.operation, &request.id)?;
    if let Some(referral) = &mut found {
        let parked = matches!(status, ApprovalStatus::Decided(approval)
            if approval.decision == Decision::Expired && referral.parked_since(approval).is_some());
        if !parked {
            referral.parked_at = None;
            referral.parked_because = None;
        }
    }
    Ok(found)
}

/// `referral` parked at `at` for `why`, unless it was since `expired_at`.
pub(super) fn parked(
    mut referral: Referral,
    expired_at: f64,
    at: f64,
    why: &str,
) -> Option<Referral> {
    if referral
        .parked_at
        .is_some_and(|parked| parked >= expired_at)
    {
        return None;
    }
    referral.parked_at = Some(at.max(expired_at));
    referral.parked_because = Some(why.to_owned());
    Some(referral)
}

impl FileRegistry {
    fn referral_path(&self, request: &str) -> std::path::PathBuf {
        self.root.join("referrals").join(format!("{request}.json"))
    }

    fn write_referral(&self, referral: &Referral) -> io::Result<()> {
        let bytes = serde_json::to_vec(referral).map_err(io::Error::other)?;
        self.write_atomic(&self.referral_path(&referral.request), &bytes)
    }

    fn opening_path(&self, report: &str) -> std::path::PathBuf {
        let directory = self.root.join("report-openings");
        directory.join(format!("{report}.json"))
    }

    /// Removes what was said of the questions of `report`, which is gone, and when it was opened.
    /// The caller holds the Registry lock.
    pub(super) fn remove_referrals_locked(&self, report: &Report) {
        for link in &report.links {
            if link.kind == ReportLinkKind::Decision && validate_registry_key(&link.id).is_ok() {
                let _ = fs::remove_file(self.referral_path(&link.id));
            }
        }
        let _ = fs::remove_file(self.opening_path(&report.id));
    }
}

impl ReferralStore for FileRegistry {
    fn keep_referral(&self, referral: &Referral) -> io::Result<()> {
        referral.validate(&self.current_limits().approvals)?;
        let _lock = self.lock()?;
        self.write_referral(referral)
    }

    fn referral(&self, operation: &str, request: &str) -> io::Result<Option<Referral>> {
        validate_registry_key(request)?;
        let bytes = match fs::read(self.referral_path(request)) {
            Ok(bytes) => bytes,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
            Err(error) => return Err(error),
        };
        let referral: Referral = serde_json::from_slice(&bytes)
            .map_err(|error| invalid_data(format!("invalid referral: {error}")))?;
        Ok(Some(referral).filter(|referral| referral.operation == operation))
    }

    fn park_referral(
        &self,
        operation: &str,
        request: &str,
        expired_at: f64,
        at: f64,
        why: &str,
        said: Option<&AuditRecord>,
    ) -> io::Result<bool> {
        let _lock = self.lock()?;
        let parked = self
            .referral(operation, request)?
            .and_then(|referral| parked(referral, expired_at, at, why));
        if let Some(parked) = &parked {
            if let Some(said) = said {
                self.say_locked(said)?;
            }
            self.write_referral(parked)?;
        }
        Ok(parked.is_some())
    }

    fn keep_opening(&self, opening: &Opening) -> io::Result<()> {
        opening.validate()?;
        let bytes = serde_json::to_vec(opening).map_err(io::Error::other)?;
        let _lock = self.lock()?;
        self.write_atomic(&self.opening_path(&opening.report), &bytes)
    }

    fn opening(&self, report: &str) -> io::Result<Option<Opening>> {
        validate_registry_key(report)?;
        let bytes = match fs::read(self.opening_path(report)) {
            Ok(bytes) => bytes,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
            Err(error) => return Err(error),
        };
        serde_json::from_slice(&bytes)
            .map(Some)
            .map_err(|error| invalid_data(format!("invalid opening of a report: {error}")))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::directorates::registry::suite::{Store, backend_tests};

    backend_tests!(
        a_referral_is_kept_with_its_request_and_parked_once_for_each_expiry,
        a_referrals_reason_is_bounded,
        when_a_person_opened_a_report_is_kept_as_the_last_time,
    );

    fn referral(request: &str) -> Referral {
        let referring = Referring::new(
            Some(Recommended::Reject),
            Some("clients still call it\nsee the log"),
            Some(OnExpiry::ReAsk),
            OnExpiry::Park,
        )
        .unwrap();
        Referral::new(request, "G", "r-1", "charge:operation:G", &referring)
    }

    fn a_referral_is_kept_with_its_request_and_parked_once_for_each_expiry(store: &dyn Store) {
        let registry = store.handle();
        assert_eq!(registry.referral("G", "q-1").unwrap(), None);
        let park = |operation: &str, expired: f64, at: f64, why: &str| {
            let said = said(operation, expired, at);
            let registry = store.handle();
            registry.park_referral(operation, "q-1", expired, at, why, Some(&said))
        };
        assert!(!park("G", 5.0, 6.0, "why").unwrap());
        let mut kept = referral("q-1");
        kept.rejected = Some(Rejection {
            request: "q-0".to_owned(),
            by: "ana".to_owned(),
            at: 4.5,
            note: Some("not yet".to_owned()),
        });
        registry.keep_referral(&kept).unwrap();
        // Read by another handle, as another process reads it.
        let registry = store.handle();
        assert_eq!(registry.referral("G", "q-1").unwrap(), Some(kept));
        assert_eq!(registry.referral("H", "q-1").unwrap(), None);
        assert!(!park("H", 5.0, 6.0, "why").unwrap());
        assert!(registry.audit_records().unwrap().is_empty(), "nothing done");

        assert!(park("G", 5.0, 6.0, "why").unwrap());
        assert!(!park("G", 5.0, 7.0, "no").unwrap());
        assert_eq!(registry.audit_records().unwrap(), [said("G", 5.0, 6.0)]);
        let parked = registry.referral("G", "q-1").unwrap().unwrap();
        assert_eq!(
            (parked.parked_at, parked.parked_because.as_deref()),
            (Some(6.0), Some("why"))
        );
        // Asked again and expired again, it is parked for that expiry too.
        assert!(park("G", 8.0, 9.0, "two").unwrap());
        let parked = registry.referral("G", "q-1").unwrap().unwrap();
        assert_eq!(parked.parked_because.as_deref(), Some("two"));

        // Parked is not done where the entry of it cannot be written.
        let mut bad = said("G", 11.0, 12.0);
        bad.actor = String::new();
        let refused = registry.park_referral("G", "q-1", 11.0, 12.0, "three", Some(&bad));
        assert!(refused.is_err());
        let still = registry.referral("G", "q-1").unwrap().unwrap();
        assert_eq!(still, parked);
    }

    fn said(operation: &str, expired: f64, at: f64) -> AuditRecord {
        let target = "q-1 report:r-1".to_owned();
        AuditRecord::of_expiry(
            "approval.expired.park",
            operation,
            "q-1",
            expired,
            target,
            at,
        )
    }

    fn when_a_person_opened_a_report_is_kept_as_the_last_time(store: &dyn Store) {
        let registry = store.handle();
        assert_eq!(registry.opening("r-1").unwrap(), None);
        for (by, at) in [("ana", 5.0), ("ben", 6.25)] {
            let opening = Opening::new("r-1", by, at);
            registry.keep_opening(&opening).unwrap();
            assert_eq!(store.handle().opening("r-1").unwrap(), Some(opening));
        }
        assert_eq!(registry.opening("r-2").unwrap(), None);
        let bad = registry.keep_opening(&Opening::new("../r", "ana", 5.0));
        assert_eq!(bad.unwrap_err().kind(), io::ErrorKind::InvalidInput);
    }

    fn a_referrals_reason_is_bounded(store: &dyn Store) {
        let registry = store.handle();
        let room = registry.limits().approvals.note_bytes.or_max();
        let mut kept = referral("q-1");
        kept.reason = Some("x".repeat(room));
        registry.keep_referral(&kept).unwrap();
        for bad in ["x".repeat(room + 1), "a\u{1b}[2Jb".to_owned()] {
            kept.reason = Some(bad);
            let error = registry.keep_referral(&kept).unwrap_err();
            assert_eq!(error.kind(), io::ErrorKind::InvalidInput, "{error}");
        }
        for bad in ["../q", ""] {
            let error = registry.keep_referral(&referral(bad)).unwrap_err();
            assert_eq!(error.kind(), io::ErrorKind::InvalidInput);
        }
    }

    #[test]
    fn what_expiry_does_follows_the_switch() {
        use OnExpiry::{EnactRecommendation as Enact, Park, ReAsk};
        let approve = Some(Recommended::Approve);
        for (recommended, asked, switch, does, says_why) in [
            (approve, None, ReAsk, ReAsk, false),
            (approve, None, Park, Park, false),
            (approve, None, Enact, Enact, false),
            (None, None, Enact, Park, true),
            (None, None, ReAsk, ReAsk, false),
            (approve, Some(Enact), Enact, Enact, false),
            (approve, Some(Enact), ReAsk, Park, true),
            (approve, Some(Enact), Park, Park, true),
            (approve, Some(Park), Enact, Park, false),
            (None, Some(ReAsk), Enact, ReAsk, false),
        ] {
            let referring = Referring::new(recommended, None, asked, switch).unwrap();
            let case = format!("{recommended:?} {asked:?} under {switch:?}");
            assert_eq!(referring.on_expiry(), does, "{case}");
            assert_eq!(referring.parks_because().is_some(), says_why, "{case}");
        }
        assert!(Referring::new(None, None, Some(Enact), Enact).is_err());
        assert!(Referring::new(None, Some("why"), None, ReAsk).is_err());
        assert_eq!("Approve".parse(), Ok(Recommended::Approve));
        assert!("maybe".parse::<Recommended>().is_err());
    }
}
