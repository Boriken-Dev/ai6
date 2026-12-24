//! Lays a source build out as a package: the programs in `DIR/bin` and the provider libraries in
//! `DIR/lib/ai6`, where `ai6` and `universal-exports` look for them with no setting.
//!
//! ```text
//! cargo build --workspace --all-features
//! cargo run -p ai6 --features cli --example package -- DIR [--release]
//! ```
//!
//! It copies from the `target/debug` (or `target/release`) directory its own build is in: the
//! programs `ai6`, `ai6ctl` and `universal-exports`, every provider library of this workspace
//! (`ai6_*`, which Cargo puts beside the programs), and the newest build of the library of the
//! host's own accounts, which Cargo builds with this example and keeps under `deps/` (for
//! `--release`, start the example with `cargo run --release`). A release package is the same tree,
//! so installing one is unpacking it.

use std::path::{Path, PathBuf};
use std::process::ExitCode;

const PROGRAMS: [&str; 3] = ["ai6", "ai6ctl", "universal-exports"];
const ACCOUNTS_LIBRARY: &str = "coqui_access_system_plugin";

fn is_library(path: &Path) -> bool {
    path.is_file()
        && path
            .extension()
            .is_some_and(|extension| extension == std::env::consts::DLL_EXTENSION)
}

fn named(path: &Path, fragment: &str) -> bool {
    path.file_name()
        .is_some_and(|name| name.to_string_lossy().contains(fragment))
}

fn entries(directory: &Path) -> Vec<PathBuf> {
    std::fs::read_dir(directory)
        .into_iter()
        .flatten()
        .flatten()
        .map(|entry| entry.path())
        .collect()
}

/// The newest library holding `fragment` in `deps/` or a package's build output.
fn newest(profile: &Path, fragment: &str) -> Option<PathBuf> {
    let mut homes = vec![profile.join("deps")];
    for package in entries(&profile.join("build")) {
        homes.extend(entries(&package).into_iter().map(|hash| hash.join("out")));
    }
    homes
        .iter()
        .flat_map(|home| entries(home))
        .filter(|path| is_library(path) && named(path, fragment))
        .max_by_key(|path| {
            std::fs::metadata(path)
                .and_then(|meta| meta.modified())
                .ok()
        })
}

fn copy(from: &Path, into: &Path) -> Result<(), String> {
    std::fs::create_dir_all(into).map_err(|error| format!("{}: {error}", into.display()))?;
    let name = from.file_name().ok_or("a file with no name")?;
    std::fs::copy(from, into.join(name))
        .map(|_| ())
        .map_err(|error| format!("{}: {error}", from.display()))
}

fn lay_out(directory: &Path, release: bool) -> Result<(), String> {
    let exe = std::env::current_exe().map_err(|error| error.to_string())?;
    let target = exe
        .ancestors()
        .find(|above| {
            above
                .file_name()
                .is_some_and(|name| name == "debug" || name == "release")
        })
        .ok_or("this program is not under a target/debug or target/release directory")?;
    let profile = if release {
        target.with_file_name("release")
    } else {
        target.to_path_buf()
    };
    let (bin, lib) = (directory.join("bin"), directory.join("lib").join("ai6"));
    for program in PROGRAMS {
        let file = profile.join(format!("{program}{}", std::env::consts::EXE_SUFFIX));
        if !file.is_file() {
            return Err(format!(
                "{} is not built: run `cargo build --workspace --all-features` first",
                file.display()
            ));
        }
        copy(&file, &bin)?;
    }
    let providers: Vec<PathBuf> = entries(&profile)
        .into_iter()
        .filter(|path| is_library(path) && named(path, "ai6_"))
        .collect();
    if providers.is_empty() {
        return Err(format!(
            "no provider library is built in {}",
            profile.display()
        ));
    }
    for library in providers {
        copy(&library, &lib)?;
    }
    let accounts = newest(&profile, ACCOUNTS_LIBRARY).ok_or_else(|| {
        format!(
            "the {ACCOUNTS_LIBRARY} library is not built in {}: building this example in the same \
             profile builds it (`cargo run --release` for a release)",
            profile.display()
        )
    })?;
    copy(&accounts, &lib)?;
    holds_what_a_run_needs(&lib)
}

fn main() -> ExitCode {
    let mut directory = None;
    let mut release = false;
    for argument in std::env::args().skip(1) {
        if argument == "--release" {
            release = true;
        } else {
            directory = Some(PathBuf::from(argument));
        }
    }
    let Some(directory) = directory else {
        eprintln!("usage: package DIR [--release]");
        return ExitCode::from(2);
    };
    match lay_out(&directory, release) {
        Ok(()) => {
            println!("laid out in {}", directory.display());
            ExitCode::SUCCESS
        }
        Err(error) => {
            eprintln!("package: {error}");
            ExitCode::FAILURE
        }
    }
}

/// Loads the libraries laid out in `lib` as a Station would, and refuses a package a Run could
/// not use: a handler of which no terminal provider gives its harness what it needs (`pty` for
/// one that may want a terminal, `pipe` for one that speaks JSON), or no safe house.
fn holds_what_a_run_needs(lib: &Path) -> Result<(), String> {
    let plugins = ai6::station::plugins::Plugins::scan(&[lib.to_path_buf()]);
    let held = |providers: Vec<ai6::station::plugins::ProviderInfo>| -> Vec<String> {
        providers.into_iter().map(|provider| provider.id).collect()
    };
    let terminals = held(plugins.terminals());
    let mut lacking = Vec::new();
    for (handler, stdio) in plugins.handlers_without_a_terminal() {
        let (wants, library) = match stdio {
            ai6::HarnessStdio::Json => (ai6::DEFAULT_PIPE, "ai6_terminal_pipe"),
            ai6::HarnessStdio::Terminal => (ai6::DEFAULT_TERMINAL, "ai6_terminal_pty"),
        };
        lacking.push(format!(
            "the handler {handler} needs the terminal provider {wants} (the library {library}), \
             and this package holds {}",
            if terminals.is_empty() {
                "none".to_owned()
            } else {
                terminals.join(", ")
            }
        ));
    }
    if plugins.safehouses().is_empty() {
        lacking.push("no safe house provider (ai6_safehouse_git, ai6_safehouse_copy)".to_owned());
    }
    if lacking.is_empty() {
        return Ok(());
    }
    Err(format!(
        "{} is not enough for a Run: {}; build the workspace with `cargo build --workspace \
         --all-features`, which builds them all",
        lib.display(),
        lacking.join("; ")
    ))
}
