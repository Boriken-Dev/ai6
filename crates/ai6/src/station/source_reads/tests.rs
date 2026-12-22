//! The Headquarters Station's answer to a live read, against providers that record what they
//! are asked.

use std::fs;
use std::sync::{Arc, Mutex};

use guatiao::library::ProviderError;

use super::*;
use crate::directorates::registry::sources::{Source, SourceBatch, SourceItem};
use crate::{
    IssueSpec, PostedComment, Reply, ReplyBatch, TrackerCapabilities, TrackerIssue, TrackerLink,
    TrackerPost, TrackerUpdate,
};

/// A tracker with one issue and five comments, recording the items it was asked about.
#[derive(Clone, Default)]
struct Recording {
    asked: Arc<Mutex<Vec<String>>>,
}

impl Tracker for Recording {
    fn capabilities(&self, _: Option<String>) -> Result<TrackerCapabilities, ProviderError> {
        Ok(TrackerCapabilities::default())
    }

    fn issue(&self, item: String) -> Result<TrackerIssue, ProviderError> {
        self.asked.lock().unwrap().push(item.clone());
        Ok(TrackerIssue {
            title: "Blocked on the vendor".to_owned(),
            body: "Waiting for the vendor's key.".to_owned(),
            state: "open".to_owned(),
            labels: vec!["blocked".to_owned()],
            assignees: vec!["ana".to_owned()],
            id: item,
            ..TrackerIssue::default()
        })
    }

    fn replies(&self, poll: ReplyPoll) -> Result<ReplyBatch, ProviderError> {
        assert_eq!(poll.since, None);
        let replies = (1..=5)
            .map(|n| Reply {
                id: n.to_string(),
                item: poll.items[0].clone(),
                author_id: format!("u{n}"),
                author: format!("User {n}"),
                permitted: n == 4,
                own: n == 5,
                body: format!("comment {n}"),
                created: format!("2026-11-0{n}T00:00:00Z"),
            })
            .collect();
        Ok(ReplyBatch {
            replies,
            cursor: None,
        })
    }

    fn post(&self, _: TrackerPost) -> Result<PostedComment, ProviderError> {
        unreachable!("a read posts nothing")
    }

    fn update(&self, _: TrackerUpdate) -> Result<(), ProviderError> {
        unreachable!("a read changes nothing")
    }

    fn create(&self, _: IssueSpec) -> Result<TrackerIssue, ProviderError> {
        unreachable!("a read creates nothing")
    }

    fn link(&self, _: TrackerLink) -> Result<(), ProviderError> {
        unreachable!("a read links nothing")
    }
}

/// A source that finds three items.
struct Three;

impl Source for Three {
    fn poll(&self, poll: SourcePoll) -> Result<SourceBatch, ProviderError> {
        assert_eq!(
            poll.cursor, None,
            "a list reads everything the filters find"
        );
        Ok(SourceBatch {
            items: ["Fix the build", "Vendor key", "Fix the docs"]
                .iter()
                .enumerate()
                .map(|(n, title)| SourceItem {
                    id: format!("o/r#{n}"),
                    title: (*title).to_owned(),
                    body: String::new(),
                    url: None,
                    labels: Vec::new(),
                    author: None,
                    updated: String::new(),
                    code: None,
                    code_tag: None,
                    event: None,
                })
                .collect(),
            cursor: Some("advanced".to_owned()),
            retry_after_secs: None,
        })
    }
}

fn roster() -> (tempfile::TempDir, Roster) {
    let dir = tempfile::tempdir().unwrap();
    fs::write(
        dir.path().join("operations.toml"),
        "[operation.G]\nclearance = \"field\"\ncover = \"overt\"\n\
         [operation.G.sources.gh]\nprovider = \"github\"\nrepo = \"o/r\"\n\
         token_env = \"AI6_TEST_NONE\"\n",
    )
    .unwrap();
    let roster = Roster::read_dir(dir.path()).unwrap();
    (dir, roster)
}

fn read(item: Option<&str>, query: Option<&str>) -> SourceRead {
    SourceRead {
        id: "r1".to_owned(),
        operation: "G".to_owned(),
        tracker: Some("gh".to_owned()),
        item: item.map(str::to_owned),
        query: query.map(str::to_owned),
        comments: 3,
        items: 10,
        boards: false,
    }
}

#[test]
fn one_item_comes_with_its_latest_comments_and_their_authors_roles() {
    let (_dir, roster) = roster();
    let tracker = Recording::default();
    let build_tracker = |provider: &str,
                         _: &crate::station::sources::SourceSettings|
     -> Result<Box<dyn Tracker>, String> {
        assert_eq!(provider, "github");
        Ok(Box::new(tracker.clone()))
    };
    let build =
        |_: &str, _: &crate::station::sources::SourceSettings| -> Result<Box<dyn Source>, String> {
            unreachable!("one item is read from its tracker")
        };
    let answer = answer(
        &read(Some("o/r#7"), None),
        &roster,
        &SourceLimits::default(),
        &build,
        &build_tracker,
    );
    assert_eq!(answer.error, None);
    assert_eq!(*tracker.asked.lock().unwrap(), ["o/r#7"]);
    let item = answer.item.unwrap();
    assert_eq!(
        (
            item.tracker.as_str(),
            item.id.as_str(),
            item.state.as_deref()
        ),
        ("gh", "o/r#7", Some("open"))
    );
    assert_eq!(item.assignees, ["ana"]);
    let comments: Vec<(&str, &str)> = answer
        .comments
        .iter()
        .map(|comment| (comment.body.as_str(), comment.role.as_str()))
        .collect();
    assert_eq!(
        comments,
        [
            ("comment 3", "other"),
            ("comment 4", "answers"),
            ("comment 5", "ai6")
        ]
    );
}

#[test]
fn a_list_filters_by_title_and_stops_at_its_bound() {
    let (_dir, roster) = roster();
    let build = |_: &str,
                 _: &crate::station::sources::SourceSettings|
     -> Result<Box<dyn Source>, String> { Ok(Box::new(Three)) };
    let build_tracker =
        |_: &str,
         _: &crate::station::sources::SourceSettings|
         -> Result<Box<dyn Tracker>, String> { unreachable!("a list reads the source") };
    let limits = SourceLimits::default();
    let fixes = answer(
        &read(None, Some("fix")),
        &roster,
        &limits,
        &build,
        &build_tracker,
    );
    let titles: Vec<&str> = fixes.items.iter().map(|item| item.title.as_str()).collect();
    assert_eq!(titles, ["Fix the build", "Fix the docs"]);
    let mut one = read(None, None);
    one.items = 1;
    assert_eq!(
        answer(&one, &roster, &limits, &build, &build_tracker)
            .items
            .len(),
        1
    );
}

#[test]
fn an_unknown_operation_or_source_is_an_answer_not_a_panic() {
    let (_dir, roster) = roster();
    let build = |_: &str,
                 _: &crate::station::sources::SourceSettings|
     -> Result<Box<dyn Source>, String> { Err("never built".to_owned()) };
    let build_tracker = |_: &str,
                         _: &crate::station::sources::SourceSettings|
     -> Result<Box<dyn Tracker>, String> { Err("never built".to_owned()) };
    let limits = SourceLimits::default();
    let mut unknown = read(Some("o/r#1"), None);
    unknown.operation = "Z".to_owned();
    assert!(
        answer(&unknown, &roster, &limits, &build, &build_tracker)
            .error
            .unwrap()
            .contains("no Operation Z")
    );
    let mut other = read(Some("o/r#1"), None);
    other.tracker = Some("jira".to_owned());
    assert!(
        answer(&other, &roster, &limits, &build, &build_tracker)
            .error
            .unwrap()
            .contains("no source jira")
    );
}

/// A source that names a board, as a configured provider would.
struct Boarded;

impl Source for Boarded {
    fn poll(&self, _: SourcePoll) -> Result<SourceBatch, ProviderError> {
        unreachable!("a board read polls nothing")
    }

    fn board_url(&self) -> Result<Option<String>, ProviderError> {
        Ok(Some("https://board.example/o/r".to_owned()))
    }
}

#[test]
fn a_board_read_asks_each_provider_for_its_page_and_no_tracker() {
    let (_dir, roster) = roster();
    let build = |_: &str,
                 _: &crate::station::sources::SourceSettings|
     -> Result<Box<dyn Source>, String> { Ok(Box::new(Boarded)) };
    let build_tracker = |_: &str,
                         _: &crate::station::sources::SourceSettings|
     -> Result<Box<dyn Tracker>, String> {
        unreachable!("a board read touches no tracker")
    };
    let mut ask = read(None, None);
    ask.boards = true;
    let found = answer(
        &ask,
        &roster,
        &SourceLimits::default(),
        &build,
        &build_tracker,
    );
    assert_eq!(found.error, None);
    assert_eq!(found.boards.len(), 1);
    assert_eq!(
        (
            found.boards[0].tracker.as_str(),
            found.boards[0].provider.as_str(),
            found.boards[0].url.as_str()
        ),
        ("gh", "github", "https://board.example/o/r")
    );
}

#[test]
fn a_provider_with_no_board_has_no_entry() {
    let (_dir, roster) = roster();
    let build = |_: &str,
                 _: &crate::station::sources::SourceSettings|
     -> Result<Box<dyn Source>, String> { Ok(Box::new(Three)) };
    let build_tracker = |_: &str,
                         _: &crate::station::sources::SourceSettings|
     -> Result<Box<dyn Tracker>, String> {
        unreachable!("a board read touches no tracker")
    };
    let mut ask = read(None, None);
    ask.boards = true;
    let found = answer(
        &ask,
        &roster,
        &SourceLimits::default(),
        &build,
        &build_tracker,
    );
    assert!(found.boards.is_empty() && found.error.is_none());
}

/// Runs `git` in `dir`, answering what it wrote.
fn git(dir: &std::path::Path, args: &[&str]) -> String {
    let out = std::process::Command::new("git")
        .arg("-C")
        .arg(dir)
        .args([
            "-c",
            "user.name=test",
            "-c",
            "user.email=test@example.invalid",
        ])
        .args(args)
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "git {args:?}: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8(out.stdout).unwrap().trim().to_owned()
}

/// An Operation `G` whose checkout has an `origin` with a branch, a tag and a pull request head,
/// and a second Operation `H` with a checkout of its own that has only its own branch.
struct Repositories {
    _root: tempfile::TempDir,
    roster: Roster,
    head: String,
    bare: std::path::PathBuf,
}

fn repositories() -> Repositories {
    let root = tempfile::tempdir().unwrap();
    let made = |name: &str| {
        let bare = root.path().join(format!("{name}-remote.git"));
        let work = root.path().join(format!("{name}-work"));
        fs::create_dir_all(&bare).unwrap();
        fs::create_dir_all(&work).unwrap();
        git(&bare, &["init", "--bare", "--initial-branch=main"]);
        git(&work, &["init", "--initial-branch=main"]);
        git(&work, &["remote", "add", "origin", bare.to_str().unwrap()]);
        fs::write(work.join("a.txt"), name).unwrap();
        git(&work, &["add", "."]);
        git(&work, &["commit", "-m", name]);
        git(&work, &["push", "origin", "main"]);
        (bare, work)
    };
    let (bare, work) = made("g");
    let head = git(&work, &["rev-parse", "HEAD"]);
    git(&work, &["tag", "-a", "v1", "-m", "release"]);
    git(&work, &["push", "origin", "v1"]);
    git(&work, &["push", "origin", "HEAD:refs/pull/7/head"]);
    git(&work, &["push", "origin", "HEAD:refs/heads/shared"]);
    git(&work, &["push", "origin", "HEAD:refs/tags/shared"]);
    let (_, other) = made("h");
    git(&other, &["push", "origin", "HEAD:refs/heads/only-in-h"]);
    fs::write(
        root.path().join("operations.toml"),
        format!(
            "[operation.G]\npath = {:?}\n[operation.H]\npath = {:?}\n[operation.N]\n",
            work.to_string_lossy(),
            other.to_string_lossy()
        ),
    )
    .unwrap();
    let roster = Roster::read_dir(root.path()).unwrap();
    Repositories {
        _root: root,
        roster,
        head,
        bare,
    }
}

const WAIT: Duration = Duration::from_secs(30);

fn asked(name: &str, expect: Option<&str>) -> RefCheck {
    RefCheck {
        operation: "G".to_owned(),
        name: name.to_owned(),
        expect: expect.map(str::to_owned),
    }
}

#[test]
fn a_ref_check_answers_the_object_id_without_lending_a_credential() {
    let repositories = repositories();
    let head = &repositories.head;
    let at = (42.0, WAIT);

    let branch = ref_check(&asked("main", Some(&head[..12])), &repositories.roster, at).unwrap();
    assert_eq!(
        (branch.kind, branch.object_id.as_str(), branch.matches),
        (RefKind::Branch, head.as_str(), Some(true))
    );
    assert_eq!(branch.observed_at, 42.0);
    let other = ref_check(&asked("main", Some("0123456")), &repositories.roster, at).unwrap();
    assert_eq!(other.matches, Some(false), "another commit than expected");
    let read = ref_check(&asked("main", None), &repositories.roster, at).unwrap();
    assert_eq!(read.matches, None, "nothing expected, nothing compared");

    // A tag answers the commit it names, not the tag object.
    let tag = ref_check(&asked("v1", Some(head)), &repositories.roster, at).unwrap();
    assert_eq!(
        (tag.kind, tag.object_id.as_str(), tag.matches),
        (RefKind::Tag, head.as_str(), Some(true))
    );
    let pull = ref_check(&asked("pull/7", None), &repositories.roster, at).unwrap();
    assert_eq!(
        (pull.kind, pull.object_id.as_str()),
        (RefKind::Pull, head.as_str())
    );
    let pull = ref_check(&asked("pull/7/head", None), &repositories.roster, at).unwrap();
    assert_eq!(pull.kind, RefKind::Pull);

    // What comes back is the answer's own fields: no address of the remote, and no credential.
    let wire = serde_json::to_string(&branch).unwrap();
    assert!(!wire.contains("remote.git"), "{wire}");
    assert!(
        !wire.contains(repositories.bare.to_str().unwrap()),
        "{wire}"
    );

    // A remote that cannot be read is a refusal that holds no secret and is not `matches: false`.
    let work = repositories
        .roster
        .operation("G")
        .unwrap()
        .path
        .clone()
        .unwrap();
    git(
        &work,
        &[
            "remote",
            "set-url",
            "origin",
            "http://user:s3cret-value@127.0.0.1:0/x.git",
        ],
    );
    let refused = ref_check(&asked("main", Some(head)), &repositories.roster, at).unwrap_err();
    assert!(refused.contains("could not be read"), "{refused}");
    assert!(!refused.contains("s3cret-value"), "{refused}");
}

#[test]
fn a_ref_check_names_no_remote() {
    let repositories = repositories();
    let at = (1.0, WAIT);
    // A name that is an option, an address, a path, a revision expression or a full ref is
    // refused before a provider or `git` is asked.
    for name in [
        "--upload-pack=touch pwned",
        "-x",
        "https://example.invalid/other.git",
        "git@example.invalid:o/r.git",
        "../other",
        "a..b",
        "main~1",
        "main^",
        "x@{1}",
        "main.lock",
        "refs/heads/main",
        "/main",
        "main/",
        "a//b",
        "with space",
        "tab\there",
        "pull/x",
        "pull/",
        "merge-requests/1/2",
        "",
    ] {
        let refused = ref_check(&asked(name, None), &repositories.roster, at).unwrap_err();
        assert!(
            refused.contains("not a branch, tag or pull request name"),
            "{name:?}: {refused}"
        );
    }
    // Only the Operation's own configured repository is read: H's branch is not G's.
    let refused = ref_check(&asked("only-in-h", None), &repositories.roster, at).unwrap_err();
    assert!(
        refused.contains("no branch, tag or pull request head"),
        "{refused}"
    );
    let mut h = asked("only-in-h", None);
    h.operation = "H".to_owned();
    assert_eq!(
        ref_check(&h, &repositories.roster, at).unwrap().kind,
        RefKind::Branch
    );
    // An Operation with no checkout, and one that does not exist, answer a refusal.
    h.operation = "N".to_owned();
    assert!(
        ref_check(&h, &repositories.roster, at)
            .unwrap_err()
            .contains("no repository checkout")
    );
    h.operation = "nowhere".to_owned();
    assert!(
        ref_check(&h, &repositories.roster, at)
            .unwrap_err()
            .contains("no Operation")
    );
    // A name that is both a branch and a tag is not answered with either; an expectation that
    // is no object ID is refused, not read as `false`.
    let both = ref_check(&asked("shared", None), &repositories.roster, at).unwrap_err();
    assert!(both.contains("both a branch and a tag"), "{both}");
    let odd = ref_check(&asked("main", Some("not-hex")), &repositories.roster, at).unwrap_err();
    assert!(odd.contains("not an object ID"), "{odd}");
}
