//! The link between a Desk and the Gateway: spawning the pump, dispatching, the pages and the jobs.

use super::*;
use crate::http::Undelivered;
use rmcp::ServiceExt;
use rmcp::model::{ClientCapabilities, ClientConfig, Implementation, ProtocolVersion};
use rmcp::service::{ClientInitializeError, ServiceError};
use rmcp::transport::streamable_http_client::StreamableHttpClientTransportConfig;
use rmcp::transport::{DynamicTransportError, StreamableHttpClientTransport};
use tokio::time::timeout;

/// Starts the desk when the Station publishes to Universal Exports; `None` otherwise.
pub(in super::super) fn spawn(state: &DaemonState) -> std::io::Result<Option<JoinHandle<()>>> {
    let Some(publisher) = &state.publisher else {
        return Ok(None);
    };
    if let Some(line) = beside_missions_start_line(state) {
        tracing::info!("{line}");
    }
    let tables = roster_tables(state);
    let swept = sweep_stale_roots(&std::env::temp_dir(), tables().1.unlocked_stale.0);
    if swept > 0 {
        tracing::info!("removed {swept} assistant directories desks that are gone left behind");
    }
    let (origin, token, tls) = publisher.link();
    let mcp_url = origin
        .join(ASSISTANT_MCP_PATH)
        .map_err(|error| std::io::Error::other(format!("assistant endpoint URL: {error}")))?
        .to_string();
    let (reports, queued) = std::sync::mpsc::channel::<Queued>();
    let ordinary = Arc::new(AtomicUsize::new(0));
    let (jobs, mut receiver) = mpsc::channel::<AssistantJob>(8);
    let link = Link {
        origin,
        token,
        agents: Arc::new(Agents::new(tls)),
        station: state.station_id.clone(),
        tables: tables.clone(),
    };
    let running = state.stopping.clone();
    let poll_link = link.clone();
    let exports: Arc<dyn Exports> = Arc::new(link.clone());
    let poll_tools = link.clone();
    std::thread::Builder::new()
        .name("ai6-assistant-jobs".to_owned())
        .spawn(move || poll_link.take_jobs(&running, &jobs))?;
    std::thread::Builder::new()
        .name("ai6-assistant-reports".to_owned())
        .spawn({
            let ordinary = ordinary.clone();
            move || link.send_reports(&queued, &ordinary)
        })?;
    let report: Reporter = Arc::new(move |report, answered| {
        // What must reach Universal Exports always gets in line; an ordinary report only while
        // fewer than `[assistant.desk] report_queue` wait.
        if is_ordinary(&report, answered.as_ref())
            && !tables()
                .1
                .report_queue
                .allows(ordinary.fetch_add(1, Ordering::AcqRel) + 1)
        {
            ordinary.fetch_sub(1, Ordering::AcqRel);
            tracing::info!(
                "an assistant report was dropped: the queue to Universal Exports is full"
            );
            return;
        }
        let _ = reports.send((report, answered));
    });
    let desk = Desk::new(
        state.clone(),
        Arc::new(StationHarness(state.clone())),
        report,
        mcp_url,
    )
    .with_exports(exports)
    .with_tools(Arc::new(poll_tools));
    let stopping = state.stopping.clone();
    let mut dispatch = Dispatch::new(Arc::new(desk));
    Ok(Some(tokio::spawn(async move {
        while !stopping.load(Ordering::Acquire) {
            tokio::select! {
                job = receiver.recv() => match job {
                    Some(job) => dispatch.send(job),
                    None => break,
                },
                () = tokio::time::sleep(crate::station::server::STOP_CHECK) => {
                    #[cfg(feature = "cables-mcp")]
                    dispatch.desk.sweep_left_held();
                }
            }
        }
        dispatch.desk.close_all();
    })))
}

/// Hands each job to the desk on a task of its own: a conversation's jobs one after another in
/// the order they came, other conversations' meanwhile, so one person's slow clone or harness
/// start holds up no one else.
pub(super) struct Dispatch {
    desk: Arc<Desk>,
    /// Told when each conversation's last job sent is done.
    tails: std::collections::HashMap<String, tokio::sync::oneshot::Receiver<()>>,
}

impl Dispatch {
    fn new(desk: Arc<Desk>) -> Self {
        Self {
            desk,
            tails: std::collections::HashMap::new(),
        }
    }

    /// Starts `job` once its conversation's job before it, if any, is done.
    fn send(&mut self, job: AssistantJob) {
        // A conversation whose last job is done (or whose task ended) waits for nothing.
        self.tails.retain(|_, tail| {
            matches!(
                tail.try_recv(),
                Err(tokio::sync::oneshot::error::TryRecvError::Empty)
            )
        });
        let (done, tail) = tokio::sync::oneshot::channel();
        let before = self.tails.insert(job.conversation_id.clone(), tail);
        let desk = self.desk.clone();
        tokio::spawn(async move {
            if let Some(before) = before {
                let _ = before.await;
            }
            desk.handle(job).await;
            let _ = done.send(());
        });
    }
}

/// The desk's own link to Universal Exports, with the Station's credential.
#[derive(Clone)]
pub(super) struct Link {
    origin: Url,
    token: String,
    agents: Arc<Agents>,
    station: String,
    /// `[assistant.desk]` paces its polls and retries.
    tables: Tables,
}

impl Exports for Link {
    fn upload_page_file(
        &self,
        conversation: &str,
        digest: &str,
        path: &str,
        bytes: Vec<u8>,
    ) -> Result<(), String> {
        let endpoint = self.page_endpoint(conversation, digest, Some(path))?;
        self.agent((self.tables)().1.page_upload_timeout.0)
            .put(endpoint.as_str())
            .header("Authorization", &format!("Bearer {}", self.token))
            .send(&bytes[..])
            .map(|_| ())
            .map_err(|error| error.to_string())
    }

    fn finish_page(
        &self,
        conversation: &str,
        digest: &str,
        manifest: Result<Vec<AssistantPageFile>, String>,
    ) -> Result<(), String> {
        let endpoint = self.page_endpoint(conversation, digest, None)?;
        let body = match manifest {
            Ok(files) => PageDone::Files(files),
            Err(reason) => PageDone::Refused(reason),
        };
        self.agent(Duration::ZERO)
            .post(endpoint.as_str())
            .header("Authorization", &format!("Bearer {}", self.token))
            .send_json(body)
            .map(|_| ())
            .map_err(|error| error.to_string())
    }

    /// `GET /v1/station/assistant/images/{sha256}?station=&conversation=`.
    fn image(&self, conversation: &str, sha256: &str, most: u64) -> Result<Vec<u8>, String> {
        let mut endpoint = self
            .origin
            .join("v1/station/assistant/images/")
            .map_err(|error| error.to_string())?;
        endpoint
            .path_segments_mut()
            .map_err(|()| "the origin cannot hold a path".to_owned())?
            .pop_if_empty()
            .push(sha256);
        endpoint
            .query_pairs_mut()
            .append_pair("station", &self.station)
            .append_pair("conversation", conversation);
        self.agent(Duration::ZERO)
            .get(endpoint.as_str())
            .header("Authorization", &format!("Bearer {}", self.token))
            .call()
            .map_err(|error| error.to_string())?
            .body_mut()
            .with_config()
            .limit(most)
            .read_to_vec()
            .map_err(|error| error.to_string())
    }

    /// `GET /v1/station/assistant/cables`.
    #[cfg(feature = "cables-mcp")]
    fn standing(&self, conversation: &str, operation: &str) -> Result<Standing, String> {
        let mut endpoint = self
            .origin
            .join("v1/station/assistant/cables")
            .map_err(|error| error.to_string())?;
        endpoint
            .query_pairs_mut()
            .append_pair("station", &self.station)
            .append_pair("conversation", conversation)
            .append_pair("operation", operation);
        /// What Universal Exports answers: each flag, when it says one.
        #[derive(Default, serde::Deserialize)]
        #[serde(default)]
        struct Said {
            send: crate::wire::Soft<Option<bool>>,
            read: crate::wire::Soft<Option<bool>>,
        }
        let answer: crate::wire::OpaqueJson = self
            .agent(Duration::ZERO)
            .get(endpoint.as_str())
            .header("Authorization", &format!("Bearer {}", self.token))
            .call()
            .map_err(|error| error.to_string())?
            .body_mut()
            .read_json()
            .map_err(|error| error.to_string())?;
        let said = if answer.is_object() {
            answer.read::<Said>().unwrap_or_default()
        } else {
            Said::default()
        };
        let flag =
            |said: Option<bool>| said.ok_or_else(|| "Universal Exports did not say".to_owned());
        Ok(Standing {
            send: flag(said.send.0)?,
            read: flag(said.read.0)?,
        })
    }
}

/// The body of `POST .../pages/{digest}/done`: the manifest of what was sent, or why nothing was.
#[derive(serde::Serialize)]
#[serde(rename_all = "snake_case")]
enum PageDone {
    Files(Vec<AssistantPageFile>),
    Refused(String),
}

impl ToolLister for Link {
    /// `tools/list` at her MCP endpoint, as the harness would ask it.
    fn list(&self, url: &str, token: &str) -> Result<Vec<String>, ToolsFault> {
        let http = self.agents.network().mcp_client();
        let http = http.map_err(ToolsFault::Transport)?;
        let within = (self.tables)().1.call_margin.0;
        let config = StreamableHttpClientTransportConfig::with_uri(url).auth_header(token);
        let hello = ClientConfig::new(
            ClientCapabilities::default(),
            Implementation::new("ai6-assistant-desk", env!("CARGO_PKG_VERSION")),
        )
        .with_protocol_version(ProtocolVersion::V_2025_06_18);
        let asked = async {
            let transport = StreamableHttpClientTransport::with_client(http, config);
            let client = hello.serve(transport).await.map_err(|error| match error {
                ClientInitializeError::TransportError { error, .. } => undelivered(&error),
                _ => ToolsFault::Transport("it did not complete initialize".to_owned()),
            })?;
            let listed = client.list_tools(None).await;
            let listed = listed.map_err(|error| match error {
                ServiceError::TransportSend(error) => undelivered(&error),
                _ => ToolsFault::Transport("it did not answer tools/list".to_owned()),
            })?;
            let names = listed.tools.into_iter().map(|tool| tool.name.into_owned());
            Ok::<Vec<String>, ToolsFault>(names.collect())
        };
        crate::http::block_on(async { timeout(within, asked).await })
            .map_err(ToolsFault::Transport)?
            .map_err(|_| {
                let seconds = within.as_secs_f64();
                ToolsFault::Transport(format!("it did not answer within {seconds} s"))
            })?
    }
}

/// What a request to her endpoint that got no answer to read means for the harness.
fn undelivered(error: &DynamicTransportError) -> ToolsFault {
    match Undelivered::of(error) {
        Undelivered::Status(status) if status.starts_with("401") || status.starts_with("403") => {
            ToolsFault::Authorization(format!(
                "the endpoint answered {status} to the conversation's token"
            ))
        }
        Undelivered::Status(status) => {
            ToolsFault::Transport(format!("the endpoint answered {status}"))
        }
        Undelivered::Malformed => ToolsFault::Transport("its answer did not read".to_owned()),
        Undelivered::Unreached(why) => ToolsFault::Transport(why),
    }
}

impl Link {
    /// `{pages endpoint}/{digest}[/{path}]` with the Station and conversation as its query.
    fn page_endpoint(
        &self,
        conversation: &str,
        digest: &str,
        path: Option<&str>,
    ) -> Result<Url, String> {
        let mut endpoint = self
            .origin
            .join("v1/station/assistant/pages/")
            .map_err(|error| error.to_string())?;
        {
            let mut segments = endpoint
                .path_segments_mut()
                .map_err(|()| "the origin cannot hold a path".to_owned())?;
            segments.pop_if_empty().push(digest);
            match path {
                Some(path) => segments.extend(path.split('/')),
                None => segments.push("done"),
            };
        }
        endpoint
            .query_pairs_mut()
            .append_pair("station", &self.station)
            .append_pair("conversation", conversation);
        Ok(endpoint)
    }

    /// An agent whose requests may take `wait` and `[assistant.desk] call_margin` more.
    fn agent(&self, wait: Duration) -> ureq::Agent {
        self.agents.get((self.tables)().1.call_margin.0 + wait)
    }

    fn take_jobs(&self, stopping: &AtomicBool, jobs: &mpsc::Sender<AssistantJob>) {
        let Ok(base) = self.origin.join("v1/station/assistant/next") else {
            return;
        };
        while !stopping.load(Ordering::Acquire) {
            let desk = (self.tables)().1;
            let wait = desk.job_wait.0;
            let started = Instant::now();
            let mut endpoint = base.clone();
            endpoint
                .query_pairs_mut()
                .append_pair("station", &self.station)
                .append_pair("wait_ms", &wait.as_millis().to_string());
            let response = self
                .agent(wait)
                .get(endpoint.as_str())
                .header("Authorization", &format!("Bearer {}", self.token))
                .call();
            let job = match response {
                Ok(mut response) if response.status().as_u16() == 200 => response
                    .body_mut()
                    .with_config()
                    .limit(desk.job_bytes.get().unwrap_or(u64::MAX))
                    .read_to_vec()
                    .ok()
                    .and_then(|body| serde_json::from_slice::<AssistantJob>(&body).ok()),
                Ok(response) if response.status().as_u16() == 204 => {
                    // The gateway may answer before `wait`, which it caps at its own `max_wait`.
                    // At least `job_retry` passes between polls, and no more, so a new message
                    // is never left waiting for a poll.
                    std::thread::sleep(desk.job_retry.0.saturating_sub(started.elapsed()));
                    continue;
                }
                _ => {
                    std::thread::sleep(desk.job_retry.0);
                    continue;
                }
            };
            if let Some(job) = job
                && jobs.blocking_send(job).is_err()
            {
                return;
            }
        }
    }

    /// Sends reports in the order they were queued, and tells each one queued with an
    /// [`Answered`] what became of it. `ordinary` counts the ordinary reports waiting
    /// ([`is_ordinary`]), so the reporter can bound them.
    fn send_reports(&self, queued: &std::sync::mpsc::Receiver<Queued>, ordinary: &AtomicUsize) {
        let Ok(endpoint) = self.origin.join("v1/station/assistant/reports") else {
            return;
        };
        while let Ok((report, answered)) = queued.recv() {
            if is_ordinary(&report, answered.as_ref()) {
                ordinary.fetch_sub(1, Ordering::AcqRel);
            }
            let desk = (self.tables)().1;
            let agent = self.agent(Duration::ZERO);
            let mut delivery = Delivery::Lost;
            for _ in 0..desk.report_attempts {
                let sent = agent
                    .post(endpoint.as_str())
                    .header("Authorization", &format!("Bearer {}", self.token))
                    .send_json(&report);
                // A refused report (an unknown conversation) is not retried.
                match sent {
                    Err(ureq::Error::StatusCode(403 | 404 | 409)) => {
                        delivery = Delivery::Refused;
                        break;
                    }
                    Ok(_) => {
                        delivery = Delivery::Taken;
                        break;
                    }
                    Err(ureq::Error::StatusCode(_)) => break,
                    Err(_) => std::thread::sleep(desk.report_retry.0),
                }
            }
            if let Some(answered) = answered {
                let _ = answered.send(delivery);
            }
        }
    }
}

#[cfg(test)]
mod tests {

    use super::super::*;

    #[tokio::test]
    async fn a_message_that_comes_while_hers_moves_follows_it_to_the_new_route() {
        let fixture = routed_fixture(HER_ROUTES, LITELLM, &["mock-grok", "mock-claude"]);
        fixture.limit(&["mock-grok"]);
        *fixture.harness.slow.lock().unwrap() = vec!["mock-claude".to_owned()];

        fixture.desk.handle(job("c-follow", "first")).await;
        until(|| fixture.harness.waiting.load(Ordering::SeqCst) == 1).await;
        let desk = fixture.desk.clone();
        let second = tokio::spawn(async move { desk.handle(job("c-follow", "second")).await });
        tokio::time::sleep(Duration::from_millis(300)).await;
        assert!(
            fixture.harness.sent.lock().unwrap().is_empty() && !second.is_finished(),
            "it waits for the move rather than start a harness of its own"
        );
        fixture.harness.release.store(true, Ordering::SeqCst);
        second.await.unwrap();
        until(|| !fixture.harness.sent.lock().unwrap().is_empty()).await;
        assert_eq!(
            fixture.harness.sent.lock().unwrap().clone(),
            [("mock-claude".to_owned(), "second".to_owned())],
            "the route that took over has it"
        );
        assert_eq!(fixture.started(), ["mock-grok", "mock-claude"]);
        fixture.closed("c-follow").await;
    }

    #[test]
    fn her_tool_listing_tells_a_refusal_from_a_missing_answer_and_reads_the_names() {
        use std::io::{BufRead, BufReader, Read, Write};

        const HELLO: &str = r#"{"jsonrpc":"2.0","id":0,"result":{"protocolVersion":"2025-06-18","capabilities":{},"serverInfo":{"name":"gateway","version":"1"}}}"#;

        /// A gateway that answers `tools/list` with `status` and `body`, and the requests before
        /// it as MCP does, or all of them with `status` when that is not a success. Every request
        /// must carry the conversation's token.
        fn serving(status: &'static str, body: &'static str) -> (Url, std::thread::JoinHandle<()>) {
            let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
            let origin =
                Url::parse(&format!("http://{}/", listener.local_addr().unwrap())).unwrap();
            let served = std::thread::spawn(move || {
                loop {
                    let (stream, _) = listener.accept().unwrap();
                    let mut reader = BufReader::new(stream);
                    let mut length = 0;
                    let mut authorized = false;
                    loop {
                        let mut line = String::new();
                        assert!(reader.read_line(&mut line).unwrap() > 0);
                        if line == "\r\n" {
                            break;
                        }
                        let line = line.to_ascii_lowercase();
                        authorized |= line.trim() == "authorization: bearer token";
                        if let Some(value) = line.strip_prefix("content-length:") {
                            length = value.trim().parse().unwrap();
                        }
                    }
                    assert!(authorized);
                    let mut sent = vec![0; length];
                    reader.read_exact(&mut sent).unwrap();
                    let sent = String::from_utf8(sent).unwrap();
                    let refused = !status.starts_with('2');
                    let last = refused || sent.contains("tools/list");
                    let (status, body) = if last {
                        (status, body)
                    } else if sent.contains("notifications/initialized") {
                        ("202 Accepted", "")
                    } else {
                        ("200 OK", HELLO)
                    };
                    write!(
                        reader.get_mut(),
                        "HTTP/1.1 {status}\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}",
                        body.len()
                    )
                    .unwrap();
                    if last {
                        return;
                    }
                }
            });
            (origin, served)
        }
        let link = |origin: Url| Link {
            origin,
            token: "station-token".to_owned(),
            station: "hq".to_owned(),
            agents: Arc::new(Agents::new(Network::system())),
            tables: Arc::new(|| (AssistantLimits::default(), AssistantDeskLimits::default())),
        };
        let listed = |status, body| {
            let (origin, served) = serving(status, body);
            let url = origin.join(ASSISTANT_MCP_PATH).unwrap().to_string();
            let answer = link(origin).list(&url, "token");
            served.join().unwrap();
            answer
        };
        assert_eq!(
            listed(
                "200 OK",
                r#"{"jsonrpc":"2.0","id":1,"result":{"tools":[{"name":"profile","inputSchema":{"type":"object"}},{"name":"attention","inputSchema":{"type":"object"}}]}}"#
            ),
            Ok(vec!["profile".to_owned(), "attention".to_owned()])
        );
        assert!(matches!(
            listed("401 Unauthorized", "{}"),
            Err(ToolsFault::Authorization(_))
        ));
        assert!(matches!(
            listed("502 Bad Gateway", "{}"),
            Err(ToolsFault::Transport(_))
        ));
        assert!(matches!(
            listed(
                "200 OK",
                r#"{"jsonrpc":"2.0","id":1,"error":{"code":-1,"message":"no"}}"#
            ),
            Err(ToolsFault::Transport(_))
        ));
        // Nothing listens: the endpoint is not reached.
        let closed = {
            let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
            Url::parse(&format!("http://{}/", listener.local_addr().unwrap())).unwrap()
        };
        let url = closed.join(ASSISTANT_MCP_PATH).unwrap().to_string();
        assert!(matches!(
            link(closed).list(&url, "token"),
            Err(ToolsFault::Transport(_))
        ));
    }

    #[test]
    fn empty_assistant_polls_are_paced_even_when_the_gateway_answers_immediately() {
        const PACE: Duration = Duration::from_millis(400);

        use std::io::{BufRead, BufReader, Write};

        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        listener.set_nonblocking(true).unwrap();
        let origin = Url::parse(&format!("http://{}/", listener.local_addr().unwrap())).unwrap();
        let stopping = Arc::new(AtomicBool::new(false));
        let stop = stopping.clone();
        let served = std::thread::spawn(move || {
            let deadline = Instant::now() + Duration::from_secs(60);
            let mut polls = Vec::new();
            while polls.len() < 2 && Instant::now() < deadline {
                let (stream, _) = match listener.accept() {
                    Ok(pair) => pair,
                    Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {
                        std::thread::sleep(Duration::from_millis(1));
                        continue;
                    }
                    Err(error) => panic!("{error}"),
                };
                stream.set_nonblocking(false).unwrap();
                stream
                    .set_read_timeout(Some(Duration::from_secs(2)))
                    .unwrap();
                let mut reader = BufReader::new(stream);
                loop {
                    let mut line = String::new();
                    assert!(reader.read_line(&mut line).unwrap() > 0);
                    if line == "\r\n" {
                        break;
                    }
                }
                polls.push(Instant::now());
                if polls.len() == 2 {
                    stop.store(true, Ordering::Release);
                }
                write!(
                    reader.get_mut(),
                    "HTTP/1.1 204 No Content\r\nconnection: close\r\n\r\n"
                )
                .unwrap();
            }
            stop.store(true, Ordering::Release);
            polls
        });
        let link = Link {
            origin,
            token: "station-token".to_owned(),
            station: "hq".to_owned(),
            agents: Arc::new(Agents::new(Network::system())),
            tables: Arc::new(|| {
                let mut desk = AssistantDeskLimits::default();
                // Past the server's deadline: pacing by this would lose the second poll.
                desk.job_wait.0 = Duration::from_secs(30);
                desk.job_retry.0 = PACE;
                (AssistantLimits::default(), desk)
            }),
        };
        let (jobs, _receiver) = mpsc::channel(1);
        let stop = stopping.clone();
        let began = Instant::now();
        let polling = std::thread::spawn(move || link.take_jobs(&stop, &jobs));
        let polls = served.join();
        stopping.store(true, Ordering::Release);
        polling.join().unwrap();
        let polls = polls.unwrap();
        assert_eq!(polls.len(), 2);
        // Pacing runs from a poll's start, so a late first arrival would shrink the gap between
        // arrivals on a loaded machine; the second can never arrive sooner than this after the start.
        assert!(polls[1].duration_since(began) >= PACE);
    }

    /// A gateway that answers every report with `status` and counts them.
    fn refusing_gateway(status: u16) -> (Url, std::thread::JoinHandle<usize>) {
        use std::io::{BufRead, BufReader, Read, Write};

        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let origin = Url::parse(&format!("http://{}/", listener.local_addr().unwrap())).unwrap();
        let served = std::thread::spawn(move || {
            let mut answered = 0;
            for _ in 0..2 {
                let (stream, _) = listener.accept().unwrap();
                let mut reader = BufReader::new(stream);
                let mut length = 0;
                loop {
                    let mut line = String::new();
                    reader.read_line(&mut line).unwrap();
                    if let Some(value) = line.to_ascii_lowercase().strip_prefix("content-length:") {
                        length = value.trim().parse().unwrap();
                    }
                    if line == "\r\n" {
                        break;
                    }
                }
                let mut body = vec![0; length];
                reader.read_exact(&mut body).unwrap();
                let reason = if status == 409 { "Conflict" } else { "OK" };
                write!(
                    reader.get_mut(),
                    "HTTP/1.1 {status} {reason}\r\ncontent-length: 0\r\nconnection: close\r\n\r\n"
                )
                .unwrap();
                answered += 1;
            }
            answered
        });
        (origin, served)
    }

    #[test]
    fn the_desk_reaches_an_enterprise_gateway_only_with_its_ca() {
        use crate::http::Network as Trusting;
        use crate::station::publisher::tls_gateway;

        let gateway = tls_gateway::start("127.0.0.1");
        let link = |tls: Network| Link {
            origin: Url::parse(&gateway.origin).unwrap(),
            token: "station-token".to_owned(),
            agents: Arc::new(Agents::new(tls)),
            station: "hq".to_owned(),
            tables: Arc::new(Default::default),
        };
        let asked = |link: Link| link.finish_page("c", "d", Ok(Vec::new()));
        assert!(asked(link(Network::system())).is_err());
        assert_eq!(
            gateway
                .paths
                .recv_timeout(std::time::Duration::from_millis(200))
                .ok(),
            None,
            "no request crosses a handshake the desk does not trust"
        );
        assert!(
            asked(link(Trusting::trusting(&gateway.ca))).is_err(),
            "a 503"
        );
        assert!(
            gateway
                .paths
                .recv_timeout(std::time::Duration::from_secs(60))
                .unwrap()
                .starts_with("/v1/station/assistant/")
        );
    }

    #[test]
    fn the_link_tells_a_job_answer_whether_the_gateway_refused_it() {
        for (status, delivery) in [
            (409, Delivery::Refused),
            (204, Delivery::Taken),
            (500, Delivery::Lost),
        ] {
            let (origin, served) = refusing_gateway(status);
            let link = Link {
                origin,
                token: "station-token".to_owned(),
                agents: Arc::new(Agents::new(Network::system())),
                station: "hq".to_owned(),
                tables: Arc::new(Default::default),
            };
            let (reports, queued) = std::sync::mpsc::sync_channel(4);
            let report = |job: Option<&str>, kind: AssistantEventKind| AssistantReport {
                route: None,
                run: None,
                station_id: "hq".to_owned(),
                conversation_id: "c-late".to_owned(),
                job_id: job.map(str::to_owned),
                run_id: None,
                events: vec![AssistantEvent::new(kind, None)],
            };
            let (answered, mut told) = tokio::sync::oneshot::channel();
            reports
                .send((
                    report(Some("job-1"), AssistantEventKind::Accepted),
                    Some(answered),
                ))
                .unwrap();
            reports
                .send((report(None, AssistantEventKind::Text), None))
                .unwrap();
            drop(reports);
            let ordinary = AtomicUsize::new(1);
            link.send_reports(&queued, &ordinary);
            assert_eq!(served.join().unwrap(), 2);
            assert_eq!(told.try_recv(), Ok(delivery), "at {status}");
            assert_eq!(
                ordinary.load(Ordering::Acquire),
                0,
                "the ordinary one was counted out"
            );
        }
    }

    #[tokio::test]
    async fn a_stalled_clone_holds_up_only_its_own_conversation() {
        let people = tempfile::tempdir().unwrap();
        let mut fixture = git_fixture(people.path(), Script::Answers);
        // The first clone stalls until released, as a remote that never answers would.
        let (release, held) = std::sync::mpsc::channel::<()>();
        let held = Arc::new(Mutex::new(Some(held)));
        let houses = fixture.desk.houses.clone();
        fixture.desk_mut().houses = Arc::new(move || {
            let waiting = held.lock().unwrap().take();
            if let Some(held) = waiting {
                let _ = held.recv_timeout(Duration::from_secs(30));
            }
            houses()
        });
        let completed = |conversation: &str| {
            kinds(&fixture, conversation)
                .iter()
                .filter(|kind| **kind == AssistantEventKind::Completed)
                .count()
        };
        let mut dispatch = Dispatch::new(fixture.desk.clone());
        let mine = people.path().join("eve.git");
        dispatch.send(working("c-slow", "first", workspace(&mine)));
        dispatch.send(working("c-slow", "second", workspace(&mine)));
        dispatch.send(job("c-other", "meanwhile"));
        until(|| completed("c-other") == 1).await;
        assert_eq!(completed("c-slow"), 0, "still cloning");
        release.send(()).unwrap();
        until(|| completed("c-slow") == 2).await;
        // Its own messages kept their order.
        let prompts: Vec<String> = fixture
            .asked
            .lock()
            .unwrap()
            .starts
            .iter()
            .map(|start| start.prompt.clone())
            .collect();
        assert_eq!(prompts, ["meanwhile", "first"], "second reached it warm");
        drop(dispatch);
    }
}
