//! Content negotiation across the gateway's user routes: guatiao wire, JSON, YAML, TOML and
//! (for documents) Markdown, chosen by `Accept`, with request bodies read by `Content-Type`.

use std::sync::Arc;
use std::time::Duration;

use ai6::directorates::registry::backend::*;
use ai6::wire::access::{Changed, Checked, ChiefBody, PinsView};
use ai6::wire::agents::LowerClearance;
use ai6::wire::link::GUATIAO_MEDIA_TYPE;
use ai6::wire::quartermaster::OpenLoadouts;
use ai6::wire::reports::ClearancesReply;
use ai6::{
    Attempt, Authenticator, Brief, ClearanceGrant, ConfigProvider, ConfigRecord, ConfigScope,
    Directory, FileRegistry, Lookup, Person, SqlProvider, StoredRecord, Verdict,
    guatiao::library::ProviderError,
};
use guatiao::{Alloc, FromValue, ToValue, Value};
use guatiao_serde::Presentation;
use reqwest::StatusCode;
use serde_json::json;
use tokio::sync::oneshot;
use universal_exports::{
    AccessProviders, Gateway, GatewayConfig, GatewayLimits, LiveAccess, PoolBoard,
};

const STATION_TOKEN: &str = "exports-test-credential-with-more-than-32-bytes";
const ORIGIN: &str = "https://exports.example";

const MEDIA_TYPES: [&str; 4] = [
    GUATIAO_MEDIA_TYPE,
    "application/json",
    "application/yaml",
    "application/toml",
];

struct Chief;

impl Authenticator for Chief {
    fn authenticate(&self, attempt: Attempt) -> Result<Verdict, ProviderError> {
        Ok(match (attempt.name.as_deref(), attempt.secret.as_deref()) {
            (Some("ann"), Some("secret")) => Verdict::Valid(Lookup {
                by: "name".to_owned(),
                value: "ann".to_owned(),
                ..Default::default()
            }),
            _ => Verdict::Invalid,
        })
    }
}

impl Directory for Chief {
    fn lookup(&self, lookup: Lookup) -> Result<Option<Person>, ProviderError> {
        let name = lookup.value.trim_end_matches("-id").to_owned();
        Ok((name == "ann").then(|| Person {
            id: "ann-id".to_owned(),
            name: "ann".to_owned(),
            ..Person::default()
        }))
    }
}

struct Rig {
    base: String,
    token: String,
    stop: Option<oneshot::Sender<()>>,
    _dir: tempfile::TempDir,
}

impl Drop for Rig {
    fn drop(&mut self) {
        if let Some(stop) = self.stop.take() {
            let _ = stop.send(());
        }
    }
}

async fn serve() -> Rig {
    let dir = tempfile::tempdir().unwrap();
    let registry = FileRegistry::open(dir.path().join("registry"));
    let settings = format!("sqlite:{}", dir.path().join("config.db").display());
    let source = Arc::new(SqlProvider::open(&settings).unwrap());
    let op_record = StoredRecord::from_serde(&json!({})).unwrap();
    source
        .put(
            ConfigRecord::Operation,
            &ConfigScope::Global,
            "G",
            &op_record,
        )
        .unwrap();
    let loadout = StoredRecord::from_serde(&json!({
        "description": "Read-only tools",
        "operations": ["G"]
    }))
    .unwrap();
    source
        .put(
            ConfigRecord::Loadout,
            &ConfigScope::Global,
            "reader",
            &loadout,
        )
        .unwrap();

    registry
        .check_in(
            "station-a",
            serde_json::from_value(json!({"operations": ["G"]})).unwrap(),
        )
        .unwrap();
    registry
        .check_in(
            "hq",
            serde_json::from_value(json!({
                "operation_policies": {"G": {"operation": "G", "agents": [{"id": "007"}]}},
                "agent_clearances": {"G": {"007": {"clearance": "field", "configured": "field"}}}
            }))
            .unwrap(),
        )
        .unwrap();
    // The gateway reads the roster's Agents from Headquarters' check-in.
    assert!(registry.elect("hq", Duration::from_secs(600)).unwrap());
    let brief: Brief = serde_json::from_value(json!({
        "title": "Negotiation work",
        "body": "Check every format.",
        "id": "mission-g",
        "mission_id": "mission-g",
        "operation": "G",
    }))
    .unwrap();
    registry.submit_brief(&brief).unwrap();

    let live = Arc::new(
        LiveAccess::new(
            source.clone() as Arc<dyn ConfigProvider>,
            vec!["person:ann-id".to_owned()],
            None,
        )
        .unwrap(),
    );
    let access = AccessProviders::new(Arc::new(Chief), Arc::new(Chief), live.clone());
    let config = GatewayConfig::new(
        ORIGIN,
        STATION_TOKEN,
        GatewayLimits::default(),
        Duration::from_secs(60),
        Duration::from_secs(30),
    )
    .unwrap();
    let gateway = Gateway::with_registry(config, Arc::new(registry))
        .roster(source as Arc<dyn ConfigProvider>)
        .access_admin(live)
        .access_providers(access);

    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    let (stop_tx, stop_rx) = oneshot::channel::<()>();
    tokio::spawn(async move {
        let _ = axum::serve(listener, gateway.router())
            .with_graceful_shutdown(async move {
                let _ = stop_rx.await;
            })
            .await;
    });

    let login: serde_json::Value = reqwest::Client::new()
        .post(format!("{base}/v1/auth/login"))
        .json(&json!({"name": "ann", "secret": "secret"}))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let token = login["token"].as_str().unwrap().to_owned();
    Rig {
        base,
        token,
        stop: Some(stop_tx),
        _dir: dir,
    }
}

fn decode_value(media: &str, bytes: &[u8]) -> Value {
    match media {
        GUATIAO_MEDIA_TYPE => guatiao::value::wire::decode(bytes).unwrap(),
        "application/json" => {
            let text = std::str::from_utf8(bytes).unwrap();
            guatiao_serde::text::json::from_str(text, Alloc::rust(), Presentation::new()).unwrap()
        }
        "application/yaml" => {
            let text = std::str::from_utf8(bytes).unwrap();
            guatiao_serde::text::yaml::from_str(text, Alloc::rust(), Presentation::new()).unwrap()
        }
        "application/toml" => {
            let text = std::str::from_utf8(bytes).unwrap();
            guatiao_serde::text::toml::from_str(text, Alloc::rust(), Presentation::new()).unwrap()
        }
        other => panic!("unexpected media type {other}"),
    }
}

fn encode_value<T: ToValue>(media: &str, value: &T) -> Vec<u8> {
    let val = value.to_value().unwrap();
    match media {
        GUATIAO_MEDIA_TYPE => guatiao::value::wire::to_bytes(&val).unwrap(),
        "application/json" => guatiao_serde::text::json::to_string(&val, Presentation::new())
            .unwrap()
            .into_bytes(),
        "application/yaml" => guatiao_serde::text::yaml::to_string(&val, Presentation::new())
            .unwrap()
            .into_bytes(),
        "application/toml" => guatiao_serde::text::toml::to_string(&val, Presentation::new())
            .unwrap()
            .into_bytes(),
        other => panic!("unexpected media type {other}"),
    }
}

async fn get_all_four<T: FromValue + PartialEq + std::fmt::Debug>(rig: &Rig, path: &str) -> T {
    let client = reqwest::Client::new();
    let mut decoded: Vec<T> = Vec::new();
    for media in MEDIA_TYPES {
        let response = client
            .get(format!("{}{path}", rig.base))
            .bearer_auth(&rig.token)
            .header("accept", media)
            .send()
            .await
            .unwrap();
        assert_eq!(
            response.status(),
            StatusCode::OK,
            "{path} with Accept: {media}"
        );
        let content_type = response
            .headers()
            .get("content-type")
            .and_then(|v| v.to_str().ok())
            .unwrap_or("");
        assert!(
            content_type.starts_with(media),
            "{path}: expected Content-Type {media}, got {content_type:?}"
        );
        let vary = response
            .headers()
            .get("vary")
            .and_then(|v| v.to_str().ok())
            .unwrap_or("");
        assert!(
            vary.eq_ignore_ascii_case("accept"),
            "{path}: expected Vary: accept, got {vary:?}"
        );
        let bytes = response.bytes().await.unwrap();
        let value = decode_value(media, &bytes);
        let parsed = T::from_value(&value)
            .unwrap_or_else(|e| panic!("{path} ({media}): decode failed: {e}"));
        decoded.push(parsed);
    }
    for (index, item) in decoded.iter().enumerate().skip(1) {
        assert_eq!(
            item, &decoded[0],
            "{path}: {} differed from {}",
            MEDIA_TYPES[index], MEDIA_TYPES[0]
        );
    }
    decoded.remove(0)
}

#[tokio::test]
async fn five_routes_answer_all_four_media_types() {
    let rig = serve().await;

    let loadouts: OpenLoadouts = get_all_four(&rig, "/v1/user/operations/G/loadouts").await;
    assert_eq!(loadouts.operation_id, "G");
    assert_eq!(loadouts.loadouts.len(), 1);
    assert_eq!(loadouts.loadouts[0].id, "reader");

    let checked: Checked = get_all_four(
        &rig,
        "/v1/user/access/check?subject=person:ann-id&action=mission.read&resource=operation:G",
    )
    .await;
    assert!(checked.allowed);

    let pools: PoolBoard = get_all_four(&rig, "/v1/user/operations/G/pools").await;
    assert_eq!(pools.operation_id, "G");

    let clearances: ClearancesReply = get_all_four(&rig, "/v1/reports/clearances").await;
    assert!(clearances.clearances.is_empty());

    let pins: PinsView = get_all_four(&rig, "/v1/user/accounts/ann/pins").await;
    assert!(pins.pins.is_empty());
}

#[tokio::test]
async fn document_route_negotiates_markdown_and_all_four_data_formats() {
    let rig = serve().await;
    let client = reqwest::Client::new();
    let path = "/v1/user/operations/G/missions/mission-g/brief";

    let mut values: Vec<Value> = Vec::new();
    for media in MEDIA_TYPES {
        let response = client
            .get(format!("{}{path}", rig.base))
            .bearer_auth(&rig.token)
            .header("accept", media)
            .send()
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::OK, "Accept: {media}");
        let content_type = response.headers()["content-type"].to_str().unwrap();
        assert!(
            content_type.starts_with(media),
            "expected {media}, got {content_type}"
        );
        let bytes = response.bytes().await.unwrap();
        values.push(decode_value(media, &bytes));
    }
    for (index, val) in values.iter().enumerate().skip(1) {
        assert!(
            val.same_pairs(&values[0]),
            "{} differed from {}",
            MEDIA_TYPES[index],
            MEDIA_TYPES[0]
        );
    }

    let md = client
        .get(format!("{}{path}", rig.base))
        .bearer_auth(&rig.token)
        .header("accept", "text/markdown")
        .send()
        .await
        .unwrap();
    assert_eq!(md.status(), StatusCode::OK);
    assert!(
        md.headers()["content-type"]
            .to_str()
            .unwrap()
            .starts_with("text/markdown")
    );
    let md_text = md.text().await.unwrap();
    let map: &guatiao::Map = guatiao::TryAsRef::try_as_ref(&values[0]).unwrap();
    let expected: &str = map.required("markdown").unwrap().try_into().unwrap();
    assert_eq!(md_text, expected);
}

#[tokio::test]
async fn request_bodies_are_read_by_content_type_in_all_four_formats() {
    let rig = serve().await;
    let client = reqwest::Client::new();
    let url = format!("{}/v1/user/access/chief", rig.base);

    for media in MEDIA_TYPES {
        let current: serde_json::Value = client
            .get(format!("{}/v1/user/access", rig.base))
            .bearer_auth(&rig.token)
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        let revision = current["revision"].as_str().unwrap();
        let body = ChiefBody {
            chief: vec!["person:ann-id".to_owned()],
        };
        let bytes = encode_value(media, &body);
        let response = client
            .put(&url)
            .bearer_auth(&rig.token)
            .header("if-match", revision)
            .header("content-type", media)
            .header("accept", media)
            .body(bytes)
            .send()
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::OK, "PUT chief with {media}");
        let content_type = response.headers()["content-type"].to_str().unwrap();
        assert!(
            content_type.starts_with(media),
            "expected {media}, got {content_type}"
        );
        let reply_bytes = response.bytes().await.unwrap();
        let value = decode_value(media, &reply_bytes);
        let changed = Changed::from_value(&value).unwrap();
        assert!(!changed.revision.is_empty());
    }
}

#[tokio::test]
async fn an_agent_s_clearance_is_lowered_and_restored_in_all_four_formats() {
    let rig = serve().await;
    let client = reqwest::Client::new();
    let url = format!("{}/v1/user/operations/G/agents/007/clearance", rig.base);

    for media in MEDIA_TYPES {
        let lowered = client
            .put(&url)
            .bearer_auth(&rig.token)
            .header("content-type", media)
            .header("accept", media)
            .body(encode_value(
                media,
                &LowerClearance {
                    clearance: "desk".to_owned(),
                    reason: "negotiated".to_owned(),
                    expires_in_secs: Some(600),
                },
            ))
            .send()
            .await
            .unwrap();
        assert_eq!(
            lowered.status(),
            StatusCode::OK,
            "PUT clearance with {media}"
        );
        let content_type = lowered.headers()["content-type"].to_str().unwrap();
        assert!(
            content_type.starts_with(media),
            "expected {media}, got {content_type}"
        );
        let grant =
            ClearanceGrant::from_value(&decode_value(media, &lowered.bytes().await.unwrap()))
                .unwrap();
        assert_eq!(grant.agent, "007");
        assert_eq!(grant.clearance, "desk");
        assert_eq!(grant.reason.as_deref(), Some("negotiated"));
        assert!(grant.expires_at.is_some());

        let restored = client
            .delete(&url)
            .bearer_auth(&rig.token)
            .header("accept", media)
            .send()
            .await
            .unwrap();
        assert_eq!(
            restored.status(),
            StatusCode::OK,
            "DELETE clearance with {media}"
        );
        let removed =
            ClearanceGrant::from_value(&decode_value(media, &restored.bytes().await.unwrap()))
                .unwrap();
        assert_eq!(removed, grant);
    }
}

#[tokio::test]
async fn defaults_and_refusals_follow_http_negotiation() {
    let rig = serve().await;
    let client = reqwest::Client::new();
    let path = "/v1/user/operations/G/loadouts";

    // No Accept and wildcard Accept default to JSON.
    for accept in [None, Some("*/*"), Some("application/*")] {
        let mut req = client
            .get(format!("{}{path}", rig.base))
            .bearer_auth(&rig.token);
        if let Some(header) = accept {
            req = req.header("accept", header);
        }
        let response = req.send().await.unwrap();
        assert_eq!(response.status(), StatusCode::OK, "accept={accept:?}");
        assert!(
            response.headers()["content-type"]
                .to_str()
                .unwrap()
                .starts_with("application/json"),
            "accept={accept:?}"
        );
    }

    // An Accept the route cannot give is answered in JSON.
    let other = client
        .get(format!("{}{path}", rig.base))
        .bearer_auth(&rig.token)
        .header("accept", "application/xml")
        .send()
        .await
        .unwrap();
    assert_eq!(other.status(), StatusCode::OK);
    assert_eq!(other.headers()["content-type"], "application/json");

    // Unsupported Content-Type answers 415 Unsupported Media Type.
    let unsupported = client
        .put(format!("{}/v1/user/access/chief", rig.base))
        .bearer_auth(&rig.token)
        .header("content-type", "application/xml")
        .body("<chief/>")
        .send()
        .await
        .unwrap();
    assert_eq!(unsupported.status(), StatusCode::UNSUPPORTED_MEDIA_TYPE);

    // TOML cannot represent a top-level list: JSON.
    let list_toml = client
        .get(format!(
            "{}/v1/user/operations/G/held-briefs/summary",
            rig.base
        ))
        .bearer_auth(&rig.token)
        .header("accept", "application/toml")
        .send()
        .await
        .unwrap();
    assert_eq!(list_toml.status(), StatusCode::OK);
    assert_eq!(list_toml.headers()["content-type"], "application/json");
}
