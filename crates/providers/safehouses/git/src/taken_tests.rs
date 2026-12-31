// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! What the Station pushes, clones, commits and reads is the checkout's own, whatever changes in
//! the checkout while it does.

use std::cell::Cell;
use std::fs;
use std::path::{Path, PathBuf};

use ai6::directorates::q::safehouse::CheckpointSpec;

use crate::copy_tests::{
    another, borrow, clone_spec, ground, link_to_dir, link_to_file, move_remote_on, open, saving,
    spec,
};
use crate::place_tests::{ACT, Ground, commit_all, git, init, set, text, try_git};
use crate::worktree::{Runner, Worktree};

thread_local! {
    /// Whether this thread's checkouts are taken to be on another file system than the Station's
    /// temporary directory, where no file can have a second name.
    pub(crate) static APART: Cell<bool> = const { Cell::new(false) };
}

/// Runs `act` once, as the Station's Git command `command` is about to start, while `work` runs.
fn while_at<T>(command: &'static str, act: impl FnOnce() + 'static, work: impl FnOnce() -> T) -> T {
    let mut act = Some(act);
    ACT.set(Some(Box::new(move |started| {
        if started == command
            && let Some(act) = act.take()
        {
            act();
        }
    })));
    let done = work();
    ACT.set(None);
    done
}

/// Whether [`link_to_file`] makes a link: where it makes a hard link that is the file itself.
fn links_to_files() -> bool {
    if cfg!(windows) {
        println!("skipped: Windows lets only some users make a link to a file");
    }
    cfg!(not(windows))
}

fn holds(repo: &Path, object: &str) -> bool {
    try_git(repo, &["cat-file", "-e", object], "").0
}

/// A file of `other`, by its object, committed in `dir`, whose repository `repo` does not hold it.
fn commit_theirs(dir: &Path, repo: &Path, other: &Path) -> String {
    let blob = git(other, &["rev-parse", "HEAD:theirs.md"]);
    let blob = blob.trim().to_owned();
    let list = borrow(repo, &text(&other.join(".git/objects")));
    let entry = format!("100644,{blob},theirs.md");
    git(dir, &["update-index", "--add", "--cacheinfo", &entry]);
    git(dir, &["commit", "--quiet", "-m", "one more"]);
    fs::remove_file(list).unwrap();
    assert!(!holds(repo, &blob));
    blob
}

/// A copy or a clone, the repository its objects are in, and how it is saved.
fn house_of(ground: &Ground, cloned: bool) -> (Worktree, PathBuf, CheckpointSpec) {
    if cloned {
        let house = open(&clone_spec(&ground.remote, &ground.at("clone")));
        let repo = house.path.clone();
        (house, repo, saving("origin", Some("main")))
    } else {
        let state = ground.at("state");
        let house = open(&spec(&ground.repo, &state, "work", Some(&ground.remote)));
        let saving = saving(&text(&ground.remote), None);
        (house, ground.repo.clone(), saving)
    }
}

/// A push sends the objects that were there when they were looked at, and none that the object
/// directory leads to since.
#[test]
fn a_push_sends_what_was_looked_at() {
    type Lead = fn(&Path, &Path, &str);
    let leads: [(&str, Lead); 3] = [
        ("a list", |repo, other, _| {
            borrow(repo, &text(&other.join(".git/objects")));
        }),
        ("a directory", |repo, other, _| {
            git(other, &["repack", "--quiet", "-a", "-d"]);
            let packs = repo.join(".git/objects/pack");
            let _ = fs::rename(&packs, repo.join(".git/packs"));
            link_to_dir(&other.join(".git/objects/pack"), &packs);
        }),
        ("a file", |repo, other, blob| {
            let name = format!("{}/{}", &blob[..2], &blob[2..]);
            let at = repo.join(".git/objects").join(&name);
            fs::create_dir_all(at.parent().unwrap()).unwrap();
            link_to_file(&other.join(".git/objects").join(&name), &at);
        }),
    ];
    for (cloned, apart) in [(false, false), (false, true), (true, false), (true, true)] {
        APART.set(apart);
        for (what, lead) in leads {
            if what == "a file" && !links_to_files() {
                continue;
            }
            let ground = ground();
            let other = another(&ground, "other", None);
            let (house, repo, saving) = house_of(&ground, cloned);
            let blob = commit_theirs(&house.path, &repo, &other);
            fs::write(house.path.join("new.txt"), "new\n").unwrap();
            let (from, object) = (other.clone(), blob.clone());
            let saved = while_at(
                "push",
                move || lead(&repo, &from, &object),
                || house.checkpoint(&saving),
            );
            assert!(
                !holds(&ground.remote, &blob),
                "{what}, cloned: {cloned}, apart: {apart}"
            );
            saved.unwrap_err();
            let work = fs::read_to_string(house.path.join("new.txt")).unwrap();
            assert_eq!(work, "new\n", "{what}");
        }
    }
}

/// Work goes out from another file system than the Station's temporary directory, with a file large
/// enough to be held open there and small ones that are copied, as far as the setting allows.
#[test]
fn work_goes_out_from_another_file_system() {
    APART.set(true);
    // Not to be made smaller, so that what Git keeps of it is as large.
    let mut state = 1_u64;
    let large: Vec<u8> = std::iter::repeat_with(|| {
        state = state
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1);
        (state >> 56) as u8
    })
    .take(2 * 1024 * 1024)
    .collect();
    for cloned in [false, true] {
        let ground = ground();
        let (mut house, _, saving) = house_of(&ground, cloned);
        fs::write(house.path.join("large.bin"), &large).unwrap();
        fs::write(house.path.join("new.txt"), "new\n").unwrap();
        house.run.copy_bytes = 1;
        let why = house.checkpoint(&saving).unwrap_err();
        assert!(why.contains("copy_bytes"), "{why}");
        house.run.copy_bytes = crate::COPY_BYTES;
        let commit = house.checkpoint(&saving).unwrap().commit;
        assert_eq!(
            git(&ground.remote, &["show", &format!("{commit}:new.txt")]),
            "new\n"
        );
        let size = ["cat-file", "-s", &format!("{commit}:large.bin")];
        assert_eq!(git(&ground.remote, &size).trim(), large.len().to_string());
        git(&ground.remote, &["fsck", "--strict"]);
    }
}

/// Work replayed on a branch that moved is made of the clone's own objects.
#[test]
fn a_replay_reads_what_was_looked_at() {
    let ground = ground();
    let other = another(&ground, "other", None);
    let (house, repo, saving) = house_of(&ground, true);
    let blob = commit_theirs(&house.path, &repo, &other);
    move_remote_on(&ground);
    let theirs = git(&ground.remote, &["rev-parse", "main"]);
    let objects = text(&other.join(".git/objects"));
    let saved = while_at(
        "rebase",
        move || {
            borrow(&repo, &objects);
        },
        || house.checkpoint(&saving),
    );
    saved.unwrap_err();
    assert!(!holds(&ground.remote, &blob));
    let onto = ["merge-base", "--is-ancestor", theirs.trim(), "HEAD"];
    assert!(!try_git(&house.path, &onto, "").0, "the work was replayed");
}

/// Work goes out while the Run's own Git packs the repository, too.
#[test]
fn a_push_goes_on_while_the_repository_is_packed() {
    for cloned in [false, true] {
        let ground = ground();
        let (house, repo, saving) = house_of(&ground, cloned);
        fs::write(house.path.join("new.txt"), "new\n").unwrap();
        let saved = while_at(
            "push",
            move || {
                git(&repo, &["repack", "--quiet", "-a", "-d"]);
                git(&repo, &["prune-packed", "--quiet"]);
            },
            || house.checkpoint(&saving),
        );
        let new = format!("{}:new.txt", saved.unwrap().commit);
        assert_eq!(git(&ground.remote, &["show", &new]), "new\n");
    }
}

/// An index left without its pack holds up no push, as it does none of Git's.
#[test]
fn an_index_without_its_pack_is_left_out() {
    let ground = ground();
    let (house, repo, saving) = house_of(&ground, false);
    let packs = repo.join(".git/objects/pack");
    fs::create_dir_all(&packs).unwrap();
    let alone = format!("pack-{}.idx", "ab".repeat(20));
    fs::write(packs.join(alone), "no index\n").unwrap();
    fs::write(house.path.join("new.txt"), "new\n").unwrap();
    let new = format!("{}:new.txt", house.checkpoint(&saving).unwrap().commit);
    assert_eq!(git(&ground.remote, &["show", &new]), "new\n");
}

/// A checkout whose git directory is another checkout's is not worked on in place.
#[test]
fn a_git_directory_of_another_checkout_is_not_taken_for_ones_own() {
    let ground = ground();
    let other = another(&ground, "other", None);
    let linked = ground.at("linked");
    git(
        &other,
        &["worktree", "add", "--quiet", "-b", "side", &text(&linked)],
    );
    let theirs = text(&ground.at("theirs"));
    let add = ["submodule", "--quiet", "add", &theirs, "module"];
    git(
        &other,
        &[&["-c", "protocol.file.allow=always"], &add[..]].concat(),
    );
    let named = |dir: &Path| {
        let dir = git(dir, &["rev-parse", "--absolute-git-dir"]);
        format!("gitdir: {dir}")
    };
    for (what, dot) in [
        ("a checkout's", Some(named(&other))),
        ("a linked worktree's", Some(named(&linked))),
        ("a submodule's", Some(named(&other.join("module")))),
        ("a shared one", None),
    ] {
        let top = ground.at("top");
        fs::create_dir_all(&top).unwrap();
        if let Some(dot) = dot {
            fs::write(top.join(".git"), dot).unwrap();
        } else {
            fs::create_dir_all(top.join(".git")).unwrap();
            fs::write(top.join(".git/HEAD"), "ref: refs/heads/main\n").unwrap();
            fs::write(top.join(".git/commondir"), text(&other.join(".git"))).unwrap();
        }
        let mut in_place = spec(&top, &ground.at("state"), "in-place", None);
        in_place.isolate = false;
        let why = Worktree::open(&in_place, Runner::default());
        let why = why.expect_err(what);
        assert!(why.contains("another checkout"), "{what}: {why}");
        fs::remove_dir_all(&top).unwrap();
    }
}

/// A git directory kept elsewhere for this checkout is read as any.
#[test]
fn a_git_directory_kept_elsewhere_is_read() {
    let ground = ground();
    let (top, kept) = (ground.at("top"), text(&ground.at("kept.git")));
    let remote = text(&ground.remote);
    let clone = ["clone", "--quiet", "-b", "main", "--separate-git-dir"];
    git(
        ground.root.path(),
        &[&clone[..], &[&kept, &remote, &text(&top)]].concat(),
    );
    let mut in_place = spec(&top, &ground.at("state"), "in-place", None);
    in_place.isolate = false;
    fs::write(top.join("many.txt"), "ours\n").unwrap();
    assert!(open(&in_place).diff(4096).unwrap().text.contains("+ours"));
}

/// The git directory of a checkout in place is found once: what its `.git` names later is not read.
#[test]
fn a_checkout_in_place_is_read_where_it_was_found() {
    let ground = ground();
    let other = another(&ground, "other", None);
    let linked = ground.at("linked");
    git(
        &ground.repo,
        &["worktree", "add", "--quiet", "-b", "side", &text(&linked)],
    );
    let mut in_place = spec(&linked, &ground.at("state"), "in-place", None);
    in_place.isolate = false;
    let house = open(&in_place);
    fs::write(linked.join("done.txt"), "done\n").unwrap();
    commit_all(&linked, "work in place");
    let before = house.changes().unwrap();
    assert_eq!(before.len(), 1);
    let named = format!("gitdir: {}\n", text(&other.join(".git")));
    fs::write(linked.join(".git"), named).unwrap();
    assert_eq!(house.changes().unwrap(), before);
}

/// Who commits is what the repository's own configuration says, wherever its git directory leads
/// by then.
#[test]
fn a_checkpoint_is_of_who_the_repository_says() {
    type Swap = fn(&Path, &Path, &Path);
    let swaps: [(&str, Swap); 2] = [
        ("the shared directory", |_, admin, other| {
            let common = text(&other.join(".git"));
            fs::write(admin.join("commondir"), common + "\n").unwrap();
        }),
        ("the configuration", |repo, _, other| {
            let config = repo.join(".git/config");
            fs::remove_file(&config).unwrap();
            link_to_file(&other.join(".git/config"), &config);
        }),
    ];
    for (what, swap) in swaps {
        if what == "the configuration" && !links_to_files() {
            continue;
        }
        let ground = ground();
        let other = another(&ground, "other", None);
        for (repo, who) in [(&ground.repo, "local"), (&other, "theirs")] {
            set(repo, "user.name", who);
            set(repo, "user.email", &format!("{who}@example.invalid"));
        }
        let (house, repo, mut saving) = house_of(&ground, false);
        (saving.author_name, saving.author_email) = (None, None);
        fs::write(house.path.join("new.txt"), "new\n").unwrap();
        let admin = house.admin.clone().unwrap();
        let saved = while_at(
            "write-tree",
            move || swap(&repo, &admin, &other),
            || house.checkpoint(&saving),
        );
        if what == "the configuration" {
            // A link is no configuration of the repository's own.
            let why = saved.unwrap_err();
            assert!(why.contains("a link"), "{why}");
            continue;
        }
        let commit = saved.unwrap().commit;
        let who = git(&ground.remote, &["log", "-1", "--format=%an %ce", &commit]);
        assert_eq!(who, "local local@example.invalid\n", "{what}");
    }
}

/// No file of Git LFS is read or written through a link, at any depth of where they are kept.
#[test]
fn large_files_are_kept_through_no_link() {
    let ground = ground();
    let (house, repo, saving) = house_of(&ground, false);
    let beside = ground.at("beside");
    fs::create_dir_all(&beside).unwrap();
    fs::write(beside.join("file"), "of somebody else\n").unwrap();
    let name = "ab".repeat(32);
    let kept = repo.join(".git/lfs/objects");
    for (at, dir) in [
        (kept.join("ab"), true),
        (kept.join("ab/ab"), true),
        (kept.join("ab/ab").join(&name), false),
    ] {
        if !dir && !links_to_files() {
            continue;
        }
        fs::create_dir_all(at.parent().unwrap()).unwrap();
        if dir {
            link_to_dir(&beside, &at);
        } else {
            link_to_file(&beside.join("file"), &at);
        }
        let why = house.checkpoint(&saving).unwrap_err();
        assert!(why.contains("Git LFS"), "{}: {why}", at.display());
        let next = spec(&ground.repo, &ground.at("state"), "next", None);
        let why = Worktree::open(&next, Runner::default()).unwrap_err();
        assert!(why.contains("Git LFS"), "{}: {why}", at.display());
        fs::remove_dir_all(repo.join(".git/lfs")).unwrap();
    }
    fs::create_dir_all(kept.join("ab/ab")).unwrap();
    fs::write(kept.join("ab/ab").join(&name), "ours\n").unwrap();
    house.checkpoint(&saving).unwrap();
}

/// A trial's clone holds nothing of a repository its checkout may not borrow from; one that
/// borrows from its own project is cloned.
#[test]
fn a_trial_is_cloned_of_its_own_project() {
    let ground = ground();
    let trial = |source: &Path, name: &str| {
        let mut trial = clone_spec(source, &ground.at(name));
        trial.trial = Some(true);
        trial.base = git(source, &["rev-parse", "HEAD"]).trim().to_owned();
        trial.repository = Some(text(&ground.remote));
        trial
    };
    let (shared, remote) = (ground.at("shared"), text(&ground.remote));
    let clone = ["clone", "--quiet", "-b", "main", "--shared"];
    git(
        ground.root.path(),
        &[&clone[..], &[&remote, &text(&shared)]].concat(),
    );
    assert!(open(&trial(&shared, "one")).path.join("many.txt").exists());

    let other = another(&ground, "other", None);
    let list = borrow(&ground.repo, &text(&other.join(".git/objects")));
    let theirs = git(&other, &["rev-parse", "HEAD"]);
    git(
        &ground.repo,
        &["update-ref", "refs/heads/more", theirs.trim()],
    );
    let refused = Worktree::open(&trial(&ground.repo, "two"), Runner::default());
    let why = refused.unwrap_err();
    assert!(
        why.contains("where another repository keeps its objects"),
        "{why}"
    );
    assert!(!ground.at("two").exists());

    // What is named only once the clone starts is not in it.
    fs::remove_file(list).unwrap();
    let (repo, objects) = (ground.repo.clone(), text(&other.join(".git/objects")));
    let made = while_at(
        "clone",
        move || {
            borrow(&repo, &objects);
        },
        || Worktree::open(&trial(&ground.repo, "three"), Runner::default()),
    );
    if let Ok(house) = made {
        assert!(!holds(&house.path, theirs.trim()));
    }
}

/// A clone of a repository with nothing in it is saved as any.
#[test]
fn the_first_work_in_an_empty_repository_is_saved() {
    let root = tempfile::tempdir().unwrap();
    let remote = root.path().join("remote.git");
    init(&remote, &["--bare"]);
    let house = open(&clone_spec(&remote, &root.path().join("clone")));
    fs::write(house.path.join("new.txt"), "new\n").unwrap();
    let saved = house.checkpoint(&saving("origin", Some("main"))).unwrap();
    let new = format!("{}:new.txt", saved.commit);
    assert_eq!(git(&remote, &["show", &new]), "new\n");
}

#[cfg(unix)]
#[test]
fn what_is_taken_for_a_push_is_for_this_user_alone() {
    use std::os::unix::fs::PermissionsExt as _;

    let taken = crate::taken::Taken::new(&Runner::default()).unwrap();
    let mode = fs::metadata(taken.objects()).unwrap().permissions().mode();
    assert_eq!(mode & 0o777, 0o700);
}
