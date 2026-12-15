//! Finds a binary or an example that Cargo built for a test, wherever Cargo put the test binary.
//!
//! Cargo's layout of the directory a test binary runs from has changed between releases
//! (`target/debug/deps/` once, `target/debug/build/<package>/<hash>/out/…` now), so a test never
//! counts parent directories up from `std::env::current_exe()`. It asks here, which looks, in
//! order, at:
//!
//! 1. `CARGO_BIN_EXE_<name>`, which Cargo sets for the integration tests of the package that owns
//!    the binary;
//! 2. `CARGO_TARGET_DIR`, then the `target/` of every directory above this package, each under
//!    `debug/<subdirectory>`;
//! 3. the first `debug` or `release` directory above the test binary.

use std::path::{Path, PathBuf};

/// The file `name` that Cargo built, in `debug/<subdirectory>` of a target directory (the
/// subdirectory is `""` for a binary and `"examples"` for an example), or `None` when it has not
/// been built.
pub(crate) fn built(name: &str, subdirectory: &str) -> Option<PathBuf> {
    let file = format!("{name}{}", std::env::consts::EXE_SUFFIX);
    if subdirectory.is_empty()
        && let Some(path) = std::env::var_os(format!("CARGO_BIN_EXE_{name}"))
            .map(PathBuf::from)
            .filter(|path| path.is_file())
    {
        return Some(path);
    }
    let manifest = Path::new(env!("CARGO_MANIFEST_DIR"));
    let mut targets: Vec<PathBuf> = Vec::new();
    if let Some(directory) = std::env::var_os("CARGO_TARGET_DIR").map(PathBuf::from) {
        if directory.is_absolute() {
            targets.push(directory);
        } else {
            targets.extend(manifest.ancestors().map(|above| above.join(&directory)));
        }
    }
    targets.extend(manifest.ancestors().map(|above| above.join("target")));
    let found = targets
        .iter()
        .map(|target| target.join("debug").join(subdirectory).join(&file))
        .find(|path| path.is_file());
    if found.is_some() {
        return found;
    }
    let exe = std::env::current_exe().ok()?;
    let profile = exe.ancestors().skip(1).find(|directory| {
        directory
            .file_name()
            .is_some_and(|last| last == "debug" || last == "release")
    })?;
    Some(profile.join(subdirectory).join(&file)).filter(|path| path.is_file())
}
