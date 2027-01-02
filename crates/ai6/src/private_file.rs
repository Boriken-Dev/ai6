// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Files only the user who made them can open: private keys, tokens and logins.
//!
//! A file made the usual way takes the access of its directory, and on Windows that often names
//! a group besides the account the Station runs as. A file made here has no access but its
//! owner's from the moment it exists: mode `0600` given at creation on Unix, and on Windows an
//! access list of its own that is protected from inheritance and allows the current user alone.
//!
//! Write every secret through this module, and tighten a secret that an older release or another
//! program wrote with [`tighten`]. [`replace`] is also how a Station's other state files are written,
//! so that a power loss leaves the old one or the new one, whole.

use std::io;
use std::path::{Path, PathBuf};
use std::time::Duration;

use crate::station::settings_status::{NoticeKind, SettingsClass, SettingsNotice};

#[cfg(windows)]
mod windows;

/// Makes `path`, which must not exist, holding `bytes`, with no access but its owner's. Its
/// directory must exist.
///
/// # Errors
///
/// [`io::ErrorKind::AlreadyExists`] when `path` exists, which is left as it was; the system's
/// otherwise.
pub fn create_new(path: &Path, bytes: &[u8]) -> io::Result<()> {
    create_new_in_place(path, bytes)
}

#[cfg(unix)]
fn create_new_in_place(path: &Path, bytes: &[u8]) -> io::Result<()> {
    use std::io::Write as _;
    use std::os::unix::fs::OpenOptionsExt as _;

    // The mode is given to `open`, so the file is never readable by others, not even briefly.
    let mut staged = tempfile::Builder::new().make_in(dir_of(path), |name| {
        std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .custom_flags(libc::O_NOFOLLOW)
            .mode(0o600)
            .open(name)
    })?;
    staged.write_all(bytes)?;
    staged.as_file().sync_all()?;
    staged
        .persist_noclobber(path)
        .map(|_| ())
        .map_err(|error| error.error)
}

/// A file of its own is made private and written, then linked under `path`, which fails when there
/// is a file there: a process that loses a race reads a whole file, never a part of one.
#[cfg(windows)]
fn create_new_in_place(path: &Path, bytes: &[u8]) -> io::Result<()> {
    let staged = sibling(path);
    windows::create_new(&staged, bytes).inspect_err(|_| {
        let _ = std::fs::remove_file(&staged);
    })?;
    let linked = std::fs::hard_link(&staged, path);
    let _ = std::fs::remove_file(&staged);
    linked
}

/// Where there are no owner-only files to make, the file is made as it is.
#[cfg(not(any(unix, windows)))]
fn create_new_in_place(path: &Path, bytes: &[u8]) -> io::Result<()> {
    use std::io::Write as _;
    let mut file = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(path)?;
    file.write_all(bytes)?;
    file.sync_all()
}

/// A key that lives in a file: what `read` finds there, else a key `generate` makes together
/// with its file text, written to `path` by [`create_new`]. Of two processes that make one at the
/// same moment, both end with the key written first.
///
/// # Errors
///
/// What `read` or `generate` fail with, or `io_failed` of the system's error when the file cannot
/// be written.
pub fn open_or_create<K, B, E>(
    path: &Path,
    read: impl Fn() -> Result<Option<K>, E>,
    generate: impl FnOnce() -> Result<(K, B), E>,
    io_failed: impl FnOnce(io::Error) -> E,
) -> Result<K, E>
where
    B: AsRef<[u8]>,
{
    if let Some(found) = read()? {
        return Ok(found);
    }
    let (key, text) = generate()?;
    match create_new(path, text.as_ref()) {
        Ok(()) => Ok(key),
        Err(error) if error.kind() == io::ErrorKind::AlreadyExists => match read()? {
            Some(theirs) => Ok(theirs),
            None => Err(io_failed(error)),
        },
        Err(error) => Err(io_failed(error)),
    }
}

/// The link key at `path`, a new one of `method` written there when there is none, with no access
/// but this user's: the library's own write leaves a file on Windows with its directory's access
/// list. A key of another method is refused, never replaced.
///
/// # Errors
///
/// As [`cabuya::auth::Identity::open_or_create`].
#[cfg(feature = "link-key")]
pub fn open_link_key(
    path: &Path,
    method: cabuya::auth::Method,
) -> Result<cabuya::auth::Identity, cabuya::Error> {
    use cabuya::auth::Identity;

    let (folder, name) = coqui_peer::storage::Folder::of_file(path)?;
    open_or_create(
        path,
        || {
            Identity::read(&folder, &name)?
                .map(|found| found.of_method(method))
                .transpose()
        },
        || {
            let key = Identity::generate(method)?;
            let text = match &key {
                Identity::WebCrypto(secret) => {
                    secret.to_pkcs8_pem().map_err(|error| error.to_string())
                }
                Identity::Noise(secret) => secret.to_pkcs8_pem().map_err(|error| error.to_string()),
                _ => Err("a key of a method this release cannot write".to_owned()),
            }
            .map_err(cabuya::Error::Identity)?;
            Ok((key, text))
        },
        cabuya::Error::Io,
    )
}

/// A name beside `path` that no other call of this process uses, and that another process is
/// unlikely to.
fn sibling(path: &Path) -> PathBuf {
    static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let nonce = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |elapsed| elapsed.as_nanos());
    let count = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let mut name = path.file_name().unwrap_or_default().to_os_string();
    name.push(format!(".{}.{nonce}.{count}.tmp", std::process::id()));
    path.with_file_name(name)
}

/// The directory `path` is in.
fn dir_of(path: &Path) -> &Path {
    match path.parent() {
        Some(parent) if !parent.as_os_str().is_empty() => parent,
        _ => Path::new("."),
    }
}

/// How old a file of [`sibling`]'s must be to be a leftover: no write takes so long.
const LEFTOVER: Duration = Duration::from_secs(600);

/// Removes the files of [`sibling`]'s for `path` that a crash or a power loss left there. One that
/// cannot be removed is left for the next call: nothing reads it.
fn sweep(path: &Path) {
    let Some(name) = path.file_name().and_then(|name| name.to_str()) else {
        return;
    };
    for entry in std::fs::read_dir(dir_of(path))
        .into_iter()
        .flatten()
        .flatten()
    {
        let ours = entry
            .file_name()
            .to_str()
            .is_some_and(|found| is_sibling(found, name));
        if ours
            && entry
                .metadata()
                .and_then(|found| found.modified())
                .is_ok_and(|at| at.elapsed().is_ok_and(|age| age > LEFTOVER))
        {
            let _ = std::fs::remove_file(entry.path());
        }
    }
}

/// Whether `found` is a name [`sibling`] gives a file beside `name`.
fn is_sibling(found: &str, name: &str) -> bool {
    let Some(numbers) = found
        .strip_prefix(name)
        .and_then(|rest| rest.strip_prefix('.'))
        .and_then(|rest| rest.strip_suffix(".tmp"))
    else {
        return false;
    };
    let mut parts = 0;
    numbers.split('.').all(|part| {
        parts += 1;
        !part.is_empty() && part.bytes().all(|byte| byte.is_ascii_digit())
    }) && parts == 3
}

/// Writes `bytes` to `path` with no access but its owner's, replacing any file there: a file of
/// its own beside it is made private first, written to the disk and then renamed over `path`, so a
/// reader, or a start after a power loss, sees the old contents or the new, whole, and neither is
/// ever open to others.
///
/// Written by `root` on Unix, the file belongs to its directory's owner, who reads it afterwards.
/// On Windows a program that has `path` open without sharing its removal holds the rename off, which
/// is tried again for two seconds.
///
/// # Errors
///
/// The system's; the file of its own is removed then.
pub fn replace(path: &Path, bytes: &[u8]) -> io::Result<()> {
    sweep(path);
    let staged = sibling(path);
    stage(&staged, bytes)
        .and_then(|()| rename_over(&staged, path))
        .inspect_err(|_| {
            let _ = std::fs::remove_file(&staged);
        })
}

/// Makes `staged` private and writes `bytes` to the disk in it.
#[cfg(unix)]
fn stage(staged: &Path, bytes: &[u8]) -> io::Result<()> {
    use std::io::Write as _;
    use std::os::unix::fs::{MetadataExt as _, OpenOptionsExt as _};

    let mut file = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .custom_flags(libc::O_NOFOLLOW)
        .mode(0o600)
        .open(staged)?;
    if rustix::process::geteuid().is_root() {
        let owner = std::fs::metadata(dir_of(staged))?;
        // The root of a container may not have the right to; the file is then its own.
        let _ = std::os::unix::fs::fchown(&file, Some(owner.uid()), Some(owner.gid()));
    }
    file.write_all(bytes)?;
    file.sync_all()
}

#[cfg(windows)]
fn stage(staged: &Path, bytes: &[u8]) -> io::Result<()> {
    windows::create_new(staged, bytes)
}

#[cfg(not(any(unix, windows)))]
fn stage(staged: &Path, bytes: &[u8]) -> io::Result<()> {
    create_new_in_place(staged, bytes)
}

#[cfg(not(windows))]
fn rename_over(staged: &Path, path: &Path) -> io::Result<()> {
    std::fs::rename(staged, path)
}

#[cfg(windows)]
fn rename_over(staged: &Path, path: &Path) -> io::Result<()> {
    use windows_sys::Win32::Foundation::{ERROR_ACCESS_DENIED, ERROR_SHARING_VIOLATION};

    let until = std::time::Instant::now() + Duration::from_secs(2);
    let mut pause = Duration::from_millis(5);
    loop {
        match std::fs::rename(staged, path) {
            Err(error)
                if error.raw_os_error().is_some_and(|code| {
                    [ERROR_ACCESS_DENIED, ERROR_SHARING_VIOLATION].contains(&code.cast_unsigned())
                }) && std::time::Instant::now() < until =>
            {
                std::thread::sleep(pause);
                pause = (pause * 2).min(Duration::from_millis(100));
            }
            done => return done,
        }
    }
}

/// Takes every access but the owner's off the file at `path`: on Unix the group and other bits of
/// its mode, on Windows its access list but the current user's. Only a file this user owns and
/// that is a regular file is changed.
///
/// # Errors
///
/// The system's; [`io::ErrorKind::InvalidInput`] when `path` is a link, which this does not
/// follow, or not a regular file; [`io::ErrorKind::PermissionDenied`] on Unix when another user
/// owns it, and the file is left as it is.
pub fn restrict(path: &Path) -> io::Result<()> {
    restrict_in_place(path)
}

#[cfg(unix)]
fn restrict_in_place(path: &Path) -> io::Result<()> {
    use std::os::unix::fs::{MetadataExt as _, OpenOptionsExt as _, PermissionsExt as _};

    // Opened without following a link and without waiting on a pipe, then everything is decided
    // and done on the open file, so a path swapped meanwhile is not the file that changes.
    let file = std::fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK | libc::O_CLOEXEC)
        .open(path)
        .map_err(|error| {
            if error.raw_os_error() == Some(libc::ELOOP) {
                io::Error::new(io::ErrorKind::InvalidInput, "a link, which is not followed")
            } else {
                error
            }
        })?;
    let found = file.metadata()?;
    if !found.file_type().is_file() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "not a regular file",
        ));
    }
    if found.uid() != rustix::process::geteuid().as_raw() {
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            "another user owns it",
        ));
    }
    file.set_permissions(std::fs::Permissions::from_mode(found.mode() & 0o7700))
}

#[cfg(windows)]
fn restrict_in_place(path: &Path) -> io::Result<()> {
    windows::restrict(path)
}

#[cfg(not(any(unix, windows)))]
fn restrict_in_place(_path: &Path) -> io::Result<()> {
    Ok(())
}

/// Makes the directory at `path` open to its owner alone, and what is made in it too: on Unix its
/// mode becomes `0700`, on Windows its access list the current user's alone, protected from
/// inheritance and inherited by its children. A link is not followed.
///
/// # Errors
///
/// The system's; [`io::ErrorKind::InvalidInput`] when `path` is a link or not a directory;
/// [`io::ErrorKind::PermissionDenied`] on Unix when another user owns it.
pub fn restrict_dir(path: &Path) -> io::Result<()> {
    restrict_dir_in_place(path)
}

#[cfg(unix)]
fn restrict_dir_in_place(path: &Path) -> io::Result<()> {
    use std::os::unix::fs::{MetadataExt as _, OpenOptionsExt as _, PermissionsExt as _};

    let directory = std::fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_DIRECTORY | libc::O_CLOEXEC)
        .open(path)
        .map_err(|error| {
            if matches!(error.raw_os_error(), Some(libc::ELOOP | libc::ENOTDIR)) {
                io::Error::new(io::ErrorKind::InvalidInput, "a link or not a directory")
            } else {
                error
            }
        })?;
    if directory.metadata()?.uid() != rustix::process::geteuid().as_raw() {
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            "another user owns it",
        ));
    }
    directory.set_permissions(std::fs::Permissions::from_mode(0o700))
}

#[cfg(windows)]
fn restrict_dir_in_place(path: &Path) -> io::Result<()> {
    windows::restrict_dir(path)
}

#[cfg(not(any(unix, windows)))]
fn restrict_dir_in_place(_path: &Path) -> io::Result<()> {
    Ok(())
}

/// Whether the file at `path` is open to its owner alone.
///
/// # Errors
///
/// The system's: [`io::ErrorKind::NotFound`] when there is no file.
pub fn is_owner_only(path: &Path) -> io::Result<bool> {
    is_owner_only_in_place(path)
}

#[cfg(unix)]
fn is_owner_only_in_place(path: &Path) -> io::Result<bool> {
    use std::os::unix::fs::PermissionsExt as _;
    let found = std::fs::symlink_metadata(path)?;
    Ok(!found.file_type().is_symlink() && found.permissions().mode() & 0o077 == 0)
}

#[cfg(windows)]
fn is_owner_only_in_place(path: &Path) -> io::Result<bool> {
    windows::is_owner_only(path)
}

#[cfg(not(any(unix, windows)))]
fn is_owner_only_in_place(path: &Path) -> io::Result<bool> {
    std::fs::symlink_metadata(path).map(|_| true)
}

/// Restricts the file at `path` unless it is owner-only already. `true` when it took access off;
/// `false` when there was nothing to take or no file.
///
/// # Errors
///
/// As [`restrict`] and [`is_owner_only`], except that a missing file is not one.
pub fn tighten(path: &Path) -> io::Result<bool> {
    match is_owner_only(path) {
        Ok(true) => Ok(false),
        Ok(false) => restrict(path).map(|()| true),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(false),
        Err(error) => Err(error),
    }
}

/// What [`keep_private`] did.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct Kept {
    /// The files that were open to others and no longer are.
    pub tightened: Vec<PathBuf>,
    /// The files that are open to others and could not be made private, with why.
    pub refused: Vec<(PathBuf, String)>,
}

impl Kept {
    /// A notice saying which files were tightened; `None` when there were none.
    #[must_use]
    pub fn report(&self) -> Option<SettingsNotice> {
        if self.tightened.is_empty() {
            return None;
        }
        let names: Vec<String> = self
            .tightened
            .iter()
            .map(|path| path.display().to_string())
            .collect();
        Some(
            SettingsNotice::new(
                SettingsClass::Configured,
                NoticeKind::MadePrivate,
                "private files",
            )
            .value(names.join(", "))
            .detail("made readable by their owner alone"),
        )
    }

    /// One notice for each file left open to others.
    #[must_use]
    pub fn notices(&self) -> Vec<SettingsNotice> {
        self.refused
            .iter()
            .map(|(path, why)| {
                SettingsNotice::fallback(NoticeKind::OpenToOthers, path.display().to_string())
                    .detail(format!(
                        "open to other users and could not be made private: {why}"
                    ))
            })
            .collect()
    }
}

/// Takes every access but the owner's off each of `files` that has more, and answers which. A file
/// that is not there is not an error; one that cannot be restricted is kept out of
/// [`Kept::tightened`] and named in [`Kept::refused`], and the caller goes on.
#[must_use]
pub fn keep_private(files: impl IntoIterator<Item = PathBuf>) -> Kept {
    let mut kept = Kept::default();
    for path in files {
        match tighten(&path) {
            Ok(true) => kept.tightened.push(path),
            Ok(false) => {}
            Err(error) => kept.refused.push((path, error.to_string())),
        }
    }
    kept
}

#[cfg(all(test, feature = "link-key"))]
mod link_key_tests {
    use super::*;

    /// The X25519 private key whose bytes are 1 to 32, as PKCS#8 in base64.
    const KEY: &str = "MC4CAQAwBQYDK2VuBCIEIAECAwQFBgcICQoLDA0ODxAREhMUFRYXGBkaGxwdHh8g";

    fn stored() -> String {
        let kind = "PRIVATE KEY";
        format!("-----BEGIN {kind}-----\n{KEY}\n-----END {kind}-----\n")
    }

    #[test]
    fn a_link_key_an_earlier_build_wrote_is_the_same_identity_and_is_written_alike() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("node.key");
        std::fs::write(&path, stored()).unwrap();
        let identity = open_link_key(&path, cabuya::auth::Method::DEFAULT).unwrap();
        assert_eq!(
            identity.peer_id().to_string(),
            "sha256:ef1f7d8ef0ab699b890076ef20201662cde62fccd4571b98c263d73c2d1d574f"
        );
        let cabuya::auth::Identity::Noise(key) = &identity else {
            panic!("the default method's key is a Noise key");
        };
        assert_eq!(key.to_pkcs8_pem().unwrap().as_str(), stored());
        assert_eq!(std::fs::read_to_string(&path).unwrap(), stored());
    }
}

#[cfg(test)]
mod writer_tests;

#[cfg(test)]
mod notice_tests {
    use super::*;

    #[test]
    fn kept_report_and_notices_hold_no_retired_words() {
        let kept = Kept {
            tightened: vec![PathBuf::from("identity.pem")],
            refused: vec![(PathBuf::from("sealing.key"), "permission denied".to_owned())],
        };
        let report = kept.report().expect("tightened file produces a report");
        let report_line = report.line();
        assert_eq!(
            crate::retired_words::found_in(&report_line),
            None,
            "{report_line}"
        );
        let notices = kept.notices();
        assert_eq!(notices.len(), 1);
        assert_eq!(notices[0].kind, NoticeKind::OpenToOthers);
        let notice_line = notices[0].line();
        assert_eq!(
            crate::retired_words::found_in(&notice_line),
            None,
            "{notice_line}"
        );
    }
}

#[cfg(all(test, unix))]
mod tests {
    use std::os::unix::fs::PermissionsExt as _;

    use super::*;

    fn mode(path: &Path) -> u32 {
        std::fs::metadata(path).unwrap().permissions().mode() & 0o777
    }

    #[test]
    fn a_file_is_made_owner_only_whatever_the_umask_and_the_directory() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::set_permissions(dir.path(), std::fs::Permissions::from_mode(0o777)).unwrap();
        let path = dir.path().join("key");
        create_new(&path, b"secret").unwrap();
        assert_eq!(mode(&path), 0o600);
        assert_eq!(std::fs::read(&path).unwrap(), b"secret");
        assert!(is_owner_only(&path).unwrap());
    }

    #[test]
    fn a_directory_is_made_owner_only_and_a_file_or_a_link_is_refused() {
        let parent = tempfile::tempdir().unwrap();
        let dir = parent.path().join("work");
        std::fs::create_dir(&dir).unwrap();
        std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o777)).unwrap();
        assert!(!is_owner_only(&dir).unwrap());
        restrict_dir(&dir).unwrap();
        assert_eq!(mode(&dir), 0o700);
        assert!(is_owner_only(&dir).unwrap());
        let file = parent.path().join("file");
        std::fs::write(&file, b"x").unwrap();
        assert_eq!(
            restrict_dir(&file).unwrap_err().kind(),
            io::ErrorKind::InvalidInput
        );
        let link = parent.path().join("link");
        std::os::unix::fs::symlink(&dir, &link).unwrap();
        assert_eq!(
            restrict_dir(&link).unwrap_err().kind(),
            io::ErrorKind::InvalidInput
        );
    }

    #[test]
    fn a_file_is_never_made_over_another() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("key");
        create_new(&path, b"first").unwrap();
        let error = create_new(&path, b"second").unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::AlreadyExists);
        assert_eq!(std::fs::read(&path).unwrap(), b"first");
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 1);
    }

    #[test]
    fn a_replaced_file_is_owner_only_and_leaves_nothing_beside_it() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("login");
        std::fs::write(&path, b"old").unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o644)).unwrap();
        replace(&path, b"new").unwrap();
        assert_eq!(std::fs::read(&path).unwrap(), b"new");
        assert_eq!(mode(&path), 0o600);
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 1);
    }

    #[test]
    fn a_file_root_replaces_is_its_directory_owner_s() {
        use std::os::unix::fs::MetadataExt as _;
        if !rustix::process::geteuid().is_root() {
            return;
        }
        let dir = tempfile::tempdir().unwrap();
        std::os::unix::fs::chown(dir.path(), Some(65_534), Some(65_534)).unwrap();
        let path = dir.path().join("state");
        replace(&path, b"new").unwrap();
        let found = std::fs::metadata(&path).unwrap();
        assert_eq!((found.uid(), found.gid()), (65_534, 65_534));
        assert_eq!(mode(&path), 0o600);
    }

    #[test]
    fn a_file_open_to_others_is_tightened_once_and_a_missing_one_is_no_error() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("identity.pem");
        std::fs::write(&path, b"key").unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o644)).unwrap();
        assert!(!is_owner_only(&path).unwrap());
        assert!(tighten(&path).unwrap());
        assert_eq!(mode(&path), 0o600);
        assert!(!tighten(&path).unwrap());
        assert!(!tighten(&dir.path().join("absent")).unwrap());
    }

    #[test]
    fn only_the_group_and_other_bits_come_off_and_what_is_not_a_file_is_refused() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("script");
        std::fs::write(&path, b"x").unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
        restrict(&path).unwrap();
        assert_eq!(mode(&path), 0o700, "the owner's bits stay as they were");
        assert_eq!(
            restrict(dir.path()).unwrap_err().kind(),
            io::ErrorKind::InvalidInput,
            "a directory is not a key file"
        );
    }

    #[test]
    fn a_file_another_user_owns_is_left_as_it_is_and_reported() {
        if !rustix::process::geteuid().is_root() {
            return;
        }
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("theirs");
        std::fs::write(&path, b"x").unwrap();
        std::os::unix::fs::chown(&path, Some(65_534), None).unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o644)).unwrap();
        assert_eq!(
            restrict(&path).unwrap_err().kind(),
            io::ErrorKind::PermissionDenied
        );
        assert_eq!(mode(&path), 0o644, "left as it was");
        let kept = keep_private([path.clone()]);
        assert!(kept.tightened.is_empty());
        assert_eq!(kept.refused.len(), 1);
        assert_eq!(kept.notices()[0].kind, NoticeKind::OpenToOthers);
    }

    #[test]
    fn a_link_is_neither_followed_nor_called_private() {
        let dir = tempfile::tempdir().unwrap();
        let target = dir.path().join("target");
        std::fs::write(&target, b"x").unwrap();
        std::fs::set_permissions(&target, std::fs::Permissions::from_mode(0o644)).unwrap();
        let link = dir.path().join("link");
        std::os::unix::fs::symlink(&target, &link).unwrap();
        assert!(!is_owner_only(&link).unwrap());
        assert_eq!(
            restrict(&link).unwrap_err().kind(),
            io::ErrorKind::InvalidInput
        );
        assert_eq!(mode(&target), 0o644);
    }
}
