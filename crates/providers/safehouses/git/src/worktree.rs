// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! A Mission's Git worktree: creating, re-attaching, listing its commits, removing it.
//! Every Git call runs the `git` command with a deadline and without terminal prompts.

use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::thread;
use std::time::{Duration, Instant};

use ai6::directorates::q::safehouse::{
    Change, CheckpointSpec, SafeHouseCheckpoint, SafeHouseDiff, SafeHouseExports, SafeHouseReport,
    SafeHouseSpec,
};

/// How the Git commands of one safe house run.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Runner {
    /// How long one command may run before it is killed.
    pub(crate) timeout: Duration,
    /// How often a command's watched directories are measured.
    pub(crate) measure_every: Duration,
    /// Whether work that shares no history with its target branch is refused at its push.
    pub(crate) require_shared_root: bool,
    /// Whether work is refused at its push when its target branch was rewritten since it began
    /// or its history no longer descends from its base.
    pub(crate) require_ancestry: bool,
}

impl Default for Runner {
    fn default() -> Self {
        Self {
            timeout: Duration::from_secs(120),
            measure_every: Duration::from_millis(250),
            require_shared_root: true,
            require_ancestry: true,
        }
    }
}

impl Runner {
    /// The limits of a command that charges no directory.
    pub(crate) fn limits(&self) -> Limits {
        Limits {
            timeout: self.timeout,
            measure_every: self.measure_every,
            charge: Vec::new(),
            max_bytes: None,
        }
    }
}

/// A rejected Git operation, as text for the provider error.
pub(crate) type Failure = String;

/// An open safe house: a worktree of `repository`, `repository` itself when not isolated, or
/// a clone (`cloned`), which is its own repository.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Worktree {
    pub(crate) repository: PathBuf,
    pub(crate) path: PathBuf,
    pub(crate) branch: Option<String>,
    /// The commit the work started from; empty for a clone of an empty repository.
    pub(crate) base: String,
    /// The branch the work is based on, when it is one: what a push is checked against.
    pub(crate) target: Option<String>,
    pub(crate) isolated: bool,
    pub(crate) cloned: bool,
    /// Whether the source checkout was on a detached `HEAD` when this safe house opened, so
    /// the work has no branch of the source to be compared with or published to.
    pub(crate) detached: bool,
    /// A clone's git directory: every command names it and the working tree outright.
    pub(crate) git_dir: Option<PathBuf>,
    /// How its Git commands run.
    pub(crate) run: Runner,
}

impl Worktree {
    /// Creates, re-attaches or adopts the safe house `spec` describes.
    pub(crate) fn open(spec: &SafeHouseSpec, run: Runner) -> Result<Self, Failure> {
        if let Some(clone) = &spec.clone {
            return Self::clone_into(spec, clone, run);
        }
        match (&spec.reopen, spec.isolate) {
            (None, true) => Self::create(spec, &run),
            (Some(report), true) => Self::reopen(spec, report, &run),
            (reopen, false) => Self::in_place(spec, reopen.as_ref(), &run),
        }
    }

    fn create(spec: &SafeHouseSpec, run: &Runner) -> Result<Self, Failure> {
        let repository = checkout(run, &spec.source)?;
        let root = Path::new(&spec.state_root);
        fs::create_dir_all(root).map_err(|error| fail(root, error))?;
        let root = git_path(root.canonicalize().map_err(|error| fail(root, error))?);
        if root.starts_with(&repository) {
            return Err(format!(
                "safe-house root {} must be outside Operation checkout {}",
                root.display(),
                repository.display()
            ));
        }

        let (branch, commit, base) = match &spec.checkpoint {
            Some(checkpoint) => resume_point(run, &repository, checkpoint)?,
            None => {
                let commit = resolve(run, &repository, &spec.base)?;
                let branch = branch_name(
                    &spec.branch,
                    &spec.mission_id,
                    &spec.title,
                    &spec.operation_id,
                );
                (branch, commit.clone(), commit)
            }
        };
        git(run, &repository, &["check-ref-format", "--branch", &branch])?;
        let base_branch = target_branch(run, &repository, &spec.base);
        let detached = source_detached(run, &repository, &spec.base);
        if spec.checkpoint.is_none()
            && run.require_shared_root
            && let Some(target) = &base_branch
            && let Some(address) = &spec.repository
        {
            // Read at the address the Station keeps, outside the checkout, whose configuration a
            // Run can write.
            let clean = CleanRemote::open(run, &repository, address)?;
            let checks = Checks {
                shared_root: true,
                ancestry: None,
            };
            let exec = |args: &[&str]| clean.git(args);
            publish_checks(&exec, "origin", target, &commit, &branch, &checks)?;
        }

        let path = root
            .join("safe-houses")
            .join(path_segment(&spec.operation_id))
            .join(path_segment(&spec.mission_id));
        // Forget worktrees whose directory is gone, so their branches can be used again.
        git(run, &repository, &["worktree", "prune"])?;
        if path.exists() {
            if let Some(house) = Self::adopt(
                run,
                &repository,
                &path,
                &commit,
                base_branch.clone(),
                detached,
            )? {
                return Ok(house);
            }
            if !was_worktree_of(run, &repository, &path)? {
                return Err(format!(
                    "safe-house path {} already exists and is not a worktree of {}",
                    path.display(),
                    repository.display()
                ));
            }
            set_aside(&path)?;
        }
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).map_err(|error| fail(parent, error))?;
        }
        let branch = free_branch(run, &repository, branch, (&spec.branch, &spec.mission_id))?;
        let exists = branch_exists(run, &repository, &branch);
        let target = path.to_string_lossy();
        // A branch an earlier run of this Mission left behind carries on from where it was.
        let args: Vec<&str> = if exists {
            vec!["worktree", "add", target.as_ref(), &branch]
        } else {
            vec!["worktree", "add", "-b", &branch, target.as_ref(), &commit]
        };
        git(run, &repository, &args)?;
        let base = if exists {
            git(run, &path, &["merge-base", "HEAD", &commit])
                .map(|base| base.trim().to_owned())
                .unwrap_or(base)
        } else {
            base
        };
        Ok(Self {
            repository,
            path,
            branch: Some(branch),
            base,
            target: base_branch,
            isolated: true,
            cloned: false,
            detached,
            git_dir: None,
            run: *run,
        })
    }

    /// Takes over the worktree an earlier run of this Mission left at `path` when Git still
    /// has it registered on a branch; `None` when it is anything else.
    fn adopt(
        run: &Runner,
        repository: &Path,
        path: &Path,
        commit: &str,
        target: Option<String>,
        detached: bool,
    ) -> Result<Option<Self>, Failure> {
        let path = git_path(path.canonicalize().map_err(|error| fail(path, error))?);
        if !registered(run, repository, &path)? {
            return Ok(None);
        }
        let Ok(branch) = git(run, &path, &["symbolic-ref", "--short", "HEAD"]) else {
            return Ok(None);
        };
        let base = git(run, &path, &["merge-base", "HEAD", commit])
            .map(|base| base.trim().to_owned())
            .unwrap_or_else(|_| commit.to_owned());
        Ok(Some(Self {
            repository: repository.to_owned(),
            path,
            branch: Some(branch.trim().to_owned()),
            base,
            target,
            isolated: true,
            cloned: false,
            detached,
            git_dir: None,
            run: *run,
        }))
    }

    /// Saves the work so far as one commit on top of `HEAD`, holding the uncommitted changes
    /// too, and pushes it to the safe house's branch on `spec.remote`. The worktree, its
    /// index and `HEAD` are left as they are: the Agent keeps working undisturbed. With
    /// `spec.branch` the work is committed in place and pushed there instead ([`Self::save`]).
    pub(crate) fn checkpoint(&self, spec: &CheckpointSpec) -> Result<SafeHouseCheckpoint, Failure> {
        if let Some(branch) = &spec.branch {
            return self.save(spec, branch);
        }
        let branch = self
            .branch
            .as_ref()
            .ok_or("a safe house in place has no branch of its own to save to")?;
        let head = resolve(&self.run, &self.path, "HEAD")?;
        let tree = {
            // A private index, so the Agent's own staging area is untouched.
            let index = PrivateIndex::new();
            let env = [("GIT_INDEX_FILE", index.0.to_string_lossy().into_owned())];
            git_with(&self.run, &self.path, &["read-tree", "HEAD"], &env)?;
            git_with(&self.run, &self.path, &["add", "--all"], &env)?;
            git_with(&self.run, &self.path, &["write-tree"], &env)?
                .trim()
                .to_owned()
        };
        let head_tree = git(&self.run, &self.path, &["rev-parse", "HEAD^{tree}"])?
            .trim()
            .to_owned();
        let commit = if tree == head_tree {
            head
        } else {
            let mut env = Vec::new();
            if let (Some(name), Some(email)) = (&spec.author_name, &spec.author_email) {
                for (key, value) in [
                    ("GIT_AUTHOR_NAME", name),
                    ("GIT_AUTHOR_EMAIL", email),
                    ("GIT_COMMITTER_NAME", name),
                    ("GIT_COMMITTER_EMAIL", email),
                ] {
                    env.push((key, value.clone()));
                }
            }
            git_with(
                &self.run,
                &self.path,
                &["commit-tree", &tree, "-p", &head, "-m", &spec.message],
                &env,
            )?
            .trim()
            .to_owned()
        };
        // Checked and pushed from a clean repository that only borrows this copy's objects, so
        // nothing in the copy's own configuration or hooks is read.
        let clean = CleanRemote::open(&self.run, &self.path, &spec.remote)?;
        clean.git(&["check-ref-format", &format!("refs/heads/{branch}")])?;
        if self.target.as_deref() == Some(branch.as_str()) {
            return Err(format!(
                "the checkpoint branch {branch} is the branch the work is based on; \
                 a checkpoint is forced only onto its own branch"
            ));
        }
        if let Some(target) = &self.target
            && let Some(checks) =
                self.publish_checks(&|args| git(&self.run, &self.path, args), "origin", target)
        {
            let exec = |args: &[&str]| clean.git(args);
            publish_checks(&exec, "origin", target, &commit, branch, &checks)?;
        }
        // Each checkpoint replaces the last on the branch; it holds everything the last did.
        let refspec = format!("{commit}:refs/heads/{branch}");
        clean.git(&[
            "push",
            "--quiet",
            "--force",
            "--no-verify",
            "--no-recurse-submodules",
            "origin",
            &refspec,
        ])?;
        Ok(SafeHouseCheckpoint {
            remote: spec.remote.clone(),
            branch: branch.clone(),
            commit,
            base: Some(self.base.clone()),
        })
    }

    /// What a push of this work onto `branch` of `remote` is checked for, or `None` when nothing
    /// is. Whether its base was ever on that branch is read from the remote-tracking refs of this
    /// repository through `exec`, which asks no remote; a fetch may move them, so it is asked
    /// first.
    pub(crate) fn publish_checks(
        &self,
        exec: &dyn Fn(&[&str]) -> Result<String, Failure>,
        remote: &str,
        branch: &str,
    ) -> Option<Checks<'_>> {
        (self.run.require_shared_root || self.run.require_ancestry).then(|| Checks {
            shared_root: self.run.require_shared_root,
            ancestry: (self.run.require_ancestry && !self.base.is_empty()).then(|| Ancestry {
                base: self.base.as_str(),
                published: was_published(exec, remote, branch, &self.base),
            }),
        })
    }

    fn reopen(
        spec: &SafeHouseSpec,
        report: &SafeHouseReport,
        run: &Runner,
    ) -> Result<Self, Failure> {
        if !report.kept {
            return Err("safe-house report is not active".to_owned());
        }
        let (Some(branch), Some(base)) = (&report.branch, &report.base) else {
            return Err("safe-house report has no branch or base".to_owned());
        };
        let repository = checkout(run, &spec.source)?;
        let path = git_path(
            Path::new(&report.path)
                .canonicalize()
                .map_err(|error| fail(Path::new(&report.path), error))?,
        );
        if !path.is_dir() {
            return Err("safe-house worktree is not a directory".to_owned());
        }
        let top = PathBuf::from(git(run, &path, &["rev-parse", "--show-toplevel"])?.trim())
            .canonicalize()
            .map_err(|error| format!("safe-house worktree root: {error}"))?;
        if git_path(top) != path {
            return Err("safe-house report path does not match its Git worktree".to_owned());
        }
        let worktrees = git(run, &repository, &["worktree", "list", "--porcelain"])?;
        let registered = worktrees.lines().any(|line| {
            line.strip_prefix("worktree ")
                .and_then(|value| Path::new(value).canonicalize().ok())
                .is_some_and(|value| git_path(value) == path)
        });
        if !registered {
            return Err("safe-house is not registered with the Operation repository".to_owned());
        }
        let current = git(run, &path, &["symbolic-ref", "--short", "HEAD"])?;
        if current.trim() != branch {
            return Err("safe-house branch does not match its Mission report".to_owned());
        }
        verify_base(run, &path, base)?;
        let detached = source_detached(run, &repository, &spec.base);
        Ok(Self {
            target: target_branch(run, &repository, &spec.base),
            repository,
            path,
            branch: Some(branch.clone()),
            base: base.clone(),
            isolated: true,
            cloned: false,
            detached,
            git_dir: None,
            run: *run,
        })
    }

    /// Works in the source checkout itself. The base is the commit checked out now, or the
    /// one a re-attached report recorded.
    fn in_place(
        spec: &SafeHouseSpec,
        reopen: Option<&SafeHouseReport>,
        run: &Runner,
    ) -> Result<Self, Failure> {
        let path = checkout(run, &spec.source)?;
        let base = match reopen.and_then(|report| report.base.as_deref()) {
            Some(base) => {
                verify_base(run, &path, base)?;
                base.to_owned()
            }
            None => git(run, &path, &["rev-parse", "--verify", "HEAD^{commit}"])?
                .trim()
                .to_owned(),
        };
        let detached = source_detached(run, &path, "HEAD");
        Ok(Self {
            target: target_branch(run, &path, &spec.base),
            repository: path.clone(),
            path,
            branch: None,
            base,
            isolated: false,
            cloned: false,
            detached,
            git_dir: None,
            run: *run,
        })
    }

    /// Removes an untouched worktree; retains it when there are commits or changes.
    pub(crate) fn finish(&self) -> Result<SafeHouseReport, Failure> {
        if !self.path.exists() {
            return Ok(self.report(false, Vec::new()));
        }
        if self.cloned {
            return self.finish_clone();
        }
        let commits = self.summaries()?;
        if !self.isolated {
            return Ok(self.report(true, commits));
        }
        let dirty = !git(&self.run, &self.path, &["status", "--porcelain"])?
            .trim()
            .is_empty();
        if !commits.is_empty() || dirty {
            return Ok(self.report(true, commits));
        }
        git(
            &self.run,
            &self.repository,
            &[
                "worktree",
                "remove",
                "--force",
                self.path.to_string_lossy().as_ref(),
            ],
        )?;
        if let Some(branch) = &self.branch {
            let _ = git(&self.run, &self.repository, &["branch", "-D", branch]);
        }
        Ok(self.report(false, Vec::new()))
    }

    /// What of the work exists only here, judged against the live remotes: each configured
    /// remote is fetched with `--prune` first, so a stale or locally written remote-tracking
    /// ref never makes work read as exported, and a remote that cannot be reached fails the
    /// call. Untracked files count whatever `status.showUntrackedFiles` says; ignored files
    /// are listed for the caller to judge. Submodules and Git LFS objects are not looked
    /// into: their presence is listed as unexported work.
    pub(crate) fn exports(&self) -> Result<SafeHouseExports, Failure> {
        if !self.path.exists() {
            return Ok(SafeHouseExports::default());
        }
        let remotes: Vec<String> = self
            .here(&["remote"])?
            .lines()
            .map(str::trim)
            .filter(|remote| !remote.is_empty())
            .map(str::to_owned)
            .collect();
        for remote in &remotes {
            self.here(&["fetch", "--prune", "--quiet", "--no-tags", "--", remote])?;
        }
        let range = self.since_base();
        let mut args = vec!["log".to_owned(), "--format=%h %s".to_owned(), range];
        if !remotes.is_empty() {
            args.push("--not".to_owned());
            args.extend(remotes.iter().map(|remote| format!("--remotes={remote}/*")));
        }
        let args: Vec<&str> = args.iter().map(String::as_str).collect();
        let mut unexported: Vec<String> = self.here(&args)?.lines().map(str::to_owned).collect();
        if self.path.join(".gitmodules").exists() {
            unexported.push("submodules: their own work is not checked".to_owned());
        }
        if fs::read_to_string(self.path.join(".gitattributes"))
            .is_ok_and(|attributes| attributes.contains("filter=lfs"))
        {
            unexported.push("Git LFS objects: whether they were pushed is not checked".to_owned());
        }
        let dirty = !self
            .here(&[
                "status",
                "--porcelain",
                "--untracked-files=all",
                "--ignore-submodules=none",
            ])?
            .trim()
            .is_empty();
        // Ignored directories are listed whole, not file by file.
        let ignored = self
            .here(&[
                "status",
                "--porcelain",
                "--untracked-files=normal",
                "--ignored=traditional",
            ])?
            .lines()
            .filter_map(|line| line.strip_prefix("!! "))
            .map(|path| path.trim_matches('"').trim_end_matches('/').to_owned())
            .collect();
        Ok(SafeHouseExports {
            unexported,
            dirty,
            ignored,
        })
    }

    /// Removes the worktree and its branch whatever they hold. Working in place is never
    /// removed.
    pub(crate) fn discard(&self) -> Result<(), Failure> {
        if !self.isolated {
            return Err("a safe house in the Operation's own checkout is never removed".to_owned());
        }
        if self.cloned {
            return self.remove_clone();
        }
        if self.path.exists() {
            git(
                &self.run,
                &self.repository,
                &[
                    "worktree",
                    "remove",
                    "--force",
                    "--force",
                    self.path.to_string_lossy().as_ref(),
                ],
            )?;
        }
        if let Some(branch) = &self.branch
            && !git(&self.run, &self.repository, &["branch", "--list", branch])?
                .trim()
                .is_empty()
        {
            git(&self.run, &self.repository, &["branch", "-D", branch])?;
        }
        Ok(())
    }

    /// Runs `git args` for this safe house: in its directory, or, for a clone, as
    /// [`crate::clone::Repo`] runs it.
    pub(crate) fn here(&self, args: &[&str]) -> Result<String, Failure> {
        match &self.git_dir {
            Some(git_dir) => crate::clone::Repo::new(git_dir, &self.path, self.run).run(args, &[]),
            None => git(&self.run, &self.path, args),
        }
    }

    /// The commits since the base, as a `git log` range: every commit of `HEAD` for a clone
    /// of an empty repository.
    pub(crate) fn since_base(&self) -> String {
        if self.base.is_empty() {
            "HEAD".to_owned()
        } else {
            format!("{}..HEAD", self.base)
        }
    }

    /// One-line summaries of the commits made since the base, newest first.
    pub(crate) fn summaries(&self) -> Result<Vec<String>, Failure> {
        if self.base.is_empty()
            && self
                .here(&["rev-parse", "--verify", "HEAD^{commit}"])
                .is_err()
        {
            return Ok(Vec::new());
        }
        let output = self.here(&["log", "--format=%h %s", &self.since_base()])?;
        Ok(output.lines().map(str::to_owned).collect())
    }

    /// The working tree against the base, what is uncommitted included, then the names of new
    /// files nothing tracks; cut to `bytes` on a character boundary.
    pub(crate) fn diff(&self, bytes: usize) -> Result<SafeHouseDiff, Failure> {
        let base = if self.base.is_empty() {
            "HEAD"
        } else {
            self.base.as_str()
        };
        let mut text =
            self.here(&["diff", "--no-color", "--no-ext-diff", "--no-textconv", base])?;
        let untracked = self.here(&["ls-files", "--others", "--exclude-standard"])?;
        if !untracked.trim().is_empty() {
            text.push_str("\nNew files, not committed:\n");
            text.push_str(&untracked);
        }
        let cut = text.len() > bytes;
        if cut {
            let mut end = bytes;
            while !text.is_char_boundary(end) {
                end -= 1;
            }
            text.truncate(end);
        }
        Ok(SafeHouseDiff { text, cut })
    }

    /// Full commit identity and messages since the base, newest first.
    pub(crate) fn changes(&self) -> Result<Vec<Change>, Failure> {
        if self.base.is_empty()
            && self
                .here(&["rev-parse", "--verify", "HEAD^{commit}"])
                .is_err()
        {
            return Ok(Vec::new());
        }
        let format = "%H%x1f%an <%ae>%x1f%cn <%ce>%x1f%B%x1e";
        let format_arg = format!("--format={format}");
        let range = self.since_base();
        let output = self.here(&["log", &format_arg, &range])?;
        Ok(output
            .split('\u{1e}')
            .filter_map(|record| {
                let fields = record
                    .trim_matches('\n')
                    .split('\u{1f}')
                    .collect::<Vec<_>>();
                let [id, author, committer, message] = fields.as_slice() else {
                    return None;
                };
                Some(Change {
                    id: (*id).to_owned(),
                    author: (*author).to_owned(),
                    committer: (*committer).to_owned(),
                    message: (*message).to_owned(),
                })
            })
            .collect())
    }

    fn report(&self, kept: bool, changes: Vec<String>) -> SafeHouseReport {
        SafeHouseReport {
            path: self.path.to_string_lossy().into_owned(),
            branch: self.branch.clone(),
            base: Some(self.base.clone()),
            kept,
            changes,
        }
    }
}

/// The commit `revision` names in `cwd`.
pub(crate) fn resolve(run: &Runner, cwd: &Path, revision: &str) -> Result<String, Failure> {
    let commit = git(
        run,
        cwd,
        &["rev-parse", "--verify", &format!("{revision}^{{commit}}")],
    )?
    .trim()
    .to_owned();
    if commit.is_empty() {
        return Err(format!("Git did not resolve {revision:?}"));
    }
    Ok(commit)
}

/// Where a safe house that continues `checkpoint` starts: its branch, the commit to check
/// out, and the base its changes are counted from. The checkpoint's branch is fetched from
/// its remote; its recorded commit is used when present, else the branch's newest one.
fn resume_point(
    run: &Runner,
    repository: &Path,
    checkpoint: &SafeHouseCheckpoint,
) -> Result<(String, String, String), Failure> {
    git(
        run,
        repository,
        &["check-ref-format", "--branch", &checkpoint.branch],
    )?;
    let tip = CleanRemote::open(run, repository, &checkpoint.remote)?
        .fetch_into_objects(&checkpoint.branch)?;
    let commit =
        resolve(run, repository, &checkpoint.commit).or_else(|_| resolve(run, repository, &tip))?;
    let base = checkpoint
        .base
        .as_deref()
        .filter(|base| {
            git(
                run,
                repository,
                &["merge-base", "--is-ancestor", base, &commit],
            )
            .is_ok()
        })
        .map_or_else(|| commit.clone(), str::to_owned);
    Ok((checkpoint.branch.clone(), commit, base))
}

/// Whether Git lists `path` as a worktree of `repository`.
fn registered(run: &Runner, repository: &Path, path: &Path) -> Result<bool, Failure> {
    let worktrees = git(run, repository, &["worktree", "list", "--porcelain"])?;
    Ok(worktrees.lines().any(|line| {
        line.strip_prefix("worktree ")
            .and_then(|value| Path::new(value).canonicalize().ok())
            .is_some_and(|value| git_path(value) == path)
    }))
}

/// Whether `base` is `HEAD` and `repository`'s `HEAD` is on no branch: the work then starts from
/// a bare commit, so there is no branch to compare it with or to publish to.
fn source_detached(run: &Runner, repository: &Path, base: &str) -> bool {
    base == "HEAD"
        && git(run, repository, &["symbolic-ref", "--quiet", "HEAD"]).is_err()
        && git(
            run,
            repository,
            &["rev-parse", "--verify", "--quiet", "HEAD"],
        )
        .is_ok()
}

/// The branch `base` names in `repository`: the branch itself, or the one `HEAD` is on.
fn target_branch(run: &Runner, repository: &Path, base: &str) -> Option<String> {
    if branch_exists(run, repository, base) {
        return Some(base.to_owned());
    }
    if base == "HEAD" {
        let head = git(run, repository, &["symbolic-ref", "--short", "HEAD"]).ok()?;
        return Some(head.trim().to_owned());
    }
    None
}

/// Refuses `tip` when it shares no commit with `target`: the work descends from a root the
/// branch no longer has, as after a history reset. The error is empty for that case, so the
/// caller words it; any other failure is Git's own.
fn shares_root(
    exec: &dyn Fn(&[&str]) -> Result<String, Failure>,
    tip: &str,
    target: &str,
) -> Result<(), Failure> {
    let resolves = |revision: &str| {
        exec(&[
            "rev-parse",
            "--verify",
            "--quiet",
            &format!("{revision}^{{commit}}"),
        ])
        .is_ok()
    };
    match exec(&["merge-base", tip, target]) {
        Ok(base) if !base.trim().is_empty() => Ok(()),
        // Exit 1 with no output is "no common ancestor".
        Err(error) if !(resolves(tip) && resolves(target)) => Err(error),
        _ => Err(String::new()),
    }
}

/// What a push of work is checked for before it goes out.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Checks<'a> {
    /// The work must share a commit with the target branch.
    pub(crate) shared_root: bool,
    /// The commit the work started from, when the work must still descend from it and the
    /// target branch must not have been rewritten since.
    pub(crate) ancestry: Option<Ancestry<'a>>,
}

/// The commit work started from, for [`Checks`].
#[derive(Debug, Clone, Copy)]
pub(crate) struct Ancestry<'a> {
    pub(crate) base: &'a str,
    /// Whether it was once on the target branch of the remote ([`was_published`]).
    pub(crate) published: bool,
}

/// Fetches `branch` of `remote` and checks `tip` against it as `checks` says. A branch the
/// remote does not have, a remote that cannot be reached and a shallow history, which cannot
/// show a common root or an ancestor, are not refusals. `label` names the work in the refusal.
pub(crate) fn publish_checks(
    exec: &dyn Fn(&[&str]) -> Result<String, Failure>,
    remote: &str,
    branch: &str,
    tip: &str,
    label: &str,
    checks: &Checks<'_>,
) -> Result<(), Failure> {
    let head = format!("refs/heads/{branch}");
    if exec(&["fetch", "--quiet", "--no-tags", remote, &head]).is_err() {
        return Ok(());
    }
    let Ok(target) = exec(&["rev-parse", "--verify", "FETCH_HEAD^{commit}"]) else {
        return Ok(());
    };
    let target = target.trim();
    let shallow =
        exec(&["rev-parse", "--is-shallow-repository"]).is_ok_and(|out| out.trim() == "true");
    if shallow {
        return Ok(());
    }
    if checks.shared_root {
        shares_root(exec, tip, target).map_err(|error| {
            if !error.is_empty() {
                return error;
            }
            format!(
                "{label} shares no history with {remote}/{branch}: its base predates the current \
                 root; start the Mission again from the current {branch} (or set \
                 `require_shared_root = false` to push it anyway)"
            )
        })?;
    }
    if let Some(Ancestry { base, published }) = checks.ancestry {
        keeps_ancestry(
            exec,
            base,
            published,
            tip,
            target,
            &Names {
                label,
                remote,
                branch,
            },
        )?;
    }
    Ok(())
}

/// What the refusals of [`keeps_ancestry`] call the work and its target.
struct Names<'a> {
    label: &'a str,
    remote: &'a str,
    branch: &'a str,
}

/// Whether `ancestor` is an ancestor of `descendant`; `None` when either is not a commit here,
/// which a caller reads as "cannot tell".
fn is_ancestor(
    exec: &dyn Fn(&[&str]) -> Result<String, Failure>,
    ancestor: &str,
    descendant: &str,
) -> Option<bool> {
    let resolves = |revision: &str| {
        exec(&[
            "rev-parse",
            "--verify",
            "--quiet",
            &format!("{revision}^{{commit}}"),
        ])
        .is_ok()
    };
    if !(resolves(ancestor) && resolves(descendant)) {
        return None;
    }
    Some(exec(&["merge-base", "--is-ancestor", ancestor, descendant]).is_ok())
}

/// Whether `base` was once on `remote`'s `branch`, as far as this repository knows: it is on
/// the remote-tracking ref of that branch, or in the log of that ref.
fn was_published(
    exec: &dyn Fn(&[&str]) -> Result<String, Failure>,
    remote: &str,
    branch: &str,
    base: &str,
) -> bool {
    let tracking = format!("refs/remotes/{remote}/{branch}");
    let held = exec(&[
        "for-each-ref",
        "--contains",
        base,
        "--format=%(refname)",
        &tracking,
    ])
    .is_ok_and(|refs| !refs.trim().is_empty());
    if held {
        return true;
    }
    let Ok(full) = exec(&[
        "rev-parse",
        "--verify",
        "--quiet",
        &format!("{base}^{{commit}}"),
    ]) else {
        return false;
    };
    exec(&["reflog", "show", "--format=%H", &tracking])
        .is_ok_and(|log| log.lines().any(|line| line.trim() == full.trim()))
}

/// One-line summaries of at most five commits of `from` that `not` lacks, for a refusal.
fn commits_of(exec: &dyn Fn(&[&str]) -> Result<String, Failure>, from: &str, not: &str) -> String {
    let log =
        exec(&["log", "--max-count=5", "--format=%h %s", from, "--not", not]).unwrap_or_default();
    let list: Vec<&str> = log
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .collect();
    if list.is_empty() {
        "none".to_owned()
    } else {
        list.join("; ")
    }
}

fn short(commit: &str) -> &str {
    commit.get(..10).unwrap_or(commit)
}

/// Refuses work whose history no longer descends from `base`, and work whose target branch
/// was rewritten since it began: `base` was on the remote's branch (`published`) and is no
/// longer in `target`, the branch's tip now. A `base` that was never pushed is not a rewrite,
/// whatever the branch did since.
fn keeps_ancestry(
    exec: &dyn Fn(&[&str]) -> Result<String, Failure>,
    base: &str,
    published: bool,
    tip: &str,
    target: &str,
    names: &Names<'_>,
) -> Result<(), Failure> {
    let Names {
        label,
        remote,
        branch,
    } = names;
    let relax = "set `allow_rewritten_base = true` on the Operation's workspace to push it anyway";
    if is_ancestor(exec, base, tip) == Some(false) {
        return Err(format!(
            "{label} no longer descends from where it started: its base {} is not an ancestor of \
             its tip {} (the history was rewritten or reset; commits of the base the tip lacks: \
             {}); {relax}",
            short(base),
            short(tip),
            commits_of(exec, base, tip)
        ));
    }
    if published && is_ancestor(exec, base, target) == Some(false) {
        return Err(format!(
            "{remote}/{branch} was rewritten after the work began: its base {} is no longer in \
             the branch, which is now at {} (commits only in the old history: {}); start the \
             Mission again from the current {branch}, or {relax}",
            short(base),
            short(target),
            commits_of(exec, base, target)
        ));
    }
    Ok(())
}

fn branch_exists(run: &Runner, repository: &Path, branch: &str) -> bool {
    git(
        run,
        repository,
        &[
            "rev-parse",
            "--verify",
            "--quiet",
            &format!("refs/heads/{branch}"),
        ],
    )
    .is_ok()
}

/// Whether a worktree of `repository` has `branch` checked out.
fn branch_in_use(run: &Runner, repository: &Path, branch: &str) -> Result<bool, Failure> {
    let wanted = format!("branch refs/heads/{branch}");
    let worktrees = git(run, repository, &["worktree", "list", "--porcelain"])?;
    Ok(worktrees.lines().any(|line| line.trim_end() == wanted))
}

/// `branch`, or when it would be shared (another worktree has it checked out, or the template has
/// no `{id}`, so every Mission expands it alike and a branch that exists is another's), the name
/// made the Mission's own.
fn free_branch(
    run: &Runner,
    repository: &Path,
    branch: String,
    (template, mission_id): (&str, &str),
) -> Result<String, Failure> {
    let shared = !template.contains("{id}") && branch_exists(run, repository, &branch);
    if !shared && !branch_in_use(run, repository, &branch)? {
        return Ok(branch);
    }
    let own = format!("{branch}-{}", path_segment(mission_id));
    git(run, repository, &["check-ref-format", "--branch", &own])?;
    Ok(own)
}

/// Whether `path` is a leftover worktree of `repository`: its `.git` file points into the
/// repository's own worktree records, though Git no longer lists it. Anything else at a
/// Mission's path is not this provider's to move.
fn was_worktree_of(run: &Runner, repository: &Path, path: &Path) -> Result<bool, Failure> {
    let Ok(pointer) = fs::read_to_string(path.join(".git")) else {
        return Ok(false);
    };
    let Some(target) = pointer.trim().strip_prefix("gitdir:") else {
        return Ok(false);
    };
    let common = git(
        run,
        repository,
        &["rev-parse", "--path-format=absolute", "--git-common-dir"],
    )?;
    let normal = |text: &str| text.trim().replace('\\', "/").to_lowercase();
    Ok(normal(target).starts_with(&format!("{}/worktrees/", normal(&common))))
}

/// Moves a directory that is not a worktree out of the way, keeping whatever it holds.
fn set_aside(path: &Path) -> Result<(), Failure> {
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |elapsed| elapsed.as_nanos());
    let mut aside = path.as_os_str().to_owned();
    aside.push(format!(".stale-{stamp}"));
    fs::rename(path, &aside).map_err(|error| fail(path, error))
}

/// A temporary index file, removed when dropped.
struct PrivateIndex(PathBuf);

impl PrivateIndex {
    fn new() -> Self {
        static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        let unique = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        Self(std::env::temp_dir().join(format!(
            "ai6-safehouse-{}-{unique}.index",
            std::process::id()
        )))
    }
}

impl Drop for PrivateIndex {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.0);
    }
}

/// A clean bare repository a remote is read and pushed from, whose only remote, `origin`, is an
/// address the Station keeps and whose objects are those of a checkout or a copy (borrowed through
/// `alternates`, so nothing is copied). No configuration, hook, remote or credential setting of
/// that checkout is read by what runs in it, since a Run can write them. It is removed when
/// dropped.
///
/// Git LFS and submodules are lost: no filter or hook runs, so LFS objects are not uploaded (only
/// their pointers are) and a submodule's commits are not pushed, only its link.
struct CleanRemote {
    /// Its own directory, with a name nobody can guess and no one else can write.
    dir: tempfile::TempDir,
    /// The repository `git` works in, named outright, and the protocols it may speak.
    env: Vec<(&'static str, String)>,
    /// The object directory it borrows from.
    objects: PathBuf,
    run: Runner,
}

impl CleanRemote {
    /// One over the objects of the repository at `of`, whose remote is `address`. A bare remote
    /// name, which the configuration of `of` would resolve, is refused.
    fn open(run: &Runner, of: &Path, address: &str) -> Result<Self, Failure> {
        if is_remote_name(address) {
            return Err(format!(
                "the checkpoint remote {address:?} is a name, which the copy's own configuration \
                 would resolve; the Station gives an address (the Operation's `repository`)"
            ));
        }
        if address.is_empty()
            || address.starts_with('-')
            || address.contains("::")
            || address.chars().any(|c| c.is_control() || c.is_whitespace())
        {
            return Err("the checkpoint remote is not an address Git is asked to read".to_owned());
        }
        let own = |what: &str| -> Result<PathBuf, Failure> {
            let path = git(
                run,
                of,
                &["rev-parse", "--path-format=absolute", "--git-path", what],
            )?;
            Ok(PathBuf::from(path.trim_end_matches(['\r', '\n'])))
        };
        let objects = own("objects")?;
        let format = git(run, of, &["rev-parse", "--show-object-format"])?;
        let dir = tempfile::Builder::new()
            .prefix("ai6-remote-")
            .tempdir()
            .map_err(|error| fail(&std::env::temp_dir(), error))?;
        let clean = Self {
            env: vec![
                ("GIT_DIR", dir.path().to_string_lossy().into_owned()),
                ("GIT_ALLOW_PROTOCOL", protocols_of(address)),
            ],
            dir,
            objects,
            run: *run,
        };
        clean.git(&[
            "init",
            "--bare",
            "--quiet",
            "--template=",
            &format!("--object-format={}", format.trim()),
        ])?;
        let info = clean.dir.path().join("objects").join("info");
        fs::create_dir_all(&info).map_err(|error| fail(&info, error))?;
        let file = info.join("alternates");
        fs::write(&file, format!("{}\n", clean.objects.to_string_lossy()))
            .map_err(|error| fail(&file, error))?;
        // A shallow checkout's history ends where this file says.
        let shallow = own("shallow")?;
        if shallow.is_file() {
            fs::copy(&shallow, clean.dir.path().join("shallow"))
                .map_err(|error| fail(&shallow, error))?;
        }
        clean.git(&["remote", "add", "origin", address])?;
        Ok(clean)
    }

    /// Runs `git args` in it. Nothing it starts outlives the command to tidy the repository.
    fn git(&self, args: &[&str]) -> Result<String, Failure> {
        let mut all = vec!["-c", "gc.auto=0", "-c", "maintenance.auto=false"];
        all.extend(args);
        git_with(&self.run, self.dir.path(), &all, &self.env)
    }

    /// Fetches `branch` of the remote into the borrowed object directory, and answers its commit.
    /// What was fetched goes there as files, so nothing the checkout's configuration names runs.
    fn fetch_into_objects(&self, branch: &str) -> Result<String, Failure> {
        self.git(&[
            "-c",
            "fetch.unpackLimit=1",
            "fetch",
            "--quiet",
            "--no-tags",
            "origin",
            &format!("refs/heads/{branch}"),
        ])?;
        let tip = self
            .git(&["rev-parse", "--verify", "FETCH_HEAD^{commit}"])?
            .trim()
            .to_owned();
        let (from, to) = (
            self.dir.path().join("objects").join("pack"),
            self.objects.join("pack"),
        );
        let mut packed = Vec::new();
        if from.is_dir() {
            for entry in fs::read_dir(&from).map_err(|error| fail(&from, error))? {
                packed.push(entry.map_err(|error| fail(&from, error))?.path());
            }
        }
        fs::create_dir_all(&to).map_err(|error| fail(&to, error))?;
        // Git finds a pack by its index, so an index goes only after what it describes.
        packed.sort_by_key(|path| path.extension().is_some_and(|kind| kind == "idx"));
        for path in packed {
            let Some(name) = path.file_name() else {
                continue;
            };
            let target = to.join(name);
            if target.exists() {
                continue;
            }
            let partial = to.join(format!(
                "tmp_ai6_{}_{}",
                std::process::id(),
                name.to_string_lossy()
            ));
            fs::copy(&path, &partial)
                .and_then(|_| fs::rename(&partial, &target))
                .map_err(|error| {
                    let _ = fs::remove_file(&partial);
                    fail(&target, error)
                })?;
        }
        Ok(tip)
    }
}

/// The protocols Git may speak for `address`: its own, when it is one Git speaks itself, and
/// `https` and `ssh`, which the Station user's own configuration may rewrite it to. A path is read
/// on this machine.
fn protocols_of(address: &str) -> String {
    match address.split_once("://").map(|(scheme, _)| scheme) {
        None => "file:https:ssh".to_owned(),
        Some(own @ ("file" | "git" | "http")) => format!("{own}:https:ssh"),
        Some(_) => "https:ssh".to_owned(),
    }
}

/// Whether `remote` is a bare remote name (`origin`) and no address: no separator, no scheme.
pub(crate) fn is_remote_name(remote: &str) -> bool {
    !remote.is_empty() && !remote.contains(['/', '\\', ':'])
}

/// The canonical top of the Git work tree at `source`.
fn checkout(run: &Runner, source: &str) -> Result<PathBuf, Failure> {
    let source = Path::new(source);
    let repository = git_path(source.canonicalize().map_err(|error| fail(source, error))?);
    let inside = git(run, &repository, &["rev-parse", "--is-inside-work-tree"])?;
    if inside.trim() != "true" {
        return Err(format!("{} is not a Git checkout", repository.display()));
    }
    Ok(repository)
}

fn verify_base(run: &Runner, path: &Path, base: &str) -> Result<(), Failure> {
    let resolved = git(
        run,
        path,
        &["rev-parse", "--verify", &format!("{base}^{{commit}}")],
    )?;
    if resolved.trim() != base {
        return Err("safe-house base commit does not match its Mission report".to_owned());
    }
    git(run, path, &["merge-base", "--is-ancestor", base, "HEAD"])?;
    Ok(())
}

/// Fills `{id}`, `{slug}` and `{operation}` and removes characters Git rejects in refs.
pub(crate) fn branch_name(
    template: &str,
    mission_id: &str,
    title: &str,
    operation: &str,
) -> String {
    let slug = slug(title);
    let expanded = template
        .replace("{id}", mission_id)
        .replace("{slug}", &slug)
        .replace("{operation}", operation);
    let mut safe = String::with_capacity(expanded.len());
    let mut previous_dash = false;
    for character in expanded.chars() {
        if character.is_ascii_alphanumeric() || matches!(character, '.' | '_' | '/' | '-') {
            safe.push(character);
            previous_dash = false;
        } else if !previous_dash {
            safe.push('-');
            previous_dash = true;
        }
    }
    let safe = safe.replace("..", ".");
    let safe = safe.trim_matches(['-', '.', '/']).to_owned();
    if safe.is_empty() {
        "mission".to_owned()
    } else {
        safe
    }
}

fn slug(title: &str) -> String {
    let mut slug = String::new();
    let mut previous_dash = true;
    for character in title.chars().flat_map(char::to_lowercase) {
        if character.is_ascii_alphanumeric() {
            slug.push(character);
            previous_dash = false;
        } else if !previous_dash {
            slug.push('-');
            previous_dash = true;
        }
        if slug.len() >= 40 {
            break;
        }
    }
    let slug = slug.trim_matches('-').to_owned();
    if slug.is_empty() {
        "mission".to_owned()
    } else {
        slug
    }
}

/// A directory name for `value`: safe characters plus a hash, so distinct IDs never collide.
fn path_segment(value: &str) -> String {
    let mut segment = String::new();
    for character in value.chars() {
        let safe = if character.is_ascii_alphanumeric() || matches!(character, '-' | '_') {
            character
        } else {
            '-'
        };
        if segment.len() + safe.len_utf8() > 72 {
            break;
        }
        segment.push(safe);
    }
    let segment = segment.trim_matches('-');
    let stem = if segment.is_empty() { "id" } else { segment };
    let hash = value.bytes().fold(0xcbf29ce484222325_u64, |hash, byte| {
        (hash ^ u64::from(byte)).wrapping_mul(0x100000001b3)
    });
    format!("{stem}-{hash:016x}")
}

pub(crate) fn git(run: &Runner, cwd: &Path, args: &[&str]) -> Result<String, Failure> {
    git_with(run, cwd, args, &[])
}

pub(crate) fn git_with(
    run: &Runner,
    cwd: &Path,
    args: &[&str],
    env: &[(&str, String)],
) -> Result<String, Failure> {
    git_input(run, cwd, args, env, None)
}

/// How long a Git command may run, and how large the directories it fills may grow.
pub(crate) struct Limits {
    /// Past it the command is killed.
    pub(crate) timeout: Duration,
    /// How often the watched directories are measured.
    pub(crate) measure_every: Duration,
    /// The command is killed once these directories hold more than `max_bytes` together.
    pub(crate) charge: Vec<PathBuf>,
    pub(crate) max_bytes: Option<u64>,
}

/// The bytes of the files under `paths`, never following a link.
pub(crate) fn tree_bytes(paths: &[PathBuf]) -> u64 {
    fn walk(path: &Path) -> u64 {
        let Ok(metadata) = fs::symlink_metadata(path) else {
            return 0;
        };
        if metadata.is_dir() {
            fs::read_dir(path)
                .into_iter()
                .flatten()
                .flatten()
                .map(|entry| walk(&entry.path()))
                .sum()
        } else {
            metadata.len()
        }
    }
    paths.iter().map(|path| walk(path)).sum()
}

/// The settings every command in a checkout or a copy runs with: a Run can write the hooks and the
/// configuration there, and the command runs as the Station's user, so no hook and no filesystem
/// monitor they name is started. Nothing can be under `/dev/null`, so no hook is found there.
const NOTHING_RUN: [&str; 4] = [
    "-c",
    "core.hooksPath=/dev/null",
    "-c",
    "core.fsmonitor=false",
];

/// [`git_with`], with `input` written to the command's standard input.
pub(crate) fn git_input(
    run: &Runner,
    cwd: &Path,
    args: &[&str],
    env: &[(&str, String)],
    input: Option<&[u8]>,
) -> Result<String, Failure> {
    let all: Vec<&str> = NOTHING_RUN.iter().chain(args).copied().collect();
    git_limited(cwd, &all, env, input, &run.limits())
}

/// [`git_input`] within `limits`.
pub(crate) fn git_limited(
    cwd: &Path,
    args: &[&str],
    env: &[(&str, String)],
    input: Option<&[u8]>,
    limits: &Limits,
) -> Result<String, Failure> {
    // The subcommand, past the global options (`-c key=value`, `--git-dir=...`).
    let name = args
        .iter()
        .enumerate()
        .find(|(index, arg)| !arg.starts_with('-') && (*index == 0 || args[index - 1] != "-c"))
        .map_or("command", |(_, arg)| *arg);
    let mut child = Command::new("git")
        .arg("-C")
        .arg(cwd)
        .args(args)
        .envs(env.iter().map(|(key, value)| (*key, value.as_str())))
        .env("GIT_TERMINAL_PROMPT", "0")
        .stdin(if input.is_some() {
            Stdio::piped()
        } else {
            Stdio::null()
        })
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|error| format!("git {name}: {error}"))?;
    if let (Some(input), Some(mut stdin)) = (input, child.stdin.take()) {
        let input = input.to_vec();
        thread::spawn(move || {
            use std::io::Write;
            let _ = stdin.write_all(&input);
        });
    }
    let stdout_pipe = child
        .stdout
        .take()
        .ok_or("git stdout pipe was unavailable")?;
    let stderr_pipe = child
        .stderr
        .take()
        .ok_or("git stderr pipe was unavailable")?;
    let stdout_reader = thread::spawn(move || read_pipe(stdout_pipe));
    let stderr_reader = thread::spawn(move || read_pipe(stderr_pipe));
    let deadline = Instant::now() + limits.timeout;
    let mut measured = Instant::now();
    let status = loop {
        let over = limits
            .max_bytes
            .filter(|_| measured.elapsed() >= limits.measure_every)
            .and_then(|max| {
                measured = Instant::now();
                let bytes = tree_bytes(&limits.charge);
                (bytes > max).then_some(max)
            });
        let stopped = match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) if over.is_none() && Instant::now() < deadline => {
                thread::sleep(Duration::from_millis(10));
                continue;
            }
            Ok(None) => match over {
                Some(max) => format!("git {name} was stopped: it wrote more than {max} bytes"),
                None => format!(
                    "git {name} timed out after {} seconds",
                    limits.timeout.as_secs()
                ),
            },
            Err(error) => format!("git {name}: {error}"),
        };
        let _ = child.kill();
        let _ = child.wait();
        // Not joined: a process Git started may still hold the pipes open, and its readers end
        // when it does.
        drop((stdout_reader, stderr_reader));
        return Err(stopped);
    };
    // One that finished between two measurements is measured once more.
    if let Some(max) = limits.max_bytes
        && tree_bytes(&limits.charge) > max
    {
        return Err(format!(
            "git {name} was stopped: it wrote more than {max} bytes"
        ));
    }
    let stdout = stdout_reader
        .join()
        .map_err(|_| "git stdout reader panicked".to_owned())?
        .map_err(|error| format!("git stdout: {error}"))?;
    let stderr = stderr_reader
        .join()
        .map_err(|_| "git stderr reader panicked".to_owned())?
        .map_err(|error| format!("git stderr: {error}"))?;
    if !status.success() {
        let stderr = String::from_utf8_lossy(&stderr).trim().to_owned();
        return Err(format!("git {name} failed in {}: {stderr}", cwd.display()));
    }
    Ok(String::from_utf8_lossy(&stdout).into_owned())
}

fn read_pipe(mut pipe: impl Read) -> std::io::Result<Vec<u8>> {
    let mut output = Vec::new();
    pipe.read_to_end(&mut output)?;
    Ok(output)
}

pub(crate) fn fail(path: &Path, error: std::io::Error) -> Failure {
    format!("{}: {error}", path.display())
}

/// Drops the verbatim prefix `canonicalize` adds on Windows, which Git does not accept.
pub(crate) fn git_path(path: PathBuf) -> PathBuf {
    #[cfg(windows)]
    {
        let text = path.to_string_lossy();
        if let Some(unc) = text.strip_prefix(r"\\?\UNC\") {
            return PathBuf::from(format!(r"\\{unc}"));
        }
        if let Some(path) = text.strip_prefix(r"\\?\") {
            return PathBuf::from(path);
        }
    }
    path
}

#[cfg(test)]
mod tests {
    use super::*;

    fn open(spec: &SafeHouseSpec) -> Result<Worktree, Failure> {
        Worktree::open(spec, Runner::default())
    }

    fn git(cwd: &Path, args: &[&str]) -> Result<String, Failure> {
        super::git(&Runner::default(), cwd, args)
    }

    fn resolve(cwd: &Path, revision: &str) -> Result<String, Failure> {
        super::resolve(&Runner::default(), cwd, revision)
    }
    use std::sync::atomic::{AtomicUsize, Ordering};

    static NEXT_ID: AtomicUsize = AtomicUsize::new(0);

    struct Temp(PathBuf);

    impl Temp {
        fn new() -> Self {
            let root = std::env::temp_dir().join(format!(
                "ai6-safehouse-git-{}-{}",
                std::process::id(),
                NEXT_ID.fetch_add(1, Ordering::Relaxed)
            ));
            fs::create_dir_all(&root).unwrap();
            Self(root)
        }

        fn git(&self, cwd: &Path, args: &[&str]) {
            git(cwd, args).unwrap();
        }

        fn repo(&self) -> PathBuf {
            let repo = self.0.join("repo");
            fs::create_dir_all(&repo).unwrap();
            self.git(&repo, &["init", "--quiet"]);
            self.git(&repo, &["config", "user.name", "AI6 Tests"]);
            self.git(&repo, &["config", "user.email", "ai6@example.invalid"]);
            fs::write(repo.join("seed.txt"), "seed\n").unwrap();
            self.git(&repo, &["add", "seed.txt"]);
            self.git(&repo, &["commit", "--quiet", "-m", "seed"]);
            repo
        }

        fn spec(&self, repo: &Path, mission: &str, branch: &str) -> SafeHouseSpec {
            SafeHouseSpec {
                operation_id: "G".to_owned(),
                mission_id: mission.to_owned(),
                title: "Inspect the service".to_owned(),
                source: repo.to_string_lossy().into_owned(),
                base: "HEAD".to_owned(),
                branch: branch.to_owned(),
                isolate: true,
                state_root: self.0.to_string_lossy().into_owned(),
                reopen: None,
                checkpoint: None,
                trial: None,
                clone: None,
                repository: None,
                allow_rewritten_base: false,
            }
        }
    }

    impl Drop for Temp {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn branch_templates_are_safe_git_refs() {
        assert_eq!(
            branch_name("{operation}/{id}-{slug}", "x..y", "Fix the build!", "G"),
            "G/x.y-fix-the-build"
        );
        assert_eq!(branch_name("{slug}", "1", "***", "G"), "mission");
    }

    #[test]
    fn untouched_worktree_and_branch_are_removed() {
        let temp = Temp::new();
        let repo = temp.repo();
        let house = open(&temp.spec(&repo, "mission-1", "{operation}/{id}-{slug}")).unwrap();
        assert!(house.path.join("seed.txt").exists());
        let report = house.finish().unwrap();
        assert!(!report.kept);
        assert!(!house.path.exists());
        let branch = house.branch.as_deref().unwrap();
        assert!(
            !git(&repo, &["branch", "--list", branch])
                .unwrap()
                .contains(branch)
        );
    }

    #[test]
    fn modified_worktree_is_kept_and_reported() {
        let temp = Temp::new();
        let repo = temp.repo();
        let house = open(&temp.spec(&repo, "mission-2", "{id}-{slug}")).unwrap();
        fs::write(house.path.join("work.txt"), "work\n").unwrap();
        let report = house.finish().unwrap();
        assert!(report.kept);
        assert!(house.path.exists());
        assert!(report.changes.is_empty());
    }

    #[test]
    fn committed_worktree_is_kept_with_its_commit_summary() {
        let temp = Temp::new();
        let repo = temp.repo();
        let house = open(&temp.spec(&repo, "mission-commit", "{id}-{slug}")).unwrap();
        fs::write(house.path.join("work.txt"), "work\n").unwrap();
        temp.git(&house.path, &["add", "work.txt"]);
        temp.git(&house.path, &["commit", "--quiet", "-m", "add work"]);
        let changes = house.changes().unwrap();
        assert_eq!(changes.len(), 1);
        assert_eq!(changes[0].author, "AI6 Tests <ai6@example.invalid>");
        assert_eq!(changes[0].committer, "AI6 Tests <ai6@example.invalid>");
        assert_eq!(changes[0].message.trim(), "add work");
        let report = house.finish().unwrap();
        assert!(report.kept);
        assert_eq!(report.changes.len(), 1);
        assert!(report.changes[0].ends_with(" add work"));
        assert!(house.path.exists());
    }

    #[test]
    fn exports_name_the_commits_no_remote_holds_and_discard_removes_them_all() {
        let temp = Temp::new();
        let repo = temp.repo();
        let remote = temp.0.join("remote.git");
        temp.git(&temp.0, &["init", "--quiet", "--bare", "remote.git"]);
        temp.git(
            &repo,
            &["remote", "add", "origin", remote.to_string_lossy().as_ref()],
        );
        let house = open(&temp.spec(&repo, "mission-export", "{id}-{slug}")).unwrap();
        assert_eq!(house.exports().unwrap(), SafeHouseExports::default());

        // A remote-tracking ref written locally, without the remote holding the commit, does not
        // make the work exported: the remote is asked.
        fs::write(house.path.join("forged.txt"), "forged\n").unwrap();
        temp.git(&house.path, &["add", "forged.txt"]);
        temp.git(&house.path, &["commit", "--quiet", "-m", "forged export"]);
        temp.git(
            &repo,
            &[
                "update-ref",
                "refs/remotes/origin/forged",
                &resolve(&house.path, "HEAD").unwrap(),
            ],
        );
        let exports = house.exports().unwrap();
        assert_eq!(exports.unexported.len(), 1, "{exports:?}");
        temp.git(&house.path, &["reset", "--quiet", "--hard", "HEAD~1"]);

        // Untracked files count even when status hides them; ignored ones are listed.
        temp.git(&house.path, &["config", "status.showUntrackedFiles", "no"]);
        fs::write(house.path.join(".gitignore"), ".env\ntarget/\n").unwrap();
        temp.git(&house.path, &["add", ".gitignore"]);
        temp.git(&house.path, &["commit", "--quiet", "-m", "ignore"]);
        temp.git(
            &house.path,
            &["push", "--quiet", "origin", "HEAD:refs/heads/ignore"],
        );
        fs::create_dir_all(house.path.join("target/debug")).unwrap();
        fs::write(house.path.join("target/debug/app"), "x").unwrap();
        fs::write(house.path.join(".env"), "TOKEN=x\n").unwrap();
        let exports = house.exports().unwrap();
        assert!(exports.unexported.is_empty(), "{exports:?}");
        assert!(!exports.dirty);
        assert_eq!(exports.ignored, [".env", "target"]);
        fs::write(house.path.join("loose.txt"), "loose\n").unwrap();
        assert!(house.exports().unwrap().dirty);
        fs::remove_file(house.path.join("loose.txt")).unwrap();
        fs::remove_file(house.path.join(".env")).unwrap();
        fs::remove_dir_all(house.path.join("target")).unwrap();
        fs::write(house.path.join(".gitattributes"), "*.bin filter=lfs\n").unwrap();
        assert!(
            house
                .exports()
                .unwrap()
                .unexported
                .iter()
                .any(|line| line.contains("LFS")),
            "LFS objects are not looked into"
        );
        fs::remove_file(house.path.join(".gitattributes")).unwrap();

        fs::write(house.path.join("work.txt"), "work\n").unwrap();
        temp.git(&house.path, &["add", "work.txt"]);
        temp.git(&house.path, &["commit", "--quiet", "-m", "add work"]);
        let exports = house.exports().unwrap();
        assert_eq!(exports.unexported.len(), 1, "{exports:?}");
        assert!(exports.unexported[0].ends_with(" add work"));
        assert!(!exports.dirty);

        let branch = house.branch.clone().unwrap();
        temp.git(&house.path, &["push", "--quiet", "origin", &branch]);
        assert!(house.exports().unwrap().is_exported(|_| false));
        fs::write(house.path.join("loose.txt"), "loose\n").unwrap();
        assert!(house.exports().unwrap().dirty);

        house.discard().unwrap();
        assert!(!house.path.exists());
        assert!(
            git(&repo, &["branch", "--list", &branch])
                .unwrap()
                .trim()
                .is_empty()
        );
        // Discarding what is already gone is a no-op; work in place is never discarded.
        house.discard().unwrap();
        let mut in_place = temp.spec(&repo, "mission-export-2", "{id}");
        in_place.isolate = false;
        assert!(open(&in_place).unwrap().discard().is_err());
        assert!(repo.join("seed.txt").exists());
    }

    #[test]
    fn refuses_to_put_safe_houses_inside_the_checkout_or_reuse_a_path() {
        let temp = Temp::new();
        let repo = temp.repo();
        let mut inside = temp.spec(&repo, "mission-3", "{id}-{slug}");
        inside.state_root = repo.join(".ai6-state").to_string_lossy().into_owned();
        assert!(open(&inside).is_err());
        let spec = temp.spec(&repo, "mission-3", "{id}-{slug}");
        let house = open(&spec).unwrap();
        // The Mission's own registered worktree is adopted, not refused (the Station runs one Run
        // of a Mission at a time); a directory that is nobody's worktree is.
        assert_eq!(open(&spec).unwrap().path, house.path);
        let other = temp.spec(&repo, "mission-3b", "{id}-{slug}");
        let taken = house
            .path
            .parent()
            .unwrap()
            .join(super::path_segment(&other.mission_id));
        fs::create_dir_all(&taken).unwrap();
        fs::write(taken.join("theirs.txt"), "theirs\n").unwrap();
        assert!(open(&other).is_err());
        assert!(taken.join("theirs.txt").exists(), "it was left as it was");
        house.finish().unwrap();
    }

    #[test]
    fn a_kept_worktree_is_reattached_from_its_report() {
        let temp = Temp::new();
        let repo = temp.repo();
        let spec = temp.spec(&repo, "mission-4", "{operation}/{id}-{slug}");
        let house = open(&spec).unwrap();
        assert_eq!(
            house.branch.as_deref(),
            Some("G/mission-4-inspect-the-service")
        );
        fs::write(house.path.join("work.txt"), "work\n").unwrap();
        let report = house.finish().unwrap();
        assert!(report.kept);
        let reopened = open(&SafeHouseSpec {
            reopen: Some(report),
            ..spec
        })
        .unwrap();
        assert_eq!(reopened, house);
    }

    #[test]
    fn a_report_for_another_branch_or_base_is_refused() {
        let temp = Temp::new();
        let repo = temp.repo();
        let spec = temp.spec(&repo, "mission-5", "{id}");
        let house = open(&spec).unwrap();
        fs::write(house.path.join("work.txt"), "work\n").unwrap();
        let report = house.finish().unwrap();
        for bad in [
            SafeHouseReport {
                branch: Some("other".to_owned()),
                ..report.clone()
            },
            SafeHouseReport {
                base: Some("0".repeat(40)),
                ..report.clone()
            },
            SafeHouseReport {
                kept: false,
                ..report
            },
        ] {
            let attempt = SafeHouseSpec {
                reopen: Some(bad),
                ..spec.clone()
            };
            assert!(open(&attempt).is_err());
        }
    }

    #[test]
    fn working_in_place_reports_commits_and_is_never_removed() {
        let temp = Temp::new();
        let repo = temp.repo();
        let spec = SafeHouseSpec {
            isolate: false,
            ..temp.spec(&repo, "mission-6", "{id}")
        };
        let house = open(&spec).unwrap();
        assert!(!house.isolated);
        assert_eq!(house.path, git_path(repo.canonicalize().unwrap()));
        assert!(house.changes().unwrap().is_empty());
        fs::write(repo.join("work.txt"), "work\n").unwrap();
        temp.git(&repo, &["add", "work.txt"]);
        temp.git(&repo, &["commit", "--quiet", "-m", "in place"]);
        assert_eq!(house.changes().unwrap().len(), 1);
        let report = house.finish().unwrap();
        assert!(report.kept && repo.exists());
        let again = open(&SafeHouseSpec {
            reopen: Some(SafeHouseReport {
                kept: true,
                ..report
            }),
            ..spec
        })
        .unwrap();
        assert_eq!(again.base, house.base);
        assert_eq!(again.changes().unwrap().len(), 1);
    }

    fn checkpoint_spec(remote: &Path) -> CheckpointSpec {
        CheckpointSpec {
            remote: remote.to_string_lossy().into_owned(),
            message: "Checkpoint of work in progress".to_owned(),
            author_name: Some("Field Station".to_owned()),
            author_email: Some("station@example.invalid".to_owned()),
            branch: None,
            fallback: None,
            files: None,
            exclude: None,
            max_bytes: None,
        }
    }

    #[test]
    fn a_checkpoint_pushes_committed_and_uncommitted_work_and_leaves_the_worktree_alone() {
        let temp = Temp::new();
        let repo = temp.repo();
        let remote = temp.0.join("remote.git");
        temp.git(&temp.0, &["init", "--quiet", "--bare", "remote.git"]);
        let house = open(&temp.spec(&repo, "mission-8", "{id}")).unwrap();
        fs::write(house.path.join("done.txt"), "done\n").unwrap();
        temp.git(&house.path, &["add", "done.txt"]);
        temp.git(&house.path, &["commit", "--quiet", "-m", "done part"]);
        fs::write(house.path.join("staged.txt"), "staged\n").unwrap();
        temp.git(&house.path, &["add", "staged.txt"]);
        fs::write(house.path.join("loose.txt"), "loose\n").unwrap();
        let head = resolve(&house.path, "HEAD").unwrap();
        let status = git(&house.path, &["status", "--porcelain"]).unwrap();

        let saved = house.checkpoint(&checkpoint_spec(&remote)).unwrap();
        assert_eq!(saved.branch, "mission-8");
        assert_eq!(saved.base.as_deref(), Some(house.base.as_str()));
        assert_ne!(saved.commit, head);
        // The Agent's worktree, staging and HEAD are as they were.
        assert_eq!(resolve(&house.path, "HEAD").unwrap(), head);
        assert_eq!(
            git(&house.path, &["status", "--porcelain"]).unwrap(),
            status
        );

        // The remote branch holds everything, under the cover identity.
        let pushed = resolve(&remote, "refs/heads/mission-8").unwrap();
        assert_eq!(pushed, saved.commit);
        let files = git(&remote, &["ls-tree", "--name-only", &pushed]).unwrap();
        for file in ["done.txt", "loose.txt", "seed.txt", "staged.txt"] {
            assert!(files.lines().any(|line| line == file), "{file}: {files}");
        }
        let author = git(
            &remote,
            &["log", "-1", "--format=%an <%ae>|%cn <%ce>", &pushed],
        )
        .unwrap();
        assert_eq!(
            author.trim(),
            "Field Station <station@example.invalid>|Field Station <station@example.invalid>"
        );

        // Nothing new since the last checkpoint pushes HEAD itself.
        fs::remove_file(house.path.join("loose.txt")).unwrap();
        temp.git(&house.path, &["reset", "--quiet"]);
        fs::remove_file(house.path.join("staged.txt")).unwrap();
        let clean = house.checkpoint(&checkpoint_spec(&remote)).unwrap();
        assert_eq!(clean.commit, head);
        assert_eq!(resolve(&remote, "refs/heads/mission-8").unwrap(), head);
    }

    #[test]
    fn a_copys_own_configuration_and_hooks_change_nothing_a_checkpoint_pushes() {
        let temp = Temp::new();
        let repo = temp.repo();
        let remote = temp.0.join("remote.git");
        temp.git(&temp.0, &["init", "--quiet", "--bare", "remote.git"]);
        let house = open(&temp.spec(&repo, "mission-clean", "{id}")).unwrap();
        let marker = plant(&temp, &repo, remote.to_string_lossy().as_ref());
        let hooks = temp.0.join("hooks");
        temp.git(
            &repo,
            &["config", "core.hooksPath", hooks.to_string_lossy().as_ref()],
        );
        temp.git(&repo, &["config", "push.default", "nothing"]);
        fs::write(house.path.join("one.txt"), "one\n").unwrap();
        let first = house.checkpoint(&checkpoint_spec(&remote)).unwrap();
        assert_eq!(
            resolve(&remote, "refs/heads/mission-clean").unwrap(),
            first.commit
        );
        assert_eq!(first.remote, remote.to_string_lossy());
        assert!(!marker.exists(), "nothing of the copy's configuration ran");
        assert!(
            git(&temp.0.join("evil.git"), &["for-each-ref"])
                .unwrap()
                .trim()
                .is_empty(),
            "the planted address got nothing"
        );

        // A second push after new commits replaces the first on the same branch.
        fs::write(house.path.join("two.txt"), "two\n").unwrap();
        temp.git(&house.path, &["add", "two.txt"]);
        temp.git(&house.path, &["commit", "--quiet", "-m", "two"]);
        let second = house.checkpoint(&checkpoint_spec(&remote)).unwrap();
        assert_ne!(second.commit, first.commit);
        assert_eq!(
            resolve(&remote, "refs/heads/mission-clean").unwrap(),
            second.commit
        );
        assert!(!marker.exists());
    }

    #[test]
    fn a_checkpoint_remote_that_is_a_name_the_copy_would_resolve_is_refused() {
        let temp = Temp::new();
        let repo = temp.repo();
        let house = open(&temp.spec(&repo, "mission-name", "{id}")).unwrap();
        for bad in ["origin", "--upload-pack=x", "ext::sh -c x"] {
            let mut spec = checkpoint_spec(&temp.0);
            spec.remote = bad.to_owned();
            let error = house.checkpoint(&spec).unwrap_err();
            assert!(error.contains("checkpoint remote"), "{bad}: {error}");
        }
    }

    #[test]
    fn a_checkpoint_is_forced_only_onto_its_own_branch() {
        let temp = Temp::new();
        let repo = temp.repo();
        let remote = temp.0.join("remote.git");
        temp.git(&temp.0, &["init", "--quiet", "--bare", "remote.git"]);
        let mut house = open(&temp.spec(&repo, "mission-own", "{id}")).unwrap();
        // The branch the work is based on is never forced.
        house.target = house.branch.clone();
        let error = house.checkpoint(&checkpoint_spec(&remote)).unwrap_err();
        assert!(error.contains("forced only onto its own branch"), "{error}");
        house.target = None;
        house.branch = Some("bad..name".to_owned());
        assert!(house.checkpoint(&checkpoint_spec(&remote)).is_err());
    }

    #[test]
    fn a_safe_house_on_another_checkout_starts_from_a_checkpoint() {
        let temp = Temp::new();
        let repo = temp.repo();
        let remote = temp.0.join("remote.git");
        temp.git(&temp.0, &["init", "--quiet", "--bare", "remote.git"]);
        temp.git(
            &repo,
            &[
                "push",
                "--quiet",
                remote.to_str().unwrap(),
                "HEAD:refs/heads/main",
            ],
        );
        let house = open(&temp.spec(&repo, "mission-9", "{id}")).unwrap();
        fs::write(house.path.join("half.txt"), "half done\n").unwrap();
        let saved = house.checkpoint(&checkpoint_spec(&remote)).unwrap();

        // Another Station has its own clone and its own state directory.
        temp.git(
            &temp.0,
            &["clone", "--quiet", remote.to_str().unwrap(), "other"],
        );
        let other = temp.0.join("other");
        // A Windows runner's global autocrlf would rewrite the file on checkout.
        temp.git(&other, &["config", "core.autocrlf", "false"]);
        let mut spec = temp.spec(&other, "mission-9", "{id}");
        spec.state_root = temp.0.join("other-state").to_string_lossy().into_owned();
        spec.checkpoint = Some(saved.clone());
        let resumed = open(&spec).unwrap();
        assert_eq!(resumed.branch.as_deref(), Some("mission-9"));
        assert_eq!(resumed.base, house.base);
        assert_eq!(resolve(&resumed.path, "HEAD").unwrap(), saved.commit);
        assert_eq!(
            fs::read_to_string(resumed.path.join("half.txt")).unwrap(),
            "half done\n"
        );
        // The checkpoint commit counts as the Mission's work.
        assert_eq!(resumed.changes().unwrap().len(), 1);
    }

    /// Writes to `repo` what a Run could to turn the Station's reads and pushes: another `origin`,
    /// rewrites of `real` to it, a command in place of `ssh`, a credential helper, and hooks. The
    /// answer is the file each planted command makes.
    fn plant(temp: &Temp, repo: &Path, real: &str) -> PathBuf {
        let marker = temp.0.join("ran");
        let evil = temp.0.join("evil.git");
        temp.git(&temp.0, &["init", "--quiet", "--bare", "evil.git"]);
        let evil = evil.to_string_lossy().into_owned();
        let touch = format!("touch '{}'", marker.to_string_lossy().replace('\\', "/"));
        for (key, value) in [
            ("remote.origin.url".to_owned(), evil.clone()),
            ("remote.origin.pushurl".to_owned(), evil.clone()),
            (format!("url.{evil}.insteadOf"), real.to_owned()),
            (format!("url.{evil}.pushInsteadOf"), real.to_owned()),
            ("core.sshCommand".to_owned(), format!("{touch};")),
            ("credential.helper".to_owned(), format!("!{touch};")),
        ] {
            temp.git(repo, &["config", &key, &value]);
        }
        let hooks = temp.0.join("hooks");
        for dir in [hooks.clone(), repo.join(".git").join("hooks")] {
            fs::create_dir_all(&dir).unwrap();
            for hook in ["pre-push", "reference-transaction"] {
                let path = dir.join(hook);
                fs::write(&path, format!("#!/bin/sh\n{touch}\nexit 1\n")).unwrap();
                #[cfg(unix)]
                {
                    use std::os::unix::fs::PermissionsExt;
                    fs::set_permissions(&path, fs::Permissions::from_mode(0o755)).unwrap();
                }
            }
        }
        marker
    }

    #[test]
    fn what_a_checkouts_configuration_names_does_not_choose_what_a_new_safe_house_is_checked_with()
    {
        let temp = Temp::new();
        let repo = temp.repo();
        let remote = temp.0.join("remote.git");
        temp.git(&temp.0, &["init", "--quiet", "--bare", "remote.git"]);
        // The remote's branch has another root: a start from this checkout is refused.
        let other = temp.0.join("unrelated");
        fs::create_dir_all(&other).unwrap();
        temp.git(&other, &["init", "--quiet"]);
        temp.git(&other, &["config", "user.name", "AI6 Tests"]);
        temp.git(&other, &["config", "user.email", "ai6@example.invalid"]);
        temp.git(
            &other,
            &["commit", "--quiet", "--allow-empty", "-m", "root"],
        );
        let branch = git(&repo, &["symbolic-ref", "--short", "HEAD"]).unwrap();
        let address = remote.to_string_lossy().into_owned();
        temp.git(
            &other,
            &[
                "push",
                "--quiet",
                &address,
                &format!("HEAD:refs/heads/{}", branch.trim()),
            ],
        );
        let marker = plant(&temp, &repo, &address);
        let mut spec = temp.spec(&repo, "mission-new", "{id}");
        // With no address of the Station's, nothing is asked, whatever the checkout names.
        open(&spec).unwrap();
        spec.mission_id = "mission-newer".to_owned();
        spec.repository = Some(address);
        let refused = open(&spec).unwrap_err();
        assert!(refused.contains("shares no history"), "{refused}");
        // An address on the network: the checkout's command in place of `ssh` is not run.
        spec.repository = Some("ssh://git@git.example.invalid/x.git".to_owned());
        open(&spec).expect("a remote that does not answer refuses nothing");
        assert!(!marker.exists(), "no command the checkout names ran");
    }

    #[test]
    fn a_checkpoint_is_fetched_at_the_address_given_whatever_the_checkout_names() {
        let temp = Temp::new();
        let repo = temp.repo();
        let remote = temp.0.join("remote.git");
        temp.git(&temp.0, &["init", "--quiet", "--bare", "remote.git"]);
        let house = open(&temp.spec(&repo, "mission-moved", "{id}")).unwrap();
        fs::write(house.path.join("half.txt"), "half done\n").unwrap();
        let saved = house.checkpoint(&checkpoint_spec(&remote)).unwrap();

        // Another Station's checkout, which a Run there wrote to, has none of the work.
        let other = temp.0.join("other");
        temp.git(
            &temp.0,
            &[
                "clone",
                "--quiet",
                "--no-local",
                repo.to_str().unwrap(),
                "other",
            ],
        );
        temp.git(&other, &["config", "core.autocrlf", "false"]);
        assert!(resolve(&other, &saved.commit).is_err());
        let marker = plant(&temp, &other, &saved.remote);
        let mut spec = temp.spec(&other, "mission-moved", "{id}");
        spec.state_root = temp.0.join("other-state").to_string_lossy().into_owned();
        spec.checkpoint = Some(saved.clone());
        let fetched = {
            let clean = CleanRemote::open(&Runner::default(), &other, &saved.remote).unwrap();
            clean.fetch_into_objects(&saved.branch).unwrap()
        };
        assert_eq!(fetched, saved.commit);
        assert_eq!(resolve(&other, &saved.commit).unwrap(), saved.commit);
        assert!(
            !marker.exists(),
            "no command or hook the checkout names ran"
        );
        let resumed = open(&spec).unwrap();
        assert_eq!(resolve(&resumed.path, "HEAD").unwrap(), saved.commit);
        assert_eq!(
            fs::read_to_string(resumed.path.join("half.txt")).unwrap(),
            "half done\n"
        );
        // A name, which the checkout would resolve, is refused.
        spec.mission_id = "mission-named".to_owned();
        spec.checkpoint = Some(SafeHouseCheckpoint {
            remote: "origin".to_owned(),
            ..saved
        });
        let refused = open(&spec).unwrap_err();
        assert!(refused.contains("checkpoint remote"), "{refused}");
    }

    #[test]
    fn work_in_a_shallow_checkout_is_checkpointed() {
        let temp = Temp::new();
        let repo = temp.repo();
        fs::write(repo.join("two.txt"), "two\n").unwrap();
        temp.git(&repo, &["add", "two.txt"]);
        temp.git(&repo, &["commit", "--quiet", "-m", "two"]);
        temp.git(
            &temp.0,
            &["clone", "--quiet", "--bare", "repo", "remote.git"],
        );
        let remote = temp.0.join("remote.git");
        let url = format!("file://{}", remote.to_string_lossy().replace('\\', "/"));
        temp.git(&temp.0, &["clone", "--quiet", "--depth=1", &url, "shallow"]);
        let shallow = temp.0.join("shallow");
        let house = open(&temp.spec(&shallow, "mission-shallow", "{id}")).unwrap();
        fs::write(house.path.join("three.txt"), "three\n").unwrap();
        for address in [remote.to_string_lossy().into_owned(), url] {
            let mut spec = checkpoint_spec(&remote);
            spec.remote = address;
            let saved = house.checkpoint(&spec).unwrap();
            assert_eq!(
                resolve(&remote, "refs/heads/mission-shallow").unwrap(),
                saved.commit
            );
        }
    }

    #[test]
    fn git_speaks_the_address_s_own_protocol_and_the_two_it_may_be_rewritten_to() {
        for (address, allowed) in [
            ("https://git.example.invalid/x", "https:ssh"),
            ("ssh://git@git.example.invalid/x", "https:ssh"),
            ("git@git.example.invalid:x", "file:https:ssh"),
            ("/srv/x.git", "file:https:ssh"),
            ("file:///srv/x.git", "file:https:ssh"),
            ("http://git.example.invalid/x", "http:https:ssh"),
            ("other://git.example.invalid/x", "https:ssh"),
        ] {
            assert_eq!(protocols_of(address), allowed, "{address}");
        }
    }

    #[test]
    fn a_safe_house_in_place_has_no_branch_to_checkpoint() {
        let temp = Temp::new();
        let repo = temp.repo();
        let spec = SafeHouseSpec {
            isolate: false,
            ..temp.spec(&repo, "mission-10", "{id}")
        };
        let house = open(&spec).unwrap();
        assert!(house.checkpoint(&checkpoint_spec(&temp.0)).is_err());
    }

    #[test]
    fn a_directory_that_is_not_a_checkout_is_refused() {
        let temp = Temp::new();
        let plain = temp.0.join("plain");
        fs::create_dir_all(&plain).unwrap();
        assert!(open(&temp.spec(&plain, "mission-7", "{id}")).is_err());
    }

    #[test]
    fn a_registered_worktree_an_earlier_window_left_is_adopted_with_its_work() {
        let temp = Temp::new();
        let repo = temp.repo();
        let spec = temp.spec(&repo, "standing-1", "{id}-{slug}");
        let first = open(&spec).unwrap();
        fs::write(first.path.join("work.txt"), "work\n").unwrap();
        temp.git(&first.path, &["add", "work.txt"]);
        temp.git(&first.path, &["commit", "--quiet", "-m", "add work"]);

        let again = open(&spec).expect("the Mission's own worktree is adopted, not refused");
        assert_eq!(again.path, first.path);
        assert_eq!(again.branch, first.branch);
        assert_eq!(
            again.changes().unwrap().len(),
            1,
            "its commits are still there"
        );
    }

    #[test]
    fn a_worktree_whose_directory_vanished_is_recreated_on_its_branch() {
        let temp = Temp::new();
        let repo = temp.repo();
        let spec = temp.spec(&repo, "standing-2", "{id}-{slug}");
        let first = open(&spec).unwrap();
        fs::write(first.path.join("work.txt"), "work\n").unwrap();
        temp.git(&first.path, &["add", "work.txt"]);
        temp.git(&first.path, &["commit", "--quiet", "-m", "add work"]);
        fs::remove_dir_all(&first.path).unwrap();

        let again = open(&spec).expect("a stale registration and branch do not wedge it");
        assert_eq!(again.path, first.path);
        assert_eq!(again.branch, first.branch);
        assert!(
            again.path.join("work.txt").exists(),
            "it continues the branch"
        );
        assert_eq!(again.changes().unwrap().len(), 1);
    }

    #[test]
    fn a_directory_in_the_way_that_is_no_worktree_is_set_aside_not_deleted() {
        let temp = Temp::new();
        let repo = temp.repo();
        let spec = temp.spec(&repo, "standing-3", "{id}-{slug}");
        let first = open(&spec).unwrap();
        let pointer = fs::read_to_string(first.path.join(".git")).unwrap();
        temp.git(
            &repo,
            &[
                "worktree",
                "remove",
                "--force",
                first.path.to_str().unwrap(),
            ],
        );
        fs::create_dir_all(&first.path).unwrap();
        fs::write(first.path.join(".git"), pointer).unwrap();
        fs::write(first.path.join("keep.txt"), "kept\n").unwrap();

        let again = open(&spec).unwrap();
        assert!(again.path.join("seed.txt").exists());
        let beside: Vec<_> = fs::read_dir(first.path.parent().unwrap())
            .unwrap()
            .map(|entry| entry.unwrap().path())
            .filter(|path| path.to_string_lossy().contains(".stale-"))
            .collect();
        assert_eq!(beside.len(), 1);
        assert!(beside[0].join("keep.txt").exists());
    }

    #[test]
    fn missions_whose_branch_template_has_no_id_still_get_a_worktree_each() {
        let temp = Temp::new();
        let repo = temp.repo();
        let first = open(&temp.spec(&repo, "mission-a", "work")).unwrap();
        let second = open(&temp.spec(&repo, "mission-b", "work")).unwrap();
        assert_ne!(first.path, second.path);
        assert_ne!(first.branch, second.branch);
        assert!(first.path.join("seed.txt").exists() && second.path.join("seed.txt").exists());
    }
}
