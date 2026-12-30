// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Reading a checkout in place through a git directory of the Station's own.
//!
//! A Run at work in the checkout can write everything in it at any moment, its `.git` included,
//! and the Station's commands run as the Station's user. So no Git command of the Station opens
//! the checkout's git directory: [`Place`] makes one, private and thrown away, for each command.
//! Its configuration is written here. What describes the work (`HEAD` and the branch it names,
//! the index, the ignore and attribute lists) is carried over as data, and the objects are read
//! where they are.
//!
//! A worktree copy and a clone are read through one too ([`Place::of_copy`], [`Place::of_clone`]),
//! and what a command writes there is carried back as data (`carry.rs`).

use std::collections::BTreeSet;
use std::fs;
use std::io::{BufRead, Read, Write};
use std::path::{Component, Path, PathBuf};
use std::time::{Duration, Instant};

use crate::carry::dot_git_of;
use crate::clone::{HARDENED_ENV, branch_name as ref_name, filter_drivers, hardened};
use crate::dir::open_in;
use crate::taken::Taken;
use crate::worktree::{
    Failure, Limits, Runner, fail, git_limited, git_path, git_with, is_address, protocols_of,
};

/// The settings of the checkout's own configuration a command is given: how its files are read
/// and how a diff is laid out. None names a program, a remote or another repository.
const KEPT: [&str; 25] = [
    "core.abbrev",
    "core.attributesfile",
    "core.autocrlf",
    "core.bigfilethreshold",
    "core.checkstat",
    "core.eol",
    "core.excludesfile",
    "core.filemode",
    "core.ignorecase",
    "core.longpaths",
    "core.precomposeunicode",
    "core.quotepath",
    "core.safecrlf",
    "core.sparsecheckout",
    "core.sparsecheckoutcone",
    "core.symlinks",
    "core.trustctime",
    "diff.algorithm",
    "diff.context",
    "diff.indentheuristic",
    "diff.interhunkcontext",
    "diff.mnemonicprefix",
    "diff.noprefix",
    "diff.renames",
    "i18n.logoutputencoding",
];

/// Those a copy and a clone are given beside [`KEPT`]: which names a checkout writes, and whether
/// a ref's moves are logged.
const KEPT_WRITING: [&str; 4] = [
    "core.hidedotfiles",
    "core.logallrefupdates",
    "core.protecthfs",
    "core.protectntfs",
];

/// The settings of every command on a copy or a clone: nothing tidies a repository of which only
/// some refs are known here, no second Git runs in a submodule, and an index is one file.
const WRITING: [&str; 8] = [
    "gc.auto=0",
    "maintenance.auto=false",
    "submodule.recurse=false",
    "fetch.recurseSubmodules=false",
    "push.recurseSubmodules=no",
    "core.splitIndex=false",
    "worktree.guessRemote=false",
    "advice.addEmbeddedRepo=false",
];

/// The extensions of a repository's format that change nothing of what is read here, or that
/// [`Settings`] reads.
const EXTENSIONS: [&str; 10] = [
    "compatobjectformat",
    "noop",
    "noop-v1",
    "objectformat",
    "partialclone",
    "preciousobjects",
    "refstorage",
    "relativeworktrees",
    "submodulepathconfig",
    "worktreeconfig",
];

/// The most a file holding one name (`HEAD`, a ref, a `.git` file) or a list of table names is
/// read for: Git writes a few hundred bytes, and a Run may write anything.
const NAME_BYTES: u64 = 64 * 1024;

/// How many refs may name one another before the last names a commit, as in Git.
const REF_LINKS: u8 = 5;

/// How deep configuration files may include one another, as in Git.
pub(crate) const INCLUDES_DEEP: u8 = 10;

/// The variable that says where Git reads and writes objects.
const OBJECTS: &str = "GIT_OBJECT_DIRECTORY";

/// What a file counts for at the least: the block it takes on most file systems.
const BLOCK: u64 = 4096;

/// How much more of a repository may be read for one command, and until when: a Run may make a
/// file there as long as it likes, and a sparse one takes no room where it is.
pub(crate) struct Allowance {
    most: u64,
    left: u64,
    timeout: Duration,
    until: Instant,
    /// What is counted, and the setting that says how much.
    what: &'static str,
}

impl Allowance {
    pub(crate) fn of(run: &Runner) -> Self {
        Self {
            most: run.carry_bytes,
            left: run.carry_bytes,
            timeout: run.timeout,
            until: Instant::now() + run.timeout,
            what: "of a repository that are read for one command (`carry_bytes` of the `git` \
                   safe house)",
        }
    }

    /// Of the objects that are copied for one push or clone.
    pub(crate) fn of_copies(run: &Runner) -> Self {
        Self {
            most: run.copy_bytes,
            left: run.copy_bytes,
            what: "of objects that are copied for one push (`copy_bytes` of the `git` safe house); \
                   none is copied when the Station's temporary directory is on the checkout's file \
                   system",
            ..Self::of(run)
        }
    }

    /// Starts the time again, for what is read later for the same command.
    fn again(&mut self) {
        self.until = Instant::now() + self.timeout;
    }

    /// Takes `bytes` of `path` off what is left.
    pub(crate) fn take(&mut self, path: &Path, bytes: u64) -> Result<(), Failure> {
        if Instant::now() >= self.until {
            return Err(format!(
                "reading {} timed out after {} seconds (`git_timeout_ms` of the `git` safe house); \
                 the work is left where it is",
                path.display(),
                self.timeout.as_secs()
            ));
        }
        self.left = self.left.checked_sub(bytes).ok_or_else(|| {
            format!(
                "{} is past the {} bytes {}; the work is left where it is",
                path.display(),
                self.most,
                self.what
            )
        })?;
        Ok(())
    }

    /// Copies `file`, opened at `path`, to `to`.
    pub(crate) fn copy(
        &mut self,
        path: &Path,
        mut file: &fs::File,
        to: &mut impl Write,
    ) -> Result<(), Failure> {
        let long = file.metadata().map_err(|error| fail(path, error))?.len();
        let counted = long.max(BLOCK);
        self.take(path, counted)?;
        let mut copied = 0;
        let mut chunk = vec![0; long.clamp(BLOCK, 64 * BLOCK) as usize];
        loop {
            let read = file.read(&mut chunk).map_err(|error| fail(path, error))?;
            if read == 0 {
                return Ok(());
            }
            copied += read as u64;
            // One that grows meanwhile counts for what it is now.
            let more = copied.saturating_sub(counted).min(read as u64);
            self.take(path, more)?;
            to.write_all(&chunk[..read])
                .map_err(|error| fail(path, error))?;
        }
    }

    /// What `file`, opened at `path`, holds.
    pub(crate) fn bytes(&mut self, path: &Path, file: &fs::File) -> Result<Vec<u8>, Failure> {
        let mut bytes = Vec::new();
        self.copy(path, file, &mut bytes)?;
        Ok(bytes)
    }

    /// Copies the file `from`, in or below `within`, when there is one, to `to`. A link on the way
    /// there is refused, since what it leads to is not the repository's.
    pub(crate) fn carry(&mut self, within: &Path, from: &Path, to: &Path) -> Result<bool, Failure> {
        match open_in(within, from)? {
            Some(file) => self.carry_open(from, &file, to).map(|()| true),
            None => Ok(false),
        }
    }

    /// Copies `file`, opened at `from`, to `to` with its time of change: Git compares an index's
    /// with those of the files it lists, and reads again one changed as the index was written.
    pub(crate) fn carry_open(
        &mut self,
        from: &Path,
        file: &fs::File,
        to: &Path,
    ) -> Result<(), Failure> {
        let changed = file.metadata().and_then(|meta| meta.modified());
        let mut copy = fs::File::create(to).map_err(|error| fail(to, error))?;
        self.copy(from, file, &mut copy)?;
        changed
            .and_then(|changed| copy.set_modified(changed))
            .map_err(|error| fail(from, error))
    }
}

/// Where a checkout keeps its repository.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Dirs {
    /// Of this checkout alone: `HEAD` and the index.
    pub(crate) own: PathBuf,
    /// Shared by every worktree of the repository: objects, branches, configuration. The same as
    /// `own` but for a linked worktree.
    pub(crate) common: PathBuf,
}

impl Dirs {
    /// Those `top`'s `.git` names, a directory or a file, or `None` when it names none.
    fn of(top: &Path) -> Result<Option<Self>, Failure> {
        let Ok(top) = top.canonicalize().map(git_path) else {
            return Ok(None);
        };
        let dot = top.join(".git");
        let Ok(meta) = fs::metadata(&dot) else {
            return Ok(None);
        };
        let own = if meta.is_dir() {
            dot
        } else {
            let text = name_in(&top, &dot)?.unwrap_or_default();
            let named = text
                .strip_prefix("gitdir:")
                .ok_or_else(|| format!("{} names no git directory", dot.display()))?;
            top.join(named.trim())
        };
        let own = git_path(own.canonicalize().map_err(|error| fail(&own, error))?);
        if name_in(&own, &own.join("HEAD"))?.is_none() {
            return Ok(None);
        }
        let common = match name_in(&own, &own.join("commondir"))? {
            Some(named) => {
                let common = own.join(named.trim());
                git_path(
                    common
                        .canonicalize()
                        .map_err(|error| fail(&common, error))?,
                )
            }
            None => own.clone(),
        };
        Ok(Some(Self { own, common }))
    }

    /// Those of the checkout whose top is `top`, unless they say themselves that they are another
    /// checkout's.
    pub(crate) fn at(top: &Path, run: &Runner) -> Result<Self, Failure> {
        let dirs = Self::of(top)?.ok_or_else(|| not_a_checkout(top))?;
        match dirs.whose(top, run)? {
            Some(other) => Err(format!(
                "the git directory of {} is that of another checkout ({}), so nothing is read \
                 there. Put the checkout's own `.git` back, or, when it was moved, have Git name \
                 it again (`git worktree repair`)",
                top.display(),
                other.display()
            )),
            None => Ok(dirs),
        }
    }

    /// The other checkout these are of, when they say so. A git directory kept elsewhere that
    /// names no checkout (`git init --separate-git-dir`) does not.
    fn whose(&self, top: &Path, run: &Runner) -> Result<Option<PathBuf>, Failure> {
        let there = |path: &Path| path.canonicalize().ok().map(git_path);
        let top = there(top).unwrap_or_else(|| top.to_owned());
        if self.linked() {
            // A repository keeps the git directory of each linked worktree, which names it.
            if self.own.parent() != Some(&*self.common.join("worktrees")) {
                return Ok(Some(self.common.clone()));
            }
            let named = dot_git_of(&self.own).and_then(|dot| there(dot.parent()?));
            return Ok(named.filter(|named| *named != top));
        }
        if self.own.starts_with(&top) {
            return Ok(None);
        }
        if let Some(above) = self.own.parent().filter(|_| self.own.ends_with(".git")) {
            // A directory that holds nothing else is where somebody keeps it.
            for entry in entries(above)? {
                if entry?.file_name() != ".git" {
                    return Ok(Some(above.to_owned()));
                }
            }
        }
        // That of a submodule names its working tree.
        let copy =
            tempfile::NamedTempFile::new().map_err(|error| fail(&std::env::temp_dir(), error))?;
        let config = self.own.join("config");
        if !Allowance::of(run).carry(&self.own, &config, copy.path())? {
            return Ok(None);
        }
        let file = copy.path().to_string_lossy();
        let args = ["config", "--file", &file, "--get", "core.worktree"];
        // It fails when that is not set.
        let named = git_with(run, &std::env::temp_dir(), &args, &[]).unwrap_or_default();
        let named = named.trim_end_matches(['\r', '\n']);
        Ok((!named.is_empty())
            .then(|| there(&self.own.join(named)))
            .flatten()
            .filter(|named| *named != top))
    }

    /// Those of the copy whose git directory is `admin`, `worktrees/<name>` of its repository:
    /// what `admin` says of it itself is not asked.
    pub(crate) fn of_copy(admin: &Path) -> Result<Self, Failure> {
        let common = admin
            .parent()
            .and_then(Path::parent)
            .ok_or_else(|| format!("{} is no copy's git directory", admin.display()))?;
        Ok(Self {
            own: admin.to_owned(),
            common: common.to_owned(),
        })
    }

    /// From where the way to a file in `dir`, `own` or `common`, is looked at for links: the
    /// repository, which `own` of a linked worktree lies in.
    pub(crate) fn root_of(&self, dir: &Path) -> PathBuf {
        if dir.starts_with(&self.common) {
            self.common.clone()
        } else {
            dir.to_owned()
        }
    }

    fn linked(&self) -> bool {
        self.own != self.common
    }
}

/// What a [`Place`] is opened on.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Of<'a> {
    /// A checkout worked on in place, which nothing here writes.
    Checkout,
    /// A worktree copy, or the checkout copies are made from. An object a partial clone lacks is
    /// fetched from this address, which the Station keeps; without one nobody is asked.
    Copy(Option<&'a str>),
    /// The repository copies are made of, for its refs alone.
    Bare,
    /// A clone, whose files are held as committed and go through no filter.
    Clone,
}

/// The top of the checkout that holds `source`: the nearest directory, `source` itself or one
/// above it, whose `.git` names a repository.
pub(crate) fn top_of(source: &Path) -> Result<PathBuf, Failure> {
    for dir in source.ancestors() {
        if Dirs::of(dir)?.is_some() {
            return Ok(dir.to_owned());
        }
        // A repository with no working tree, or the inside of a `.git`.
        if dir.join("HEAD").is_file() && dir.join("objects").is_dir() && dir.join("refs").is_dir() {
            break;
        }
    }
    Err(not_a_checkout(source))
}

pub(crate) fn not_a_checkout(path: &Path) -> Failure {
    format!("{} is not a Git checkout", path.display())
}

/// What the checkout's own configuration says that a command needs, read as data.
#[derive(Default)]
pub(crate) struct Settings {
    /// `-c` arguments: those of [`KEPT`], and Git LFS's filter as `git lfs install` writes it.
    args: Vec<String>,
    /// The filter drivers the checkout defines or changes otherwise.
    pub(crate) drivers: BTreeSet<String>,
    sha256: bool,
    reftable: bool,
    /// `config.worktree` is read too.
    pub(crate) per_worktree: bool,
    pub(crate) bare: bool,
    /// Of a copy or a clone, whose [`KEPT_WRITING`] are taken too.
    writing: bool,
    /// Who else may write the repository, as `core.sharedRepository` says it.
    shared: Option<String>,
    /// Objects may be missing that a remote has.
    partial: bool,
    /// Where Git LFS keeps its files.
    pub(crate) lfs_storage: Option<String>,
    /// A new copy and its repository name each other by relative paths.
    pub(crate) relative: Option<bool>,
    /// The repository says that some do.
    pub(crate) relative_known: bool,
    /// What `@{upstream}` goes by.
    tracking: Vec<String>,
}

impl Settings {
    /// Adds what `file` says, with the files it includes without a condition, `deep` of which
    /// include one another. Git parses a copy, in the Station's git directory `at`: it would read
    /// the file itself without a bound. The repository's own is no link; one it includes may be a
    /// person's, who keeps it as they like.
    fn read(
        &mut self,
        run: &Runner,
        at: &Path,
        (within, file): (Option<&Path>, &Path),
        allowance: &mut Allowance,
        deep: u8,
    ) -> Result<(), Failure> {
        let copy = at.join("config.read");
        let opened = match within {
            Some(within) => open_in(within, file)?,
            None => open_file(file)?,
        };
        let Some(opened) = opened else {
            return Ok(());
        };
        allowance.carry_open(file, &opened, &copy)?;
        let git_dir = format!("--git-dir={}", at.to_string_lossy());
        let copied = copy.to_string_lossy();
        let ask = |args: &[&str]| {
            let mut all = vec![git_dir.as_str(), "config", "--file", &copied, "--null"];
            all.extend(args);
            git_with(run, at, &all, &[]).map_err(|why| format!("{}: {why}", file.display()))
        };
        let listed = ask(&["--list"])?;
        let entries = || listed.split('\0').filter(|entry| !entry.is_empty());
        // Git says where `~` is.
        let included = if entries().any(|entry| entry.starts_with("include.path\n")) {
            ask(&["--type=path", "--get-all", "include.path"])?
        } else {
            String::new()
        };
        let mut included = included.split('\0');
        for entry in entries() {
            // A name alone, with no value, says yes.
            let (name, value) = entry
                .split_once('\n')
                .map_or((entry, None), |(name, value)| (name, Some(value)));
            if name == "include.path" {
                let Some(path) = included.next().filter(|path| !path.is_empty()) else {
                    continue;
                };
                if deep == INCLUDES_DEEP {
                    return Err(format!(
                        "{}: more than {INCLUDES_DEEP} files include one another",
                        file.display()
                    ));
                }
                let path = file.parent().unwrap_or(file).join(path);
                self.read(run, at, (None, &path), allowance, deep + 1)?;
                continue;
            }
            self.take(name, value)
                .map_err(|why| format!("{}: {why}", file.display()))?;
        }
        Ok(())
    }

    fn take(&mut self, name: &str, value: Option<&str>) -> Result<(), Failure> {
        let given = match value {
            Some(value) => format!("{name}={value}"),
            None => name.to_owned(),
        };
        let text = value.unwrap_or("true");
        let yes = matches!(
            text.to_ascii_lowercase().as_str(),
            "true" | "yes" | "on" | "1"
        );
        if KEPT.contains(&name) || (self.writing && KEPT_WRITING.contains(&name)) {
            self.args.extend(["-c".to_owned(), given]);
        } else if let Some((driver, key)) = name
            .strip_prefix("filter.")
            .and_then(|rest| rest.rsplit_once('.'))
        {
            let stock: &[&str] = match key {
                "clean" => &["git-lfs clean -- %f"],
                "smudge" => &["git-lfs smudge -- %f", "git-lfs smudge --skip -- %f"],
                "process" => &["git-lfs filter-process", "git-lfs filter-process --skip"],
                "required" if driver == "lfs" => &["true", "false"],
                _ => return Ok(()),
            };
            if driver == "lfs" && stock.contains(&text) {
                self.args.extend(["-c".to_owned(), given]);
            } else if !driver.contains('=') {
                // `-c` cannot spell the others, and none is needed: a driver runs only when the
                // Station user's own configuration defines it.
                self.drivers.insert(driver.to_owned());
            }
        } else if let Some(extension) = name.strip_prefix("extensions.") {
            match (extension, text) {
                ("objectformat", "sha1") | ("refstorage", "files") => {}
                ("objectformat", "sha256") => self.sha256 = true,
                ("refstorage", "reftable") => self.reftable = true,
                ("objectformat" | "refstorage", _) => {
                    return Err(format!("the {extension} {text:?} is not one read here"));
                }
                ("worktreeconfig", _) => self.per_worktree = yes,
                ("partialclone", _) => self.partial = true,
                ("relativeworktrees", _) => self.relative_known = yes,
                _ if EXTENSIONS.contains(&extension) => {}
                _ => return Err(format!("the repository extension {extension:?} is unknown")),
            }
        } else if name == "core.bare" {
            self.bare = yes;
        } else if name == "core.sharedrepository" {
            // It is written to a configuration, so only what Git knows is taken.
            let known = matches!(
                text.to_ascii_lowercase().as_str(),
                "umask" | "group" | "all" | "world" | "everybody" | "true" | "false"
            ) || (text.len() <= 4 && text.bytes().all(|b| matches!(b, b'0'..=b'7')));
            self.shared = known.then(|| text.to_owned());
        } else if name == "lfs.storage" {
            self.lfs_storage = Some(text.to_owned());
        } else if name == "worktree.userelativepaths" {
            self.relative = Some(yes);
        } else if name.starts_with("remote.") && name.ends_with(".promisor") {
            self.partial |= yes;
        } else if (name.starts_with("branch.")
            && (name.ends_with(".remote") || name.ends_with(".merge")))
            || (name.starts_with("remote.") && name.ends_with(".fetch"))
        {
            if !name.contains('=') {
                self.tracking.extend(["-c".to_owned(), given]);
            }
        } else if name == "core.repositoryformatversion" && !matches!(text, "0" | "1") {
            return Err(format!("the repository format {text:?} is unknown"));
        }
        Ok(())
    }

    /// The configuration of the Station's git directory: only the format of what it holds, and
    /// for a copy or a clone who may write it and the address a missing object is fetched from.
    fn written(&self, promisor: Option<&str>) -> String {
        let mut text = "[core]\n\tbare = false\n".to_owned();
        if let Some(shared) = self.shared.as_ref().filter(|_| self.writing) {
            text.push_str(&format!("\tsharedRepository = {shared}\n"));
        }
        if self.sha256 || self.reftable || promisor.is_some() {
            text.push_str("\trepositoryformatversion = 1\n");
        }
        if let Some(address) = promisor {
            let address = quoted(address);
            text.push_str(&format!(
                "[remote \"origin\"]\n\turl = {address}\n\tpromisor = true\n\
                 \tpartialclonefilter = blob:none\n"
            ));
        }
        if self.sha256 || self.reftable || promisor.is_some() {
            text.push_str("[extensions]\n");
        }
        if promisor.is_some() {
            text.push_str("\tpartialClone = origin\n");
        }
        if self.sha256 {
            text.push_str("\tobjectFormat = sha256\n");
        }
        if self.reftable {
            text.push_str("\trefStorage = reftable\n");
        }
        text
    }
}

/// A checkout read in place, as it was when this was opened, through a git directory of the
/// Station's own. It is removed when dropped.
pub(crate) struct Place {
    /// The Station's own directory, with a name nobody can guess and no one else can write.
    dir: tempfile::TempDir,
    /// `dir`, or for a linked worktree the directory of its own inside it.
    git_dir: PathBuf,
    /// Those of the checkout, whose objects are read where they are.
    pub(crate) dirs: Dirs,
    top: PathBuf,
    /// Where commands run: `top` or a directory in it.
    cwd: PathBuf,
    pub(crate) settings: Settings,
    /// What the commands may reach beyond this machine's files: nothing, or by these protocols.
    env: Vec<(&'static str, String)>,
    cloned: bool,
    /// Whether Git LFS writes the files its pointers name; else the pointers are left.
    large_files: bool,
    /// The repository's directory for them, when it is made here: it is held to be removed.
    _lfs: Option<EmptyDir>,
    /// Where it keeps them, unless the Station user's own configuration says where.
    large_files_in: Option<PathBuf>,
    /// What may still be carried over from the checkout.
    allowance: Allowance,
    pub(crate) run: Runner,
}

impl Place {
    /// The checkout whose top is `top`, for commands that run in `cwd`.
    #[cfg(test)]
    pub(crate) fn open(top: &Path, cwd: &Path, run: Runner) -> Result<Self, Failure> {
        Self::open_on(&Dirs::at(top, &run)?, top, cwd, run, Of::Checkout)
    }

    /// The copy at `path` whose git directory is `admin`; its own `.git` is not looked at.
    pub(crate) fn of_copy(
        admin: &Path,
        path: &Path,
        run: Runner,
        address: Option<&str>,
    ) -> Result<Self, Failure> {
        Self::open_on(&Dirs::of_copy(admin)?, path, path, run, Of::Copy(address))
    }

    /// The clone at `path` whose git directory is `git_dir`.
    pub(crate) fn of_clone(git_dir: &Path, path: &Path, run: Runner) -> Result<Self, Failure> {
        let dirs = Dirs {
            own: git_dir.to_owned(),
            common: git_dir.to_owned(),
        };
        Self::open_on(&dirs, path, path, run, Of::Clone)
    }

    /// The checkout, copy or clone of `dirs` whose working tree is `top`.
    pub(crate) fn open_on(
        dirs: &Dirs,
        top: &Path,
        cwd: &Path,
        run: Runner,
        of: Of<'_>,
    ) -> Result<Self, Failure> {
        let dir = tempfile::Builder::new()
            .prefix("ai6-place-")
            .tempdir()
            .map_err(|error| fail(&std::env::temp_dir(), error))?;
        let git_dir = if dirs.linked() {
            dir.path().join("worktrees").join("place")
        } else {
            dir.path().to_owned()
        };
        for made in [
            dir.path().join("objects"),
            dir.path().join("refs"),
            dir.path().join("info"),
            git_dir.join("info"),
        ] {
            fs::create_dir_all(&made).map_err(|error| fail(&made, error))?;
        }
        // What Git itself writes where the refs are kept elsewhere, until `HEAD` is carried over.
        write(&dir.path().join("HEAD"), "ref: refs/heads/.invalid\n")?;
        if dirs.linked() {
            write(&git_dir.join("HEAD"), "ref: refs/heads/.invalid\n")?;
            write(&git_dir.join("commondir"), "../..\n")?;
        }
        let mut settings = Settings {
            writing: of != Of::Checkout,
            ..Settings::default()
        };
        let mut allowance = Allowance::of(&run);
        let config = dirs.common.join("config");
        let config = (Some(&*dirs.common), &*config);
        settings.read(&run, dir.path(), config, &mut allowance, 0)?;
        if settings.bare && !dirs.linked() && !matches!(of, Of::Clone | Of::Bare) {
            return Err(not_a_checkout(top));
        }
        if settings.per_worktree {
            let config = dirs.own.join("config.worktree");
            let within = dirs.root_of(&dirs.own);
            let config = (Some(&*within), &*config);
            settings.read(&run, dir.path(), config, &mut allowance, 0)?;
        }
        let promisor = match of {
            Of::Copy(Some(address)) if settings.partial && is_address(address) => Some(address),
            _ => None,
        };
        write(&dir.path().join("config"), &settings.written(promisor))?;
        let env = match promisor {
            Some(address) => ("GIT_ALLOW_PROTOCOL", protocols_of(address)),
            None => ("GIT_NO_LAZY_FETCH", "1".to_owned()),
        };
        let mut place = Self {
            dir,
            git_dir,
            dirs: dirs.clone(),
            top: top.to_owned(),
            cwd: cwd.to_owned(),
            settings,
            env: vec![env],
            cloned: of == Of::Clone,
            large_files: false,
            _lfs: None,
            large_files_in: None,
            allowance,
            run,
        };
        place.carry(dirs)?;
        Ok(place)
    }

    /// This, with no time left for what is read from here on.
    #[cfg(test)]
    pub(crate) fn out_of_time(mut self) -> Self {
        self.allowance.timeout = Duration::ZERO;
        self
    }

    /// Carries every ref over too, beside `HEAD` and the branch it names.
    pub(crate) fn with_refs(mut self) -> Result<Self, Failure> {
        if self.settings.reftable {
            return Ok(self);
        }
        self.allowance.again();
        let mut left = vec![PathBuf::from("refs")];
        while let Some(dir) = left.pop() {
            for entry in entries(&self.dirs.common.join(&dir))? {
                let entry = entry?;
                self.allowance.take(&entry.path(), 0)?;
                let name = dir.join(entry.file_name());
                if entry.file_type().is_ok_and(|kind| kind.is_dir()) {
                    left.push(name);
                    continue;
                }
                // Not one Git has a lock on, nor one it would not read.
                let Some(name) = name
                    .to_str()
                    .map(|name| name.replace('\\', "/"))
                    .filter(|name| ref_name(name))
                else {
                    continue;
                };
                let to = self.dir.path().join(&name);
                let Some(text) =
                    name_in(&self.dirs.common, &entry.path())?.filter(|_| !to.exists())
                else {
                    continue;
                };
                let line = match text.strip_prefix("ref:").map(str::trim) {
                    Some(target) if target.starts_with("refs/") && ref_name(target) => {
                        format!("ref: {target}\n")
                    }
                    None if is_id(&text) => format!("{text}\n"),
                    _ => continue,
                };
                self.allowance.take(&entry.path(), BLOCK)?;
                if let Some(above) = to.parent() {
                    fs::create_dir_all(above).map_err(|error| fail(above, error))?;
                }
                write(&to, &line)?;
            }
        }
        // A ref packed since is in the list as it is now.
        carry_packed(&self.dirs.common, self.dir.path(), &mut self.allowance)?;
        let within = self.dirs.root_of(&self.dirs.own);
        for own in ["ORIG_HEAD", "FETCH_HEAD"] {
            self.allowance
                .carry(&within, &self.dirs.own.join(own), &self.git_dir.join(own))?;
        }
        Ok(self)
    }

    /// Carries over what the ref `name` was before, as its log says.
    pub(crate) fn with_log(mut self, name: &str) -> Result<Self, Failure> {
        if !self.settings.reftable && ref_name(name) {
            self.allowance.again();
            let to = self.dir.path().join("logs").join(name);
            if let Some(above) = to.parent() {
                fs::create_dir_all(above).map_err(|error| fail(above, error))?;
            }
            let log = self.dirs.common.join("logs").join(name);
            self.allowance.carry(&self.dirs.common, &log, &to)?;
        }
        Ok(self)
    }

    /// Carries over what a revision with `@{` in it goes by: the logs, and what each branch
    /// follows.
    pub(crate) fn with_history(mut self) -> Result<Self, Failure> {
        let tracking = std::mem::take(&mut self.settings.tracking);
        self.settings.args.extend(tracking);
        if self.settings.reftable {
            return Ok(self);
        }
        self.allowance.again();
        let logs = self.git_dir.join("logs");
        fs::create_dir_all(&logs).map_err(|error| fail(&logs, error))?;
        self.allowance.carry(
            &self.dirs.root_of(&self.dirs.own),
            &self.dirs.own.join("logs/HEAD"),
            &logs.join("HEAD"),
        )?;
        let mut left = vec![PathBuf::from("logs/refs")];
        while let Some(dir) = left.pop() {
            let to = self.dir.path().join(&dir);
            self.allowance.take(&self.dirs.common.join(&dir), BLOCK)?;
            fs::create_dir_all(&to).map_err(|error| fail(&to, error))?;
            for entry in entries(&self.dirs.common.join(&dir))? {
                let entry = entry?;
                self.allowance.take(&entry.path(), 0)?;
                if entry.file_type().is_ok_and(|kind| kind.is_dir()) {
                    left.push(dir.join(entry.file_name()));
                } else {
                    self.allowance.carry(
                        &self.dirs.common,
                        &entry.path(),
                        &to.join(entry.file_name()),
                    )?;
                }
            }
        }
        Ok(self)
    }

    /// Lets `remote` be asked, at `address`, whose branches it keeps as Git does.
    pub(crate) fn with_remote(mut self, remote: &str, address: &str) -> Result<Self, Failure> {
        if remote.contains('=') {
            return Err(format!(
                "the remote {remote:?} is not one Git can be told of"
            ));
        }
        for setting in [
            format!("remote.{remote}.url={address}"),
            format!("remote.{remote}.fetch=+refs/heads/*:refs/remotes/{remote}/*"),
        ] {
            self.settings.args.extend(["-c".to_owned(), setting]);
        }
        self.env.push(("GIT_ALLOW_PROTOCOL", protocols_of(address)));
        Ok(self)
    }

    /// Has Git LFS write the files its pointers name, and keep what it stores where the repository
    /// does. One that is not there is asked of the repository at `address`, without one of nobody.
    pub(crate) fn with_large_files(mut self, address: Option<&str>) -> Result<Self, Failure> {
        #[cfg(unix)]
        use std::os::unix::fs::symlink as link_dir;
        // Windows lets only some users.
        #[cfg(windows)]
        use std::os::windows::fs::symlink_dir as link_dir;
        self.large_files = true;
        if let Some(address) = address {
            self = self.with_remote("origin", address)?;
        }
        // The project's `.lfsconfig` names a server too, and a Run can write it. A setting goes
        // before it, an empty one as well; the Station user's own goes before both.
        if self.own_setting("lfs.url").is_none() {
            let server = match address {
                // As the Station user's `url.<base>.insteadOf` has it.
                Some(_) => large_files_of(
                    self.run_in(self.dir(), &["ls-remote", "--get-url", "origin"], &[])?
                        .trim(),
                ),
                None => String::new(),
            };
            let setting = format!("lfs.url={server}");
            self.settings.args.extend(["-c".to_owned(), setting]);
        }
        let own = self.own_setting("lfs.storage");
        let named = self.settings.lfs_storage.clone().or_else(|| own.clone());
        let common = &self.dirs.common;
        let storage = common.join(named.as_deref().unwrap_or("lfs"));
        if own.is_none_or(|own| common.join(own) != storage) {
            lies_in(common, &storage)?;
            self.large_files_in = Some(storage.clone());
            self.large_files_are_its_own()?;
        }
        if named.is_none() {
            // A setting would also be taken for where a remote on this machine keeps its files.
            let made = EmptyDir::make(&storage)?;
            if link_dir(&storage, self.dir.path().join("lfs")).is_ok() {
                self._lfs = made;
                return Ok(self);
            }
        }
        let config = self.dir.path().join("config");
        let mut text = fs::read_to_string(&config).map_err(|error| fail(&config, error))?;
        let storage = quoted(&storage.to_string_lossy());
        text.push_str(&format!("[lfs]\n\tstorage = {storage}\n"));
        write(&config, &text)?;
        Ok(self)
    }

    /// Refuses when there is a link among the files of Git LFS the repository keeps, which would
    /// have Git LFS read or write a file elsewhere.
    pub(crate) fn large_files_are_its_own(&self) -> Result<(), Failure> {
        let Some(storage) = &self.large_files_in else {
            return Ok(());
        };
        let mut allowance = Allowance::of(&self.run);
        // Each is kept as `ab/cd/abcd…`.
        let mut left = vec![(storage.join("objects"), 0)];
        while let Some((dir, deep)) = left.pop() {
            for entry in entries(&dir)? {
                let entry = entry?;
                let path = entry.path();
                allowance.take(&path, 0)?;
                let kind = entry.file_type().map_err(|error| fail(&path, error))?;
                if kind.is_symlink() {
                    return Err(format!(
                        "{} is a link among the files of Git LFS, so they are not read or written \
                         there: put the file itself in its place, or remove it",
                        path.display()
                    ));
                }
                if kind.is_dir() && deep < 2 {
                    left.push((path, deep + 1));
                }
            }
        }
        Ok(())
    }

    /// What the Station user's own configuration says of `key`.
    pub(crate) fn own_setting(&self, key: &str) -> Option<String> {
        let dir = self.dir.path();
        let git_dir = format!("--git-dir={}", dir.to_string_lossy());
        git_with(&self.run, dir, &[&git_dir, "config", "--get", key], &[])
            .ok()
            .map(|value| value.trim_end_matches(['\r', '\n']).to_owned())
    }

    /// The Station's git directory, or for a linked worktree and a copy that of its own in it.
    pub(crate) fn git_dir(&self) -> &Path {
        &self.git_dir
    }

    /// The Station's git directory, which holds the refs.
    pub(crate) fn dir(&self) -> &Path {
        self.dir.path()
    }

    pub(crate) fn top(&self) -> &Path {
        &self.top
    }

    pub(crate) fn reftable(&self) -> bool {
        self.settings.reftable
    }

    /// Copies what describes the work from the checkout's git directory into this one.
    fn carry(&mut self, dirs: &Dirs) -> Result<(), Failure> {
        let to = self.dir.path().to_owned();
        if self.settings.reftable {
            carry_tables(&dirs.common, &to, &mut self.allowance)?;
            if dirs.linked() {
                carry_tables(&dirs.own, &self.git_dir, &mut self.allowance)?;
            }
        } else {
            self.carry_ref("HEAD", &dirs.own, &self.git_dir, 0)?;
            // After the branch's own file: Git packs a ref before it removes that file.
            carry_packed(&dirs.common, &to, &mut self.allowance)?;
        }
        carry_shallow(&dirs.common, &to.join("shallow"), &mut self.allowance)?;
        for shared in ["info/exclude", "info/attributes"] {
            self.allowance
                .carry(&dirs.common, &dirs.common.join(shared), &to.join(shared))?;
        }
        let within = dirs.root_of(&dirs.own);
        for own in ["index", "info/sparse-checkout"] {
            self.allowance
                .carry(&within, &dirs.own.join(own), &self.git_dir.join(own))?;
        }
        // The rest of a split index.
        for entry in entries(&dirs.own)? {
            let entry = entry?;
            self.allowance.take(&entry.path(), 0)?;
            let name = entry.file_name();
            if name.to_string_lossy().starts_with("sharedindex.") {
                self.allowance
                    .carry(&within, &entry.path(), &self.git_dir.join(&name))?;
            }
        }
        Ok(())
    }

    /// A copy of the repository's own configuration as it is now, for `git config` to read.
    pub(crate) fn config_now(&self) -> Result<PathBuf, Failure> {
        let copy = self.dir.path().join("config.read");
        let config = self.dirs.common.join("config");
        if Allowance::of(&self.run).carry(&self.dirs.common, &config, &copy)? {
            Ok(copy)
        } else {
            Err(format!("{} is gone", config.display()))
        }
    }

    /// Carries the ref `name` of `from` over to `to`, and the one it names. One with no file of
    /// its own is left to `packed-refs`.
    fn carry_ref(&self, name: &str, from: &Path, to: &Path, links: u8) -> Result<(), Failure> {
        let file = from.join(name);
        let Some(text) = name_in(&self.dirs.root_of(from), &file)? else {
            return Ok(());
        };
        let line = if let Some(target) = text.strip_prefix("ref:") {
            let target = target.trim();
            // It becomes a path below the Station's directory.
            if !target.starts_with("refs/") || !ref_name(target) || links == REF_LINKS {
                return Err(format!("{} names no ref Git allows", file.display()));
            }
            self.carry_ref(target, &self.dirs.common, self.dir.path(), links + 1)?;
            format!("ref: {target}\n")
        } else if is_id(&text) {
            format!("{text}\n")
        } else {
            return Err(format!("{} holds no commit and no ref", file.display()));
        };
        let file = to.join(name);
        if let Some(above) = file.parent() {
            fs::create_dir_all(above).map_err(|error| fail(above, error))?;
        }
        write(&file, &line)
    }

    /// Runs `git args` with `env` on the checkout.
    pub(crate) fn run(&self, args: &[&str], env: &[(&str, String)]) -> Result<String, Failure> {
        self.run_in(&self.cwd, args, env)
    }

    /// [`Self::run`] where Git reads the objects that were `taken`, and writes those it makes
    /// beside them.
    pub(crate) fn run_on(
        &self,
        taken: &Taken,
        args: &[&str],
        env: &[(&str, String)],
    ) -> Result<String, Failure> {
        let mut env = env.to_vec();
        let objects = taken.objects().to_string_lossy().into_owned();
        env.push((OBJECTS, objects));
        self.run(args, &env)
    }

    pub(crate) fn run_in(
        &self,
        cwd: &Path,
        args: &[&str],
        env: &[(&str, String)],
    ) -> Result<String, Failure> {
        self.git(cwd, args, env, None, &self.run.limits())
    }

    /// The first `bytes` and a little more of what `git args` prints: it is stopped there.
    pub(crate) fn run_first(&self, args: &[&str], bytes: usize) -> Result<String, Failure> {
        let limits = Limits {
            // So that a character cut in two is past `bytes`.
            output: bytes.saturating_add(4),
            cut: true,
            ..self.run.limits()
        };
        self.git(&self.cwd, args, &[], None, &limits)
    }

    /// Runs `git args` with `input` on its standard input.
    pub(crate) fn input(&self, args: &[&str], input: &[u8]) -> Result<String, Failure> {
        self.git(&self.cwd, args, &[], Some(input), &self.run.limits())
    }

    fn git(
        &self,
        cwd: &Path,
        args: &[&str],
        env: &[(&str, String)],
        input: Option<&[u8]>,
        limits: &Limits,
    ) -> Result<String, Failure> {
        let mut all = vec![
            format!("--git-dir={}", self.git_dir.to_string_lossy()),
            format!("--work-tree={}", self.top.to_string_lossy()),
        ];
        all.extend(self.settings.args.iter().cloned());
        if self.cloned {
            all.extend(hardened(&self.git_dir, filter_drivers(&self.run), true));
        } else {
            all.extend(hardened(&self.git_dir, &self.settings.drivers, false));
        }
        if self.settings.writing {
            for setting in WRITING {
                all.extend(["-c".to_owned(), setting.to_owned()]);
            }
        }
        all.extend(args.iter().map(|arg| (*arg).to_owned()));
        // To say whether a submodule's files changed Git runs a second Git in it, by the
        // configuration there; `changed_submodules` says it instead. The last of these wins.
        if let Some(command @ ("diff" | "status")) = args.first().copied() {
            all.push("--ignore-submodules=dirty".to_owned());
            if command == "diff" {
                all.push("--submodule=short".to_owned());
            }
        }
        let all: Vec<&str> = all.iter().map(String::as_str).collect();
        let mut env = env.to_vec();
        if !env.iter().any(|(key, _)| *key == OBJECTS) {
            env.push((OBJECTS, self.objects().to_string_lossy().into_owned()));
        }
        if !self.large_files {
            env.push((HARDENED_ENV.0, HARDENED_ENV.1.to_owned()));
        }
        env.extend(self.env.iter().cloned());
        git_limited(cwd, &all, &env, input, limits)
    }

    /// The object directory of the checkout's repository.
    pub(crate) fn objects(&self) -> PathBuf {
        self.dirs.common.join("objects")
    }

    /// The name of the hash its objects have.
    pub(crate) fn format(&self) -> &'static str {
        if self.settings.sha256 {
            "sha256"
        } else {
            "sha1"
        }
    }

    /// The submodules, by path, whose files differ from what they have checked out, new files
    /// counted when `untracked`; each is read in place in its turn, and those inside it. The
    /// whole look has the time of one command.
    pub(crate) fn changed_submodules(&self, untracked: bool) -> Result<Vec<String>, Failure> {
        self.submodules_until(untracked, Instant::now() + self.run.timeout)
    }

    fn submodules_until(&self, untracked: bool, until: Instant) -> Result<Vec<String>, Failure> {
        let mut changed = Vec::new();
        for (path, _) in self.submodules(&[])? {
            if Instant::now() >= until {
                return Err(format!(
                    "the submodules of {} took longer than {} seconds to look at",
                    self.top.display(),
                    self.run.timeout.as_secs()
                ));
            }
            let Some(sub) = self.submodule_at(&path) else {
                continue;
            };
            let Some(dirs) = Dirs::of(&sub)? else {
                continue;
            };
            // Another repository's is not looked at, so what is there is not known to be saved.
            if self.not_ours(&sub, &dirs).is_some() {
                changed.push(path);
                continue;
            }
            let inner = self.submodule(&sub, &dirs)?;
            let files = if untracked { "all" } else { "no" };
            let status = inner.run(
                &[
                    "status",
                    "--porcelain",
                    &format!("--untracked-files={files}"),
                ],
                &[],
            )?;
            if !status.trim().is_empty() || !inner.submodules_until(untracked, until)?.is_empty() {
                changed.push(path);
            }
        }
        changed.dedup();
        Ok(changed)
    }

    /// The submodules the index lists that `paths` takes (every one without any), each by its path
    /// with the commit listed.
    fn submodules(&self, paths: &[String]) -> Result<Vec<(String, String)>, Failure> {
        let mut args = vec!["ls-files", "--stage", "-z", "--"];
        args.extend(paths.iter().map(String::as_str));
        Ok(self
            .run_in(&self.top, &args, &[])?
            .split('\0')
            .filter_map(|entry| entry.strip_prefix("160000 ")?.split_once('\t'))
            .map(|(listed, path)| {
                let commit = listed.split(' ').next().unwrap_or_default();
                (path.to_owned(), commit.to_owned())
            })
            .collect())
    }

    /// The submodule at `sub`, read from `dirs`, which were looked at: what its `.git` names since
    /// is not asked.
    fn submodule(&self, sub: &Path, dirs: &Dirs) -> Result<Self, Failure> {
        #[cfg(test)]
        crate::place_tests::meanwhile("a submodule is read");
        Self::open_on(dirs, sub, sub, self.run, Of::Checkout)
    }

    /// Where the submodule `path` is, or `None` when it is not checked out, or by a link that
    /// leads out of the checkout.
    fn submodule_at(&self, path: &str) -> Option<PathBuf> {
        let named = Path::new(path);
        let within = named
            .components()
            .all(|part| matches!(part, Component::Normal(_)));
        let sub = git_path(self.top.join(named).canonicalize().ok()?);
        let top = git_path(self.top.canonicalize().ok()?);
        (within && sub != top && sub.starts_with(&top)).then_some(sub)
    }

    /// Why the submodule at `sub`, whose `.git` names `dirs`, is not read: they are neither in this
    /// repository, where `git submodule` keeps them, nor in the working tree.
    fn not_ours(&self, sub: &Path, dirs: &Dirs) -> Option<Failure> {
        let ours: Vec<PathBuf> = [&self.dirs.common, &self.top]
            .into_iter()
            .filter_map(|dir| dir.canonicalize().ok().map(git_path))
            .collect();
        let strange = [&dirs.own, &dirs.common]
            .into_iter()
            .find(|dir| !ours.iter().any(|ours| dir.starts_with(ours)))?;
        Some(format!(
            "{} names {}, which is outside this checkout's repository: nothing is saved, and the \
             work is left where it is. Have the submodule keep its repository here (`git \
             submodule absorbgitdirs`), or remove that `.git`",
            sub.join(".git").display(),
            strange.display()
        ))
    }

    /// Stages all that changed in the working tree, as `git add --all` does, but what `left_out`
    /// (pathspecs) names. Git asks a second Git in a submodule, by the configuration there,
    /// whether it changed: so each is left out, and its commit is read as data.
    pub(crate) fn add_all(&self, left_out: &[String]) -> Result<(), Failure> {
        let mut paths = vec![".".to_owned()];
        paths.extend_from_slice(left_out);
        let submodules = self.submodules(&paths)?;
        paths.extend(
            submodules
                .iter()
                .map(|(path, _)| format!(":(exclude,literal){path}")),
        );
        let mut args = vec!["add", "--all", "--"];
        args.extend(paths.iter().map(String::as_str));
        self.run_in(&self.top, &args, &[])?;
        for (path, listed) in &submodules {
            let update = |args: &[&str]| self.run_in(&self.top, args, &[]).map(drop);
            match fs::symlink_metadata(self.top.join(path)) {
                Ok(meta) if meta.is_dir() => {
                    let sub = match self.submodule_at(path) {
                        Some(sub) => Dirs::of(&sub).ok().flatten().map(|dirs| (sub, dirs)),
                        None => None,
                    };
                    if let Some((sub, dirs)) = &sub
                        && let Some(why) = self.not_ours(sub, dirs)
                    {
                        return Err(why);
                    }
                    let commit = sub
                        .and_then(|(sub, dirs)| self.submodule(&sub, &dirs).ok())
                        .and_then(|sub| sub.run(&["rev-parse", "--verify", "HEAD"], &[]).ok());
                    if let Some(commit) = commit.as_deref().map(str::trim)
                        && commit != listed
                    {
                        update(&[
                            "update-index",
                            "--cacheinfo",
                            &format!("160000,{commit},{path}"),
                        ])?;
                    }
                }
                there => {
                    update(&["update-index", "--force-remove", "--", path])?;
                    if there.is_ok() {
                        update(&["add", "--", &format!(":(literal){path}")])?;
                    }
                }
            }
        }
        Ok(())
    }
}

/// Where Git LFS finds the files of the repository at `address`.
pub(crate) fn large_files_of(address: &str) -> String {
    match address.split_once("://") {
        Some(("http" | "https" | "git", _)) => {
            let address = address.trim_end_matches('/');
            let git = if address.ends_with(".git") {
                ""
            } else {
                ".git"
            };
            format!("{address}{git}/info/lfs")
        }
        // Windows' `C:/…` reads as a host's name.
        None if Path::new(address).is_absolute() => {
            let path = address
                .replace('\\', "/")
                .replace('%', "%25")
                .replace('#', "%23")
                .replace('?', "%3F");
            format!("file:///{}", path.trim_start_matches('/'))
        }
        // By `ssh` the server itself says where.
        _ => address.to_owned(),
    }
}

/// A directory made for a command, which goes again when nothing was put in it.
struct EmptyDir(PathBuf);

impl EmptyDir {
    /// Makes `dir`, or answers `None` when it is there.
    fn make(dir: &Path) -> Result<Option<Self>, Failure> {
        match fs::create_dir(dir) {
            Ok(()) => Ok(Some(Self(dir.to_owned()))),
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => Ok(None),
            Err(error) => Err(fail(dir, error)),
        }
    }
}

impl Drop for EmptyDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir(&self.0);
    }
}

/// `value` as a configuration file holds it.
pub(crate) fn quoted(value: &str) -> String {
    let value = value
        .replace('\\', "\\\\")
        .replace('"', "\\\"")
        .replace('\n', "\\n");
    format!("\"{value}\"")
}

/// Whether `text` is the ID of an object.
pub(crate) fn is_id(text: &str) -> bool {
    matches!(text.len(), 40 | 64) && text.bytes().all(|b| b.is_ascii_hexdigit())
}

/// What the directory `dir` holds, nothing when there is none, one entry read at a time: a Run may
/// put any number there, so a walk takes each off its [`Allowance`].
pub(crate) fn entries(
    dir: &Path,
) -> Result<impl Iterator<Item = Result<fs::DirEntry, Failure>>, Failure> {
    let listed = match fs::read_dir(dir) {
        Ok(listed) => Some(listed),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => None,
        Err(error) => return Err(fail(dir, error)),
    };
    let dir = dir.to_owned();
    Ok(listed
        .into_iter()
        .flatten()
        .map(move |entry| entry.map_err(|error| fail(&dir, error))))
}

/// Opens the regular file `path`, or `None` when there is none. A Run may put a pipe or a device
/// there, which would hold the Station for ever: it is refused, and opening one does not wait.
pub(crate) fn open_file(path: &Path) -> Result<Option<fs::File>, Failure> {
    use std::io::ErrorKind::{NotADirectory, NotFound};
    let absent = |error: &std::io::Error| matches!(error.kind(), NotFound | NotADirectory);
    let strange = || format!("{} is not a regular file", path.display());
    match fs::metadata(path) {
        Err(error) if absent(&error) => return Ok(None),
        Err(error) => return Err(fail(path, error)),
        // Git leaves the empty directories of refs it removed.
        Ok(meta) if meta.is_dir() => return Ok(None),
        Ok(meta) if !meta.is_file() => return Err(strange()),
        Ok(_) => {}
    }
    let mut options = fs::OpenOptions::new();
    options.read(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::custom_flags(
        &mut options,
        rustix::fs::OFlags::NONBLOCK.bits().cast_signed(),
    );
    let file = match options.open(path) {
        Err(error) if absent(&error) => return Ok(None),
        opened => opened.map_err(|error| fail(path, error))?,
    };
    if !file
        .metadata()
        .map_err(|error| fail(path, error))?
        .is_file()
    {
        return Err(strange());
    }
    Ok(Some(file))
}

/// Refuses `storage`, where a repository keeps the files of Git LFS, when it leads out of the
/// repository `common`: a Run can write the configuration that names it, and links in it.
fn lies_in(common: &Path, storage: &Path) -> Result<(), Failure> {
    let ours = common.canonicalize().map_err(|error| fail(common, error))?;
    for part in ["", "objects", "tmp"] {
        // What is not there yet is made where the last directory that is leads to.
        let mut there = storage.join(part);
        let real = loop {
            if there.components().any(|part| part == Component::ParentDir) {
                break there.canonicalize().ok();
            }
            match there.canonicalize() {
                Ok(real) => break Some(real),
                Err(_) if fs::symlink_metadata(&there).is_ok() => break None,
                Err(_) => {
                    if !there.pop() {
                        break None;
                    }
                }
            }
        };
        if !real.is_some_and(|real| real.starts_with(&ours)) {
            return Err(format!(
                "{} keeps the files of Git LFS in {}, outside itself, so they are not read or \
                 written there. When they are to be there, say so in the Station user's own \
                 configuration (`git config --global lfs.storage DIRECTORY`)",
                common.display(),
                storage.display()
            ));
        }
    }
    Ok(())
}

/// The text of a file in or below `within` that holds a name or two, trimmed, or `None` when there
/// is no such file.
pub(crate) fn name_in(within: &Path, path: &Path) -> Result<Option<String>, Failure> {
    let Some(file) = open_in(within, path)? else {
        return Ok(None);
    };
    let mut bytes = Vec::new();
    file.take(NAME_BYTES + 1)
        .read_to_end(&mut bytes)
        .map_err(|error| fail(path, error))?;
    if bytes.len() as u64 > NAME_BYTES {
        return Err(format!("{} is not a file Git writes", path.display()));
    }
    String::from_utf8(bytes)
        .map(|text| Some(text.trim().to_owned()))
        .map_err(|_| format!("{} is not a file Git writes", path.display()))
}

/// Copies the refs `own` keeps as tables. Git replaces tables while they are read, so a list that
/// names one that is gone is read again.
fn carry_tables(own: &Path, to: &Path, allowance: &mut Allowance) -> Result<(), Failure> {
    let (from, to) = (own.join("reftable"), to.join("reftable"));
    fs::create_dir_all(&to).map_err(|error| fail(&to, error))?;
    let list = from.join("tables.list");
    for _ in 0..REF_LINKS {
        let names = name_in(own, &list)?.unwrap_or_default();
        let mut whole = true;
        for name in names.lines() {
            let mut parts = Path::new(name).components();
            if !matches!(
                (parts.next(), parts.next()),
                (Some(Component::Normal(_)), None)
            ) || name.contains(['/', '\\', ':'])
            {
                return Err(format!("{} names no table of refs", list.display()));
            }
            whole &= allowance.carry(own, &from.join(name), &to.join(name))?;
        }
        if whole {
            return write(&to.join("tables.list"), &format!("{names}\n"));
        }
    }
    Err(format!("{} changed at every reading", list.display()))
}

/// Copies the list of packed refs of the repository `common` into `to`.
fn carry_packed(common: &Path, to: &Path, allowance: &mut Allowance) -> Result<(), Failure> {
    let (from, to) = (common.join("packed-refs"), to.join("packed-refs"));
    if !allowance.carry(common, &from, &to)? {
        return Ok(());
    }
    every_line(&from, &to, |line| {
        line.starts_with(b"#")
            || line.strip_prefix(b"^").is_some_and(is_id_line)
            || line
                .iter()
                .position(|byte| *byte == b' ')
                .is_some_and(|at| is_id_line(&line[..at]) && at + 1 < line.len())
    })
}

/// Copies the list of commits where the history of the repository `common` ends to `to`.
pub(crate) fn carry_shallow(
    common: &Path,
    to: &Path,
    allowance: &mut Allowance,
) -> Result<(), Failure> {
    let from = common.join("shallow");
    if !allowance.carry(common, &from, to)? {
        return Ok(());
    }
    every_line(&from, to, is_id_line)
}

fn is_id_line(line: &[u8]) -> bool {
    std::str::from_utf8(line).is_ok_and(is_id)
}

/// Checks each line of `copy`, that of the file `from`, by `known`: Git prints one it does not
/// know, and it may be of a file that is not the repository's.
///
/// A line holds one name, so it is read for [`NAME_BYTES`] as a file with one is.
fn every_line(from: &Path, copy: &Path, known: impl Fn(&[u8]) -> bool) -> Result<(), Failure> {
    let file = fs::File::open(copy).map_err(|error| fail(copy, error))?;
    let mut file = std::io::BufReader::new(file);
    let mut line = Vec::new();
    for at in 1_u64.. {
        line.clear();
        let read = file
            .by_ref()
            .take(NAME_BYTES + 1)
            .read_until(b'\n', &mut line)
            .map_err(|error| fail(copy, error))?;
        if read == 0 {
            break;
        }
        let wrong = if line.last() == Some(&b'\n') {
            line.pop();
            (!line.is_empty() && !known(&line)).then_some("of another kind")
        } else if read as u64 > NAME_BYTES {
            Some("too long")
        } else {
            (!known(&line)).then_some("of another kind")
        };
        if let Some(wrong) = wrong {
            return Err(format!(
                "{} is not a file Git writes: line {at} is {wrong}",
                from.display()
            ));
        }
    }
    Ok(())
}

pub(crate) fn write(path: &Path, text: &str) -> Result<(), Failure> {
    fs::write(path, text).map_err(|error| fail(path, error))
}
