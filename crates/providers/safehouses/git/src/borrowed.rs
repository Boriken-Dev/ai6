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
use std::ffi::OsStr;
use std::fs;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};

use crate::carry::config_file;
use crate::dir::{Dir, Kind};
use crate::place::{Allowance, Place};
use crate::taken::{Taken, is_fan};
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
        self.look(place, None)
    }

    /// The objects `place`'s repository reads, as they are now, or the refusal of
    /// [`Self::only`]: each file is taken through the directory that was looked at.
    pub(crate) fn take(&self, place: &Place) -> Result<Taken, Failure> {
        let mut taken = Taken::new(&place.run)?;
        self.look(place, Some(&mut taken))?;
        Ok(taken)
    }

    fn look(&self, place: &Place, taken: Option<&mut Taken>) -> Result<(), Failure> {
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
            taken,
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
    /// Where they are put, when they are to be read.
    taken: Option<&'a mut Taken>,
}

impl Look<'_> {
    /// Looks at `path`, a place objects are read from, which `by` names, and at all it leads to.
    fn at(&mut self, path: &Path, by: Option<&Path>) -> Result<(), Failure> {
        let Some(real) = self.led(path, by)? else {
            return Ok(());
        };
        if !real.is_dir() || !self.seen.insert(real.clone()) {
            return Ok(());
        }
        #[cfg(test)]
        crate::place_tests::meanwhile("a store is read");
        let Some(dir) = self.held(&real)? else {
            return Ok(());
        };
        let to = self.taken.as_mut().map(|taken| taken.store()).transpose()?;
        let mut lists = None;
        let mut listed = dir.list().map_err(|error| fail(&real, error))?;
        // Git writes a pack before it removes the single objects that are in it.
        listed.sort_by_key(|(name, _)| name == "pack");
        for (name, kind) in listed {
            let path = dir.path().join(&name);
            self.allowance.take(&path, 0)?;
            let below = match kind {
                Kind::Dir => match dir.child(&name) {
                    Ok(below) => Some(below),
                    Err(error) if error.kind() == ErrorKind::NotFound => None,
                    Err(error) => return Err(fail(&path, error)),
                },
                Kind::Link => match self.led(&path, Some(&path))? {
                    Some(real) if real.is_dir() => self.held(&real)?,
                    _ => None,
                },
                Kind::File | Kind::Other => None,
            };
            let Some(below) = below else {
                continue;
            };
            let holds = Holds::of(&name);
            let to = to.as_ref().map(|to| to.join(&name));
            self.files(
                &below,
                to.as_deref().filter(|_| holds != Holds::Nothing),
                holds,
            )?;
            if holds == Holds::Lists {
                lists = below.read("alternates".as_ref())?;
            }
        }
        let list = real.join("info").join("alternates");
        let Some(file) = lists else {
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

    /// Where `path`, which `by` names, leads, when objects may lie there, or `None` when it leads
    /// nowhere.
    fn led(&mut self, path: &Path, by: Option<&Path>) -> Result<Option<PathBuf>, Failure> {
        self.allowance.take(path, 0)?;
        let real = match path.canonicalize() {
            Ok(real) => real,
            // Git reads nothing there either.
            Err(error) if is_absent(&error) => return Ok(None),
            Err(error) => return Err(fail(path, error)),
        };
        if self.may_be(&real)? {
            Ok(Some(real))
        } else {
            Err(refused(path, &real, by))
        }
    }

    /// The directory `real`, which [`Self::led`] answered, opened through no link that came since.
    fn held(&self, real: &Path) -> Result<Option<Dir>, Failure> {
        match self.within.iter().find(|dir| real.starts_with(dir)) {
            Some(within) => Dir::open(within, real),
            None => Ok(None),
        }
    }

    /// Looks at each link in `dir`, a directory of an object directory, and takes the files Git
    /// reads there into `to`.
    fn files(&mut self, dir: &Dir, to: Option<&Path>, holds: Holds) -> Result<(), Failure> {
        let mut made = None;
        // One that is gone was packed meanwhile, into a pack that may not have been listed.
        for _ in 0..REPACKED {
            let mut gone = false;
            let mut listed = dir.list().map_err(|error| fail(dir.path(), error))?;
            // Git finds a pack by its index.
            listed.sort_by_key(|(name, _)| Path::new(name).extension() == Some("idx".as_ref()));
            for (name, kind) in listed {
                let path = dir.path().join(&name);
                self.allowance.take(&path, 0)?;
                let led = match kind {
                    Kind::Link => self.led(&path, Some(&path))?,
                    _ => None,
                };
                let Some(to) = to.filter(|_| holds.reads(&name)) else {
                    continue;
                };
                if kind == Kind::Dir {
                    if holds != Holds::Lists {
                        continue;
                    }
                    // A list of commits may be several files.
                    let below = dir.child(&name).map_err(|error| fail(&path, error))?;
                    fs::create_dir_all(to).map_err(|error| fail(to, error))?;
                    self.files(&below, Some(&to.join(&name)), Holds::Objects)?;
                    continue;
                }
                if made.is_none() {
                    fs::create_dir_all(to).map_err(|error| fail(to, error))?;
                    made = Some(Dir::make(to, to)?);
                }
                let Some(to) = &made else {
                    continue;
                };
                let there = to.path().join(&name);
                if fs::symlink_metadata(&there).is_ok() {
                    continue;
                }
                let index = Path::new(&name).extension() == Some("idx".as_ref());
                if index && fs::symlink_metadata(there.with_extension("pack")).is_err() {
                    gone = true;
                    continue;
                }
                let opened = match &led {
                    Some(real) => match (real.parent(), real.file_name()) {
                        (Some(above), Some(own)) => match self.held(above)? {
                            Some(above) => above.read(own)?,
                            None => None,
                        },
                        _ => None,
                    },
                    None => None,
                };
                let Some(taken) = self.taken.as_mut() else {
                    continue;
                };
                gone |= match (kind, opened) {
                    (Kind::File, _) => !taken.take(dir, &name, to)?,
                    (Kind::Link, Some(file)) => {
                        taken.take_open(&path, file, to, &name)?;
                        false
                    }
                    _ => false,
                };
            }
            if !gone || holds != Holds::Packs {
                break;
            }
        }
        // An index whose pack never came is left out, as Git does; what is missing then Git says.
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

/// How often a list of packs is read again, when some went as they were taken.
const REPACKED: u8 = 5;

/// What Git reads in a directory of an object directory.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Holds {
    Objects,
    Packs,
    /// Of the commits, and of where more objects are, which are read here.
    Lists,
    Nothing,
}

impl Holds {
    fn of(name: &OsStr) -> Self {
        if name == "pack" {
            Self::Packs
        } else if name == "info" {
            Self::Lists
        } else if is_fan(name) {
            Self::Objects
        } else {
            Self::Nothing
        }
    }

    /// Whether Git reads the file `name` there, which is not one it is still writing. An index over
    /// several packs is left out: it names packs that may be gone, and Git does without.
    fn reads(self, name: &OsStr) -> bool {
        let name = name.as_encoded_bytes();
        match self {
            Self::Objects => !name.starts_with(b"tmp_"),
            Self::Packs => ![&b"tmp_"[..], b".", b"multi-pack-index"]
                .iter()
                .any(|other| name.starts_with(other)),
            Self::Lists => matches!(name, b"commit-graph" | b"commit-graphs"),
            Self::Nothing => false,
        }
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
