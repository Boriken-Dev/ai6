//! Shared by this crate's integration tests.

/// The newest build of `package`'s library. A verified load keeps a copy of each library it maps
/// in memory for the life of the process, so a test maps the libraries it uses and not every
/// plugin the target directory holds.
///
/// Where Cargo puts a library depends on its release: `debug/deps/` before 1.100, and
/// `debug/build/<package>/<hash>/out/` for a dependency's since. Each is searched under, in
/// order, `CARGO_TARGET_DIR`, the `target/` of every directory above this package, and the
/// `debug` or `release` directory above the test binary.
pub fn built(package: &str) -> std::path::PathBuf {
    use std::path::{Path, PathBuf};
    let stem = package.replace('-', "_");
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
    let mut profiles: Vec<PathBuf> = targets.iter().map(|target| target.join("debug")).collect();
    if let Ok(exe) = std::env::current_exe()
        && let Some(profile) = exe.ancestors().skip(1).find(|directory| {
            directory
                .file_name()
                .is_some_and(|last| last == "debug" || last == "release")
        })
    {
        profiles.push(profile.to_path_buf());
    }
    profiles
        .iter()
        .find_map(|profile| {
            let mut homes = vec![profile.join("deps"), profile.clone()];
            for dependency in std::fs::read_dir(profile.join("build"))
                .into_iter()
                .flatten()
                .flatten()
            {
                for hash in std::fs::read_dir(dependency.path())
                    .into_iter()
                    .flatten()
                    .flatten()
                {
                    homes.push(hash.path().join("out"));
                }
            }
            homes
                .iter()
                .flat_map(|home| std::fs::read_dir(home).into_iter().flatten().flatten())
                .map(|entry| entry.path())
                .filter(|path| {
                    path.extension()
                        .is_some_and(|extension| extension == std::env::consts::DLL_EXTENSION)
                        && path
                            .file_stem()
                            .and_then(|name| name.to_str())
                            .and_then(|name| {
                                name.strip_prefix(std::env::consts::DLL_PREFIX)
                                    .unwrap_or(name)
                                    .strip_prefix(stem.as_str())
                            })
                            .is_some_and(|rest| rest.is_empty() || rest.starts_with('-'))
                })
                .max_by_key(|path| {
                    std::fs::metadata(path)
                        .and_then(|meta| meta.modified())
                        .ok()
                })
        })
        .unwrap_or_else(|| panic!("the {package} library is built"))
}
