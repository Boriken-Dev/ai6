//! What is unusual about a Run's working area, told to the Mission's timeline and kept on the
//! Run's start record.

use super::DaemonState;
use crate::TimelineDetailKey;
use crate::directorates::m::mission::Mission;
use crate::directorates::q::login_standing::span;
use crate::directorates::registry::runs::{WorkspaceNotes, WorkspaceRollover};
use crate::directorates::registry::timeline::TimelineEvent;
use crate::station::safehouse::SafeHouse;
use crate::wire::times::with_times;

/// The timeline action of a safe house opened on a detached `HEAD`.
pub(super) const DETACHED_ACTION: &str = "safe-house.detached";

/// The timeline action of a standing Mission that started in a fresh safe house because its
/// kept one could not be re-attached.
pub(super) const ROLLED_OVER_ACTION: &str = "safe-house.rolled-over";

/// The timeline action of a safe house that starts from an earlier fetch of its base.
pub(super) const OLD_BASE_ACTION: &str = "safe-house.old-base";

/// The timeline action of a Run whose work is not checkpointed, since no address is known.
pub(super) const UNSAVED_ACTION: &str = "safe-house.not-checkpointed";

/// What `safe_house` tells about the working area a Run starts in.
pub(super) fn notes_of(safe_house: Option<&SafeHouse>) -> WorkspaceNotes {
    WorkspaceNotes::new(safe_house.is_some_and(SafeHouse::is_detached))
        .rolled_over(safe_house.and_then(SafeHouse::rollover).cloned())
        .stale_base(safe_house.and_then(SafeHouse::stale_base).cloned())
}

/// What the Agent is told when its work starts from an earlier fetch of the base; `now` is the
/// Station's time.
pub(super) fn told_of_base(notes: &WorkspaceNotes, now: f64) -> Option<String> {
    let words = with_times(&notes.old_base()?, |at| format!("{} ago", span(now - at)));
    Some(format!(
        "{words}. Newer work may exist on that branch: say so in your report when it matters."
    ))
}

/// Why a detached source matters, for a timeline line.
fn detached_reason() -> String {
    "the Operation's checkout is on a detached HEAD: the Mission's work has no branch of it to \
     be compared with or published to, so the shared-history and ancestry checks cannot run"
        .to_owned()
}

/// Says what a rollover left behind and why it happened, for a timeline line: nothing of the
/// abandoned safe house is removed.
fn rolled_over_reason(rollover: &WorkspaceRollover) -> String {
    let left = if rollover.kept {
        "left on disk, not removed"
    } else {
        "not on disk"
    };
    let cut = match rollover.truncated {
        0 => String::new(),
        more => format!(" [{more} more characters cut]"),
    };
    format!(
        "its kept safe house {} could not be re-attached ({}: {}{cut}); it held {} reported change(s) and is {left}; this Run works in {}",
        rollover.abandoned,
        ai6_diptel::word_of(&rollover.cause),
        rollover.reason,
        rollover.changes,
        rollover.now
    )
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
    if let Some(rollover) = &notes.rolled_over {
        events.push((ROLLED_OVER_ACTION, rolled_over_reason(rollover)));
    }
    if let Some(words) = notes.old_base() {
        let bytes = state.intake.limits().timeline.text_bytes;
        events.push((
            OLD_BASE_ACTION,
            crate::directorates::m::review::one_line(&words, bytes),
        ));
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

/// Records on the Mission's timeline that its work is not saved while it runs, and `why`.
pub(super) fn tell_unsaved(state: &DaemonState, operation: &str, mission_id: &str, why: String) {
    tracing::warn!("Mission {mission_id:?} is not checkpointed: {why}");
    // A timeline refuses an event whose text is past its bound.
    let why =
        crate::directorates::m::review::one_line(&why, state.intake.limits().timeline.text_bytes);
    let event = TimelineEvent::new(
        "mission",
        UNSAVED_ACTION,
        operation,
        state.clock.now() as f64,
    )
    .station(state.station_id.clone())
    .mission(mission_id)
    .detail(TimelineDetailKey::Reason, why);
    if let Err(error) = state.intake.record_event(&event) {
        tracing::warn!(%error, "timeline event of Mission {mission_id:?} was not written");
    }
}

#[cfg(test)]
mod tests {
    use super::super::tests::test_state;
    use super::*;
    use crate::directorates::q::safehouse::{
        ChangeLog, SafeHouseInfo, SafeHouseProvider, SafeHouseReport, SafeHouseRun, SafeHouseSpec,
        StaleBase,
    };
    use crate::directorates::registry::runs::{PromptRecord, RolloverCause, RunHistory, RunStart};
    use guatiao::library::{Object, ProviderError};
    use guatiao::{ToValue, Value};

    /// A provider whose safe houses report `detached` as told.
    struct Source {
        detached: bool,
        stale_base: Option<StaleBase>,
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
                stale_base: self.stale_base.clone(),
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
        house_of(&Source {
            detached,
            stale_base: None,
        })
    }

    fn house_of(source: &Source) -> SafeHouse {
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
            repository: None,
            allow_rewritten_base: false,
        };
        SafeHouse::open(source, &spec).unwrap()
    }

    #[test]
    fn a_rollover_is_told_to_the_timeline_with_its_cause_and_what_it_left() {
        let root = tempfile::tempdir().unwrap();
        let state = test_state(root.path(), "", "");
        let mission = state
            .missions
            .lock()
            .unwrap()
            .get("mission-1")
            .unwrap()
            .clone();
        let left = root.path().join("old");
        std::fs::create_dir_all(&left).unwrap();
        let abandoned = SafeHouseReport {
            path: left.to_string_lossy().into_owned(),
            branch: Some("b".to_owned()),
            base: Some("base0".to_owned()),
            kept: true,
            changes: vec!["abc one".to_owned(), "def two".to_owned()],
        };
        let rolled = house(false).rolled_over(&abandoned, "branch does not match", true);
        let notes = notes_of(Some(&rolled));
        let rollover = notes.rolled_over.clone().expect("noted");
        assert_eq!(rollover.cause, RolloverCause::Refused);
        assert_eq!((rollover.changes, rollover.kept), (2, true));

        tell(&state, &mission, &notes);
        let events = state.intake.timeline_events("G").unwrap();
        assert_eq!(events.len(), 1, "{events:?}");
        assert_eq!(events[0].action, ROLLED_OVER_ACTION);
        let reason = &events[0].detail[TimelineDetailKey::Reason];
        for part in [
            "refused",
            "branch does not match",
            "2 reported",
            "left on disk",
        ] {
            assert!(reason.contains(part), "{part:?} missing from {reason}");
        }

        // What the Run's start keeps is what `ai6ctl` and the gateway show.
        let start = RunStart::new(
            1.0,
            "mock",
            "test",
            RunHistory::Fresh,
            PromptRecord::new("p", 8),
        )
        .workspace(notes.clone());
        assert_eq!(start.workspace, Some(notes));

        // One that was gone says so.
        let gone = SafeHouseReport {
            path: root.path().join("gone").to_string_lossy().into_owned(),
            ..abandoned
        };
        let rollover = notes_of(Some(&house(false).rolled_over(
            &gone,
            "no such directory",
            false,
        )))
        .rolled_over
        .unwrap();
        assert_eq!(
            (rollover.cause, rollover.kept),
            (RolloverCause::Missing, false)
        );
    }

    /// The refusal a rollover record quotes is kept to `[safehouses] rollover_reason_chars` (240
    /// unless set), and the record and the timeline line say how many characters were cut.
    #[test]
    fn a_rollover_quotes_the_refusal_to_the_setting_and_says_what_it_cut() {
        use crate::station::limits::SafeHouseLimits;
        let root = tempfile::tempdir().unwrap();
        let state = test_state(root.path(), "", "");
        let mission = state
            .missions
            .lock()
            .unwrap()
            .get("mission-1")
            .unwrap()
            .clone();
        let abandoned = SafeHouseReport {
            path: root.path().join("old").to_string_lossy().into_owned(),
            branch: None,
            base: None,
            kept: true,
            changes: Vec::new(),
        };
        let refusal = "x".repeat(300);
        let rolled = |chars| {
            house(false)
                .rolled_over(&abandoned, &refusal, true)
                .rollover_within(chars)
        };
        let shipped = SafeHouseLimits::default().rollover_reason_chars;
        let kept = notes_of(Some(&rolled(shipped))).rolled_over.unwrap();
        assert_eq!((kept.reason.len(), kept.truncated), (240, 60));
        let short = notes_of(Some(&rolled(crate::bounds::Limit::at(10))))
            .rolled_over
            .unwrap();
        assert_eq!((short.reason.len(), short.truncated), (10, 290));
        let whole = notes_of(Some(&rolled(crate::bounds::Limit::UNBOUNDED)))
            .rolled_over
            .unwrap();
        assert_eq!((whole.reason.len(), whole.truncated), (300, 0));

        tell(
            &state,
            &mission,
            &notes_of(Some(&rolled(crate::bounds::Limit::at(10)))),
        );
        let events = state.intake.timeline_events("G").unwrap();
        let reason = &events[0].detail[TimelineDetailKey::Reason];
        assert!(reason.contains("[290 more characters cut]"), "{reason}");
    }

    #[test]
    fn a_base_that_could_not_be_fetched_is_told_to_the_timeline_and_to_the_agent() {
        let root = tempfile::tempdir().unwrap();
        let state = test_state(root.path(), "", "");
        let mission = state
            .missions
            .lock()
            .unwrap()
            .get("mission-1")
            .unwrap()
            .clone();
        let old = house_of(&Source {
            detached: false,
            stale_base: Some(StaleBase {
                base: "origin/main".to_owned(),
                committed_at: 1_790_000_000,
                reason: "git ls-remote timed out".to_owned(),
            }),
        });
        let notes = notes_of(Some(&old));
        assert!(!notes.is_empty());
        tell(&state, &mission, &notes);
        let events = state.intake.timeline_events("G").unwrap();
        assert_eq!(events.len(), 1, "{events:?}");
        assert_eq!(events[0].action, OLD_BASE_ACTION);
        let reason = &events[0].detail[TimelineDetailKey::Reason];
        for part in ["origin/main", "1790000000 (Unix seconds)", "timed out"] {
            assert!(reason.contains(part), "{part:?} missing from {reason}");
        }

        let told = told_of_base(&notes, 1_790_000_000.0 + 3.0 * 86_400.0).expect("told");
        assert!(told.contains("made 3d ago"), "{told}");
        assert_eq!(told_of_base(&notes_of(Some(&house(false))), 0.0), None);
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
