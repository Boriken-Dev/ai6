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

use std::collections::BTreeSet;
use std::fs;
use std::io::Read;
use std::path::{Component, Path, PathBuf};
use std::time::Instant;

use crate::clone::{HARDENED_ENV, branch_name as ref_name, hardened};
use crate::worktree::{Failure, Runner, fail, git_limited, git_path, git_with};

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

/// Where a checkout keeps its repository.
struct Dirs {
    /// Of this checkout alone: `HEAD` and the index.
    own: PathBuf,
    /// Shared by every worktree of the repository: objects, branches, configuration. The same as
    /// `own` but for a linked worktree.
    common: PathBuf,
}

impl Dirs {
    /// Those `top`'s `.git` names, a directory or a file, or `None` when it names none.
    fn of(top: &Path) -> Result<Option<Self>, Failure> {
        let dot = top.join(".git");
        let Ok(meta) = fs::metadata(&dot) else {
            return Ok(None);
        };
        let own = if meta.is_dir() {
            dot
        } else {
            let text = name_in(&dot)?.unwrap_or_default();
            let named = text
                .strip_prefix("gitdir:")
                .ok_or_else(|| format!("{} names no git directory", dot.display()))?;
            top.join(named.trim())
        };
        let own = git_path(own.canonicalize().map_err(|error| fail(&own, error))?);
        if name_in(&own.join("HEAD"))?.is_none() {
            return Ok(None);
        }
        let common = match name_in(&own.join("commondir"))? {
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

    fn linked(&self) -> bool {
        self.own != self.common
    }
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

fn not_a_checkout(path: &Path) -> Failure {
    format!("{} is not a Git checkout", path.display())
}

/// What the checkout's own configuration says that a command needs, read as data.
#[derive(Default)]
struct Settings {
    /// `-c` arguments: those of [`KEPT`], and Git LFS's filter as `git lfs install` writes it.
    args: Vec<String>,
    /// The filter drivers the checkout defines or changes otherwise.
    drivers: BTreeSet<String>,
    sha256: bool,
    reftable: bool,
    /// `config.worktree` is read too.
    per_worktree: bool,
    bare: bool,
}

impl Settings {
    /// Adds what `file` says, with the files it includes. `at` is the Station's git directory,
    /// where Git runs to parse it.
    fn read(&mut self, run: &Runner, at: &Path, file: &Path) -> Result<(), Failure> {
        if !file.exists() {
            return Ok(());
        }
        let listed = git_with(
            run,
            at,
            &[
                &format!("--git-dir={}", at.to_string_lossy()),
                "config",
                "--file",
                &file.to_string_lossy(),
                "--includes",
                "--null",
                "--list",
            ],
            &[],
        )?;
        for entry in listed.split('\0').filter(|entry| !entry.is_empty()) {
            // A name alone, with no value, says yes.
            let (name, value) = entry
                .split_once('\n')
                .map_or((entry, None), |(name, value)| (name, Some(value)));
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
        if KEPT.contains(&name) {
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
                _ if EXTENSIONS.contains(&extension) => {}
                _ => return Err(format!("the repository extension {extension:?} is unknown")),
            }
        } else if name == "core.bare" {
            self.bare = yes;
        } else if name == "core.repositoryformatversion" && !matches!(text, "0" | "1") {
            return Err(format!("the repository format {text:?} is unknown"));
        }
        Ok(())
    }

    /// The configuration of the Station's git directory: only the format of what it holds.
    fn written(&self) -> String {
        let mut text = "[core]\n\tbare = false\n".to_owned();
        if self.sha256 || self.reftable {
            text.push_str("\trepositoryformatversion = 1\n[extensions]\n");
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
    /// The checkout's repository, whose objects are read where they are.
    common: PathBuf,
    top: PathBuf,
    /// Where commands run: `top` or a directory in it.
    cwd: PathBuf,
    settings: Settings,
    run: Runner,
}

impl Place {
    /// The checkout whose top is `top`, for commands that run in `cwd`.
    pub(crate) fn open(top: &Path, cwd: &Path, run: Runner) -> Result<Self, Failure> {
        let dirs = Dirs::of(top)?.ok_or_else(|| not_a_checkout(top))?;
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
        let mut settings = Settings::default();
        settings.read(&run, dir.path(), &dirs.common.join("config"))?;
        if settings.bare && !dirs.linked() {
            return Err(not_a_checkout(top));
        }
        if settings.per_worktree {
            settings.read(&run, dir.path(), &dirs.own.join("config.worktree"))?;
        }
        write(&dir.path().join("config"), &settings.written())?;
        let place = Self {
            dir,
            git_dir,
            common: dirs.common.clone(),
            top: top.to_owned(),
            cwd: cwd.to_owned(),
            settings,
            run,
        };
        place.carry(&dirs)?;
        Ok(place)
    }

    /// Copies what describes the work from the checkout's git directory into this one.
    fn carry(&self, dirs: &Dirs) -> Result<(), Failure> {
        let to = self.dir.path();
        if self.settings.reftable {
            carry_tables(&dirs.common, to)?;
            if dirs.linked() {
                carry_tables(&dirs.own, &self.git_dir)?;
            }
        } else {
            self.carry_ref("HEAD", &dirs.own, &self.git_dir, 0)?;
            // After the branch's own file: Git packs a ref before it removes that file.
            carry_file(&dirs.common.join("packed-refs"), &to.join("packed-refs"))?;
        }
        for shared in ["shallow", "info/exclude", "info/attributes"] {
            carry_file(&dirs.common.join(shared), &to.join(shared))?;
        }
        for own in ["index", "info/sparse-checkout"] {
            carry_file(&dirs.own.join(own), &self.git_dir.join(own))?;
        }
        // The rest of a split index.
        for entry in fs::read_dir(&dirs.own)
            .map_err(|error| fail(&dirs.own, error))?
            .flatten()
        {
            let name = entry.file_name();
            if name.to_string_lossy().starts_with("sharedindex.") {
                carry_file(&entry.path(), &self.git_dir.join(&name))?;
            }
        }
        Ok(())
    }

    /// Carries the ref `name` of `from` over to `to`, and the one it names. One with no file of
    /// its own is left to `packed-refs`.
    fn carry_ref(&self, name: &str, from: &Path, to: &Path, links: u8) -> Result<(), Failure> {
        let file = from.join(name);
        let Some(text) = name_in(&file)? else {
            return Ok(());
        };
        let line = if let Some(target) = text.strip_prefix("ref:") {
            let target = target.trim();
            // It becomes a path below the Station's directory.
            if !target.starts_with("refs/") || !ref_name(target) || links == REF_LINKS {
                return Err(format!("{} names no ref Git allows", file.display()));
            }
            self.carry_ref(target, &self.common, self.dir.path(), links + 1)?;
            format!("ref: {target}\n")
        } else if matches!(text.len(), 40 | 64) && text.bytes().all(|b| b.is_ascii_hexdigit()) {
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

    fn run_in(&self, cwd: &Path, args: &[&str], env: &[(&str, String)]) -> Result<String, Failure> {
        let mut all = vec![
            format!("--git-dir={}", self.git_dir.to_string_lossy()),
            format!("--work-tree={}", self.top.to_string_lossy()),
        ];
        all.extend(self.settings.args.iter().cloned());
        all.extend(hardened(&self.git_dir, &self.settings.drivers, false));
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
        env.extend([
            (HARDENED_ENV.0, HARDENED_ENV.1.to_owned()),
            (
                "GIT_OBJECT_DIRECTORY",
                self.objects().to_string_lossy().into_owned(),
            ),
            ("GIT_NO_LAZY_FETCH", "1".to_owned()),
        ]);
        git_limited(cwd, &all, &env, None, &self.run.limits())
    }

    /// The object directory of the checkout's repository.
    pub(crate) fn objects(&self) -> PathBuf {
        self.common.join("objects")
    }

    /// The file that says where a shallow history ends, there or not.
    pub(crate) fn shallow(&self) -> PathBuf {
        self.common.join("shallow")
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
        let listed = self.run_in(&self.top, &["ls-files", "--stage", "-z"], &[])?;
        let mut changed = Vec::new();
        for path in listed
            .split('\0')
            .filter(|entry| entry.starts_with("160000 "))
            .filter_map(|entry| entry.split_once('\t').map(|(_, path)| path))
        {
            if Instant::now() >= until {
                return Err(format!(
                    "the submodules of {} took longer than {} seconds to look at",
                    self.top.display(),
                    self.run.timeout.as_secs()
                ));
            }
            let named = Path::new(path);
            if !named
                .components()
                .all(|part| matches!(part, Component::Normal(_)))
            {
                continue;
            }
            // Not checked out, or a link that leads out of the checkout.
            let Some(sub) = self
                .top
                .join(named)
                .canonicalize()
                .ok()
                .map(git_path)
                .filter(|sub| *sub != self.top && sub.starts_with(&self.top))
            else {
                continue;
            };
            if Dirs::of(&sub)?.is_none() {
                continue;
            }
            let inner = Self::open(&sub, &sub, self.run)?;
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
                changed.push(path.to_owned());
            }
        }
        changed.dedup();
        Ok(changed)
    }
}

/// Opens the regular file `path`, or `None` when there is none. A Run may put a pipe or a device
/// there, which would hold the Station for ever: it is refused, and opening one does not wait.
fn open_file(path: &Path) -> Result<Option<fs::File>, Failure> {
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

/// The text of a file that holds a name or two, trimmed, or `None` when there is no such file.
fn name_in(path: &Path) -> Result<Option<String>, Failure> {
    let Some(file) = open_file(path)? else {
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

/// Copies the file `from`, when there is one, to `to` with its time of change: Git compares an
/// index's with those of the files it lists, and reads again one changed as the index was written.
pub(crate) fn carry_file(from: &Path, to: &Path) -> Result<bool, Failure> {
    let Some(mut file) = open_file(from)? else {
        return Ok(false);
    };
    let changed = file.metadata().and_then(|meta| meta.modified());
    let copied = fs::File::create(to).and_then(|mut copy| {
        std::io::copy(&mut file, &mut copy)?;
        copy.set_modified(changed?)
    });
    copied.map_err(|error| fail(from, error))?;
    Ok(true)
}

/// Copies the refs `from` keeps as tables. Git replaces tables while they are read, so a list that
/// names one that is gone is read again.
fn carry_tables(from: &Path, to: &Path) -> Result<(), Failure> {
    let (from, to) = (from.join("reftable"), to.join("reftable"));
    fs::create_dir_all(&to).map_err(|error| fail(&to, error))?;
    let list = from.join("tables.list");
    for _ in 0..REF_LINKS {
        let names = name_in(&list)?.unwrap_or_default();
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
            whole &= carry_file(&from.join(name), &to.join(name))?;
        }
        if whole {
            return write(&to.join("tables.list"), &format!("{names}\n"));
        }
    }
    Err(format!("{} changed at every reading", list.display()))
}

fn write(path: &Path, text: &str) -> Result<(), Failure> {
    fs::write(path, text).map_err(|error| fail(path, error))
}
