//! `ai6 theater repair`: what a host does for its own Station when the Station cannot be asked.
//!
//! The host keeps releases of the Station under one directory, which the `[node] install_dir`
//! setting names:
//!
//! ```text
//! <install_dir>/releases/<id>/{bin,lib}   one release, read-only once installed
//! <install_dir>/incoming/<id>/{bin,lib}   files arriving for a release not yet installed: the one
//!                                         directory a peer's default grant may write here
//! <install_dir>/manifests/<id>.json       the manifest each release was installed under
//! <install_dir>/current                   the release the Station runs
//! <install_dir>/node                      the last release that passed the health wait; the node runs it
//! <install_dir>/history.json              the order `current` moved in, and each release's manifest hash
//! ```
//!
//! An install does not trust what a peer could still be writing: the delivered directory (which may
//! not be a link) is moved to a staging directory no peer's grant reaches, and each file is opened
//! without following links, read once from that handle while it is hashed and copied into the
//! release, and the copy is what runs. Installed files are read-only. A rollback goes only to a
//! release that was installed this way, after its files are hashed against the manifest recorded
//! then.
//!
//! `current` and `node` are symbolic links on Unix and directory junctions on Windows. Installing a
//! release checks every file against its manifest before anything switches, switches `current`,
//! restarts the Station and waits for it to be up and checking in; a release that does not get
//! there is taken back. `node` moves forward only after that wait, so the node that does the
//! repairing is never the one that was just tried.

use std::fs;
use std::io::{self, Read};
use std::path::{Component, Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::bounds::Limit;
use crate::station::limits::NodeLimits;
use crate::wire::station_host::LogRead;

mod log;
pub(crate) use log::read as read_log;
pub use log::{LogText, LogsReport};

/// The directory of installed releases, in the install directory.
pub const RELEASES: &str = "releases";

/// The link to the release the Station runs.
pub const CURRENT: &str = "current";

/// The link to the release the node runs.
pub const NODE: &str = "node";

/// The order `current` moved in.
pub const HISTORY: &str = "history.json";

/// What a release being delivered was called while it was not yet installed; a directory of the
/// releases that ends so is never a release.
pub const PARTIAL: &str = ".partial";

/// Where the files of a release arrive, in the install directory.
pub const INCOMING: &str = "incoming";

/// Where a delivered release waits while it is checked and copied; no grant reaches it.
const STAGING: &str = ".staging";

/// The manifests the installed releases came with.
pub const MANIFESTS: &str = "manifests";

/// How often the health wait looks at the Station.
pub const HEALTH_POLL: Duration = Duration::from_secs(1);

/// The setting that makes installing and rolling back possible.
const INSTALL_SETTING: &str = "[node] install_dir";

/// Why a repair verb did not do what it was asked.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum RepairError {
    /// This host's settings leave the verb out; `setting` is the one to set.
    Unsupported {
        /// The setting that would allow it.
        setting: String,
        /// What it is needed for.
        message: String,
    },
    /// What was asked is not safe or not true: a manifest that does not match, a name that is not
    /// a release, a release that is not there.
    Refused {
        /// Why.
        message: String,
    },
    /// The host could not do it: a file, a link or a service failed.
    Failed {
        /// What failed.
        message: String,
    },
}

impl RepairError {
    /// A refusal with `message`.
    pub fn refused(message: impl Into<String>) -> Self {
        Self::Refused {
            message: message.into(),
        }
    }

    /// A failure with `message`.
    pub fn failed(message: impl Into<String>) -> Self {
        Self::Failed {
            message: message.into(),
        }
    }

    fn io(what: &Path, error: &io::Error) -> Self {
        Self::failed(format!("{}: {error}", what.display()))
    }
}

impl std::fmt::Display for RepairError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Unsupported { setting, message } => {
                write!(
                    formatter,
                    "unsupported on this host, {setting} is not set: {message}"
                )
            }
            Self::Refused { message } | Self::Failed { message } => formatter.write_str(message),
        }
    }
}

impl std::error::Error for RepairError {}

/// What the host's service manager does for the repair: the Station's and the node's units.
pub trait ServiceControl: Send + Sync {
    /// Restarts `unit` and returns once the manager has taken the request.
    ///
    /// # Errors
    ///
    /// Why the manager refused it.
    fn restart(&self, unit: &str) -> Result<(), String>;

    /// Restarts `unit` shortly after this process has answered, which may end this process: the
    /// request is made from a process that outlives it.
    ///
    /// # Errors
    ///
    /// Why the request could not be started.
    fn restart_after_answer(&self, unit: &str) -> Result<(), String>;

    /// Whether `unit` is running now.
    ///
    /// # Errors
    ///
    /// Why the manager could not say.
    fn active(&self, unit: &str) -> Result<bool, String>;

    /// What tells one run of `unit` from the next (its main process's ID): a unit that reports
    /// the same one before and after a restart was not restarted. None when the manager cannot say.
    ///
    /// # Errors
    ///
    /// Why the manager could not say.
    fn run_id(&self, unit: &str) -> Result<Option<String>, String> {
        let _ = unit;
        Ok(None)
    }

    /// The lines of `unit`'s log that `read` asks for, the oldest first. `read.unit` is already
    /// `unit`.
    ///
    /// # Errors
    ///
    /// Why they could not be read, such as an account that may not read the service's journal.
    fn logs(&self, unit: &str, read: &LogRead) -> Result<LogText, String>;

    /// Runs `binary config check` and returns its exit code and what it printed.
    ///
    /// # Errors
    ///
    /// Why it could not be run.
    fn config_check(&self, binary: &Path) -> Result<CheckRun, String>;
}

/// What `ai6 config check` did.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CheckRun {
    /// Its exit code; none when a signal ended it.
    pub code: Option<i32>,
    /// What it printed, standard output then standard error.
    pub output: String,
}

/// When the Station last checked in, as the Registry has it.
pub trait CheckIns: Send + Sync {
    /// The newest check-in of the Station that is no older than `within`, as Unix seconds.
    ///
    /// # Errors
    ///
    /// Why the Registry could not be read.
    fn last_seen(&self, within: Duration) -> Result<Option<f64>, String>;
}

/// Time, which the health wait spends.
pub trait Clock: Send + Sync {
    /// Now, as Unix seconds.
    fn now(&self) -> f64;

    /// Waits for `span`.
    fn pause(&self, span: Duration);
}

/// The system's clock.
#[derive(Debug, Clone, Copy, Default)]
pub struct SystemClock;

impl Clock for SystemClock {
    fn now(&self) -> f64 {
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0.0, |since| since.as_secs_f64())
    }

    fn pause(&self, span: Duration) {
        std::thread::sleep(span);
    }
}

/// What a release's files must be: the manifest the decision approved, version 1.
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Manifest {
    /// The manifest's format, `1`.
    pub version: u32,
    /// The release this describes.
    pub release: String,
    /// Every file of the release, and no other.
    pub files: Vec<ManifestFile>,
}

/// One file of a release.
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ManifestFile {
    /// Where it is, relative to the release and under `bin` or `lib`, with `/` between parts.
    pub path: String,
    /// The SHA-256 of its bytes, 64 hex digits.
    pub sha256: String,
    /// Whether it runs.
    #[serde(default)]
    pub executable: bool,
}

impl Manifest {
    /// A manifest of `release` listing `files`.
    #[must_use]
    pub fn new(release: impl Into<String>, files: Vec<ManifestFile>) -> Self {
        Self {
            version: 1,
            release: release.into(),
            files,
        }
    }
}

impl ManifestFile {
    /// A file at `path` with the digest `sha256`.
    #[must_use]
    pub fn new(path: impl Into<String>, sha256: impl Into<String>, executable: bool) -> Self {
        Self {
            path: path.into(),
            sha256: sha256.into(),
            executable,
        }
    }
}

/// The SHA-256 of `bytes`, as 64 lowercase hex digits.
#[must_use]
pub fn sha256_hex(bytes: &[u8]) -> String {
    data_encoding::HEXLOWER.encode(&Sha256::digest(bytes))
}

/// What `status` found.
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct StatusReport {
    /// The unit that runs the Station.
    pub station_unit: String,
    /// The unit that runs the node.
    pub node_unit: String,
    /// Whether the Station's unit is running; none when the manager could not say.
    pub station_active: Option<bool>,
    /// The Station's newest check-in within `[node] health_wait`, as Unix seconds.
    pub last_check_in: Option<f64>,
    /// The install directory, when one is set.
    pub install_dir: Option<String>,
    /// The release the Station runs.
    pub current: Option<String>,
    /// The release the node runs.
    pub node: Option<String>,
    /// Every installed release, oldest first.
    pub releases: Vec<String>,
    /// What could not be read, each with why.
    pub problems: Vec<String>,
}

/// What `restart` did.
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RestartReport {
    /// The unit that was restarted.
    pub unit: String,
}

/// What `install` or `rollback` did.
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MoveReport {
    /// Whether the release asked for runs, healthy.
    pub ok: bool,
    /// The release asked for.
    pub release: String,
    /// The release `current` named before.
    pub previous: Option<String>,
    /// Whether `current` was put back to `previous` because the release did not get healthy.
    pub rolled_back: bool,
    /// The release `current` names now.
    pub current: Option<String>,
    /// Whether `node` now names `release`: it moves only after the health wait passed.
    pub node_moved: bool,
    /// Releases removed to keep `[node] releases_keep`.
    pub pruned: Vec<String>,
    /// Why the release was not healthy.
    pub reason: Option<String>,
    /// Whether the node restarts its own unit once this answer is out, to run the new release.
    pub restart_node: bool,
}

/// What `manifest` read: what an install of it would put on the host.
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ManifestReport {
    /// The release it describes.
    pub release: String,
    /// The manifest file's own SHA-256: what a decision approves.
    pub sha256: String,
    /// How many files it lists.
    pub files: usize,
    /// The release, the digest and every file with its digest, as the approver reads them.
    pub summary: String,
}

/// The one JSON object a verb prints.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "verb", rename_all = "kebab-case")]
pub enum Report {
    /// `status`.
    Status(StatusReport),
    /// `logs`.
    Logs(LogsReport),
    /// `config-check`.
    ConfigCheck(CheckRun),
    /// `restart`.
    Restart(RestartReport),
    /// `rollback`.
    Rollback(MoveReport),
    /// `install`.
    Install(MoveReport),
    /// `manifest`.
    Manifest(ManifestReport),
}

impl Report {
    /// Whether the verb did what it was asked.
    #[must_use]
    pub fn ok(&self) -> bool {
        match self {
            Self::Status(_) | Self::Logs(_) | Self::Restart(_) | Self::Manifest(_) => true,
            Self::ConfigCheck(run) => run.code == Some(0),
            Self::Rollback(moved) | Self::Install(moved) => moved.ok,
        }
    }

    /// The node's own unit is to be restarted after this answer.
    #[must_use]
    pub fn restart_node(&self) -> bool {
        matches!(self, Self::Rollback(moved) | Self::Install(moved) if moved.restart_node)
    }
}

/// The directories of one install.
#[derive(Debug, Clone)]
struct Layout {
    root: PathBuf,
}

impl Layout {
    fn releases(&self) -> PathBuf {
        self.root.join(RELEASES)
    }

    fn release(&self, id: &str) -> PathBuf {
        self.releases().join(id)
    }

    fn incoming(&self, id: &str) -> PathBuf {
        self.root.join(INCOMING).join(id)
    }

    fn staging(&self, id: &str) -> PathBuf {
        self.root.join(STAGING).join(id)
    }

    fn building(&self, id: &str) -> PathBuf {
        self.releases().join(format!("{id}.building"))
    }

    fn manifest(&self, id: &str) -> PathBuf {
        self.root.join(MANIFESTS).join(format!("{id}.json"))
    }

    fn link(&self, name: &str) -> PathBuf {
        self.root.join(name)
    }

    fn history(&self) -> PathBuf {
        self.root.join(HISTORY)
    }

    /// The release a link names; none when there is no link, or it names something else.
    fn named_by(&self, name: &str) -> Option<String> {
        let target = fs::read_link(self.link(name)).ok()?;
        let parent = target.parent()?;
        (parent == self.releases())
            .then(|| target.file_name()?.to_str().map(str::to_owned))
            .flatten()
    }

    /// Every installed release, oldest first: those `history.json` names in its order, then any
    /// other in name order.
    fn installed(&self, history: &History) -> Vec<String> {
        let mut on_disk: Vec<String> = fs::read_dir(self.releases())
            .into_iter()
            .flatten()
            .flatten()
            .filter(|entry| entry.file_type().is_ok_and(|kind| kind.is_dir()))
            .filter_map(|entry| entry.file_name().into_string().ok())
            .filter(|name| !name.ends_with(PARTIAL) && !name.ends_with(".building"))
            .collect();
        on_disk.sort();
        let mut ordered: Vec<String> = Vec::new();
        let mut seen = std::collections::BTreeSet::new();
        for name in &history.switched {
            if on_disk.contains(name) {
                // The newest mention of a release is where it belongs in the order.
                seen.insert(name.clone());
                ordered.retain(|held| held != name);
                ordered.push(name.clone());
            }
        }
        let mut unlisted: Vec<String> = on_disk
            .into_iter()
            .filter(|name| !seen.contains(name))
            .collect();
        unlisted.append(&mut ordered);
        unlisted
    }
}

/// The order `current` moved in.
#[derive(Debug, Default, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct History {
    version: u32,
    switched: Vec<String>,
    /// The SHA-256 of the manifest each release was installed under.
    #[serde(default)]
    manifests: std::collections::BTreeMap<String, String>,
}

impl History {
    fn read(layout: &Layout) -> Result<Self, RepairError> {
        let file = layout.history();
        match fs::read(&file) {
            Ok(bytes) => serde_json::from_slice(&bytes).map_err(|error| {
                RepairError::failed(format!("{} is not a history: {error}", file.display()))
            }),
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(Self {
                version: 1,
                switched: Vec::new(),
                manifests: std::collections::BTreeMap::new(),
            }),
            Err(error) => Err(RepairError::io(&file, &error)),
        }
    }

    fn push(&mut self, layout: &Layout, release: &str) -> Result<(), RepairError> {
        self.switched.push(release.to_owned());
        self.save(layout)
    }

    /// Forgets the releases `gone`.
    fn forget(&mut self, layout: &Layout, gone: &[String]) -> Result<(), RepairError> {
        self.switched.retain(|name| !gone.contains(name));
        self.manifests.retain(|name, _| !gone.contains(name));
        self.save(layout)
    }

    fn save(&mut self, layout: &Layout) -> Result<(), RepairError> {
        self.version = 1;
        let file = layout.history();
        let text =
            serde_json::to_vec(self).map_err(|error| RepairError::failed(error.to_string()))?;
        crate::private_file::replace(&file, &text).map_err(|error| RepairError::io(&file, &error))
    }
}

/// Points `link` at `target`, replacing what it pointed at, so that a reader sees the old release or
/// the new one and never neither.
fn point(link: &Path, target: &Path) -> io::Result<()> {
    #[cfg(unix)]
    {
        let mut name = link.file_name().unwrap_or_default().to_owned();
        name.push(".switching");
        let temporary = link.with_file_name(name);
        match fs::remove_file(&temporary) {
            Err(error) if error.kind() != io::ErrorKind::NotFound => return Err(error),
            _ => {}
        }
        std::os::unix::fs::symlink(target, &temporary)?;
        fs::rename(&temporary, link)
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt as _;
        // A junction needs no privilege. The one in place is set aside, not removed, until the new
        // one stands, so a failure leaves the old release named and never none.
        let mut aside = link.file_name().unwrap_or_default().to_owned();
        aside.push(".aside");
        let aside = link.with_file_name(aside);
        match fs::remove_dir(&aside) {
            Err(error) if error.kind() != io::ErrorKind::NotFound => return Err(error),
            _ => {}
        }
        let held = match fs::rename(link, &aside) {
            Ok(()) => true,
            Err(error) if error.kind() == io::ErrorKind::NotFound => false,
            Err(error) => return Err(error),
        };
        for text in [link, target] {
            let text = text.display().to_string();
            if text.contains(['"', '&', '|', '<', '>', '^', '%']) {
                return Err(io::Error::other(format!(
                    "{text:?} holds a character a junction's path may not"
                )));
            }
        }
        let made = std::process::Command::new("cmd")
            .raw_arg(format!(
                "/C mklink /J \"{}\" \"{}\"",
                link.display(),
                target.display()
            ))
            .output();
        match made {
            Ok(done) if done.status.success() => {
                if held {
                    let _ = fs::remove_dir(&aside);
                }
                Ok(())
            }
            other => {
                if held {
                    let _ = fs::rename(&aside, link);
                }
                Err(match other {
                    Ok(done) => {
                        io::Error::other(String::from_utf8_lossy(&done.stdout).trim().to_owned())
                    }
                    Err(error) => error,
                })
            }
        }
    }
}

/// Whether `id` can name a release: one directory name that is not a hidden file or a partial one.
fn release_name(id: &str) -> Result<(), RepairError> {
    let word = !id.is_empty()
        && id.len() <= 128
        && !id.starts_with('.')
        && id
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'_' | b'-'));
    if word && !id.ends_with(PARTIAL) {
        Ok(())
    } else {
        Err(RepairError::refused(format!(
            "{id:?} is not a release name: 1 to 128 letters, digits, '.', '_' or '-', not starting with '.'"
        )))
    }
}

/// A manifest path as the parts it names, when it is a path inside `bin` or `lib` and nowhere else.
fn manifest_path(path: &str) -> Result<Vec<&str>, RepairError> {
    let parts: Vec<&str> = path.split('/').collect();
    let inside = parts.len() >= 2
        && matches!(parts[0], "bin" | "lib")
        && parts
            .iter()
            .all(|part| !part.is_empty() && *part != "." && *part != ".." && !part.contains('\\'))
        && Path::new(path)
            .components()
            .all(|part| matches!(part, Component::Normal(_)));
    if inside {
        Ok(parts)
    } else {
        Err(RepairError::refused(format!(
            "{path:?} is not a file of a release: it must be under bin/ or lib/, with no '..' or absolute part"
        )))
    }
}

/// Every file under `dir`, as the manifest spells their paths. A link or anything that is not a
/// file or a directory is refused: a release holds files.
fn files_under(dir: &Path, prefix: &str, found: &mut Vec<String>) -> Result<(), RepairError> {
    for entry in fs::read_dir(dir).map_err(|error| RepairError::io(dir, &error))? {
        let entry = entry.map_err(|error| RepairError::io(dir, &error))?;
        let name = entry.file_name().to_string_lossy().into_owned();
        let relative = if prefix.is_empty() {
            name
        } else {
            format!("{prefix}/{name}")
        };
        let kind = entry
            .file_type()
            .map_err(|error| RepairError::io(&entry.path(), &error))?;
        if kind.is_dir() {
            files_under(&entry.path(), &relative, found)?;
        } else if kind.is_file() {
            found.push(relative);
        } else {
            return Err(RepairError::refused(format!(
                "{relative} is a link or a special file: a release holds only files"
            )));
        }
    }
    Ok(())
}

/// Opens `path` for reading without following a link, and only if it is a regular file.
fn open_no_follow(path: &Path) -> io::Result<fs::File> {
    #[cfg(unix)]
    let file = {
        use std::os::unix::fs::OpenOptionsExt as _;
        fs::OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_NOFOLLOW)
            .open(path)?
    };
    #[cfg(not(unix))]
    let file = {
        if fs::symlink_metadata(path)?.file_type().is_symlink() {
            return Err(io::Error::other("a link, not a file"));
        }
        fs::File::open(path)?
    };
    if file.metadata()?.is_file() {
        Ok(file)
    } else {
        Err(io::Error::other("not a regular file"))
    }
}

/// Makes the copy read-only, executable when the manifest says it runs, through its handle.
fn set_installed_mode(file: &fs::File, executable: bool) -> io::Result<()> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        file.set_permissions(fs::Permissions::from_mode(if executable {
            0o555
        } else {
            0o444
        }))
    }
    #[cfg(not(unix))]
    {
        let _ = executable;
        let mut permissions = file.metadata()?.permissions();
        permissions.set_readonly(true);
        file.set_permissions(permissions)
    }
}

/// Makes every directory under `root`, and `root`, read-only.
fn lock_directories(root: &Path) -> io::Result<()> {
    for entry in fs::read_dir(root)? {
        let entry = entry?;
        if entry.file_type()?.is_dir() {
            lock_directories(&entry.path())?;
        }
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        fs::set_permissions(root, fs::Permissions::from_mode(0o555))?;
    }
    #[cfg(not(unix))]
    {
        let mut permissions = fs::metadata(root)?.permissions();
        permissions.set_readonly(true);
        fs::set_permissions(root, permissions)?;
    }
    Ok(())
}

/// Removes `dir`, read-only files and directories included.
fn remove_release(dir: &Path) -> io::Result<()> {
    fn writable(path: &Path) -> io::Result<()> {
        let meta = fs::symlink_metadata(path)?;
        if meta.is_dir() {
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt as _;
                fs::set_permissions(path, fs::Permissions::from_mode(0o755))?;
            }
            // Off Unix the read-only flag is the only permission: clearing it writes no mode bits.
            #[cfg(not(unix))]
            {
                let mut permissions = meta.permissions();
                #[allow(clippy::permissions_set_readonly_false)]
                permissions.set_readonly(false);
                fs::set_permissions(path, permissions)?;
            }
            for entry in fs::read_dir(path)? {
                writable(&entry?.path())?;
            }
        } else if !meta.file_type().is_symlink() {
            let mut permissions = meta.permissions();
            #[allow(clippy::permissions_set_readonly_false)]
            permissions.set_readonly(false);
            fs::set_permissions(path, permissions)?;
        }
        Ok(())
    }
    writable(dir)?;
    fs::remove_dir_all(dir)
}

/// A directory only its owner enters, where the platform has such a mode.
fn private_dir(dir: &Path) {
    let _ = crate::private_file::restrict_dir(dir);
}

/// Installs, rolls back and reports on one host's Station.
pub struct Repair {
    limits: NodeLimits,
    control: Arc<dyn ServiceControl>,
    check_ins: Arc<dyn CheckIns>,
    clock: Arc<dyn Clock>,
    poll: Duration,
}

impl Repair {
    /// A repair by the `[node]` settings `limits`, over the host's service manager `control` and the
    /// Station's check-ins; the health wait looks every `poll`.
    #[must_use]
    pub fn new(
        limits: NodeLimits,
        control: Arc<dyn ServiceControl>,
        check_ins: Arc<dyn CheckIns>,
        clock: Arc<dyn Clock>,
        poll: Duration,
    ) -> Self {
        Self {
            limits,
            control,
            check_ins,
            clock,
            poll,
        }
    }

    fn layout(&self) -> Result<Layout, RepairError> {
        let Some(dir) = &self.limits.install_dir else {
            return Err(RepairError::Unsupported {
                setting: INSTALL_SETTING.to_owned(),
                message: "the directory that holds this Station's releases, `current` and `node`"
                    .to_owned(),
            });
        };
        let root = PathBuf::from(dir);
        if !root.is_absolute() {
            return Err(RepairError::refused(format!(
                "{INSTALL_SETTING} {dir:?} is not an absolute path"
            )));
        }
        Ok(Layout { root })
    }

    fn health_wait(&self) -> Duration {
        self.limits.health_wait.0
    }

    /// What this host's Station is doing and which releases it has.
    ///
    /// # Errors
    ///
    /// None: what cannot be read is named in the report.
    pub fn status(&self) -> Result<Report, RepairError> {
        let unit = self.limits.station_unit_name();
        let mut problems = Vec::new();
        let station_active = match self.control.active(unit) {
            Ok(active) => Some(active),
            Err(error) => {
                problems.push(format!("{unit}: {error}"));
                None
            }
        };
        let last_check_in = match self.check_ins.last_seen(self.health_wait()) {
            Ok(seen) => seen,
            Err(error) => {
                problems.push(format!("check-ins: {error}"));
                None
            }
        };
        let (mut current, mut node, mut releases) = (None, None, Vec::new());
        if let Ok(layout) = self.layout() {
            current = layout.named_by(CURRENT);
            node = layout.named_by(NODE);
            match History::read(&layout) {
                Ok(history) => releases = layout.installed(&history),
                Err(error) => problems.push(error.to_string()),
            }
        }
        Ok(Report::Status(StatusReport {
            station_unit: unit.to_owned(),
            node_unit: self.limits.node_unit_name().to_owned(),
            station_active,
            last_check_in,
            install_dir: self.limits.install_dir.clone(),
            current,
            node,
            releases,
            problems,
        }))
    }

    /// The lines of the Station's log, or its node's, that `read` asks for.
    ///
    /// # Errors
    ///
    /// The log could not be read.
    pub fn logs(&self, read: &LogRead) -> Result<Report, RepairError> {
        read_log(self.control.as_ref(), &self.limits, read).map(Report::Logs)
    }

    /// Runs the current release's `ai6 config check`.
    ///
    /// # Errors
    ///
    /// No install directory is set, no release is current, or the check could not be run.
    pub fn config_check(&self) -> Result<Report, RepairError> {
        let layout = self.layout()?;
        let binary = layout
            .link(CURRENT)
            .join("bin")
            .join(format!("ai6{}", std::env::consts::EXE_SUFFIX));
        if layout.named_by(CURRENT).is_none() {
            return Err(RepairError::refused(
                "no release is current: there is no `ai6` to check the configuration with",
            ));
        }
        self.control
            .config_check(&binary)
            .map(Report::ConfigCheck)
            .map_err(RepairError::failed)
    }

    /// Restarts the Station's unit.
    ///
    /// # Errors
    ///
    /// The service manager refused.
    pub fn restart(&self) -> Result<Report, RepairError> {
        let unit = self.limits.station_unit_name();
        self.control.restart(unit).map_err(RepairError::failed)?;
        Ok(Report::Restart(RestartReport {
            unit: unit.to_owned(),
        }))
    }

    /// Waits for the Station's unit to run, as a process that is not the one before the restart, and to
    /// check in `[node] health_stable` times after `since` without the process changing or the unit
    /// stopping in between; the reason it did not, when it did not within `[node] health_wait`.
    fn wait_healthy(&self, since: f64, before: Option<&str>) -> Result<(), String> {
        let unit = self.limits.station_unit_name();
        let need = usize::try_from(self.limits.health_stable.max(1)).unwrap_or(1);
        let deadline = self.clock.now() + self.health_wait().as_secs_f64();
        let mut seen: Vec<f64> = Vec::new();
        let mut run: Option<String> = None;
        let mut same_process = true;
        loop {
            let active = self.control.active(unit);
            let within = Duration::from_secs_f64((self.clock.now() - since).max(0.0) + 1.0);
            let checked = self.check_ins.last_seen(within);
            if active.as_ref().is_ok_and(|up| *up) {
                let now_run = self.control.run_id(unit).ok().flatten();
                same_process = before.is_some() && now_run.as_deref() == before;
                if !same_process {
                    if run.is_some() && run != now_run {
                        // The process was replaced again: the check-ins so far were its predecessor's.
                        seen.clear();
                    }
                    run = now_run;
                    if let Ok(Some(at)) = checked
                        && at >= since
                        && seen.last().is_none_or(|last| at > *last)
                    {
                        seen.push(at);
                    }
                }
            } else {
                seen.clear();
                run = None;
            }
            if seen.len() >= need {
                return Ok(());
            }
            if self.clock.now() >= deadline {
                return Err(format!(
                    "the Station was not up and checking in within {}s: {unit} {}, check-ins {} of {need}",
                    self.health_wait().as_secs(),
                    match active {
                        Ok(true) if same_process => {
                            "running as the process it was before the restart".to_owned()
                        }
                        Ok(true) => "running".to_owned(),
                        Ok(false) => "not running".to_owned(),
                        Err(error) => format!("unknown ({error})"),
                    },
                    match checked {
                        Ok(Some(_)) => format!("{} since the restart", seen.len()),
                        Ok(None) => "none seen".to_owned(),
                        Err(error) => format!("unreadable ({error})"),
                    },
                ));
            }
            self.clock.pause(self.poll);
        }
    }

    /// Runs `release` as the Station's release: `current` points at it, the Station restarts and is
    /// waited for. Without health, `current` goes back to `back_to` and the Station restarts onto it.
    fn run_release(
        &self,
        layout: &Layout,
        history: &mut History,
        release: &str,
        back_to: Option<&str>,
    ) -> Result<MoveReport, RepairError> {
        let unit = self.limits.station_unit_name();
        let previous = layout.named_by(CURRENT);
        let before = self.control.run_id(unit).ok().flatten();
        let since = self.clock.now();
        point(&layout.link(CURRENT), &layout.release(release))
            .map_err(|error| RepairError::io(&layout.link(CURRENT), &error))?;
        history.push(layout, release)?;
        let mut report = MoveReport {
            ok: false,
            release: release.to_owned(),
            previous,
            rolled_back: false,
            current: Some(release.to_owned()),
            node_moved: false,
            pruned: Vec::new(),
            reason: None,
            restart_node: false,
        };
        let healthy = self
            .control
            .restart(unit)
            .map_err(|error| format!("{unit} did not restart: {error}"))
            .and_then(|()| self.wait_healthy(since, before.as_deref()));
        match healthy {
            Ok(()) => {
                point(&layout.link(NODE), &layout.release(release))
                    .map_err(|error| RepairError::io(&layout.link(NODE), &error))?;
                report.ok = true;
                report.node_moved = true;
                report.restart_node = true;
                report.pruned = self.prune(layout, history)?;
                if !report.pruned.is_empty() {
                    history.forget(layout, &report.pruned)?;
                }
            }
            Err(reason) => {
                report.reason = Some(match back_to {
                    Some(_) => reason,
                    None => format!("{reason}; there is no earlier release to return to"),
                });
                if let Some(back) = back_to.filter(|back| layout.release(back).is_dir()) {
                    point(&layout.link(CURRENT), &layout.release(back))
                        .map_err(|error| RepairError::io(&layout.link(CURRENT), &error))?;
                    history.push(layout, back)?;
                    // The release that was running is started again; whether it comes up is its own
                    // report, not this one's.
                    if let Err(error) = self.control.restart(unit) {
                        report.reason = report.reason.map(|reason| {
                            format!("{reason}; {unit} did not restart on {back}: {error}")
                        });
                    }
                    report.rolled_back = true;
                    report.current = Some(back.to_owned());
                }
            }
        }
        Ok(report)
    }

    /// Removes the oldest releases past `[node] releases_keep`, never the ones `current` and `node`
    /// name; returns what it removed.
    fn prune(&self, layout: &Layout, history: &History) -> Result<Vec<String>, RepairError> {
        let held: Vec<String> = [CURRENT, NODE]
            .iter()
            .filter_map(|name| layout.named_by(name))
            .collect();
        let others: Vec<String> = layout
            .installed(history)
            .into_iter()
            .filter(|name| !held.contains(name))
            .collect();
        let keep = usize::try_from(self.limits.releases_keep).unwrap_or(usize::MAX);
        let surplus = others.len().saturating_sub(keep);
        let mut removed = Vec::new();
        for name in others.into_iter().take(surplus) {
            let dir = layout.release(&name);
            remove_release(&dir).map_err(|error| RepairError::io(&dir, &error))?;
            removed.push(name);
        }
        Ok(removed)
    }

    /// What the manifest `manifest` says of the release it names, as the approver is shown it: the
    /// release, the manifest's own SHA-256 and every file with its digest. The manifest is read
    /// and checked as an install reads it, and nothing is changed.
    ///
    /// # Errors
    ///
    /// The manifest cannot be read or is not a version 1 manifest.
    pub fn summarise(&self, manifest: &Path) -> Result<Report, RepairError> {
        let bytes = fs::read(manifest).map_err(|error| RepairError::io(manifest, &error))?;
        let parsed: Manifest = serde_json::from_slice(&bytes).map_err(|error| {
            RepairError::refused(format!("the manifest is not a version 1 manifest: {error}"))
        })?;
        for file in &parsed.files {
            manifest_path(&file.path)?;
        }
        let mut text = format!(
            "release {} manifest sha256 {}; {} files:",
            parsed.release,
            sha256_hex(&bytes),
            parsed.files.len()
        );
        for file in &parsed.files {
            text.push_str(&format!(
                "\n  {} {}{}",
                file.sha256,
                file.path,
                if file.executable { " (runs)" } else { "" }
            ));
        }
        Ok(Report::Manifest(ManifestReport {
            release: parsed.release,
            sha256: sha256_hex(&bytes),
            files: parsed.files.len(),
            summary: text,
        }))
    }

    /// Installs `release`, whose files are in `incoming/<release>` and whose manifest is the file
    /// `manifest`; when `manifest_sha256` is given the manifest's own digest must equal it (the
    /// digest a decision approved).
    ///
    /// The delivered directory is moved out of reach of every peer's grant, each file is opened
    /// without following a link and copied into the release while it is hashed, and the release is
    /// made read-only before anything switches. A release that is not healthy within
    /// `[node] health_wait` is taken back; the report says so.
    ///
    /// # Errors
    ///
    /// No install directory is set, the manifest or a file does not hold, or a link or the service
    /// manager failed.
    pub fn install(
        &self,
        release: &str,
        manifest: &Path,
        manifest_sha256: Option<&str>,
    ) -> Result<Report, RepairError> {
        let layout = self.layout()?;
        release_name(release)?;
        let bytes = fs::read(manifest).map_err(|error| RepairError::io(manifest, &error))?;
        let manifest_digest = sha256_hex(&bytes);
        if let Some(approved) = manifest_sha256
            && !approved.eq_ignore_ascii_case(&manifest_digest)
        {
            return Err(RepairError::refused(
                "the manifest is not the one approved: its SHA-256 differs",
            ));
        }
        let manifest: Manifest = serde_json::from_slice(&bytes).map_err(|error| {
            RepairError::refused(format!("the manifest is not a version 1 manifest: {error}"))
        })?;
        if manifest.version != 1 || manifest.release != release {
            return Err(RepairError::refused(format!(
                "the manifest is for release {:?} version {}, not release {release:?} version 1",
                manifest.release, manifest.version
            )));
        }
        let target = layout.release(release);
        if target.symlink_metadata().is_ok() {
            return Err(RepairError::refused(format!(
                "release {release:?} is already installed"
            )));
        }
        let incoming = layout.incoming(release);
        match incoming.symlink_metadata() {
            Ok(meta) if meta.is_dir() => {}
            Ok(_) => {
                return Err(RepairError::refused(format!(
                    "{} is a link or not a directory: a release arrives as a directory of files",
                    incoming.display()
                )));
            }
            Err(_) => {
                return Err(RepairError::refused(format!(
                    "{} is not there: the release's files are put there before it is installed",
                    incoming.display()
                )));
            }
        }
        // Out of reach first: after this nobody who holds only a grant writes what is checked.
        let staging = layout.staging(release);
        if let Some(parent) = staging.parent() {
            fs::create_dir_all(parent).map_err(|error| RepairError::io(parent, &error))?;
            private_dir(parent);
        }
        remove_release(&staging)
            .or_else(|error| {
                if error.kind() == io::ErrorKind::NotFound {
                    Ok(())
                } else {
                    Err(error)
                }
            })
            .map_err(|error| RepairError::io(&staging, &error))?;
        fs::rename(&incoming, &staging).map_err(|error| RepairError::io(&staging, &error))?;
        let building = layout.building(release);
        remove_release(&building)
            .or_else(|error| {
                if error.kind() == io::ErrorKind::NotFound {
                    Ok(())
                } else {
                    Err(error)
                }
            })
            .map_err(|error| RepairError::io(&building, &error))?;
        let built = self.copy_verified(&staging, &building, &manifest);
        let _ = remove_release(&staging);
        if let Err(error) = built {
            let _ = remove_release(&building);
            return Err(error);
        }
        fs::rename(&building, &target).map_err(|error| RepairError::io(&target, &error))?;
        let record = layout.manifest(release);
        if let Some(parent) = record.parent() {
            fs::create_dir_all(parent).map_err(|error| RepairError::io(parent, &error))?;
        }
        fs::write(&record, &bytes).map_err(|error| RepairError::io(&record, &error))?;
        let mut history = History::read(&layout)?;
        history
            .manifests
            .insert(release.to_owned(), manifest_digest);
        history.save(&layout)?;
        let back_to = layout.named_by(CURRENT);
        let report = self.run_release(&layout, &mut history, release, back_to.as_deref())?;
        Ok(Report::Install(report))
    }

    /// Checks that `dir` holds exactly the files of `manifest` and no link, and the manifest's own
    /// paths and digests are well formed; the files in the manifest's order.
    fn check_set(dir: &Path, manifest: &Manifest) -> Result<(), RepairError> {
        let mut wanted = std::collections::BTreeSet::new();
        for file in &manifest.files {
            manifest_path(&file.path)?;
            if file.sha256.len() != 64 || !file.sha256.bytes().all(|byte| byte.is_ascii_hexdigit())
            {
                return Err(RepairError::refused(format!(
                    "{}: sha256 is not 64 hex digits",
                    file.path
                )));
            }
            if !wanted.insert(file.path.as_str()) {
                return Err(RepairError::refused(format!(
                    "{} is listed twice in the manifest",
                    file.path
                )));
            }
        }
        let mut found = Vec::new();
        files_under(dir, "", &mut found)?;
        if let Some(extra) = found.iter().find(|path| !wanted.contains(path.as_str())) {
            return Err(RepairError::refused(format!(
                "{extra} is in the release and not in its manifest"
            )));
        }
        for file in &manifest.files {
            if !found.contains(&file.path) {
                return Err(RepairError::refused(format!(
                    "{} is in the manifest and not in the release",
                    file.path
                )));
            }
        }
        Ok(())
    }

    /// Copies each file of `manifest` from `staged` into `building`, reading it once from a handle
    /// opened without following a link, and refusing a file whose bytes do not hash to the manifest's
    /// digest. The copy is read-only, and so is each directory above it.
    fn copy_verified(
        &self,
        staged: &Path,
        building: &Path,
        manifest: &Manifest,
    ) -> Result<(), RepairError> {
        Self::check_set(staged, manifest)?;
        for file in &manifest.files {
            let relative = file.path.replace('/', std::path::MAIN_SEPARATOR_STR);
            let from = staged.join(&relative);
            let to = building.join(&relative);
            if let Some(parent) = to.parent() {
                fs::create_dir_all(parent).map_err(|error| RepairError::io(parent, &error))?;
            }
            let mut source =
                open_no_follow(&from).map_err(|error| RepairError::io(&from, &error))?;
            let mut copy = fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(&to)
                .map_err(|error| RepairError::io(&to, &error))?;
            let mut digest = Sha256::new();
            let mut piece = vec![0_u8; 64 * 1024];
            loop {
                let read = source
                    .read(&mut piece)
                    .map_err(|error| RepairError::io(&from, &error))?;
                if read == 0 {
                    break;
                }
                digest.update(&piece[..read]);
                io::Write::write_all(&mut copy, &piece[..read])
                    .map_err(|error| RepairError::io(&to, &error))?;
            }
            let found = data_encoding::HEXLOWER.encode(&digest.finalize());
            if !found.eq_ignore_ascii_case(&file.sha256) {
                return Err(RepairError::refused(format!(
                    "{}: its SHA-256 is {}..., the manifest says {}...",
                    file.path,
                    &found[..12],
                    &file.sha256[..12]
                )));
            }
            set_installed_mode(&copy, file.executable)
                .map_err(|error| RepairError::io(&to, &error))?;
        }
        lock_directories(building).map_err(|error| RepairError::io(building, &error))
    }

    /// Checks that the installed `release` still holds exactly the files of the manifest it was
    /// installed under, by hashing each from a handle opened without following a link.
    fn check_installed(
        &self,
        layout: &Layout,
        history: &History,
        release: &str,
    ) -> Result<(), RepairError> {
        let recorded = history.manifests.get(release).ok_or_else(|| {
            RepairError::refused(format!(
                "release {release:?} was not installed by `install`, which records the manifest it was installed under: it is not returned to"
            ))
        })?;
        let path = layout.manifest(release);
        let bytes = fs::read(&path).map_err(|error| RepairError::io(&path, &error))?;
        if !sha256_hex(&bytes).eq_ignore_ascii_case(recorded) {
            return Err(RepairError::refused(format!(
                "the manifest kept for release {release:?} is not the one it was installed under"
            )));
        }
        let manifest: Manifest = serde_json::from_slice(&bytes).map_err(|error| {
            RepairError::refused(format!(
                "the manifest kept for {release:?} is unreadable: {error}"
            ))
        })?;
        let dir = layout.release(release);
        Self::check_set(&dir, &manifest)?;
        for file in &manifest.files {
            let path = dir.join(file.path.replace('/', std::path::MAIN_SEPARATOR_STR));
            let mut open = open_no_follow(&path).map_err(|error| RepairError::io(&path, &error))?;
            let mut digest = Sha256::new();
            let mut piece = vec![0_u8; 64 * 1024];
            loop {
                let read = open
                    .read(&mut piece)
                    .map_err(|error| RepairError::io(&path, &error))?;
                if read == 0 {
                    break;
                }
                digest.update(&piece[..read]);
            }
            if !data_encoding::HEXLOWER
                .encode(&digest.finalize())
                .eq_ignore_ascii_case(&file.sha256)
            {
                return Err(RepairError::refused(format!(
                    "{}: it is not what release {release:?} was installed with",
                    file.path
                )));
            }
        }
        Ok(())
    }

    /// Returns to `release`, or to the release before the current one when none is named.
    ///
    /// # Errors
    ///
    /// No install directory is set, there is no such release or none to return to, or a link or the
    /// service manager failed.
    pub fn rollback(&self, release: Option<&str>) -> Result<Report, RepairError> {
        let layout = self.layout()?;
        let mut history = History::read(&layout)?;
        let current = layout.named_by(CURRENT).ok_or_else(|| {
            RepairError::refused("no release is current: there is nothing to return from")
        })?;
        let target = match release {
            Some(name) => {
                release_name(name)?;
                name.to_owned()
            }
            None => layout
                .installed(&history)
                .into_iter()
                .rev()
                .find(|name| *name != current)
                .ok_or_else(|| {
                    RepairError::refused("no earlier release is installed to return to")
                })?,
        };
        if target == current {
            return Err(RepairError::refused(format!(
                "release {target:?} is the current one"
            )));
        }
        let dir = layout.release(&target);
        match dir.symlink_metadata() {
            Ok(meta) if meta.is_dir() => {}
            Ok(_) => {
                return Err(RepairError::refused(format!(
                    "release {target:?} is a link or not a directory"
                )));
            }
            Err(_) => {
                return Err(RepairError::refused(format!(
                    "release {target:?} is not installed"
                )));
            }
        }
        self.check_installed(&layout, &history, &target)?;
        let report = self.run_release(&layout, &mut history, &target, Some(&current))?;
        Ok(Report::Rollback(report))
    }
}

/// The host's own service manager: `systemctl` and `journalctl` on Linux, `schtasks` on Windows.
#[derive(Debug, Clone)]
pub struct SystemService {
    #[cfg_attr(windows, allow(dead_code))]
    user: bool,
    answer_grace: Duration,
    #[cfg_attr(windows, allow(dead_code))]
    request: Option<Request>,
    /// Lines of a log looked through for a text.
    search: Limit,
    /// The bootstrap file the configuration check reads; the platform's own when none.
    config: Option<PathBuf>,
}

/// The file that asks a unit of the host's administrator to restart the Station's service.
#[derive(Debug, Clone)]
#[cfg_attr(windows, allow(dead_code))]
struct Request {
    file: PathBuf,
    wait: Duration,
}

#[cfg(unix)]
impl Request {
    /// Makes the file and waits for it to be taken, then for `restarted`, `wait` in all. A request
    /// nobody took is withdrawn, so that it restarts nothing later.
    fn ask(&self, restarted: impl Fn() -> bool) -> Result<(), String> {
        let shown = self.file.display();
        fs::OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(false)
            .open(&self.file)
            .map_err(|error| format!("the restart could not be asked for with {shown}: {error}"))?;
        let started = std::time::Instant::now();
        let until = |done: &dyn Fn() -> bool| {
            loop {
                if done() {
                    return true;
                }
                if started.elapsed() >= self.wait {
                    return false;
                }
                std::thread::sleep(REQUEST_POLL);
            }
        };
        let taken = || {
            self.file
                .symlink_metadata()
                .is_err_and(|error| error.kind() == io::ErrorKind::NotFound)
        };
        if !until(&taken) {
            let _ = fs::remove_file(&self.file);
            return Err(format!(
                "nothing on this host took the request {shown} within {}s: the unit that watches for it does not run, or has reached its limit",
                self.wait.as_secs()
            ));
        }
        if until(&restarted) {
            Ok(())
        } else {
            Err(format!(
                "the request {shown} was taken and the service did not start again within {}s",
                self.wait.as_secs()
            ))
        }
    }
}

/// How often a request's file and the service it restarts are looked at.
#[cfg(unix)]
const REQUEST_POLL: Duration = Duration::from_millis(200);

impl SystemService {
    /// The system manager's units, restarted `answer_grace` after the answer is out.
    #[must_use]
    pub fn new(answer_grace: Duration) -> Self {
        Self {
            user: false,
            answer_grace,
            request: None,
            search: NodeLimits::default().log_search,
            config: None,
        }
    }

    /// Asks for the Station's restart by making `limits.restart_request`, when it names a file, and
    /// has the node restart by ending its own process; asks the account's own manager when
    /// `limits.user_units` says the units are there. Nothing changes on Windows.
    #[must_use]
    pub fn by(mut self, limits: &NodeLimits) -> Self {
        self.user |= limits.user_units;
        self.search = limits.log_search;
        self.request = limits.restart_request.as_ref().map(|file| Request {
            file: PathBuf::from(file),
            wait: limits.restart_request_wait.0,
        });
        self
    }

    /// The configuration check reads the bootstrap file at `path`.
    #[must_use]
    pub fn configured_by(mut self, path: Option<PathBuf>) -> Self {
        self.config = path;
        self
    }

    /// `binary config check` of the Station's own bootstrap file.
    fn check(&self, binary: &Path) -> Result<CheckRun, String> {
        let mut command = std::process::Command::new(binary);
        command.args(["config", "check"]);
        if let Some(path) = &self.config {
            command.arg("--config").arg(path);
        }
        let done = command
            .output()
            .map_err(|error| format!("{} could not be run: {error}", binary.display()))?;
        let mut output = String::from_utf8_lossy(&done.stdout).into_owned();
        output.push_str(&String::from_utf8_lossy(&done.stderr));
        Ok(CheckRun {
            code: done.status.code(),
            output,
        })
    }

    /// The same, for the calling user's own units (`systemctl --user`).
    #[must_use]
    pub fn for_user(mut self) -> Self {
        self.user = true;
        self
    }
}

#[cfg(unix)]
impl SystemService {
    fn ctl(&self, program: &str) -> std::process::Command {
        let mut command = std::process::Command::new(program);
        if self.user {
            command.arg("--user");
            // A command that arrives over ssh may have no variable that says where the manager is.
            if std::env::var_os("XDG_RUNTIME_DIR").is_none() {
                let account = rustix::process::geteuid().as_raw();
                command.env("XDG_RUNTIME_DIR", format!("/run/user/{account}"));
            }
        }
        command
    }

    fn run(mut command: std::process::Command) -> Result<std::process::Output, String> {
        let program = command.get_program().to_string_lossy().into_owned();
        command
            .output()
            .map_err(|error| format!("{program} could not be run: {error}"))
    }

    /// Reads the journal `command` prints from its end until `read` has its lines, and what the
    /// command said on standard error.
    fn searched(
        &self,
        mut command: std::process::Command,
        read: &LogRead,
    ) -> Result<(LogText, String), String> {
        use std::io::BufRead as _;
        use std::process::Stdio;

        let program = command.get_program().to_string_lossy().into_owned();
        let mut child = command
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|error| format!("{program} could not be run: {error}"))?;
        let Some(output) = child.stdout.take() else {
            return Err(format!("{program} has no output"));
        };
        let lines = io::BufReader::new(output)
            .split(b'\n')
            .map_while(Result::ok)
            .map(|line| String::from_utf8_lossy(&line).into_owned());
        // The journal itself leaves out what is older than `--since`.
        let found = log::pick(lines, read, self.search, (None, |_: &str| None));
        // It may still be printing what nobody reads now.
        let _ = child.kill();
        let done = child
            .wait_with_output()
            .map_err(|error| format!("{program}: {error}"))?;
        let said = String::from_utf8_lossy(&done.stderr).trim().to_owned();
        Ok((found, said))
    }
}

#[cfg(unix)]
impl ServiceControl for SystemService {
    fn restart(&self, unit: &str) -> Result<(), String> {
        if let Some(request) = &self.request {
            let before = self.run_id(unit)?;
            return request.ask(|| {
                self.run_id(unit)
                    .is_ok_and(|now| now.is_some() && now != before)
            });
        }
        let mut command = self.ctl("systemctl");
        command.args(["restart", unit]);
        let done = Self::run(command)?;
        if done.status.success() {
            Ok(())
        } else {
            Err(String::from_utf8_lossy(&done.stderr).trim().to_owned())
        }
    }

    fn restart_after_answer(&self, unit: &str) -> Result<(), String> {
        use std::os::unix::process::CommandExt as _;
        let user = if self.user { "--user " } else { "" };
        // The request is a process of its own, in a group of its own, so it outlives the node's
        // unit being stopped; `--no-block` leaves the restart with the service manager.
        let grace = self.answer_grace.as_secs_f64();
        let script = if self.request.is_some() {
            // An account may end its own process without asking anyone; `Restart=always` starts it again.
            format!(
                "sleep {grace}; pid=$(systemctl {user}show --property=MainPID --value \"$1\"); [ \"${{pid:-0}}\" -gt 1 ] && kill -TERM \"$pid\""
            )
        } else {
            format!("sleep {grace}; exec systemctl {user}--no-block restart \"$1\"")
        };
        std::process::Command::new("sh")
            .args(["-c", &script, "sh", unit])
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .process_group(0)
            .spawn()
            .map(drop)
            .map_err(|error| format!("the restart could not be started: {error}"))
    }

    fn active(&self, unit: &str) -> Result<bool, String> {
        let mut command = self.ctl("systemctl");
        command.args(["is-active", "--quiet", unit]);
        Self::run(command).map(|done| done.status.success())
    }

    fn run_id(&self, unit: &str) -> Result<Option<String>, String> {
        let mut command = self.ctl("systemctl");
        command.args(["show", "--property=MainPID", "--value", unit]);
        let done = Self::run(command)?;
        let pid = String::from_utf8_lossy(&done.stdout).trim().to_owned();
        Ok((done.status.success() && !pid.is_empty() && pid != "0").then_some(pid))
    }

    fn logs(&self, unit: &str, read: &LogRead) -> Result<LogText, String> {
        let mut command = self.ctl("journalctl");
        command.args(["-u", unit, "--no-pager"]);
        if let Some(since) = read.since {
            command.arg(format!("--since=-{since}s"));
        }
        let (found, said) = if read.contains.is_some() {
            command.arg("--reverse");
            self.searched(command, read)?
        } else {
            command.args(["-n", &log::count(read).to_string()]);
            let done = Self::run(command)?;
            let said = String::from_utf8_lossy(&done.stderr).trim().to_owned();
            if !done.status.success() {
                return Err(said);
            }
            (
                LogText::new(String::from_utf8_lossy(&done.stdout).into_owned()),
                said,
            )
        };
        let nothing = found
            .text
            .lines()
            .all(|line| line.trim().is_empty() || line.starts_with("-- "));
        // The manager succeeds with nothing and a hint when the account may not read the journal.
        if nothing && !said.is_empty() {
            return Err(said);
        }
        Ok(found)
    }

    fn config_check(&self, binary: &Path) -> Result<CheckRun, String> {
        self.check(binary)
    }
}

#[cfg(windows)]
impl SystemService {
    fn schtasks(args: &[&str]) -> Result<std::process::Output, String> {
        std::process::Command::new("schtasks")
            .args(args)
            .output()
            .map_err(|error| format!("schtasks could not be run: {error}"))
    }
}

/// The command that ends and runs the task `unit` after `seconds`, `schtasks` being the quoted program.
///
/// `cmd` does not read the `\"` that [`Command::arg`](std::process::Command::arg) writes, so the line
/// is passed as it stands. The wait is `ping`: `timeout` needs a console to read from, and another
/// program of that name may come first in `PATH`.
#[cfg(windows)]
fn later(system: &Path, schtasks: &str, unit: &str, seconds: u64) -> std::process::Command {
    use std::os::windows::process::CommandExt as _;
    use std::process::Stdio;
    let ping = system.join("ping.exe");
    let mut command = std::process::Command::new(system.join("cmd.exe"));
    command
        .raw_arg(format!(
            "/D /S /C \"\"{}\" -n {} 127.0.0.1 & {schtasks} /End /TN \"{unit}\" & {schtasks} /Run /TN \"{unit}\"\"",
            ping.display(),
            seconds.saturating_add(1),
        ))
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .creation_flags(crate::station::runner::BACKGROUND);
    command
}

/// The file that holds the log `read` asks for, under the local application data folder `base`:
/// `station.log` or `node.log`.
#[cfg(windows)]
fn log_file(base: &Path, read: &LogRead) -> PathBuf {
    let part = read.unit.unwrap_or_default().name();
    base.join("AI6").join("logs").join(format!("{part}.log"))
}

#[cfg(windows)]
impl ServiceControl for SystemService {
    fn restart(&self, unit: &str) -> Result<(), String> {
        // A task that is not running answers an error to `/End`; one that is still running after it
        // was not ended, and starting it again would pass for a restart.
        let ended = Self::schtasks(&["/End", "/TN", unit])?;
        if !ended.status.success() && self.active(unit).unwrap_or(false) {
            return Err(format!(
                "{unit} is running and could not be ended: {}",
                String::from_utf8_lossy(&ended.stderr).trim()
            ));
        }
        let done = Self::schtasks(&["/Run", "/TN", unit])?;
        if done.status.success() {
            Ok(())
        } else {
            Err(String::from_utf8_lossy(&done.stderr).trim().to_owned())
        }
    }

    fn restart_after_answer(&self, unit: &str) -> Result<(), String> {
        let system = std::env::var_os("SystemRoot")
            .map_or_else(|| PathBuf::from(r"C:\Windows"), PathBuf::from)
            .join("System32");
        let seconds = self.answer_grace.as_secs().max(1);
        let schtasks = format!("\"{}\"", system.join("schtasks.exe").display());
        later(&system, &schtasks, unit, seconds)
            .spawn()
            .map(drop)
            .map_err(|error| format!("the restart could not be started: {error}"))
    }

    fn active(&self, unit: &str) -> Result<bool, String> {
        let done = Self::schtasks(&["/Query", "/TN", unit, "/FO", "LIST", "/V"])?;
        if !done.status.success() {
            return Err(String::from_utf8_lossy(&done.stderr).trim().to_owned());
        }
        Ok(String::from_utf8_lossy(&done.stdout)
            .lines()
            .any(|line| line.trim_start().starts_with("Status:") && line.contains("Running")))
    }

    fn logs(&self, unit: &str, read: &LogRead) -> Result<LogText, String> {
        let base = std::env::var_os("LOCALAPPDATA").ok_or("LOCALAPPDATA is not set")?;
        let file = log_file(Path::new(&base), read);
        let bytes =
            fs::read(&file).map_err(|error| format!("{unit}: {}: {error}", file.display()))?;
        let text = String::from_utf8_lossy(&bytes);
        let after = read
            .since
            .map(|seconds| super::local::unix_now() - seconds as f64);
        Ok(log::pick(
            text.lines().rev().map(str::to_owned),
            read,
            self.search,
            (after, log::stamp),
        ))
    }

    fn config_check(&self, binary: &Path) -> Result<CheckRun, String> {
        self.check(binary)
    }
}

/// The Station's check-ins as the Registry holds them.
pub struct RegistryCheckIns {
    registry: Arc<dyn crate::directorates::registry::backend::RegistryBackend>,
    station: String,
}

impl RegistryCheckIns {
    /// The check-ins of Station `station` in `registry`.
    #[must_use]
    pub fn new(
        registry: Arc<dyn crate::directorates::registry::backend::RegistryBackend>,
        station: impl Into<String>,
    ) -> Self {
        Self {
            registry,
            station: station.into(),
        }
    }
}

/// Check-ins that cannot be read: the Registry could not be opened. Every question is answered with why,
/// so a release is never called healthy on what could not be seen.
pub struct Unreadable(String);

impl Unreadable {
    /// Check-ins that cannot be read because of `why`.
    #[must_use]
    pub fn new(why: impl Into<String>) -> Self {
        Self(why.into())
    }
}

impl CheckIns for Unreadable {
    fn last_seen(&self, _within: Duration) -> Result<Option<f64>, String> {
        Err(self.0.clone())
    }
}

/// The one JSON object a verb that failed prints.
#[derive(Serialize)]
struct Failure<'a> {
    ok: bool,
    error: &'a RepairError,
}

/// `error` as the one JSON object a failed verb prints.
#[must_use]
pub fn failure_json(error: &RepairError) -> String {
    serde_json::to_string(&Failure { ok: false, error })
        .unwrap_or_else(|_| "{\"ok\":false}".to_owned())
}

impl CheckIns for RegistryCheckIns {
    fn last_seen(&self, within: Duration) -> Result<Option<f64>, String> {
        let records = self
            .registry
            .stations(within)
            .map_err(|error| error.to_string())?;
        Ok(records
            .iter()
            .filter(|record| record.station() == self.station)
            .map(|record| record.seen())
            .fold(None, |newest: Option<f64>, seen| {
                Some(newest.map_or(seen, |held| held.max(seen)))
            }))
    }
}

#[cfg(test)]
mod tests;

#[cfg(all(test, windows))]
mod windows_tests {
    use super::*;

    #[test]
    fn a_task_whose_name_has_a_space_is_ended_and_run_after_the_answer() {
        let dir = tempfile::tempdir().unwrap();
        let fake = dir.path().join("fake tasks.cmd");
        fs::write(&fake, "@echo %*>>\"%~dp0calls\"\r\n").unwrap();
        let system = PathBuf::from(std::env::var_os("SystemRoot").unwrap()).join("System32");
        let schtasks = format!("call \"{}\"", fake.display());
        let done = later(&system, &schtasks, "AI6 Node", 1).status().unwrap();
        assert!(done.success(), "{done}");
        let calls = fs::read_to_string(dir.path().join("calls")).unwrap();
        let calls: Vec<&str> = calls.lines().map(str::trim).collect();
        assert_eq!(calls, ["/End /TN \"AI6 Node\"", "/Run /TN \"AI6 Node\""]);
    }

    #[test]
    fn the_station_and_its_node_each_have_a_log_file() {
        use crate::wire::station_host::LogUnit;
        let named = |unit| {
            let read = LogRead {
                unit,
                ..LogRead::default()
            };
            log_file(Path::new("base"), &read)
        };
        let logs = Path::new("base").join("AI6").join("logs");
        assert_eq!(named(None), logs.join("station.log"));
        assert_eq!(named(Some(LogUnit::Station)), logs.join("station.log"));
        assert_eq!(named(Some(LogUnit::Node)), logs.join("node.log"));
    }
}
