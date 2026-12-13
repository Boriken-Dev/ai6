//! AI6's provider kinds as data, for a provider written in a language with no access to these
//! Rust traits.
//!
//! [`json()`] describes every kind AI6 declares (`ai6_agent_handler`, `ai6_terminal`,
//! `ai6_safehouse`, `ai6_theater_provider`, `ai6_source`, `ai6_tracker`, `ai6_secret`,
//! `ai6_account_provider`) and the
//! object kinds their slots name (`agent_session`, `process_spawner`, `spawned_process`, `login_prompter`,
//! `account_keeper` and `account_watch` from coqui-acp, `ai6_account_host`, `ai6_egress`, `ai6_agent_terminal`,
//! `ai6_terminal_run`, `ai6_safehouse_run`) in guatiao's description format, the document a
//! binding reads to build a provider's kinds. `kinds.json` beside this crate's `Cargo.toml` is
//! that text, committed and held current by a test; a Station hands the same text to the sources
//! of scripts.

use ai6_api::account::{AccountHostVtable, Ai6AccountProviderVtable, EgressVtable};
use ai6_api::safehouse::{SafeHouseProviderVtable, SafeHouseRunVtable};
use ai6_api::source::SourceVtable;
use ai6_api::tracker::TrackerVtable;
use coqui_acp_api::{
    AccountKeeperVtable, AccountWatchVtable, LoginPrompterVtable, ProcessSpawnerVtable,
    SpawnedProcessVtable,
};
use coqui_acp_provider::AgentSessionVtable;
use guatiao::Alloc;
use guatiao_serde::Presentation;
use guatiao_serde::text::json;

use crate::directorates::q::ephemeral::TheaterProviderVtable;
use crate::directorates::q::secret_kind::SecretProviderVtable;
use crate::directorates::q::terminal::{AgentTerminalVtable, TerminalRunVtable, TerminalVtable};
use crate::directorates::section_00::agent::AgentHandlerVtable;

/// Every kind AI6 declares, in declaration order, as one pretty-printed JSON document with a
/// final newline.
///
/// # Panics
///
/// Never in a correct build: a kind's description is JSON by construction.
#[must_use]
pub fn json() -> String {
    let kinds = [
        AgentSessionVtable::description(),
        AgentHandlerVtable::description(),
        AgentTerminalVtable::description(),
        TerminalVtable::description(),
        TerminalRunVtable::description(),
        SafeHouseProviderVtable::description(),
        SafeHouseRunVtable::description(),
        TheaterProviderVtable::description(),
        SourceVtable::description(),
        TrackerVtable::description(),
        SecretProviderVtable::description(),
        ProcessSpawnerVtable::description(),
        SpawnedProcessVtable::description(),
        LoginPrompterVtable::description(),
        AccountKeeperVtable::description(),
        AccountWatchVtable::description(),
        EgressVtable::description(),
        AccountHostVtable::description(),
        Ai6AccountProviderVtable::description(),
    ];
    let document = format!("{{\"kinds\":[{}]}}", kinds.join(","));
    let value = json::from_str(&document, Alloc::rust(), Presentation::new())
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
