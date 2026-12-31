// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Which build of AI6 runs, and where its source and documentation are.

use serde::Serialize;

/// The public repository.
const REPOSITORY: &str = env!("CARGO_PKG_REPOSITORY");

/// A build and where to read what it was made from.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(crate) struct Built {
    /// The build's name: what `git describe` said of the checkout, unless it was given one.
    pub(crate) build: String,
    /// The commit or release tag in that name.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) commit: Option<String>,
    /// The checkout had changes that are in no commit.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub(crate) changed: bool,
    /// The source, at the commit when the name has one.
    pub(crate) source: String,
    /// The documentation, the same.
    pub(crate) docs: String,
}

impl Built {
    /// This program's.
    pub(crate) fn here() -> Self {
        Self::of(env!("AI6_BUILD"))
    }

    /// The build named `build`.
    pub(crate) fn of(build: &str) -> Self {
        let name = build.strip_suffix("-dirty").unwrap_or(build);
        let hash = |word: &str| word.len() >= 7 && word.bytes().all(|b| b.is_ascii_hexdigit());
        let tag = |word: &str| {
            word.strip_prefix('v')
                .is_some_and(|rest| rest.starts_with(|c: char| c.is_ascii_digit()))
        };
        let commit = match name.rsplit_once("-g") {
            Some((_, last)) if hash(last) => Some(last),
            _ => (hash(name) || tag(name)).then_some(name),
        }
        .map(str::to_owned);
        let (source, docs) = match &commit {
            Some(commit) => (
                format!("{REPOSITORY}/tree/{commit}"),
                format!("{REPOSITORY}/tree/{commit}/docs"),
            ),
            None => (
                REPOSITORY.to_owned(),
                format!("{REPOSITORY}/tree/main/docs"),
            ),
        };
        Self {
            build: build.to_owned(),
            commit,
            changed: name.len() < build.len(),
            source,
            docs,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_build_names_the_commit_its_source_is_read_at() {
        for (build, commit, changed) in [
            ("a1b2c3d4e5f6", Some("a1b2c3d4e5f6"), false),
            ("a1b2c3d4e5f6-dirty", Some("a1b2c3d4e5f6"), true),
            ("v0.4.1-12-ga1b2c3d4e5f6", Some("a1b2c3d4e5f6"), false),
            ("v0.4.1", Some("v0.4.1"), false),
            ("0.1.0", None, false),
            ("nightly-gate", None, false),
        ] {
            let built = Built::of(build);
            assert_eq!(built.commit.as_deref(), commit, "{build}");
            assert_eq!(built.changed, changed, "{build}");
            let at = commit.unwrap_or("main");
            assert_eq!(built.docs, format!("{REPOSITORY}/tree/{at}/docs"));
        }
    }
}
