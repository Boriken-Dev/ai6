//! `ai6ctl liaison loopback` against an in-process A2A peer on a proven link: an A2A HTTP client
//! reaches the peer's agent through the loopback endpoint the command serves.

use std::collections::VecDeque;
use std::io::{BufRead, BufReader, Read};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, mpsc};
use std::thread;
use std::time::{Duration, Instant};

use ai6::private_file::open_link_key;
use cabuya::auth::{self, Identity, Method, Proof, Trust};
use cabuya::link::{self, Host, Options, Services};
use cabuya::mux::Side;
use cabuya::peers::{MemoryPeers, NoEvents, PeerRecord, PeerStore};
use coqui_a2a::error::A2aError;
use coqui_a2a::model::{AgentCard, Message, Role, SendMessageRequest, SendMessageResponse};
use coqui_a2a::{Agent, Caller, PROTOCOL, Server};
use coqui_transport_web::websocket::{Frames, Listener, ServerTls};
use coqui_transport_web::{Channel as _, Limits};
use serde_json::{Value, json};

#[path = "../../ai6/tests/older_links/mod.rs"]
mod older_links;
#[path = "../../ai6/tests/written_state/mod.rs"]
mod written_state;

const WAIT: Duration = Duration::from_secs(60);
const STDERR_BYTES: usize = 64 * 1024;

#[derive(Clone, Copy, Debug)]
enum Step {
    Dial,
    Proof,
    A2aAnswer,
}

/// The agent behind the link: it answers `echo: <text>`.
struct Echo;

impl Agent for Echo {
    fn agent_card(&self, _caller: &Caller<'_>) -> AgentCard {
        AgentCard {
            name: "Echo".to_owned(),
            ..AgentCard::default()
        }
    }

    fn send_message(
        &self,
        _caller: &Caller<'_>,
        request: SendMessageRequest,
    ) -> Result<SendMessageResponse, A2aError> {
        Ok(SendMessageResponse::Message(Message::text(
            Role::Agent,
            "echo-reply",
            format!("echo: {}", request.message.joined_text()),
        )))
    }
}

/// Serves `Echo` on a loopback link to the one dialer `client` names, until `stop`; as a peer that was
/// not replaced yet when `older`.
fn serve_peer(
    identity: Identity,
    client: &str,
    stop: Arc<AtomicBool>,
    step: Arc<Mutex<Step>>,
    older: bool,
) -> (std::net::SocketAddr, thread::JoinHandle<()>) {
    let mut limits = Limits::default();
    limits.max_message = auth::MAX_PROOF_MESSAGE;
    let listener = Listener::builder("127.0.0.1:0".parse().unwrap(), ServerTls::Plain)
        .limits(limits)
        .frames(Frames::Binary)
        .build()
        .unwrap();
    let address = listener.local_addr().unwrap();
    let store = MemoryPeers::default();
    store
        .put(&PeerRecord::new(client).granting(PROTOCOL))
        .unwrap();
    let proof = Proof::builder(identity)
        .initiators(Trust::pinned([client.parse().unwrap()]))
        .build()
        .unwrap();
    let services = Server::new(Echo).serving(Services::default());
    let thread = thread::spawn(move || {
        while !stop.load(Ordering::SeqCst) {
            let Ok(Some(pending)) = listener.next(Some(Duration::from_millis(50))) else {
                continue;
            };
            let Ok(channel) = pending.handshake() else {
                continue;
            };
            *step.lock().unwrap() = Step::Proof;
            let options = Options::default();
            if let Ok((peer, sealed)) = older_links::Proven::prove(
                older,
                Side::Answered,
                &proof,
                &channel,
                WAIT,
                proof.method().record_length(options.limits.max_message),
            ) {
                *step.lock().unwrap() = Step::A2aAnswer;
                let peer = peer.to_string();
                let host = Host {
                    store: &store,
                    services: &services,
                    events: &NoEvents,
                };
                if older {
                    older_links::older(&sealed, Side::Answered, |near| {
                        link::serve(near, Side::Answered, options, None, &peer, &host);
                    });
                } else {
                    link::serve(&sealed, Side::Answered, options, None, &peer, &host);
                }
                sealed.close();
            }
            channel.close();
        }
    });
    (address, thread)
}

/// Stops the command however the test ends.
struct Running {
    child: Child,
    stderr: Arc<Mutex<VecDeque<u8>>>,
    reader: Option<thread::JoinHandle<()>>,
}

impl Running {
    fn stop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
        if let Some(reader) = self.reader.take() {
            reader.join().expect("the stderr reader finished");
        }
    }

    fn collect_stderr(&mut self) -> String {
        self.stop();
        let mut stderr = self.stderr.lock().unwrap();
        String::from_utf8_lossy(stderr.make_contiguous()).into_owned()
    }
}

impl Drop for Running {
    fn drop(&mut self) {
        self.stop();
    }
}

fn start(args: &[&str], url: &str) -> (Running, String) {
    start_at(None, args, url)
}

/// As [`start`], with the link home `home` when there is one.
fn start_at(home: Option<&std::path::Path>, args: &[&str], url: &str) -> (Running, String) {
    let mut child = Command::new(env!("CARGO_BIN_EXE_ai6ctl"))
        .args(["liaison", "loopback", "--url", url])
        .args(args)
        .envs(home.map(|home| (agentic_peer::home::HOME_ENV, home)))
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let buffer = Arc::new(Mutex::new(VecDeque::with_capacity(STDERR_BYTES)));
    let mut stderr = child.stderr.take().unwrap();
    let tail = buffer.clone();
    let reader = thread::spawn(move || {
        let mut chunk = [0; 4096];
        while let Ok(count @ 1..) = stderr.read(&mut chunk) {
            let mut tail = tail.lock().unwrap();
            let excess = (tail.len() + count).saturating_sub(STDERR_BYTES);
            drop(tail.drain(..excess));
            tail.extend(&chunk[..count]);
        }
    });
    let mut stdout = BufReader::new(child.stdout.take().unwrap());
    let (endpoint, printed) = mpsc::sync_channel(1);
    thread::spawn(move || {
        let mut line = String::new();
        let result = stdout
            .read_line(&mut line)
            .map(|count| (count != 0).then(|| line.trim_end().to_owned()));
        let _ = endpoint.send(result);
        let _ = std::io::copy(&mut stdout, &mut std::io::sink());
    });
    let mut running = Running {
        child,
        stderr: buffer,
        reader: Some(reader),
    };
    match printed.recv_timeout(WAIT) {
        Ok(Ok(Some(url))) => (running, url),
        result => panic!(
            "loopback error at {:?}, waiting for its endpoint ({result:?}); stderr: {:?}",
            Step::Dial,
            running.collect_stderr()
        ),
    }
}

async fn until_answered(
    http: &reqwest::Client,
    base: &str,
    token: Option<&str>,
    running: &mut Running,
    step: &Mutex<Step>,
) -> Value {
    let answer = tokio::time::timeout(WAIT, async {
        loop {
            if let Some(status) = running.child.try_wait().expect("check loopback status") {
                return Err(format!("loopback exited with {status}"));
            }
            let mut request = http.post(base).json(&json!({
                "jsonrpc": "2.0",
                "id": 1,
                "method": "SendMessage",
                "params": {"message": {
                    "messageId": "loop-1",
                    "role": "ROLE_USER",
                    "parts": [{"text": "over the loopback"}]
                }}
            }));
            if let Some(token) = token {
                request = request.bearer_auth(token);
            }
            if let Ok(response) = request.send().await
                && let Ok(answer) = response.json::<Value>().await
                && answer["result"]["message"].is_object()
            {
                return Ok(answer);
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
    })
    .await;
    let reason = match answer {
        Ok(Ok(answer)) => return answer,
        Ok(Err(reason)) => reason,
        Err(_) => format!("loopback timed out after {WAIT:?}"),
    };
    let step = *step.lock().unwrap();
    panic!(
        "loopback error at {step:?}: {reason}; stderr: {:?}",
        running.collect_stderr()
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn an_a2a_client_reaches_the_agent_through_the_loopback_command() {
    reaches_the_agent(false).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn an_a2a_client_reaches_the_agent_of_an_older_peer() {
    reaches_the_agent(true).await;
}

async fn reaches_the_agent(older: bool) {
    let keys = tempfile::tempdir().unwrap();
    let peer_key = open_link_key(&keys.path().join("peer"), Method::DEFAULT).unwrap();
    let own_path = keys.path().join("own");
    let own_key = open_link_key(&own_path, Method::DEFAULT).unwrap();
    let stop = Arc::new(AtomicBool::new(false));
    let step = Arc::new(Mutex::new(Step::Dial));
    let (address, peer_thread) = serve_peer(
        peer_key.clone(),
        &own_key.peer_id().to_string(),
        stop.clone(),
        step.clone(),
        older,
    );
    let token_file = keys.path().join("token");
    std::fs::write(&token_file, "loopback-token-for-the-test\n").unwrap();
    // The command refuses a token file other users can read.
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        std::fs::set_permissions(&token_file, std::fs::Permissions::from_mode(0o600)).unwrap();
    }
    let url = format!("ws://{address}/link");
    let (mut running, base) = start(
        &[
            "--peer",
            &peer_key.peer_id().to_string(),
            "--identity",
            own_path.to_str().unwrap(),
            "--token-file",
            token_file.to_str().unwrap(),
        ],
        &url,
    );
    assert!(base.starts_with("http://127.0.0.1:"), "{base}");
    let http = test_client();

    let answer = until_answered(
        &http,
        &base,
        Some("loopback-token-for-the-test"),
        &mut running,
        &step,
    )
    .await;
    assert_eq!(
        answer["result"]["message"]["parts"][0]["text"], "echo: over the loopback",
        "{answer}"
    );
    let card: Value = http
        .get(format!("{base}.well-known/agent-card.json"))
        .bearer_auth("loopback-token-for-the-test")
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(card["name"], "Echo");
    let refused = http.post(&base).json(&json!({})).send().await.unwrap();
    assert_eq!(refused.status(), 401, "a request with no token is refused");

    drop(running);
    stop.store(true, Ordering::SeqCst);
    peer_thread.join().unwrap();
}

/// A link home written before keys and trust were kept through a storage: the command proves with
/// its key, and accepts the peer its store holds, without either being named.
#[tokio::test(flavor = "multi_thread")]
async fn a_link_home_written_before_still_reaches_its_peer() {
    let written = written_state::Written::new(written_state::PERSON);
    let peer_key = open_link_key(&written.path().join("agent"), Method::DEFAULT).unwrap();
    let stop = Arc::new(AtomicBool::new(false));
    let step = Arc::new(Mutex::new(Step::Dial));
    let (address, peer_thread) = serve_peer(
        peer_key,
        &written.id("identity-noise").to_string(),
        stop.clone(),
        step.clone(),
        false,
    );
    let (mut running, base) = start_at(
        Some(written.path()),
        &["--any-paired-peer", "--no-token"],
        &format!("ws://{address}/link"),
    );
    let answer = until_answered(&test_client(), &base, None, &mut running, &step).await;
    assert_eq!(
        answer["result"]["message"]["parts"][0]["text"], "echo: over the loopback",
        "{answer}"
    );
    drop(running);
    stop.store(true, Ordering::SeqCst);
    peer_thread.join().unwrap();
    // The home now also names the method it proves by.
    written.assert_unchanged(&["method"]);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_remote_that_is_not_the_peer_named_stops_the_command() {
    let keys = tempfile::tempdir().unwrap();
    let peer_key = open_link_key(&keys.path().join("peer"), Method::DEFAULT).unwrap();
    let stranger = open_link_key(&keys.path().join("stranger"), Method::DEFAULT).unwrap();
    let own_path = keys.path().join("own");
    let own_key = open_link_key(&own_path, Method::DEFAULT).unwrap();
    let stop = Arc::new(AtomicBool::new(false));
    let (address, peer_thread) = serve_peer(
        peer_key,
        &own_key.peer_id().to_string(),
        stop.clone(),
        Arc::new(Mutex::new(Step::Dial)),
        false,
    );
    let (mut running, _) = start(
        &[
            "--peer",
            &stranger.peer_id().to_string(),
            "--identity",
            own_path.to_str().unwrap(),
            "--no-token",
        ],
        &format!("ws://{address}/link"),
    );
    let deadline = Instant::now() + WAIT;
    let status = loop {
        if let Some(status) = running.child.try_wait().unwrap() {
            break status;
        }
        assert!(Instant::now() < deadline, "the command stopped");
        tokio::time::sleep(Duration::from_millis(100)).await;
    };
    assert!(!status.success());
    let stderr = running.collect_stderr();
    assert!(
        stderr.contains("the remote did not prove itself"),
        "{stderr}"
    );
    stop.store(true, Ordering::SeqCst);
    peer_thread.join().unwrap();
}

/// A client with no failover relay, so a test needs no process-wide crypto provider.
fn test_client() -> reqwest::Client {
    coqui_syshttp::reqwest::builder()
        .failover(false)
        .build()
        .unwrap()
}
