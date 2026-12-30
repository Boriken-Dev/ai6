//! What a new Station's host is given: its places, its bootstrap file and the release.

use super::*;

fn facts(root: bool) -> Facts {
    Facts::parse(&format!(
        "arch\tx86_64\nuid\t{}\nuser\tworker\nhome\t/home/worker\nmachine\tan-other-machine\nsystemd\tyes\n",
        if root { 0 } else { 1000 }
    ))
}

/// Headquarters' bootstrap file, read as a program reads its own.
fn own(dir: &Path, text: &str) -> Located<Bootstrap> {
    let path = dir.join(FILE_NAME);
    std::fs::write(&path, text).unwrap();
    Bootstrap::find(Some(&path)).unwrap()
}

/// `path` as a TOML literal string.
fn literal(path: &Path) -> String {
    format!("'{}'", path.display())
}

#[test]
fn a_host_is_what_the_look_printed_and_an_account_without_root_keeps_its_own_places() {
    let account = facts(false);
    assert!(!account.root && account.systemd && !account.is_here());
    assert_eq!((&*account.arch, &*account.user), ("x86_64", "worker"));
    let places = Places::of(&account, None).unwrap();
    assert_eq!(places.bootstrap(), "/home/worker/.config/ai6/ai6.cfg");
    assert_eq!(
        places.unit("ai6-station.service"),
        "/home/worker/.config/systemd/user/ai6-station.service"
    );
    let unit = places.unit_text("east");
    assert!(
        places.user_units && unit.contains("WantedBy=default.target"),
        "{unit}"
    );
    assert!(
        unit.contains(
            "ExecStart=\"/home/worker/.local/share/ai6/current/bin/ai6\" serve --config \"/home/worker/.config/ai6/ai6.cfg\"\n"
        ),
        "{unit}"
    );
    let system = Places::of(&facts(true), Some("/srv/ai6".to_owned())).unwrap();
    assert_eq!(
        (&*system.install, &*system.config),
        ("/srv/ai6", "/etc/ai6")
    );
    assert!(!system.user_units && system.unit_text("east").contains("multi-user.target"));
    for bad in ["relative", "/srv/a%n", "/srv/a\"b"] {
        assert!(
            Places::of(&facts(true), Some(bad.to_owned())).is_err(),
            "{bad}"
        );
    }
}

#[test]
fn a_new_stations_bootstrap_file_opens_the_same_database_with_secrets_in_files_beside_it() {
    let dir = tempfile::tempdir().unwrap();
    let (password, root) = (dir.path().join("password"), dir.path().join("root.pem"));
    std::fs::write(&password, "s3cret").unwrap();
    std::fs::write(&root, "a certificate").unwrap();
    let headquarters = own(
        dir.path(),
        &format!(
            "[provider]\nlocation = 'postgres://ai6@db.example/ai6?sslmode=verify-full&sslrootcert={}'\n\
             password = {{ provider = 'file', key = {} }}\n[registry]\nheadquarters_lease = 90\n[station]\nid = 'hq'\n",
            root.display(),
            literal(&password),
        ),
    );
    let gateway = Gateway {
        origin: "https://ai6.example/".parse().unwrap(),
        token: Zeroizing::new("the-station-token".to_owned()),
    };
    let places = Places::of(&facts(false), None).unwrap();
    let listen = "127.0.0.1:7999".parse().unwrap();
    let written = write_bootstrap(
        &headquarters,
        Some(&gateway),
        &places,
        ("east", Some(listen)),
        false,
    )
    .unwrap();
    assert_eq!(written.unpublished, None);
    for secret in ["s3cret", "the-station-token"] {
        assert!(!written.text.contains(secret));
    }
    let carried: Vec<(&str, &[u8])> = written
        .carried
        .iter()
        .map(|file| (file.name, &file.bytes[..]))
        .collect();
    assert_eq!(
        carried,
        [
            ("db-ca.pem", &b"a certificate"[..]),
            ("db-password", b"s3cret"),
            ("station-token", b"the-station-token"),
        ]
    );
    assert_eq!(
        station_of(&written.text),
        Some(("east".to_owned(), Some(listen)))
    );
    let read: Bootstrap = format::read(Path::new(FILE_NAME), &written.text).unwrap();
    let location = read.provider.location.unwrap();
    assert!(
        location.starts_with("postgres://ai6@db.example/ai6?")
            && location.contains("db-ca.pem")
            && !location.contains(&*root.to_string_lossy()),
        "{location}"
    );
    assert_eq!(read.unex.url.as_deref(), Some("https://ai6.example/"));
    assert_eq!(read.registry.location, None);
    assert_eq!(
        read.registry.headquarters_lease,
        Some(crate::bounds::Seconds::new(90))
    );
}

#[test]
fn what_another_host_cannot_open_is_refused_or_left_out_and_said() {
    let dir = tempfile::tempdir().unwrap();
    let places = Places::of(&facts(false), None).unwrap();
    let write = |text: &str, gateway: Option<&Gateway>, here: bool| {
        write_bootstrap(
            &own(dir.path(), text),
            gateway,
            &places,
            ("east", None),
            here,
        )
    };
    let file = "[provider]\nlocation = 'sqlite:ai6.db'\n[station]\nid = 'hq'\n";
    let refused = |text: &str| write(text, None, false).err().unwrap();
    assert!(refused(file).contains("PostgreSQL"));
    let loopback = "[provider]\nlocation = 'postgres://ai6@127.0.0.1/ai6'\n[station]\nid = 'hq'\n";
    assert!(refused(loopback).contains("loopback"));
    // The same machine opens both.
    assert!(write(file, None, true).is_ok() && write(loopback, None, true).is_ok());
    let gateway = Gateway {
        origin: "http://127.0.0.1:7080/".parse().unwrap(),
        token: Zeroizing::new("the-station-token".to_owned()),
    };
    let shared = "[provider]\nlocation = 'postgres://ai6@db.example/ai6'\n[station]\nid = 'hq'\n";
    let written = write(shared, Some(&gateway), false).unwrap();
    assert!(written.unpublished.is_some() && !written.text.contains("[unex]"));
    let written = write(shared, Some(&gateway), true).unwrap();
    assert!(written.unpublished.is_none() && written.text.contains("[unex]"));
}

#[test]
fn a_release_is_named_by_its_files_and_says_when_it_is_for_another_cpu() {
    let dir = tempfile::tempdir().unwrap();
    assert!(Release::in_dir(dir.path()).unwrap_err().contains("bin/ai6"));
    let mut program = b"\x7fELF".to_vec();
    program.resize(18, 0);
    program.extend([0x3e, 0, 1, 2]);
    std::fs::create_dir_all(dir.path().join("bin")).unwrap();
    std::fs::create_dir_all(dir.path().join("lib/ai6")).unwrap();
    std::fs::write(dir.path().join("bin/ai6"), &program).unwrap();
    std::fs::write(dir.path().join("lib/ai6/libone.so"), "one").unwrap();
    let release = Release::in_dir(dir.path()).unwrap();
    let files: Vec<(&str, bool)> = release
        .files
        .iter()
        .map(|(file, _)| (file.path.as_str(), file.executable))
        .collect();
    assert_eq!(files, [("bin/ai6", true), ("lib/ai6/libone.so", false)]);
    assert_eq!(release.misfit("x86_64"), None);
    assert!(release.misfit("aarch64").unwrap().contains("x86_64"));
    let manifest: Manifest = serde_json::from_slice(&release.manifest().unwrap()).unwrap();
    assert_eq!(manifest.release, release.id);
    assert_eq!(Release::in_dir(dir.path()).unwrap().id, release.id);
    std::fs::write(dir.path().join("lib/ai6/libone.so"), "two").unwrap();
    assert_ne!(Release::in_dir(dir.path()).unwrap().id, release.id);
}
