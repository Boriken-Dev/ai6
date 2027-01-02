// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! What holds for every writer of a file that replaces another.

use std::time::SystemTime;

use super::*;

/// A file as a crash leaves it beside the one it was to replace, `age` old.
fn leftover(path: &Path, age: Duration) {
    std::fs::write(path, b"half").unwrap();
    std::fs::File::options()
        .write(true)
        .open(path)
        .unwrap()
        .set_modified(SystemTime::now() - age)
        .unwrap();
}

#[test]
fn a_replace_takes_what_a_crash_left_beside_the_file_and_nothing_else() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("run.json");
    let old = LEFTOVER * 2;
    let left = sibling(&path);
    leftover(&left, old);
    // Another process may be writing this one now.
    let current = sibling(&path);
    leftover(&current, Duration::ZERO);
    let others = [
        "run.json.before.tmp",
        "run.json.1.2.tmp",
        "run.json.1.2.x.tmp",
        "other.json.1.2.3.tmp",
        "run.json.1.2.3",
    ]
    .map(|name| dir.path().join(name));
    for other in &others {
        leftover(other, old);
    }
    replace(&path, b"new").unwrap();
    assert_eq!(std::fs::read(&path).unwrap(), b"new");
    assert!(!left.exists(), "a leftover stays");
    assert!(current.exists(), "a write in progress was taken away");
    for other in &others {
        assert!(other.exists(), "{} was taken away", other.display());
    }
}

/// The `.rs` files under `dir` that hold no tests alone.
fn sources(dir: &Path, found: &mut Vec<PathBuf>) {
    for entry in std::fs::read_dir(dir).unwrap() {
        let path = entry.unwrap().path();
        let name = path.file_name().unwrap().to_str().unwrap();
        if path.is_dir() {
            if name != "tests" {
                sources(&path, found);
            }
        } else if name.ends_with(".rs") && !name.ends_with("tests.rs") {
            found.push(path);
        }
    }
}

/// Whether `line` begins a function.
fn begins_function(line: &str) -> bool {
    let line = line.trim_start();
    let line = match line.strip_prefix("pub") {
        Some(rest) if rest.starts_with('(') => rest.split_once(") ").map_or(rest, |(_, rest)| rest),
        Some(rest) => rest.trim_start(),
        None => line,
    };
    line.strip_prefix("async ")
        .unwrap_or(line)
        .starts_with("fn ")
}

/// The functions that rename something other than a file they have just written: a directory, a link,
/// or a file that moves whole from one place to another.
const MOVES: &[(&str, &str)] = &[
    ("directorates/registry/store.rs", "fn promote_locked("),
    (
        "directorates/registry/store.rs",
        "fn reject_mission_proposal(",
    ),
    ("directorates/registry/store.rs", "fn claim_new("),
    (
        "directorates/registry/store.rs",
        "fn claim_with_lease_within(",
    ),
    ("directorates/registry/store.rs", "fn recover("),
    ("directorates/registry/store.rs", "fn elect("),
    ("directorates/registry/store.rs", "fn finish_locked("),
    ("station/overlays.rs", "fn place("),
    ("station/server/checkouts.rs", "fn rename_into_place("),
    ("station/node/repair.rs", "fn point("),
    ("station/node/repair.rs", "fn install("),
    // The second half of `replace`, and a staged file `write_new_private` has synced.
    ("private_file.rs", "fn rename_over("),
    ("station/identity.rs", "fn switch_to_successor("),
];

#[test]
fn no_writer_renames_a_file_it_has_not_synced() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    let mut files = Vec::new();
    sources(&root, &mut files);
    let mut renames = 0;
    let mut unsynced = Vec::new();
    for file in files {
        let name = file
            .strip_prefix(&root)
            .unwrap()
            .to_str()
            .unwrap()
            .replace('\\', "/");
        let text = std::fs::read_to_string(&file).unwrap();
        let mut function = "";
        let mut synced = false;
        for line in text.lines() {
            // The tests of a file come last in it.
            if line.starts_with("mod ") && line.ends_with("tests {") {
                break;
            }
            if begins_function(line) {
                function = line.trim();
                synced = false;
            }
            synced |= line.contains("sync_all()");
            if line.contains("fs::rename(") {
                renames += 1;
                let moves = MOVES
                    .iter()
                    .any(|(of, name_of)| *of == name && function.contains(name_of));
                if !synced && !moves {
                    unsynced.push(format!("{name}: {function}"));
                }
            }
        }
    }
    assert!(renames > 10, "{renames} renames were looked at");
    assert_eq!(
        unsynced,
        Vec::<String>::new(),
        "write these through `private_file::replace`"
    );
}
