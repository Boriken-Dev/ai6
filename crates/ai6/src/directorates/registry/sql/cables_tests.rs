//! The Cables' move and tables, and that an inbox holds what it held.

use std::io;

use super::moves_tests::{
    columns, has_table, insert, int, make_earlier, make_version_4, raw, statements_of, text,
};
use super::tests::on_each_database;
use super::{SqlOptions, SqlRegistry};
use crate::directorates::registry::backend::*;
use crate::directorates::registry::cables::{
    Cable, CableDraft, CableRecipient, CableScope, CableState, CableTarget, stored_limits,
};

/// Digits below the microsecond, as a Station's clock gives them.
const AT: f64 = 1_766_000_000.123_456_7;

const STATES: [CableState; 8] = [
    CableState::Queued,
    CableState::Delivered,
    CableState::Held,
    CableState::Refused,
    CableState::Acked,
    CableState::Expired,
    CableState::Failed,
    CableState::Withdrawn,
];

fn recipient(agent: &str, run: Option<&str>, state: CableState) -> CableRecipient {
    CableRecipient::try_new(agent.to_owned(), run.map(str::to_owned), state).unwrap()
}

fn draft(n: usize, recipients: Vec<CableRecipient>) -> CableDraft {
    CableDraft::new(
        format!("sender-{}", n % 3),
        "G".to_owned(),
        "hq".to_owned(),
        CableTarget::try_new(CableScope::Agent, Some("008".to_owned())).unwrap(),
        format!("body {n} \"é\"\n"),
        recipients,
        format!("key-{n}"),
        format!("cable-{n:03}"),
        AT + (n / 2) as f64,
        AT + 100.0 + (n % 5) as f64 * 0.000_000_3,
    )
}

fn cable(draft: CableDraft) -> Cable {
    Cable::try_new(draft, &stored_limits()).unwrap()
}

/// Cables in every state of a recipient, to an Agent, to a Run of it and to others, sent and ending
/// at different times, one with every field.
fn cables() -> Vec<Cable> {
    let mut made: Vec<Cable> = (0..48)
        .map(|n| {
            let run = [None, Some("run-1"), Some("run-2")][n % 3];
            let mut recipients = vec![recipient(["008", "009"][n / 3 % 2], run, STATES[n % 8])];
            if n % 4 == 0 {
                recipients.push(recipient("010", None, STATES[n / 4 % 8]));
            }
            cable(draft(n, recipients))
        })
        .collect();
    let taken = recipient("008", None, CableState::Delivered)
        .with_taken_by(Some("run-9".to_owned()))
        .unwrap();
    let mut full = draft(
        99,
        vec![taken, recipient("008", Some("r"), CableState::Queued)],
    )
    .sender_theater("t")
    .mission("m")
    .run("r-0")
    .conversation("c")
    .reply_to("cable-001")
    .on_behalf_of("ada")
    .peer("sha256:aa")
    .affinity("run-9");
    full.target = CableTarget::try_new(CableScope::Global, None).unwrap();
    full.expires_at = 1.0e12;
    made.push(cable(full));
    made
}

fn insert_cable(database: &coqui_db::Database, cable: &Cable) {
    insert(
        database,
        "INSERT INTO ai6_cables \
         (id, sender_agent, idempotency_key, created_at, expires_at, cable, revision) \
         VALUES ($1, $2, $3, $4, $5, $6, 1)",
        &[
            cable.id().into(),
            cable.sender_agent().into(),
            cable.idempotency_key().into(),
            cable.created_at().into(),
            cable.expires_at().into(),
            serde_json::to_string(cable).unwrap().into(),
        ],
    );
}

fn ids(cables: &[Cable]) -> Vec<&str> {
    cables.iter().map(Cable::id).collect()
}

/// Every question about `cables` as the builds before answered it: each live Cable read, oldest
/// first, and looked at.
fn assert_answers_as_before(registry: &SqlRegistry, cables: &[Cable]) {
    let mut held = 0;
    for now in [
        AT,
        AT + 100.0,
        AT + 100.000_000_6,
        AT + 100.000_000_8,
        2.0e11,
    ] {
        let live = |keep: &dyn Fn(&Cable) -> bool| -> Vec<Cable> {
            let mut live: Vec<Cable> = cables
                .iter()
                .filter(|cable| cable.expires_at() > now && keep(cable))
                .cloned()
                .collect();
            live.sort_by(|a, b| {
                a.created_at()
                    .total_cmp(&b.created_at())
                    .then_with(|| a.id().cmp(b.id()))
            });
            live
        };
        for agent in ["008", "009", "010", "011"] {
            for run in [None, Some("run-1"), Some("run-2"), Some("other")] {
                let waiting = |cable: &Cable| {
                    cable.recipients().iter().any(|to| {
                        to.agent() == agent
                            && to.run_id().is_none_or(|target| Some(target) == run)
                            && matches!(to.state(), CableState::Queued | CableState::Delivered)
                    })
                };
                let wanted = live(&waiting);
                let found = registry.cable_inbox(agent, run, 100, Some(now)).unwrap();
                assert_eq!(ids(&found), ids(&wanted), "{agent} {run:?} at {now}");
                held += found.len();
                let first = registry.cable_inbox(agent, run, 2, Some(now)).unwrap();
                assert_eq!(ids(&first), ids(&wanted[..wanted.len().min(2)]));
            }
        }
        let is_held = |cable: &Cable| {
            let mut recipients = cable.recipients().iter();
            recipients.any(|to| to.state() == CableState::Held)
        };
        let found = registry.held_cables(100, Some(now)).unwrap();
        assert_eq!(ids(&found), ids(&live(&is_held)));
        for sender in ["sender-0", "sender-1", "nobody"] {
            let found = registry.cables_from(sender, 100, Some(now)).unwrap();
            let wanted = live(&|cable| cable.sender_agent() == sender);
            assert_eq!(ids(&found), ids(&wanted));
        }
    }
    assert!(held > 20);
    for cable in cables {
        let found = registry.get_cable(cable.id()).unwrap().unwrap();
        // The end of one that says "never" is the last second of the years kept.
        assert_eq!(
            found.expires_at().to_bits(),
            cable.expires_at().min(253_402_300_799.0).to_bits()
        );
        let mut said = serde_json::to_value(&found).unwrap();
        said["expires_at"] = cable.expires_at().into();
        assert_eq!(said, serde_json::to_value(cable).unwrap());
    }
}

#[test]
fn cables_move_whole_answer_as_before_and_go_back() {
    on_each_database(|location| {
        make_version_4(location);
        let cables = cables();
        for cable in &cables {
            insert_cable(&raw(location), cable);
        }
        let registry = SqlRegistry::open(location).unwrap();
        assert!(!has_table(&raw(location), "ai6_cables"));
        assert_answers_as_before(&registry, &cables);
        let asked = CableState::Delivered;
        let taken = registry
            .update_cable_delivery("cable-000", "008", None, asked, Some("run-7"), Some(AT))
            .unwrap()
            .unwrap();
        assert_eq!(taken.recipients()[0].taken_by(), Some("run-7"));
        assert_eq!(
            registry.get_cable("cable-000").unwrap(),
            Some(taken.clone())
        );
        let added = cable(draft(120, vec![recipient("012", None, CableState::Queued)]));
        registry.submit_cable(&added).unwrap();
        drop(registry);

        SqlOptions::default().move_back(location).unwrap();
        let mut now = cables.clone();
        now[0] = taken;
        now.push(added);
        for cable in &now {
            let asked = format!("SELECT cable FROM ai6_cables WHERE id = '{}'", cable.id());
            assert_eq!(
                text(location, &asked),
                serde_json::to_string(cable).unwrap()
            );
        }
        let again = SqlRegistry::open(location).unwrap();
        assert_answers_as_before(&again, &now);
    });
}

#[test]
fn a_cable_that_does_not_read_stops_the_start_by_name_and_is_not_quoted() {
    on_each_database(|location| {
        make_earlier(location);
        let whole = serde_json::to_string(&cables()[0]).unwrap();
        for planted in [
            whole.replace("\"body\":\"body 0", "\"hunter2\":\"body 0"),
            whole.replace("\"id\":\"cable-000\"", "\"id\":\"hunter2\""),
            // No recipient, which no Cable may be without.
            r#"{"hunter2":[]}"#.to_owned(),
        ] {
            insert(
                &raw(location),
                "INSERT INTO ai6_cables VALUES ('cable-000', 's', 'k', 1.0, 2.0, $1, 1)",
                &[planted.into()],
            );
            let refused = SqlRegistry::open(location).unwrap_err();
            assert_eq!(refused.kind(), io::ErrorKind::InvalidData, "{refused}");
            let said = refused.to_string();
            assert!(
                said.contains("\"cable-000\"") && said.contains("ai6_cables"),
                "{said}"
            );
            assert!(!said.contains("hunter2"), "{said}");
            insert(&raw(location), "DELETE FROM ai6_cables", &[]);
        }
        SqlRegistry::open(location).unwrap();
    });
}

#[test]
fn a_quota_goes_on_from_what_it_held() {
    on_each_database(|location| {
        make_version_4(location);
        let before = SqlRegistry::open(location).unwrap();
        // Two a second, five at most: one is left at AT.
        let bucket = [("sender", 2.0, 5)];
        for _ in 0..4 {
            assert!(before.take_quotas(&bucket, AT).unwrap());
        }
        drop(before);
        SqlOptions::default().move_back(location).unwrap();
        let held = "SELECT count(*) FROM ai6_cable_quotas WHERE tokens = 1.0";
        assert_eq!(int(&raw(location), held), 1);
        let registry = SqlRegistry::open(location).unwrap();
        assert!(registry.take_quotas(&bucket, AT).unwrap());
        assert!(!registry.take_quotas(&bucket, AT + 0.499_999_5).unwrap());
        assert!(registry.take_quotas(&bucket, AT + 0.5).unwrap());
    });
}

#[test]
fn a_cable_has_a_column_for_each_field_and_an_inbox_is_a_few_questions() {
    on_each_database(|location| {
        let registry = SqlRegistry::open(location).unwrap();
        let database = raw(location);
        assert_eq!(
            columns(&database, "ai6_rec_cable_recipients"),
            ["agent", "cable", "place", "run_id", "state", "taken_by"]
        );
        let held = columns(&database, "ai6_rec_cables");
        let wanted = "affinity body conversation_id created_at created_at_nsec expires_at \
                      expires_at_nsec id idempotency_key mission_id on_behalf_of peer reply_to \
                      run_id sender_agent sender_operation sender_station sender_theater \
                      target_name target_scope";
        assert_eq!(held, wanted.split_whitespace().collect::<Vec<_>>());
        for cable in cables() {
            registry.submit_cable(&cable).unwrap();
            // The same request again is the Cable that was sent.
            assert_eq!(registry.submit_cable(&cable).unwrap().id(), cable.id());
        }
        let mut other = draft(1, vec![recipient("012", None, CableState::Queued)]);
        other.id = "another".to_owned();
        let refused = registry.submit_cable(&cable(other)).unwrap_err();
        assert_eq!(refused.kind(), io::ErrorKind::AlreadyExists, "{refused}");
        let sent = statements_of(&registry, || {
            registry.cable_inbox("008", None, 100, Some(AT)).unwrap();
        });
        assert!(sent <= 2, "{sent}");
    });
}

#[cfg(feature = "sqlite")]
#[test]
fn an_inbox_reads_the_recipients_index_and_only_its_cables() {
    let store = crate::directorates::registry::suite::SqliteStore::new();
    let location = store.location();
    SqlRegistry::open(&location).unwrap();
    let plan = super::moves_tests::plan_of(
        &location,
        "SELECT id FROM ai6_rec_cables WHERE id IN (SELECT cable FROM ai6_rec_cable_recipients \
         WHERE agent = '008' AND state IN ('queued', 'delivered') AND run_id IS NULL) \
         AND (expires_at, expires_at_nsec) > (1, 0) ORDER BY created_at, id",
        &[],
    );
    assert!(
        plan.contains("(agent=? AND state=?)") && !plan.contains("SCAN ai6_rec_cable"),
        "{plan}"
    );
}

fn aged(n: usize, expires: f64, reply_to: Option<&str>) -> Cable {
    let mut made = draft(n, vec![recipient("008", None, CableState::Queued)]);
    made.created_at = expires - 900.0;
    made.expires_at = expires;
    made.reply_to = reply_to.map(str::to_owned);
    cable(made)
}

#[test]
fn an_expired_cable_goes_with_its_recipients_and_its_kept_copy_and_two_writers_agree() {
    on_each_database(|location| {
        make_version_4(location);
        let old = [aged(1, AT - 864_000.0, None), aged(2, AT - 864_000.0, None)];
        for cable in &old {
            insert_cable(&raw(location), cable);
        }
        let registry = SqlRegistry::open(location).unwrap();
        let other = SqlRegistry::open(location).unwrap();
        let count = |sql: &str| int(&raw(location), sql);
        assert_eq!(count("SELECT count(*) FROM ai6_rec_cables"), 2);
        assert_eq!(count("SELECT count(*) FROM ai6_kept_cables"), 2);
        let recipients = "SELECT count(*) FROM ai6_rec_cable_recipients";
        assert_eq!(count(recipients), 2);

        // Two Stations send at once: each removes what has aged out, and each Cable is sent.
        let (first, second) = (aged(3, AT, None), aged(4, AT, None));
        std::thread::scope(|scope| {
            let one = scope.spawn(|| registry.submit_cable(&first));
            let two = scope.spawn(|| other.submit_cable(&second));
            one.join().unwrap().unwrap();
            two.join().unwrap().unwrap();
        });
        assert_eq!(count("SELECT count(*) FROM ai6_rec_cables"), 2);
        assert_eq!(count(recipients), 2, "a recipient goes with its Cable");
        assert_eq!(
            count("SELECT count(*) FROM ai6_kept_cables"),
            0,
            "the copy kept for the way back goes too"
        );
        assert_eq!(registry.get_cable("cable-001").unwrap(), None);
        assert!(other.get_cable("cable-003").unwrap().is_some());

        // The build before sees the same database as it was left: what is gone is gone.
        drop((registry, other));
        SqlOptions::default().move_back(location).unwrap();
        assert_eq!(count("SELECT count(*) FROM ai6_cables"), 2);
    });
}
