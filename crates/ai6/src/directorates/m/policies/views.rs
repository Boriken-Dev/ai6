//! The keys of a stored record that a policy judges, for a family whose own type carries more
//! than a policy reads: private fields, free-form settings and tables keyed by name. A view reads
//! the same stored record (a key it does not name is skipped) and describes only the keys a rule
//! may name.

use guatiao::{FromValue, Schema, ToValue};

use crate::directorates::m::assistant::{
    AssistantDeskLimits, AssistantExternalLimits, AssistantGatewayLimits, AssistantLimits,
    AssistantOwnAgentLimits, AssistantPageLimits,
};
use crate::directorates::m::compartments::CompartmentLimits;
use crate::directorates::m::issues::IssuePolicy;
use crate::directorates::m::review::DEFAULT_REVIEWER_TIMEOUT_SECS;
use crate::directorates::registry::cables::CrossOperation;

/// The keys of the `cables` record a policy judges.
#[non_exhaustive]
#[derive(
    Clone, Debug, Default, PartialEq, Eq, ToValue, FromValue, Schema, coqui_builder::Describe,
)]
pub struct CableKeys {
    /// What it takes for a Cable to reach an Agent of another Operation.
    #[schema(title = "A Cable reaches another Operation by")]
    #[map(default)]
    pub cross_operation: CrossOperation,
}

/// The keys of the `assistant` record a policy judges.
#[non_exhaustive]
#[derive(
    Clone, Debug, Default, PartialEq, Eq, ToValue, FromValue, Schema, coqui_builder::Describe,
)]
pub struct AssistantKeys {
    /// Whether her harness runs on a Station running elevated or as root.
    #[schema(title = "Run on an elevated Station")]
    #[map(default)]
    pub allow_elevated: bool,
    /// Whether her harness runs beside Missions on a Station's own host.
    #[schema(title = "Run beside Missions on the Station's own host")]
    #[map(default)]
    pub allow_beside_local_missions: bool,
    /// Whether her scripts run without a sandbox where the harness has none.
    #[schema(title = "Run scripts without the sandbox")]
    #[map(default)]
    pub unsandboxed_scripts: bool,
    /// Whether her skills may grant her tools, register hooks and run commands as they load.
    #[schema(title = "Let skills ask for tools")]
    #[map(default)]
    pub skills_allow_tools: bool,
    /// `[assistant.limits]`.
    #[schema(title = "Messages")]
    #[map(default)]
    pub limits: AssistantLimits,
    /// `[assistant.desk]`.
    #[schema(title = "Her desk on each Station")]
    #[map(default)]
    pub desk: AssistantDeskLimits,
    /// `[assistant.gateway]`.
    #[schema(title = "Her conversations")]
    #[map(default)]
    pub gateway: AssistantGatewayLimits,
    /// `[assistant.pages]`.
    #[schema(title = "Her pages")]
    #[map(default)]
    pub pages: AssistantPageLimits,
    /// `[assistant.own_agent]`.
    #[schema(title = "Links to people's own agents")]
    #[map(default)]
    pub own_agent: AssistantOwnAgentLimits,
    /// `[assistant.external]`.
    #[schema(title = "Assistants outside AI6")]
    #[map(default)]
    pub external: AssistantExternalLimits,
}

/// The keys of a `compartment` record a policy judges.
#[non_exhaustive]
#[derive(Clone, Debug, Default, PartialEq, ToValue, FromValue, Schema, coqui_builder::Describe)]
pub struct CompartmentKeys {
    /// `[compartment.<id>.limits]`.
    #[schema(title = "Limits")]
    #[map(default)]
    pub limits: CompartmentLimits,
}

/// The keys of a `review` record a policy judges.
#[non_exhaustive]
#[derive(Clone, Debug, PartialEq, ToValue, FromValue, Schema, coqui_builder::Describe)]
pub struct ReviewKeys {
    /// The share of the panel's weight that must pass.
    #[schema(title = "Weight that must pass")]
    #[map(default = 1.0)]
    #[builder(rank = "ascending")]
    pub pass_at: f64,
    /// Seconds a reviewer has to answer; 0 lets one never answer.
    #[schema(title = "A reviewer answers within", format = "seconds")]
    #[map(default = DEFAULT_REVIEWER_TIMEOUT_SECS)]
    #[builder(rank = "ascending")]
    pub reviewer_timeout_secs: u64,
}

impl Default for ReviewKeys {
    fn default() -> Self {
        Self {
            pass_at: 1.0,
            reviewer_timeout_secs: DEFAULT_REVIEWER_TIMEOUT_SECS,
        }
    }
}

/// The keys of an `operation` record a policy judges.
#[non_exhaustive]
#[derive(
    Clone, Debug, Default, PartialEq, Eq, ToValue, FromValue, Schema, coqui_builder::Describe,
)]
pub struct OperationKeys {
    /// `[operation.<id>.issues]`: what its Agents may write to a tracker.
    #[schema(title = "Issues")]
    #[map(default)]
    pub issues: IssuePolicy,
}
