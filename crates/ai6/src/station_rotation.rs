// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Operator activation of a replacement for this Station's sealing certificate.

use std::fs::{self, OpenOptions};
use std::io;
use std::net::{SocketAddr, TcpListener};
use std::path::Path;
use std::sync::Arc;

use ai6::directorates::q::sealing::{
    CERTIFICATE_FILE, PREVIOUS_CERTIFICATE_FILE, Purpose, Revocation, SEALING_KEY_FILE,
    SIGNING_KEY_FILE, SealingKey, SigningKey, StationCertificate, StationCredential,
    StationIdentity, TRUST_FILE, TrustFile, Vault, clear_previous_station_certificate,
    create_private_file, publish_revocation, publish_station_rotation, station_certificate,
    station_certificate_revision, station_subject, write_sealing_file,
};
use ai6::directorates::registry::backend::RegistryBackend;

use crate::{BootstrapArg, Opens, load_bootstrap, open_station, publisher_config, station_of};

pub(crate) fn activate(
    bootstrap: &BootstrapArg,
    opens: Opens,
    path: &Path,
    force: bool,
    now: f64,
) -> Result<String, String> {
    let located = load_bootstrap(bootstrap)?;
    let opened = open_station(&located, opens)?;
    let station = station_of(&located, &opened);
    let gateway = publisher_config(&located)?
        .ok_or("configure [unex] url and station_token for this Station first")?;
    activate_with(
        &opened.registry,
        &opened.identity_dir,
        &station,
        path,
        force,
        now,
        |credential, id, serial| gateway.verify_station_credential(credential, id, serial),
    )
}

/// Opens the activation lock for reading only. On Unix a link in its place is refused, since the
/// sealing directory may be one an unprivileged user can write while this runs as root.
fn open_lock(path: &Path) -> io::Result<fs::File> {
    let mut options = OpenOptions::new();
    options.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt as _;
        options.custom_flags(libc::O_NOFOLLOW);
    }
    options.open(path)
}

pub(crate) fn activate_with(
    registry: &Arc<dyn RegistryBackend>,
    identity_dir: &Path,
    station: &str,
    path: &Path,
    force: bool,
    now: f64,
    verify: impl FnOnce(&StationCredential, &str, u64) -> Result<(), String>,
) -> Result<String, String> {
    let local = identity_dir.join(CERTIFICATE_FILE);
    let prev_local = identity_dir.join(PREVIOUS_CERTIFICATE_FILE);
    let candidate = StationCertificate::from_json(
        &fs::read_to_string(path).map_err(|error| format!("{}: {error}", path.display()))?,
    )
    .ok_or("the replacement file holds no Station certificate")?;

    // Serialize issuance hand-offs performed by this command on the same Station host.
    let lock_path = identity_dir.join("sealing.cert.lock");
    if let Err(error) = create_private_file(&lock_path, &[])
        && error.kind() != io::ErrorKind::AlreadyExists
    {
        return Err(error.to_string());
    }
    let lock =
        open_lock(&lock_path).map_err(|error| format!("{}: {error}", lock_path.display()))?;
    fs2::FileExt::lock_exclusive(&lock).map_err(|error| error.to_string())?;

    let key = SealingKey::open_existing(&identity_dir.join(SEALING_KEY_FILE))
        .map_err(|error| error.to_string())?;
    let answers = SigningKey::open_existing(&identity_dir.join(SIGNING_KEY_FILE))
        .map_err(|error| error.to_string())?;
    let trust = TrustFile::open(&identity_dir.join(TRUST_FILE))
        .and_then(|file| file.trust())
        .map_err(|error| error.to_string())?;
    let vault = Vault::builder(registry.clone(), station, Arc::new(key))
        .trust(trust)
        .identity(StationIdentity::new(Arc::new(answers), Some(local.clone())))
        .build();
    let credential = vault.candidate_station_credential(candidate.clone(), now)?;
    let (_, reg_prev, expect) = station_certificate_revision(registry.as_ref(), station)
        .map_err(|error| error.to_string())?;
    let current = vault.renewable_certificate(now)?;
    let subject = station_subject(station);
    let not_revoked =
        |cert: &StationCertificate| !vault.trust().is_revoked(&subject, cert.certificate.serial);
    let kept_prev = match current {
        Some(active) => {
            let old = &active.certificate;
            let new = &candidate.certificate;
            if candidate != active {
                if new.serial <= old.serial {
                    return Err(format!(
                        "the replacement serial must be higher than {}",
                        old.serial
                    ));
                }
                // A prompt key comes with its purpose, so adding one adds that too.
                let mut kept = old.purposes.clone();
                if new.prompt.is_some() {
                    kept.insert(Purpose::SecretPrompts);
                }
                if new.purposes != kept {
                    return Err(
                        "the replacement must preserve the current certificate's purposes"
                            .to_owned(),
                    );
                }
                if !force && new.not_after < old.not_after {
                    return Err(format!(
                        "the replacement expires earlier ({}) than the current certificate ({}): \
                         pass --force to activate it anyway",
                        new.not_after, old.not_after
                    ));
                }
            }
            if new.serial == old.serial {
                reg_prev.filter(not_revoked)
            } else {
                Some(active).filter(not_revoked)
            }
        }
        None => reg_prev.filter(not_revoked),
    };
    let serial = candidate.certificate.serial;
    verify(&credential, station, serial)?;

    audit_intent(
        registry.as_ref(),
        Some(&subject),
        "station.certificate.activate.intent",
        &format!("serial {serial}"),
        now,
    )?;

    // A failed CAS leaves both the Registry and local files untouched so concurrent rotations never
    // overwrite each other silently.
    publish_station_rotation(
        registry.as_ref(),
        &candidate,
        kept_prev.as_ref(),
        expect,
        station,
        now,
    )
    .map_err(|error| error.to_string())?;
    if let Some(prev) = &kept_prev {
        write_sealing_file(&prev_local, prev.to_json().as_bytes())
            .map_err(|error| error.to_string())?;
    } else if let Err(error) = fs::remove_file(&prev_local)
        && error.kind() != io::ErrorKind::NotFound
    {
        return Err(format!("{}: {error}", prev_local.display()));
    }
    write_sealing_file(&local, candidate.to_json().as_bytes())
        .map_err(|error| error.to_string())?;
    audit_outcome(
        registry.as_ref(),
        Some(&subject),
        "station.certificate.activated",
        &format!("serial {serial}"),
        now,
    )?;
    Ok(format!(
        "Universal Exports verified {station} serial {serial}. Activated without a restart.\n"
    ))
}

pub(crate) fn check_revoke_target(
    registry: &dyn RegistryBackend,
    identity_dir: &Path,
    writer: &str,
    subject: &str,
    serial: u64,
    force: bool,
) -> Result<(), String> {
    if !force && let Some(station) = subject.strip_prefix("station:") {
        let reg_serial = station_certificate(registry, station)
            .map_err(|error| error.to_string())?
            .map(|cert| cert.certificate.serial);
        let local_serial = if writer == station {
            fs::read_to_string(identity_dir.join(CERTIFICATE_FILE))
                .ok()
                .and_then(|text| StationCertificate::from_json(&text))
                .map(|cert| cert.certificate.serial)
        } else {
            None
        };
        if reg_serial.max(local_serial) == Some(serial) {
            return Err(format!(
                "serial {serial} is the certificate {station} currently uses: rotate first or \
                 pass --force to revoke it anyway"
            ));
        }
    }
    Ok(())
}

/// What to do besides revoking `serial` of `subject`, when the Registry holds a later certificate of
/// that Station which may name the same keys: a renewal leaves them as they are.
pub(crate) fn still_certified(
    registry: &dyn RegistryBackend,
    subject: &str,
    serial: u64,
) -> Result<Option<String>, String> {
    let Some(station) = subject.strip_prefix("station:") else {
        return Ok(None);
    };
    let (current, previous, _) =
        station_certificate_revision(registry, station).map_err(|error| error.to_string())?;
    let Some(current) = current.map(|held| held.certificate) else {
        return Ok(None);
    };
    let replaced = previous
        .map(|held| held.certificate)
        .filter(|before| before.serial == serial);
    let same = match &replaced {
        Some(before) => before.sealing == current.sealing || before.key == current.key,
        None => true,
    };
    Ok((current.serial > serial && same).then(|| {
        let its = if replaced.is_some() {
            "with"
        } else {
            "perhaps with"
        };
        format!(
            "{station} goes on under serial {}, {its} the same keys. To shut it out, revoke that \
             serial too, with --force\n",
            current.serial
        )
    }))
}

pub(crate) fn publish_revocation_audited(
    registry: &dyn RegistryBackend,
    identity_dir: &Path,
    writer: &str,
    revocation: &Revocation,
    now: f64,
) -> Result<(), String> {
    let station = revocation.subject.strip_prefix("station:");
    let (intent_action, outcome_action) = if station.is_some() {
        (
            "station.certificate.revoke.intent",
            "station.certificate.revoked",
        )
    } else {
        ("certificate.revoke.intent", "certificate.revoked")
    };
    let target = format!("serial {}", revocation.serial);
    audit_intent(
        registry,
        Some(&revocation.subject),
        intent_action,
        &target,
        now,
    )?;
    publish_revocation(registry, revocation, writer, now).map_err(|error| error.to_string())?;
    if let Some(station) = station {
        clear_previous_station_certificate(registry, station, revocation.serial, writer, now)
            .map_err(|error| error.to_string())?;
        if writer == station {
            let prev_local = identity_dir.join(PREVIOUS_CERTIFICATE_FILE);
            if let Ok(text) = fs::read_to_string(&prev_local)
                && StationCertificate::from_json(&text)
                    .is_some_and(|cert| cert.certificate.serial == revocation.serial)
                && let Err(error) = fs::remove_file(&prev_local)
                && error.kind() != io::ErrorKind::NotFound
            {
                return Err(format!("{}: {error}", prev_local.display()));
            }
        }
    }
    audit_outcome(
        registry,
        Some(&revocation.subject),
        outcome_action,
        &target,
        now,
    )?;
    Ok(())
}

fn actor_name() -> String {
    let name = std::env::var("USER")
        .or_else(|_| std::env::var("USERNAME"))
        .ok()
        .filter(|name| !name.is_empty() && !name.chars().any(char::is_control))
        .unwrap_or_else(|| "local".to_owned());
    format!("operator:{name}").chars().take(256).collect()
}

fn write_audit(
    registry: &dyn RegistryBackend,
    resource: Option<&str>,
    action: &str,
    target: &str,
    now: f64,
) -> Result<(), io::Error> {
    registry.record_audit(&ai6::AuditRecord {
        id: format!("station-cert-{}", uuid::Uuid::new_v4().simple()),
        actor: actor_name(),
        action: action.to_owned(),
        operation: String::new(),
        resource: resource.map(str::to_owned),
        target: target.to_owned(),
        at: now,
    })
}

/// What forgetting a Station's sealing marks costs, in the words a person confirms.
fn forgetting_costs(station: &str, path: &Path) -> String {
    format!(
        "{} holds the newest revision Station {station} accepted of every scope key record and \
         value, the certificate serial floors and the requests it acted on. Without it Station \
         {station} refuses no rollback: a Registry restored from a backup, a key record a revoked \
         Station puts back and a request already answered are taken as new. That protection is \
         gone until the Station has read each record again after its next start, which makes new \
         marks from what it then reads; a record it accepts before that is not checked against \
         anything older.",
        path.display()
    )
}

/// Removes this Station's `sealing.marks` and its lock file, after a restored Registry made it
/// refuse every sealed record: refused while the Station is running, as its check-ins or its own
/// address `listen` show, told what protection goes and until when, and confirmed (`yes`, or `ask` answering for a person at a terminal; with
/// neither, refused). The intent is written to the Registry's audit log first, and where that
/// cannot be written nothing is removed.
pub(crate) fn forget_marks(
    registry: &dyn RegistryBackend,
    identity_dir: &Path,
    station: &str,
    listen: SocketAddr,
    yes: bool,
    ask: &mut dyn FnMut(&str) -> Result<bool, String>,
    now: f64,
) -> Result<String, String> {
    use ai6::directorates::q::sealing::MARKS_FILE;
    if station.is_empty() {
        return Err("this Station has no ID: set [station] id in the bootstrap file".to_owned());
    }
    let marks = identity_dir.join(MARKS_FILE);
    let lock = identity_dir.join(format!("{MARKS_FILE}.lock"));
    // A Station that checks in within the Registry's window is running: its marks are in use.
    let window = registry.limits().stations.gone_dark_after.0;
    let running = registry
        .stations(window)
        .map_err(|error| format!("the Registry cannot be read: {error}; the marks are left"))?
        .iter()
        .any(|record| record.station() == station);
    if running {
        return Err(format!(
            "Station {station} checked in to the Registry within the last {}s, so it is running: \
             stop it, wait that long, and run this again; the marks are left",
            window.as_secs()
        ));
    }
    // One cut off from its Registry checks in nowhere and still answers at its own address.
    if TcpListener::bind(listen).is_err_and(|error| error.kind() == io::ErrorKind::AddrInUse) {
        return Err(format!(
            "something listens on {listen}, the address of Station {station}, so the Station may \
             be running without reaching its Registry: stop it and run this again; the marks are \
             left"
        ));
    }
    if !marks.exists() && !lock.exists() {
        return Ok(format!(
            "{} does not exist: Station {station} holds no marks, so there is nothing to forget\n",
            marks.display()
        ));
    }
    let costs = forgetting_costs(station, &marks);
    if !yes {
        let confirmed = ask(&costs)?;
        if !confirmed {
            return Err("not confirmed; the marks are left".to_owned());
        }
    }
    let resource = format!("station:{station}");
    let target = format!("{MARKS_FILE} of station {station}");
    // Nothing is removed without a record of it, and the Registry that cannot be written to says so.
    write_audit(
        registry,
        Some(&resource),
        "station.sealing_marks.forget.intent",
        &target,
        now,
    )
    .map_err(|error| {
        format!(
            "the Registry cannot be written to, so the audit line cannot be: {error}; the marks \
             are left"
        )
    })?;
    for path in [&marks, &lock] {
        match fs::remove_file(path) {
            Ok(()) => {}
            Err(error) if error.kind() == io::ErrorKind::NotFound => {}
            Err(error) => return Err(format!("{}: {error}", path.display())),
        }
    }
    write_audit(
        registry,
        Some(&resource),
        "station.sealing_marks.forgotten",
        &target,
        now,
    )
    .map_err(|error| {
        format!("the marks were removed but the audit line was not written: {error}")
    })?;
    Ok(format!(
        "Removed {} and its lock; audited as station.sealing_marks.forgotten.\n{costs}\nStart Station {station} again.\n",
        marks.display()
    ))
}

fn audit_intent(
    registry: &dyn RegistryBackend,
    resource: Option<&str>,
    action: &str,
    target: &str,
    now: f64,
) -> Result<(), String> {
    write_audit(registry, resource, action, target, now).map_err(|error| {
        format!("could not record the certificate change intent in the audit log; no certificate was changed: {error}")
    })
}

fn audit_outcome(
    registry: &dyn RegistryBackend,
    resource: Option<&str>,
    action: &str,
    target: &str,
    now: f64,
) -> Result<(), String> {
    write_audit(registry, resource, action, target, now).map_err(|error| {
        format!("the certificate change was stored but its audit was not written: {error}")
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use ai6::directorates::q::sealing::{
        Certificate, Trust, previous_station_certificate, publish_station_certificate,
    };
    use ai6::directorates::registry::store::FileRegistry;

    fn setup_station(
        dir: &Path,
        _station: &str,
    ) -> (
        Arc<dyn RegistryBackend>,
        std::path::PathBuf,
        SigningKey,
        SealingKey,
        SigningKey,
    ) {
        let identity_dir = dir.join("state");
        fs::create_dir_all(&identity_dir).unwrap();
        let reg_dir = dir.join("registry");
        let registry: Arc<dyn RegistryBackend> = Arc::new(FileRegistry::open(&reg_dir));
        let root = SigningKey::generate();
        let key = SealingKey::open_or_create(&identity_dir.join(SEALING_KEY_FILE)).unwrap();
        let answers = SigningKey::open_or_create(&identity_dir.join(SIGNING_KEY_FILE)).unwrap();
        TrustFile {
            roots: vec![root.public_key().to_text()],
            ..Default::default()
        }
        .save(&identity_dir.join(TRUST_FILE))
        .unwrap();
        (registry, identity_dir, root, key, answers)
    }

    fn marks_in(dir: &Path) -> (std::path::PathBuf, std::path::PathBuf) {
        let marks = dir.join(ai6::directorates::q::sealing::MARKS_FILE);
        let lock = dir.join("sealing.marks.lock");
        fs::write(&marks, b"marks").unwrap();
        fs::write(&lock, b"").unwrap();
        (marks, lock)
    }

    /// Port 0, which nothing listens on.
    const NOWHERE: SocketAddr =
        SocketAddr::new(std::net::IpAddr::V4(std::net::Ipv4Addr::LOCALHOST), 0);

    fn never(_: &str) -> Result<bool, String> {
        panic!("a confirmation was asked for")
    }

    #[test]
    fn forgetting_marks_removes_them_and_audits_the_intent_and_the_outcome() {
        let dir = tempfile::tempdir().unwrap();
        let (registry, identity_dir, ..) = setup_station(dir.path(), "a");
        let (marks, lock) = marks_in(&identity_dir);
        let said = forget_marks(
            registry.as_ref(),
            &identity_dir,
            "a",
            NOWHERE,
            true,
            &mut never,
            5.0,
        )
        .unwrap();
        assert!(!marks.exists() && !lock.exists());
        assert!(said.contains("until"), "{said}");
        assert!(said.contains("refuses no rollback"), "{said}");
        let actions: Vec<String> = registry
            .list_audit(50)
            .unwrap()
            .into_iter()
            .map(|entry| entry.action)
            .collect();
        for wanted in [
            "station.sealing_marks.forget.intent",
            "station.sealing_marks.forgotten",
        ] {
            assert!(actions.iter().any(|action| action == wanted), "{actions:?}");
        }
    }

    #[test]
    fn marks_of_a_running_station_are_left() {
        let dir = tempfile::tempdir().unwrap();
        let (registry, identity_dir, ..) = setup_station(dir.path(), "a");
        let (marks, _) = marks_in(&identity_dir);
        registry.check_in("a", Default::default()).unwrap();
        let refused = forget_marks(
            registry.as_ref(),
            &identity_dir,
            "a",
            NOWHERE,
            true,
            &mut never,
            5.0,
        )
        .unwrap_err();
        assert!(refused.contains("running"), "{refused}");
        assert!(marks.exists());
        assert!(
            registry.list_audit(10).unwrap().is_empty(),
            "nothing audited"
        );
        // Another Station's check-in does not stop this one's.
        let other = tempfile::tempdir().unwrap();
        let (registry, identity_dir, ..) = setup_station(other.path(), "a");
        marks_in(&identity_dir);
        registry.check_in("b", Default::default()).unwrap();
        forget_marks(
            registry.as_ref(),
            &identity_dir,
            "a",
            NOWHERE,
            true,
            &mut never,
            5.0,
        )
        .unwrap();
    }

    /// It has checked in nowhere for as long as the Registry can tell, and runs.
    #[test]
    fn marks_of_a_station_that_listens_and_reaches_no_registry_are_left() {
        let dir = tempfile::tempdir().unwrap();
        let (registry, identity_dir, ..) = setup_station(dir.path(), "a");
        let (marks, _) = marks_in(&identity_dir);
        let station = TcpListener::bind(NOWHERE).unwrap();
        let listen = station.local_addr().unwrap();
        let forget = || {
            let registry = registry.as_ref();
            forget_marks(registry, &identity_dir, "a", listen, true, &mut never, 5.0)
        };
        let refused = forget().unwrap_err();
        assert!(refused.contains(&listen.to_string()), "{refused}");
        assert!(marks.exists());
        assert!(registry.list_audit(10).unwrap().is_empty());
        drop(station);
        forget().unwrap();
        assert!(!marks.exists());
    }

    #[test]
    fn without_a_yes_a_person_confirms_and_no_terminal_means_no() {
        let dir = tempfile::tempdir().unwrap();
        let (registry, identity_dir, ..) = setup_station(dir.path(), "a");
        let (marks, _) = marks_in(&identity_dir);
        let mut asked = Vec::new();
        let mut decline = |costs: &str| -> Result<bool, String> {
            asked.push(costs.to_owned());
            Ok(false)
        };
        let refused = forget_marks(
            registry.as_ref(),
            &identity_dir,
            "a",
            NOWHERE,
            false,
            &mut decline,
            5.0,
        )
        .unwrap_err();
        assert!(refused.contains("left"), "{refused}");
        assert!(
            asked[0].contains("until"),
            "what goes and until when is said first"
        );
        assert!(marks.exists());
        let mut no_terminal =
            |_: &str| -> Result<bool, String> { Err("run it again with --yes".to_owned()) };
        let refused = forget_marks(
            registry.as_ref(),
            &identity_dir,
            "a",
            NOWHERE,
            false,
            &mut no_terminal,
            5.0,
        )
        .unwrap_err();
        assert!(refused.contains("--yes"), "{refused}");
        assert!(marks.exists());
        assert!(registry.list_audit(10).unwrap().is_empty());
    }

    #[test]
    fn where_the_audit_line_cannot_be_written_the_marks_stay() {
        let dir = tempfile::tempdir().unwrap();
        let (registry, identity_dir, ..) = setup_station(dir.path(), "a");
        let (marks, lock) = marks_in(&identity_dir);
        // A file where the audit directory goes: the Registry cannot be written to.
        fs::create_dir_all(dir.path().join("registry")).unwrap();
        fs::write(
            dir.path().join("registry").join("audit"),
            b"not a directory",
        )
        .unwrap();
        let refused = forget_marks(
            registry.as_ref(),
            &identity_dir,
            "a",
            NOWHERE,
            true,
            &mut never,
            5.0,
        )
        .unwrap_err();
        assert!(refused.contains("audit line cannot be"), "{refused}");
        assert!(marks.exists() && lock.exists());
    }

    #[test]
    fn a_station_with_no_marks_has_nothing_to_forget() {
        let dir = tempfile::tempdir().unwrap();
        let (registry, identity_dir, ..) = setup_station(dir.path(), "a");
        let said = forget_marks(
            registry.as_ref(),
            &identity_dir,
            "a",
            NOWHERE,
            true,
            &mut never,
            5.0,
        )
        .unwrap();
        assert!(said.contains("nothing to forget"), "{said}");
        assert!(registry.list_audit(10).unwrap().is_empty());
    }

    fn issue(
        root: &SigningKey,
        station: &str,
        key: &SealingKey,
        answers: &SigningKey,
        serial: u64,
        window: (f64, f64),
    ) -> StationCertificate {
        StationCertificate {
            certificate: Certificate::issue_station(
                root,
                station,
                &key.public_key().to_text(),
                &answers.public_key(),
                false,
                serial,
                window,
            ),
            issuer: None,
        }
    }

    fn vault_for(registry: &Arc<dyn RegistryBackend>, identity_dir: &Path, station: &str) -> Vault {
        let key = SealingKey::open_existing(&identity_dir.join(SEALING_KEY_FILE)).unwrap();
        let answers = SigningKey::open_existing(&identity_dir.join(SIGNING_KEY_FILE)).unwrap();
        let trust = TrustFile::open(&identity_dir.join(TRUST_FILE))
            .and_then(|file| file.trust())
            .unwrap();
        Vault::builder(registry.clone(), station, Arc::new(key))
            .trust(trust.into_builder().revocation_refresh(0.0).build())
            .identity(StationIdentity::new(
                Arc::new(answers),
                Some(identity_dir.join(CERTIFICATE_FILE)),
            ))
            .build()
    }

    #[cfg(unix)]
    #[test]
    fn a_link_in_place_of_the_activation_lock_is_refused() {
        let dir = tempfile::tempdir().unwrap();
        let (registry, state, root, key, answers) = setup_station(dir.path(), "lnk");
        let now = 1_700_000_000.0;
        let first = issue(&root, "lnk", &key, &answers, 1, (now - 60.0, now + 3600.0));
        let second = issue(&root, "lnk", &key, &answers, 2, (now - 10.0, now + 7200.0));
        write_sealing_file(&state.join(CERTIFICATE_FILE), first.to_json().as_bytes()).unwrap();
        publish_station_certificate(registry.as_ref(), &first, "lnk", now).unwrap();
        let target = dir.path().join("elsewhere");
        fs::write(&target, b"keep").unwrap();
        std::os::unix::fs::symlink(&target, state.join("sealing.cert.lock")).unwrap();

        let candidate_path = dir.path().join("second.cert");
        write_sealing_file(&candidate_path, second.to_json().as_bytes()).unwrap();
        let err = activate_with(
            &registry,
            &state,
            "lnk",
            &candidate_path,
            false,
            now,
            |_, _, _| Ok(()),
        )
        .unwrap_err();
        assert!(err.contains("sealing.cert.lock"), "{err}");
        assert_eq!(fs::read(&target).unwrap(), b"keep");
        assert_eq!(
            fs::read_to_string(state.join(CERTIFICATE_FILE)).unwrap(),
            first.to_json()
        );
    }

    /// The replacement `certify-station --prompt-key` makes for a Station that had none.
    #[test]
    fn a_replacement_may_add_the_prompt_key() {
        use ai6::directorates::q::sealing::PromptKey;
        let dir = tempfile::tempdir().unwrap();
        let (registry, state, root, key, answers) = setup_station(dir.path(), "a");
        let now = 1_700_000_000.0;
        let window = (now - 60.0, now + 3600.0);
        let first = issue(&root, "a", &key, &answers, 1, window);
        write_sealing_file(&state.join(CERTIFICATE_FILE), first.to_json().as_bytes()).unwrap();
        publish_station_certificate(registry.as_ref(), &first, "a", now).unwrap();
        let second = StationCertificate {
            certificate: Certificate::issue_prompt_station(
                &root,
                "a",
                &key.public_key().to_text(),
                &answers.public_key(),
                PromptKey::generate().public_key(),
                false,
                2,
                window,
            ),
            issuer: None,
        };
        let candidate = dir.path().join("second.cert");
        write_sealing_file(&candidate, second.to_json().as_bytes()).unwrap();
        activate_with(&registry, &state, "a", &candidate, false, now, |_, _, _| {
            Ok(())
        })
        .unwrap();
        assert_eq!(
            station_certificate(registry.as_ref(), "a").unwrap(),
            Some(second)
        );
    }

    #[test]
    fn rotation_refuses_earlier_not_after_unless_force_and_keeps_previous_until_revoked() {
        let dir = tempfile::tempdir().unwrap();
        let (registry, state, root, key, answers) = setup_station(dir.path(), "alpha");
        let now = 1_700_000_000.0;
        let first = issue(
            &root,
            "alpha",
            &key,
            &answers,
            1,
            (now - 60.0, now + 3600.0),
        );
        let shorter = issue(
            &root,
            "alpha",
            &key,
            &answers,
            2,
            (now - 10.0, now + 1800.0),
        );
        write_sealing_file(&state.join(CERTIFICATE_FILE), first.to_json().as_bytes()).unwrap();
        publish_station_certificate(registry.as_ref(), &first, "alpha", now).unwrap();

        let candidate_path = dir.path().join("candidate.cert");
        write_sealing_file(&candidate_path, shorter.to_json().as_bytes()).unwrap();

        let err = activate_with(
            &registry,
            &state,
            "alpha",
            &candidate_path,
            false,
            now,
            |_, _, _| Ok(()),
        )
        .unwrap_err();
        assert!(err.contains("--force"), "{err}");
        assert_eq!(
            station_certificate(registry.as_ref(), "alpha").unwrap(),
            Some(first.clone())
        );

        activate_with(
            &registry,
            &state,
            "alpha",
            &candidate_path,
            true,
            now,
            |_, _, _| Ok(()),
        )
        .unwrap();
        assert_eq!(
            station_certificate(registry.as_ref(), "alpha").unwrap(),
            Some(shorter.clone())
        );
        assert_eq!(
            previous_station_certificate(registry.as_ref(), "alpha").unwrap(),
            Some(first.clone())
        );
        assert_eq!(
            fs::read_to_string(state.join(PREVIOUS_CERTIFICATE_FILE)).unwrap(),
            first.to_json()
        );

        // Current certificate is used while healthy; fallback kicks in only if current is unusable.
        let vault = vault_for(&registry, &state, "alpha");
        assert_eq!(vault.own_certificate(now).unwrap(), shorter);

        // Revoking serial 2 makes current unusable, so own_certificate falls back to serial 1.
        let rev2 = Revocation::issue(&root, "station:alpha", 2, now);
        publish_revocation_audited(registry.as_ref(), &state, "alpha", &rev2, now).unwrap();
        assert_eq!(vault.own_certificate(now).unwrap(), first);

        // Revoking the old serial 1 removes both Registry and local previous certificates.
        let rev1 = Revocation::issue(&root, "station:alpha", 1, now);
        publish_revocation_audited(registry.as_ref(), &state, "alpha", &rev1, now).unwrap();
        assert_eq!(
            previous_station_certificate(registry.as_ref(), "alpha").unwrap(),
            None
        );
        assert!(!state.join(PREVIOUS_CERTIFICATE_FILE).exists());
        assert!(vault.own_certificate(now).is_err());
    }

    #[test]
    fn rotation_allows_renewing_an_already_expired_certificate() {
        let dir = tempfile::tempdir().unwrap();
        let (registry, state, root, key, answers) = setup_station(dir.path(), "expired");
        let now = 1_700_000_000.0;
        let old = issue(
            &root,
            "expired",
            &key,
            &answers,
            1,
            (now - 7200.0, now - 600.0),
        );
        let fresh = issue(
            &root,
            "expired",
            &key,
            &answers,
            2,
            (now - 10.0, now + 3600.0),
        );
        write_sealing_file(&state.join(CERTIFICATE_FILE), old.to_json().as_bytes()).unwrap();
        publish_station_certificate(registry.as_ref(), &old, "expired", now - 7200.0).unwrap();

        let vault = vault_for(&registry, &state, "expired");
        assert!(vault.own_certificate(now).is_err());

        let candidate_path = dir.path().join("fresh.cert");
        write_sealing_file(&candidate_path, fresh.to_json().as_bytes()).unwrap();
        activate_with(
            &registry,
            &state,
            "expired",
            &candidate_path,
            false,
            now,
            |_, _, _| Ok(()),
        )
        .unwrap();
        assert_eq!(vault.own_certificate(now).unwrap(), fresh);
    }

    #[test]
    fn rotation_uses_compare_and_swap_on_the_revision_read() {
        let dir = tempfile::tempdir().unwrap();
        let (registry, state, root, key, answers) = setup_station(dir.path(), "cas");
        let now = 1_700_000_000.0;
        let first = issue(&root, "cas", &key, &answers, 1, (now - 60.0, now + 3600.0));
        let second = issue(&root, "cas", &key, &answers, 2, (now - 10.0, now + 7200.0));
        let concurrent = issue(&root, "cas", &key, &answers, 3, (now - 10.0, now + 9000.0));
        write_sealing_file(&state.join(CERTIFICATE_FILE), first.to_json().as_bytes()).unwrap();
        publish_station_certificate(registry.as_ref(), &first, "cas", now).unwrap();

        let candidate_path = dir.path().join("second.cert");
        write_sealing_file(&candidate_path, second.to_json().as_bytes()).unwrap();
        let err = activate_with(
            &registry,
            &state,
            "cas",
            &candidate_path,
            false,
            now,
            |_, _, _| {
                publish_station_certificate(registry.as_ref(), &concurrent, "cas", now)
                    .map_err(|e| e.to_string())
            },
        )
        .unwrap_err();
        assert!(
            err.contains("revision") || err.contains("conflict"),
            "{err}"
        );
        assert_eq!(
            station_certificate(registry.as_ref(), "cas").unwrap(),
            Some(concurrent)
        );
        assert_eq!(
            fs::read_to_string(state.join(CERTIFICATE_FILE)).unwrap(),
            first.to_json()
        );
    }

    #[test]
    fn failed_intent_audit_stops_both_rotation_and_revocation() {
        let dir = tempfile::tempdir().unwrap();
        let (registry, state, root, key, answers) = setup_station(dir.path(), "auditfail");
        let now = 1_700_000_000.0;
        let first = issue(
            &root,
            "auditfail",
            &key,
            &answers,
            1,
            (now - 60.0, now + 3600.0),
        );
        let second = issue(
            &root,
            "auditfail",
            &key,
            &answers,
            2,
            (now - 10.0, now + 7200.0),
        );
        write_sealing_file(&state.join(CERTIFICATE_FILE), first.to_json().as_bytes()).unwrap();
        publish_station_certificate(registry.as_ref(), &first, "auditfail", now).unwrap();

        // Block creating registry/audit directory so record_audit fails.
        fs::write(dir.path().join("registry").join("audit"), b"blocked").unwrap();

        let candidate_path = dir.path().join("second.cert");
        write_sealing_file(&candidate_path, second.to_json().as_bytes()).unwrap();
        let err = activate_with(
            &registry,
            &state,
            "auditfail",
            &candidate_path,
            false,
            now,
            |_, _, _| Ok(()),
        )
        .unwrap_err();
        assert!(err.contains("intent"), "{err}");
        assert_eq!(
            station_certificate(registry.as_ref(), "auditfail").unwrap(),
            Some(first.clone())
        );
        assert_eq!(
            fs::read_to_string(state.join(CERTIFICATE_FILE)).unwrap(),
            first.to_json()
        );

        let rev = Revocation::issue(&root, "station:auditfail", 1, now);
        let rev_err = publish_revocation_audited(registry.as_ref(), &state, "auditfail", &rev, now)
            .unwrap_err();
        assert!(rev_err.contains("intent"), "{rev_err}");
        let trust = Trust::builder(vec![root.public_key()])
            .revocation_refresh(0.0)
            .build();
        assert_eq!(
            trust.refresh_revocations(registry.as_ref(), now).unwrap(),
            0
        );
        assert!(!trust.is_revoked("station:auditfail", 1));
    }

    #[test]
    fn revoke_refuses_current_serial_unless_force() {
        let dir = tempfile::tempdir().unwrap();
        let (registry, state, root, key, answers) = setup_station(dir.path(), "revguard");
        let now = 1_700_000_000.0;
        let first = issue(
            &root,
            "revguard",
            &key,
            &answers,
            1,
            (now - 60.0, now + 3600.0),
        );
        let second = issue(
            &root,
            "revguard",
            &key,
            &answers,
            2,
            (now - 10.0, now + 7200.0),
        );
        write_sealing_file(&state.join(CERTIFICATE_FILE), second.to_json().as_bytes()).unwrap();
        publish_station_certificate(registry.as_ref(), &first, "revguard", now).unwrap();
        publish_station_certificate(registry.as_ref(), &second, "revguard", now).unwrap();

        let err = check_revoke_target(
            registry.as_ref(),
            &state,
            "revguard",
            "station:revguard",
            2,
            false,
        )
        .unwrap_err();
        assert!(
            err.contains("serial 2") && err.contains("revguard"),
            "{err}"
        );
        check_revoke_target(
            registry.as_ref(),
            &state,
            "revguard",
            "station:revguard",
            2,
            true,
        )
        .unwrap();
        check_revoke_target(
            registry.as_ref(),
            &state,
            "revguard",
            "station:revguard",
            1,
            false,
        )
        .unwrap();
        let records = registry.list_audit(10).unwrap();
        assert!(records.is_empty());
        // The second has the keys of the first, so revoking the first alone shuts nobody out.
        let said = still_certified(registry.as_ref(), "station:revguard", 1).unwrap();
        assert!(said.unwrap().contains("under serial 2"));
        let last = still_certified(registry.as_ref(), "station:revguard", 2).unwrap();
        assert_eq!(last, None);
        let other = still_certified(registry.as_ref(), "gateway", 1).unwrap();
        assert_eq!(other, None);
    }
}
