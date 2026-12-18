use std::collections::BTreeMap;
use std::sync::Mutex;

use super::*;
use crate::directorates::m::policies::{
    Install, OnUnmet, PoliciesRecord, PolicyLayers, PolicyRecord, PolicyRule, RuleKind,
};
use crate::directorates::registry::repair_requests::RepairState;
use crate::directorates::registry::store::FileRegistry;
use guatiao::Bytes;

/// A host that runs nothing: it records what it was asked and answers with `code`.
struct Fake {
    ran: Mutex<Vec<(String, Vec<String>)>>,
    code: i64,
}

impl Fake {
    fn new(code: i64) -> Arc<Self> {
        Arc::new(Self {
            ran: Mutex::default(),
            code,
        })
    }

    fn ran(&self) -> Vec<(String, Vec<String>)> {
        self.ran.lock().unwrap().clone()
    }
}

impl HostRun for Fake {
    fn run(&self, station: &str, spec: &RunSpec) -> Result<Output, String> {
        self.ran
            .lock()
            .unwrap()
            .push((station.to_owned(), spec.argv.clone()));
        Ok(Output {
            code: Some(self.code),
            stdout: Bytes(b"{\"ok\":true}".to_vec()),
            ..Output::default()
        })
    }
}

struct Kit {
    fake: Arc<Fake>,
    registry: Arc<dyn RegistryBackend>,
    root: tempfile::TempDir,
}

fn kit() -> Kit {
    let root = tempfile::tempdir().unwrap();
    let registry: Arc<dyn RegistryBackend> =
        Arc::new(FileRegistry::builder(root.path().join("registry")).build());
    Kit {
        fake: Fake::new(0),
        registry,
        root,
    }
}

fn default_policy() -> Arc<EffectivePolicy> {
    Arc::new(PolicyLayers::fresh().unwrap().effective().unwrap())
}

/// A profile a person chose: `unattended` run on their own, only `permitted` run at all.
pub(crate) fn chosen(unattended: &[&str], permitted: &[&str]) -> Arc<EffectivePolicy> {
    let names = |names: &[&str], on_unmet| PolicyRule {
        values: Some(names.iter().map(|name| (*name).to_owned()).collect()),
        on_unmet,
        ..PolicyRule::new(RuleKind::SubsetOf)
    };
    let mut custom = PolicyRecord {
        base: Some("default".to_owned()),
        ..PolicyRecord::default()
    };
    custom.rules.insert(
        "facts".to_owned(),
        BTreeMap::from([
            ("repair.unattended".to_owned(), names(unattended, None)),
            (
                "repair.permitted".to_owned(),
                names(permitted, Some(OnUnmet::Refuse)),
            ),
        ]),
    );
    let mut record = PoliciesRecord {
        using: "careful".to_owned(),
        ..PoliciesRecord::default()
    };
    record.policy.insert("careful".to_owned(), custom);
    Arc::new(
        PolicyLayers::new(Install::shipped().unwrap().clone(), None, record)
            .unwrap()
            .effective()
            .unwrap(),
    )
}

impl Kit {
    fn service(&self, policy: Arc<EffectivePolicy>) -> HostService {
        HostService::new(
            self.fake.clone(),
            Arc::clone(&self.registry),
            policy,
            Duration::from_secs(3600),
        )
    }

    fn acts(&self) -> Vec<AuditRecord> {
        self.registry
            .list_audit_by_action(super::super::audit::ACT_ACTION, 50)
            .unwrap()
    }
}

fn install(sha: &str) -> Ask {
    Ask::Install {
        release: "r7".to_owned(),
        manifest: "/srv/ai6/r7.json".to_owned(),
        manifest_sha256: sha.repeat(64),
    }
}

#[test]
fn status_runs_on_the_target_and_is_audited_first_with_the_asker_as_actor() {
    let kit = kit();
    let outcome = kit
        .service(default_policy())
        .ask("charge:m", "far-host", &Ask::Status, "", None)
        .unwrap();
    let Outcome::Ran(reply) = outcome else {
        panic!("{outcome:?}");
    };
    assert!(reply.ok && reply.stdout.contains("ok"));
    assert_eq!(
        kit.fake.ran(),
        [(
            "far-host".to_owned(),
            ["ai6", "theater", "repair", "status"]
                .map(str::to_owned)
                .to_vec()
        )]
    );
    let acts = kit.acts();
    assert_eq!(acts.len(), 1, "{acts:?}");
    assert_eq!(acts[0].actor, "charge:m");
    assert_eq!(acts[0].resource.as_deref(), Some("station:far-host"));
    assert!(
        acts[0].target.contains("verb=status")
            && acts[0].target.contains("ai6 theater repair status"),
        "{acts:?}"
    );
}

#[test]
fn an_install_waits_for_a_persons_decision_under_the_default_profile() {
    let kit = kit();
    let service = kit.service(default_policy());
    let waiting = service
        .ask(
            "charge:m",
            "far-host",
            &install("a"),
            "the fix is in r7",
            None,
        )
        .unwrap();
    let Outcome::Waiting { request, rule } = waiting else {
        panic!("{waiting:?}");
    };
    assert!(rule.contains("repair.unattended"), "{rule}");
    assert_eq!(request.state, RepairState::Pending);
    assert_eq!(request.station, "far-host");
    assert_eq!(request.asked_by, "charge:m");
    assert!(kit.fake.ran().is_empty(), "nothing ran while it waited");
    let filed = kit
        .registry
        .list_audit_by_action(REQUEST_ACTION, 10)
        .unwrap();
    assert_eq!(filed.len(), 1, "the request was audited when it was filed");

    // The same ask again is the same request.
    let again = service
        .ask(
            "charge:m",
            "far-host",
            &install("a"),
            "the fix is in r7",
            None,
        )
        .unwrap();
    assert!(matches!(&again, Outcome::Waiting { request: other, .. } if other.id == request.id));

    // A person approves it; the act then runs once, for these arguments.
    kit.registry
        .decide_repair_request(&request.id, "person:ana", true, None, unix_now())
        .unwrap();
    let ran = service
        .ask("charge:m", "far-host", &install("a"), "", Some(&request.id))
        .unwrap();
    assert!(matches!(ran, Outcome::Ran(_)), "{ran:?}");
    let command = &kit.fake.ran()[0].1;
    assert!(
        command.contains(&"--manifest-sha256".to_owned()) && command.contains(&"r7".to_owned())
    );
    let used_twice = service
        .ask("charge:m", "far-host", &install("a"), "", Some(&request.id))
        .unwrap();
    assert!(
        matches!(&used_twice, Outcome::Refused { reason } if reason.contains("taken")),
        "{used_twice:?}"
    );
    assert_eq!(kit.fake.ran().len(), 1);
}

#[test]
fn an_approval_covers_only_the_arguments_it_was_decided_for() {
    let kit = kit();
    let service = kit.service(default_policy());
    let Outcome::Waiting { request, .. } = service
        .ask("charge:m", "far-host", &install("a"), "r7", None)
        .unwrap()
    else {
        panic!("waits");
    };
    kit.registry
        .decide_repair_request(&request.id, "person:ana", true, None, unix_now())
        .unwrap();
    let other_manifest = service
        .ask("charge:m", "far-host", &install("b"), "", Some(&request.id))
        .unwrap();
    assert!(
        matches!(&other_manifest, Outcome::Refused { reason } if reason.contains("other arguments")),
        "{other_manifest:?}"
    );
    let other_station = service
        .ask("charge:m", "midgard", &install("a"), "", Some(&request.id))
        .unwrap();
    assert!(matches!(other_station, Outcome::Refused { .. }));
    assert!(kit.fake.ran().is_empty());
}

#[test]
fn a_request_for_a_decision_says_why_and_a_denied_one_never_runs() {
    let kit = kit();
    let service = kit.service(default_policy());
    let error = service
        .ask(
            "charge:m",
            "far-host",
            &Ask::Rollback { release: None },
            "  ",
            None,
        )
        .unwrap_err();
    assert!(error.contains("say why"), "{error}");
    let Outcome::Waiting { request, .. } = service
        .ask(
            "charge:m",
            "far-host",
            &Ask::Rollback { release: None },
            "bad release",
            None,
        )
        .unwrap()
    else {
        panic!("waits");
    };
    kit.registry
        .decide_repair_request(&request.id, "person:ana", false, Some("no"), unix_now())
        .unwrap();
    let denied = service
        .ask(
            "charge:m",
            "far-host",
            &Ask::Rollback { release: None },
            "",
            Some(&request.id),
        )
        .unwrap();
    assert!(
        matches!(&denied, Outcome::Refused { reason } if reason.contains("denied")),
        "{denied:?}"
    );
    assert!(kit.fake.ran().is_empty());
}

#[test]
fn a_profile_that_refuses_restart_refuses_it_naming_the_rule() {
    let kit = kit();
    let service = kit.service(chosen(&["status"], &["status", "logs"]));
    let refused = service
        .ask("charge:m", "far-host", &Ask::Restart, "", None)
        .unwrap();
    let Outcome::Refused { reason } = refused else {
        panic!("{refused:?}");
    };
    assert!(
        reason.contains("careful") && reason.contains("repair.permitted"),
        "{reason}"
    );
    assert!(kit.fake.ran().is_empty() && kit.acts().is_empty());
}

#[test]
fn an_act_whose_record_cannot_be_written_does_not_run() {
    let kit = kit();
    std::fs::create_dir_all(kit.root.path().join("registry")).unwrap();
    let audit = kit.root.path().join("registry").join("audit");
    let _ = std::fs::remove_dir_all(&audit);
    std::fs::write(&audit, b"not a directory").unwrap();
    let error = kit
        .service(default_policy())
        .ask("charge:m", "far-host", &Ask::Restart, "", None)
        .unwrap_err();
    assert!(
        error.contains("audit record could not be written"),
        "{error}"
    );
    assert!(kit.fake.ran().is_empty());
}

#[test]
fn an_install_carries_the_manifests_hash_and_an_exec_a_program() {
    let kit = kit();
    let service = kit.service(default_policy());
    let error = service
        .ask(
            "charge:m",
            "far-host",
            &Ask::Install {
                release: "r1".to_owned(),
                manifest: "m.json".to_owned(),
                manifest_sha256: "short".to_owned(),
            },
            "why",
            None,
        )
        .unwrap_err();
    assert!(error.contains("SHA-256"), "{error}");
    let error = service
        .ask(
            "charge:m",
            "far-host",
            &Ask::Exec {
                argv: Vec::new(),
                cwd: None,
                timeout_ms: 0,
            },
            "",
            None,
        )
        .unwrap_err();
    assert!(error.contains("program"), "{error}");
}
