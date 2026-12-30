// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Files over the node's filesystem operations: directory handles that join names below a node path, and listings in
//! pages. An open file is in `handle`.

use std::collections::VecDeque;
use std::sync::{Arc, Mutex};

use agentic_host::files::{failure, word};
use agentic_host::guatiao::library::{Object, ProviderError};
use agentic_host::model::{DirEntryModel, FileStat, OpenModel, TimeModel};
use agentic_host::path::PathError;
use agentic_host::{DirReader, Directory, File};
use bohio_proto::control::Call;
use bohio_proto::fs::{FileKind, Metadata, Timestamp};

use crate::node::error::{invalid, unsupported};
use crate::node::handle::Remote;
use crate::node::link::{Core, lock};

fn time_of(time: Timestamp) -> TimeModel {
    TimeModel::new(time.secs, time.nanos)
}

pub(crate) fn timestamp_of(time: TimeModel) -> Timestamp {
    Timestamp {
        secs: time.secs,
        nanos: time.nanos,
    }
}

pub(crate) fn stat_of(metadata: &Metadata) -> FileStat {
    let kind = match metadata.kind {
        FileKind::File => agentic_host::vocab::file_kind::FILE,
        FileKind::Directory => agentic_host::vocab::file_kind::DIR,
        FileKind::Symlink => agentic_host::vocab::file_kind::SYMLINK,
        _ => agentic_host::vocab::file_kind::OTHER,
    };
    FileStat::new(kind, metadata.size)
        .modified(metadata.modified.map(time_of))
        .accessed(metadata.accessed.map(time_of))
        .created(metadata.created.map(time_of))
        .mode(metadata.mode)
        .readonly(metadata.readonly)
        .attributes(metadata.attributes)
        .identity(metadata.device, metadata.inode)
        .links(metadata.links)
}

fn path_error(error: &PathError) -> ProviderError {
    match error {
        PathError::Outside => failure(word::OUTSIDE, "a name leaves the directory it is below"),
        _ => invalid("that is not a name this node accepts"),
    }
}

/// A directory on the node, held by its path.
#[derive(Debug)]
pub(crate) struct Dir {
    core: Arc<Core>,
    base: String,
}

impl Dir {
    /// The directory at `path` (in the node's syntax), which must be one.
    pub(crate) fn open(
        core: &Arc<Core>,
        path: &str,
    ) -> Result<Object<dyn Directory>, ProviderError> {
        if path.is_empty() {
            return Err(invalid("a directory has a path"));
        }
        let metadata = core.call(|fs| fs.stat(path, true))?;
        if metadata.kind != FileKind::Directory {
            return Err(failure(word::NOT_A_DIRECTORY, "that is not a directory"));
        }
        Ok(Self {
            core: Arc::clone(core),
            base: path.to_owned(),
        }
        .into_object())
    }

    /// The node path of `relative`, which is below this directory: `.` is the directory, `..` is folded and may not
    /// pass it.
    fn join(&self, relative: &str) -> Result<String, ProviderError> {
        let rules = self.core.rules()?;
        let located = rules
            .locate(&[self.base.as_str()], relative)
            .map_err(|error| path_error(&error))?;
        if located.names.is_empty() {
            return Ok(self.base.clone());
        }
        let separator = self.core.separator()?;
        let mut path = self.base.clone();
        for name in &located.names {
            if !path.ends_with(separator) {
                path.push(separator);
            }
            path.push_str(name);
        }
        Ok(path)
    }

    fn metadata(&self, path: &str, follow: bool) -> Result<Metadata, ProviderError> {
        self.core.call(|fs| fs.stat(path, follow))
    }
}

impl Directory for Dir {
    fn open_dir(&self, relative: &str) -> Result<Object<dyn Directory>, ProviderError> {
        Self::open(&self.core, &self.join(relative)?)
    }

    fn stat(&self, relative: &str, follow: bool) -> Result<FileStat, ProviderError> {
        let path = self.join(relative)?;
        Ok(stat_of(&self.metadata(&path, follow)?))
    }

    fn read_dir(&self, relative: &str) -> Result<Object<dyn DirReader>, ProviderError> {
        let path = self.join(relative)?;
        if self.metadata(&path, true)?.kind != FileKind::Directory {
            return Err(failure(word::NOT_A_DIRECTORY, "that is not a directory"));
        }
        Ok(Listing {
            core: Arc::clone(&self.core),
            path,
            state: Mutex::new(Page::default()),
        }
        .into_object())
    }

    fn open_file(
        &self,
        relative: &str,
        options: OpenModel,
    ) -> Result<Object<dyn File>, ProviderError> {
        let path = self.join(relative)?;
        Remote::open(&self.core, path, &options)
    }

    fn create_dir(
        &self,
        relative: &str,
        mode: Option<u32>,
        parents: bool,
    ) -> Result<(), ProviderError> {
        let mode = mode.filter(|_| {
            self.core
                .info()
                .is_ok_and(|info| info.filesystem.unix_modes)
        });
        let path = self.join(relative)?;
        self.core.call(|fs| {
            fs.control()
                .call(
                    Call::Mkdir {
                        path,
                        parents,
                        mode,
                    },
                    self.timeout(),
                )
                .map(drop)
        })
    }

    fn remove_dir(&self, relative: &str) -> Result<(), ProviderError> {
        let path = self.join(relative)?;
        if self.metadata(&path, false)?.kind != FileKind::Directory {
            return Err(failure(word::NOT_A_DIRECTORY, "that is not a directory"));
        }
        self.core.call(|fs| fs.remove(&path, false))
    }

    fn remove_dir_all(&self, relative: &str) -> Result<(), ProviderError> {
        let path = self.join(relative)?;
        if self.metadata(&path, false)?.kind != FileKind::Directory {
            return Err(failure(word::NOT_A_DIRECTORY, "that is not a directory"));
        }
        self.core.call(|fs| fs.remove(&path, true))
    }

    fn remove_file(&self, relative: &str) -> Result<(), ProviderError> {
        let path = self.join(relative)?;
        if self.metadata(&path, false)?.kind == FileKind::Directory {
            return Err(failure(word::IS_A_DIRECTORY, "that is a directory"));
        }
        self.core.call(|fs| fs.remove(&path, false))
    }

    fn rename(&self, from: &str, to: &str, overwrite: bool) -> Result<(), ProviderError> {
        let (from, to) = (self.join(from)?, self.join(to)?);
        self.core.call(|fs| fs.rename(&from, &to, overwrite))
    }

    fn hard_link(&self, _from: &str, _to: &str) -> Result<(), ProviderError> {
        Err(unsupported("the node has no operation for a hard link"))
    }

    fn symlink(&self, target: &str, link: &str, _to_directory: bool) -> Result<(), ProviderError> {
        let link = self.join(link)?;
        self.core.call(|fs| fs.symlink(target, &link))
    }

    fn read_link(&self, relative: &str) -> Result<String, ProviderError> {
        let path = self.join(relative)?;
        self.core.call(|fs| fs.readlink(&path))
    }

    fn set_times(
        &self,
        relative: &str,
        accessed: Option<TimeModel>,
        modified: Option<TimeModel>,
    ) -> Result<(), ProviderError> {
        let path = self.join(relative)?;
        self.core.call(|fs| {
            fs.set_times(
                &path,
                accessed.map(timestamp_of),
                modified.map(timestamp_of),
            )
        })
    }

    fn set_mode(&self, relative: &str, mode: u32) -> Result<(), ProviderError> {
        let path = self.join(relative)?;
        self.core.call(|fs| fs.set_mode(&path, mode))
    }

    fn set_readonly(&self, relative: &str, readonly: bool) -> Result<(), ProviderError> {
        let path = self.join(relative)?;
        self.core.call(|fs| fs.set_readonly(&path, readonly))
    }
}

impl Dir {
    fn timeout(&self) -> Option<std::time::Duration> {
        Some(self.core.settings.call_timeout.get())
    }
}

/// One directory's listing, read a page at a time.
#[derive(Debug)]
struct Listing {
    core: Arc<Core>,
    path: String,
    state: Mutex<Page>,
}

#[derive(Debug, Default)]
struct Page {
    after: Option<String>,
    ended: bool,
    waiting: VecDeque<DirEntryModel>,
}

impl DirReader for Listing {
    fn next(&self, max: u64) -> Result<Vec<DirEntryModel>, ProviderError> {
        let want = usize::try_from(max).unwrap_or(usize::MAX);
        let mut page = lock(&self.state);
        if want == 0 {
            return Ok(Vec::new());
        }
        while page.waiting.len() < want && !page.ended {
            let limit = max.clamp(1, self.core.settings.list_page);
            let after = page.after.clone();
            let listed = self
                .core
                .call(|fs| fs.list(&self.path, after.as_deref(), Some(limit)))?;
            page.ended = listed.next.is_none();
            page.after = listed.next;
            for entry in listed.entries {
                let stat = stat_of(&entry.metadata);
                page.waiting
                    .push_back(DirEntryModel::new(entry.name, Some(stat)));
            }
        }
        let count = want.min(page.waiting.len());
        Ok(page.waiting.drain(..count).collect())
    }
}
