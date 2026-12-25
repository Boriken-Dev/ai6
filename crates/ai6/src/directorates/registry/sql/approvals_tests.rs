//! Green ink's move, its tables, and that nobody is granted more or less by either.

use std::io;
use std::sync::mpsc;
use std::time::Duration;

use coqui_db::Value;

use super::moves_tests::{
    assert_unmoved, columns, has_table, insert, int, make_earlier, make_version_3, raw,
    statements_of, text,
};
use super::tests::on_each_database;
use super::{SqlOptions, SqlRegistry};
use crate::directorates::m::approvals::ActionScope;
use crate::directorates::registry::approvals::{
    Approval, ApprovalRequest, ApprovalStatus, ClassAuthorization, Decision, Revocation, Ruling,
    expired, never_used, newest_expired, newest_rejected, still_unused,
};
use crate::directorates::registry::backend::*;

/// A time with digits below the microsecond, as the clock of a Station gives them.
const NOW: f64 = 1_766_000_000.123_456_7;

pub(super) fn insert_approval(database: &coqui_db::Database, status: &ApprovalStatus, seq: i64) {
    let (state, record) = match status {
        ApprovalStatus::Pending(request) => ("pending", serde_json::to_string(request)),
        ApprovalStatus::Decided(approval) => ("decided", serde_json::to_string(approval)),
    };
    insert_text(database, status.request(), state, &record.unwrap(), seq);
}

fn insert_text(
    database: &coqui_db::Database,
    request: &ApprovalRequest,
    state: &str,
    record: &str,
    seq: i64,
) {
    insert(
        database,
        "INSERT INTO ai6_approvals (operation, id, mission, state, record, seq, revision) \
         VALUES ($1, $2, $3, $4, $5, $6, 1)",
        &[
            request.operation.as_str().into(),
            request.id.as_str().into(),
            request.mission.as_str().into(),
            state.into(),
            record.into(),
            seq.into(),
        ],
    );
}

fn insert_class(database: &coqui_db::Database, class: &ClassAuthorization) {
    insert(
        database,
        "INSERT INTO ai6_class_authorizations (operation, id, created_at, record, revision) \
         VALUES ($1, $2, $3, $4, 1)",
        &[
            class.operation.as_str().into(),
            class.id.as_str().into(),
            class.created_at.into(),
            serde_json::to_string(class).unwrap().into(),
        ],
    );
}

/// The request `id` of `mission` for `scope`, with `more` of its fields.
pub(super) fn request(
    id: &str,
    mission: &str,
    scope: (&str, &str),
    more: serde_json::Value,
) -> ApprovalRequest {
    let mut value = serde_json::json!({
        "id": id, "operation": "G", "mission": mission, "run": "run-1", "agent": "007",
        "scope": {"kind": scope.0, "target": scope.1}, "reason": "it is \"ready\"\né",
        "requested_at": 1_765_990_000.000_001_2, "expires_at": NOW + 3_600.0
    });
    value
        .as_object_mut()
        .unwrap()
        .extend(more.as_object().unwrap().clone());
    serde_json::from_value(value).unwrap()
}

/// A decision on `request`, with `more` of its fields.
fn decision(request: &ApprovalRequest, more: serde_json::Value) -> ApprovalStatus {
    let mut value = serde_json::json!({
        "request": request, "decision": "approved", "signer": "ada",
        "at": 1_765_990_001.000_000_7, "expires_at": NOW + 3_600.0
    });
    value
        .as_object_mut()
        .unwrap()
        .extend(more.as_object().unwrap().clone());
    ApprovalStatus::Decided(serde_json::from_value(value).unwrap())
}

const PUSH: (&str, &str) = ("push", "origin:refs/heads/main");

/// A request and a decision with every field either can hold between them.
fn full() -> [ApprovalStatus; 2] {
    let form = serde_json::json!({
        "type": "object", "required": ["zone"], "x-display": "plain",
        "properties": {"zone": {"type": "string", "title": "Zone"},
            "scale": {"type": "number"}}
    });
    let more = serde_json::json!({
        "proposed_role": "scout", "rearmed": {"by": "ada", "at": 1_765_995_000.000_000_5,
            "note": "again", "told_at": 1_765_995_001.0},
        "links": [{"label": "the build", "url": "https://ci.example/1"}],
        "revision": 2,
        "earlier": [{"revision": 1, "reason": "first", "target": "origin:refs/heads/next",
            "links": [{"label": "a", "url": "https://a.example"}],
            "options": [{"id": "x", "title": "X", "target": "main"}], "form": form,
            "at": 1_765_980_000.123_456_7}],
        "thread": [{"kind": "rework", "by": "ada", "at": 1_765_981_000.123_456_7, "text": "no",
            "revision": 1, "told_at": 1_765_981_001.5},
            {"kind": "reply", "by": "007", "at": 1_765_981_002.0, "text": "yes", "revision": 1}],
        "awaiting": "agent",
        "options": [{"id": "x", "title": "X", "detail": "d", "target": "main"},
            {"id": "y", "title": "Y", "target": "next"}],
        "title": "Where", "form": form, "recommended": "x",
        "on_expiry": "enact_recommendation", "unchecked": ["merge PR 7"], "re_asks": 3,
        "charge": true
    });
    let waiting = request("full-waiting", "m-1", PUSH, more.clone());
    let decided = decision(
        &request("full-decided", "m-1", PUSH, more),
        serde_json::json!({
            "note": "go", "revoked": {"by": "bob", "at": 1_765_990_002.000_000_2, "note": "stop"},
            "notified_at": 1_765_990_003.0, "spent_at": 1_765_990_004.000_000_7,
            "used_at": 1_765_990_005.0, "superseded_by": "run-2", "option": "y",
            "answers": {"zone": "data:;base64,YQ==", "scale": 2.0}
        }),
    );
    [ApprovalStatus::Pending(waiting), decided]
}

fn class(id: &str, more: serde_json::Value) -> ClassAuthorization {
    let mut value = serde_json::json!({
        "id": id, "operation": "G", "kinds": ["push", "merge"], "target_pattern": "origin:*",
        "agents": ["007"], "roles": ["scout"], "clearance_min": "field", "uses": 0,
        "expires_at": NOW + 3_600.0, "signer": "ada", "created_at": 1_765_990_000.000_000_7
    });
    value
        .as_object_mut()
        .unwrap()
        .extend(more.as_object().unwrap().clone());
    serde_json::from_value(value).unwrap()
}

/// What the database answers of every request of the Mission, expiring none.
fn asked(registry: &SqlRegistry, mission: &str) -> Vec<ApprovalStatus> {
    registry.mission_approvals("G", mission, 0.0).unwrap()
}

#[test]
fn green_ink_kept_as_text_moves_with_every_field_and_back() {
    on_each_database(|location| {
        make_version_3(location);
        let database = raw(location);
        let [waiting, decided] = full();
        // The later request first: a Mission's requests are listed as they were filed.
        insert_approval(&database, &decided, 40);
        insert_approval(&database, &waiting, 41);
        let grant = class(
            "class-1",
            serde_json::json!({"max_uses": 9, "uses": 2, "proposed_roles": ["scout"]}),
        );
        let withdrawn = class(
            "class-2",
            serde_json::json!({"revoked": {"by": "bob", "at": 1_765_990_009.000_000_5,
                "note": "no more"}}),
        );
        insert_class(&database, &grant);
        insert_class(&database, &withdrawn);

        let registry = SqlRegistry::open(location).unwrap();
        assert_eq!(asked(&registry, "m-1"), [decided.clone(), waiting.clone()]);
        assert_eq!(
            serde_json::to_string(&asked(&registry, "m-1")[0].request()).unwrap(),
            serde_json::to_string(decided.request()).unwrap(),
            "the words and numbers a reader is given are the same"
        );
        assert_eq!(
            registry.class_authorizations("G").unwrap(),
            [grant.clone(), withdrawn.clone()]
        );
        assert!(!has_table(&database, "ai6_approvals"));
        assert!(!has_table(&database, "ai6_class_authorizations"));

        // After the move: a request is filed and approved, and what stood is withdrawn.
        let later = request("later", "m-1", ("merge", "PR 7"), serde_json::json!({}));
        registry.request_approval(&later).unwrap();
        let approved = registry
            .decide_approval("G", "later", &Ruling::approve("ada", 1, NOW, NOW + 60.0))
            .unwrap();
        let revoked = registry
            .revoke_approval("G", "later", &Revocation::new("bob", NOW + 1.0, None))
            .unwrap();
        assert_ne!(revoked, approved);
        registry
            .revoke_class_authorization("G", "class-1", "bob", NOW)
            .unwrap();
        let now = asked(&registry, "m-1");
        assert_eq!(now.last().unwrap(), &ApprovalStatus::Decided(revoked));
        let classes = registry.class_authorizations("G").unwrap();
        drop(registry);

        SqlOptions::default().move_back(location).unwrap();
        assert_eq!(
            text(
                location,
                "SELECT record FROM ai6_approvals WHERE id = 'full-waiting'"
            ),
            serde_json::to_string(waiting.request()).unwrap()
        );
        let kept = text(
            location,
            "SELECT record FROM ai6_approvals WHERE id = 'later' AND state = 'decided'",
        );
        assert!(
            serde_json::from_str::<Approval>(&kept)
                .unwrap()
                .revoked
                .is_some(),
            "what was withdrawn stays withdrawn: {kept}"
        );
        let kept = text(
            location,
            "SELECT record FROM ai6_class_authorizations WHERE id = 'class-1'",
        );
        assert!(kept.contains("\"revoked\""), "{kept}");
        assert_eq!(
            text(
                location,
                "SELECT record FROM ai6_class_authorizations WHERE id = 'class-2'"
            ),
            serde_json::to_string(&withdrawn).unwrap()
        );
        // The build before numbers what it files with the clock.
        assert!(
            int(
                &database,
                "SELECT revision FROM ai6_clock WHERE name = 'registry'"
            ) >= int(&database, "SELECT max(seq) FROM ai6_approvals")
        );

        let again = SqlRegistry::open(location).unwrap();
        assert_eq!(asked(&again, "m-1"), now);
        assert_eq!(again.class_authorizations("G").unwrap(), classes);
    });
}

/// `record` as a build before Sessions became Runs wrote it.
fn as_first_written(record: &impl serde::Serialize) -> String {
    let text = serde_json::to_string(record).unwrap();
    let earlier = text.replacen("\"run\":", "\"session\":", 1);
    assert_ne!(earlier, text);
    earlier
}

#[test]
fn green_ink_of_the_first_shape_moves_in_the_current_one_and_keeps_its_text() {
    on_each_database(|location| {
        make_earlier(location);
        let database = raw(location);
        let [waiting, decided] = full();
        let ApprovalStatus::Decided(approval) = &decided else {
            panic!("the second is decided");
        };
        let early = as_first_written(waiting.request());
        insert_text(&database, waiting.request(), "pending", &early, 1);
        insert_text(
            &database,
            decided.request(),
            "decided",
            &as_first_written(approval),
            2,
        );
        let registry = SqlRegistry::open(location).unwrap();
        assert_eq!(asked(&registry, "m-1"), [waiting, decided]);
        drop(registry);
        SqlOptions::default().move_back(location).unwrap();
        assert_eq!(
            text(
                location,
                "SELECT record FROM ai6_approvals WHERE id = 'full-waiting'"
            ),
            early
        );
    });
}

#[test]
fn green_ink_that_does_not_read_stops_the_start_by_name_and_says_nothing_of_it() {
    on_each_database(|location| {
        make_earlier(location);
        let database = raw(location);
        let asked = request("odd-1", "m-1", PUSH, serde_json::json!({}));
        let good = serde_json::to_string(&asked).unwrap();
        let grant = class("class-9", serde_json::json!({}));
        for (table, planted) in [
            ("ai6_approvals", r#"{"secret":"hunter2"}"#.to_owned()),
            // A word where a time belongs, which a message must not repeat.
            (
                "ai6_approvals",
                good.replacen(
                    "\"requested_at\":1765990000",
                    "\"requested_at\":\"hunter2\"",
                    1,
                )
                .replacen(".0000012", "", 1),
            ),
            // The record of another Mission than its row's.
            ("ai6_approvals", good.replacen("m-1", "m-2", 1)),
            (
                "ai6_approvals",
                good.replacen("\"expires_at\":", "\"expires_at\":-9e12,\"x\":", 1)
                    .replacen(",\"x\":1766003600.1234567", "", 1),
            ),
            (
                "ai6_class_authorizations",
                serde_json::to_string(&grant)
                    .unwrap()
                    .replacen("class-9", "hunter2", 1),
            ),
        ] {
            let key = if table == "ai6_approvals" {
                insert_text(&database, &asked, "pending", &planted, 1);
                "odd-1"
            } else {
                insert(
                    &database,
                    "INSERT INTO ai6_class_authorizations VALUES ('G', 'class-9', 1.0, $1, 1)",
                    &[planted.as_str().into()],
                );
                "class-9"
            };
            let refused = SqlRegistry::open(location).unwrap_err();
            assert_eq!(refused.kind(), io::ErrorKind::InvalidData, "{refused}");
            let said = refused.to_string();
            assert!(
                said.contains(&format!("\"G\", \"{key}\"")) && said.contains(table),
                "{planted}: {said}"
            );
            assert!(!said.contains("hunter2"), "{said}");
            assert_unmoved(location, 0);
            let reading = SqlOptions::default().into_builder().migrate(false).build();
            let to_move = reading.rows_to_move(location).unwrap().unwrap();
            assert_eq!(to_move.unmovable[0].key, format!("G/{key}"));
            assert_eq!(to_move.unmovable[0].table, table);
            insert(&database, &format!("DELETE FROM {table}"), &[]);
        }
        SqlRegistry::open(location).unwrap();
    });
}

#[test]
fn green_ink_has_a_column_for_each_field_and_no_text_of_a_record() {
    on_each_database(|location| {
        SqlRegistry::open(location).unwrap();
        let database = raw(location);
        assert!(!has_table(&database, "ai6_approvals"));
        let held = columns(&database, "ai6_rec_approvals");
        for column in [
            "scope_kind",
            "scope_target",
            "requested_at",
            "expires_at",
            "rearmed_by",
            "awaiting",
            "on_expiry",
            "decided_decision",
            "decided_signer",
            "decided_expires_at",
            "decided_revoked_by",
            "decided_spent_at",
            "decided_used_at",
        ] {
            assert!(held.iter().any(|name| name == column), "{column}: {held:?}");
        }
        let classes = columns(&database, "ai6_rec_class_authorizations");
        for column in ["kinds", "uses", "expires_at", "revoked_at"] {
            assert!(classes.iter().any(|name| name == column), "{classes:?}");
        }
        assert!(!held.iter().chain(&classes).any(|name| name == "record"));
    });
}

#[cfg(feature = "sqlite")]
#[test]
fn green_ink_is_found_by_an_index_and_not_among_all() {
    use super::moves_tests::plan_of;
    let store = crate::directorates::registry::suite::SqliteStore::new();
    let location = store.location();
    SqlRegistry::open(&location).unwrap();
    for (asked, wanted) in [
        (
            "mission = ?1 AND operation = ?1 ORDER BY seq, id",
            "(mission=? AND operation=?)",
        ),
        ("mission = ?1", "(mission=?)"),
        (
            "operation = ?1 AND scope_kind = ?1",
            "(operation=? AND scope_kind=?)",
        ),
        (
            "operation = ?1 AND decided_decision = ?1 \
             AND (decided_at, decided_at_nsec) >= (1, 1) ORDER BY decided_at DESC",
            "(operation=? AND decided_decision=?",
        ),
        (
            "operation = ?1 AND decided_decision IS NULL \
             ORDER BY requested_at, requested_at_nsec",
            "(operation=?)",
        ),
        (
            "operation = ?1 AND decided_decision = 'approved' AND question = 0 \
             AND decided_revoked_by IS NULL AND decided_spent_at IS NULL \
             AND decided_used_at IS NULL AND decided_superseded_by IS NULL \
             AND (decided_expires_at, decided_expires_at_nsec) > (1, 1)",
            "(operation=? AND",
        ),
    ] {
        let plan = plan_of(
            &location,
            &format!("SELECT reason FROM ai6_rec_approvals WHERE {asked}"),
            &[Value::from("x")],
        );
        assert!(
            plan.contains("SEARCH") && plan.contains(wanted) && !plan.contains("sqlite_autoindex"),
            "{asked}: {plan}"
        );
    }
}

/// Times to end at, about [`NOW`]: the last double before it and the first after it are a quarter
/// of a microsecond away.
fn ends() -> [f64; 7] {
    [
        NOW - 3_600.0,
        NOW - 0.000_000_7,
        NOW.next_down(),
        NOW,
        NOW.next_up(),
        NOW + 3_600.0,
        // Never, in the seconds of a policy that says so.
        1.0e12,
    ]
}

/// A request in every state and of every age, over three Missions and two steps.
pub(super) fn of_every_state_and_age() -> Vec<ApprovalStatus> {
    let mut made = Vec::new();
    for (age, ends) in ends().into_iter().enumerate() {
        for (scope_name, scope) in [("push", PUSH), ("merge", ("merge", "PR 7"))] {
            let id = |state: &str| format!("{state}-{scope_name}-{age}");
            let mission = format!("m-{}", made.len() % 3);
            let asked = |state: &str, more: serde_json::Value| {
                let mut fields = serde_json::json!({"expires_at": ends});
                fields
                    .as_object_mut()
                    .unwrap()
                    .extend(more.as_object().unwrap().clone());
                request(&id(state), &mission, scope, fields)
            };
            let form = serde_json::json!({"type": "object", "properties": {}});
            for (state, more) in [
                ("waiting", serde_json::json!({})),
                ("sent-back", serde_json::json!({"awaiting": "agent"})),
                (
                    "rearmed",
                    serde_json::json!({"rearmed": {"by": "ada", "at": NOW - 7_200.0}}),
                ),
                (
                    "question",
                    serde_json::json!({"question": true, "title": "t", "form": form}),
                ),
            ] {
                made.push(ApprovalStatus::Pending(asked(state, more)));
            }
            let until = serde_json::json!({"expires_at": ends});
            for (state, more) in [
                ("granted", serde_json::json!({})),
                ("spent", serde_json::json!({"spent_at": NOW - 60.0})),
                ("used", serde_json::json!({"used_at": NOW - 60.0})),
                ("taken", serde_json::json!({"superseded_by": "run-9"})),
                (
                    "revoked",
                    serde_json::json!({"revoked": {"by": "bob", "at": NOW - 1.0}}),
                ),
                ("enacted", serde_json::json!({"signer": "expiry"})),
                (
                    "refused",
                    serde_json::json!({"decision": "rejected", "at": ends, "expires_at": null}),
                ),
            ] {
                let mut fields = until.clone();
                fields
                    .as_object_mut()
                    .unwrap()
                    .extend(more.as_object().unwrap().clone());
                made.push(decision(&asked(state, serde_json::json!({})), fields));
            }
            made.push(decision(
                &asked(
                    "answered",
                    serde_json::json!({"question": true, "title": "t", "form": form}),
                ),
                until,
            ));
            made.push(ApprovalStatus::Decided(expired(&asked(
                "expired",
                serde_json::json!({}),
            ))));
        }
    }
    made
}

/// What a request is at `now`.
fn at(status: &ApprovalStatus, now: f64) -> ApprovalStatus {
    match status {
        ApprovalStatus::Pending(request) if request.expires_at <= now => {
            ApprovalStatus::Decided(expired(request))
        }
        other => other.clone(),
    }
}

/// `status` with an end past the years a column keeps as it is kept: the last second of them.
fn kept(status: &ApprovalStatus) -> ApprovalStatus {
    let last = |at: f64| {
        if at > 253_402_300_799.0 {
            253_402_300_799.0
        } else {
            at
        }
    };
    let mut kept = status.clone();
    match &mut kept {
        ApprovalStatus::Pending(request) => request.expires_at = last(request.expires_at),
        ApprovalStatus::Decided(approval) => {
            approval.request.expires_at = last(approval.request.expires_at);
            approval.expires_at = approval.expires_at.map(last);
            approval.at = last(approval.at);
        }
    }
    kept
}

/// The oracle is the decision the build before took: over the decoded records, in the order they
/// were filed.
#[test]
fn a_run_may_do_after_the_move_what_it_might_before_and_nothing_else() {
    on_each_database(|location| {
        make_version_3(location);
        let made = of_every_state_and_age();
        let database = raw(location);
        for (seq, status) in made.iter().enumerate() {
            insert_approval(&database, status, i64::try_from(seq).unwrap());
        }
        let registry = SqlRegistry::open(location).unwrap();
        let mission = |status: &ApprovalStatus| status.request().mission.as_str().to_owned();
        let mut live = 0;
        let mut compare = |nows: &[f64]| {
            for (kind, target) in [
                PUSH,
                ("push", "refs/heads/main"),
                ("push", "other:refs/heads/main"),
                ("merge", "PR 7"),
                ("merge", "pr #7"),
                ("merge", "PR 8"),
                ("release", "v1"),
            ] {
                let scope = ActionScope::try_new(kind, target).unwrap();
                for name in ["m-0", "m-1", "m-2", "m-3"] {
                    for now in nows.iter().copied() {
                        let may = made
                            .iter()
                            .filter(|status| mission(status) == name)
                            .find_map(|status| match status {
                                ApprovalStatus::Decided(approval)
                                    if !approval.request.question
                                        && approval.request.scope.covers(&scope)
                                        && approval.is_live(now) =>
                                {
                                    Some(kept(status))
                                }
                                _ => None,
                            });
                        live += usize::from(may.is_some());
                        let answered = registry
                            .live_approval("G", name, &scope, now)
                            .unwrap()
                            .map(ApprovalStatus::Decided);
                        assert_eq!(answered, may, "{kind} {target} for {name} at {now}");
                    }
                }
            }
        };
        compare(&ends()[..4]);

        let decided = |now: f64| -> Vec<Approval> {
            made.iter()
                .filter_map(|status| match at(&kept(status), now) {
                    ApprovalStatus::Decided(approval) => Some(approval),
                    ApprovalStatus::Pending(_) => None,
                })
                .collect()
        };
        assert_eq!(
            registry.unused_approvals("G", NOW).unwrap(),
            still_unused(decided(NOW), NOW)
        );
        for since in [0.0, NOW - 0.000_000_7, NOW.next_down(), f64::NEG_INFINITY] {
            assert_eq!(
                registry.lapsed_approvals("G", since, NOW).unwrap(),
                never_used(decided(NOW), since, NOW),
                "since {since}"
            );
        }
        let mut waiting: Vec<ApprovalRequest> = made
            .iter()
            .filter_map(|status| match at(&kept(status), NOW) {
                ApprovalStatus::Pending(request) => Some(request),
                ApprovalStatus::Decided(_) => None,
            })
            .collect();
        waiting.sort_by(|a, b| {
            a.requested_at
                .total_cmp(&b.requested_at)
                .then_with(|| a.id.cmp(&b.id))
        });
        assert_eq!(registry.pending_approvals("G", NOW).unwrap(), waiting);
        let most = registry.current_limits().approvals.expired_listed;
        for since in [0.0, NOW.next_down(), NOW, NOW.next_up()] {
            assert_eq!(
                registry.expired_approvals("G", since, NOW).unwrap(),
                newest_expired(decided(NOW), since, most)
            );
            assert_eq!(
                registry.rejected_approvals("G", since).unwrap(),
                newest_rejected(decided(NOW), since, most)
            );
        }
        // Every one of them, spent now: once, and only a live approval.
        let mut spent = 0;
        for status in &made {
            let id = &status.request().id;
            assert_eq!(
                registry.approval("G", id, NOW).unwrap(),
                Some(at(&kept(status), NOW)),
                "{id}"
            );
            let ApprovalStatus::Decided(approval) = status else {
                continue;
            };
            let may = approval.spent_at.is_none() && approval.is_live(NOW);
            spent += usize::from(may);
            assert_eq!(registry.spend_approval("G", id, NOW).unwrap(), may, "{id}");
            assert!(!registry.spend_approval("G", id, NOW).unwrap(), "{id} once");
        }
        assert!(spent > 0);
    });
}

#[test]
fn a_class_approves_after_the_move_what_it_did_before_and_nothing_else() {
    on_each_database(|location| {
        let mut classes = Vec::new();
        for (age, ends) in ends().into_iter().enumerate() {
            for (state, more) in [
                ("standing", serde_json::json!({})),
                ("used-up", serde_json::json!({"max_uses": 2, "uses": 2})),
                ("last", serde_json::json!({"max_uses": 2, "uses": 1})),
                (
                    "withdrawn",
                    serde_json::json!({"revoked": {"by": "bob", "at": NOW - 1.0}}),
                ),
            ] {
                let mut fields = more;
                fields
                    .as_object_mut()
                    .unwrap()
                    .insert("expires_at".to_owned(), ends.into());
                fields.as_object_mut().unwrap().insert(
                    "operation".to_owned(),
                    // An Operation each, so that each is asked alone.
                    format!("G-{state}-{age}").into(),
                );
                classes.push(class(&format!("class-{state}-{age}"), fields));
            }
        }
        make_version_3(location);
        for class in &classes {
            insert_class(&raw(location), class);
        }
        let registry = SqlRegistry::open(location).unwrap();
        let mut granted = 0;
        for class in &classes {
            let asked = request(
                "asked",
                "m-1",
                PUSH,
                serde_json::json!({"operation": class.operation}),
            );
            let approval = registry
                .approve_by_class(&asked, None, "field", NOW)
                .unwrap();
            assert_eq!(approval.is_some(), class.is_live(NOW), "{}", class.id);
            granted += u32::from(approval.is_some());
            let now = registry.class_authorizations(&class.operation).unwrap();
            assert_eq!(now[0].uses, class.uses + u32::from(approval.is_some()));
            assert_eq!(
                registry.approval(&class.operation, "asked", 0.0).unwrap(),
                approval.map(ApprovalStatus::Decided)
            );
        }
        assert!(granted > 0);
    });
}

/// A gate asks before each step: one round trip, and it waits for no write of another family.
#[test]
fn a_gate_s_question_is_one_statement_and_waits_for_no_other_write() {
    on_each_database(|location| {
        let registry = SqlRegistry::open(location).unwrap();
        let asked = request("asked", "m-1", PUSH, serde_json::json!({}));
        registry.request_approval(&asked).unwrap();
        registry
            .decide_approval("G", "asked", &Ruling::approve("ada", 1, NOW, NOW + 60.0))
            .unwrap();
        let scope = ActionScope::try_new(PUSH.0, PUSH.1).unwrap();
        let sent = statements_of(&registry, || {
            let live = registry.live_approval("G", "m-1", &scope, NOW).unwrap();
            assert!(live.is_some());
        });
        assert_eq!(sent, 1);
        let sent = statements_of(&registry, || {
            assert!(registry.spend_approval("G", "asked", NOW).unwrap());
        });
        eprintln!("an approval spent: {sent}");
        assert!(sent <= 5, "{sent}");
        // SQLite has one writer whatever it writes.
        if location.starts_with("sqlite") {
            return;
        }
        let other = raw(location);
        let (held, wait) = mpsc::channel();
        let (done, finish) = mpsc::channel::<()>();
        std::thread::scope(|scope| {
            let other = &other;
            scope.spawn(move || {
                other
                    .write(|tx| {
                        tx.execute(
                            "UPDATE ai6_clock SET revision = revision + 1 WHERE name = 'registry'",
                            &[],
                        )?;
                        held.send(()).unwrap();
                        let _ = finish.recv_timeout(Duration::from_secs(20));
                        Ok::<_, coqui_db::Error>(())
                    })
                    .unwrap();
            });
            wait.recv().unwrap();
            let asked = std::time::Instant::now();
            registry.mark_approval_used("G", "asked", NOW).unwrap();
            assert!(asked.elapsed() < Duration::from_secs(5), "it waited");
            done.send(()).unwrap();
        });
    });
}

#[test]
fn a_mission_s_green_ink_goes_with_it_from_both_tables_and_stays_under_a_live_run() {
    on_each_database(|location| {
        let registry = SqlRegistry::open(location).unwrap();
        registry
            .submit_brief(&crate::directorates::registry::suite::brief("purged"))
            .unwrap();
        let claimed = registry.claim_new(None).unwrap().unwrap();
        let mission = claimed.key().to_owned();
        drop(registry);
        make_version_3(location);
        let database = raw(location);
        let asked = |id: &str, mission: &str| {
            ApprovalStatus::Pending(request(id, mission, PUSH, serde_json::json!({})))
        };
        insert_approval(&database, &asked("goes", &mission), 1);
        insert_approval(&database, &asked("stays", "m-other"), 2);

        let registry = SqlRegistry::open(location).unwrap();
        let run = crate::directorates::registry::runs::NewRun::builder("run-1", &mission, "s-1")
            .number(1, None)
            .build();
        let opened = registry.open_run(run, Duration::from_secs(600)).unwrap();
        registry
            .finish(
                &claimed,
                &crate::MissionOutcome::bare(true),
                true,
                None,
                None,
            )
            .unwrap();
        registry.delete_mission(&mission, None).unwrap_err();
        assert_eq!(asked_ids(&registry, &mission), ["goes"], "nothing went");
        assert!(registry.run("run-1").unwrap().is_some());
        assert_eq!(int(&database, "SELECT count(*) FROM ai6_kept_approvals"), 2);

        registry
            .update_run(
                "run-1",
                "s-1",
                opened.fence,
                crate::directorates::registry::runs::RunUpdate::default()
                    .status(crate::directorates::registry::runs::RunStatus::Ended),
            )
            .unwrap();
        registry.delete_mission(&mission, None).unwrap();
        assert!(asked_ids(&registry, &mission).is_empty());
        assert_eq!(asked_ids(&registry, "m-other"), ["stays"]);
        assert_eq!(text(location, "SELECT id FROM ai6_kept_approvals"), "stays");
    });
}

fn asked_ids(registry: &SqlRegistry, mission: &str) -> Vec<String> {
    asked(registry, mission)
        .iter()
        .map(|status| status.request().id.clone())
        .collect()
}

#[test]
fn a_row_that_does_not_read_is_named_and_refuses_the_gate() {
    on_each_database(|location| {
        let registry = SqlRegistry::open(location).unwrap();
        for id in ["good", "bad"] {
            let asked = request(id, "m-1", PUSH, serde_json::json!({}));
            registry.request_approval(&asked).unwrap();
            registry
                .decide_approval("G", id, &Ruling::approve("ada", 1, NOW, NOW + 60.0))
                .unwrap();
        }
        // A word no build writes, as a hand would.
        insert(
            &raw(location),
            "UPDATE ai6_rec_approvals SET on_expiry = 'hunter2' WHERE id = 'bad'",
            &[],
        );
        let scope = ActionScope::try_new(PUSH.0, PUSH.1).unwrap();
        let refused = registry.live_approval("G", "m-1", &scope, NOW).unwrap_err();
        assert_eq!(refused.kind(), io::ErrorKind::InvalidData);
        assert!(refused.to_string().contains("bad"), "{refused}");
        assert!(!refused.to_string().contains("hunter2"), "{refused}");
        assert_eq!(registry.check_approvals().unwrap().unreadable, ["bad"]);
        assert_eq!(registry.unused_approvals("G", NOW).unwrap().len(), 1);
        registry.spend_approval("G", "bad", NOW).unwrap_err();
        let reading = registry.mission_approvals_reading("G", "m-1", NOW).unwrap();
        assert_eq!(reading.rows.len(), 1);
        assert!(matches!(
            &reading.rows[0],
            ApprovalStatus::Decided(approval) if approval.decision == Decision::Approved
        ));
    });
}
