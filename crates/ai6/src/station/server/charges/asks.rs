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
use crate::directorates::section_00::agent::{clearance_reads_only, clearance_runs_commands};
use crate::directorates::section_00::hub::RunTarget;
use crate::directorates::section_00::loadout::RESERVED_SERVERS;
use crate::station::node::act::Act;
use crate::station::node::audit::{AuditSink, record_with};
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
        match self
            .state
            .config
            .effective_policy()
            .judge_station_host(verb)
        {
            Ok(RepairWay::Take) => None,
            Ok(RepairWay::Decide(finding)) => Some(format!(
                "the profile in force holds {verb} for a person's decision and none is attached: {}",
                finding.line()
            )),
            Ok(RepairWay::Refuse(line)) => Some(line),
            Err(error) => Some(error),
        }
    }

    /// Writes the record of the answer, as the node writes an act's: before the answer is given.
    fn audit(&self, asked: &Asked, refusal: Option<&str>) -> std::io::Result<()> {
        let limit = self.state.station.limits().node.command_audit_bytes as usize;
        let verb = asked.verb.unwrap_or("tool");
        let act = Act::new(&self.actor, &self.state.station_id, verb, &asked.words).limit(limit);
        let mut detail = format!(
            "{} tool={:?} kind={:?}",
            act.detail(),
            asked.tool,
            asked.kind
        );
        match refusal {
            None => detail.push_str(" decision=allowed"),
            Some(reason) => {
                detail.push_str(" decision=refused reason=");
                detail.push_str(reason);
            }
        }
        RegistrySink(Arc::clone(&self.state.intake)).record(&record_with(
            &self.state.station_id,
            &self.actor,
            ACTION,
            &detail,
            limit + 1024,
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
