//! Liaison over real proven links and the gateway's HTTP binding, with stand-in Agents that read
//! and answer their Cables through the relay as a Station does.

use std::collections::BTreeMap;
use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use ai6::directorates::registry::backend::*;
use ai6::directorates::registry::cables::{
    CableConfig, CableDelivery, CableEndpoint, CablePrincipal, CableRelay, CableRelayError,
    CableScope, CableSendRequest, CableState, CableTarget,
};
use ai6::directorates::registry::store::FileRegistry;
use ai6::guatiao::library::ProviderError;
use ai6::{
    Attempt, Authenticator, Directory, Lookup, MemoryProvider, NewRun, Operation, Person, Roster,
    RunStatus, RunUpdate, Verdict, access_from_text,
};
use cabuya::auth::{self, Identity, Method, Proof, Sealed, Trust, prove_out};
use cabuya::link::{self, Host, Options, Services};
use cabuya::mux::{Limits, Mux, Side};
use cabuya::peers::{MemoryPeers, NoEvents, PeerRecord, PeerStore};
use coqui_a2a::error::{A2aError, ErrorKind};
use coqui_a2a::model::{
    AgentCard, CancelTaskRequest, GetTaskRequest, ListTasksRequest, Message, Role,
    SendMessageConfiguration, SendMessageRequest, SendMessageResponse, StreamResponse, TaskState,
};
use coqui_a2a::{Agent, Caller, Client, ClientError, ClientTimeouts, PROTOCOL, Server};
use coqui_transport_web::websocket::{Channel as WsChannel, Dialer, Frames, Listener, ServerTls};
use coqui_transport_web::{Channel as _, Dialer as _, Kind, Limits as TransportLimits};
use serde_json::{Value, json};

use super::{Addressee, Liaison, LiaisonConfig, LiaisonPeer, LinkListener};
use crate::link_key::open_link_key;
use crate::older_links::{self, Proven};
use crate::{AccessProviders, Gateway, GatewayConfig, GatewayLimits};
use ai6::ConfigProvider as _;

const WAIT: Duration = Duration::from_secs(60);
const TOKEN: &str = "m-token-that-is-long-enough-for-testing";
const STATION: &str = "worker";

/// Acme's principal may send and read Cables in G; Rival's and Someone's hold nothing.
const ROLES: &str = r#"
    [role.liaison]
    actions = ["cable.send", "cable.read"]

    [[rule]]
    subject = "person:acme-bot"
    scope = "operation:G"
    role = "liaison"
"#;

/// The Cable grants a peer's message and its reply need, both ways, for Agent 007 only; 009 is
/// an addressee Acme is configured for but its Agent holds no grant.
const CABLES: &str = r#"
    [[grants]]
    agent = "a2a:acme"
    action = "send"
    scope = "agent"
    name = "007"

    [[grants]]
    agent = "007"
    action = "receive"
    scope = "agent"
    name = "a2a:acme"

    [[grants]]
    agent = "007"
    action = "send"
    scope = "agent"
    name = "a2a:acme"

    [[grants]]
    agent = "a2a:acme"
    action = "receive"
    scope = "agent"
    name = "007"

    [[grants]]
    agent = "a2a:acme"
    action = "send"
    scope = "agent"
    name = "009"

    [[grants]]
    agent = "007"
    action = "send"
    scope = "agent"
    name = "a2a:echo"

    [[grants]]
    agent = "a2a:echo"
    action = "receive"
    scope = "agent"
    name = "007"

    [[grants]]
    agent = "a2a:echo"
    action = "send"
    scope = "agent"
    name = "007"

    [[grants]]
    agent = "007"
    action = "receive"
    scope = "agent"
    name = "a2a:echo"
"#;

struct People;

impl Authenticator for People {
    fn authenticate(&self, _attempt: Attempt) -> Result<Verdict, ProviderError> {
        Ok(Verdict::Invalid)
    }
}

impl Directory for People {
    fn lookup(&self, lookup: Lookup) -> Result<Option<Person>, ProviderError> {
        Ok(["acme-bot", "someone"]
            .contains(&lookup.value.as_str())
            .then(|| Person {
                id: lookup.value.clone(),
                name: lookup.value,
                ..Person::default()
            }))
    }
}

/// A gateway with Liaison, its link listener, and the peers' keys.
struct World {
    directory: crate::controls::tests::CaseDir,
    registry: FileRegistry,
    gateway: Gateway,
    listener: LinkListener,
    provider: Arc<MemoryProvider>,
    acme: Identity,
    mute: Identity,
    rival: Identity,
    stranger: Identity,
}

fn identity(dir: &Path, name: &str) -> Identity {
    open_link_key(&dir.join(name), Method::DEFAULT).unwrap()
}

fn cable_config() -> CableConfig {
    CableConfig::from_text(ai6::bootstrap::format::Format::Toml, CABLES).unwrap()
}

impl World {
    fn new() -> Self {
        Self::with_peers(Vec::new())
    }

    fn with_peers(extra: Vec<LiaisonPeer>) -> Self {
        Self::with_limits(extra, ai6::UnexLimits::default())
    }

    fn with_limits(extra: Vec<LiaisonPeer>, unex: ai6::UnexLimits) -> Self {
        let directory = crate::controls::tests::CaseDir::new();
        let registry = FileRegistry::open(directory.path().join("registry"));
        registry
            .check_in(
                STATION,
                serde_json::from_value(serde_json::json!({ "operations": ["G"] })).unwrap(),
            )
            .unwrap();
        let mut operation = Operation::new("G");
        operation.roster = vec!["007".to_owned(), "008".to_owned(), "009".to_owned()];
        let mut coordinator = ai6::Agent::new("007");
        coordinator.roles = vec!["coordinator".to_owned()];
        let roster = Roster::builder()
            .operation(operation)
            .agent(coordinator)
            .agent(ai6::Agent::new("008"))
            .agent(ai6::Agent::new("009"))
            .build()
            .unwrap();
        let mut settings = ai6::Settings::default();
        settings.cables = cable_config();
        let provider = Arc::new(MemoryProvider::new(roster).settings(settings));
        let keys = directory.path().join("keys");
        let (acme, mute, rival, stranger) = (
            identity(&keys, "acme"),
            identity(&keys, "mute"),
            identity(&keys, "rival"),
            identity(&keys, "stranger"),
        );
        let peer = |name: &str, key: &Identity, principal: &str, a2a: bool| LiaisonPeer {
            name: name.to_owned(),
            id: Some(key.peer_id().to_string()),
            principal: principal.to_owned(),
            addressees: ["agent:G/007", "role:G/coordinator", "agent:G/009"]
                .iter()
                .map(|addressee| addressee.parse::<Addressee>().unwrap())
                .collect(),
            a2a,
            url: None,
        };
        let mut config = LiaisonConfig::default()
            .peer(peer("acme", &acme, "person:acme-bot", true))
            .peer(peer("mute", &mute, "person:nobody-bot", false))
            .peer(peer("rival", &rival, "person:rival-bot", true));
        for extra in extra {
            config = config.peer(extra);
        }
        config.poll = Duration::from_millis(50);
        config.recheck = Duration::from_millis(100);
        let gateway = Gateway::with_registry(
            GatewayConfig::new(
                "https://localhost",
                TOKEN,
                GatewayLimits::default(),
                Duration::from_secs(30),
                Duration::from_secs(30),
            )
            .unwrap()
            .unex_limits(unex),
            Arc::new(registry.clone()),
        )
        .access_providers(AccessProviders::new(
            Arc::new(People),
            Arc::new(People),
            Arc::new(
                access_from_text(
                    ai6::bootstrap::format::Format::Toml,
                    ROLES,
                    ai6::Limit::UNBOUNDED,
                )
                .unwrap(),
            ),
        ))
        .roster(provider.clone())
        .liaison_config(config);
        let listener = LinkListener::start(
            &gateway.liaison().unwrap(),
            "127.0.0.1:0".parse().unwrap(),
            None,
            &directory.path().join("gateway-link-key"),
        )
        .unwrap();
        Self {
            directory,
            registry,
            gateway,
            listener,
            provider,
            acme,
            mute,
            rival,
            stranger,
        }
    }

    fn registry_dir(&self) -> PathBuf {
        self.directory.path().join("registry")
    }

    fn url(&self) -> url::Url {
        format!("ws://{}/link", self.listener.local_addr())
            .parse()
            .unwrap()
    }

    /// Dials the gateway, proves `client`, and runs `body` over the link.
    fn over_link<R>(
        &self,
        client: &Identity,
        body: impl FnOnce(&Mux<'_, Proven<'_, WsChannel>>) -> R,
    ) -> Result<R, String> {
        over_link(&self.url(), self.listener.peer_id(), client, body)
    }

    /// Whatever the Registry holds of briefs, Missions or leases: none of it, ever, here.
    fn work_left(&self) -> Vec<String> {
        let mut found = Vec::new();
        for kind in [
            "new",
            "claimed",
            "leases",
            "mission-ids",
            "attempts",
            "entries",
            "pending",
            "approved",
            "proposals",
            "issued",
            "cancels",
        ] {
            if let Ok(entries) = std::fs::read_dir(self.registry_dir().join(kind)) {
                found.extend(
                    entries
                        .flatten()
                        .map(|entry| entry.path().display().to_string()),
                );
            }
        }
        found
    }

    /// Opens a Registry record for Run `run` of Agent 007, as its Station would.
    fn open_run(&self, run: &str) -> (String, u64) {
        let record = self
            .registry
            .open_run(
                NewRun::builder(format!("record-{run}"), format!("mission-{run}"), STATION)
                    .operation("G")
                    .provider_id(run)
                    .build(),
                Duration::from_secs(600),
            )
            .unwrap();
        (record.id, record.fence)
    }

    fn end_run(&self, (record, fence): &(String, u64)) {
        self.registry
            .update_run(
                record,
                STATION,
                *fence,
                RunUpdate::default().status(RunStatus::Ended),
            )
            .unwrap();
    }
}

fn over_link<R>(
    url: &url::Url,
    server: impl Into<String>,
    client: &Identity,
    body: impl FnOnce(&Mux<'_, Proven<'_, WsChannel>>) -> R,
) -> Result<R, String> {
    over_channel(false, url, server, client, |sealed| {
        Mux::run(sealed, Side::Dialed, Limits::default(), None, body)
    })
}

/// Dials `url`, proves `client` to `server` and runs `body` on the proven channel.
/// `older`: the dialer proves as one that was not replaced yet.
fn over_channel<R>(
    older: bool,
    url: &url::Url,
    server: impl Into<String>,
    client: &Identity,
    body: impl FnOnce(&Proven<'_, WsChannel>) -> R,
) -> Result<R, String> {
    let server: String = server.into();
    let proof = Proof::builder(client.clone())
        .responders(Trust::pinned([server.parse().unwrap()]))
        .build()
        .unwrap();
    let channel = Dialer::builder()
        .frames(Frames::Binary)
        .build()
        .unwrap()
        .dial(Kind::WebSocket, url, WAIT)
        .map_err(|error| error.to_string())?;
    let (_, sealed) = Proven::prove(
        older,
        Side::Dialed,
        &proof,
        &channel,
        WAIT,
        proof.method().record_length(Limits::default().max_message),
    )?;
    let result = body(&sealed);
    sealed.close();
    channel.close();
    Ok(result)
}

fn station_relay(registry: FileRegistry, run: &str) -> (CableRelay, CablePrincipal) {
    let endpoint = CableEndpoint::try_new(
        "007".to_owned(),
        "G".to_owned(),
        None,
        STATION.to_owned(),
        Some(run.to_owned()),
        Some(format!("mission-{run}")),
    )
    .unwrap();
    let relay = CableRelay::new(
        Arc::new(registry),
        cable_config().policy().unwrap(),
        move || vec![endpoint.clone()],
        BTreeMap::new(),
    );
    let principal = CablePrincipal::try_new(
        "007".to_owned(),
        "G".to_owned(),
        None,
        STATION.to_owned(),
        Some(run.to_owned()),
        Some(format!("mission-{run}")),
    )
    .unwrap();
    (relay, principal)
}

/// Agent 007 working in one Run on Station `worker`: it reads its Cables, and
/// answers each `re: <body>` when told to.
struct StandIn {
    stop: Arc<AtomicBool>,
    read: Arc<Mutex<Vec<CableDelivery>>>,
    thread: Option<JoinHandle<()>>,
}

impl StandIn {
    fn start(registry: FileRegistry, run: &str, replies: bool) -> Self {
        let stop = Arc::new(AtomicBool::new(false));
        let read: Arc<Mutex<Vec<CableDelivery>>> = Arc::default();
        let (flag, seen) = (stop.clone(), read.clone());
        let run = run.to_owned();
        let thread = thread::spawn(move || {
            let (relay, principal) = station_relay(registry, &run);
            while !flag.load(Ordering::SeqCst) {
                for delivery in relay.inbox(&principal, 50).unwrap() {
                    let mut seen = seen.lock().unwrap();
                    if seen.iter().any(|known| known.cable_id == delivery.cable_id) {
                        continue;
                    }
                    if replies {
                        relay
                            .reply(
                                &principal,
                                &delivery.cable_id,
                                format!("re: {}", delivery.body),
                                format!("reply-{}", delivery.cable_id),
                            )
                            .unwrap();
                    }
                    seen.push(delivery);
                }
                thread::sleep(Duration::from_millis(20));
            }
        });
        Self {
            stop,
            read,
            thread: Some(thread),
        }
    }

    fn read(&self) -> Vec<CableDelivery> {
        self.read.lock().unwrap().clone()
    }

    fn bodies(&self) -> Vec<String> {
        self.read()
            .into_iter()
            .map(|delivery| delivery.body)
            .collect()
    }
}

impl Drop for StandIn {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

fn client<'m, 'c, C: coqui_transport_web::Channel>(mux: &'m Mux<'c, C>) -> Client<'m, 'c, C> {
    let mut timeouts = ClientTimeouts::default();
    timeouts.answer = Duration::from_secs(30);
    Client::new(mux).with_timeouts(timeouts)
}

fn to(addressee: Option<&str>, id: &str, text: &str) -> SendMessageRequest {
    let mut message = Message::text(Role::User, id, text);
    if let Some(addressee) = addressee {
        let mut metadata = serde_json::Map::new();
        metadata.insert("addressee".to_owned(), Value::String(addressee.to_owned()));
        message.metadata = Some(metadata);
    }
    SendMessageRequest::new(message)
}

fn in_context(context: &str, id: &str, text: &str) -> SendMessageRequest {
    let mut message = Message::text(Role::User, id, text);
    message.context_id = Some(context.to_owned());
    SendMessageRequest::new(message)
}

fn at_once(mut request: SendMessageRequest) -> SendMessageRequest {
    request.configuration = Some(SendMessageConfiguration {
        return_immediately: Some(true),
        ..SendMessageConfiguration::default()
    });
    request
}

fn refusal(result: Result<impl std::fmt::Debug, ClientError>) -> ErrorKind {
    match result {
        Err(ClientError::Remote(error)) => error.kind().unwrap(),
        other => panic!("expected a refusal, got {other:?}"),
    }
}

fn reply_of(response: SendMessageResponse) -> Message {
    match response {
        SendMessageResponse::Message(reply) => reply,
        other => panic!("a blocking send that got its reply answers with it: {other:?}"),
    }
}

fn wait_until(what: &str, mut done: impl FnMut() -> bool) {
    let until = Instant::now() + WAIT;
    while !done() {
        assert!(Instant::now() < until, "timed out waiting for {what}");
        thread::sleep(Duration::from_millis(20));
    }
}

#[test]
fn a_peer_s_message_reaches_the_agent_as_a_cable_and_its_reply_comes_back_with_no_mission() {
    let world = World::new();
    let standin = StandIn::start(world.registry.clone(), "run-7", true);
    let (card, reply, task) = world
        .over_link(&world.acme, |mux| {
            let client = client(mux);
            let card = client.agent_card().unwrap();
            let reply = reply_of(
                client
                    .send_message(&to(Some("agent:G/007"), "m-1", "status of the build?"))
                    .unwrap(),
            );
            let task = client
                .get_task(&GetTaskRequest {
                    id: reply.task_id.clone().unwrap(),
                    ..GetTaskRequest::default()
                })
                .unwrap();
            (card, reply, task)
        })
        .unwrap();
    assert_eq!(card.name, "AI6 Liaison");
    let skills: Vec<_> = card.skills.iter().map(|skill| skill.id.as_str()).collect();
    assert_eq!(skills, ["agent:G/007", "role:G/coordinator", "agent:G/009"]);
    assert_eq!(reply.joined_text(), "re: status of the build?");
    assert_eq!(reply.role, Role::Agent);
    assert_eq!(task.status.state, TaskState::Completed);
    assert_eq!(task.history.as_ref().unwrap().len(), 2);

    // The Task is the peer's Cable: its ID is the Cable's, its context the conversation.
    let cable = world.registry.get_cable(&task.id).unwrap().unwrap();
    assert_eq!(cable.sender_agent(), "a2a:acme");
    assert_eq!(cable.sender_station(), super::LIAISON_STATION);
    assert_eq!(cable.on_behalf_of(), Some("person:acme-bot"));
    assert_eq!(
        cable.peer(),
        Some(world.acme.peer_id().to_string().as_str())
    );
    assert_eq!(cable.conversation_id(), task.context_id.as_deref());
    assert_eq!(cable.mission_id(), None, "a peer's Cable names no Mission");
    assert_ne!(
        cable.run_id(),
        Some(task.id.as_str()),
        "the Task ID is no Run ID"
    );
    let read = standin.read();
    assert_eq!(read.len(), 1);
    assert_eq!(
        read[0].sent_as.as_deref(),
        Some("a2a:acme for person:acme-bot")
    );
    assert_eq!(
        cable.recipients()[0].taken_by(),
        Some("run-7"),
        "the Run that took it holds the thread"
    );

    assert!(world.registry.list_new().unwrap().is_empty(), "no brief");
    assert_eq!(
        world.work_left(),
        Vec::<String>::new(),
        "no brief, Mission or lease"
    );
    let kept: Vec<_> = std::fs::read_dir(world.directory.path())
        .unwrap()
        .flatten()
        .map(|entry| entry.file_name().to_string_lossy().into_owned())
        .collect();
    assert!(
        kept.iter()
            .all(|name| ["registry", "keys", "gateway-link-key"].contains(&name.as_str())),
        "Liaison keeps nothing of its own: {kept:?}"
    );

    let audit = world.registry.audit_records().unwrap();
    let actions: Vec<_> = audit.iter().map(|record| record.action.as_str()).collect();
    for wanted in ["cable.send", "liaison.send_message", "liaison.get_task"] {
        assert!(actions.contains(&wanted), "{actions:?}");
    }
    for record in &audit {
        assert!(
            !record.target.contains("build"),
            "audit holds no body: {record:?}"
        );
    }
}

#[test]
fn an_older_peer_s_message_reaches_the_agent_and_its_reply_comes_back() {
    let world = World::new();
    let standin = StandIn::start(world.registry.clone(), "run-7", true);
    // Near what a Cable may hold (16 KiB), so it spends the stream's credit both ways.
    let text = ["status of the build?"; 700].join(" ");
    let ((name, reply), streams) = over_channel(
        true,
        &world.url(),
        world.listener.peer_id(),
        &world.acme,
        |sealed| {
            older_links::older(sealed, Side::Dialed, |near| {
                Mux::run(near, Side::Dialed, Limits::default(), None, |mux| {
                    let client = client(mux);
                    let name = client.agent_card().unwrap().name;
                    let asked = to(Some("agent:G/007"), "m-1", &text);
                    (name, reply_of(client.send_message(&asked).unwrap()))
                })
            })
        },
    )
    .unwrap();
    assert_eq!(name, "AI6 Liaison");
    assert_eq!(reply.joined_text(), format!("re: {text}"));
    assert_eq!(standin.bodies(), [text]);
    assert_ne!(streams, 0);
}

#[test]
fn a_role_reaches_the_agent_the_roster_selects_and_a_stream_follows_it_to_the_reply() {
    let world = World::new();
    let standin = StandIn::start(world.registry.clone(), "run-7", true);
    let items = world
        .over_link(&world.acme, |mux| {
            client(mux)
                .send_streaming_message(&to(Some("role:G/coordinator"), "m-2", "who coordinates?"))
                .unwrap()
                .collect::<Result<Vec<_>, _>>()
                .unwrap()
        })
        .unwrap();
    // The first Task says where the cable is when the stream opens: the stand-in may have had it,
    // or answered it, by then.
    assert!(
        matches!(&items[0], StreamResponse::Task(task) if matches!(task.status.state,
            TaskState::Submitted | TaskState::Working | TaskState::Completed)),
        "the stream opens on its Task: {items:?}"
    );
    // A reply given before the stream opened is already among the first Task's artifacts.
    let reply = Some("re: who coordinates?");
    assert!(
        items.iter().any(|item| match item {
            StreamResponse::ArtifactUpdate(update) =>
                update.artifact.parts[0].text.as_deref() == reply,
            StreamResponse::Task(task) => task.artifacts.iter().flatten().any(|artifact| {
                artifact.parts.first().and_then(|part| part.text.as_deref()) == reply
            }),
            _ => false,
        }),
        "the reply reaches the stream: {items:?}"
    );
    // A Task that had ended when the stream opened is all of the stream.
    let last = match items.last().unwrap() {
        StreamResponse::StatusUpdate(last) => &last.status,
        StreamResponse::Task(task) => &task.status,
        _ => panic!("the stream ends on its state: {items:?}"),
    };
    assert_eq!(last.state, TaskState::Completed);
    assert_eq!(standin.bodies(), ["who coordinates?"]);
}

#[test]
fn an_undelivered_message_is_withdrawn_and_a_delivered_one_cannot_be() {
    let world = World::new();
    let canceled = world
        .over_link(&world.acme, |mux| {
            let client = client(mux);
            let SendMessageResponse::Task(task) = client
                .send_message(&at_once(to(Some("agent:G/007"), "m-3", "never mind")))
                .unwrap()
            else {
                panic!("returnImmediately answers with the task");
            };
            assert_eq!(task.status.state, TaskState::Submitted);
            client
                .cancel_task(&CancelTaskRequest {
                    id: task.id.clone(),
                    ..CancelTaskRequest::default()
                })
                .unwrap()
        })
        .unwrap();
    assert_eq!(canceled.status.state, TaskState::Canceled);
    let cable = world.registry.get_cable(&canceled.id).unwrap().unwrap();
    assert_eq!(cable.recipients()[0].state(), CableState::Withdrawn);
    let late = StandIn::start(world.registry.clone(), "run-7", true);
    thread::sleep(Duration::from_millis(300));
    assert!(late.read().is_empty(), "a withdrawn Cable reaches nobody");

    let refused = world
        .over_link(&world.acme, |mux| {
            let client = client(mux);
            let reply = reply_of(
                client
                    .send_message(&to(Some("agent:G/007"), "m-4", "ping"))
                    .unwrap(),
            );
            refusal(client.cancel_task(&CancelTaskRequest {
                id: reply.task_id.unwrap(),
                ..CancelTaskRequest::default()
            }))
        })
        .unwrap();
    assert_eq!(refused, ErrorKind::TaskNotCancelable);
}

#[test]
fn an_addressee_member_that_is_not_text_names_nobody_and_the_metadata_a_reply_carries_is_fixed() {
    let world = World::new();
    let standin = StandIn::start(world.registry.clone(), "run-7", true);
    let (unnamed, numbered, task, reply) = world
        .over_link(&world.acme, |mux| {
            let client = client(mux);
            let mut message = Message::text(Role::User, "n-1", "hello");
            let mut metadata = serde_json::Map::new();
            metadata.insert("addressee".to_owned(), Value::from(5));
            message.metadata = Some(metadata);
            let unnamed = refusal(client.send_message(&to(None, "n-0", "hello")));
            let numbered = refusal(client.send_message(&SendMessageRequest::new(message)));
            let reply = reply_of(
                client
                    .send_message(&to(Some("agent:G/007"), "n-2", "status?"))
                    .unwrap(),
            );
            let task = client
                .get_task(&GetTaskRequest {
                    id: reply.task_id.clone().unwrap(),
                    ..GetTaskRequest::default()
                })
                .unwrap();
            (unnamed, numbered, task, reply)
        })
        .unwrap();
    assert_eq!(numbered, unnamed, "a number is no addressee");
    assert_eq!(
        serde_json::to_value(&reply.metadata).unwrap(),
        serde_json::json!({"from": "007"}),
        "{reply:?}"
    );
    assert_eq!(
        serde_json::to_value(&task.metadata).unwrap(),
        serde_json::json!({"addressee": "agent:G/007"}),
        "{task:?}"
    );
    drop(standin);
}

#[test]
fn an_unpaired_key_an_ungranted_peer_and_a_principal_without_cable_send_are_refused() {
    let world = World::new();
    let standin = StandIn::start(world.registry.clone(), "run-7", true);
    // Its own half of the proof may finish before the gateway refuses it; nothing works after.
    let stranger = world.over_link(&world.stranger, |mux| client(mux).agent_card());
    assert!(
        !matches!(stranger, Ok(Ok(_))),
        "a key nobody paired reaches nothing: {stranger:?}"
    );
    let not_granted = world
        .over_link(&world.mute, |mux| {
            client(mux).send_message(&to(Some("agent:G/007"), "m-5", "hello"))
        })
        .unwrap();
    assert!(
        matches!(not_granted, Err(ClientError::NotGranted(_))),
        "{not_granted:?}"
    );

    let (card, refused) = world
        .over_link(&world.rival, |mux| {
            let client = client(mux);
            (
                client.agent_card().unwrap(),
                refusal(client.send_message(&to(Some("agent:G/007"), "m-6", "hello"))),
            )
        })
        .unwrap();
    assert!(
        card.skills.is_empty(),
        "a principal without cable.send sees no addressee"
    );
    assert_eq!(refused, ErrorKind::PermissionDenied);

    let (unlisted, ungranted) = world
        .over_link(&world.acme, |mux| {
            let client = client(mux);
            (
                refusal(client.send_message(&to(Some("agent:G/008"), "m-7", "hello"))),
                refusal(client.send_message(&to(Some("agent:G/009"), "m-8", "hello"))),
            )
        })
        .unwrap();
    assert_eq!(
        unlisted,
        ErrorKind::PermissionDenied,
        "not among its addressees"
    );
    assert_eq!(
        ungranted,
        ErrorKind::PermissionDenied,
        "009 holds no receive grant"
    );
    thread::sleep(Duration::from_millis(200));
    assert!(standin.read().is_empty(), "nothing refused was sent");
    let refusals = world
        .registry
        .audit_records()
        .unwrap()
        .into_iter()
        .filter(|record| {
            record.action == "liaison.send_message" && record.target.ends_with("refused")
        })
        .count();
    assert_eq!(refusals, 3);
}

#[test]
fn a_peer_sees_only_its_own_tasks_and_one_message_id_is_one_cable() {
    let world = World::new();
    let task = world
        .over_link(&world.acme, |mux| {
            let client = client(mux);
            let request = at_once(to(Some("agent:G/007"), "m-9", "mine"));
            let (SendMessageResponse::Task(first), SendMessageResponse::Task(second)) = (
                client.send_message(&request).unwrap(),
                client.send_message(&request).unwrap(),
            ) else {
                panic!("tasks");
            };
            assert_eq!(first.id, second.id, "a resent message ID is the same Cable");
            let listed = client.list_tasks(&ListTasksRequest::default()).unwrap();
            assert_eq!(listed.tasks.len(), 1);
            assert_eq!(listed.next_page_token, "");
            first.id
        })
        .unwrap();
    let cables = std::fs::read_dir(world.registry_dir().join("cables"))
        .unwrap()
        .count();
    assert_eq!(cables, 1);
    let (listed, read) = world
        .over_link(&world.rival, |mux| {
            let client = client(mux);
            (
                client.list_tasks(&ListTasksRequest::default()).unwrap(),
                refusal(client.get_task(&GetTaskRequest {
                    id: task.clone(),
                    ..GetTaskRequest::default()
                })),
            )
        })
        .unwrap();
    assert!(listed.tasks.is_empty());
    assert_eq!(listed.total_size, 0);
    assert_eq!(
        read,
        ErrorKind::TaskNotFound,
        "another peer's task is not found"
    );
}

#[test]
fn a_follow_up_in_a_context_reaches_the_run_that_took_it_then_the_agent_s_next_run() {
    let world = World::new();
    let first = world.open_run("run-a");
    let a = StandIn::start(world.registry.clone(), "run-a", true);
    let context = world
        .over_link(&world.acme, |mux| {
            reply_of(
                client(mux)
                    .send_message(&to(Some("agent:G/007"), "f-1", "one"))
                    .unwrap(),
            )
            .context_id
            .unwrap()
        })
        .unwrap();
    world.open_run("run-b");
    let b = StandIn::start(world.registry.clone(), "run-b", true);
    let second = world
        .over_link(&world.acme, |mux| {
            reply_of(
                client(mux)
                    .send_message(&in_context(&context, "f-2", "two"))
                    .unwrap(),
            )
        })
        .unwrap();
    assert_eq!(second.context_id.as_deref(), Some(context.as_str()));
    assert_eq!(
        a.bodies(),
        ["one", "two"],
        "the follow-up goes to the Run of the thread"
    );
    assert!(
        b.bodies().is_empty(),
        "never to another open Run of the Agent"
    );

    // Run a ends; b was open before it did, c opens after: the thread goes to c.
    drop(a);
    world.end_run(&first);
    thread::sleep(Duration::from_millis(20));
    world.open_run("run-c");
    let c = StandIn::start(world.registry.clone(), "run-c", true);
    let third = world
        .over_link(&world.acme, |mux| {
            reply_of(
                client(mux)
                    .send_message(&in_context(&context, "f-3", "three"))
                    .unwrap(),
            )
        })
        .unwrap();
    assert_eq!(third.joined_text(), "re: three");
    assert_eq!(c.bodies(), ["three"]);
    assert!(
        b.bodies().is_empty(),
        "a Run open when the thread's ended is not its next"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn the_http_binding_carries_the_same_exchange_with_a_bearer_and_refuses_without_one() {
    let world = Arc::new(World::new());
    let _standin = StandIn::start(world.registry.clone(), "run-7", true);
    let token = |person: &str| {
        let registry = Arc::new(world.registry.clone());
        let person = person.to_owned();
        async move {
            crate::issue_access_token_record(
                registry,
                person,
                Duration::from_secs(600),
                ai6::TimeLimit::UNBOUNDED,
            )
            .await
            .ok()
            .unwrap()
            .token
        }
    };
    let (acme, someone) = (token("acme-bot").await, token("someone").await);
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}/v1/a2a", listener.local_addr().unwrap());
    let router = world.gateway.clone().router();
    tokio::spawn(async move {
        let _ = axum::serve(
            listener,
            router.into_make_service_with_connect_info::<SocketAddr>(),
        )
        .await;
    });
    let http = reqwest::Client::new();
    let send = json!({
        "jsonrpc": "2.0",
        "id": 7,
        "method": "SendMessage",
        "params": {"message": {
            "messageId": "http-1",
            "role": "ROLE_USER",
            "parts": [{"text": "over http"}],
            "metadata": {"addressee": "agent:G/007"}
        }}
    });
    let unsigned = http.post(&base).json(&send).send().await.unwrap();
    assert_eq!(unsigned.status(), reqwest::StatusCode::UNAUTHORIZED);
    let stranger = http
        .post(&base)
        .bearer_auth(&someone)
        .json(&send)
        .send()
        .await
        .unwrap();
    assert_eq!(
        stranger.status(),
        reqwest::StatusCode::FORBIDDEN,
        "no peer's principal"
    );

    let card: AgentCard = http
        .get(format!("{base}/.well-known/agent-card.json"))
        .bearer_auth(&acme)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(card.supported_interfaces[0].url, "https://localhost/v1/a2a");
    assert_eq!(card.supported_interfaces[0].protocol_binding, "JSONRPC");
    assert_eq!(card.skills[0].id, "agent:G/007");
    let raw: Value = http
        .get(format!("{base}/.well-known/agent-card.json"))
        .bearer_auth(&acme)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(
        raw["securitySchemes"],
        serde_json::json!({"bearer": {"httpAuthSecurityScheme": {"scheme": "Bearer"}}})
    );
    let answer: Value = http
        .post(&base)
        .bearer_auth(&acme)
        .json(&send)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(answer["id"], 7);
    assert_eq!(
        answer["result"]["message"]["parts"][0]["text"], "re: over http",
        "{answer}"
    );
    let task = answer["result"]["message"]["taskId"]
        .as_str()
        .unwrap()
        .to_owned();
    let cable = world.registry.get_cable(&task).unwrap().unwrap();
    assert_eq!(
        cable.sender_agent(),
        "a2a:acme",
        "the same peer as on its link"
    );
    assert_eq!(cable.peer(), Some("signed-in:person:acme-bot"));

    let streamed = http
        .post(&base)
        .bearer_auth(&acme)
        .json(&json!({
            "jsonrpc": "2.0",
            "id": 8,
            "method": "SendStreamingMessage",
            "params": {"message": {
                "messageId": "http-2",
                "role": "ROLE_USER",
                "parts": [{"text": "streamed"}],
                "metadata": {"addressee": "agent:G/007"}
            }}
        }))
        .send()
        .await
        .unwrap()
        .text()
        .await
        .unwrap();
    assert!(streamed.contains("re: streamed"), "{streamed}");
    assert!(streamed.contains("TASK_STATE_COMPLETED"), "{streamed}");
    assert_eq!(world.work_left(), Vec::<String>::new());
}

/// Unmodified A2A software reaches Liaison through coqui-a2a's loopback HTTP endpoint on a link.
#[tokio::test(flavor = "multi_thread")]
async fn the_coqui_a2a_loopback_endpoint_carries_a_message_and_its_reply() {
    use coqui_a2a::loopback::{Config, Hub, Loopback};

    let world = Arc::new(World::new());
    let _standin = StandIn::start(world.registry.clone(), "run-7", true);
    let hub = Hub::new();
    let token = "loopback-token-for-the-test";
    let endpoint = Loopback::start(
        Config::new("127.0.0.1:0".parse().unwrap())
            .unwrap()
            .with_token(token),
        hub.clone(),
    )
    .unwrap();
    let (linked, attached) = (world.clone(), hub.clone());
    let link = thread::spawn(move || linked.over_link(&linked.acme, |mux| attached.attach(mux)));
    let until = Instant::now() + WAIT;
    while !hub.is_up() {
        assert!(Instant::now() < until, "the link came up");
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    let base = format!("http://{}/", endpoint.local_addr());
    let http = reqwest::Client::new();
    let card: Value = http
        .get(format!("{base}.well-known/agent-card.json"))
        .bearer_auth(token)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(card["name"], "AI6 Liaison");
    let answer: Value = http
        .post(&base)
        .bearer_auth(token)
        .json(&json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": "SendMessage",
            "params": {"message": {
                "messageId": "loop-1",
                "role": "ROLE_USER",
                "parts": [{"text": "over the loopback"}],
                "metadata": {"addressee": "agent:G/007"}
            }}
        }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(
        answer["result"]["message"]["parts"][0]["text"], "re: over the loopback",
        "{answer}"
    );
    hub.close();
    link.join().unwrap().unwrap();
    drop(endpoint);
}

/// An A2A agent outside AI6, on a link of its own: it answers `echo: <text>`, and keeps what it
/// was sent.
#[derive(Clone, Default)]
struct Echo {
    got: Arc<Mutex<Vec<Message>>>,
    /// How long the agent takes to answer.
    pause: Duration,
}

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
        let text = request.message.joined_text();
        self.got.lock().unwrap().push(request.message);
        thread::sleep(self.pause);
        Ok(SendMessageResponse::Message(Message::text(
            Role::Agent,
            "echo-reply",
            format!("echo: {text}"),
        )))
    }
}

/// Serves `agent` on a loopback link to the one peer `client` names, as a peer that was not replaced
/// yet when `older`.
fn serve_peer(
    identity: Identity,
    client: &str,
    agent: Echo,
    stop: Arc<AtomicBool>,
    older: bool,
) -> (SocketAddr, JoinHandle<()>) {
    let clients = [client.to_owned()];
    serve_peer_for(identity, &clients, agent, stop, Arc::default(), older)
}

/// As [`serve_peer`] for each of `clients`, counting the links it takes in `accepted`.
fn serve_peer_for(
    identity: Identity,
    clients: &[String],
    agent: Echo,
    stop: Arc<AtomicBool>,
    accepted: Arc<AtomicUsize>,
    older: bool,
) -> (SocketAddr, JoinHandle<()>) {
    let mut limits = TransportLimits::default();
    limits.max_message = auth::MAX_PROOF_MESSAGE;
    let listener = Listener::builder("127.0.0.1:0".parse().unwrap(), ServerTls::Plain)
        .limits(limits)
        .frames(Frames::Binary)
        .build()
        .unwrap();
    let address = listener.local_addr().unwrap();
    let store = MemoryPeers::default();
    for client in clients {
        store
            .put(&PeerRecord::new(client.as_str()).granting(PROTOCOL))
            .unwrap();
    }
    let proof = Proof::builder(identity)
        .initiators(Trust::pinned(
            clients.iter().map(|client| client.parse().unwrap()),
        ))
        .build()
        .unwrap();
    let services = Server::new(agent).serving(Services::default());
    let thread = thread::spawn(move || {
        while !stop.load(Ordering::SeqCst) {
            let Ok(Some(pending)) = listener.next(Some(Duration::from_millis(50))) else {
                continue;
            };
            let Ok(channel) = pending.handshake() else {
                continue;
            };
            accepted.fetch_add(1, Ordering::SeqCst);
            let options = Options::default();
            if let Ok((peer, sealed)) = Proven::prove(
                older,
                Side::Answered,
                &proof,
                &channel,
                WAIT,
                proof.method().record_length(options.limits.max_message),
            ) {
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

#[test]
fn a_cable_to_a_peer_leaves_as_a2a_and_its_answer_comes_back_as_a_reply_cable() {
    leaves_as_a2a_and_comes_back(false);
}

#[test]
fn a_cable_to_an_older_peer_leaves_as_a2a_and_its_answer_comes_back_as_a_reply_cable() {
    leaves_as_a2a_and_comes_back(true);
}

fn leaves_as_a2a_and_comes_back(older: bool) {
    let keys = crate::controls::tests::CaseDir::new();
    let echo_key = identity(keys.path(), "echo");
    // The gateway's link key is made where World puts it; the peer pins it once it exists.
    let gateway_key_dir = crate::controls::tests::CaseDir::new();
    let gateway_key = identity(gateway_key_dir.path(), "gateway");
    let stop = Arc::new(AtomicBool::new(false));
    let echo = Echo::default();
    let (address, peer_thread) = serve_peer(
        echo_key.clone(),
        &gateway_key.peer_id().to_string(),
        echo.clone(),
        stop.clone(),
        older,
    );
    let world = World::with_peers(vec![LiaisonPeer {
        name: "echo".to_owned(),
        id: Some(echo_key.peer_id().to_string()),
        principal: "person:acme-bot".to_owned(),
        addressees: Vec::new(),
        a2a: true,
        url: Some(format!("ws://{address}/link").parse().unwrap()),
    }]);
    // World made a key of its own; this test's gateway proves with the one the peer pins.
    drop(world.listener);
    let world = World {
        listener: LinkListener::start(
            &world.gateway.liaison().unwrap(),
            "127.0.0.1:0".parse().unwrap(),
            None,
            &gateway_key_dir.path().join("gateway"),
        )
        .unwrap(),
        ..world
    };

    let (relay, principal) = station_relay(world.registry.clone(), "run-7");
    let to_peer = |name: &str, body: &str, key: &str| {
        relay.send(
            &principal,
            CableSendRequest::new(
                CableTarget::try_new(CableScope::Agent, Some(name.to_owned())).unwrap(),
                body.to_owned(),
                key.to_owned(),
            ),
        )
    };
    let sent = to_peer("a2a:echo/helper", "hello echo", "out-1").unwrap();
    let mut reply = None;
    wait_until("the peer's reply Cable", || {
        reply = relay
            .inbox(&principal, 50)
            .unwrap()
            .into_iter()
            .find(|delivery| delivery.reply_to.as_deref() == Some(sent.id()));
        reply.is_some()
    });
    let reply = reply.unwrap();
    assert_eq!(reply.body, "echo: hello echo");
    assert_eq!(reply.from_agent, "a2a:echo");
    assert_eq!(
        reply.peer.as_deref(),
        Some(echo_key.peer_id().to_string().as_str())
    );
    let got = echo.got.lock().unwrap().clone();
    assert_eq!(got.len(), 1);
    assert_eq!(got[0].joined_text(), "hello echo");
    let metadata = got[0].metadata.clone().unwrap();
    assert_eq!(metadata["addressee"], "helper");
    assert_eq!(metadata["from"], "agent:G/007");

    assert!(
        matches!(
            to_peer("a2a:stranger", "hello", "out-2"),
            Err(CableRelayError::Unavailable)
        ),
        "a peer no send grant names is refused"
    );
    // The outbound record follows the reply Cable, since it says whether one was made.
    wait_until("the outbound audit record", || {
        world
            .registry
            .audit_records()
            .unwrap()
            .iter()
            .any(|record| {
                record.action == "liaison.outbound"
                    && record.target.contains(sent.id())
                    && record.target.contains("answered")
            })
    });
    let audit = world.registry.audit_records().unwrap();
    for record in &audit {
        assert!(
            !record.target.contains("hello") && !record.target.contains("echo:"),
            "{record:?}"
        );
    }
    stop.store(true, Ordering::SeqCst);
    drop(world);
    peer_thread.join().unwrap();
}

#[test]
fn settings_read_peers_and_refuse_what_is_not_one() {
    let mut settings = ai6::bootstrap::LiaisonSettings::default();
    let mut peer = ai6::bootstrap::LiaisonPeerSettings::default();
    peer.id = Some("sha256:00".to_owned());
    peer.principal = Some("person:acme-bot".to_owned());
    peer.addressees = vec!["agent:G/007".to_owned(), "role:G/coordinator".to_owned()];
    peer.url = Some("wss://peer.example/link".to_owned());
    settings.peer.insert("acme".to_owned(), peer.clone());
    let config = LiaisonConfig::from_settings(&settings).unwrap();
    let acme = &config.peers["acme"];
    assert!(acme.a2a);
    assert_eq!(acme.addressees.len(), 2);
    for (field, value) in [
        ("principal", "acme-bot"),
        ("addressee", "agent:G"),
        ("url", "https://x"),
    ] {
        let mut wrong = peer.clone();
        match field {
            "principal" => wrong.principal = Some(value.to_owned()),
            "addressee" => wrong.addressees = vec![value.to_owned()],
            _ => wrong.url = Some(value.to_owned()),
        }
        let mut settings = ai6::bootstrap::LiaisonSettings::default();
        settings.peer.insert("acme".to_owned(), wrong);
        assert!(
            LiaisonConfig::from_settings(&settings).is_err(),
            "{field} {value}"
        );
    }
    let _ = Liaison::new;
}

/// The official A2A JavaScript SDK through both bindings (`sdk_check.mjs`). Ignored by default: it
/// needs Node in `AI6_TEST_NODE` and `@a2a-js/sdk` installed under `A2A_JS_SDK_DIR`, and fails
/// when asked for without them.
#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs Node and @a2a-js/sdk: AI6_TEST_NODE, A2A_JS_SDK_DIR"]
async fn the_official_a2a_javascript_sdk_completes_exchanges_on_both_bindings() {
    use coqui_a2a::loopback::{Config, Hub, Loopback};

    let node = std::env::var("AI6_TEST_NODE").expect("AI6_TEST_NODE names node");
    let sdk = std::env::var("A2A_JS_SDK_DIR").expect("A2A_JS_SDK_DIR holds @a2a-js/sdk");
    let world = Arc::new(World::new());
    let _standin = StandIn::start(world.registry.clone(), "run-7", true);
    let bearer = crate::issue_access_token_record(
        Arc::new(world.registry.clone()),
        "acme-bot".to_owned(),
        Duration::from_secs(600),
        ai6::TimeLimit::UNBOUNDED,
    )
    .await
    .ok()
    .unwrap()
    .token;
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let http = format!("http://{}/v1/a2a/", listener.local_addr().unwrap());
    let router = world.gateway.clone().router();
    tokio::spawn(async move {
        let _ = axum::serve(
            listener,
            router.into_make_service_with_connect_info::<SocketAddr>(),
        )
        .await;
    });
    let hub = Hub::new();
    let token = "loopback-token-for-the-sdk";
    let endpoint = Loopback::start(
        Config::new("127.0.0.1:0".parse().unwrap())
            .unwrap()
            .with_token(token),
        hub.clone(),
    )
    .unwrap();
    let (linked, attached) = (world.clone(), hub.clone());
    let link = thread::spawn(move || linked.over_link(&linked.acme, |mux| attached.attach(mux)));
    let until = Instant::now() + WAIT;
    while !hub.is_up() {
        assert!(Instant::now() < until, "the link came up");
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    let script = Path::new(env!("CARGO_MANIFEST_DIR")).join("src/liaison/sdk_check.mjs");
    let loopback = format!("http://{}/", endpoint.local_addr());
    let output = tokio::task::spawn_blocking(move || {
        std::process::Command::new(node)
            .arg(script)
            .env("A2A_JS_SDK_DIR", sdk)
            .env("LIAISON_LOOPBACK", loopback)
            .env("LIAISON_LOOPBACK_TOKEN", token)
            .env("LIAISON_HTTP", http)
            .env("LIAISON_BEARER", bearer)
            .env("LIAISON_ORIGIN", "https://localhost")
            .output()
    })
    .await
    .unwrap()
    .unwrap();
    let printed = String::from_utf8_lossy(&output.stdout);
    println!("{printed}{}", String::from_utf8_lossy(&output.stderr));
    hub.close();
    link.join().unwrap().unwrap();
    assert!(output.status.success(), "the SDK check failed:\n{printed}");
    assert_eq!(world.work_left(), Vec::<String>::new());
}

#[test]
fn the_relay_follows_the_cables_record_as_it_is_when_a_call_arrives() {
    let world = World::new();
    let liaison = world.gateway.liaison().unwrap();
    let body_bytes = |liaison: &Liaison| {
        let snapshot = liaison.snapshot().unwrap();
        liaison.relay(&snapshot, Vec::new()).unwrap().body_bytes()
    };
    assert!(body_bytes(&liaison).allows(101));

    let snapshot = world.provider.load("").unwrap();
    let mut settings = snapshot.settings.clone();
    settings.cables =
        CableConfig::from_text(ai6::bootstrap::format::Format::Toml, "body_bytes = 100\n").unwrap();
    world
        .provider
        .replace_all(snapshot.roster.clone(), settings);
    let limit = body_bytes(&liaison);
    assert!(limit.allows(100) && !limit.allows(101));
}

fn site_provider() -> Arc<MemoryProvider> {
    let mut operation = Operation::new("G");
    operation.roster = vec!["007".to_owned(), "008".to_owned(), "009".to_owned()];
    let mut coordinator = ai6::Agent::new("007");
    coordinator.roles = vec!["coordinator".to_owned()];
    let roster = Roster::builder()
        .operation(operation)
        .agent(coordinator)
        .agent(ai6::Agent::new("008"))
        .agent(ai6::Agent::new("009"))
        .build()
        .unwrap();
    let mut settings = ai6::Settings::default();
    settings.cables = cable_config();
    Arc::new(MemoryProvider::new(roster).settings(settings))
}

/// A peer that holds a link open to the gateway at `url`, which it pins as `server`, and serves
/// `agent` over it until the link ends.
fn hold_link(
    url: url::Url,
    server: String,
    identity: Identity,
    agent: Echo,
    up: Arc<AtomicBool>,
) -> JoinHandle<()> {
    thread::spawn(move || {
        let proof = Proof::builder(identity)
            .responders(Trust::pinned([server.parse().unwrap()]))
            .build()
            .unwrap();
        let Ok(channel) = Dialer::builder()
            .frames(Frames::Binary)
            .build()
            .unwrap()
            .dial(Kind::WebSocket, &url, WAIT)
        else {
            return;
        };
        let options = Options::default();
        let max_message = options.limits.max_message;
        let Ok(established) = prove_out(
            &proof,
            &channel,
            WAIT,
            proof.method().record_length(max_message),
        ) else {
            return;
        };
        let peer = established.peer.to_string();
        let sealed = Sealed::new(&channel, established.session);
        let store = MemoryPeers::default();
        store
            .put(&PeerRecord::new(server.as_str()).granting(PROTOCOL))
            .unwrap();
        up.store(true, Ordering::SeqCst);
        let services = Server::new(agent).serving(Services::default());
        let host = Host {
            store: &store,
            services: &services,
            events: &NoEvents,
        };
        link::serve(&sealed, Side::Dialed, options, None, &peer, &host);
        sealed.close();
        channel.close();
    })
}

/// Two gateways over one Registry that both pair peer `acme`, which a stand-in plays: it answers
/// on a listener of its own (counted in `accepted`) and, when it holds a link, over that link.
struct Site {
    a: Gateway,
    b: Gateway,
    liaison_a: Liaison,
    liaison_b: Liaison,
    listener_a: Option<LinkListener>,
    _listener_b: LinkListener,
    echo: Echo,
    accepted: Arc<AtomicUsize>,
    stop: Arc<AtomicBool>,
    peer_key: Identity,
    registry: Arc<dyn RegistryBackend>,
    _directory: crate::controls::tests::CaseDir,
    _peer: JoinHandle<()>,
}

/// A Cable sent to the peer.
struct Sent {
    relay: CableRelay,
    principal: CablePrincipal,
    id: String,
}

impl Site {
    fn new(pair: &crate::ha_tests::Pair, pause: Duration, poll: Duration) -> Self {
        let directory = crate::controls::tests::CaseDir::new();
        let peer_key = identity(directory.path(), "acme");
        let (key_a, key_b) = (
            identity(directory.path(), "gateway-a"),
            identity(directory.path(), "gateway-b"),
        );
        let echo = Echo {
            pause,
            ..Echo::default()
        };
        let (stop, accepted) = (
            Arc::new(AtomicBool::new(false)),
            Arc::new(AtomicUsize::new(0)),
        );
        let (address, peer) = serve_peer_for(
            peer_key.clone(),
            &[key_a.peer_id().to_string(), key_b.peer_id().to_string()],
            echo.clone(),
            stop.clone(),
            accepted.clone(),
            false,
        );
        pair.registry
            .check_in(
                STATION,
                serde_json::from_value(serde_json::json!({ "operations": ["G"] })).unwrap(),
            )
            .unwrap();
        let provider = site_provider();
        let config = || {
            let mut config = LiaisonConfig::default().peer(LiaisonPeer {
                name: "acme".to_owned(),
                id: Some(peer_key.peer_id().to_string()),
                principal: "person:acme-bot".to_owned(),
                addressees: ["agent:G/007"]
                    .iter()
                    .map(|addressee| addressee.parse::<Addressee>().unwrap())
                    .collect(),
                a2a: true,
                url: Some(format!("ws://{address}/link").parse().unwrap()),
            });
            config.poll = poll;
            config.recheck = Duration::from_millis(100);
            config
        };
        let at = |base: &Gateway, key: &str| {
            let gateway = base
                .clone()
                .access_providers(AccessProviders::new(
                    Arc::new(People),
                    Arc::new(People),
                    Arc::new(
                        access_from_text(
                            ai6::bootstrap::format::Format::Toml,
                            ROLES,
                            ai6::Limit::UNBOUNDED,
                        )
                        .unwrap(),
                    ),
                ))
                .roster(provider.clone())
                .liaison_config(config());
            let liaison = gateway.liaison().unwrap();
            let listener = LinkListener::start(
                &liaison,
                "127.0.0.1:0".parse().unwrap(),
                None,
                &directory.path().join(key),
            )
            .unwrap();
            (gateway, liaison, listener)
        };
        let (a, liaison_a, listener_a) = at(&pair.a.gateway, "gateway-a");
        let (b, liaison_b, listener_b) = at(&pair.b.gateway, "gateway-b");
        Self {
            a,
            b,
            liaison_a,
            liaison_b,
            listener_a: Some(listener_a),
            _listener_b: listener_b,
            echo,
            accepted,
            stop,
            peer_key,
            registry: pair.registry.clone(),
            _directory: directory,
            _peer: peer,
        }
    }

    /// Has the stand-in hold a link open to the first gateway; the flag says when it is up.
    fn link_at_a(&self) -> (JoinHandle<()>, Arc<AtomicBool>) {
        let up = Arc::new(AtomicBool::new(false));
        let listener = self.listener_a.as_ref().unwrap();
        let held = hold_link(
            format!("ws://{}/link", listener.local_addr())
                .parse()
                .unwrap(),
            listener.peer_id().to_owned(),
            self.peer_key.clone(),
            self.echo.clone(),
            up.clone(),
        );
        (held, up)
    }

    /// Sends one Cable to the peer from Agent 007.
    fn send(&self) -> Sent {
        let (relay, principal) = station_relay_on(self.registry.clone(), "run-ha");
        let id = relay
            .send(
                &principal,
                CableSendRequest::new(
                    CableTarget::try_new(CableScope::Agent, Some("a2a:acme".to_owned())).unwrap(),
                    "hello".to_owned(),
                    format!("ha-out-{}", uuid::Uuid::new_v4()),
                ),
            )
            .unwrap()
            .id()
            .to_owned();
        Sent {
            relay,
            principal,
            id,
        }
    }

    /// Whether the peer's reply Cable arrives within `seconds`.
    fn replied(&self, sent: &Sent, seconds: u64) -> bool {
        let until = Instant::now() + Duration::from_secs(seconds);
        while Instant::now() < until {
            if sent
                .relay
                .inbox(&sent.principal, 50)
                .unwrap()
                .into_iter()
                .any(|delivery| delivery.reply_to.as_deref() == Some(sent.id.as_str()))
            {
                return true;
            }
            thread::sleep(Duration::from_millis(20));
        }
        false
    }

    /// How many times the peer was sent a Cable.
    fn sent_to_peer(&self) -> usize {
        self.echo.got.lock().unwrap().len()
    }

    /// The text the Registry holds under the peer's `liaison-link` note, when there is one.
    fn note(&self) -> Option<String> {
        let relay = self.a.relay().unwrap();
        let name = relay.doc_name(super::LINK_FAMILY, &["acme"]).unwrap();
        relay.doc_get(super::LINK_FAMILY, &name).unwrap()
    }
}

impl Drop for Site {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
    }
}

const FAST: Duration = Duration::from_millis(50);

fn station_relay_on(registry: Arc<dyn RegistryBackend>, run: &str) -> (CableRelay, CablePrincipal) {
    let endpoint = CableEndpoint::try_new(
        "007".to_owned(),
        "G".to_owned(),
        None,
        STATION.to_owned(),
        Some(run.to_owned()),
        Some(format!("mission-{run}")),
    )
    .unwrap();
    let relay = CableRelay::new(
        registry,
        cable_config().policy().unwrap(),
        move || vec![endpoint.clone()],
        BTreeMap::new(),
    );
    let principal = CablePrincipal::try_new(
        "007".to_owned(),
        "G".to_owned(),
        None,
        STATION.to_owned(),
        Some(run.to_owned()),
        Some(format!("mission-{run}")),
    )
    .unwrap();
    (relay, principal)
}

/// A document of `family` for `parts`, planted as the Registry's writer with the gateways' key.
fn plant(
    relay: &Arc<crate::relay::Relay>,
    family: &str,
    parts: &[&str],
    text: String,
) -> std::io::Result<()> {
    let name = relay.doc_name(family, parts).unwrap();
    relay
        .doc_update(family, &name, &mut |_| {
            Ok(ai6::directorates::registry::factors::FactorChange::Put(
                text.clone(),
            ))
        })
        .map_err(std::io::Error::other)
}

#[tokio::test(flavor = "multi_thread")]
async fn ha_liaison_a_cable_for_a_peer_linked_at_one_gateway_reaches_it_once_while_the_others_dialer_runs()
 {
    for pair in crate::ha_tests::pairs(crate::ha_tests::test_limits()).await {
        let name = format!("{:?}", pair.backing);
        // The peer is slow to answer, so the other gateway lists the Cable while this one carries it.
        let mut site = Site::new(&pair, Duration::from_millis(600), FAST);
        let (_held, up) = site.link_at_a();
        wait_until("the stand-in's link", || up.load(Ordering::SeqCst));
        wait_until("the note of the peer's link", || site.note().is_some());
        let first = site.send();
        assert!(site.replied(&first, 20), "{name}: the first reply");
        thread::sleep(Duration::from_secs(1));
        assert_eq!(
            site.sent_to_peer(),
            1,
            "{name}: the peer was sent the Cable once"
        );
        assert_eq!(
            site.accepted.load(Ordering::SeqCst),
            0,
            "{name}: the dialer of the other gateway left the peer to its link"
        );
        assert!(
            site.b
                .relay()
                .unwrap()
                .is_up(site.a.relay().unwrap().instance()),
            "{name}: B sees A up"
        );
        // The control: the link ends, its note goes, and the other gateway dials and delivers.
        drop(site.listener_a.take());
        wait_until("the note of the ended link to go", || site.note().is_none());
        let second = site.send();
        assert!(site.replied(&second, 60), "{name}: the second reply");
        assert_eq!(site.sent_to_peer(), 2, "{name}: and delivered once more");
        assert!(
            site.accepted.load(Ordering::SeqCst) >= 1,
            "{name}: by dialing"
        );
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn ha_liaison_two_dialers_reaching_for_one_cable_carry_it_once() {
    for pair in crate::ha_tests::pairs(crate::ha_tests::test_limits()).await {
        let name = format!("{:?}", pair.backing);
        // The peer is slow to answer, so both gateways have listed the Cable before either has
        // answered it.
        let site = Site::new(&pair, Duration::from_millis(600), FAST);
        let sent = site.send();
        assert!(site.replied(&sent, 60), "{name}");
        thread::sleep(Duration::from_secs(1));
        assert_eq!(
            site.sent_to_peer(),
            1,
            "{name}: the peer was sent the Cable once"
        );
        assert_eq!(
            site.accepted.load(Ordering::SeqCst),
            2,
            "{name}: both gateways dialed, and one of them lost the claim"
        );
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn ha_liaison_nothing_is_carried_while_the_registry_cannot_be_written_and_the_cable_once_it_can()
 {
    for pair in crate::ha_tests::pairs(crate::ha_tests::test_limits()).await {
        let name = format!("{:?}", pair.backing);
        let site = Site::new(&pair, Duration::ZERO, FAST);
        for relay in [site.a.relay().unwrap(), site.b.relay().unwrap()] {
            relay.writes_fail.store(true, Ordering::SeqCst);
        }
        let sent = site.send();
        assert!(!site.replied(&sent, 2), "{name}: nothing was carried");
        assert_eq!(site.sent_to_peer(), 0, "{name}");
        for relay in [site.a.relay().unwrap(), site.b.relay().unwrap()] {
            relay.writes_fail.store(false, Ordering::SeqCst);
        }
        assert!(site.replied(&sent, 60), "{name}: carried once it can");
        thread::sleep(Duration::from_secs(1));
        assert_eq!(site.sent_to_peer(), 1, "{name}: once");
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn ha_liaison_a_claim_of_a_gateway_that_is_gone_does_not_hold_the_cable() {
    for pair in crate::ha_tests::pairs(crate::ha_tests::test_limits()).await {
        let name = format!("{:?}", pair.backing);
        // The dialers look once a second, so the claim is planted before either looks.
        let site = Site::new(&pair, Duration::ZERO, Duration::from_secs(1));
        let sent = site.send();
        let relay = site.a.relay().unwrap();
        let far = relay.store_now().unwrap() + 3_600.0;
        let key = crate::run_share::digest(&format!("{}|acme", sent.id));
        relay
            .doc_update(super::CARRY_FAMILY, &key, &mut |_| {
                Ok(ai6::directorates::registry::factors::FactorChange::Put(
                    format!(r#"{{"gateway":"a-gateway-that-died","expires":{far}}}"#),
                ))
            })
            .unwrap();
        assert!(
            site.replied(&sent, 60),
            "{name}: the Cable was carried although a dead gateway claimed it"
        );
        thread::sleep(Duration::from_secs(1));
        assert_eq!(site.sent_to_peer(), 1, "{name}: once");
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn ha_liaison_a_claim_of_a_gateway_that_is_up_holds_the_cable_from_one_that_read_no_presence()
{
    for pair in crate::ha_tests::pairs(crate::ha_tests::test_limits()).await {
        let name = format!("{:?}", pair.backing);
        let site = Site::new(&pair, Duration::ZERO, Duration::from_secs(1));
        // A has read nothing of B, which is up and holds the claim.
        site.a.relay().unwrap().forget_presence_for_test();
        let sent = site.send();
        let relay = site.b.relay().unwrap();
        let far = relay.store_now().unwrap() + 3_600.0;
        let key = crate::run_share::digest(&format!("{}|acme", sent.id));
        let holder = relay.instance();
        relay
            .doc_update(super::CARRY_FAMILY, &key, &mut |_| {
                Ok(ai6::directorates::registry::factors::FactorChange::Put(
                    format!(r#"{{"gateway":"{holder}","expires":{far}}}"#),
                ))
            })
            .unwrap();
        assert!(
            !site.replied(&sent, 3),
            "{name}: a gateway that is up holds its claim"
        );
        assert_eq!(site.sent_to_peer(), 0, "{name}: nothing was carried");
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn ha_liaison_an_answer_that_could_not_be_written_is_written_again_and_the_cable_is_not_sent_again()
 {
    for pair in crate::ha_tests::pairs(crate::ha_tests::test_limits()).await {
        let name = format!("{:?}", pair.backing);
        let site = Site::new(&pair, Duration::ZERO, FAST);
        for liaison in [&site.liaison_a, &site.liaison_b] {
            liaison.inner.answer_fails.store(1, Ordering::SeqCst);
        }
        let sent = site.send();
        assert!(site.replied(&sent, 60), "{name}: the reply arrived");
        thread::sleep(Duration::from_secs(1));
        assert_eq!(
            site.sent_to_peer(),
            1,
            "{name}: the peer was sent the Cable once"
        );
    }
}

/// A pair over files whose gateways run by the cases' limits as `change` leaves them.
async fn file_pair(change: impl FnOnce(&mut ai6::UnexLimits)) -> crate::ha_tests::Pair {
    let mut limits = crate::ha_tests::test_limits();
    change(&mut limits);
    crate::ha_tests::pair(crate::ha_tests::Backing::File, limits)
        .await
        .unwrap()
}

#[tokio::test(flavor = "multi_thread")]
async fn ha_liaison_an_answer_is_written_again_as_often_as_the_setting_says() {
    for (tries, replied) in [(1, false), (3, true)] {
        let pair = file_pair(|limits| limits.liaison.answer_tries = tries).await;
        let site = Site::new(&pair, Duration::ZERO, FAST);
        for liaison in [&site.liaison_a, &site.liaison_b] {
            liaison.inner.answer_fails.store(3, Ordering::SeqCst);
        }
        let sent = site.send();
        assert_eq!(site.replied(&sent, if replied { 60 } else { 4 }), replied);
        assert_eq!(site.sent_to_peer(), 1, "{tries}: the peer was sent it once");
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn ha_liaison_what_a_gone_gateway_claimed_is_taken_only_within_the_tries_set() {
    let pair = file_pair(|limits| limits.relay.holder_tries = 1).await;
    let site = Site::new(&pair, Duration::ZERO, Duration::from_secs(1));
    let sent = site.send();
    let relay = site.a.relay().unwrap();
    let far = relay.store_now().unwrap() + 3_600.0;
    let key = crate::run_share::digest(&format!("{}|acme", sent.id));
    relay
        .doc_update(super::CARRY_FAMILY, &key, &mut |_| {
            Ok(ai6::directorates::registry::factors::FactorChange::Put(
                format!(r#"{{"gateway":"a-gateway-that-died","expires":{far}}}"#),
            ))
        })
        .unwrap();
    assert!(
        !site.replied(&sent, 4),
        "the one try learns the gateway is gone and takes nothing"
    );
    assert_eq!(site.sent_to_peer(), 0);
    // The setting is read at each claim: with a second try the Cable goes.
    for gateway in [&site.a, &site.b] {
        let mut limits = gateway.config.unex().as_ref().clone();
        limits.relay.holder_tries = 2;
        gateway.config.set_unex_limits(limits);
    }
    assert!(site.replied(&sent, 60));
}

#[tokio::test(flavor = "multi_thread")]
async fn ha_liaison_a_gateway_that_cannot_list_the_cables_does_not_hold_the_others_off() {
    for pair in crate::ha_tests::pairs(crate::ha_tests::test_limits()).await {
        let name = format!("{:?}", pair.backing);
        let site = Site::new(&pair, Duration::ZERO, FAST);
        site.liaison_a
            .inner
            .listing_fails
            .store(true, Ordering::SeqCst);
        let (_held, up) = site.link_at_a();
        wait_until("the stand-in's link", || up.load(Ordering::SeqCst));
        thread::sleep(Duration::from_millis(300));
        assert!(site.note().is_none(), "{name}: no note after no listing");
        let sent = site.send();
        assert!(site.replied(&sent, 60), "{name}: the other gateway dialed");
        assert_eq!(site.sent_to_peer(), 1, "{name}");
        assert!(site.accepted.load(Ordering::SeqCst) >= 1, "{name}");
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn ha_liaison_a_cable_the_linked_gateway_leaves_unclaimed_is_dialed_for_after_a_bound() {
    for pair in crate::ha_tests::pairs(crate::ha_tests::test_limits()).await {
        let name = format!("{:?}", pair.backing);
        let site = Site::new(&pair, Duration::ZERO, FAST);
        // A lists without error and finds nothing (other grants, say), and says so in its note.
        site.liaison_a
            .inner
            .listing_empty
            .store(true, Ordering::SeqCst);
        let (_held, up) = site.link_at_a();
        wait_until("the stand-in's link", || up.load(Ordering::SeqCst));
        wait_until("the note of the peer's link", || site.note().is_some());
        let started = Instant::now();
        let sent = site.send();
        assert!(site.replied(&sent, 90), "{name}: delivered after all");
        // Twice the presence_ttl of the cases, less a poll's slack.
        assert!(
            started.elapsed() >= pair.limits.relay.presence_ttl.0 * 2 - Duration::from_secs(1),
            "{name}: not before the bound: {:?}",
            started.elapsed()
        );
        assert_eq!(site.sent_to_peer(), 1, "{name}");
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn ha_liaison_a_note_of_a_gateway_that_is_gone_leaves_the_peer_to_the_dialer() {
    for pair in crate::ha_tests::pairs(crate::ha_tests::test_limits()).await {
        let name = format!("{:?}", pair.backing);
        let site = Site::new(&pair, Duration::ZERO, FAST);
        let relay = site.a.relay().unwrap();
        let far = relay.store_now().unwrap() + 3_600.0;
        plant(
            relay,
            super::LINK_FAMILY,
            &["acme"],
            format!(r#"{{"gateway":"a-gateway-that-died","listed_at":0,"expires":{far}}}"#),
        )
        .unwrap();
        let sent = site.send();
        assert!(site.replied(&sent, 60), "{name}");
        assert_eq!(site.sent_to_peer(), 1, "{name}");
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn ha_liaison_a_gateway_with_another_relay_key_carries_nothing_and_the_cable_goes_once() {
    for pair in crate::ha_tests::pairs_keyed(crate::ha_tests::test_limits(), 9).await {
        let name = format!("{:?}", pair.backing);
        // The first gateway to look writes the check; the other is the one at fault.
        let odd = if pair.a.relay().check_key().is_ok() {
            assert!(pair.b.relay().check_key().is_err(), "{name}");
            &pair.b
        } else {
            &pair.a
        };
        let site = Site::new(&pair, Duration::from_millis(300), FAST);
        let sent = site.send();
        assert!(site.replied(&sent, 60), "{name}");
        thread::sleep(Duration::from_secs(1));
        assert_eq!(site.sent_to_peer(), 1, "{name}: once");
        assert!(odd.relay().key_fault().is_some(), "{name}");
    }
}

#[test]
fn a_page_of_a_peers_tasks_follows_the_liaison_page_and_max_page_settings() {
    let mut unex = ai6::UnexLimits::default();
    unex.liaison.page = ai6::Limit::at(2);
    unex.liaison.max_page = ai6::Limit::at(3);
    let world = World::with_limits(Vec::new(), unex);
    world
        .over_link(&world.acme, |mux| {
            let client = client(mux);
            for n in 1..=5 {
                let request = at_once(to(Some("agent:G/007"), &format!("m-{n}"), "mine"));
                client.send_message(&request).unwrap();
            }
            let plain = client.list_tasks(&ListTasksRequest::default()).unwrap();
            assert_eq!(plain.tasks.len(), 2, "the page the request did not name");
            assert_ne!(plain.next_page_token, "");
            let asked = ListTasksRequest {
                page_size: Some(50),
                ..ListTasksRequest::default()
            };
            let wide = client.list_tasks(&asked).unwrap();
            assert_eq!(wide.tasks.len(), 3, "no page is longer than max_page");
            assert_eq!(wide.total_size, 5);
        })
        .unwrap();
}
