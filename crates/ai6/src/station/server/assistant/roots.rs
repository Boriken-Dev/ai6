//! A run's working roots on disk: making, finding and sweeping them.

use super::*;

/// A desk's directory of working directories, and the lock beside it that says the desk
/// still runs.
pub(super) struct Root {
    pub(super) path: PathBuf,
    pub(super) lock: PathBuf,
    _held: std::fs::File,
}

#[cfg(test)]
impl Root {
    /// Removes the directory with whatever is in it, and its lock file.
    pub(super) fn discard(self) {
        let (path, lock) = (self.path.clone(), self.lock.clone());
        drop(self);
        let _ = std::fs::remove_dir_all(path);
        let _ = std::fs::remove_file(lock);
    }
}

/// The lock file of the directory of working directories at `root`: beside it, so it is held
/// before the directory exists.
pub(super) fn root_lock(root: &Path) -> PathBuf {
    let mut name = root.file_name().unwrap_or_default().to_os_string();
    name.push(".lock");
    root.with_file_name(name)
}

/// A new empty directory under the temporary directory, named at random, readable by the
/// Station's user only and locked, for the conversations' working directories.
pub(super) fn new_root() -> Result<Root, String> {
    new_root_in(&std::env::temp_dir())
}

/// [`new_root`] in `temp`. The lock file is made and locked first and the directory after, so
/// no sweep ever finds the directory with its lock free.
pub(super) fn new_root_in(temp: &Path) -> Result<Root, String> {
    use fs2::FileExt;
    for _ in 0..16 {
        let (held, lock) = tempfile::Builder::new()
            .prefix(AREA_PREFIX)
            .suffix(".lock")
            .tempfile_in(temp)
            .and_then(|file| file.keep().map_err(|error| error.error))
            .map_err(|error| format!("assistant working directory not locked: {error}"))?;
        held.try_lock_exclusive()
            .map_err(|error| format!("assistant working directory not locked: {error}"))?;
        let name = lock
            .file_name()
            .and_then(|name| name.to_str())
            .and_then(|name| name.strip_suffix(".lock"))
            .ok_or("assistant working directory has no name")?
            .to_owned();
        let path = temp.join(name);
        #[cfg_attr(not(unix), allow(unused_mut))]
        let mut builder = std::fs::DirBuilder::new();
        #[cfg(unix)]
        std::os::unix::fs::DirBuilderExt::mode(&mut builder, 0o700);
        match builder.create(&path) {
            Ok(()) => {
                return Ok(Root {
                    path,
                    lock,
                    _held: held,
                });
            }
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {
                drop(held);
                let _ = std::fs::remove_file(&lock);
            }
            Err(error) => {
                drop(held);
                let _ = std::fs::remove_file(&lock);
                return Err(format!("assistant working directory not made: {error}"));
            }
        }
    }
    Err("assistant working directory not made: every name was taken".to_owned())
}

/// Removes what desks that are gone left in `temp`: their directories of working directories,
/// with the conversations' directories, context files (her memory, inlined) and git
/// directories in them, and their lock files. A directory whose lock another desk holds is left
/// alone, and so is one without a lock file, or a lock file without its directory, younger than
/// `stale`. Answers how many directories were removed.
pub(super) fn sweep_stale_roots(temp: &Path, stale: Duration) -> usize {
    use fs2::FileExt;
    let Ok(entries) = std::fs::read_dir(temp) else {
        return 0;
    };
    let old = |path: &Path| {
        std::fs::symlink_metadata(path)
            .and_then(|metadata| metadata.modified())
            .ok()
            .and_then(|modified| modified.elapsed().ok())
            .is_some_and(|age| age >= stale)
    };
    let mut swept = 0;
    for entry in entries.flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        let Ok(kind) = entry.file_type() else {
            continue;
        };
        if !name.starts_with(AREA_PREFIX) {
            continue;
        }
        let (root, lock) = match name.strip_suffix(".lock") {
            Some(root) if kind.is_file() => (temp.join(root), entry.path()),
            None if kind.is_dir() => (entry.path(), root_lock(&entry.path())),
            _ => continue,
        };
        let held = std::fs::OpenOptions::new().write(true).open(&lock);
        if kind.is_file() {
            // A lock left without its directory: a desk that died, or one between the two.
            if !root.exists()
                && old(&lock)
                && held.is_ok_and(|held| held.try_lock_exclusive().is_ok())
            {
                let _ = std::fs::remove_file(&lock);
            }
            continue;
        }
        let stale = match held {
            Ok(held) => held.try_lock_exclusive().is_ok().then_some(held),
            Err(_) => None,
        };
        let gone = stale.is_some() || (!lock.exists() && old(&root));
        if gone && std::fs::remove_dir_all(&root).is_ok() {
            swept += 1;
            drop(stale);
            let _ = std::fs::remove_file(&lock);
        }
    }
    swept
}

/// The file beside a conversation's directory that holds its harness's standing context:
/// outside the directory, so nothing the harness writes there reaches its system prompt.
pub(super) fn context_file(area: &Path) -> Option<PathBuf> {
    let name = area.file_name()?.to_str()?;
    Some(area.parent()?.join(format!("{name}.context.md")))
}

/// The directory beside a conversation's directory that holds its repositories' git
/// directories: outside the directory, so the harness can reach no repository's
/// configuration or hooks.
pub(super) fn repos_dir(area: &Path) -> Option<PathBuf> {
    let name = area.file_name()?.to_str()?;
    Some(area.parent()?.join(format!("{name}.git")))
}

/// The temporary directory beside a conversation's directory, which Claude Code's own temp
/// files and its sandboxed scripts' `$TMPDIR` live under (`CLAUDE_CODE_TMPDIR`, to which it
/// appends `claude-<uid>`): one per conversation, so a script never reads another
/// conversation's temp files, as it can in the per-user default shared by every conversation
/// of the Station's user. Kept short, since a long one makes Claude Code fall back to that
/// shared default for sandboxed scripts.
pub(super) fn temp_dir(area: &Path) -> Option<PathBuf> {
    let name = area.file_name()?.to_str()?;
    Some(area.parent()?.join(format!("{}.t", name.get(..12)?)))
}

/// The Claude Code configuration directory beside a conversation's directory: outside it, so a
/// sandboxed script never reaches its transcripts or any stored login, and its own, so the
/// Agent's configuration directory (a shared login, every person's transcripts) stays out and
/// each conversation keeps its own.
pub(super) fn config_dir(area: &Path) -> Option<PathBuf> {
    let name = area.file_name()?.to_str()?;
    Some(area.parent()?.join(format!("{name}.config")))
}

/// Removes a conversation's directory [`Desk::area`] made, its context file and its git
/// directories, and nothing else, each tried again for up to `retry`. The Claude Code
/// configuration directory stays when `keep_config` is set: it holds the transcript a resume
/// reads.
pub(super) fn remove_area(path: &str, retry: Duration, keep_config: bool) {
    let path = Path::new(path);
    let root = path.parent();
    let made_here = root.and_then(Path::parent) == Some(std::env::temp_dir().as_path())
        && root
            .and_then(Path::file_name)
            .and_then(|name| name.to_str())
            .is_some_and(|name| name.starts_with(AREA_PREFIX))
        && path
            .file_name()
            .and_then(|name| name.to_str())
            .is_some_and(|name| name.len() == 32 && name.bytes().all(|b| b.is_ascii_hexdigit()));
    if !made_here {
        return;
    }
    if let Some(context) = context_file(path) {
        let _ = std::fs::remove_file(context);
    }
    if let Some(repos) = repos_dir(path) {
        remove_tree(&repos, retry);
    }
    if !keep_config && let Some(config) = config_dir(path) {
        remove_tree(&config, retry);
    }
    if let Some(temp) = temp_dir(path) {
        remove_tree(&temp, retry);
    }
    remove_tree(path, retry);
}

/// Removes `path` and everything under it, trying again for up to `retry` while Windows still
/// holds it.
pub(super) fn remove_tree(path: &Path, retry: Duration) {
    // Windows refuses to remove a directory a process still has open (os error 32), which a
    // harness's processes do for a moment after they have exited, so it is tried again.
    let deadline = Instant::now() + retry;
    let mut delay = Duration::from_millis(5);
    loop {
        match std::fs::remove_dir_all(path) {
            Ok(()) => return,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return,
            Err(_) if Instant::now() < deadline => {
                std::thread::sleep(delay);
                delay = (delay * 2).min(Duration::from_millis(100));
            }
            Err(error) => {
                tracing::warn!(
                    "assistant working directory {} not removed: {error}",
                    path.display()
                );
                return;
            }
        }
    }
}

/// Whether a Mission's harness can run on this Station's own host, as the Station's OS user: it has
/// the role that takes Missions, and an Operation whose Theater is reached with local access.
pub(super) fn runs_local_missions(state: &DaemonState) -> bool {
    state.station.roles.contains(&super::super::StationRole::Execution)
        && state
            .roster
            .operations()
            .any(|operation| super::super::local_theater_of(&state.station.theaters, operation).is_some())
}

/// What a Station prints at every start when Moneypenny would run beside its local Missions: the
/// policy, layer and rule with the rule's reason, as a report under `default` and as a refusal
/// under a profile that refuses it (`attended`). `None` when she is not beside any, or the policy
/// has no rule for it.
pub(super) fn beside_missions_start_line(state: &DaemonState) -> Option<String> {
    let finding = state
        .config
        .effective_policy()
        .judge_beside_local_missions(runs_local_missions(state))?;
    Some(
        if finding.response == crate::directorates::m::policies::OnUnmet::Refuse {
            finding.refusal_line()
        } else {
            finding.line()
        },
    )
}

pub(super) fn is_shell(name: &str) -> bool {
    matches!(name, "bash" | "sh" | "dash" | "zsh" | "env")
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

    /// The fixture's Station state with `policies` (the text of its `policies` file) read from
    /// `directory`; `None` is the shipped `default`.
    fn state_under(
        fixture: &Fixture,
        policies: Option<&str>,
        directory: &std::path::Path,
    ) -> DaemonState {
        use crate::directorates::m::config::ConfigProvider as _;
        let mut state = fixture.desk.state.clone();
        if let Some(text) = policies {
            state = crate::station::server::tests::test_state(directory, "", AGENTS);
            std::fs::write(directory.join("policies.toml"), text).unwrap();
            let provider = crate::directorates::m::config::FileProvider::new(directory);
            let snapshot = provider.load("").unwrap();
            let live = crate::station::server::reload::LiveConfig::new(
                Arc::new(provider),
                "",
                snapshot,
                Arc::new(crate::directorates::m::roster::Roster::read_dir(directory).unwrap()),
                None,
            );
            state.config = Arc::new(live);
        }
        state
    }

    #[tokio::test]
    async fn every_start_prints_moneypenny_beside_local_missions_with_its_reason() {
        let fixture = fixture(true, IDLE);
        let directory = tempfile::tempdir().unwrap();
        let by_default = beside_missions_start_line(&state_under(&fixture, None, directory.path()))
            .expect("`default` reports it at start");
        assert!(
            by_default.contains("\"default\"")
                && by_default.contains("assistant.beside_local_missions")
                && by_default.contains("read her tokens"),
            "{by_default}"
        );
        let directory = tempfile::tempdir().unwrap();
        let attended = beside_missions_start_line(&state_under(
            &fixture,
            Some("use = \"attended\"\n"),
            directory.path(),
        ))
        .expect("`attended` says it refuses her at start");
        assert!(
            attended.contains("\"attended\"") && attended.contains("read her tokens"),
            "{attended}"
        );
        assert_ne!(
            by_default, attended,
            "a report and a refusal read differently"
        );
        let directory = tempfile::tempdir().unwrap();
        assert_eq!(
            beside_missions_start_line(&state_under(
                &fixture,
                Some("use = \"open\"\n"),
                directory.path()
            )),
            None
        );
    }

    /// What `check_beside_missions` answers, and what it logs, for a Station whose Missions run on
    /// its own host under `policies` (the text of its `policies` file; `None` is the shipped
    /// `default`).
    fn placed_beside_under(
        fixture: &Fixture,
        policies: Option<&str>,
    ) -> (Result<(), String>, Vec<String>) {
        let directory = tempfile::tempdir().unwrap();
        let state = state_under(fixture, policies, directory.path());
        let logs = Arc::new(std::sync::Mutex::new(Vec::<String>::new()));
        let sink = logs.clone();
        let mut desk = Desk::new(
            state,
            fixture.desk.harness.clone(),
            Arc::new(|_, _| {}),
            "https://unused.example/mcp".to_owned(),
        )
        .with_beside_missions(true);
        desk.log = Arc::new(move |line| sink.lock().unwrap().push(line.to_owned()));
        let answer = desk.check_beside_missions();
        let logged = logs.lock().unwrap().clone();
        (answer, logged)
    }

    #[tokio::test]
    async fn a_station_running_missions_on_its_own_host_reports_it_and_attended_refuses_her() {
        let fixture = fixture(true, IDLE);
        let desk = Desk::new(
            fixture.desk.state.clone(),
            fixture.desk.harness.clone(),
            Arc::new(|_, _| {}),
            "https://unused.example/mcp".to_owned(),
        );
        assert!(
            (desk.beside_missions)(),
            "by default a Station has the execution role and a local Theater"
        );
        let (answer, logged) = placed_beside_under(&fixture, None);
        assert!(answer.is_ok(), "`default` places her: {answer:?}");
        assert!(
            logged.iter().any(|line| line.contains("\"default\"")
                && line.contains("assistant.beside_local_missions")
                && line.contains("read her tokens")),
            "and reports it with the reason: {logged:?}"
        );
        let (answer, _) = placed_beside_under(&fixture, Some("use = \"attended\"\n"));
        let refused = answer.unwrap_err();
        assert!(
            refused.contains("read her tokens")
                && refused.contains("assistant.beside_local_missions")
                && refused.contains("\"attended\"")
                && refused.contains("in the install layer"),
            "{refused}"
        );
        let (answer, logged) = placed_beside_under(&fixture, Some("use = \"open\"\n"));
        assert!(answer.is_ok() && logged.is_empty(), "{answer:?} {logged:?}");

        let mut control = fixture.desk.state.clone();
        control.station = crate::station::server::StationConfig::builder()
            .roles([crate::station::server::StationRole::Control])
            .build();
        assert!(!runs_local_missions(&control), "no Mission is placed here");
    }

    #[test]
    fn a_working_directory_still_in_use_for_a_moment_is_removed_once_free() {
        let root = new_root().unwrap();
        let area = root.path.join("0123456789abcdef0123456789abcdef");
        std::fs::create_dir_all(&area).unwrap();
        #[cfg(windows)]
        let mut holder = std::process::Command::new("ping")
            .args(["-n", "2", "127.0.0.1"])
            .current_dir(&area)
            .stdout(std::process::Stdio::null())
            .spawn()
            .unwrap();
        #[cfg(unix)]
        let mut holder = std::process::Command::new("sleep")
            .arg("1")
            .current_dir(&area)
            .spawn()
            .unwrap();
        remove_area(&area.to_string_lossy(), Duration::from_secs(2), false);
        assert!(!area.exists());
        holder.wait().unwrap();
        root.discard();
    }

    /// `[assistant.desk]`'s default `unlocked_stale`.
    const STALE: Duration = Duration::from_secs(3_600);

    #[test]
    fn a_starting_desk_sweeps_what_gone_desks_left_and_nothing_a_live_one_holds() {
        use fs2::FileExt;
        let temp = tempfile::tempdir().unwrap();
        let root = |name: &str| {
            let path = temp.path().join(format!("{AREA_PREFIX}{name}"));
            let area = path.join("0123456789abcdef0123456789abcdef");
            std::fs::create_dir_all(&area).unwrap();
            std::fs::write(
                path.join("0123456789abcdef0123456789abcdef.context.md"),
                "her memory",
            )
            .unwrap();
            path
        };
        let gone = root("gone");
        std::fs::File::create(root_lock(&gone)).unwrap();
        let live = root("live");
        let held = std::fs::File::create(root_lock(&live)).unwrap();
        held.try_lock_exclusive().unwrap();
        let unlocked = root("young");
        let other = temp.path().join("someone-else");
        std::fs::create_dir_all(&other).unwrap();

        assert_eq!(sweep_stale_roots(temp.path(), STALE), 1);
        assert!(!gone.exists(), "its context file went with it");
        assert!(!root_lock(&gone).exists(), "and its lock");
        assert!(
            live.join("0123456789abcdef0123456789abcdef.context.md")
                .exists()
        );
        assert!(unlocked.exists(), "too young to judge without a lock");
        assert!(other.exists(), "not a desk's");
        drop(held);
        // A process another test forks holds a copy of the lock's descriptor until it execs,
        // so the lock can stay taken for a moment after the desk lets go.
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(60);
        while live.exists() && std::time::Instant::now() < deadline {
            if sweep_stale_roots(temp.path(), STALE) == 0 {
                std::thread::sleep(std::time::Duration::from_millis(20));
            }
        }
        assert!(!live.exists(), "once its desk lets go");
    }

    #[test]
    fn a_root_being_made_is_never_swept() {
        let temp = tempfile::tempdir().unwrap();
        // The moment between making the lock file and locking it, before any directory: no
        // sweep takes the lock file.
        let making = root_lock(&temp.path().join(format!("{AREA_PREFIX}abc")));
        std::fs::File::create(&making).unwrap();
        assert_eq!(sweep_stale_roots(temp.path(), STALE), 0);
        assert!(making.exists(), "too young, whoever holds it");
        std::fs::remove_file(&making).unwrap();

        // Desks starting while others sweep keep every directory they made.
        let stop = Arc::new(AtomicBool::new(false));
        let sweeper = {
            let stop = stop.clone();
            let temp = temp.path().to_path_buf();
            std::thread::spawn(move || {
                while !stop.load(Ordering::Acquire) {
                    sweep_stale_roots(&temp, STALE);
                }
            })
        };
        let roots: Vec<Root> = (0..50).map(|_| new_root_in(temp.path()).unwrap()).collect();
        stop.store(true, Ordering::Release);
        sweeper.join().unwrap();
        for root in &roots {
            assert!(
                root.path.is_dir() && root.lock.is_file(),
                "{}",
                root.path.display()
            );
            let name = root
                .path
                .file_name()
                .unwrap()
                .to_string_lossy()
                .into_owned();
            assert!(name.starts_with(AREA_PREFIX), "{name}");
        }
        assert_eq!(sweep_stale_roots(temp.path(), STALE), 0, "all held");
        drop(roots);
        // A process another test forks holds a copy of each lock's descriptor until it execs, so
        // some locks can stay taken for a moment after their desks let go.
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(60);
        let mut swept = sweep_stale_roots(temp.path(), STALE);
        while swept < 50 && std::time::Instant::now() < deadline {
            std::thread::sleep(std::time::Duration::from_millis(20));
            swept += sweep_stale_roots(temp.path(), STALE);
        }
        assert_eq!(swept, 50, "once their desks let go");
        assert_eq!(
            std::fs::read_dir(temp.path()).unwrap().count(),
            0,
            "locks too"
        );
    }

    #[tokio::test]
    async fn a_turn_commits_her_work_to_main() {
        let people = tempfile::tempdir().unwrap();
        let fixture = git_fixture(people.path(), Script::Writes);
        let bare = people.path().join("eve.git");
        fixture
            .desk
            .handle(working("c-w", "Note this.", workspace(&bare)))
            .await;
        until(|| kinds(&fixture, "c-w").contains(&AssistantEventKind::Completed)).await;
        let shown = kinds(&fixture, "c-w");
        assert_eq!(
            shown,
            [
                AssistantEventKind::Accepted,
                AssistantEventKind::Text,
                AssistantEventKind::Completed
            ],
            "the work is saved before the turn is reported over"
        );

        let start = fixture.asked.lock().unwrap().starts[0].clone();
        let mode = start.assistant.clone().unwrap();
        assert_eq!(mode.files, ["personal", "scratch"]);
        let area = PathBuf::from(&start.working_directory);
        let context = PathBuf::from(mode.context_file.unwrap());
        assert_eq!(
            context.parent(),
            area.parent(),
            "beside, not inside, the directory"
        );
        assert!(area.join("scratch").is_dir());
        let claude = std::fs::read_to_string(area.join("CLAUDE.md")).unwrap();
        assert!(
            claude.contains("is the person's personal repository"),
            "{claude}"
        );
        assert!(
            !claude.contains("memory/"),
            "her memory is not in a file: {claude}"
        );
        assert!(
            !area.join("personal").join(".git").exists(),
            "her repository's git directory is outside her workspace"
        );
        let repos = repos_dir(&area).unwrap();
        assert!(repos.join("personal").join("HEAD").exists());

        // Her note is on main, as the person, with the trailer, and nothing else is.
        assert!(
            bare.join("HEAD").exists(),
            "the repository was made on first use"
        );
        let files = git(&bare, &["ls-tree", "-r", "--name-only", "main"]);
        assert_eq!(files.trim(), "notes/a.md", "{files}");
        let head = git(&bare, &["log", "-1", "--format=%an <%ae>%n%B", "main"]);
        assert!(
            head.starts_with("Eve Moneypenny <eve@example.invalid>\nmoneypenny: update notes/a.md"),
            "{head}"
        );
        assert!(
            head.contains("Via: Moneypenny (conversation c-w)"),
            "{head}"
        );

        // Closed, its directory and context file go.
        fixture.desk.close_all();
        until(|| kinds(&fixture, "c-w").contains(&AssistantEventKind::Closed)).await;
        until(|| !area.exists() && !context.exists() && !repos.exists()).await;
    }

    /// Writes an executable hook script that records it ran in `marker`.
    fn hook(path: &Path, marker: &Path) {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(
            path,
            format!(
                "#!/bin/sh\necho ran > '{}'\nexit 0\n",
                marker.to_string_lossy().replace('\\', "/")
            ),
        )
        .unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755)).unwrap();
        }
    }

    #[tokio::test]
    async fn hooks_and_a_monitor_in_her_repository_never_run_when_the_station_commits() {
        let people = tempfile::tempdir().unwrap();
        let fixture = git_fixture(people.path(), Script::Works);
        let bare = people.path().join("eve.git");
        fixture
            .desk
            .handle(working("c-h", "Take notes.", workspace(&bare)))
            .await;
        until(|| kinds(&fixture, "c-h").contains(&AssistantEventKind::Text)).await;
        let start = fixture.asked.lock().unwrap().starts[0].clone();
        let area = PathBuf::from(&start.working_directory);
        let git_dir = repos_dir(&area).unwrap().join("personal");
        let marker = people.path().join("hook-ran");
        let hooks = people.path().join("planted");
        hook(&hooks.join("pre-commit"), &marker);
        hook(&hooks.join("post-commit"), &marker);
        hook(&hooks.join("monitor"), &marker);
        let set = |key: &str, value: &Path| {
            git(
                people.path(),
                &[
                    &format!("--git-dir={}", git_dir.to_string_lossy()),
                    "config",
                    key,
                    &value.to_string_lossy().replace('\\', "/"),
                ],
            );
        };
        set("core.hooksPath", &hooks);
        set("core.fsmonitor", &hooks.join("monitor"));
        std::fs::write(area.join("personal").join("notes.md"), "notes\n").unwrap();
        fixture.desk.handle(interruption("c-h", "done")).await;
        until(|| kinds(&fixture, "c-h").contains(&AssistantEventKind::Interrupted)).await;
        assert_eq!(git(&bare, &["show", "main:notes.md"]), "notes\n");
        assert!(!marker.exists(), "nothing the repository names ran");
        fixture.desk.close_all();
    }
}
