//! What is unusual about a Run's working area, told to the Mission's timeline and kept on the
//! Run's start record.

use super::DaemonState;
use crate::TimelineDetailKey;
use crate::directorates::m::mission::Mission;
use crate::directorates::registry::runs::WorkspaceNotes;
use crate::directorates::registry::timeline::TimelineEvent;
use crate::station::safehouse::SafeHouse;

/// The timeline action of a safe house opened on a detached `HEAD`.
pub(super) const DETACHED_ACTION: &str = "safe-house.detached";

/// What `safe_house` tells about the working area a Run starts in.
pub(super) fn notes_of(safe_house: Option<&SafeHouse>) -> WorkspaceNotes {
    WorkspaceNotes::new(safe_house.is_some_and(SafeHouse::is_detached))
}

/// Why a detached source matters, for a timeline line.
fn detached_reason() -> String {
    "the Operation's checkout is on a detached HEAD: the Mission's work has no branch of it to \
     be compared with or published to, so the shared-history and ancestry checks cannot run"
        .to_owned()
}

/// Records on the Mission's timeline each unusual thing `notes` tells about its working area.
pub(super) fn tell(state: &DaemonState, mission: &Mission, notes: &WorkspaceNotes) {
    let Some(operation) = &mission.operation_id else {
        return;
    };
    let mut events = Vec::new();
    if notes.detached {
        events.push((DETACHED_ACTION, detached_reason()));
    }
    for (action, reason) in events {
        let mission_id = mission.mission_id.as_str();
        tracing::warn!("Mission {mission_id:?}: {reason}");
        let event = TimelineEvent::new("mission", action, operation, state.clock.now() as f64)
            .station(state.station_id.clone())
            .mission(mission_id)
            .detail(TimelineDetailKey::Reason, reason);
        if let Err(error) = state.intake.record_event(&event) {
            tracing::warn!(%error, "timeline event of Mission {mission_id:?} was not written");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::tests::test_state;
    use super::*;
    use crate::directorates::q::safehouse::{
        ChangeLog, SafeHouseInfo, SafeHouseProvider, SafeHouseReport, SafeHouseRun, SafeHouseSpec,
    };
    use crate::directorates::registry::runs::{PromptRecord, RunHistory, RunStart};
    use guatiao::library::{Object, ProviderError};
    use guatiao::{ToValue, Value};

    /// A provider whose safe houses report `detached` as told.
    struct Source {
        detached: bool,
    }

    struct Run(SafeHouseInfo);

    impl SafeHouseProvider for Source {
        fn open(&self, spec: &Value) -> Result<Object<dyn SafeHouseRun>, ProviderError> {
            let _ = spec;
            Ok(Run(SafeHouseInfo {
                path: "work".to_owned(),
                branch: None,
                base: Some("base0".to_owned()),
                supports_history: true,
                isolated: false,
                detached: self.detached,
            })
            .into_object())
        }
    }

    impl SafeHouseRun for Run {
        fn info(&self) -> Result<Value, ProviderError> {
            Ok(self.0.to_value().unwrap())
        }

        fn changes(&self) -> Result<Value, ProviderError> {
            Ok(ChangeLog::default().to_value().unwrap())
        }

        fn finish(&self) -> Result<Value, ProviderError> {
            Ok(SafeHouseReport {
                path: self.0.path.clone(),
                branch: None,
                base: None,
                kept: true,
                changes: Vec::new(),
            }
            .to_value()
            .unwrap())
        }
    }

    fn house(detached: bool) -> SafeHouse {
        let spec = SafeHouseSpec {
            operation_id: "G".to_owned(),
            mission_id: "mission-1".to_owned(),
            title: "t".to_owned(),
            source: "work".to_owned(),
            base: "HEAD".to_owned(),
            branch: "b".to_owned(),
            isolate: false,
            state_root: "state".to_owned(),
            reopen: None,
            checkpoint: None,
            trial: None,
            clone: None,
        };
        SafeHouse::open(&Source { detached }, &spec).unwrap()
    }

    #[test]
    fn a_detached_source_is_told_to_the_timeline_and_kept_on_the_run_start() {
        let root = tempfile::tempdir().unwrap();
        let state = test_state(root.path(), "", "");
        let mission = state
            .missions
            .lock()
            .unwrap()
            .get("mission-1")
            .unwrap()
            .clone();

        let ordinary = notes_of(Some(&house(false)));
        assert!(ordinary.is_empty());
        tell(&state, &mission, &ordinary);
        assert!(state.intake.timeline_events("G").unwrap().is_empty());

        let detached = notes_of(Some(&house(true)));
        assert!(detached.detached);
        tell(&state, &mission, &detached);
        let events = state.intake.timeline_events("G").unwrap();
        assert_eq!(events.len(), 1, "{events:?}");
        assert_eq!(events[0].action, DETACHED_ACTION);
        assert_eq!(events[0].mission.as_deref(), Some("mission-1"));
        assert!(events[0].detail[TimelineDetailKey::Reason].contains("detached HEAD"));

        let start = RunStart::new(
            1.0,
            "mock",
            "test",
            RunHistory::Fresh,
            PromptRecord::new("p", 8),
        );
        assert_eq!(start.clone().workspace(ordinary).workspace, None);
        assert_eq!(start.workspace(detached.clone()).workspace, Some(detached));
    }
}
