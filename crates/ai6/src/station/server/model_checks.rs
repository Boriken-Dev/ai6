//! Whether the model a route names is loaded: the check a route may carry (`model_check`).
//!
//! A gateway or a host may list models it does not hold (a GPU keeps one at a time), and a Run
//! sent there fails at its first turn. A route that names a [`ModelCheck`] is asked before it is
//! weighed for work; one whose model is not there is closed with the reason, so the next route
//! or Agent takes the work, and it opens again once the check passes.
//!
//! The answer stands for `[roster.model_check] every` seconds (0 asks at every weighing, and
//! there is no least value). A check that cannot run or does not answer within `[accounts]
//! model_probe_timeout` counts as the model being unavailable. The credential comes the way a
//! look at the models gets it ([`models::with_route`]): the route's own `env` and secrets,
//! leased for the check alone and revoked after it. It is sent only as the bearer token of the
//! gateway the route names, and neither it nor anything the other end answered reaches a reason
//! or a log line.

use std::collections::BTreeMap;
use std::sync::Mutex;
use std::time::Duration;

use serde::Deserialize;

use super::{DaemonState, models};
use crate::bounds::TimeLimit;
use crate::directorates::m::roster::{Agent, AgentRoute, ModelCheck};
use crate::directorates::q::outbound::SecretSet;

/// The variables a route's gateway address may be in, the Anthropic one first.
const BASE_URLS: [&str; 2] = ["ANTHROPIC_BASE_URL", "OPENAI_BASE_URL"];
/// The variables a route's gateway key may be in.
const KEYS: [&str; 3] = [
    "ANTHROPIC_AUTH_TOKEN",
    "ANTHROPIC_API_KEY",
    "OPENAI_API_KEY",
];
/// What the last check of each route found.
#[derive(Default)]
pub(super) struct Checks(Mutex<BTreeMap<String, Checked>>);

#[derive(Clone)]
struct Checked {
    at: f64,
    /// Why the model is not there; `None` when it is.
    refusal: Option<String>,
}

impl Checks {
    /// The answer kept for `key` while it stands at `now`: `every` seconds.
    fn standing(&self, key: &str, now: f64, every: Duration) -> Option<Checked> {
        let kept = self.0.lock().ok()?.get(key)?.clone();
        (now - kept.at < every.as_secs_f64()).then_some(kept)
    }

    /// Keeps `found` for `key`, and returns what it replaced.
    fn put(&self, key: String, found: Checked) -> Option<Checked> {
        self.0.lock().ok()?.insert(key, found)
    }
}

/// Why `route`'s model is not available, when its check says so; `None` when it is, or when the
/// route names no check. A check made within `[roster.model_check] every` seconds is not made
/// again. Blocks for at most `[accounts] model_probe_timeout` seconds.
pub(super) fn refusal(state: &DaemonState, agent: &Agent, route: &AgentRoute) -> Option<String> {
    let kind = route.model_check?;
    let key = format!(
        "{}/{}/{}",
        agent.id,
        route.reference(),
        ai6_diptel::word_of(&kind)
    );
    let now = state.clock.now() as f64;
    let every = state.roster.settings().model_check.every.0;
    if let Some(kept) = state.models.checks.standing(&key, now, every) {
        return kept.refusal;
    }
    let found = ask(state, agent, route, kind);
    let before = state.models.checks.put(
        key,
        Checked {
            at: now,
            refusal: found.clone(),
        },
    );
    // A change is logged once, on the thread that weighs the route.
    let was = before.as_ref().map(|before| before.refusal.as_ref());
    match (&found, was) {
        (Some(reason), Some(Some(earlier))) if reason == earlier => {}
        (Some(reason), _) => tracing::warn!(
            agent = %agent.id,
            route = %route.reference(),
            "the model of this route is not available: {reason}"
        ),
        (None, Some(Some(_))) => tracing::info!(
            agent = %agent.id,
            route = %route.reference(),
            "the model of this route is available again"
        ),
        (None, _) => {}
    }
    found
}

/// Asks the check of `route` now, within the probe timeout.
fn ask(state: &DaemonState, agent: &Agent, route: &AgentRoute, kind: ModelCheck) -> Option<String> {
    let timeout = state.station.limits().accounts.model_probe_timeout;
    let holder = format!(
        "check-{}-{}-{}",
        agent.id,
        route.handler,
        route.model.as_deref().unwrap_or("-")
    );
    let (state, agent, route) = (state.clone(), agent.clone(), route.clone());
    let probe: Box<dyn FnOnce() -> Option<String> + Send> =
        Box::new(move || run(&state, &agent, &route, kind, &holder, timeout));
    models::within(probe, timeout).unwrap_or_else(|| {
        Some(match timeout.get() {
            Some(limit) => format!(
                "its model check did not answer within {} s",
                limit.as_secs_f64()
            ),
            None => "its model check did not answer".to_owned(),
        })
    })
}

fn run(
    state: &DaemonState,
    agent: &Agent,
    route: &AgentRoute,
    kind: ModelCheck,
    holder: &str,
    timeout: TimeLimit,
) -> Option<String> {
    let asked = models::with_route(state, agent, route, holder, |environment, leased| {
        let found = match kind {
            ModelCheck::Models | ModelCheck::Readiness => {
                gateway(&environment, route.model.as_deref(), kind, timeout)
            }
            ModelCheck::Completion => completion(state, route, environment),
        };
        found.map(|reason| scrub(&reason, leased))
    });
    match asked {
        Ok(found) => found,
        Err(reason) => Some(reason),
    }
}

/// `reason` with every leased value taken out, as the Station does for what a Run may post.
fn scrub(reason: &str, leased: &[String]) -> String {
    SecretSet::new(leased.iter().cloned(), 1).redact(reason)
}

/// The route's handler asks its model one line.
fn completion(
    state: &DaemonState,
    route: &AgentRoute,
    environment: BTreeMap<String, String>,
) -> Option<String> {
    let handler = match state
        .plugins
        .handler_from_settings(&route.handler, &route.handler_settings)
    {
        Ok(handler) => handler,
        Err(_) => return Some("its handler is not on this Station".to_owned()),
    };
    match handler.check_model(environment, route.model.clone()) {
        Ok(found) => found,
        Err(error) => Some(format!("its handler failed: {error}")),
    }
}

/// What a gateway's `/v1/models` answers: the models it lists.
#[derive(Deserialize)]
struct Listing {
    #[serde(default)]
    data: Vec<Listed>,
}

#[derive(Deserialize)]
struct Listed {
    id: String,
}

/// `/v1/models` of the gateway at `base`, which `OPENAI_BASE_URL` already ends in `/v1` for.
fn models_url(base: &str) -> String {
    let base = base.trim_end_matches('/');
    if base.ends_with("/v1") {
        format!("{base}/models")
    } else {
        format!("{base}/v1/models")
    }
}

/// `/health/readiness` of the gateway at `base`, which is not under `/v1`.
fn readiness_url(base: &str) -> String {
    let base = base.trim_end_matches('/');
    let root = base.strip_suffix("/v1").unwrap_or(base);
    format!("{root}/health/readiness")
}

/// Asks the gateway the route names; its answer is read, never repeated.
fn gateway(
    environment: &BTreeMap<String, String>,
    model: Option<&str>,
    kind: ModelCheck,
    timeout: TimeLimit,
) -> Option<String> {
    let Some(base) = BASE_URLS
        .iter()
        .filter_map(|name| environment.get(*name))
        .map(|value| value.trim())
        .find(|value| !value.is_empty())
    else {
        return Some(
            "the route sets neither ANTHROPIC_BASE_URL nor OPENAI_BASE_URL, so there is no \
             gateway to ask"
                .to_owned(),
        );
    };
    if !(base.starts_with("http://") || base.starts_with("https://")) {
        return Some("the route's base URL is not an http or https address".to_owned());
    }
    let url = match kind {
        ModelCheck::Readiness => readiness_url(base),
        _ => models_url(base),
    };
    let key = KEYS
        .iter()
        .filter_map(|name| environment.get(*name))
        .find(|value| !value.is_empty());
    let config = ureq::config::Config::builder()
        .timeout_global(timeout.get())
        .http_status_as_error(false)
        .build();
    // The route's own certificate authority file adds to the system's trust, as it does for the
    // route's harness.
    let network = match ["SSL_CERT_FILE", "NODE_EXTRA_CA_CERTS"]
        .iter()
        .filter_map(|name| environment.get(*name))
        .find(|value| !value.is_empty())
    {
        Some(file) => match crate::http::Network::trusting_file(std::path::Path::new(file)) {
            Ok(network) => network,
            Err(_) => return Some("the route's certificate authority file cannot be read".into()),
        },
        None => crate::http::Network::system(),
    };
    let agent = network.agent(config);
    let mut request = agent.get(&url);
    if let Some(key) = key {
        request = request.header("Authorization", format!("Bearer {key}"));
    }
    let mut response = match request.call() {
        Ok(response) => response,
        Err(ureq::Error::Timeout(_)) => return Some("the gateway did not answer in time".into()),
        Err(_) => return Some("the gateway could not be reached".to_owned()),
    };
    let status = response.status().as_u16();
    if !(200..300).contains(&status) {
        return Some(format!("the gateway answered {status}"));
    }
    if kind == ModelCheck::Readiness {
        return None;
    }
    // A route that names no model has none to look for: the list answering is all there is.
    let model = model?;
    let listing = response
        .body_mut()
        .read_to_string()
        .ok()
        .and_then(|body| serde_json::from_str::<Listing>(&body).ok());
    match listing {
        Some(listing) if listing.data.iter().any(|listed| listed.id == model) => None,
        Some(_) => Some(format!("the gateway lists no model {model:?}")),
        None => Some("the gateway's list of models could not be read".to_owned()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_base_with_or_without_v1_gives_the_same_two_addresses() {
        for base in [
            "https://gw.example",
            "https://gw.example/",
            "https://gw.example/v1",
        ] {
            assert_eq!(models_url(base), "https://gw.example/v1/models", "{base}");
            assert_eq!(
                readiness_url(base),
                "https://gw.example/health/readiness",
                "{base}"
            );
        }
    }

    #[test]
    fn a_reason_carries_none_of_the_leased_values() {
        let leased = vec!["fake-key-1".to_owned(), String::new(), "other".to_owned()];
        assert_eq!(
            scrub("bad fake-key-1 and other", &leased),
            "bad [redacted] and [redacted]"
        );
    }
}

#[cfg(test)]
pub(super) mod gateway_tests {
    //! Routes with a model check, against loopback stand-ins for a gateway: no model is asked and
    //! no quota is spent.

    use std::io::{Read, Write};
    use std::net::{TcpListener, TcpStream};
    use std::path::Path;
    use std::sync::atomic::{AtomicBool, AtomicI64, Ordering};
    use std::sync::{Arc, Mutex};
    use std::time::Duration;

    use super::super::accounts::testing::MISSING;
    use super::super::tests::limited_state;
    use super::super::{DaemonState, routes};
    use crate::bounds::TimeLimit;

    const START: i64 = 1_790_000_000;
    /// The key the loadout hands the route, which no answer or log may carry.
    const KEY: &str = "fake-gateway-0451";

    /// What the stand-in serves, and what it saw.
    #[derive(Default)]
    struct Served {
        models: Vec<String>,
        ready: bool,
        /// Each request line, and the `Authorization` header it came with.
        seen: Vec<(String, String)>,
        /// Hold every request without answering.
        hang: bool,
    }

    struct Gateway {
        address: String,
        served: Arc<Mutex<Served>>,
        stop: Arc<AtomicBool>,
        port: u16,
    }

    impl Gateway {
        fn start() -> Self {
            let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
            let port = listener.local_addr().unwrap().port();
            let served = Arc::new(Mutex::new(Served::default()));
            let stop = Arc::new(AtomicBool::new(false));
            let (seen, stopping) = (served.clone(), stop.clone());
            std::thread::spawn(move || {
                for stream in listener.incoming() {
                    if stopping.load(Ordering::SeqCst) {
                        return;
                    }
                    if let Ok(stream) = stream {
                        let seen = seen.clone();
                        std::thread::spawn(move || answer(stream, &seen));
                    }
                }
            });
            Self {
                address: format!("http://127.0.0.1:{port}"),
                served,
                stop,
                port,
            }
        }

        fn list(&self, models: &[&str]) {
            self.served.lock().unwrap().models = models.iter().map(|m| (*m).to_owned()).collect();
        }

        fn requests(&self) -> usize {
            self.served.lock().unwrap().seen.len()
        }
    }

    impl Drop for Gateway {
        fn drop(&mut self) {
            self.stop.store(true, Ordering::SeqCst);
            let _ = TcpStream::connect(("127.0.0.1", self.port));
        }
    }

    /// Answers like a gateway that wants `KEY`: a wrong or missing key is refused with a body
    /// that repeats what it was sent, as a careless gateway would.
    fn answer(mut stream: TcpStream, served: &Mutex<Served>) {
        let mut head = Vec::new();
        let mut byte = [0u8; 1];
        while !head.ends_with(b"\r\n\r\n") {
            if stream.read(&mut byte).unwrap_or(0) == 0 {
                return;
            }
            head.push(byte[0]);
        }
        let head = String::from_utf8_lossy(&head).into_owned();
        let line = head.lines().next().unwrap_or_default().to_owned();
        let auth = head
            .lines()
            .find_map(|header| {
                let (name, value) = header.split_once(':')?;
                name.eq_ignore_ascii_case("authorization")
                    .then(|| value.trim().to_owned())
            })
            .unwrap_or_default();
        let (listed, ready, hang) = {
            let mut served = served.lock().unwrap();
            served.seen.push((line.clone(), auth.clone()));
            (served.models.clone(), served.ready, served.hang)
        };
        if hang {
            std::thread::sleep(Duration::from_secs(30));
            return;
        }
        let (status, body) = if auth != format!("Bearer {KEY}") {
            (
                "401 Unauthorized",
                format!("{{\"error\":\"bad key {auth}\"}}"),
            )
        } else if line.starts_with("GET /health/readiness ") {
            if ready {
                ("200 OK", "{\"status\":\"connected\"}".to_owned())
            } else {
                ("503 Service Unavailable", format!("down for {auth}"))
            }
        } else if line.starts_with("GET /v1/models ") {
            let data: Vec<String> = listed
                .iter()
                .map(|id| format!("{{\"id\":\"{id}\"}}"))
                .collect();
            ("200 OK", format!("{{\"data\":[{}]}}", data.join(",")))
        } else {
            ("404 Not Found", format!("nothing at {line} for {auth}"))
        };
        let _ = write!(
            stream,
            "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
            body.len()
        );
    }

    fn state_for(root: &Path, roster: &str, agents: &str) -> (DaemonState, Arc<AtomicI64>) {
        let (mut state, now) = limited_state(root, roster, agents, START);
        state.station = state
            .station
            .clone()
            .into_builder()
            .loadouts(
                crate::directorates::q::LoadoutCatalog::from_text(
                    crate::bootstrap::format::Format::Toml,
                    "[secret.gateway]\nenv = \"ANTHROPIC_AUTH_TOKEN\"\n",
                )
                .unwrap()
                .into_builder()
                .default_secret_provider("fake-secrets")
                .build(),
            )
            .account_homes(root.join("homes"))
            .build();
        (state, now)
    }

    /// An Agent whose preferred route is checked by `check` against `gateway`, with a backup.
    fn agents(gateway: &Gateway, check: &str, model: &str) -> String {
        format!(
            "[agent.007]\nbalance = \"priority\"\n\
             [[agent.007.route]]\nhandler = \"mock-pooled\"\nmodel = \"{model}\"\npriority = 5\n\
             secrets = [\"gateway\"]\nmodel_check = \"{check}\"\n\
             env = {{ ANTHROPIC_BASE_URL = \"{}\" }}\n\
             [[agent.007.route]]\nhandler = \"mock-pooled\"\nmodel = \"backup\"\npriority = 1\n",
            gateway.address
        )
    }

    fn place() -> routes::Place<'static> {
        routes::Place {
            refuses: &|_| None,
            clearance: None,
            review: false,
            loadouts: &[],
            private: None,
        }
    }

    /// The model of the route a Run would take, or why none has room.
    fn chosen(state: &DaemonState) -> Result<String, String> {
        let agent = state.roster.agent(Some("G"), "007").unwrap();
        routes::choose(state, Some("G"), &agent, &place())
            .map(|on| on.route.model.unwrap_or_default())
    }

    fn advance(now: &AtomicI64, seconds: i64) {
        now.fetch_add(seconds, Ordering::SeqCst);
    }

    #[test]
    fn a_missing_model_falls_through_to_the_backup_route_and_comes_back_when_the_model_does() {
        let root = tempfile::tempdir().unwrap();
        let gateway = Gateway::start();
        let (state, now) = state_for(root.path(), "", &agents(&gateway, "models", "local-27b"));

        gateway.list(&["other"]);
        assert_eq!(chosen(&state).unwrap(), "backup", "the model is not loaded");
        assert_eq!(gateway.requests(), 1);

        // It loads, but the answer stands for 60 s: the route stays closed, with no new request.
        gateway.list(&["other", "local-27b"]);
        advance(&now, 59);
        assert_eq!(chosen(&state).unwrap(), "backup");
        assert_eq!(gateway.requests(), 1, "an answer is kept, not asked again");

        advance(&now, 1);
        assert_eq!(
            chosen(&state).unwrap(),
            "local-27b",
            "back when the model is"
        );
        assert_eq!(gateway.requests(), 2);

        // It leaves again.
        gateway.list(&["other"]);
        advance(&now, 60);
        assert_eq!(chosen(&state).unwrap(), "backup");
        let seen = gateway.served.lock().unwrap().seen.clone();
        assert!(
            seen.iter()
                .all(|(line, auth)| line.starts_with("GET /v1/models ")
                    && *auth == format!("Bearer {KEY}")),
            "{seen:?}"
        );
    }

    #[test]
    fn an_agent_whose_only_route_has_no_model_has_no_room_and_says_why() {
        let root = tempfile::tempdir().unwrap();
        let gateway = Gateway::start();
        let only = format!(
            "[agent.007]\n[[agent.007.route]]\nhandler = \"mock-pooled\"\nmodel = \"local-27b\"\n\
             secrets = [\"gateway\"]\nmodel_check = \"models\"\n\
             env = {{ ANTHROPIC_BASE_URL = \"{}\" }}\n\
             [agent.008]\n[[agent.008.route]]\nhandler = \"mock-pooled\"\nmodel = \"plain\"\n",
            gateway.address
        );
        let (state, now) = state_for(root.path(), "", &only);
        gateway.list(&[]);
        let hold = |agent: &str| {
            let agent = state.roster.agent(Some("G"), agent).unwrap();
            routes::hold(&state, Some("G"), &agent)
        };
        let waits = hold("007").expect("no route of Agent 007 has room");
        assert!(
            waits.contains("its model is not available")
                && waits.contains("lists no model \"local-27b\""),
            "{waits}"
        );
        assert_eq!(hold("008"), None, "the next qualified Agent takes the work");
        gateway.list(&["local-27b"]);
        advance(&now, 60);
        assert_eq!(hold("007"), None, "and Agent 007 has room again");
    }

    /// The check sends the route's secret where the route's variables say, whatever pool serves the route: nothing is
    /// asked until a person with the right to the secrets has saved them.
    #[test]
    fn a_route_a_pool_serves_is_not_checked_at_an_address_nobody_with_the_right_saved() {
        for reviewed in [false, true] {
            let root = tempfile::tempdir().unwrap();
            let gateway = Gateway::start();
            gateway.list(&["local-27b"]);
            let mut agents = agents(&gateway, "models", "local-27b");
            if reviewed {
                agents = agents.replace(
                    "balance = \"priority\"\n",
                    "balance = \"priority\"\nreviewed_env = [\"ANTHROPIC_BASE_URL\"]\n",
                );
            }
            let (mut state, _now) = state_for(root.path(), "", &agents);
            state.station = state
                .station
                .clone()
                .into_builder()
                .loadouts(
                    crate::directorates::q::LoadoutCatalog::from_text(
                        crate::bootstrap::format::Format::Toml,
                        "[secret.gateway]\nenv = \"ANTHROPIC_AUTH_TOKEN\"\n\
                         [pool.team]\nhandler = \"mock-pooled\"\n\
                         [pool.team.account.alpha]\nkind = \"claude-oauth-token\"\n\
                         secret = \"env-alpha\"\n",
                    )
                    .unwrap()
                    .into_builder()
                    .default_secret_provider("fake-secrets")
                    .build(),
                )
                .build();
            state.config.follow_reviewed_writes();
            let agent = state.roster.agent(Some("G"), "007").unwrap();
            let routed = agent.on_route(&agent.routes[0]);
            assert_ne!(
                super::super::accounts::source_of(&state, Some("G"), &routed),
                super::super::accounts::Source::Unpooled,
                "a pool serves the route"
            );
            let taken = if reviewed { "local-27b" } else { "backup" };
            assert_eq!(chosen(&state).unwrap(), taken);
            assert_eq!(gateway.requests(), usize::from(reviewed));
            let waits = routes::survey(&state, Some("G"), &agent, &place()).reasons();
            assert_eq!(waits.contains("ANTHROPIC_BASE_URL"), !reviewed, "{waits}");
            assert!(!waits.contains(&gateway.address), "no value: {waits}");
        }
    }

    #[test]
    fn the_interval_is_a_roster_setting_with_no_floor() {
        let root = tempfile::tempdir().unwrap();
        let gateway = Gateway::start();
        let (state, _now) = state_for(
            root.path(),
            "\n[roster.model_check]\nevery = 0\n",
            &agents(&gateway, "models", "local-27b"),
        );
        gateway.list(&[]);
        for round in 1..=3 {
            assert_eq!(chosen(&state).unwrap(), "backup");
            assert_eq!(
                gateway.requests(),
                round,
                "every = 0 asks at every weighing"
            );
        }
        gateway.list(&["local-27b"]);
        assert_eq!(chosen(&state).unwrap(), "local-27b", "no wait at all");
    }

    #[test]
    fn a_readiness_check_follows_the_gateways_health() {
        let root = tempfile::tempdir().unwrap();
        let gateway = Gateway::start();
        let (state, now) = state_for(root.path(), "", &agents(&gateway, "readiness", "local-27b"));
        assert_eq!(chosen(&state).unwrap(), "backup");
        gateway.served.lock().unwrap().ready = true;
        advance(&now, 60);
        assert_eq!(chosen(&state).unwrap(), "local-27b");
        let seen = gateway.served.lock().unwrap().seen.clone();
        assert!(
            seen.iter()
                .all(|(line, _)| line.starts_with("GET /health/readiness ")),
            "{seen:?}"
        );
    }

    #[test]
    fn a_gateway_that_cannot_be_reached_or_never_answers_counts_as_missing() {
        let root = tempfile::tempdir().unwrap();
        let gateway = Gateway::start();
        let (mut state, _now) = state_for(root.path(), "", &agents(&gateway, "models", "m"));
        // Nothing listens on a port that was just released.
        let closed = TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let address = format!("http://127.0.0.1:{}", closed.local_addr().unwrap().port());
        drop(closed);
        let other = tempfile::tempdir().unwrap();
        let (dead, _) = state_for(
            other.path(),
            "",
            &agents(&gateway, "models", "m").replace(&gateway.address, &address),
        );
        assert_eq!(
            chosen(&dead).unwrap(),
            "backup",
            "the backup route takes the work"
        );
        let waits = {
            let agent = dead.roster.agent(Some("G"), "007").unwrap();
            routes::survey(&dead, Some("G"), &agent, &place()).reasons()
        };
        assert!(
            waits.contains("the gateway could not be reached"),
            "{waits}"
        );

        gateway.served.lock().unwrap().hang = true;
        let mut limits = state.station.limits().clone();
        limits.accounts.model_probe_timeout = TimeLimit::at(Duration::from_millis(200));
        state.station = state.station.clone().into_builder().limits(limits).build();
        assert_eq!(chosen(&state).unwrap(), "backup");
        let agent = state.roster.agent(Some("G"), "007").unwrap();
        let waits = routes::survey(&state, Some("G"), &agent, &place()).reasons();
        assert!(waits.contains("did not answer"), "{waits}");
    }

    #[test]
    fn a_completion_check_asks_the_handler_and_a_handler_that_cannot_ask_is_unavailable() {
        let root = tempfile::tempdir().unwrap();
        let agents = "[agent.007]\nbalance = \"priority\"\n\
             [[agent.007.route]]\nhandler = \"mock-pooled\"\nmodel = \"completion-27b\"\n\
             priority = 5\nmodel_check = \"completion\"\n\
             [[agent.007.route]]\nhandler = \"mock-agent\"\nmodel = \"cannot-ask\"\n\
             priority = 4\nmodel_check = \"completion\"\n\
             [[agent.007.route]]\nhandler = \"mock-pooled\"\nmodel = \"backup\"\npriority = 1\n";
        let (state, now) = state_for(root.path(), "", agents);
        MISSING.lock().unwrap().insert("completion-27b".to_owned());
        assert_eq!(chosen(&state).unwrap(), "backup");
        let agent = state.roster.agent(Some("G"), "007").unwrap();
        let waits = routes::survey(&state, Some("G"), &agent, &place()).reasons();
        assert!(waits.contains("completion-27b is not loaded"), "{waits}");
        assert!(
            waits.contains("cannot ask its model a one-line question"),
            "{waits}"
        );

        MISSING.lock().unwrap().remove("completion-27b");
        advance(&now, 60);
        assert_eq!(chosen(&state).unwrap(), "completion-27b");
    }

    #[test]
    fn a_route_with_no_check_is_never_asked() {
        let root = tempfile::tempdir().unwrap();
        let gateway = Gateway::start();
        let plain =
            agents(&gateway, "models", "local-27b").replace("model_check = \"models\"\n", "");
        let (state, _now) = state_for(root.path(), "", &plain);
        assert_eq!(chosen(&state).unwrap(), "local-27b");
        assert_eq!(gateway.requests(), 0);
    }

    /// What the process logged since the test installed its subscriber.
    #[cfg(feature = "cli")]
    #[derive(Clone, Default)]
    pub(in crate::station::server) struct Logged(Arc<Mutex<Vec<u8>>>);

    #[cfg(feature = "cli")]
    impl Logged {
        pub(in crate::station::server) fn text(&self) -> String {
            String::from_utf8_lossy(&self.0.lock().unwrap()).into_owned()
        }
    }

    /// Every log line of this test process, from every thread: the subscriber is the process's
    /// own, installed once, so a line cannot be missed for want of a scope on its thread.
    #[cfg(feature = "cli")]
    pub(in crate::station::server) fn logged() -> &'static Logged {
        static LOGGED: std::sync::OnceLock<Logged> = std::sync::OnceLock::new();
        LOGGED.get_or_init(|| {
            let logged = Logged::default();
            let subscriber = tracing_subscriber::fmt()
                .with_writer(logged.clone())
                .with_ansi(false)
                .finish();
            tracing::subscriber::set_global_default(subscriber)
                .expect("no other test installs the process's subscriber");
            logged
        })
    }

    #[cfg(feature = "cli")]
    impl Write for Logged {
        fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
            self.0.lock().unwrap().extend_from_slice(bytes);
            Ok(bytes.len())
        }

        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }

    #[cfg(feature = "cli")]
    impl<'a> tracing_subscriber::fmt::MakeWriter<'a> for Logged {
        type Writer = Logged;

        fn make_writer(&'a self) -> Logged {
            self.clone()
        }
    }

    #[cfg(feature = "cli")]
    #[test]
    fn a_planted_key_is_in_no_answer_and_no_log() {
        let root = tempfile::tempdir().unwrap();
        let gateway = Gateway::start();
        // The gateway wants `KEY`; the route sends a wrong one, so it answers 401 with a body
        // that repeats the header it was sent, and a careless handler does the same.
        let wrong = agents(&gateway, "models", "planted-27b")
            .replace("secrets = [\"gateway\"]", "secrets = [\"wrongkey\"]")
            + "[[agent.007.route]]\nhandler = \"mock-pooled\"\nmodel = \"leaky\"\npriority = 3\n\
               secrets = [\"gateway\"]\nmodel_check = \"completion\"\n";
        let (mut state, now) = state_for(root.path(), "", &wrong);
        state.station = state
            .station
            .clone()
            .into_builder()
            .loadouts(
                crate::directorates::q::LoadoutCatalog::from_text(
                    crate::bootstrap::format::Format::Toml,
                    "[secret.gateway]\nenv = \"ANTHROPIC_AUTH_TOKEN\"\n\
                     [secret.wrongkey]\nenv = \"ANTHROPIC_AUTH_TOKEN\"\n",
                )
                .unwrap()
                .into_builder()
                .default_secret_provider("fake-secrets")
                .build(),
            )
            .build();
        let logged = logged();
        let answer = chosen(&state);
        advance(&now, 120);
        let agent = state.roster.agent(Some("G"), "007").unwrap();
        let waits = routes::survey(&state, Some("G"), &agent, &place()).reasons();

        assert_eq!(answer.unwrap(), "backup");
        assert!(waits.contains("the gateway answered 401"), "{waits}");
        let log = String::from_utf8(logged.0.lock().unwrap().clone()).unwrap();
        assert!(
            log.contains("planted-27b") && log.contains("is not available"),
            "the closing is logged: {log}"
        );
        assert!(
            waits.contains("[redacted]"),
            "the leaky handler's words: {waits}"
        );
        for secret in ["fake-wrongkey-0451", KEY] {
            assert!(!waits.contains(secret), "answer: {waits}");
            assert!(!log.contains(secret), "log: {log}");
        }
        let seen = gateway.served.lock().unwrap().seen.clone();
        assert!(
            seen.iter()
                .any(|(_, auth)| auth == "Bearer fake-wrongkey-0451"),
            "the key was really sent to the gateway: {seen:?}"
        );
        for holder in [
            "check-007-mock-pooled-planted-27b",
            "check-007-mock-pooled-leaky",
        ] {
            assert!(
                state.station.credentials.issued_for(holder).is_empty(),
                "the lease taken for a check is revoked"
            );
        }
    }
}
