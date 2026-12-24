//! The private key files the gateway keeps, made owner-only again when something else opened them.
//!
//! A key the `file` secret provider holds is a file the gateway writes with no access but its
//! owner's. A file made by an earlier release, copied back from a backup or moved with its
//! directory's access list can be open to more, so at start the gateway takes that access off,
//! once, and says which files it did it to, as a Station does for its own
//! (`ai6::station::private_files`). A file that cannot be restricted is a weakening the gateway
//! reports while it keeps running. A key another provider holds is that provider's to keep.

use std::path::PathBuf;

use ai6::private_file::{self, Kept};

/// The files the gateway keeps keys in.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct KeyFiles {
    files: Vec<PathBuf>,
}

impl KeyFiles {
    /// No files yet.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// These files with a key kept at `path`.
    #[must_use]
    pub fn file(mut self, path: impl Into<PathBuf>) -> Self {
        self.files.push(path.into());
        self
    }

    /// Every file, whether it exists yet or not.
    #[must_use]
    pub fn paths(&self) -> Vec<PathBuf> {
        self.files.clone()
    }

    /// Takes every access but the owner's off each file that has more and answers which. A file
    /// that is not there is not an error; one that cannot be restricted is named in
    /// [`Kept::refused`], and the gateway goes on.
    #[must_use]
    pub fn keep_private(&self) -> Kept {
        private_file::keep_private(self.paths())
    }
}

#[cfg(all(test, unix))]
mod tests {
    use std::os::unix::fs::PermissionsExt as _;
    use std::path::Path;

    use super::*;

    fn mode(path: &Path) -> u32 {
        std::fs::metadata(path).unwrap().permissions().mode() & 0o777
    }

    fn open_up(path: &Path, mode: u32) {
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(mode)).unwrap();
    }

    fn files(root: &Path) -> KeyFiles {
        KeyFiles::new()
            .file(root.join("first-key"))
            .file(root.join("second-key"))
            .file(root.join("pages").join("third-key"))
    }

    #[test]
    fn key_files_open_to_others_are_made_private_once_and_named() {
        let root = crate::controls::tests::CaseDir::new();
        let files = files(root.path());
        std::fs::create_dir_all(root.path().join("pages")).unwrap();
        let all = files.paths();
        for path in &all {
            std::fs::write(path, b"key").unwrap();
            open_up(path, 0o644);
        }
        let kept = files.keep_private();
        assert_eq!(kept.tightened, all);
        assert!(kept.refused.is_empty(), "{kept:?}");
        for path in &all {
            assert_eq!(mode(path), 0o600, "{}", path.display());
            assert_eq!(std::fs::read(path).unwrap(), b"key");
        }
        let report = kept.report().unwrap().line();
        for path in &all {
            assert!(report.contains(&path.display().to_string()), "{report}");
        }
        assert!(report.starts_with("private files = "), "{report}");
        assert_eq!(
            files.keep_private(),
            Kept::default(),
            "nothing is said when nothing changed"
        );
    }

    #[test]
    fn files_that_are_missing_are_left_alone() {
        let root = crate::controls::tests::CaseDir::new();
        assert_eq!(files(root.path()).keep_private(), Kept::default());
    }

    #[test]
    fn a_key_that_cannot_be_made_private_is_a_weakening_and_the_rest_still_are() {
        let root = crate::controls::tests::CaseDir::new();
        let files = files(root.path());
        std::fs::create_dir_all(root.path().join("pages")).unwrap();
        let elsewhere = root.path().join("elsewhere");
        std::fs::write(&elsewhere, b"key").unwrap();
        open_up(&elsewhere, 0o644);
        // A link in the key's place is neither followed nor trusted.
        std::os::unix::fs::symlink(&elsewhere, root.path().join("first-key")).unwrap();
        let third = root.path().join("pages").join("third-key");
        std::fs::write(&third, b"key").unwrap();
        open_up(&third, 0o644);

        let kept = files.keep_private();
        assert_eq!(kept.tightened, std::slice::from_ref(&third));
        assert_eq!(mode(&third), 0o600);
        assert_eq!(
            mode(&elsewhere),
            0o644,
            "what the link names is not touched"
        );
        let weakenings = kept.weakenings();
        assert_eq!(weakenings.len(), 1, "{weakenings:?}");
        assert!(weakenings[0].path.contains("first-key"), "{weakenings:?}");
        assert_eq!(
            weakenings[0].kind,
            ai6::station::settings_status::NoticeKind::OpenToOthers,
            "{weakenings:?}"
        );
    }
}

#[cfg(all(test, windows))]
mod windows_tests {
    use super::*;

    #[test]
    fn a_key_file_with_its_directorys_access_is_made_owner_only_once() {
        let root = crate::controls::tests::CaseDir::new();
        let key = root.path().join("link-key");
        let files = KeyFiles::new().file(&key);
        // A file made the usual way takes its directory's access list.
        std::fs::write(&key, b"key").unwrap();
        assert!(!private_file::is_owner_only(&key).unwrap());

        let kept = files.keep_private();
        assert_eq!(kept.tightened, std::slice::from_ref(&key));
        assert!(kept.refused.is_empty(), "{kept:?}");
        assert!(private_file::is_owner_only(&key).unwrap());
        assert_eq!(std::fs::read(&key).unwrap(), b"key");
        assert_eq!(files.keep_private(), Kept::default());
    }
}
