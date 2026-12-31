//! Loads the built library through the Station's plugin host, so the models cross the real
//! Guatiao boundary.

use ai6::station::plugins::Plugins;

fn plugins() -> Plugins {
    Plugins::scan(&[built("ai6-secret-system")])
}

fn config(settings: &str) -> ai6::guatiao::Value {
    let table: toml::Table = toml::from_str(settings).unwrap();
    ai6::provider_settings::table_value(&table).unwrap()
}

#[test]
fn the_library_loads_as_a_secret_provider_with_its_typed_settings() {
    let plugins = plugins();
    assert!(
        plugins
            .secret_providers()
            .iter()
            .any(|provider| provider.id == "system"),
        "{:?}",
        plugins.scan_summary()
    );
    let schema =
        ai6::guatiao::schema::read::SchemaRef::new(plugins.config_schema("system").unwrap())
            .unwrap();
    for name in ["service", "program", "timeout_secs"] {
        assert!(schema.find(name).is_some(), "{name}");
    }
    let closed: &ai6::guatiao::Map = schema.as_value().try_into().unwrap();
    let closed = closed.get("additionalProperties").unwrap();
    assert_eq!(bool::try_from(closed), Ok(false));
}

#[test]
fn a_setting_it_does_not_have_is_refused_and_the_message_does_not_quote_it() {
    let plugins = plugins();
    let refused = plugins.secret_provider(
        "system",
        Some(&config("service = \"x\"\npassword = \"planted-0451\"")),
    );
    let error = refused.err().expect("an unknown setting is refused");
    assert!(!format!("{error:?} {error}").contains("planted-0451"));
    let zero = plugins.secret_provider("system", Some(&config("timeout_secs = 0")));
    assert!(zero.is_err());
}

#[test]
fn the_schema_refuses_a_setting_out_of_its_range_by_name() {
    let plugins = plugins();
    let schema = plugins.config_schema("system").unwrap();
    let refused =
        ai6::provider_settings::check_settings("system", schema, &config("timeout_secs = 0"))
            .unwrap_err();
    assert!(
        refused.contains("setting \"timeout_secs\"") && refused.contains("between 1 and"),
        "{refused}"
    );
}

#[cfg(target_os = "linux")]
mod linux {
    use std::os::unix::fs::PermissionsExt;
    use std::path::Path;
    use std::time::{Duration, Instant};

    use ai6::SecretFields;
    use ai6::directorates::q::SecretKeeper;

    use super::*;

    const PLANTED: &str = "planted-0451-value";

    /// A `secret-tool` that keeps entries as files beside itself and logs its arguments.
    fn fake_tool(dir: &Path) -> String {
        std::fs::create_dir_all(dir.join("store")).unwrap();
        let path = dir.join("secret-tool");
        std::fs::write(
            &path,
            "#!/bin/sh\n\
             here=$(dirname \"$0\")\n\
             echo \"$@\" >> \"$here/argv.log\"\n\
             case \"$1\" in\n\
             lookup)\n\
               [ \"$5\" = hang ] && exec sleep 30\n\
               [ \"$5\" = broken ] && { echo 'no bus' >&2; exit 1; }\n\
               f=\"$here/store/$3.$5\"\n\
               if [ -f \"$f\" ]; then cat \"$f\"; exit 0; fi\n\
               exit 1;;\n\
             store) cat > \"$here/store/$5.$7\"; exit 0;;\n\
             esac\n\
             exit 2\n",
        )
        .unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
        path.display().to_string()
    }

    fn keeper(plugins: &Plugins, tool: &str, extra: &str) -> SecretKeeper {
        let built = plugins
            .secret_provider(
                "system",
                Some(&config(&format!(
                    "service = \"test\"\nprogram = {tool:?}\n{extra}"
                ))),
            )
            .unwrap();
        SecretKeeper::new(built).unwrap()
    }

    #[test]
    fn a_value_goes_in_on_standard_input_and_out_on_standard_output() {
        let dir = tempfile::tempdir().unwrap();
        let tool = fake_tool(dir.path());
        let keeper = keeper(&plugins(), &tool, "");
        keeper
            .store("forge", &SecretFields::default(), PLANTED, None)
            .unwrap();
        let read = keeper.read("forge", &SecretFields::default()).unwrap();
        assert_eq!(read.value.expose(), PLANTED);
        let missing = keeper
            .read("absent", &SecretFields::default())
            .err()
            .unwrap();
        assert_eq!(missing.status, ai6::guatiao::Status::GUATIAO_ERR_NOT_FOUND);

        let argv = std::fs::read_to_string(dir.path().join("argv.log")).unwrap();
        assert!(argv.contains("store --label"), "{argv}");
        assert!(!argv.contains(PLANTED), "a value must never be an argument");
    }

    #[test]
    fn a_tool_that_complains_is_an_error_not_a_missing_entry() {
        let dir = tempfile::tempdir().unwrap();
        let tool = fake_tool(dir.path());
        let keeper = keeper(&plugins(), &tool, "");
        let failed = keeper
            .read("broken", &SecretFields::default())
            .err()
            .unwrap();
        assert_ne!(failed.status, ai6::guatiao::Status::GUATIAO_ERR_NOT_FOUND);
        assert!(!format!("{failed:?}").contains("no bus"));
    }

    #[test]
    fn a_tool_that_does_not_answer_is_stopped_at_the_deadline() {
        let dir = tempfile::tempdir().unwrap();
        let tool = fake_tool(dir.path());
        let keeper = keeper(&plugins(), &tool, "timeout_secs = 1");
        let began = Instant::now();
        let failed = keeper.read("hang", &SecretFields::default());
        assert!(failed.is_err());
        assert!(began.elapsed() < Duration::from_secs(20));
    }

    #[test]
    fn a_missing_program_says_so() {
        let keeper = keeper(&plugins(), "/nonexistent/secret-tool", "");
        let failed = keeper.read("k", &SecretFields::default()).err().unwrap();
        assert_eq!(failed.status, ai6::guatiao::Status::GUATIAO_ERR_INTERNAL);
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
