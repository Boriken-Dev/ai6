//! Who a Station is to the gateway: every `/v1/station/*` request is authenticated in one place,
//! before any route runs.
//!
//! A Station proves itself with its Station certificate (`ai6-station-proof`, see
//! [`ai6::directorates::q::sealing::StationCredential`]): a root this gateway pins signed it, no
//! root has revoked it, and it names the Station. The route then sees [`StationCaller::Station`],
//! and a `station` it is asked to act for that differs from the certificate's is refused. The
//! shared Station token is the older credential and names no one: it is accepted as
//! [`StationCaller::Shared`] while [`SharedStationToken`] says so. Whether it is accepted is a
//! fact the gateway's policy judges (`facts.gateway.shared_station_token_accepted`), since any
//! holder can speak for any Station.

use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicU8, Ordering};

use ai6::directorates::registry::factors::FactorChange;
use axum::extract::{Request, State};
use axum::http::header::AUTHORIZATION;
use axum::http::{HeaderValue, StatusCode};
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};

use coqui_access_kit::secret;

use crate::{ApiError, Gateway, bearer};

/// Whether the shared Station token is accepted, set by `AI6_EXPORTS_SHARED_STATION_TOKEN`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum SharedStationToken {
    /// Accepted while the gateway pins no root, so no Station certificate could be believed; once a
    /// root is pinned it is refused. A gateway nobody has set certificates up on keeps working as
    /// it did, and says so.
    #[default]
    Auto,
    /// Accepted always (`on`): the operator's choice, judged by the policy in force.
    Allowed,
    /// Refused always (`off`).
    Refused,
}

impl SharedStationToken {
    fn code(self) -> u8 {
        match self {
            Self::Auto => 0,
            Self::Allowed => 1,
            Self::Refused => 2,
        }
    }

    fn from_code(code: u8) -> Self {
        match code {
            1 => Self::Allowed,
            2 => Self::Refused,
            _ => Self::Auto,
        }
    }

    /// The setting `text` spells: `auto`, `on` or `off`.
    #[must_use]
    pub fn parse(text: &str) -> Option<Self> {
        match text.trim().to_ascii_lowercase().as_str() {
            "auto" => Some(Self::Auto),
            "on" | "true" | "allow" => Some(Self::Allowed),
            "off" | "false" | "refuse" => Some(Self::Refused),
            _ => None,
        }
    }
}

/// Who made a `/v1/station/*` request, as the gateway authenticated it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum StationCaller {
    /// The Station its certificate names.
    Station { id: String, serial: u64 },
    /// Whoever holds the shared token: no Station in particular.
    Shared,
}

impl StationCaller {
    /// Refuses a Station named in a request that is not the caller's own. The shared token names
    /// no Station, so it may claim any.
    pub(crate) fn admits(&self, claimed: &str) -> Result<(), ApiError> {
        match self {
            Self::Station { id, .. } if id != claimed => Err(ApiError::forbidden()),
            _ => Ok(()),
        }
    }

    /// Checks the Run's registration at the gateway that received this request.
    pub(crate) async fn admits_run(
        &self,
        gateway: &Gateway,
        run: &ai6_diptel::RunId,
        route: &str,
    ) -> Result<(), ApiError> {
        if let Self::Station { id, .. } = self
            && gateway.registered_station(run).await?.as_ref() != Some(id)
        {
            return Err(Self::run_refusal(route));
        }
        Ok(())
    }

    /// Refuses a certified Station a route that acts for a person: a Station may not mint or
    /// revoke a person's bearer. The shared token keeps it.
    pub(crate) fn refuse_certified(&self, route: &str) -> Result<(), ApiError> {
        match self {
            Self::Station { .. } => Err(ApiError::refused(
                StatusCode::FORBIDDEN,
                format!("{route}: a Station may not act for a person"),
            )),
            Self::Shared => Ok(()),
        }
    }

    pub(crate) fn run_refusal(route: &str) -> ApiError {
        ApiError::refused(
            StatusCode::FORBIDDEN,
            format!("{route}: the Run belongs to another Station"),
        )
    }
}

/// The nonces of proofs the gateway has accepted lately, so a proof is used once.
#[derive(Default)]
struct Replay {
    seen: HashMap<String, f64>,
    order: VecDeque<(f64, String)>,
}

impl Replay {
    /// Takes `nonce`, kept until `expires`; false for one already taken or when `capacity` is
    /// full of nonces still kept.
    fn admit(&mut self, nonce: &str, now: f64, expires: f64, capacity: usize) -> bool {
        while let Some((until, _)) = self.order.front() {
            if *until > now {
                break;
            }
            if let Some((_, old)) = self.order.pop_front() {
                self.seen.remove(&old);
            }
        }
        if self.seen.contains_key(nonce) || self.seen.len() >= capacity {
            return false;
        }
        self.seen.insert(nonce.to_owned(), expires);
        self.order.push_back((expires, nonce.to_owned()));
        true
    }
}

/// How many `(station, serial)` pairs have already been audited in memory.
const MAX_VERIFIED_SERIALS: usize = 16_384;

#[derive(Default)]
struct VerifiedSerials {
    seen: HashSet<(String, u64)>,
    order: VecDeque<(String, u64)>,
}

impl VerifiedSerials {
    fn contains(&self, key: &(String, u64)) -> bool {
        self.seen.contains(key)
    }

    fn insert(&mut self, key: (String, u64)) {
        if self.seen.insert(key.clone()) {
            self.order.push_back(key);
            if self.order.len() > MAX_VERIFIED_SERIALS
                && let Some(oldest) = self.order.pop_front()
            {
                self.seen.remove(&oldest);
            }
        }
    }
}

/// What the gateway keeps to authenticate Stations.
pub(crate) struct StationAuth {
    /// The [`SharedStationToken`] in force, as [`SharedStationToken::code`] spells it: a Station's
    /// link checks it on every recheck, so a change ends the links the shared token enrolled.
    shared: AtomicU8,
    replay_entries: usize,
    replay: Mutex<Replay>,
    verified_serials: Mutex<VerifiedSerials>,
    refused_said: AtomicBool,
    shared_said: AtomicBool,
}

/// How many proof nonces are kept by default; each stays for twice the clock skew.
pub const DEFAULT_REPLAY_ENTRIES: usize = 100_000;

impl Default for StationAuth {
    fn default() -> Self {
        Self::new(SharedStationToken::default(), DEFAULT_REPLAY_ENTRIES)
    }
}

impl StationAuth {
    pub(crate) fn new(shared: SharedStationToken, replay_entries: usize) -> Self {
        Self {
            shared: AtomicU8::new(shared.code()),
            replay_entries,
            replay: Mutex::default(),
            verified_serials: Mutex::default(),
            refused_said: AtomicBool::new(false),
            shared_said: AtomicBool::new(false),
        }
    }

    pub(crate) fn shared(&self) -> SharedStationToken {
        SharedStationToken::from_code(self.shared.load(Ordering::Relaxed))
    }
}

/// The family of the proof nonces the gateways of one Registry have accepted.
pub(crate) const PROOF_FAMILY: &str = "station-proof";

/// A proof nonce kept until `expires`: twice the clock skew after the time the proof says it was
/// signed, which is past the last moment any gateway accepts the proof, whatever its own clock.
#[derive(serde::Serialize, serde::Deserialize)]
struct ProofDoc {
    expires: f64,
}

impl Gateway {
    /// Takes the proof's nonce in the Registry too, so a proof one gateway accepted is refused at
    /// every other: the document `station-proof/<HMAC of station, serial and nonce>` is written
    /// only when none is there; one that opens means the proof was used. A replayed nonce answers
    /// `401`; a Registry that cannot be written, or does not answer within `[unex.relay]
    /// registry_wait`, answers `503`, since a proof that may have been used cannot be believed. A
    /// gateway that holds no relay key keeps its own table alone (and reports it while others are
    /// up, see `Relay::key_fault`).
    async fn take_proof_at_site(
        &self,
        verified: &ai6::directorates::q::sealing::VerifiedStation,
        skew: f64,
    ) -> Result<(), ApiError> {
        let Some(relay) = self.relay.clone().filter(|relay| relay.shares()) else {
            return Ok(());
        };
        let (station, serial, nonce) = (
            verified.station.clone(),
            verified.serial.to_string(),
            verified.nonce.clone(),
        );
        let expires = verified.at + 2.0 * skew;
        let taken = relay
            .within_wait(move |relay| {
                let key = relay.doc_name(PROOF_FAMILY, &[&station, &serial, &nonce])?;
                let mut fresh = false;
                relay.doc_update(PROOF_FAMILY, &key, &mut |held| {
                    fresh = held.is_none();
                    if !fresh {
                        return Ok(FactorChange::Keep);
                    }
                    serde_json::to_string(&ProofDoc { expires })
                        .map(FactorChange::Put)
                        .map_err(std::io::Error::other)
                })?;
                Ok(fresh)
            })
            .await;
        match taken {
            Ok(true) => Ok(()),
            Ok(false) => {
                tracing::info!(
                    "a Station's proof was refused: a proof is used once, and another \
                     gateway of this site took this one"
                );
                Err(ApiError::unauthorized())
            }
            Err(error) => {
                tracing::warn!(
                    "a Station's proof was refused: the Registry cannot keep its nonce: {error}"
                );
                Err(ApiError::unavailable())
            }
        }
    }

    /// How the gateway treats the shared Station token, and how many proof nonces it keeps (each
    /// for twice the clock skew; a proof is refused when they are all in use). The default is
    /// [`SharedStationToken::Auto`] and [`DEFAULT_REPLAY_ENTRIES`].
    #[must_use]
    pub fn station_auth(mut self, shared: SharedStationToken, replay_entries: usize) -> Self {
        self.station_auth = std::sync::Arc::new(StationAuth::new(shared, replay_entries));
        self
    }

    /// Changes how the gateway treats the shared Station token, for every clone of this gateway.
    /// The links the token enrolled end within `[unex.gateway] station_recheck` once it is not
    /// accepted.
    pub fn set_shared_station_token(&self, mode: SharedStationToken) {
        self.station_auth
            .shared
            .store(mode.code(), Ordering::Relaxed);
    }

    /// Whether the credential an enrolment was made with still stands: a certificate whose serial
    /// no root has revoked since, or the shared token while it is accepted.
    #[must_use]
    pub(crate) fn station_credential_stands(&self, station: &str, serial: Option<u64>) -> bool {
        match serial {
            None => self.shared_station_token_accepted(),
            Some(serial) => !self
                .secret_trust
                .is_revoked(&format!("station:{station}"), serial),
        }
    }

    /// Whether the shared Station token is accepted now.
    #[must_use]
    pub fn shared_station_token_accepted(&self) -> bool {
        match self.station_auth.shared() {
            SharedStationToken::Allowed => true,
            SharedStationToken::Refused => false,
            SharedStationToken::Auto => !self.secret_trust.pins_roots(),
        }
    }

    /// Authenticates one `/v1/station/*` request.
    async fn station_caller(
        &self,
        method: &axum::http::Method,
        uri: &axum::http::Uri,
        headers: &axum::http::HeaderMap,
    ) -> Result<StationCaller, ApiError> {
        if let Some(value) = headers.get(ai6::directorates::q::sealing::STATION_PROOF_HEADER) {
            let value = value
                .to_str()
                .map_err(|_| ApiError::unauthorized())?
                .to_owned();
            let target = uri
                .path_and_query()
                .map_or("/", |target| target.as_str())
                .to_owned();
            let method = method.as_str().to_owned();
            let (trust, registry) = (self.secret_trust.clone(), self.registry.clone());
            let now = crate::unix_timestamp()?;
            let verified = tokio::task::spawn_blocking(move || {
                // A Registry that cannot be read leaves what the gateway already knows of
                // revocations; the file it keeps them in outlives a restart.
                if let Some(registry) = &registry {
                    let _ = trust.refresh_revocations(registry.as_ref(), now);
                }
                trust.verify_station_proof(&value, &method, &target, now)
            })
            .await
            .map_err(|_| ApiError::internal())?;
            let verified = match verified {
                Ok(verified) => verified,
                Err(why) => {
                    tracing::info!(error = %why, "a Station's proof was refused");
                    return Err(ApiError::unauthorized());
                }
            };
            let skew = self.secret_trust.clock_skew();
            let admitted = self
                .station_auth
                .replay
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .admit(
                    &verified.nonce,
                    now,
                    now + 2.0 * skew,
                    self.station_auth.replay_entries,
                );
            if !admitted {
                tracing::info!(
                    "a Station's proof was refused: a proof is used once, and \
                     this one was seen or the nonces kept are all in use"
                );
                return Err(ApiError::unauthorized());
            }
            self.take_proof_at_site(&verified, skew).await?;
            return Ok(StationCaller::Station {
                id: verified.station,
                serial: verified.serial,
            });
        }
        let presented = bearer(headers)?;
        if !secret::same(&self.config.station_token, presented) {
            return Err(ApiError::unauthorized());
        }
        if !self.shared_station_token_accepted() {
            // Asked by a person with the right token, not a Station: a certificate is no help.
            if uri.path() == FIRST_START_ROUTE {
                if !self.first_start_sign_in {
                    return Err(ApiError::forbidden());
                }
                tracing::warn!("{FIRST_START_NEEDS_PASSWORD}");
                return Err(ApiError::refused(
                    StatusCode::UNAUTHORIZED,
                    FIRST_START_NEEDS_PASSWORD.to_owned(),
                ));
            }
            if !self.station_auth.refused_said.swap(true, Ordering::Relaxed) {
                tracing::warn!("{SHARED_TOKEN_REFUSED}");
            }
            return Err(ApiError::unauthorized());
        }
        if !self.station_auth.shared_said.swap(true, Ordering::Relaxed) {
            tracing::info!(
                "a Station request used the shared Station token (the first \
                 since this gateway started); no line like this after a few minutes means every \
                 Station proves itself with its certificate"
            );
        }
        Ok(StationCaller::Shared)
    }
}

/// The route `ai6ctl login --first-start` asks.
const FIRST_START_ROUTE: &str = "/v1/station/first-start-access-tokens";

/// What a first start's sign-in is told where the shared Station token it presents is not taken.
pub(crate) const FIRST_START_NEEDS_PASSWORD: &str = "this gateway takes no shared Station token, \
     so it gives no first-start sign-in: run `ai6ctl login --name NAME` on this host, NAME being \
     the account that runs the gateway, with that account's password here (`sudo passwd NAME` \
     gives it one)";

/// What the gateway says, once, when it refuses the shared Station token.
const SHARED_TOKEN_REFUSED: &str = "the shared Station token was refused: this gateway pins a \
     root, so a Station proves itself with its certificate; certify it with `ai6 secret-trust \
     certify-station`, or set AI6_EXPORTS_SHARED_STATION_TOKEN=on until the Station is certified: \
     https://boriken-dev.github.io/ai6/certificate-trust/#step-6";

/// The one place a Station is authenticated. Every request under `/v1/station/` passes through
/// it; the routes behind it read who it was from [`StationCaller`].
pub(crate) async fn station_guard(
    State(gateway): State<Gateway>,
    mut request: Request,
    next: Next,
) -> Response {
    if !request.uri().path().starts_with("/v1/station/") {
        return next.run(request).await;
    }
    let (method, uri, headers) = (
        request.method().clone(),
        request.uri().clone(),
        request.headers().clone(),
    );
    let caller = match gateway.station_caller(&method, &uri, &headers).await {
        Ok(caller) => caller,
        Err(refused) => return refused.into_response(),
    };
    if let StationCaller::Station { id: own, .. } = &caller {
        // A Station asks for its own work: a `station` in the query that is not its own is
        // another's.
        if let Some(query) = request.uri().query()
            && url::form_urlencoded::parse(query.as_bytes())
                .any(|(name, value)| name == "station" && value != own.as_str())
        {
            return StatusCode::FORBIDDEN.into_response();
        }
        // The routes check the token a Station presents; the gateway authenticated this one
        // already, so it hands them the credential they look for.
        let token = format!("Bearer {}", gateway.config.station_token);
        let Ok(mut token) = HeaderValue::from_str(&token) else {
            return ApiError::internal().into_response();
        };
        token.set_sensitive(true);
        request.headers_mut().insert(AUTHORIZATION, token);
    }
    request
        .headers_mut()
        .remove(ai6::directorates::q::sealing::STATION_PROOF_HEADER);
    request.extensions_mut().insert(caller);
    next.run(request).await
}

/// Returns the Station and serial taken from a verified proof. The activation command
/// uses this route to confirm that the gateway trusts the exact certificate it will install.
/// Audits only once per `(station, serial)` so repeated probes cannot flood the audit log.
pub(crate) async fn credential(
    State(gateway): State<Gateway>,
    axum::extract::Extension(caller): axum::extract::Extension<StationCaller>,
) -> Result<Response, ApiError> {
    let StationCaller::Station { id, serial } = caller else {
        return Err(ApiError::unauthorized());
    };
    let registry = gateway.registry.clone().ok_or_else(ApiError::unavailable)?;
    let key = (id.clone(), serial);
    let already_cached = gateway
        .station_auth
        .verified_serials
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .contains(&key);
    if !already_cached {
        let actor = format!("station:{id}");
        let target = format!("serial {serial}");
        let event = ai6::AuditRecord {
            id: format!("station-cert-{}", uuid::Uuid::new_v4().simple()),
            actor: actor.clone(),
            action: "station.certificate.verified".to_owned(),
            operation: String::new(),
            resource: Some(actor.clone()),
            target: target.clone(),
            at: crate::unix_timestamp()?,
        };
        tokio::task::spawn_blocking(move || {
            let already_audited = registry.list_audit(200)?.into_iter().any(|entry| {
                entry.action == "station.certificate.verified"
                    && entry.actor == actor
                    && entry.target == target
            });
            if !already_audited {
                registry.record_audit(&event)?;
            }
            Ok::<_, std::io::Error>(())
        })
        .await
        .map_err(|_| ApiError::internal())?
        .map_err(|_| ApiError::internal())?;
        gateway
            .station_auth
            .verified_serials
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .insert(key);
    }
    Ok((
        [(axum::http::header::CACHE_CONTROL, "no-store")],
        axum::Json(ai6::wire::credential::CredentialAnswer {
            station_id: id,
            serial,
        }),
    )
        .into_response())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A refusal about certificates names the page that sets them up, at a step the page has.
    #[test]
    fn every_step_a_refusal_names_is_on_the_page() {
        const PAGE: &str = include_str!("../../../docs/certificate-trust.md");
        const ADDRESS: &str = "https://boriken-dev.github.io/ai6/certificate-trust/#";
        assert!(SHARED_TOKEN_REFUSED.contains("certificate-trust/#step-6"));
        assert!(SHARED_TOKEN_REFUSED.contains("=on until the Station is certified"));
        let sources = [
            ("station_auth.rs", include_str!("station_auth.rs")),
            ("secret_prompts.rs", include_str!("secret_prompts.rs")),
            ("main.rs", include_str!("main.rs")),
        ];
        for (name, source) in sources {
            // Everything before the tests, so that this one's own words do not count.
            let source = source
                .split("#[cfg(test)]\nmod tests")
                .next()
                .unwrap_or(source);
            let steps: Vec<String> = source
                .split(ADDRESS)
                .skip(1)
                .map(|after| {
                    after
                        .chars()
                        .take_while(|c| c.is_ascii_alphanumeric() || *c == '-')
                        .collect()
                })
                .collect();
            assert!(!steps.is_empty(), "{name} names no step");
            for step in steps {
                let anchor = format!("<a id=\"{step}\"></a>");
                assert!(PAGE.contains(&anchor), "{name}: {step} is not on the page");
            }
        }
    }

    #[test]
    fn a_proof_is_taken_once_until_its_nonce_is_forgotten() {
        let mut replay = Replay::default();
        assert!(replay.admit("a", 100.0, 300.0, 4));
        assert!(!replay.admit("a", 101.0, 301.0, 4), "the same proof again");
        assert!(replay.admit("b", 101.0, 301.0, 4));
        assert!(replay.admit("a", 301.0, 501.0, 4), "forgotten once expired");
    }

    #[test]
    fn a_full_replay_table_refuses_instead_of_forgetting() {
        let mut replay = Replay::default();
        assert!(replay.admit("a", 0.0, 100.0, 2));
        assert!(replay.admit("b", 0.0, 100.0, 2));
        assert!(!replay.admit("c", 1.0, 101.0, 2));
        assert!(
            replay.admit("c", 100.0, 200.0, 2),
            "room again once they expire"
        );
    }

    #[test]
    fn the_shared_token_setting_reads_its_three_words() {
        assert_eq!(
            SharedStationToken::parse("auto"),
            Some(SharedStationToken::Auto)
        );
        assert_eq!(
            SharedStationToken::parse("on"),
            Some(SharedStationToken::Allowed)
        );
        assert_eq!(
            SharedStationToken::parse("off"),
            Some(SharedStationToken::Refused)
        );
        assert_eq!(SharedStationToken::parse("maybe"), None);
    }

    #[test]
    fn a_certified_station_may_claim_only_itself() {
        let station = StationCaller::Station {
            id: "alpha".to_owned(),
            serial: 1,
        };
        assert!(station.admits("alpha").is_ok());
        assert!(station.admits("beta").is_err());
        assert!(StationCaller::Shared.admits("beta").is_ok());
    }
}
