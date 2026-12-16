//! Where the records a proposal acts on stand, read as the person: what Confirm compares to learn
//! that the world moved after the person was shown the card.
//!
//! Each kind of request names the record it acts on (a Mission, a Run, an issue, an account, a
//! charge, a pool, a Station's settings, an Agent, a sleeper, a class authorization, a held
//! brief or a proposal), and the route that lists or shows it is read with the person's own
//! credential. What comes back is digested without its clocks and counters, so only a change of
//! the record itself reads as a change. A request on a kind this table does not know is
//! [`Reads::Uncovered`]: the card says it is not re-checked at Confirm.

use ai6::wire::OpaqueJson;
use axum::http::Method;
use guatiao::schema::{FieldRef, validate::read_text};
use guatiao::{Alloc, List, Map, TryAsMut, TryAsRef, Value};
use guatiao_serde::{Presentation, text::json};
use serde::{Deserialize, Serialize};

use super::tools::{self, Call, read};
use super::{actions, digest};
use crate::Gateway;

/// One read of a record.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Read {
    /// A Mission's own route: its revision, pending state and Runs.
    Mission { operation: String, mission: String },
    /// A route that shows or lists records; `pick` names the one record of a list.
    Get { path: String, pick: Option<String> },
}

/// What a request's card rests on.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Reads {
    /// These records, possibly none (a request that acts on no existing record).
    Covered(Vec<Read>),
    /// A kind with no read: its card is compared as shown, and says so.
    Uncovered,
}

#[derive(Deserialize)]
struct MissionsBody {
    #[serde(default)]
    missions: Vec<String>,
}

fn get(path: String, pick: Option<&str>) -> Read {
    Read::Get {
        path,
        pick: pick.map(str::to_owned),
    }
}

/// The reads the request of `draft` rests on.
pub(crate) fn reads_of(draft: &actions::Draft) -> Reads {
    let path = draft.call.path.split('?').next().unwrap_or_default();
    let segments: Vec<&str> = path.split('/').filter(|part| !part.is_empty()).collect();
    let ["v1", "user", kind, rest @ ..] = segments.as_slice() else {
        return Reads::Uncovered;
    };
    match (*kind, rest) {
        ("runs", [run]) => Reads::Covered(vec![get(format!("/v1/runs/{run}"), None)]),
        ("operations", [operation, "missions", "delete"]) => {
            let missions = draft
                .call
                .body
                .as_ref()
                .and_then(read::<MissionsBody>)
                .map(|body| body.missions)
                .unwrap_or_default();
            Reads::Covered(
                missions
                    .into_iter()
                    .map(|mission| Read::Mission {
                        operation: (*operation).to_owned(),
                        mission,
                    })
                    .collect(),
            )
        }
        // Recovering history reads and changes no one Mission, and is safe to repeat.
        ("operations", [_, "missions", "backfill"]) => Reads::Covered(Vec::new()),
        ("operations", [_, "missions", "purge"]) => Reads::Uncovered,
        ("operations", [operation, "missions", mission, tail @ ..]) => {
            let mut reads = vec![Read::Mission {
                operation: (*operation).to_owned(),
                mission: (*mission).to_owned(),
            }];
            if let ["issues", issue, ..] = tail {
                reads.push(get(
                    format!("/v1/user/operations/{operation}/missions/{mission}/issues"),
                    Some(issue),
                ));
            }
            Reads::Covered(reads)
        }
        // A new Mission or issue acts on no record that exists.
        ("operations", [_, "missions" | "issues"]) => Reads::Covered(Vec::new()),
        ("operations", [operation, "pools", ..]) => Reads::Covered(vec![get(
            format!("/v1/user/operations/{operation}/pools"),
            None,
        )]),
        ("operations", [operation, "agents", agent, ..]) => Reads::Covered(vec![get(
            format!("/v1/user/operations/{operation}/agents"),
            Some(agent),
        )]),
        ("operations", [operation, "agent-roles", role]) => Reads::Covered(vec![get(
            format!("/v1/user/operations/{operation}/agent-roles"),
            Some(role),
        )]),
        ("operations", [operation, "sleepers", name, ..]) => Reads::Covered(vec![get(
            format!("/v1/user/operations/{operation}/sleepers"),
            Some(name),
        )]),
        ("operations", [operation, "class-authorizations", rest @ ..]) => {
            Reads::Covered(vec![get(
                format!("/v1/user/operations/{operation}/class-authorizations"),
                rest.first().copied(),
            )])
        }
        ("operations", [operation, "held-briefs", key, ..]) => Reads::Covered(vec![get(
            format!("/v1/user/operations/{operation}/held-briefs"),
            Some(key),
        )]),
        ("operations", [operation, "mission-proposals", id, ..]) => Reads::Covered(vec![get(
            format!("/v1/user/operations/{operation}/mission-proposals"),
            Some(id),
        )]),
        ("operations", [operation, "issue-proposals", id, ..]) => Reads::Covered(vec![get(
            format!("/v1/user/operations/{operation}/issue-proposals"),
            Some(id),
        )]),
        ("accounts", [name, ..]) => {
            Reads::Covered(vec![get("/v1/user/accounts".to_owned(), Some(name))])
        }
        ("charges", [scope, ..]) => {
            Reads::Covered(vec![get(format!("/v1/user/charges/{scope}"), None)])
        }
        ("assistant", ["pools", ..]) => {
            Reads::Covered(vec![get("/v1/user/assistant/pools".to_owned(), None)])
        }
        ("stations", [station, "settings"]) => Reads::Covered(vec![get(
            format!("/v1/user/stations/{station}/settings"),
            None,
        )]),
        ("quarantine", [agent, "release"]) => {
            Reads::Covered(vec![get("/v1/user/quarantine".to_owned(), Some(agent))])
        }
        _ => Reads::Uncovered,
    }
}

/// Where a Mission stands, as its route reports it.
#[derive(Serialize, Deserialize)]
struct MissionStand {
    revision: Option<u64>,
    #[serde(default)]
    pending: Option<OpaqueJson>,
    #[serde(default)]
    runs: Vec<RunStand>,
}

#[derive(Serialize, Deserialize)]
struct RunStand {
    run_id: String,
    state: Option<String>,
    sequence: u64,
}

/// The time keys that move without the record changing: when it was last used, renewed, checked
/// or sampled. Every other `*_at` is state (`expires_at`, `spent_at`, `used_at`, `revoked_at`),
/// so a change in one makes the preview differ.
const CLOCKS: &[&str] = &[
    "updated_at",
    "last_used_at",
    "last_activity_at",
    "last_attempt_at",
    "last_mission_at",
    "last_at",
    "renewed_at",
    "notified_at",
    "warned_at",
    "observed_at",
    "sampled_at",
    "checked_at",
    "retry_at",
    "resets_at",
    "idle_ends_at",
    "turn_at",
    "triage_turn_at",
];

/// The keys of a record that move without the record changing: clocks and counters.
fn volatile(key: &str) -> bool {
    CLOCKS.contains(&key)
        || key.ends_with("_seen")
        || key.ends_with("_ahead")
        || matches!(
            key,
            "usage" | "usage_percent" | "used" | "remaining" | "window"
        )
}

fn steady(value: &mut Value) {
    if let Some(members) = TryAsMut::<Map>::try_as_mut(value) {
        let clocks_and_counters: Vec<_> = members
            .keys()
            .filter(|key| volatile(key))
            .map(str::to_owned)
            .collect();
        for key in clocks_and_counters {
            members.discard(&key);
        }
        for (_, member) in members.iter_mut() {
            steady(member);
        }
    } else if let Some(items) = TryAsMut::<List>::try_as_mut(value) {
        items.iter_mut().for_each(steady);
    }
}

/// Whether some top-level text of `record` is `pick`.
fn is_named(record: &Value, pick: &str) -> bool {
    TryAsRef::<Map>::try_as_ref(record).is_some_and(|members| {
        members
            .values()
            .any(|value| TryAsRef::<str>::try_as_ref(value) == Some(pick))
    })
}

/// Digest the record as compact JSON so proposals saved before a gateway upgrade still compare.
fn record_digest(value: &OpaqueJson, pick: Option<&str>) -> Result<String, String> {
    let unreadable = "AI6 returned an unreadable record";
    let text = serde_json::to_string(value).map_err(|_| unreadable)?;
    // Read the compact JSON as a Guatiao value with the number spellings intact.
    let schema = Value::from(true);
    let field = FieldRef::new("record", &schema).expect("true is a schema");
    let mut seen = read_text(field, &text, Alloc::rust()).map_err(|_| unreadable)?;
    if let (Some(pick), Some(items)) = (pick, TryAsRef::<List>::try_as_ref(&seen)) {
        seen = items
            .iter()
            .find(|record| is_named(record, pick))
            .cloned()
            .unwrap_or_else(Value::null);
    }
    steady(&mut seen);
    let text = json::to_string(&seen, Presentation::new()).map_err(|_| unreadable)?;
    Ok(digest(&text))
}

async fn fetch(gateway: &Gateway, bearer: &str, path: String) -> Result<OpaqueJson, String> {
    let call = Call {
        method: Method::GET,
        path,
        body: None,
    };
    let chars = super::gateway_limits(gateway).result_chars;
    match tools::route(gateway, bearer, &call).await {
        Ok((status, value)) if status.is_success() => Ok(value),
        Ok((status, value)) => Err(tools::refusal(status, &value, chars)),
        Err(error) => Err(format!("The request to AI6 failed: {error}")),
    }
}

async fn digest_of(gateway: &Gateway, bearer: &str, one: &Read) -> Result<String, String> {
    match one {
        Read::Mission { operation, mission } => {
            let value = fetch(
                gateway,
                bearer,
                format!("/v1/operations/{operation}/missions/{mission}"),
            )
            .await?;
            let stand: MissionStand = read(&value).ok_or("AI6 returned an unreadable Mission")?;
            Ok(digest(&serde_json::to_string(&stand).unwrap_or_default()))
        }
        Read::Get { path, pick } => {
            let value = fetch(gateway, bearer, path.clone()).await?;
            record_digest(&value, pick.as_deref())
        }
    }
}

/// SHA-256 of where everything the request of `draft` acts on stands now, read as the person who
/// holds `bearer`, and whether it was re-checked at all.
///
/// # Errors
///
/// Why a record could not be read.
pub(crate) async fn stand(
    gateway: &Gateway,
    bearer: &str,
    draft: &actions::Draft,
) -> Result<(String, bool), String> {
    match reads_of(draft) {
        Reads::Uncovered => Ok((String::new(), false)),
        Reads::Covered(reads) => {
            let mut all = String::new();
            for one in &reads {
                all.push_str(&digest_of(gateway, bearer, one).await?);
                all.push(' ');
            }
            Ok((if all.is_empty() { all } else { digest(&all) }, true))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::moneypenny::tools::Call;
    use serde_json::{Value as JsonValue, json};

    fn draft(method: Method, path: &str, body: Option<JsonValue>) -> actions::Draft {
        actions::Draft {
            outside: Default::default(),
            call: Call {
                method,
                path: path.to_owned(),
                body: body.map(|body| OpaqueJson::capture(body).unwrap()),
            },
            scope: actions::Scope::Resource("config:x".to_owned()),
            action: "x",
            summary: String::new(),
        }
    }

    fn covered(method: Method, path: &str, body: Option<JsonValue>) -> Vec<Read> {
        match reads_of(&draft(method, path, body)) {
            Reads::Covered(reads) => reads,
            Reads::Uncovered => panic!("{path} is uncovered"),
        }
    }

    fn digest_of(record: JsonValue) -> String {
        record_digest(&OpaqueJson::capture(record).unwrap(), None).unwrap()
    }

    #[test]
    fn a_changed_expiry_or_spent_time_reads_as_changed_and_a_moved_clock_does_not() {
        let held = json!({
            "id": "k1", "expires_at": 100.0, "spent_at": null, "used_at": null,
            "updated_at": 5.0, "last_used_at": 6.0, "renewed_at": 7.0, "notified_at": 8.0,
            "last_seen": 9.0, "usage": 3
        });
        let base = digest_of(held.clone());
        // The clocks and counters move without the record changing.
        let mut moved = held.clone();
        for (key, value) in [
            ("updated_at", 50.0),
            ("last_used_at", 60.0),
            ("renewed_at", 70.0),
            ("notified_at", 80.0),
            ("last_seen", 90.0),
        ] {
            moved[key] = json!(value);
        }
        moved["usage"] = json!(300);
        assert_eq!(digest_of(moved), base);
        // The state that ends or spends a record is part of it.
        for (key, value) in [
            ("expires_at", json!(200.0)),
            ("spent_at", json!(150.0)),
            ("used_at", json!(150.0)),
        ] {
            let mut changed = held.clone();
            changed[key] = value;
            assert_ne!(digest_of(changed), base, "{key}");
        }
    }

    #[test]
    fn each_kind_names_the_record_it_acts_on() {
        let mission = |operation: &str, mission: &str| Read::Mission {
            operation: operation.to_owned(),
            mission: mission.to_owned(),
        };
        let listed = |path: &str, pick: Option<&str>| get(path.to_owned(), pick);
        assert_eq!(
            covered(
                Method::POST,
                "/v1/user/operations/G/missions/m1/actions",
                None
            ),
            [mission("G", "m1")]
        );
        assert_eq!(
            covered(
                Method::POST,
                "/v1/user/operations/G/missions/delete",
                Some(json!({"missions": ["a", "b"]}))
            ),
            [mission("G", "a"), mission("G", "b")]
        );
        assert_eq!(
            covered(
                Method::POST,
                "/v1/user/operations/G/missions/m1/issues/i7/comments",
                None
            ),
            [
                mission("G", "m1"),
                listed("/v1/user/operations/G/missions/m1/issues", Some("i7"))
            ]
        );
        assert_eq!(
            covered(
                Method::DELETE,
                "/v1/user/operations/G/missions/m1/issues/i7",
                None
            ),
            [
                mission("G", "m1"),
                listed("/v1/user/operations/G/missions/m1/issues", Some("i7"))
            ]
        );
    }

    #[test]
    fn a_backfill_is_no_mission_named_backfill() {
        assert_eq!(
            covered(
                Method::POST,
                "/v1/user/operations/G/missions/backfill",
                None
            ),
            []
        );
        assert_eq!(
            reads_of(&draft(
                Method::POST,
                "/v1/user/operations/G/missions/purge",
                None
            )),
            Reads::Uncovered
        );
    }

    #[test]
    fn records_other_than_missions_are_read_where_they_are_listed() {
        let listed = |path: &str, pick: Option<&str>| vec![get(path.to_owned(), pick)];
        let cases = [
            (
                Method::DELETE,
                "/v1/user/runs/r1",
                Reads::Covered(listed("/v1/runs/r1", None)),
            ),
            (
                Method::POST,
                "/v1/user/accounts/ann/secret",
                Reads::Covered(listed("/v1/user/accounts", Some("ann"))),
            ),
            (
                Method::POST,
                "/v1/user/charges/operation:G/wake",
                Reads::Covered(listed("/v1/user/charges/operation:G", None)),
            ),
            (
                Method::POST,
                "/v1/user/operations/G/pools/p/a/clear-limit",
                Reads::Covered(listed("/v1/user/operations/G/pools", None)),
            ),
            (
                Method::POST,
                "/v1/user/assistant/pools/p/a/clear-limit",
                Reads::Covered(listed("/v1/user/assistant/pools", None)),
            ),
            (
                Method::PUT,
                "/v1/user/stations/hq/settings",
                Reads::Covered(listed("/v1/user/stations/hq/settings", None)),
            ),
            (
                Method::PUT,
                "/v1/user/operations/G/agents/007/clearance",
                Reads::Covered(listed("/v1/user/operations/G/agents", Some("007"))),
            ),
            (
                Method::POST,
                "/v1/user/operations/G/sleepers/nap/fire",
                Reads::Covered(listed("/v1/user/operations/G/sleepers", Some("nap"))),
            ),
            (
                Method::DELETE,
                "/v1/user/operations/G/class-authorizations/c1",
                Reads::Covered(listed(
                    "/v1/user/operations/G/class-authorizations",
                    Some("c1"),
                )),
            ),
            (Method::PUT, "/v1/user/roster/agents/x", Reads::Uncovered),
        ];
        for (method, path, expected) in cases {
            assert_eq!(reads_of(&draft(method, path, None)), expected, "{path}");
        }
    }

    #[test]
    fn the_named_record_keeps_its_digest_when_only_clocks_and_counters_move() {
        let record = |state, clock, counter| {
            OpaqueJson::capture(json!([
                {"id": "other", "state": "a different record"},
                {"id": "a", "state": state, "updated_at": clock, "usage": {"x": counter},
                 "inner": [{"last_seen": clock, "remaining": counter, "name": "n"}],
                 "ratio": 1.0, "offset": -0.0, "size": u64::MAX}
            ]))
            .unwrap()
        };
        let prior = json!({"id": "a", "state": "open", "inner": [{"name": "n"}],
                           "ratio": 1.0, "offset": -0.0, "size": u64::MAX});
        let expected = digest(&prior.to_string());
        assert_eq!(
            record_digest(&record("open", 1, 3), Some("a")),
            Ok(expected.clone())
        );
        assert_eq!(
            record_digest(&record("open", 2, 4), Some("a")),
            Ok(expected.clone())
        );
        assert_ne!(
            record_digest(&record("closed", 2, 4), Some("a")).unwrap(),
            expected
        );
        assert_eq!(
            record_digest(&record("open", 1, 3), Some("missing")),
            Ok(digest("null"))
        );
    }
}
