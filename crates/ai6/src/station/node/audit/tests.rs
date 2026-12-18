use std::sync::atomic::{AtomicBool, Ordering};

use cabuya::auth::{Identity as NodeKey, Method};
use coqui_peer::PeerId;

use super::*;

/// A Registry that can be made unreadable, and keeps what it was given in order.
#[derive(Default)]
struct Memory {
    held: Mutex<Vec<AuditRecord>>,
    dark: AtomicBool,
}

impl Memory {
    fn actions(&self) -> Vec<String> {
        self.held
            .lock()
            .unwrap()
            .iter()
            .map(|record| record.action.clone())
            .collect()
    }
}

impl AuditSink for Memory {
    fn record(&self, record: &AuditRecord) -> io::Result<()> {
        if self.dark.load(Ordering::SeqCst) {
            return Err(io::Error::other("the Registry is dark"));
        }
        self.held.lock().unwrap().push(record.clone());
        Ok(())
    }
}

struct Names(Vec<(String, String)>);

impl Actors for Names {
    fn actor_of(&self, peer: &str) -> String {
        self.0
            .iter()
            .find(|(id, _)| id == peer)
            .map_or_else(|| format!("unknown:{peer}"), |(_, actor)| actor.clone())
    }
}

fn peer() -> PeerId {
    NodeKey::generate(Method::DEFAULT).unwrap().peer_id()
}

fn events(
    state: &Path,
    sink: &Arc<Memory>,
    names: Vec<(String, String)>,
    spool_max: Limit,
) -> Arc<AuditEvents> {
    AuditEvents::start(
        AuditConfig::new(state, "me", sink.clone(), Arc::new(Names(names)))
            .spool_max(spool_max)
            .retry(Duration::from_secs(3600)),
    )
    .unwrap()
}

fn refused(peer: &PeerId, protocol: &str) -> NodeEvent {
    NodeEvent::Refused {
        peer: *peer,
        protocol: protocol.to_owned(),
    }
}

#[test]
fn a_flood_of_refused_keys_is_one_record_and_one_count_per_source() {
    let state = tempfile::tempdir().unwrap();
    let sink = Arc::new(Memory::default());
    let audit = AuditEvents::start(
        AuditConfig::new(
            state.path(),
            "me",
            sink.clone(),
            Arc::new(Names(Vec::new())),
        )
        .retry(Duration::from_secs(3600))
        .stranger_window(Duration::from_secs(3600)),
    )
    .unwrap();
    let source: std::net::SocketAddr = "192.0.2.9:4000".parse().unwrap();
    for _ in 0..500 {
        audit.event(&NodeEvent::Stranger {
            peer: peer(),
            source: Some(source),
        });
    }
    audit.flush();
    let held = sink.held.lock().unwrap().clone();
    let strangers: Vec<_> = held
        .iter()
        .filter(|record| record.action == STRANGER_ACTION)
        .collect();
    assert_eq!(
        strangers.len(),
        2,
        "five hundred refused keys made {} records",
        strangers.len()
    );
    assert!(
        strangers[1].target.contains("count=500"),
        "{}",
        strangers[1].target
    );
}

#[test]
fn a_full_spool_drops_refused_keys_and_links_before_an_act() {
    let state = tempfile::tempdir().unwrap();
    let sink = Arc::new(Memory::default());
    sink.dark.store(true, Ordering::SeqCst);
    let audit = AuditEvents::start(
        AuditConfig::new(
            state.path(),
            "me",
            sink.clone(),
            Arc::new(Names(Vec::new())),
        )
        .spool_max(Limit::at(3_000))
        .retry(Duration::from_secs(3600)),
    )
    .unwrap();
    audit.record(record(
        "me",
        "headquarters:hq",
        ACT_ACTION,
        "verb=exec argv=[\"x\"]",
    ));
    for _ in 0..40 {
        audit.record(record(
            "me",
            "unknown:k",
            STRANGER_ACTION,
            "source=1 count=1",
        ));
    }
    audit.flush();
    sink.dark.store(false, Ordering::SeqCst);
    audit.flush();
    let held = sink.actions();
    assert!(
        held.iter().any(|action| action == ACT_ACTION),
        "an act was dropped to keep refused keys: {held:?}"
    );
    assert!(held.iter().any(|action| action == DROPPED_ACTION));
}

#[test]
fn a_refused_stream_is_audited_with_the_peer_subject() {
    let state = tempfile::tempdir().unwrap();
    let sink = Arc::new(Memory::default());
    let (known, stranger) = (peer(), peer());
    let audit = events(
        state.path(),
        &sink,
        vec![(known.to_string(), "headquarters:hq".to_owned())],
        Limit::UNBOUNDED,
    );
    audit.event(&refused(&known, "bohio-exec/1"));
    audit.event(&NodeEvent::LinkDown { peer: stranger });
    audit.event(&NodeEvent::Revoked {
        peer: known,
        protocol: "bohio-shell/1".to_owned(),
    });
    audit.flush();

    let held = sink.held.lock().unwrap().clone();
    let actions: Vec<_> = held.iter().map(|record| record.action.as_str()).collect();
    assert_eq!(
        actions,
        [
            "station.host.refused",
            "station.host.link_down",
            "station.host.revoked"
        ]
    );
    assert_eq!(held[0].actor, "headquarters:hq");
    assert_eq!(held[0].resource.as_deref(), Some("station:me"));
    assert!(
        held[0].target.starts_with("station:me ") && held[0].target.contains("bohio-exec/1"),
        "{}",
        held[0].target
    );
    assert_eq!(
        held[1].actor,
        format!("unknown:{stranger}"),
        "a peer nobody granted is named by its key"
    );
}

#[test]
fn events_spool_while_the_registry_is_dark_and_flush_in_order() {
    let state = tempfile::tempdir().unwrap();
    let sink = Arc::new(Memory::default());
    let who = peer();
    let audit = events(state.path(), &sink, Vec::new(), Limit::UNBOUNDED);
    sink.dark.store(true, Ordering::SeqCst);
    for protocol in ["a/1", "b/1", "c/1"] {
        audit.event(&refused(&who, protocol));
    }
    audit.flush();
    assert!(sink.actions().is_empty());
    let spool = settings::dir(state.path()).join(SPOOL_FILE);
    let spooled = std::fs::read_to_string(&spool).unwrap();
    assert_eq!(spooled.lines().count(), 3, "{spooled}");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        let mode = std::fs::metadata(&spool).unwrap().permissions().mode();
        assert_eq!(mode & 0o077, 0, "the spool is open to more than its owner");
    }

    // The Registry returns: a new event goes out behind the three, which keep their order.
    sink.dark.store(false, Ordering::SeqCst);
    audit.event(&refused(&who, "d/1"));
    audit.flush();
    let targets: Vec<String> = sink
        .held
        .lock()
        .unwrap()
        .iter()
        .map(|record| record.target.rsplit(' ').next().unwrap().to_owned())
        .collect();
    assert_eq!(
        targets,
        [
            "protocol=a/1",
            "protocol=b/1",
            "protocol=c/1",
            "protocol=d/1"
        ]
    );
    assert!(!spool.exists(), "what was sent stayed in the spool");
}

#[test]
fn a_full_spool_drops_the_oldest_and_counts_them() {
    let state = tempfile::tempdir().unwrap();
    let sink = Arc::new(Memory::default());
    let who = peer();
    let probe = record(
        "me",
        &format!("unknown:{who}"),
        "station.host.refused",
        "protocol=p00/1",
    );
    let one = line(&probe).unwrap().len() as u64;
    // Room for about four records and the one that counts the rest.
    let audit = events(state.path(), &sink, Vec::new(), Limit::at(one * 5));
    sink.dark.store(true, Ordering::SeqCst);
    for number in 0..12 {
        audit.event(&refused(&who, &format!("p{number:02}/1")));
    }
    audit.flush();
    let spool = settings::dir(state.path()).join(SPOOL_FILE);
    assert!(std::fs::metadata(&spool).unwrap().len() <= one * 5 + one / 2);
    let kept: Vec<AuditRecord> = std::fs::read_to_string(&spool)
        .unwrap()
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect();
    assert_eq!(kept[0].action, DROPPED_ACTION, "{kept:#?}");
    let dropped = counted(&kept[0]);
    assert_eq!(
        dropped + (kept.len() as u64 - 1),
        12,
        "every record is kept or counted: {kept:#?}"
    );
    assert!(dropped > 0);
    assert_eq!(
        kept.iter().filter(|r| r.action == DROPPED_ACTION).count(),
        1,
        "one record counts them all"
    );
    assert!(
        kept.last().unwrap().target.ends_with("protocol=p11/1"),
        "the newest stays"
    );

    // Sent, the count goes first and the rest in order.
    sink.dark.store(false, Ordering::SeqCst);
    audit.flush();
    let actions = sink.actions();
    assert_eq!(actions[0], DROPPED_ACTION);
    assert_eq!(actions.len(), kept.len());
    assert!(!spool.exists());
}

#[test]
fn events_that_are_links_the_node_keeps_are_not_audited() {
    let state = tempfile::tempdir().unwrap();
    let sink = Arc::new(Memory::default());
    let audit = events(state.path(), &sink, Vec::new(), Limit::UNBOUNDED);
    audit.event(&NodeEvent::Dialing {
        peer: peer(),
        endpoint: "tcp://example.invalid:1".to_owned(),
    });
    audit.flush();
    assert!(sink.actions().is_empty());
}

/// The Registry's own validation takes every kind of record the node files.
#[test]
fn every_audited_event_is_a_record_the_registry_takes() {
    use crate::directorates::registry::store::{AuditStore as _, FileRegistry};

    struct Through(FileRegistry);
    impl AuditSink for Through {
        fn record(&self, record: &AuditRecord) -> io::Result<()> {
            self.0.record_audit(record)
        }
    }

    let (dir, state) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let registry = Arc::new(Through(FileRegistry::builder(dir.path()).build()));
    let who = peer();
    let audit = AuditEvents::start(
        AuditConfig::new(
            state.path(),
            "me",
            registry.clone(),
            Arc::new(Names(Vec::new())),
        )
        .retry(Duration::from_secs(3600)),
    )
    .unwrap();
    for event in [
        refused(&who, "bohio-exec/1"),
        NodeEvent::LinkDown { peer: who },
        NodeEvent::Paired { peer: who },
        NodeEvent::Stranger {
            peer: who,
            source: None,
        },
        NodeEvent::PairingRefused {
            source: None,
            attempts: 3,
            reason: "a PIN that does not match\nwith a newline".to_owned(),
        },
    ] {
        audit.event(&event);
    }
    audit.flush();
    let filed = registry
        .0
        .list_audit_by_action("station.host.", 50)
        .unwrap();
    assert_eq!(filed.len(), 5, "{filed:#?}");
    assert!(
        !settings::dir(state.path()).join(SPOOL_FILE).exists(),
        "a record the Registry refused went to the spool"
    );
}

/// A Registry whose writes wait for the test, so the queue in front of it fills.
struct Held {
    inner: Memory,
    gate: Mutex<()>,
}

impl AuditSink for Held {
    fn record(&self, record: &AuditRecord) -> io::Result<()> {
        let _wait = self.gate.lock().unwrap();
        self.inner.record(record)
    }
}

#[test]
fn a_flood_of_refused_keys_never_takes_the_place_of_an_act_in_a_full_queue() {
    let state = tempfile::tempdir().unwrap();
    let sink = Arc::new(Held {
        inner: Memory::default(),
        gate: Mutex::new(()),
    });
    let audit = AuditEvents::start(
        AuditConfig::new(
            state.path(),
            "me",
            sink.clone(),
            Arc::new(Names(Vec::new())),
        )
        .queue(8)
        .retry(Duration::from_secs(3600))
        .stranger_window(Duration::from_secs(3600)),
    )
    .unwrap();
    let act = |id: &str| record("me", "station:a", "station.host.exec", id);
    let gate = sink.gate.lock().unwrap();
    // The writer takes this one and waits on the Registry.
    audit.record(act("first"));
    std::thread::sleep(Duration::from_millis(300));
    for _ in 0..100 {
        audit.event(&refused(&peer(), "bohio"));
        audit.event(&NodeEvent::Stranger {
            peer: peer(),
            source: None,
        });
    }
    for index in 0..4 {
        audit.record(act(&format!("act-{index}")));
    }
    drop(gate);
    audit.flush();
    let held = sink.inner.held.lock().unwrap().clone();
    let acts = held
        .iter()
        .filter(|held| held.action == "station.host.exec")
        .count();
    assert_eq!(
        acts, 5,
        "a flood of refused keys left an act without a place"
    );
}
