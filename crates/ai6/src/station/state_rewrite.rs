// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! `ai6 identity rewrite`: converts the state files an earlier release wrote as JSON to the
//! guatiao encoding [`state_encoding`] reads, and tells `ai6 config check` which files are
//! still in the old one.
//!
//! The succession and the addresses were `identity.succession.json` and `peers/addresses.json`,
//! and are no longer JSON, so they change name too: the rewrite reads the old name and writes the
//! new one, and a Station reads the new names only. An old-named file beside a new one stays
//! where it is, and `ai6 config check` names it.
//!
//! This is the only reader of the old encoding. A file is converted once, with the Station
//! stopped: the new file is written beside it with the old file's owner and permissions, the old
//! file is kept as `<name>.before-guatiao`, and the new file replaces it in one rename. A second
//! run finds every file current and changes nothing; the first start that reads a file in the new
//! encoding removes its `.before-guatiao`.

use std::collections::BTreeMap;
use std::fs;
use std::io::{self, Write as _};
use std::path::{Path, PathBuf};

use guatiao::{FromWalk, Walk};
use serde::de::DeserializeOwned;

use super::identity::{
    ADDRESSES_FILE, AddressBook, LEGACY_ADDRESSES_FILE, LEGACY_SUCCESSION_FILE, SUCCESSION_FILE,
};
use super::state_encoding::{self, before_path};
use crate::directorates::q::sealing::{
    MARKS_FILE, Mark, REVOKED_FILE, Revocation, TRUST_FILE, TrustFile,
};
use crate::directorates::registry::sealed::SealingSuccession;

/// The state files that are guatiao values.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum Kind {
    /// The roots the Station trusts.
    Trust,
    /// What the Station accepted of the Registry's secret records.
    Marks,
    /// The revocations it read.
    Revocations,
    /// The identities that vouched for each other.
    Succession,
    /// Where its peers listen.
    Addresses,
}

/// What was found at one path, and what was done about it.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum Outcome {
    /// No such file: nothing to convert.
    Absent,
    /// Already in the guatiao encoding.
    Current,
    /// In the old encoding ([`inspect`]).
    Old,
    /// Was in the old encoding and now is in the guatiao one ([`rewrite`]).
    Converted,
    /// Reads in neither encoding; the file is left as it is.
    Unreadable,
}

/// One state file and what [`inspect`] or [`rewrite`] found.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entry {
    /// The file.
    pub path: PathBuf,
    /// What kind of file it is.
    pub kind: Kind,
    /// What was found.
    pub outcome: Outcome,
}

/// The state files of a Station whose identity directory is `dir`.
#[must_use]
pub fn station_files(dir: &Path) -> Vec<(PathBuf, Kind)> {
    vec![
        (dir.join(TRUST_FILE), Kind::Trust),
        (dir.join(MARKS_FILE), Kind::Marks),
        (dir.join(REVOKED_FILE), Kind::Revocations),
        (dir.join(SUCCESSION_FILE), Kind::Succession),
        (dir.join(ADDRESSES_FILE), Kind::Addresses),
    ]
}

/// The state files of a gateway that pins the roots in `trust`: the file, and the revocations it
/// keeps beside it.
#[must_use]
pub fn gateway_files(trust: &Path) -> Vec<(PathBuf, Kind)> {
    vec![
        (trust.to_path_buf(), Kind::Trust),
        (trust.with_file_name(REVOKED_FILE), Kind::Revocations),
    ]
}

/// The name an earlier release gave the file of `kind` at `path`, when it had another.
fn legacy_path(path: &Path, kind: Kind) -> Option<PathBuf> {
    match kind {
        Kind::Succession => Some(path.with_file_name(LEGACY_SUCCESSION_FILE)),
        Kind::Addresses => Some(path.with_file_name(LEGACY_ADDRESSES_FILE)),
        _ => None,
    }
}

/// Where the file of `kind` at `path` is: there, or under its old name when only that exists.
fn locate(path: &Path, kind: Kind) -> PathBuf {
    match legacy_path(path, kind) {
        Some(old) if !path.exists() && old.exists() => old,
        _ => path.to_path_buf(),
    }
}

/// What `files` hold, changing nothing. A file only found under its old name is reported by that
/// name, and so is one left there beside the new one.
#[must_use]
pub fn inspect(files: &[(PathBuf, Kind)]) -> Vec<Entry> {
    let mut entries = Vec::new();
    for (path, kind) in files {
        let found = locate(path, *kind);
        entries.push(Entry {
            path: found.clone(),
            kind: *kind,
            outcome: match fs::read(&found) {
                Ok(bytes) => match classify(*kind, &bytes) {
                    Found::Current => Outcome::Current,
                    Found::Old(_) => Outcome::Old,
                    Found::Neither => Outcome::Unreadable,
                },
                Err(error) if error.kind() == io::ErrorKind::NotFound => Outcome::Absent,
                Err(_) => Outcome::Unreadable,
            },
        });
        if let Some(old) = legacy_path(path, *kind)
            && found != old
            && old.exists()
        {
            entries.push(Entry {
                path: old,
                kind: *kind,
                outcome: Outcome::Old,
            });
        }
    }
    entries
}

/// Converts each of `files` that is in the old encoding, and reports every one.
///
/// # Errors
///
/// A file cannot be read or replaced; the files before it are converted, the one that failed and
/// the ones after it are as they were.
pub fn rewrite(files: &[(PathBuf, Kind)]) -> io::Result<Vec<Entry>> {
    let mut entries = Vec::new();
    for (path, kind) in files {
        let source = locate(path, *kind);
        let outcome = match fs::read(&source) {
            Ok(bytes) => match classify(*kind, &bytes) {
                Found::Current => Outcome::Current,
                Found::Old(new) => {
                    replace_keeping_old(path, &source, &new?).map_err(|error| {
                        io::Error::new(error.kind(), format!("{}: {error}", path.display()))
                    })?;
                    Outcome::Converted
                }
                Found::Neither => Outcome::Unreadable,
            },
            Err(error) if error.kind() == io::ErrorKind::NotFound => Outcome::Absent,
            Err(error) => {
                return Err(io::Error::new(
                    error.kind(),
                    format!("{}: {error}", path.display()),
                ));
            }
        };
        entries.push(Entry {
            path: path.clone(),
            kind: *kind,
            outcome,
        });
        // An old-named file beside a new one is not converted over it; it is named.
        if let Some(old) = legacy_path(path, *kind)
            && source != old
            && old.exists()
        {
            entries.push(Entry {
                path: old,
                kind: *kind,
                outcome: Outcome::Old,
            });
        }
    }
    Ok(entries)
}

enum Found {
    Current,
    /// The old encoding, with the bytes of the same value in the new one.
    Old(io::Result<Vec<u8>>),
    Neither,
}

fn classify(kind: Kind, bytes: &[u8]) -> Found {
    match kind {
        Kind::Trust => classify_as::<TrustFile>(bytes),
        Kind::Marks => classify_as::<BTreeMap<String, Mark>>(bytes),
        Kind::Revocations => classify_as::<Vec<Revocation>>(bytes),
        Kind::Succession => classify_as::<Vec<SealingSuccession>>(bytes),
        Kind::Addresses => classify_as::<AddressBook>(bytes),
    }
}

fn classify_as<T: DeserializeOwned + Walk + FromWalk>(bytes: &[u8]) -> Found {
    if state_encoding::decode::<T>(bytes).is_some() {
        return Found::Current;
    }
    match serde_json::from_slice::<T>(bytes) {
        Ok(value) => Found::Old(state_encoding::encode(&value)),
        Err(_) => Found::Neither,
    }
}

/// Replaces `path` with `bytes`, keeping the file it replaced as `<path>.before-guatiao`: the new
/// file is written whole beside it with the old one's owner and permissions, and takes its place
/// in one rename. `source` is the file being converted: `path` itself, or its old name, which is
/// removed once the new file is in place.
fn replace_keeping_old(path: &Path, source: &Path, bytes: &[u8]) -> io::Result<()> {
    // Unix copies its owner and mode; elsewhere it only proves the source is there.
    #[cfg_attr(not(unix), allow(unused_variables))]
    let metadata = fs::metadata(source)?;
    let mut staged = path.as_os_str().to_owned();
    staged.push(".guatiao-new");
    let staged = PathBuf::from(staged);
    match fs::remove_file(&staged) {
        Ok(()) => {}
        Err(error) if error.kind() == io::ErrorKind::NotFound => {}
        Err(error) => return Err(error),
    }
    let written = (|| -> io::Result<()> {
        let mut options = fs::OpenOptions::new();
        options.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt as _;
            use std::os::unix::fs::PermissionsExt as _;
            options.mode(metadata.permissions().mode() & 0o7777);
        }
        let mut file = options.open(&staged)?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::MetadataExt as _;
            use std::os::unix::fs::PermissionsExt as _;
            // Owner first, then the exact mode, which the umask may have narrowed at creation.
            std::os::unix::fs::fchown(&file, Some(metadata.uid()), Some(metadata.gid()))?;
            file.set_permissions(fs::Permissions::from_mode(
                metadata.permissions().mode() & 0o7777,
            ))?;
        }
        file.write_all(bytes)?;
        file.sync_all()
    })();
    if let Err(error) = written {
        let _ = fs::remove_file(&staged);
        return Err(error);
    }
    let before = before_path(path);
    let kept = (|| -> io::Result<()> {
        match fs::remove_file(&before) {
            Ok(()) => {}
            Err(error) if error.kind() == io::ErrorKind::NotFound => {}
            Err(error) => return Err(error),
        }
        // A link keeps the old file's owner and mode as they are; where a link cannot be made, a
        // copy keeps the bytes.
        if fs::hard_link(source, &before).is_err() {
            fs::copy(source, &before)?;
        }
        fs::rename(&staged, path)?;
        if source != path {
            fs::remove_file(source)?;
        }
        Ok(())
    })();
    if kept.is_err() {
        let _ = fs::remove_file(&staged);
    }
    kept
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::directorates::q::sealing::Marks;

    /// A copy of each kind of file as the release before this one wrote it: the same types with
    /// their serde derives, which is what that release read and wrote.
    fn old_files(dir: &Path) -> Vec<(PathBuf, Kind)> {
        let trust = TrustFile {
            roots: vec!["ed25519:00".to_owned()],
            clock_skew: Some(30.0),
            ..TrustFile::default()
        };
        fs::write(
            dir.join(TRUST_FILE),
            serde_json::to_vec_pretty(&trust).unwrap(),
        )
        .unwrap();
        let revocation = Revocation {
            subject: "station:a".to_owned(),
            serial: 3,
            revoked_at: 10.0,
            issuer: "ed25519:00".to_owned(),
            signature: "00".to_owned(),
        };
        fs::write(
            dir.join(REVOKED_FILE),
            serde_json::to_vec_pretty(&vec![&revocation]).unwrap(),
        )
        .unwrap();
        let succession = vec![SealingSuccession::new(
            "AAAA".to_owned(),
            2052,
            "BBBB".to_owned(),
        )];
        fs::write(
            dir.join(LEGACY_SUCCESSION_FILE),
            serde_json::to_vec(&succession).unwrap(),
        )
        .unwrap();
        fs::create_dir_all(dir.join("peers")).unwrap();
        fs::write(
            dir.join("peers").join(LEGACY_ADDRESSES_FILE),
            br#"{"peers":{"sha256:aa":"station.example:1"}}"#,
        )
        .unwrap();
        let marks = r#"{"scope/a":{"term":1,"revision":4,"key_id":"k","retired":["j"]},
            "served/r":{"term":0,"revision":0,"until":99.5}}"#;
        fs::write(dir.join(MARKS_FILE), marks).unwrap();
        station_files(dir)
    }

    #[test]
    fn each_kind_in_the_old_encoding_is_converted_and_a_second_run_changes_nothing() {
        let dir = tempfile::tempdir().unwrap();
        let files = old_files(dir.path());
        assert!(
            inspect(&files)
                .iter()
                .all(|entry| entry.outcome == Outcome::Old),
            "{:?}",
            inspect(&files)
        );

        let first = rewrite(&files).unwrap();
        assert!(
            first
                .iter()
                .all(|entry| entry.outcome == Outcome::Converted),
            "{first:?}"
        );
        for (path, _) in &files {
            assert!(before_path(path).exists(), "{} kept", path.display());
        }
        // The two that were JSON under another name are under the new names only.
        assert!(!dir.path().join(LEGACY_SUCCESSION_FILE).exists());
        assert!(
            !dir.path()
                .join("peers")
                .join(LEGACY_ADDRESSES_FILE)
                .exists()
        );
        let after: Vec<Vec<u8>> = files
            .iter()
            .map(|(path, _)| fs::read(path).unwrap())
            .collect();

        let second = rewrite(&files).unwrap();
        assert!(
            second.iter().all(|entry| entry.outcome == Outcome::Current),
            "{second:?}"
        );
        let again: Vec<Vec<u8>> = files
            .iter()
            .map(|(path, _)| fs::read(path).unwrap())
            .collect();
        assert_eq!(after, again);
        assert!(
            inspect(&files)
                .iter()
                .all(|entry| entry.outcome == Outcome::Current)
        );

        // What the new code reads is what the old code wrote.
        let trust = TrustFile::open(&dir.path().join(TRUST_FILE)).unwrap();
        assert_eq!(trust.roots, ["ed25519:00"]);
        assert_eq!(trust.clock_skew, Some(30.0));
        Marks::open(&dir.path().join(MARKS_FILE)).unwrap();
        assert_eq!(
            super::super::identity::sealing_succession(dir.path())
                .unwrap()
                .len(),
            1
        );
        let book = fs::read(dir.path().join(ADDRESSES_FILE)).unwrap();
        assert_eq!(
            state_encoding::decode::<AddressBook>(&book).unwrap(),
            serde_json::from_slice::<AddressBook>(
                br#"{"peers":{"sha256:aa":"station.example:1"}}"#
            )
            .unwrap()
        );
    }

    #[test]
    fn the_old_file_is_kept_until_the_new_one_has_been_read() {
        let dir = tempfile::tempdir().unwrap();
        let files = old_files(dir.path());
        let old = fs::read(dir.path().join(TRUST_FILE)).unwrap();
        rewrite(&files).unwrap();
        let before = before_path(&dir.path().join(TRUST_FILE));
        assert_eq!(fs::read(&before).unwrap(), old);
        TrustFile::open(&dir.path().join(TRUST_FILE)).unwrap();
        assert!(!before.exists());
        // The others are still waiting for their reader.
        assert!(before_path(&dir.path().join(MARKS_FILE)).exists());
    }

    #[test]
    fn a_file_in_neither_encoding_is_reported_and_left_alone() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(TRUST_FILE);
        fs::write(&path, b"not a trust file").unwrap();
        let files = vec![(path.clone(), Kind::Trust)];
        assert_eq!(inspect(&files)[0].outcome, Outcome::Unreadable);
        assert_eq!(rewrite(&files).unwrap()[0].outcome, Outcome::Unreadable);
        assert_eq!(fs::read(&path).unwrap(), b"not a trust file");
        assert!(!before_path(&path).exists());
    }

    #[test]
    fn an_old_named_file_beside_a_new_one_is_named_and_left_alone() {
        let dir = tempfile::tempdir().unwrap();
        let files = old_files(dir.path());
        rewrite(&files).unwrap();
        let old = dir.path().join(LEGACY_SUCCESSION_FILE);
        fs::write(&old, b"[]").unwrap();
        let found = inspect(&files);
        assert!(
            found
                .iter()
                .any(|entry| entry.path == old && entry.outcome == Outcome::Old),
            "{found:?}"
        );
        rewrite(&files).unwrap();
        assert_eq!(fs::read(&old).unwrap(), b"[]");
    }

    #[test]
    fn a_file_that_is_not_there_is_not_made() {
        let dir = tempfile::tempdir().unwrap();
        let files = station_files(dir.path());
        assert!(
            rewrite(&files)
                .unwrap()
                .iter()
                .all(|entry| entry.outcome == Outcome::Absent)
        );
        assert!(!dir.path().join(TRUST_FILE).exists());
    }

    #[cfg(unix)]
    #[test]
    fn the_new_file_has_the_old_files_permissions() {
        use std::os::unix::fs::PermissionsExt as _;
        let dir = tempfile::tempdir().unwrap();
        let files = old_files(dir.path());
        let path = dir.path().join(TRUST_FILE);
        fs::set_permissions(&path, fs::Permissions::from_mode(0o640)).unwrap();
        rewrite(&files).unwrap();
        let mode = |path: &Path| fs::metadata(path).unwrap().permissions().mode() & 0o7777;
        assert_eq!(mode(&path), 0o640);
        assert_eq!(mode(&before_path(&path)), 0o640);
    }

    #[test]
    fn a_gateways_trust_file_and_its_revocations_are_the_two_it_keeps() {
        let dir = tempfile::tempdir().unwrap();
        let trust = dir.path().join("pinned.trust");
        let files = gateway_files(&trust);
        assert_eq!(files[0].0, trust);
        assert_eq!(files[1].0, dir.path().join(REVOKED_FILE));
    }
}
