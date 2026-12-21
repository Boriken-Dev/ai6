// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! How a Station keeps the state files that are its own: the roots it trusts, the marks of what
//! it accepted, the revocations it read, the identities that vouched for each other and where its
//! peers listen. Each is a guatiao value in guatiao's wire form, read and written here and nowhere
//! else, so a file's bytes are those of [`to_bytes_of`] of its value.
//!
//! A Station reads only this encoding. `ai6 identity rewrite` converts the files an earlier
//! release wrote, once, and leaves each old file beside the new one as `<name>.before-guatiao`;
//! the first start that reads the new file removes it ([`settled`]).

use std::io;
use std::path::{Path, PathBuf};

use guatiao::value::wire::{decode_as, to_bytes_of};
use guatiao::{FromWalk, Walk};

/// What `ai6 identity rewrite` appends to a file's name to keep the file it replaced.
pub const BEFORE_SUFFIX: &str = ".before-guatiao";

/// The file `ai6 identity rewrite` keeps the old encoding of `path` in.
#[must_use]
pub fn before_path(path: &Path) -> PathBuf {
    let mut name = path.as_os_str().to_owned();
    name.push(BEFORE_SUFFIX);
    PathBuf::from(name)
}

/// `value` as the bytes a state file holds.
///
/// # Errors
///
/// The value nests deeper than guatiao allows.
pub fn encode<T: Walk + ?Sized>(value: &T) -> io::Result<Vec<u8>> {
    to_bytes_of(value).map_err(io::Error::other)
}

/// The value `bytes` hold, or `None` when they are not a `T` in guatiao's wire form.
#[must_use]
pub fn decode<T: FromWalk>(bytes: &[u8]) -> Option<T> {
    decode_as(bytes).ok()
}

/// The value the state file at `path` holds, or `None` when there is no file.
///
/// `legacy` is the name an earlier release gave the file, when it renamed it: a file there is the
/// old encoding, which a Station never reads, and an empty answer would let a later write replace
/// it unseen.
///
/// # Errors
///
/// The file cannot be read, holds no `T` in guatiao's wire form (an earlier release's JSON among
/// them), or is only there under its old name. The message names the file and says to run
/// `ai6 identity rewrite`; the file is not touched.
pub fn read_file<T: FromWalk>(path: &Path, legacy: Option<&Path>) -> io::Result<Option<T>> {
    match std::fs::read(path) {
        Ok(bytes) => match decode(&bytes) {
            Some(value) => {
                settled(path);
                Ok(Some(value))
            }
            None => Err(refusal(path)),
        },
        Err(error) if error.kind() == io::ErrorKind::NotFound => match legacy {
            Some(old) if old.exists() => Err(refusal(old)),
            _ => Ok(None),
        },
        Err(error) => Err(io::Error::new(
            error.kind(),
            format!("{}: {error}", path.display()),
        )),
    }
}

fn refusal(path: &Path) -> io::Error {
    io::Error::new(
        io::ErrorKind::InvalidData,
        format!(
            "{} is not in the encoding this release reads: stop the Station and run `ai6 identity rewrite`",
            path.display()
        ),
    )
}

/// Says that `path` was read in the new encoding: the copy an earlier encoding left beside it is
/// no longer needed, and is removed. A copy that cannot be removed stays; nothing depends on it.
pub fn settled(path: &Path) {
    let _ = std::fs::remove_file(before_path(path));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_copy_of_the_old_encoding_goes_when_the_new_file_has_been_read() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("sealing.trust");
        std::fs::write(&file, b"x").unwrap();
        std::fs::write(before_path(&file), b"{}").unwrap();
        assert!(before_path(&file).ends_with("sealing.trust.before-guatiao"));
        settled(&file);
        assert!(!before_path(&file).exists());
        assert!(file.exists());
        // Nothing to remove is no failure.
        settled(&file);
    }

    #[test]
    fn json_text_is_no_value_of_any_state_file() {
        assert!(decode::<Vec<String>>(b"[\"a\"]").is_none());
        assert!(decode::<Vec<String>>(b"{}").is_none());
        assert!(decode::<Vec<String>>(b"").is_none());
    }
}
