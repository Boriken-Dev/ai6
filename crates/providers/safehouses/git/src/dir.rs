// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! A directory of a repository a Run can write, held while the Station works in it.
//!
//! A Run may put a link in place of any part of a path at any moment, so a path that was looked at
//! says nothing of where the next call goes. [`Dir`] is opened part by part from the repository
//! down, through no link, and what is opened, renamed or removed in it is in that directory.

use std::ffi::{OsStr, OsString};
use std::fs;
use std::io::{self, ErrorKind, Write};
use std::path::{Component, Path, PathBuf};

use crate::worktree::{Failure, fail};

/// A directory held open.
pub(crate) struct Dir {
    path: PathBuf,
    #[cfg(unix)]
    held: rustix::fd::OwnedFd,
    /// The directory and those it is in, down from the repository: Windows renames and removes
    /// none that is open without leave to, so `path` leads here while they are.
    #[cfg(windows)]
    held: Vec<fs::File>,
}

/// What a name in a directory is, itself and not where it leads.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Kind {
    Dir,
    File,
    Link,
    Other,
}

fn no_directory() -> io::Error {
    io::Error::other("a link or no directory, so nothing is read or written there")
}

fn no_file() -> io::Error {
    io::Error::other("a link, or not a regular file, so it is left as it is")
}

impl Dir {
    /// The directory `dir`, `within` or below it, or `None` when it is not there, a file in the
    /// place of one above it included.
    pub(crate) fn open(within: &Path, dir: &Path) -> Result<Option<Self>, Failure> {
        Self::walk(within, dir, false)
    }

    /// The directory `dir`, `within` or below it. One that is missing is made, as open to others as
    /// the one it is in.
    pub(crate) fn make(within: &Path, dir: &Path) -> Result<Self, Failure> {
        Self::walk(within, dir, true)?.ok_or_else(|| format!("{} is gone", within.display()))
    }

    fn walk(within: &Path, dir: &Path, make: bool) -> Result<Option<Self>, Failure> {
        let below = dir
            .strip_prefix(within)
            .map_err(|_| format!("{} is not in {}", dir.display(), within.display()))?;
        let mut at = match Self::top(within) {
            Err(error) if error.kind() == ErrorKind::NotFound => return Ok(None),
            opened => opened.map_err(|error| fail(within, error))?,
        };
        for part in below.components() {
            let Component::Normal(name) = part else {
                return Err(format!("{} is not a plain path", dir.display()));
            };
            let next = match at.child(name) {
                Err(_) if !make && at.has_file(name) => return Ok(None),
                Err(error) if error.kind() == ErrorKind::NotFound => {
                    if !make {
                        return Ok(None);
                    }
                    at.make_child(name)
                }
                opened => opened,
            };
            at = next.map_err(|error| fail(&at.path.join(name), error))?;
        }
        Ok(Some(at))
    }

    fn make_child(&self, name: &OsStr) -> io::Result<Self> {
        match self.new_dir(name) {
            Err(error) if error.kind() == ErrorKind::AlreadyExists => self.child(name),
            made => {
                let made = made?;
                made.open_as(self)?;
                Ok(made)
            }
        }
    }

    /// Makes the directory `name`, which must not be there.
    pub(crate) fn new_dir(&self, name: &OsStr) -> io::Result<Self> {
        self.mkdir(name)?;
        self.child(name)
    }

    /// Where the directory was opened, for what is said of it.
    pub(crate) fn path(&self) -> &Path {
        &self.path
    }

    /// Makes the file `name`, which must not be there, with `text`.
    pub(crate) fn write_new(&self, name: &str, text: &str) -> Result<(), Failure> {
        self.new_file(name.as_ref())
            .and_then(|mut file| file.write_all(text.as_bytes()))
            .map_err(|error| fail(&self.path.join(name), error))
    }

    /// Whether `name` is a regular file and no link to one.
    fn has_file(&self, name: &OsStr) -> bool {
        fs::symlink_metadata(self.path.join(name)).is_ok_and(|meta| meta.is_file())
    }

    /// Opens the file `name` to read, or `None` when there is none, or a directory: Git leaves the
    /// empty ones of refs it removed. A link, a pipe and a device are refused.
    pub(crate) fn read(&self, name: &OsStr) -> Result<Option<fs::File>, Failure> {
        let path = self.path.join(name);
        let error = match self.open_to_read(name).and_then(regular) {
            Ok(file) => return Ok(Some(file)),
            Err(error) if error.kind() == ErrorKind::NotFound => return Ok(None),
            Err(error) => error,
        };
        match fs::symlink_metadata(&path) {
            Ok(meta) if meta.is_dir() => Ok(None),
            // Windows says of some that access is denied.
            Ok(meta) if !meta.is_file() => Err(fail(&path, no_file())),
            _ => Err(fail(&path, error)),
        }
    }

    /// Adds `lines` to the file `name`, made when it is not there.
    pub(crate) fn append(&self, name: &OsStr, lines: &[u8]) -> Result<(), Failure> {
        self.open_to_append(name)
            .and_then(regular)
            .and_then(|mut file| file.write_all(lines))
            .map_err(|error| fail(&self.path.join(name), error))
    }

    /// Removes the directory `name` when there is no file in it at any depth.
    pub(crate) fn remove_empty(&self, name: &OsStr) {
        if let Ok(child) = self.child(name) {
            for name in child.names().unwrap_or_default() {
                child.remove_empty(&name);
            }
            drop(child);
            let _ = self.remove_dir(name);
        }
    }
}

/// Opens the regular file `path`, `within` or below it, or `None` when there is none, through no
/// link at any part of the way from `within` down.
pub(crate) fn open_in(within: &Path, path: &Path) -> Result<Option<fs::File>, Failure> {
    let (Some(above), Some(name)) = (path.parent(), path.file_name()) else {
        return Err(format!("{} is no file's path", path.display()));
    };
    match Dir::open(within, above)? {
        Some(dir) => dir.read(name),
        None => Ok(None),
    }
}

fn regular(file: fs::File) -> io::Result<fs::File> {
    if file.metadata()?.is_file() {
        Ok(file)
    } else {
        Err(no_file())
    }
}

#[cfg(unix)]
mod unix {
    use super::{Dir, Kind, OsStr, OsString, Path, PathBuf, fs, io, no_directory, no_file};
    use rustix::fd::AsFd;
    use rustix::fs::{
        AtFlags, CWD, FileType, Mode, OFlags, fchmod, fstat, linkat, mkdirat, openat, renameat,
        statat, unlinkat,
    };
    use rustix::io::Errno;
    use std::os::unix::ffi::OsStrExt;

    /// Who may do what: never a program that runs as whoever owns the file.
    fn access() -> Mode {
        Mode::RWXU | Mode::RWXG | Mode::RWXO
    }

    impl Dir {
        fn opened(parent: impl AsFd, name: &OsStr, path: PathBuf) -> io::Result<Self> {
            let flags = OFlags::RDONLY | OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::CLOEXEC;
            match openat(parent, name, flags, Mode::empty()) {
                Ok(held) => Ok(Self { path, held }),
                Err(Errno::NOTDIR | Errno::LOOP | Errno::MLINK) => Err(no_directory()),
                Err(error) => Err(error.into()),
            }
        }

        pub(super) fn top(path: &Path) -> io::Result<Self> {
            Self::opened(CWD, path.as_os_str(), path.to_owned())
        }

        /// The directory `name`, and no link to one.
        pub(crate) fn child(&self, name: &OsStr) -> io::Result<Self> {
            Self::opened(&self.held, name, self.path.join(name))
        }

        pub(super) fn mkdir(&self, name: &OsStr) -> io::Result<()> {
            Ok(mkdirat(&self.held, name, access())?)
        }

        /// As open to others as `above`.
        pub(super) fn open_as(&self, above: &Self) -> io::Result<()> {
            let mode = Mode::from_raw_mode(fstat(&above.held)?.st_mode);
            Ok(fchmod(&self.held, mode)?)
        }

        fn file(&self, name: &OsStr, flags: OFlags) -> io::Result<fs::File> {
            // A pipe is opened without waiting for its other end.
            let flags = flags | OFlags::NOFOLLOW | OFlags::NONBLOCK | OFlags::CLOEXEC;
            let mode = Mode::RUSR | Mode::WUSR | Mode::RGRP | Mode::WGRP | Mode::ROTH | Mode::WOTH;
            match openat(&self.held, name, flags, mode) {
                Ok(file) => Ok(file.into()),
                Err(Errno::LOOP | Errno::MLINK | Errno::NXIO) => Err(no_file()),
                Err(error) => Err(error.into()),
            }
        }

        /// Makes the file `name`, which must not be there, to write.
        pub(crate) fn new_file(&self, name: &OsStr) -> io::Result<fs::File> {
            self.file(name, OFlags::WRONLY | OFlags::CREATE | OFlags::EXCL)
        }

        pub(super) fn open_to_read(&self, name: &OsStr) -> io::Result<fs::File> {
            self.file(name, OFlags::RDONLY)
        }

        pub(super) fn open_to_append(&self, name: &OsStr) -> io::Result<fs::File> {
            self.file(name, OFlags::WRONLY | OFlags::APPEND | OFlags::CREATE)
        }

        /// Whether `name` is still `file`, made here.
        pub(crate) fn is(&self, name: &OsStr, file: &fs::File) -> bool {
            let there = statat(&self.held, name, AtFlags::SYMLINK_NOFOLLOW);
            matches!((fstat(file), there), (Ok(one), Ok(other))
                if (one.st_dev, one.st_ino) == (other.st_dev, other.st_ino))
        }

        /// Lets those use `file` who may use the file `name`, or without one those who may use the
        /// directory.
        pub(crate) fn let_use(&self, file: &fs::File, name: &OsStr) -> io::Result<()> {
            match statat(&self.held, name, AtFlags::SYMLINK_NOFOLLOW) {
                Ok(there) if FileType::from_raw_mode(there.st_mode).is_file() => {
                    Ok(fchmod(file, Mode::from_raw_mode(there.st_mode) & access())?)
                }
                _ => self.share(file),
            }
        }

        /// Lets those read and write `file` who may do so in the directory.
        pub(crate) fn share(&self, file: &fs::File) -> io::Result<()> {
            let programs = Mode::XUSR | Mode::XGRP | Mode::XOTH;
            let mode = Mode::from_raw_mode(fstat(&self.held)?.st_mode) & access() & !programs;
            Ok(fchmod(file, mode)?)
        }

        pub(crate) fn rename(&self, from: &OsStr, to: &OsStr) -> io::Result<()> {
            Ok(renameat(&self.held, from, &self.held, to)?)
        }

        pub(crate) fn remove_file(&self, name: &OsStr) -> io::Result<()> {
            Ok(unlinkat(&self.held, name, AtFlags::empty())?)
        }

        pub(crate) fn remove_dir(&self, name: &OsStr) -> io::Result<()> {
            Ok(unlinkat(&self.held, name, AtFlags::REMOVEDIR)?)
        }

        /// Removes `name` with everything in it.
        pub(crate) fn remove_all(&self, name: &OsStr) -> io::Result<()> {
            let Ok(child) = self.child(name) else {
                return self.remove_file(name);
            };
            let mode = Mode::from_raw_mode(fstat(&child.held)?.st_mode);
            if !mode.contains(Mode::WUSR) {
                fchmod(&child.held, mode | Mode::WUSR)?;
            }
            for name in child.names()? {
                child.remove_all(&name)?;
            }
            self.remove_dir(name)
        }

        pub(super) fn names(&self) -> io::Result<Vec<OsString>> {
            Ok(self.list()?.into_iter().map(|(name, _)| name).collect())
        }

        /// What is in it.
        pub(crate) fn list(&self) -> io::Result<Vec<(OsString, Kind)>> {
            let mut listed = Vec::new();
            for entry in rustix::fs::Dir::read_from(&self.held)? {
                let entry = entry?;
                let name = OsStr::from_bytes(entry.file_name().to_bytes()).to_owned();
                if name == "." || name == ".." {
                    continue;
                }
                let kind = match entry.file_type() {
                    // Not every file system says it in the list.
                    FileType::Unknown => {
                        match statat(&self.held, &*name, AtFlags::SYMLINK_NOFOLLOW) {
                            Ok(there) => FileType::from_raw_mode(there.st_mode),
                            Err(Errno::NOENT) => continue,
                            Err(error) => return Err(error.into()),
                        }
                    }
                    kind => kind,
                };
                let kind = match kind {
                    FileType::Directory => Kind::Dir,
                    FileType::RegularFile => Kind::File,
                    FileType::Symlink => Kind::Link,
                    _ => Kind::Other,
                };
                listed.push((name, kind));
            }
            Ok(listed)
        }

        /// Gives the regular file `name` that name in `to` as well, on one file system.
        pub(crate) fn name_in(&self, name: &OsStr, to: &Self) -> io::Result<()> {
            linkat(&self.held, name, &to.held, name, AtFlags::empty())?;
            // It names what `name` was then, a link itself included.
            let there = statat(&to.held, name, AtFlags::SYMLINK_NOFOLLOW)?;
            if FileType::from_raw_mode(there.st_mode).is_file() {
                return Ok(());
            }
            to.remove_file(name)?;
            Err(no_file())
        }
    }
}

#[cfg(windows)]
mod windows {
    use super::{Dir, Kind, OsStr, OsString, Path, fs, io, no_directory, regular};
    use std::os::windows::fs::OpenOptionsExt;

    const FILE_SHARE_READ: u32 = 0x1;
    const FILE_SHARE_WRITE: u32 = 0x2;
    /// Needed to open a directory.
    const FILE_FLAG_BACKUP_SEMANTICS: u32 = 0x0200_0000;
    /// Opens a link or a junction itself, not what it leads to.
    const FILE_FLAG_OPEN_REPARSE_POINT: u32 = 0x0020_0000;

    fn hold(path: &Path) -> io::Result<fs::File> {
        let held = fs::OpenOptions::new()
            .read(true)
            // Others may still make, rename and remove what is in it.
            .share_mode(FILE_SHARE_READ | FILE_SHARE_WRITE)
            .custom_flags(FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT)
            .open(path)?;
        if held.metadata()?.is_dir() {
            Ok(held)
        } else {
            Err(no_directory())
        }
    }

    impl Dir {
        pub(super) fn top(path: &Path) -> io::Result<Self> {
            Ok(Self {
                path: path.to_owned(),
                held: vec![hold(path)?],
            })
        }

        /// The directory `name`, and no link to one.
        pub(crate) fn child(&self, name: &OsStr) -> io::Result<Self> {
            let path = self.path.join(name);
            let mut held = Vec::with_capacity(self.held.len() + 1);
            for above in &self.held {
                held.push(above.try_clone()?);
            }
            held.push(hold(&path)?);
            Ok(Self { path, held })
        }

        pub(super) fn mkdir(&self, name: &OsStr) -> io::Result<()> {
            fs::create_dir(self.path.join(name))
        }

        /// What is made here has the access list of the directory it is in.
        #[allow(clippy::unused_self, clippy::unnecessary_wraps)]
        pub(super) fn open_as(&self, _above: &Self) -> io::Result<()> {
            Ok(())
        }

        /// `file`, just opened here. An empty directory can be made a junction while it is open,
        /// so it is looked at again now that something is in it.
        fn made(&self, file: fs::File) -> io::Result<fs::File> {
            for held in &self.held {
                if !held.metadata()?.is_dir() {
                    return Err(no_directory());
                }
            }
            Ok(file)
        }

        /// Makes the file `name`, which must not be there, to write. Nobody else writes, renames or
        /// removes it while it is open.
        pub(crate) fn new_file(&self, name: &OsStr) -> io::Result<fs::File> {
            let file = fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .share_mode(FILE_SHARE_READ)
                .open(self.path.join(name))?;
            self.made(file)
        }

        pub(super) fn open_to_read(&self, name: &OsStr) -> io::Result<fs::File> {
            fs::OpenOptions::new()
                .read(true)
                .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT)
                .open(self.path.join(name))
        }

        pub(super) fn open_to_append(&self, name: &OsStr) -> io::Result<fs::File> {
            let file = fs::OpenOptions::new()
                .append(true)
                .create(true)
                .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT)
                .open(self.path.join(name))?;
            self.made(file)
        }

        /// Whether `name` is still `file`, made here: while it is open nobody can change that.
        #[allow(clippy::unused_self)]
        pub(crate) fn is(&self, _name: &OsStr, _file: &fs::File) -> bool {
            true
        }

        /// Gives `file` the attributes of the file `name`, when there is one.
        pub(crate) fn let_use(&self, file: &fs::File, name: &OsStr) -> io::Result<()> {
            match fs::symlink_metadata(self.path.join(name)) {
                Ok(there) if there.is_file() => file.set_permissions(there.permissions()),
                _ => Ok(()),
            }
        }

        /// What is made here has the access list of the directory it is in.
        #[allow(clippy::unused_self, clippy::unnecessary_wraps)]
        pub(crate) fn share(&self, _file: &fs::File) -> io::Result<()> {
            Ok(())
        }

        pub(crate) fn rename(&self, from: &OsStr, to: &OsStr) -> io::Result<()> {
            fs::rename(self.path.join(from), self.path.join(to))
        }

        pub(crate) fn remove_file(&self, name: &OsStr) -> io::Result<()> {
            fs::remove_file(self.path.join(name))
        }

        pub(crate) fn remove_dir(&self, name: &OsStr) -> io::Result<()> {
            fs::remove_dir(self.path.join(name))
        }

        /// Removes `name` with everything in it.
        pub(crate) fn remove_all(&self, name: &OsStr) -> io::Result<()> {
            crate::clone::remove_tree(&self.path.join(name)).map_err(io::Error::other)
        }

        pub(super) fn names(&self) -> io::Result<Vec<OsString>> {
            Ok(self.list()?.into_iter().map(|(name, _)| name).collect())
        }

        /// What is in it.
        pub(crate) fn list(&self) -> io::Result<Vec<(OsString, Kind)>> {
            fs::read_dir(&self.path)?
                .map(|entry| {
                    let entry = entry?;
                    let kind = entry.file_type()?;
                    let kind = if kind.is_symlink() {
                        Kind::Link
                    } else if kind.is_dir() {
                        Kind::Dir
                    } else if kind.is_file() {
                        Kind::File
                    } else {
                        Kind::Other
                    };
                    Ok((entry.file_name(), kind))
                })
                .collect()
        }

        /// Gives the regular file `name` that name in `to` as well, on one volume.
        pub(crate) fn name_in(&self, name: &OsStr, to: &Self) -> io::Result<()> {
            // While it is open so, nobody puts another in its place.
            let held = fs::OpenOptions::new()
                .read(true)
                .share_mode(FILE_SHARE_READ)
                .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT)
                .open(self.path.join(name))?;
            regular(held).and_then(|_held| fs::hard_link(self.path.join(name), to.path.join(name)))
        }
    }
}
