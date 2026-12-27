// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Writing to a repository a Run can write too, without a Git command that opens it.
//!
//! Git does the work in the Station's own git directory ([`Place`]), with the objects written
//! where the repository keeps them. What came of it is carried back here: a ref, an index, a
//! log, the git directory of a new copy. Each file that others may write is held by the lock
//! file Git itself takes, which goes when the write ends, however it ends.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::io::Write;
use std::path::{Component, Path, PathBuf};
use std::time::{Duration, Instant};

use crate::clone::{branch_name as ref_name, remove_tree};
use crate::place::{Dirs, Of, Place, carry_file, entries, is_id, name_in, open_file, write};
use crate::worktree::{Failure, Runner, fail, git_path, git_with};

/// How long a lock another command holds is waited for: what Git waits for `packed-refs`.
const LOCK_WAIT: Duration = Duration::from_secs(1);

/// The name of a directory in `worktrees` that [`Place`] takes for the checkout itself.
const OWN_PLACE: &str = "place";

/// Refuses the directory `dir` when a link leads from it out of `within`.
fn inside(within: &Path, dir: &Path) -> Result<(), Failure> {
    let real = |path: &Path| path.canonicalize().map_err(|error| fail(path, error));
    if real(dir)?.starts_with(real(within)?) {
        Ok(())
    } else {
        Err(format!(
            "{} leads out of {}, so nothing is written there",
            dir.display(),
            within.display()
        ))
    }
}

/// Makes `dir` and those above it that are missing, each as open to others as the one it is in.
fn make_dirs(dir: &Path) -> Result<(), Failure> {
    if dir.is_dir() {
        return Ok(());
    }
    let above = dir.parent().ok_or("a directory with none above it")?;
    make_dirs(above)?;
    match fs::create_dir(dir) {
        Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists && dir.is_dir() => {
            return Ok(());
        }
        made => made.map_err(|error| fail(dir, error))?,
    }
    #[cfg(unix)]
    {
        let meta = fs::metadata(above).map_err(|error| fail(above, error))?;
        fs::set_permissions(dir, meta.permissions()).map_err(|error| fail(dir, error))?;
    }
    Ok(())
}

/// Lets those read and write `file` who may do so in the directory it is in.
fn as_its_directory(file: &Path) -> Result<(), Failure> {
    #[cfg(unix)]
    if let Some(above) = file.parent() {
        use std::os::unix::fs::PermissionsExt;
        let mode = fs::metadata(above)
            .map_err(|error| fail(above, error))?
            .permissions()
            .mode();
        fs::set_permissions(file, fs::Permissions::from_mode(mode & 0o666))
            .map_err(|error| fail(file, error))?;
    }
    #[cfg(not(unix))]
    let _ = file;
    Ok(())
}

/// Opens `path` to write a file nobody has made yet.
fn new_file(path: &Path) -> std::io::Result<fs::File> {
    fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(path)
}

/// A file of a repository, held against other Git commands by the lock file they take for it.
/// Dropped without a write, the file is as it was.
pub(crate) struct Held {
    path: PathBuf,
    lock: PathBuf,
    /// The lock file became the file: one of its name is another command's.
    done: bool,
}

impl Held {
    /// Holds `path`, a file below `within`, there or not.
    pub(crate) fn take(within: &Path, path: &Path) -> Result<Self, Failure> {
        let above = path.parent().ok_or("a file in no directory")?;
        make_dirs(above)?;
        inside(within, above)?;
        let mut lock = path.as_os_str().to_owned();
        lock.push(".lock");
        let lock = PathBuf::from(lock);
        let until = Instant::now() + LOCK_WAIT;
        loop {
            match new_file(&lock) {
                Ok(_) => {
                    return Ok(Self {
                        path: path.to_owned(),
                        lock,
                        done: false,
                    });
                }
                Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {
                    if Instant::now() >= until {
                        return Err(format!(
                            "{} is there: another Git command writes {}, or one that was stopped \
                             left it",
                            lock.display(),
                            path.display()
                        ));
                    }
                    std::thread::sleep(Duration::from_millis(20));
                }
                Err(error) => return Err(fail(&lock, error)),
            }
        }
    }

    /// Puts what the file `from` holds in its place, with the time `from` was changed.
    pub(crate) fn put(self, from: &Path) -> Result<(), Failure> {
        carry_file(from, &self.lock)?;
        self.done()
    }

    fn put_bytes(self, bytes: &[u8]) -> Result<(), Failure> {
        fs::write(&self.lock, bytes).map_err(|error| fail(&self.lock, error))?;
        self.done()
    }

    fn done(mut self) -> Result<(), Failure> {
        match fs::metadata(&self.path) {
            Ok(meta) if meta.is_file() => fs::set_permissions(&self.lock, meta.permissions())
                .map_err(|error| fail(&self.lock, error))?,
            _ => as_its_directory(&self.lock)?,
        }
        fs::rename(&self.lock, &self.path).map_err(|error| fail(&self.path, error))?;
        self.done = true;
        Ok(())
    }
}

impl Drop for Held {
    fn drop(&mut self) {
        if !self.done {
            let _ = fs::remove_file(&self.lock);
        }
    }
}

/// What a ref must hold for a [`Move`] to be made.
#[derive(Clone, PartialEq, Eq)]
pub(crate) enum Was {
    Anything,
    Nothing,
    Commit(String),
}

/// A ref given another commit, made, or, without one, removed.
pub(crate) struct Move {
    pub(crate) name: String,
    pub(crate) was: Was,
    pub(crate) to: Option<String>,
}

/// Makes `moves` in the repository `place` was opened on, with `why` for its logs where the
/// refs hold them.
pub(crate) fn move_refs(place: &Place, moves: &[Move], why: &str) -> Result<(), Failure> {
    if moves.is_empty() {
        return Ok(());
    }
    if place.reftable() {
        return move_in_tables(place, moves, why);
    }
    for Move { name, was, to } in moves {
        let within = if name.starts_with("refs/") {
            &place.dirs.common
        } else {
            &place.dirs.own
        };
        let path = within.join(name);
        let held = Held::take(within, &path)?;
        let now = match name_in(&path)? {
            Some(now) => Some(now),
            None => packed(&place.dirs.common, name)?,
        };
        let as_said = match was {
            Was::Anything => true,
            Was::Nothing => now.is_none(),
            Was::Commit(commit) => now.as_ref() == Some(commit),
        };
        if !as_said {
            return Err(format!(
                "{name} is at {} now: it moved while the Station worked, and is left there",
                now.as_deref().unwrap_or("nothing")
            ));
        }
        if let Some(commit) = to {
            // Before the ref, as Git does: one whose log cannot be written does not move.
            carry_log(place.dir(), within, &Path::new("logs").join(name))?;
            // Git leaves the directories of refs that went.
            remove_empty(&path);
            held.put_bytes(format!("{commit}\n").as_bytes())?;
        } else {
            unpack(&place.dirs.common, name)?;
            match fs::remove_file(&path) {
                Err(error) if error.kind() != std::io::ErrorKind::NotFound && !path.is_dir() => {
                    return Err(fail(&path, error));
                }
                _ => {}
            }
            drop(held);
            let log = within.join("logs").join(name);
            let _ = fs::remove_file(&log);
            for (file, root) in [(path, within.join("refs")), (log, within.join("logs/refs"))] {
                // `refs/heads` itself stays.
                for above in file.ancestors().skip(1) {
                    if above.parent().is_none_or(|over| over == root)
                        || !above.starts_with(&root)
                        || fs::remove_dir(above).is_err()
                    {
                        break;
                    }
                }
            }
        }
    }
    Ok(())
}

/// Removes the directory `dir` when there is no file in it at any depth.
fn remove_empty(dir: &Path) {
    if fs::symlink_metadata(dir).is_ok_and(|meta| meta.is_dir()) {
        for entry in fs::read_dir(dir).into_iter().flatten().flatten() {
            remove_empty(&entry.path());
        }
        let _ = fs::remove_dir(dir);
    }
}

fn packed_refs(common: &Path) -> Result<Vec<u8>, Failure> {
    let path = common.join("packed-refs");
    let mut bytes = Vec::new();
    if let Some(mut file) = open_file(&path)? {
        std::io::copy(&mut file, &mut bytes).map_err(|error| fail(&path, error))?;
    }
    Ok(bytes)
}

/// Whether `line` of `packed-refs` is that of the ref `name`.
fn is_of(line: &[u8], name: &str) -> bool {
    line.strip_suffix(name.as_bytes())
        .and_then(|before| before.strip_suffix(b" "))
        .is_some_and(|id| id.iter().all(u8::is_ascii_hexdigit))
}

/// The commit `packed-refs` has for `name`.
fn packed(common: &Path, name: &str) -> Result<Option<String>, Failure> {
    Ok(packed_refs(common)?
        .split(|byte| *byte == b'\n')
        .find(|line| is_of(line, name))
        .map(|line| String::from_utf8_lossy(&line[..line.len() - name.len() - 1]).into_owned()))
}

/// Takes `name` out of `packed-refs`, with the line that says what its tag names.
fn unpack(common: &Path, name: &str) -> Result<(), Failure> {
    if packed(common, name)?.is_none() {
        return Ok(());
    }
    let held = Held::take(common, &common.join("packed-refs"))?;
    let bytes = packed_refs(common)?;
    let mut left = Vec::with_capacity(bytes.len());
    let mut dropping = false;
    for line in bytes.split_inclusive(|byte| *byte == b'\n') {
        dropping = is_of(line.strip_suffix(b"\n").unwrap_or(line), name)
            || (dropping && line.starts_with(b"^"));
        if !dropping {
            left.extend_from_slice(line);
        }
    }
    held.put_bytes(&left)
}

/// [`move_refs`] where the refs are tables: Git adds to a copy of the tables while their list is
/// held, and the tables it made are carried back before the list that names them.
fn move_in_tables(place: &Place, moves: &[Move], why: &str) -> Result<(), Failure> {
    let common = &place.dirs.common;
    let tables = common.join("reftable");
    let list = tables.join("tables.list");
    let held = Held::take(common, &list)?;
    let names = |path: &Path| -> Result<BTreeSet<String>, Failure> {
        Ok(name_in(path)?
            .unwrap_or_default()
            .lines()
            .map(str::to_owned)
            .collect())
    };
    let before = names(&list)?;
    let now = Place::open_on(&place.dirs, place.top(), place.top(), place.run, Of::Bare)?;
    let mut lines = String::new();
    for Move { name, was, to } in moves {
        lines.push_str(&match (was, to) {
            (Was::Nothing, Some(to)) => format!("create {name} {to}\n"),
            (Was::Commit(was), Some(to)) => format!("update {name} {to} {was}\n"),
            (Was::Anything | Was::Nothing, None) => format!("delete {name}\n"),
            (Was::Commit(was), None) => format!("delete {name} {was}\n"),
            (Was::Anything, Some(to)) => format!("update {name} {to}\n"),
        });
    }
    now.input(
        &["update-ref", "--no-deref", "-m", why, "--stdin"],
        lines.as_bytes(),
    )?;
    let made = now.dir().join("reftable");
    let after = names(&made.join("tables.list"))?;
    let mut carried = Vec::new();
    let result = (|| {
        for name in after.difference(&before) {
            let to = tables.join(name);
            carry_new(&made.join(name), &to)?;
            carried.push(to.clone());
            as_its_directory(&to)?;
        }
        held.put(&made.join("tables.list"))
    })();
    if result.is_err() {
        for table in carried {
            let _ = fs::remove_file(table);
        }
        return result;
    }
    for name in before.difference(&after) {
        // Only what is a name in this directory: the list is a file a Run may write.
        if Path::new(name).components().count() == 1 && !name.starts_with('.') {
            let _ = fs::remove_file(tables.join(name));
        }
    }
    Ok(())
}

/// Copies `from` to a file `to` that must not be there, with its time and who may use it.
fn carry_new(from: &Path, to: &Path) -> Result<(), Failure> {
    let copied = open_file(from)?.ok_or_else(|| format!("{} is gone", from.display()))?;
    let made = (|| {
        let meta = copied.metadata()?;
        let mut file = new_file(to)?;
        std::io::copy(&mut &copied, &mut file)?;
        file.set_permissions(meta.permissions())?;
        file.set_modified(meta.modified()?)
    })();
    made.map_err(|error| fail(to, error))
}

/// Copies what `from` holds, but the names in `but`, into the directory `to`, where none of it
/// may be yet.
pub(crate) fn carry_tree(from: &Path, to: &Path, but: &[&str]) -> Result<(), Failure> {
    for entry in entries(from)? {
        let name = entry.file_name();
        if but.iter().any(|but| name == *but) {
            continue;
        }
        let (from, to) = (entry.path(), to.join(&name));
        if entry.file_type().is_ok_and(|kind| kind.is_dir()) {
            fs::create_dir(&to).map_err(|error| fail(&to, error))?;
            carry_tree(&from, &to, &[])?;
        } else {
            carry_new(&from, &to)?;
        }
    }
    Ok(())
}

/// Adds what the log `name` below `from` holds, when there is one, to that below `to`, as Git adds
/// a line. It is then gone below `from`.
fn carry_log(from: &Path, to: &Path, name: &Path) -> Result<(), Failure> {
    let (from, log) = (from.join(name), to.join(name));
    if !from.is_file() {
        return Ok(());
    }
    let lines = fs::read(&from).map_err(|error| fail(&from, error))?;
    if let Some(above) = log.parent() {
        make_dirs(above)?;
        inside(to, above)?;
    }
    append(&log, &lines)?;
    fs::remove_file(&from).map_err(|error| fail(&from, error))
}

/// Adds `lines` to the file `path`, never through a link.
fn append(path: &Path, lines: &[u8]) -> Result<(), Failure> {
    let strange = || format!("{} is not a file Git writes", path.display());
    if fs::symlink_metadata(path).is_ok_and(|meta| !meta.is_file()) {
        return Err(strange());
    }
    let mut options = fs::OpenOptions::new();
    options.append(true).create(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::custom_flags(
        &mut options,
        (rustix::fs::OFlags::NONBLOCK | rustix::fs::OFlags::NOFOLLOW)
            .bits()
            .cast_signed(),
    );
    let mut file = options.open(path).map_err(|error| fail(path, error))?;
    if !file.metadata().is_ok_and(|meta| meta.is_file()) {
        return Err(strange());
    }
    file.write_all(lines).map_err(|error| fail(path, error))
}

/// Changes the configuration of `place`'s repository by `git config` with each of `edits`, which
/// Git makes in a copy of the file. One that is a link is left as it is. Whether it was changed.
fn edit_config(place: &Place, edits: &[&[&str]]) -> Result<bool, Failure> {
    let config = place.dirs.common.join("config");
    if !fs::symlink_metadata(&config).is_ok_and(|meta| meta.is_file()) {
        return Ok(false);
    }
    let held = Held::take(&place.dirs.common, &config)?;
    let copy = place.dir().join("config.edited");
    carry_file(&config, &copy)?;
    let done = edits
        .iter()
        .all(|edit| config_file(place, &copy, edit).is_ok());
    if done {
        held.put(&copy)?;
    }
    let _ = fs::remove_file(&copy);
    Ok(done)
}

/// Runs `git config` with `args` on the file `file` alone.
pub(crate) fn config_file(place: &Place, file: &Path, args: &[&str]) -> Result<String, Failure> {
    let git_dir = format!("--git-dir={}", place.dir().to_string_lossy());
    let file = file.to_string_lossy();
    let mut all = vec![git_dir.as_str(), "config", "--file", &file];
    all.extend(args);
    git_with(&place.run, place.dir(), &all, &[])
}

/// Work on a copy's or a clone's repository in the Station's git directory, whose refs, `HEAD`
/// and index are given back to it.
pub(crate) struct Desk {
    pub(crate) place: Place,
    refs: BTreeMap<String, String>,
    /// The commit `HEAD` is at when it is on no branch.
    head: Option<String>,
    index: Option<Held>,
}

impl Desk {
    /// On the clone `git_dir` at `path`, asking `origin`, its remote, at `address`. With `index`
    /// its index is held until it is given back, so what the Run stages meanwhile is not lost.
    pub(crate) fn of_clone(
        git_dir: &Path,
        path: &Path,
        run: Runner,
        (remote, address): (&str, &str),
        index: bool,
    ) -> Result<Self, Failure> {
        let index = index
            .then(|| Held::take(git_dir, &git_dir.join("index")))
            .transpose()?;
        let place = Place::of_clone(git_dir, path, run)?
            .with_refs()?
            .with_remote(remote, address)?;
        let mut desk = Self {
            place,
            refs: BTreeMap::new(),
            head: None,
            index,
        };
        (desk.refs, desk.head) = desk.now()?;
        Ok(desk)
    }

    /// The commit of each ref but those that name another, and of a `HEAD` on no branch.
    fn now(&self) -> Result<(BTreeMap<String, String>, Option<String>), Failure> {
        let listed = self.place.run(
            &[
                "for-each-ref",
                "--format=%(objectname) %(refname) %(symref)",
            ],
            &[],
        )?;
        let refs = listed
            .lines()
            .filter_map(|line| {
                let mut words = line.split(' ');
                let (id, name) = (words.next()?, words.next()?);
                words
                    .next()
                    .is_none_or(str::is_empty)
                    .then(|| (name.to_owned(), id.to_owned()))
            })
            .collect();
        let on_none = self
            .place
            .run(&["symbolic-ref", "--quiet", "HEAD"], &[])
            .is_err();
        let head = if on_none {
            self.place
                .run(&["rev-parse", "--verify", "HEAD"], &[])
                .ok()
                .map(|head| head.trim().to_owned())
        } else {
            None
        };
        Ok((refs, head))
    }

    /// Gives back what changed: the refs, whose branches must be where they were, their logs, and
    /// the index when it is held.
    pub(crate) fn give_back(&mut self, why: &str) -> Result<(), Failure> {
        let (refs, head) = self.now()?;
        let mut moves = Vec::new();
        for (name, to) in &refs {
            let was = self.refs.get(name);
            if was != Some(to) {
                moves.push(Move {
                    name: name.clone(),
                    // What a remote has is as it was last asked, whoever asked.
                    was: match was {
                        _ if name.starts_with("refs/remotes/") => Was::Anything,
                        None => Was::Nothing,
                        Some(was) => Was::Commit(was.clone()),
                    },
                    to: Some(to.clone()),
                });
            }
        }
        for name in self.refs.keys().filter(|name| !refs.contains_key(*name)) {
            moves.push(Move {
                name: name.clone(),
                was: Was::Anything,
                to: None,
            });
        }
        if let (Some(was), Some(to)) = (&self.head, &head)
            && was != to
        {
            moves.push(Move {
                name: "HEAD".to_owned(),
                was: Was::Commit(was.clone()),
                to: Some(to.clone()),
            });
        }
        // A branch first: when it moved meanwhile, nothing is changed.
        moves.sort_by_key(|one| one.name.starts_with("refs/remotes/"));
        move_refs(&self.place, &moves, why)?;
        (self.refs, self.head) = (refs, head);
        if !self.place.reftable() {
            // Of a clone, whose `HEAD` is the repository's.
            carry_log(
                self.place.dir(),
                &self.place.dirs.common,
                Path::new("logs/HEAD"),
            )?;
        }
        if let Some(held) = self.index.take() {
            let index = self.place.git_dir().join("index");
            if index.is_file() {
                held.put(&index)?;
            }
        }
        Ok(())
    }
}

/// The git directories the repository `common` keeps for its copies.
fn admins(common: &Path) -> Result<Vec<PathBuf>, Failure> {
    let dir = common.join("worktrees");
    // A link would have another directory's content taken for copies, and pruned.
    if !fs::symlink_metadata(&dir).is_ok_and(|meta| meta.is_dir()) {
        return Ok(Vec::new());
    }
    Ok(entries(&dir)?
        .into_iter()
        .filter(|entry| entry.file_type().is_ok_and(|kind| kind.is_dir()))
        .map(|entry| entry.path())
        .collect())
}

/// The `.git` the copy of `admin` has, there or not, as the file in `admin` that names it says.
fn dot_git_of(admin: &Path) -> Option<PathBuf> {
    // Named outright or relative to that directory.
    let named = name_in(&admin.join("gitdir")).ok()??;
    (!named.is_empty()).then(|| admin.join(named))
}

/// The git directory the Station made for the copy at `path`, found from the repository `common`
/// it is of by the file in it that names the copy, never from the copy's own `.git`, which a Run
/// can replace.
pub(crate) fn admin_of(common: &Path, path: &Path) -> Result<PathBuf, Failure> {
    let wanted = path.canonicalize().map_err(|error| fail(path, error))?;
    for dir in admins(common)? {
        // The copy's `.git` may be gone.
        let copy = dot_git_of(&dir)
            .and_then(|dot| dot.parent().map(Path::to_owned))
            .and_then(|copy| copy.canonicalize().ok());
        if copy.as_deref() == Some(wanted.as_path()) {
            return Ok(git_path(
                dir.canonicalize().map_err(|error| fail(&dir, error))?,
            ));
        }
    }
    Err(format!(
        "{} is not a worktree the Station made: no git directory of {} names it",
        path.display(),
        common.display()
    ))
}

/// Forgets the copies whose `.git` is gone, but one somebody locked.
pub(crate) fn prune(common: &Path) -> Result<(), Failure> {
    for admin in admins(common)? {
        let gone = dot_git_of(&admin).is_some_and(|dot| fs::symlink_metadata(dot).is_err());
        if gone && fs::symlink_metadata(admin.join("locked")).is_err() {
            remove_tree(&admin)?;
        }
    }
    Ok(())
}

/// The branches the checkout of `source`'s repository and its copies are on, or go back to when a
/// rebase or a bisection there ends, as `refs/heads/…`.
pub(crate) fn branches_in_use(source: &Place) -> Result<BTreeSet<String>, Failure> {
    let common = &source.dirs.common;
    let mut of = admins(common)?;
    if !source.settings.bare {
        of.push(common.clone());
    }
    let mut used = BTreeSet::new();
    for own in of {
        if source.reftable() {
            let dirs = Dirs {
                own: own.clone(),
                common: common.clone(),
            };
            let head = Place::open_on(&dirs, source.top(), source.top(), source.run, Of::Bare)
                .and_then(|place| place.run(&["symbolic-ref", "--quiet", "HEAD"], &[]));
            used.extend(head.ok().map(|head| head.trim().to_owned()));
        } else if let Ok(Some(head)) = name_in(&own.join("HEAD"))
            && let Some(branch) = head.strip_prefix("ref:")
        {
            used.insert(branch.trim().to_owned());
        }
        for left in ["rebase-merge/head-name", "rebase-apply/head-name"] {
            used.extend(name_in(&own.join(left)).ok().flatten());
        }
        if own.join("BISECT_LOG").exists()
            && let Ok(Some(branch)) = name_in(&own.join("BISECT_START"))
        {
            used.insert(format!("refs/heads/{branch}"));
        }
    }
    Ok(used)
}

/// Makes a copy of `source`'s checkout at `path`, which must not be there, on `branch`: a new one
/// at the commit `from`, or without it the one there is. The answer is the copy's git directory.
pub(crate) fn add_copy(
    source: &Place,
    path: &Path,
    branch: &str,
    from: Option<&str>,
) -> Result<PathBuf, Failure> {
    // Made here, so what is removed when this fails is this copy.
    fs::create_dir(path).map_err(|error| fail(path, error))?;
    let mut made = None;
    let result = fill_copy(source, path, branch, from, &mut made);
    if result.is_err() {
        if let Some(admin) = made {
            let _ = remove_tree(&admin);
        }
        let _ = remove_tree(path);
    }
    result
}

fn fill_copy(
    source: &Place,
    path: &Path,
    branch: &str,
    from: Option<&str>,
    made: &mut Option<PathBuf>,
) -> Result<PathBuf, Failure> {
    let target = path.to_string_lossy();
    let relative = format!("worktree.useRelativePaths={}", relative_wanted(source));
    let mut args = vec!["-c", &relative, "worktree", "add"];
    match from {
        Some(from) => args.extend(["-b", branch, &target, from]),
        None => args.extend([&*target, branch]),
    }
    source.run(&args, &[])?;
    let own = entries(&source.dir().join("worktrees"))?
        .into_iter()
        .find(|entry| entry.file_name() != OWN_PLACE)
        .ok_or("Git made no worktree")?;
    let common = &source.dirs.common;
    let all = common.join("worktrees");
    make_dirs(&all)?;
    inside(common, &all)?;
    let mut admin = all.join(own.file_name());
    let mut next = 0_u32;
    while let Err(error) = fs::create_dir(&admin) {
        if error.kind() != std::io::ErrorKind::AlreadyExists {
            return Err(fail(&admin, error));
        }
        next += 1;
        let mut name = own.file_name();
        name.push(next.to_string());
        admin = all.join(name);
    }
    *made = Some(admin.clone());
    // As Git has it while a worktree is made: a `git worktree prune` leaves it.
    write(&admin.join("locked"), "initializing\n")?;
    carry_tree(&own.path(), &admin, &["gitdir", "commondir", "locked"])?;
    write(&admin.join("commondir"), "../..\n")?;
    let admin = git_path(admin.canonicalize().map_err(|error| fail(&admin, error))?);
    let path = git_path(path.canonicalize().map_err(|error| fail(path, error))?);
    let dot = path.join(".git");
    // As Git named them, which an older one does outright whatever is asked.
    let relative = name_in(&own.path().join("gitdir"))?
        .is_some_and(|named| !Path::new(&named).is_absolute())
        && say_relative(source)?;
    let named = |from: &Path, to: &Path| {
        let to = if relative {
            towards(from, to)
        } else {
            to.to_owned()
        };
        let text = to.to_string_lossy();
        if cfg!(windows) {
            text.replace('\\', "/")
        } else {
            text.into_owned()
        }
    };
    write(&admin.join("gitdir"), &format!("{}\n", named(&admin, &dot)))?;
    write(&dot, &format!("gitdir: {}\n", named(&path, &admin)))?;
    let own_config = source.dirs.own.join("config.worktree");
    if source.settings.per_worktree && own_config.is_file() {
        let to = admin.join("config.worktree");
        let copy = source.dir().join("config.worktree.new");
        carry_file(&own_config, &copy)?;
        for key in ["core.bare", "core.worktree"] {
            // One that is not set is nothing to take out.
            let _ = config_file(source, &copy, &["--unset-all", key]);
        }
        carry_new(&copy, &to)?;
    }
    if let Some(from) = from {
        let made = Move {
            name: format!("refs/heads/{branch}"),
            was: Was::Nothing,
            to: Some(from.to_owned()),
        };
        move_refs(source, &[made], &format!("branch: Created from {from}"))?;
    }
    let locked = admin.join("locked");
    fs::remove_file(&locked).map_err(|error| fail(&locked, error))?;
    Ok(admin)
}

/// Whether the checkout's or the Station user's `worktree.useRelativePaths` asks that a new copy
/// and its repository name each other by relative paths.
fn relative_wanted(source: &Place) -> bool {
    source.settings.relative.unwrap_or_else(|| {
        source
            .own_setting("worktree.useRelativePaths")
            .is_some_and(|value| {
                matches!(
                    value.to_ascii_lowercase().as_str(),
                    "" | "true" | "yes" | "on" | "1"
                )
            })
    })
}

/// Has the repository say that copies are named by relative paths, as Git does. Whether it does.
fn say_relative(source: &Place) -> Result<bool, Failure> {
    if source.settings.relative_known {
        return Ok(true);
    }
    edit_config(
        source,
        &[
            &["core.repositoryFormatVersion", "1"],
            &["extensions.relativeWorktrees", "true"],
        ],
    )
}

/// The way from the directory `from` to `to`, both absolute.
fn towards(from: &Path, to: &Path) -> PathBuf {
    let shared = from
        .components()
        .zip(to.components())
        .take_while(|(one, other)| one == other)
        .count();
    // Not on one drive.
    if shared == 0 {
        return to.to_owned();
    }
    from.components()
        .skip(shared)
        .map(|_| Component::ParentDir)
        .chain(to.components().skip(shared))
        .collect()
}

/// Removes the copy at `path` with its git directory `admin`, whatever it holds. One somebody
/// locked is refused unless `locked`.
pub(crate) fn remove_copy(admin: &Path, path: &Path, locked: bool) -> Result<(), Failure> {
    if !locked && fs::symlink_metadata(admin.join("locked")).is_ok() {
        return Err(format!(
            "the copy at {} is locked (`git worktree lock`), so it is left",
            path.display()
        ));
    }
    remove_tree(path)?;
    remove_tree(admin)
}

/// Removes `branch` from the repository `source` was opened on, with what its configuration says
/// of it. One a checkout is on is refused, one that is not there is nothing to do.
pub(crate) fn remove_branch(source: &Place, branch: &str) -> Result<(), Failure> {
    let name = format!("refs/heads/{branch}");
    if !ref_name(branch) {
        return Err(format!("{branch:?} is not a branch name"));
    }
    let there = source.run(&["rev-parse", "--verify", "--quiet", &name], &[]);
    if !there.is_ok_and(|commit| is_id(commit.trim())) {
        return Ok(());
    }
    if branches_in_use(source)?.contains(&name) {
        return Err(format!("the branch {branch} is checked out, so it is left"));
    }
    let gone = Move {
        name,
        was: Was::Anything,
        to: None,
    };
    move_refs(source, &[gone], "branch: deleted")?;
    let config = source.dirs.common.join("config");
    let section = format!("branch.{branch}");
    let listed = config_file(source, &config, &["--name-only", "--list"]).unwrap_or_default();
    if listed
        .lines()
        .any(|key| key.starts_with(&format!("{section}.")))
    {
        // Settings of a branch that is gone change nothing, so what keeps them there is no error.
        let _ = edit_config(source, &[&["--remove-section", &section]]);
    }
    Ok(())
}
