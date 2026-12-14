//! Loads the built handler library through the Station's plugin host.

use ai6::station::plugins::Plugins;

/// The cdylib is built into the directory that holds this test binary.
fn plugins() -> Plugins {
    Plugins::scan(&[built("ai6-agent-acp")])
}

#[test]
fn the_built_library_loads_and_builds_without_settings() {
    let plugins = plugins();
    assert!(
        plugins
            .handlers()
            .iter()
            .any(|provider| provider.id == "acp" && provider.unavailable.is_none()),
        "{:?}",
        plugins.scan_summary()
    );
    plugins
        .handler("acp", None)
        .expect("the acp handler builds without settings");
}

/// The newest build of `package`'s library beside this test binary. A verified load keeps a copy
/// of each library it maps in memory for the life of the process, so a test maps the libraries it
/// uses and not every plugin the target directory holds.
fn built(package: &str) -> std::path::PathBuf {
    let deps = std::env::current_exe()
        .unwrap()
        .parent()
        .unwrap()
        .to_owned();
    let stem = package.replace('-', "_");
    std::fs::read_dir(&deps)
        .unwrap()
        .map(|entry| entry.unwrap().path())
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
        .unwrap_or_else(|| panic!("the {package} library is built beside the test binary"))
}
