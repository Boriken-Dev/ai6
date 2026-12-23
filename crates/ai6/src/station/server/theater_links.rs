//! Where a desk Run's read on a Theater really lands, once the links on its path are followed.
//!
//! A path under the working directory can lead out of it through a link the checkout holds (a
//! commit can add one). The text of the path says nothing of that, so the Theater is asked: each
//! name on the path is looked at without following it (`stat` of the environment's directory
//! handle), and a link is replaced by what it names, read with the environment's `read_link`,
//! until the path is made of names that are not links. The real path must stay under the
//! working directory. What the Theater cannot tell is refused, with its reason.
//!
//! The check and the read are two calls, so a link made between them is not seen: the Run that
//! reads has no command and no tool that writes, so it cannot make one, and the environment's
//! own open that stays beneath a root (`confined`, which a source that opens by path lacks) is
//! what would close it for any other writer.

use std::collections::VecDeque;

use agentic_host::Directory;
use agentic_host::files::{failure_kind, word};
use agentic_host::vocab::file_kind;
use guatiao::library::Object;

use crate::directorates::q::transport::describe;

/// The most links one path may pass through, as the system's own bound is.
const MOST_LINKS: usize = 40;

/// What a name on the Theater is.
#[derive(Debug, PartialEq, Eq)]
pub(super) enum Kind {
    /// A symbolic link.
    Link,
    /// Anything else that exists.
    Other,
    /// Nothing is there.
    Missing,
}

/// What the Theater tells of a name below the working directory, links not followed.
pub(super) trait Names {
    /// What `relative` is.
    ///
    /// # Errors
    ///
    /// The reason the Theater could not tell.
    fn kind(&self, relative: &str) -> Result<Kind, String>;

    /// The text of the link `relative`.
    ///
    /// # Errors
    ///
    /// The reason the Theater could not tell.
    fn link(&self, relative: &str) -> Result<String, String>;
}

/// The working directory's handle on the Theater.
pub(super) struct Held(pub(super) Object<dyn Directory>);

impl Names for Held {
    fn kind(&self, relative: &str) -> Result<Kind, String> {
        match self.0.stat(relative, false) {
            Ok(stat) if stat.kind == file_kind::SYMLINK => Ok(Kind::Link),
            Ok(_) => Ok(Kind::Other),
            Err(error) if failure_kind(&error) == Some(word::NOT_FOUND) => Ok(Kind::Missing),
            Err(error) => Err(describe(&error)),
        }
    }

    fn link(&self, relative: &str) -> Result<String, String> {
        self.0.read_link(relative).map_err(|error| describe(&error))
    }
}

/// The names of `path`, a Theater path in either syntax, as written: the ones below `root` when it is
/// absolute (`None` when it does not name `root`), all of them when it is relative. `..` and `.` stay, to be
/// applied against what the names really are.
pub(super) fn names_below(root: Option<&str>, path: &str) -> Option<Vec<String>> {
    let unified = path.replace('\\', "/");
    let names = |text: &str| -> Vec<String> {
        text.split('/')
            .filter(|name| !name.is_empty())
            .map(str::to_owned)
            .collect()
    };
    let absolute = unified.starts_with('/')
        || unified
            .as_bytes()
            .get(1..3)
            .is_some_and(|rest| rest == b":/");
    if !absolute {
        return Some(names(&unified));
    }
    let root = names(&root?.replace('\\', "/"));
    let given = names(&unified);
    // A drive letter (`C:`) is not case sensitive, and neither is a Windows path.
    let windows = unified.as_bytes().get(1) == Some(&b':');
    let same = |a: &String, b: &String| {
        if windows {
            a.eq_ignore_ascii_case(b)
        } else {
            a == b
        }
    };
    (given.len() >= root.len() && given.iter().zip(&root).all(|(a, b)| same(a, b)))
        .then(|| given[root.len()..].to_vec())
}

/// Whether `below`, names under the working directory `root`, lead to a real path that stays under it once every link on
/// the way is followed.
///
/// # Errors
///
/// Why not: the path leaves the working directory, passes through more than [`MOST_LINKS`] links, or the Theater could
/// not tell what a name is.
pub(super) fn stays_below(
    names: &dyn Names,
    root: Option<&str>,
    below: Vec<String>,
) -> Result<(), String> {
    let outside = |at: &str| {
        format!("this Run reads only under its working directory, and {at} leads out of it")
    };
    let mut pending: VecDeque<String> = below.into();
    // The real names from the working directory to where the walk stands.
    let mut real: Vec<String> = Vec::new();
    let mut followed = 0_usize;
    while let Some(name) = pending.pop_front() {
        match name.as_str() {
            "." => continue,
            ".." => {
                if real.pop().is_none() {
                    return Err(outside(".."));
                }
                continue;
            }
            _ => {}
        }
        let here = real
            .iter()
            .map(String::as_str)
            .chain([name.as_str()])
            .collect::<Vec<_>>()
            .join("/");
        match names.kind(&here)? {
            // Nothing is there, so nothing below it is: the read fails by itself.
            Kind::Missing => return Ok(()),
            Kind::Other => real.push(name),
            Kind::Link => {
                followed += 1;
                if followed > MOST_LINKS {
                    return Err(format!(
                        "{here} passes through more than {MOST_LINKS} links"
                    ));
                }
                let target = names.link(&here)?;
                // An absolute link into the working directory starts again from it; a relative one is read
                // from the directory the link is in.
                let Some(inner) = names_below(root, &target) else {
                    return Err(outside(&here));
                };
                if is_absolute(&target) {
                    real.clear();
                }
                for part in inner.into_iter().rev() {
                    pending.push_front(part);
                }
            }
        }
    }
    Ok(())
}

fn is_absolute(text: &str) -> bool {
    let unified = text.replace('\\', "/");
    unified.starts_with('/')
        || unified
            .as_bytes()
            .get(1..3)
            .is_some_and(|rest| rest == b":/")
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use super::*;

    /// A tree under `/work`: each name is `Some(target)` for a link, `None` for a file or directory.
    struct Tree(BTreeMap<&'static str, Option<&'static str>>);

    impl Names for Tree {
        fn kind(&self, relative: &str) -> Result<Kind, String> {
            if relative.starts_with("denied") {
                return Err("denied: no".to_owned());
            }
            Ok(match self.0.get(relative) {
                Some(Some(_)) => Kind::Link,
                Some(None) => Kind::Other,
                None => Kind::Missing,
            })
        }

        fn link(&self, relative: &str) -> Result<String, String> {
            self.0
                .get(relative)
                .copied()
                .flatten()
                .map(str::to_owned)
                .ok_or_else(|| "not a link".to_owned())
        }
    }

    fn tree() -> Tree {
        Tree(BTreeMap::from([
            ("docs", None),
            ("docs/a.md", None),
            ("docs/notes.md", Some("/home/user/.ssh/id_ed25519")),
            ("docs/up.md", Some("../../secret")),
            ("docs/inner.md", Some("a.md")),
            ("CLAUDE.md", Some("AGENTS.md")),
            ("AGENTS.md", None),
            ("etc", Some("/etc")),
            ("dir", Some("docs")),
            ("within", Some("/work/docs/a.md")),
            ("loop", Some("loop")),
            ("sub", None),
            ("sub/deeper", None),
            ("hop", Some("sub/deeper")),
            ("up", Some("..")),
            ("denied", None),
        ]))
    }

    fn reads(path: &str) -> Result<(), String> {
        let below = names_below(Some("/work"), path).expect("a path under the working directory");
        stays_below(&tree(), Some("/work"), below)
    }

    #[test]
    fn a_path_of_names_that_are_not_links_stays() {
        assert_eq!(reads("docs/a.md"), Ok(()));
        assert_eq!(reads("/work/docs/a.md"), Ok(()));
        assert_eq!(reads("."), Ok(()));
        assert_eq!(
            reads("docs/not-there.md"),
            Ok(()),
            "a name that is not there fails by itself"
        );
    }

    #[test]
    fn a_link_to_a_file_of_the_theaters_user_is_refused() {
        let error = reads("docs/notes.md").unwrap_err();
        assert!(error.contains("docs/notes.md"), "{error}");
        assert!(error.contains("leads out"), "{error}");
        assert!(reads("docs/up.md").is_err(), "a relative link up and out");
        assert!(
            reads("etc/passwd").is_err(),
            "a link to a directory, passed through"
        );
        assert!(
            reads("up").is_err(),
            "a link to the parent of the working directory"
        );
    }

    #[test]
    fn a_link_that_stays_in_the_working_directory_is_followed_and_let_through() {
        assert_eq!(reads("CLAUDE.md"), Ok(()));
        assert_eq!(reads("docs/inner.md"), Ok(()));
        assert_eq!(reads("dir/a.md"), Ok(()));
        assert_eq!(reads("within"), Ok(()));
        // `..` applies to where the link led, not to where the name stood.
        assert_eq!(reads("hop/../deeper"), Ok(()));
        assert!(reads("hop/../../../x").is_err());
    }

    #[test]
    fn a_loop_of_links_and_a_name_the_theater_cannot_tell_are_refused_with_the_reason() {
        let error = reads("loop").unwrap_err();
        assert!(error.contains("links"), "{error}");
        let error = reads("denied/x").unwrap_err();
        assert!(error.contains("denied"), "{error}");
    }

    #[test]
    fn the_names_of_a_path_are_those_below_the_working_directory() {
        assert_eq!(
            names_below(Some("/work"), "/work/a/../b"),
            Some(vec!["a".to_owned(), "..".to_owned(), "b".to_owned()])
        );
        assert_eq!(names_below(Some("/work"), "/other/a"), None);
        assert_eq!(names_below(None, "/work/a"), None);
        assert_eq!(
            names_below(None, "a/b"),
            Some(vec!["a".to_owned(), "b".to_owned()])
        );
        assert_eq!(
            names_below(Some("C:/Work"), "c:\\work\\a"),
            Some(vec!["a".to_owned()])
        );
    }
}
