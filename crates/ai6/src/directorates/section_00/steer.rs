//! A person's words for a turn that is already running. An Agent Run's messages are text, so they
//! are one text in this form, which a Station sends only to a handler whose
//! [`AgentHandler::takes_mid_turn_messages`] says its harness takes them.
//!
//! A handler never refuses one with an error, which would end the turn it was meant to join: what
//! the harness does not take, it says nothing of, and the Station gives it again later. Once the
//! harness has the words in the running turn, the handler reports [`TAKEN_EVENT`] with the ID as
//! its text.
//!
//! [`AgentHandler::takes_mid_turn_messages`]: super::agent::AgentHandler::takes_mid_turn_messages

use serde::{Deserialize, Serialize};

/// What begins a message in this form: a NUL, which a person's text never holds, and the form's
/// name.
pub const STEER_PREFIX: &str = "\u{0}ai6-steer\n";

/// The kind of the event a handler reports when the running turn has the words; its text is the
/// [`Steer::id`].
pub const TAKEN_EVENT: &str = "message.taken";

/// Words for the running turn.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Steer {
    /// What [`TAKEN_EVENT`] names them by.
    pub id: String,
    /// What the harness is told.
    pub text: String,
}

impl Steer {
    /// The words as an Agent Run's text.
    pub fn encode(&self) -> String {
        let json = serde_json::to_string(self).unwrap_or_default();
        format!("{STEER_PREFIX}{json}")
    }

    /// The words a message in this form holds; `None` for any other text.
    pub fn decode(message: &str) -> Option<Self> {
        serde_json::from_str(message.strip_prefix(STEER_PREFIX)?).ok()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn words_for_a_running_turn_read_back_and_plain_text_is_none() {
        let steer = Steer {
            id: "1".to_owned(),
            text: "and G-2?".to_owned(),
        };
        assert_eq!(Steer::decode(&steer.encode()), Some(steer));
        assert_eq!(Steer::decode("and G-2?"), None);
    }
}
