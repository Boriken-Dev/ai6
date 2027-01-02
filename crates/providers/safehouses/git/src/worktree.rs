// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! A Mission's Git worktree: creating, re-attaching, listing its commits, removing it.
//! Every Git call runs the `git` command with a deadline and without terminal prompts.

use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread;
use std::time::{Duration, Instant};

use crate::borrowed::Lenders;
use crate::carry::{add_copy, admin_of, branches_in_use, prune, remove_branch, remove_copy};
use crate::clone::branch_name as is_branch_name;
use crate::dir::open_in;
use crate::identity::identity;
use crate::place::{Allowance, Dirs, Of, Place, carry_shallow, name_in, not_a_checkout, top_of};
use crate::taken::Taken;
use ai6::directorates::q::safehouse::{
    Change, CheckpointSpec, SafeHouseCheckpoint, SafeHouseDiff, SafeHouseExports, SafeHouseReport,
    SafeHouseSpec, StaleBase,
};

/// How long a remote may take to say where the branch a copy starts from is. Fetching what it then
/// says is new has the time of any command.
const ASK_FOR_BASE: Duration = Duration::from_secs(20);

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
    /// The most bytes read of a repository for one command.
    pub(crate) carry_bytes: u64,
    /// The most bytes one command may print.
    pub(crate) output_bytes: u64,
    /// The most bytes of objects copied for one push.
    pub(crate) copy_bytes: u64,
}

impl Default for Runner {
    fn default() -> Self {
        Self {
            timeout: Duration::from_secs(120),
            measure_every: Duration::from_millis(250),
            require_shared_root: true,
            require_ancestry: true,
            carry_bytes: crate::CARRY_BYTES,
            output_bytes: crate::OUTPUT_BYTES,
            copy_bytes: crate::COPY_BYTES,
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
            output: usize::try_from(self.output_bytes).unwrap_or(usize::MAX),
            cut: false,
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
    /// A clone's git directory.
    pub(crate) git_dir: Option<PathBuf>,
    /// A worktree copy's git directory, the one the Station made, under the Operation's checkout
    /// and outside the copy: what is read of the copy is read from there, never by the copy's
    /// own `.git`. `None` for a safe house in place, whose `.git` is the Operation's own, and for
    /// a clone.
    pub(crate) admin: Option<PathBuf>,
    /// For a safe house in place, the top of the checkout and its git directory, found once: a
    /// Run can write what names them.
    pub(crate) top: Option<(PathBuf, Dirs)>,
    /// The address of the repository, as the Station keeps it, for a clone the one it was made
    /// from: what `exports` asks.
    pub(crate) address: Option<String>,
    /// The base as it was fetched earlier, when its remote could not be asked.
    pub(crate) stale_base: Option<StaleBase>,
    /// The directories a person named to borrow objects from.
    pub(crate) alternates: Vec<String>,
    /// How its Git commands run.
    pub(crate) run: Runner,
}

impl Worktree {
    /// [`Self::open_with`] with no directory named to borrow from.
    #[cfg(test)]
    pub(crate) fn open(spec: &SafeHouseSpec, run: Runner) -> Result<Self, Failure> {
        Self::open_with(spec, run, &[])
    }

    /// Creates, re-attaches or adopts the safe house `spec` describes, which may borrow objects
    /// from the directories `alternates`.
    pub(crate) fn open_with(
        spec: &SafeHouseSpec,
        run: Runner,
        alternates: &[String],
    ) -> Result<Self, Failure> {
        let opened = match (&spec.clone, &spec.reopen, spec.isolate) {
            (Some(clone), _, _) => Self::clone_into(spec, clone, run, alternates),
            (None, None, true) => Self::create(spec, &run),
            (None, Some(report), true) => Self::reopen(spec, report, &run),
            (None, reopen, false) => Self::in_place(spec, reopen.as_ref(), &run),
        };
        opened.map(|house| Self {
            alternates: alternates.to_vec(),
            ..house
        })
    }

    fn create(spec: &SafeHouseSpec, run: &Runner) -> Result<Self, Failure> {
        let repository = canonical(&spec.source)?;
        let source = source_of(run, spec, &repository)?;
        let common = source.dirs.common.clone();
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

        let mut stale_base = None;
        let (branch, commit, base) = match &spec.checkpoint {
            Some(checkpoint) => resume_point(&source, checkpoint)?,
            None => {
                let commit;
                (commit, stale_base) = start_of(run, spec, &repository, &source)?;
                let branch = branch_name(
                    &spec.branch,
                    &spec.mission_id,
                    &spec.title,
                    &spec.operation_id,
                );
                (branch, commit.clone(), commit)
            }
        };
        if !is_branch_name(&branch) {
            return Err(format!("{branch:?} is not a branch name"));
        }
        let base_branch = target_branch(&source, &spec.base);
        let detached = source_detached(&source, &spec.base);
        if spec.checkpoint.is_none()
            && run.require_shared_root
            && let Some(target) = &base_branch
            && let Some(address) = &spec.repository
        {
            // Read at the address the Station keeps, outside the checkout, whose configuration a
            // Run can write.
            let clean = CleanRemote::open(run, Borrow::of_place(&source)?, address)?;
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
        prune(&common, run)?;
        if path.exists() {
            if let Some(house) = Self::adopt(
                run,
                (&repository, &common),
                &path,
                &commit,
                base_branch.clone(),
                detached,
                spec.repository.clone(),
            )? {
                return Ok(house);
            }
            if !was_worktree_of(&common, &path) {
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
        let branch = free_branch(&source, branch, (&spec.branch, &spec.mission_id))?;
        // A branch an earlier run of this Mission left behind carries on from where it was.
        let exists = branch_exists(&source, &branch);
        let from = (!exists).then_some(commit.as_str());
        let address = spec.repository.as_deref().filter(|it| is_address(it));
        let source = source.with_large_files(address)?;
        let admin = add_copy(&source, &path, &branch, from)?;
        let base = if exists {
            Place::of_copy(&admin, &path, *run, spec.repository.as_deref())?
                .run(&["merge-base", "HEAD", &commit], &[])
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
            admin: Some(admin),
            top: None,
            address: spec.repository.clone(),
            stale_base,
            alternates: Vec::new(),
            run: *run,
        })
    }

    /// Takes over the worktree an earlier run of this Mission left at `path` when Git still
    /// has it registered on a branch; `None` when it is anything else.
    fn adopt(
        run: &Runner,
        (repository, common): (&Path, &Path),
        path: &Path,
        commit: &str,
        target: Option<String>,
        detached: bool,
        address: Option<String>,
    ) -> Result<Option<Self>, Failure> {
        let path = git_path(path.canonicalize().map_err(|error| fail(path, error))?);
        let Ok(admin) = admin_of(common, &path, run) else {
            return Ok(None);
        };
        let copy = Place::of_copy(&admin, &path, *run, address.as_deref())?;
        let Ok(branch) = copy.run(&["symbolic-ref", "--short", "HEAD"], &[]) else {
            return Ok(None);
        };
        let base = copy
            .run(&["merge-base", "HEAD", commit], &[])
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
            admin: Some(admin),
            top: None,
            address,
            stale_base: None,
            alternates: Vec::new(),
            run: *run,
        }))
    }

    /// Saves the work so far as one commit on top of `HEAD`, holding the uncommitted changes
    /// too, and pushes it to the safe house's branch on `spec.remote`. The worktree, its
    /// index and `HEAD` are left as they are: the Agent keeps working undisturbed. With
    /// `spec.branch` the work is committed in place and pushed there instead ([`Self::save`]).
    pub(crate) fn checkpoint(&self, spec: &CheckpointSpec) -> Result<SafeHouseCheckpoint, Failure> {
        if let Some(branch) = &spec.branch {
            if !self.cloned {
                return Err("only a clone is saved to a branch it shares".to_owned());
            }
            return self.save(spec, branch);
        }
        let branch = self
            .branch
            .as_ref()
            .ok_or("a safe house in place has no branch of its own to save to")?;
        if let Some(wrong) = self.dot_git_wrong() {
            return Err(wrong);
        }
        let place = self.place()?.with_refs()?.with_large_files(None)?;
        let lenders = self.lenders(&spec.remote);
        lenders.only(&place)?;
        let head = place
            .run(&["rev-parse", "--verify", "HEAD^{commit}"], &[])?
            .trim()
            .to_owned();
        // In the Station's own index, so the Agent's staging area is untouched.
        place.run(&["read-tree", "HEAD"], &[])?;
        place.add_all(&[])?;
        let tree = place.run(&["write-tree"], &[])?.trim().to_owned();
        let head_tree = place
            .run(&["rev-parse", "HEAD^{tree}"], &[])?
            .trim()
            .to_owned();
        let commit = if tree == head_tree {
            head
        } else {
            let mut env = Vec::new();
            let mut args = Vec::new();
            if let (Some(name), Some(email)) = (&spec.author_name, &spec.author_email) {
                for (key, value) in [
                    ("GIT_AUTHOR_NAME", name),
                    ("GIT_AUTHOR_EMAIL", email),
                    ("GIT_COMMITTER_NAME", name),
                    ("GIT_COMMITTER_EMAIL", email),
                ] {
                    env.push((key, value.clone()));
                }
            } else {
                args = identity(&place)?;
            }
            let mut args: Vec<&str> = args.iter().map(String::as_str).collect();
            args.extend(["commit-tree", &tree, "-p", &head, "-m", &spec.message]);
            place.run(&args, &env)?.trim().to_owned()
        };
        // Checked and pushed from a clean repository, with the objects as they are when they are
        // looked at, so nothing in the copy's own configuration or hooks is read.
        let borrow = Borrow::of_taken(&place, lenders.take(&place)?)?;
        let clean = CleanRemote::open(&self.run, borrow, &spec.remote)?;
        clean.git(&["check-ref-format", &format!("refs/heads/{branch}")])?;
        if self.target.as_deref() == Some(branch.as_str()) {
            return Err(format!(
                "the checkpoint branch {branch} is the branch the work is based on; \
                 a checkpoint is forced only onto its own branch"
            ));
        }
        let place = match &self.target {
            Some(target) => place.with_log(&format!("refs/remotes/origin/{target}"))?,
            None => place,
        };
        if let Some(target) = &self.target
            && let Some(checks) =
                self.publish_checks(&|args| place.run(args, &[]), "origin", target)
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

    /// Those whose objects may be read while work is pushed to `address`.
    pub(crate) fn lenders<'a>(&'a self, address: &'a str) -> Lenders<'a> {
        Lenders {
            address,
            named: &self.alternates,
        }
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
        let repository = canonical(&spec.source)?;
        let source = source_of(run, spec, &repository)?;
        let path = git_path(
            Path::new(&report.path)
                .canonicalize()
                .map_err(|error| fail(Path::new(&report.path), error))?,
        );
        if !path.is_dir() {
            return Err("safe-house worktree is not a directory".to_owned());
        }
        let admin = admin_of(&source.dirs.common, &path, &source.run)?;
        let copy = Place::of_copy(&admin, &path, *run, spec.repository.as_deref())?;
        let current = copy.run(&["symbolic-ref", "--short", "HEAD"], &[])?;
        if current.trim() != branch {
            return Err("safe-house branch does not match its Mission report".to_owned());
        }
        verify_base(&|args| copy.run(args, &[]), base)?;
        let detached = source_detached(&source, &spec.base);
        Ok(Self {
            target: target_branch(&source, &spec.base),
            repository,
            path,
            branch: Some(branch.clone()),
            base: base.clone(),
            isolated: true,
            cloned: false,
            detached,
            git_dir: None,
            admin: Some(admin),
            top: None,
            address: spec.repository.clone(),
            stale_base: None,
            alternates: Vec::new(),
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
        let source = Path::new(&spec.source);
        let path = git_path(source.canonicalize().map_err(|error| fail(source, error))?);
        let top = top_of(&path)?;
        let dirs = Dirs::at(&top, run)?;
        let mut house = Self {
            top: Some((top, dirs)),
            repository: path.clone(),
            path,
            branch: None,
            base: String::new(),
            // Nothing is pushed from here, so there is no branch to check a push against.
            target: None,
            isolated: false,
            cloned: false,
            detached: false,
            git_dir: None,
            admin: None,
            address: spec.repository.clone(),
            stale_base: None,
            alternates: Vec::new(),
            run: *run,
        };
        house.base = match reopen.and_then(|report| report.base.as_deref()) {
            Some(base) => {
                verify_base(&|args| house.here(args), base)?;
                base.to_owned()
            }
            None => house
                .here(&["rev-parse", "--verify", "HEAD^{commit}"])?
                .trim()
                .to_owned(),
        };
        house.detached = house.here(&["symbolic-ref", "--quiet", "HEAD"]).is_err();
        Ok(house)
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
        // A copy whose `.git` is not the one the Station made is never removed: it is kept with
        // everything in it, and a person is told.
        if let Some(wrong) = self.dot_git_wrong() {
            let mut kept = commits;
            kept.push(wrong);
            return Ok(self.report(true, kept));
        }
        let dirty = !self.here(&["status", "--porcelain"])?.trim().is_empty()
            || !self.changed_submodules(true)?.is_empty();
        if !commits.is_empty() || dirty {
            return Ok(self.report(true, commits));
        }
        let admin = self.admin.as_deref().ok_or("not a copy")?;
        let source = self.repository_of(admin)?;
        remove_copy(admin, &self.path, false)?;
        if let Some(branch) = &self.branch {
            let _ = remove_branch(&source, branch);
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
        // As before a push: a commit of another repository's is not listed, by its subject either.
        let address = if self.cloned {
            self.address_of("origin").unwrap_or_default()
        } else {
            self.address.clone().unwrap_or_default()
        };
        let lenders = self.lenders(&address);
        let mut unexported = match lenders.only(&self.place()?) {
            Ok(()) => self.unexported_commits(&lenders)?,
            Err(why) => vec![format!("commits: not known, for {why}")],
        };
        if let Some(wrong) = self.dot_git_wrong() {
            unexported.push(wrong);
        }
        if self.path.join(".gitmodules").exists() {
            unexported.push("submodules: their own work is not checked".to_owned());
        }
        match self.names_large_files() {
            Ok(false) => {}
            Ok(true) => unexported
                .push("Git LFS objects: whether they were pushed is not checked".to_owned()),
            Err(why) => unexported.push(format!("Git LFS objects: not known, for {why}")),
        }
        let dirty = !self
            .here(&[
                "status",
                "--porcelain",
                "--untracked-files=all",
                "--ignore-submodules=none",
            ])?
            .trim()
            .is_empty()
            || !self.changed_submodules(true)?.is_empty();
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

    /// Whether the copy's `.gitattributes` gives files to Git LFS. One that is a link is none, as
    /// for Git.
    pub(crate) fn names_large_files(&self) -> Result<bool, Failure> {
        let path = self.path.join(".gitattributes");
        if fs::symlink_metadata(&path).is_ok_and(|meta| meta.is_symlink()) {
            return Ok(false);
        }
        let Some(file) = open_in(&self.path, &path)? else {
            return Ok(false);
        };
        let attributes = Allowance::of(&self.run).bytes(&path, &file)?;
        let wanted = b"filter=lfs";
        Ok(attributes.windows(wanted.len()).any(|at| at == wanted))
    }

    /// The commits since the base that the repository's address does not hold, one line each.
    /// The address is the one the Station keeps ([`SafeHouseSpec::repository`]): it is fetched
    /// from a clean repository that borrows this copy's objects, so no remote, credential helper,
    /// `insteadOf` or `sshCommand` of the copy is read. Without an address nothing is asked, and
    /// every commit since the base counts as unexported.
    fn unexported_commits(&self, lenders: &Lenders<'_>) -> Result<Vec<String>, Failure> {
        if self.cloned {
            return self.unexported_in_clone(lenders);
        }
        let Some(address) = &self.address else {
            let place = self.place()?;
            let taken = lenders.take(&place)?;
            return Ok(place
                .run_on(&taken, &["log", "--format=%h %s", &self.since_base()], &[])?
                .lines()
                .map(str::to_owned)
                .collect());
        };
        let tip = self.here(&["rev-parse", "--verify", "HEAD^{commit}"]);
        let Ok(tip) = tip else {
            return Ok(Vec::new());
        };
        let tip = tip.trim().to_owned();
        let place = self.place()?.with_refs()?;
        let borrow = Borrow::of_taken(&place, lenders.take(&place)?)?;
        let clean = CleanRemote::open(&self.run, borrow, address)?;
        clean.git(&[
            "fetch",
            "--prune",
            "--quiet",
            "--no-tags",
            "origin",
            "+refs/heads/*:refs/remotes/origin/*",
        ])?;
        let range = if self.base.is_empty() {
            tip
        } else {
            format!("{}..{tip}", self.base)
        };
        Ok(clean
            .git(&[
                "log",
                "--format=%h %s",
                &range,
                "--not",
                "--remotes=origin/*",
            ])?
            .lines()
            .map(str::to_owned)
            .collect())
    }

    /// [`Self::unexported_commits`] of a clone: each remote it lists is fetched with `--prune`,
    /// `origin` at the address the clone was made from, and the commits no remote branch holds are
    /// listed.
    fn unexported_in_clone(&self, lenders: &Lenders<'_>) -> Result<Vec<String>, Failure> {
        let remotes = self.remotes()?;
        for (remote, address) in &remotes {
            let mut desk = self.desk((remote, address), false)?;
            let fetched = desk.place.run(
                &["fetch", "--prune", "--quiet", "--no-tags", "--", remote],
                &[],
            );
            desk.give_back("fetch")?;
            fetched?;
        }
        let mut args = vec![
            "log".to_owned(),
            "--format=%h %s".to_owned(),
            self.since_base(),
        ];
        if !remotes.is_empty() {
            args.push("--not".to_owned());
            args.extend(
                remotes
                    .iter()
                    .map(|(remote, _)| format!("--remotes={remote}/*")),
            );
        }
        let args: Vec<&str> = args.iter().map(String::as_str).collect();
        let place = self.place()?.with_refs()?;
        let listed = place.run_on(&lenders.take(&place)?, &args, &[])?;
        Ok(listed.lines().map(str::to_owned).collect())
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
        let admin = self.admin.as_deref().ok_or("not a copy")?;
        if self.path.exists()
            && let Some(wrong) = self.dot_git_wrong()
        {
            return Err(wrong);
        }
        let source = self.repository_of(admin)?;
        remove_copy(admin, &self.path, true)?;
        match &self.branch {
            Some(branch) => remove_branch(&source, branch),
            None => Ok(()),
        }
    }

    /// The repository of the copy whose git directory is `admin`, with every ref.
    fn repository_of(&self, admin: &Path) -> Result<Place, Failure> {
        let common = Dirs::of_copy(admin)?.common;
        let dirs = Dirs {
            own: common.clone(),
            common,
        };
        // Nothing of a working tree is read, so a repository that has none serves as well.
        Place::open_on(
            &dirs,
            &self.repository,
            &self.repository,
            self.run,
            Of::Bare,
        )?
        .with_refs()
    }

    /// Runs `git args` on this safe house as it is now, in a git directory of the Station's own.
    pub(crate) fn here(&self, args: &[&str]) -> Result<String, Failure> {
        self.place()?.run(args, &[])
    }

    /// The safe house as it is now, to read.
    pub(crate) fn place(&self) -> Result<Place, Failure> {
        match (&self.git_dir, &self.admin) {
            (Some(git_dir), _) => Place::of_clone(git_dir, &self.path, self.run),
            (None, Some(admin)) => {
                Place::of_copy(admin, &self.path, self.run, self.address.as_deref())
            }
            (None, None) => {
                let (top, dirs) = self.top.as_ref().ok_or("not a checkout")?;
                if !dirs.own.is_dir() {
                    return Err(not_a_checkout(top));
                }
                Place::open_on(dirs, top, &self.path, self.run, Of::Checkout)
            }
        }
    }

    /// The submodules whose files differ from what they have checked out.
    fn changed_submodules(&self, untracked: bool) -> Result<Vec<String>, Failure> {
        self.place()?.changed_submodules(untracked)
    }

    /// Why the copy's `.git` is not the one the Station made, naming the copy, or `None` when it
    /// is (or the safe house has none of its own). Nothing here reads that `.git`: it says only
    /// what a person finds, and does about it.
    pub(crate) fn dot_git_wrong(&self) -> Option<String> {
        let admin = self.admin.as_ref()?;
        let found = fs::symlink_metadata(self.path.join(".git"))
            .ok()
            .filter(|meta| meta.is_file())
            .and_then(|_| name_in(&self.path, &self.path.join(".git")).ok().flatten())
            .and_then(|text| {
                text.strip_prefix("gitdir:")
                    .map(|dir| dir.trim().to_owned())
            });
        // Git may write it relative to the copy (`worktree.useRelativePaths`).
        let same = found
            .as_ref()
            .and_then(|dir| self.path.join(dir).canonicalize().ok())
            .is_some_and(|dir| git_path(dir) == *admin);
        (!same).then(|| {
            format!(
                "the copy at {} has a `.git` that is not the one the Station made (it names \
                 {}); its work is kept untouched and nothing was read from that `.git`: look at \
                 it, then put back the single line `gitdir: {}` in a file named `.git` there, or \
                 move the copy's files into a new Mission",
                self.path.display(),
                found.as_deref().unwrap_or("no git directory file"),
                admin.display()
            )
        })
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
    /// files nothing tracks and of submodules whose own files changed; cut to `bytes`
    /// on a character boundary, or to what one command may print when that is less.
    pub(crate) fn diff(&self, bytes: usize) -> Result<SafeHouseDiff, Failure> {
        let bytes = bytes.min(self.run.limits().output);
        let base = if self.base.is_empty() {
            "HEAD"
        } else {
            self.base.as_str()
        };
        let first = |args: &[&str]| self.place()?.run_first(args, bytes);
        let mut text = first(&["diff", "--no-color", "--no-ext-diff", "--no-textconv", base])?;
        let untracked = first(&["ls-files", "--others", "--exclude-standard"])?;
        if !untracked.trim().is_empty() {
            text.push_str("\nNew files, not committed:\n");
            text.push_str(&untracked);
        }
        let submodules = self.changed_submodules(false)?;
        if !submodules.is_empty() {
            text.push_str("\nSubmodules with changes of their own, not committed:\n");
            for path in submodules {
                text.push_str(&path);
                text.push('\n');
            }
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

/// The commit `revision` names in `place`.
fn resolve(place: &Place, revision: &str) -> Result<String, Failure> {
    let commit = place
        .run(
            &["rev-parse", "--verify", &format!("{revision}^{{commit}}")],
            &[],
        )?
        .trim()
        .to_owned();
    if commit.is_empty() {
        return Err(format!("Git did not resolve {revision:?}"));
    }
    Ok(commit)
}

/// The commit a new copy starts from, and how old it is when it is a remote's branch that could not
/// be asked for. `source` is the checkout, with every ref.
fn start_of(
    run: &Runner,
    spec: &SafeHouseSpec,
    repository: &Path,
    source: &Place,
) -> Result<(String, Option<StaleBase>), Failure> {
    if let Some(branch) = remote_branch(source, &spec.base) {
        let held = resolve(source, &format!("refs/remotes/origin/{branch}"));
        return match newest_of(run, spec, source, &branch, held.as_deref().ok()) {
            Ok(tip) => Ok((tip, None)),
            Err(reason) => {
                let held = held.map_err(|_| {
                    format!(
                        "{:?} was never fetched here, and its remote could not be asked for it: \
                         {reason}",
                        spec.base
                    )
                })?;
                let committed_at = source
                    .run(&["log", "-1", "--format=%ct", &held], &[])?
                    .trim()
                    .parse()
                    .unwrap_or_default();
                let stale = StaleBase {
                    base: spec.base.clone(),
                    committed_at,
                    reason,
                };
                Ok((held, Some(stale)))
            }
        };
    }
    if spec.base.contains("@{") {
        return resolve(
            &source_of(run, spec, repository)?.with_history()?,
            &spec.base,
        )
        .map(|commit| (commit, None));
    }
    resolve(source, &spec.base).map(|commit| (commit, None))
}

/// The branch of the repository `base` names as Git reads it in `source`, when it is one of
/// `origin`: `main` for `origin/main`. Another remote is one only the checkout's configuration
/// knows, so its branches are taken as they were fetched.
fn remote_branch(source: &Place, base: &str) -> Option<String> {
    const TRACKED: &str = "refs/remotes/origin/";
    let named = source
        .run(&["rev-parse", "--symbolic-full-name", base], &[])
        .unwrap_or_default();
    let branch = match named.trim() {
        // Never fetched: the remote may have it.
        "" => base
            .strip_prefix(TRACKED)
            .or_else(|| base.strip_prefix("origin/"))?,
        full => full.strip_prefix(TRACKED)?,
    };
    is_branch_name(branch).then(|| branch.to_owned())
}

/// The commit `branch` is at now in the repository, asked at the address the Station keeps; what
/// `source` lacks of it is fetched into its objects, and none of its refs moves. `held` is the
/// commit `source` has for it.
fn newest_of(
    run: &Runner,
    spec: &SafeHouseSpec,
    source: &Place,
    branch: &str,
    held: Option<&str>,
) -> Result<String, Failure> {
    let address = spec
        .repository
        .as_deref()
        .ok_or("the Operation's record names no `repository` address to ask")?;
    let mut clean = CleanRemote::open(run, Borrow::of_place(source)?, address)?;
    clean.run.timeout = run.timeout.min(ASK_FOR_BASE);
    let said = clean.git(&["ls-remote", "origin", &format!("refs/heads/{branch}")])?;
    let tip = said
        .split_whitespace()
        .next()
        .ok_or_else(|| format!("the repository has no branch {branch}"))?;
    if held == Some(tip) {
        return Ok(tip.to_owned());
    }
    clean.run.timeout = run.timeout;
    clean.fetch_into_objects(branch)
}

/// Where a safe house that continues `checkpoint` starts: its branch, the commit to check
/// out, and the base its changes are counted from. The checkpoint's branch is fetched from
/// its remote; its recorded commit is used when present, else the branch's newest one.
fn resume_point(
    source: &Place,
    checkpoint: &SafeHouseCheckpoint,
) -> Result<(String, String, String), Failure> {
    if !is_branch_name(&checkpoint.branch) {
        return Err(format!("{:?} is not a branch name", checkpoint.branch));
    }
    let tip = CleanRemote::open(&source.run, Borrow::of_place(source)?, &checkpoint.remote)?
        .fetch_into_objects(&checkpoint.branch)?;
    let commit = resolve(source, &checkpoint.commit).or_else(|_| resolve(source, &tip))?;
    let base = checkpoint
        .base
        .as_deref()
        .filter(|base| {
            source
                .run(&["merge-base", "--is-ancestor", base, &commit], &[])
                .is_ok()
        })
        .map_or_else(|| commit.clone(), str::to_owned);
    Ok((checkpoint.branch.clone(), commit, base))
}

/// Whether `base` is `HEAD` and `source`'s `HEAD` is on no branch: the work then starts from
/// a bare commit, so there is no branch to compare it with or to publish to.
fn source_detached(source: &Place, base: &str) -> bool {
    base == "HEAD"
        && source
            .run(&["symbolic-ref", "--quiet", "HEAD"], &[])
            .is_err()
        && source
            .run(&["rev-parse", "--verify", "--quiet", "HEAD"], &[])
            .is_ok()
}

/// The branch `base` names in `source`: the branch itself, or the one `HEAD` is on.
fn target_branch(source: &Place, base: &str) -> Option<String> {
    if branch_exists(source, base) {
        return Some(base.to_owned());
    }
    if base == "HEAD" {
        let head = source.run(&["symbolic-ref", "--short", "HEAD"], &[]).ok()?;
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

fn branch_exists(source: &Place, branch: &str) -> bool {
    let name = format!("refs/heads/{branch}");
    source
        .run(&["rev-parse", "--verify", "--quiet", &name], &[])
        .is_ok()
}

/// `branch`, or when it would be shared (another worktree has it checked out, or the template has
/// no `{id}`, so every Mission expands it alike and a branch that exists is another's), the name
/// made the Mission's own.
fn free_branch(
    source: &Place,
    branch: String,
    (template, mission_id): (&str, &str),
) -> Result<String, Failure> {
    let shared = !template.contains("{id}") && branch_exists(source, &branch);
    if !shared && !branches_in_use(source)?.contains(&format!("refs/heads/{branch}")) {
        return Ok(branch);
    }
    Ok(format!("{branch}-{}", path_segment(mission_id)))
}

/// Whether `path` is a leftover worktree of the repository `common`: its `.git` file points into
/// the repository's own worktree records, though none of them names it. Anything else at a
/// Mission's path is not this provider's to move.
fn was_worktree_of(common: &Path, path: &Path) -> bool {
    let Ok(Some(pointer)) = name_in(path, &path.join(".git")) else {
        return false;
    };
    let normal = |text: &str| text.trim().replace('\\', "/").to_lowercase();
    pointer.strip_prefix("gitdir:").is_some_and(|target| {
        let common = normal(&common.to_string_lossy());
        normal(target).starts_with(&format!("{common}/worktrees/"))
    })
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

/// The object store a [`CleanRemote`] borrows, and what describes it.
struct Borrow {
    objects: PathBuf,
    /// What `objects` is, when it is the Station's own.
    taken: Option<Taken>,
    /// The repository, whose history may be shallow.
    common: PathBuf,
    format: String,
    /// The commits offered as known when something is fetched, one on a line. Left to itself Git
    /// asks the repository the objects are in for its refs, with a command that reads the
    /// configuration there.
    tips: String,
}

impl Borrow {
    /// That of the repository `place` was opened on, whose refs and `HEAD` are known.
    fn of_place(place: &Place) -> Result<Self, Failure> {
        let mut tips = place.run(&["for-each-ref", "--format=%(objectname)"], &[])?;
        if let Ok(head) = place.run(&["rev-parse", "--verify", "HEAD^{commit}"], &[]) {
            tips.push_str(&head);
        }
        Ok(Self {
            objects: place.objects(),
            taken: None,
            common: place.dirs.common.clone(),
            format: place.format().to_owned(),
            tips,
        })
    }

    /// That of the repository `place` was opened on, whose objects were `taken`.
    fn of_taken(place: &Place, taken: Taken) -> Result<Self, Failure> {
        Ok(Self {
            objects: taken.objects().to_owned(),
            taken: Some(taken),
            ..Self::of_place(place)?
        })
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
    _taken: Option<Taken>,
    /// [`Borrow::tips`], as the setting that has Git take them.
    known: String,
    run: Runner,
}

impl CleanRemote {
    /// One over the objects of the repository at `of`, whose remote is `address`. A bare remote
    /// name, which the configuration of `of` would resolve, is refused.
    fn open(run: &Runner, borrowed: Borrow, address: &str) -> Result<Self, Failure> {
        if is_remote_name(address) {
            return Err(format!(
                "the checkpoint remote {address:?} is a name, which the copy's own configuration \
                 would resolve; the Station gives an address (the Operation's `repository`)"
            ));
        }
        if !is_address(address) {
            return Err("the checkpoint remote is not an address Git is asked to read".to_owned());
        }
        let Borrow {
            objects,
            taken,
            common,
            format,
            tips,
        } = borrowed;
        let dir = tempfile::Builder::new()
            .prefix("ai6-remote-")
            .tempdir()
            .map_err(|error| fail(&std::env::temp_dir(), error))?;
        let known = dir.path().join("tips");
        fs::write(&known, tips).map_err(|error| fail(&known, error))?;
        let known = known.to_string_lossy().replace('\\', "/");
        let clean = Self {
            env: vec![
                ("GIT_DIR", dir.path().to_string_lossy().into_owned()),
                ("GIT_ALLOW_PROTOCOL", protocols_of(address)),
            ],
            dir,
            objects,
            _taken: taken,
            // A shell command, given the borrowed repository as its argument.
            known: format!(
                "core.alternateRefsCommand=cat '{}' #",
                known.replace('\'', r"'\''")
            ),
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
        let shallow = clean.dir.path().join("shallow");
        carry_shallow(&common, &shallow, &mut Allowance::of(run))?;
        clean.git(&["remote", "add", "origin", address])?;
        Ok(clean)
    }

    /// Runs `git args` in it. Nothing it starts outlives the command to tidy the repository.
    fn git(&self, args: &[&str]) -> Result<String, Failure> {
        let mut all = vec!["-c", "gc.auto=0", "-c", "maintenance.auto=false"];
        all.extend(["-c", &self.known]);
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
/// on this machine. `ext` is for the address a Station made to reach another Station, and for no
/// other: there it is the only one.
pub(crate) fn protocols_of(address: &str) -> String {
    if ai6::station::made_address::is_made(address) {
        return "ext".to_owned();
    }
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

/// Whether `address` is one Git is asked to read: no option, no remote helper, one word; or the
/// address a Station made to reach another Station, which is a remote helper and nothing else.
pub(crate) fn is_address(address: &str) -> bool {
    ai6::station::made_address::is_made(address)
        || (!address.is_empty()
            && !address.starts_with('-')
            && !address.contains("::")
            && !address.chars().any(|c| c.is_control() || c.is_whitespace()))
}

fn canonical(source: &str) -> Result<PathBuf, Failure> {
    let source = Path::new(source);
    Ok(git_path(
        source.canonicalize().map_err(|error| fail(source, error))?,
    ))
}

/// The checkout `repository` is or is in, which copies are made from, with every ref.
fn source_of(run: &Runner, spec: &SafeHouseSpec, repository: &Path) -> Result<Place, Failure> {
    let top = top_of(repository)?;
    let of = Of::Copy(spec.repository.as_deref());
    Place::open_on(&Dirs::at(&top, run)?, &top, repository, *run, of)?.with_refs()
}

fn verify_base(
    exec: &dyn Fn(&[&str]) -> Result<String, Failure>,
    base: &str,
) -> Result<(), Failure> {
    let resolved = exec(&["rev-parse", "--verify", &format!("{base}^{{commit}}")])?;
    if resolved.trim() != base {
        return Err("safe-house base commit does not match its Mission report".to_owned());
    }
    exec(&["merge-base", "--is-ancestor", base, "HEAD"])?;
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

/// How long a Git command may run, how much it may print, and how large the directories it fills
/// may grow.
pub(crate) struct Limits {
    /// Past it the command is killed.
    pub(crate) timeout: Duration,
    /// How often the watched directories are measured.
    pub(crate) measure_every: Duration,
    /// The command is killed once these directories hold more than `max_bytes` together.
    pub(crate) charge: Vec<PathBuf>,
    pub(crate) max_bytes: Option<u64>,
    /// The command is killed once it has printed more bytes than these.
    pub(crate) output: usize,
    /// What it printed until then is its answer; else it failed.
    pub(crate) cut: bool,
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

/// The settings every command runs with that is not on a safe house's own files, so that no hook
/// and no filesystem monitor is started. The hooks are looked for beneath a file of the system, where there is
/// none and none can be made: Git LFS installs its own wherever `core.hooksPath` points, making the
/// directory, and on Windows `/dev/null` is one it makes in the working tree.
fn nothing_run() -> &'static [String; 4] {
    static SETTINGS: std::sync::OnceLock<[String; 4]> = std::sync::OnceLock::new();
    SETTINGS.get_or_init(|| {
        let file = if cfg!(windows) {
            let system = std::env::var_os("SystemRoot").unwrap_or_else(|| r"C:\Windows".into());
            PathBuf::from(system).join("System32").join("kernel32.dll")
        } else {
            PathBuf::from("/dev/null")
        };
        [
            "-c".to_owned(),
            format!("core.hooksPath={}", file.to_string_lossy()),
            "-c".to_owned(),
            "core.fsmonitor=false".to_owned(),
        ]
    })
}

/// The variables that point Git at another repository, work tree or object store, or at a
/// program to run for a diff.
const REDIRECTING: [&str; 10] = [
    "GIT_DIR",
    "GIT_WORK_TREE",
    "GIT_COMMON_DIR",
    "GIT_INDEX_FILE",
    "GIT_OBJECT_DIRECTORY",
    "GIT_ALTERNATE_OBJECT_DIRECTORIES",
    "GIT_NAMESPACE",
    "GIT_EXTERNAL_DIFF",
    "GIT_CONFIG_PARAMETERS",
    "GIT_CEILING_DIRECTORIES",
];

/// [`git_with`], with `input` written to the command's standard input.
pub(crate) fn git_input(
    run: &Runner,
    cwd: &Path,
    args: &[&str],
    env: &[(&str, String)],
    input: Option<&[u8]>,
) -> Result<String, Failure> {
    let all: Vec<&str> = nothing_run()
        .iter()
        .map(String::as_str)
        .chain(args.iter().copied())
        .collect();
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
    #[cfg(test)]
    crate::place_tests::meanwhile(name);
    #[cfg(test)]
    let limits = &crate::place_tests::or_stopped(limits);
    let mut command = Command::new("git");
    // Nothing the Station's own environment says redirects Git to another repository; what a
    // caller names in `env` (a private index, a clean repository) is set after.
    for variable in REDIRECTING {
        command.env_remove(variable);
    }
    let mut child = command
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
    let (most, over) = (limits.output, Arc::new(AtomicBool::new(false)));
    let past = Arc::clone(&over);
    let stdout_reader = thread::spawn(move || read_first(stdout_pipe, most, &past));
    let stderr_reader = thread::spawn(move || read_last(stderr_pipe, SAID_BYTES));
    let too_much = || {
        format!(
            "git {name} was stopped: it printed more than {most} bytes (`output_bytes` of the \
             `git` safe house); the work is left where it is"
        )
    };
    let deadline = Instant::now() + limits.timeout;
    let mut measured = Instant::now();
    let status = loop {
        let grown = limits
            .max_bytes
            .filter(|_| measured.elapsed() >= limits.measure_every)
            .and_then(|max| {
                measured = Instant::now();
                let bytes = tree_bytes(&limits.charge);
                (bytes > max).then_some(max)
            });
        let stopped = match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) if over.load(Ordering::SeqCst) => {
                let _ = child.kill();
                let _ = child.wait();
                // The reader ended when it was full.
                return match stdout_reader.join() {
                    Ok(Ok(first)) if limits.cut => Ok(text_of(first)),
                    _ => Err(too_much()),
                };
            }
            Ok(None) if grown.is_none() && Instant::now() < deadline => {
                thread::sleep(Duration::from_millis(10));
                continue;
            }
            Ok(None) => match grown {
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
    // Git may have ended because nobody read on, which it calls a failure.
    if stdout.len() > most {
        return if limits.cut {
            Ok(text_of(stdout))
        } else {
            Err(too_much())
        };
    }
    let stderr = stderr_reader
        .join()
        .map_err(|_| "git stderr reader panicked".to_owned())?
        .map_err(|error| format!("git stderr: {error}"))?;
    if !status.success() {
        let stderr = String::from_utf8_lossy(&stderr).trim().to_owned();
        return Err(format!("git {name} failed in {}: {stderr}", cwd.display()));
    }
    Ok(text_of(stdout))
}

/// How much of what a command says of a failure is kept, its end, where Git says why.
const SAID_BYTES: usize = 64 * 1024;

fn text_of(bytes: Vec<u8>) -> String {
    String::from_utf8(bytes)
        .unwrap_or_else(|error| String::from_utf8_lossy(error.as_bytes()).into_owned())
}

/// What `pipe` gives until it has given more than `most` bytes, which `over` then says.
fn read_first(pipe: impl Read, most: usize, over: &AtomicBool) -> std::io::Result<Vec<u8>> {
    let mut output = Vec::new();
    let mut pipe = pipe.take((most as u64).saturating_add(1));
    let read = pipe.read_to_end(&mut output);
    if output.len() > most {
        over.store(true, Ordering::SeqCst);
    }
    read?;
    Ok(output)
}

/// The last `most` bytes `pipe` gives.
fn read_last(mut pipe: impl Read, most: usize) -> std::io::Result<Vec<u8>> {
    let (mut kept, mut chunk) = (Vec::new(), [0; 4096]);
    loop {
        let read = match pipe.read(&mut chunk) {
            Ok(0) => break,
            Ok(read) => read,
            Err(error) if error.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(error) => return Err(error),
        };
        kept.extend_from_slice(&chunk[..read]);
        if kept.len() > 2 * most {
            kept.drain(..kept.len() - most);
        }
    }
    kept.drain(..kept.len().saturating_sub(most));
    Ok(kept)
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
    use crate::place_tests::side_by_side;

    fn open(spec: &SafeHouseSpec) -> Result<Worktree, Failure> {
        Worktree::open(spec, Runner::default())
    }

    fn git(cwd: &Path, args: &[&str]) -> Result<String, Failure> {
        super::git(&Runner::default(), cwd, args)
    }

    fn resolve(cwd: &Path, revision: &str) -> Result<String, Failure> {
        let commit = format!("{revision}^{{commit}}");
        git(cwd, &["rev-parse", "--verify", &commit]).map(|commit| commit.trim().to_owned())
    }

    /// The checkout at `repo` as a copy is made from it.
    fn source(repo: &Path) -> Place {
        let repo = git_path(repo.canonicalize().unwrap());
        let dirs = Dirs::at(&repo, &Runner::default()).unwrap();
        Place::open_on(&dirs, &repo, &repo, Runner::default(), Of::Copy(None))
            .and_then(Place::with_refs)
            .unwrap()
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

    /// What is past the bound is not read, so it is never in memory.
    #[test]
    fn output_past_the_bound_is_not_read() {
        let printed = vec![b'a'; 1024 * 1024];
        let over = AtomicBool::new(false);
        let first = read_first(printed.as_slice(), 4096, &over).unwrap();
        assert_eq!((first.len(), over.load(Ordering::SeqCst)), (4097, true));
        let last = read_last(printed.as_slice(), 4096).unwrap();
        assert_eq!(last.len(), 4096);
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
        let mut spec = temp.spec(&repo, "mission-export", "{id}-{slug}");
        spec.repository = Some(remote.to_string_lossy().into_owned());
        let mut house = open(&spec).unwrap();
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
        // With no address the Station keeps, nobody is asked, the checkout's `origin` least of
        // all, and every commit since the base reads as unexported.
        let address = house.address.take();
        assert_eq!(house.exports().unwrap().unexported.len(), 2);
        house.address = address;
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

    /// A copy whose `.git` file a Run replaced by a repository of its own, with `key` set to a
    /// program that leaves `marker`, and attributes sending every file through it: nothing the
    /// Station reads or pushes runs it, and what a person sees is what it was.
    fn nothing_runs(key: &str, shared: bool) {
        let temp = Temp::new();
        let repo = temp.repo();
        let remote = temp.0.join("remote.git");
        temp.git(&temp.0, &["init", "--quiet", "--bare", "remote.git"]);
        let marker = temp.0.join("ran");
        // With forward slashes, or `sh` on Windows leaves a file of another name.
        let at = marker.to_string_lossy().replace('\\', "/");
        let program = format!("sh -c 'touch \"{at}\"' #");
        let mut spec = temp.spec(&repo, "mission-planted", "{id}");
        spec.repository = Some(remote.to_string_lossy().into_owned());
        let house = open(&spec).unwrap();
        fs::write(house.path.join("done.txt"), "done\n").unwrap();
        temp.git(&house.path, &["add", "done.txt"]);
        temp.git(&house.path, &["commit", "--quiet", "-m", "done part"]);
        fs::write(house.path.join("loose.txt"), "loose\n").unwrap();
        fs::write(
            house.path.join(".gitattributes"),
            "*.txt filter=planted diff=planted\n",
        )
        .unwrap();
        let (diff, changes) = (house.diff(100_000).unwrap(), house.changes().unwrap());

        let value = match key {
            "core.hooksPath" => {
                let hooks = temp.0.join("planted-hooks");
                fs::create_dir_all(&hooks).unwrap();
                for hook in [
                    "pre-commit",
                    "post-commit",
                    "reference-transaction",
                    "pre-push",
                ] {
                    fs::write(
                        hooks.join(hook),
                        format!("#!/bin/sh\ntouch '{}'\n", marker.to_string_lossy()),
                    )
                    .unwrap();
                }
                hooks.to_string_lossy().into_owned()
            }
            _ => program.clone(),
        };
        let keys = [key, "filter.planted.clean", "diff.planted.textconv"];
        if shared {
            // In the Operation's checkout's own configuration, which the copy shares.
            for key in keys {
                temp.git(&repo, &["config", key, &value]);
            }
        } else {
            // In a repository of the Run's own, where the copy's `.git` file was.
            fs::remove_file(house.path.join(".git")).unwrap();
            temp.git(&house.path, &["init", "--quiet"]);
            for key in keys {
                temp.git(&house.path, &["config", key, &value]);
            }
        }

        assert_eq!(
            house.diff(100_000).unwrap(),
            diff,
            "{key}: the diff is as it was"
        );
        assert_eq!(house.changes().unwrap(), changes, "{key}");
        let exports = house.exports().unwrap();
        assert!(
            exports.dirty && !exports.unexported.is_empty(),
            "{key}: {exports:?}"
        );
        let saved = house.checkpoint(&checkpoint_spec(&remote));
        if shared {
            saved.expect("the push arrives");
            assert!(resolve(&remote, "refs/heads/mission-planted").is_ok());
        } else {
            let refused = saved.unwrap_err();
            assert!(
                refused.contains("not the one the Station made"),
                "{refused}"
            );
        }
        let report = house.finish().unwrap();
        assert!(report.kept, "{key}: work is never removed");
        if !shared {
            assert!(
                report
                    .changes
                    .iter()
                    .any(|line| line.contains("not the one the Station made")),
                "{:?}",
                report.changes
            );
        }
        assert!(
            !marker.exists(),
            "{key} (shared: {shared}) ran a program of the copy's"
        );
    }

    #[test]
    fn nothing_a_copy_holds_runs_when_the_station_reads_it() {
        let keys = [
            "core.fsmonitor",
            "core.sshCommand",
            "core.hooksPath",
            "diff.external",
            "credential.helper",
            "gpg.program",
        ];
        side_by_side(&keys, |key| nothing_runs(key, false));
    }

    #[test]
    fn what_the_checkouts_own_configuration_names_is_not_run_either() {
        let keys = [
            "core.fsmonitor",
            "core.sshCommand",
            "core.hooksPath",
            "diff.external",
        ];
        side_by_side(&keys, |key| nothing_runs(key, true));
    }

    /// A filter the checkout's own configuration names neither writes a new copy's files nor
    /// reads them back: what is committed is what the files hold, so a checkpoint never stores
    /// what such a filter took out of them.
    #[test]
    fn a_new_copy_is_made_and_saved_without_the_filters_its_checkout_names() {
        let temp = Temp::new();
        let repo = temp.repo();
        let remote = temp.0.join("remote.git");
        temp.git(&temp.0, &["init", "--quiet", "--bare", "remote.git"]);
        fs::write(repo.join(".gitattributes"), "*.key filter=planted\n").unwrap();
        fs::write(repo.join("a.key"), "sealed\n").unwrap();
        temp.git(&repo, &["add", "."]);
        temp.git(&repo, &["commit", "--quiet", "-m", "sealed"]);
        let marker = temp.0.join("ran").to_string_lossy().replace('\\', "/");
        for (key, to) in [("smudge", "open"), ("clean", "sealed")] {
            let program = format!("sh -c 'touch {marker}; echo {to}'");
            temp.git(
                &repo,
                &["config", &format!("filter.planted.{key}"), &program],
            );
        }
        let house = open(&temp.spec(&repo, "mission-filter", "{id}")).unwrap();
        assert_eq!(
            fs::read_to_string(house.path.join("a.key")).unwrap().trim(),
            "sealed"
        );
        assert!(house.changes().unwrap().is_empty());
        fs::write(house.path.join("work.txt"), "work\n").unwrap();
        house.checkpoint(&checkpoint_spec(&remote)).unwrap();
        let saved = git(&remote, &["show", "refs/heads/mission-filter:a.key"]).unwrap();
        assert_eq!(saved.trim(), "sealed");
        // The checkout itself, read in place, starts it no more than the copy does.
        fs::write(repo.join("a.key"), "changed\n").unwrap();
        let mut spec = temp.spec(&repo, "mission-in-place", "{id}");
        spec.isolate = false;
        let place = open(&spec).unwrap();
        assert!(place.diff(100_000).unwrap().text.contains("changed"));
        assert!(!Path::new(&marker).exists(), "the checkout's filter ran");
    }

    /// Line endings are no program: `eol` and `core.autocrlf` hold in a copy as in the checkout, a
    /// new copy reads as unchanged, and a checkpoint stores what a commit would.
    #[test]
    fn a_copys_line_endings_follow_the_attributes_and_the_configuration() {
        let temp = Temp::new();
        let repo = temp.repo();
        let remote = temp.0.join("remote.git");
        temp.git(&temp.0, &["init", "--quiet", "--bare", "remote.git"]);
        fs::write(repo.join(".gitattributes"), "*.win text eol=crlf\n").unwrap();
        fs::write(repo.join("a.win"), "one\n").unwrap();
        fs::write(repo.join("b.txt"), "one\n").unwrap();
        temp.git(&repo, &["add", "."]);
        temp.git(&repo, &["commit", "--quiet", "-m", "lines"]);
        temp.git(&repo, &["config", "core.autocrlf", "true"]);
        let house = open(&temp.spec(&repo, "mission-lines", "{id}")).unwrap();
        for name in ["a.win", "b.txt"] {
            assert_eq!(
                fs::read_to_string(house.path.join(name)).unwrap(),
                "one\r\n",
                "{name}"
            );
        }
        assert!(!house.exports().unwrap().dirty);
        assert!(house.diff(100_000).unwrap().text.is_empty());
        for name in ["a.win", "b.txt"] {
            fs::write(house.path.join(name), "one\r\ntwo\r\n").unwrap();
        }
        let diff = house.diff(100_000).unwrap().text;
        assert!(diff.contains("+two") && !diff.contains("-one"), "{diff}");
        house.checkpoint(&checkpoint_spec(&remote)).unwrap();
        for name in ["a.win", "b.txt"] {
            let saved = git(
                &remote,
                &["show", &format!("refs/heads/mission-lines:{name}")],
            );
            assert_eq!(saved.unwrap(), "one\ntwo\n", "{name}");
        }
    }

    /// Git LFS as `git lfs install` sets it up works in a copy: the file is there, unchanged, and a
    /// change is shown and saved as a pointer. Without Git LFS on this machine there is nothing to
    /// look at, which the test says.
    #[test]
    fn a_copy_of_a_checkout_with_git_lfs_holds_its_files_and_saves_pointers() {
        let temp = Temp::new();
        let repo = temp.repo();
        if git(&repo, &["lfs", "version"]).is_err() {
            println!("skipped: no Git LFS on this machine");
            return;
        }
        let remote = temp.0.join("remote.git");
        temp.git(&temp.0, &["init", "--quiet", "--bare", "remote.git"]);
        temp.git(&repo, &["lfs", "install", "--local", "--skip-repo"]);
        let attributes = "*.bin filter=lfs diff=lfs merge=lfs -text\n";
        fs::write(repo.join(".gitattributes"), attributes).unwrap();
        fs::write(repo.join("a.bin"), "payload").unwrap();
        temp.git(&repo, &["add", "."]);
        temp.git(&repo, &["commit", "--quiet", "-m", "large"]);
        let house = open(&temp.spec(&repo, "mission-lfs", "{id}")).unwrap();
        assert_eq!(
            fs::read_to_string(house.path.join("a.bin")).unwrap(),
            "payload"
        );
        let read = |args: &[&str]| house.here(args).unwrap();
        assert!(
            !house.exports().unwrap().dirty,
            "as it was checked out: {:?} {}",
            read(&["status", "--porcelain"]),
            read(&["diff", "--no-ext-diff"])
        );
        assert!(
            !repo.join(".git").join("hooks").join("pre-push").exists(),
            "its filter installs no hook"
        );
        fs::write(house.path.join("a.bin"), "another payload").unwrap();
        let diff = house.diff(100_000).unwrap().text;
        assert!(
            diff.contains("+oid sha256:") && !diff.contains("payload"),
            "{diff}"
        );
        house.checkpoint(&checkpoint_spec(&remote)).unwrap();
        let saved = git(&remote, &["show", "refs/heads/mission-lfs:a.bin"]).unwrap();
        assert!(
            saved.starts_with("version https://git-lfs.github.com/spec/"),
            "{saved}"
        );
    }

    #[test]
    fn a_copy_is_found_by_the_checkout_that_made_it_and_never_by_its_own_dot_git() {
        let temp = Temp::new();
        let repo = temp.repo();
        let house = open(&temp.spec(&repo, "mission-found", "{id}")).unwrap();
        let admin = house.admin.clone().unwrap();
        let worktrees = repo.join(".git").join("worktrees").canonicalize().unwrap();
        assert!(admin.starts_with(git_path(worktrees)));
        assert!(house.dot_git_wrong().is_none());
        // Named relative to each other, as `worktree.useRelativePaths` has Git write them.
        let named = |dir: &Path| {
            let up = dir
                .strip_prefix(git_path(temp.0.canonicalize().unwrap()))
                .unwrap();
            up.to_string_lossy().replace('\\', "/")
        };
        let depth = |dir: &Path| "../".repeat(named(dir).split('/').count());
        let (link, back) = (house.path.join(".git"), admin.join("gitdir"));
        let kept = (fs::read(&link).unwrap(), fs::read(&back).unwrap());
        fs::write(
            &link,
            format!("gitdir: {}{}\n", depth(&house.path), named(&admin)),
        )
        .unwrap();
        fs::write(
            &back,
            format!("{}{}/.git\n", depth(&admin), named(&house.path)),
        )
        .unwrap();
        let of = |path: &Path| admin_of(&repo.join(".git"), path, &Runner::default());
        assert_eq!(of(&house.path).unwrap(), admin);
        assert_eq!(house.dot_git_wrong(), None);
        fs::write(&link, kept.0).unwrap();
        fs::write(&back, kept.1).unwrap();
        // A `.git` pointing at another git directory is wrong, and says which copy.
        fs::write(house.path.join(".git"), "gitdir: /elsewhere\n").unwrap();
        let wrong = house.dot_git_wrong().unwrap();
        assert!(wrong.contains(&*house.path.to_string_lossy()), "{wrong}");
        // The work is still read, from the git directory the Station recorded.
        assert_eq!(house.changes().unwrap().len(), 0);
        assert!(house.finish().unwrap().kept);
        // The checkout does not list a copy it did not make.
        let stranger = temp.0.join("stranger");
        fs::create_dir_all(&stranger).unwrap();
        assert!(of(&stranger).is_err());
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

    /// A checkout whose `origin/main` is one commit behind the remote, the remote's address, and
    /// the commits the checkout and the remote have.
    fn behind(temp: &Temp) -> (PathBuf, String, String, String) {
        let repo = temp.repo();
        temp.git(&temp.0, &["init", "--quiet", "--bare", "remote.git"]);
        let address = temp.0.join("remote.git").to_string_lossy().into_owned();
        temp.git(&repo, &["remote", "add", "origin", &address]);
        temp.git(
            &repo,
            &["push", "--quiet", "origin", "HEAD:refs/heads/main"],
        );
        temp.git(&repo, &["fetch", "--quiet", "origin"]);
        let held = resolve(&repo, "origin/main").unwrap();
        let clone = temp.0.join("elsewhere");
        let to = clone.to_string_lossy().into_owned();
        temp.git(
            &temp.0,
            &["clone", "--quiet", "--branch", "main", &address, &to],
        );
        temp.git(&clone, &["config", "user.name", "AI6 Tests"]);
        temp.git(&clone, &["config", "user.email", "ai6@example.invalid"]);
        fs::write(clone.join("newer.txt"), "newer\n").unwrap();
        temp.git(&clone, &["add", "newer.txt"]);
        temp.git(&clone, &["commit", "--quiet", "-m", "newer"]);
        temp.git(
            &clone,
            &["push", "--quiet", "origin", "HEAD:refs/heads/main"],
        );
        let newest = resolve(&clone, "HEAD").unwrap();
        assert_ne!(held, newest);
        (repo, address, held, newest)
    }

    #[test]
    fn a_base_on_a_remote_is_fetched_at_the_address_given_before_the_copy_is_made() {
        let temp = Temp::new();
        let (repo, address, held, newest) = behind(&temp);
        let marker = plant(&temp, &repo, &address);
        for (id, base) in [("a", "origin/main"), ("b", "refs/remotes/origin/main")] {
            let mut spec = temp.spec(&repo, id, "{id}");
            spec.base = base.to_owned();
            spec.repository = Some(address.clone());
            let house = open(&spec).unwrap();
            assert_eq!(house.base, newest, "{base}");
            assert_eq!(house.stale_base, None);
            assert!(house.path.join("newer.txt").exists());
        }
        assert!(!marker.exists(), "no command the checkout names ran");
        let tracked = git(&repo, &["rev-parse", "refs/remotes/origin/main"]).unwrap();
        assert_eq!(tracked.trim(), held, "no ref of the checkout moved");
    }

    #[test]
    fn a_base_whose_remote_cannot_be_asked_starts_from_the_last_fetch_and_says_so() {
        let temp = Temp::new();
        let (repo, address, held, _) = behind(&temp);
        let made = git(&repo, &["log", "-1", "--format=%ct", &held]).unwrap();
        for (id, repository, why) in [
            ("gone", Some(format!("{address}-gone")), "ls-remote"),
            ("unnamed", None, "names no `repository` address"),
        ] {
            let mut spec = temp.spec(&repo, id, "{id}");
            spec.base = "origin/main".to_owned();
            spec.repository = repository;
            let house = open(&spec).unwrap();
            assert_eq!(house.base, held);
            let stale = house.stale_base.expect("said");
            assert_eq!(stale.base, "origin/main");
            assert_eq!(stale.committed_at.to_string(), made.trim());
            assert!(stale.reason.contains(why), "{}", stale.reason);
        }
        // A remote that takes the connection and never answers holds the start up to the limit only.
        let silent = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let mut spec = temp.spec(&repo, "silent", "{id}");
        spec.base = "origin/main".to_owned();
        spec.repository = Some(format!("http://{}/x.git", silent.local_addr().unwrap()));
        let run = Runner {
            timeout: Duration::from_secs(5),
            ..Runner::default()
        };
        let house = Worktree::open(&spec, run).unwrap();
        assert_eq!(house.base, held);
        assert!(house.stale_base.is_some());
        // Never fetched, with nothing to ask: there is no commit to start from.
        let mut spec = temp.spec(&repo, "never", "{id}");
        spec.base = "origin/other".to_owned();
        let refused = open(&spec).unwrap_err();
        assert!(refused.contains("never fetched here"), "{refused}");
        // A branch of the checkout is not a remote's, whatever it is called.
        temp.git(&repo, &["branch", "origin/other"]);
        assert_eq!(open(&spec).unwrap().stale_base, None);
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
            let clean = CleanRemote::open(
                &Runner::default(),
                Borrow::of_place(&source(&other)).unwrap(),
                &saved.remote,
            )
            .unwrap();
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
    fn git_is_allowed_ext_for_the_address_a_station_made_and_for_no_other() {
        let made = ai6::station::made_address::ext_address(
            "/usr/local/bin/ai6",
            &format!("4242.{}", "ab".repeat(16)),
        );
        assert_eq!(protocols_of(&made), "ext");
        assert!(is_address(&made));
        for recorded in [
            "ext::sh -c touch% /tmp/x",
            "ext::/bin/sh theater git-stream 1.abababababababababababababababab %S",
        ] {
            assert!(!is_address(recorded), "{recorded}");
            assert_ne!(protocols_of(recorded), "ext", "{recorded}");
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
