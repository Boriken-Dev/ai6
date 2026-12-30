//! What a standing Sleeper's window is told of its source issue: the comments made since the
//! last window that ended done, oldest first and at most `[sources] replies_read` of them. The mark
//! stops at the last one told, so the rest are the next window's.
//!
//! A window that ended any other way leaves the mark where it was, so its comments are told
//! again by the next one.

use super::DaemonState;
use std::collections::BTreeSet;

use super::issues::{fenced, reply_source};
use crate::directorates::registry::mission_issues::{IssueReply, ReplyState};
use crate::directorates::registry::runs::RunRecord;

/// What a window is to be briefed with.
pub(super) struct Delta {
    /// The new comments, fenced as outside text, when there are any.
    pub(super) text: Option<String>,
    /// The mark the window's Run record keeps: past it, a later window briefs.
    pub(super) through: Option<String>,
    /// What the text exposes the Run to: the trackers its comments were written on, none for what
    /// a person wrote through AI6.
    pub(super) exposures: BTreeSet<String>,
}

/// What names a comment in a Run's record.
fn mark(reply: &IssueReply) -> String {
    format!("{}\t{}", reply.created, reply.id)
}

/// The latest mark of a run of `mission_id` that ended done.
fn settled_mark(runs: &[RunRecord], mission_id: &str) -> Option<String> {
    runs.iter()
        .filter(|run| run.mission_id == mission_id)
        .filter(|run| {
            run.result.as_ref().is_some_and(|result| {
                result.state == crate::directorates::m::mission::MissionState::Done
            })
        })
        .filter_map(|run| Some((run.number, run.comments_through.clone()?)))
        .max_by_key(|(number, _)| *number)
        .map(|(_, mark)| mark)
}

/// The comments of `replies` no finished window was told, oldest first: those stored after the one
/// `settled` names, but the ones stored without their text, which are for no Agent to read. Their
/// place in the store counts and not their time, which two comments can share and a late one can
/// have before the mark.
fn untold<'a>(replies: &'a [IssueReply], settled: Option<&str>) -> Vec<&'a IssueReply> {
    // The store drops its oldest comments first, so a mark it no longer holds is before all of them.
    let from = settled
        .and_then(|settled| replies.iter().position(|reply| mark(reply) == settled))
        .map_or(0, |at| at + 1);
    let after = replies[from..].iter();
    after
        .filter(|reply| reply.state != ReplyState::Withheld)
        .collect()
}

/// The delta for the window `mission_id` is starting; `None` when it has no source comments.
pub(super) fn of(state: &DaemonState, mission_id: &str) -> Option<Delta> {
    let replies = state.intake.issue_replies(mission_id).ok()?;
    let runs = state.intake.mission_runs(mission_id).ok()?;
    let settled = settled_mark(&runs, mission_id);
    if replies.is_empty() && settled.is_none() {
        return None;
    }
    let untold = untold(&replies, settled.as_deref());
    let most = state.station.limits().sources.replies_read.or_max();
    let (shown, waiting) = untold.split_at(untold.len().min(most));
    let through = shown.last().map(|reply| mark(reply)).or(settled);
    let limit = state.intake.limits().runs.exposure_source_bytes;
    let exposures = shown
        .iter()
        .filter(|reply| !reply.operator)
        .map(|reply| reply_source(reply, limit))
        .collect();
    let text = (!shown.is_empty()).then(|| {
        let mut text = format!(
            "{} comment{} on the source issue since your last finished window, oldest first; \
             earlier ones were handled then",
            shown.len(),
            if shown.len() == 1 { "" } else { "s" }
        );
        match waiting.len() {
            0 => {}
            1 => text.push_str(". 1 newer one waits for the window after this one"),
            more => text.push_str(&format!(
                ". {more} newer ones wait for the windows after this one"
            )),
        }
        text.push(':');
        for reply in shown {
            text.push_str(&format!(
                "\n\nComment {} at {}:\n{}",
                reply.id,
                reply.created,
                fenced(&reply.tracker, &reply.item, &reply.author, &reply.body)
            ));
        }
        text
    });
    Some(Delta {
        text,
        through,
        exposures,
    })
}

#[cfg(test)]
mod tests {
    use super::super::test_support::test_state;
    use super::*;
    use crate::directorates::m::mission::MissionState;

    use crate::directorates::registry::runs::{NewRun, RunResult, RunStatus, RunUpdate};
    use std::time::Duration;

    fn reply(id: &str, created: &str) -> IssueReply {
        IssueReply {
            id: id.to_owned(),
            mission_id: "m".to_owned(),
            tracker: "gh".to_owned(),
            item: "o/r#1".to_owned(),
            author_id: "1".to_owned(),
            author: "ann".to_owned(),
            body: format!("body {id}"),
            created: created.to_owned(),
            state: ReplyState::Ignored,
            operator: false,
        }
    }

    /// Runs the window `number`, whose Run ends `ended`: the text it was briefed with, and the IDs
    /// of the comments in it.
    fn window(state: &DaemonState, number: u32, ended: MissionState) -> (String, Vec<String>) {
        let delta = of(state, "m").expect("the Mission has source comments");
        let run = NewRun::builder(format!("run-{number}"), "m", "test")
            .operation("G")
            .number(number, None)
            .window(format!("202612{number:02}T0300Z"))
            .comments_through(delta.through)
            .build();
        let opened = state
            .intake
            .open_run(run, Duration::from_secs(600))
            .unwrap();
        let update = RunUpdate::default()
            .result(RunResult::new(ended))
            .status(RunStatus::Ended);
        state
            .intake
            .update_run(&opened.id, "test", opened.fence, update)
            .unwrap();
        let text = delta.text.unwrap_or_default();
        let told = text
            .lines()
            .filter_map(|line| line.strip_prefix("Comment ")?.split_once(" at "))
            .map(|(id, _)| id.to_owned())
            .collect();
        (text, told)
    }

    fn ids(range: std::ops::RangeInclusive<u32>) -> Vec<String> {
        range.map(|id| id.to_string()).collect()
    }

    fn every_comment_reaches_one_finished_window(state: &DaemonState) {
        let store = |id: &str, created: &str| {
            assert!(state.intake.store_issue_reply(&reply(id, created)).unwrap());
        };
        for id in 1..=25 {
            // Comments 9 to 12 were made in one second, and the first window ends among them.
            let day = if (9..=12).contains(&id) { 9 } else { id };
            store(&id.to_string(), &format!("2026-11-{day:02}T00:00:00Z"));
        }
        let (text, told) = window(state, 1, MissionState::Done);
        assert_eq!(told, ids(1..=10), "{text}");
        assert!(text.contains("15 newer ones wait"), "{text}");
        // A window that does not finish leaves its comments to the next.
        assert_eq!(window(state, 2, MissionState::Failed).1, ids(11..=20));
        assert_eq!(window(state, 3, MissionState::Done).1, ids(11..=20));
        let (text, told) = window(state, 4, MissionState::Done);
        assert_eq!(told, ids(21..=25), "{text}");
        assert!(!text.contains("wait"), "{text}");

        // One of the marked comment's own second, and one an issue read late had from before it.
        store("100", "2026-11-25T00:00:00Z");
        store("late", "2026-11-24T00:00:00Z");
        assert_eq!(window(state, 5, MissionState::Done).1, ["100", "late"]);
        assert_eq!(window(state, 6, MissionState::Done).0, "");
        store("last", "2026-11-26T00:00:00Z");
        assert_eq!(window(state, 7, MissionState::Done).1, ["last"]);
    }

    fn a_comment_stored_without_its_text_takes_no_place(state: &DaemonState) {
        let store = |id: u32, kept: ReplyState, operator: bool| {
            let mut stored = reply(&id.to_string(), &format!("2026-11-{id:02}T00:00:00Z"));
            stored.state = kept;
            stored.operator = operator;
            if kept == ReplyState::Withheld {
                stored.body.clear();
            }
            assert!(state.intake.store_issue_reply(&stored).unwrap());
        };
        // Twelve with no text, more than a window is told, before the one there is to tell.
        for id in 1..=12 {
            store(id, ReplyState::Withheld, false);
        }
        assert_eq!(of(state, "m").unwrap().text, None);
        store(13, ReplyState::Ignored, false);
        let told = of(state, "m").unwrap();
        assert_eq!(
            told.exposures.iter().collect::<Vec<_>>(),
            ["issue:gh"],
            "the Run reads text written on the tracker"
        );
        let (text, ids) = window(state, 1, MissionState::Done);
        assert_eq!(ids, ["13"], "{text}");
        assert!(text.contains("1 comment on"), "{text}");
        // One before the state had its own word is told as it was.
        let mut older = reply("14", "2026-11-14T00:00:00Z");
        older.body.clear();
        assert!(state.intake.store_issue_reply(&older).unwrap());
        assert_eq!(window(state, 2, MissionState::Done).1, ["14"]);
        // What a person wrote through AI6 exposes nothing.
        store(15, ReplyState::Ignored, true);
        assert!(of(state, "m").unwrap().exposures.is_empty());
    }

    #[test]
    fn a_comment_stored_without_its_text_takes_no_place_on_the_file_registry() {
        let root = tempfile::tempdir().unwrap();
        a_comment_stored_without_its_text_takes_no_place(&state(root.path()));
    }

    #[cfg(feature = "sqlite")]
    #[test]
    fn a_comment_stored_without_its_text_takes_no_place_on_sqlite() {
        let root = tempfile::tempdir().unwrap();
        let store = crate::directorates::registry::suite::SqliteStore::new();
        let mut state = state(root.path());
        state.intake = std::sync::Arc::new(crate::SqlRegistry::open(&store.location()).unwrap());
        a_comment_stored_without_its_text_takes_no_place(&state);
    }

    fn state(root: &std::path::Path) -> DaemonState {
        test_state(root, "", "[agent.007]\nhandler = \"mock-agent\"\n")
    }

    #[test]
    fn every_comment_reaches_one_finished_window_on_the_file_registry() {
        let root = tempfile::tempdir().unwrap();
        every_comment_reaches_one_finished_window(&state(root.path()));
    }

    #[cfg(feature = "sqlite")]
    #[test]
    fn every_comment_reaches_one_finished_window_on_sqlite() {
        let root = tempfile::tempdir().unwrap();
        let store = crate::directorates::registry::suite::SqliteStore::new();
        let mut state = state(root.path());
        state.intake = std::sync::Arc::new(crate::SqlRegistry::open(&store.location()).unwrap());
        every_comment_reaches_one_finished_window(&state);
    }

    #[test]
    fn a_mark_the_store_has_dropped_hides_no_comment() {
        let held = [
            reply("c3", "2026-11-03T00:00:00Z"),
            reply("c4", "2026-11-04T00:00:00Z"),
        ];
        assert_eq!(untold(&held, Some("2026-11-02T00:00:00Z\tc2")).len(), 2);
        assert_eq!(untold(&held, Some(&mark(&held[0]))), [&held[1]]);
    }
}
