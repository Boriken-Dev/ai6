//! The `CODEX_HOME` of an answer-only thread.
//!
//! Codex renders `CODEX_HOME/AGENTS.md` into every thread's prompt, and no setting turns that off
//! (Codex 0.166.0, `codex debug prompt-input`). An answer-only thread therefore runs with a home
//! the Station writes: the account's `auth.json` and nothing else Codex reads as the user's own
//! instructions or configuration. It is kept per Mission, so a resume finds the thread's rollout,
//! and the Station removes it when the Mission ends ([`ai6::directorates::section_00::answer_only`]).
//!
//! Codex renews a login by itself and its refresh token is single use, so the copy is written back
//! to the configured home when the thread closes, but only if it changed and the original has not
//! changed meanwhile; if it has, the login renewed last (`last_refresh`) is the one kept.

use std::collections::BTreeMap;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, MutexGuard};
use std::time::{Duration, SystemTime};

use ai6::directorates::section_00::answer_only::{LOGIN_FILE as LOGIN, home_name};
use ai6::directorates::section_00::records;
use ai6::private_file;

/// What Codex reads from its home as instructions or configuration: never part of this home,
/// so one a thread left there is removed at the next start.
const NEVER_KEPT: [&str; 3] = ["AGENTS.md", "AGENTS.override.md", "config.toml"];

/// How long a login lock file may stand before it is taken for a crash's leftover.
const STALE_LOCK: Duration = Duration::from_secs(30);

/// How long a start or a close waits for the login lock.
const LOCK_WAIT: Duration = Duration::from_secs(5);

/// The homes whose thread is running in this process, with how many: a login in one is not a
/// crash's leftover.
fn running() -> &'static Mutex<BTreeMap<PathBuf, usize>> {
    static RUNNING: Mutex<BTreeMap<PathBuf, usize>> = Mutex::new(BTreeMap::new());
    &RUNNING
}

/// The logins of every home are compared and written under this lock, and under a lock file for
/// another process of the same Station user.
struct LoginLock {
    file: PathBuf,
    _guard: MutexGuard<'static, ()>,
}

impl LoginLock {
    fn take(root: &Path) -> io::Result<Self> {
        static LOGINS: Mutex<()> = Mutex::new(());
        let guard = LOGINS
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let file = root.join(".login.lock");
        let started = std::time::Instant::now();
        loop {
            match std::fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(&file)
            {
                Ok(_) => {
                    return Ok(Self {
                        file,
                        _guard: guard,
                    });
                }
                Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {
                    let stale = std::fs::metadata(&file)
                        .and_then(|meta| meta.modified())
                        .ok()
                        .and_then(|at| SystemTime::now().duration_since(at).ok())
                        .is_some_and(|age| age > STALE_LOCK);
                    if stale {
                        let _ = std::fs::remove_file(&file);
                    } else if started.elapsed() > LOCK_WAIT {
                        return Err(io::Error::new(
                            io::ErrorKind::TimedOut,
                            "the Codex login lock is held by another process",
                        ));
                    } else {
                        std::thread::sleep(Duration::from_millis(20));
                    }
                }
                Err(error) => return Err(error),
            }
        }
    }
}

impl Drop for LoginLock {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.file);
    }
}

/// An answer-only thread's home, with the login of the home it replaces. Released when the Run
/// closes: a login Codex renewed in it is written back first, and the copy is removed.
pub(crate) struct AnswerOnlyHome {
    root: PathBuf,
    dir: PathBuf,
    /// The configured home, whose login this one copies and may give back.
    source: Option<PathBuf>,
    /// The bytes of the login as they were copied, to tell a renewal from no change.
    copied: Option<Vec<u8>>,
    released: AtomicBool,
}

impl AnswerOnlyHome {
    /// The home of `mission` under the Station's state directory, holding a copy of the login
    /// in `environment`'s `CODEX_HOME` (else `~/.codex`).
    pub(crate) fn prepare(
        environment: &BTreeMap<String, String>,
        mission: &str,
    ) -> io::Result<Self> {
        Self::prepare_in(&state_root()?, environment, mission)
    }

    fn prepare_in(
        root: &Path,
        environment: &BTreeMap<String, String>,
        mission: &str,
    ) -> io::Result<Self> {
        let dir = root.join(home_name(mission));
        std::fs::create_dir_all(&dir)?;
        private_file::restrict_dir(root)?;
        private_file::restrict_dir(&dir)?;
        let _lock = LoginLock::take(root)?;
        for name in NEVER_KEPT {
            match std::fs::remove_file(dir.join(name)) {
                Ok(()) => {}
                Err(error) if error.kind() == io::ErrorKind::NotFound => {}
                Err(error) => return Err(error),
            }
        }
        let source = records::configured_dir(environment, "CODEX_HOME", ".codex");
        let original_file = source.as_ref().map(|source| source.join(LOGIN));
        let mut original = original_file
            .as_ref()
            .and_then(|file| std::fs::read(file).ok());
        let mut running = running()
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let copy = dir.join(LOGIN);
        if !running.contains_key(&dir)
            && let Ok(leftover) = std::fs::read(&copy)
        {
            // A crash left it: a login Codex renewed there may be newer than the configured one.
            if let (Some(file), Some(current)) = (&original_file, &original)
                && renewed_after(&leftover, current)
            {
                private_file::replace(file, &leftover)?;
                original = Some(leftover);
            }
            let _ = std::fs::remove_file(&copy);
        }
        if let Some(bytes) = &original {
            private_file::replace(&copy, bytes)?;
        }
        *running.entry(dir.clone()).or_default() += 1;
        Ok(Self {
            root: root.to_owned(),
            dir,
            source,
            copied: original,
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

    /// Gives the login back when Codex renewed it, then removes the copy; does nothing the second time.
    ///
    /// The copy is written to the configured home only when it changed since it was made and the
    /// configured login still is what was copied. When the configured one changed meanwhile (another
    /// thread, or Codex itself, renewed it), whichever was renewed last stays and the other is dropped.
    pub(crate) fn release(&self) {
        if self.released.swap(true, Ordering::AcqRel) {
            return;
        }
        let lock = LoginLock::take(&self.root);
        let copy = self.dir.join(LOGIN);
        if let (Ok(_), Some(source), Some(copied), Ok(renewed)) =
            (&lock, &self.source, &self.copied, std::fs::read(&copy))
        {
            let original = source.join(LOGIN);
            if renewed != *copied {
                let current = std::fs::read(&original).ok();
                let give_back = match &current {
                    Some(current) if current == copied => true,
                    Some(current) => renewed_after(&renewed, current),
                    None => false,
                };
                if give_back {
                    let _ = private_file::replace(&original, &renewed);
                }
            }
        }
        let _ = std::fs::remove_file(copy);
        let mut running = running()
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if let Some(count) = running.get_mut(&self.dir) {
            *count -= 1;
            if *count == 0 {
                running.remove(&self.dir);
            }
        }
    }
}

impl Drop for AnswerOnlyHome {
    fn drop(&mut self) {
        self.release();
    }
}

/// The directory that holds the Mission homes: the Station's, and under test a temporary one.
fn state_root() -> io::Result<PathBuf> {
    #[cfg(test)]
    {
        Ok(tests::state_root())
    }
    #[cfg(not(test))]
    {
        ai6::directorates::section_00::answer_only::homes_dir()
    }
}

/// Whether the login `a` was renewed after `b`, by the `last_refresh` each carries; one without it never is.
fn renewed_after(a: &[u8], b: &[u8]) -> bool {
    matches!((last_refresh(a), last_refresh(b)), (Some(a), Some(b)) if a > b)
}

/// A login file's `last_refresh` as nanoseconds since the epoch.
fn last_refresh(login: &[u8]) -> Option<i128> {
    #[derive(serde::Deserialize)]
    struct Login {
        last_refresh: Option<String>,
    }
    let login: Login = serde_json::from_slice(login).ok()?;
    nanos_of(&login.last_refresh?)
}

/// An RFC 3339 time (`2026-12-16T13:00:00.123Z`, or with an offset) as nanoseconds since the epoch.
fn nanos_of(text: &str) -> Option<i128> {
    let (date, rest) = text.split_once(['T', 't', ' '])?;
    let mut date = date.split('-');
    let (year, month, day): (i64, i64, i64) = (
        date.next()?.parse().ok()?,
        date.next()?.parse().ok()?,
        date.next()?.parse().ok()?,
    );
    if date.next().is_some() || !(1..=12).contains(&month) || !(1..=31).contains(&day) {
        return None;
    }
    let split = rest.find(['Z', 'z', '+', '-']);
    let (clock, zone) = rest.split_at(split.unwrap_or(rest.len()));
    let (clock, fraction) = clock.split_once('.').unwrap_or((clock, ""));
    let mut clock = clock.split(':');
    let (hour, minute, second): (i64, i64, i64) = (
        clock.next()?.parse().ok()?,
        clock.next()?.parse().ok()?,
        clock.next()?.parse().ok()?,
    );
    if clock.next().is_some() || hour > 23 || minute > 59 || second > 60 {
        return None;
    }
    let mut nanos: i128 = 0;
    for (index, digit) in fraction.chars().take(9).enumerate() {
        nanos += i128::from(digit.to_digit(10)?) * 10_i128.pow(8 - u32::try_from(index).ok()?);
    }
    let offset: i64 = match zone {
        "" | "Z" | "z" => 0,
        zone => {
            let sign = if zone.starts_with('-') { -1 } else { 1 };
            let (h, m) = zone[1..].split_once(':')?;
            sign * (h.parse::<i64>().ok()? * 3600 + m.parse::<i64>().ok()? * 60)
        }
    };
    // Days since 1970-01-01 of a proleptic Gregorian date.
    let shifted_year = if month <= 2 { year - 1 } else { year };
    let era = shifted_year.div_euclid(400);
    let year_of_era = shifted_year - era * 400;
    let day_of_year = (153 * (month + if month > 2 { -3 } else { 9 }) + 2) / 5 + day - 1;
    let day_of_era = year_of_era * 365 + year_of_era / 4 - year_of_era / 100 + day_of_year;
    let days = era * 146_097 + day_of_era - 719_468;
    let seconds = days * 86_400 + hour * 3600 + minute * 60 + second - offset;
    Some(i128::from(seconds) * 1_000_000_000 + nanos)
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// The state directory every test of this process shares: the real one is never touched.
    pub(crate) fn state_root() -> PathBuf {
        static ROOT: std::sync::OnceLock<PathBuf> = std::sync::OnceLock::new();
        ROOT.get_or_init(|| {
            let dir = std::env::temp_dir().join(format!("ai6-codex-state-{}", std::process::id()));
            std::fs::create_dir_all(&dir).unwrap();
            dir
        })
        .clone()
    }

    fn scratch(name: &str) -> PathBuf {
        let dir =
            std::env::temp_dir().join(format!("ai6-codex-home-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn login(refreshed: &str, tag: &str) -> Vec<u8> {
        format!("{{\"tag\":\"{tag}\",\"last_refresh\":\"{refreshed}\"}}").into_bytes()
    }

    fn environment_of(source: &Path) -> BTreeMap<String, String> {
        BTreeMap::from([(
            "CODEX_HOME".to_owned(),
            source.to_string_lossy().into_owned(),
        )])
    }

    #[test]
    fn a_home_holds_the_login_and_none_of_the_users_instructions() {
        let base = scratch("holds");
        let source = base.join("user");
        std::fs::create_dir_all(&source).unwrap();
        std::fs::write(source.join("auth.json"), b"{\"login\":1}").unwrap();
        std::fs::write(source.join("AGENTS.md"), b"HOME-INSTRUCTIONS").unwrap();
        std::fs::write(source.join("config.toml"), b"model = \"x\"").unwrap();
        let environment = environment_of(&source);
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
        let home =
            AnswerOnlyHome::prepare_in(&base.join("root"), &environment_of(&source), "m").unwrap();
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
    fn a_newer_login_written_to_the_original_while_the_thread_runs_survives_its_close() {
        let base = scratch("newer");
        let source = base.join("user");
        std::fs::create_dir_all(&source).unwrap();
        std::fs::write(
            source.join("auth.json"),
            login("2026-12-16T10:00:00Z", "start"),
        )
        .unwrap();
        let home =
            AnswerOnlyHome::prepare_in(&base.join("root"), &environment_of(&source), "m").unwrap();
        // The thread renews its copy; meanwhile the original is renewed later still.
        std::fs::write(
            home.dir().join("auth.json"),
            login("2026-12-16T11:00:00Z", "thread"),
        )
        .unwrap();
        std::fs::write(
            source.join("auth.json"),
            login("2026-12-16T12:00:00Z", "other"),
        )
        .unwrap();
        home.release();
        assert_eq!(
            std::fs::read(source.join("auth.json")).unwrap(),
            login("2026-12-16T12:00:00Z", "other"),
            "the login renewed last is the one kept"
        );
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn an_unchanged_copy_never_overwrites_a_login_renewed_elsewhere() {
        let base = scratch("unchanged");
        let source = base.join("user");
        std::fs::create_dir_all(&source).unwrap();
        std::fs::write(
            source.join("auth.json"),
            login("2026-12-16T10:00:00Z", "start"),
        )
        .unwrap();
        let home =
            AnswerOnlyHome::prepare_in(&base.join("root"), &environment_of(&source), "m").unwrap();
        std::fs::write(
            source.join("auth.json"),
            login("2026-12-16T12:00:00Z", "other"),
        )
        .unwrap();
        home.release();
        assert_eq!(
            std::fs::read(source.join("auth.json")).unwrap(),
            login("2026-12-16T12:00:00Z", "other")
        );
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn when_both_changed_the_login_renewed_last_wins_and_without_a_time_the_original_stays() {
        let base = scratch("both");
        let source = base.join("user");
        std::fs::create_dir_all(&source).unwrap();
        let environment = environment_of(&source);
        std::fs::write(
            source.join("auth.json"),
            login("2026-12-16T10:00:00Z", "start"),
        )
        .unwrap();
        let home = AnswerOnlyHome::prepare_in(&base.join("root"), &environment, "m").unwrap();
        std::fs::write(
            home.dir().join("auth.json"),
            login("2026-12-16T13:00:00Z", "thread"),
        )
        .unwrap();
        std::fs::write(
            source.join("auth.json"),
            login("2026-12-16T12:00:00Z", "other"),
        )
        .unwrap();
        home.release();
        assert_eq!(
            std::fs::read(source.join("auth.json")).unwrap(),
            login("2026-12-16T13:00:00Z", "thread"),
            "the copy was renewed last"
        );
        std::fs::write(source.join("auth.json"), b"one").unwrap();
        let home = AnswerOnlyHome::prepare_in(&base.join("root"), &environment, "m").unwrap();
        std::fs::write(home.dir().join("auth.json"), b"two").unwrap();
        std::fs::write(source.join("auth.json"), b"three").unwrap();
        home.release();
        assert_eq!(std::fs::read(source.join("auth.json")).unwrap(), b"three");
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn a_newer_login_a_crash_left_is_recovered_at_the_next_start_and_an_older_one_is_not() {
        let base = scratch("crash");
        let source = base.join("user");
        std::fs::create_dir_all(&source).unwrap();
        let root = base.join("root");
        let environment = environment_of(&source);
        std::fs::write(
            source.join("auth.json"),
            login("2026-12-16T10:00:00Z", "start"),
        )
        .unwrap();
        let home = AnswerOnlyHome::prepare_in(&root, &environment, "m").unwrap();
        std::fs::write(
            home.dir().join("auth.json"),
            login("2026-12-16T11:00:00Z", "renewed"),
        )
        .unwrap();
        // The process dies: no release runs, and nothing in this one counts the home as running.
        running().lock().unwrap().remove(home.dir());
        std::mem::forget(home);
        let next = AnswerOnlyHome::prepare_in(&root, &environment, "m").unwrap();
        assert_eq!(
            std::fs::read(source.join("auth.json")).unwrap(),
            login("2026-12-16T11:00:00Z", "renewed")
        );
        assert_eq!(
            std::fs::read(next.dir().join("auth.json")).unwrap(),
            login("2026-12-16T11:00:00Z", "renewed")
        );
        std::fs::write(
            next.dir().join("auth.json"),
            login("2026-12-16T09:00:00Z", "stale"),
        )
        .unwrap();
        running().lock().unwrap().remove(next.dir());
        std::mem::forget(next);
        let last = AnswerOnlyHome::prepare_in(&root, &environment, "m").unwrap();
        assert_eq!(
            std::fs::read(source.join("auth.json")).unwrap(),
            login("2026-12-16T11:00:00Z", "renewed"),
            "an older leftover is dropped"
        );
        drop(last);
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn an_instructions_file_a_thread_left_is_removed_at_the_next_start() {
        let base = scratch("left");
        let environment = environment_of(&base.join("none"));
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
    fn times_are_read_as_rfc_3339() {
        let at = |text: &str| nanos_of(text).unwrap();
        assert_eq!(at("1970-01-01T00:00:00Z"), 0);
        assert_eq!(at("2000-03-01T00:00:00Z"), 951_868_800 * 1_000_000_000);
        assert_eq!(at("2026-12-16T13:00:00+01:00"), at("2026-12-16T12:00:00Z"));
        assert!(at("2026-12-16T12:00:00.5Z") > at("2026-12-16T12:00:00Z"));
        assert!(at("2026-12-16T12:00:00.5Z") < at("2026-12-16T12:00:01Z"));
        assert_eq!(nanos_of("yesterday"), None);
        assert_eq!(nanos_of("2026-13-01T00:00:00Z"), None);
    }
}
