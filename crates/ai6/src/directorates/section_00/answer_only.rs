//! Where an answer-only Codex thread's home lives, which the handler writes and the Station sweeps.
//!
//! Codex renders `CODEX_HOME/AGENTS.md` into every thread's prompt, so an answer-only thread runs with a
//! home of its own under the Station's state directory, one directory per Mission. The handler makes it
//! (`ai6-agent-codex`); the Station removes it when the Mission ends and when the Mission is purged.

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

/// Removes the home of `mission` under `homes`, except a login file a crash left in it: that one may be newer than
/// the login it was copied from, and the next thread that starts recovers it. A home that is not there is no error.
///
/// # Errors
///
/// The system's, for a file that cannot be removed.
pub fn sweep_in(homes: &std::path::Path, mission: &str) -> io::Result<()> {
    let dir = homes.join(home_name(mission));
    let entries = match std::fs::read_dir(&dir) {
        Ok(entries) => entries,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(()),
        Err(error) => return Err(error),
    };
    let mut kept = false;
    for entry in entries {
        let entry = entry?;
        if entry.file_name() == LOGIN_FILE {
            kept = true;
        } else if entry.file_type()?.is_dir() {
            std::fs::remove_dir_all(entry.path())?;
        } else {
            std::fs::remove_file(entry.path())?;
        }
    }
    if kept {
        Ok(())
    } else {
        std::fs::remove_dir(&dir)
    }
}

/// [`sweep_in`] under [`homes_dir`]. A failure is logged, never raised: the Mission it belongs to is over.
pub fn sweep(mission: &str) {
    let result = homes_dir().and_then(|homes| sweep_in(&homes, mission));
    if let Err(error) = result {
        tracing::warn!(%error, mission, "the answer-only Codex home of a Mission was not swept");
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

    #[test]
    fn a_sweep_removes_the_home_but_keeps_a_login_a_crash_left() {
        let base = tempfile::tempdir().unwrap();
        let home = base.path().join("m1");
        std::fs::create_dir_all(home.join("sessions")).unwrap();
        std::fs::write(home.join("sessions").join("rollout.jsonl"), "x").unwrap();
        std::fs::write(home.join("history.jsonl"), "x").unwrap();
        sweep_in(base.path(), "m1").unwrap();
        assert!(
            !home.exists(),
            "nothing but the rollout and history was there"
        );

        std::fs::create_dir_all(&home).unwrap();
        std::fs::write(home.join(LOGIN_FILE), "newer").unwrap();
        std::fs::write(home.join("history.jsonl"), "x").unwrap();
        sweep_in(base.path(), "m1").unwrap();
        assert_eq!(
            std::fs::read_to_string(home.join(LOGIN_FILE)).unwrap(),
            "newer"
        );
        assert!(!home.join("history.jsonl").exists());
        sweep_in(base.path(), "never-was").unwrap();
    }
}
