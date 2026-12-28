//! Sign-ins that wait between their steps, kept by the shared `Flow` over the Registry, so any
//! gateway sharing it continues one.
//!
//! A waiting sign-in is a document of the `flow` family under the digest of the token its page
//! holds. It is for a browser or for a program (`what`), and only that kind continues it. The
//! kit counts every try at its next step; the account's own count stays with the login guard,
//! which is asked first, so a try held off there is never judged and never counted here.

use std::borrow::Cow;
use std::sync::{Arc, Mutex, PoisonError};

use ai6::RegistryBackend;
use axum::Json;
use axum::http::header::CACHE_CONTROL;
use axum::http::{HeaderValue, StatusCode};
use axum::response::{IntoResponse, Response};
use coqui_access::{Factor, Offer, Person};
use coqui_access_kit::Keyed;
use coqui_access_kit::flow::{Flow, FlowError, FlowLimits, Found, Waiting};
use coqui_access_signin::Offered;
use guatiao::{FromValue, Schema, ToValue};

use crate::factor_seal::FactorSealer;
use crate::totp_store::{RegistryTable, Sealable};
use crate::{ApiError, Gateway};
use ai6::SignInFactor;
use ai6::wire::login::{LoginRequest, SignInStep};
use coqui_access_kit::flow::WaitingRecord;

/// The family of the Registry that holds waiting sign-ins.
pub(crate) const FLOW: &str = "flow";

/// What a waiting sign-in began in a browser is, for the kit.
pub(crate) const BROWSER: &str = "sign_in/browser";
/// What a waiting sign-in began by a program is, for the kit.
pub(crate) const PROGRAM: &str = "sign_in/program";

/// The kind of waiting sign-in a request may continue: a browser's, or a program's.
pub(crate) fn what(from_browser: bool) -> &'static str {
    if from_browser { BROWSER } else { PROGRAM }
}

/// What the first request of a sign-in asked for, kept in the waiting sign-in's note: how long a
/// token it ends in lasts, whether its browser gets a session cookie, and when that token ends at
/// the latest whatever was asked (a Kerberos ticket's end), Unix seconds.
#[derive(Debug, Clone, Default, PartialEq, Eq, ToValue, FromValue, Schema)]
pub(crate) struct Asked {
    pub(crate) ttl_seconds: Option<u64>,
    pub(crate) session_cookie: Option<bool>,
    pub(crate) until_unix: Option<i64>,
}

impl From<&LoginRequest> for Asked {
    fn from(request: &LoginRequest) -> Self {
        Self {
            ttl_seconds: request.ttl_seconds,
            session_cookie: request.session_cookie,
            until_unix: None,
        }
    }
}

impl Sealable for WaitingRecord {
    fn name(&self) -> &str {
        match self.key() {
            Cow::Borrowed(key) => key,
            Cow::Owned(_) => "",
        }
    }

    /// A waiting sign-in keeps nothing to seal: its token is only a digest, and its note says
    /// what the page asked for.
    fn secrets_mut(&mut self) -> Vec<(String, &mut String)> {
        Vec::new()
    }
}

/// The `Flow` of a gateway, rebuilt when the limits a record sets change.
#[derive(Default)]
pub(crate) struct Waits {
    current: Mutex<Option<(FlowLimits, Arc<Flow>)>>,
}

impl Waits {
    fn flow(
        &self,
        registry: &Arc<dyn RegistryBackend>,
        limits: FlowLimits,
    ) -> Result<Arc<Flow>, FlowError> {
        let mut current = self.current.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some((held, flow)) = current.as_ref()
            && *held == limits
        {
            return Ok(Arc::clone(flow));
        }
        // Nothing in a waiting sign-in is sealed, so no key is needed to read or write one.
        let sealer = Arc::new(
            FactorSealer::new(None, 0).map_err(|error| FlowError::Refused(error.to_string()))?,
        );
        let table = Arc::new(RegistryTable::<WaitingRecord>::new(
            Arc::clone(registry),
            FLOW,
            sealer,
        ));
        let flow = Arc::new(Flow::new(table, limits)?);
        *current = Some((limits, Arc::clone(&flow)));
        Ok(flow)
    }
}

impl Gateway {
    /// The flow that keeps waiting sign-ins, by the limits the record sets now.
    pub(crate) fn flow(&self) -> Result<Arc<Flow>, ApiError> {
        let registry = self.registry.clone().ok_or_else(ApiError::unavailable)?;
        let guard = self.login_guard();
        let login = guard.login();
        let lasts = login.pending_seconds.as_secs_f64().ceil();
        let limits = FlowLimits::DEFAULT
            .lasts_s(
                if lasts.is_finite() {
                    lasts as u64
                } else {
                    u64::MAX
                }
                .max(1),
            )
            .tries(login.pending_tries.max(1));
        self.waits
            .flow(&registry, limits)
            .map_err(|error| failed(&error))
    }
}

/// What a failure of the flow says to a page: the Registry did not answer, so try again.
pub(crate) fn failed(error: &FlowError) -> ApiError {
    match error {
        FlowError::Unavailable(_) => ApiError::unavailable(),
        // A limit of 0, or a sign-in the kit refuses to begin: nothing a person did.
        FlowError::Refused(_) => ApiError::internal(),
    }
}

/// Runs work of the flow, which reads and writes the Registry, off the request's thread.
pub(crate) async fn run<T: Send + 'static>(
    work: impl FnOnce() -> Result<T, FlowError> + Send + 'static,
) -> Result<T, ApiError> {
    tokio::task::spawn_blocking(work)
        .await
        .map_err(|_| ApiError::internal())?
        .map_err(|error| failed(&error))
}

/// The waiting sign-in `token` names, for this kind of request, when it stands and has tries
/// left. A read writes nothing, so a request that names no sign-in costs the shared store
/// nothing.
pub(crate) async fn find(
    gateway: &Gateway,
    from_browser: bool,
    token: &str,
) -> Result<Option<Waiting>, ApiError> {
    let flow = gateway.flow()?;
    let token = token.to_owned();
    let found = run(move || flow.find(what(from_browser), &token)).await?;
    Ok(match found {
        Found::Waits(waiting) if waiting.tries_left() > 0 => Some(waiting),
        // Its tries are used up: it stays until its end so a last try being judged can
        // complete it, and to every other request it is gone.
        Found::Waits(_) | Found::Gone => None,
    })
}

/// The ID of the person a waiting sign-in's steps named.
pub(crate) fn person_id(waiting: &Waiting) -> Option<String> {
    waiting
        .who()
        .steps
        .first()
        .and_then(|step| step.person.clone())
}

/// What sessions and waiting sign-ins of `person` are kept by: the owner where the person has
/// one, else the ID.
pub(crate) fn kept_by(person: &Person) -> String {
    person
        .owner
        .as_deref()
        .filter(|owner| !owner.is_empty())
        .unwrap_or(&person.id)
        .to_owned()
}

/// The steps `factors` say, as the sign-in keeps them.
pub(crate) fn kept_steps(factors: &[Factor]) -> Result<Vec<SignInFactor>, ApiError> {
    factors
        .iter()
        .map(|factor| {
            SignInFactor::try_new(
                factor.method.clone(),
                factor.provider.clone(),
                factor.person.clone(),
            )
            .map_err(|_| ApiError::internal())
        })
        .collect()
}

/// The methods `offers` name, once each, in the order the decision gave them.
pub(crate) fn methods_of(offers: &[Offer]) -> Vec<String> {
    Offered::next(offers, i64::MAX, 0, |_| true).methods
}

/// The `202` answer of a sign-in that waits for its next step, `ends` Unix seconds from the
/// epoch.
pub(crate) fn next_step(token: &str, offers: &[Offer], ends: i64) -> Result<Response, ApiError> {
    let now = i64::try_from(crate::unix_timestamp()? as u64).unwrap_or(i64::MAX);
    let offered = Offered::next(offers, ends, now, |_| true);
    let mut response = (
        StatusCode::ACCEPTED,
        Json(SignInStep {
            pending: token.to_owned(),
            methods: offered.methods,
            expires_in: offered.ends_in_s.unwrap_or(0) as f64,
        }),
    )
        .into_response();
    response
        .headers_mut()
        .insert(CACHE_CONTROL, HeaderValue::from_static("no-store"));
    Ok(response)
}
