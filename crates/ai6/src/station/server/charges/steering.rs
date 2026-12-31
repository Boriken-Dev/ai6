//! A person's message to a charge whose turn is running, for a harness that takes more words.
//!
//! The message stays a control of the charge's record until the harness says the turn has it
//! ([`crate::TAKEN_EVENT`]). Then the turn owns it, as it owns what began it: taken off when the
//! turn ends, and waiting again once if the Station stops first. One the harness never says it has
//! goes back to the head of the queue and is the next turn's.

use std::collections::VecDeque;

use coqui_acp_provider::{AgentMessage, AgentSession};
use guatiao::library::Object;

use super::super::ledger::Standing;
use super::{Live, PersonPrompt, said_cut_note, turn, unix_now, write};
use crate::directorates::registry::charges::{ChargeLogEntry, ChargeUpdate};
use crate::station::server::DaemonState;
use crate::{MessageContent, SessionCommand, Steer};

/// The kinds of the frames that say where a message is: written into the running turn, and then
/// read by it. Their text is the message.
const WAITING_FRAME: &str = "message.waiting";
const READ_FRAME: &str = "message.read";

/// The messages handed to the turn under way, each oldest first.
#[derive(Default)]
pub(super) struct Steered {
    offered: VecDeque<PersonPrompt>,
    taken: Vec<PersonPrompt>,
}

impl Live {
    pub(super) fn begins_turn(&self, at: f64) {
        if let Ok(mut began) = self.turn_began.lock() {
            *began = at;
        }
    }
}

/// What the harness is told: the words, after whose they are.
fn told(prompt: &PersonPrompt) -> String {
    format!("{} wrote while you work:\n\n{}", prompt.person, prompt.text)
}

/// Whether `prompt` can join the turn under way, which `of` began (`None` for a wake): only that
/// person's or a wake, and only words, not a command or a message with images, which are a turn of
/// their own.
fn joins(prompt: &PersonPrompt, of: Option<&str>) -> bool {
    of.is_none_or(|person| person == prompt.person)
        && prompt.control.is_some()
        && matches!(SessionCommand::parse(&prompt.text), Ok(None))
        && MessageContent::decode(&prompt.text).is_none()
}

fn frame(live: &Live, kind: &str, text: &str) {
    live.room
        .publish_event(&coqui_acp_provider::AgentEvent::new(
            kind,
            Some(text.to_owned()),
        ));
}

/// Hands `run` the messages that wait, in their order, up to the first that cannot join the turn
/// `of` began.
pub(super) fn offer(live: &Live, run: &Object<dyn AgentSession>, of: Option<&str>) {
    loop {
        let Ok(mut prompts) = live.prompts.lock() else {
            return;
        };
        if !prompts.front().is_some_and(|prompt| joins(prompt, of)) {
            return;
        }
        let Some(prompt) = prompts.pop_front() else {
            return;
        };
        drop(prompts);
        let steer = Steer {
            id: prompt.control.clone().unwrap_or_default(),
            text: told(&prompt),
        };
        // Listed before it is sent, so the answer finds it.
        frame(live, WAITING_FRAME, &prompt.text);
        let Ok(mut steered) = live.steered.lock() else {
            return;
        };
        steered.offered.push_back(prompt);
        drop(steered);
        let _ = run.send_message(AgentMessage {
            text: steer.encode(),
        });
    }
}

/// The turn has the message `id`: it is recorded as the turn's, and said so to who is attached.
pub(super) fn taken(state: &DaemonState, live: &Live, standing: Option<&Standing>, id: &str) {
    let Ok(mut steered) = live.steered.lock() else {
        return;
    };
    let Some(at) = steered
        .offered
        .iter()
        .position(|prompt| prompt.control.as_deref() == Some(id))
    else {
        return;
    };
    let Some(mut prompt) = steered.offered.remove(at) else {
        return;
    };
    frame(live, READ_FRAME, &prompt.text);
    if let Some(standing) = standing
        && !prompt.recorded
    {
        state
            .ledgers
            .standing_said(state, standing, &prompt.person, &prompt.text);
        prompt.recorded = true;
    }
    steered.taken.push(prompt);
    drop(steered);
    let began = live.turn_began.lock().map_or_else(|_| unix_now(), |at| *at);
    if let Err(error) = state.intake.update_charge(
        &live.scope.to_string(),
        &state.station_id,
        live.fence.load(std::sync::atomic::Ordering::Acquire),
        Some(live.settings().settings.lease.0),
        ChargeUpdate::default().started(began, vec![id.to_owned()]),
    ) {
        tracing::error!(
            "charge {}: a message its turn took was not recorded: {error}",
            live.scope
        );
    }
}

fn take_all(live: &Live) -> Steered {
    live.steered
        .lock()
        .map(|mut steered| std::mem::take(&mut *steered))
        .unwrap_or_default()
}

/// Puts `prompts` back at the head of the queue, in their order.
fn requeue(live: &Live, prompts: impl DoubleEndedIterator<Item = PersonPrompt>) {
    if let Ok(mut queue) = live.prompts.lock() {
        for prompt in prompts.rev() {
            queue.push_front(prompt);
        }
    }
}

/// The turn is tried again in another conversation: what it was handed waits to be handed again.
pub(super) fn give_back(live: &Live) {
    let Steered { offered, taken } = take_all(live);
    let all: Vec<PersonPrompt> = taken.into_iter().chain(offered).collect();
    requeue(live, all.into_iter());
}

/// What the turn that ended as `outcome` was handed: the messages it took are answered and logged
/// as a prompt of their own is, and the others wait for the next turn.
pub(super) async fn settle(
    state: &DaemonState,
    live: &std::sync::Arc<Live>,
    outcome: &turn::Outcome,
) {
    let Steered { offered, taken } = take_all(live);
    if !offered.is_empty() {
        // A harness that still holds one could run it by itself, and it would be told twice.
        turn::close_charge(live);
        requeue(live, offered.into_iter());
    }
    if taken.is_empty() {
        return;
    }
    let now = unix_now();
    let said = if outcome.said.is_empty() {
        String::new()
    } else {
        format!(
            ". It said: {}{}",
            outcome.said,
            said_cut_note(outcome.said_cut)
        )
    };
    let ids: Vec<String> = taken
        .iter()
        .filter_map(|prompt| prompt.control.clone())
        .collect();
    let mut update = ChargeUpdate::default().took_controls(ids.clone());
    if let Some((handler, run)) = &outcome.run {
        update = update.run(handler.clone(), run.clone());
    }
    for prompt in &taken {
        update = update.log(
            ChargeLogEntry::new(
                "prompt",
                format!(
                    "{} prompted it; the turn ended {}{said}",
                    prompt.person, outcome.ended
                ),
                now,
            )
            .answering(&prompt.person),
        );
    }
    let _ = write(state, live, update).await;
    if let Ok(mut held) = live.prompt_controls.lock() {
        for id in &ids {
            held.remove(id);
        }
    }
}
