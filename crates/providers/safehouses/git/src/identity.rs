// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Who commits in a checkout, as its repository's configuration says.
//!
//! A condition of the Station user's configuration, or of the repository's, may ask which git
//! directory it is (`includeIf`), so Git is told the checkout's own. It reads the repository's
//! configuration in a directory of the Station's, though, where only who commits is written, from
//! files read as data.

use std::fs;
use std::path::{Path, PathBuf};

use crate::dir::open_in;
use crate::place::{Allowance, INCLUDES_DEEP, Place, open_file, quoted, write};
use crate::worktree::{Failure, fail, git_with};

/// The settings that say who commits, as `git config --get-regexp` finds them.
const WHO: &str = r"^((user|author|committer)\.(name|email|useconfigonly)|i18n\.commitencoding)$";

/// The arguments that make a commit in the Station's git directory be of who commits in `place`'s
/// own repository. `git config` starts nothing.
pub(crate) fn identity(place: &Place) -> Result<Vec<String>, Failure> {
    let dir = place.dir().join("who");
    // Without these Git takes it for no repository's.
    for made in [dir.join("objects"), dir.join("refs")] {
        fs::create_dir_all(&made).map_err(|error| fail(&made, error))?;
    }
    let mut who = Who {
        place,
        dir: &dir,
        allowance: Allowance::of(&place.run),
        files: 0,
    };
    let (own, common) = (&place.dirs.own, &place.dirs.common);
    let mut text = who.said(Some(common), &common.join("config"), 0)?;
    if place.settings.per_worktree {
        let within = place.dirs.root_of(own);
        text.push_str(&who.said(Some(&within), &own.join("config.worktree"), 0)?);
    }
    write(&dir.join("config"), &text)?;
    let args = ["-c", "safe.directory=*", "config", "--includes", "--null"];
    let env = [
        ("GIT_DIR", own.to_string_lossy().into_owned()),
        ("GIT_COMMON_DIR", dir.to_string_lossy().into_owned()),
    ];
    let args = [&args[..], &["--get-regexp", WHO]].concat();
    // It fails when nothing is set.
    let listed = git_with(&place.run, place.dir(), &args, &env).unwrap_or_default();
    Ok(listed
        .split('\0')
        .filter_map(|entry| entry.split_once('\n'))
        .flat_map(|(key, value)| ["-c".to_owned(), format!("{key}={value}")])
        .collect())
}

struct Who<'a> {
    place: &'a Place,
    /// Where what is said is written, a file for each that is included by a condition.
    dir: &'a Path,
    allowance: Allowance,
    files: usize,
}

impl Who<'_> {
    /// What `file` says of who commits, and the files it includes, `deep` of which include one
    /// another. The repository's own, `within` it, is no link.
    fn said(&mut self, within: Option<&Path>, file: &Path, deep: u8) -> Result<String, Failure> {
        let opened = match within {
            Some(within) => open_in(within, file)?,
            None => open_file(file)?,
        };
        let Some(opened) = opened else {
            return Ok(String::new());
        };
        if deep > INCLUDES_DEEP {
            return Err(format!(
                "{}: more than {INCLUDES_DEEP} files include one another",
                file.display()
            ));
        }
        let copy = self.dir.join("read");
        self.allowance.carry_open(file, &opened, &copy)?;
        let listed = self.ask(file, &copy, &["--list"])?;
        let entries = || listed.split('\0').filter(|entry| !entry.is_empty());
        let included = if entries().any(|entry| of_include(entry).is_some()) {
            // Git says where `~` is.
            let paths = r"^include(if\..*)?\.path$";
            self.ask(file, &copy, &["--type=path", "--get-regexp", paths])?
        } else {
            String::new()
        };
        let mut included = included.split('\0');
        let above = file.parent().unwrap_or(file);
        let mut text = String::new();
        for entry in entries() {
            let (name, value) = entry
                .split_once('\n')
                .map_or((entry, None), |(name, value)| (name, Some(value)));
            if let Some(condition) = of_include(entry) {
                let path = included.next().and_then(|entry| entry.split_once('\n'));
                let Some((_, path)) = path.filter(|(_, path)| !path.is_empty()) else {
                    continue;
                };
                let said = self.said(None, &above.join(path), deep + 1)?;
                let Some(condition) = condition else {
                    text.push_str(&said);
                    continue;
                };
                self.files += 1;
                let own: PathBuf = self.dir.join(format!("included.{}", self.files));
                write(&own, &said)?;
                text.push_str(&section(
                    "includeIf",
                    Some(&where_said(condition, above)),
                    "path",
                    Some(&own.to_string_lossy()),
                ));
            } else if let Some((first, key)) = name.split_once('.') {
                let who = matches!(first, "user" | "author" | "committer")
                    && matches!(key, "name" | "email" | "useconfigonly");
                if who || name == "i18n.commitencoding" {
                    text.push_str(&section(first, None, key, value));
                } else if let Some(remote) = key.strip_suffix(".url").filter(|_| first == "remote")
                {
                    // A condition may ask for a remote's address.
                    text.push_str(&section("remote", Some(remote), "url", value));
                }
            }
        }
        Ok(text)
    }

    /// Runs `git config` on `copy`, that of `file`.
    fn ask(&self, file: &Path, copy: &Path, args: &[&str]) -> Result<String, Failure> {
        let git_dir = format!("--git-dir={}", self.place.dir().to_string_lossy());
        let copy = copy.to_string_lossy();
        let mut all = vec![git_dir.as_str(), "config", "--file", &copy, "--null"];
        all.extend(args);
        git_with(&self.place.run, self.place.dir(), &all, &[])
            .map_err(|why| format!("{}: {why}", file.display()))
    }
}

/// The condition of the entry when it includes a file, `Some(None)` without one.
fn of_include(entry: &str) -> Option<Option<&str>> {
    let name = entry.split('\n').next()?;
    if name == "include.path" {
        return Some(None);
    }
    name.strip_prefix("includeif.")?
        .strip_suffix(".path")
        .map(Some)
}

/// `condition` as it holds in another directory than `above`, where it was said: `./` is there.
fn where_said(condition: &str, above: &Path) -> String {
    match condition.split_once(':') {
        Some((kind @ ("gitdir" | "gitdir/i"), path)) if path.starts_with("./") => {
            let above = above.to_string_lossy().replace('\\', "/");
            format!("{kind}:{above}{}", &path[1..])
        }
        _ => condition.to_owned(),
    }
}

/// One setting as a configuration file holds it.
fn section(first: &str, sub: Option<&str>, key: &str, value: Option<&str>) -> String {
    let sub = sub.map_or_else(String::new, |sub| {
        let sub = sub.replace('\\', "\\\\").replace('"', "\\\"");
        format!(" \"{sub}\"")
    });
    let value = value.map_or_else(String::new, |value| format!(" = {}", quoted(value)));
    format!("[{first}{sub}]\n\t{key}{value}\n")
}
