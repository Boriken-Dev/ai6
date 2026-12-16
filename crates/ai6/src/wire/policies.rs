//! The effective policy as the gateway serves it: each section's rules and the layer each came
//! from (`GET /v1/user/policies/effective`).

use ai6_diptel::station::RuleView;
use serde::{Deserialize, Serialize};

/// The policy in force: its name and the rules of each section.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, guatiao::Schema)]
pub struct EffectivePolicyView {
    /// The policy in use (`default`, `open` or a recorded one).
    pub policy: String,
    /// The sections that hold rules, in name order.
    pub sections: Vec<SectionRules>,
}

/// The rules of one section of the policy in force.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, guatiao::Schema)]
pub struct SectionRules {
    /// The section (`station`, `operation`, `operation:G`, `facts`, ...).
    pub section: String,
    /// Its rules, in key order.
    pub rules: Vec<RuleLine>,
}

/// One rule and where it came from.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, guatiao::Schema)]
pub struct RuleLine {
    /// The key the rule judges.
    pub key: String,
    /// What the rule expects.
    pub rule: RuleView,
    /// What an unmet rule asks for: `report` or `refuse`.
    pub response: String,
    /// The note the rule's author gave it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
    /// The layer the rule came from: `install`, `system` or `record`.
    pub layer: String,
}
