//! What the gateway answers about quarantines.

use serde::{Deserialize, Serialize};

use crate::Quarantine;
use crate::directorates::medical::quarantine::IncidentCounts;

/// The body of a lift.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Lift {
    /// Why it is lifted, 1 to 512 characters; audited with who lifted it.
    pub reason: String,
    /// Whether the incidents that caused the quarantine stop counting: `true` starts the count
    /// again, `false` keeps them (the next incident may quarantine at once). Absent leaves it to
    /// the Operation's `reset_on_lift` setting, which keeps them unless an operator turned it on.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reset: Option<bool>,
}

/// What a lift came to.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Lifted {
    /// The Missions this Station-independent record held that return to their queues at the
    /// Stations' next pass.
    pub missions: usize,
    /// The incidents the Registry held for the Agent at the lift, before the lift's choice.
    pub counts: IncidentCounts,
    /// The lifter's choice, as it was audited: `None` when the lift left it to the Operation's
    /// setting.
    pub reset: Option<bool>,
}

/// A quarantine record with the Missions it holds.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct HeldQuarantine {
    /// The quarantine.
    #[serde(flatten)]
    pub record: Quarantine,
    /// The Missions of the Agent that are held, by Mission ID.
    pub missions: Vec<String>,
    /// The incidents the Registry holds for the Agent in the record's scope after the last lift
    /// that reset the count (retention, not the Operation's window): what would quarantine it
    /// again if the lift keeps them.
    pub counts: IncidentCounts,
}
