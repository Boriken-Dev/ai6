//! What a Run's report says it did, read as things to check.
//!
//! A report is the Agent's own account, written by a model that may have read untrusted text, so
//! it is data: nothing in it is an instruction to the Station. This reads only what it can name
//! with certainty (a branch or a file in code quotes, or after the word `branch`) and turns each
//! into a [`Deliverable`] the probes read back. A name that cannot be handed to `git` or the
//! filesystem as an argument is dropped here, and the probes refuse it again.

use std::collections::BTreeSet;

use super::deliverables::{Deliverable, DeliverableKind};
use crate::bounds::Limit;

/// Longest name a claim may carry: a longer one is no branch `git` or file a system takes.
const LONGEST: usize = 200;

/// The bases a merge may name without quotes.
const BASES: [&str; 4] = ["main", "master", "trunk", "develop"];

/// Words that sit between a verb and what it names.
const FILLER: [&str; 24] = [
    "the", "a", "an", "new", "branch", "to", "on", "at", "origin", "remote", "upstream", "it",
    "them", "this", "that", "my", "our", "changes", "commits", "work", "and", "as", "with", "up",
];

/// What a report claims.
#[non_exhaustive]
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct Claims {
    /// Branches it says it pushed.
    pub pushed: Vec<String>,
    /// Branches it says it merged into.
    pub merged_into: Vec<String>,
    /// Pull or merge requests it says it opened, as the report names them (`#12`, an address), or
    /// `-` when it names none. Nothing reads these back.
    pub requests: Vec<String>,
    /// Whether it says it commented on a tracker item.
    pub commented: bool,
    /// Files it says it wrote, relative to the Mission's working directory.
    pub files: Vec<String>,
    /// Claims past the bound of their kind, which are in none of the lists.
    pub left_out: usize,
}

/// One word of a sentence: its text without the quotes around it, and whether it was quoted.
struct Word {
    text: String,
    lower: String,
    quoted: bool,
}

impl Claims {
    /// Reads `report`, at most `most` claims of each kind (`[probes] claims`).
    #[must_use]
    pub fn read(report: &str, most: Limit) -> Self {
        let mut claims = Self::default();
        let mut over: BTreeSet<(&'static str, String)> = BTreeSet::new();
        let mut keep = |kind: &'static str, into: &mut Vec<String>, name: String| {
            if into.contains(&name) {
                return;
            }
            if most.allows(into.len() + 1) {
                into.push(name);
            } else {
                over.insert((kind, name));
            }
        };
        for sentence in report.split('\n').flat_map(|line| line.split(". ")) {
            let words: Vec<Word> = sentence.split_whitespace().map(word).collect();
            for (at, found) in words.iter().enumerate() {
                match found.lower.as_str() {
                    "pushed" => {
                        if let Some(name) =
                            name_after(&words, at).or_else(|| branch_before(&words, at))
                        {
                            keep("pushed", &mut claims.pushed, name);
                        }
                    }
                    "merged" => {
                        if let Some(base) = base_after(&words, at) {
                            keep("merged", &mut claims.merged_into, base);
                        }
                    }
                    "opened" | "created" | "filed" | "raised" => {
                        if let Some(request) = request_after(&words, at) {
                            keep("request", &mut claims.requests, request);
                        }
                        if found.lower != "opened"
                            && let Some(file) = file_after(&words, at)
                        {
                            keep("file", &mut claims.files, file);
                        }
                    }
                    "wrote" | "written" | "saved" | "generated" | "added" => {
                        // `added` is said of a name put in a list as much as of a file, so there
                        // only one given with its folder is a claim.
                        if let Some(file) = file_after(&words, at)
                            && (found.lower != "added" || file.contains('/'))
                        {
                            keep("file", &mut claims.files, file);
                        }
                    }
                    "commented" => claims.commented = true,
                    _ => {}
                }
                if matches!(found.lower.as_str(), "posted" | "left" | "added")
                    && words[at + 1..]
                        .iter()
                        .take(3)
                        .any(|next| next.lower.starts_with("comment"))
                {
                    claims.commented = true;
                }
            }
        }
        claims.left_out = over.len();
        claims
    }

    /// The deliverables these claims name, for the probes to read back: each pushed branch, the
    /// base of each merge, any comment, each file.
    #[must_use]
    pub fn deliverables(&self) -> Vec<Deliverable> {
        let mut all: Vec<Deliverable> = Vec::new();
        let mut add = |kind, target: Option<&String>| {
            let found = Deliverable::new(kind, target.cloned());
            if !all.contains(&found) {
                all.push(found);
            }
        };
        for branch in &self.pushed {
            add(DeliverableKind::Branch, Some(branch));
        }
        for base in &self.merged_into {
            add(DeliverableKind::CommitOn, Some(base));
        }
        if self.commented {
            add(DeliverableKind::Comment, None);
        }
        for file in &self.files {
            add(DeliverableKind::File, Some(file));
        }
        all
    }
}

/// `text` as a word, without the marks around it, and whether a code quote or a quotation mark
/// was one of them.
fn word(text: &str) -> Word {
    let marks = [
        '`', '\'', '"', '(', ')', '[', ']', '{', '}', '<', '>', ',', ':', '*', ';', '!', '?',
    ];
    let quoted = text.starts_with(['`', '"', '\'']);
    let trimmed = text
        .trim_matches(&marks[..])
        .trim_end_matches('.')
        .trim_matches(&marks[..]);
    Word {
        text: trimmed.to_owned(),
        lower: trimmed.to_ascii_lowercase(),
        quoted,
    }
}

/// Whether `name` can be handed to `git` as a branch name: no option, no revision expression, no
/// path out of the repository.
fn is_branch(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= LONGEST
        && !name.starts_with(['-', '/', '.'])
        && !name.ends_with(['/', '.'])
        && !name.contains("..")
        && !name.contains("//")
        && !name.ends_with(".lock")
        && name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || "._/-".contains(c))
}

/// Whether `name` is a path inside the working directory that a report names.
fn is_path(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= LONGEST
        && !name.starts_with(['/', '\\', '-', '~'])
        && !name.contains("..")
        && !name.contains(':')
        && !name.contains('\\')
        && !name.chars().any(|c| c.is_control() || c.is_whitespace())
        && (name.contains('.') || name.contains('/'))
}

/// A branch a quoted word, or the word after `branch`, names: the first such past filler.
fn name_after(words: &[Word], at: usize) -> Option<String> {
    let mut after_branch = false;
    for next in &words[at + 1..] {
        if next.lower == "branch" {
            after_branch = true;
            continue;
        }
        if FILLER.contains(&next.lower.as_str()) && !next.quoted {
            continue;
        }
        let name = next.text.strip_prefix("origin/").unwrap_or(&next.text);
        let named = next.quoted || after_branch || next.text.starts_with("origin/");
        return (named && is_branch(name)).then(|| name.to_owned());
    }
    None
}

/// The name in `branch NAME was pushed` or `` `NAME` branch pushed``.
fn branch_before(words: &[Word], at: usize) -> Option<String> {
    let mut i = at;
    while i > 0
        && matches!(
            words[i - 1].lower.as_str(),
            "was" | "been" | "has" | "have" | "is" | "now" | "successfully" | "also"
        )
    {
        i -= 1;
    }
    let found = words.get(i.checked_sub(1)?)?;
    let (candidate, bare_ok) = if found.lower == "branch" {
        (words.get(i.checked_sub(2)?)?, false)
    } else {
        (found, i >= 2 && words[i - 2].lower == "branch")
    };
    let name = candidate
        .text
        .strip_prefix("origin/")
        .unwrap_or(&candidate.text);
    ((candidate.quoted || bare_ok) && is_branch(name)).then(|| name.to_owned())
}

/// The base a merge names after `into`.
fn base_after(words: &[Word], at: usize) -> Option<String> {
    let into = words[at + 1..]
        .iter()
        .position(|next| next.lower == "into" || next.lower == "to")?
        + at
        + 1;
    let mut after_branch = false;
    for next in &words[into + 1..] {
        if next.lower == "branch" {
            after_branch = true;
            continue;
        }
        if matches!(next.lower.as_str(), "the" | "a" | "origin" | "remote") && !next.quoted {
            continue;
        }
        let name = next.text.strip_prefix("origin/").unwrap_or(&next.text);
        let known = BASES.contains(&next.lower.as_str());
        return ((next.quoted || after_branch || known) && is_branch(name))
            .then(|| name.to_owned());
    }
    None
}

/// What a pull or merge request opened is called, when the words say one was opened.
fn request_after(words: &[Word], at: usize) -> Option<String> {
    let near = &words[at + 1..words.len().min(at + 6)];
    let kind = near.iter().position(|next| {
        matches!(next.lower.as_str(), "pr" | "mr" | "pull" | "merge")
            && (matches!(next.lower.as_str(), "pr" | "mr")
                || near.iter().any(|other| other.lower.starts_with("request")))
    })?;
    Some(
        near[kind..]
            .iter()
            .find(|next| next.text.starts_with('#') || next.text.starts_with("http"))
            .map_or_else(
                || "-".to_owned(),
                |next| crate::bounds::first_chars(&next.text, Limit::at(LONGEST as u64)),
            ),
    )
}

/// The path a quoted word after a writing verb names.
fn file_after(words: &[Word], at: usize) -> Option<String> {
    for next in words[at + 1..].iter().take(4) {
        if next.lower == "file" || FILLER.contains(&next.lower.as_str()) && !next.quoted {
            continue;
        }
        return (next.quoted && is_path(&next.text)).then(|| next.text.clone());
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read(text: &str) -> Claims {
        Claims::read(text, Limit::at(16))
    }

    #[test]
    fn a_pushed_branch_is_read_when_the_report_names_it_in_code_quotes_or_after_branch() {
        for text in [
            "I pushed `feature-x` to origin.",
            "Pushed branch feature-x.",
            "pushed to origin/feature-x",
            "The branch feature-x was pushed.",
            "Pushed the new branch `feature-x`",
        ] {
            assert_eq!(read(text).pushed, ["feature-x"], "{text}");
        }
    }

    #[test]
    fn a_word_that_only_sounds_like_a_name_is_not_a_claim() {
        for text in [
            "I pushed the fix.",
            "I pushed everything up",
            "Pushed it",
            "nothing was pushed",
        ] {
            assert!(read(text).pushed.is_empty(), "{text}");
        }
    }

    #[test]
    fn a_name_that_git_would_take_for_something_else_is_dropped() {
        for text in [
            "pushed `--upload-pack=sh`",
            "pushed `a..b`",
            "pushed `HEAD~1`",
            "pushed `$(touch pwn)`",
            "pushed `a;b`",
        ] {
            assert!(read(text).pushed.is_empty(), "{text}");
        }
        assert!(read("wrote `../../etc/passwd`").files.is_empty());
        assert!(read("wrote `/etc/passwd`").files.is_empty());
        assert!(read("wrote `C:\\x.txt`").files.is_empty());
    }

    #[test]
    fn a_merge_names_its_base_and_a_request_what_it_is_called() {
        let claims = read("Merged `feature-x` into main. Opened a pull request #12.");
        assert_eq!(claims.merged_into, ["main"]);
        assert_eq!(claims.requests, ["#12"]);
        assert_eq!(read("opened the PR").requests, ["-"]);
        assert!(read("opened the file").requests.is_empty());
    }

    #[test]
    fn files_and_comments_are_read() {
        let claims =
            read("Wrote `docs/report.md` and saved `out.txt`.\nPosted a comment on the issue.");
        assert_eq!(claims.files, ["docs/report.md", "out.txt"]);
        assert!(claims.commented);
        assert!(!read("no comment from me").commented);
        assert_eq!(read("Added `docs/new.md`").files, ["docs/new.md"]);
        assert!(
            read("the test lists ten; added `windows_clipboard.rs`, `macos_sound.rs`")
                .files
                .is_empty()
        );
    }

    #[test]
    fn claims_become_deliverables_once_each() {
        let all = read("pushed `b` and pushed `b`; merged into main; commented; wrote `x.md`")
            .deliverables();
        assert_eq!(
            all.iter().map(ToString::to_string).collect::<Vec<_>>(),
            ["branch:b", "commit_on:main", "comment", "file:x.md"]
        );
    }

    #[test]
    fn a_report_names_no_more_than_the_most_and_says_how_many_it_left_out() {
        let text: String = (0..40).map(|n| format!("pushed `b{n}`\n")).collect();
        let read = |most| Claims::read(&format!("{text}pushed `b39`"), most);
        let some = read(Limit::at(3));
        assert_eq!((some.pushed.len(), some.left_out), (3, 37));
        let all = read(Limit::UNBOUNDED);
        assert_eq!((all.pushed.len(), all.left_out), (40, 0));
    }
}
