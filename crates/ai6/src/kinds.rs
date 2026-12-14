//! AI6's provider kinds as data, for a provider written in a language with no access to these
//! Rust traits.
//!
//! [`json()`] describes every kind AI6 declares ([`KINDS`]: `ai6_agent_handler`, `ai6_terminal`,
//! `ai6_safehouse`, `ai6_theater_provider`, `ai6_source`, `ai6_tracker`, `ai6_secret`,
//! `ai6_account_provider`, ...) and, through their slots, the object kinds they name (`agent_session`,
//! `process_spawner`, `spawned_process`, `login_prompter`, `account_keeper` and `account_watch` from
//! coqui-acp, `ai6_account_host`, `ai6_egress`, `ai6_agent_terminal`, `ai6_terminal_run`,
//! `ai6_safehouse_run`) in guatiao's description format, the document a binding reads to build a
//! provider's kinds. `kinds.json` beside this crate's `Cargo.toml` is that text, committed and held
//! current by a test; a Station hands the same text to the sources of scripts.

use agentic_host::{ExecSource, FilesSource, TerminalSource};
use ai6_api::account::{AccountHost, Ai6AccountProvider, Egress};
use ai6_api::safehouse::{SafeHouseProvider, SafeHouseRun};
use ai6_api::source::Source;
use ai6_api::tracker::Tracker;
use guatiao::Alloc;
use guatiao::library::Kind;
use guatiao::library::kind::{Describe, kind_document};
use guatiao_serde::Presentation;
use guatiao_serde::text::json;

use crate::directorates::q::ephemeral::TheaterProvider;
use crate::directorates::q::secret_kind::SecretProvider;
use crate::directorates::q::terminal::{AgentTerminal, Terminal, TerminalRun};
use crate::directorates::section_00::agent::AgentHandler;

/// AI6's own kinds, the starting points of [`json()`]. A kind one of their slots names (another
/// of AI6's, or one from a crate AI6 builds on, such as coqui-acp's `agent_session`) is described
/// with it and need not be listed.
pub const KINDS: &[Describe] = &[
    <dyn AgentHandler as Kind>::describe,
    <dyn AgentTerminal as Kind>::describe,
    <dyn Terminal as Kind>::describe,
    <dyn TerminalRun as Kind>::describe,
    <dyn SafeHouseProvider as Kind>::describe,
    <dyn SafeHouseRun as Kind>::describe,
    <dyn TheaterProvider as Kind>::describe,
    <dyn Source as Kind>::describe,
    <dyn Tracker as Kind>::describe,
    <dyn SecretProvider as Kind>::describe,
    <dyn Egress as Kind>::describe,
    <dyn AccountHost as Kind>::describe,
    <dyn Ai6AccountProvider as Kind>::describe,
    // A script may serve these (agentic-host's way into a Theater), so its author needs them described.
    <dyn ExecSource as Kind>::describe,
    <dyn FilesSource as Kind>::describe,
    <dyn TerminalSource as Kind>::describe,
];

/// Every kind AI6 declares, and every object kind they reach, as one pretty-printed JSON document
/// with a final newline.
///
/// # Panics
///
/// Never in a correct build: a kind's description is JSON by construction.
#[must_use]
pub fn json() -> String {
    let value = json::from_str(&kind_document(KINDS), Alloc::rust(), Presentation::new())
        .expect("a kind's description is JSON");
    let mut text = json::to_string_pretty(&value, Presentation::new()).expect("written");
    text.push('\n');
    text
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_account_provider_kind_and_the_host_lent_to_it_are_listed_for_scripts() {
        let committed = std::fs::read_to_string(
            std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("kinds.json"),
        )
        .expect("kinds.json is committed");
        for name in ["ai6_account_provider", "ai6_account_host", "ai6_egress"] {
            assert!(
                committed.contains(&format!("\"name\": \"{name}\"")),
                "kinds.json does not list {name}"
            );
        }
    }

    #[test]
    fn the_kinds_of_crates_ai6_builds_on_come_with_the_slots_that_name_them() {
        let document = json();
        let described = guatiao::library::kind::undescribed_kinds(
            &document,
            [
                "agent_session",
                "process_spawner",
                "spawned_process",
                "login_prompter",
                "account_keeper",
                "account_watch",
            ],
        )
        .expect("the document is a kind description document");
        assert!(
            described.is_empty(),
            "no slot of AI6's own kinds names {described:?}, so it is not in the kind document: \
             list it in KINDS"
        );
    }

    #[test]
    fn the_committed_kinds_are_what_this_build_declares() {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("kinds.json");
        let fresh = json();
        if std::env::var_os("AI6_UPDATE_KINDS").is_some() {
            std::fs::write(&path, &fresh).expect("kinds.json is written");
        }
        let committed = std::fs::read_to_string(&path).expect("kinds.json is committed");
        assert!(
            committed == fresh,
            "kinds.json is not what this build declares. Regenerate it:\n  \
             AI6_UPDATE_KINDS=1 cargo test -p ai6 --lib the_committed_kinds"
        );
    }
}
