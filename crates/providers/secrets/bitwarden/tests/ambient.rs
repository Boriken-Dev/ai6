//! A credential in this process's own environment never reaches `bw` unless the instance set
//! it. One test, since it changes the environment.

#![cfg(unix)]

use std::os::unix::fs::PermissionsExt;

use ai6::SecretFields;
use ai6::directorates::q::SecretKeeper;
use ai6::station::plugins::Plugins;

#[test]
fn an_inherited_bw_credential_is_not_passed_on() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(
        dir.path().join("item.json"),
        r#"{"login":{"password":"p"}}"#,
    )
    .unwrap();
    let path = dir.path().join("bw");
    std::fs::write(
        &path,
        "#!/bin/sh\n\
         here=$(dirname \"$0\")\n\
         echo \"$1 session=[$BW_SESSION] clientid=[$BW_CLIENTID] password=[$BW_PASSWORD]\" >> \"$here/env.log\"\n\
         case \"$1\" in\n\
         status) echo '{\"status\":\"locked\",\"serverUrl\":null}';;\n\
         unlock) echo unlocked-key;;\n\
         get) cat \"$here/item.json\";;\n\
         esac\n",
    )
    .unwrap();
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();

    // SAFETY: the only test in this binary, so nothing else reads the environment meanwhile.
    unsafe {
        std::env::set_var("BW_SESSION", "ambient-session-0451");
        std::env::set_var("BW_CLIENTID", "ambient-client-0451");
        std::env::set_var("BW_PASSWORD", "ambient-password-0451");
    }

    let plugins = Plugins::scan(&[built("ai6-secret-bitwarden")]);
    let table: toml::Table = toml::from_str(&format!(
        "program = {:?}\npassword = \"configured-master\"",
        path.display().to_string()
    ))
    .unwrap();
    let built = plugins
        .secret_provider(
            "bitwarden",
            Some(&ai6::provider_settings::table_value(&table).unwrap()),
        )
        .unwrap();
    let keeper = SecretKeeper::new(built).unwrap();
    assert_eq!(
        keeper
            .read("anything", &SecretFields::default())
            .unwrap()
            .value
            .expose(),
        "p"
    );

    let log = std::fs::read_to_string(dir.path().join("env.log")).unwrap();
    assert!(!log.contains("ambient"), "{log}");
    assert!(
        log.contains("unlock session=[] clientid=[] password=[configured-master]"),
        "{log}"
    );
    assert!(log.contains("get session=[unlocked-key]"), "{log}");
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
