//! Why no Station takes a queued brief: on its Operation's timeline, and kept beside the brief for
//! whoever may read the Mission.

use super::*;
use crate::directorates::registry::mission_waits::{MissionWait, MissionWaitKind};

/// Notes that `brief`, which has a place, waits for `why` (its accounts, a setting, a decision),
/// each time that changes.
pub(super) fn waits(state: &DaemonState, brief: &Brief, operation: &str, why: &str) {
    if accounts::note_waiting(state, (&brief.key(), &brief.created), operation, why) {
        keep(state, brief, why);
    }
}

/// Notes that nothing may take `brief`, each time what rules the places out changes. The Station's
/// log is told `why`; `shown` is what the Operation's timeline and a reader of the Mission are
/// told, naming no other Operation.
pub(super) fn unplaced(
    state: &DaemonState,
    brief: &Brief,
    operation: &str,
    why: &str,
    shown: &str,
) {
    if accounts::note_unplaced(state, (&brief.key(), &brief.created), operation, why, shown) {
        keep(state, brief, shown);
    }
}

/// Forgets why `brief` waited: a Station has it.
pub(super) fn placed(state: &DaemonState, brief: &Brief) {
    let key = brief.key();
    if !accounts::forget_waiting(state, &key) {
        return;
    }
    let ended = state
        .intake
        .end_mission_wait(&key, MissionWaitKind::Placement, &state.station_id);
    if let Err(error) = ended {
        tracing::warn!(%error, "why brief {key:?} waited could not be cleared");
    }
}

fn keep(state: &DaemonState, brief: &Brief, reason: &str) {
    let key = brief.key();
    let reason = credentials::mask(state, &key, reason);
    let wait = MissionWait::new(
        key.as_str(),
        MissionWaitKind::Placement,
        state.station_id.as_str(),
        brief.created.as_str(),
        reason,
    );
    if let Err(error) = state.intake.keep_mission_wait(&wait) {
        tracing::warn!(%error, "why brief {key:?} waits is not kept, only on the timeline");
    }
}
