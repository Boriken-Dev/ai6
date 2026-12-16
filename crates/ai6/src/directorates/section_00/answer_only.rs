//! Where an answer-only Codex thread's home lives, which the handler writes.
//!
//! Codex renders `CODEX_HOME/AGENTS.md` into every thread's prompt, so an answer-only thread runs with a
//! home of its own under the Station's state directory, one directory per Mission. The handler makes it
//! (`ai6-agent-codex`).

use std::io;
use std::path::PathBuf;

/// The file a home keeps its login in.
pub const LOGIN_FILE: &str = "auth.json";

/// The directory that holds every Mission's home: `codex-answer-only` under the Station's state directory.
///
/// # Errors
///
/// When the state directory cannot be determined.
pub fn homes_dir() -> io::Result<PathBuf> {
    crate::bootstrap::platform_state_dir()
        .map(|state| state.join("codex-answer-only"))
        .map_err(io::Error::other)
}

/// A directory name for `mission`: its own characters when they are letters, digits, `-` and `_`, each other
/// one replaced, at most 128 of them.
#[must_use]
pub fn home_name(mission: &str) -> String {
    let name: String = mission
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || matches!(c, '-' | '_') {
                c
            } else {
                '_'
            }
        })
        .take(128)
        .collect();
    if name.is_empty() {
        "_".to_owned()
    } else {
        name
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_mission_name_is_one_path_component() {
        assert_eq!(home_name("review--brief"), "review--brief");
        assert_eq!(home_name("../etc/x"), "___etc_x");
        assert_eq!(home_name(""), "_");
    }
}
