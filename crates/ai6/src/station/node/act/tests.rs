use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};

use super::*;

#[derive(Default)]
struct Memory {
    held: Mutex<Vec<crate::directorates::registry::store::AuditRecord>>,
    dark: AtomicBool,
}

impl AuditSink for Memory {
    fn record(&self, record: &crate::directorates::registry::store::AuditRecord) -> io::Result<()> {
        if self.dark.load(Ordering::SeqCst) {
            return Err(io::Error::other("the Registry is dark"));
        }
        self.held.lock().unwrap().push(record.clone());
        Ok(())
    }
}

#[test]
fn an_act_whose_record_cannot_be_written_is_refused() {
    let sink = Memory::default();
    let argv = [
        "systemctl".to_owned(),
        "restart".to_owned(),
        "ai6-station".to_owned(),
    ];
    let act = Act::new("headquarters:hq", "worker", "restart", &argv);
    let ran = AtomicBool::new(false);

    sink.dark.store(true, Ordering::SeqCst);
    let refused = audited(&sink, &act, || {
        ran.store(true, Ordering::SeqCst);
        Ok::<_, io::Error>(())
    });
    assert!(
        matches!(refused, Err(ActError::NotAudited(_))),
        "{refused:?}"
    );
    assert!(
        !ran.load(Ordering::SeqCst),
        "an act ran with no record of it"
    );

    sink.dark.store(false, Ordering::SeqCst);
    let order = Mutex::new(Vec::new());
    let result = audited(&sink, &act, || {
        order.lock().unwrap().push(sink.held.lock().unwrap().len());
        Ok::<_, io::Error>(7)
    });
    assert_eq!(result.unwrap(), 7);
    assert_eq!(
        *order.lock().unwrap(),
        [1],
        "the record was written before the call"
    );
    let held = sink.held.lock().unwrap();
    assert_eq!(held[0].action, ACT_ACTION);
    assert_eq!(held[0].actor, "headquarters:hq");
    assert_eq!(held[0].resource.as_deref(), Some("station:worker"));
    assert!(
        held[0].target.contains("verb=restart")
            && held[0].target.contains("systemctl restart ai6-station"),
        "{}",
        held[0].target
    );
}

#[test]
fn an_act_that_fails_is_still_audited_and_says_how() {
    let sink = Memory::default();
    let act = Act::new("person:ana", "worker", "exec", &[]);
    let failed = audited(&sink, &act, || Err::<(), _>("no such program"));
    assert!(matches!(failed, Err(ActError::Failed("no such program"))));
    assert_eq!(sink.held.lock().unwrap().len(), 1);
}
