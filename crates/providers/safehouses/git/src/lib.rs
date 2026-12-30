// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! `ai6-safehouse-git`: the `git` safe-house provider. Each Mission gets a worktree of the
//! Operation's checkout on a new branch; the work is read back as commits. A spec with
//! `clone_to` gets a clone of a repository instead, saved to a branch it shares. The Git logic
//! is plain Rust in `worktree.rs` and `clone.rs`; this file is the thin layer that implements
//! the kind.

#![doc = include_str!("../README.md")]

ai6::guatiao::providers!(Git);

mod borrowed;
mod carry;
mod clone;
#[cfg(test)]
mod copy_tests;
mod dir;
mod identity;
mod place;
#[cfg(test)]
mod place_tests;
mod taken;
#[cfg(test)]
mod taken_tests;
mod worktree;

use ai6::directorates::q::safehouse::{
    ChangeLog, CheckpointSpec, SafeHouseInfo, SafeHouseProvider, SafeHouseRun, SafeHouseSpec,
};
use ai6::guatiao::library::{Object, ProviderError};
use ai6::guatiao::{FromValue, Schema, Status, ToValue, Value};

use worktree::{Runner, Worktree};

/// The most of a repository's own files that is read for one command: more than the index and the
/// refs of the largest public repositories take, with every ref a file of its own.
const CARRY_BYTES: u64 = 256 * 1024 * 1024;

/// The most one command may print.
const OUTPUT_BYTES: u64 = 512 * 1024 * 1024;

/// The most that is copied of the objects a push reads.
const COPY_BYTES: u64 = 4 * 1024 * 1024 * 1024;

/// `git` provider configuration; every field has a default. The fields in the `operation`
/// section are an Operation's to set (`workspace.settings`); the Station's placement reads them
/// to build each Mission's [`SafeHouseSpec`] and its checkpoints. The others are the Station's.
#[derive(ToValue, FromValue, Schema, Debug, Clone, PartialEq, Eq)]
#[map(crate = ::ai6::guatiao)]
pub struct GitConfig {
    /// The revision each Mission starts from.
    #[schema(title = "Start from revision", section = "operation")]
    #[map(default = "HEAD".to_owned())]
    pub base: String,
    /// The name each Mission's branch gets; {id}, {slug} and {operation} are filled in.
    #[schema(title = "Branch name", section = "operation")]
    #[map(default = "{id}-{slug}".to_owned())]
    pub branch: String,
    /// Give each Mission its own copy. Off, Missions work in the source itself.
    #[schema(title = "A copy for each Mission", section = "operation")]
    #[map(default = true)]
    pub isolate: bool,
    /// The git remote, by name or address, each Mission's work is saved to, so a later run
    /// on another Station carries on from it. Empty pushes nothing.
    #[schema(title = "Save work to remote", section = "operation")]
    pub checkpoint_remote: Option<String>,
    /// Seconds between saves of a running Mission's work.
    #[schema(title = "Save every", format = "seconds", section = "operation")]
    #[map(default = 300)]
    pub checkpoint_secs: u64,
    /// Milliseconds one Git command may run before it is killed. Default 120000.
    #[map(default = 120_000)]
    pub git_timeout_ms: u64,
    /// Milliseconds between measurements of the directories a size-bounded command (a clone)
    /// fills. Default 250.
    #[map(default = 250)]
    pub measure_every_ms: u64,
    /// The most bytes of a repository's own files (its index, list of refs, logs, configuration)
    /// that are read for one Git command, all together, a sparse file by its length. Past it the
    /// command is not run and the work stays where it is. Default 268435456 (256 MiB), more than
    /// the index and refs of the largest public repositories take.
    #[schema(format = "bytes")]
    #[map(default = CARRY_BYTES)]
    pub carry_bytes: u64,
    /// The most bytes one Git command may print before it is stopped; a diff is cut there.
    /// Default 536870912 (512 MiB).
    #[schema(format = "bytes")]
    #[map(default = OUTPUT_BYTES)]
    pub output_bytes: u64,
    /// The most bytes of a repository's objects that are copied for one push, or for a trial's
    /// clone. Files are copied when the Station's temporary directory (`TMPDIR`, on Windows `TMP`)
    /// is on another file system than the checkout and, on Linux, they are under 1 MiB. Past it
    /// nothing is pushed and the work stays where it is. Default 4294967296 (4 GiB).
    #[schema(format = "bytes")]
    #[map(default = COPY_BYTES)]
    pub copy_bytes: u64,
    /// Directories of repositories on this machine a checkout may borrow objects from
    /// (`git clone --reference`) while its work is pushed. One that lists the address the work
    /// goes to as a remote of its own need not be named. Default none.
    #[map(default)]
    pub alternates: Vec<String>,
    /// Refuse to push work that shares no history with the branch it is based on or saved to,
    /// which is what a Mission started before a history reset would push back. Set `false` to
    /// push such work anyway. Default true.
    #[map(default = true)]
    pub require_shared_root: bool,
    /// Push work although its base branch was rewritten (force-pushed) since the Mission
    /// began, or its history no longer descends from the commit it started from. Off by
    /// default: such work is refused, naming the commits. Set per Operation.
    #[schema(title = "Push work on a rewritten base", section = "operation")]
    #[map(default)]
    pub allow_rewritten_base: bool,
}

impl Default for GitConfig {
    fn default() -> Self {
        Self {
            base: "HEAD".to_owned(),
            branch: "{id}-{slug}".to_owned(),
            isolate: true,
            checkpoint_remote: None,
            checkpoint_secs: 300,
            git_timeout_ms: 120_000,
            measure_every_ms: 250,
            carry_bytes: CARRY_BYTES,
            output_bytes: OUTPUT_BYTES,
            copy_bytes: COPY_BYTES,
            alternates: Vec::new(),
            require_shared_root: true,
            allow_rewritten_base: false,
        }
    }
}

/// Makes a Mission's workspace with Git: a worktree, or a clone.
#[derive(Debug, Clone, Default, ai6::guatiao::Provider)]
#[provider(
    SafeHouseProvider,
    id = "git",
    name = "git",
    crate = ::ai6::guatiao,
    config = GitConfig
)]
pub struct Git {
    config: GitConfig,
}

impl Git {
    /// A provider with `config`.
    pub fn new(config: GitConfig) -> Self {
        Self { config }
    }
}

impl TryFrom<GitConfig> for Git {
    type Error = ProviderError;

    fn try_from(config: GitConfig) -> Result<Self, Self::Error> {
        Ok(Self::new(config))
    }
}

impl SafeHouseProvider for Git {
    fn open(&self, spec: &Value) -> Result<Object<dyn SafeHouseRun>, ProviderError> {
        let spec = SafeHouseSpec::from_value(spec)
            .map_err(|error| refuse(Status::GUATIAO_ERR_BAD_VALUE, error))?;
        let worktree = Worktree::open_with(
            &spec,
            Runner {
                timeout: std::time::Duration::from_millis(self.config.git_timeout_ms),
                measure_every: std::time::Duration::from_millis(self.config.measure_every_ms),
                require_shared_root: self.config.require_shared_root,
                require_ancestry: !spec.allow_rewritten_base,
                carry_bytes: self.config.carry_bytes,
                output_bytes: self.config.output_bytes,
                copy_bytes: self.config.copy_bytes,
            },
            &self.config.alternates,
        )
        .map_err(|error| refuse(Status::GUATIAO_ERR_INTERNAL, error))?;
        Ok(GitSafeHouse(worktree).into_object())
    }
}

struct GitSafeHouse(Worktree);

impl SafeHouseRun for GitSafeHouse {
    fn info(&self) -> Result<Value, ProviderError> {
        value(&SafeHouseInfo {
            path: self.0.path.to_string_lossy().into_owned(),
            branch: self.0.branch.clone(),
            base: Some(self.0.base.clone()),
            supports_history: true,
            isolated: self.0.isolated,
            detached: self.0.detached,
            stale_base: self.0.stale_base.clone(),
        })
    }

    fn changes(&self) -> Result<Value, ProviderError> {
        let changes = self
            .0
            .changes()
            .map_err(|error| refuse(Status::GUATIAO_ERR_INTERNAL, error))?;
        value(&ChangeLog { changes })
    }

    fn finish(&self) -> Result<Value, ProviderError> {
        let report = self
            .0
            .finish()
            .map_err(|error| refuse(Status::GUATIAO_ERR_INTERNAL, error))?;
        value(&report)
    }

    fn checkpoint(&self, spec: &Value) -> Result<Value, ProviderError> {
        let spec = CheckpointSpec::from_value(spec)
            .map_err(|error| refuse(Status::GUATIAO_ERR_BAD_VALUE, error))?;
        let saved = self
            .0
            .checkpoint(&spec)
            .map_err(|error| refuse(Status::GUATIAO_ERR_INTERNAL, error))?;
        value(&saved)
    }

    fn diff(&self, bytes: u64) -> Result<Value, ProviderError> {
        let diff = self
            .0
            .diff(usize::try_from(bytes).unwrap_or(usize::MAX))
            .map_err(|error| refuse(Status::GUATIAO_ERR_INTERNAL, error))?;
        value(&diff)
    }

    fn exports(&self) -> Result<Value, ProviderError> {
        let exports = self
            .0
            .exports()
            .map_err(|error| refuse(Status::GUATIAO_ERR_INTERNAL, error))?;
        value(&exports)
    }

    fn discard(&self) -> Result<(), ProviderError> {
        self.0
            .discard()
            .map_err(|error| refuse(Status::GUATIAO_ERR_INTERNAL, error))
    }
}

fn value(model: &impl ToValue) -> Result<Value, ProviderError> {
    model
        .to_value()
        .map_err(|error| refuse(Status::GUATIAO_ERR_INTERNAL, error))
}

fn refuse(status: Status, error: impl std::fmt::Display) -> ProviderError {
    ProviderError::new(status, &error.to_string())
}
