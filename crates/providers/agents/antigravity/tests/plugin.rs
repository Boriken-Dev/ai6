//! Loads the built handler library through the Station's plugin host.

use ai6::station::plugins::Plugins;

/// The cdylib Cargo built.
fn plugins() -> Plugins {
    Plugins::scan(&[built("ai6-agent-antigravity")])
}

/// The Agent's `handler_settings` as the roster's table.
fn agent_settings(toml_text: &str) -> ai6::ChosenSettings {
    ai6::ChosenSettings::from_serde(&toml::from_str::<toml::Table>(toml_text).unwrap()).unwrap()
}

#[test]
fn the_built_library_is_built_with_its_default_settings() {
    let plugins = plugins();
    assert!(
        plugins
            .handlers()
            .iter()
            .any(|provider| provider.id == "antigravity" && provider.unavailable.is_none()),
        "{:?}",
        plugins.scan_summary()
    );
    plugins
        .handler("antigravity", None)
        .expect("every setting has a default");
}

#[test]
fn an_agents_settings_reach_the_built_library_and_its_weakenings_come_back() {
    let plugins = plugins();
    let built = plugins
        .handler_from_settings(
            "antigravity",
            &agent_settings("allowed_tools = [\"search_web\"]\n"),
        )
        .expect("the handler reads its settings");
    assert_eq!(
        ai6::station::settings_status::lines(&built.weakenings().unwrap()),
        ["allowed_tools = search_web (default: []): adds it to what its field Runs may call"]
    );
    assert!(
        plugins
            .handler_from_settings("antigravity", &agent_settings("no_such_key = 1\n"))
            .is_err(),
        "an unknown key is refused"
    );
}

/// Whether the library builds with the Station record's `[providers.antigravity]` table.
fn builds_with(config: serde_json::Value) -> bool {
    let configs = std::collections::BTreeMap::from([(
        "antigravity".to_owned(),
        ai6::ChosenSettings::from_serde(&config).unwrap(),
    )]);
    plugins()
        .provider_configs(configs)
        .handler("antigravity", None)
        .is_ok()
}

#[test]
fn the_built_library_reads_its_limits_from_its_configuration() {
    assert!(builds_with(
        serde_json::json!({ "tail_lines": 3, "gate_timeout_secs": 5, "mcp_timeout_secs": -1 })
    ));
    assert!(!builds_with(serde_json::json!({ "tail_lines": "many" })));
    assert!(!builds_with(serde_json::json!({ "no_such_limit": 1 })));
}

/// An Agent's `handler_settings` may not choose the program a Station runs; the station record's
/// `[providers.antigravity]` may.
#[test]
fn an_agent_cannot_set_the_executable_but_the_station_record_can() {
    let plugins = plugins();
    let settings = serde_json::json!({"executable": "elsewhere"});
    let error = plugins
        .handler_from_settings(
            "antigravity",
            &ai6::ChosenSettings::from_serde(&settings).unwrap(),
        )
        .err()
        .expect("an Agent's executable is refused")
        .to_string();
    assert!(
        error.contains("\"antigravity\"")
            && error.contains("\"executable\"")
            && error.contains("Station setting"),
        "{error}"
    );
    let station = ai6::ChosenSettings::from_serde(&settings)
        .unwrap()
        .value()
        .clone();
    plugins
        .handler("antigravity", Some(&station))
        .expect("the station record may set the executable");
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
