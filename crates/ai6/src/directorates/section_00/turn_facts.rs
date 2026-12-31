//! What a harness says of one turn beyond its text: the subagents that ended in it, the compactions it made, a model
//! the harness moved to, and how a failed turn failed. A handler reports them as [`TURN_FACTS_EVENT`] events whose
//! data is a [`TurnFacts`], and the Station's ledger keeps them on the line that ends the turn.
//!
//! The facts are the harness's own (Claude Code's hooks, through `coqui-acp-claude`), named as it names them: the
//! ledger records each under the tag a turn record gives an agent's `_meta` (`acp:claude:subagents`, ...), so a reader
//! that knows the harness's keys reads them as they were.

use std::collections::BTreeMap;

use coqui_acp_provider::AgentEvent;
use serde::de::value::MapDeserializer;
use serde::{Deserialize, Serialize};

use crate::bounds::Limit;

fn is_zero(count: &u64) -> bool {
    *count == 0
}

/// The harness reported facts about the running turn; the data is a [`TurnFacts`]. Each event carries the whole of what
/// the harness knows of the turn so far, so a later one replaces an earlier one.
pub const TURN_FACTS_EVENT: &str = "turn_facts";

/// The namespace of a harness's own key in a turn's `_meta`: `claude:subagents` is the harness `claude`'s `subagents`.
const CLAUDE_PREFIX: &str = "claude:";

/// A subagent that ended in the turn.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Subagent {
    /// The harness's id for it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub agent_id: Option<String>,
    /// What kind of agent it was.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub agent_type: Option<String>,
    /// What it answered, when the harness says.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub text: Option<String>,
}

/// A compaction the harness made during the turn.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Compaction {
    /// What began it (`auto`, `manual`), when the harness says.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub trigger: Option<String>,
}

/// A model the harness moved the conversation to, such as its fallback.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ModelSwitch {
    /// The model it left.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub from: Option<String>,
    /// The model it went to.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub to: Option<String>,
    /// Why it moved (a fallback, a person's choice).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source: Option<String>,
}

/// How the turn failed, in the harness's own classification.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StopError {
    /// The class the harness gives (`rate_limit`, `billing_error`, ...).
    pub error: String,
    /// The harness's detail, such as an HTTP status.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub details: Option<String>,
}

/// What a harness said of one turn.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct TurnFacts {
    /// The subagents that ended in the turn.
    #[serde(
        default,
        skip_serializing_if = "Vec::is_empty",
        alias = "claude:subagents"
    )]
    pub subagents: Vec<Subagent>,
    /// The compactions the harness made.
    #[serde(
        default,
        skip_serializing_if = "Vec::is_empty",
        alias = "claude:compactions"
    )]
    pub compactions: Vec<Compaction>,
    /// The model the harness moved to.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        alias = "claude:model_switch"
    )]
    pub model_switch: Option<ModelSwitch>,
    /// How the turn failed.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        alias = "claude:stop_error"
    )]
    pub stop_error: Option<StopError>,
    /// That the harness resumed the turn by itself when its quota reset, and the notification's type.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        alias = "claude:quota_auto_resume"
    )]
    pub quota_auto_resume: Option<String>,
    /// How many subagents the Station left out, and how many answers it cut short, to keep the
    /// report within its bounds ([`TurnFacts::bounded`]); 0 when nothing was left out.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub truncated: u64,
    /// Facts of a newer harness this build does not name, by their keys, kept as they came.
    #[serde(default, flatten)]
    // typed-boundary: free-form facts of a newer harness that this build names no field for, kept as they came
    pub other: BTreeMap<String, serde_json::Value>,
}

impl TurnFacts {
    /// The facts of a turn as a harness's `_meta` gives them, each under the key it is read by (`claude:subagents`, or
    /// the bare `subagents`). A key of another harness, or one this build does not name, is kept in
    /// [`TurnFacts::other`].
    #[must_use]
    // typed-boundary: free-form the harness's own `_meta`, as the driver reports it
    pub fn from_meta(meta: &BTreeMap<String, serde_json::Value>) -> Self {
        let members = MapDeserializer::<_, serde_json::Error>::new(
            meta.iter().map(|(key, value)| (key.as_str(), value)),
        );
        Self::deserialize(members).unwrap_or_else(|_| Self {
            other: meta.clone(),
            ..Self::default()
        })
    }

    /// The facts kept within the bounds a Station sets: at most `subagents` of the subagents and
    /// `text_bytes` bytes of what each answered. A report is advice from a process the Run's own
    /// commands may reach, and the ledger keeps what it is handed. [`TurnFacts::truncated`] counts
    /// each subagent left out and each answer cut, so a reader knows the report is not whole.
    #[must_use]
    pub fn bounded(mut self, subagents: Limit, text_bytes: Limit) -> Self {
        let kept = subagents.or_max();
        if self.subagents.len() > kept {
            self.truncated = self
                .truncated
                .saturating_add((self.subagents.len() - kept) as u64);
            self.subagents.truncate(kept);
        }
        let bound = text_bytes.or_max();
        for subagent in &mut self.subagents {
            if let Some(text) = &mut subagent.text
                && text.len() > bound
            {
                let mut end = bound;
                while !text.is_char_boundary(end) {
                    end -= 1;
                }
                text.truncate(end);
                self.truncated = self.truncated.saturating_add(1);
            }
        }
        self
    }

    /// Whether the harness said nothing of the turn.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        *self == Self::default()
    }

    /// The event that reports these facts.
    #[must_use]
    pub fn event(&self) -> AgentEvent {
        let mut event = AgentEvent::new(TURN_FACTS_EVENT, None);
        event.data = serde_json::to_vec(self).ok();
        event
    }

    /// The facts an event reports; `None` for any other event.
    #[must_use]
    pub fn of(event: &AgentEvent) -> Option<Self> {
        (event.kind == TURN_FACTS_EVENT)
            .then(|| serde_json::from_slice(event.data.as_deref()?).ok())
            .flatten()
    }

    /// The facts as a turn record made at `at`, whose tags are the key a harness gives each under `acp:`
    /// (`acp:claude:subagents`). A key this build does not name keeps its own spelling under the namespace it came in.
    #[must_use]
    pub fn record(&self, at: i64) -> coqui_acp_history::TurnRecord {
        let mut record = coqui_acp_history::TurnRecord::new(at);
        let mut put = |key: &str, value: Result<_, serde_json::Error>| {
            if let Ok(value) = value {
                let _ = record.tag(
                    &format!("{}:{CLAUDE_PREFIX}{key}", coqui_acp_history::ACP_TAGS),
                    value,
                );
            }
        };
        if !self.subagents.is_empty() {
            put("subagents", serde_json::to_value(&self.subagents));
        }
        if !self.compactions.is_empty() {
            put("compactions", serde_json::to_value(&self.compactions));
        }
        if let Some(switch) = &self.model_switch {
            put("model_switch", serde_json::to_value(switch));
        }
        if let Some(error) = &self.stop_error {
            put("stop_error", serde_json::to_value(error));
        }
        if let Some(resume) = &self.quota_auto_resume {
            put("quota_auto_resume", serde_json::to_value(resume));
        }
        for (key, value) in &self.other {
            let _ = record.tag(
                &format!("{}:{key}", coqui_acp_history::ACP_TAGS),
                value.clone(),
            );
        }
        if self.truncated > 0 {
            let _ = record.tag(
                &format!("{}:ai6:truncated", coqui_acp_history::ACP_TAGS),
                self.truncated,
            );
        }
        record
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn meta(value: serde_json::Value) -> BTreeMap<String, serde_json::Value> {
        serde_json::from_value(value).expect("an object")
    }

    #[test]
    fn the_subagents_of_a_turn_and_what_each_answered_are_bounded_by_the_limits_given() {
        let defaults = crate::station::limits::LedgerSettings::default();
        let (most, bytes) = (defaults.subagents, defaults.subagent_text_bytes);
        assert_eq!((most, bytes), (Limit::at(64), Limit::at(2048)));
        let many: Vec<_> = (0..74)
            .map(|n| json!({"agent_id": n.to_string(), "text": "\u{e9}".repeat(2048)}))
            .collect();
        let reported = TurnFacts::from_meta(&meta(json!({ "claude:subagents": many })));
        assert_eq!(reported.subagents.len(), 74, "a report is read whole");
        let facts = reported.clone().bounded(most, bytes);
        assert_eq!(facts.subagents.len(), 64);
        let text = facts.subagents[0].text.as_deref().unwrap();
        assert!(
            text.len() <= 2048 && text.chars().all(|c| c == '\u{e9}'),
            "{}",
            text.len()
        );
        assert_eq!(facts.truncated, 10 + 64, "10 left out, then 64 answers cut");
        assert_eq!(
            facts.record(0).tags["acp:ai6:truncated"],
            json!(74),
            "the turn's record says the report is not whole"
        );
        // A setting below today's default applies, and `none` keeps everything.
        let few = reported.clone().bounded(Limit::at(3), Limit::at(10));
        assert_eq!(few.subagents.len(), 3);
        assert!(
            few.subagents
                .iter()
                .all(|one| one.text.as_deref().unwrap().len() <= 10)
        );
        assert_eq!(few.truncated, 71 + 3);
        let whole = reported.bounded(Limit::UNBOUNDED, Limit::UNBOUNDED);
        assert_eq!((whole.subagents.len(), whole.truncated), (74, 0));
        assert!(
            !TurnFacts::default()
                .record(0)
                .tags
                .contains_key("acp:ai6:truncated")
        );
    }

    #[test]
    fn the_facts_a_harness_gives_are_read_by_name_and_written_back_as_its_tags() {
        let facts = TurnFacts::from_meta(&meta(json!({
            "claude:subagents": [{"agent_id": "a1", "agent_type": "explore", "text": "done"}],
            "claude:compactions": [{"trigger": "auto"}],
            "claude:model_switch": {"from": "opus", "to": "sonnet", "source": "fallback"},
            "claude:stop_error": {"error": "billing_error", "details": "402"},
            "claude:quota_auto_resume": "quota_auto_resume_fired",
            "model": "sonnet",
        })));
        assert_eq!(facts.subagents[0].agent_type.as_deref(), Some("explore"));
        assert_eq!(facts.compactions[0].trigger.as_deref(), Some("auto"));
        assert_eq!(
            facts
                .model_switch
                .as_ref()
                .and_then(|it| it.source.as_deref()),
            Some("fallback")
        );
        assert_eq!(
            facts.stop_error.as_ref().map(|it| it.error.as_str()),
            Some("billing_error")
        );
        assert_eq!(
            facts.other["model"],
            json!("sonnet"),
            "a key it does not name is kept"
        );
        let tags = facts.record(0).tags;
        assert_eq!(tags["acp:claude:subagents"][0]["agent_id"], json!("a1"));
        assert_eq!(tags["acp:claude:compactions"][0]["trigger"], json!("auto"));
        assert_eq!(tags["acp:claude:model_switch"]["to"], json!("sonnet"));
        assert_eq!(tags["acp:claude:stop_error"]["details"], json!("402"));
        assert_eq!(
            tags["acp:claude:quota_auto_resume"],
            json!("quota_auto_resume_fired")
        );
        assert_eq!(tags["acp:model"], json!("sonnet"));
        assert_eq!(TurnFacts::of(&facts.event()), Some(facts));
        assert_eq!(TurnFacts::of(&AgentEvent::new("completed", None)), None);
        assert!(TurnFacts::default().is_empty());
    }
}
