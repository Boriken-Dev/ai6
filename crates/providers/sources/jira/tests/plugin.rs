//! Loads the built provider library through the Station's plugin host, so the models cross
//! the real Guatiao boundary, and runs one poll against a loopback server.

use std::sync::Once;

use ai6::SourcePoll;
use ai6::station::plugins::{PluginBuildError, Plugins};

mod support;
use support::{canned, serve};

static INIT: Once = Once::new();

fn config(settings: &str) -> ai6::guatiao::Value {
    INIT.call_once(|| {
        // SAFETY: runs once, before this test binary reads the environment.
        unsafe { std::env::set_var("AI6_TEST_JIRA_PLUGIN_TOKEN", "plugin-token") };
    });
    let table: toml::Table = toml::from_str(settings).unwrap();
    ai6::provider_settings::table_value(&table).unwrap()
}

/// The cdylib Cargo built.
fn plugins() -> Plugins {
    Plugins::scan(&[built("ai6-source-jira")])
}

#[test]
fn the_built_library_loads_as_a_source_and_serves_a_poll() {
    let plugins = plugins();
    for providers in [plugins.sources(), plugins.trackers()] {
        assert!(
            providers.iter().any(|provider| provider.id == "jira"),
            "{:?}",
            plugins.scan_summary()
        );
    }
    let fake = serve(|_| vec![canned(200, include_str!("fixtures/cloud_page3.json"))]);
    let source = plugins
        .source(
            "jira",
            Some(&config(&format!(
                "site = \"{}\"\nproject = \"GUA\"\nauth = \"bearer\"\n\
                 token_env = \"AI6_TEST_JIRA_PLUGIN_TOKEN\"",
                fake.base
            ))),
        )
        .unwrap();
    let batch = source.poll(SourcePoll { cursor: None }).unwrap();
    assert_eq!(batch.items[0].id, "AI6-23");
}

#[test]
fn the_host_refuses_a_misspelled_setting_before_the_provider_runs() {
    let error = plugins()
        .source(
            "jira",
            Some(&config(
                "site = \"https://x\"\nproject = \"G\"\nlabel = \"x\"",
            )),
        )
        .err()
        .unwrap();
    assert!(
        matches!(error, PluginBuildError::InvalidConfiguration { .. }),
        "{error}"
    );
}

#[test]
fn the_schema_refuses_a_setting_out_of_its_range_by_name() {
    let plugins = plugins();
    let schema = plugins.config_schema("jira").unwrap();
    for zero in [
        "request_timeout_secs",
        "rate_limit_wait_secs",
        "page_size",
        "max_pages",
    ] {
        let refused =
            ai6::provider_settings::check_settings("jira", schema, &config(&format!("{zero} = 0")))
                .unwrap_err();
        assert!(
            refused.contains(&format!("setting \"{zero}\""))
                && (refused.contains("at least 1") || refused.contains("between 1 and")),
            "{refused}"
        );
    }
}

/// The newest build of `package`'s library. A verified load keeps a copy of each library it maps
/// in memory for the life of the process, so a test maps the libraries it uses and not every
/// plugin the target directory holds.
///
/// Where Cargo puts a library depends on its release: `debug/deps/` before 1.100, and
/// `debug/build/<package>/<hash>/out/` for a dependency's since. Each is searched under, in
/// order, `CARGO_TARGET_DIR`, the `target/` of every directory above this package, and the
/// `debug` or `release` directory above the test binary.
fn built(package: &str) -> std::path::PathBuf {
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
