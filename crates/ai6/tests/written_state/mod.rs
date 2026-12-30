//! Folders as AI6 wrote them while its key libraries kept files by path: a Station's state folder, a
//! gateway's and a person's link home. What opens them now must find the same keys and peers in the
//! same files.

#![allow(dead_code)]

use std::collections::BTreeMap;
use std::fs;
use std::path::Path;

use coqui_peer::PeerId;

/// Made once, on 2026-12-30, by AI6's code of then; the keys are of these tests alone.
/// `== PATH`, then the file, with `{key}` for `PRIVATE KEY`, so that a search for keys left in a
/// repository does not stop here; last, under `== ids`, whose each key is.
pub const STATION: &str = include_str!("station.txt");
pub const GATEWAY: &str = include_str!("gateway.txt");
pub const PERSON: &str = include_str!("person.txt");

/// One of the folders, in a new directory.
pub struct Written {
    dir: tempfile::TempDir,
    files: BTreeMap<String, String>,
    ids: Vec<(String, PeerId)>,
}

impl Written {
    pub fn new(folder: &str) -> Self {
        let dir = tempfile::tempdir().unwrap();
        let mut files = BTreeMap::new();
        for section in folder.split("== ").skip(1) {
            let (path, contents) = section.split_once('\n').unwrap();
            files.insert(path.to_owned(), contents.replace("{key}", "PRIVATE KEY"));
        }
        let ids = files
            .remove("ids")
            .unwrap()
            .lines()
            .map(|line| line.split_once(' ').unwrap())
            .filter_map(|(whose, id)| Some((whose.to_owned(), id.parse().ok()?)))
            .collect();
        for (path, contents) in &files {
            let path = dir.path().join(path);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(&path, contents).unwrap();
            // As AI6 leaves a key: some of what reads one refuses it when others can.
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt as _;
                fs::set_permissions(&path, fs::Permissions::from_mode(0o600)).unwrap();
            }
        }
        Self { dir, files, ids }
    }

    pub fn path(&self) -> &Path {
        self.dir.path()
    }

    /// The ids of `whose` keys, sorted as a store lists them.
    pub fn ids(&self, whose: &str) -> Vec<PeerId> {
        let mut ids: Vec<_> = self
            .ids
            .iter()
            .filter(|(key, _)| key == whose)
            .map(|(_, id)| *id)
            .collect();
        ids.sort();
        assert!(!ids.is_empty(), "{whose}");
        ids
    }

    /// The one id of `whose`.
    pub fn id(&self, whose: &str) -> PeerId {
        let ids = self.ids(whose);
        assert_eq!(ids.len(), 1, "{whose}");
        ids[0]
    }

    /// Every file is there as it was written, and none beside them but `made`.
    pub fn assert_unchanged(&self, made: &[&str]) {
        for (path, contents) in &self.files {
            let now = fs::read_to_string(self.path().join(path));
            assert_eq!(&now.unwrap(), contents, "{path}");
        }
        let mut found = Vec::new();
        below(self.path(), self.path(), &mut found);
        found.retain(|path| !self.files.contains_key(path) && !made.contains(&path.as_str()));
        assert!(found.is_empty(), "made beside them: {found:?}");
    }
}

fn below(root: &Path, dir: &Path, found: &mut Vec<String>) {
    for entry in fs::read_dir(dir).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() {
            below(root, &path, found);
        } else {
            let name = path.strip_prefix(root).unwrap().to_string_lossy();
            found.push(name.replace('\\', "/"));
        }
    }
}
