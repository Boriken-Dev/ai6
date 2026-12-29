//! Fixed request and output fixtures for the configuration editor.

use std::process::{Command, Stdio};
use std::sync::{Arc, Mutex};

use axum::Router;
use axum::extract::State;
use axum::http::{HeaderMap, Method, Uri};
use axum::routing::any;
use serde_json::{Value, json};

#[derive(Debug, PartialEq)]
struct Request {
    method: Method,
    path: String,
    revision: Option<String>,
    body: Option<Value>,
}

type Requests = Arc<Mutex<Vec<Request>>>;

/// A save held for what stood in the Agent `key`, whose digest is `approves`.
fn held(key: &str, approves: &str) -> Value {
    json!({"applied": false, "findings": [], "records": [], "approves": approves,
        "changes": [format!("agent {key}: saving also approves HTTPS_PROXY ({approves})")]})
}

/// Whether an apply holds the record of the Agent `key`, and not only a record that names it.
fn holds_agent(body: &str, key: &str) -> bool {
    let request: Value = serde_json::from_str(body).unwrap();
    request["records"].as_array().is_some_and(|records| {
        records
            .iter()
            .any(|record| record["kind"] == "agent" && record["key"] == key)
    })
}

async fn gateway(
    State(requests): State<Requests>,
    method: Method,
    uri: Uri,
    headers: HeaderMap,
    body: String,
) -> axum::Json<Value> {
    let answer = match (method.as_str(), uri.path()) {
        ("GET", "/v1/board") => json!([{
            "operation_id": "G", "mission_id": "M-1", "run_id": "run-1", "sequence": 1
        }]),
        ("GET", "/v1/stations") => json!({
            "stations": [{
                "station_id": "station-1", "healthy": true, "headquarters": true,
                "seen": 1.0, "roles": [], "running": 0, "capacity": 1, "operations": ["G"],
                "queue": [{"mission_id":"M-1", "operation_id":"G", "state":"queued", "failures":0}]
            }]
        }),
        ("POST", "/v1/user/operations/G/missions/M-1/actions") => {
            let request: Value = serde_json::from_str(&body).unwrap();
            json!({
                "control_id": "control-1", "operation_id": "G", "mission_id": "M-1",
                "action": request["action"], "station_id": "station-1", "status": "applied",
                "state": "blocked", "reason": null, "requested_by": "m",
                "requested_at": 1.0, "expires_at": 10.0, "queued_ahead": 0
            })
        }
        ("GET", "/v1/user/roster/charge/schema") => json!({
            "schema": {
                "type": "object",
                "additionalProperties": false,
                "properties": {
                    "agent": { "type": "string" },
                    "max_turns_per_hour": {
                        "anyOf": [{ "type": "integer" }, { "const": "none" }]
                    }
                }
            },
            "form": {},
            "key": { "title": "Charge", "description": "" }
        }),
        ("GET", "/v1/user/roster/charge") => json!({
            "kind": "charge", "revision": "8", "writable": true,
            "records": [{
                "key": "operation:G", "revision": "r1",
                "definition": { "agent": "007", "max_turns_per_hour": 4 }
            }]
        }),
        ("GET", "/v1/user/roster/agent") => json!({
            "kind": "agent", "revision": "8", "writable": true,
            "records": [{
                "key": "007", "revision": "r1",
                "definition": { "handler": "claude", "description": "Reads." }
            }]
        }),
        // What stood in 007 stays as it was shown; in 008 it is something else at every look.
        ("PUT", "/v1/user/roster/agent/007") if !uri.to_string().contains("approves=d1") => {
            held("007", "d1")
        }
        ("PUT", "/v1/user/roster/agent/007") => json!({"revision": "r2"}),
        ("POST", "/v1/user/resources/apply") if holds_agent(&body, "007") => {
            let request: Value = serde_json::from_str(&body).unwrap();
            if request["approves"] == "d1" && request["confirm"] == true {
                json!({"applied": true, "revision": "9",
                    "records": [{"kind": "agent", "key": "007", "change": "changed", "revision": "r2"}],
                    "changes": ["agent 007: approved HTTPS_PROXY"]})
            } else {
                held("007", "d1")
            }
        }
        ("POST", "/v1/user/resources/apply") if holds_agent(&body, "008") => {
            held("008", &format!("d{}", requests.lock().unwrap().len()))
        }
        ("POST", "/v1/user/resources/apply") if body.contains("\"plugin\"") => json!({
            "applied": true,
            "revision": "9",
            "records": [{
                "kind": "plugin", "key": "x.so", "change": "changed", "revision": "r2",
                "changed": ["pin"]
            }],
            "warnings": ["kept station:s1 pins x.so to sha256:aa; the global record pins sha256:bb"]
        }),
        ("POST", "/v1/user/resources/apply") => json!({
            "applied": false,
            "records": [{
                "kind": "charge", "key": "operation:G", "change": "changed", "revision": "r2"
            }],
            "findings": [{"policy":"default","layer":"install","section":"charge","key":"limit","value":"Number(9)","rule":{"expect":"at_most","value":"4"},"reason":"above","response":"report"}]
        }),
        ("GET", "/v1/user/resources") => json!([{
            "kind": "charge", "route": "charges", "resource": "config:roster",
            "read": "roster.read", "manage": "roster.manage", "allowed": ["roster.read"],
            "station_scoped": false, "singleton": false, "live": true
        }]),
        ("PUT" | "DELETE", "/v1/user/roster/charge/operation:G") => json!({"revision": "r2"}),
        _ => panic!("unexpected request: {method} {uri}"),
    };
    requests.lock().unwrap().push(Request {
        method,
        path: uri.to_string(),
        revision: headers
            .get("if-match")
            .map(|value| value.to_str().unwrap().to_owned()),
        body: (!body.is_empty()).then(|| serde_json::from_str(&body).unwrap()),
    });
    axum::Json(answer)
}

#[tokio::test]
async fn mission_run_and_queue_controls_keep_their_request_bodies_and_output() {
    let (server, requests) = serve().await;
    for (mut args, action, body, read) in [
        (
            vec!["mission", "cancel", "M-1", "--operation", "G"],
            "cancel",
            json!({"action":"cancel","idempotency_key":"fixture"}),
            None,
        ),
        (
            vec![
                "mission",
                "retry",
                "M-1",
                "--operation",
                "G",
                "--agent",
                "008",
            ],
            "retry",
            json!({"action":"retry","agent":"008","idempotency_key":"fixture"}),
            None,
        ),
        (
            vec![
                "mission",
                "resume",
                "M-1",
                "--operation",
                "G",
                "--message",
                "carry on",
            ],
            "resume",
            json!({"action":"resume","idempotency_key":"fixture","message":"carry on"}),
            None,
        ),
        (
            vec!["run", "interrupt", "run-1"],
            "interrupt",
            json!({"action":"interrupt","idempotency_key":"fixture","run_id":"run-1"}),
            Some("/v1/board"),
        ),
        (
            vec!["exec", "M-1", "--operation", "G", "--agent", "008"],
            "retry",
            json!({"action":"retry","agent":"008","idempotency_key":"fixture"}),
            Some("/v1/board"),
        ),
        (
            vec!["exec", "run-1", "--message", "carry on"],
            "resume",
            json!({"action":"resume","idempotency_key":"fixture","message":"carry on"}),
            Some("/v1/board"),
        ),
        (
            vec!["station", "queue", "drop", "station-1", "M-1"],
            "drop",
            json!({"action":"drop","idempotency_key":"fixture","station":"station-1"}),
            Some("/v1/stations"),
        ),
        (
            vec!["station", "queue", "reload", "station-1", "M-1"],
            "reload",
            json!({"action":"reload","idempotency_key":"fixture","station":"station-1"}),
            Some("/v1/stations"),
        ),
    ] {
        args.extend(["--idempotency-key", "fixture"]);
        assert_eq!(
            invoke(&server, &args, None).await,
            format!(
                "CONTROL\tACTION\tMISSION\tSTATION\tSTATUS\tSTATE\tREASON\ncontrol-1\t{action}\tM-1\tstation-1\tapplied\tblocked\t-\n"
            ),
            "{args:?}",
        );
        let mut expected = Vec::new();
        if let Some(path) = read {
            expected.push(Request {
                method: Method::GET,
                path: path.to_owned(),
                revision: None,
                body: None,
            });
        }
        expected.push(expect(
            Method::POST,
            "operations/G/missions/M-1/actions",
            None,
            Some(body),
        ));
        assert_eq!(
            std::mem::take(&mut *requests.lock().unwrap()),
            expected,
            "{args:?}"
        );
    }
}

async fn serve() -> (String, Requests) {
    let requests = Requests::default();
    let app = Router::new()
        .fallback(any(gateway))
        .with_state(requests.clone());
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let server = format!("http://{}", listener.local_addr().unwrap());
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    (server, requests)
}

async fn invoke(server: &str, args: &[&str], editor: Option<&str>) -> String {
    let (ok, out, err) = run(server, args, editor).await;
    assert!(ok && err.is_empty(), "{err}");
    out
}

/// Whether the command succeeded, and what it wrote to its output and to its errors.
async fn run(server: &str, args: &[&str], editor: Option<&str>) -> (bool, String, String) {
    let server = server.to_owned();
    let args: Vec<_> = args.iter().map(|arg| (*arg).to_owned()).collect();
    let editor = editor.map(str::to_owned);
    tokio::task::spawn_blocking(move || {
        let mut command = Command::new(env!("CARGO_BIN_EXE_ai6ctl"));
        command
            .arg("--server")
            .arg(server)
            .args(args)
            .env("UNEX_ACCESS_TOKEN", "fixture")
            .stdin(Stdio::null());
        if let Some(editor) = editor {
            command.env("EDITOR", editor);
        }
        let output = command.output().unwrap();
        let text = |bytes| String::from_utf8(bytes).unwrap();
        (
            output.status.success(),
            text(output.stdout),
            text(output.stderr),
        )
    })
    .await
    .unwrap()
}

fn expect(method: Method, path: &str, revision: Option<&str>, body: Option<Value>) -> Request {
    Request {
        method,
        path: format!("/v1/user/{path}"),
        revision: revision.map(|revision| format!("\"{revision}\"")),
        body,
    }
}

/// `--yes` answers the digest that came with the lines it printed, and not another one after it.
#[tokio::test]
async fn a_yes_is_to_the_lines_that_were_printed() {
    let document = |key: &str| {
        let file = tempfile::Builder::new().suffix(".toml").tempfile().unwrap();
        std::fs::write(
            file.path(),
            format!("[agent.\"{key}\"]\nhandler = \"claude\"\n"),
        )
        .unwrap();
        file
    };
    let sent = |key: &str, more: Value| {
        let mut body = json!({"confirm": true, "dry_run": false,
            "records": [{"kind": "agent", "key": key, "definition": {"handler": "claude"}}]});
        for (key, value) in more.as_object().unwrap() {
            body[key] = value.clone();
        }
        expect(Method::POST, "resources/apply", None, Some(body))
    };
    let (server, requests) = serve().await;
    let (same, moving) = (document("007"), document("008"));
    let apply = |file: &tempfile::NamedTempFile| {
        let args = ["apply", "-f", file.path().to_str().unwrap(), "--yes"].map(str::to_owned);
        let server = server.clone();
        async move { run(&server, &args.each_ref().map(String::as_str), None).await }
    };
    let (ok, out, err) = apply(&same).await;
    assert!(ok, "{err}");
    assert!(
        out.contains("saving also approves HTTPS_PROXY (d1)")
            && out.contains("change\tagent 007: approved HTTPS_PROXY"),
        "{out}"
    );
    assert_eq!(
        std::mem::take(&mut *requests.lock().unwrap()),
        [
            sent("007", json!({})),
            sent("007", json!({"approves": "d1"}))
        ]
    );
    let (ok, out, err) = apply(&moving).await;
    assert!(!ok && err.contains("run it again"), "{out}{err}");
    assert!(out.contains("(d0)") && out.contains("(d1)"), "{out}");
    assert_eq!(
        std::mem::take(&mut *requests.lock().unwrap()),
        [
            sent("008", json!({})),
            sent("008", json!({"approves": "d0"}))
        ]
    );
    // One record's own route says it the same way.
    let (ok, out, err) = run(
        &server,
        &["unset", "agent", "007", "description", "--yes"],
        None,
    )
    .await;
    assert!(ok && out.contains("(d1)"), "{out}{err}");
    let paths: Vec<String> = requests
        .lock()
        .unwrap()
        .iter()
        .map(|request| request.path.clone())
        .collect();
    assert_eq!(
        paths[1..],
        [
            "/v1/user/roster/agent/007?confirm=true",
            "/v1/user/roster/agent/007?confirm=true&approves=d1"
        ]
    );
}

#[tokio::test]
async fn reads_and_writes_keep_the_config_editor_wire_format() {
    let (server, requests) = serve().await;
    let file = tempfile::NamedTempFile::new().unwrap();
    std::fs::write(file.path(), "[charge.\"operation:G\"]\nagent = \"008\"\n").unwrap();
    let pins = tempfile::NamedTempFile::new().unwrap();
    std::fs::write(
        pins.path(),
        "[[library]]\nfile = \"x.so\"\npin = \"sha256:bb\"\n",
    )
    .unwrap();
    let list = || expect(Method::GET, "roster/charge", None, None);
    let changed = "charge/operation:G configured\nrevision\tr2\n";
    for (args, output, expected) in [
        (
            vec!["get", "charge", "operation:G", "agent"],
            "007\n",
            vec![list()],
        ),
        (
            vec![
                "set",
                "charge",
                "operation:G",
                "max_turns_per_hour=007",
                "--yes",
            ],
            changed,
            vec![
                expect(Method::GET, "roster/charge/schema", None, None),
                list(),
                expect(
                    Method::PUT,
                    "roster/charge/operation:G?confirm=true",
                    Some("r1"),
                    Some(json!({"agent": "007", "max_turns_per_hour": 7})),
                ),
            ],
        ),
        (
            vec!["unset", "charge", "operation:G", "max_turns_per_hour"],
            changed,
            vec![
                list(),
                expect(
                    Method::PUT,
                    "roster/charge/operation:G",
                    Some("r1"),
                    Some(json!({"agent": "007"})),
                ),
            ],
        ),
        (
            vec![
                "apply",
                "--format",
                "toml",
                "-f",
                file.path().to_str().unwrap(),
                "--dry-run",
            ],
            "charge/operation:G would be changed\nfinding\treport\toutside policy \"default\": charge limit is Number(9). The policy default expects 4 or what ranks below it. Set in the install layer.\ndry run: nothing stored\n",
            vec![expect(
                Method::POST,
                "resources/apply",
                None,
                Some(json!({
                    "confirm": false, "dry_run": true,
                    "records": [{"kind": "charge", "key": "operation:G", "definition": {"agent": "008"}}]
                })),
            )],
        ),
        (
            vec![
                "apply",
                "--format",
                "toml",
                "-f",
                pins.path().to_str().unwrap(),
                "--yes",
                "--station-pins",
                "replace",
            ],
            "plugin/x.so changed\n  changes\tpin\nrevision\t9\nwarning\tkept station:s1 pins x.so to sha256:aa; the global record pins sha256:bb\n",
            vec![expect(
                Method::POST,
                "resources/apply",
                None,
                Some(json!({
                    "confirm": true, "dry_run": false, "station_pins": "replace",
                    "records": [{"kind": "plugin", "key": "x.so", "definition": {"pin": "sha256:bb"}}]
                })),
            )],
        ),
        (
            vec![
                "delete",
                "charge",
                "operation:G",
                "--force",
                "--if-revision",
                "r1",
            ],
            "charge/operation:G deleted\nrevision\tr2\n",
            vec![expect(
                Method::DELETE,
                "roster/charge/operation:G?force=true",
                Some("r1"),
                None,
            )],
        ),
        (
            vec!["api-resources"],
            concat!(
                "KIND\tROUTE\tREAD\tMANAGE\tRESOURCE\tSTATION\tSINGLETON\tLIVE\tALLOWED\n",
                "charge\tcharges\troster.read\troster.manage\tconfig:roster\tfalse\tfalse\ttrue\troster.read\n"
            ),
            vec![expect(Method::GET, "resources", None, None)],
        ),
    ] {
        let actual = invoke(&server, &args, None).await;
        assert_eq!(actual, output, "{args:?}");
        assert_eq!(
            std::mem::take(&mut *requests.lock().unwrap()),
            expected,
            "{args:?}"
        );
    }
}

#[cfg(unix)]
#[tokio::test]
async fn edit_sends_only_the_saved_record_with_the_revision_it_read() {
    use std::os::unix::fs::PermissionsExt as _;

    let (server, requests) = serve().await;
    let dir = tempfile::tempdir().unwrap();
    let script = dir.path().join("editor");
    std::fs::write(
        &script,
        "#!/bin/sh\nprintf '%s\\n' '[charge.\"operation:G\"]' 'agent = \"008\"' > \"$1\"\n",
    )
    .unwrap();
    std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o700)).unwrap();
    assert_eq!(
        invoke(&server, &["edit", "charge", "operation:G"], script.to_str()).await,
        "charge/operation:G configured\nrevision\tr2\n",
    );
    assert_eq!(
        *requests.lock().unwrap(),
        [
            expect(Method::GET, "roster/charge", None, None),
            expect(
                Method::PUT,
                "roster/charge/operation:G",
                Some("r1"),
                Some(json!({"agent": "008"}))
            ),
        ]
    );
}
