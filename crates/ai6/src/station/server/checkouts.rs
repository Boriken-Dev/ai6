//! Cloning missing Operation checkouts in the background on this Station's own host.
//!
//! When an Operation this Station's own host runs has a repository address and a `path` that does
//! not exist yet, the Station clones it into a sibling staging folder and renames it into place
//! once whole. The address is a server's, or `station:ID`, another Station's own checkout, which Git
//! reaches through a pipe made for the clone ([`crate::station::share`]). At most one clone runs at
//! a time per Station; failures retry with doubling backoff
//! and appear as `checkout-clone` degradations with credentials masked.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::io::{self, Read};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, MutexGuard, OnceLock};
use std::time::{Duration, Instant};

use super::{DaemonState, StationRole, local_theater_of, publish_station_check_in, unix_now};
use crate::backoff::Backoff;
use crate::bounds::{Limit, one_line_cut};
use crate::directorates::m::placement::{Degradation, unmet_labels};
use crate::directorates::m::repository::{Address, said_of};
use crate::directorates::m::roster::Operation;
use crate::station::made_address::station_named;
use crate::station::source_reads::operation_address;
use crate::station::sources::build_source;

/// Maximum bytes read from `git clone`'s standard output or error pipes.
const MAX_CAPTURE_BYTES: usize = 64 * 1024;

/// Longest health-event reason kept from a failed `git clone`.
const MAX_REASON_BYTES: u64 = 512;

/// Tracks the in-flight clone (at most one per Station) and recent failures.
#[derive(Default)]
pub(super) struct CheckoutDesk {
    running: AtomicBool,
    state: Mutex<DeskState>,
    worker: Mutex<Option<tokio::task::JoinHandle<()>>>,
}

#[derive(Default)]
struct DeskState {
    fetching: Option<String>,
    failures: BTreeMap<String, CloneFailure>,
}

#[derive(Debug, Clone)]
struct CloneFailure {
    failures: u32,
    retry_at: f64,
    reason: String,
    path: PathBuf,
    address: String,
}

struct CloneJob {
    operation: String,
    path: PathBuf,
    source: Source,
}

/// Where a checkout is cloned from.
enum Source {
    /// A server's address, from the Operation's record.
    Address(Address),
    /// Another Station's own checkout of the Operation, reached over the link to its node.
    Station(String),
}

impl Source {
    /// What the record says and the health event shows: the address, or `station:ID`.
    fn word(&self) -> String {
        match self {
            Self::Address(address) => address.as_str().to_owned(),
            Self::Station(id) => format!("{}{id}", crate::station::made_address::WORD),
        }
    }
}

/// The address a `git clone` is given and what it may speak.
struct CloneFrom<'a> {
    text: &'a str,
    protocols: &'a str,
    no_local: bool,
}

impl<'a> CloneFrom<'a> {
    fn of(address: &'a Address) -> Self {
        Self {
            text: address.as_str(),
            protocols: if address.is_local() {
                "file:https:ssh"
            } else {
                "https:ssh"
            },
            no_local: address.is_local(),
        }
    }
}

fn lock<T>(held: &Mutex<T>) -> MutexGuard<'_, T> {
    held.lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// Operations whose missing checkout this Station is cloning right now.
pub(super) fn fetching(state: &DaemonState) -> Vec<String> {
    lock(&state.checkouts.state)
        .fetching
        .iter()
        .cloned()
        .collect()
}

/// Health events for missing checkouts whose last clone failed, pruning any Operation that is no
/// longer eligible (path appeared, setting switched off, or config changed).
pub(super) fn degradations(state: &DaemonState) -> Vec<Degradation> {
    let mut desk = lock(&state.checkouts.state);
    prune_failures(state, &mut desk.failures);
    desk.failures
        .iter()
        .map(|(operation, failure)| {
            Degradation::new(
                "checkout-clone",
                operation.clone(),
                failure.reason.clone(),
                vec![format!(
                    "Missions of Operation {operation} running on this Station"
                )],
            )
        })
        .collect()
}

/// Starts at most one background clone for an eligible Operation with a missing checkout.
pub(super) fn tend(state: &DaemonState) {
    if state.stopping.load(Ordering::Acquire) {
        return;
    }
    if state
        .checkouts
        .running
        .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
        .is_err()
    {
        return;
    }
    let Some(job) = next_candidate(state) else {
        state.checkouts.running.store(false, Ordering::Release);
        return;
    };
    lock(&state.checkouts.state).fetching = Some(job.operation.clone());
    let worker_state = state.clone();
    let handle = tokio::task::spawn_blocking(move || {
        run_job(&worker_state, job);
    });
    *lock(&state.checkouts.worker) = Some(handle);
}

/// Waits for an active background clone to stop and remove its unfinished folder during shutdown.
pub(super) async fn stop_and_wait(state: &DaemonState, wait: Duration) {
    let handle = lock(&state.checkouts.worker).take();
    if let Some(handle) = handle {
        let _ = tokio::time::timeout(wait, handle).await;
    }
}

/// Keeps `running` and `fetching` clean even if the worker exits early or panics.
struct RunningGuard<'a> {
    state: &'a DaemonState,
    operation: String,
}

impl Drop for RunningGuard<'_> {
    fn drop(&mut self) {
        let mut desk = lock(&self.state.checkouts.state);
        if desk.fetching.as_deref() == Some(self.operation.as_str()) {
            desk.fetching = None;
        }
        drop(desk);
        self.state.checkouts.running.store(false, Ordering::Release);
    }
}

fn run_job(state: &DaemonState, job: CloneJob) {
    let _guard = RunningGuard {
        state,
        operation: job.operation.clone(),
    };
    if !state.stopping.load(Ordering::Acquire) {
        publish_station_check_in(&state.current());
    }
    let timeout = state.station.checkout_clone_timeout;
    let result = match &job.source {
        Source::Address(address) => {
            clone_into_place(&CloneFrom::of(address), &job.path, &state.stopping, timeout)
        }
        Source::Station(id) => {
            let asked = super::sharing::checkout_of(state, id, &job.operation);
            let lend = asked.and_then(|asked| super::sharing::lend(state, id, &asked));
            lend.and_then(|lend| {
                let from = CloneFrom {
                    text: lend.address(),
                    protocols: lend.protocols(),
                    no_local: false,
                };
                clone_into_place(&from, &job.path, &state.stopping, timeout)
                    .map_err(|why| lend.said(&why))
            })
        }
    };
    match result {
        Ok(CloneOutcome::Cloned) => {
            tracing::info!(
                operation = %job.operation,
                path = %job.path.display(),
                "cloned missing checkout for Operation"
            );
            let mut desk = lock(&state.checkouts.state);
            desk.fetching = None;
            desk.failures.remove(&job.operation);
        }
        Ok(CloneOutcome::AlreadyExists) => {
            tracing::info!(
                operation = %job.operation,
                path = %job.path.display(),
                "checkout already exists at target; dropped staged clone"
            );
            let mut desk = lock(&state.checkouts.state);
            desk.fetching = None;
            desk.failures.remove(&job.operation);
        }
        Ok(CloneOutcome::Stopped) => {
            let mut desk = lock(&state.checkouts.state);
            desk.fetching = None;
            return;
        }
        Err(reason) => {
            let masked = said_of(&job.source.word(), &reason);
            let current = state.current();
            let scheduler = &current.station.limits().scheduler;
            let mut desk = lock(&state.checkouts.state);
            desk.fetching = None;
            let failures = desk
                .failures
                .get(&job.operation)
                .map_or(0, |previous| previous.failures)
                .saturating_add(1);
            let wait = Backoff::doubling(
                scheduler.retry_backoff.0,
                scheduler.retry_backoff_max.0.max(scheduler.retry_backoff.0),
            )
            .wait_after(failures);
            tracing::warn!(
                operation = %job.operation,
                failures,
                retry_secs = wait.as_secs_f64(),
                "cloning checkout failed: {masked}"
            );
            desk.failures.insert(
                job.operation.clone(),
                CloneFailure {
                    failures,
                    retry_at: unix_now() + wait.as_secs_f64(),
                    reason: masked,
                    path: job.path.clone(),
                    address: job.source.word(),
                },
            );
        }
    }
    if !state.stopping.load(Ordering::Acquire) {
        publish_station_check_in(&state.current());
    }
}

/// Whether this Station's own host runs `operation` (execution role, allowed by `stations`,
/// bound to a local Theater, and satisfying `station_labels`).
fn runs_locally(state: &DaemonState, operation: &Operation) -> bool {
    if !state.station.roles.contains(&StationRole::Execution) {
        return false;
    }
    if !operation.stations.is_empty() && !operation.stations.contains(&state.station_id) {
        return false;
    }
    let Some(theater_id) = local_theater_of(&state.station.theaters, operation) else {
        return false;
    };
    let host = std::env::var("HOSTNAME")
        .or_else(|_| std::env::var("COMPUTERNAME"))
        .unwrap_or_else(|_| "localhost".to_owned());
    let mut labels = BTreeMap::from([
        ("station".to_owned(), state.station_id.clone()),
        ("host".to_owned(), host),
        ("os".to_owned(), std::env::consts::OS.to_owned()),
    ]);
    labels.extend(state.station.labels.clone());
    if let Some(theater) = state.station.theaters.find(&theater_id) {
        labels.extend(theater.labels.clone());
    }
    unmet_labels(&operation.station_labels, &labels).is_empty()
}

/// Whether `path` does not exist on disk (neither file, directory, nor dangling symlink).
fn is_missing(path: &Path) -> bool {
    matches!(fs::symlink_metadata(path), Err(err) if err.kind() == io::ErrorKind::NotFound)
}

fn eligible_job(state: &DaemonState, operation: &Operation) -> Option<CloneJob> {
    if !state.station.clone_missing_checkouts || !operation.clone_missing {
        return None;
    }
    if !runs_locally(state, operation) {
        return None;
    }
    let path = operation.path.as_deref()?;
    if !is_missing(path) {
        return None;
    }
    let build = |provider: &str, settings: &crate::station::sources::SourceSettings| {
        build_source(&state.plugins, provider, settings)
    };
    let source = match operation.repository.as_deref().and_then(station_named) {
        // Its own checkout is where its path is: there is nothing to clone from.
        Some(id) if id == state.station_id => return None,
        Some(id) => Source::Station(id.to_owned()),
        None => Source::Address(operation_address(operation, &build).ok()?),
    };
    Some(CloneJob {
        operation: operation.id.clone(),
        path: path.to_owned(),
        source,
    })
}

fn prune_failures(state: &DaemonState, failures: &mut BTreeMap<String, CloneFailure>) {
    failures.retain(|operation_id, failure| {
        let Ok(operation) = state.roster.operation(operation_id) else {
            return false;
        };
        let Some(job) = eligible_job(state, operation) else {
            return false;
        };
        job.path == failure.path && job.source.word() == failure.address
    });
}

fn next_candidate(state: &DaemonState) -> Option<CloneJob> {
    let now = unix_now();
    let mut desk = lock(&state.checkouts.state);
    prune_failures(state, &mut desk.failures);
    if !state.station.clone_missing_checkouts
        || !state.station.roles.contains(&StationRole::Execution)
    {
        return None;
    }
    let mut ready: Vec<(u32, CloneJob)> = Vec::new();
    for operation in state.roster.operations() {
        let Some(job) = eligible_job(state, operation) else {
            continue;
        };
        let attempts = match desk.failures.get(&operation.id) {
            Some(failure) if failure.retry_at > now => continue,
            Some(failure) => failure.failures,
            None => 0,
        };
        ready.push((attempts, job));
    }
    ready.sort_by(|a, b| {
        a.0.cmp(&b.0)
            .then_with(|| a.1.operation.cmp(&b.1.operation))
    });
    ready.into_iter().next().map(|(_, job)| job)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum CloneOutcome {
    Cloned,
    AlreadyExists,
    Stopped,
}

/// Removes the staging directory on drop, clearing read-only Git object attributes on Windows.
struct StagingDir(PathBuf);

impl StagingDir {
    fn create_in(parent: &Path) -> Result<Self, String> {
        let temp = tempfile::Builder::new()
            .prefix(".ai6-clone-")
            .tempdir_in(parent)
            .map_err(|error| {
                format!(
                    "could not create staging folder in {}: {error}",
                    parent.display()
                )
            })?;
        Ok(Self(temp.keep()))
    }

    fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for StagingDir {
    fn drop(&mut self) {
        let _ = remove_tree(&self.0);
    }
}

/// Clones `address` into a sibling staging folder beside `target` and renames it into place when
/// whole, leaving any existing `target` untouched.
fn clone_into_place(
    from: &CloneFrom<'_>,
    target: &Path,
    stopping: &AtomicBool,
    timeout: Duration,
) -> Result<CloneOutcome, String> {
    if stopping.load(Ordering::Acquire) {
        return Ok(CloneOutcome::Stopped);
    }
    match fs::symlink_metadata(target) {
        Ok(_) => return Ok(CloneOutcome::AlreadyExists),
        Err(err) if err.kind() == io::ErrorKind::NotFound => {}
        Err(err) => {
            return Err(format!(
                "could not inspect target {}: {err}",
                target.display()
            ));
        }
    }
    let parent = target
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    fs::create_dir_all(parent).map_err(|error| {
        format!(
            "could not create parent folder {}: {error}",
            parent.display()
        )
    })?;
    let staging = StagingDir::create_in(parent)?;
    // Point core.hooksPath at a regular file so no repository hook can execute during clone.
    let no_hooks = staging.path().join("no-hooks");
    fs::write(&no_hooks, b"")
        .map_err(|error| format!("could not prepare staging folder: {error}"))?;
    let checkout = staging.path().join("checkout");

    let mut command = Command::new("git");
    command
        .current_dir(staging.path())
        .arg("-c")
        .arg(format!("core.hooksPath={}", no_hooks.to_string_lossy()))
        .arg("-c")
        .arg("core.fsmonitor=false")
        .arg("-c")
        .arg("submodule.recurse=false");
    for driver in filter_drivers() {
        for key in ["clean", "smudge", "process"] {
            command.arg("-c").arg(format!("filter.{driver}.{key}="));
        }
        command
            .arg("-c")
            .arg(format!("filter.{driver}.required=false"));
    }
    command.args(["clone", "--quiet", "--no-recurse-submodules"]);
    if from.no_local {
        command.arg("--no-local");
    }
    command
        .arg("--")
        .arg(from.text)
        .arg(&checkout)
        .env(
            "GIT_CEILING_DIRECTORIES",
            staging.path().parent().unwrap_or(staging.path()),
        )
        .env("GIT_ALLOW_PROTOCOL", from.protocols)
        .env("GIT_TERMINAL_PROMPT", "0")
        .env("GIT_LFS_SKIP_SMUDGE", "1")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    for variable in [
        "GIT_DIR",
        "GIT_WORK_TREE",
        "GIT_COMMON_DIR",
        "GIT_INDEX_FILE",
        "GIT_OBJECT_DIRECTORY",
        "GIT_NAMESPACE",
        "GIT_CONFIG_PARAMETERS",
        "GIT_CONFIG_COUNT",
    ] {
        command.env_remove(variable);
    }

    let mut child = command
        .spawn()
        .map_err(|error| format!("git clone could not start: {error}"))?;
    let out = drain_bounded(child.stdout.take(), MAX_CAPTURE_BYTES);
    let err = drain_bounded(child.stderr.take(), MAX_CAPTURE_BYTES);
    let deadline = Instant::now() + timeout;
    let status = loop {
        if stopping.load(Ordering::Acquire) {
            let _ = child.kill();
            let _ = child.wait();
            let _ = out.join();
            let _ = err.join();
            return Ok(CloneOutcome::Stopped);
        }
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) if Instant::now() >= deadline => {
                let _ = child.kill();
                let _ = child.wait();
                let _ = out.join();
                let _ = err.join();
                return Err(format!("git clone took longer than {}s", timeout.as_secs()));
            }
            Ok(None) => std::thread::sleep(Duration::from_millis(20)),
            Err(error) => {
                let _ = child.kill();
                let _ = child.wait();
                let _ = out.join();
                let _ = err.join();
                return Err(format!("git clone could not be waited for: {error}"));
            }
        }
    };
    let _ = out.join();
    let stderr = err.join().unwrap_or_default();
    if stopping.load(Ordering::Acquire) {
        return Ok(CloneOutcome::Stopped);
    }
    if !status.success() {
        return Err(git_failure_reason(status.code(), &stderr));
    }
    rename_into_place(&checkout, target)
}

/// Renames `staged` to `target` without ever overwriting an existing entry; if `target` already
/// exists (e.g. another Station on a shared mount finished first), removes `staged` and returns
/// [`CloneOutcome::AlreadyExists`].
fn rename_into_place(staged: &Path, target: &Path) -> Result<CloneOutcome, String> {
    if fs::symlink_metadata(target).is_ok() {
        let _ = remove_tree(staged);
        return Ok(CloneOutcome::AlreadyExists);
    }
    #[cfg(target_os = "linux")]
    {
        if let Some(outcome) = rename_noreplace_linux(staged, target)? {
            if outcome == CloneOutcome::AlreadyExists {
                let _ = remove_tree(staged);
            }
            return Ok(outcome);
        }
    }
    match fs::rename(staged, target) {
        Ok(()) => Ok(CloneOutcome::Cloned),
        Err(_) if fs::symlink_metadata(target).is_ok() => {
            let _ = remove_tree(staged);
            Ok(CloneOutcome::AlreadyExists)
        }
        Err(error) => Err(format!(
            "could not move cloned checkout to {}: {error}",
            target.display()
        )),
    }
}

/// Renames with `RENAME_NOREPLACE` so an empty directory at `target` cannot be replaced; returns
/// `Ok(None)` when the filesystem does not support it (e.g. older NFS).
#[cfg(target_os = "linux")]
fn rename_noreplace_linux(staged: &Path, target: &Path) -> Result<Option<CloneOutcome>, String> {
    use rustix::fs::{CWD, RenameFlags, renameat_with};
    use rustix::io::Errno;

    match renameat_with(CWD, staged, CWD, target, RenameFlags::NOREPLACE) {
        Ok(()) => Ok(Some(CloneOutcome::Cloned)),
        Err(Errno::EXIST | Errno::NOTEMPTY) => Ok(Some(CloneOutcome::AlreadyExists)),
        Err(Errno::NOSYS | Errno::INVAL | Errno::OPNOTSUPP) => Ok(None),
        Err(_) if fs::symlink_metadata(target).is_ok() => Ok(Some(CloneOutcome::AlreadyExists)),
        Err(error) => Err(format!(
            "could not move cloned checkout to {}: {error}",
            target.display()
        )),
    }
}

/// `lfs` and any filter drivers defined in the Station user's global or system Git config.
fn filter_drivers() -> &'static [String] {
    static DRIVERS: OnceLock<Vec<String>> = OnceLock::new();
    DRIVERS.get_or_init(|| {
        let mut drivers = BTreeSet::from(["lfs".to_owned()]);
        for scope in ["--global", "--system"] {
            let output = Command::new("git")
                .current_dir(std::env::temp_dir())
                .args([
                    "config",
                    scope,
                    "--includes",
                    "--name-only",
                    "--get-regexp",
                    r"^filter\.",
                ])
                .env("GIT_TERMINAL_PROMPT", "0")
                .stdin(Stdio::null())
                .output();
            let Ok(output) = output else { continue };
            if !output.status.success() {
                continue;
            }
            for key in String::from_utf8_lossy(&output.stdout).lines() {
                if let Some(driver) = key
                    .strip_prefix("filter.")
                    .and_then(|rest| rest.rsplit_once('.'))
                    .map(|(driver, _)| driver)
                    .filter(|driver| !driver.is_empty() && !driver.contains(['=', '\n']))
                {
                    drivers.insert(driver.to_owned());
                }
            }
        }
        drivers.into_iter().collect()
    })
}

fn drain_bounded<R: Read + Send + 'static>(
    stream: Option<R>,
    max_bytes: usize,
) -> std::thread::JoinHandle<String> {
    std::thread::spawn(move || {
        let Some(mut stream) = stream else {
            return String::new();
        };
        let mut kept = Vec::new();
        let mut buf = [0u8; 4096];
        loop {
            match stream.read(&mut buf) {
                Ok(0) | Err(_) => break,
                Ok(n) => {
                    if kept.len() < max_bytes {
                        let take = n.min(max_bytes - kept.len());
                        kept.extend_from_slice(&buf[..take]);
                    }
                }
            }
        }
        String::from_utf8_lossy(&kept).into_owned()
    })
}

fn git_failure_reason(code: Option<i32>, stderr: &str) -> String {
    let lines: Vec<&str> = stderr
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .collect();
    let salient: Vec<&str> = lines
        .iter()
        .copied()
        .filter(|line| line.starts_with("fatal:") || line.starts_with("error:"))
        .collect();
    let chosen = if salient.is_empty() { lines } else { salient };
    let message = if chosen.is_empty() {
        match code {
            Some(code) => format!("git clone exited with status {code}"),
            None => "git clone terminated unexpectedly".to_owned(),
        }
    } else {
        format!("git clone: {}", chosen.join("; "))
    };
    one_line_cut(&message, Limit::at(MAX_REASON_BYTES))
}

fn remove_tree(path: &Path) -> io::Result<()> {
    if fs::symlink_metadata(path).is_err() {
        return Ok(());
    }
    if fs::remove_dir_all(path).is_ok() {
        return Ok(());
    }
    make_writable(path);
    fs::remove_dir_all(path)
}

#[cfg(unix)]
fn make_writable(path: &Path) {
    use std::os::unix::fs::PermissionsExt;
    let Ok(meta) = fs::symlink_metadata(path) else {
        return;
    };
    if meta.file_type().is_symlink() {
        return;
    }
    if meta.is_dir() {
        let mode = meta.permissions().mode();
        let _ = fs::set_permissions(path, fs::Permissions::from_mode(mode | 0o700));
        for entry in fs::read_dir(path).into_iter().flatten().flatten() {
            make_writable(&entry.path());
        }
    }
}

/// Clears Git's read-only object file attributes on Windows before deletion.
#[cfg(not(unix))]
fn make_writable(path: &Path) {
    let Ok(meta) = fs::symlink_metadata(path) else {
        return;
    };
    if meta.is_dir() {
        for entry in fs::read_dir(path).into_iter().flatten().flatten() {
            make_writable(&entry.path());
        }
    }
    let mut permissions = meta.permissions();
    if permissions.readonly() && !meta.file_type().is_symlink() {
        #[allow(clippy::permissions_set_readonly_false)]
        permissions.set_readonly(false);
        let _ = fs::set_permissions(path, permissions);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::directorates::m::config::{ConfigProvider, FileProvider};
    use crate::directorates::m::roster::Roster;
    use crate::directorates::registry::store::Brief;
    use crate::station::server::test_support::test_state;
    use crate::station::server::{
        health, placement_of, publish_station_check_in, reload, schedule_intake_once,
    };
    use crate::station::share::harness::{Fleet, Host, program, repository};
    use crate::station::share::{Share, Shares, repository_of};
    use std::sync::Arc;

    fn run_git(dir: &Path, args: &[&str]) {
        let output = Command::new("git")
            .arg("-C")
            .arg(dir)
            .args(args)
            .env("GIT_AUTHOR_NAME", "t")
            .env("GIT_AUTHOR_EMAIL", "t@example.invalid")
            .env("GIT_COMMITTER_NAME", "t")
            .env("GIT_COMMITTER_EMAIL", "t@example.invalid")
            .output()
            .unwrap();
        assert!(output.status.success(), "{args:?}: {output:?}");
    }

    /// Creates a bare git repository with one commit on `main` holding `README.md`.
    fn bare_repo(root: &Path, name: &str) -> PathBuf {
        let bare = root.join(format!("{name}.git"));
        let seed = root.join(format!("{name}-seed"));
        fs::create_dir_all(&bare).unwrap();
        fs::create_dir_all(&seed).unwrap();
        run_git(&bare, &["init", "--bare", "--initial-branch=main"]);
        run_git(&seed, &["init", "--initial-branch=main"]);
        run_git(&seed, &["remote", "add", "origin", bare.to_str().unwrap()]);
        fs::write(seed.join("README.md"), "hello from bare\n").unwrap();
        run_git(&seed, &["add", "."]);
        run_git(&seed, &["commit", "-m", "initial"]);
        run_git(&seed, &["push", "origin", "main"]);
        bare
    }

    fn station_for(root: &Path, op_toml: &str, station_toml: Option<&str>) -> DaemonState {
        let mut state = test_state(root, "", "[agent.007]\nhandler = \"mock-agent\"\n");
        fs::write(root.join("operations.toml"), op_toml).unwrap();
        if let Some(station_toml) = station_toml {
            let station_dir = root.join("stations").join(&state.station_id);
            fs::create_dir_all(&station_dir).unwrap();
            fs::write(station_dir.join("station.toml"), station_toml).unwrap();
        }
        let provider = Arc::new(FileProvider::new(root));
        let snapshot = provider.load_degraded(&state.station_id).unwrap();
        let runtime_base = crate::station::server::reload::RuntimeParts {
            station: state.station.clone(),
            watchdog: state.watchdog.clone(),
            capacity: state.max_concurrent_missions,
        };
        let mut applied = runtime_base.clone();
        crate::station::server::apply_runtime_parts(&mut applied, &snapshot.settings.station)
            .unwrap();
        state.station = applied.station;
        state.roster = Arc::new(snapshot.roster.clone());
        state.config = Arc::new(
            reload::LiveConfig::builder(
                provider,
                &state.station_id,
                snapshot,
                state.roster.clone(),
                None,
            )
            .runtime_base(runtime_base)
            .build(),
        );
        state
    }

    fn brief_for(op: &str, id: &str) -> Brief {
        serde_json::from_value(serde_json::json!({
            "title": format!("Work {id}"),
            "id": id,
            "source": "manual",
            "operation": op,
            "agent": null,
            "role": null,
            "url": null,
        }))
        .unwrap()
    }

    async fn wait_until_idle(state: &DaemonState) {
        tokio::time::timeout(Duration::from_secs(30), async {
            loop {
                let handle = lock(&state.checkouts.worker).take();
                if let Some(handle) = handle {
                    let _ = handle.await;
                    break;
                }
                if !state.checkouts.running.load(Ordering::Acquire) {
                    break;
                }
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        })
        .await
        .expect("checkout worker did not finish in time");
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn checkout_is_cloned_from_bare_repository_and_mission_is_placed() {
        let root = tempfile::tempdir().unwrap();
        let bare = bare_repo(root.path(), "origin");
        let empty_home = root.path().join("empty-home");
        let checkout = empty_home.join("projects").join("g");
        assert!(!empty_home.exists());

        let state = station_for(
            root.path(),
            &format!("[operation.G]\npath = {:?}\n", checkout.to_string_lossy()),
            None,
        );
        crate::station::source_reads::on_disk::stands_at(&checkout, &bare);
        publish_station_check_in(&state);

        let brief = brief_for("G", "clone-place");
        state.intake.submit_brief(&brief).unwrap();
        schedule_intake_once(&state);
        assert_eq!(
            state.intake.list_new().unwrap().len(),
            1,
            "brief waits before the checkout exists"
        );

        tend(&state);
        wait_until_idle(&state).await;

        assert!(checkout.join(".git").is_dir(), "checkout cloned with .git");
        assert_eq!(
            fs::read_to_string(checkout.join("README.md")).unwrap(),
            "hello from bare\n"
        );
        let parent = checkout.parent().unwrap();
        let leftovers: Vec<_> = fs::read_dir(parent)
            .unwrap()
            .filter_map(Result::ok)
            .map(|entry| entry.file_name().to_string_lossy().into_owned())
            .filter(|name| name.starts_with(".ai6-clone-"))
            .collect();
        assert!(leftovers.is_empty(), "leftovers: {leftovers:?}");

        schedule_intake_once(&state);
        assert!(
            state.intake.list_new().unwrap().is_empty(),
            "brief was placed once checkout appeared"
        );
        let leases = state.intake.leases().unwrap();
        assert_eq!(leases.len(), 1);
        assert_eq!(leases[0].station(), state.station_id);
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn checkout_wrong_address_records_health_event_leaves_no_folder_and_retries_with_growing_wait()
     {
        let root = tempfile::tempdir().unwrap();
        let checkout = root.path().join("missing").join("g");
        let missing_remote = root.path().join("no-such-repo.git");

        let state = station_for(
            root.path(),
            &format!("[operation.G]\npath = {:?}\n", checkout.to_string_lossy()),
            Some("[scheduler]\nretry_backoff = 0.08\nretry_backoff_max = 5\n"),
        );
        crate::station::source_reads::on_disk::stands_at(&checkout, &missing_remote);

        tend(&state);
        wait_until_idle(&state).await;

        assert!(!checkout.exists(), "failed clone leaves no target folder");
        if let Some(parent) = checkout.parent().filter(|parent| parent.exists()) {
            let leftovers: Vec<_> = fs::read_dir(parent)
                .unwrap()
                .filter_map(Result::ok)
                .filter(|entry| {
                    entry
                        .file_name()
                        .to_string_lossy()
                        .starts_with(".ai6-clone-")
                })
                .collect();
            assert!(leftovers.is_empty(), "no staging folder left after failure");
        }

        let degraded = health::degradations(&state);
        let event = degraded
            .iter()
            .find(|item| item.kind == "checkout-clone" && item.subject == "G")
            .unwrap_or_else(|| panic!("expected checkout-clone health event: {degraded:?}"));
        assert!(!event.reason.is_empty(), "reason carries git's own error");

        let first_wait = {
            let desk = lock(&state.checkouts.state);
            let failure = desk.failures.get("G").expect("failure recorded");
            assert_eq!(failure.failures, 1);
            failure.retry_at - unix_now()
        };

        // Calling tend immediately during backoff does not start another attempt.
        tend(&state);
        assert!(
            !state.checkouts.running.load(Ordering::Acquire),
            "still waiting out backoff"
        );

        // Wait for backoff to elapse and fail a second time: wait grows.
        tokio::time::sleep(Duration::from_millis(120)).await;
        tend(&state);
        wait_until_idle(&state).await;

        let second_wait = {
            let desk = lock(&state.checkouts.state);
            let failure = desk.failures.get("G").expect("second failure recorded");
            assert_eq!(failure.failures, 2);
            failure.retry_at - unix_now()
        };
        assert!(
            second_wait > first_wait,
            "wait must grow: first={first_wait:.3}s second={second_wait:.3}s"
        );

        // Once the remote exists and backoff expires, retry succeeds and clears the health event.
        let bare = bare_repo(root.path(), "fixed");
        crate::station::source_reads::on_disk::stands_at(&checkout, &bare);
        tokio::time::sleep(Duration::from_millis(220)).await;
        tend(&state);
        wait_until_idle(&state).await;
        assert!(checkout.join(".git").is_dir());
        assert!(
            health::degradations(&state)
                .iter()
                .all(|item| item.kind != "checkout-clone"),
            "health event clears once cloned"
        );

        // Password in git error text is masked.
        let masked = said_of(
            "https://user:s3cret@git.example.invalid/team/g.git",
            "fatal: unable to access 'https://user:s3cret@git.example.invalid/team/g.git/': 403",
        );
        assert!(!masked.contains("s3cret"), "{masked}");
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn checkout_existing_path_is_never_touched() {
        let root = tempfile::tempdir().unwrap();
        let bare = bare_repo(root.path(), "origin");

        let empty_dir = root.path().join("existing-empty");
        fs::create_dir_all(&empty_dir).unwrap();
        let non_repo = root.path().join("existing-files");
        fs::create_dir_all(&non_repo).unwrap();
        fs::write(non_repo.join("keep.txt"), "do not touch").unwrap();
        let plain_file = root.path().join("existing-file");
        fs::write(&plain_file, "plain").unwrap();

        let state = station_for(
            root.path(),
            &format!(
                "[operation.E]\npath = {:?}\n[operation.F]\npath = {:?}\n[operation.P]\npath = {:?}\n",
                empty_dir.to_string_lossy(),
                non_repo.to_string_lossy(),
                plain_file.to_string_lossy(),
            ),
            None,
        );
        for existing in [&empty_dir, &non_repo, &plain_file] {
            crate::station::source_reads::on_disk::stands_at(existing, &bare);
        }

        tend(&state);
        wait_until_idle(&state).await;

        assert!(
            fs::read_dir(&empty_dir).unwrap().next().is_none(),
            "empty directory left untouched"
        );
        assert!(!non_repo.join(".git").exists(), "non-repo dir untouched");
        assert_eq!(
            fs::read_to_string(non_repo.join("keep.txt")).unwrap(),
            "do not touch"
        );
        assert!(plain_file.is_file(), "plain file untouched");
        assert_eq!(fs::read_to_string(&plain_file).unwrap(), "plain");
        assert!(
            health::degradations(&state)
                .iter()
                .all(|item| item.kind != "checkout-clone"),
            "no health event for existing paths"
        );
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn checkout_switched_off_for_station_or_operation_makes_nothing() {
        let root = tempfile::tempdir().unwrap();
        let bare = bare_repo(root.path(), "origin");

        // Switched off on the Operation.
        let op_off_path = root.path().join("op-off");
        let state_op_off = station_for(
            root.path(),
            &format!(
                "[operation.G]\npath = {:?}\nclone_missing = false\n",
                op_off_path.to_string_lossy()
            ),
            None,
        );
        crate::station::source_reads::on_disk::stands_at(&op_off_path, &bare);
        tend(&state_op_off);
        wait_until_idle(&state_op_off).await;
        assert!(
            !op_off_path.exists(),
            "operation clone_missing = false skips"
        );

        // Switched off on the Station ([ops] clone_missing = false).
        let station_root = tempfile::tempdir().unwrap();
        let st_off_path = station_root.path().join("st-off");
        let state_st_off = station_for(
            station_root.path(),
            &format!(
                "[operation.G]\npath = {:?}\n",
                st_off_path.to_string_lossy()
            ),
            Some("[ops]\nclone_missing = false\n"),
        );
        crate::station::source_reads::on_disk::stands_at(&st_off_path, &bare);
        tend(&state_st_off);
        wait_until_idle(&state_st_off).await;
        assert!(
            !st_off_path.exists(),
            "station [ops] clone_missing = false skips"
        );

        // Turning [ops] clone_missing back on applies live without restart.
        let station_dir = station_root
            .path()
            .join("stations")
            .join(&state_st_off.station_id);
        fs::write(
            station_dir.join("station.toml"),
            "[ops]\nclone_missing = true\n",
        )
        .unwrap();
        assert!(reload::poll(&state_st_off));
        let reloaded = state_st_off.current();
        assert!(reloaded.station.clone_missing_checkouts);
        tend(&reloaded);
        wait_until_idle(&reloaded).await;
        assert!(
            st_off_path.join(".git").is_dir(),
            "live reload enables clone"
        );
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn checkout_concurrent_rename_drops_losing_copy_without_overwriting() {
        let root = tempfile::tempdir().unwrap();
        let shared = root.path().join("shared");
        fs::create_dir_all(&shared).unwrap();
        let target = shared.join("project");

        // Station A finished first and placed its checkout at `target`.
        let winner = shared.join(".ai6-clone-a");
        fs::create_dir_all(&winner).unwrap();
        fs::write(winner.join("winner.txt"), "station-a").unwrap();
        assert_eq!(
            rename_into_place(&winner, &target).unwrap(),
            CloneOutcome::Cloned
        );

        // Station B finished second with its own staged copy beside `target`.
        let loser = shared.join(".ai6-clone-b");
        fs::create_dir_all(&loser).unwrap();
        fs::write(loser.join("loser.txt"), "station-b").unwrap();
        assert_eq!(
            rename_into_place(&loser, &target).unwrap(),
            CloneOutcome::AlreadyExists
        );

        assert!(!loser.exists(), "losing copy was dropped");
        assert_eq!(
            fs::read_to_string(target.join("winner.txt")).unwrap(),
            "station-a"
        );
        assert!(!target.join("loser.txt").exists());
    }

    #[test]
    fn checkout_while_fetching_placement_says_fetching_not_missing_and_other_ops_still_run() {
        let root = tempfile::tempdir().unwrap();
        let missing = root.path().join("missing-g");
        let missing2 = root.path().join("missing-g2");
        let ready = root.path().join("ready-h");
        fs::create_dir_all(&ready).unwrap();
        let bare = bare_repo(root.path(), "origin");

        let state = station_for(
            root.path(),
            &format!(
                "[operation.G]\npath = {:?}\n[operation.G2]\npath = {:?}\n[operation.H]\npath = {:?}\n",
                missing.to_string_lossy(),
                missing2.to_string_lossy(),
                ready.to_string_lossy(),
            ),
            None,
        );
        crate::station::source_reads::on_disk::stands_at(&missing, &bare);
        crate::station::source_reads::on_disk::stands_at(&missing2, &bare);

        // Simulate G actively cloning (one clone at a time).
        state.checkouts.running.store(true, Ordering::Release);
        lock(&state.checkouts.state).fetching = Some("G".to_owned());

        // Calling tend while one clone runs does not start G2.
        tend(&state);
        assert!(!missing2.exists(), "at most one clone runs at a time");

        publish_station_check_in(&state);
        let leases = state.intake.leases().unwrap();
        let request = crate::directorates::m::placement::PlacementRequest::default();
        let (placed_g, _) = placement_of(&state, "G", &request, &leases).unwrap();
        assert!(placed_g.choices.is_empty());
        let reasons: Vec<_> = placed_g
            .rejections
            .iter()
            .filter(|r| r.station.as_deref() == Some(state.station_id.as_str()))
            .map(|r| r.reason.as_str())
            .collect();
        assert_eq!(
            reasons,
            ["this Station is fetching the project for Operation \"G\""]
        );

        // Meanwhile, Operation H still places on this Station.
        let brief_h = brief_for("H", "ready-work");
        state.intake.submit_brief(&brief_h).unwrap();
        schedule_intake_once(&state);
        assert!(
            state.intake.list_new().unwrap().is_empty(),
            "other Operations still place while a clone is running"
        );
    }

    #[test]
    fn checkout_operation_setting_defaults_on_and_reads_live() {
        let root = tempfile::tempdir().unwrap();
        fs::write(
            root.path().join("operations.toml"),
            "[operation.A]\n[operation.B]\nclone_missing = false\n",
        )
        .unwrap();
        let roster = Roster::read_dir(root.path()).unwrap();
        assert!(roster.operation("A").unwrap().clone_missing);
        assert!(!roster.operation("B").unwrap().clone_missing);
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn checkout_clone_over_its_time_is_stopped_and_leaves_nothing() {
        let root = tempfile::tempdir().unwrap();
        let bare = bare_repo(root.path(), "origin");
        let parent = root.path().join("slow");
        let checkout = parent.join("g");
        let state = station_for(
            root.path(),
            &format!("[operation.G]\npath = {:?}\n", checkout.to_string_lossy()),
            Some("[ops]\nclone_timeout = 0\n"),
        );
        crate::station::source_reads::on_disk::stands_at(&checkout, &bare);
        tend(&state);
        wait_until_idle(&state).await;
        let events = degradations(&state);
        assert_eq!(events.len(), 1, "{events:?}");
        assert!(
            format!("{events:?}").contains("took longer than 0s"),
            "{events:?}"
        );
        let left: Vec<_> = fs::read_dir(&parent)
            .unwrap()
            .filter_map(Result::ok)
            .collect();
        assert!(left.is_empty(), "nothing is left behind: {left:?}");
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn checkout_stopping_station_stops_clone_and_removes_unfinished_folder() {
        let root = tempfile::tempdir().unwrap();
        let bare = bare_repo(root.path(), "origin");
        let target = root.path().join("stopped").join("g");
        let state = station_for(
            root.path(),
            &format!("[operation.G]\npath = {:?}\n", target.to_string_lossy()),
            None,
        );
        crate::station::source_reads::on_disk::stands_at(&target, &bare);
        state.stopping.store(true, Ordering::Release);
        let outcome = clone_into_place(
            &CloneFrom::of(&Address::local(&bare)),
            &target,
            &state.stopping,
            Duration::from_secs(30),
        )
        .unwrap();
        assert_eq!(outcome, CloneOutcome::Stopped);
        assert!(!target.exists(), "target must not exist when stopped");
        if let Some(parent) = target.parent().filter(|parent| parent.exists()) {
            let leftovers: Vec<_> = fs::read_dir(parent)
                .unwrap()
                .filter_map(Result::ok)
                .filter(|entry| {
                    entry
                        .file_name()
                        .to_string_lossy()
                        .starts_with(".ai6-clone-")
                })
                .collect();
            assert!(
                leftovers.is_empty(),
                "no unfinished folder left: {leftovers:?}"
            );
        }
    }

    /// Station `b` (the test's own) whose Operation `G` takes its repository from Station `a`'s
    /// checkout, which is at another path than `b`'s, as on another host: `a`'s check-in names it.
    fn station_b(root: &Path, repository: &str) -> (DaemonState, PathBuf, PathBuf, Host) {
        let (a_side, b_side) = (root.join("a-side"), root.join("b-side"));
        let checkout = b_side.join("projects").join("g");
        let mut state = station_for(
            root,
            &format!(
                "[operation.G]\npath = {:?}\nrepository = {repository:?}\n",
                checkout.to_string_lossy()
            ),
            None,
        );
        let shares = Shares::new(a_side.join("shared"));
        shares.set(vec![Share {
            operation: "G".to_owned(),
            path: a_side.join("projects").join("g"),
            stations: Vec::new(),
        }]);
        let a = Host::new();
        let fleet = Fleet::new(&state.station_id);
        a.grant(fleet.id(), shares.grant(&state.station_id).unwrap());
        fleet.knows("a", Ok(a.address()));
        state.plugins = Arc::new(crate::station::plugins::Plugins::scan(&[]).station_nodes(fleet));
        state.station.share_program = Some(PathBuf::from(program()));
        (state, a_side, b_side, a)
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_checkout_is_cloned_from_another_stations_own_checkout_with_its_unpushed_commit() {
        let root = tempfile::tempdir().unwrap();
        let (state, a_side, b_side, _a) = station_b(root.path(), "station:a");
        repository(
            &a_side.join("projects").join("g"),
            "README.md",
            "only-here.txt",
        );
        let repository = repository_of(&a_side.join("projects").join("g")).unwrap();
        let check_in = crate::wire::CheckIn {
            lent_checkouts: BTreeMap::from([("G".to_owned(), repository)]),
            ..Default::default()
        };
        state.intake.check_in("a", check_in).unwrap();
        let checkout = b_side.join("projects").join("g");
        assert!(!checkout.exists());

        tend(&state);
        wait_until_idle(&state).await;

        assert_eq!(
            fs::read_to_string(checkout.join("only-here.txt")).unwrap(),
            "not pushed anywhere\n"
        );
        assert!(
            degradations(&state).is_empty(),
            "{:?}",
            degradations(&state)
        );
        // No remote is named anywhere: the copy's own `origin` is the address Git was given, and the
        // record keeps the word.
        assert_eq!(
            state.roster.operation("G").unwrap().repository.as_deref(),
            Some("station:a")
        );
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_dark_station_is_a_health_event_that_names_it_and_the_clone_is_tried_again() {
        let root = tempfile::tempdir().unwrap();
        let (state, _a_side, b_side, _a) = station_b(root.path(), "station:gone");
        tend(&state);
        wait_until_idle(&state).await;
        let events = degradations(&state);
        assert_eq!(events.len(), 1, "{events:?}");
        let said = format!("{events:?}");
        assert!(said.contains("gone"), "{said}");
        assert!(!b_side.join("projects").join("g").exists());
        assert!(lock(&state.checkouts.state).failures.contains_key("G"));
    }
}
