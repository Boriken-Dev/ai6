//! What an Agent said last in its turn, for a handler that ends a turn without saying it again:
//! Codex and the Agent Client Protocol stream their answer and then only say the turn is over.

use coqui_acp_provider::{AgentEvent, COMPLETED_EVENT, TEXT_EVENT};

use super::ledger::leaves_the_answer_open;
use crate::bounds::Limit;

/// The text of the message an Agent is saying, or said last, in the turn that runs.
pub(super) struct LastWords {
    text: String,
    /// Whether something followed the text, so that more text is another message.
    ended: bool,
    limit: Limit,
}

impl LastWords {
    /// Keeps one byte more than `limit` allows, so that whoever files the text marks it as cut.
    pub(super) const fn new(limit: Limit) -> Self {
        Self {
            text: String::new(),
            ended: false,
            limit,
        }
    }

    /// Follows `event`, and gives the last message streamed in a turn at the end of it.
    pub(super) fn follow(&mut self, event: &AgentEvent) -> Option<String> {
        if event.kind == TEXT_EVENT {
            if std::mem::take(&mut self.ended) {
                self.text.clear();
            }
            for piece in event.text.iter().flat_map(|text| text.chars()) {
                if !self.limit.allows(self.text.len()) {
                    break;
                }
                self.text.push(piece);
            }
            return None;
        }
        if event.kind != COMPLETED_EVENT {
            self.ended |= !leaves_the_answer_open(&event.kind);
            return None;
        }
        self.ended = false;
        let streamed = std::mem::take(&mut self.text);
        Some(streamed).filter(|text| !text.trim().is_empty())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use coqui_acp_provider::TOOL_EVENT;

    fn told(limit: Limit, events: &[(&str, Option<&str>)]) -> Option<String> {
        let mut words = LastWords::new(limit);
        let mut last = None;
        for (kind, text) in events {
            last = words.follow(&AgentEvent::new(*kind, text.map(str::to_owned)));
        }
        last
    }

    #[test]
    fn the_last_message_streamed_closes_a_turn_that_ends_without_one() {
        assert_eq!(
            told(
                Limit::at(64),
                &[
                    (TEXT_EVENT, Some("I look first.")),
                    (TOOL_EVENT, None),
                    (TEXT_EVENT, Some("It is ")),
                    ("usage", None),
                    (TEXT_EVENT, Some("done.")),
                    ("item/completed", Some("It is done.")),
                    (COMPLETED_EVENT, None),
                ],
            ),
            Some("It is done.".to_owned())
        );
    }

    #[test]
    fn a_turn_that_says_nothing_has_no_words_of_the_turn_before() {
        assert_eq!(
            told(
                Limit::at(64),
                &[
                    (TEXT_EVENT, Some("the first turn")),
                    (COMPLETED_EVENT, None),
                    (COMPLETED_EVENT, None),
                ],
            ),
            None
        );
    }

    #[test]
    fn what_is_kept_ends_just_past_the_limit() {
        assert_eq!(
            told(
                Limit::at(4),
                &[(TEXT_EVENT, Some("123456789")), (COMPLETED_EVENT, None)],
            ),
            Some("12345".to_owned())
        );
    }
}
