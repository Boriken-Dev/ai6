//! What a charge's harness may do when it asks leave and no person is attached.
//!
//! A charge's harness runs on its Station's host as the Station's account, in the charge's
//! directory, so its built-in tools are host acts: a shell command is the `exec` verb, a file
//! change `write`, a read or a search `read`. With nobody attached, the profile in force judges
//! each ask by those verbs (`host.unattended`, `host.permitted`) and the Agent's clearance:
//! the profile takes it, or the ask is refused naming the rule (a harness turn waits on its answer,
//! so a verb the profile holds for a person is refused, not filed as a request: a person attached
//! to the charge decides it, and `host_exec` and its sibling tools file requests). Every answer is
//! audited before it is given, as `station.host.ask` by `charge:<scope>`, and an ask whose record
//! cannot be written is refused. A person attached answers first.
//!
//! A harness that forwards no ask (Claude Code and Codex answer their own) is held another way:
//! [`offered`] reads the profile before the harness opens, and a verb it does not take leaves the
//! harness at a clearance whose handler offers no tool for it.

use std::sync::Arc;

// typed-boundary: free-form ACP's rawInput is the harness's own tool input, with no schema
use serde_json::Value;

use super::super::DaemonState;
use super::super::attach::HubDecider;
use crate::directorates::m::charges::ChargeScope;
use crate::directorates::m::policies::RepairWay;
use crate::directorates::section_00::acp::{
    PermissionDecider, PermissionDecision, PermissionRequest, command_of,
};
use crate::directorates::section_00::agent::{
    READ_CLEARANCE, clearance_reads_only, clearance_runs_commands,
};
use crate::directorates::section_00::hub::RunTarget;
use crate::directorates::section_00::loadout::RESERVED_SERVERS;
use crate::station::node::act::Act;
use crate::station::node::audit::{AuditSink, record};
use crate::station::node::host::RegistrySink;

/// The audit action of a harness's ask.
const ACTION: &str = "station.host.ask";

/// The decider of a charge's Run, started at `clearance`: the people attached answer what it
/// asks, and with nobody attached the profile in force and the clearance do.
pub(in crate::station::server) fn decider(
    state: &DaemonState,
    scope: &ChargeScope,
    clearance: &str,
) -> Arc<dyn PermissionDecider> {
    HubDecider::deciding(
        &state.hub,
        RunTarget::Charge {
            scope: scope.to_string(),
        },
        Arc::new(Judge {
            state: state.clone(),
            actor: format!("charge:{scope}"),
            clearance: clearance.to_owned(),
        }),
    )
}

/// Judges a charge's harness asks.
struct Judge {
    state: DaemonState,
    actor: String,
    clearance: String,
}

/// What a harness asked: the host verb its tool is, and the words the audit record keeps.
struct Asked {
    /// The verb the profile judges; none for a tool that is no host act.
    verb: Option<&'static str>,
    /// The tool, as the harness titled it.
    tool: String,
    /// The command, or the path the tool names.
    words: Vec<String>,
    /// Whether it is a tool of the Run's own MCP servers, which AI6 judges itself when it is
    /// called.
    own: bool,
    /// The kind the harness reported.
    kind: String,
}

impl Asked {
    fn of(request: &PermissionRequest) -> Self {
        let kind = request.kind.clone().unwrap_or_default();
        let tool = request
            .title
            .clone()
            .or_else(|| request.kind.clone())
            .unwrap_or_else(|| "a tool".to_owned());
        let verb = match kind.as_str() {
            "execute" => Some("exec"),
            "read" | "search" => Some("read"),
            "edit" | "delete" | "move" => Some("write"),
            _ => None,
        };
        let words = match (&request.raw_input, verb) {
            (Some(input), Some("exec")) => command_of(input).into_iter().collect(),
            (Some(input), _) => path_of(input).into_iter().collect(),
            (None, _) => Vec::new(),
        };
        let own = RESERVED_SERVERS
            .iter()
            .any(|server| tool.starts_with(&format!("mcp__{server}__")));
        Self {
            verb,
            tool,
            words,
            own,
            kind,
        }
    }
}

/// The path a file tool's input names.
// typed-boundary: free-form ACP's rawInput is the harness's own tool input, with no schema
fn path_of(input: &Value) -> Option<String> {
    ["file_path", "path", "notebook_path"]
        .iter()
        // typed-boundary: free-form ACP's rawInput is the harness's own tool input, with no schema
        .find_map(|key| input.get(key).and_then(Value::as_str))
        .map(str::to_owned)
}

/// Why the profile in force does not take `verb` unattended (it holds it for a person's decision or
/// refuses it), or `None` when it takes it.
fn held_by_profile(state: &DaemonState, verb: &str) -> Option<String> {
    match state.config.effective_policy().judge_station_host(verb) {
        Ok(RepairWay::Take) => None,
        Ok(RepairWay::Decide(finding)) => Some(format!(
            "the profile in force holds {verb} for a person's decision and none is attached: {}",
            finding.line()
        )),
        Ok(RepairWay::Refuse(line)) => Some(line),
        Err(error) => Some(error),
    }
}

impl Judge {
    /// Why the ask is refused, or `None` when it may run.
    fn refusal(&self, asked: &Asked) -> Option<String> {
        let Some(verb) = asked.verb else {
            return (!(asked.own || asked.kind == "think")).then(|| {
                format!(
                    "no verb of the profile covers a tool of the kind {:?}: a person attached to the charge decides it",
                    asked.kind
                )
            });
        };
        let commands = matches!(verb, "exec" | "terminal");
        if commands && !clearance_runs_commands(&self.clearance) {
            return Some(format!(
                "the Agent's clearance {:?} runs no commands",
                self.clearance
            ));
        }
        if clearance_reads_only(&self.clearance) && !matches!(verb, "read" | "list") {
            return Some(format!(
                "the Agent's clearance {:?} only reads",
                self.clearance
            ));
        }
        held_by_profile(&self.state, verb)
    }

    /// Writes the record of the answer, as the node writes an act's: before the answer is given.
    fn audit(&self, asked: &Asked, refusal: Option<&str>) -> std::io::Result<()> {
        let limit = self.state.station.limits().node.command_audit_bytes as usize;
        let verb = asked.verb.unwrap_or("tool");
        // A command names what it uses, and may hold a secret the charge was given.
        let mask = super::masker(&self.state, &self.actor);
        let words: Vec<String> = asked.words.iter().map(|word| mask(word)).collect();
        let act = Act::new(&self.actor, &self.state.station_id, verb, &words).limit(limit);
        // The decision stands first and the reason last: a cut takes the end of the reason.
        let decision = if refusal.is_some() {
            "refused"
        } else {
            "allowed"
        };
        let mut beside = format!(
            "decision={decision} tool={:?} kind={:?}",
            mask(&asked.tool),
            asked.kind
        );
        if let Some(reason) = refusal {
            beside.push_str(" reason=");
            beside.push_str(reason);
        }
        RegistrySink(Arc::clone(&self.state.intake)).record(&record(
            &self.state.station_id,
            &self.actor,
            ACTION,
            &act.detail_beside(&beside),
        ))
    }
}

impl PermissionDecider for Judge {
    fn decide(&self, request: &PermissionRequest) -> PermissionDecision {
        let asked = Asked::of(request);
        let refusal = self.refusal(&asked);
        if let Err(error) = self.audit(&asked, refusal.as_deref()) {
            return PermissionDecision::Deny(format!(
                "the ask was refused: its audit record could not be written ({error})"
            ));
        }
        match refusal {
            None => PermissionDecision::Allow,
            Some(reason) => PermissionDecision::Deny(reason),
        }
    }
}

/// What a charge's harness is opened with: the clearance its handler maps to tools, after the
/// profile in force was read.
pub(in crate::station::server) struct Offered {
    /// The clearance to start or resume the harness at.
    pub clearance: String,
    /// The verbs the profile does not take that the Agent's clearance would have offered a tool
    /// for, each with the rule's words; empty when the Agent's clearance stands.
    held: Vec<(&'static str, String)>,
    /// The Agent's clearance.
    from: String,
}

/// The clearances a profile can leave a harness at: no command tool, and no tool that changes a
/// file either.
pub(super) const NARROWER: [&str; 2] = ["desk", READ_CLEARANCE];

/// The clearance a charge's harness is opened at, given the Agent's `clearance` and the profile in
/// force now.
///
/// Claude Code and Codex answer their own permission asks, so the profile cannot judge a call of
/// theirs: it decides what they are offered. A profile that does not take `exec` leaves no command
/// tool (`desk`). One that does not take `write` leaves no tool that changes a file, and a command
/// changes files, so it leaves neither (`read`). Anything the Agent's clearance already withholds
/// stays withheld, and a verb the profile takes changes nothing. `holds` are those of [`NARROWER`]
/// the handler can hold a Run at. One that cannot be held to reading but can go without commands
/// (Antigravity CLI) goes without them when the profile does not take `exec`; when the handler can
/// hold none the profile leaves, the Agent's stands.
pub(in crate::station::server) fn offered(
    state: &DaemonState,
    clearance: &str,
    holds: &[&str],
) -> Offered {
    let mut held = Vec::new();
    let mut narrowed = clearance;
    if !clearance_reads_only(clearance)
        && let Some(why) = held_by_profile(state, "write")
    {
        held.push(("write", why));
        narrowed = READ_CLEARANCE;
    }
    if clearance_runs_commands(clearance)
        && let Some(why) = held_by_profile(state, "exec")
    {
        held.push(("exec", why));
        if clearance_runs_commands(narrowed) {
            narrowed = NARROWER[0];
        }
    }
    // A handler that cannot hold a Run to the narrower clearance (an `acp` agent forwards its asks to
    // [`decider`] instead) keeps the Agent's.
    if narrowed != clearance && !holds.contains(&narrowed) {
        held.retain(|(verb, _)| *verb == "exec" && holds.contains(&NARROWER[0]));
        narrowed = if held.is_empty() {
            clearance
        } else {
            NARROWER[0]
        };
    }
    Offered {
        clearance: narrowed.to_owned(),
        held,
        from: clearance.to_owned(),
    }
}

impl Offered {
    /// Whether the profile took tools from the harness that its Agent's clearance offers.
    pub(in crate::station::server) fn narrowed(&self) -> bool {
        !self.held.is_empty()
    }

    /// Records, before the harness opens, what it is not offered and which rule says so, as
    /// `station.host.ask` by `charge:<scope>` with `decision=narrowed`.
    pub(in crate::station::server) fn audit(
        &self,
        state: &DaemonState,
        scope: &ChargeScope,
    ) -> std::io::Result<()> {
        if !self.narrowed() {
            return Ok(());
        }
        let actor = format!("charge:{scope}");
        let limit = state.station.limits().node.command_audit_bytes as usize;
        let verbs: Vec<String> = self
            .held
            .iter()
            .map(|(verb, _)| (*verb).to_owned())
            .collect();
        let act = Act::new(&actor, &state.station_id, "tool", &verbs).limit(limit);
        let reasons: Vec<&str> = self.held.iter().map(|(_, why)| why.as_str()).collect();
        let beside = format!(
            "decision=narrowed clearance={:?} offered_at={:?} reason={}",
            self.from,
            self.clearance,
            reasons.join("; ")
        );
        RegistrySink(Arc::clone(&state.intake)).record(&record(
            &state.station_id,
            &actor,
            ACTION,
            &act.detail_beside(&beside),
        ))
    }
}
