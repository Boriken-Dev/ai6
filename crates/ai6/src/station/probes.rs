//! Read-only probes of a Mission's deliverables: what a verifier looks at instead of an Agent's
//! account of its own work.
//!
//! A probe reports what it read and never whether that is enough. Each one is bounded by a
//! `[probes]` timeout, and what it cannot read is `failed`, never `missing`: a remote that did
//! not answer says nothing about the branch.

use std::path::{Component, Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::mpsc;
use std::time::{Duration, Instant};

use crate::directorates::m::repository::{Address, redact, suggestion_of};
use crate::directorates::registry::approvals::{ApprovalStatus, Decision};
use crate::directorates::registry::runs::ProbeResult;
use crate::station::issues::unix_of;

/// What a probe found, and the line that says what it read.
pub(crate) type Found = (ProbeResult, String);

/// Runs `work` on its own thread and gives up on it after `timeout`. The thread is left to
/// finish: what it holds is a request, not a lock.
pub(crate) fn within<T: Send + 'static>(
    timeout: Duration,
    work: impl FnOnce() -> T + Send + 'static,
) -> Option<T> {
    let (send, receive) = mpsc::channel();
    std::thread::spawn(move || {
        let _ = send.send(work());
    });
    receive.recv_timeout(timeout).ok()
}

/// A ref or branch name safe to hand to `git` as an argument: it names a branch and cannot be
/// taken for an option or a revision expression.
pub(crate) fn is_ref_name(name: &str) -> bool {
    !name.is_empty()
        && !name.starts_with('-')
        && !name.contains("..")
        && !name
            .chars()
            .any(|c| c.is_control() || c.is_whitespace() || "~^:?*[\\".contains(c))
}

/// The outcome of one `git` run: its exit status code, what it wrote, and why it failed to run.
struct GitRun {
    code: Option<i32>,
    out: String,
    err: String,
}

/// Reads `stream` to its end on a thread of its own, so a full pipe never stops the child.
fn drain<R: std::io::Read + Send + 'static>(stream: Option<R>) -> std::thread::JoinHandle<String> {
    std::thread::spawn(move || {
        let mut text = String::new();
        if let Some(mut stream) = stream {
            let _ = stream.read_to_string(&mut text);
        }
        text
    })
}

/// Runs `git args` in a private empty directory that is no repository and that `git` may not
/// leave, so no checkout's own configuration, hooks or remotes are read: the Station's own global
/// configuration and credentials still apply. Only the address's protocols are allowed, and it
/// never prompts for a credential. It is killed at `timeout`.
fn git_outside(args: &[&str], local: bool, timeout: Duration) -> Result<GitRun, String> {
    let scratch = tempfile::tempdir().map_err(|error| format!("no scratch directory: {error}"))?;
    run_in(scratch.path(), args, local, timeout)
}

/// [`git_outside`] in `dir`, a directory of ours that is no checkout.
fn run_in(dir: &Path, args: &[&str], local: bool, timeout: Duration) -> Result<GitRun, String> {
    let mut command = Command::new("git");
    command
        .current_dir(dir)
        .args(args)
        // Git looks no higher than below a ceiling, and a ceiling that is the directory it starts
        // in stops nothing: the one above is named, so a repository planted there is not found.
        .env("GIT_CEILING_DIRECTORIES", dir.parent().unwrap_or(dir))
        .env(
            "GIT_ALLOW_PROTOCOL",
            if local { "file:https:ssh" } else { "https:ssh" },
        );
    for variable in [
        "GIT_DIR",
        "GIT_WORK_TREE",
        "GIT_COMMON_DIR",
        "GIT_INDEX_FILE",
        "GIT_OBJECT_DIRECTORY",
        "GIT_NAMESPACE",
    ] {
        command.env_remove(variable);
    }
    spawn_and_wait(command, timeout)
}

/// Runs `git -C dir args`, killing it at `timeout`. It never prompts for a credential.
fn git(dir: &Path, args: &[&str], timeout: Duration) -> Result<GitRun, String> {
    let mut command = Command::new("git");
    command.arg("-C").arg(dir).args(args);
    spawn_and_wait(command, timeout)
}

fn spawn_and_wait(mut command: Command, timeout: Duration) -> Result<GitRun, String> {
    let mut child = command
        .env("GIT_TERMINAL_PROMPT", "0")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|error| format!("git could not run: {error}"))?;
    let out = drain(child.stdout.take());
    let err = drain(child.stderr.take());
    let deadline = Instant::now() + timeout;
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) if Instant::now() >= deadline => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(format!("git took longer than {}s", timeout.as_secs_f64()));
            }
            Ok(None) => std::thread::sleep(Duration::from_millis(20)),
            Err(error) => return Err(format!("git could not be waited for: {error}")),
        }
    };
    Ok(GitRun {
        code: status.code(),
        out: out.join().unwrap_or_default(),
        err: err.join().unwrap_or_default(),
    })
}

fn first_line(text: &str) -> &str {
    text.lines().next().unwrap_or_default().trim()
}

/// The `origin` address a checkout's own configuration names, redacted, for a person to confirm as
/// the Operation's `repository`. It is shown and never used: a Run can write that file. Nothing
/// is run; only the file is read.
pub(crate) fn suggested_origin(checkout: &Path) -> Option<String> {
    use std::io::Read;
    let mut text = String::new();
    std::fs::File::open(checkout.join(".git").join("config"))
        .ok()?
        .take(256 * 1024)
        .read_to_string(&mut text)
        .ok()?;
    let mut in_origin = false;
    for line in text.lines().map(str::trim) {
        if line.starts_with('[') {
            in_origin = line.replace(' ', "") == "[remote\"origin\"]";
        } else if in_origin {
            let Some((key, value)) = line.split_once('=') else {
                continue;
            };
            let value = value.trim();
            if key.trim() == "url"
                && !value.is_empty()
                && value.len() <= 300
                && !value.chars().any(char::is_control)
            {
                return Some(suggestion_of(value));
            }
        }
    }
    None
}

/// What the remote at `address` lists for `refs`, read outside any checkout: each ref's object ID
/// and full name, only the names asked for exactly. Empty when the remote answered and has none
/// of them.
pub(crate) fn remote_refs(
    address: &Address,
    refs: &[String],
    timeout: Duration,
) -> Result<Vec<(String, String)>, String> {
    if let Some(bad) = refs.iter().find(|name| !is_ref_name(name)) {
        return Err(format!("{bad:?} is not a ref name"));
    }
    let mut args = vec!["ls-remote", "--", address.as_str()];
    // An annotated tag names a tag object, and the commit it stands for is listed only when asked.
    let peeled: Vec<String> = refs
        .iter()
        .filter(|name| name.starts_with("refs/tags/"))
        .map(|name| format!("{name}^{{}}"))
        .collect();
    args.extend(refs.iter().chain(&peeled).map(String::as_str));
    let run = git_outside(&args, address.is_local(), timeout)?;
    if run.code != Some(0) {
        return Err(redact(&format!("git ls-remote: {}", first_line(&run.err))));
    }
    Ok(run
        .out
        .lines()
        .filter_map(|line| {
            let (object, name) = line.split_once(char::is_whitespace)?;
            let name = name.trim();
            let asked = refs.iter().any(|wanted| {
                name == wanted
                    // An annotated tag is listed again with what it points at.
                    || name.strip_suffix("^{}") == Some(wanted.as_str())
            });
            asked.then(|| (object.to_owned(), name.to_owned()))
        })
        .collect())
}

/// The commit `branch` points to on the remote at `address`: `Ok(None)` when the
/// remote has no such branch.
fn remote_tip(
    address: &Address,
    branch: &str,
    timeout: Duration,
) -> Result<Option<String>, String> {
    if !is_ref_name(branch) {
        return Err(format!("{branch:?} is not a branch name"));
    }
    let reference = format!("refs/heads/{branch}");
    let found = remote_refs(address, std::slice::from_ref(&reference), timeout)?;
    Ok(found
        .into_iter()
        .find(|(_, name)| *name == reference)
        .map(|(object, _)| object))
}

/// A branch on the remote.
pub(crate) fn branch(address: &Address, branch: &str, timeout: Duration) -> Found {
    match remote_tip(address, branch, timeout) {
        Ok(Some(tip)) => (
            ProbeResult::Found,
            format!("branch {branch} is on the remote at {}", short(&tip)),
        ),
        Ok(None) => (
            ProbeResult::Missing,
            format!("branch {branch} is not on the remote"),
        ),
        Err(error) => (ProbeResult::Failed, error),
    }
}

fn short(commit: &str) -> &str {
    commit.get(..12).unwrap_or(commit)
}

/// The commit `branch` points at in the repository at `repository`, which is the Operation's own
/// checkout. A Mission's copy is a worktree of it on its own branch, so its work is read there and
/// not from the copy, whose `HEAD` a Run can write. `None` when the branch is not there. Only the
/// ref is read, never the commit: for one that is missing Git may ask the remote, with the programs
/// the checkout's configuration names.
pub(crate) fn local_branch_tip(
    repository: &Path,
    branch: &str,
    timeout: Duration,
) -> Option<String> {
    if !is_ref_name(branch) {
        return None;
    }
    let spec = format!("refs/heads/{branch}");
    let run = git(
        repository,
        &["rev-parse", "--verify", "--quiet", &spec],
        timeout,
    )
    .ok()?;
    (run.code == Some(0)).then(|| first_line(&run.out).to_owned())
}

/// A commit on a branch of the remote: `commit` itself, or when none is named the one the
/// working directory `work` is at. The branch's history is fetched to read it, outside any checkout.
pub(crate) fn commit_on(
    address: &Address,
    work: Option<&Path>,
    (branch, commit): (&str, Option<&str>),
    timeout: Duration,
) -> Found {
    let tip = match remote_tip(address, branch, timeout) {
        Ok(Some(tip)) => tip,
        Ok(None) => {
            return (
                ProbeResult::Missing,
                format!("branch {branch} is not on the remote"),
            );
        }
        Err(error) => return (ProbeResult::Failed, error),
    };
    let commit = match (commit, work) {
        (Some(commit), _) => commit.to_owned(),
        (None, Some(work)) => match git(work, &["rev-parse", "HEAD"], timeout) {
            Ok(run) if run.code == Some(0) => first_line(&run.out).to_owned(),
            Ok(run) => {
                return (
                    ProbeResult::Failed,
                    format!("git rev-parse: {}", first_line(&run.err)),
                );
            }
            Err(error) => return (ProbeResult::Failed, error),
        },
        (None, None) => {
            return (
                ProbeResult::Unprobed,
                "the Mission's commit is not readable from this Station: name it as BRANCH@COMMIT"
                    .to_owned(),
            );
        }
    };
    if !is_ref_name(&commit) || commit.len() < 7 {
        return (ProbeResult::Failed, format!("{commit:?} is not a commit"));
    }
    if tip.starts_with(&commit) || (!tip.is_empty() && commit.starts_with(&tip)) {
        return (
            ProbeResult::Found,
            format!("{} is the tip of {branch}", short(&tip)),
        );
    }
    let reference = format!("refs/heads/{branch}");
    // The history is fetched into an empty repository of ours, never into the checkout, so the
    // checkout's own configuration decides nothing about where or how it is read.
    let scratch = match tempfile::tempdir() {
        Ok(scratch) => scratch,
        Err(error) => {
            return (
                ProbeResult::Failed,
                format!("no scratch directory: {error}"),
            );
        }
    };
    let dir = scratch.path();
    let local = address.is_local();
    let step = |args: &[&str]| run_in(dir, args, local, timeout);
    let failed = |what: &str, run: &GitRun| {
        (
            ProbeResult::Failed,
            redact(&format!("git {what}: {}", first_line(&run.err))),
        )
    };
    match step(&["init", "--quiet", "--bare"]) {
        Ok(run) if run.code == Some(0) => {}
        Ok(run) => return failed("init", &run),
        Err(error) => return (ProbeResult::Failed, redact(&error)),
    }
    match step(&[
        "fetch",
        "--quiet",
        "--no-tags",
        "--filter=blob:none",
        "--",
        address.as_str(),
        &reference,
    ]) {
        Ok(run) if run.code == Some(0) => {}
        Ok(run) => return failed("fetch", &run),
        Err(error) => return (ProbeResult::Failed, redact(&error)),
    }
    // A commit the branch's history does not hold was not fetched either.
    let held = format!("{commit}^{{commit}}");
    match step(&["cat-file", "-e", &held]) {
        Ok(run) if run.code == Some(0) => {}
        Ok(_) => {
            return (
                ProbeResult::Missing,
                format!("{} is not in the history of {branch}", short(&commit)),
            );
        }
        Err(error) => return (ProbeResult::Failed, redact(&error)),
    }
    match step(&["merge-base", "--is-ancestor", &commit, "FETCH_HEAD"]) {
        Ok(run) if run.code == Some(0) => (
            ProbeResult::Found,
            format!("{} is in the history of {branch}", short(&commit)),
        ),
        Ok(run) if run.code == Some(1) => (
            ProbeResult::Missing,
            format!("{} is not in the history of {branch}", short(&commit)),
        ),
        Ok(run) => failed("merge-base", &run),
        Err(error) => (ProbeResult::Failed, redact(&error)),
    }
}

/// A file inside `work`, named relative to it. A path that leaves the directory, by `..` or a
/// link, is not read.
pub(crate) fn file(work: &Path, relative: &str) -> Found {
    let path = Path::new(relative);
    if path.is_absolute()
        || path
            .components()
            .any(|part| !matches!(part, Component::Normal(_) | Component::CurDir))
    {
        return (
            ProbeResult::Failed,
            format!("{relative:?} is not a path inside the working directory"),
        );
    }
    let joined: PathBuf = work.join(path);
    match (joined.canonicalize(), work.canonicalize()) {
        (Ok(found), Ok(root)) if found.starts_with(&root) => match found.metadata() {
            Ok(meta) if meta.is_file() => (
                ProbeResult::Found,
                format!("{relative} is a file of {} bytes", meta.len()),
            ),
            Ok(_) => (ProbeResult::Found, format!("{relative} is a directory")),
            Err(error) => (ProbeResult::Failed, format!("{relative}: {error}")),
        },
        (Ok(_), Ok(_)) => (
            ProbeResult::Failed,
            format!("{relative:?} leads out of the working directory"),
        ),
        (Err(error), _) if error.kind() == std::io::ErrorKind::NotFound => (
            ProbeResult::Missing,
            format!("{relative} is not in the working directory"),
        ),
        (Err(error), _) | (_, Err(error)) => (ProbeResult::Failed, format!("{relative}: {error}")),
    }
}

/// When a file [`file`] found was last written, in Unix seconds; `None` for a directory, whose
/// time says nothing of its contents.
pub(crate) fn file_dated(work: &Path, relative: &str) -> Option<f64> {
    let meta = work.join(relative).metadata().ok()?;
    let written = meta.is_file().then(|| meta.modified().ok()).flatten()?;
    written
        .duration_since(std::time::UNIX_EPOCH)
        .ok()
        .map(|since| since.as_secs_f64())
}

/// A page or file at `url`, asked for with GET and its body left unread.
pub(crate) fn artifact(url: &str, timeout: Duration) -> Found {
    if !(url.starts_with("http://") || url.starts_with("https://")) {
        return (
            ProbeResult::Failed,
            format!("{url:?} is not an http or https address"),
        );
    }
    let agent: ureq::Agent = crate::http::agent(
        ureq::config::Config::builder()
            .timeout_global(Some(timeout))
            .http_status_as_error(false)
            .build(),
    );
    match agent.get(url).call() {
        Ok(response) => {
            let status = response.status().as_u16();
            match status {
                200..=299 => (ProbeResult::Found, format!("{url} answered {status}")),
                404 | 410 => (ProbeResult::Missing, format!("{url} answered {status}")),
                _ => (ProbeResult::Failed, format!("{url} answered {status}")),
            }
        }
        Err(error) => (ProbeResult::Failed, format!("{url}: {error}")),
    }
}

/// A green ink request decided for the Mission in `statuses`: approved, and not withdrawn. With
/// `action`, one for that kind of step. With `used`, one that a step then ran under (`used_at` or
/// `spent_at` is set): an approval granted and never used is [`ProbeResult::Unused`].
pub(crate) fn approval(statuses: &[ApprovalStatus], action: Option<&str>, used: bool) -> Found {
    let wanted = |status: &&ApprovalStatus| {
        action.is_none_or(|action| status.request().scope.kind == action)
    };
    let mut asked = 0;
    let mut unused = None;
    for status in statuses.iter().filter(wanted) {
        asked += 1;
        if let ApprovalStatus::Decided(decided) = status
            && decided.decision == Decision::Approved
            && decided.revoked.is_none()
        {
            if used && decided.used_at.is_none() && decided.spent_at.is_none() {
                unused.get_or_insert_with(|| {
                    format!(
                        "approved by {} for {} {}, and no step ran under it",
                        decided.signer, decided.request.scope.kind, decided.request.scope.target
                    )
                });
                continue;
            }
            return (
                ProbeResult::Found,
                format!(
                    "approved by {} for {} {}",
                    decided.signer, decided.request.scope.kind, decided.request.scope.target
                ),
            );
        }
    }
    if let Some(detail) = unused {
        return (ProbeResult::Unused, detail);
    }
    (
        ProbeResult::Missing,
        match (asked, action) {
            (0, Some(action)) => format!("no green ink request for {action} was made"),
            (0, None) => "no green ink request was made".to_owned(),
            (_, _) => "no request was approved".to_owned(),
        },
    )
}

/// A comment of `bodies`, the latest ones of a tracker item, that carries `text`.
pub(crate) fn comment(item: &str, bodies: &[String], text: &str) -> Found {
    if bodies.iter().any(|body| body.contains(text)) {
        (
            ProbeResult::Found,
            format!("a comment on {item} carries the text"),
        )
    } else {
        (
            ProbeResult::Missing,
            format!(
                "none of the latest {} comments on {item} carries the text",
                bodies.len()
            ),
        )
    }
}

/// When the newest of `comments`, each a body and its date, that carries `text` was written, in
/// Unix seconds; `None` when none does, or one that does has no date that can be read.
pub(crate) fn comment_dated<'a>(
    comments: impl Iterator<Item = (&'a str, &'a str)>,
    text: &str,
) -> Option<f64> {
    comments
        .filter(|(body, _)| body.contains(text))
        .map(|(_, at)| unix_of(at))
        .collect::<Option<Vec<f64>>>()?
        .into_iter()
        .reduce(f64::max)
}

#[cfg(test)]
mod tests {
    use super::*;

    const WAIT: Duration = Duration::from_secs(20);

    #[test]
    fn the_suggestion_is_read_from_the_checkouts_file_and_carries_no_credential() {
        let dir = tempfile::tempdir().unwrap();
        assert_eq!(suggested_origin(dir.path()), None);
        std::fs::create_dir(dir.path().join(".git")).unwrap();
        std::fs::write(
            dir.path().join(".git").join("config"),
            "[core]\n\turl = https://wrong.example.invalid/x\n\
             [remote \"upstream\"]\n\turl = https://other.example.invalid/x\n\
             [remote \"origin\"]\n\turl = https://ci:s3cret@git.example.invalid/team/repo\n",
        )
        .unwrap();
        assert_eq!(
            suggested_origin(dir.path()).as_deref(),
            Some("https://git.example.invalid/team/repo")
        );
        for (written, shown) in [
            (
                "git@git.example.invalid:team/repo.git",
                "ssh://git@git.example.invalid/team/repo.git",
            ),
            (
                "ssh://git:s3cret@git.example.invalid/team/repo",
                "ssh://git@git.example.invalid/team/repo",
            ),
            (
                "ssh://git@git.example.invalid/team/repo",
                "ssh://git@git.example.invalid/team/repo",
            ),
        ] {
            assert_eq!(suggestion_of(written), shown);
            assert!(Address::parse_setting(&suggestion_of(written)).is_ok());
        }
    }

    #[test]
    fn a_repository_above_the_directory_git_runs_in_is_not_read() {
        let above = tempfile::tempdir().unwrap();
        run(above.path(), &["init"]);
        run(above.path(), &["config", "planted.key", "yes"]);
        let below = above.path().join("scratch");
        std::fs::create_dir(&below).unwrap();
        let read = run_in(&below, &["config", "--get", "planted.key"], false, WAIT).unwrap();
        assert_eq!((read.code, read.out.trim()), (Some(1), ""));
    }

    fn run(dir: &Path, args: &[&str]) {
        let output = Command::new("git")
            .arg("-C")
            .arg(dir)
            .args(args)
            .env("GIT_AUTHOR_NAME", "t")
            .env("GIT_AUTHOR_EMAIL", "t@example.com")
            .env("GIT_COMMITTER_NAME", "t")
            .env("GIT_COMMITTER_EMAIL", "t@example.com")
            .output()
            .unwrap();
        assert!(output.status.success(), "{args:?}: {output:?}");
    }

    /// A clone with one commit pushed to a bare `origin`, and a branch `feature` pushed too.
    fn repository() -> (tempfile::TempDir, PathBuf, String) {
        let root = tempfile::tempdir().unwrap();
        let bare = root.path().join("origin.git");
        let work = root.path().join("work");
        std::fs::create_dir_all(&bare).unwrap();
        std::fs::create_dir_all(&work).unwrap();
        run(&bare, &["init", "--bare", "--initial-branch=main"]);
        run(&work, &["init", "--initial-branch=main"]);
        run(&work, &["remote", "add", "origin", bare.to_str().unwrap()]);
        std::fs::write(work.join("a.txt"), "one").unwrap();
        run(&work, &["add", "."]);
        run(&work, &["commit", "-m", "one"]);
        run(&work, &["push", "origin", "main"]);
        run(&work, &["branch", "feature"]);
        run(&work, &["push", "origin", "feature"]);
        std::fs::write(work.join("b.txt"), "two").unwrap();
        run(&work, &["add", "."]);
        run(&work, &["commit", "-m", "two"]);
        let head = git(&work, &["rev-parse", "HEAD"], WAIT).unwrap().out;
        (root, work, head.trim().to_owned())
    }

    /// The remote of [`repository`], as an Operation's record would name it.
    fn remote(root: &tempfile::TempDir) -> Address {
        Address::local(&root.path().join("origin.git"))
    }

    /// What a Run that works in the checkout can write to its configuration: another `origin`,
    /// a command for `ssh`, a credential helper, a rewrite of the real address and a protocol
    /// ban. Each would change what a read through the checkout finds, or run a command.
    fn plant(root: &tempfile::TempDir, work: &Path) -> PathBuf {
        let marker = root.path().join("ran");
        let command = format!("touch {}", marker.to_string_lossy().replace('\\', "/"));
        run(
            work,
            &[
                "remote",
                "set-url",
                "origin",
                "https://example.invalid/other.git",
            ],
        );
        run(work, &["config", "core.sshCommand", &command]);
        run(
            work,
            &["config", "credential.helper", &format!("!{command}")],
        );
        let real = remote(root).as_str().to_owned();
        run(
            work,
            &["config", "url.https://example.invalid/.insteadOf", &real],
        );
        run(work, &["config", "protocol.file.allow", "never"]);
        marker
    }

    #[test]
    fn a_branch_on_the_remote_is_found_and_one_that_is_not_is_missing_by_name() {
        let (root, _work, _) = repository();
        let at = remote(&root);
        let (found, detail) = branch(&at, "feature", WAIT);
        assert_eq!(found, ProbeResult::Found, "{detail}");
        let (missing, detail) = branch(&at, "never-pushed", WAIT);
        assert_eq!(missing, ProbeResult::Missing);
        assert!(detail.contains("never-pushed"), "{detail}");
        let (bad, _) = branch(&at, "--upload-pack=x", WAIT);
        assert_eq!(bad, ProbeResult::Failed);
    }

    #[test]
    fn an_unreachable_remote_is_failed_not_missing() {
        let gone = Address::local(Path::new("/no/such/place.git"));
        let (result, _) = branch(&gone, "main", WAIT);
        assert_eq!(result, ProbeResult::Failed);
    }

    #[test]
    fn a_checkouts_own_configuration_changes_nothing_a_probe_reads() {
        let (root, work, head) = repository();
        run(&work, &["push", "origin", "main"]);
        let at = remote(&root);
        let marker = plant(&root, &work);
        assert_eq!(branch(&at, "feature", WAIT).0, ProbeResult::Found);
        assert_eq!(branch(&at, "never-pushed", WAIT).0, ProbeResult::Missing);
        let (result, detail) = commit_on(&at, Some(&work), ("main", None), WAIT);
        assert_eq!(result, ProbeResult::Found, "{detail}");
        let (result, detail) = commit_on(&at, None, ("feature", Some(&head)), WAIT);
        assert_eq!(
            result,
            ProbeResult::Missing,
            "the fetch went to the address: {detail}"
        );
        let listed = remote_refs(&at, &["refs/heads/main".to_owned()], WAIT).unwrap();
        assert_eq!(listed.len(), 1);
        assert!(!marker.exists(), "no command a checkout names ran");
    }

    #[test]
    fn a_branch_tip_is_read_without_asking_a_partial_clones_remote_for_the_commit() {
        let (root, work, head) = repository();
        assert_eq!(
            local_branch_tip(&work, "main", WAIT).as_deref(),
            Some(&*head)
        );
        assert_eq!(local_branch_tip(&work, "gone", WAIT), None);
        let marker = plant(&root, &work);
        for (key, value) in [
            ("core.repositoryFormatVersion", "1"),
            ("extensions.partialClone", "origin"),
            ("remote.origin.promisor", "true"),
            ("remote.origin.url", "ssh://example.invalid/x"),
        ] {
            run(&work, &["config", key, value]);
        }
        let (dir, file) = head.split_at(2);
        std::fs::remove_file(work.join(".git/objects").join(dir).join(file)).unwrap();
        assert_eq!(
            local_branch_tip(&work, "main", WAIT).as_deref(),
            Some(&*head)
        );
        assert!(!marker.exists(), "no command a checkout names ran");
    }

    /// The probes against a real `https` or `ssh` remote, whose checkout names other places and
    /// commands: `AI6_TEST_LIVE_GIT` lists addresses with a branch `main`, as the `git` safe house's
    /// own live test does.
    #[test]
    #[ignore = "needs AI6_TEST_LIVE_GIT"]
    fn nothing_a_checkout_names_is_used_with_a_real_remote() {
        let addresses = std::env::var("AI6_TEST_LIVE_GIT").expect("AI6_TEST_LIVE_GIT is not set");
        for address in addresses.split_whitespace() {
            let root = tempfile::tempdir().unwrap();
            run(root.path(), &["clone", "--quiet", address, "work"]);
            let work = root.path().join("work");
            let marker = root.path().join("ran");
            let touch = format!("touch '{}'", marker.display());
            run(
                &work,
                &["remote", "set-url", "origin", "https://example.invalid/x"],
            );
            run(
                &work,
                &["config", "core.sshCommand", &format!("{touch}; ssh")],
            );
            run(
                &work,
                &["config", "credential.helper", &format!("!{touch};")],
            );
            run(
                &work,
                &["config", "url.https://example.invalid/.insteadOf", address],
            );
            let at = Address::parse(address).unwrap();
            let (found, detail) = branch(&at, "main", WAIT);
            assert_eq!(found, ProbeResult::Found, "{address}: {detail}");
            assert_eq!(
                branch(&at, "never-pushed", WAIT).0,
                ProbeResult::Missing,
                "{address}"
            );
            let (found, detail) = commit_on(&at, Some(&work), ("main", None), WAIT);
            assert_eq!(found, ProbeResult::Found, "{address}: {detail}");
            assert!(!marker.exists(), "{address}: a planted command ran");
        }
    }

    #[test]
    fn a_commit_is_on_a_branch_only_when_its_history_has_it() {
        let (root, work, head) = repository();
        let at = remote(&root);
        // HEAD ("two") was never pushed: it is on no remote branch.
        let (result, detail) = commit_on(&at, Some(&work), ("main", None), WAIT);
        assert_eq!(result, ProbeResult::Missing, "{detail}");
        run(&work, &["push", "origin", "main"]);
        let (result, detail) = commit_on(&at, Some(&work), ("main", None), WAIT);
        assert_eq!(result, ProbeResult::Found, "{detail}");
        let (result, _) = commit_on(&at, None, ("main", Some(&head)), WAIT);
        assert_eq!(result, ProbeResult::Found);
        let (result, _) = commit_on(&at, None, ("main", None), WAIT);
        assert_eq!(result, ProbeResult::Unprobed);
        let (result, _) = commit_on(&at, None, ("gone", Some(&head)), WAIT);
        assert_eq!(result, ProbeResult::Missing);
    }

    #[test]
    fn a_file_is_read_inside_the_working_directory_only() {
        let root = tempfile::tempdir().unwrap();
        std::fs::create_dir(root.path().join("docs")).unwrap();
        std::fs::write(root.path().join("docs/report.md"), "hello").unwrap();
        let (found, detail) = file(root.path(), "docs/report.md");
        assert_eq!(found, ProbeResult::Found, "{detail}");
        assert_eq!(file(root.path(), "docs/none.md").0, ProbeResult::Missing);
        for escape in ["../x", "/etc/passwd", "docs/../../x"] {
            assert_eq!(file(root.path(), escape).0, ProbeResult::Failed, "{escape}");
        }
    }

    #[test]
    fn an_address_that_is_not_http_is_not_asked() {
        let (result, _) = artifact("file:///etc/passwd", WAIT);
        assert_eq!(result, ProbeResult::Failed);
    }

    #[test]
    fn an_artifact_is_found_missing_or_unread_by_what_the_server_answers() {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        std::thread::spawn(move || {
            for stream in listener.incoming().take(3) {
                let mut stream = stream.unwrap();
                let mut buffer = [0u8; 1024];
                let read = std::io::Read::read(&mut stream, &mut buffer).unwrap();
                let request = String::from_utf8_lossy(&buffer[..read]).into_owned();
                let status = if request.starts_with("GET /there") {
                    "200 OK"
                } else if request.starts_with("GET /gone") {
                    "404 Not Found"
                } else {
                    "500 Internal Server Error"
                };
                let _ = std::io::Write::write_all(
                    &mut stream,
                    format!("HTTP/1.1 {status}\r\ncontent-length: 0\r\nconnection: close\r\n\r\n")
                        .as_bytes(),
                );
            }
        });
        let base = format!("http://{address}");
        assert_eq!(
            artifact(&format!("{base}/there"), WAIT).0,
            ProbeResult::Found
        );
        assert_eq!(
            artifact(&format!("{base}/gone"), WAIT).0,
            ProbeResult::Missing
        );
        assert_eq!(
            artifact(&format!("{base}/broken"), WAIT).0,
            ProbeResult::Failed
        );
    }

    #[test]
    fn a_probe_that_runs_past_its_timeout_is_given_up_on() {
        let slow = within(Duration::from_millis(50), || {
            std::thread::sleep(Duration::from_secs(2));
            1
        });
        assert_eq!(slow, None);
        assert_eq!(within(Duration::from_secs(5), || 1), Some(1));
    }

    #[test]
    fn a_comment_is_dated_by_the_newest_one_that_carries_the_text() {
        let comments = [
            ("shipped", "2026-11-01T10:00:00Z"),
            ("shipped again", "2026-11-02T10:00:00+0700"),
            ("other", "2026-11-05T10:00:00Z"),
        ];
        let dated = |text| comment_dated(comments.into_iter(), text);
        assert_eq!(dated("shipped"), unix_of("2026-11-02T03:00:00Z"));
        assert_eq!(dated("reverted"), None);
        let undated = [
            ("shipped", "2026-11-01T10:00:00Z"),
            ("shipped", "yesterday"),
        ];
        assert_eq!(comment_dated(undated.into_iter(), "shipped"), None);
    }

    #[test]
    fn a_file_is_dated_by_its_last_write_and_a_directory_is_not() {
        let root = tempfile::tempdir().unwrap();
        std::fs::create_dir(root.path().join("docs")).unwrap();
        let path = root.path().join("docs").join("report.md");
        std::fs::write(&path, "x").unwrap();
        let written = std::time::UNIX_EPOCH + Duration::from_secs(1_700_000_000);
        std::fs::File::options()
            .write(true)
            .open(&path)
            .unwrap()
            .set_modified(written)
            .unwrap();
        assert_eq!(
            file_dated(root.path(), "docs/report.md"),
            Some(1_700_000_000.0)
        );
        assert_eq!(file_dated(root.path(), "docs"), None);
        assert_eq!(file_dated(root.path(), "docs/none.md"), None);
    }

    #[test]
    fn a_comment_is_found_by_its_text() {
        let bodies = vec!["hello".to_owned(), "shipped as v1".to_owned()];
        assert_eq!(comment("t:1", &bodies, "shipped").0, ProbeResult::Found);
        assert_eq!(comment("t:1", &bodies, "reverted").0, ProbeResult::Missing);
    }

    fn approved(kind: &str, target: &str, used: Option<f64>, spent: Option<f64>) -> ApprovalStatus {
        let request = crate::directorates::registry::approvals::ApprovalRequest::try_new(
            "G",
            crate::directorates::m::identity::MissionId::try_new("mission-1").unwrap(),
            crate::directorates::m::identity::RunId::try_new("provider-1").unwrap(),
            "007",
            crate::directorates::m::approvals::ActionScope::try_new(kind, target).unwrap(),
            "ready",
            "key-1",
            &crate::directorates::registry::limits::ApprovalLimits::default(),
        )
        .unwrap();
        let approval = crate::directorates::registry::approvals::Approval {
            request,
            decision: Decision::Approved,
            signer: "person-1".to_owned(),
            at: 10.0,
            expires_at: Some(100.0),
            note: None,
            revoked: None,
            notified_at: None,
            spent_at: spent,
            used_at: used,
            superseded_by: None,
            option: None,
            answers: None,
        };
        ApprovalStatus::Decided(approval)
    }

    #[test]
    fn an_approval_never_used_is_no_evidence() {
        let granted = [approved("release", "tag v1", None, None)];
        // What is declared as `approval` keeps its meaning: a decision is enough.
        assert_eq!(approval(&granted, None, false).0, ProbeResult::Found);
        // One that must have been used is not found until a step ran under it.
        let (result, detail) = approval(&granted, None, true);
        assert_eq!(result, ProbeResult::Unused, "{detail}");
        assert!(detail.contains("no step ran under it"), "{detail}");
        let used = [approved("release", "tag v1", Some(20.0), None)];
        assert_eq!(approval(&used, None, true).0, ProbeResult::Found);
        let spent = [approved("release", "tag v1", None, Some(20.0))];
        assert_eq!(
            approval(&spent, Some("release"), true).0,
            ProbeResult::Found
        );
        // A used approval of another kind of step covers nothing asked for.
        assert_eq!(approval(&used, Some("merge"), true).0, ProbeResult::Missing);
        // An unused one beside a used one: the used one is the evidence.
        let both = [granted[0].clone(), used[0].clone()];
        assert_eq!(approval(&both, None, true).0, ProbeResult::Found);
    }

    #[test]
    fn no_request_is_no_approval() {
        let (result, detail) = approval(&[], None, false);
        assert_eq!(result, ProbeResult::Missing);
        assert!(detail.contains("no green ink request"), "{detail}");
    }
}
