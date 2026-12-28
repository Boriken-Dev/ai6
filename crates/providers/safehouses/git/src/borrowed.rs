// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Whose objects a checkout's repository reads beside its own.
//!
//! Git follows `objects/info/alternates`, and any link in the object directory, wherever they
//! lead, and a Run can write both. What is pushed from there could then hold what another
//! repository on this machine has. So before a push every place objects are read from is looked
//! at: it is in the repository itself or in its working tree, or in a repository a person may
//! have had it borrow from ([`Lenders`]).

use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};

use crate::carry::config_file;
use crate::dir::open_in;
use crate::place::{Allowance, Place};
use crate::worktree::{Failure, fail, git_path};

/// Those a repository may borrow from when its work is pushed to `address`: one that lists the
/// same address as a remote, or is what is there, as `git clone --reference` and `--shared` leave
/// it. Its configuration is outside the checkout. For any other a person names a directory in the
/// `alternates` setting.
pub(crate) struct Lenders<'a> {
    pub(crate) address: &'a str,
    pub(crate) named: &'a [String],
}

impl Lenders<'_> {
    /// Refuses when `place`'s repository reads objects of a repository that is none of these,
    /// saying which file names what.
    pub(crate) fn only(&self, place: &Place) -> Result<(), Failure> {
        let mut look = Look {
            place,
            lenders: self,
            allowance: Allowance::of(&place.run),
            within: [&place.dirs.common, place.top()]
                .into_iter()
                .chain(self.named.iter().map(Path::new))
                .filter_map(|dir| dir.canonicalize().ok())
                .collect(),
            seen: BTreeSet::new(),
        };
        look.at(&place.objects(), None)
    }

    /// Whether `config`, a copy of the configuration of the repository `lender`, makes it one.
    fn lists(&self, place: &Place, lender: &Path, config: &Path) -> bool {
        let wanted = Address::of(self.address);
        let is_there = [lender.to_owned(), lender.join("..")]
            .iter()
            .any(|dir| Address::of(&dir.to_string_lossy()) == wanted);
        let remotes = [
            "--null",
            "--no-includes",
            "--get-regexp",
            r"^remote\..*\.url$",
        ];
        is_there
            || config_file(place, config, &remotes).is_ok_and(|listed| {
                listed
                    .split('\0')
                    .filter_map(|entry| entry.split_once('\n'))
                    .any(|(_, address)| Address::of(address) == wanted)
            })
    }
}

struct Look<'a> {
    place: &'a Place,
    lenders: &'a Lenders<'a>,
    allowance: Allowance,
    /// Where objects may lie, every link in it followed.
    within: Vec<PathBuf>,
    seen: BTreeSet<PathBuf>,
}

impl Look<'_> {
    /// Looks at `path`, a place objects are read from, which `by` names, and at all it leads to.
    fn at(&mut self, path: &Path, by: Option<&Path>) -> Result<(), Failure> {
        self.allowance.take(path, 0)?;
        let real = match path.canonicalize() {
            Ok(real) => real,
            // Git reads nothing there either.
            Err(error) if is_absent(&error) => return Ok(()),
            Err(error) => return Err(fail(path, error)),
        };
        if !self.may_be(&real)? {
            return Err(refused(path, &real, by));
        }
        if !real.is_dir() || !self.seen.insert(real.clone()) {
            return Ok(());
        }
        // `pack`, `info` and those of single objects, and what is in them.
        let mut below = Vec::new();
        self.links(&real, &mut below)?;
        for dir in below {
            self.links(&dir, &mut Vec::new())?;
        }
        let list = real.join("info").join("alternates");
        let Some(file) = open_in(&real, &list)? else {
            return Ok(());
        };
        let text = self.allowance.bytes(&list, &file)?;
        for line in text.split(|byte| *byte == b'\n') {
            if line.is_empty() || line.starts_with(b"#") {
                continue;
            }
            let named = std::str::from_utf8(line)
                .ok()
                .filter(|named| !named.starts_with('"'))
                .ok_or_else(|| {
                    format!(
                        "{} names a directory in a way that is not read here; the work is left \
                         where it is",
                        git_path(list.clone()).display()
                    )
                })?;
            self.at(&real.join(named), Some(&list))?;
        }
        Ok(())
    }

    /// Looks at each link in `dir`, and adds the directories there to `below`.
    fn links(&mut self, dir: &Path, below: &mut Vec<PathBuf>) -> Result<(), Failure> {
        for entry in fs::read_dir(dir).map_err(|error| fail(dir, error))? {
            let entry = entry.map_err(|error| fail(dir, error))?;
            let kind = entry
                .file_type()
                .map_err(|error| fail(&entry.path(), error))?;
            self.allowance.take(dir, 0)?;
            if kind.is_symlink() {
                self.at(&entry.path(), Some(&entry.path()))?;
            } else if kind.is_dir() {
                below.push(entry.path());
            }
        }
        Ok(())
    }

    /// Whether objects may lie at `real`: in one of `within`, or in a lender, which joins them.
    fn may_be(&mut self, real: &Path) -> Result<bool, Failure> {
        if self.within.iter().any(|dir| real.starts_with(dir)) {
            return Ok(true);
        }
        let Some(lender) = real
            .ancestors()
            .find(|dir| dir.ends_with("objects"))
            .and_then(Path::parent)
        else {
            return Ok(false);
        };
        let config = self.place.dir().join("config.lender");
        let there = self
            .allowance
            .carry(lender, &lender.join("config"), &config)?;
        let may = there && self.lenders.lists(self.place, lender, &config);
        if may {
            self.within.push(lender.join("objects"));
        }
        Ok(may)
    }
}

fn is_absent(error: &std::io::Error) -> bool {
    use std::io::ErrorKind::{NotADirectory, NotFound};
    matches!(error.kind(), NotFound | NotADirectory)
}

fn refused(path: &Path, real: &Path, by: Option<&Path>) -> Failure {
    let plain = |path: &Path| git_path(path.to_owned()).display().to_string();
    let (by, real) = (by.unwrap_or(path), plain(real));
    format!(
        "{} names {real}, where another repository keeps its objects: nothing is pushed, and the \
         work is left where it is. Remove it there, or, when this checkout is to borrow from that \
         repository, name its directory in `alternates` of the `git` safe house",
        plain(by)
    )
}

/// A repository's address, however it is reached: over `https` or `ssh`, as whom and at which
/// port, with or without `.git`.
#[derive(PartialEq, Eq)]
enum Address {
    Here(PathBuf),
    There(String, String),
}

impl Address {
    fn of(address: &str) -> Self {
        let bare = |path: &str| {
            let path = path.trim_matches('/');
            path.strip_suffix(".git").unwrap_or(path).to_owned()
        };
        let there = |host: &str, path: &str| {
            let host = host.rsplit_once('@').map_or(host, |(_, host)| host);
            Self::There(host.to_ascii_lowercase(), bare(path))
        };
        if let Some((scheme, rest)) = address.split_once("://")
            && scheme != "file"
        {
            let (host, path) = rest.split_once('/').unwrap_or((rest, ""));
            let host = match host.rsplit_once(':') {
                Some((name, port)) if port.bytes().all(|b| b.is_ascii_digit()) => name,
                _ => host,
            };
            return there(host, path);
        }
        let local = address.strip_prefix("file://").unwrap_or(address);
        // `/C:/…`, as a file's address has it on Windows.
        let local = local
            .strip_prefix('/')
            .filter(|path| cfg!(windows) && Path::new(path).is_absolute())
            .unwrap_or(local);
        let path = Path::new(local);
        if !path.is_absolute()
            && let Some((host, path)) = local.split_once(':')
            && !host.contains(['/', '\\'])
        {
            return there(host, path);
        }
        Self::Here(path.canonicalize().unwrap_or_else(|_| path.to_owned()))
    }
}

#[cfg(test)]
mod tests {
    use super::Address;

    #[test]
    fn one_repository_has_many_addresses() {
        let one = Address::of("https://example.invalid/team/work.git");
        for same in [
            "https://example.invalid/team/work",
            "https://eve@Example.invalid:443/team/work/",
            "ssh://git@example.invalid:22/team/work.git",
            "git@example.invalid:team/work.git",
        ] {
            assert!(Address::of(same) == one, "{same}");
        }
        for other in [
            "https://example.invalid/team/other.git",
            "https://other.invalid/team/work.git",
            "git@example.invalid:work.git",
            "/team/work.git",
            "file:///team/work.git",
        ] {
            assert!(Address::of(other) != one, "{other}");
        }
    }
}
