//! Assessing a Report, closing it with what resolves it, and bringing it back.
//!
//! The Operation's charge, or a person where there is none, assesses an open Report as one of
//! `mission`, `duplicate`, `related`, `no_action`, `awaiting`, `later` or `decision`, and states
//! its judgement in the words of the probability yardstick with a confidence. Every assessment is
//! audited before it is recorded. A Report assessed into something that has not ended is
//! `assessed`; it closes when that ends (its Mission settles, its green ink request is signed),
//! keeping its resolution, and `awaiting` and `later` open it again at their time or on request.
//! A question a charge referred ([`Referral`]) that expires unsigned is settled as the charge's
//! recommendation where its Operation lets the expiry do that, asked again, or parked saying why:
//! always parked when a person's words on it went unanswered, and when a person rejected another
//! question on the same Report and no person has opened the Report since.
//! Closing counts toward the Report's source: the deployment's rule in
//! [`ReportSettings`] says which outcomes count and how a tally becomes a reliability.
//!
//! Nothing here starts work. A `mission` assessment of a Source item is queued by the Station
//! that polls the Source; any other names the Mission already proposed or amended for it.

use std::fmt;
use std::io;
use std::str::FromStr;
use std::time::Duration;

use serde::{Deserialize, Serialize};

use super::approvals::{
    Amendment, Approval, ApprovalRequest, ApprovalStatus, Decision, EXPIRY_SIGNER, OnExpiry,
    Rearming, Revising, Ruling, unanswered,
};
use super::backend::RegistryBackend;
use super::limits::ApprovalLimits;
use super::referrals::{
    Opening, Recommended, Referral, Referring, Rejection, check_reason, referral_of,
};
use super::reports::{
    RETIRED, Reliability, Report, ReportAssessment, ReportFilter, ReportLink, ReportLinkKind,
    ReportProposes, ReportResolution, ReportScope, ReportSource, ReportState,
};
use super::store::AuditRecord;
use super::timeline::TimelineEvent;
use crate::bounds::Limit;
use crate::directorates::m::approvals::ActionScope;
use crate::directorates::m::identity::{MissionId, RunId};
use crate::directorates::m::reports::{ReportSettings, ReportView};
use crate::directorates::registry::brief_state::BriefState;

/// The audit action of an assessment.
pub const ASSESS_ACTION: &str = "report.assess";
/// The audit action of a Report that closes.
pub const CLOSE_ACTION: &str = "report.close";
/// The audit action of a Report that opens again.
pub const REOPEN_ACTION: &str = "report.reopen";
/// The audit action of a Report that crosses to a place its handling mark must allow.
pub const CROSS_ACTION: &str = "report.cross";

/// The audit action of a referred question the expiry settled as its charge recommended.
pub const ENACTED_ACTION: &str = "approval.expired.enacted";
/// The audit action of a referred question asked again at its expiry.
pub const RE_ASKED_ACTION: &str = "approval.expired.re_ask";
/// The audit action of a referred question parked at its expiry.
pub const PARKED_ACTION: &str = "approval.expired.park";
/// The audit action of a question withdrawn because its Report no longer waits for it.
pub const WITHDRAWN_ACTION: &str = "approval.withdrawn";
/// The audit action of a charge answering a person's words on its question.
pub const REPLIED_ACTION: &str = "green_ink.replied";
/// The audit action of a charge asking its question again with other words.
pub const REVISED_ACTION: &str = "green_ink.revised";

/// Why a question is parked once its Report was opened again.
const OPENED_AGAIN: &str = "its report was opened again";

/// The kind of green ink request an assessment `decision` files.
pub const DECISION_KIND: &str = "decision";

/// The Run name a green ink request filed for a Report carries.
const DECISION_RUN: &str = "report";

/// The outcomes a closed Report can carry, which a deployment's rating rule counts.
pub const OUTCOMES: [&str; 9] = [
    "mission_done",
    "mission_failed",
    "decision_approved",
    "decision_rejected",
    "duplicate",
    "related",
    "no_action",
    "accepted",
    "retired",
];

/// The probability yardstick's words, least to most likely.
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[derive(guatiao::ToValue, guatiao::FromValue, guatiao::Schema)]
#[map(rename_all = "snake_case")]
pub enum Likelihood {
    /// Under 5%.
    RemoteChance,
    /// 10 to 20%.
    HighlyUnlikely,
    /// 25 to 35%.
    Unlikely,
    /// 40 to 50%.
    RealisticPossibility,
    /// 55 to 75%.
    Likely,
    /// 80 to 90%.
    HighlyLikely,
    /// Over 95%.
    AlmostCertain,
}

impl Likelihood {
    /// The words as the yardstick writes them: `remote chance`, `highly unlikely`, `unlikely`,
    /// `realistic possibility`, `likely`, `highly likely` or `almost certain`.
    pub fn words(self) -> &'static str {
        match self {
            Self::RemoteChance => "remote chance",
            Self::HighlyUnlikely => "highly unlikely",
            Self::Unlikely => "unlikely",
            Self::RealisticPossibility => "realistic possibility",
            Self::Likely => "likely",
            Self::HighlyLikely => "highly likely",
            Self::AlmostCertain => "almost certain",
        }
    }

    /// The yardstick's percentage band, shown beside the words and never in place of them.
    pub fn band(self) -> &'static str {
        match self {
            Self::RemoteChance => "under 5%",
            Self::HighlyUnlikely => "10-20%",
            Self::Unlikely => "25-35%",
            Self::RealisticPossibility => "40-50%",
            Self::Likely => "55-75%",
            Self::HighlyLikely => "80-90%",
            Self::AlmostCertain => "over 95%",
        }
    }
}

impl FromStr for Likelihood {
    type Err = String;

    /// The yardstick's words, spelled with spaces, hyphens or underscores, in any case.
    fn from_str(text: &str) -> Result<Self, Self::Err> {
        let key = text.trim().to_ascii_lowercase().replace(['_', '-'], " ");
        [
            Self::RemoteChance,
            Self::HighlyUnlikely,
            Self::Unlikely,
            Self::RealisticPossibility,
            Self::Likely,
            Self::HighlyLikely,
            Self::AlmostCertain,
        ]
        .into_iter()
        .find(|each| each.words() == key)
        .ok_or_else(|| {
            format!(
                "{text:?} is not a probability word: use remote chance, highly unlikely, unlikely, \
                 realistic possibility, likely, highly likely or almost certain"
            )
        })
    }
}

impl fmt::Display for Likelihood {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.words())
    }
}

/// How sure the assessor is of its own judgement.
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[derive(guatiao::ToValue, guatiao::FromValue, guatiao::Schema)]
#[map(rename_all = "snake_case")]
pub enum Confidence {
    /// High confidence.
    High,
    /// Moderate confidence.
    Moderate,
    /// Low confidence.
    Low,
}

impl FromStr for Confidence {
    type Err = String;

    fn from_str(text: &str) -> Result<Self, Self::Err> {
        ai6_diptel::from_word(&text.trim().to_ascii_lowercase())
            .ok_or_else(|| format!("{text:?} is not a confidence: use high, moderate or low"))
    }
}

/// An assessor's judgement of what a Report says: a probability word and a confidence.
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Judgement {
    /// How likely it is.
    pub likelihood: Likelihood,
    /// How sure the assessor is.
    pub confidence: Confidence,
}

impl Judgement {
    /// A judgement of `likelihood` held with `confidence`.
    pub fn new(likelihood: Likelihood, confidence: Confidence) -> Self {
        Self {
            likelihood,
            confidence,
        }
    }

    /// The judgement a caller words as two optional texts: both or neither.
    ///
    /// # Errors
    ///
    /// Says which is missing or not one of the words.
    pub fn parse(
        likelihood: Option<&str>,
        confidence: Option<&str>,
    ) -> Result<Option<Self>, String> {
        match (likelihood, confidence) {
            (None, None) => Ok(None),
            (Some(likelihood), Some(confidence)) => {
                Ok(Some(Self::new(likelihood.parse()?, confidence.parse()?)))
            }
            _ => Err("a judgement states both how likely it is and the confidence".to_owned()),
        }
    }

    /// The judgement as it is said: `likely (55-75%), moderate confidence`.
    pub fn statement(&self) -> String {
        format!(
            "{} ({}), {} confidence",
            self.likelihood.words(),
            self.likelihood.band(),
            ai6_diptel::word_of(&self.confidence)
        )
    }
}

/// What an assessor decides a Report becomes.
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq)]
pub enum Verdict {
    /// Work. A Source item with no Mission named is queued as a brief by the Station that polls
    /// its Source; any other Report names the Mission proposed or amended for it.
    Mission {
        /// The Mission, by UID or handle.
        mission: Option<String>,
    },
    /// The same as a Report, a Mission or evidence, named.
    Duplicate {
        /// What it repeats.
        of: String,
    },
    /// Tied to another Report, a Mission or evidence, named, and needing nothing more.
    Related {
        /// What it is tied to.
        to: String,
    },
    /// Nothing to do.
    NoAction,
    /// A question is asked, and the Report comes back at its answer or its deadline.
    Awaiting {
        /// What was asked.
        question: String,
        /// Who or what was asked: a Cable channel, a tracker item, a person.
        of: Option<String>,
        /// How far the question goes, a handling mark that the Report's own must allow.
        via: Option<String>,
        /// The deadline, as Unix seconds.
        until: f64,
    },
    /// Not now: it comes back at a time, when a condition is met, or either.
    Later {
        /// When it comes back, as Unix seconds.
        until: Option<f64>,
        /// What it waits for.
        condition: Option<String>,
    },
    /// A decision for the people who may sign it, filed as green ink of kind `decision`.
    Decision {
        /// What is asked of them.
        question: String,
    },
    /// A proposal of a known kind taken up: it stands, or it is applied to the Report it
    /// changes (as its next revision, or a forget or retirement) and closed, linked to it.
    Accepted,
}

impl Verdict {
    /// The verdict `word` names, with what it takes: `mission` the Mission, `duplicate` and
    /// `related` what they name in `of`, `awaiting` and `decision` a `question`, `awaiting` and
    /// `later` a time `wait_seconds` from `now`, and `later` a `condition`.
    ///
    /// # Errors
    ///
    /// Says what is missing, left over or not a verdict.
    pub fn parse(word: &str, parts: &VerdictParts<'_>, now: f64) -> Result<Self, String> {
        let VerdictParts {
            of,
            mission,
            question,
            via,
            ask,
            condition,
            wait_seconds,
        } = *parts;
        let leftover = |allowed: &[&str]| -> Result<(), String> {
            let given = [
                ("of", of.is_some()),
                ("mission", mission.is_some()),
                ("question", question.is_some()),
                ("via", via.is_some()),
                ("ask", ask.is_some()),
                ("condition", condition.is_some()),
                ("wait_seconds", wait_seconds.is_some()),
            ];
            match given
                .iter()
                .find(|(name, set)| *set && !allowed.contains(name))
            {
                Some((name, _)) => Err(format!("{word} does not take {name}")),
                None => Ok(()),
            }
        };
        let ahead = |wait: u64| now + wait as f64;
        match word {
            "mission" => {
                leftover(&["mission"])?;
                Ok(Self::Mission {
                    mission: mission.map(str::to_owned),
                })
            }
            "no_action" => {
                leftover(&[])?;
                Ok(Self::NoAction)
            }
            "duplicate" => {
                leftover(&["of"])?;
                Ok(Self::Duplicate {
                    of: of
                        .ok_or("a duplicate names what it repeats in `of`")?
                        .to_owned(),
                })
            }
            "related" => {
                leftover(&["of"])?;
                Ok(Self::Related {
                    to: of
                        .ok_or("a related report names what it is tied to in `of`")?
                        .to_owned(),
                })
            }
            "awaiting" => {
                leftover(&["question", "ask", "via", "wait_seconds"])?;
                Ok(Self::Awaiting {
                    question: question
                        .ok_or("awaiting takes the question asked")?
                        .to_owned(),
                    of: ask.map(str::to_owned),
                    via: via.map(str::to_owned),
                    until: ahead(wait_seconds.ok_or("awaiting takes wait_seconds, its deadline")?),
                })
            }
            "later" => {
                leftover(&["condition", "wait_seconds"])?;
                if condition.is_none() && wait_seconds.is_none() {
                    return Err("later takes wait_seconds, a condition, or both".to_owned());
                }
                Ok(Self::Later {
                    until: wait_seconds.map(ahead),
                    condition: condition.map(str::to_owned),
                })
            }
            "accepted" => {
                leftover(&[])?;
                Ok(Self::Accepted)
            }
            "decision" => {
                leftover(&["question"])?;
                Ok(Self::Decision {
                    question: question
                        .ok_or("a decision takes the question for those who sign it")?
                        .to_owned(),
                })
            }
            _ => Err(
                "an assessment is mission, duplicate, related, no_action, awaiting, later, decision or accepted"
                    .to_owned(),
            ),
        }
    }

    /// The verdict's word.
    pub fn word(&self) -> &'static str {
        match self {
            Self::Mission { .. } => "mission",
            Self::Duplicate { .. } => "duplicate",
            Self::Related { .. } => "related",
            Self::NoAction => "no_action",
            Self::Awaiting { .. } => "awaiting",
            Self::Later { .. } => "later",
            Self::Decision { .. } => "decision",
            Self::Accepted => "accepted",
        }
    }
}

/// What a caller says of a verdict, as the tools and routes take it.
#[derive(Debug, Clone, Copy, Default)]
pub struct VerdictParts<'a> {
    /// What a `duplicate` repeats, or a `related` Report is tied to.
    pub of: Option<&'a str>,
    /// The Mission of a `mission`.
    pub mission: Option<&'a str>,
    /// The question of an `awaiting` or a `decision`.
    pub question: Option<&'a str>,
    /// How far an `awaiting` question goes.
    pub via: Option<&'a str>,
    /// Who or what an `awaiting` question is put to.
    pub ask: Option<&'a str>,
    /// What a `later` waits for.
    pub condition: Option<&'a str>,
    /// Seconds from now to an `awaiting` deadline or a `later` date.
    pub wait_seconds: Option<u64>,
}

/// What `by` assesses a Report as.
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq)]
pub struct Assessment<'a> {
    /// The Report's ID.
    pub report: &'a str,
    /// What it becomes.
    pub verdict: Verdict,
    /// Why; kept as the assessor's comment, apart from the Report's own words.
    pub reason: &'a str,
    /// Who assessed: a person ID, or `charge:operation:<id>`.
    pub by: &'a str,
    /// When, as Unix seconds.
    pub at: f64,
    /// How far the information is believed, `1` to `6`; unset leaves it as it was.
    pub credibility: Option<u8>,
    /// How urgent, from the deployment's priorities; unset leaves it as it was.
    pub priority: Option<&'a str>,
    /// How likely the assessor judges what the Report says.
    pub judgement: Option<Judgement>,
    /// The Agent role a `mission` assessment gives the first run of a Source item.
    pub role: Option<&'a str>,
    /// The Agent a `mission` assessment chooses for the Mission of a Source item.
    pub agent: Option<&'a str>,
    /// The catalog loadouts a `mission` assessment chooses, in the order they combine.
    pub loadouts: Option<&'a [String]>,
    /// What the charge recommends with a `decision`, and what its expiry does. A `decision` with
    /// none, as a person's, opens its Report again when it expires.
    pub referring: Option<Referring<'a>>,
}

impl<'a> Assessment<'a> {
    /// An assessment of `report` as `verdict` by `by`, for `reason`.
    pub fn new(report: &'a str, verdict: Verdict, reason: &'a str, by: &'a str, at: f64) -> Self {
        Self {
            report,
            verdict,
            reason,
            by,
            at,
            credibility: None,
            priority: None,
            judgement: None,
            role: None,
            agent: None,
            loadouts: None,
            referring: None,
        }
    }

    /// Says what a `decision` recommends and what becomes of it if no one decides it in time.
    #[must_use]
    pub fn referring(mut self, referring: Referring<'a>) -> Self {
        self.referring = Some(referring);
        self
    }

    /// Chooses the Agent and the loadouts of the Mission a `mission` assessment of a Source item
    /// queues: the charge picks them together. `loadouts` of `Some(&[])` chooses none.
    #[must_use]
    pub fn assigned(mut self, agent: Option<&'a str>, loadouts: Option<&'a [String]>) -> Self {
        self.agent = agent;
        self.loadouts = loadouts;
        self
    }

    /// Names the Agent role the first run of a Source item takes, with a `mission` assessment.
    #[must_use]
    pub fn role(mut self, role: Option<&'a str>) -> Self {
        self.role = role;
        self
    }

    /// Sets the credibility.
    #[must_use]
    pub fn believed(mut self, credibility: Option<u8>) -> Self {
        self.credibility = credibility;
        self
    }

    /// Sets the priority.
    #[must_use]
    pub fn prioritised(mut self, priority: Option<&'a str>) -> Self {
        self.priority = priority;
        self
    }

    /// States the judgement.
    #[must_use]
    pub fn judged(mut self, judgement: Option<Judgement>) -> Self {
        self.judgement = judgement;
        self
    }
}

/// Whether `role` is one of `known`, the roles the roster has; the refusal names them.
///
/// # Errors
///
/// Why `role` is refused, naming the roles there are.
pub fn known_role(role: &str, known: &[String]) -> Result<(), String> {
    if known.iter().any(|each| each == role) {
        return Ok(());
    }
    Err(if known.is_empty() {
        format!("no role {role:?}: the roster has none")
    } else {
        format!("no role {role:?}; the roles are {}", known.join(", "))
    })
}

/// What an assessment is judged and carried out against.
pub struct Context<'a> {
    /// The deployment's lists, handling marks and rating rule.
    pub settings: &'a ReportSettings,
    /// Whether the assessor reads a scope: a Report in another scope is tied to this one only
    /// when it does, and only as far as the Report's handling mark goes.
    pub reads: &'a dyn Fn(&ReportScope) -> bool,
    /// How long a green ink request of a `decision` waits for its signature.
    pub request_ttl: Duration,
    /// The Agent name a `decision` request is filed under.
    pub agent: &'a str,
}

impl<'a> Context<'a> {
    /// A context that lets the assessor read only the scope of the Report it assesses.
    pub fn within(settings: &'a ReportSettings, reads: &'a dyn Fn(&ReportScope) -> bool) -> Self {
        Self {
            settings,
            reads,
            request_ttl: crate::directorates::m::approvals::DEFAULT_REQUEST_TTL,
            agent: "report",
        }
    }
}

fn invalid(message: impl Into<String>) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidInput, message.into())
}

/// The Operation of `scope` and the audit resource that names it.
fn audit_scope(scope: &ReportScope) -> (String, String) {
    match scope {
        ReportScope::Operation(id) => (id.clone(), format!("operation:{id}")),
        ReportScope::Station(id) => (String::new(), format!("station:{id}")),
        ReportScope::M => (String::new(), "config:reports".to_owned()),
        ReportScope::Person(_) => (String::new(), "config:assistant".to_owned()),
        ReportScope::Global => (String::new(), "config:memory".to_owned()),
    }
}

fn audit(
    store: &dyn RegistryBackend,
    action: &str,
    scope: &ReportScope,
    by: &str,
    target: String,
    at: f64,
) -> io::Result<()> {
    let (operation, resource) = audit_scope(scope);
    store.record_audit(&AuditRecord {
        id: uuid::Uuid::new_v4().to_string(),
        actor: by.to_owned(),
        action: action.to_owned(),
        operation,
        resource: Some(resource),
        target,
        at,
    })
}

fn timeline(store: &dyn RegistryBackend, scope: &ReportScope, word: &str, by: &str, at: f64) {
    if let ReportScope::Operation(operation) = scope {
        let _ = store.record_event(&TimelineEvent::new("report", word, operation, at).actor(by));
    }
}

/// What a name in `of` is, as a link: a Report, a Mission or, failing both, evidence.
fn link_to(store: &dyn RegistryBackend, name: &str) -> io::Result<(ReportLink, Option<Report>)> {
    let name = name.trim();
    if name.is_empty() {
        return Err(invalid("a link names what it points at"));
    }
    if let Some(other) = store.report(name)? {
        return Ok((ReportLink::new(ReportLinkKind::Report, name), Some(other)));
    }
    if let Some(handle) = store.resolve_mission(name)? {
        return Ok((ReportLink::mission(handle.mission_id), None));
    }
    Ok((ReportLink::new(ReportLinkKind::Evidence, name), None))
}

/// Refuses a tie to a Report of another scope unless the assessor reads that scope and the
/// Report's handling mark lets it go as far as the compartments; audits the crossing it allows.
fn check_crossing(
    store: &dyn RegistryBackend,
    report: &Report,
    other: &Report,
    a: &Assessment<'_>,
    cx: &Context<'_>,
) -> io::Result<()> {
    if other.scope == report.scope {
        return Ok(());
    }
    if !(cx.reads)(&other.scope) {
        return Err(invalid("that report is in a scope you may not read"));
    }
    cx.settings
        .permits(report, "compartments")
        .and_then(|()| cx.settings.permits(other, "compartments"))
        .map_err(invalid)?;
    audit(
        store,
        CROSS_ACTION,
        &report.scope,
        a.by,
        format!("{} to {}", report.id, other.scope),
        a.at,
    )
}

fn resolution(by: &str, at: f64, outcome: &str, note: String) -> ReportResolution {
    let mut resolution = ReportResolution::new(by, at);
    resolution.outcome = Some(outcome.to_owned());
    resolution.note = Some(note);
    resolution
}

/// Assesses an open Report: audited first, then kept on the Report as the assessment with its
/// reason, the judgement, the credibility and priority, the links the verdict makes (both ways
/// for a tie to a Report), and on the Operation's timeline. `duplicate`, `related` and
/// `no_action` close it; the others leave it `assessed` until what it waits for ends.
///
/// # Errors
///
/// `NotFound` for no such Report; `InvalidInput` for one that is not open, a missing reason, a
/// verdict out of bounds (a time not ahead, a Mission that is not the Operation's, a question
/// that goes further than the Report's handling mark, a priority outside the list), or a tie
/// across scopes the assessor may not make; an audit that cannot be written, or a Registry failure.
pub fn assess(
    store: &dyn RegistryBackend,
    a: &Assessment<'_>,
    cx: &Context<'_>,
) -> io::Result<Report> {
    let stored = store
        .report(a.report)?
        .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "no such report"))?;
    if stored.state != ReportState::Open {
        return Err(invalid(format!(
            "this report is {}: only an open report is assessed",
            ai6_diptel::word_of(&stored.state)
        )));
    }
    if a.reason.trim().is_empty() {
        return Err(invalid("an assessment needs its reason"));
    }
    let proposal = stored.is_proposal();
    if matches!(a.verdict, Verdict::Accepted) && !proposal {
        return Err(invalid("only what is proposed of a known kind is accepted"));
    }
    if proposal && !matches!(a.verdict, Verdict::Accepted | Verdict::NoAction) {
        return Err(invalid(
            "a proposal of a known kind is accepted, or closed with no_action",
        ));
    }
    if let Some(priority) = a.priority
        && !cx.settings.priorities.iter().any(|each| each == priority)
    {
        return Err(invalid(
            "a priority is one of the deployment's, most urgent first",
        ));
    }
    if a.credibility.is_some_and(|value| !(1..=6).contains(&value)) {
        return Err(invalid("credibility is 1 to 6"));
    }
    if let Some(role) = a.role {
        if !matches!(a.verdict, Verdict::Mission { .. }) {
            return Err(invalid("a role is chosen only with a mission assessment"));
        }
        if role.trim().is_empty() {
            return Err(invalid("a role names an Agent role"));
        }
    }
    if (a.agent.is_some() || a.loadouts.is_some()) && !matches!(a.verdict, Verdict::Mission { .. })
    {
        return Err(invalid(
            "an Agent and loadouts are chosen only with a mission assessment",
        ));
    }
    if a.agent.is_some_and(|agent| agent.trim().is_empty()) {
        return Err(invalid("an agent names an Agent's codename"));
    }
    if a.loadouts
        .is_some_and(|names| names.iter().any(|name| name.trim().is_empty()))
    {
        return Err(invalid("a loadout names a catalog entry"));
    }
    if a.referring.is_some() && !matches!(a.verdict, Verdict::Decision { .. }) {
        return Err(invalid(
            "a recommendation and an expiry go only with a decision assessment",
        ));
    }
    if let Some(referring) = &a.referring {
        check_reason(referring.reason, &store.limits().approvals)?;
    }
    let operation = stored.scope.operation().map(str::to_owned);
    // What the verdict ties the Report to counts toward `1`, so it is read before the change.
    let corroborated = |links: &[ReportLink]| {
        links
            .iter()
            .any(|link| matches!(link.kind, ReportLinkKind::Report | ReportLinkKind::Evidence))
    };
    let mut tie: Option<ReportLink> = None;
    let mut other: Option<Report> = None;
    match &a.verdict {
        Verdict::Duplicate { of: name } | Verdict::Related { to: name } => {
            let (link, found) = link_to(store, name)?;
            if link.kind == ReportLinkKind::Report && link.id == stored.id {
                return Err(invalid(
                    "a report is not a duplicate of, or tied to, itself",
                ));
            }
            if let Some(found) = &found {
                check_crossing(store, &stored, found, a, cx)?;
            }
            if let (ReportLinkKind::Mission, Some(operation)) = (link.kind, &operation) {
                check_mission_scope(store, &link.id, operation)?;
            }
            tie = Some(link);
            other = found;
        }
        Verdict::Mission { mission } => match mission {
            Some(name) => {
                let handle = store
                    .resolve_mission(name.trim())?
                    .ok_or_else(|| invalid("no Mission goes by that name"))?;
                if let Some(operation) = &operation {
                    check_mission_scope(store, &handle.mission_id, operation)?;
                }
                tie = Some(ReportLink::mission(handle.mission_id));
            }
            None if stored.item.is_some() => {}
            None => {
                return Err(invalid(
                    "a mission assessment names the Mission proposed or amended for the report",
                ));
            }
        },
        Verdict::Awaiting {
            question,
            via,
            until,
            ..
        } => {
            if question.trim().is_empty() {
                return Err(invalid("awaiting takes the question asked"));
            }
            if !until.is_finite() || *until <= a.at {
                return Err(invalid("awaiting needs a deadline ahead"));
            }
            if let Some(via) = via {
                cx.settings.permits(&stored, via).map_err(invalid)?;
            }
        }
        Verdict::Later { until, condition } => {
            if until.is_some_and(|until| !until.is_finite() || until <= a.at) {
                return Err(invalid("later needs a time ahead"));
            }
            if until.is_none()
                && condition
                    .as_deref()
                    .is_none_or(|text| text.trim().is_empty())
            {
                return Err(invalid("later needs a time ahead or a condition"));
            }
        }
        Verdict::Decision { question } => {
            if question.trim().is_empty() {
                return Err(invalid(
                    "a decision takes the question for those who sign it",
                ));
            }
            if operation.is_none() {
                return Err(invalid(
                    "a decision is asked of the people who may sign in an Operation",
                ));
            }
        }
        Verdict::NoAction | Verdict::Accepted => {}
    }
    if a.credibility == Some(1)
        && !corroborated(&stored.links)
        && !tie
            .as_ref()
            .is_some_and(|link| corroborated(std::slice::from_ref(link)))
    {
        return Err(invalid(
            "credibility 1 (confirmed) needs a link to the corroborating report or evidence",
        ));
    }
    let word = a.verdict.word();
    // Audited first: an assessment that cannot be audited is not given.
    audit(
        store,
        ASSESS_ACTION,
        &stored.scope,
        a.by,
        format!("{} {word}", stored.id),
        a.at,
    )?;
    if let Verdict::Awaiting { via: Some(via), .. } = &a.verdict {
        audit(
            store,
            CROSS_ACTION,
            &stored.scope,
            a.by,
            format!("{} to {via}", stored.id),
            a.at,
        )?;
    }
    if let Verdict::Decision { question } = &a.verdict {
        let request = decision_request(store, &stored, question, a, cx)?;
        tie = Some(ReportLink::new(ReportLinkKind::Decision, request.id));
    }
    let asked = tie
        .as_ref()
        .filter(|link| link.kind == ReportLinkKind::Decision)
        .map(|link| link.id.clone());
    // What a proposal changes is changed after it is audited and before it closes.
    let mut applied = false;
    if matches!(a.verdict, Verdict::Accepted)
        && let Some(proposes) = &stored.proposes
    {
        apply_proposal(store, &stored, proposes, a)?;
        tie = Some(ReportLink::new(
            ReportLinkKind::Report,
            proposes.target.clone(),
        ));
        applied = true;
    }
    // The other Report names this one back, so each lists the other.
    if let Some(other) = &other {
        let back = ReportLink::new(ReportLinkKind::Report, stored.id.clone());
        store.change_report(&other.id, &mut |report| {
            if !report.links.contains(&back) {
                report.links.push(back.clone());
            }
            Ok(())
        })?;
    }
    let outcome: std::cell::Cell<Option<&'static str>> = std::cell::Cell::new(None);
    let report = store.change_report_rated(
        &stored.id,
        &mut |report| {
            if report.state != ReportState::Open {
                return Err(invalid("this report was assessed meanwhile"));
            }
            let mut assessment = ReportAssessment::new(word, a.by, a.at);
            assessment.comment = Some(a.reason.to_owned());
            assessment.judgement = a.judgement;
            assessment.role = a.role.map(str::to_owned);
            assessment.agent = a.agent.map(str::to_owned);
            assessment.loadouts = a.loadouts.map(<[String]>::to_vec);
            report.updated = a.at.max(report.created);
            if let Some(credibility) = a.credibility {
                report.credibility = Some(credibility);
            }
            if let Some(priority) = a.priority {
                report.priority = Some(priority.to_owned());
            }
            if let Some(link) = &tie
                && !report.links.contains(link)
            {
                report.links.push(link.clone());
            }
            let close = |report: &mut Report, kind: &'static str, note: String| {
                outcome.set(Some(kind));
                report.state = ReportState::Closed;
                report.resolution = Some(resolution(a.by, a.at, kind, note));
            };
            match &a.verdict {
                Verdict::Mission { .. } | Verdict::Decision { .. } => {
                    report.state = ReportState::Assessed;
                    if let Verdict::Decision { question } = &a.verdict {
                        assessment.waits_for = Some(question.clone());
                    }
                }
                Verdict::Awaiting {
                    question,
                    of,
                    until,
                    ..
                } => {
                    report.state = ReportState::Assessed;
                    report.deadline = Some(*until);
                    assessment.until = Some(*until);
                    assessment.waits_for = Some(match of {
                        Some(of) => format!("{question} (asked of {of})"),
                        None => question.clone(),
                    });
                }
                Verdict::Later { until, condition } => {
                    report.state = ReportState::Assessed;
                    if let Some(until) = until {
                        report.deadline = Some(*until);
                    }
                    assessment.until = *until;
                    assessment.waits_for = condition.clone();
                }
                Verdict::Duplicate { of } => {
                    close(report, "duplicate", format!("duplicate of {}", of.trim()));
                }
                Verdict::Related { to } => {
                    close(report, "related", format!("related to {}", to.trim()));
                }
                Verdict::NoAction => close(report, "no_action", a.reason.to_owned()),
                Verdict::Accepted if applied => {
                    close(report, "accepted", a.reason.to_owned());
                }
                Verdict::Accepted => {
                    report.state = ReportState::Standing;
                    report.updated_by = Some(a.by.to_owned());
                }
            }
            report.assessment = Some(assessment);
            Ok(())
        },
        &mut |_, source| {
            outcome
                .get()
                .is_some_and(|outcome| rate(source, outcome, cx.settings, a.at))
        },
    );
    let report = match report {
        Ok(report) => report,
        Err(error) => {
            // Another assessment came first: nobody is left with a question nothing waits for.
            if let Some(asked) = &asked
                && let Err(error) =
                    withdraw(store, &stored, asked, "it was assessed meanwhile", a.at)
            {
                tracing::warn!("the question {asked:?} was not withdrawn: {error}");
            }
            return Err(error);
        }
    };
    timeline(store, &report.scope, word, a.by, a.at);
    Ok(report)
}

/// Carries out what `proposal` asks of the Report it targets: its words as that Report's next
/// revision, or the target forgotten (a memory) or retired (anything else known).
fn apply_proposal(
    store: &dyn RegistryBackend,
    proposal: &Report,
    proposes: &ReportProposes,
    a: &Assessment<'_>,
) -> io::Result<()> {
    let target = store
        .report(&proposes.target)?
        .filter(|target| target.scope == proposal.scope && target.kind == proposal.kind)
        .ok_or_else(|| invalid("what it changes is gone: close it with no_action"))?;
    if target.state != ReportState::Standing {
        return Err(invalid(
            "what it changes is no longer standing: close it with no_action",
        ));
    }
    if proposes.forget {
        if target.revision != proposes.revision {
            return Err(invalid(format!(
                "what it changes has moved on to revision {}: close it with no_action",
                target.revision
            )));
        }
        if target.kind == "memory" {
            store.forget_report(&target.id, Some(proposes.revision))?;
        } else {
            store.change_report(&target.id, &mut |report| {
                report.state = ReportState::Closed;
                let mut ended = ReportResolution::new(a.by, a.at);
                ended.outcome = Some(RETIRED.to_owned());
                ended.note = Some(a.reason.to_owned());
                report.resolution = Some(ended);
                report.updated = a.at.max(report.created);
                report.updated_by = Some(a.by.to_owned());
                Ok(())
            })?;
        }
        return Ok(());
    }
    let mut next = target;
    next.title = proposal.title.clone();
    next.summary = proposal.summary.clone();
    next.topics = proposal.topics.clone();
    next.text = proposal.text.clone();
    next.compartments = proposal.compartments.clone();
    next.filer = proposal.filer.clone();
    next.exposures = proposal.exposures.clone();
    next.updated = a.at.max(next.created);
    next.updated_by = Some(a.by.to_owned());
    store.write_report(&next, proposes.revision)?;
    Ok(())
}

/// Refuses a Mission that is not `operation`'s.
fn check_mission_scope(
    store: &dyn RegistryBackend,
    mission: &str,
    operation: &str,
) -> io::Result<()> {
    let mine = store
        .filed_brief(mission)?
        .is_some_and(|filed| filed.brief.operation.as_deref() == Some(operation));
    if mine {
        Ok(())
    } else {
        Err(invalid("that Mission is not in the report's Operation"))
    }
}

/// `text` as the reason of a request, cut to what one holds.
fn question_text<'q>(text: &'q str, limits: &ApprovalLimits) -> &'q str {
    let text = text.trim();
    let mut cut = text.len().min(limits.reason_bytes.or_max());
    while !text.is_char_boundary(cut) {
        cut -= 1;
    }
    &text[..cut]
}

/// Files the green ink request a `decision` assessment asks: kind `decision`, its target the
/// Report, its reason the question. Each assessment asks a question of its own, also two of one
/// Report in the same second.
fn decision_request(
    store: &dyn RegistryBackend,
    report: &Report,
    question: &str,
    a: &Assessment<'_>,
    cx: &Context<'_>,
) -> io::Result<ApprovalRequest> {
    let operation = report
        .scope
        .operation()
        .ok_or_else(|| invalid("a decision is asked in an Operation"))?;
    let limits = store.limits().approvals.clone();
    let to_identity = |_| invalid("a report's ID names the request's Mission");
    let request = ApprovalRequest::try_new(
        operation,
        MissionId::try_new(report.id.clone()).map_err(to_identity)?,
        RunId::try_new(DECISION_RUN).map_err(to_identity)?,
        cx.agent,
        ActionScope::try_new(DECISION_KIND, format!("report:{}", report.id))?,
        question_text(question, &limits),
        &format!("{}#{}", report.id, uuid::Uuid::new_v4().simple()),
        &limits,
    )?
    .expiring(a.at, cx.request_ttl);
    // Kept before the request: whoever finds the question finds what its charge says of it.
    if let Some(referring) = &a.referring {
        let referral = Referral::new(
            request.id.clone(),
            operation,
            report.id.clone(),
            a.by,
            referring,
        );
        store.keep_referral(&under_rejection(store, report, referral, a.at)?)?;
    }
    match store.request_approval(&request)? {
        ApprovalStatus::Pending(stored) => Ok(stored),
        ApprovalStatus::Decided(approval) => Ok(approval.request),
    }
}

/// The questions asked of `report`, by the ID of their requests, the newest first.
fn questions_of(report: &Report) -> impl Iterator<Item = &str> {
    let links = report.links.iter().rev();
    links
        .filter(|link| link.kind == ReportLinkKind::Decision)
        .map(|link| link.id.as_str())
}

/// The last rejection by a person of a question asked of `report`: who, when and their note. One
/// that was asked again since stands on its referral ([`asked_again_after_rejection`]) and counts
/// as well.
///
/// # Errors
///
/// `InvalidData` for a decision that does not read; I/O errors otherwise.
pub fn last_rejection(
    store: &dyn RegistryBackend,
    report: &Report,
    now: f64,
) -> io::Result<Option<Rejection>> {
    let Some(operation) = report.scope.operation() else {
        return Ok(None);
    };
    let mut last: Option<Rejection> = None;
    for question in questions_of(report) {
        let decided = match store.approval(operation, question, now)? {
            Some(ApprovalStatus::Decided(approval)) => Rejection::of(&approval),
            _ => None,
        };
        let kept = store
            .referral(operation, question)?
            .and_then(|referral| referral.rejected);
        for rejection in decided.into_iter().chain(kept) {
            if last.as_ref().is_none_or(|last| last.at < rejection.at) {
                last = Some(rejection);
            }
        }
    }
    Ok(last)
}

/// `referral` of a question on `report` with what a person last rejected about it. Its expiry only
/// parks it until a person opens the Report, and so it does when an earlier decision, or when a
/// person opened it, cannot be read.
fn under_rejection(
    store: &dyn RegistryBackend,
    report: &Report,
    mut referral: Referral,
    now: f64,
) -> io::Result<Referral> {
    fn unread<T>(error: io::Error) -> io::Result<Option<T>> {
        if error.kind() == io::ErrorKind::InvalidData {
            Ok(None)
        } else {
            Err(error)
        }
    }
    let Some(rejection) = last_rejection(store, report, now)
        .map(Some)
        .or_else(unread)?
    else {
        return Ok(referral.parking("an earlier decision on its report cannot be read"));
    };
    let Some(rejection) = rejection else {
        return Ok(referral);
    };
    let opened = store.opening(&report.id).or_else(unread)?;
    if opened.is_none_or(|opening| opening.at < rejection.at) {
        referral = referral.parking(format!(
            "{} rejected an earlier question on its report, and no person has opened the report \
             since",
            rejection.by
        ));
    }
    referral.rejected = Some(rejection);
    Ok(referral)
}

/// The question `report` waits for, or last waited for, with what its charge said of it: `None`
/// for a Report no charge referred a question of.
///
/// # Errors
///
/// An error from the Registry.
pub fn referral_about(
    store: &dyn RegistryBackend,
    report: &Report,
    now: f64,
) -> io::Result<Option<Referral>> {
    let decision = report
        .assessment
        .as_ref()
        .is_some_and(|assessment| assessment.verdict == "decision");
    let (true, Some(operation), Some(question)) = (
        decision,
        report.scope.operation(),
        questions_of(report).next(),
    ) else {
        return Ok(None);
    };
    match store.approval(operation, question, now)? {
        Some(status) => referral_of(store, &status),
        None => Ok(None),
    }
}

/// Why nothing waits for the question of `request` any more, when nothing does: its Report was
/// opened again, is closed or is gone. `None` for a request that is no question on a Report.
///
/// # Errors
///
/// An error from the Registry.
pub fn question_over(
    store: &dyn RegistryBackend,
    request: &ApprovalRequest,
) -> io::Result<Option<&'static str>> {
    if request.scope.kind != DECISION_KIND || request.run.as_str() != DECISION_RUN {
        return Ok(None);
    }
    let Some(report) = store.report(request.mission.as_str())? else {
        return Ok(Some("its report is gone"));
    };
    let waits = report.state == ReportState::Assessed
        && questions_of(&report).next() == Some(request.id.as_str());
    Ok(match report.state {
        _ if waits => None,
        ReportState::Closed => Some("its report is closed: open the report to ask again"),
        _ => Some(OPENED_AGAIN),
    })
}

/// Why a person cannot write on `request`, when nobody would read it: a question on a Report that
/// no Operation's charge referred.
///
/// # Errors
///
/// An error from the Registry.
pub fn words_refused(
    store: &dyn RegistryBackend,
    request: &ApprovalRequest,
) -> io::Result<Option<&'static str>> {
    if request.scope.kind != DECISION_KIND || request.run.as_str() != DECISION_RUN {
        return Ok(None);
    }
    let answered = store
        .referral(&request.operation, &request.id)?
        .is_some_and(|referral| referral.by.starts_with("charge:operation:"));
    Ok(
        (!answered)
            .then_some("nobody answers it: approve or reject it, and your note goes with it"),
    )
}

/// Shows on `view` of `report` what its charge said of the question it referred and what a person
/// last rejected of it, where the view shows the content. What does not read is left out.
pub fn show_questions(
    store: &dyn RegistryBackend,
    view: &mut ReportView,
    report: &Report,
    now: f64,
) {
    let ReportView::Content(content) = view else {
        return;
    };
    let unread = |error: io::Error| {
        tracing::warn!(%error, "what was asked about report {:?} was not read", report.id);
        None
    };
    content.referred = referral_about(store, report, now).unwrap_or_else(unread);
    let unread = |error: io::Error| {
        tracing::warn!(%error, "what was decided about report {:?} was not read", report.id);
        None
    };
    content.rejected = last_rejection(store, report, now).unwrap_or_else(unread);
}

/// Makes the question `rejected`, which a person rejected and now asks again themselves, wait for
/// a person at its expiry whatever its charge asked of it. Before the request is re-armed, which
/// takes the rejection out of the Registry.
///
/// # Errors
///
/// An error from the Registry.
pub fn asked_again_after_rejection(
    store: &dyn RegistryBackend,
    rejected: &Approval,
) -> io::Result<()> {
    let Some(rejection) = Rejection::of(rejected) else {
        return Ok(());
    };
    let request = &rejected.request;
    if let Some(referral) = store.referral(&request.operation, &request.id)? {
        let mut referral = referral.parking(format!("{} rejected it before", rejection.by));
        referral.rejected = Some(rejection);
        store.keep_referral(&referral)?;
    }
    Ok(())
}

/// Takes back the question `question` of `report` when it still waits: it expires at once and is
/// parked because of `why`, audited first.
fn withdraw(
    store: &dyn RegistryBackend,
    report: &Report,
    question: &str,
    why: &str,
    at: f64,
) -> io::Result<()> {
    let Some(operation) = report.scope.operation() else {
        return Ok(());
    };
    if !matches!(
        store.approval(operation, question, at)?,
        Some(ApprovalStatus::Pending(_))
    ) {
        return Ok(());
    }
    audit(
        store,
        WITHDRAWN_ACTION,
        &report.scope,
        "station:resolution",
        format!("{question} report:{}", report.id),
        at,
    )?;
    let over = match store.amend_approval(operation, question, &Amendment::Withdraw { at }, at) {
        Ok(request) => request.expires_at,
        // A person decided it in the same moment, and that stands.
        Err(error) if error.kind() == io::ErrorKind::AlreadyExists => return Ok(()),
        Err(error) => return Err(error),
    };
    store.approval(operation, question, over)?;
    store.park_referral(operation, question, over, at, why, None)?;
    Ok(())
}

/// A question asked again as the next revision of its request.
#[derive(Debug, Clone, PartialEq)]
pub struct AskedAgain<'a> {
    /// Its new words; `None` keeps the ones it has.
    pub question: Option<&'a str>,
    /// What the charge recommends of it now and asks of its expiry.
    pub referring: Referring<'a>,
}

/// What a charge says to a person who wrote on the question it referred.
#[derive(Debug, Clone, PartialEq)]
pub struct QuestionAnswer<'a> {
    /// The question's green ink request.
    pub request: &'a str,
    /// The charge that referred it, such as `charge:operation:ID`.
    pub by: &'a str,
    /// Whether that charge keeps the Operation now: the questions another Operation's charge
    /// referred while it kept it are then its own.
    pub keeps: bool,
    /// Its words to the person.
    pub text: Option<&'a str>,
    /// The question as it asks it now.
    pub again: Option<AskedAgain<'a>>,
    /// When, as Unix seconds.
    pub at: f64,
    /// How long the revision waits.
    pub request_ttl: Duration,
}

/// Answers a person's words on a question a charge of `operation` referred, or asks it again in
/// other words as the request's next revision, or both. Audited first. The question then waits for
/// a person.
///
/// # Errors
///
/// `NotFound` for a question that is not waiting or is not the charge's; `InvalidInput` when
/// nobody wrote on it, for nothing to say, and for words out of bounds; an audit that cannot be
/// written, or a Registry failure.
pub fn answer_question(
    store: &dyn RegistryBackend,
    operation: &str,
    answer: &QuestionAnswer<'_>,
) -> io::Result<ApprovalRequest> {
    let missing = || {
        io::Error::new(
            io::ErrorKind::NotFound,
            "no question of yours waits under that ID",
        )
    };
    let Some(ApprovalStatus::Pending(request)) =
        store.approval(operation, answer.request, answer.at)?
    else {
        return Err(missing());
    };
    let kept = store
        .referral(operation, answer.request)?
        .filter(|referral| {
            referral.by == answer.by
                || (answer.keeps && referral.by.starts_with("charge:operation:"))
        })
        .ok_or_else(missing)?;
    let report = store.report(&kept.report)?.ok_or_else(missing)?;
    if !request.expects_agent() {
        return Err(invalid(
            "nobody wrote on that question, so there is nothing to answer",
        ));
    }
    if answer.text.is_none() && answer.again.is_none() {
        return Err(invalid("say something, or ask the question again"));
    }
    let say = |action: &str| {
        audit(
            store,
            action,
            &report.scope,
            answer.by,
            format!("{} report:{}", request.id, report.id),
            answer.at,
        )
    };
    let mut standing = request.clone();
    if let Some(again) = &answer.again {
        let limits = store.limits().approvals.clone();
        let question = question_text(again.question.unwrap_or(&request.reason), &limits);
        if question.is_empty() {
            return Err(invalid("a question needs its words"));
        }
        say(REVISED_ACTION)?;
        // First, while the person's words still keep the expiry from enacting anything.
        let next = Referral::new(
            request.id.clone(),
            operation,
            report.id.clone(),
            answer.by,
            &again.referring,
        );
        store.keep_referral(&under_rejection(store, &report, next, answer.at)?)?;
        let revising = Revising::new(
            request.run.clone(),
            question,
            request.scope.target.clone(),
            request.links.clone(),
            answer.at,
            answer.at + answer.request_ttl.as_secs_f64(),
        );
        standing = store.amend_approval(
            operation,
            &request.id,
            &Amendment::Revise(revising),
            answer.at,
        )?;
        let asked = again.question.map(|question| question.trim().to_owned());
        store.change_report(&report.id, &mut |report| {
            if let (Some(asked), Some(assessment)) = (&asked, &mut report.assessment) {
                assessment.waits_for = Some(asked.clone());
            }
            Ok(())
        })?;
        timeline(
            store,
            &report.scope,
            "question_revised",
            answer.by,
            answer.at,
        );
    }
    if let Some(text) = answer.text {
        say(REPLIED_ACTION)?;
        let reply = Amendment::Reply {
            by: answer.by.to_owned(),
            text: text.to_owned(),
            at: answer.at,
        };
        standing = store.amend_approval(operation, &request.id, &reply, answer.at)?;
        timeline(
            store,
            &report.scope,
            "question_answered",
            answer.by,
            answer.at,
        );
    }
    Ok(standing)
}

/// Counts the closing of a Report with `outcome` toward its `source`, by the deployment's rule,
/// and re-rates the source when its tally reaches the number of Reports the rule asks for.
/// `false`, leaving the source as it was, for an outcome the rule does not count.
pub fn rate(source: &mut ReportSource, outcome: &str, settings: &ReportSettings, at: f64) -> bool {
    if !settings.rating_counts.iter().any(|each| each == outcome) {
        return false;
    }
    source.counted = source.counted.saturating_add(1);
    if settings.rating_confirms.iter().any(|each| each == outcome) {
        source.confirmed = source.confirmed.saturating_add(1);
    }
    if source.counted >= settings.rating_min_reports.max(1) {
        source.reliability =
            reliability_of(source.confirmed, source.counted, &settings.rating_bands);
        source.rated = at;
    }
    true
}

/// The reliability `confirmed` of `counted` earns: the first letter among `A` to `D` whose band
/// (percent) it reaches, else `E`.
pub fn reliability_of(confirmed: u32, counted: u32, bands: &[u8]) -> Reliability {
    let percent = if counted == 0 {
        0.0
    } else {
        f64::from(confirmed) * 100.0 / f64::from(counted)
    };
    let letters = [
        Reliability::A,
        Reliability::B,
        Reliability::C,
        Reliability::D,
    ];
    letters
        .into_iter()
        .zip(bands)
        .find(|(_, band)| percent >= f64::from(**band))
        .map_or(Reliability::E, |(letter, _)| letter)
}

/// A source's record and the closed Reports its rating rests on.
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq)]
pub struct SourceStanding {
    /// The record: its reliability and tally.
    pub source: ReportSource,
    /// Its closed Reports, with the outcome of each in its resolution, most urgent first.
    pub behind: Vec<Report>,
}

/// The source `key` with the closed Reports behind its rating. Reports dropped after
/// `keep_closed` are gone from the list but stay in the tally.
///
/// # Errors
///
/// An error from the Registry.
pub fn standing(store: &dyn RegistryBackend, key: &str) -> io::Result<SourceStanding> {
    Ok(SourceStanding {
        source: store.report_source(key)?,
        behind: store.reports(
            &ReportFilter::all()
                .from_source(key)
                .in_state(ReportState::Closed),
        )?,
    })
}

/// [`reopen`] by a person: a question a charge asks of the Report from then on is no longer bound
/// by what a person rejected before.
///
/// # Errors
///
/// As [`reopen`].
pub fn reopen_by_person(
    store: &dyn RegistryBackend,
    id: &str,
    by: &str,
    why: &str,
    at: f64,
) -> io::Result<Report> {
    let report = reopen(store, id, by, why, at)?;
    // Not kept, the next question of a charge waits for a person: the report is open either way.
    if let Err(error) = store.keep_opening(&Opening::new(id, by, at)) {
        tracing::warn!("that a person opened report {id:?} was not kept: {error}");
    }
    Ok(report)
}

/// Opens an assessed or closed Report again, audited first, with `why`; its assessment stays as
/// the last one given and its resolution is dropped. This is how an answer to an `awaiting`
/// question, or a met `later` condition, brings a Report back. A question it still waited for is
/// withdrawn. For a person, [`reopen_by_person`].
///
/// # Errors
///
/// `NotFound` for no such Report; `InvalidInput` for one already open or no reason; an audit that
/// cannot be written, or a Registry failure.
pub fn reopen(
    store: &dyn RegistryBackend,
    id: &str,
    by: &str,
    why: &str,
    at: f64,
) -> io::Result<Report> {
    let stored = store
        .report(id)?
        .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "no such report"))?;
    if stored.state == ReportState::Open {
        return Err(invalid("this report is open already"));
    }
    if why.trim().is_empty() {
        return Err(invalid("reopening a report needs its reason"));
    }
    audit(
        store,
        REOPEN_ACTION,
        &stored.scope,
        by,
        format!(
            "{id} {}",
            crate::bounds::one_line_cut(why.trim(), crate::bounds::Limit::at(200))
        ),
        at,
    )?;
    // Before the Report opens: no question of it is left for a person when another is asked.
    if let Some(question) = questions_of(&stored).next() {
        withdraw(store, &stored, question, OPENED_AGAIN, at)?;
    }
    let report = store.change_report(id, &mut |report| {
        if report.state == ReportState::Open {
            return Err(invalid("this report was opened meanwhile"));
        }
        report.state = ReportState::Open;
        report.resolution = None;
        report.updated = at.max(report.created);
        Ok(())
    })?;
    timeline(store, &report.scope, "reopened", by, at);
    Ok(report)
}

/// Opens again the assessed Reports `filter` matches whose `awaiting` deadline or `later` time
/// has come, audited, and returns them.
///
/// # Errors
///
/// An error from the Registry.
pub fn reopen_due(
    store: &dyn RegistryBackend,
    filter: ReportFilter,
    now: f64,
) -> io::Result<Vec<Report>> {
    let mut opened = Vec::new();
    for report in store.reports(&filter.in_state(ReportState::Assessed))? {
        if let Some(why) = due(&report, now) {
            opened.extend(reopen_if_assessed(store, &report, why, now)?);
        }
    }
    Ok(opened)
}

/// Why an assessed Report is due to open again at `now`, when it is.
fn due(report: &Report, now: f64) -> Option<&'static str> {
    let assessment = report.assessment.as_ref()?;
    if !assessment.until.is_some_and(|until| until <= now) {
        return None;
    }
    match assessment.verdict.as_str() {
        "awaiting" => Some("deadline reached"),
        "later" => Some("time reached"),
        _ => None,
    }
}

/// What a pass found: Reports closed because what they were assessed into ended, and Reports
/// opened again.
#[non_exhaustive]
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Swept {
    /// The Reports it closed.
    pub closed: Vec<Report>,
    /// The Reports it opened again, at their deadline or time, or because nobody signed.
    pub reopened: Vec<Report>,
}

/// What an Operation lets the expiry do now with a question its charge referred.
#[derive(Debug, Clone, PartialEq)]
pub struct ExpiryRules {
    /// Why a recommendation may not be enacted; `None` where it may.
    pub enact_refusal: Option<String>,
    /// How many times the expiry asks one question again.
    pub re_asks: Limit,
    /// How long a question asked again waits.
    pub request_ttl: Duration,
    /// How long what the expiry approves covers its step.
    pub approval_ttl: Duration,
}

/// The [`ExpiryRules`] of an Operation, asked at each expiry; `None` leaves its questions to
/// another pass.
pub type RulesOf<'a> = &'a dyn Fn(&str) -> Option<ExpiryRules>;

/// Brings every assessed Report up to date: closes those whose Mission has settled or whose
/// green ink request is signed, and opens again those whose `awaiting` deadline or `later` time
/// has come, or whose request expired unsigned. Each is audited. Safe to run from every Station
/// as often as it likes: a Report that is not assessed any more is left alone, and so is one whose
/// expired question a charge referred, which takes an Operation's rules ([`sweep_under`]).
///
/// # Errors
///
/// An error from the Registry.
pub fn sweep(
    store: &dyn RegistryBackend,
    now: f64,
    settings: &ReportSettings,
) -> io::Result<Swept> {
    sweep_matching(store, ReportFilter::all(), now, settings)
}

/// [`sweep`], which also carries out what the charge of each Operation asked of a question it
/// referred that expired unsigned, as far as `rules` lets it: the question is settled as
/// recommended, signed by the expiry and closing its Report, or asked again, or stays expired and
/// parked with the reason kept on its [`Referral`]. Each is audited and on the timeline.
///
/// # Errors
///
/// An error from the Registry.
pub fn sweep_under(
    store: &dyn RegistryBackend,
    now: f64,
    settings: &ReportSettings,
    rules: RulesOf<'_>,
) -> io::Result<Swept> {
    sweep_pages(store, ReportFilter::all(), now, settings, Some(rules))
}

/// [`sweep`], over the assessed Reports `filter` matches.
///
/// # Errors
///
/// An error from the Registry.
pub fn sweep_matching(
    store: &dyn RegistryBackend,
    filter: ReportFilter,
    now: f64,
    settings: &ReportSettings,
) -> io::Result<Swept> {
    sweep_pages(store, filter, now, settings, None)
}

fn sweep_pages(
    store: &dyn RegistryBackend,
    filter: ReportFilter,
    now: f64,
    settings: &ReportSettings,
    rules: Option<RulesOf<'_>>,
) -> io::Result<Swept> {
    let mut swept = Swept::default();
    let filter = filter.in_state(ReportState::Assessed);
    // The Registry answers a page at a time: each page is read after the Reports of the earlier
    // ones that stayed assessed (the ones closed or reopened no longer match).
    let mut staying = 0;
    loop {
        let page = store.reports(&filter.clone().skipping(staying))?;
        if page.is_empty() {
            break;
        }
        for report in &page {
            let before = (swept.closed.len(), swept.reopened.len());
            sweep_one(store, report, now, settings, rules, &mut swept)?;
            if before == (swept.closed.len(), swept.reopened.len()) {
                staying += 1;
            }
        }
    }
    Ok(swept)
}

/// Closes or reopens one assessed `report` if what it waits for has happened.
fn sweep_one(
    store: &dyn RegistryBackend,
    report: &Report,
    now: f64,
    settings: &ReportSettings,
    rules: Option<RulesOf<'_>>,
    swept: &mut Swept,
) -> io::Result<()> {
    let Some(assessment) = &report.assessment else {
        return Ok(());
    };
    match assessment.verdict.as_str() {
        "mission" => {
            if let Some((outcome, note)) = mission_ended(store, report)? {
                swept.closed.extend(close(
                    store,
                    report,
                    "mission",
                    (outcome, note),
                    now,
                    settings,
                )?);
            }
        }
        "decision" => match decision_state(store, report, now, rules)? {
            Some(Signed::Closed(outcome, note)) => {
                swept.closed.extend(close(
                    store,
                    report,
                    "decision",
                    (outcome, note),
                    now,
                    settings,
                )?);
            }
            Some(Signed::Unsigned) => {
                swept.reopened.extend(reopen_if_assessed(
                    store,
                    report,
                    "request expired unsigned",
                    now,
                )?);
            }
            None => {}
        },
        _ => {
            if let Some(why) = due(report, now) {
                swept
                    .reopened
                    .extend(reopen_if_assessed(store, report, why, now)?);
            }
        }
    }
    Ok(())
}

/// Closes the Reports assessed `mission` that name the Mission `mission_id` once it has settled:
/// the same as [`sweep`] but for one Mission, for the Station that has just filed its outcome.
///
/// # Errors
///
/// An error from the Registry.
pub fn mission_settled(
    store: &dyn RegistryBackend,
    mission_id: &str,
    now: f64,
    settings: &ReportSettings,
) -> io::Result<Vec<Report>> {
    Ok(sweep_matching(
        store,
        ReportFilter::all().about_mission(mission_id),
        now,
        settings,
    )?
    .closed)
}

/// How the Missions of a Report assessed `mission` stand: `None` until every one has settled,
/// then the outcome of the last one linked and what it says.
fn mission_ended(
    store: &dyn RegistryBackend,
    report: &Report,
) -> io::Result<Option<(&'static str, String)>> {
    let mut last = None;
    for link in report
        .links
        .iter()
        .filter(|link| link.kind == ReportLinkKind::Mission)
    {
        let uid = store
            .resolve_mission(&link.id)?
            .map_or_else(|| link.id.clone(), |handle| handle.mission_id);
        let Some(filed) = store.filed_brief(&uid)? else {
            return Ok(None);
        };
        // A brief filed lost, because its Station went dark, may still be settled by it.
        let lost = filed
            .outcome
            .as_ref()
            .is_some_and(super::outcome::MissionOutcome::is_lost);
        match (filed.state, lost) {
            (BriefState::Done, _) => {
                last = Some(("mission_done", format!("Mission {uid} settled done")))
            }
            (BriefState::Failed, false) => {
                last = Some(("mission_failed", format!("Mission {uid} settled failed")));
            }
            _ => return Ok(None),
        }
    }
    Ok(last)
}

enum Signed {
    /// Approved or rejected: the outcome and what it says.
    Closed(&'static str, String),
    /// Nobody signed before the request expired.
    Unsigned,
}

/// Where the green ink request of a Report assessed `decision` stands, once `rules` carried out
/// what its charge asked of an expiry that has come.
fn decision_state(
    store: &dyn RegistryBackend,
    report: &Report,
    now: f64,
    rules: Option<RulesOf<'_>>,
) -> io::Result<Option<Signed>> {
    let (Some(operation), Some(question)) = (report.scope.operation(), questions_of(report).next())
    else {
        return Ok(None);
    };
    let Some(ApprovalStatus::Decided(approval)) = store.approval(operation, question, now)? else {
        return Ok(None);
    };
    if approval.decision != Decision::Expired {
        return signed(store, &approval);
    }
    let referral = match store.referral(operation, question) {
        Ok(Some(referral)) => referral,
        Ok(None) => return Ok(Some(Signed::Unsigned)),
        // One this build cannot read keeps its question where it is, and holds up no other.
        Err(error) if error.kind() == io::ErrorKind::InvalidData => {
            tracing::warn!("green ink request {question:?} expired: {error}");
            return Ok(None);
        }
        Err(error) => return Err(error),
    };
    if referral.parked_since(&approval).is_some() {
        return Ok(None);
    }
    let Some(rules) = rules.and_then(|rules| rules(operation)) else {
        return Ok(None);
    };
    match expire(store, report, &approval, &referral, &rules, now)? {
        Some(settled) => signed(store, &settled),
        None => Ok(None),
    }
}

/// How a decided `approval` closes the Report it was asked for. One the expiry signed names the
/// charge whose recommendation it was, and no person.
fn signed(store: &dyn RegistryBackend, approval: &Approval) -> io::Result<Option<Signed>> {
    let (outcome, done) = match approval.decision {
        Decision::Approved => ("decision_approved", "approved"),
        Decision::Rejected => ("decision_rejected", "rejected"),
        _ => return Ok(None),
    };
    let request = &approval.request;
    let by = if approval.signer == EXPIRY_SIGNER {
        store
            .referral(&request.operation, &request.id)
            .ok()
            .flatten()
            .map(|referral| referral.by)
    } else {
        None
    };
    let note = by.map_or_else(
        || format!("{done} by {}", approval.signer),
        |by| format!("{done} at its expiry, as {by} recommended: no person decided it"),
    );
    Ok(Some(Signed::Closed(outcome, note)))
}

/// Carries out what the charge asked of a question that expired unsigned, or parks it and says
/// why. The settled request, when this call settled it: a person who asked it again meanwhile, or
/// another Station that met it first, leaves nothing to do.
fn expire(
    store: &dyn RegistryBackend,
    report: &Report,
    approval: &Approval,
    referral: &Referral,
    rules: &ExpiryRules,
    now: f64,
) -> io::Result<Option<Approval>> {
    let request = &approval.request;
    let (operation, id) = (request.operation.as_str(), request.id.as_str());
    // Written with the act, so neither stands without the other.
    let said = |action: &str| {
        let target = format!("{id} report:{}", report.id);
        let mut said = AuditRecord::of_expiry(action, operation, id, approval.at, target, now);
        said.resource = Some(audit_scope(&report.scope).1);
        said
    };
    let show = |word: &str| timeline(store, &report.scope, word, EXPIRY_SIGNER, now);
    let words = request.unanswered_words().map(unanswered);
    let parks = match (referral.on_expiry, referral.recommended) {
        _ if words.is_some() => words.unwrap_or_default(),
        (OnExpiry::EnactRecommendation, Some(recommended)) => match &rules.enact_refusal {
            Some(refusal) => refusal.clone(),
            None => {
                let note = format!(
                    "the question expired undecided; what {} recommended was enacted",
                    referral.by
                );
                let ruling = match recommended {
                    Recommended::Approve => Ruling::approve(
                        EXPIRY_SIGNER,
                        request.revision,
                        now,
                        now + rules.approval_ttl.as_secs_f64(),
                    )
                    .note(note),
                    Recommended::Reject => {
                        Ruling::reject(EXPIRY_SIGNER, request.revision, now, Some(note))
                    }
                };
                let said = said(ENACTED_ACTION);
                match store.settle_expired_approval(operation, id, &ruling, &said) {
                    Ok(Some(settled)) => {
                        show("enacted");
                        return Ok(Some(settled));
                    }
                    Ok(None) => return Ok(None),
                    Err(error) if refused(&error) => {
                        format!("its recommendation was not enacted: {error}")
                    }
                    Err(error) => return Err(error),
                }
            }
        },
        (OnExpiry::ReAsk, _) if rules.re_asks.allows(u64::from(request.re_asks) + 1) => {
            let why = "it expired undecided, so it is asked again".to_owned();
            let rearming = Rearming::new(EXPIRY_SIGNER, now, Some(why));
            let until = now + rules.request_ttl.as_secs_f64();
            let said = said(RE_ASKED_ACTION);
            match store.rearm_approval_said(operation, id, &rearming, until, Some(&said)) {
                Ok(_) => {
                    show("re_asked");
                    return Ok(None);
                }
                Err(error) if error.kind() == io::ErrorKind::AlreadyExists => return Ok(None),
                Err(error) if refused(&error) => format!("it was not asked again: {error}"),
                Err(error) => return Err(error),
            }
        }
        (OnExpiry::ReAsk, _) => format!(
            "it was asked again as often as [approvals] re_asks allows ({}) and nobody decided it",
            rules.re_asks
        ),
        _ => referral
            .parks_because
            .clone()
            .unwrap_or_else(|| format!("{} asked that it wait for a person", referral.by)),
    };
    let said = said(PARKED_ACTION);
    if store.park_referral(operation, id, approval.at, now, &parks, Some(&said))? {
        show("parked");
    }
    Ok(None)
}

/// Whether the Registry took a change as one it does not allow, and not failed to make it.
fn refused(error: &io::Error) -> bool {
    matches!(
        error.kind(),
        io::ErrorKind::InvalidInput | io::ErrorKind::InvalidData
    )
}

/// Closes `report` if it is still assessed `verdict`, audited, and counts it toward its source.
fn close(
    store: &dyn RegistryBackend,
    report: &Report,
    verdict: &str,
    (outcome, note): (&'static str, String),
    at: f64,
    settings: &ReportSettings,
) -> io::Result<Option<Report>> {
    const BY: &str = "station:resolution";
    audit(
        store,
        CLOSE_ACTION,
        &report.scope,
        BY,
        format!("{} {outcome}", report.id),
        at,
    )?;
    let applied = std::cell::Cell::new(false);
    let assessed = report.assessment.as_ref().map(|assessment| assessment.at);
    // The tally and the closing are stored together, so a crash cannot drop one from the other.
    let closed = store.change_report_rated(
        &report.id,
        &mut |report| {
            let still = report.state == ReportState::Assessed
                && report
                    .assessment
                    .as_ref()
                    .is_some_and(|assessment| assessment.verdict == verdict)
                && report.assessment.as_ref().map(|assessment| assessment.at) == assessed;
            if still {
                applied.set(true);
                report.state = ReportState::Closed;
                report.resolution = Some(resolution(BY, at, outcome, note.clone()));
                report.updated = at.max(report.created);
            }
            Ok(())
        },
        &mut |_, source| applied.get() && rate(source, outcome, settings, at),
    )?;
    if !applied.get() {
        return Ok(None);
    }
    timeline(store, &closed.scope, "closed", BY, at);
    Ok(Some(closed))
}

/// Opens `report` again if it is still assessed.
fn reopen_if_assessed(
    store: &dyn RegistryBackend,
    report: &Report,
    why: &str,
    at: f64,
) -> io::Result<Option<Report>> {
    const BY: &str = "station:clock";
    audit(
        store,
        REOPEN_ACTION,
        &report.scope,
        BY,
        format!("{} {why}", report.id),
        at,
    )?;
    let mut applied = false;
    let opened = store.change_report(&report.id, &mut |report| {
        if report.state == ReportState::Assessed {
            applied = true;
            report.state = ReportState::Open;
            report.deadline = None;
            report.updated = at.max(report.created);
            // Kept with the reopening: a Station that stops before it tells the charge leaves the
            // notice to be sent.
            if report.scope.operation().is_some() {
                report.untold = Some(at);
                report.untold_reason = None;
            }
        }
        Ok(())
    })?;
    if !applied {
        return Ok(None);
    }
    timeline(store, &opened.scope, "reopened", BY, at);
    Ok(Some(opened))
}

#[cfg(test)]
mod tests;

#[cfg(test)]
mod vocabulary_tests {
    use super::*;
    use ai6_diptel::{from_word, word_of};

    #[test]
    fn confidence_vocabulary() {
        for (variant, word) in [
            (Confidence::High, "high"),
            (Confidence::Moderate, "moderate"),
            (Confidence::Low, "low"),
        ] {
            assert_eq!(word_of(&variant), word);
            assert_eq!(from_word::<Confidence>(word), Some(variant));
        }
        assert_eq!(from_word::<Confidence>("unknown-word"), None);
    }
}
