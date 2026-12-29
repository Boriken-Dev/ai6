//! Authorization, audit and the profile's judgement of the grants to a Station's Bohío node,
//! and the keys people enrol.

use std::sync::Arc;
use std::time::Duration;

use ai6::AuditStore as _;
use ai6::directorates::registry::node_grants::{BohioKeyState, NodeGrantStore as _};
use axum::http::StatusCode;
use serde_json::{Value, json};

use crate::controls::tests::{Served, served_configured};

const ROLES: &str = r#"
    [role.granter]
    actions = ["station.read", "station.host.grant"]

    [role.host]
    actions = ["station.host"]

    [[rule]]
    subject = "person:operator-007"
    scope = "station:worker"
    role = "granter"

    [[rule]]
    subject = "person:viewer-007"
    scope = "station:worker"
    role = "host"
"#;

const KEY: &str = "sha256:00000000000000000000000000000000000000000000000000000000000000aa";
const OTHER: &str = "sha256:00000000000000000000000000000000000000000000000000000000000000bb";

/// A gateway that holds a key certified for host grants.
fn signing(gateway: crate::Gateway) -> crate::Gateway {
    gateway.secret_requester(
        ai6::directorates::registry::node_seal::fixtures::Authority::new()
            .gateway_signer(ai6::directorates::q::sealing::Purpose::HostGrants),
        300.0,
    )
}

async fn served() -> Served {
    served_configured(ROLES, None, None, signing).await
}

#[tokio::test]
async fn a_gateway_with_no_key_to_sign_host_documents_makes_none() {
    let served = served_configured(ROLES, None, None, |gateway| gateway).await;
    let (status, refused) = send(
        &served,
        &served.operator,
        reqwest::Method::POST,
        &grants("worker"),
        Some(json!({"subject": "headquarters", "allow": ["info"]})),
    )
    .await;
    assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE, "{refused}");
    assert!(
        served.registry.node_grants().unwrap().is_empty(),
        "a grant no node would believe was written"
    );
    assert!(audits(&served, "station.host.grant").is_empty());
}

/// A first-start gateway holds no signing key and nobody holds a grant to a Station's host: the
/// loop that answers who may reach a host has nothing to sign, so it does not say it cannot.
#[tokio::test]
async fn a_gateway_with_no_key_and_no_grant_to_answer_for_checks_without_complaint() {
    let held = std::sync::Mutex::new(None);
    let served = served_configured(ROLES, None, None, |gateway| {
        *held.lock().unwrap() = Some(gateway.clone());
        gateway
    })
    .await;
    let gateway = held.lock().unwrap().take().unwrap();
    assert!(served.registry.node_grants().unwrap().is_empty());
    super::refresh_answers(&gateway)
        .await
        .unwrap_or_else(|error| panic!("{}: {}", error.status, "the check was refused"));
}

#[tokio::test]
async fn what_the_gateway_writes_is_signed_by_a_key_certified_for_host_grants() {
    use ai6::directorates::registry::node_grants::Sealed as _;
    let served = served().await;
    let (status, made) = send(
        &served,
        &served.operator,
        reqwest::Method::POST,
        &grants("worker"),
        Some(json!({"subject": "headquarters", "allow": ["info"]})),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{made}");
    let held = served.registry.node_grants().unwrap();
    assert!(
        held[0].seal_of().is_some(),
        "the grant was written unsigned"
    );
}

fn now() -> f64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs_f64()
}

fn audits(served: &Served, action: &str) -> Vec<ai6::AuditRecord> {
    served
        .registry
        .list_audit(500)
        .unwrap()
        .into_iter()
        .filter(|entry| entry.action == action)
        .collect()
}

async fn send(
    served: &Served,
    token: &str,
    method: reqwest::Method,
    path: &str,
    body: Option<Value>,
) -> (StatusCode, Value) {
    let mut request = reqwest::Client::new()
        .request(method, format!("{}{path}", served.base))
        .bearer_auth(token);
    if let Some(body) = body {
        request = request.json(&body);
    }
    let response = request.send().await.unwrap();
    let status = response.status();
    let text = response.text().await.unwrap();
    (
        status,
        serde_json::from_str(&text).unwrap_or(Value::String(text)),
    )
}

fn grants(station: &str) -> String {
    format!("/v1/user/stations/{station}/host/grants")
}

#[tokio::test]
async fn a_grant_needs_station_host_grant_on_that_station() {
    let served = served().await;
    let body = json!({"subject": "headquarters", "allow": ["info", "fs.read"]});

    // A person without it, and a person with it on another Station only, make nothing.
    for (token, station) in [(&served.viewer, "worker"), (&served.operator, "hq")] {
        let (status, _) = send(
            &served,
            token,
            reqwest::Method::POST,
            &grants(station),
            Some(body.clone()),
        )
        .await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{station}");
    }
    assert!(served.registry.node_grants().unwrap().is_empty());
    assert!(audits(&served, "station.host.grant").is_empty());

    // Every Station's node needs it on every Station.
    let every = json!({"node": "*", "subject": "headquarters", "allow": ["info"]});
    let (status, _) = send(
        &served,
        &served.operator,
        reqwest::Method::POST,
        &grants("worker"),
        Some(every),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN, "held on one Station of two");

    let (status, made) = send(
        &served,
        &served.operator,
        reqwest::Method::POST,
        &grants("worker"),
        Some(body),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{made}");
    assert_eq!(made["grant"]["node"], "station:worker");
    assert_eq!(made["grant"]["issued_by"], "person:operator-007");
    assert!(made["findings"].as_array().unwrap().is_empty(), "{made}");
    let id = made["grant"]["id"].as_str().unwrap().to_owned();
    let written = audits(&served, "station.host.grant");
    assert_eq!(written.len(), 1);
    assert_eq!(written[0].actor, "operator-007");
    assert_eq!(written[0].resource.as_deref(), Some("station:worker"));
    assert!(written[0].target.starts_with(&id), "{}", written[0].target);

    // Read and taken away by the same right, and by no other.
    let (status, _) = send(
        &served,
        &served.viewer,
        reqwest::Method::GET,
        &grants("worker"),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    let (status, listed) = send(
        &served,
        &served.operator,
        reqwest::Method::GET,
        &grants("worker"),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(listed["grants"].as_array().unwrap().len(), 1);
    assert!(
        listed["permissions"]
            .as_array()
            .unwrap()
            .contains(&json!("exec"))
    );
    let one = format!("{}/{id}", grants("worker"));
    let (status, _) = send(&served, &served.viewer, reqwest::Method::DELETE, &one, None).await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    assert_eq!(served.registry.node_grants().unwrap().len(), 1);
    let (status, _) = send(
        &served,
        &served.operator,
        reqwest::Method::DELETE,
        &one,
        None,
    )
    .await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    assert!(served.registry.node_grants().unwrap().is_empty());
    assert_eq!(audits(&served, "station.host.revoke").len(), 1);
    let (status, _) = send(
        &served,
        &served.operator,
        reqwest::Method::DELETE,
        &one,
        None,
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);

    // A grant's ID is not used again, even after it was taken away.
    let reuse = json!({"id": id, "subject": "headquarters", "allow": ["info"]});
    let (status, _) = send(
        &served,
        &served.operator,
        reqwest::Method::POST,
        &grants("worker"),
        Some(reuse),
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT);

    // A permission Bohío does not have means nothing and is refused where it is written.
    let unknown = json!({"subject": "headquarters", "allow": ["root"]});
    let (status, _) = send(
        &served,
        &served.operator,
        reqwest::Method::POST,
        &grants("worker"),
        Some(unknown),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
}

#[tokio::test]
async fn a_person_without_station_host_is_refused_at_the_next_question() {
    let served = served().await;
    let registry = &served.registry;
    // viewer-007 holds station.host on worker; ortiz-007 holds nothing; ghost-007 is no one.
    let (_, made) = send(
        &served,
        &served.viewer,
        reqwest::Method::POST,
        "/v1/user/me/bohio-keys",
        Some(json!({"id": KEY})),
    )
    .await;
    assert_eq!(made["person"], "viewer-007");
    for (person, id) in [
        ("ortiz-007", OTHER),
        ("ghost-007", &KEY.replace("aa", "cc")),
    ] {
        registry
            .enrol_bohio_key(
                &ai6::directorates::registry::node_grants::BohioKey::pending(
                    id,
                    person,
                    None,
                    now(),
                    now() + 600.0,
                ),
                now(),
            )
            .unwrap();
    }
    for person in ["viewer-007", "ortiz-007", "ghost-007"] {
        let body = json!({"subject": format!("person:{person}"), "allow": ["info"]});
        let (status, made) = send(
            &served,
            &served.operator,
            reqwest::Method::POST,
            &grants("worker"),
            Some(body),
        )
        .await;
        assert_eq!(status, StatusCode::CREATED, "{made}");
    }
    let mut answers: Vec<_> = registry
        .host_answers()
        .unwrap()
        .into_iter()
        .map(|answer| {
            (
                answer.person.clone(),
                answer.station.clone(),
                answer.permits(now()),
            )
        })
        .collect();
    answers.sort();
    assert_eq!(
        answers,
        [
            ("ghost-007".to_owned(), "worker".to_owned(), false),
            ("ortiz-007".to_owned(), "worker".to_owned(), false),
            ("viewer-007".to_owned(), "worker".to_owned(), true),
        ],
        "the node is told yes of the one person who holds station.host there, and no of the rest"
    );
}

#[tokio::test]
async fn a_key_enrolment_waits_for_a_handshake() {
    let served = served().await;
    let keys = "/v1/user/me/bohio-keys";
    let (status, made) = send(
        &served,
        &served.viewer,
        reqwest::Method::POST,
        keys,
        Some(json!({"id": KEY, "label": "laptop"})),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{made}");
    assert_eq!(made["state"]["kind"], "pending");
    assert_eq!(audits(&served, "station.host.key.enrol").len(), 1);

    let (_, listed) = send(&served, &served.viewer, reqwest::Method::GET, keys, None).await;
    assert_eq!(listed["keys"].as_array().unwrap().len(), 1);
    assert_eq!(listed["keys"][0]["state"]["kind"], "pending");

    // Nothing proves it before a node sees it, and nothing after the wait.
    let held = served.registry.bohio_key(KEY).unwrap().unwrap();
    assert!(matches!(held.state, BohioKeyState::Pending { .. }));
    assert_eq!(
        served
            .registry
            .prove_bohio_key(
                KEY,
                now() + Duration::from_secs(10_000).as_secs_f64(),
                "worker",
                None
            )
            .unwrap(),
        None,
        "a handshake after the wait proved a key"
    );
    assert_eq!(
        served
            .registry
            .prove_bohio_key(KEY, now() + 5.0, "worker", None)
            .unwrap()
            .as_deref(),
        Some("viewer-007")
    );
    let (_, listed) = send(&served, &served.viewer, reqwest::Method::GET, keys, None).await;
    assert_eq!(listed["keys"][0]["proof"]["station"], "worker");

    let (status, _) = send(
        &served,
        &served.viewer,
        reqwest::Method::POST,
        keys,
        Some(json!({"id": KEY})),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "the same person enrolling again");
    let (status, _) = send(
        &served,
        &served.viewer,
        reqwest::Method::DELETE,
        &format!("{keys}/{KEY}"),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    assert!(served.registry.bohio_keys().unwrap().is_empty());
    assert_eq!(audits(&served, "station.host.key.remove").len(), 1);

    let (status, _) = send(
        &served,
        &served.viewer,
        reqwest::Method::POST,
        keys,
        Some(json!({"id": "sha256:short"})),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
}

#[tokio::test]
async fn the_texts_of_a_grant_and_a_key_are_held_to_the_setting() {
    let mut unex = ai6::UnexLimits::default();
    unex.text.host_grant_bytes = ai6::Limit::at(8);
    let served = served_configured(ROLES, None, Some(unex), signing).await;
    for (text, fits) in [("/nine/by", true), ("/nine/byt", false)] {
        let (status, answer) = send(
            &served,
            &served.operator,
            reqwest::Method::POST,
            &grants("worker"),
            Some(json!({"subject": "headquarters", "allow": ["fs.read"], "fs_roots": [text]})),
        )
        .await;
        assert_eq!(status == StatusCode::BAD_REQUEST, !fits, "{text}: {answer}");
        let (status, answer) = send(
            &served,
            &served.viewer,
            reqwest::Method::POST,
            "/v1/user/me/bohio-keys",
            Some(json!({"id": KEY, "label": text})),
        )
        .await;
        assert_eq!(status == StatusCode::BAD_REQUEST, !fits, "{text}: {answer}");
    }
}

#[tokio::test]
async fn a_key_enrolled_by_one_person_is_refused_for_another() {
    let served = served().await;
    let keys = "/v1/user/me/bohio-keys";
    send(
        &served,
        &served.viewer,
        reqwest::Method::POST,
        keys,
        Some(json!({"id": KEY})),
    )
    .await;
    let (status, refused) = send(
        &served,
        &served.operator,
        reqwest::Method::POST,
        keys,
        Some(json!({"id": KEY})),
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT, "{refused}");
    let (status, _) = send(
        &served,
        &served.operator,
        reqwest::Method::DELETE,
        &format!("{keys}/{KEY}"),
        None,
    )
    .await;
    assert_eq!(
        status,
        StatusCode::NOT_FOUND,
        "another person's key is no key"
    );
    let held = served.registry.bohio_key(KEY).unwrap().unwrap();
    assert_eq!(held.person, "viewer-007");
    let (_, listed) = send(&served, &served.operator, reqwest::Method::GET, keys, None).await;
    assert!(listed["keys"].as_array().unwrap().is_empty());
}

#[tokio::test]
async fn an_exec_grant_is_judged_by_the_chosen_profile() {
    // The profile that ships reports it: the grant is made, and the answer says where it is
    // outside the profile.
    let served = served().await;
    let body = json!({"subject": "headquarters", "allow": ["info", "exec", "shell"]});
    let (status, made) = send(
        &served,
        &served.operator,
        reqwest::Method::POST,
        &grants("worker"),
        Some(body.clone()),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{made}");
    let findings = made["findings"].as_array().unwrap();
    assert_eq!(findings.len(), 1, "{made}");
    assert_eq!(findings[0]["key"], "grant.reaches");
    assert_eq!(findings[0]["response"], "report");

    // A profile a person chose that refuses it: nothing is made, nothing is audited as made,
    // and a grant that stays inside the profile is.
    let directory = crate::controls::tests::CaseDir::new();
    std::fs::write(
        directory.path().join("policies.toml"),
        "use = \"no-exec\"\n[policy.no-exec]\nfrom = \"default\"\n\
         [policy.no-exec.rules.facts]\n\
         \"grant.reaches\" = { expect = \"subset_of\", values = [\"session\"], on_unmet = \"refuse\" }\n",
    )
    .unwrap();
    let roster: Arc<dyn ai6::ConfigProvider> = Arc::new(ai6::FileProvider::new(directory.path()));
    let strict = served_configured(ROLES, Some(roster), None, signing).await;
    let (status, refused) = send(
        &strict,
        &strict.operator,
        reqwest::Method::POST,
        &grants("worker"),
        Some(body),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{refused}");
    assert!(refused.to_string().contains("grant.reaches"), "{refused}");
    assert!(strict.registry.node_grants().unwrap().is_empty());
    assert!(audits(&strict, "station.host.grant").is_empty());
    let inside = json!({"subject": "headquarters", "allow": ["info", "session"]});
    let (status, made) = send(
        &strict,
        &strict.operator,
        reqwest::Method::POST,
        &grants("worker"),
        Some(inside),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{made}");
    assert!(made["findings"].as_array().unwrap().is_empty());
}

#[tokio::test]
async fn a_grant_keeps_the_forward_rules_it_was_made_with() {
    let served = served().await;
    let body = json!({
        "subject": "station:peer",
        "allow": ["info", "forward.listen"],
        "forward_listen": ["127.0.0.1:0"],
        "forward_connect": ["127.0.0.1:0"],
    });
    let (status, made) = send(
        &served,
        &served.operator,
        reqwest::Method::POST,
        &grants("worker"),
        Some(body),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{made}");
    assert_eq!(made["grant"]["forward_listen"], json!(["127.0.0.1:0"]));
    let held = served.registry.node_grants().unwrap();
    assert_eq!(held.len(), 1);
    assert_eq!(held[0].forward_listen, ["127.0.0.1:0"]);
    assert_eq!(held[0].forward_connect, ["127.0.0.1:0"]);

    // A rule that is not plain text is refused with nothing made.
    let bad = json!({"subject": "station:peer", "allow": ["info"], "forward_listen": ["a\nb"]});
    let (status, _) = send(
        &served,
        &served.operator,
        reqwest::Method::POST,
        &grants("worker"),
        Some(bad),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(served.registry.node_grants().unwrap().len(), 1);
}

/// Who may write a Theater record, and with it where credentials go, besides what [`ROLES`] says: the operator, and
/// the viewer who holds no right to grant on the host.
const THEATER_ROLES: &str = r#"
    [role.theaters]
    actions = ["config.read", "config.manage"]

    [[rule]]
    subject = "person:operator-007"
    scope = "config:theater"
    role = "theaters"

    [[rule]]
    subject = "person:viewer-007"
    scope = "config:theater"
    role = "theaters"

    [[rule]]
    subject = "person:operator-007"
    scope = "config:secret"
    role = "theaters"

    [[rule]]
    subject = "person:viewer-007"
    scope = "config:secret"
    role = "theaters"
"#;

#[cfg(feature = "cli")]
async fn served_with_theaters() -> (Served, crate::controls::tests::CaseDir) {
    served_with_theaters_under(None).await
}

/// As [`served_with_theaters`], with `policies` as the stored `policies` record.
#[cfg(feature = "cli")]
async fn served_with_theaters_under(
    policies: Option<Value>,
) -> (Served, crate::controls::tests::CaseDir) {
    let directory = crate::controls::tests::CaseDir::new();
    let location = format!("sqlite:{}", directory.path().join("roster.db").display());
    let source: std::sync::Arc<dyn ai6::ConfigProvider> =
        std::sync::Arc::new(ai6::SqlProvider::open(&location).unwrap());
    if let Some(policies) = policies {
        source
            .put(
                ai6::ConfigRecord::Policies,
                &ai6::ConfigScope::Global,
                ai6::ConfigRecord::SINGLETON_KEY,
                &serde_json::from_value(policies).unwrap(),
            )
            .unwrap();
    }
    let served = served_configured(
        &format!("{ROLES}{THEATER_ROLES}"),
        Some(source),
        None,
        signing,
    )
    .await;
    (served, directory)
}

fn theater(kind: &str) -> String {
    format!("/v1/user/roster/theaters/{kind}")
}

#[cfg(feature = "cli")]
#[tokio::test]
async fn configuring_a_theater_on_another_stations_host_writes_the_signed_grant_and_removing_it_takes_it_away()
 {
    use ai6::directorates::registry::node_grants::{NodeScope, NodeSubject, Sealed as _};
    let (served, _directory) = served_with_theaters().await;
    let (status, body) = send(
        &served,
        &served.operator,
        reqwest::Method::PUT,
        &theater("lab"),
        Some(json!({"access": {"station": "worker"}})),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    // The Station that manages the Theater (every Station but the host, for a Theater of all) holds
    // the permissions the gateway's setting names, on the host's node, signed.
    let held = served.registry.node_grants().unwrap();
    assert_eq!(held.len(), 1, "{held:?}");
    let grant = &held[0];
    assert_eq!(grant.node, NodeScope::Station("worker".to_owned()));
    assert_eq!(grant.subject, NodeSubject::Station("hq".to_owned()));
    assert_eq!(
        grant.allow,
        ["info", "fs.read", "fs.write", "exec", "shell"].map(str::to_owned)
    );
    assert_eq!(grant.fs_roots, ["/".to_owned()]);
    assert_eq!(grant.issued_by, "theater:lab");
    assert!(grant.seal_of().is_some(), "the grant was written unsigned");
    assert!(
        grant.live(now()),
        "a Theater's grant stands until the Theater changes"
    );
    let made = audits(&served, "station.host.grant");
    assert_eq!(made.len(), 1);
    assert!(
        made[0].target.contains("station:hq") && made[0].target.contains("lab"),
        "{made:?}"
    );

    // The same Theater written again makes no second grant.
    let (status, _) = send(
        &served,
        &served.operator,
        reqwest::Method::PUT,
        &theater("lab"),
        Some(json!({"access": {"station": "worker"}})),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(served.registry.node_grants().unwrap().len(), 1);

    // Moved to this host's own access, the Theater needs none.
    let (status, _) = send(
        &served,
        &served.operator,
        reqwest::Method::PUT,
        &theater("lab"),
        Some(json!({"access": "local"})),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert!(served.registry.node_grants().unwrap().is_empty());

    // And removing the Theater takes the grant it made away.
    let (status, _) = send(
        &served,
        &served.operator,
        reqwest::Method::PUT,
        &theater("lab"),
        Some(json!({"access": {"station": "worker"}})),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(served.registry.node_grants().unwrap().len(), 1);
    let (status, body) = send(
        &served,
        &served.operator,
        reqwest::Method::DELETE,
        &theater("lab"),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert!(served.registry.node_grants().unwrap().is_empty());
    assert_eq!(audits(&served, "station.host.revoke").len(), 2);
}

#[cfg(feature = "cli")]
#[tokio::test]
async fn a_theater_on_a_host_whose_grant_the_writer_may_not_make_is_not_stored() {
    let (served, _directory) = served_with_theaters().await;
    // The viewer may write Theaters but holds nothing on the host.
    let (status, body) = send(
        &served,
        &served.viewer,
        reqwest::Method::PUT,
        &theater("lab"),
        Some(json!({"access": {"station": "worker"}})),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{body}");
    assert!(served.registry.node_grants().unwrap().is_empty());
    let (status, listed) = send(
        &served,
        &served.viewer,
        reqwest::Method::GET,
        "/v1/user/roster/theaters",
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{listed}");
    assert!(
        !listed.to_string().contains("lab"),
        "nothing was stored: {listed}"
    );
    // A Theater that needs no grant is the viewer's to write.
    let (status, _) = send(
        &served,
        &served.viewer,
        reqwest::Method::PUT,
        &theater("lab"),
        Some(json!({"access": "local"})),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert!(served.registry.node_grants().unwrap().is_empty());
}

/// Puts Theater `key` as `token`'s person.
#[cfg(feature = "cli")]
async fn put_theater(
    served: &Served,
    token: &str,
    key: &str,
    access: Value,
) -> (StatusCode, Value) {
    let body = Some(json!({"access": access}));
    send(served, token, reqwest::Method::PUT, &theater(key), body).await
}

/// Applies Theater `lab` with `access` as `token`'s person.
#[cfg(feature = "cli")]
async fn apply_theater(
    served: &Served,
    token: &str,
    access: Value,
    dry_run: bool,
) -> (StatusCode, Value) {
    let body = json!({"dry_run": dry_run, "records": [
        {"kind": "theater", "key": "lab", "definition": {"access": access}}
    ]});
    let path = "/v1/user/resources/apply";
    send(served, token, reqwest::Method::POST, path, Some(body)).await
}

#[cfg(feature = "cli")]
fn node(server: &str) -> Value {
    json!({"node": {"endpoint": "tcp://build.example:7000", "server": server}})
}

/// Station `worker`'s node record: its node is [`KEY`] and its repairs dial with [`OTHER`].
#[cfg(feature = "cli")]
fn publish_worker(served: &Served) {
    use ai6::directorates::registry::node_grants::StationNode;
    served
        .registry
        .publish_station_node(
            &StationNode::unsigned("worker", KEY, Vec::new(), "ai6", "1", 10.0).repairing(OTHER),
        )
        .unwrap();
}

#[cfg(feature = "cli")]
const NOBODYS: &str = "sha256:00000000000000000000000000000000000000000000000000000000000000cc";

#[cfg(feature = "cli")]
#[tokio::test]
async fn a_theater_that_reaches_a_stations_host_in_any_form_needs_the_right_to_grant_there() {
    let (served, _directory) = served_with_theaters().await;
    publish_worker(&served);
    // A carrier that stands: whoever stores a Theater reached through it reaches the host too.
    let (status, body) = put_theater(
        &served,
        &served.operator,
        "edge",
        json!({"station": "worker"}),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let through = json!({"node": {"endpoint": "tcp://build.example:7000", "server": NOBODYS, "through": "edge"}});
    for access in [
        json!({"station": "worker"}),
        node(KEY),
        node(OTHER),
        node(&format!("sha256:{}", KEY[7..].to_uppercase())),
        through,
    ] {
        let (status, body) = put_theater(&served, &served.viewer, "lab", access.clone()).await;
        assert_eq!(status, StatusCode::FORBIDDEN, "put {access}: {body}");
        for dry_run in [true, false] {
            let (status, body) =
                apply_theater(&served, &served.viewer, access.clone(), dry_run).await;
            assert_eq!(status, StatusCode::FORBIDDEN, "apply {access}: {body}");
        }
        // The operator holds the right on the host.
        let (status, body) = apply_theater(&served, &served.operator, access.clone(), true).await;
        assert_eq!(status, StatusCode::OK, "{access}: {body}");
        let (status, body) = put_theater(&served, &served.operator, "kept", access.clone()).await;
        assert_eq!(status, StatusCode::OK, "{access}: {body}");
    }
    let (_, listed) = send(
        &served,
        &served.viewer,
        reqwest::Method::GET,
        "/v1/user/roster/theaters",
        None,
    )
    .await;
    assert!(
        !listed.to_string().contains("lab"),
        "nothing was stored: {listed}"
    );
}

#[cfg(feature = "cli")]
#[tokio::test]
async fn a_node_that_is_no_stations_is_the_writers_to_store() {
    let (served, _directory) = served_with_theaters().await;
    publish_worker(&served);
    let (status, body) = put_theater(&served, &served.viewer, "lab", node(NOBODYS)).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let (status, body) = apply_theater(&served, &served.viewer, json!("local"), false).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert!(served.registry.node_grants().unwrap().is_empty());
}

#[cfg(feature = "cli")]
#[tokio::test]
async fn a_theater_whose_node_cannot_be_looked_up_is_not_stored_and_the_answer_says_why() {
    use ai6::directorates::registry::factors::{FactorChange, FactorStore as _};
    let (served, _directory) = served_with_theaters().await;
    served
        .registry
        .factor_update("station_nodes", "worker", &mut |_| {
            Ok(FactorChange::Put("{".to_owned()))
        })
        .unwrap();
    for (status, body) in [
        put_theater(&served, &served.operator, "lab", node(NOBODYS)).await,
        apply_theater(&served, &served.operator, node(NOBODYS), false).await,
    ] {
        assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE, "{body}");
        let said = body.to_string();
        assert!(
            said.contains("not known") && said.contains("worker"),
            "{said}"
        );
    }
}

#[cfg(feature = "cli")]
#[tokio::test]
async fn the_policy_judges_every_form_that_reaches_a_stations_host() {
    let rule = json!({"expect": "subset_of", "values": ["session"], "on_unmet": "refuse"});
    let (served, _directory) = served_with_theaters_under(Some(json!({
        "use": "no-exec",
        "policy": {"no-exec": {"from": "default", "rules": {"facts": {"grant.reaches": rule}}}},
    })))
    .await;
    publish_worker(&served);
    for access in [json!({"station": "worker"}), node(KEY)] {
        let (status, body) = put_theater(&served, &served.operator, "lab", access.clone()).await;
        assert_eq!(status, StatusCode::FORBIDDEN, "put {access}: {body}");
        let (status, body) = apply_theater(&served, &served.operator, access.clone(), false).await;
        assert_eq!(status, StatusCode::FORBIDDEN, "apply {access}: {body}");
    }
}
