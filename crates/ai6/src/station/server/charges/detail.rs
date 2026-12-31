//! What a charge's events say: one struct for each kind of event, so the Agent is shown named
//! fields in a fixed order, and the Station reads them as such.

use std::fmt;

use serde::Serialize;

use super::super::resources;
use super::area::{AreaSummary, ReportDuty, StuckDetail};
use crate::directorates::m::deliverables::Deliverable;
use crate::directorates::registry::approvals::ThreadKind;
use crate::directorates::registry::cables::CableDelivery;
use crate::directorates::registry::control_note::ControlNote;
use crate::directorates::registry::referrals::Recommended;
use crate::directorates::registry::runs::{Evidence, MissionVerdict, RunInput};

/// A reply as a tool answers it: one line of JSON.
#[cfg(feature = "cables-mcp")]
pub(super) fn reply<T: Serialize + ?Sized>(value: &T) -> Result<String, String> {
    serde_json::to_string(value).map_err(|error| error.to_string())
}

/// What an event is about; the kind of event says which it is.
#[derive(Debug, Serialize)]
#[serde(untagged)]
pub(in crate::station::server) enum Detail {
    /// A Cable delivered to the charge.
    Cable(Delivered),
    /// An Operation's request of a Station, or a Station's answer.
    Request(resources::Detail),
    /// A person's word, or a restart.
    Control(Control),
    /// A Mission that entered `verifying`.
    Verifying(Box<RunDetail>),
    /// A person's approval of a Mission's step that nothing has taken up.
    ApprovalDecided(ApprovalDecided),
    /// A green ink request of the Operation's Missions that its charge decides.
    GreenInk(GreenInkAsked),
    /// What a person wrote on a question the charge referred.
    QuestionWords(QuestionWords),
    /// A brief vetting holds that the Operation's charge settles.
    #[cfg(feature = "cables-mcp")]
    HeldBrief(HeldBriefAsked),
    /// A Mission, or a charge, judged stuck.
    Stuck(StuckDetail),
    /// A condition of the Station, the Sources or an Agent.
    Health(Health),
    /// The open Reports to assess.
    Reports(ReportDuty),
    /// The timer's look at the area.
    Timer(Timer),
    /// A last turn that failed.
    Retry(Retry),
    /// Why triage woke the charge's own Agent.
    Triage(Triage),
}

/// A delivered Cable, which has no `Debug` of its own.
#[derive(Serialize)]
#[serde(transparent)]
pub(in crate::station::server) struct Delivered(pub(super) CableDelivery);

impl fmt::Debug for Delivered {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Delivered({})", self.0.cable_id)
    }
}

/// What a control said.
#[derive(Debug, Serialize)]
#[serde(untagged)]
pub(in crate::station::server) enum Control {
    /// A person asked for the standing Run to end and the next turn to start fresh.
    Restart {
        by: String,
        restart: bool,
        asked_at: f64,
    },
    /// A person's word, or a plain wake.
    Note {
        by: String,
        note: Box<ControlNote>,
        asked_at: f64,
    },
}

/// An approval a person signed whose step is still to be taken: the charge enacts it, or says why
/// it cannot with `approval_not_enacted`.
#[derive(Debug, Clone, Serialize)]
pub(in crate::station::server) struct ApprovalDecided {
    /// The Operation it is in: the charge's own, or one below it that it keeps.
    pub(super) operation: String,
    pub(super) request: String,
    pub(super) mission: String,
    pub(super) agent: String,
    pub(super) kind: String,
    pub(super) target: String,
    pub(super) signer: String,
    pub(super) decided_at: f64,
    pub(super) expires_at: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) note: Option<String>,
    /// Turns of the charge that offered it and left it unused.
    pub(super) passed: u32,
    pub(super) tool: &'static str,
}

/// A green ink request the Operation's charge decides: it reads the Agent's reason (text the Agent
/// wrote) and the step, and decides with `decide_green_ink`. The kinds the Operation asks a person
/// for never reach the charge.
#[derive(Debug, Serialize)]
pub(in crate::station::server) struct GreenInkAsked {
    /// The Operation it is in: the charge's own, or one below it that it keeps.
    pub(super) operation: String,
    pub(super) request: String,
    pub(super) mission: String,
    pub(super) agent: String,
    pub(super) kind: String,
    pub(super) target: String,
    pub(super) reason: String,
    pub(super) options: Vec<GreenInkOption>,
    pub(super) recommended: Option<String>,
    /// The revision it reads; `decide_green_ink` signs that one.
    pub(super) revision: u32,
    pub(super) asked_at: f64,
    pub(super) expires_at: f64,
    pub(super) tool: &'static str,
}

/// What a person wrote on a question the charge referred to those who sign: the question waits for
/// its answer, given with `answer_question`, and is not settled by its expiry until then.
#[derive(Debug, Serialize)]
pub(in crate::station::server) struct QuestionWords {
    /// The Operation it is in: the charge's own, or one below it that it keeps.
    pub(super) operation: String,
    pub(super) request: String,
    pub(super) report: String,
    pub(super) question: String,
    pub(super) recommended: Option<Recommended>,
    /// The revision they read.
    pub(super) revision: u32,
    pub(super) words: Vec<PersonWords>,
    pub(super) expires_at: f64,
    pub(super) tool: &'static str,
}

/// A person's notes sending a question back (`rework`), or a message on it (`say`).
#[derive(Debug, Serialize)]
pub(super) struct PersonWords {
    pub(super) kind: ThreadKind,
    pub(super) by: String,
    pub(super) at: f64,
    pub(super) text: String,
}

/// A held brief the Operation's charge reads and settles with `release_held_brief` or
/// `settle_held_brief`. The title and the findings quote text written outside AI6.
#[cfg(feature = "cables-mcp")]
#[derive(Debug, Serialize)]
pub(in crate::station::server) struct HeldBriefAsked {
    /// The Operation it is in: the charge's own, or one below it that it keeps.
    pub(super) operation: String,
    pub(super) brief: String,
    pub(super) title: String,
    pub(super) held_at: f64,
    pub(super) findings: Vec<crate::directorates::m::vetting::Finding>,
    pub(super) tools: [&'static str; 2],
}

/// An option a green ink request offers.
#[derive(Debug, Serialize)]
pub(super) struct GreenInkOption {
    pub(super) id: String,
    pub(super) target: String,
}

/// A Run as a charge reads it to verify: its brief and final report (untrusted text), what it was
/// to deliver, what the probes found, and what has been decided or recommended.
#[derive(Debug, Clone, Serialize)]
pub(in crate::station::server) struct RunDetail {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) operation: Option<String>,
    pub(super) mission: String,
    pub(super) handle: Option<String>,
    pub(super) number: u32,
    pub(super) station: String,
    pub(super) state: Option<String>,
    pub(super) agent: Option<String>,
    pub(super) brief: Option<BriefText>,
    /// What a standing order's definition gave the Run: its revision and the Source items the
    /// brief lists.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) input: Option<RunInput>,
    pub(super) final_report: Option<String>,
    pub(super) deliverables: Vec<Deliverable>,
    /// What the Station derived the Mission to owe from what it did, apart from what was declared.
    pub(super) derived: Vec<Deliverable>,
    /// What the Run's report said it did and the Station read back.
    pub(super) claimed: Vec<Deliverable>,
    pub(super) evidence: Vec<Evidence>,
    /// What was found of each thing owed, from the latest look at it for this Run: `missing` is a
    /// thing the evidence does not bear out, `unknown` a look that could not be made.
    pub(super) findings: Vec<super::super::verification::Finding>,
    pub(super) verdict: Option<MissionVerdict>,
    pub(super) recommendation: Option<MissionVerdict>,
}

/// The title and the body of a brief.
#[derive(Debug, Clone, Serialize)]
pub(super) struct BriefText {
    pub(super) title: String,
    pub(super) body: String,
}

/// A condition a charge is told of; `flag` names it and `tool` the tool that answers it.
#[derive(Debug, Serialize)]
#[serde(tag = "flag", rename_all = "kebab-case")]
pub(in crate::station::server) enum Health {
    /// A Run that has made no progress for the charge's `stall_after`.
    RunStalled {
        mission: String,
        operation: Option<String>,
        agent: Option<String>,
        state: crate::directorates::m::mission::MissionState,
        quiet_secs: Option<u64>,
        tool: &'static str,
    },
    /// A Source poll that is not finishing.
    SourcePollFrozen {
        source: String,
        since: f64,
        why: String,
        tool: &'static str,
    },
    /// A Sleeper's approved order with a window unfired.
    SleeperUnsettled {
        operation: String,
        sleeper: String,
        since: f64,
        window: i64,
        why: String,
        tool: &'static str,
    },
    /// A tracker instance that does not take writes.
    SourceWriteFailing {
        source: String,
        since: f64,
        why: String,
        tool: &'static str,
    },
    /// An approval a person signed that is still unused after the charge's wakes.
    ApprovalUnconsumed {
        request: String,
        mission: String,
        operation: String,
        wakes: u32,
        expires_at: Option<f64>,
        tool: &'static str,
    },
    /// A green ink request that expired undecided after its re-asks and stays parked: it is not
    /// left to wait silently.
    GreenInkUnanswered {
        request: String,
        mission: String,
        operation: String,
        kind: String,
        target: String,
        by_charge: bool,
        re_asks: u32,
        expired_at: f64,
        tool: &'static str,
    },
    /// An Agent held back.
    Quarantine {
        agent: String,
        operation: Option<String>,
        reason: String,
        by: String,
        lanes: Vec<Lane>,
    },
    /// A Station whose certificate is to be renewed.
    CertificateDue {
        station: String,
        serial: u64,
        why: String,
        tool: &'static str,
    },
    /// A Station that stopped checking in.
    StationDark { station: String, last_check_in: f64 },
}

/// A Mission a quarantine holds, with the Sleeper whose standing Mission it is.
#[derive(Debug, Serialize)]
pub(super) struct Lane {
    pub(super) mission: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) sleeper: Option<String>,
}

/// The timer's look at the area.
#[derive(Debug, Serialize)]
pub(in crate::station::server) struct Timer {
    pub(super) since: f64,
    pub(super) open_work: bool,
    pub(super) area: Option<AreaSummary>,
}

/// A last turn that failed.
#[derive(Debug, Serialize)]
pub(in crate::station::server) struct Retry {
    pub(super) why: &'static str,
    pub(super) failed_turns: u32,
    pub(super) ended: String,
}

/// Why triage woke the charge's own Agent.
#[derive(Debug, Serialize)]
pub(in crate::station::server) struct Triage {
    pub(super) agent: Option<String>,
    pub(super) why: String,
}
