// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! A worktree copy and a clone: nothing they, their repository or a submodule name is started by
//! what the Station reads or writes there, whenever it was written, and what a person finds is
//! what Git itself would have left.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use ai6::directorates::q::safehouse::{
    CheckpointSpec, SafeHouseCheckpoint, SafeHouseClone, SafeHouseReport, SafeHouseSpec,
};

use crate::carry::Held;
use crate::place_tests::{
    ACT, Ground, PLANTS, Plant, STOP, change_every_kind, commit_all, git, hook, init, set, text,
    try_git, work_of_every_kind,
};
use crate::worktree::{Runner, Worktree};

fn spec(source: &Path, state: &Path, mission: &str, address: Option<&Path>) -> SafeHouseSpec {
    SafeHouseSpec {
        operation_id: "G".to_owned(),
        mission_id: mission.to_owned(),
        title: "Work in a copy".to_owned(),
        source: source.to_string_lossy().into_owned(),
        base: "HEAD".to_owned(),
        branch: "{id}".to_owned(),
        isolate: true,
        state_root: state.to_string_lossy().into_owned(),
        reopen: None,
        checkpoint: None,
        trial: None,
        clone: None,
        repository: address.map(text),
        allow_rewritten_base: false,
    }
}

fn clone_spec(source: &Path, path: &Path) -> SafeHouseSpec {
    SafeHouseSpec {
        base: "main".to_owned(),
        branch: "main".to_owned(),
        clone: Some(SafeHouseClone {
            path: path.to_string_lossy().into_owned(),
            create_source: false,
            git_dir: None,
            depth: None,
            timeout_secs: None,
            max_bytes: None,
        }),
        ..spec(source, path, "clone", None)
    }
}

fn open(spec: &SafeHouseSpec) -> Worktree {
    Worktree::open(spec, Runner::default()).unwrap()
}

fn saving(remote: &str, branch: Option<&str>) -> CheckpointSpec {
    CheckpointSpec {
        remote: remote.to_owned(),
        message: "saved".to_owned(),
        author_name: Some("Eve".to_owned()),
        author_email: Some("eve@example.invalid".to_owned()),
        branch: branch.map(str::to_owned),
        fallback: branch.map(|_| "aside".to_owned()),
        files: None,
        exclude: None,
        max_bytes: None,
    }
}

/// Whether this Git can `args`, which an older one does not know.
fn knows(repo: &Path, args: &[&str]) -> bool {
    try_git(repo, args, "").0
}

/// Whether this Git starts hooks a configuration names, as it does from 2.54 on.
fn hooks_are_named() -> bool {
    let version = git(Path::new("."), &["version"]);
    let mut numbers = version
        .trim_start_matches("git version ")
        .split('.')
        .map_while(|number| number.parse::<u32>().ok());
    (numbers.next(), numbers.next()) >= (Some(2), Some(54))
}

/// Commits in `dir` with a signature, which `log.showSignature` has Git look at.
fn commit_signed(dir: &Path, message: &str) {
    let (tree, parent) = (git(dir, &["write-tree"]), git(dir, &["rev-parse", "HEAD"]));
    let who = "AI6 Tests <ai6@example.invalid> 1700000000 +0000";
    let commit = format!(
        "tree {}\nparent {}\nauthor {who}\ncommitter {who}\n\
         gpgsig -----BEGIN PGP SIGNATURE-----\n \n iQ==\n -----END PGP SIGNATURE-----\n\n{message}\n",
        tree.trim(),
        parent.trim()
    );
    let (_, commit) = try_git(
        dir,
        &["hash-object", "-t", "commit", "-w", "--stdin"],
        &commit,
    );
    git(dir, &["update-ref", "HEAD", commit.trim()]);
}

/// Programs a writing command of Git starts, beside [`PLANTS`]. One this Git does not know of
/// starts nothing for a person either, which is told and not held against it.
const WRITING: [Plant; 9] = [
    Plant {
        name: "a hook named in the configuration: reference-transaction",
        write: |repo, _, line| {
            set(repo, "hook.planted.event", "reference-transaction");
            set(repo, "hook.planted.command", &format!("{line} #"));
        },
        starts: Some((&["update-ref", "refs/heads/control", "HEAD"], "")),
    },
    Plant {
        name: "a hook named in the configuration: post-index-change",
        write: |repo, _, line| {
            set(repo, "hook.planted.event", "post-index-change");
            set(repo, "hook.planted.command", &format!("{line} #"));
        },
        starts: Some((&["add", "--all"], "")),
    },
    Plant {
        name: "a hook named in the configuration: post-checkout",
        write: |repo, _, line| {
            set(repo, "hook.planted.event", "post-checkout");
            set(repo, "hook.planted.command", &format!("{line} #"));
        },
        starts: Some((&["checkout", "--detach"], "")),
    },
    Plant {
        name: "a merge driver",
        write: |repo, _, line| {
            set(repo, "merge.planted.driver", &format!("{line}; false"));
        },
        starts: None,
    },
    Plant {
        name: "gc.recentObjectsHook",
        write: |repo, _, line| {
            // One no ref has: whether it may go is what the hook is asked.
            try_git(repo, &["hash-object", "-w", "--stdin"], "nobody's\n");
            set(repo, "gc.auto", "1");
            set(repo, "gc.autoDetach", "false");
            set(repo, "gc.recentObjectsHook", &format!("{line} #"));
        },
        starts: Some((&["prune", "--expire=now"], "")),
    },
    Plant {
        name: "gpg.program for a commit",
        write: |repo, beside, line| {
            hook(beside, "gpg-signing", line);
            set(repo, "commit.gpgSign", "true");
            set(repo, "user.signingKey", "planted");
            set(repo, "gpg.program", &text(&beside.join("gpg-signing")));
        },
        starts: Some((&["commit", "--allow-empty", "-m", "control"], "")),
    },
    Plant {
        name: "remote.origin.receivepack",
        write: |repo, _, line| {
            set(
                repo,
                "remote.origin.receivepack",
                &format!("{line}; git-receive-pack"),
            );
        },
        starts: Some((&["push", "origin", "HEAD:refs/heads/control"], "")),
    },
    Plant {
        name: "the hooks of a checkout, a commit, a rebase and a push",
        write: |repo, beside, line| {
            let hooks = beside.join("writing");
            for name in [
                "post-checkout",
                "pre-commit",
                "commit-msg",
                "post-commit",
                "pre-rebase",
                "post-rewrite",
                "pre-push",
                "reference-transaction",
            ] {
                hook(&hooks, name, line);
            }
            set(repo, "core.hooksPath", &text(&hooks));
        },
        starts: Some((&["update-ref", "refs/heads/control", "HEAD"], "")),
    },
    Plant {
        name: "a submodule's hook named in the configuration",
        write: |repo, _, line| {
            let sub = repo.join("sub");
            set(&sub, "hook.planted.event", "post-index-change");
            set(&sub, "hook.planted.command", &format!("{line} #"));
        },
        starts: None,
    },
];

fn plants() -> impl Iterator<Item = &'static Plant> {
    PLANTS.iter().chain(&WRITING)
}

/// Gives `dir`, a copy or a clone, the submodule it lists, with a change of its own.
fn check_submodule_out(ground: &Ground, dir: &Path) {
    let sub = dir.join("sub");
    let _ = fs::remove_dir(&sub);
    git(
        ground.root.path(),
        &[
            "clone",
            "--quiet",
            &text(&ground.repo.join("sub")),
            &text(&sub),
        ],
    );
    // Of the same length: Git reads the file, through its filter, to tell that it changed.
    fs::write(sub.join("inner.txt"), "other\n").unwrap();
}

/// Work in `dir` as a Run leaves it: a signed commit, then what is staged, changed and new.
fn work(ground: &Ground, dir: &Path) {
    fs::write(dir.join("done.txt"), "done\n").unwrap();
    git(dir, &["add", "done.txt"]);
    commit_signed(dir, "signed work");
    check_submodule_out(ground, dir);
    fs::write(dir.join("staged.txt"), "staged\n").unwrap();
    git(dir, &["add", "staged.txt"]);
    let many = fs::read_to_string(dir.join("many.txt")).unwrap();
    fs::write(dir.join("many.txt"), many.replace("line 20\n", "ours\n")).unwrap();
    fs::write(dir.join("loose.txt"), "loose\n").unwrap();
}

fn ground() -> Ground {
    let ground = Ground::new();
    // A file two sides can change apart, on the remote's branch too.
    let lines: String = (1..=20).map(|line| format!("line {line}\n")).collect();
    fs::write(ground.repo.join("many.txt"), lines).unwrap();
    git(&ground.repo, &["add", "many.txt"]);
    git(&ground.repo, &["commit", "--quiet", "-m", "many"]);
    git(
        &ground.repo,
        &["push", "--quiet", "origin", "HEAD:refs/heads/main"],
    );
    ground
}

/// The remote's `main` moves on, in a file the work changes elsewhere.
fn move_remote_on(ground: &Ground) {
    let theirs = ground.at("theirs");
    git(&theirs, &["fetch", "--quiet", "origin"]);
    git(
        &theirs,
        &["checkout", "--quiet", "-B", "main", "origin/main"],
    );
    let many = fs::read_to_string(theirs.join("many.txt")).unwrap();
    fs::write(
        theirs.join("many.txt"),
        many.replace("line 1\n", "theirs\n"),
    )
    .unwrap();
    git(&theirs, &["commit", "--quiet", "-am", "theirs"]);
    git(&theirs, &["push", "--quiet", "origin", "main"]);
}

/// What a commit holds, with who made it.
fn commit_of(repo: &Path, revision: &str) -> String {
    let format = "--format=%an <%ae> %cn <%ce>%n%B";
    git(repo, &["ls-tree", "-r", revision]) + &git(repo, &["log", "-1", format, revision])
}

/// A safe house with work in it, and what is asked of it.
trait Kind {
    /// Everything the Station does with it, and what a person is then told and finds.
    fn everything(&self) -> Vec<String>;
    /// Its working tree, which holds the submodule.
    fn dir(&self) -> &Path;
    /// The checkout or clone whose configuration it goes by.
    fn repo(&self) -> &Path;
    fn ground(&self) -> &Ground;
}

struct Copied {
    ground: Ground,
    house: Worktree,
}

impl Copied {
    fn new() -> Self {
        let ground = ground();
        let state = ground.at("state");
        let house = open(&spec(&ground.repo, &state, "work", Some(&ground.remote)));
        work(&ground, &house.path);
        Self { ground, house }
    }
}

impl Kind for Copied {
    fn everything(&self) -> Vec<String> {
        let Self { ground, house } = self;
        let mut again = spec(
            &ground.repo,
            &ground.at("state"),
            "work",
            Some(&ground.remote),
        );
        again.reopen = Some(SafeHouseReport {
            path: text(&house.path),
            branch: house.branch.clone(),
            base: Some(house.base.clone()),
            kept: true,
            changes: Vec::new(),
        });
        let house = open(&again);
        let mut seen = vec![
            house.diff(1_000_000).unwrap().text,
            format!("{:?}", house.changes().unwrap()),
            format!("{:?}", house.exports().unwrap()),
        ];
        let saved = house.checkpoint(&saving(&text(&ground.remote), None));
        seen.push(commit_of(&ground.remote, &saved.unwrap().commit));
        seen.push(format!("{:?}", house.finish().unwrap()));
        // Another Mission's copy is made, one that is gone is forgotten, and both go.
        let state = ground.at("state");
        for (mission, vanished) in [("next", false), ("gone", true), ("gone", false)] {
            let next = open(&spec(&ground.repo, &state, mission, Some(&ground.remote)));
            seen.push(fs::read_to_string(next.path.join("many.txt")).unwrap());
            if vanished {
                fs::remove_dir_all(&next.path).unwrap();
            } else if mission == "next" {
                assert!(!next.finish().unwrap().kept);
            } else {
                next.discard().unwrap();
            }
        }
        seen.push(git(&ground.repo, &["for-each-ref", "refs/heads"]));
        seen
    }

    fn dir(&self) -> &Path {
        &self.house.path
    }

    fn repo(&self) -> &Path {
        &self.ground.repo
    }

    fn ground(&self) -> &Ground {
        &self.ground
    }
}

struct Cloned {
    ground: Ground,
    house: Worktree,
}

impl Cloned {
    fn new() -> Self {
        let ground = ground();
        let house = open(&clone_spec(&ground.remote, &ground.at("clone")));
        work(&ground, &house.path);
        move_remote_on(&ground);
        Self { ground, house }
    }
}

impl Kind for Cloned {
    fn everything(&self) -> Vec<String> {
        let Self { ground, house } = self;
        let mut seen = vec![
            house.diff(1_000_000).unwrap().text,
            format!("{:?}", house.changes().unwrap()),
            format!("{:?}", house.exports().unwrap()),
        ];
        // The remote moved on: the save is replayed on it.
        let saved = house.checkpoint(&saving("origin", Some("main"))).unwrap();
        assert_eq!(saved.branch, "main");
        seen.push(commit_of(&ground.remote, "refs/heads/main"));
        let many = git(&ground.remote, &["show", "refs/heads/main:many.txt"]);
        assert!(
            many.contains("theirs\n") && many.contains("ours\n"),
            "{many}"
        );
        seen.push(format!("{:?}", house.finish().unwrap().kept));
        seen
    }

    fn dir(&self) -> &Path {
        &self.house.path
    }

    fn repo(&self) -> &Path {
        &self.house.path
    }

    fn ground(&self) -> &Ground {
        &self.ground
    }
}

/// Commit IDs hold the time, and each ground has a directory of its own (`root`), so both are left
/// out of what is compared.
fn without_ids(seen: &[String], root: &Path) -> Vec<String> {
    seen.iter()
        .map(|text| text.replace(root.file_name().unwrap().to_str().unwrap(), "ROOT"))
        .map(|text| {
            text.split_inclusive(|c: char| !c.is_ascii_hexdigit())
                .map(|word| {
                    let id = word.trim_end_matches(|c: char| !c.is_ascii_hexdigit());
                    if id.len() >= 7 {
                        word.replacen(id, "ID", 1)
                    } else {
                        word.to_owned()
                    }
                })
                .collect()
        })
        .collect()
}

#[test]
fn a_commit_id_without_a_digit_is_left_out_too() {
    let seen = ["cfdefaa signed work".to_owned()];
    assert_eq!(without_ids(&seen, Path::new("/root")), ["ID signed work"]);
}

/// Plants `plant` in a safe house `new` makes, before the Station looks or, when `late`, as each of
/// its commands starts, and answers whether the Station started it.
fn started<K: Kind>(new: fn() -> K, plant: &Plant, late: bool, expected: &[String]) -> bool {
    let kind = new();
    let marker = kind.ground().at("ran");
    let line = format!("touch '{}'", text(&marker));
    let beside = kind.ground().at("beside");
    fs::create_dir_all(&beside).unwrap();
    // A submodule's is planted where it is checked out, the others in the repository.
    let of = if plant.name.starts_with("a submodule's") {
        kind.dir().to_owned()
    } else {
        kind.repo().to_owned()
    };
    if late {
        let (of, beside, line, write) = (of.clone(), beside.clone(), line.clone(), plant.write);
        let configs = [kind.repo().join(".git"), kind.dir().join("sub/.git")].map(|dir| {
            let file = dir.join("config");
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
                write(&of, &beside, &line);
            }
        })));
    } else {
        (plant.write)(&of, &beside, &line);
    }
    let seen = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| kind.everything()));
    ACT.set(None);
    if marker.exists() {
        return true;
    }
    let seen = seen.unwrap_or_else(|_| panic!("{}: the Station's work failed", plant.name));
    assert_eq!(
        without_ids(&seen, kind.ground().root.path()),
        expected,
        "{}: a person finds the same",
        plant.name
    );
    // The Run's own Git goes by the configuration, so what was planted is a program that runs.
    (plant.write)(&of, &beside, &line);
    assert!(!marker.exists(), "{}: nothing here starts it", plant.name);
    if let Some((args, input)) = plant.starts {
        fs::write(kind.dir().join("many.txt"), "changed\n").unwrap();
        try_git(kind.dir(), args, input);
        if !plant.name.contains("named in the configuration") || hooks_are_named() {
            assert!(marker.exists(), "{}: `git {args:?}` runs it", plant.name);
        } else {
            println!("skipped: this Git has no {}", plant.name);
        }
    }
    false
}

/// [`started`] for every plant, some at a time.
fn nothing_planted_runs<K: Kind>(new: fn() -> K, late: bool) {
    let expected = new();
    let expected = without_ids(&expected.everything(), expected.ground().root.path());
    let plants: Vec<&Plant> = plants().collect();
    let ran: Vec<&str> = std::thread::scope(|scope| {
        let hands: Vec<_> = (0..4)
            .map(|hand| {
                let (plants, expected) = (&plants, &expected);
                scope.spawn(move || {
                    plants
                        .iter()
                        .skip(hand)
                        .step_by(4)
                        .filter(|plant| started(new, plant, late, expected))
                        .map(|plant| plant.name)
                        .collect::<Vec<_>>()
                })
            })
            .collect();
        hands
            .into_iter()
            .flat_map(|hand| hand.join().unwrap())
            .collect()
    });
    assert!(ran.is_empty(), "the Station started: {ran:?}");
}

#[test]
fn nothing_a_copy_names_runs() {
    nothing_planted_runs(Copied::new, false);
}

#[test]
fn nothing_written_as_a_command_on_a_copy_starts_runs() {
    nothing_planted_runs(Copied::new, true);
}

#[test]
fn nothing_a_clone_names_runs() {
    nothing_planted_runs(Cloned::new, false);
}

#[test]
fn nothing_written_as_a_command_on_a_clone_starts_runs() {
    nothing_planted_runs(Cloned::new, true);
}

/// A trial's clone is made from a checkout Runs write.
#[test]
fn nothing_a_checkout_names_runs_when_a_trial_clones_it() {
    for plant in plants() {
        let ground = ground();
        let marker = ground.at("ran");
        let beside = ground.at("beside");
        fs::create_dir_all(&beside).unwrap();
        (plant.write)(&ground.repo, &beside, &format!("touch '{}'", text(&marker)));
        let mut spec = clone_spec(&ground.repo, &ground.at("trial"));
        spec.trial = Some(true);
        spec.base = git(&ground.repo, &["rev-parse", "HEAD"]).trim().to_owned();
        if marker.exists() {
            fs::remove_file(&marker).unwrap();
        }
        let house = open(&spec);
        assert_eq!(house.base, spec.base);
        assert!(house.path.join("many.txt").exists());
        assert!(!marker.exists(), "{} ran", plant.name);
        assert_eq!(git(&house.path, &["remote"]), "", "{}", plant.name);
    }
}

/// A partial clone lacks what nobody asked for yet. It is fetched at the address the Station keeps,
/// never where the checkout's configuration says; with no address it is said to be missing.
#[test]
fn a_missing_object_is_asked_of_the_stations_address_alone() {
    let ground = ground();
    for (key, value) in [
        ("uploadpack.allowFilter", "true"),
        ("uploadpack.allowAnySHA1InWant", "true"),
    ] {
        set(&ground.remote, key, value);
    }
    let address = format!("file://{}", text(&ground.remote));
    let marker = ground.at("ran");
    for (name, asked) in [("alone", None), ("asked", Some(address.clone()))] {
        let partial = ground.at(name);
        git(
            ground.root.path(),
            &[
                "clone",
                "--quiet",
                "--branch=main",
                "--no-checkout",
                "--filter=blob:none",
                &address,
                name,
            ],
        );
        let planted = "ssh://planted.invalid/x";
        set(&partial, "remote.origin.url", planted);
        let line = format!("touch '{}' #", text(&marker));
        set(&partial, "core.sshCommand", &line);
        let mut spec = spec(&partial, &ground.at("state"), name, None);
        spec.repository = asked.clone();
        let opened = Worktree::open(&spec, Runner::default());
        assert!(!marker.exists(), "{name}: the checkout's command ran");
        if asked.is_some() {
            let house = opened.unwrap();
            let many = fs::read_to_string(house.path.join("many.txt")).unwrap();
            assert!(many.starts_with("line 1\n"));
            fs::write(house.path.join("many.txt"), "changed\n").unwrap();
            assert!(house.diff(10_000).unwrap().text.contains("+changed"));
            house.checkpoint(&saving(&address, None)).unwrap();
        } else {
            let why = opened.unwrap_err();
            assert!(why.contains("worktree failed"), "{why}");
            assert!(!git(&partial, &["branch"]).contains(name));
            assert_eq!(git(&partial, &["worktree", "list"]).lines().count(), 1);
        }
        assert!(!marker.exists(), "{name}: the checkout's command ran");
    }
    let checkout = ["checkout", "--quiet", "--force", "main"];
    try_git(&ground.at("alone"), &checkout, "");
    assert!(marker.exists(), "the Run's own Git asks where it says");
}

/// Every file name below `dir`.
fn files_below(dir: &Path) -> Vec<PathBuf> {
    let (mut files, mut left) = (Vec::new(), vec![dir.to_owned()]);
    while let Some(dir) = left.pop() {
        for entry in fs::read_dir(dir).into_iter().flatten().flatten() {
            let path = entry.path();
            if entry.file_type().is_ok_and(|kind| kind.is_dir()) {
                left.push(path);
            } else {
                files.push(path);
            }
        }
    }
    files
}

fn locks(git_dir: &Path) -> Vec<PathBuf> {
    files_below(git_dir)
        .into_iter()
        .filter(|file| {
            file.extension().is_some_and(|kind| kind == "lock")
                || file.file_name().is_some_and(|name| name == "locked")
        })
        .collect()
}

/// Makes a copy, saves it and removes it with each command stopped in its turn: no lock, no branch
/// and no half-made copy is left, and the same is done after.
#[test]
fn a_command_on_a_copy_stopped_halfway_leaves_nothing_behind() {
    let root = tempfile::tempdir().unwrap();
    let (repo, remote) = (root.path().join("repo"), root.path().join("remote.git"));
    init(&repo, &[]);
    fs::write(repo.join("a.md"), "a\n").unwrap();
    commit_all(&repo, "a");
    init(&remote, &["--bare"]);
    git(&repo, &["push", "--quiet", &text(&remote), "main"]);
    let dot = repo.join(".git");
    let spec = spec(&repo, &root.path().join("state"), "work", Some(&remote));
    let refs = || git(&repo, &["for-each-ref"]);
    let before = refs();
    let stopping = |at: usize, act: &dyn Fn() -> bool| -> bool {
        STOP.set(Some(at));
        let done = act();
        let stopped = STOP.take().is_none();
        assert!(locks(&dot).is_empty(), "command {at}: {:?}", locks(&dot));
        // Past the last command there was none to stop.
        assert!(stopped || done, "command {at}");
        stopped
    };
    let made = |at| {
        stopping(at, &|| {
            let opened = Worktree::open(&spec, Runner::default());
            STOP.with(|stop| stop.set(stop.get()));
            if let Ok(house) = &opened {
                let left = STOP.take();
                house.discard().unwrap();
                STOP.set(left);
            }
            assert_eq!(refs(), before, "command {at}");
            assert_eq!(git(&repo, &["worktree", "list"]).lines().count(), 1);
            opened.is_ok()
        })
    };
    let commands = (0..).take_while(|at| made(*at)).count();
    assert!(commands > 5, "{commands} commands were stopped");

    let house = open(&spec);
    fs::write(house.path.join("b.md"), "b\n").unwrap();
    let with = refs();
    let index = fs::read(house.admin.as_ref().unwrap().join("index")).unwrap();
    let saved = |at| {
        stopping(at, &|| {
            let saved = house.checkpoint(&saving(&text(&remote), None));
            assert_eq!(refs(), with, "command {at}");
            saved.is_ok()
        })
    };
    assert!((0..).take_while(|at| saved(*at)).count() > 5);
    let after = fs::read(house.admin.as_ref().unwrap().join("index")).unwrap();
    assert_eq!(after, index, "the Agent's index is as it was");
    let gone = |at| stopping(at, &|| house.discard().is_ok());
    let _ = (0..).take_while(|at| gone(*at)).count();
    house.discard().unwrap();
    assert_eq!(refs(), before);
    git(&repo, &["fsck", "--strict"]);
}

/// Saves a clone, replayed on a remote that moved, with each command stopped in its turn: the clone
/// has no lock, its own Git works, and the next save has everything.
#[test]
fn a_save_stopped_halfway_leaves_a_clone_that_works() {
    let root = tempfile::tempdir().unwrap();
    let ground = |name: &str| {
        let (repo, remote) = (
            root.path().join(format!("{name}-repo")),
            root.path().join(format!("{name}.git")),
        );
        init(&repo, &[]);
        fs::write(repo.join("a.md"), "a\n").unwrap();
        commit_all(&repo, "a");
        init(&remote, &["--bare"]);
        git(&repo, &["remote", "add", "origin", &text(&remote)]);
        git(&repo, &["push", "--quiet", "origin", "main"]);
        let house = open(&clone_spec(&remote, &root.path().join(name)));
        fs::write(repo.join("theirs.md"), "theirs\n").unwrap();
        commit_all(&repo, "theirs");
        git(&repo, &["push", "--quiet", "origin", "main"]);
        fs::write(house.path.join("ours.md"), "ours\n").unwrap();
        (house, remote)
    };
    let stopped = |at: usize| -> bool {
        let (house, remote) = ground(&format!("at-{at}"));
        STOP.set(Some(at));
        let saved = house.checkpoint(&saving("origin", Some("main")));
        let stopped = STOP.take().is_none();
        assert!(stopped || saved.is_ok(), "command {at}: {saved:?}");
        let dot = house.path.join(".git");
        assert!(locks(&dot).is_empty(), "command {at}: {:?}", locks(&dot));
        git(&house.path, &["status"]);
        git(&house.path, &["fsck", "--strict"]);
        let ours = fs::read_to_string(house.path.join("ours.md")).unwrap();
        assert_eq!(ours, "ours\n", "command {at}");
        let again = house.checkpoint(&saving("origin", Some("main"))).unwrap();
        let branch = format!("refs/heads/{}", again.branch);
        let files = git(&remote, &["ls-tree", "--name-only", &branch]);
        assert!(files.contains("ours.md"), "command {at}: {files}");
        stopped
    };
    // Four at a time, until one had no command left to stop.
    let mut next = 0;
    loop {
        let more: Vec<bool> = std::thread::scope(|scope| {
            let hands: Vec<_> = (next..next + 4)
                .map(|at| {
                    let stopped = &stopped;
                    scope.spawn(move || stopped(at))
                })
                .collect();
            hands.into_iter().map(|hand| hand.join().unwrap()).collect()
        });
        next += 4;
        if more.contains(&false) {
            break;
        }
    }
    assert!(next > 20, "{next} commands were stopped");
}

/// A lock another Git command holds is left to it, and nothing is changed without it.
#[test]
fn a_lock_somebody_holds_is_not_taken() {
    let ground = ground();
    let house = open(&clone_spec(&ground.remote, &ground.at("clone")));
    fs::write(house.path.join("a.md"), "a\n").unwrap();
    let lock = house.path.join(".git/index.lock");
    fs::write(&lock, "").unwrap();
    let head = git(&house.path, &["rev-parse", "HEAD"]);
    let why = house
        .checkpoint(&saving("origin", Some("main")))
        .unwrap_err();
    assert!(why.contains("index.lock"), "{why}");
    assert!(lock.exists());
    assert_eq!(git(&house.path, &["rev-parse", "HEAD"]), head);
    fs::remove_file(&lock).unwrap();
    house.checkpoint(&saving("origin", Some("main"))).unwrap();

    let state = ground.at("state");
    let copy = open(&spec(&ground.repo, &state, "held", None));
    let lock = ground.repo.join(".git/refs/heads/held.lock");
    fs::write(&lock, "").unwrap();
    assert!(copy.discard().unwrap_err().contains("held.lock"));
    assert!(git(&ground.repo, &["branch"]).contains("held"));
    fs::remove_file(&lock).unwrap();
    copy.discard().unwrap();
    assert!(!git(&ground.repo, &["branch"]).contains("held"));
}

/// Makes a copy of `source`, whose repository's top is `top`, works in it as a Run does, and holds
/// each answer and what is left to what Git itself says.
fn a_copy_is_as_git_makes_it(what: &str, state: &Path, top: &Path, source: &Path) {
    work_of_every_kind(top);
    let remote = state.join("remote.git");
    let format = git(top, &["rev-parse", "--show-object-format"]);
    init(
        &remote,
        &["--bare", &format!("--object-format={}", format.trim())],
    );
    let refs = git(top, &["for-each-ref"]);
    let control = state.join("control");
    git(
        source,
        &[
            "worktree",
            "add",
            "--quiet",
            "-b",
            "control",
            &text(&control),
        ],
    );
    let house = open(&spec(source, &state.join("state"), "work", None));
    let copy = &house.path;
    // The copy is a worktree like the one Git made.
    assert_eq!(git(copy, &["status", "--porcelain"]), "", "{what}");
    assert_eq!(git(copy, &["symbolic-ref", "HEAD"]), "refs/heads/work\n");
    for args in [
        &["ls-files", "--stage", "--debug"] as &[&str],
        &["log", "--oneline"],
        &["config", "--list", "--local"],
        &["config", "--get", "diff.mnemonicPrefix"],
        &["reflog", "show", "--format=%H %gs"],
    ] {
        // The times of a file differ.
        let told = |dir| {
            try_git(dir, args, "")
                .1
                .lines()
                .filter(|line| !line.starts_with("  "))
                .map(|line| line.replace("control", "work"))
                .collect::<Vec<_>>()
        };
        assert_eq!(told(copy), told(&control), "{what}: git {args:?}");
    }
    let log = git(top, &["reflog", "show", "--format=%gs", "work"]);
    assert!(log.starts_with("branch: Created from"), "{what}: {log}");
    let listed = git(top, &["worktree", "list", "--porcelain"]);
    assert!(
        listed.contains("branch refs/heads/work"),
        "{what}: {listed}"
    );
    assert!(!listed.contains("prunable") && !listed.contains("locked"));

    fs::write(copy.join("committed.md"), "committed\n").unwrap();
    commit_all(copy, "work in a copy");
    change_every_kind(copy);
    let mut diff = git(
        copy,
        &["diff", "--no-ext-diff", "--no-textconv", &house.base],
    );
    diff.push_str("\nNew files, not committed:\n");
    diff.push_str(&git(copy, &["ls-files", "--others", "--exclude-standard"]));
    assert_eq!(house.diff(1_000_000).unwrap().text, diff, "{what}");
    assert_eq!(house.changes().unwrap().len(), 1, "{what}");
    assert_eq!(house.exports().unwrap().ignored, ["build", "noise.log"]);
    let status = git(copy, &["status", "--porcelain"]);

    let saved = house.checkpoint(&saving(&text(&remote), None)).unwrap();
    assert_eq!(git(copy, &["status", "--porcelain"]), status, "{what}");
    git(copy, &["add", "--all"]);
    let tree = git(copy, &["write-tree"]);
    let of_saved = format!("{}^{{tree}}", saved.commit);
    assert_eq!(git(&remote, &["rev-parse", &of_saved]), tree, "{what}");

    // As `git push -u` leaves it.
    git(top, &["config", "branch.work.remote", "origin"]);
    git(top, &["pack-refs", "--all"]);
    house.discard().unwrap();
    git(
        top,
        &["worktree", "remove", "--force", "--force", &text(&control)],
    );
    git(top, &["branch", "--quiet", "-D", "control"]);
    assert_eq!(git(top, &["for-each-ref"]), refs, "{what}");
    assert!(!try_git(top, &["config", "branch.work.remote"], "").0);
    assert!(!try_git(top, &["reflog", "show", "work"], "").0, "{what}");
    git(top, &["fsck", "--strict"]);
    assert!(locks(&top.join(".git")).is_empty(), "{what}");
    assert!(
        !top.join(".git/lfs").exists(),
        "{what}: it has none of Git LFS"
    );
}

#[test]
fn a_copy_of_a_checkout_of_any_make_is_as_git_makes_it() {
    let root = tempfile::tempdir().unwrap();
    let made = |name: &str, more: &[&str], prepare: &[&[&str]]| {
        let state = root.path().join(name.replace(' ', "-"));
        let repo = state.join("repo");
        init(&repo, more);
        // The copies' own Git goes by the same.
        set(&repo, "user.name", "AI6 Tests");
        set(&repo, "user.email", "ai6@example.invalid");
        fs::write(repo.join("seed.md"), "seed\n").unwrap();
        commit_all(&repo, "seed");
        for args in prepare {
            git(&repo, args);
        }
        (state, repo)
    };
    let alone = |name: &str, more: &[&str], prepare: &[&[&str]]| {
        let (state, repo) = made(name, more, prepare);
        a_copy_is_as_git_makes_it(name, &state, &repo, &repo);
    };
    alone("plain", &[], &[]);
    alone("packed", &[], &[&["gc", "--quiet"]]);
    alone("detached", &[], &[&["checkout", "--quiet", "--detach"]]);
    alone("sha256", &["--object-format=sha256"], &[]);
    alone("reftable", &["--ref-format=reftable"], &[]);
    alone("split index", &[], &[&["update-index", "--split-index"]]);
    alone(
        "settings of the worktree",
        &[],
        &[
            &["config", "extensions.worktreeConfig", "true"],
            &["config", "--worktree", "diff.mnemonicPrefix", "true"],
        ],
    );
    alone(
        "relative names",
        &[],
        &[&["config", "worktree.useRelativePaths", "true"]],
    );
    let (state, repo) = made("within", &[], &[]);
    fs::create_dir_all(repo.join("deep")).unwrap();
    fs::write(repo.join("deep/seed.md"), "seed\n").unwrap();
    a_copy_is_as_git_makes_it("a directory within", &state, &repo, &repo.join("deep"));
}

/// A copy of a linked worktree is one more of the same repository.
#[test]
fn a_copy_is_made_from_a_linked_worktree_and_from_a_branch_that_was_left() {
    let root = tempfile::tempdir().unwrap();
    let (main, linked) = (root.path().join("main"), root.path().join("linked"));
    init(&main, &[]);
    fs::write(main.join("a.md"), "a\n").unwrap();
    commit_all(&main, "a");
    git(
        &main,
        &["worktree", "add", "--quiet", "-b", "side", &text(&linked)],
    );
    fs::write(linked.join("b.md"), "b\n").unwrap();
    commit_all(&linked, "b");
    let state = root.path().join("state");
    let spec = |mission, base: &str| SafeHouseSpec {
        base: base.to_owned(),
        ..spec(&linked, &state, mission, None)
    };
    let house = open(&spec("one", "HEAD"));
    assert!(house.path.join("b.md").exists());
    assert_eq!(house.target.as_deref(), Some("side"));
    assert!(
        main.join(".git/worktrees")
            .join(house.path.file_name().unwrap())
            .is_dir()
    );
    house.discard().unwrap();
    // A revision that is read from the logs, and one from the branch another follows.
    let earlier = open(&spec("two", "side@{1}"));
    assert!(!earlier.path.join("b.md").exists());
    git(
        &main,
        &["branch", "--quiet", "--set-upstream-to=main", "side"],
    );
    let followed = open(&spec("three", "side@{upstream}"));
    assert!(!followed.path.join("b.md").exists());
    // A branch the Mission left is gone on with, one somebody works on is not.
    git(&main, &["branch", "--quiet", "four", "side"]);
    assert_eq!(open(&spec("four", "main")).branch.as_deref(), Some("four"));
    git(&main, &["switch", "--quiet", "-c", "five"]);
    let own = open(&spec("five", "main")).branch.unwrap();
    assert!(own.starts_with("five-"), "{own}");
}

/// Without a cover identity the commit is of who the repository says, by a condition on the git
/// directory too.
#[test]
fn a_checkpoint_is_of_who_commits_in_the_copy() {
    let ground = ground();
    let work = ground.at("work.config");
    fs::write(&work, "[user]\n\temail = work@example.invalid\n").unwrap();
    set(&ground.repo, "user.name", "Local");
    set(&ground.repo, "user.email", "local@example.invalid");
    let house = open(&spec(&ground.repo, &ground.at("state"), "who", None));
    let save = || {
        let mut spec = saving(&text(&ground.remote), None);
        (spec.author_name, spec.author_email) = (None, None);
        let saved: SafeHouseCheckpoint = house.checkpoint(&spec).unwrap();
        let who = "--format=%an <%ae> %cn <%ce>";
        git(&ground.remote, &["log", "-1", who, &saved.commit])
    };
    fs::write(house.path.join("new.md"), "new\n").unwrap();
    let local = "Local <local@example.invalid>";
    assert_eq!(save(), format!("{local} {local}\n"));
    let dir = git(&house.path, &["rev-parse", "--absolute-git-dir"]);
    set(
        &ground.repo,
        &format!("includeIf.gitdir:{}.path", dir.trim()),
        &text(&work),
    );
    let there = "Local <work@example.invalid>";
    assert_eq!(save(), format!("{there} {there}\n"));
}

/// A submodule is saved as `git add --all` has it, and a copy whose submodule holds work is kept.
#[test]
fn a_submodule_is_saved_as_git_stages_it() {
    let ground = ground();
    let state = ground.at("state");
    type Change = fn(&Ground, &Path);
    let changes: [(&str, Change); 6] = [
        ("not checked out", |_, _| {}),
        ("another commit", |ground, copy| {
            check_submodule_out(ground, copy);
            commit_all(&copy.join("sub"), "moved");
        }),
        ("changed files", |ground, copy| {
            check_submodule_out(ground, copy)
        }),
        ("gone", |_, copy| fs::remove_dir(copy.join("sub")).unwrap()),
        ("a file now", |_, copy| {
            fs::remove_dir(copy.join("sub")).unwrap();
            fs::write(copy.join("sub"), "a file\n").unwrap();
        }),
        ("a new one", |_, copy| {
            init(&copy.join("other"), &[]);
            fs::write(copy.join("other/a.md"), "a\n").unwrap();
            commit_all(&copy.join("other"), "a");
        }),
    ];
    for (what, change) in changes {
        let house = open(&spec(&ground.repo, &state, "sub", None));
        change(&ground, &house.path);
        let kept = house.finish().unwrap().kept;
        assert_eq!(kept, what != "not checked out", "{what}");
        if !kept {
            continue;
        }
        let saved = house.checkpoint(&saving(&text(&ground.remote), None));
        let saved = format!("{}^{{tree}}", saved.unwrap().commit);
        git(&house.path, &["add", "--all"]);
        assert_eq!(
            git(&ground.remote, &["rev-parse", &saved]),
            git(&house.path, &["write-tree"]),
            "{what}"
        );
        if what == "changed files" {
            let diff = house.diff(100_000).unwrap().text;
            assert!(diff.ends_with("not committed:\nsub\n"), "{diff}");
            assert!(house.exports().unwrap().dirty);
        }
        house.discard().unwrap();
    }
}

/// Has the repository `remote` keep `repo`'s files of Git LFS, which reads Windows' `C:/` as a host.
fn push_large(repo: &Path, remote: &Path) {
    let address = format!("file:///{}", text(remote).trim_start_matches('/'));
    git(repo, &["lfs", "push", "--all", &address]);
}

/// Makes `link` lead to the directory `to`, by what anybody may make: Windows asks no right for a
/// junction.
fn link_to_dir(to: &Path, link: &Path) {
    #[cfg(unix)]
    std::os::unix::fs::symlink(to, link).unwrap();
    #[cfg(windows)]
    {
        let made = Command::new("cmd")
            .args(["/d", "/c", "mklink", "/J"])
            .args([link, to].map(|path| path.to_string_lossy().replace('/', "\\")))
            .output()
            .unwrap();
        assert!(made.status.success(), "{made:?}");
    }
}

/// Makes `link` another name of the file `to`: a link, or where one asks a right a hard link.
fn link_to_file(to: &Path, link: &Path) {
    #[cfg(unix)]
    std::os::unix::fs::symlink(to, link).unwrap();
    #[cfg(windows)]
    fs::hard_link(to, link).unwrap();
}

/// `worktrees` that is a link would have what is in another directory taken for old copies.
#[test]
fn a_link_in_the_repository_has_nothing_elsewhere_written_or_removed() {
    let ground = ground();
    let elsewhere = ground.at("elsewhere");
    fs::create_dir_all(elsewhere.join("kept")).unwrap();
    fs::write(elsewhere.join("kept/gitdir"), "/nowhere/.git\n").unwrap();
    let dot = ground.repo.join(".git");
    link_to_dir(&elsewhere, &dot.join("worktrees"));
    let spec = spec(&ground.repo, &ground.at("state"), "linked", None);
    let why = Worktree::open(&spec, Runner::default()).unwrap_err();
    assert!(why.contains("nothing is read or written there"), "{why}");
    assert_eq!(files_below(&elsewhere), [elsewhere.join("kept/gitdir")]);
    #[cfg(windows)]
    fs::remove_dir(dot.join("worktrees")).unwrap();
    // A log that is a link to another file has nothing added to it.
    #[cfg(unix)]
    {
        fs::remove_file(dot.join("worktrees")).unwrap();
        let file = elsewhere.join("file");
        fs::write(&file, "as it was\n").unwrap();
        link_to_file(&file, &dot.join("logs/refs/heads/linked"));
        assert!(Worktree::open(&spec, Runner::default()).is_err());
        assert_eq!(fs::read_to_string(&file).unwrap(), "as it was\n");
        assert!(!git(&ground.repo, &["branch"]).contains("linked"));
    }
}

/// A Run replaces the lock of its index while the Station's commit runs.
#[test]
fn a_lock_that_is_replaced_is_not_written() {
    let ground = ground();
    let house = open(&clone_spec(&ground.remote, &ground.at("clone")));
    fs::write(house.path.join("a.md"), "a\n").unwrap();
    let elsewhere = ground.at("elsewhere");
    fs::write(&elsewhere, "as it was\n").unwrap();
    let lock = house.path.join(".git/index.lock");
    let replaced = std::rc::Rc::new(std::cell::Cell::new(None));
    let (told, to, at) = (replaced.clone(), elsewhere.clone(), lock.clone());
    ACT.set(Some(Box::new(move |command| {
        if command == "commit" {
            // Windows removes no file that is held open.
            let gone = fs::remove_file(&at).is_ok();
            if gone {
                link_to_file(&to, &at);
            }
            told.set(Some(gone));
        }
    })));
    let saved = house.checkpoint(&saving("origin", Some("main")));
    ACT.set(None);
    assert_eq!(fs::read_to_string(&elsewhere).unwrap(), "as it was\n");
    if replaced.get().expect("the Station commits") {
        let why = saved.unwrap_err();
        assert!(why.contains("index.lock was replaced"), "{why}");
        assert!(
            fs::symlink_metadata(&lock).is_ok(),
            "it is not the Station's"
        );
    } else {
        saved.unwrap();
        assert!(fs::symlink_metadata(&lock).is_err());
    }
}

/// A Run puts a link in place of a directory the Station holds a file in.
#[test]
fn a_directory_that_is_replaced_is_not_written_through() {
    let root = tempfile::tempdir().unwrap();
    let (within, elsewhere) = (root.path().join("git"), root.path().join("elsewhere"));
    let heads = within.join("refs/heads");
    fs::create_dir_all(&heads).unwrap();
    fs::create_dir_all(&elsewhere).unwrap();
    let from = root.path().join("from");
    fs::write(&from, "written\n").unwrap();
    for (name, writes) in [("one", true), ("two", false)] {
        // The Station's own is there to be removed, and another's of that name.
        let held = Held::take(&within, &heads.join(name)).unwrap();
        let away = within.join("refs").join(name);
        let moved = fs::rename(&heads, &away).is_ok();
        assert!(!(cfg!(windows) && moved), "it is held where it is");
        let lock = elsewhere.join(format!("{name}.lock"));
        if moved {
            link_to_dir(&elsewhere, &heads);
            if !writes {
                fs::write(&lock, "another's").unwrap();
            }
        }
        if writes {
            held.put(&from).unwrap();
        } else {
            drop(held);
        }
        assert_eq!(files_below(&elsewhere).is_empty(), writes || !moved);
        if moved {
            fs::remove_file(&heads).unwrap();
            fs::rename(&away, &heads).unwrap();
        }
        assert!(locks(&within).is_empty(), "{:?}", locks(&within));
        assert_eq!(heads.join(name).exists(), writes);
    }
}

/// A Run puts a link where the Station is about to make a file of a new copy.
#[test]
fn a_new_copys_files_are_not_written_through_a_link() {
    let ground = ground();
    let state = ground.at("state");
    let elsewhere = ground.at("elsewhere");
    fs::write(&elsewhere, "as it was\n").unwrap();
    let mut planted = 0;
    for name in ["gitdir", ".git"] {
        // Git is asked to change the configuration just before those files are written.
        set(&ground.repo, "worktree.useRelativePaths", "true");
        try_git(
            &ground.repo,
            &["config", "--unset", "extensions.relativeWorktrees"],
            "",
        );
        let mission = format!("made-{}", name.trim_start_matches('.'));
        let copy = state.join("safe-houses");
        let all = ground.repo.join(".git/worktrees");
        let put = std::rc::Rc::new(std::cell::Cell::new(0));
        let (to, told) = (elsewhere.clone(), put.clone());
        ACT.set(Some(Box::new(move |command| {
            let half_made = fs::read_dir(&all)
                .into_iter()
                .flatten()
                .flatten()
                .map(|entry| entry.path())
                .find(|admin| admin.join("commondir").exists() && !admin.join("gitdir").exists());
            let (Some(admin), "config", 0) = (half_made, command, told.get()) else {
                return;
            };
            if name == "gitdir" {
                link_to_file(&to, &admin.join(name));
                told.set(1);
            } else {
                for dot in files_below(&copy)
                    .into_iter()
                    .filter(|file| file.file_name().unwrap() == name)
                {
                    fs::remove_file(&dot).unwrap();
                    link_to_file(&to, &dot);
                    told.set(1);
                }
            }
        })));
        let made = Worktree::open(
            &spec(&ground.repo, &state, &mission, None),
            Runner::default(),
        );
        ACT.set(None);
        planted += put.get();
        assert_eq!(fs::read_to_string(&elsewhere).unwrap(), "as it was\n");
        if let Ok(house) = made {
            house.discard().unwrap();
        }
        assert_eq!(fs::read_to_string(&elsewhere).unwrap(), "as it was\n");
    }
    if planted < 2 {
        println!("skipped: this Git names no copy by a relative path");
    }
}

/// A Run puts a link in place of the configuration while the Station waits for its lock.
#[cfg(unix)]
#[test]
fn a_configuration_that_became_a_link_is_not_read_into_the_repository() {
    let ground = ground();
    let house = open(&spec(&ground.repo, &ground.at("state"), "work", None));
    set(&ground.repo, "branch.work.remote", "origin");
    let elsewhere = ground.at("elsewhere");
    let theirs = "[secret]\n\tkey = 1\n[branch \"work\"]\n\tremote = x\n";
    fs::write(&elsewhere, theirs).unwrap();
    let dot = ground.repo.join(".git");
    let (config, to) = (dot.join("config"), elsewhere.clone());
    ACT.set(Some(Box::new(move |command| {
        // Asked last of all: the branch is gone, its settings are not.
        if command != "config" || dot.join("refs/heads/work").exists() {
            return;
        }
        let (config, lock, to) = (dot.join("config"), dot.join("config.lock"), to.clone());
        if fs::symlink_metadata(&config).unwrap().is_file() && !lock.exists() {
            fs::write(&lock, "").unwrap();
            std::thread::spawn(move || {
                std::thread::sleep(std::time::Duration::from_millis(500));
                fs::remove_file(&config).unwrap();
                link_to_file(&to, &config);
                fs::remove_file(&lock).unwrap();
            });
        }
    })));
    house.discard().unwrap();
    ACT.set(None);
    assert!(fs::symlink_metadata(&config).unwrap().is_symlink());
    assert_eq!(fs::read_to_string(&elsewhere).unwrap(), theirs);
}

/// `.lfsconfig` is a file of the project, which a Run writes: the server it names is not asked for
/// a new copy's files, nor by a checkpoint.
#[test]
fn a_server_lfsconfig_names_is_not_asked() {
    let root = tempfile::tempdir().unwrap();
    let (repo, remote) = (root.path().join("repo"), root.path().join("remote.git"));
    init(&repo, &[]);
    if !knows(&repo, &["lfs", "version"]) {
        println!("skipped: no Git LFS on this machine");
        return;
    }
    init(&remote, &["--bare"]);
    git(&repo, &["lfs", "install", "--local", "--skip-repo"]);
    fs::write(repo.join(".gitattributes"), "*.bin filter=lfs -text\n").unwrap();
    fs::write(repo.join("a.bin"), "payload").unwrap();
    commit_all(&repo, "large");
    git(&repo, &["remote", "add", "origin", &text(&remote)]);
    git(&repo, &["push", "--quiet", "origin", "main"]);
    push_large(&repo, &remote);
    let server = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let named = format!("http://{}", server.local_addr().unwrap());
    let asked = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let count = asked.clone();
    // Each caller is told that nothing is there, so that none waits.
    std::thread::spawn(move || {
        for mut caller in server.incoming().flatten() {
            count.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            let _ = std::io::Read::read(&mut caller, &mut [0; 4096]);
            let _ = std::io::Write::write_all(
                &mut caller,
                b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
            );
        }
    });
    let asked = || asked.load(std::sync::atomic::Ordering::SeqCst);
    fs::write(
        repo.join(".lfsconfig"),
        format!("[lfs]\n\turl = {named}/a\n[remote \"origin\"]\n\tlfsurl = {named}/b\n"),
    )
    .unwrap();
    commit_all(&repo, "another server");
    let store = repo.join(".git/lfs");
    fs::remove_dir_all(&store).unwrap();
    let state = root.path().join("state");
    let why = Worktree::open(&spec(&repo, &state, "alone", None), Runner::default()).unwrap_err();
    assert!(why.contains("a.bin"), "{why}");
    assert_eq!(asked(), 0, "with no address nobody is asked");
    let house = open(&spec(&repo, &state, "asked", Some(&remote)));
    let file = fs::read_to_string(house.path.join("a.bin")).unwrap();
    assert_eq!(file, "payload");
    assert_eq!(asked(), 0, "the Station's address is asked");
    fs::remove_dir_all(&store).unwrap();
    fs::write(house.path.join("b.bin"), "another payload").unwrap();
    house.checkpoint(&saving(&text(&remote), None)).unwrap();
    assert_eq!(asked(), 0, "a checkpoint asks nobody");
}

/// Git LFS as `git lfs install` sets it up keeps what a checkpoint stores where the checkout keeps
/// it, so a copy made from that checkpoint has the file. Without Git LFS there is nothing to look
/// at, which the test says.
#[test]
fn a_large_file_saved_from_a_copy_is_there_for_the_next() {
    let root = tempfile::tempdir().unwrap();
    let (repo, remote) = (root.path().join("repo"), root.path().join("remote.git"));
    init(&repo, &[]);
    if !knows(&repo, &["lfs", "version"]) {
        println!("skipped: no Git LFS on this machine");
        return;
    }
    init(&remote, &["--bare"]);
    git(&repo, &["lfs", "install", "--local", "--skip-repo"]);
    fs::write(repo.join(".gitattributes"), "*.bin filter=lfs -text\n").unwrap();
    fs::write(repo.join("a.bin"), "payload").unwrap();
    commit_all(&repo, "large");
    let house = open(&spec(&repo, &root.path().join("state"), "large", None));
    fs::write(house.path.join("a.bin"), "another payload").unwrap();
    let saved = house.checkpoint(&saving(&text(&remote), None)).unwrap();
    house.discard().unwrap();
    let mut next = spec(&repo, &root.path().join("state"), "large", None);
    next.checkpoint = Some(saved);
    let next = open(&next);
    assert_eq!(
        fs::read_to_string(next.path.join("a.bin")).unwrap(),
        "another payload"
    );
}

/// A file of Git LFS the checkout does not have is fetched from the address the Station keeps, by
/// no transfer program the checkout names; with no address the copy is not made.
#[test]
fn a_large_file_the_checkout_lacks_is_asked_of_the_stations_address() {
    let root = tempfile::tempdir().unwrap();
    let (repo, remote) = (root.path().join("repo"), root.path().join("remote.git"));
    init(&repo, &[]);
    if !knows(&repo, &["lfs", "version"]) {
        println!("skipped: no Git LFS on this machine");
        return;
    }
    init(&remote, &["--bare"]);
    git(&repo, &["lfs", "install", "--local", "--skip-repo"]);
    fs::write(repo.join(".gitattributes"), "*.bin filter=lfs -text\n").unwrap();
    fs::write(repo.join("a.bin"), "payload").unwrap();
    commit_all(&repo, "large");
    git(&repo, &["remote", "add", "origin", &text(&remote)]);
    git(&repo, &["push", "--quiet", "origin", "main"]);
    push_large(&repo, &remote);
    fs::remove_dir_all(repo.join(".git/lfs")).unwrap();
    let marker = root.path().join("ran");
    hook(
        &root.path().join("beside"),
        "transfer",
        &format!("touch '{}'", text(&marker)),
    );
    let program = text(&root.path().join("beside/transfer"));
    set(&repo, "lfs.standaloneTransferAgent", "planted");
    set(&repo, "lfs.customTransfer.planted.path", &program);
    set(&repo, "remote.origin.url", "ssh://planted.invalid/x");
    set(&repo, "core.sshCommand", &program);
    let state = root.path().join("state");
    let why = Worktree::open(&spec(&repo, &state, "alone", None), Runner::default()).unwrap_err();
    assert!(why.contains("a.bin"), "{why}");
    assert!(!git(&repo, &["branch"]).contains("alone"));
    let house = open(&spec(&repo, &state, "asked", Some(&remote)));
    let file = fs::read_to_string(house.path.join("a.bin")).unwrap();
    assert_eq!(file, "payload");
    assert!(!marker.exists(), "a program the checkout names ran");
}

/// The addresses `git lfs env` names as the endpoint of such a remote.
#[test]
fn git_lfs_is_told_the_address_it_would_make_of_the_remote() {
    let own = if cfg!(windows) {
        "C:/a#b/r%1"
    } else {
        "/a#b/r%1"
    };
    let as_url = if cfg!(windows) {
        "file:///C:/a%23b/r%251"
    } else {
        "file:///a%23b/r%251"
    };
    for (address, server) in [
        (
            "https://git.invalid/o/r",
            "https://git.invalid/o/r.git/info/lfs",
        ),
        (
            "http://git.invalid:81/o/r.git/",
            "http://git.invalid:81/o/r.git/info/lfs",
        ),
        (
            "ssh://git@git.invalid:22/o/r.git",
            "ssh://git@git.invalid:22/o/r.git",
        ),
        ("git@git.invalid:o/r", "git@git.invalid:o/r"),
        ("file:///srv/r.git", "file:///srv/r.git"),
        (own, as_url),
    ] {
        assert_eq!(crate::place::large_files_of(address), server);
    }
}

/// A clone is what `git clone` leaves: its own Git follows the remote's branch.
#[test]
fn a_clone_is_as_git_makes_it() {
    let ground = ground();
    let house = open(&clone_spec(&ground.remote, &ground.at("clone")));
    let dir = &house.path;
    assert_eq!(git(dir, &["status", "--porcelain"]), "");
    let followed = git(dir, &["rev-parse", "--abbrev-ref", "main@{upstream}"]);
    assert_eq!(followed, "origin/main\n");
    let url = git(dir, &["remote", "get-url", "origin"]);
    assert_eq!(
        Path::new(url.trim()).canonicalize().unwrap(),
        ground.remote.canonicalize().unwrap()
    );
    move_remote_on(&ground);
    git(dir, &["pull", "--quiet", "--ff-only"]);
    assert!(
        fs::read_to_string(dir.join("many.txt"))
            .unwrap()
            .starts_with("theirs")
    );
    // What the Run commits and what the Station saves are one history, with one log.
    fs::write(dir.join("run.md"), "run\n").unwrap();
    git(dir, &["add", "run.md"]);
    git(dir, &["commit", "--quiet", "-m", "by the Run"]);
    fs::write(dir.join("station.md"), "station\n").unwrap();
    let saved = house.checkpoint(&saving("origin", Some("main"))).unwrap();
    assert_eq!(git(dir, &["rev-parse", "HEAD"]).trim(), saved.commit);
    assert_eq!(git(dir, &["rev-parse", "origin/main"]).trim(), saved.commit);
    assert_eq!(git(dir, &["status", "--porcelain"]), "");
    let log = git(dir, &["reflog", "show", "--format=%gs", "main"]);
    let log: Vec<&str> = log.lines().take(2).collect();
    assert_eq!(log, ["commit: saved", "commit: by the Run"]);
    git(dir, &["fsck", "--strict"]);
    assert!(house.exports().unwrap().unexported.is_empty());
    // Git is not needed to know that the marker of a stopped clone is gone.
    assert!(
        Command::new("git")
            .arg("-C")
            .arg(dir)
            .args(["count-objects", "-v"])
            .output()
            .unwrap()
            .status
            .success()
    );
}

/// A repository beside `ground`'s with a commit of its own, which lists `address` as its remote.
fn another(ground: &Ground, name: &str, address: Option<&str>) -> PathBuf {
    let other = ground.at(name);
    init(&other, &[]);
    fs::write(other.join("theirs.md"), "of another repository\n").unwrap();
    commit_all(&other, "another");
    if let Some(address) = address {
        git(&other, &["remote", "add", "origin", address]);
    }
    other
}

fn borrow(repo: &Path, objects: &str) -> PathBuf {
    let list = repo.join(".git/objects/info/alternates");
    fs::create_dir_all(list.parent().unwrap()).unwrap();
    fs::write(&list, format!("# borrowed\n{objects}\n")).unwrap();
    list
}

/// What a copy or a clone borrows from another repository is not pushed, however it is named, and
/// the work stays.
#[test]
fn objects_of_another_repository_are_not_pushed() {
    type Lead = fn(&Ground, &Path, &Path);
    let leads: [(&str, Lead); 5] = [
        ("named", |_, repo, other| {
            borrow(repo, &text(&other.join(".git/objects")));
        }),
        ("named from where it is", |_, repo, _| {
            borrow(repo, "../../../other/.git/objects");
        }),
        ("through one that lends", |ground, repo, other| {
            let lender = another(ground, "lender", Some(&text(&ground.remote)));
            borrow(&lender, &text(&other.join(".git/objects")));
            borrow(repo, &text(&lender.join(".git/objects")));
        }),
        ("a link to its packs", |_, repo, other| {
            git(other, &["repack", "--quiet", "-a", "-d"]);
            let packs = repo.join(".git/objects/pack");
            let _ = crate::clone::remove_tree(&packs);
            link_to_dir(&other.join(".git/objects/pack"), &packs);
        }),
        ("the packs in the lists' directory", |_, repo, other| {
            link_to_dir(
                &other.join(".git/objects"),
                &repo.join(".git/objects/info/more"),
            );
        }),
    ];
    for cloned in [false, true] {
        for (what, lead) in leads {
            let ground = ground();
            let other = another(&ground, "other", None);
            let (house, saving) = if cloned {
                let house = open(&clone_spec(&ground.remote, &ground.at("clone")));
                (house, saving("origin", Some("main")))
            } else {
                let state = ground.at("state");
                let house = open(&spec(&ground.repo, &state, "work", Some(&ground.remote)));
                (house, saving(&text(&ground.remote), None))
            };
            let repo = if cloned { &house.path } else { &ground.repo };
            // Loose, so that a link in place of the packs takes nothing away.
            let packs = git(repo, &["count-objects", "-v"]).contains("packs: 0");
            fs::write(house.path.join("new.txt"), "new\n").unwrap();
            if what == "a link to its packs" && !packs {
                continue;
            }
            fs::create_dir_all(repo.join(".git/objects/info")).unwrap();
            lead(&ground, repo, &other);
            let before = git(&ground.remote, &["for-each-ref"]);
            let refused = house.checkpoint(&saving).unwrap_err();
            assert!(
                refused.contains("where another repository keeps its objects")
                    && refused.contains("`alternates` of the `git` safe house")
                    && refused.contains("other"),
                "{what}: {refused}"
            );
            assert_eq!(git(&ground.remote, &["for-each-ref"]), before, "{what}");
            let work = fs::read_to_string(house.path.join("new.txt")).unwrap();
            assert_eq!(work, "new\n", "{what}");
        }
    }
}

/// Nor is a commit of another repository listed as the work's own: neither its ID nor its subject
/// is told, and the work counts as not saved anywhere.
#[test]
fn commits_of_another_repository_are_not_listed() {
    for (what, cloned, address) in [
        ("a copy", false, true),
        ("a copy without an address", false, false),
        ("a clone", true, true),
    ] {
        let ground = ground();
        let other = another(&ground, "other", None);
        let house = if cloned {
            open(&clone_spec(&ground.remote, &ground.at("clone")))
        } else {
            let address = address.then_some(ground.remote.as_path());
            open(&spec(&ground.repo, &ground.at("state"), "work", address))
        };
        let repo = if cloned { &house.path } else { &ground.repo };
        borrow(repo, &text(&other.join(".git/objects")));
        let theirs = git(&other, &["rev-parse", "HEAD"]);
        git(&house.path, &["update-ref", "HEAD", theirs.trim()]);
        let unexported = house.exports().unwrap().unexported;
        assert!(
            unexported.iter().any(|line| {
                line.starts_with("commits: not known")
                    && line.contains("where another repository keeps its objects")
            }),
            "{what}: {unexported:?}"
        );
        // `another` is that commit's subject, which would end a line of its own.
        assert!(
            !unexported.iter().any(|line| line.ends_with(" another")),
            "{what}: {unexported:?}"
        );
    }
}

/// What a submodule's `.git` names is looked at and read as one: another repository named there
/// just after is not.
#[test]
fn a_submodule_is_read_where_it_was_looked_at() {
    let ground = ground();
    let other = another(&ground, "other", None);
    let theirs = git(&other, &["rev-parse", "HEAD"]);
    let state = ground.at("state");
    let house = open(&spec(&ground.repo, &state, "sub", None));
    let sub = house.path.join("sub");
    init(&sub, &[]);
    fs::write(sub.join("inner.txt"), "work of the submodule\n").unwrap();
    commit_all(&sub, "work of the submodule");
    let ours = git(&sub, &["rev-parse", "HEAD"]);
    let kept = ground.repo.join(".git/modules/sub");
    fs::create_dir_all(kept.parent().unwrap()).unwrap();
    fs::rename(sub.join(".git"), &kept).unwrap();
    let names = |dir: &Path| format!("gitdir: {}\n", text(dir));
    fs::write(sub.join(".git"), names(&kept)).unwrap();
    let (link, swapped) = (sub.join(".git"), names(&other.join(".git")));
    ACT.set(Some(Box::new(move |command| {
        if command == "a submodule is read" {
            fs::write(&link, &swapped).unwrap();
        }
    })));
    let place = house.place().unwrap();
    let added = place.add_all(&[]);
    ACT.set(None);
    added.unwrap();
    let staged = place.run(&["ls-files", "--stage", "sub"], &[]).unwrap();
    assert!(staged.contains(ours.trim()), "{staged}");
    assert!(!staged.contains(theirs.trim()), "{staged}");
}

/// One that is named only once the work is made ready is seen before the push.
#[test]
fn objects_borrowed_meanwhile_are_not_pushed() {
    let ground = ground();
    let other = another(&ground, "other", None);
    let state = ground.at("state");
    let house = open(&spec(&ground.repo, &state, "work", Some(&ground.remote)));
    fs::write(house.path.join("new.txt"), "new\n").unwrap();
    let (repo, objects) = (ground.repo.clone(), text(&other.join(".git/objects")));
    ACT.set(Some(Box::new(move |command| {
        if command == "commit-tree" {
            borrow(&repo, &objects);
        }
    })));
    let refused = house.checkpoint(&saving(&text(&ground.remote), None));
    ACT.set(None);
    let refused = refused.unwrap_err();
    assert!(refused.contains("another repository"), "{refused}");
}

/// `git clone --reference` and `--shared` leave a checkout that borrows: of the same repository it
/// is saved as any, of another once a person named it.
#[test]
fn a_checkout_that_borrows_from_its_own_project_is_saved() {
    let ground = ground();
    let beside = |name: &str, args: &[&str]| {
        let dir = ground.at(name);
        git(
            ground.root.path(),
            &[&["clone", "--quiet", "-b", "main"], args, &[&text(&dir)]].concat(),
        );
        assert!(dir.join(".git/objects/info/alternates").exists(), "{name}");
        dir
    };
    let remote = text(&ground.remote);
    let lender = text(&ground.at("theirs"));
    let stranger = another(
        &ground,
        "stranger",
        Some("https://example.invalid/other.git"),
    );
    let cases = [
        beside("referenced", &["--reference", &lender, &remote]),
        beside("shared", &["--shared", &remote]),
        beside("named", &["--reference", &text(&stranger), &remote]),
    ];
    for repo in cases {
        let state = ground.at("state");
        let mission = repo.file_name().unwrap().to_str().unwrap();
        let mut house = open(&spec(&repo, &state, mission, Some(&ground.remote)));
        fs::write(house.path.join("new.txt"), "new\n").unwrap();
        if mission == "named" {
            let refused = house.checkpoint(&saving(&remote, None)).unwrap_err();
            assert!(refused.contains("stranger"), "{refused}");
            house.alternates = vec![text(&stranger)];
        }
        let saved = house.checkpoint(&saving(&remote, None)).unwrap();
        let new = format!("{}:new.txt", saved.commit);
        assert_eq!(git(&ground.remote, &["show", &new]), "new\n", "{mission}");
    }
}

/// A submodule whose `.git` names a repository elsewhere is not read, and the work with it is not
/// saved; one that `git submodule` made is.
#[test]
fn a_submodule_of_another_repository_is_not_read() {
    let ground = ground();
    let other = another(&ground, "other", None);
    let state = ground.at("state");
    let house = open(&spec(&ground.repo, &state, "sub", None));
    let sub = house.path.join("sub");
    fs::write(
        sub.join(".git"),
        format!("gitdir: {}\n", text(&other.join(".git"))),
    )
    .unwrap();
    let refused = house.checkpoint(&saving(&text(&ground.remote), None));
    let refused = refused.unwrap_err();
    assert!(
        refused.contains("outside this checkout's repository") && refused.contains("other"),
        "{refused}"
    );
    // It counts as changed, so nothing takes the copy for saved.
    assert!(house.exports().unwrap().dirty);
    assert!(house.finish().unwrap().kept);

    let commit = git(&ground.repo.join("sub"), &["rev-parse", "HEAD"]);
    let own = git(&house.path, &["rev-parse", "--absolute-git-dir"]);
    let own = Path::new(own.trim()).join("modules/sub");
    fs::create_dir_all(own.parent().unwrap()).unwrap();
    fs::remove_file(sub.join(".git")).unwrap();
    git(
        ground.root.path(),
        &[
            "clone",
            "--quiet",
            "--separate-git-dir",
            &text(&own),
            &text(&ground.repo.join("sub")),
            &text(&sub),
        ],
    );
    let saved = house.checkpoint(&saving(&text(&ground.remote), None));
    let listed = git(&ground.remote, &["ls-tree", &saved.unwrap().commit, "sub"]);
    assert!(listed.contains(commit.trim()), "{listed}");
}

/// A link in the place of a file Git keeps is not read through, at any part of the way there, and
/// what it leads to is not said.
#[test]
fn a_link_in_the_git_directory_is_not_read_through() {
    const SECRET: &str = "what-somebody-else-keeps";
    let ground = ground();
    let state = ground.at("state");
    let house = open(&spec(&ground.repo, &state, "work", Some(&ground.remote)));
    let beside = ground.at("beside");
    fs::create_dir_all(&beside).unwrap();
    let kept = [
        "HEAD",
        "index",
        "packed-refs",
        "exclude",
        "shallow",
        "ORIG_HEAD",
    ];
    for name in kept {
        fs::write(beside.join(name), format!("{SECRET}\n")).unwrap();
    }
    let common = ground.repo.join(".git");
    let own = house.admin.clone().unwrap();
    let mut links = vec![
        (common.join("packed-refs"), "packed-refs", false),
        (common.join("shallow"), "shallow", false),
        (common.join("info"), "", true),
        (own.join("HEAD"), "HEAD", false),
        (own.join("index"), "index", false),
        (own.join("ORIG_HEAD"), "ORIG_HEAD", false),
    ];
    // Windows lets only some users make a link to a file.
    let probe = ground.at("probe");
    #[cfg(windows)]
    let may = std::os::windows::fs::symlink_file(&beside, &probe).is_ok();
    #[cfg(unix)]
    let may = std::os::unix::fs::symlink(&beside, &probe).is_ok();
    if !may {
        println!("skipped: this user makes no link to a file");
        links.retain(|(_, _, dir)| *dir);
    }
    for (path, name, dir) in links {
        let aside = ground.at("aside");
        let there = path.exists();
        if there {
            fs::rename(&path, &aside).unwrap();
        }
        let to = beside.join(name);
        if dir {
            link_to_dir(&to, &path);
        } else {
            #[cfg(unix)]
            std::os::unix::fs::symlink(&to, &path).unwrap();
            #[cfg(windows)]
            std::os::windows::fs::symlink_file(&to, &path).unwrap();
        }
        let refused = house.checkpoint(&saving(&text(&ground.remote), None));
        let why = refused.unwrap_err();
        assert!(why.contains("a link"), "{}: {why}", path.display());
        assert!(!why.contains(SECRET), "{why}");
        #[cfg(unix)]
        fs::remove_file(&path).unwrap();
        #[cfg(windows)]
        if dir {
            fs::remove_dir(&path).unwrap();
        } else {
            fs::remove_file(&path).unwrap();
        }
        if there {
            fs::rename(&aside, &path).unwrap();
        }
    }
    house
        .checkpoint(&saving(&text(&ground.remote), None))
        .unwrap();
}

/// Git prints a line it does not know, and the file may be another's by a way that is no link.
#[test]
fn a_line_git_does_not_write_is_not_said() {
    const SECRET: &str = "what-somebody-else-keeps";
    let ground = ground();
    let state = ground.at("state");
    let house = open(&spec(&ground.repo, &state, "work", Some(&ground.remote)));
    git(&ground.repo, &["pack-refs", "--all"]);
    let common = ground.repo.join(".git");
    let id = git(&ground.repo, &["rev-parse", "HEAD"]);
    for (name, before) in [
        (
            "packed-refs",
            fs::read_to_string(common.join("packed-refs")).unwrap(),
        ),
        ("shallow", id),
    ] {
        let path = common.join(name);
        let was = fs::read(&path).ok();
        fs::write(&path, format!("{before}{SECRET}\n")).unwrap();
        let refused = house.checkpoint(&saving(&text(&ground.remote), None));
        let why = refused.unwrap_err();
        let line = format!("line {} ", before.lines().count() + 1);
        assert!(why.contains(name) && why.contains(&line), "{why}");
        assert!(!why.contains(SECRET), "{why}");
        match was {
            Some(was) => fs::write(&path, was).unwrap(),
            None => fs::remove_file(&path).unwrap(),
        }
    }
    house
        .checkpoint(&saving(&text(&ground.remote), None))
        .unwrap();
}

/// Where Git LFS keeps its files is a directory of the repository, whatever the checkout says.
#[test]
fn large_files_are_kept_in_the_repository() {
    let ground = ground();
    let state = ground.at("state");
    let house = open(&spec(&ground.repo, &state, "work", Some(&ground.remote)));
    let save = || house.checkpoint(&saving(&text(&ground.remote), None));
    let beside = ground.at("beside");
    fs::create_dir_all(&beside).unwrap();
    for outside in [
        text(&beside),
        "../../beside".to_owned(),
        "../../new".to_owned(),
    ] {
        set(&ground.repo, "lfs.storage", &outside);
        let why = save().unwrap_err();
        assert!(why.contains("git config --global lfs.storage"), "{why}");
    }
    set(&ground.repo, "lfs.storage", "large/files");
    save().unwrap();
    git(&ground.repo, &["config", "--unset", "lfs.storage"]);
    save().unwrap();
    link_to_dir(&beside, &ground.repo.join(".git/lfs"));
    let why = save().unwrap_err();
    assert!(why.contains("outside itself"), "{why}");
}
