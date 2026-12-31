//! The link a Station holds to the gateway: enrolment, proof, what a Station publishes on it and
//! what the gateway orders on it.

use std::sync::mpsc;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use ai6::wire::RunRegistration;
use ai6::wire::link::{
    DIPTEL, Done, Enrolment, Handed, Hello, LinkDocument, ORDERS, Offer, Order, Publish, Reply,
    Transport, Welcome, decode, encode,
};
use ai6_diptel::station::{ControlReport, LifecycleReport};
use ai6_diptel::{
    ControlId, FrameReceiver, IncomingFrame, MissionControl, MissionId, OperationId, RunId,
    TerminalData, TerminalDirection, terminal_frames,
};
use cabuya::auth::{self, Identity, Method, Proof, Trust};
use cabuya::link::{self, Host, Options, Services};
use cabuya::mux::{LinkState, Mux, Side};
use cabuya::peers::{NoEvents, PeerRecord, PeerStore};
use coqui_peer::PeerId;
use coqui_transport_web::websocket::{Channel, Dialer, Frames};
use coqui_transport_web::{Channel as _, Dialer as _, Kind, Limits as TransportLimits};
use reqwest::StatusCode;
use serde_json::json;
use std::sync::atomic::{AtomicBool, Ordering};

use ai6::directorates::registry::backend::{AuditStore, StationLinkStore};
use ai6::directorates::registry::factors::FactorStore as _;

use crate::controls::tests::{
    ROLES, Restarted, STATION_TOKEN, Served, ask, restarted_configured, served_configured,
};
use crate::older_links::{self, Proven};
use crate::{AttachGrant, AttachMode, Gateway};

const WAIT: Duration = Duration::from_secs(10);

/// A gateway with a link key, served over the Registry the controls tests use, and a handle to it.
struct Rig {
    served: Served,
    gateway: Gateway,
    /// The link key file the gateway opened; gateways of one site share it.
    key: std::path::PathBuf,
    _directory: crate::controls::tests::CaseDir,
}

async fn rig() -> Rig {
    rig_with(ROLES, |gateway| gateway).await
}

/// As [`rig`], under `roles`, with `tune` applied to the gateway before its link key is opened.
async fn rig_with(roles: &str, tune: impl FnOnce(Gateway) -> Gateway + Send + 'static) -> Rig {
    let directory = crate::controls::tests::CaseDir::new();
    let key = directory.path().join("link-key");
    let kept: Arc<Mutex<Option<Gateway>>> = Arc::default();
    let keep = Arc::clone(&kept);
    let opens = key.clone();
    let served = served_configured(roles, None, None, move |gateway| {
        let gateway = tune(gateway).browser_links(&opens, false).unwrap();
        *keep.lock().unwrap() = Some(gateway.clone());
        gateway
    })
    .await;
    let gateway = kept.lock().unwrap().take().unwrap();
    Rig {
        served,
        gateway,
        key,
        _directory: directory,
    }
}

/// A second gateway on the Registry and the link key of `rig`, as another process of one site.
async fn second_gateway(rig: &Rig) -> Restarted {
    second_gateway_with(rig, |gateway| gateway).await
}

/// As [`second_gateway`], with `tune` applied to it before its link key is opened.
async fn second_gateway_with(rig: &Rig, tune: impl FnOnce(Gateway) -> Gateway) -> Restarted {
    let key = rig.key.clone();
    restarted_configured(&rig.served, ai6::UnexLimits::default(), move |gateway| {
        tune(gateway).browser_links(&key, false).unwrap()
    })
    .await
}

pub(crate) fn identity() -> Identity {
    Identity::generate(Method::Noise).unwrap()
}

/// Enrols `identity` as the link key of `station`, as the Station does before it dials.
async fn enrol(base: &str, station: &str, identity: &Identity) -> reqwest::Response {
    reqwest::Client::new()
        .post(format!("{base}/v1/station/link"))
        .bearer_auth(STATION_TOKEN)
        .json(&Enrolment {
            station: station.to_owned(),
            peer: identity.peer_id().to_string(),
        })
        .send()
        .await
        .unwrap()
}

pub(crate) async fn offer(base: &str, station: &str, identity: &Identity) -> Offer {
    let response = enrol(base, station, identity).await;
    assert_eq!(response.status(), StatusCode::OK);
    response.json().await.unwrap()
}

/// What a Station grants the gateway: `orders/1`.
struct Grants(String);

impl PeerStore for Grants {
    fn get(&self, peer: &str) -> Result<Option<PeerRecord>, cabuya::Error> {
        Ok((peer == self.0).then(|| PeerRecord::new(peer).granting(ORDERS)))
    }

    fn put(&self, _: &PeerRecord) -> Result<(), cabuya::Error> {
        Ok(())
    }

    fn remove(&self, _: &str) -> Result<(), cabuya::Error> {
        Ok(())
    }
}

/// Dials the link as `station`, proving `identity`, and runs `body` once the gateway welcomes it;
/// `None` when it did not.
pub(crate) fn connect<R>(
    base: &str,
    offer: &Offer,
    identity: &Identity,
    station: &str,
    body: impl FnOnce(&Proven<'_, Channel>) -> R,
) -> Option<R> {
    connect_as(false, base, offer, identity, station, body)
}

/// As [`connect`], as a Station that was not replaced yet when `older`.
fn connect_as<R>(
    older: bool,
    base: &str,
    offer: &Offer,
    identity: &Identity,
    station: &str,
    body: impl FnOnce(&Proven<'_, Channel>) -> R,
) -> Option<R> {
    let url = format!("{}/{}", base.replacen("http", "ws", 1), offer.path);
    let mut transport = TransportLimits::default();
    transport.max_message = auth::MAX_PROOF_MESSAGE;
    let mut dialer = Dialer::builder()
        .limits(transport)
        .frames(Frames::Binary)
        .build()
        .unwrap();
    let channel = dialer
        .dial(Kind::WebSocket, &url.parse().unwrap(), WAIT)
        .unwrap();
    let result = welcomed(older, &channel, offer, identity, station, body);
    channel.close();
    result
}

/// Proves `identity` on `channel`, names `station` and runs `body` once the gateway welcomes it;
/// `None` when it did not.
fn welcomed<C: coqui_transport_web::Channel, R>(
    older: bool,
    channel: &C,
    offer: &Offer,
    identity: &Identity,
    station: &str,
    body: impl FnOnce(&Proven<'_, C>) -> R,
) -> Option<R> {
    let gateway: PeerId = offer.peer.parse().unwrap();
    let proof = Proof::builder(identity.clone())
        .responders(Trust::pinned([gateway]))
        .build()
        .unwrap();
    let (_, sealed) = Proven::prove(
        older,
        Side::Dialed,
        &proof,
        channel,
        WAIT,
        proof.method().record_length(offer.max_message),
    )
    .unwrap();
    sealed
        .send(
            &encode(&Hello {
                station: station.to_owned(),
                fresh: true,
            })
            .unwrap(),
        )
        .unwrap();
    let welcomed = matches!(
        sealed.receive(Some(WAIT)),
        Ok(Some(bytes)) if decode::<Welcome>(&bytes).is_some()
    );
    let result = welcomed.then(|| body(&sealed));
    sealed.close();
    result
}

/// Serves the link as a Station until `stop`, with `script` for the gateway's orders, and runs
/// `opener` beside it.
fn serve<C: coqui_transport_web::Channel>(
    sealed: &C,
    offer: &Offer,
    script: Script,
    opener: impl FnOnce(&Mux<'_, C>) + Send,
) {
    let services =
        Services::default().with(ORDERS, Box::new(move |stream, _| script.answer(stream)));
    let store = Grants(offer.peer.clone());
    let host = Host {
        store: &store,
        services: &services,
        events: &NoEvents,
    };
    let mut options = Options::default();
    options.limits.max_message = offer.max_message;
    options.recheck = Duration::from_millis(50);
    // The Station leaves when its opener is done: closing the channel ends the link.
    link::serve_with(
        sealed,
        Side::Dialed,
        options,
        None,
        &offer.peer,
        &host,
        |mux| {
            opener(mux);
            sealed.close();
        },
    );
}

/// A Station that records each order and answers it as a Station that did it.
struct Script {
    orders: mpsc::Sender<(Order, Vec<u8>)>,
}

impl Script {
    /// Answers each order of one `orders/1` stream.
    fn answer(&self, stream: &dyn cabuya::mux::LinkStream) {
        while let Ok(Some(message)) = stream.receive(None) {
            let Some(Handed { order, frame }) = decode(&message) else {
                break;
            };
            let done = match &order {
                Order::Control => Done::Control(ControlReport::new(
                    "worker",
                    "applied",
                    Some("abandoned".to_owned()),
                    None,
                )),
                Order::Input { .. } => Done::Input { taken: true },
                Order::LoginMoved(_) => Done::LoginMoved,
            };
            self.orders.send((order, frame.0)).unwrap();
            if stream.send(&encode(&done).unwrap()).is_err() {
                break;
            }
        }
        stream.close();
    }
}

/// One request on the `diptel/1` stream and its answer.
fn publish<C: coqui_transport_web::Channel>(stream: &C, request: &Publish) -> Reply {
    stream.send(&encode(request).unwrap()).unwrap();
    decode(&stream.receive(Some(WAIT)).unwrap().unwrap()).unwrap()
}

/// A terminal event of `run` that carries `frame`.
fn terminal(run: &str, sequence: u64, frame: &[u8]) -> Publish {
    Publish::Terminal {
        run_id: run.to_owned(),
        sequence,
        frame: guatiao::Bytes(frame.to_vec()),
    }
}

async fn control_status(rig: &Rig, id: &str) -> String {
    let status: serde_json::Value = reqwest::Client::new()
        .get(format!(
            "{}/v1/user/operations/G/missions/mission-g/actions/{id}",
            rig.served.base
        ))
        .bearer_auth(&rig.served.viewer)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    status["status"].as_str().unwrap().to_owned()
}

/// Holds a Station's link open until `stop`, or until the link ends.
fn hold<C: coqui_transport_web::Channel>(mux: &Mux<'_, C>, stop: &AtomicBool) {
    while !stop.load(Ordering::SeqCst) && matches!(mux.link_state(), LinkState::Up) {
        std::thread::sleep(Duration::from_millis(20));
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_station_on_the_link_publishes_a_run_and_takes_a_control() {
    publishes_a_run_and_takes_a_control(false).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn an_older_station_on_the_link_publishes_a_run_and_takes_a_control() {
    publishes_a_run_and_takes_a_control(true).await;
}

/// What a Station publishes on `mux`, and what the gateway answers to each.
fn publish_a_run<'c, C: coqui_transport_web::Channel>(
    mux: &Mux<'c, C>,
) -> cabuya::mux::Stream<'c, C> {
    let stream = mux.open(DIPTEL).unwrap();
    let registered = publish(
        &stream,
        &Publish::Register(RunRegistration {
            operation_id: "G".to_owned(),
            mission_id: "mission-g".to_owned(),
            run_id: "run-linked".to_owned(),
            mission: None,
            station: None,
        }),
    );
    assert_eq!(registered.status, 201);
    assert_eq!(registered.registered.unwrap().next_sequence, 1);
    let output = |sequence, frame: &[u8]| terminal("run-linked", sequence, frame);
    // Longer than one frame of the link, so it crosses in parts.
    let long = b"a long line of output ".repeat(5_000);
    assert_eq!(publish(&stream, &output(1, &long)).status, 202);
    let sized = |run: &str, columns| Publish::Size {
        run_id: run.to_owned(),
        columns,
        rows: 30,
    };
    assert_eq!(publish(&stream, &sized("run-linked", 100)).status, 202);
    assert_eq!(publish(&stream, &sized("run-linked", 0)).status, 400);
    assert_eq!(publish(&stream, &sized("run-nobody", 100)).status, 404);
    let state = Publish::Lifecycle {
        run_id: "run-linked".to_owned(),
        sequence: 2,
        report: LifecycleReport::new("G", "mission-g", "working", None),
    };
    assert_eq!(publish(&stream, &state).status, 202);
    // Sent again, an event the gateway holds is a conflict, as over HTTP.
    assert_eq!(publish(&stream, &output(3, b"third")).status, 202);
    assert_eq!(publish(&stream, &output(3, b"third")).status, 409);
    let unknown = terminal("run-nobody", 1, b"x");
    assert_eq!(publish(&stream, &unknown).status, 404);
    stream
}

async fn publishes_a_run_and_takes_a_control(older: bool) {
    let rig = rig().await;
    let station = identity();
    let base = rig.served.base.clone();
    let offer = offer(&base, "worker", &station).await;
    let (orders, taken) = mpsc::channel();
    let (published, published_at) = tokio::sync::oneshot::channel();
    let stop = Arc::new(AtomicBool::new(false));
    let linked = {
        let (stop, offer) = (Arc::clone(&stop), offer.clone());
        tokio::task::spawn_blocking(move || {
            connect_as(older, &base, &offer, &station, "worker", |sealed| {
                let script = Script { orders };
                if older {
                    let ((), streams) = older_links::older(sealed, Side::Dialed, |near| {
                        serve(near, &offer, script, |mux| {
                            let _stream = publish_a_run(mux);
                            let _ = published.send(());
                            hold(mux, &stop);
                        });
                    });
                    // The stream the Station publishes on, and the one it is given orders on.
                    assert_eq!(streams, 2);
                } else {
                    serve(sealed, &offer, script, |mux| {
                        let _stream = publish_a_run(mux);
                        let _ = published.send(());
                        hold(mux, &stop);
                    });
                }
            })
        })
    };
    tokio::time::timeout(WAIT, published_at)
        .await
        .expect("the Station published on the link")
        .unwrap();

    // A control the gateway holds for the Station reaches it on the link, and what the Station
    // answers is the control's outcome.
    let asked = ask(
        &rig.served,
        &rig.served.operator,
        "G",
        "mission-g",
        json!({"action": "cancel", "idempotency_key": "cancel-linked"}),
    )
    .await;
    assert_eq!(asked.status(), StatusCode::ACCEPTED);
    let queued: serde_json::Value = asked.json().await.unwrap();
    let control_id = queued["control_id"].as_str().unwrap().to_owned();
    let (order, frame_bytes) =
        tokio::task::spawn_blocking(move || taken.recv_timeout(WAIT).unwrap())
            .await
            .unwrap();
    assert_eq!(order, Order::Control);
    let mut receiver = FrameReceiver::new();
    let template = MissionControl::new(
        ControlId::new("schema").unwrap(),
        OperationId::new("schema").unwrap(),
        MissionId::new("schema").unwrap(),
        ai6_diptel::ControlAction::Cancel,
    );
    receiver
        .accept(&ai6_diptel::control_frames(&template).unwrap().0)
        .unwrap();
    match receiver.accept(&frame_bytes).unwrap() {
        Some(IncomingFrame::Control(control)) => {
            assert_eq!(control.control_id().as_str(), control_id);
        }
        other => panic!("expected the control, got {other:?}"),
    }
    let mut state = String::new();
    for _ in 0..100 {
        state = control_status(&rig, &control_id).await;
        if state == "applied" {
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    assert_eq!(state, "applied", "the outcome the Station answered with");

    stop.store(true, Ordering::SeqCst);
    assert!(linked.await.unwrap().is_some());
}

#[tokio::test(flavor = "multi_thread")]
async fn terminal_input_reaches_the_station_on_the_link() {
    let rig = rig().await;
    let station = identity();
    let base = rig.served.base.clone();
    let offer = offer(&base, "worker", &station).await;
    let (orders, taken) = mpsc::channel();
    let stop = Arc::new(AtomicBool::new(false));
    let linked = {
        let (stop, offer) = (Arc::clone(&stop), offer.clone());
        tokio::task::spawn_blocking(move || {
            connect(&base, &offer, &station, "worker", |sealed| {
                let watching = Arc::clone(&stop);
                serve(sealed, &offer, Script { orders }, |mux| {
                    hold(mux, &watching)
                });
            })
        })
    };
    // The Run is its Station's, and a person attached to it with the write lease types.
    register_for(&rig, "run-g", "worker").await;
    let run = RunId::new("run-g").unwrap();
    let token = rig
        .gateway
        .issue_attach_token(
            STATION_TOKEN,
            AttachGrant {
                operation_id: OperationId::new("G").unwrap(),
                mission_id: MissionId::new("mission-g").unwrap(),
                run_id: run.clone(),
                mode: AttachMode::Write,
            },
        )
        .await
        .unwrap();
    let ticket = rig.gateway.exchange_attach_token(&token).await.unwrap();
    let writer = rig.gateway.attach(&run, &ticket, 0).await.unwrap();
    let typed =
        TerminalData::new(run.clone(), 1, TerminalDirection::Input, b"ls\r".to_vec()).unwrap();
    let (_, input) = terminal_frames(&typed).unwrap();
    rig.gateway
        .submit_input(&run, &writer.connection_id, input.clone())
        .await
        .unwrap();
    let (order, bytes) = tokio::task::spawn_blocking(move || taken.recv_timeout(WAIT).unwrap())
        .await
        .unwrap();
    assert_eq!(
        order,
        Order::Input {
            operation_id: "G".to_owned(),
            mission_id: "mission-g".to_owned(),
            run_id: "run-g".to_owned(),
        }
    );
    assert_eq!(bytes, input, "the frame the person's keys made, unchanged");
    stop.store(true, Ordering::SeqCst);
    linked.await.unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn a_link_proved_by_a_key_that_is_not_enrolled_for_the_station_is_refused() {
    let rig = rig().await;
    let base = rig.served.base.clone();
    let enrolled = identity();
    let offer = offer(&base, "worker", &enrolled).await;
    let stranger = identity();
    let (a, b, c) = {
        let (base, offer) = (base.clone(), offer.clone());
        tokio::task::spawn_blocking(move || {
            let welcome = |identity: &Identity, station: &str| {
                connect(&base, &offer, identity, station, |_| ()).is_some()
            };
            (
                // The key enrolled, for the Station it was enrolled for.
                welcome(&enrolled, "worker"),
                // A key nobody enrolled, naming that Station.
                welcome(&stranger, "worker"),
                // The enrolled key, naming a Station it was not enrolled for.
                welcome(&enrolled, "hq"),
            )
        })
        .await
        .unwrap()
    };
    assert!(a, "the enrolled key is welcomed");
    assert!(!b, "a key that is not the Station's is refused");
    assert!(!c, "a key enrolled for another Station is refused");
}

#[tokio::test(flavor = "multi_thread")]
async fn only_a_station_that_proves_itself_may_enrol_and_only_as_itself() {
    let rig = rig().await;
    let key = identity();
    let anonymous = reqwest::Client::new()
        .post(format!("{}/v1/station/link", rig.served.base))
        .json(&Enrolment {
            station: "worker".to_owned(),
            peer: key.peer_id().to_string(),
        })
        .send()
        .await
        .unwrap();
    assert_eq!(anonymous.status(), StatusCode::UNAUTHORIZED);
    let not_a_peer = reqwest::Client::new()
        .post(format!("{}/v1/station/link", rig.served.base))
        .bearer_auth(STATION_TOKEN)
        .json(&json!({"station": "worker", "peer": "not a peer id"}))
        .send()
        .await
        .unwrap();
    assert_eq!(not_a_peer.status(), StatusCode::BAD_REQUEST);
    // Another key enrolled for the Station replaces the first: the first is refused from then on.
    let first = offer(&rig.served.base, "worker", &key).await;
    let second_key = identity();
    offer(&rig.served.base, "worker", &second_key).await;
    let base = rig.served.base.clone();
    let welcomed = tokio::task::spawn_blocking(move || {
        connect(&base, &first, &key, "worker", |_| ()).is_some()
    })
    .await
    .unwrap();
    assert!(!welcomed, "the key it replaced is no longer the Station's");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_station_that_links_again_takes_the_place_of_its_old_link() {
    let rig = rig().await;
    let station = identity();
    let base = rig.served.base.clone();
    let offer = offer(&base, "worker", &station).await;
    let (first_up, first_is_up) = mpsc::channel();
    let never = Arc::new(AtomicBool::new(false));
    let first = {
        let (base, offer, station, never) = (
            base.clone(),
            offer.clone(),
            station.clone(),
            Arc::clone(&never),
        );
        tokio::task::spawn_blocking(move || {
            connect(&base, &offer, &station, "worker", |sealed| {
                let (orders, _kept) = mpsc::channel();
                first_up.send(()).unwrap();
                // Returns only when the link ends: nothing here ends it.
                serve(sealed, &offer, Script { orders }, |mux| hold(mux, &never));
            })
        })
    };
    tokio::task::spawn_blocking(move || first_is_up.recv_timeout(WAIT).unwrap())
        .await
        .unwrap();
    // The Station dials again, and its first link is ended by the gateway, not by the Station.
    let second = tokio::task::spawn_blocking({
        let (base, offer, station) = (base.clone(), offer.clone(), station.clone());
        move || {
            connect(&base, &offer, &station, "worker", |_| {
                std::thread::sleep(Duration::from_millis(300));
            })
        }
    })
    .await
    .unwrap();
    assert!(second.is_some(), "the new link is welcomed");
    let ended = tokio::time::timeout(WAIT, first)
        .await
        .expect("the old link ended on its own")
        .unwrap();
    assert!(ended.is_some());
    assert!(!never.load(Ordering::SeqCst));
}

#[tokio::test(flavor = "multi_thread")]
async fn an_enrolment_made_on_one_gateway_is_served_by_another() {
    let rig = rig().await;
    let other = second_gateway(&rig).await;
    let station = identity();
    let offer = offer(&rig.served.base, "worker", &station).await;
    let base = other.base.clone();
    let welcomed = tokio::task::spawn_blocking(move || {
        connect(&base, &offer, &station, "worker", |_| ()).is_some()
    })
    .await
    .unwrap();
    assert!(
        welcomed,
        "the second gateway serves the key the first enrolled"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn a_re_enrolment_on_another_gateway_ends_the_link_held_here() {
    let rig = rig().await;
    let other = second_gateway(&rig).await;
    let station = identity();
    let base = rig.served.base.clone();
    let offer = offer(&base, "worker", &station).await;
    let (up, is_up) = mpsc::channel();
    let never = Arc::new(AtomicBool::new(false));
    let linked = {
        let (base, offer, station, never) = (
            base.clone(),
            offer.clone(),
            station.clone(),
            Arc::clone(&never),
        );
        tokio::task::spawn_blocking(move || {
            connect(&base, &offer, &station, "worker", |sealed| {
                let (orders, _kept) = mpsc::channel();
                up.send(()).unwrap();
                // Returns only when the link ends: nothing here ends it.
                serve(sealed, &offer, Script { orders }, |mux| hold(mux, &never));
            })
        })
    };
    tokio::task::spawn_blocking(move || is_up.recv_timeout(WAIT).unwrap())
        .await
        .unwrap();
    // The Station enrols a new key at the other gateway.
    self::offer(&other.base, "worker", &identity()).await;
    let ended = tokio::time::timeout(WAIT, linked)
        .await
        .expect("the link ended within the recheck")
        .unwrap();
    assert!(ended.is_some());
    assert!(!never.load(Ordering::SeqCst), "the gateway ended it");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_replaced_key_is_refused_by_every_gateway() {
    let rig = rig().await;
    let other = second_gateway(&rig).await;
    let (old, new) = (identity(), identity());
    let first = offer(&rig.served.base, "worker", &old).await;
    self::offer(&other.base, "worker", &new).await;
    let (a, b) = (rig.served.base.clone(), other.base.clone());
    let welcomed = tokio::task::spawn_blocking(move || {
        let at =
            |base: &str, key: &Identity| connect(base, &first, key, "worker", |_| ()).is_some();
        [at(&a, &old), at(&b, &old), at(&a, &new), at(&b, &new)]
    })
    .await
    .unwrap();
    assert_eq!(
        welcomed,
        [false, false, true, true],
        "the key it replaced is refused by both, the new one welcomed by both"
    );
}

// ---------------------------------------------------------------------------------------------
// Enrolments in the Registry: credentials, the copy of them, links on more than one gateway.
// ---------------------------------------------------------------------------------------------

/// A link a Station holds, dialled in the background, and what ends it.
struct Held {
    ended: tokio::task::JoinHandle<Option<()>>,
    never: Arc<AtomicBool>,
}

/// Dials the link as `station` at `base` and holds it until the gateway ends it; returns once it
/// is up.
async fn hold_link(base: &str, offer: &Offer, key: &Identity, station: &str) -> Held {
    let (up, is_up) = mpsc::channel();
    let never = Arc::new(AtomicBool::new(false));
    let ended = {
        let (base, offer, key, station, never) = (
            base.to_owned(),
            offer.clone(),
            key.clone(),
            station.to_owned(),
            Arc::clone(&never),
        );
        tokio::task::spawn_blocking(move || {
            connect(&base, &offer, &key, &station, |sealed| {
                let (orders, _kept) = mpsc::channel();
                up.send(()).unwrap();
                // Returns only when the link ends: nothing here ends it.
                serve(sealed, &offer, Script { orders }, |mux| hold(mux, &never));
            })
        })
    };
    tokio::task::spawn_blocking(move || is_up.recv_timeout(WAIT).expect("the link came up"))
        .await
        .unwrap();
    Held { ended, never }
}

impl Held {
    /// Waits for the gateway to end the link.
    async fn ended_by_the_gateway(self, why: &str) {
        let held = tokio::time::timeout(WAIT, self.ended)
            .await
            .unwrap_or_else(|_| panic!("the link did not end: {why}"))
            .unwrap();
        assert!(held.is_some());
        assert!(!self.never.load(Ordering::SeqCst), "the gateway ended it");
    }

    /// Ends the link from the Station's side.
    async fn stop(self) {
        self.never.store(true, Ordering::SeqCst);
        let _ = self.ended.await;
    }
}

#[cfg(feature = "cli")]
pub(crate) mod certified {
    use super::*;
    use ai6::directorates::q::sealing::{
        Certificate, STATION_PROOF_HEADER, SealingKey, SigningKey, StationCertificate,
        StationCredential,
    };
    pub(super) use ai6::directorates::q::sealing::{Revocation, Trust};

    pub(super) fn now() -> f64 {
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_secs_f64()
    }

    pub(crate) fn root() -> SigningKey {
        SigningKey::generate()
    }

    /// A Station's credential under a certificate `root` signed with `serial`.
    pub(crate) fn credential(root: &SigningKey, station: &str, serial: u64) -> StationCredential {
        let answers = Arc::new(SigningKey::generate());
        let sealing = SealingKey::generate().public_key().to_text();
        let held = StationCertificate {
            certificate: Certificate::issue_station(
                root,
                station,
                &sealing,
                &answers.public_key(),
                false,
                serial,
                (now() - 60.0, now() + 3600.0),
            ),
            issuer: None,
        };
        StationCredential::new(answers, move |_| Ok(held.clone()))
    }

    /// A Trust that pins `root` and reads revocations at once.
    pub(crate) fn trust(root: &SigningKey) -> Trust {
        Trust::builder(vec![root.public_key()])
            .revocation_refresh(0.0)
            .build()
    }

    /// Enrols `key` for `station` proved by `credential`.
    pub(super) async fn enrol(
        base: &str,
        station: &str,
        key: &Identity,
        credential: &StationCredential,
    ) -> reqwest::Response {
        let target = "/v1/station/link";
        let proof = credential.header_value("POST", target, now()).unwrap();
        reqwest::Client::new()
            .post(format!("{base}{target}"))
            .header(STATION_PROOF_HEADER, proof)
            .json(&Enrolment {
                station: station.to_owned(),
                peer: key.peer_id().to_string(),
            })
            .send()
            .await
            .unwrap()
    }

    pub(super) async fn offer(
        base: &str,
        station: &str,
        key: &Identity,
        credential: &StationCredential,
    ) -> Offer {
        let response = enrol(base, station, key, credential).await;
        assert_eq!(response.status(), StatusCode::OK);
        response.json().await.unwrap()
    }

    /// Registers `run` over HTTP with the proof of `credential`, naming `station` when given.
    pub(crate) async fn register(
        base: &str,
        credential: &StationCredential,
        run: &str,
        station: Option<&str>,
    ) -> reqwest::Response {
        let target = "/v1/station/runs";
        let proof = credential.header_value("POST", target, now()).unwrap();
        reqwest::Client::new()
            .post(format!("{base}{target}"))
            .header(STATION_PROOF_HEADER, proof)
            .json(&json!({
                "operation_id": "G",
                "mission_id": "mission-g",
                "run_id": run,
                "station": station,
            }))
            .send()
            .await
            .unwrap()
    }

    /// Reads one Station's input from `base` with the proof of `credential`.
    pub(super) async fn next_input(
        base: &str,
        credential: &StationCredential,
    ) -> reqwest::Response {
        let target = "/v1/station/inputs/next?wait_ms=50";
        let proof = credential.header_value("GET", target, now()).unwrap();
        reqwest::Client::new()
            .get(format!("{base}{target}"))
            .header(STATION_PROOF_HEADER, proof)
            .send()
            .await
            .unwrap()
    }

    /// Polls `hub/next` for `station` at `base` with the proof of `credential`.
    pub(super) async fn next_hub(
        base: &str,
        station: &str,
        credential: &StationCredential,
    ) -> reqwest::Response {
        let target = format!("/v1/station/hub/next?station={station}&wait_ms=10");
        let proof = credential.header_value("GET", &target, now()).unwrap();
        reqwest::Client::new()
            .get(format!("{base}{target}"))
            .header(STATION_PROOF_HEADER, proof)
            .send()
            .await
            .unwrap()
    }

    pub(crate) fn request(
        base: &str,
        credential: &StationCredential,
        method: reqwest::Method,
        target: &str,
    ) -> reqwest::RequestBuilder {
        let proof = credential
            .header_value(method.as_str(), target, now())
            .unwrap();
        reqwest::Client::new()
            .request(method, format!("{base}{target}"))
            .header(STATION_PROOF_HEADER, proof)
    }

    pub(crate) async fn run_writes(
        base: &str,
        credential: &StationCredential,
        run: &str,
    ) -> [reqwest::Response; 3] {
        let post = |tail: &str| {
            request(
                base,
                credential,
                reqwest::Method::POST,
                &format!("/v1/station/runs/{run}/{tail}"),
            )
        };
        let lifecycle = post("lifecycle/1")
            .json(&LifecycleReport::new("G", "mission-g", "working", None))
            .send()
            .await
            .unwrap();
        let terminal = post("terminal/2").body("output").send().await.unwrap();
        let term = TerminalData::new(
            RunId::new(run).unwrap(),
            3,
            TerminalDirection::Output,
            b"event".to_vec(),
        )
        .unwrap();
        let (schema, _) = terminal_frames(&term).unwrap();
        let events = post("events/0").body(schema).send().await.unwrap();
        [lifecycle, terminal, events]
    }
}

/// The roles of `ROLES`, where the operator who audits `worker` may also manage its configuration.
fn roles_with_unlink() -> String {
    let widened = ROLES.replacen(
        "[role.station-auditor]
        actions = [\"audit.read\"]",
        "[role.station-auditor]
        actions = [\"audit.read\", \"config.manage\"]",
        1,
    );
    assert_ne!(widened, ROLES, "the auditor role is where it was");
    widened
}

#[cfg(feature = "cli")]
fn pinned(root: &ai6::directorates::q::sealing::SigningKey) -> certified::Trust {
    certified::trust(root)
}

#[cfg(feature = "cli")]
#[tokio::test(flavor = "multi_thread")]
async fn a_revoked_certificate_ends_its_stations_link_on_every_gateway() {
    let root = certified::root();
    let trust = pinned(&root);
    let rig = rig_with(ROLES, {
        let trust = trust.clone();
        move |gateway| gateway.secret_trust(trust)
    })
    .await;
    let other = second_gateway_with(&rig, {
        let trust = trust.clone();
        move |gateway| gateway.secret_trust(trust)
    })
    .await;
    let (worker, hq) = (identity(), identity());
    let (worker_credential, hq_credential) = (
        certified::credential(&root, "worker", 1),
        certified::credential(&root, "hq", 2),
    );
    // Each Station enrols at one gateway and holds its link at the other.
    let offer_worker =
        certified::offer(&rig.served.base, "worker", &worker, &worker_credential).await;
    let offer_hq = certified::offer(&other.base, "hq", &hq, &hq_credential).await;
    let at_other = hold_link(&other.base, &offer_worker, &worker, "worker").await;
    let at_first = hold_link(&rig.served.base, &offer_hq, &hq, "hq").await;
    assert!(
        !at_other.ended.is_finished() && !at_first.ended.is_finished(),
        "both links hold while their certificates stand"
    );
    for (station, serial) in [("worker", 1), ("hq", 2)] {
        assert!(
            trust
                .revoke(&Revocation::issue(
                    &root,
                    &format!("station:{station}"),
                    serial,
                    certified::now()
                ))
                .unwrap()
        );
    }
    at_other
        .ended_by_the_gateway("worker's certificate is revoked")
        .await;
    at_first
        .ended_by_the_gateway("hq's certificate is revoked")
        .await;
    // A link proved by the revoked certificate's enrolment is not served again either.
    let base = other.base.clone();
    let welcomed = tokio::task::spawn_blocking(move || {
        connect(&base, &offer_worker, &worker, "worker", |_| ()).is_some()
    })
    .await
    .unwrap();
    assert!(
        !welcomed,
        "the enrolment its revoked certificate made is not served"
    );
}

#[cfg(feature = "cli")]
use certified::Revocation;

#[tokio::test(flavor = "multi_thread")]
async fn turning_the_shared_token_off_ends_the_links_it_enrolled() {
    let rig = rig().await;
    let station = identity();
    let offer = offer(&rig.served.base, "worker", &station).await;
    let held = hold_link(&rig.served.base, &offer, &station, "worker").await;
    assert!(!held.ended.is_finished());
    rig.gateway
        .set_shared_station_token(crate::SharedStationToken::Refused);
    held.ended_by_the_gateway("the shared token is no longer accepted")
        .await;
    // Nor is a new link served on that enrolment.
    let base = rig.served.base.clone();
    let welcomed = tokio::task::spawn_blocking(move || {
        connect(&base, &offer, &station, "worker", |_| ()).is_some()
    })
    .await
    .unwrap();
    assert!(!welcomed);
}

#[tokio::test(flavor = "multi_thread")]
async fn an_operator_removes_a_stations_link_key_and_its_links_end_on_every_gateway() {
    let rig = rig_with(&roles_with_unlink(), |gateway| gateway).await;
    let other = second_gateway(&rig).await;
    let station = identity();
    let offer = offer(&rig.served.base, "worker", &station).await;
    let held = hold_link(&other.base, &offer, &station, "worker").await;
    let delete = |token: String, base: String, station: &'static str| async move {
        reqwest::Client::new()
            .delete(format!("{base}/v1/user/stations/{station}/link"))
            .bearer_auth(token)
            .send()
            .await
            .unwrap()
            .status()
    };
    assert_eq!(
        delete(rig.served.viewer.clone(), rig.served.base.clone(), "worker").await,
        StatusCode::FORBIDDEN,
        "config.manage is the operator's"
    );
    assert!(!held.ended.is_finished());
    assert_eq!(
        delete(
            rig.served.operator.clone(),
            rig.served.base.clone(),
            "worker"
        )
        .await,
        StatusCode::NO_CONTENT
    );
    held.ended_by_the_gateway("an operator removed the enrolment")
        .await;
    assert_eq!(
        delete(
            rig.served.operator.clone(),
            rig.served.base.clone(),
            "worker"
        )
        .await,
        StatusCode::NOT_FOUND,
        "nothing left to remove"
    );
    assert!(
        rig.served
            .registry
            .station_link("worker")
            .unwrap()
            .is_none()
    );
    let audited = rig.served.registry.list_audit(200).unwrap();
    assert!(
        audited
            .iter()
            .any(|entry| entry.action == "station.link.remove"
                && entry.resource.as_deref() == Some("station:worker")),
        "{audited:?}"
    );
    // The Station enrols again by its next request, and its link is served.
    let again = self::offer(&rig.served.base, "worker", &station).await;
    assert_eq!(
        rig.served
            .registry
            .station_link("worker")
            .unwrap()
            .unwrap()
            .revision,
        2
    );
    let held = hold_link(&other.base, &again, &station, "worker").await;
    held.stop().await;
}

#[cfg(feature = "cli")]
#[tokio::test(flavor = "multi_thread")]
async fn the_shared_token_may_not_replace_a_certified_stations_enrolment_and_each_is_audited() {
    let root = certified::root();
    let trust = pinned(&root);
    let rig = rig_with(ROLES, move |gateway| {
        gateway
            .secret_trust(trust)
            .station_auth(crate::SharedStationToken::Allowed, 1_000)
    })
    .await;
    let credential = certified::credential(&root, "worker", 7);
    let (first, second) = (identity(), identity());
    certified::offer(&rig.served.base, "worker", &first, &credential).await;
    let refused = enrol(&rig.served.base, "worker", &second).await;
    assert_eq!(
        refused.status(),
        StatusCode::FORBIDDEN,
        "the shared token names no Station"
    );
    let held = rig.served.registry.station_link("worker").unwrap().unwrap();
    assert_eq!(
        (held.peer, held.serial),
        (first.peer_id().to_string(), Some(7))
    );
    // It enrols a Station nobody certified.
    offer(&rig.served.base, "hq", &second).await;
    let audited = rig.served.registry.list_audit(200).unwrap();
    let actors: Vec<_> = audited
        .iter()
        .filter(|entry| entry.action == "station.link.enrol")
        .map(|entry| entry.actor.as_str())
        .collect();
    let mut actors = actors;
    actors.sort_unstable();
    assert_eq!(actors, ["shared-token", "station:worker serial 7"]);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_newer_link_on_another_gateway_ends_the_older_one() {
    let rig = rig().await;
    let other = second_gateway(&rig).await;
    let station = identity();
    let offer = offer(&rig.served.base, "worker", &station).await;
    let older = hold_link(&rig.served.base, &offer, &station, "worker").await;
    let newer = hold_link(&other.base, &offer, &station, "worker").await;
    older
        .ended_by_the_gateway("the Station's newer link, held at another gateway")
        .await;
    assert!(
        !newer.ended.is_finished(),
        "the newer link is the Station's"
    );
    newer.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn enrolling_the_key_already_held_writes_nothing_and_audits_nothing() {
    let rig = rig().await;
    let station = identity();
    offer(&rig.served.base, "worker", &station).await;
    offer(&rig.served.base, "worker", &station).await;
    let held = rig.served.registry.station_link("worker").unwrap().unwrap();
    assert_eq!(held.revision, 1);
    let audited = rig.served.registry.list_audit(200).unwrap();
    assert_eq!(
        audited
            .iter()
            .filter(|entry| entry.action == "station.link.enrol")
            .count(),
        1,
        "{audited:?}"
    );
}

/// A Registry's factor documents that counts what is asked of it.
struct Counting {
    inner: ai6::FileRegistry,
    changes: std::sync::atomic::AtomicUsize,
    gets: std::sync::atomic::AtomicUsize,
    failing: AtomicBool,
}

impl ai6::directorates::registry::factors::FactorStore for Counting {
    fn factor_get(&self, family: &str, key: &str) -> std::io::Result<Option<String>> {
        self.gets.fetch_add(1, Ordering::SeqCst);
        self.inner.factor_get(family, key)
    }

    fn factor_documents(&self, family: &str) -> std::io::Result<Vec<(String, String)>> {
        self.inner.factor_documents(family)
    }

    fn factor_update_timed(
        &self,
        family: &str,
        key: &str,
        edit: &mut ai6::directorates::registry::factors::FactorTimedEdit<'_>,
    ) -> std::io::Result<()> {
        self.inner.factor_update_timed(family, key, edit)
    }

    fn factor_since(
        &self,
        family: &str,
        since: u64,
        limit: usize,
    ) -> std::io::Result<Vec<(String, String, u64)>> {
        self.changes.fetch_add(1, Ordering::SeqCst);
        if self.failing.load(Ordering::SeqCst) {
            return Err(std::io::Error::other("the Registry is down"));
        }
        self.inner.factor_since(family, since, limit)
    }

    fn factor_update(
        &self,
        family: &str,
        key: &str,
        edit: &mut ai6::directorates::registry::factors::FactorEdit<'_>,
    ) -> std::io::Result<()> {
        self.inner.factor_update(family, key, edit)
    }

    fn factor_retain(
        &self,
        family: &str,
        keep: &mut ai6::directorates::registry::factors::FactorKeep<'_>,
    ) -> std::io::Result<usize> {
        self.inner.factor_retain(family, keep)
    }

    fn factor_mutate(
        &self,
        family: &str,
        edit: &mut ai6::directorates::registry::factors::FactorMutate<'_>,
    ) -> std::io::Result<()> {
        self.inner.factor_mutate(family, edit)
    }
}

#[test]
fn many_links_read_the_copy_and_the_registry_is_asked_once_per_poll() {
    let directory = crate::controls::tests::CaseDir::new();
    let counting = Arc::new(Counting {
        inner: ai6::FileRegistry::open(directory.path()),
        changes: 0.into(),
        gets: 0.into(),
        failing: AtomicBool::new(false),
    });
    counting
        .inner
        .enrol_station_link("worker", "sha256:aa", None, 10.0)
        .unwrap();
    let cache = Arc::new(crate::station_link::LinkCache::new(counting.clone()));
    cache.poll().unwrap();
    // Two hundred links recheck the Station five times each.
    let readers: Vec<_> = (0..8)
        .map(|_| {
            let cache = Arc::clone(&cache);
            std::thread::spawn(move || {
                for _ in 0..125 {
                    assert!(cache.current("worker", Duration::from_secs(60)).is_some());
                }
            })
        })
        .collect();
    for reader in readers {
        reader.join().unwrap();
    }
    assert_eq!(
        counting.changes.load(Ordering::SeqCst),
        1,
        "one poll, however many links"
    );
    assert_eq!(
        counting.gets.load(Ordering::SeqCst),
        0,
        "a link never reads the Registry"
    );
    cache.poll().unwrap();
    assert_eq!(
        counting.changes.load(Ordering::SeqCst),
        2,
        "one per interval"
    );
}

#[test]
fn a_copy_older_than_the_staleness_serves_nothing_and_a_registry_that_answers_again_serves_again() {
    let directory = crate::controls::tests::CaseDir::new();
    let counting = Arc::new(Counting {
        inner: ai6::FileRegistry::open(directory.path()),
        changes: 0.into(),
        gets: 0.into(),
        failing: AtomicBool::new(false),
    });
    counting
        .inner
        .enrol_station_link("worker", "sha256:aa", None, 10.0)
        .unwrap();
    let cache = crate::station_link::LinkCache::new(counting.clone());
    assert!(
        cache.current("worker", Duration::from_secs(60)).is_none(),
        "nothing was ever read"
    );
    cache.poll().unwrap();
    assert!(cache.current("worker", Duration::from_secs(60)).is_some());
    counting.failing.store(true, Ordering::SeqCst);
    assert!(cache.poll().is_err());
    std::thread::sleep(Duration::from_millis(40));
    assert!(
        cache.current("worker", Duration::from_millis(10)).is_none(),
        "the Registry has not answered lately: fail closed"
    );
    assert!(
        cache.current("worker", Duration::from_secs(60)).is_some(),
        "within a longer staleness the last answer still holds"
    );
    counting.failing.store(false, Ordering::SeqCst);
    cache.poll().unwrap();
    assert!(cache.current("worker", Duration::from_millis(10)).is_some());
}

#[tokio::test(flavor = "multi_thread")]
async fn gateways_with_different_link_keys_on_one_registry_say_so() {
    let rig = rig().await;
    let same = second_gateway(&rig).await;
    let other_key = rig._directory.path().join("another-link-key");
    let different = restarted_configured(&rig.served, ai6::UnexLimits::default(), {
        let key = other_key.clone();
        move |gateway| gateway.browser_links(&key, false).unwrap()
    })
    .await;
    assert!(
        rig.gateway.record_link_key_as("host-a").unwrap().is_empty(),
        "the first to record agrees with itself"
    );
    assert!(
        same.gateway
            .record_link_key_as("host-b")
            .unwrap()
            .is_empty(),
        "a replica with the same key"
    );
    let disagreeing = different.gateway.record_link_key_as("host-c").unwrap();
    assert_eq!(disagreeing.len(), 2, "{disagreeing:?}");
    assert!(disagreeing.iter().any(|line| line.starts_with("host-a (")));
    assert!(disagreeing.iter().any(|line| line.starts_with("host-b (")));
    // A restart of a host with its key restored replaces its record: no one disagrees.
    assert!(
        rig.gateway
            .record_link_key_as("host-a")
            .unwrap()
            .iter()
            .all(|line| line.starts_with("host-c (")),
        "the others see the different one"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn a_link_key_another_host_recorded_counts_as_long_as_the_setting_says() {
    let rig = rig().await;
    rig.gateway.record_link_key_as("host-a").unwrap();
    tokio::time::sleep(Duration::from_millis(100)).await;
    for (kept, listed) in [
        (Duration::from_millis(50), 0),
        (Duration::from_secs(600), 1),
    ] {
        let mut unex = ai6::UnexLimits::default();
        unex.gateway.link_key_kept = ai6::Seconds(kept);
        let key = rig._directory.path().join(format!("link-key-{listed}"));
        let other = restarted_configured(&rig.served, unex, move |gateway| {
            gateway.browser_links(&key, false).unwrap()
        })
        .await;
        // One name for both, so the second replaces the record of the first.
        let disagreeing = other.gateway.record_link_key_as("host-b").unwrap();
        assert_eq!(disagreeing.len(), listed, "{kept:?}: {disagreeing:?}");
    }
}

/// Types `text` into `run` as a person attached with the write lease, and returns the frame.
async fn type_into(rig: &Rig, run: &str, text: &[u8]) -> Vec<u8> {
    let run = RunId::new(run).unwrap();
    let token = rig
        .gateway
        .issue_attach_token(
            STATION_TOKEN,
            AttachGrant {
                operation_id: OperationId::new("G").unwrap(),
                mission_id: MissionId::new("mission-g").unwrap(),
                run_id: run.clone(),
                mode: AttachMode::Write,
            },
        )
        .await
        .unwrap();
    let ticket = rig.gateway.exchange_attach_token(&token).await.unwrap();
    let writer = rig.gateway.attach(&run, &ticket, 0).await.unwrap();
    let typed = TerminalData::new(run.clone(), 1, TerminalDirection::Input, text.to_vec()).unwrap();
    let (_, input) = terminal_frames(&typed).unwrap();
    rig.gateway
        .submit_input(&run, &writer.connection_id, input.clone())
        .await
        .unwrap();
    input
}

/// Registers `run` of Mission `mission-g` as held by `station`.
async fn register_for(rig: &Rig, run: &str, station: &str) {
    rig.gateway
        .register_run_for(
            STATION_TOKEN,
            OperationId::new("G").unwrap(),
            MissionId::new("mission-g").unwrap(),
            RunId::new(run).unwrap(),
            Some(station),
        )
        .await
        .unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn input_typed_into_another_stations_run_never_reaches_this_station_on_the_link() {
    let rig = rig().await;
    register_for(&rig, "run-hq", "hq").await;
    register_for(&rig, "run-worker", "worker").await;
    let station = identity();
    let base = rig.served.base.clone();
    let offer = offer(&base, "worker", &station).await;
    let (orders, taken) = mpsc::channel();
    let stop = Arc::new(AtomicBool::new(false));
    let linked = {
        let (stop, offer) = (Arc::clone(&stop), offer.clone());
        tokio::task::spawn_blocking(move || {
            connect(&base, &offer, &station, "worker", |sealed| {
                let watching = Arc::clone(&stop);
                serve(sealed, &offer, Script { orders }, |mux| {
                    hold(mux, &watching)
                });
            })
        })
    };
    // Typed first, so it would be taken first if the link took whatever came.
    type_into(&rig, "run-hq", b"for hq\r").await;
    let own = type_into(&rig, "run-worker", b"for worker\r").await;
    let ((order, bytes), more) = tokio::task::spawn_blocking(move || {
        let first = taken.recv_timeout(WAIT).unwrap();
        let more = taken.recv_timeout(Duration::from_millis(1_500)).ok();
        (first, more)
    })
    .await
    .unwrap();
    assert!(more.is_none(), "nothing else reached the Station: {more:?}");
    assert_eq!(
        order,
        Order::Input {
            operation_id: "G".to_owned(),
            mission_id: "mission-g".to_owned(),
            run_id: "run-worker".to_owned(),
        },
        "the Station's own Run's input, and not hq's"
    );
    assert_eq!(bytes, own);
    stop.store(true, Ordering::SeqCst);
    linked.await.unwrap();
    // hq's input is still waiting for hq.
    let for_hq = rig
        .gateway
        .receive_agent_input_for("hq", Duration::from_millis(500))
        .await
        .expect("hq's input waited for hq");
    assert_eq!(for_hq.run_id.as_str(), "run-hq");
}

#[tokio::test(flavor = "multi_thread")]
async fn input_typed_into_another_stations_run_never_reaches_this_station_over_http() {
    let rig = rig().await;
    register_for(&rig, "run-hq", "hq").await;
    register_for(&rig, "run-worker", "worker").await;
    type_into(&rig, "run-hq", b"for hq\r").await;
    let poll = |station: &'static str| {
        let base = rig.served.base.clone();
        async move {
            reqwest::Client::new()
                .get(format!(
                    "{base}/v1/station/inputs/next?station={station}&wait_ms=50"
                ))
                .bearer_auth(STATION_TOKEN)
                .send()
                .await
                .unwrap()
        }
    };
    assert_eq!(
        poll("worker").await.status(),
        StatusCode::NO_CONTENT,
        "worker is not handed what was typed into hq's Run"
    );
    let named = reqwest::Client::new()
        .get(format!(
            "{}/v1/station/inputs/next?wait_ms=50",
            rig.served.base
        ))
        .bearer_auth(STATION_TOKEN)
        .send()
        .await
        .unwrap();
    assert_eq!(
        named.status(),
        StatusCode::NO_CONTENT,
        "nor a caller of the shared token that names no Station"
    );
    let theirs = poll("hq").await;
    assert_eq!(theirs.status(), StatusCode::OK);
    assert_eq!(theirs.headers()["x-ai6-run-id"].to_str().unwrap(), "run-hq");
}

#[cfg(feature = "cli")]
#[tokio::test(flavor = "multi_thread")]
async fn a_certified_station_takes_the_input_of_its_own_runs_alone_over_http() {
    let root = certified::root();
    let trust = pinned(&root);
    let rig = rig_with(ROLES, move |gateway| gateway.secret_trust(trust)).await;
    register_for(&rig, "run-hq", "hq").await;
    register_for(&rig, "run-worker", "worker").await;
    type_into(&rig, "run-hq", b"for hq\r").await;
    let worker = certified::credential(&root, "worker", 1);
    let hq = certified::credential(&root, "hq", 2);
    assert_eq!(
        certified::next_input(&rig.served.base, &worker)
            .await
            .status(),
        StatusCode::NO_CONTENT
    );
    let theirs = certified::next_input(&rig.served.base, &hq).await;
    assert_eq!(theirs.status(), StatusCode::OK);
    assert_eq!(theirs.headers()["x-ai6-run-id"].to_str().unwrap(), "run-hq");
}

#[cfg(feature = "cli")]
#[tokio::test(flavor = "multi_thread")]
async fn a_certified_station_polling_another_stations_hub_next_is_refused() {
    let root = certified::root();
    let trust = pinned(&root);
    let rig = rig_with(ROLES, move |gateway| gateway.secret_trust(trust)).await;
    let worker = certified::credential(&root, "worker", 1);
    assert_eq!(
        certified::next_hub(&rig.served.base, "hq", &worker)
            .await
            .status(),
        StatusCode::FORBIDDEN
    );
    assert_eq!(
        certified::next_hub(&rig.served.base, "worker", &worker)
            .await
            .status(),
        StatusCode::NO_CONTENT
    );
}

#[cfg(feature = "cli")]
#[tokio::test(flavor = "multi_thread")]
async fn a_certified_station_registers_a_run_as_itself_and_never_names_another_station() {
    let root = certified::root();
    let trust = pinned(&root);
    let rig = rig_with(ROLES, move |gateway| gateway.secret_trust(trust)).await;
    let worker = certified::credential(&root, "worker", 1);
    let base = &rig.served.base;
    assert_eq!(
        certified::register(base, &worker, "run-a", Some("hq"))
            .await
            .status(),
        StatusCode::FORBIDDEN,
        "a Run is not registered for another Station"
    );
    for (run, station) in [("run-b", Some("worker")), ("run-c", None)] {
        assert_eq!(
            certified::register(base, &worker, run, station)
                .await
                .status(),
            StatusCode::CREATED
        );
    }
    // Whatever it names, its Run is its own: the input typed into it is its alone.
    type_into(&rig, "run-c", b"for worker\r").await;
    let hq = certified::credential(&root, "hq", 2);
    assert_eq!(
        certified::next_input(base, &hq).await.status(),
        StatusCode::NO_CONTENT
    );
    let mine = certified::next_input(base, &worker).await;
    assert_eq!(mine.status(), StatusCode::OK);
    assert_eq!(mine.headers()["x-ai6-run-id"].to_str().unwrap(), "run-c");
}

#[cfg(feature = "cli")]
#[tokio::test(flavor = "multi_thread")]
async fn a_station_cannot_write_another_stations_run() {
    let root = certified::root();
    let trust = pinned(&root);
    let rig = rig_with(ROLES, move |gateway| gateway.secret_trust(trust)).await;
    let owner = certified::credential(&root, "worker", 1);
    let other = certified::credential(&root, "hq", 2);
    let base = &rig.served.base;
    let run = "run-owned";
    assert_eq!(
        certified::register(base, &owner, run, None).await.status(),
        StatusCode::CREATED
    );
    let refused = certified::run_writes(base, &other, run).await;
    assert_eq!(
        refused.each_ref().map(reqwest::Response::status),
        [StatusCode::FORBIDDEN; 3],
        "lifecycle, terminal, events"
    );
    for (response, route) in refused.into_iter().zip(["lifecycle", "terminal", "events"]) {
        let body = response.text().await.unwrap();
        assert!(
            body.contains(route) && body.contains("Run belongs to another Station"),
            "{body}"
        );
        assert!(!body.contains("worker"), "{body}");
    }
    assert_eq!(
        certified::run_writes(base, &owner, run)
            .await
            .map(|response| response.status()),
        [StatusCode::ACCEPTED; 3]
    );
}

#[cfg(feature = "cli")]
#[tokio::test(flavor = "multi_thread")]
async fn a_certified_station_cannot_mint_or_revoke_a_persons_bearer() {
    let root = certified::root();
    let trust = pinned(&root);
    let rig = rig_with(ROLES, move |gateway| {
        gateway.secret_trust(trust).station_auth(
            crate::SharedStationToken::Allowed,
            crate::DEFAULT_REPLAY_ENTRIES,
        )
    })
    .await;
    let owner = certified::credential(&root, "worker", 1);
    let other = certified::credential(&root, "hq", 2);
    let base = &rig.served.base;
    let run = "run-owned";
    assert_eq!(
        certified::register(base, &owner, run, None).await.status(),
        StatusCode::CREATED
    );
    let attach = "/v1/station/attach-grants";
    let access = "/v1/station/access-tokens";
    let grant =
        json!({"operation_id": "G", "mission_id": "mission-g", "run_id": run, "mode": "read"});
    let response = certified::request(base, &other, reqwest::Method::POST, attach)
        .json(&grant)
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::FORBIDDEN);
    let text = response.text().await.unwrap();
    assert!(
        text.contains(attach) && text.contains("Run belongs to another Station"),
        "{text}"
    );
    assert!(!text.contains("worker"), "{text}");
    // A certified Station mints no bearer for any person, with its own Run named or not.
    let route = "POST /v1/station/access-tokens";
    for (station, token) in [
        (
            &owner,
            json!({"person_id": "test-person", "ttl_seconds": 60, "run_id": run}),
        ),
        (
            &owner,
            json!({"person_id": "someone-else", "ttl_seconds": 60}),
        ),
        (
            &other,
            json!({"person_id": "test-person", "ttl_seconds": 60, "run_id": run}),
        ),
    ] {
        let response = certified::request(base, station, reqwest::Method::POST, access)
            .json(&token)
            .send()
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::FORBIDDEN, "{token}");
        let text = response.text().await.unwrap();
        assert!(text.contains(route), "{text}");
    }
    assert_eq!(
        certified::request(base, &owner, reqwest::Method::POST, attach)
            .json(&grant)
            .send()
            .await
            .unwrap()
            .status(),
        StatusCode::OK
    );
    // The shared token still mints and revokes, as it always has.
    let issued = reqwest::Client::new()
        .post(format!("{base}{access}"))
        .bearer_auth(STATION_TOKEN)
        .json(&json!({"person_id": "test-person", "ttl_seconds": 60}))
        .send()
        .await
        .unwrap();
    assert_eq!(issued.status(), StatusCode::CREATED);
    let issued: serde_json::Value = issued.json().await.unwrap();
    let revoke = format!("{access}/{}", issued["token_id"].as_str().unwrap());
    for station in [&owner, &other] {
        let denied = certified::request(base, station, reqwest::Method::DELETE, &revoke)
            .send()
            .await
            .unwrap();
        assert_eq!(denied.status(), StatusCode::FORBIDDEN);
        let text = denied.text().await.unwrap();
        assert!(
            text.contains("DELETE /v1/station/access-tokens/{token_id}"),
            "{text}"
        );
    }
    let revoked = reqwest::Client::new()
        .delete(format!("{base}{revoke}"))
        .bearer_auth(STATION_TOKEN)
        .send()
        .await
        .unwrap();
    assert_eq!(revoked.status(), StatusCode::OK);
    assert_eq!(
        revoked.json::<serde_json::Value>().await.unwrap()["revoked"],
        true
    );
}

fn named_brief(name: &str, station: &str) -> crate::LaunchManifest {
    crate::LaunchManifest {
        name: Some(name.to_owned()),
        prompt: "Review the requested change".to_owned(),
        agent_id: Some("technical-officer".to_owned()),
        role_id: None,
        handler_provider: "claude".to_owned(),
        terminal_provider: "pty".to_owned(),
        working_directory: "/work".to_owned(),
        model: None,
        effort: None,
        environment_keys: Vec::new(),
        station_id: station.to_owned(),
        theater_id: None,
        mode: ai6::ExecutionMode::RemoteHands,
        provenance: None,
    }
}

/// Registers `run` under the Mission `certified::register` uses, with `brief` as its brief.
async fn register_with_brief(
    base: &str,
    credential: &ai6::directorates::q::sealing::StationCredential,
    run: &str,
    brief: &crate::LaunchManifest,
) -> reqwest::Response {
    let target = "/v1/station/runs";
    certified::request(base, credential, reqwest::Method::POST, target)
        .json(&json!({
            "operation_id": "G",
            "mission_id": "mission-g",
            "run_id": run,
            "mission": brief,
        }))
        .send()
        .await
        .unwrap()
}

#[cfg(feature = "cli")]
#[tokio::test(flavor = "multi_thread")]
async fn a_certified_station_cannot_register_under_another_stations_mission() {
    let root = certified::root();
    let trust = pinned(&root);
    let rig = rig_with(ROLES, move |gateway| gateway.secret_trust(trust)).await;
    let owner = certified::credential(&root, "worker", 1);
    let other = certified::credential(&root, "hq", 2);
    let base = &rig.served.base;
    let held =
        register_with_brief(base, &owner, "run-owned", &named_brief("owned", "worker")).await;
    assert_eq!(held.status(), StatusCode::CREATED);
    // Another Station's new Run under the same Mission is refused, with a brief or without.
    let stolen =
        register_with_brief(base, &other, "run-theirs", &named_brief("stolen", "hq")).await;
    assert_eq!(stolen.status(), StatusCode::FORBIDDEN);
    let bare = certified::register(base, &other, "run-bare", None).await;
    assert_eq!(bare.status(), StatusCode::FORBIDDEN);
    // The refused Station's Runs are not on the board, and the brief is still the owner's.
    let board = rig.gateway.board_missions().await;
    let mission = board
        .iter()
        .find(|mission| mission.mission_id == "mission-g")
        .expect("the Mission is on the board");
    let runs: Vec<&str> = mission.runs.iter().map(|run| run.run_id.as_str()).collect();
    assert!(runs.contains(&"run-owned"), "{runs:?}");
    assert!(
        !runs.contains(&"run-theirs") && !runs.contains(&"run-bare"),
        "{runs:?}"
    );
    assert_eq!(
        mission
            .brief
            .as_ref()
            .and_then(|brief| brief.name.as_deref()),
        Some("owned")
    );
    // The owner registers more Runs and refreshes its brief, as before.
    let again =
        register_with_brief(base, &owner, "run-next", &named_brief("renewed", "worker")).await;
    assert_eq!(again.status(), StatusCode::CREATED);
}

#[cfg(feature = "cli")]
#[tokio::test(flavor = "multi_thread")]
async fn only_the_headquarters_station_takes_source_reads() {
    use ai6::directorates::registry::backend::StationStore;

    let root = certified::root();
    let trust = pinned(&root);
    let rig = rig_with(ROLES, move |gateway| gateway.secret_trust(trust)).await;
    let worker = certified::credential(&root, "worker", 1);
    let hq = certified::credential(&root, "hq", 2);
    let base = &rig.served.base;
    assert!(rig.served.registry.elect("hq", WAIT).unwrap());
    let read = ai6::SourceRead {
        id: "read-a".into(),
        operation: "G".into(),
        tracker: None,
        item: None,
        query: None,
        comments: 0,
        items: 0,
        boards: true,
    };
    let route = "/v1/station/source-reads/next";
    let result = "/v1/station/source-reads/read-a/result";
    let relay = rig.gateway.relay().unwrap();
    relay
        .send(
            "source-reads:",
            &crate::relay::MailBody::SourceRead { read: read.clone() },
        )
        .await
        .unwrap();
    let refused_poll = certified::request(base, &worker, reqwest::Method::GET, route)
        .send()
        .await
        .unwrap();
    let answer = ai6::SourceReadAnswer::default();
    let refused_answer = certified::request(base, &worker, reqwest::Method::POST, result)
        .json(&answer)
        .send()
        .await
        .unwrap();
    assert_eq!(
        [refused_poll.status(), refused_answer.status()],
        [StatusCode::FORBIDDEN; 2],
        "take and result"
    );
    let assigned = certified::request(base, &hq, reqwest::Method::GET, route)
        .send()
        .await
        .unwrap();
    assert_eq!(assigned.status(), StatusCode::OK);
    assert_eq!(
        assigned.json::<ai6::SourceRead>().await.unwrap().id,
        read.id
    );
    assert_eq!(
        certified::request(base, &hq, reqwest::Method::POST, result)
            .json(&answer)
            .send()
            .await
            .unwrap()
            .status(),
        StatusCode::NO_CONTENT
    );
}

#[cfg(feature = "cli")]
#[tokio::test(flavor = "multi_thread")]
async fn a_station_cannot_claim_a_run_registered_without_a_station() {
    let root = certified::root();
    let trust = pinned(&root);
    let rig = rig_with(ROLES, move |gateway| {
        gateway.secret_trust(trust).station_auth(
            crate::SharedStationToken::Allowed,
            crate::DEFAULT_REPLAY_ENTRIES,
        )
    })
    .await;
    let worker = certified::credential(&root, "worker", 1);
    let base = &rig.served.base;
    let run = "run-unassigned";
    let registered = reqwest::Client::new()
        .post(format!("{base}/v1/station/runs"))
        .bearer_auth(STATION_TOKEN)
        .json(&json!({"operation_id": "G", "mission_id": "mission-g", "run_id": run}))
        .send()
        .await
        .unwrap();
    assert_eq!(registered.status(), StatusCode::CREATED);
    let claimed = certified::register(base, &worker, run, None).await;
    assert_eq!(claimed.status(), StatusCode::CONFLICT);
    let output = format!("{base}/v1/station/runs/{run}/terminal/1");
    assert_eq!(
        certified::request(
            base,
            &worker,
            reqwest::Method::POST,
            &format!("/v1/station/runs/{run}/terminal/1")
        )
        .body("output")
        .send()
        .await
        .unwrap()
        .status(),
        StatusCode::FORBIDDEN
    );
    assert_eq!(
        reqwest::Client::new()
            .post(output)
            .bearer_auth(STATION_TOKEN)
            .body("output")
            .send()
            .await
            .unwrap()
            .status(),
        StatusCode::ACCEPTED
    );
}

#[cfg(feature = "cli")]
#[tokio::test(flavor = "multi_thread")]
async fn a_station_cannot_write_another_stations_run_on_the_link() {
    let root = certified::root();
    let trust = pinned(&root);
    let rig = rig_with(ROLES, move |gateway| gateway.secret_trust(trust)).await;
    let owner = certified::credential(&root, "hq", 1);
    let worker = certified::credential(&root, "worker", 2);
    let base = rig.served.base.clone();
    let run = "run-other";
    assert_eq!(
        certified::register(&base, &owner, run, None).await.status(),
        StatusCode::CREATED
    );
    let key = identity();
    let offer = certified::offer(&base, "worker", &key, &worker).await;
    let statuses = tokio::task::spawn_blocking(move || {
        connect(&base, &offer, &key, "worker", |sealed| {
            let (orders, _taken) = mpsc::channel();
            let mut statuses = None;
            serve(sealed, &offer, Script { orders }, |mux| {
                let stream = mux.open(DIPTEL).unwrap();
                let lifecycle = publish(
                    &stream,
                    &Publish::Lifecycle {
                        run_id: run.to_owned(),
                        sequence: 1,
                        report: LifecycleReport::new("G", "mission-g", "working", None),
                    },
                );
                let output = publish(&stream, &terminal(run, 2, b"output"));
                statuses = Some([lifecycle.status, output.status]);
            });
            statuses
        })
        .flatten()
    })
    .await
    .unwrap();
    assert_eq!(statuses, Some([403; 2]));
}

/// Types `count` keystrokes into `run` as one person attached with the write lease, and returns
/// their frames in the order typed.
async fn type_many(rig: &Rig, run: &str, count: u64) -> Vec<Vec<u8>> {
    let run = RunId::new(run).unwrap();
    let token = rig
        .gateway
        .issue_attach_token(
            STATION_TOKEN,
            AttachGrant {
                operation_id: OperationId::new("G").unwrap(),
                mission_id: MissionId::new("mission-g").unwrap(),
                run_id: run.clone(),
                mode: AttachMode::Write,
            },
        )
        .await
        .unwrap();
    let ticket = rig.gateway.exchange_attach_token(&token).await.unwrap();
    let writer = rig.gateway.attach(&run, &ticket, 0).await.unwrap();
    let mut frames = Vec::new();
    for sequence in 1..=count {
        let typed = TerminalData::new(
            run.clone(),
            sequence,
            TerminalDirection::Input,
            vec![b'a' + sequence as u8],
        )
        .unwrap();
        let (_, input) = terminal_frames(&typed).unwrap();
        rig.gateway
            .submit_input(&run, &writer.connection_id, input.clone())
            .await
            .unwrap();
        frames.push(input);
    }
    frames
}

/// Types the Run's keystrokes at the gateway of `rig` and the Station is linked at the other one.
#[tokio::test(flavor = "multi_thread")]
async fn ha_input_typed_at_a_reaches_the_station_linked_at_b_in_order_and_the_link_is_noted() {
    let rig = rig().await;
    let second = second_gateway(&rig).await;
    register_for(&rig, "run-hq", "hq").await;
    register_for(&rig, "run-worker", "worker").await;
    let station = identity();
    let base = second.base.clone();
    let offer = offer(&base, "worker", &station).await;
    let (orders, taken) = mpsc::channel();
    let stop = Arc::new(AtomicBool::new(false));
    let linked = {
        let (stop, offer) = (Arc::clone(&stop), offer.clone());
        tokio::task::spawn_blocking(move || {
            connect(&base, &offer, &station, "worker", |sealed| {
                let watching = Arc::clone(&stop);
                serve(sealed, &offer, Script { orders }, |mux| {
                    hold(mux, &watching)
                });
            })
        })
    };
    // Typed first, so it would be taken first if the link took whatever came.
    type_into(&rig, "run-hq", b"for hq\r").await;
    let typed = type_many(&rig, "run-worker", 20).await;
    let received = tokio::task::spawn_blocking(move || {
        let mut got = Vec::new();
        for _ in 0..20 {
            got.push(taken.recv_timeout(WAIT).unwrap());
        }
        let more = taken.recv_timeout(Duration::from_millis(1_000)).ok();
        (got, more)
    })
    .await
    .unwrap();
    let (got, more) = received;
    assert!(more.is_none(), "nothing else reached the Station: {more:?}");
    for (order, _) in &got {
        assert_eq!(
            *order,
            Order::Input {
                operation_id: "G".to_owned(),
                mission_id: "mission-g".to_owned(),
                run_id: "run-worker".to_owned(),
            },
            "the Station's own Run's input, and not hq's"
        );
    }
    let frames: Vec<Vec<u8>> = got.into_iter().map(|(_, frame)| frame).collect();
    assert_eq!(frames, typed, "each once, in the order typed");
    // The Registry says where the Station is linked while it is.
    let at = rig
        .served
        .registry
        .factor_get("station-link-up", "worker")
        .unwrap()
        .expect("the link is noted");
    let at: serde_json::Value = serde_json::from_str(&at).unwrap();
    assert_eq!(
        at["gateway"].as_str().unwrap(),
        second.gateway.relay().unwrap().instance()
    );
    stop.store(true, Ordering::SeqCst);
    linked.await.unwrap();
    let started = std::time::Instant::now();
    while rig
        .served
        .registry
        .factor_get("station-link-up", "worker")
        .unwrap()
        .is_none_or(|note| note != "{}")
    {
        assert!(
            started.elapsed() < WAIT,
            "the note of a link that ended is taken away"
        );
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    // hq's input still waits for hq, wherever hq asks.
    let for_hq = second
        .gateway
        .receive_agent_input_for("hq", Duration::from_secs(3))
        .await
        .expect("hq's input waited for hq");
    assert_eq!(for_hq.run_id.as_str(), "run-hq");
}

/// What the Registry holds as the note of `station`'s link.
fn link_note(rig: &Rig, station: &str) -> Option<serde_json::Value> {
    rig.served
        .registry
        .factor_get("station-link-up", station)
        .unwrap()
        .map(|text| serde_json::from_str(&text).unwrap())
}

#[tokio::test(flavor = "multi_thread")]
async fn the_end_of_an_old_link_does_not_take_away_the_note_of_a_new_one_at_the_same_gateway() {
    let rig = rig().await;
    let first = rig.gateway.note_link_up("worker");
    // The Station links again, to the same gateway, before the old link is seen to have ended.
    let second = rig.gateway.note_link_up("worker");
    assert_ne!(first, second, "each link has an id of its own");
    rig.gateway.note_link_down("worker", &first);
    assert_eq!(
        link_note(&rig, "worker").expect("still noted")["link"],
        second.as_str(),
        "the old link's end leaves the new link's note"
    );
    rig.gateway.note_link_down("worker", &second);
    assert_eq!(link_note(&rig, "worker"), Some(serde_json::json!({})));
}

/// Plants input in `station:`, the post of the Runs no Station holds, as an older gateway left it.
async fn leave_unowned_input(rig: &Rig) {
    let relay = rig.gateway.relay().unwrap();
    relay
        .send(
            "station:",
            &crate::relay::MailBody::AgentInput {
                operation: "G".to_owned(),
                mission: "mission-g".to_owned(),
                run: "run-left".to_owned(),
                frame: b"left".to_vec(),
            },
        )
        .await
        .unwrap();
}

#[cfg(feature = "cli")]
#[tokio::test(flavor = "multi_thread")]
async fn a_certified_station_never_takes_the_input_left_in_the_post_of_unowned_runs() {
    let root = certified::root();
    let trust = pinned(&root);
    let rig = rig_with(ROLES, move |gateway| gateway.secret_trust(trust)).await;
    leave_unowned_input(&rig).await;
    let other = certified::credential(&root, "hq", 3);
    assert_eq!(
        certified::next_input(&rig.served.base, &other)
            .await
            .status(),
        StatusCode::NO_CONTENT,
        "a certified Station takes its own post and no other"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn a_caller_of_the_shared_token_naming_no_station_drains_the_post_of_unowned_runs() {
    let rig = rig().await;
    leave_unowned_input(&rig).await;
    // A Station that names itself is given its own post and what is left in the other one too.
    let drained = reqwest::Client::new()
        .get(format!(
            "{}/v1/station/inputs/next?wait_ms=500&station=worker",
            rig.served.base
        ))
        .bearer_auth(STATION_TOKEN)
        .send()
        .await
        .unwrap();
    assert_eq!(drained.status(), StatusCode::OK);
    assert_eq!(
        drained.headers()["x-ai6-run-id"].to_str().unwrap(),
        "run-left"
    );
}

/// A self-signed certificate for the loopback, as a server's TLS settings, and the pin a Station
/// dials it with.
fn webtransport_tls() -> (
    Arc<rustls::ServerConfig>,
    coqui_transport_web::CertificatePin,
) {
    use sha2::{Digest, Sha256};

    let key = rcgen::KeyPair::generate().unwrap();
    let mut params = rcgen::CertificateParams::new(vec!["localhost".into()]).unwrap();
    params.not_before = time::OffsetDateTime::now_utc() - time::Duration::minutes(1);
    params.not_after = params.not_before + time::Duration::days(1);
    let certificate = params.self_signed(&key).unwrap();
    let pin =
        coqui_transport_web::CertificatePin::from_bytes(Sha256::digest(certificate.der()).into());
    let tls = Arc::new(
        crate::tls_server_config(certificate.pem().as_bytes(), key.serialize_pem().as_bytes())
            .unwrap(),
    );
    (tls, pin)
}

/// What `GET /v1/links` answers at `base`.
async fn document(base: &str) -> LinkDocument {
    let response = reqwest::Client::new()
        .get(format!("{base}/v1/links"))
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(
        response.headers()["content-type"],
        ai6::wire::link::GUATIAO_MEDIA_TYPE
    );
    decode(&response.bytes().await.unwrap()).expect("a guatiao value")
}

#[tokio::test(flavor = "multi_thread")]
async fn the_link_document_offers_webtransport_only_while_the_gateway_listens_for_it() {
    let rig = rig().await;
    let websocket_only = LinkDocument {
        transports: vec![Transport::WebSocket],
    };
    assert_eq!(document(&rig.served.base).await, websocket_only);

    let (tls, _) = webtransport_tls();
    let listener = rig
        .gateway
        .start_station_webtransport("127.0.0.1:0".parse().unwrap(), tls)
        .unwrap();
    let port = listener.local_addr().port();
    assert_eq!(
        document(&rig.served.base).await,
        LinkDocument {
            transports: vec![Transport::WebTransport { port }, Transport::WebSocket],
        }
    );
    drop(listener);
    assert_eq!(
        document(&rig.served.base).await,
        websocket_only,
        "a listener that is gone is no longer offered"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn a_station_on_webtransport_publishes_a_run_and_takes_a_control() {
    let rig = rig().await;
    let station = identity();
    let base = rig.served.base.clone();
    let offer = offer(&base, "worker", &station).await;
    let (tls, pin) = webtransport_tls();
    let listener = rig
        .gateway
        .start_station_webtransport("127.0.0.1:0".parse().unwrap(), tls)
        .unwrap();
    let address = listener.local_addr();
    let (orders, taken) = mpsc::channel();
    let (published, published_at) = tokio::sync::oneshot::channel();
    let stop = Arc::new(AtomicBool::new(false));
    let linked = {
        let (stop, offer) = (Arc::clone(&stop), offer.clone());
        tokio::task::spawn_blocking(move || {
            let mut transport = TransportLimits::default();
            transport.max_message = auth::MAX_PROOF_MESSAGE;
            let channel = coqui_transport_web::webtransport::Dialer::builder(vec![pin])
                .limits(transport)
                .build()
                .unwrap()
                .dial(
                    Kind::WebTransport,
                    &format!("https://{address}/v1/links/station")
                        .parse()
                        .unwrap(),
                    WAIT,
                )
                .unwrap();
            let result = welcomed(false, &channel, &offer, &station, "worker", |sealed| {
                serve(sealed, &offer, Script { orders }, |mux| {
                    let stream = mux.open(DIPTEL).unwrap();
                    let registered = publish(
                        &stream,
                        &Publish::Register(RunRegistration {
                            operation_id: "G".to_owned(),
                            mission_id: "mission-g".to_owned(),
                            run_id: "run-wt".to_owned(),
                            mission: None,
                            station: None,
                        }),
                    );
                    assert_eq!(registered.status, 201);
                    let frame: Vec<u8> = (0..=255).collect();
                    assert_eq!(publish(&stream, &terminal("run-wt", 1, &frame)).status, 202);
                    let _ = published.send(());
                    hold(mux, &stop);
                });
            });
            channel.close();
            result
        })
    };
    tokio::time::timeout(WAIT, published_at)
        .await
        .expect("the Station published over WebTransport")
        .unwrap();

    let asked = ask(
        &rig.served,
        &rig.served.operator,
        "G",
        "mission-g",
        json!({"action": "cancel", "idempotency_key": "cancel-wt"}),
    )
    .await;
    assert_eq!(asked.status(), StatusCode::ACCEPTED);
    let queued: serde_json::Value = asked.json().await.unwrap();
    let control_id = queued["control_id"].as_str().unwrap().to_owned();
    let (order, frame) = tokio::task::spawn_blocking(move || taken.recv_timeout(WAIT).unwrap())
        .await
        .unwrap();
    assert_eq!(order, Order::Control);
    let mut receiver = FrameReceiver::new();
    let template = MissionControl::new(
        ControlId::new("schema").unwrap(),
        OperationId::new("schema").unwrap(),
        MissionId::new("schema").unwrap(),
        ai6_diptel::ControlAction::Cancel,
    );
    receiver
        .accept(&ai6_diptel::control_frames(&template).unwrap().0)
        .unwrap();
    match receiver.accept(&frame).unwrap() {
        Some(IncomingFrame::Control(control)) => {
            assert_eq!(control.control_id().as_str(), control_id);
        }
        other => panic!("expected the control, got {other:?}"),
    }
    let mut state = String::new();
    for _ in 0..100 {
        state = control_status(&rig, &control_id).await;
        if state == "applied" {
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    assert_eq!(state, "applied");

    stop.store(true, Ordering::SeqCst);
    assert!(linked.await.unwrap().is_some());
}
