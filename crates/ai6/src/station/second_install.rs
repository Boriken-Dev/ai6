// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! What a start says when it looks like a second install beside another: a state folder made for
//! another bootstrap file, and a listener whose address is taken.
//!
//! Each program keeps in its state folder which bootstrap file it uses the folder for, and where
//! its Registry is. The Station and the gateway of one install keep a note each, so they are not
//! compared with each other. Nothing is refused: the note follows the latest start, so a bootstrap
//! file that was moved is told once.

use std::io;
use std::path::Path;

use guatiao::{FromValue, ToValue};
use sha2::{Digest as _, Sha256};

/// The program that uses a state folder.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Program {
    /// `ai6 serve`.
    Station,
    /// `universal-exports`.
    Gateway,
}

impl Program {
    fn note(self) -> &'static str {
        match self {
            Self::Station => "made-for.station",
            Self::Gateway => "made-for.gateway",
        }
    }

    fn setting(self) -> &'static str {
        match self {
            Self::Station => "[station] state_dir",
            Self::Gateway => "[unex] state_dir",
        }
    }

    fn shared(self) -> &'static str {
        match self {
            Self::Station => "its keys, its Station ID and its token",
            Self::Gateway => "its keys and its Station token",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, ToValue, FromValue)]
struct Note {
    /// The bootstrap file's absolute path; empty for a start without one.
    bootstrap: String,
    /// SHA-256 of the Registry's location, which may name a server; empty when not known.
    registry: String,
}

/// Keeps in `state_dir` that `program` uses it for the bootstrap file `bootstrap` (`None` for a
/// start without one) and the Registry at `registry`, and answers what to tell the person when
/// the folder was last used for another file.
///
/// Nothing is said for a folder without a note (or with one that does not read), nor when both
/// files name one Registry that lies outside the folder: those are two programs of one site.
///
/// # Errors
///
/// The note cannot be read or written.
pub fn claim_state_dir(
    program: Program,
    state_dir: &Path,
    bootstrap: Option<&Path>,
    registry: Option<&str>,
) -> io::Result<Option<String>> {
    let path = state_dir.join(program.note());
    let before: Option<Note> = match std::fs::read(&path) {
        Ok(bytes) => crate::station::state_encoding::decode(&bytes),
        Err(error) if error.kind() == io::ErrorKind::NotFound => None,
        Err(error) => return Err(error),
    };
    let now = Note {
        bootstrap: match bootstrap {
            Some(file) => std::path::absolute(file)?.to_string_lossy().into_owned(),
            None => String::new(),
        },
        registry: registry.map_or_else(String::new, |location| {
            Sha256::digest(location.as_bytes())
                .iter()
                .map(|byte| format!("{byte:02x}"))
                .collect()
        }),
    };
    // A Registry inside the folder is one more thing of the folder, not one two installs chose.
    let outside = registry.is_some_and(|location| {
        !Path::new(location.strip_prefix("sqlite:").unwrap_or(location)).starts_with(state_dir)
    });
    let said = before
        .as_ref()
        .filter(|before| !same_file(&before.bootstrap, &now.bootstrap))
        .filter(|before| !(outside && before.registry == now.registry))
        .map(|before| {
            format!(
                "the state folder {} was made for {}, and this start reads {}: the two would use \
                 {}. A bootstrap file that was moved is told this once; a second install names a \
                 folder of its own with {}",
                state_dir.display(),
                named(&before.bootstrap),
                named(&now.bootstrap),
                program.shared(),
                program.setting(),
            )
        });
    if before.as_ref() != Some(&now) {
        std::fs::create_dir_all(state_dir)?;
        let written = state_dir.join(format!("{}.{}", program.note(), std::process::id()));
        std::fs::write(&written, crate::station::state_encoding::encode(&now)?)?;
        std::fs::rename(&written, &path)?;
    }
    Ok(said)
}

fn named(bootstrap: &str) -> String {
    if bootstrap.is_empty() {
        "no bootstrap file".to_owned()
    } else {
        format!("the bootstrap file {bootstrap}")
    }
}

fn same_file(one: &str, other: &str) -> bool {
    one == other
        || matches!(
            (std::fs::canonicalize(one), std::fs::canonicalize(other)),
            (Ok(one), Ok(other)) if one == other
        )
}

/// `error` of listening on `address`, saying the address and `setting`, where it comes from.
#[must_use]
pub fn listen_error(error: io::Error, address: impl std::fmt::Display, setting: &str) -> io::Error {
    io::Error::new(
        error.kind(),
        format!("cannot listen on {address} ({setting}): {error}"),
    )
}
