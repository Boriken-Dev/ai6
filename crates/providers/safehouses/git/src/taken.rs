// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Objects of a repository a Run can write, held in a directory of the Station's own.
//!
//! Git reads the objects it pushes or clones from here, so where the repository's own object
//! directory leads by then changes nothing. No object is read to be put here: a file gets a second
//! name, or on another file system is held open and linked to, or copied when it is small.
//! Git checks each object it reads against its ID.

use std::ffi::OsStr;
use std::fs;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};

use crate::carry::carry_new;
use crate::dir::Dir;
use crate::place::{Allowance, Place, entries, write};
use crate::worktree::{Failure, Runner, fail};

/// From this size a file on another file system is held open where that can be done, and below it
/// copied: opening one through the system's list of open files costs about what copying this does.
#[cfg(target_os = "linux")]
const HOLD_FROM: u64 = 1024 * 1024;

/// How many are held open at most: a process may open 1024 files on most systems.
#[cfg(target_os = "linux")]
const HELD_MOST: usize = 256;

/// An object directory with nothing of its own at first, which reads those of its stores. It is
/// removed when dropped.
pub(crate) struct Taken {
    /// For the user of this process alone: it reads a checkout that may be private.
    dir: tempfile::TempDir,
    stores: usize,
    /// Whether the last store's files are on another file system, where none gets a second name.
    apart: bool,
    /// The files the links in it lead to.
    #[cfg(target_os = "linux")]
    held: Vec<fs::File>,
    /// Where this process's open files are listed for the commands it starts.
    #[cfg(target_os = "linux")]
    listed: Option<PathBuf>,
    /// What may still be copied.
    allowance: Allowance,
}

impl Taken {
    pub(crate) fn new(run: &Runner) -> Result<Self, Failure> {
        let mut folder = tempfile::Builder::new();
        folder.prefix("ai6-taken-");
        #[cfg(unix)]
        folder.permissions(std::os::unix::fs::PermissionsExt::from_mode(0o700));
        let dir = folder
            .tempdir()
            .map_err(|error| fail(&std::env::temp_dir(), error))?;
        let info = dir.path().join("info");
        fs::create_dir(&info).map_err(|error| fail(&info, error))?;
        Ok(Self {
            stores: 0,
            apart: false,
            #[cfg(target_os = "linux")]
            held: Vec::new(),
            #[cfg(target_os = "linux")]
            listed: open_files(dir.path()),
            allowance: Allowance::of_copies(run),
            dir,
        })
    }

    /// The object directory Git is given.
    pub(crate) fn objects(&self) -> &Path {
        self.dir.path()
    }

    /// Makes a directory for the files of one object directory.
    pub(crate) fn store(&mut self) -> Result<PathBuf, Failure> {
        let stores = self.dir.path().join("stores");
        let store = stores.join(self.stores.to_string());
        fs::create_dir_all(&store).map_err(|error| fail(&store, error))?;
        self.stores += 1;
        self.apart = apart();
        let list: String = (0..self.stores)
            .map(|at| format!("{}\n", stores.join(at.to_string()).to_string_lossy()))
            .collect();
        write(&self.dir.path().join("info").join("alternates"), &list)?;
        Ok(store)
    }

    /// Takes the regular file `name` of `from` into `to`. Whether it was there.
    pub(crate) fn take(&mut self, from: &Dir, name: &OsStr, to: &Dir) -> Result<bool, Failure> {
        if !self.apart {
            match from.name_in(name, to) {
                Ok(()) => return Ok(true),
                Err(error) if error.kind() == ErrorKind::NotFound => return Ok(false),
                Err(error) if error.kind() == ErrorKind::CrossesDevices => self.apart = true,
                // Not this user's to name.
                Err(_) => {}
            }
        }
        match from.read(name)? {
            Some(file) => self
                .take_open(&from.path().join(name), file, to, name)
                .map(|()| true),
            None => Ok(false),
        }
    }

    /// Takes `file`, opened at `path`, into `to` as `name`.
    pub(crate) fn take_open(
        &mut self,
        path: &Path,
        file: fs::File,
        to: &Dir,
        name: &OsStr,
    ) -> Result<(), Failure> {
        let there = to.path().join(name);
        #[cfg(target_os = "linux")]
        if let Some(listed) = &self.listed
            && self.held.len() < HELD_MOST
            && file.metadata().map_err(|error| fail(path, error))?.len() >= HOLD_FROM
        {
            use std::os::fd::AsRawFd;
            std::os::unix::fs::symlink(listed.join(file.as_raw_fd().to_string()), &there)
                .map_err(|error| fail(&there, error))?;
            self.held.push(file);
            return Ok(());
        }
        let mut copy = to.new_file(name).map_err(|error| fail(&there, error))?;
        self.allowance.copy(path, &file, &mut copy)
    }

    /// Gives the repository `place` was opened on the objects Git wrote here.
    pub(crate) fn give_back(&self, place: &Place) -> Result<(), Failure> {
        for entry in entries(self.dir.path())? {
            let entry = entry?;
            let name = entry.file_name();
            if !is_fan(&name) {
                continue;
            }
            let to = Dir::make(&place.dirs.common, &place.objects().join(&name))?;
            for object in entries(&entry.path())? {
                let object = object?;
                let name = object.file_name();
                if fs::symlink_metadata(to.path().join(&name)).is_ok() {
                    continue;
                }
                // Git takes a file of this name for one that is not finished.
                let mut unfinished = std::ffi::OsString::from("tmp_obj_");
                unfinished.push(&name);
                drop(carry_new(&object.path(), &to, &unfinished)?);
                to.rename(&unfinished, &name)
                    .map_err(|error| fail(&to.path().join(&name), error))?;
            }
        }
        Ok(())
    }
}

/// Whether `name` is that of a directory of single objects.
pub(crate) fn is_fan(name: &OsStr) -> bool {
    name.len() == 2 && name.as_encoded_bytes().iter().all(u8::is_ascii_hexdigit)
}

/// `/proc/<this process>/fd`, when another process of the user who made `dir` may follow it.
#[cfg(target_os = "linux")]
fn open_files(dir: &Path) -> Option<PathBuf> {
    use std::os::unix::fs::MetadataExt;
    let own = std::process::id().to_string();
    let listed = Path::new("/proc").join(&own).join("fd");
    // `/proc` may be another namespace's, and a process that may not be looked into is root's.
    let ours = fs::read_link("/proc/self").is_ok_and(|named| named == Path::new(&own))
        && fs::metadata(&listed).ok()?.uid() == fs::metadata(dir).ok()?.uid();
    ours.then_some(listed)
}

/// Whether the checkout is taken to be on another file system than the Station's own directories.
#[cfg(test)]
fn apart() -> bool {
    crate::taken_tests::APART.get()
}

#[cfg(not(test))]
fn apart() -> bool {
    false
}
