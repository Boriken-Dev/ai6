//! What goes out to a person: delivering, holding and answering a message of a run.

use super::*;

/// What became of a report the desk's link sent.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(in super::super) enum Delivery {
    /// Universal Exports took it.
    Taken,
    /// Universal Exports refused it (403, 404 or 409): it no longer waits for it from here.
    Refused,
    /// It did not reach Universal Exports, or Universal Exports failed it otherwise.
    Lost,
}

/// Told what became of a report once the link sent it; dropped untold when it never was.
pub(in super::super) type Answered = tokio::sync::oneshot::Sender<Delivery>;

/// Queues one report for Universal Exports behind every report queued before it; it must not
/// block for long. A job's answer comes with an [`Answered`].
pub(in super::super) type Reporter = Arc<dyn Fn(AssistantReport, Option<Answered>) + Send + Sync>;

/// Whether a limit event is its account's: a report that says the work can go on elsewhere, or none
/// that says otherwise. A context window follows the conversation, so no account is out.
pub(super) fn account_is_out(event: &AgentEvent) -> bool {
    event
        .limit
        .as_ref()
        .is_none_or(coqui_acp_api::LimitHit::can_continue)
}

/// Whether `report` carries what must reach Universal Exports, so no queue drops it for room:
/// a job's answer, a Cable held for the person or a Cable sent.
pub(super) fn must_deliver(report: &AssistantReport) -> bool {
    report.events.iter().any(|event| {
        matches!(
            event.kind,
            AssistantEventKind::Accepted
                | AssistantEventKind::Rejected
                | AssistantEventKind::CableProposal
                | AssistantEventKind::CableSent
        )
    })
}

/// A report waiting for the desk's link to Universal Exports.
pub(super) type Queued = (AssistantReport, Option<Answered>);

/// The desk's reports in the order Universal Exports relies on: from before a harness gets a
/// message until Universal Exports has its `accepted`, the conversation's reports wait, and
/// once that `accepted` is refused none is sent but the Cables the harness sent, which
/// Universal Exports audits. Ordinary reports waiting
/// for their message's answer are bounded by `[assistant.desk] report_queue`, past which the
/// newest are dropped and the gateway sees a gap; a report [`must_deliver`] marks is never
/// dropped for room.
#[derive(Clone)]
pub(super) struct Outbox {
    pub(super) report: Reporter,
    pub(super) held: Arc<Mutex<BTreeMap<String, Held>>>,
    pub(super) tables: Tables,
}

/// A conversation's reports while its message's answer is unsettled, or after it was refused.
pub(super) enum Held {
    Waiting(Vec<AssistantReport>),
    /// Universal Exports refused the message's `accepted`: the harness is closing, and nothing
    /// it says is sent but its `cable_sent` events.
    Refused,
}

/// `report` with only its events of `kind`, when it has any.
fn only(report: &AssistantReport, kind: AssistantEventKind) -> Option<AssistantReport> {
    let events: Vec<AssistantEvent> = report
        .events
        .iter()
        .filter(|event| event.kind == kind)
        .cloned()
        .collect();
    (!events.is_empty()).then(|| AssistantReport {
        events,
        run_id: None,
        ..report.clone()
    })
}

impl Outbox {
    pub(super) fn new(report: Reporter) -> Self {
        Self {
            report,
            held: Arc::default(),
            tables: Arc::new(Default::default),
        }
    }

    /// Works by `tables` in place of the defaults.
    pub(super) fn with_tables(mut self, tables: Tables) -> Self {
        self.tables = tables;
        self
    }

    /// `[assistant.desk]` as it is now.
    pub(super) fn desk(&self) -> AssistantDeskLimits {
        (self.tables)().1
    }

    /// `[assistant.limits]` as it is now.
    pub(super) fn limits(&self) -> AssistantLimits {
        (self.tables)().0
    }

    /// Hands `report` to the link, its texts cut to `[assistant.limits] event_bytes`.
    fn emit(&self, mut report: AssistantReport, answered: Option<Answered>) {
        report.cut_texts(&(self.tables)().0);
        (self.report)(report, answered);
    }

    /// Sends `report`, or keeps it while its conversation's message is unsettled.
    pub(super) fn send(&self, report: AssistantReport) {
        let Ok(mut held) = self.held.lock() else {
            return self.deliver(report);
        };
        match held.get_mut(&report.conversation_id) {
            None => self.deliver(report),
            Some(Held::Refused) => self.refused(&report),
            Some(Held::Waiting(waiting))
                if self.desk().report_queue.allows(waiting.len() + 1) || must_deliver(&report) =>
            {
                waiting.push(report);
            }
            Some(Held::Waiting(_)) => tracing::info!(
                "an assistant report was dropped: too many wait for their message's answer"
            ),
        }
    }

    /// What is sent of a report of a harness whose `accepted` was refused: a Cable it sent, for
    /// the audit log.
    fn refused(&self, report: &AssistantReport) {
        if let Some(sent) = only(report, AssistantEventKind::CableSent) {
            self.deliver(sent);
        }
    }

    /// Hands `report` to the link.
    fn deliver(&self, report: AssistantReport) {
        self.emit(report, None);
    }

    /// Keeps `conversation`'s reports until [`Outbox::answer`] settles its message.
    pub(super) fn hold(&self, conversation: &str) {
        if let Ok(mut held) = self.held.lock() {
            held.insert(conversation.to_owned(), Held::Waiting(Vec::new()));
        }
    }

    /// Sends at once the reports waiting for `conversation`'s message that only say a harness
    /// closed: called with no harness running, so that harness is the one the message replaces.
    /// Told after the message's `accepted` they would read as her closing before she answered.
    pub(super) fn release_closed(&self, conversation: &str) {
        let closed = |report: &AssistantReport| {
            !report.events.is_empty()
                && report
                    .events
                    .iter()
                    .all(|event| event.kind == AssistantEventKind::Closed)
        };
        let released: Vec<AssistantReport> = match self.held.lock() {
            Ok(mut held) => match held.get_mut(conversation) {
                Some(Held::Waiting(waiting)) => {
                    let (released, kept) = std::mem::take(waiting).into_iter().partition(closed);
                    *waiting = kept;
                    released
                }
                _ => Vec::new(),
            },
            Err(_) => Vec::new(),
        };
        for report in released {
            self.deliver(report);
        }
    }

    /// Sends a job's answer behind every report queued before it and waits until it was sent;
    /// answers whether Universal Exports refused it. For a `message` job the reports held
    /// meanwhile follow it, or, when it was a refused `accepted`, are dropped with all later
    /// ones until the harness has closed ([`Outbox::closed`]), but for what
    /// [`Outbox::refused`] keeps.
    pub(super) async fn answer(&self, report: AssistantReport, message: bool) -> bool {
        let conversation = report.conversation_id.clone();
        let accepted = report
            .events
            .first()
            .is_some_and(|event| event.kind == AssistantEventKind::Accepted);
        let (answered, delivery) = tokio::sync::oneshot::channel();
        self.emit(report, Some(answered));
        // An answer that never reached Universal Exports is not a refusal.
        let delivery = delivery.await;
        let refused = delivery == Ok(Delivery::Refused);
        if message && let Ok(mut held) = self.held.lock() {
            if accepted && refused {
                if let Some(Held::Waiting(waiting)) = held.insert(conversation, Held::Refused) {
                    for report in &waiting {
                        self.refused(report);
                    }
                }
                return refused;
            }
            if let Some(Held::Waiting(waiting)) = held.remove(&conversation) {
                // Still under the lock, so a report sent meanwhile goes after these.
                for report in waiting {
                    self.deliver(report);
                }
            }
        }
        refused
    }

    /// Forgets that `conversation`'s `accepted` was refused, once its harness has closed.
    pub(super) fn closed(&self, conversation: &str) {
        if let Ok(mut held) = self.held.lock()
            && matches!(held.get(conversation), Some(Held::Refused))
        {
            held.remove(conversation);
        }
    }
}

/// Whether `job` carries a message for the harness, rather than a control or a commit.
pub(super) fn carries_message(job: &AssistantJob) -> bool {
    !(job.close
        || job.interrupt
        || job.commit.is_some()
        || job.cable_confirm.is_some()
        || job.cable_discard.is_some())
}

#[cfg(test)]
mod tests {
    use std::collections::VecDeque;
    use std::path::Path;
    use super::super::super::tests::test_state;
    use super::super::*;
    use crate::directorates::registry::contexts::{
        ContextSource, EVENTS_FORMAT as CONTEXT_EVENTS_FORMAT,
    };
    use crate::directorates::section_00::assistant::{
        AssistantChange, AssistantCommit, AssistantWorkspace,
    };
    use crate::guatiao::library::ProviderError;
    use crate::{CLEARED_EVENT, COMPACTED_EVENT, SessionChange, SessionCommand};
    use crate::directorates::section_00::agent::RunNetwork as NetOf;

    /// The close of the harness a message replaces is not told after the message's `accepted`,
    /// where it would read as her closing before she answered.
    #[test]
    fn a_replaced_harness_s_close_goes_before_the_messages_answer() {
        let sent: Arc<Mutex<Vec<AssistantReport>>> = Arc::default();
        let sink = sent.clone();
        let outbox = Outbox::new(Arc::new(move |report, _answered: Option<Answered>| {
            sink.lock().unwrap().push(report);
        }));
        let report = |kind: AssistantEventKind| AssistantReport {
            route: None,
            run: None,
            station_id: "hq".to_owned(),
            conversation_id: "c".to_owned(),
            job_id: None,
            run_id: None,
            events: vec![AssistantEvent::new(kind, None)],
        };
        outbox.hold("c");
        outbox.send(report(AssistantEventKind::Closed));
        outbox.send(report(AssistantEventKind::Text));
        assert!(sent.lock().unwrap().is_empty(), "held for the message");
        outbox.release_closed("c");
        let kinds: Vec<AssistantEventKind> = sent
            .lock()
            .unwrap()
            .iter()
            .flat_map(|report| report.events.iter().map(|event| event.kind.clone()))
            .collect();
        assert_eq!(
            kinds,
            [AssistantEventKind::Closed],
            "the rest waits for its answer"
        );
        outbox.release_closed("nothing-held");
    }
}
