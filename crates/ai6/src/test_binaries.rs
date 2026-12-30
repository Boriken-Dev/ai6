//! Finds a binary, an example or a library that Cargo built for a test, wherever Cargo put the
//! test binary.
//!
//! Cargo's layout of the directory a test binary runs from has changed between releases
//! (`target/debug/deps/` once, `target/debug/build/<package>/<hash>/out/…` now), so a test never
//! counts parent directories up from `std::env::current_exe()`, and never reads the directory the
//! test binary sits in for a library. It asks here, which looks, in order, at:
//!
//! 1. `CARGO_BIN_EXE_<name>`, which Cargo sets for the integration tests of the package that owns
//!    the binary (binaries only);
//! 2. `CARGO_TARGET_DIR`, then the `target/` of every directory above this package, each under
//!    `debug/<subdirectory>` (for a library, `debug/deps/` and `debug/build/<package>/<hash>/out/`);
//! 3. the first `debug` or `release` directory above the test binary.
//!
//! A program of another package is looked for in the last of these alone (`beside`), so a test never
//! runs one left from a build of another profile.
//!
//! Each test crate that includes this file uses some of it.
#![allow(dead_code)]

use std::path::{Path, PathBuf};

/// The target directories a test may have been built into, in the order they are tried.
fn targets() -> Vec<PathBuf> {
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
    targets
}

/// The first `debug` or `release` directory above the test binary.
fn profile() -> Option<PathBuf> {
    let exe = std::env::current_exe().ok()?;
    exe.ancestors()
        .skip(1)
        .find(|directory| {
            directory
                .file_name()
                .is_some_and(|last| last == "debug" || last == "release")
        })
        .map(Path::to_path_buf)
}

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
    let found = targets()
        .iter()
        .map(|target| target.join("debug").join(subdirectory).join(&file))
        .find(|path| path.is_file());
    if found.is_some() {
        return found;
    }
    Some(profile()?.join(subdirectory).join(&file)).filter(|path| path.is_file())
}

/// The program `name` of another package, from the profile directory this test runs from. A test
/// does not start Cargo: when the program is missing it fails with the `command` that builds it.
pub(crate) fn beside(name: &str, command: &str) -> PathBuf {
    let profile = profile().expect("the test binary runs from a profile directory");
    let path = profile.join(format!("{name}{}", std::env::consts::EXE_SUFFIX));
    let release = if profile.ends_with("release") {
        " --release"
    } else {
        ""
    };
    assert!(
        path.is_file(),
        "{} is not built; build it first: `{command}{release}`",
        path.display()
    );
    path
}

/// The `debug` (or `release`) directories that may hold the libraries Cargo built, in the order
/// they are tried: each target's `debug`, then the test binary's profile directory.
fn profiles() -> Vec<PathBuf> {
    let mut profiles: Vec<PathBuf> = targets()
        .iter()
        .map(|target| target.join("debug"))
        .collect();
    profiles.extend(profile());
    profiles
}

/// The directories of `profile` that may hold a library: `deps/` (Cargo before 1.100 puts every
/// library there), each `build/<package>/<hash>/out/` (newer Cargo puts the ones a dependency
/// builds there) and `profile` itself (where a package's own final library is copied).
fn library_homes(profile: &Path) -> Vec<PathBuf> {
    let mut homes = vec![profile.join("deps")];
    let packages = std::fs::read_dir(profile.join("build"))
        .into_iter()
        .flatten()
        .flatten();
    for package in packages {
        let hashes = std::fs::read_dir(package.path())
            .into_iter()
            .flatten()
            .flatten();
        homes.extend(hashes.map(|hash| hash.path().join("out")));
    }
    homes.push(profile.to_path_buf());
    homes
}

/// The libraries in `directory` whose file name contains `fragment` (every library for `""`).
fn libraries_in(directory: &Path, fragment: &str) -> Vec<PathBuf> {
    let Ok(entries) = std::fs::read_dir(directory) else {
        return Vec::new();
    };
    entries
        .filter_map(|entry| entry.ok().map(|entry| entry.path()))
        .filter(|path| {
            path.is_file()
                && path
                    .extension()
                    .is_some_and(|extension| extension == std::env::consts::DLL_EXTENSION)
                && path
                    .file_name()
                    .is_some_and(|name| name.to_string_lossy().contains(fragment))
        })
        .collect()
}

/// The libraries of the first profile directory that holds any whose file name contains `fragment`.
fn libraries(fragment: &str) -> Option<(PathBuf, Vec<PathBuf>)> {
    profiles().into_iter().find_map(|profile| {
        let found: Vec<PathBuf> = library_homes(&profile)
            .iter()
            .flat_map(|home| libraries_in(home, fragment))
            .collect();
        (!found.is_empty()).then_some((profile, found))
    })
}

fn modified(path: &Path) -> Option<std::time::SystemTime> {
    std::fs::metadata(path)
        .and_then(|meta| meta.modified())
        .ok()
}

/// A directory holding the libraries Cargo built (the access and provider plugins the
/// dev-dependencies name), for a test that scans for plugins: `deps/` when Cargo puts them all
/// there, otherwise a directory of links to the newest of each, since newer Cargo spreads them
/// over `build/<package>/<hash>/out/`. `None` when none is built.
pub(crate) fn library_directory() -> Option<PathBuf> {
    let (profile, found) = libraries("")?;
    let deps = profile.join("deps");
    if !libraries_in(&deps, "").is_empty() {
        return Some(deps);
    }
    let mut newest: std::collections::BTreeMap<std::ffi::OsString, PathBuf> =
        std::collections::BTreeMap::new();
    for path in found {
        let name = path.file_name()?.to_owned();
        if newest
            .get(&name)
            .is_none_or(|held| modified(held) < modified(&path))
        {
            newest.insert(name, path);
        }
    }
    let directory = profile
        .join("plugin-libraries")
        .join(std::process::id().to_string());
    std::fs::create_dir_all(&directory).ok()?;
    for (name, path) in newest {
        let link = directory.join(name);
        if !link.exists() {
            std::fs::hard_link(&path, &link)
                .or_else(|_| std::fs::copy(&path, &link).map(|_| ()))
                .ok()?;
        }
    }
    Some(directory)
}

/// The newest library whose file name contains `fragment`, or `None` when none is built. The
/// newest, since a target directory that outlived a Guatiao move holds older builds, which declare
/// another ABI.
pub(crate) fn built_library(fragment: &str) -> Option<PathBuf> {
    libraries(fragment)?
        .1
        .into_iter()
        .max_by_key(|path| modified(path))
}
