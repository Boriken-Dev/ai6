//! A real `ai6 serve` Station on the link to this gateway: the gateway's link document offers a
//! WebSocket, the Station holds the link, and the Run it starts reaches the gateway while the
//! gateway refuses every HTTP publication, so the link alone carried it.

use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use ai6::wire::link::{LinkDocument, Transport, decode};
use axum::extract::{Request, State};
use axum::http::{Method, StatusCode};
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};

use crate::Gateway;
use crate::controls::tests::{ROLES, STATION_TOKEN, served_configured};

/// Generous: the Station starts, links and runs its fake agent on a loaded runner.
const PATIENCE: Duration = Duration::from_secs(180);

/// Builds with Cargo, which puts the output in the target directory this test was built into.
pub(crate) fn build(args: &[&str]) {
    let cargo = std::env::var_os("CARGO").unwrap_or_else(|| "cargo".into());
    let status = Command::new(cargo)
        .arg("build")
        .args(args)
        .status()
        .unwrap_or_else(|error| panic!("cargo build {args:?} could not start: {error}"));
    assert!(status.success(), "cargo build {args:?} failed");
}

/// The profile directory (`debug` or `release`) above this test binary, where Cargo put the
/// binaries and provider libraries built for it.
pub(crate) fn profile_directory() -> PathBuf {
    let exe = std::env::current_exe().unwrap();
    exe.ancestors()
        .skip(1)
        .find(|directory| {
            directory
                .file_name()
                .is_some_and(|name| name == "debug" || name == "release")
        })
        .map(Path::to_path_buf)
        .expect("the test binary runs from a profile directory")
}

/// Stops the Station however the test ends, and shows its log when the test failed.
struct Station(Child, PathBuf);

impl Drop for Station {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
        if std::thread::panicking() {
            let log = std::fs::read_to_string(&self.1).unwrap_or_default();
            eprintln!("Station log:\n{log}");
        }
    }
}

/// Refuses every Run publication over HTTP (`POST /v1/station/runs` and below), counting them.
async fn refuse_http_publishing(
    State(refused): State<Arc<AtomicUsize>>,
    request: Request,
    next: Next,
) -> Response {
    let path = request.uri().path();
    if request.method() == Method::POST
        && (path == "/v1/station/runs" || path.starts_with("/v1/station/runs/"))
    {
        refused.fetch_add(1, Ordering::SeqCst);
        return StatusCode::SERVICE_UNAVAILABLE.into_response();
    }
    next.run(request).await
}

pub(crate) async fn until<T>(what: &str, mut ready: impl AsyncFnMut() -> Option<T>) -> T {
    let deadline = Instant::now() + PATIENCE;
    loop {
        if let Some(value) = ready().await {
            return value;
        }
        assert!(Instant::now() < deadline, "timed out waiting for {what}");
        tokio::time::sleep(Duration::from_millis(200)).await;
    }
}

fn git(repo: &Path, args: &[&str]) {
    let status = Command::new("git")
        .args([
            "-c",
            "user.name=link",
            "-c",
            "user.email=link@example.invalid",
            "-C",
        ])
        .arg(repo)
        .args(args)
        .stdout(Stdio::null())
        .status()
        .unwrap();
    assert!(status.success(), "git {args:?}");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_station_s_run_reaches_the_gateway_on_the_link_with_http_publishing_refused() {
    // One build, so the Station and the providers it loads share one set of features: the acp
    // handler and its fake agent, the pipe terminal it needs, and the git safe house.
    build(&[
        "-p",
        "ai6",
        "-p",
        "ai6-agent-acp",
        "-p",
        "ai6-terminal-pipe",
        "-p",
        "ai6-safehouse-git",
        "--features",
        "ai6/cli",
    ]);
    let profile = profile_directory();

    // The gateway, with its link key, served behind a layer that refuses HTTP publication.
    let keys = crate::controls::tests::CaseDir::new();
    let key = keys.path().join("link-key");
    let kept: Arc<Mutex<Option<Gateway>>> = Arc::default();
    let keep = Arc::clone(&kept);
    let _served = served_configured(ROLES, None, None, move |gateway| {
        let gateway = gateway.browser_links(&key, false).unwrap();
        *keep.lock().unwrap() = Some(gateway.clone());
        gateway
    })
    .await;
    let gateway = kept.lock().unwrap().take().unwrap();
    let refused = Arc::new(AtomicUsize::new(0));
    let router = gateway
        .clone()
        .router()
        .layer(axum::middleware::from_fn_with_state(
            Arc::clone(&refused),
            refuse_http_publishing,
        ));
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let origin = format!("http://{}", listener.local_addr().unwrap());
    let serving = tokio::spawn(async move {
        let _ = axum::serve(listener, router).await;
    });

    // The link document is a guatiao value that offers the WebSocket.
    let client = reqwest::Client::new();
    let document = client
        .get(format!("{origin}/v1/links"))
        .send()
        .await
        .unwrap();
    assert_eq!(document.status(), 200, "GET /v1/links answers");
    let document: LinkDocument =
        decode(&document.bytes().await.unwrap()).expect("a guatiao LinkDocument");
    assert!(
        document.transports.contains(&Transport::WebSocket),
        "{document:?}"
    );

    // A Station publishing to it, with one Agent on the acp handler's fake agent and one local
    // Operation.
    let work = crate::controls::tests::CaseDir::new();
    let repo = work.path().join("repo");
    std::fs::create_dir_all(&repo).unwrap();
    git(&repo, &["init", "-q", "-b", "main"]);
    std::fs::write(repo.join("README.md"), "A throwaway Operation.\n").unwrap();
    git(&repo, &["add", "."]);
    git(&repo, &["commit", "-q", "-m", "start"]);
    let cfg = work.path().join("cfg");
    std::fs::create_dir_all(&cfg).unwrap();
    std::fs::create_dir_all(work.path().join("registry")).unwrap();
    std::fs::write(
        cfg.join("operations.toml"),
        format!("[operation.L]\npath = {:?}\n", repo.display().to_string()),
    )
    .unwrap();
    std::fs::write(
        cfg.join("agents.toml"),
        format!(
            "[agent.a_link]\nhandler = \"acp\"\n\n[agent.a_link.handler_settings]\ncommand = {:?}\n",
            profile.join("ai6-acp-fake-agent").display().to_string()
        ),
    )
    .unwrap();
    let bootstrap = work.path().join("ai6.cfg");
    std::fs::write(
        &bootstrap,
        format!(
            "[provider]\nlocation = {:?}\n[registry]\nlocation = {:?}\n[unex]\nurl = {origin:?}\nstation_token = {{ provider = \"inline\", value = {STATION_TOKEN:?} }}\n",
            cfg.display().to_string(),
            work.path().join("registry").display().to_string(),
        ),
    )
    .unwrap();
    let port = std::net::TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap()
        .port();
    let log = work.path().join("station.log");
    let state = work.path().join("state");
    let _station = Station(
        Command::new(profile.join("ai6"))
            .args(["serve", "--config"])
            .arg(&bootstrap)
            .arg("--state-dir")
            .arg(&state)
            .args([
                "--station",
                "worker",
                "--listen",
                &format!("127.0.0.1:{port}"),
            ])
            .arg("--plugin-path")
            .arg(&profile)
            .env_remove("AI6_CONFIG")
            .stdin(Stdio::null())
            .stdout(std::fs::File::create(&log).unwrap())
            .stderr(std::fs::File::create(work.path().join("station.err")).unwrap())
            .spawn()
            .expect("ai6 serve starts"),
        log,
    );
    let station = format!("http://127.0.0.1:{port}");
    let token = until("the Station's API token", async || {
        std::fs::read_to_string(state.join("api-token"))
            .ok()
            .map(|token| token.trim().to_owned())
    })
    .await;
    let call = |method: reqwest::Method, path: &str| {
        client
            .request(method, format!("{station}{path}"))
            .bearer_auth(&token)
    };

    // The Station holds the link before the Run starts.
    until("the Station's link to be up", async || {
        let health: serde_json::Value = call(reqwest::Method::GET, "/internal/publisher")
            .send()
            .await
            .ok()?
            .json()
            .await
            .ok()?;
        (health["link"]["up"] == true).then_some(())
    })
    .await;

    let created = call(reqwest::Method::POST, "/internal/missions")
        .json(&serde_json::json!({
            "mission_id": "m-link", "operation_id": "L", "prompt": "say hello", "agent_id": "a_link"
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(created.status(), 201, "{}", created.text().await.unwrap());
    let started = call(reqwest::Method::POST, "/internal/missions/m-link/start")
        .json(&serde_json::json!({}))
        .send()
        .await
        .unwrap();
    assert!(
        started.status().is_success(),
        "{}",
        started.text().await.unwrap()
    );

    // Its Run reaches the gateway: HTTP publication is refused, so the link carried it.
    let mission = ai6_diptel::MissionId::new("m-link").unwrap();
    until("the Run to be registered at the gateway", async || {
        let inner = gateway.inner.lock().await;
        inner
            .runs
            .values()
            .any(|record| record.mission_id == mission)
            .then_some(())
    })
    .await;
    serving.abort();
}
