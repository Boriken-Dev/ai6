//! Loads the built provider library through the Station's plugin host, so the models cross
//! the real Guatiao boundary, and checks that the host validates its settings.

use ai6::TheaterMaker;
use ai6::station::plugins::{PluginBuildError, Plugins};

/// The cdylib is built into the directory that holds this test binary.
fn plugins() -> Plugins {
    Plugins::scan(&[built("ai6-theater-container")])
}

fn config(settings: &str) -> ai6::guatiao::Value {
    let table: toml::Table = toml::from_str(settings).unwrap();
    ai6::provider_settings::table_value(&table).unwrap()
}

#[test]
fn the_built_library_loads_as_a_theater_provider_and_declares_what_its_theaters_do() {
    let plugins = plugins();
    assert!(
        plugins
            .theater_providers()
            .iter()
            .any(|provider| provider.id == "ephemeral-container" && provider.unavailable.is_none()),
        "{:?}",
        plugins.scan_summary()
    );
    let maker = TheaterMaker::new(
        plugins
            .theater_provider(
                "ephemeral-container",
                Some(&config("image = \"fedora:44\"\nengine = \"podman\"\n")),
            )
            .unwrap(),
    );
    let declared = maker.capabilities().unwrap();
    assert_eq!(
        (
            declared.terminal,
            declared.run,
            declared.files,
            declared.forward,
            declared.os.as_deref()
        ),
        (false, true, true, false, Some("linux"))
    );
}

#[test]
fn a_misspelled_or_missing_setting_is_refused_when_the_provider_is_built() {
    for settings in ["engine = \"podman\"\n", "image = \"i\"\nimag = \"x\"\n"] {
        let error = plugins()
            .theater_provider("ephemeral-container", Some(&config(settings)))
            .err()
            .unwrap();
        assert!(
            matches!(error, PluginBuildError::InvalidConfiguration { .. }),
            "{error}"
        );
    }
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
