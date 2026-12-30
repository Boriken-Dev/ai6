// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! A safe house in place: what a person sees is what Git says in the checkout, and nothing the
//! checkout names is started, whenever it was written.

use std::cell::{Cell, RefCell};
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::{Condvar, Mutex, PoisonError};
use std::time::Duration;

use ai6::directorates::q::safehouse::{
    Change, CheckpointSpec, SafeHouseDiff, SafeHouseExports, SafeHouseReport, SafeHouseSpec,
};

use crate::place::{Allowance, Place};
use crate::worktree::{Limits, Runner, Worktree};

type Act = Box<dyn FnMut(&str)>;

thread_local! {
    pub(crate) static ACT: RefCell<Option<Act>> = const { RefCell::new(None) };
    /// How many commands run before one is stopped as soon as it started.
    pub(crate) static STOP: Cell<Option<usize>> = const { Cell::new(None) };
}

/// `limits`, or no time at all for the command [`STOP`] counted down to.
pub(crate) fn or_stopped(limits: &Limits) -> Limits {
    let left = STOP.get();
    STOP.set(left.and_then(|left| left.checked_sub(1)));
    Limits {
        timeout: if left == Some(0) {
            Duration::ZERO
        } else {
            limits.timeout
        },
        measure_every: limits.measure_every,
        charge: limits.charge.clone(),
        max_bytes: limits.max_bytes,
        output: limits.output,
        cut: limits.cut,
    }
}

/// Called as each Git command of the Station is about to start, after all that was read for it.
pub(crate) fn meanwhile(command: &str) {
    if let Some(mut act) = ACT.take() {
        act(command);
        ACT.set(Some(act));
    }
}

/// Runs `git args` as a Run or a person does, with `input`, by the checkout's configuration.
pub(crate) fn try_git(cwd: &Path, args: &[&str], input: &str) -> (bool, String) {
    let mut command = Command::new("git");
    command.arg("-C").arg(cwd).args(args);
    for who in ["AUTHOR", "COMMITTER"] {
        command
            .env(format!("GIT_{who}_NAME"), "AI6 Tests")
            .env(format!("GIT_{who}_EMAIL"), "ai6@example.invalid");
    }
    let mut child = command
        .env("GIT_TERMINAL_PROMPT", "0")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    // One that ends without reading it closes the pipe.
    let _ = child.stdin.take().unwrap().write_all(input.as_bytes());
    let output = child.wait_with_output().unwrap();
    (
        output.status.success(),
        String::from_utf8_lossy(&output.stdout).into_owned(),
    )
}

pub(crate) fn git(cwd: &Path, args: &[&str]) -> String {
    let (done, out) = try_git(cwd, args, "");
    assert!(done, "git {args:?} in {}", cwd.display());
    out
}

pub(crate) fn text(path: &Path) -> String {
    path.to_string_lossy().replace('\\', "/")
}

pub(crate) fn init(dir: &Path, more: &[&str]) {
    fs::create_dir_all(dir).unwrap();
    git(dir, &[&["init", "--quiet", "-b", "main"], more].concat());
}

pub(crate) fn commit_all(dir: &Path, message: &str) {
    git(dir, &["add", "--all"]);
    git(dir, &["commit", "--quiet", "-m", message]);
}

fn spec(source: &Path, address: Option<&Path>) -> SafeHouseSpec {
    SafeHouseSpec {
        operation_id: "G".to_owned(),
        mission_id: "in-place".to_owned(),
        title: "Work in place".to_owned(),
        source: source.to_string_lossy().into_owned(),
        base: "HEAD".to_owned(),
        branch: "{id}".to_owned(),
        isolate: false,
        state_root: String::new(),
        reopen: None,
        checkpoint: None,
        trial: None,
        clone: None,
        repository: address.map(text),
        allow_rewritten_base: false,
    }
}

fn open(source: &Path, address: Option<&Path>) -> Worktree {
    Worktree::open(&spec(source, address), Runner::default()).unwrap()
}

/// All that a safe house in place answers.
type Seen = (
    SafeHouseDiff,
    Vec<Change>,
    SafeHouseExports,
    SafeHouseReport,
);

/// Opens `source` again as a report of `base` has it, and asks everything of it.
fn look(source: &Path, address: &Path, base: &str) -> Seen {
    let mut again = spec(source, Some(address));
    again.reopen = Some(SafeHouseReport {
        path: again.source.clone(),
        branch: None,
        base: Some(base.to_owned()),
        kept: true,
        changes: Vec::new(),
    });
    let house = Worktree::open(&again, Runner::default()).unwrap();
    (
        house.diff(1_000_000).unwrap(),
        house.changes().unwrap(),
        house.exports().unwrap(),
        house.finish().unwrap(),
    )
}

/// How many cases run at once, over all the tests of this program. A case runs one Git command
/// after another, each with helpers of its own, so a quarter of the cores leaves room for those.
fn room() -> usize {
    std::thread::available_parallelism().map_or(2, |cores| (cores.get() / 4).max(2))
}

/// One of the [`room`] turns, held until it is dropped.
struct Turn;

static TAKEN: (Mutex<usize>, Condvar) = (Mutex::new(0), Condvar::new());

impl Turn {
    fn take() -> Self {
        let taken = TAKEN.0.lock().unwrap_or_else(PoisonError::into_inner);
        let mut taken = TAKEN
            .1
            .wait_while(taken, |taken| *taken >= room())
            .unwrap_or_else(PoisonError::into_inner);
        *taken += 1;
        Self
    }
}

impl Drop for Turn {
    fn drop(&mut self) {
        *TAKEN.0.lock().unwrap_or_else(PoisonError::into_inner) -= 1;
        TAKEN.1.notify_one();
    }
}

/// Runs `case` for each of `cases`, side by side as far as [`room`] goes, and answers in their
/// order. Each case has a thread of its own, so what it sets in [`ACT`] and [`STOP`] is its own.
pub(crate) fn side_by_side<T: Sync, R: Send>(cases: &[T], case: impl Fn(&T) -> R + Sync) -> Vec<R> {
    std::thread::scope(|scope| {
        let hands: Vec<_> = cases
            .iter()
            .map(|one| {
                let case = &case;
                scope.spawn(move || {
                    let _turn = Turn::take();
                    case(one)
                })
            })
            .collect();
        hands
            .into_iter()
            .map(|hand| {
                hand.join()
                    .unwrap_or_else(|panic| std::panic::resume_unwind(panic))
            })
            .collect()
    })
}

/// A checkout with work of every state in it, and its remote.
pub(crate) struct Ground {
    pub(crate) root: tempfile::TempDir,
    pub(crate) repo: PathBuf,
    pub(crate) remote: PathBuf,
    base: String,
}

impl Ground {
    pub(crate) fn new() -> Self {
        let root = tempfile::tempdir().unwrap();
        let (repo, remote) = (root.path().join("repo"), root.path().join("remote.git"));
        init(&repo, &[]);
        git(root.path(), &["init", "--quiet", "--bare", "remote.git"]);
        git(&repo, &["remote", "add", "origin", &text(&remote)]);
        let attributes = "*.txt filter=planted diff=planted merge=planted\n";
        fs::write(repo.join(".gitattributes"), attributes).unwrap();
        fs::write(repo.join("seed.txt"), "seed\n").unwrap();
        let sub = repo.join("sub");
        init(&sub, &[]);
        fs::write(sub.join(".gitattributes"), attributes).unwrap();
        fs::write(sub.join("inner.txt"), "inner\n").unwrap();
        commit_all(&sub, "inner");
        commit_all(&repo, "seed");
        let base = git(&repo, &["rev-parse", "HEAD"]).trim().to_owned();
        git(
            &repo,
            &["push", "--quiet", "origin", "HEAD:refs/heads/main"],
        );
        // The remote has a commit the checkout lacks, so a fetch has something to ask for.
        let theirs = root.path().join("theirs");
        git(
            root.path(),
            &["clone", "--quiet", "-b", "main", &text(&remote), "theirs"],
        );
        fs::write(theirs.join("theirs.md"), "theirs\n").unwrap();
        commit_all(&theirs, "theirs");
        git(
            &theirs,
            &["push", "--quiet", "origin", "HEAD:refs/heads/theirs"],
        );
        // The work: a signed commit, a staged file, a changed one, a new one, a stash and a
        // submodule with a change of its own.
        let tree = git(&repo, &["rev-parse", "HEAD^{tree}"]);
        let who = "AI6 Tests <ai6@example.invalid> 1700000000 +0000";
        let signed = format!(
            "tree {}\nparent {base}\nauthor {who}\ncommitter {who}\n\
             gpgsig -----BEGIN PGP SIGNATURE-----\n \n iQ==\n -----END PGP SIGNATURE-----\n\n\
             signed work\n",
            tree.trim()
        );
        let (_, signed) = try_git(
            &repo,
            &["hash-object", "-t", "commit", "-w", "--stdin"],
            &signed,
        );
        git(&repo, &["update-ref", "HEAD", signed.trim()]);
        fs::write(repo.join("seed.txt"), "stashed\n").unwrap();
        git(&repo, &["stash", "push", "--quiet"]);
        fs::write(repo.join("staged.txt"), "staged\n").unwrap();
        git(&repo, &["add", "staged.txt"]);
        fs::write(repo.join("seed.txt"), "seed\nmore\n").unwrap();
        fs::write(repo.join("loose.txt"), "loose\n").unwrap();
        // Of the same length: Git reads the file, through its filter, to tell that it changed.
        fs::write(sub.join("inner.txt"), "other\n").unwrap();
        Self {
            root,
            repo,
            remote,
            base,
        }
    }

    pub(crate) fn at(&self, name: &str) -> PathBuf {
        self.root.path().join(name)
    }

    /// The refs, the stash with them, and the index, byte for byte.
    fn kept(&self) -> (String, Vec<u8>) {
        (
            git(&self.repo, &["for-each-ref"]) + &git(&self.repo, &["reflog", "stash"]),
            fs::read(self.repo.join(".git").join("index")).unwrap(),
        )
    }
}

/// How a program is planted in a checkout, and the command of a Run or a person that starts it.
pub(crate) struct Plant {
    pub(crate) name: &'static str,
    /// Given the checkout, a directory beside it and the shell line that leaves the marker.
    pub(crate) write: fn(&Path, &Path, &str),
    /// Its arguments and input. `None` for a pager, which Git starts only on a terminal.
    pub(crate) starts: Option<(&'static [&'static str], &'static str)>,
}

pub(crate) fn set(repo: &Path, key: &str, value: &str) {
    git(repo, &["config", key, value]);
}

pub(crate) fn hook(dir: &Path, name: &str, line: &str) {
    fs::create_dir_all(dir).unwrap();
    let path = dir.join(name);
    fs::write(&path, format!("#!/bin/sh\n{line}\n")).unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&path, fs::Permissions::from_mode(0o755)).unwrap();
    }
}

pub(crate) const PLANTS: [Plant; 19] = [
    Plant {
        name: "filter clean",
        write: |repo, _, line| set(repo, "filter.planted.clean", &format!("{line}; cat")),
        starts: Some((&["diff"], "")),
    },
    Plant {
        name: "filter smudge",
        write: |repo, _, line| set(repo, "filter.planted.smudge", &format!("{line}; cat")),
        starts: Some((&["checkout-index", "--force", "--all"], "")),
    },
    Plant {
        name: "filter process",
        write: |repo, _, line| set(repo, "filter.planted.process", &format!("{line} #")),
        starts: Some((&["diff"], "")),
    },
    Plant {
        name: "an included file's filter",
        write: |repo, beside, line| {
            let file = beside.join("included");
            fs::write(
                &file,
                format!("[filter \"planted\"]\n\tclean = \"{line}; cat\"\n"),
            )
            .unwrap();
            set(repo, "include.path", &text(&file));
        },
        starts: Some((&["diff"], "")),
    },
    Plant {
        name: "attributes of the git directory",
        write: |repo, _, line| {
            let info = repo.join(".git").join("info");
            fs::create_dir_all(&info).unwrap();
            fs::write(info.join("attributes"), "* filter=other\n").unwrap();
            set(repo, "filter.other.clean", &format!("{line}; cat"));
        },
        starts: Some((&["diff"], "")),
    },
    Plant {
        name: "core.fsmonitor",
        write: |repo, _, line| set(repo, "core.fsmonitor", &format!("{line} #")),
        starts: Some((&["status"], "")),
    },
    Plant {
        name: "core.hooksPath",
        write: |repo, beside, line| {
            let hooks = beside.join("hooks");
            hook(&hooks, "post-index-change", line);
            set(repo, "core.hooksPath", &text(&hooks));
        },
        starts: Some((&["add", "--all"], "")),
    },
    Plant {
        name: "a hook of the git directory",
        write: |repo, _, line| hook(&repo.join(".git/hooks"), "post-index-change", line),
        starts: Some((&["add", "--all"], "")),
    },
    Plant {
        name: "core.pager",
        write: |repo, _, line| {
            set(repo, "core.pager", &format!("{line}; cat"));
            set(repo, "pager.log", &format!("{line}; cat"));
        },
        starts: None,
    },
    Plant {
        name: "diff.external",
        write: |repo, _, line| set(repo, "diff.external", &format!("{line} #")),
        starts: Some((&["diff"], "")),
    },
    Plant {
        name: "a diff driver's command",
        write: |repo, _, line| set(repo, "diff.planted.command", &format!("{line} #")),
        starts: Some((&["diff"], "")),
    },
    Plant {
        name: "a diff driver's textconv",
        write: |repo, _, line| set(repo, "diff.planted.textconv", &format!("{line} #")),
        starts: Some((&["diff"], "")),
    },
    Plant {
        name: "gpg.program",
        write: |repo, beside, line| {
            hook(beside, "gpg-planted", line);
            set(repo, "log.showSignature", "true");
            set(repo, "gpg.program", &text(&beside.join("gpg-planted")));
        },
        starts: Some((&["log"], "")),
    },
    Plant {
        name: "credential.helper",
        write: |repo, _, line| set(repo, "credential.helper", &format!("!{line};")),
        starts: Some((
            &["credential", "fill"],
            "protocol=https\nhost=example.invalid\n\n",
        )),
    },
    Plant {
        name: "core.sshCommand by url.insteadOf",
        write: |repo, _, line| {
            let remote = git(repo, &["remote", "get-url", "--push", "origin"]);
            if !remote.starts_with("ssh:") {
                set(repo, "url.ssh://planted.invalid/.insteadOf", remote.trim());
            }
            set(repo, "core.sshCommand", &format!("{line} #"));
        },
        starts: Some((&["fetch", "origin"], "")),
    },
    Plant {
        name: "remote.origin.uploadpack",
        write: |repo, _, line| {
            set(
                repo,
                "remote.origin.uploadpack",
                &format!("{line}; git-upload-pack"),
            );
        },
        starts: Some((&["fetch", "origin"], "")),
    },
    Plant {
        name: "alternates and core.alternateRefsCommand",
        write: |repo, beside, line| {
            let other = beside.join("other");
            if !other.exists() {
                init(&other, &[]);
                // A repository of the same project lends its objects.
                let (_, address) = try_git(repo, &["config", "--get", "remote.origin.url"], "");
                set(&other, "remote.origin.url", address.trim());
                fs::write(other.join("other.md"), "other\n").unwrap();
                commit_all(&other, "other");
            }
            let info = repo.join(".git/objects/info");
            fs::create_dir_all(&info).unwrap();
            let objects = text(&other.join(".git/objects"));
            fs::write(info.join("alternates"), format!("{objects}\n")).unwrap();
            for at in [repo, &other] {
                set(at, "core.alternateRefsCommand", &format!("{line} #"));
            }
        },
        starts: Some((&["fetch", "origin", "refs/heads/theirs"], "")),
    },
    Plant {
        name: "a submodule's filter",
        write: |repo, _, line| {
            set(
                &repo.join("sub"),
                "filter.planted.clean",
                &format!("{line}; cat"),
            );
        },
        starts: Some((&["diff"], "")),
    },
    Plant {
        name: "a submodule's core.fsmonitor",
        write: |repo, _, line| {
            set(&repo.join("sub"), "core.fsmonitor", &format!("{line} #"));
        },
        starts: Some((&["status"], "")),
    },
];

/// Plants `plant` in a checkout of its own, before the Station looks or, when `late`, as each of
/// its commands starts, has the Station ask everything, and answers whether the Station started it.
fn started(plant: &Plant, late: bool) -> bool {
    let ground = Ground::new();
    let seen = look(&ground.repo, &ground.remote, &ground.base);
    assert!(seen.0.text.contains("+more"), "{}", seen.0.text);
    assert!(seen.2.dirty && seen.2.unexported.len() == 1, "{:?}", seen.2);
    let marker = ground.at("ran");
    let line = format!("touch '{}'", text(&marker));
    let beside = ground.at("beside");
    fs::create_dir_all(&beside).unwrap();
    let kept = ground.kept();
    if late {
        let (repo, beside, line) = (ground.repo.clone(), beside.clone(), line.clone());
        let write = plant.write;
        let configs = [&repo, &repo.join("sub")].map(|of| {
            let file = of.join(".git").join("config");
            let clean = fs::read(&file).unwrap();
            (file, clean)
        });
        // The Station always reads a configuration that names nothing, and the program is there
        // again when the command starts.
        ACT.set(Some(Box::new(move |command| {
            if command == "config" {
                for (file, clean) in &configs {
                    fs::write(file, clean).unwrap();
                }
            } else {
                write(&repo, &beside, &line);
            }
        })));
    } else {
        (plant.write)(&ground.repo, &beside, &line);
    }
    let again = look(&ground.repo, &ground.remote, &ground.base);
    ACT.set(None);
    (plant.write)(&ground.repo, &beside, &line);
    if marker.exists() {
        return true;
    }
    assert_eq!(again, seen, "{}: a person sees the same", plant.name);
    assert_eq!(ground.kept(), kept, "{}: refs, stash, index", plant.name);
    assert!(!marker.exists(), "{}: nothing here starts it", plant.name);
    // The Run's own Git goes by the checkout, so what was planted is a program that runs.
    if let Some((args, input)) = plant.starts {
        try_git(&ground.repo, args, input);
        assert!(marker.exists(), "{}: `git {args:?}` runs it", plant.name);
    }
    false
}

/// [`started`] for every plant.
fn nothing_planted_runs(late: bool) {
    let ran = side_by_side(&PLANTS, |plant| started(plant, late).then_some(plant.name));
    let ran: Vec<&str> = ran.into_iter().flatten().collect();
    assert!(ran.is_empty(), "the Station started: {ran:?}");
}

#[test]
fn nothing_a_checkout_names_runs_when_the_station_reads_it() {
    nothing_planted_runs(false);
}

#[test]
fn nothing_written_as_a_command_starts_runs_either() {
    nothing_planted_runs(true);
}

/// The driver is written after everything the Station read for its `diff`, and before the command.
#[test]
fn a_filter_written_between_the_reading_and_the_command_does_not_run() {
    let ground = Ground::new();
    let house = open(&ground.repo, None);
    let marker = ground.at("ran");
    let (repo, line) = (
        ground.repo.clone(),
        format!("touch '{}'; cat", text(&marker)),
    );
    ACT.set(Some(Box::new(move |command| {
        if command == "diff" {
            set(&repo, "filter.planted.clean", &line);
        }
    })));
    let diff = house.diff(1_000_000).unwrap();
    ACT.set(None);
    assert!(diff.text.contains("+more"), "{}", diff.text);
    assert!(!marker.exists(), "the driver ran as the Station's user");
}

/// A partial clone's remote is asked for an object that is not there, by the programs its
/// configuration names: the Station says what is missing and asks nobody.
#[test]
fn a_missing_object_is_asked_of_nobody() {
    let ground = Ground::new();
    let marker = ground.at("ran");
    let head = git(&ground.repo, &["rev-parse", "HEAD"]);
    let (dir, file) = head.trim().split_at(2);
    for (key, value) in [
        ("core.repositoryFormatVersion", "1"),
        ("extensions.partialClone", "origin"),
        ("remote.origin.promisor", "true"),
        ("remote.origin.url", "ssh://planted.invalid/x"),
    ] {
        set(&ground.repo, key, value);
    }
    let line = format!("touch '{}' #", text(&marker));
    set(&ground.repo, "core.sshCommand", &line);
    let house = open(&ground.repo, None);
    fs::remove_file(ground.repo.join(".git/objects").join(dir).join(file)).unwrap();
    assert!(house.changes().is_err());
    assert!(Worktree::open(&spec(&ground.repo, None), Runner::default()).is_err());
    let _ = (house.diff(1000), house.exports(), house.finish());
    assert!(!marker.exists(), "the Station asked the remote for it");
    try_git(&ground.repo, &["log"], "");
    assert!(marker.exists(), "`git log` asks for it");
}

#[test]
fn a_checkpoint_in_place_is_refused_and_leaves_everything_alone() {
    let ground = Ground::new();
    let house = open(&ground.repo, Some(&ground.remote));
    let kept = ground.kept();
    for branch in [None, Some("main".to_owned())] {
        let refused = house.checkpoint(&CheckpointSpec {
            remote: text(&ground.remote),
            message: "wip".to_owned(),
            author_name: None,
            author_email: None,
            branch,
            fallback: None,
            files: None,
            exclude: None,
            max_bytes: None,
        });
        let why = refused.unwrap_err();
        assert!(why.contains("branch"), "{why}");
    }
    assert_eq!(ground.kept(), kept);
}

/// Work of every kind in `dir`: new, changed, deleted, renamed, binary, executable, a link, an
/// ignored file, staged or not.
pub(crate) fn work_of_every_kind(dir: &Path) {
    for name in ["changed.md", "deleted.md", "staged.md", "script.sh"] {
        fs::write(dir.join(name), format!("{name}\nsecond line\n")).unwrap();
    }
    fs::write(
        dir.join("before.md"),
        "a file long enough\nto be found again\n",
    )
    .unwrap();
    fs::write(dir.join("picture.bin"), [0_u8, 159, 146, 150, 0]).unwrap();
    fs::write(dir.join(".gitignore"), "*.log\nbuild/\n").unwrap();
    #[cfg(unix)]
    std::os::unix::fs::symlink("changed.md", dir.join("link")).unwrap();
    commit_all(dir, "every kind");
}

pub(crate) fn change_every_kind(dir: &Path) {
    fs::write(dir.join("changed.md"), "changed.md\nanother line\n").unwrap();
    fs::remove_file(dir.join("deleted.md")).unwrap();
    git(dir, &["mv", "before.md", "after.md"]);
    fs::write(dir.join("staged.md"), "staged\n").unwrap();
    git(dir, &["add", "staged.md"]);
    fs::write(dir.join("picture.bin"), [0_u8, 1, 2, 3, 255]).unwrap();
    fs::write(dir.join("new file.md"), "new\n").unwrap();
    fs::write(dir.join("noise.log"), "noise\n").unwrap();
    fs::create_dir_all(dir.join("build")).unwrap();
    fs::write(dir.join("build/out"), "out\n").unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(dir.join("script.sh"), fs::Permissions::from_mode(0o755)).unwrap();
        fs::remove_file(dir.join("link")).unwrap();
        std::os::unix::fs::symlink("staged.md", dir.join("link")).unwrap();
    }
}

/// Opens `source`, whose repository's top is `top`, does the work there and holds every answer to
/// what Git itself says in the checkout.
fn answers_as_git_does(what: &str, top: &Path, source: &Path) {
    work_of_every_kind(top);
    let house = open(source, None);
    assert_eq!(house.base, git(source, &["rev-parse", "HEAD"]).trim());
    assert_eq!(
        house.detached,
        !try_git(source, &["symbolic-ref", "--quiet", "HEAD"], "").0,
        "{what}"
    );
    fs::write(top.join("committed.md"), "committed\n").unwrap();
    commit_all(top, "work in place");
    change_every_kind(top);

    let mut diff = git(
        source,
        &["diff", "--no-ext-diff", "--no-textconv", &house.base],
    );
    // From a directory within the checkout, the new files in it.
    let new = git(source, &["ls-files", "--others", "--exclude-standard"]);
    assert_eq!(new.contains("new file.md"), source == top, "{what}: {new}");
    if !new.is_empty() {
        diff.push_str("\nNew files, not committed:\n");
        diff.push_str(&new);
    }
    for found in ["committed.md", "rename to after.md", "Binary files"] {
        assert!(diff.contains(found), "{what}, {found}: {diff}");
    }
    #[cfg(unix)]
    for found in ["new mode 100755", "+staged.md"] {
        assert!(diff.contains(found), "{what}, {found}: {diff}");
    }
    let seen = house.diff(1_000_000).unwrap();
    assert_eq!(seen.text, diff, "{what}");
    assert!(
        !diff.contains("noise"),
        "{what}: ignored files are not told"
    );

    let changes = house.changes().unwrap();
    assert_eq!(changes.len(), 1, "{what}");
    assert_eq!(changes[0].id, git(source, &["rev-parse", "HEAD"]).trim());
    let exports = house.exports().unwrap();
    assert!(exports.dirty && exports.unexported.len() == 1, "{what}");
    assert_eq!(exports.ignored, ["build", "noise.log"], "{what}");
    let report = house.finish().unwrap();
    assert!(report.kept && report.changes.len() == 1, "{what}");
}

#[test]
fn a_checkout_of_any_make_reads_in_place_as_git_reads_it() {
    let root = tempfile::tempdir().unwrap();
    let at = |name: &str| root.path().join(name);
    let made = |name: &str, more: &[&str]| {
        let repo = at(name);
        init(&repo, more);
        fs::write(repo.join("seed.md"), "seed\n").unwrap();
        commit_all(&repo, "seed");
        repo
    };
    let alone = |name: &str, more: &[&str], prepare: &[&[&str]]| {
        let repo = made(name, more);
        for args in prepare {
            git(&repo, args);
        }
        answers_as_git_does(name, &repo, &repo);
    };
    alone("plain", &[], &[]);
    alone(
        "packed",
        &[],
        &[&["pack-refs", "--all"], &["gc", "--quiet"]],
    );
    alone("detached", &[], &[&["checkout", "--quiet", "--detach"]]);
    alone("sha256", &["--object-format=sha256"], &[]);
    alone("reftable", &["--ref-format=reftable"], &[]);
    alone("split index", &[], &[&["update-index", "--split-index"]]);
    alone(
        "settings",
        &[],
        &[
            &["config", "core.quotePath", "false"],
            &["config", "diff.context", "1"],
            &["config", "diff.noprefix", "true"],
            &["config", "core.abbrev", "12"],
        ],
    );
    alone(
        "settings of an included file",
        &[],
        &[
            &["config", "diff.context", "2"],
            &["config", "include.path", "more"],
            &["config", "--file", ".git/more", "diff.noprefix", "true"],
            &["config", "--file", ".git/more", "diff.context", "1"],
        ],
    );
    alone(
        "settings of the worktree",
        &[],
        &[
            &["config", "extensions.worktreeConfig", "true"],
            &["config", "--worktree", "diff.mnemonicPrefix", "true"],
        ],
    );

    // A worktree of another repository: its `.git` is a file.
    for (name, more) in [
        ("linked", &[] as &[&str]),
        ("linked reftable", &["--ref-format=reftable"]),
    ] {
        let main = made(&format!("{name} main"), more);
        let linked = at(name);
        git(
            &main,
            &["worktree", "add", "--quiet", "-b", "side", &text(&linked)],
        );
        assert!(linked.join(".git").is_file());
        answers_as_git_does(name, &linked, &linked);
    }

    // A submodule, and a directory within a checkout.
    let outer = made("outer", &[]);
    let inner = made("inner", &[]);
    git(
        &outer,
        &[
            "-c",
            "protocol.file.allow=always",
            "submodule",
            "--quiet",
            "add",
            &text(&inner),
            "module",
        ],
    );
    let module = outer.join("module");
    assert!(module.join(".git").is_file());
    answers_as_git_does("submodule", &module, &module);

    let within = made("within", &[]);
    fs::create_dir_all(within.join("deep/er")).unwrap();
    fs::write(within.join("deep/er/seed.md"), "seed\n").unwrap();
    answers_as_git_does("a directory within", &within, &within.join("deep/er"));

    // A shallow clone ends where it says.
    let shallow = at("shallow");
    git(
        root.path(),
        &[
            "clone",
            "--quiet",
            "--depth=1",
            "--no-local",
            &text(&at("packed")),
            "shallow",
        ],
    );
    let house = open(&shallow, None);
    assert_eq!(house.changes().unwrap().len(), 0);
    assert!(house.diff(1000).unwrap().text.is_empty());
}

/// Line endings go by the checkout's own settings and attributes, as in its own Git.
#[test]
fn line_endings_in_place_follow_the_checkout() {
    let root = tempfile::tempdir().unwrap();
    let repo = root.path().join("repo");
    init(&repo, &[]);
    set(&repo, "core.autocrlf", "true");
    fs::write(repo.join("a.md"), "one\r\n").unwrap();
    commit_all(&repo, "lines");
    let house = open(&repo, None);
    fs::write(repo.join("a.md"), "one\r\ntwo\r\n").unwrap();
    let diff = house.diff(1000).unwrap().text;
    assert!(
        diff.contains("+two") && !diff.contains("-one") && !diff.contains('\r'),
        "{diff}"
    );
}

/// Git reads a file again when it changed in the tick its index was written in, which it tells by
/// the index's own time.
#[test]
fn a_file_changed_as_the_index_was_written_is_seen() {
    let root = tempfile::tempdir().unwrap();
    let repo = root.path().join("repo");
    init(&repo, &[]);
    set(&repo, "core.trustctime", "false");
    set(&repo, "core.checkStat", "minimal");
    let file = repo.join("a.md");
    let tick = std::time::SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(1_700_000_000);
    let write = |path: &Path, text: &str| {
        fs::write(path, text).unwrap();
        let file = fs::OpenOptions::new().write(true).open(path).unwrap();
        file.set_modified(tick).unwrap();
    };
    write(&file, "one\n");
    commit_all(&repo, "one");
    let house = open(&repo, None);
    let index = fs::OpenOptions::new()
        .write(true)
        .open(repo.join(".git/index"))
        .unwrap();
    index.set_modified(tick).unwrap();
    write(&file, "two\n");
    let diff = house.diff(1000).unwrap().text;
    assert!(diff.contains("+two"), "{diff:?}");
}

/// A `HEAD` that leads out of the refs is not followed, and nothing is written where it points.
#[test]
fn a_head_that_names_no_ref_is_refused() {
    let ground = Ground::new();
    let house = open(&ground.repo, None);
    let head = ground.repo.join(".git/HEAD");
    for bad in [
        "ref: refs/heads/../../config",
        "ref: ../outside",
        "ref: refs\\heads\\main",
        "ref: /etc/passwd",
        "hunter2",
    ] {
        fs::write(&head, format!("{bad}\n")).unwrap();
        let why = house.changes().unwrap_err();
        assert!(!why.contains("hunter2"), "{why}");
    }
    // Refs that name one another without end.
    fs::write(&head, "ref: refs/heads/a\n").unwrap();
    for (from, to) in [("a", "b"), ("b", "a")] {
        fs::write(
            ground.repo.join(".git/refs/heads").join(from),
            format!("ref: refs/heads/{to}\n"),
        )
        .unwrap();
    }
    assert!(house.changes().is_err());
}

/// A pipe where Git keeps a file would hold whoever opens it until somebody writes.
#[cfg(unix)]
#[test]
fn a_pipe_in_the_git_directory_holds_nobody() {
    let ground = Ground::new();
    let house = open(&ground.repo, None);
    for name in ["index", "packed-refs", "HEAD"] {
        let path = ground.repo.join(".git").join(name);
        let _ = fs::remove_file(&path);
        assert!(
            Command::new("mkfifo")
                .arg(&path)
                .status()
                .unwrap()
                .success()
        );
        let why = house.changes().unwrap_err();
        assert!(why.contains("not a regular file"), "{name}: {why}");
        fs::remove_file(&path).unwrap();
    }
}

#[test]
fn a_checkout_with_a_format_unknown_here_is_refused() {
    for (key, value) in [
        ("extensions.somethingNew", "true"),
        ("extensions.refStorage", "elsewhere"),
        ("core.repositoryFormatVersion", "2"),
    ] {
        let ground = Ground::new();
        set(&ground.repo, key, value);
        let why = Worktree::open(&spec(&ground.repo, None), Runner::default()).unwrap_err();
        assert!(why.contains("config"), "{key}: {why}");
    }
}

/// A repository above the checkout is not read when the checkout's own is gone.
#[test]
fn a_checkout_whose_git_directory_went_is_not_looked_for_above() {
    let root = tempfile::tempdir().unwrap();
    init(root.path(), &[]);
    fs::write(root.path().join("above.md"), "above\n").unwrap();
    git(root.path(), &["add", "above.md"]);
    git(root.path(), &["commit", "--quiet", "-m", "above"]);
    let repo = root.path().join("repo");
    init(&repo, &[]);
    fs::write(repo.join("a.md"), "a\n").unwrap();
    commit_all(&repo, "a");
    let house = open(&repo, None);
    fs::rename(repo.join(".git"), root.path().join("gone")).unwrap();
    let why = house.diff(1000).unwrap_err();
    assert!(why.contains("not a Git checkout"), "{why}");
    let bare = root.path().join("bare");
    init(&bare, &["--bare"]);
    assert!(Worktree::open(&spec(&bare, None), Runner::default()).is_err());
}

/// Git LFS as `git lfs install --local` sets it up shows a change as its pointer, stores nothing
/// in the checkout, and starts none of the extensions the checkout's configuration names. Without
/// Git LFS on this machine there is nothing to look at, which the test says.
#[test]
fn git_lfs_in_place_shows_pointers_and_runs_no_extension() {
    let root = tempfile::tempdir().unwrap();
    let repo = root.path().join("repo");
    init(&repo, &[]);
    if !try_git(&repo, &["lfs", "version"], "").0 {
        println!("skipped: no Git LFS on this machine");
        return;
    }
    git(&repo, &["lfs", "install", "--local", "--skip-repo"]);
    fs::write(repo.join(".gitattributes"), "*.bin filter=lfs -text\n").unwrap();
    fs::write(repo.join("a.bin"), "payload").unwrap();
    commit_all(&repo, "large");
    let house = open(&repo, None);
    assert!(house.diff(1000).unwrap().text.is_empty());
    fs::write(repo.join("a.bin"), "another payload").unwrap();
    let stored = || {
        let mut files = Vec::new();
        let mut left = vec![repo.join(".git/lfs/objects")];
        while let Some(dir) = left.pop() {
            for entry in fs::read_dir(dir).into_iter().flatten().flatten() {
                left.push(entry.path());
                files.push(entry.path());
            }
        }
        files.sort();
        files
    };
    let before = stored();
    let marker = root.path().join("ran");
    // Git LFS splits an extension's command at its spaces, so it is a file, which Windows starts
    // only by its shell.
    hook(
        root.path(),
        "extension",
        &format!("touch '{}'\ncat", text(&marker)),
    );
    let extension = format!("sh {}", text(&root.path().join("extension")));
    for key in ["clean", "smudge"] {
        set(&repo, &format!("lfs.extension.planted.{key}"), &extension);
    }
    set(&repo, "lfs.extension.planted.priority", "0");
    let diff = house.diff(1000).unwrap().text;
    assert!(
        diff.contains("+oid sha256:") && !diff.contains("payload"),
        "{diff}"
    );
    assert!(!marker.exists(), "an extension of the checkout's ran");
    assert_eq!(stored(), before);
    git(&repo, &["diff"]);
    assert!(marker.exists(), "`git diff` runs the extension");
}

/// A safe house in place at `repo` with bounds of its own.
fn bounded(repo: &Path, carry_bytes: u64, output_bytes: u64) -> Worktree {
    let run = Runner {
        carry_bytes,
        output_bytes,
        ..Runner::default()
    };
    Worktree::open(&spec(repo, None), run).unwrap()
}

/// Makes `path` hold `bytes`, of which nothing is written.
fn stretch(path: &Path, bytes: u64) {
    let file = fs::OpenOptions::new()
        .create(true)
        .write(true)
        .truncate(false)
        .open(path)
        .unwrap();
    file.set_len(bytes).unwrap();
}

/// A Run can make a file as long as it likes at no cost: it is refused by its length, by name,
/// and what is in the checkout stays.
#[test]
fn a_file_past_the_bound_is_refused_and_the_work_stays() {
    const MOST: u64 = 1024 * 1024;
    for name in [
        "index",
        "packed-refs",
        "shallow",
        "config",
        "info/exclude",
        "sharedindex.0",
    ] {
        let ground = Ground::new();
        let house = bounded(&ground.repo, MOST, crate::OUTPUT_BYTES);
        house.diff(1000).unwrap();
        let path = ground.repo.join(".git").join(name);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        stretch(&path, 2 * MOST);
        let why = house.diff(1000).unwrap_err();
        assert!(
            why.contains(path.file_name().unwrap().to_str().unwrap())
                && why.contains("carry_bytes"),
            "{name}: {why}"
        );
        assert!(house.finish().is_err());
        assert_eq!(
            fs::read_to_string(ground.repo.join("loose.txt")).unwrap(),
            "loose\n"
        );
        assert_eq!(fs::metadata(&path).unwrap().len(), 2 * MOST);
    }
}

/// Files that each fit are refused once they are too much together.
#[test]
fn what_is_read_for_one_command_is_bounded_as_a_whole() {
    let ground = Ground::new();
    let logs = ground.repo.join(".git/logs/refs/heads");
    for number in 0..8 {
        stretch(&logs.join(format!("log-{number}")), 256 * 1024);
    }
    let run = Runner {
        carry_bytes: 1024 * 1024,
        ..Runner::default()
    };
    let place = Place::open(&ground.repo, &ground.repo, run).unwrap();
    let why = place.with_history().err().unwrap();
    assert!(why.contains("carry_bytes"), "{why}");
}

/// A list of refs is one name a line: one line as long as the file is not held in memory.
#[test]
fn a_line_of_a_list_is_read_for_as_long_as_a_name_is() {
    let ground = Ground::new();
    let house = bounded(&ground.repo, crate::CARRY_BYTES, crate::OUTPUT_BYTES);
    let commit = git(&ground.repo, &["rev-parse", "HEAD"]);
    for name in ["packed-refs", "shallow"] {
        let path = ground.repo.join(".git").join(name);
        let long = format!("{} refs/tags/{}\n", commit.trim(), "a".repeat(70_000));
        fs::write(&path, format!("# pack-refs with: peeled \n{long}")).unwrap();
        if name == "shallow" {
            fs::write(&path, format!("{}\n{long}", commit.trim())).unwrap();
        }
        let why = house.diff(1000).unwrap_err();
        assert!(
            why.contains(name) && why.contains("line 2 is too long"),
            "{name}: {why}"
        );
        fs::remove_file(&path).unwrap();
    }
    let path = ground.repo.join(".git/packed-refs");
    let short = format!("{} refs/tags/{}\n", commit.trim(), "a".repeat(200));
    fs::write(&path, short).unwrap();
    house.diff(1000).unwrap();
}

/// Entries that are read over count too: a directory full of them ends with the time.
#[test]
fn a_directory_is_walked_within_the_time_of_a_command() {
    let root = tempfile::tempdir().unwrap();
    let repo = root.path().join("repo");
    init(&repo, &[]);
    fs::write(repo.join("a.md"), "a\n").unwrap();
    commit_all(&repo, "a");
    // No name of a ref, so nothing but the walk takes time for it.
    fs::write(repo.join(".git/refs/heads/a.lock"), "").unwrap();
    let place = || Place::open(&repo, &repo, Runner::default()).unwrap();
    place().with_refs().unwrap();
    let why = place().out_of_time().with_refs().err().unwrap();
    assert!(
        why.contains("git_timeout_ms") && why.contains("refs"),
        "{why}"
    );
}

#[test]
fn a_file_is_read_within_the_time_of_a_command() {
    let root = tempfile::tempdir().unwrap();
    let from = root.path().join("from");
    fs::write(&from, "text").unwrap();
    let run = Runner {
        timeout: Duration::ZERO,
        ..Runner::default()
    };
    let why = Allowance::of(&run)
        .carry(root.path(), &from, &root.path().join("to"))
        .unwrap_err();
    assert!(why.contains("git_timeout_ms"), "{why}");
}

/// What a command prints is held in memory: past the bound a diff is cut and a list is refused.
#[test]
fn what_a_command_prints_is_bounded() {
    let root = tempfile::tempdir().unwrap();
    let repo = root.path().join("repo");
    init(&repo, &[]);
    fs::write(repo.join("a.md"), "a\n").unwrap();
    commit_all(&repo, "a");
    let house = bounded(&repo, crate::CARRY_BYTES, 4096);
    fs::write(repo.join("a.md"), "a line of the work\n".repeat(100_000)).unwrap();
    let diff = house.diff(1_000_000).unwrap();
    assert!(diff.cut && diff.text.len() <= 4096, "{}", diff.text.len());
    assert!(diff.text.contains("+a line of the work"));
    let small = house.diff(100).unwrap();
    assert!(small.cut && small.text.len() <= 100);
    commit_all(&repo, &"a word of the message ".repeat(1000));
    let why = house.changes().unwrap_err();
    assert!(why.contains("output_bytes"), "{why}");
}

/// `.gitattributes` is the Run's to write: a huge one, or one that is no file, holds nobody.
#[test]
fn an_attributes_file_past_the_bound_leaves_the_large_files_unknown() {
    let ground = Ground::new();
    let house = bounded(&ground.repo, 1024 * 1024, crate::OUTPUT_BYTES);
    let path = ground.repo.join(".gitattributes");
    fs::write(&path, "*.bin filter=lfs\n").unwrap();
    assert_eq!(house.names_large_files(), Ok(true));
    stretch(&path, 2 * 1024 * 1024);
    let unexported = house.exports().unwrap().unexported;
    assert!(
        unexported.iter().any(|line| line.contains("carry_bytes")),
        "{unexported:?}"
    );
    #[cfg(unix)]
    {
        fs::remove_file(&path).unwrap();
        std::os::unix::fs::symlink("/dev/zero", &path).unwrap();
        assert_eq!(house.names_large_files(), Ok(false), "Git reads no link");
        fs::remove_file(&path).unwrap();
        assert!(
            Command::new("mkfifo")
                .arg(&path)
                .status()
                .unwrap()
                .success()
        );
        let why = house.names_large_files().unwrap_err();
        assert!(why.contains("not a regular file"), "{why}");
    }
}

/// A file the configuration includes is read as the configuration is.
#[test]
fn an_included_file_past_the_bound_is_refused() {
    let ground = Ground::new();
    let house = bounded(&ground.repo, 1024 * 1024, crate::OUTPUT_BYTES);
    set(&ground.repo, "include.path", "more");
    house
        .diff(1000)
        .expect("Git passes over one that is not there");
    let more = ground.repo.join(".git/more");
    stretch(&more, 2 * 1024 * 1024);
    let why = house.diff(1000).unwrap_err();
    assert!(why.contains("more") && why.contains("carry_bytes"), "{why}");
    fs::write(&more, "[include]\n\tpath = more\n").unwrap();
    let why = house.diff(1000).unwrap_err();
    assert!(why.contains("include one another"), "{why}");
}
