//! Loads the built provider library through the Station's plugin host, so the models cross
//! the real Guatiao boundary, and runs one poll and one post against a loopback server.

use std::sync::Once;

use ai6::station::plugins::{PluginBuildError, Plugins};
use ai6::{SourcePoll, TrackerPost};

mod support;
use support::{canned, serve};

const TOKEN_VAR: &str = "AI6_TEST_GITHUB_PLUGIN_TOKEN";
static INIT: Once = Once::new();

fn config(settings: &str) -> ai6::guatiao::Value {
    INIT.call_once(|| {
        // SAFETY: runs once, before this test binary reads the environment.
        unsafe { std::env::set_var(TOKEN_VAR, "plugin-token") };
    });
    let table: toml::Table = toml::from_str(settings).unwrap();
    ai6::provider_settings::table_value(&table).unwrap()
}

/// The cdylib Cargo built.
fn plugins() -> Plugins {
    Plugins::scan(&[built("ai6-source-github")])
}

#[test]
fn the_built_library_loads_as_a_source_and_a_tracker_and_serves_a_poll_and_a_post() {
    let plugins = plugins();
    for providers in [plugins.sources(), plugins.trackers()] {
        assert!(
            providers.iter().any(|provider| provider.id == "github"),
            "{:?}",
            plugins.scan_summary()
        );
    }

    let fake = serve(|_| {
        vec![
            canned(200, include_str!("fixtures/issues_page2.json")),
            canned(201, include_str!("fixtures/comment_created.json")),
        ]
    });
    let source = plugins
        .source(
            "github",
            Some(&config(&format!(
                "repo = \"o/r\"\ntoken_env = \"{TOKEN_VAR}\"\napi_url = \"{}\"",
                fake.base
            ))),
        )
        .unwrap();

    let batch = source.poll(SourcePoll { cursor: None }).unwrap();
    assert_eq!(batch.items.len(), 1);
    assert_eq!(batch.items[0].id, "o/r#2");
    assert_eq!(batch.cursor.as_deref(), Some("2026-11-01T15:56:02Z"));

    let tracker = plugins
        .tracker(
            "github",
            Some(&config(&format!(
                "repo = \"o/r\"\ntoken_env = \"{TOKEN_VAR}\"\napi_url = \"{}\"",
                fake.base
            ))),
        )
        .unwrap();
    let posted = tracker
        .post(TrackerPost {
            item: "o/r#2".to_owned(),
            body: "The requested work is finished.".to_owned(),
            edit: None,
            marker: None,
        })
        .unwrap();
    assert_eq!(posted.id, "6560483139");
    let requests = fake.requests.lock().unwrap();
    assert_eq!(requests[1].target, "/repos/o/r/issues/2/comments");
}

#[test]
fn the_host_refuses_a_misspelled_setting_before_the_provider_runs() {
    let error = plugins()
        .source("github", Some(&config("repo = \"o/r\"\nlabel = \"x\"")))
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
    let schema = plugins.config_schema("github").unwrap();
    for zero in [
        "request_timeout_secs",
        "rate_limit_wait_secs",
        "page_size",
        "max_pages",
        "landed_reads",
    ] {
        let refused = ai6::provider_settings::check_settings(
            "github",
            schema,
            &config(&format!("{zero} = 0")),
        )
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
