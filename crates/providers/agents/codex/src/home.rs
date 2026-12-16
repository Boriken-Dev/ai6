//! The `CODEX_HOME` of an answer-only thread.
//!
//! Codex renders `CODEX_HOME/AGENTS.md` into every thread's prompt, and no setting turns that off
//! (Codex 0.166.0, `codex debug prompt-input`). An answer-only thread therefore runs with a home
//! the Station writes: the account's `auth.json` and nothing else Codex reads as the user's own
//! instructions or configuration. It is kept per Mission, so a resume finds its thread's rollout.

use std::collections::BTreeMap;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};

use ai6::directorates::section_00::records;
use ai6::private_file;

/// The login file Codex reads from its home.
const LOGIN: &str = "auth.json";

/// What Codex reads from its home as instructions or configuration: never part of this home,
/// so one a thread left there is removed at the next start.
const NEVER_KEPT: [&str; 3] = ["AGENTS.md", "AGENTS.override.md", "config.toml"];

/// The directory under the Station's state directory that holds one home per Mission.
const ROOT: &str = "codex-answer-only";

/// An answer-only thread's home, with the login of the home it replaces. Released when the Run
/// closes: a login Codex renewed in it is written back first, and the copy is removed.
pub(crate) struct AnswerOnlyHome {
    dir: PathBuf,
    /// The configured home, whose login this one copies and receives back.
    source: Option<PathBuf>,
    released: AtomicBool,
}

impl AnswerOnlyHome {
    /// The home of `mission` under the Station's state directory, holding a copy of the login
    /// in `environment`'s `CODEX_HOME` (else `~/.codex`).
    pub(crate) fn prepare(
        environment: &BTreeMap<String, String>,
        mission: &str,
    ) -> io::Result<Self> {
        let state = ai6::bootstrap::platform_state_dir().map_err(io::Error::other)?;
        Self::prepare_in(&state.join(ROOT), environment, mission)
    }

    fn prepare_in(
        root: &Path,
        environment: &BTreeMap<String, String>,
        mission: &str,
    ) -> io::Result<Self> {
        let dir = root.join(directory_name(mission));
        std::fs::create_dir_all(&dir)?;
        private_file::restrict_dir(root)?;
        private_file::restrict_dir(&dir)?;
        for name in NEVER_KEPT {
            match std::fs::remove_file(dir.join(name)) {
                Ok(()) => {}
                Err(error) if error.kind() == io::ErrorKind::NotFound => {}
                Err(error) => return Err(error),
            }
        }
        let source = records::configured_dir(environment, "CODEX_HOME", ".codex");
        if let Some(login) = source.as_ref().map(|source| source.join(LOGIN))
            && let Ok(bytes) = std::fs::read(&login)
        {
            private_file::replace(&dir.join(LOGIN), &bytes)?;
        }
        Ok(Self {
            dir,
            source,
            released: AtomicBool::new(false),
        })
    }

    /// The directory the thread runs with as `CODEX_HOME`.
    #[cfg(test)]
    pub(crate) fn dir(&self) -> &Path {
        &self.dir
    }

    /// `environment` with this home as `CODEX_HOME`.
    pub(crate) fn environment(
        &self,
        environment: &BTreeMap<String, String>,
    ) -> BTreeMap<String, String> {
        let mut environment = environment.clone();
        environment.insert(
            "CODEX_HOME".to_owned(),
            self.dir.to_string_lossy().into_owned(),
        );
        environment
    }

    /// Writes the login back to the home it was copied from when Codex renewed it (its refresh
    /// token is single use, so the original would otherwise go stale), then removes the copy.
    /// Does nothing the second time.
    pub(crate) fn release(&self) {
        if self.released.swap(true, Ordering::AcqRel) {
            return;
        }
        let copy = self.dir.join(LOGIN);
        if let (Some(source), Ok(renewed)) = (&self.source, std::fs::read(&copy)) {
            let original = source.join(LOGIN);
            if std::fs::read(&original).is_ok_and(|bytes| bytes != renewed) {
                let _ = private_file::replace(&original, &renewed);
            }
        }
        let _ = std::fs::remove_file(copy);
    }
}

impl Drop for AnswerOnlyHome {
    fn drop(&mut self) {
        self.release();
    }
}

/// A directory name for `mission`: its own when it is made of file-safe characters, else with
/// each other character replaced.
fn directory_name(mission: &str) -> String {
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

    fn scratch(name: &str) -> PathBuf {
        let dir =
            std::env::temp_dir().join(format!("ai6-codex-home-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn a_home_holds_the_login_and_none_of_the_users_instructions() {
        let base = scratch("holds");
        let source = base.join("user");
        std::fs::create_dir_all(&source).unwrap();
        std::fs::write(source.join("auth.json"), b"{\"login\":1}").unwrap();
        std::fs::write(source.join("AGENTS.md"), b"HOME-INSTRUCTIONS").unwrap();
        std::fs::write(source.join("config.toml"), b"model = \"x\"").unwrap();
        let environment = BTreeMap::from([(
            "CODEX_HOME".to_owned(),
            source.to_string_lossy().into_owned(),
        )]);
        let home = AnswerOnlyHome::prepare_in(&base.join("root"), &environment, "m--1").unwrap();
        let mut names: Vec<_> = std::fs::read_dir(home.dir())
            .unwrap()
            .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        names.sort();
        assert_eq!(names, ["auth.json"]);
        assert_eq!(
            home.environment(&environment)["CODEX_HOME"],
            home.dir().to_string_lossy()
        );
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn a_renewed_login_goes_back_to_its_home_and_the_copy_is_removed() {
        let base = scratch("renewed");
        let source = base.join("user");
        std::fs::create_dir_all(&source).unwrap();
        std::fs::write(source.join("auth.json"), b"old").unwrap();
        let environment = BTreeMap::from([(
            "CODEX_HOME".to_owned(),
            source.to_string_lossy().into_owned(),
        )]);
        let home = AnswerOnlyHome::prepare_in(&base.join("root"), &environment, "m").unwrap();
        std::fs::write(home.dir().join("auth.json"), b"renewed").unwrap();
        home.release();
        assert_eq!(std::fs::read(source.join("auth.json")).unwrap(), b"renewed");
        assert!(!home.dir().join("auth.json").exists());
        // A second release, and the drop after it, change nothing.
        std::fs::write(source.join("auth.json"), b"later").unwrap();
        home.release();
        assert_eq!(std::fs::read(source.join("auth.json")).unwrap(), b"later");
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn an_instructions_file_a_thread_left_is_removed_at_the_next_start() {
        let base = scratch("left");
        let environment = BTreeMap::from([(
            "CODEX_HOME".to_owned(),
            base.join("none").to_string_lossy().into_owned(),
        )]);
        let root = base.join("root");
        let first = AnswerOnlyHome::prepare_in(&root, &environment, "m").unwrap();
        std::fs::write(first.dir().join("AGENTS.md"), b"planted").unwrap();
        std::fs::write(first.dir().join("AGENTS.override.md"), b"planted").unwrap();
        let second = AnswerOnlyHome::prepare_in(&root, &environment, "m").unwrap();
        assert!(!second.dir().join("AGENTS.md").exists());
        assert!(!second.dir().join("AGENTS.override.md").exists());
        assert!(!second.dir().join("auth.json").exists(), "no login to copy");
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn a_mission_name_is_one_path_component() {
        assert_eq!(directory_name("review--brief"), "review--brief");
        assert_eq!(directory_name("../etc/x"), "___etc_x");
        assert_eq!(directory_name(""), "_");
    }
}
