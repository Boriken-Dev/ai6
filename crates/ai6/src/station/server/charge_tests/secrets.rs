//! A charge is given the secrets of its loadouts: a command of its harness reads one by its variable, nothing the
//! Station keeps holds the value, the lease lives as long as the Run, and a change opens the harness again.

use serde_json::json;

use super::station::{acting, answered, audits, call, kit, station_key, turns_of};
use super::*;
use crate::directorates::q::LoadoutCatalog;

const VALUE: &str = "probe-value-7f31c9";
const LOADOUTS: &str = "loadouts = [\"probe\"]\n";
const CATALOG: &str = "[loadout.probe]\nsecrets = ['probe']\n\
                       [secret.probe]\nprovider = 'file'\nkey = 'probe'\nenv = 'PROBE_TOKEN'\n";

/// `state` with the catalog `text`, whose secret files are in `secrets`.
fn cataloged(mut state: DaemonState, secrets: &Path, text: &str) -> DaemonState {
    let catalog = LoadoutCatalog::from_text(crate::bootstrap::format::Format::Toml, text).unwrap();
    state.station.credentials = state
        .station
        .credentials
        .clone()
        .into_builder()
        .secrets_dir(secrets)
        .catalog(catalog)
        .build();
    state
}

/// What a command of the harness prints of `$PROBE_TOKEN`, in the environment the harness was given.
fn probed(environment: &BTreeMap<String, String>) -> String {
    let (shell, flag, line) = if cfg!(windows) {
        ("cmd", "/c", "echo %PROBE_TOKEN%")
    } else {
        ("sh", "-c", "echo $PROBE_TOKEN")
    };
    let mut command = std::process::Command::new(shell);
    command.args([flag, line]).env_remove("PROBE_TOKEN");
    if let Some(value) = environment.get("PROBE_TOKEN") {
        command.env("PROBE_TOKEN", value);
    }
    let output = command.output().unwrap();
    String::from_utf8_lossy(&output.stdout).trim().to_owned()
}

/// Every file under `dir` that holds `value`.
fn holding(dir: &Path, value: &str) -> Vec<std::path::PathBuf> {
    let mut found = Vec::new();
    for entry in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        let path = entry.path();
        if path.is_dir() {
            found.extend(holding(&path, value));
        } else if std::fs::read(&path)
            .is_ok_and(|bytes| String::from_utf8_lossy(&bytes).contains(value))
        {
            found.push(path);
        }
    }
    found
}

/// Has the charge of `tag` run [`probed`] in each turn, and answers what each printed.
fn probing(tag: &str) -> Arc<Mutex<Vec<String>>> {
    let printed: Arc<Mutex<Vec<String>>> = Arc::default();
    let into = printed.clone();
    TURNS.lock().unwrap().insert(
        key(tag),
        Arc::new(move |_: &str, environment: &BTreeMap<String, String>| {
            into.lock().unwrap().push(probed(environment));
        }),
    );
    printed
}

/// Wakes the charge of `tag` and waits until it has taken `count` turns.
async fn turn(state: &DaemonState, tag: &str, count: usize) {
    control(state, tag, "look");
    tend_until(state, "a turn", || turns(state, tag) == count).await;
}

/// The logbook's words of why the harness was opened again, oldest first.
fn reopened(state: &DaemonState, tag: &str) -> Vec<String> {
    record(state, tag)
        .logbook
        .iter()
        .filter(|entry| entry.kind == "reopened")
        .map(|entry| entry.text.clone())
        .collect()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_charge_reads_its_loadouts_secret_in_a_command_and_the_lease_ends_with_its_run() {
    let (root, secrets) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    std::fs::write(secrets.path().join("probe"), VALUE).unwrap();
    let tag = "sec1";
    let state = cataloged(
        station(root.path(), tag, "test", LOADOUTS, ""),
        secrets.path(),
        CATALOG,
    );
    let printed = probing(tag);
    ECHOING.lock().unwrap().insert(key(tag));
    charges::tend(&state, false, true).await;
    turn(&state, tag, 1).await;

    assert_eq!(*printed.lock().unwrap(), [VALUE]);
    let desk = &state.station.credentials;
    assert_eq!(desk.issued_for(&key(tag)), ["probe"]);
    let opened = calls(&key(tag)).remove(0);
    assert!(
        opened
            .context
            .iter()
            .any(|line| line.contains("probe in $PROBE_TOKEN")),
        "{:?}",
        opened.context
    );
    let said = record(&state, tag);
    assert!(
        said.logbook
            .iter()
            .any(|entry| entry.text.contains("the probe is")),
        "the stand-in repeated it: {:?}",
        said.logbook
    );
    charges::close_all(&state).await;
    assert!(desk.issued_for(&key(tag)).is_empty(), "the lease ended");
    assert!(
        !holding(root.path(), "the probe is").is_empty(),
        "the scan sees what the Station kept"
    );
    assert_eq!(
        holding(root.path(), VALUE),
        Vec::<std::path::PathBuf>::new()
    );
    ECHOING.lock().unwrap().remove(&key(tag));
    TURNS.lock().unwrap().remove(&key(tag));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_charge_is_opened_again_when_its_loadout_or_a_secret_changes_and_only_then() {
    let (root, secrets) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let file = secrets.path().join("probe");
    std::fs::write(&file, VALUE).unwrap();
    let tag = "sec2";
    let mut state = cataloged(
        station(root.path(), tag, "test", LOADOUTS, ""),
        secrets.path(),
        CATALOG,
    );
    let printed = probing(tag);
    charges::tend(&state, false, true).await;
    turn(&state, tag, 1).await;
    turn(&state, tag, 2).await;
    assert_eq!(hows(tag), ["start", "message"], "nothing changed");

    std::fs::write(&file, "probe-value-after").unwrap();
    turn(&state, tag, 3).await;
    assert_eq!(hows(tag), ["start", "message", "resume"]);
    assert_eq!(printed.lock().unwrap().last().unwrap(), "probe-value-after");
    let why = reopened(&state, tag);
    assert!(
        why[0].contains("the value of its secret probe changed"),
        "{why:?}"
    );

    let more = CATALOG.replace("['probe']\n", "['probe']\nenv = { REGION = 'north' }\n");
    state = cataloged(state, secrets.path(), &more);
    turn(&state, tag, 4).await;
    assert_eq!(hows(tag), ["start", "message", "resume", "resume"]);
    let why = reopened(&state, tag);
    assert!(why[1].contains("its loadout changed"), "{why:?}");
    charges::close_all(&state).await;
    TURNS.lock().unwrap().remove(&key(tag));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_charge_works_without_a_secret_that_cannot_be_read_and_gets_it_once_it_can() {
    let (root, secrets) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let tag = "sec3";
    let state = cataloged(
        station(root.path(), tag, "test", LOADOUTS, ""),
        secrets.path(),
        CATALOG,
    );
    let printed = probing(tag);
    charges::tend(&state, false, true).await;
    turn(&state, tag, 1).await;
    let opened = calls(&key(tag)).remove(0);
    assert!(
        opened
            .context
            .iter()
            .any(|line| line.contains("You are without these secrets of your loadout: probe (")),
        "{:?}",
        opened.context
    );
    turn(&state, tag, 2).await;
    assert_eq!(hows(tag), ["start", "message"], "it is still not there");

    std::fs::write(secrets.path().join("probe"), VALUE).unwrap();
    turn(&state, tag, 3).await;
    assert_eq!(printed.lock().unwrap().last().unwrap(), VALUE);
    let why = reopened(&state, tag);
    assert!(why[0].contains("its secret probe can be read"), "{why:?}");
    charges::close_all(&state).await;
    TURNS.lock().unwrap().remove(&key(tag));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_station_charge_uses_a_secret_in_a_host_act_and_no_record_of_it_holds_the_value() {
    let (root, secrets) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    std::fs::write(secrets.path().join("probe"), VALUE).unwrap();
    let (tag, site) = ("sec4", "stn-sec4");
    let state = cataloged(
        kit(root.path(), tag, site, (LOADOUTS, false), ""),
        secrets.path(),
        CATALOG,
    );
    let me = station_key(site);
    let key = me.clone();
    acting(me.clone(), move |tools, event| {
        if event["kind"] != "control" {
            return;
        }
        let argv = if cfg!(windows) {
            json!(["cmd", "/c", "echo", VALUE])
        } else {
            json!(["echo", VALUE])
        };
        call(
            tools,
            &key,
            "host_exec",
            json!({"target": "local", "argv": argv, "reason": format!("to try {VALUE}")}),
        );
        call(
            tools,
            &key,
            "notify_person",
            json!({"title": "A key works", "text": format!("the key is {VALUE}")}),
        );
    });
    charges::tend(&state, false, true).await;
    super::station::wake(&state, &format!("station:{site}"), "use the key");
    tend_until(&state, "the acts", || {
        !answered(&me, "notify_person").is_empty()
            && turns_of(&state, &format!("station:{site}")) >= 1
    })
    .await;

    let ran = &answered(&me, "host_exec")[0];
    assert!(ran.contains(VALUE), "the act ran with the value: {ran}");
    assert!(audits(&state, "station.host.act") >= 1);
    assert_eq!(audits(&state, credentials::LEASED_ACTION), 1);
    assert!(
        !holding(root.path(), "the key is").is_empty(),
        "the notice was filed"
    );
    charges::close_all(&state).await;
    assert_eq!(
        holding(root.path(), VALUE),
        Vec::<std::path::PathBuf>::new()
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_charges_lease_is_renewed_while_its_run_lives() {
    let (root, secrets) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    std::fs::write(secrets.path().join("probe"), VALUE).unwrap();
    let tag = "sec5";
    let mut state = cataloged(
        station(root.path(), tag, "test", LOADOUTS, ""),
        secrets.path(),
        CATALOG,
    );
    let mut limits = state.station.limits().clone();
    limits.secrets.lease_ttl = crate::bounds::Seconds::new(1);
    state.station = state.station.clone().into_builder().limits(limits).build();
    charges::tend(&state, false, true).await;
    turn(&state, tag, 1).await;
    for _ in 0..3 {
        tokio::time::sleep(Duration::from_millis(500)).await;
        credentials::revoke_lapsed(&state);
        assert_eq!(state.station.credentials.issued_for(&key(tag)), ["probe"]);
    }
    charges::close_all(&state).await;
    assert!(state.station.credentials.issued_for(&key(tag)).is_empty());
}
