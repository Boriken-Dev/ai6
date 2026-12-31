//! What this crate's tests start or load from other packages. A test does not start Cargo: it
//! looks where the build puts its output and, when a file is missing, fails with the command.

use std::path::{Path, PathBuf};

/// Builds all of it in one set of features: the `ai6` command, the acp handler with its fake
/// agent, the pipe terminal, the git safe house and `ai6ctl`.
const BUILD: &str = "cargo build -p ai6 -p ai6-agent-acp -p ai6-terminal-pipe \
                     -p ai6-safehouse-git -p ai6ctl --features ai6/cli";

/// The program `name` of another package.
pub(crate) fn program(name: &str) -> PathBuf {
    built(&format!("{name}{}", std::env::consts::EXE_SUFFIX))
}

/// The file `name` of another package, from the profile directory this test runs from.
pub(crate) fn built(name: &str) -> PathBuf {
    let profile = profile_directory();
    let path = profile.join(name);
    let release = if profile.ends_with("release") {
        " --release"
    } else {
        ""
    };
    assert!(
        path.is_file(),
        "{} is not built; build it first: `{BUILD}{release}`",
        path.display()
    );
    path
}

/// The profile directory (`debug` or `release`) above this test binary, where Cargo put the
/// binaries and provider libraries built for it.
pub(crate) fn profile_directory() -> PathBuf {
    let exe = std::env::current_exe().unwrap();
    exe.ancestors()
        .skip(1)
        .find(|directory| {
            directory
                .file_name()
                .is_some_and(|name| name == "debug" || name == "release")
        })
        .map(Path::to_path_buf)
        .expect("the test binary runs from a profile directory")
}
