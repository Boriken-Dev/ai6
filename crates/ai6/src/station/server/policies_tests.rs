use std::fs;
use std::io;
use std::net::SocketAddr;
use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use tokio::sync::oneshot;

use super::reload::{LiveConfig, RuntimeParts, poll_for_test};
use super::settings_report::{StationEvalInput, evaluate_for_test};
use super::tests::test_state;
use super::{DEFAULT_LEASE, ServeConfig, StationConfig, serve_with_options};
use crate::directorates::m::config::{ConfigProvider, FileProvider};
use crate::directorates::m::roster::Roster;
use crate::directorates::q::sealing::{
    CERTIFICATE_FILE, Certificate, SEALING_KEY_FILE, SIGNING_KEY_FILE, SealingKey, SigningKey,
    StationCertificate, TRUST_FILE, TrustFile, create_private_file,
};
use crate::directorates::registry::store::{FileRegistry, StationStore as _};

const AGENTS: &str = "[agent.007]\nhandler = \"mock-agent\"\npriority = 1\n";

fn enroll_station_sealing(state_dir: &Path, station_id: &str) {
    fs::create_dir_all(state_dir).unwrap();
    let root = SigningKey::generate();
    let key = SealingKey::open_or_create(&state_dir.join(SEALING_KEY_FILE)).unwrap();
    let answers = SigningKey::open_or_create(&state_dir.join(SIGNING_KEY_FILE)).unwrap();
    TrustFile {
        roots: vec![root.public_key().to_text()],
        ..Default::default()
    }
    .save(&state_dir.join(TRUST_FILE))
    .unwrap();
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0.0, |d| d.as_secs_f64());
    let cert = StationCertificate {
        certificate: Certificate::issue_station(
            &root,
            station_id,
            &key.public_key().to_text(),
            &answers.public_key(),
            false,
            1,
            (now - 60.0, now + 3600.0),
        ),
        issuer: None,
    };
    create_private_file(&state_dir.join(CERTIFICATE_FILE), cert.to_json().as_bytes()).unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn a_fresh_station_starts_with_no_findings() {
    let root = tempfile::tempdir().unwrap();
    let state_dir = root.path().join("state");
    enroll_station_sealing(&state_dir, "fresh-station");
    let examples = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples/config");
    let registry = Arc::new(FileRegistry::open(root.path().join("registry")));
    let (stop, stopped) = oneshot::channel::<()>();
    let serving = tokio::spawn(serve_with_options(
        ServeConfig::new(SocketAddr::from(([127, 0, 0, 1], 0)))
            .config_dir(&examples)
            .registry(registry.clone())
            .station_id("fresh-station")
            .station_config(StationConfig::builder().state_dir(state_dir).build()),
        async move {
            let _ = stopped.await;
        },
    ));
    let mut settings = None;
    let deadline = Instant::now() + Duration::from_secs(60);
    while Instant::now() < deadline && !serving.is_finished() {
        if let Some(found) = registry
            .stations(DEFAULT_LEASE)
            .unwrap_or_default()
            .into_iter()
            .find_map(|record| record.into_check_in().common.settings)
        {
            settings = Some(found);
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    let _ = stop.send(());
    serving.await.unwrap().unwrap();
    let settings = settings.expect("Station check-in carries settings status");
    assert_eq!(settings.policy, "default");
    assert!(
        settings.findings.is_empty(),
        "expected no findings for examples/config, got: {:?}",
        settings.findings
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn a_refused_finding_stops_the_start_naming_policy_layer_and_rule() {
    let root = tempfile::tempdir().unwrap();
    let config_dir = root.path().join("config");
    fs::create_dir_all(&config_dir).unwrap();
    fs::write(config_dir.join("agents.toml"), AGENTS).unwrap();
    fs::write(config_dir.join("station.toml"), "[peers]\npin = true\n").unwrap();
    fs::write(
        config_dir.join("policies.toml"),
        "use = \"strict-test\"\n\
         [policy.strict-test]\n\
         from = \"default\"\n\
         [policy.strict-test.rules.station]\n\
         \"peers.pin\" = { expect = \"equal\", value = \"false\", on_unmet = \"refuse\" }\n",
    )
    .unwrap();
    let registry = Arc::new(FileRegistry::open(root.path().join("registry")));
    let error = serve_with_options(
        ServeConfig::new(SocketAddr::from(([127, 0, 0, 1], 0)))
            .config_dir(&config_dir)
            .registry(registry)
            .station_id("refused-start")
            .station_config(
                StationConfig::builder()
                    .state_dir(root.path().join("state"))
                    .build(),
            ),
        async {},
    )
    .await
    .unwrap_err();
    assert_eq!(error.kind(), io::ErrorKind::InvalidData);
    let message = error.to_string();
    assert!(
        message.contains("strict-test")
            && message.contains("in the record layer")
            && message.contains("peers.pin"),
        "start refusal must name policy, layer, and rule: {message}"
    );
}

#[test]
fn a_refused_revision_keeps_the_previous_one() {
    let root = tempfile::tempdir().unwrap();
    fs::write(root.path().join("agents.toml"), AGENTS).unwrap();
    fs::write(
        root.path().join("station.toml"),
        "[scheduler]\ncheck_in = 0.25\n[peers]\npin = false\n",
    )
    .unwrap();
    fs::write(
        root.path().join("policies.toml"),
        "use = \"strict-test\"\n\
         [policy.strict-test]\n\
         from = \"default\"\n\
         [policy.strict-test.rules.station]\n\
         \"peers.pin\" = { expect = \"equal\", value = \"false\", on_unmet = \"refuse\" }\n",
    )
    .unwrap();
    let mut state = test_state(root.path(), "", AGENTS);
    let source = Arc::new(FileProvider::new(root.path()));
    let snapshot = source.load_degraded(&state.station_id).unwrap();
    let mut runtime_base = RuntimeParts {
        station: state.station.clone(),
        watchdog: state.watchdog.clone(),
        capacity: state.max_concurrent_missions,
    };
    super::apply_runtime_parts(&mut runtime_base, &snapshot.settings.station).unwrap();
    state.station = runtime_base.station.clone();
    let (policy, findings) = evaluate_for_test(StationEvalInput {
        station_id: &state.station_id,
        snapshot: &snapshot,
        effective_theaters: None,
        catalog: None,
        secrets_dir: None,
        secrets: None,
        elevated: false,
        sealing: Default::default(),
        inline_pool_credentials: Vec::new(),
        written_credentials: Vec::new(),
        bootstrap: None,
        plugin_scan: None,
        system_limits: None,
    })
    .unwrap();
    assert!(findings.is_empty(), "{findings:?}");
    state.config = Arc::new(
        LiveConfig::builder(
            source,
            &state.station_id,
            snapshot,
            state.roster.clone(),
            None,
        )
        .runtime_base(runtime_base)
        .evaluated_policy(policy, findings, Vec::new())
        .build(),
    );
    assert_eq!(
        state.station.limits().scheduler.check_in.0,
        Duration::from_millis(250)
    );

    fs::write(
        root.path().join("station.toml"),
        "[scheduler]\ncheck_in = 0.5\n[peers]\npin = true\n",
    )
    .unwrap();
    assert!(
        !poll_for_test(&state),
        "refused policy revision must not apply"
    );
    assert_eq!(
        state.current().station.limits().scheduler.check_in.0,
        Duration::from_millis(250),
        "the previous configuration stays in force"
    );
    let status = state.config.status();
    assert_eq!(status.refused.len(), 1, "{status:?}");
    let refused = &status.refused[0];
    assert!(
        refused.contains("strict-test")
            && refused.contains("in the record layer")
            && refused.contains("peers.pin"),
        "revision refusal must name policy, layer, and rule: {refused}"
    );
    let wire = state.config.wire_settings(Vec::new());
    assert_eq!(wire.policy, "strict-test");
    assert!(wire.findings.is_empty(), "{:?}", wire.findings);

    fs::write(
        root.path().join("station.toml"),
        "[scheduler]\ncheck_in = 0.5\n[peers]\npin = false\n",
    )
    .unwrap();
    assert!(
        poll_for_test(&state),
        "valid revision after refusal applies"
    );
    assert_eq!(
        state.current().station.limits().scheduler.check_in.0,
        Duration::from_millis(500)
    );
    assert!(state.config.status().refused.is_empty());
}

#[test]
fn a_charge_kept_by_a_non_00_agent_is_refused_by_default() {
    let root = tempfile::tempdir().unwrap();
    let checkout = root.path().join("checkout");
    fs::write(
        root.path().join("operations.toml"),
        format!("[operation.G]\npath = {:?}\n", checkout.to_string_lossy()),
    )
    .unwrap();
    fs::write(
        root.path().join("agents.toml"),
        "[agent.chief]\nhandler = \"mock-agent\"\nclearance = \"field\"\n",
    )
    .unwrap();
    fs::write(
        root.path().join("charges.toml"),
        "[charge.\"operation:G\"]\nagent = \"chief\"\n",
    )
    .unwrap();
    let refused = Roster::read_dir(root.path()).err().unwrap().to_string();
    assert!(
        refused.contains("operation:G")
            && refused.contains("chief")
            && refused.contains("field")
            && refused.contains("default")
            && refused.contains("in the install layer")
            && refused.contains("charge.keeper_clearance"),
        "expected default charge refusal naming policy, layer, and rule: {refused}"
    );

    fs::write(
        root.path().join("agents.toml"),
        "[agent.chief]\nhandler = \"mock-agent\"\nclearance = \"00\"\n",
    )
    .unwrap();
    assert!(Roster::read_dir(root.path()).is_ok());
}

fn judged_with_system_limits(
    root: &Path,
    system: &Path,
) -> Result<
    (
        crate::directorates::m::policies::Findings,
        Vec<crate::station::settings_status::SettingsNotice>,
    ),
    String,
> {
    let snapshot = FileProvider::new(root).load_degraded("test").unwrap();
    let system = crate::directorates::m::policies::SystemFile::read(system).unwrap();
    super::settings_report::evaluate_with_notices(&StationEvalInput {
        station_id: "test",
        snapshot: &snapshot,
        effective_theaters: None,
        catalog: None,
        secrets_dir: None,
        secrets: None,
        elevated: false,
        sealing: Default::default(),
        inline_pool_credentials: Vec::new(),
        written_credentials: Vec::new(),
        bootstrap: None,
        plugin_scan: None,
        system_limits: Some(system.limits()),
    })
    .map(|evaluation| (evaluation.findings, evaluation.dropped))
}

const PIN_REFUSED: &str = "[limits.station.\"peers.pin\"]\nexpect = \"equal\"\nvalue = \"false\"\non_unmet = \"refuse\"\n";
const PIN_OPENED: &str = "use = \"lab\"\n[policy.lab]\nfrom = \"default\"\n\
    [policy.lab.rules.station]\n\"peers.pin\" = { expect = \"any\" }\n";

#[test]
fn a_record_rule_at_a_key_the_system_file_holds_is_dropped_at_the_station_not_a_refusal_of_everything()
 {
    let root = tempfile::tempdir().unwrap();
    fs::write(root.path().join("policies.toml"), PIN_OPENED).unwrap();
    fs::write(root.path().join("station.toml"), "[peers]\npin = true\n").unwrap();
    let system = tempfile::tempdir().unwrap();
    let path = system.path().join("policies.cfg");
    fs::write(&path, PIN_REFUSED).unwrap();

    let (findings, dropped) = judged_with_system_limits(root.path(), &path)
        .expect("the configuration is judged, with the rule set aside");
    assert_eq!(dropped.len(), 1, "{dropped:?}");
    assert_eq!(
        dropped[0].kind,
        crate::station::settings_status::NoticeKind::NotApplied
    );
    assert!(
        dropped[0]
            .path
            .contains("policies.policy.lab.rules.station.\"peers.pin\"")
            && dropped[0].line().contains("the system file's limits"),
        "{dropped:?}"
    );
    // The limit stands where the record tried to lift it: the PIN is refused by the system layer.
    let refused: Vec<_> = findings.refused().collect();
    assert_eq!(refused.len(), 1, "{findings:?}");
    assert_eq!(
        (refused[0].key.as_str(), refused[0].layer.as_str()),
        ("peers.pin", "system")
    );

    // With the PIN off, nothing is outside the limit: the same record starts the Station.
    fs::write(root.path().join("station.toml"), "[peers]\npin = false\n").unwrap();
    let (findings, dropped) = judged_with_system_limits(root.path(), &path).unwrap();
    assert!(findings.refused().next().is_none(), "{findings:?}");
    assert_eq!(dropped.len(), 1);
}

/// The profile `strict`, derived from `default` as a `policies` record layer, which refuses
/// what the standing or moment fact `key` lists, where `default` only reports it.
pub(super) fn refusing_fact(key: &str) -> crate::directorates::m::policies::EffectivePolicy {
    use crate::directorates::m::policies::{
        Install, OnUnmet, PoliciesRecord, PolicyLayers, PolicyRecord, PolicyRule, RuleKind,
    };
    let mut strict = PolicyRecord {
        base: Some("default".to_owned()),
        ..PolicyRecord::default()
    };
    strict.rules.insert(
        "facts".to_owned(),
        [(
            key.to_owned(),
            PolicyRule {
                values: Some(Vec::new()),
                on_unmet: Some(OnUnmet::Refuse),
                ..PolicyRule::new(RuleKind::ItemsEqual)
            },
        )]
        .into(),
    );
    let record = PoliciesRecord {
        using: "strict".to_owned(),
        policy: [("strict".to_owned(), strict)].into(),
    };
    PolicyLayers::new(Install::shipped().unwrap().clone(), None, record)
        .unwrap()
        .effective()
        .unwrap()
}
