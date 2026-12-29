//! The steps of a sign-in after its first, and the setting up of a second factor.
//!
//! A sign-in whose policy decision offers more steps waits in the Registry (see [`crate::waiting`]),
//! by the digest of the token its page holds, so any gateway sharing the Registry continues it.
//! Every try at its next step is counted twice: against the account in the login guard and
//! against the waiting sign-in's own tries. Enrolling a factor is decided under the
//! sign-in policy (`enrol`, or `enrol_first` before any session exists), audited before it is
//! stored, and never audits or logs a code, a recovery code or a provisioning link.

use std::net::SocketAddr;
use std::sync::Arc;

use ai6::directorates::m::access::{
    Person, SignInContext, SignInDecision, methods as method_words, purposes,
};
use ai6::guatiao::Status;
use ai6::wire::login::{FactorBegun, FactorCode, FactorConfirmed, FactorState};
use ai6::{
    AccountPut, Accounts, Attempt, CONFIG_ACCOUNTS, Lookup, ProviderConfig, RegistryBackend,
    SignInFactor, Verdict,
};
use axum::extract::{ConnectInfo, Path, State};
use axum::http::header::{CACHE_CONTROL, ORIGIN};
use axum::http::{HeaderMap, HeaderValue, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::{Extension, Json};
use coqui_access_totp::{Algorithm, Lockout, TotpAccounts, TotpBuilder};
use serde::Deserialize;

use coqui_access::Factor;
use coqui_access_kit::flow::{Marks, Next, SignedIn, Tried};
use guatiao::{FromValue, ToValue};

use crate::access_admin::{AdminError, audit};
use crate::factor_seal::FactorSealer;
use crate::negotiate::{self, Proven};
use crate::throttle::Counted;
use crate::{
    AccessProviders, ApiError, Gateway, Lifetime, LoginRequest, Signer, access_token_digest,
    bearer, complete_login, require_login_origin, require_origin, resolve_user, sign_in,
    unix_timestamp, waiting,
};

pub(crate) mod passkey;

/// The ID the one-time code provider is listed under in `authenticators` and in a policy.
pub const TOTP: &str = ai6::directorates::m::config::SignInProvider::TOTP;

/// The header a page names a pending sign-in in when it asks what comes next.
pub(crate) const PENDING_HEADER: &str = "x-ai6-pending";

async fn blocking<T: Send + 'static>(
    work: impl FnOnce() -> std::io::Result<T> + Send + 'static,
) -> Result<T, ApiError> {
    tokio::task::spawn_blocking(work)
        .await
        .map_err(|_| ApiError::internal())?
        .map_err(|_| ApiError::unavailable())
}

fn registry(gateway: &Gateway) -> Result<Arc<dyn RegistryBackend>, ApiError> {
    gateway.registry.clone().ok_or_else(ApiError::unavailable)
}

impl Gateway {
    /// Keeps a sign-in that `factors` took as far as they did, to wait for the next step
    /// `decision` offers, and answers `202`. `asked` is what its last step is to answer with, and
    /// `marks` say when each factor was given.
    pub(crate) async fn wait_for_next_step(
        &self,
        person: &Person,
        factors: Vec<SignInFactor>,
        decision: SignInDecision,
        from_browser: bool,
        asked: waiting::Asked,
        marks: Marks,
    ) -> Result<Response, ApiError> {
        let flow = self.flow()?;
        let note = asked.to_value().map_err(|_| ApiError::internal())?;
        let who = SignedIn::new(waiting::kept_by(person), Gateway::passed(&factors))
            .name(person.name.clone())
            .marks(marks);
        let next = waiting::run(move || {
            let step = flow.first(waiting::what(from_browser), who)?.note(note);
            flow.settle(step, &decision)
        })
        .await?;
        match next {
            Next::More {
                token,
                offers,
                ends,
            } => waiting::next_step(&token, &offers, ends),
            // The policy gave a right first step nothing to wait for: refused as a wrong one is.
            _ => Err(ApiError::unauthorized()),
        }
    }
}

/// The person with ID `id`, as the directory has them now.
async fn person_by_id(providers: &AccessProviders, id: String) -> Result<Option<Person>, ApiError> {
    let directory = providers.directory.clone();
    tokio::task::spawn_blocking(move || {
        directory.lookup(Lookup {
            by: "id".to_owned(),
            value: id,
            ..Default::default()
        })
    })
    .await
    .map_err(|_| ApiError::internal())?
    .map_err(|_| ApiError::internal())
}

fn address_of(connection: Option<Extension<ConnectInfo<SocketAddr>>>) -> Option<SocketAddr> {
    connection.map(|Extension(ConnectInfo(address))| address)
}

/// What a page that holds a pending sign-in is offered next: the methods, or `None` when the
/// sign-in is gone.
pub(crate) async fn offer_next(
    gateway: &Gateway,
    providers: &AccessProviders,
    headers: &HeaderMap,
    address: Option<SocketAddr>,
    token: &str,
) -> Result<Vec<String>, ApiError> {
    // Counted against the address before the Registry is read, whether or not the sign-in is
    // there: a client that names sign-ins at random is held off.
    let source = gateway.login_guard().source(headers, address);
    let counted = gateway
        .login_guard()
        .probe(source)
        .await
        .map_err(ApiError::too_many_attempts)?;
    let offered = offered_to(gateway, providers, headers, address, token).await;
    counted.settle(&offered).await;
    offered
}

async fn offered_to(
    gateway: &Gateway,
    providers: &AccessProviders,
    headers: &HeaderMap,
    address: Option<SocketAddr>,
    token: &str,
) -> Result<Vec<String>, ApiError> {
    let waiting = match waiting::find(gateway, true, token).await? {
        Some(waiting) => waiting,
        // A same-origin GET names no Origin, so the page may be a program's.
        None => waiting::find(gateway, false, token)
            .await?
            .ok_or_else(ApiError::ended)?,
    };
    let person = match waiting::person_id(&waiting) {
        Some(id) => person_by_id(providers, id).await?,
        None => None,
    }
    .ok_or_else(ApiError::ended)?;
    let context = waiting.context(
        person,
        gateway.sign_in_context(purposes::SIGN_IN, headers, address, sign_in::SERVICE),
    );
    let decision = gateway
        .decide_sign_in(providers, context)
        .await
        .ok_or_else(ApiError::unauthorized)?;
    Ok(waiting::methods_of(&decision.methods))
}

/// The second-factor providers a method is asked of: those the offer lists, else every one.
fn asked(providers: &AccessProviders, offered: &[String]) -> Vec<Signer> {
    if offered.is_empty() {
        return providers.second.clone();
    }
    offered
        .iter()
        .filter_map(|id| {
            providers
                .second
                .iter()
                .find(|signer| signer.id.as_deref() == Some(id))
                .cloned()
        })
        .collect()
}

/// `POST /v1/auth/login` with a `method` that checks a code, or with a `pending` sign-in:
/// the next step of a sign-in. `proven` is the step a Kerberos ticket already made, which only
/// `POST /v1/auth/negotiate` has.
pub(crate) async fn continue_login(
    gateway: &Gateway,
    connection: Option<SocketAddr>,
    certificates: Option<Vec<Vec<u8>>>,
    headers: &HeaderMap,
    request: LoginRequest,
    proven: Option<Proven>,
) -> Result<Response, ApiError> {
    let from_browser = headers.contains_key(ORIGIN);
    if from_browser {
        require_login_origin(gateway, headers)?;
    }
    let providers = gateway.access.clone().ok_or_else(ApiError::unavailable)?;
    let method = request.method.clone().ok_or_else(ApiError::bad_request)?;
    let context = gateway.sign_in_context(purposes::SIGN_IN, headers, connection, sign_in::SERVICE);
    let Some(token) = request.pending.clone() else {
        // Nothing is pending, so nothing an account's code could follow is offered.
        let offered = gateway
            .decide_sign_in(&providers, context)
            .await
            .is_some_and(|decision| decision.methods.iter().any(|offer| offer.method == method));
        return Err(if offered {
            ApiError::unauthorized()
        } else {
            sign_in::not_accepted()
        });
    };
    // Counted against the address before the Registry is read, whether or not the sign-in is
    // there, so a client naming sign-ins at random is held off before it reads the store. A right
    // step takes it back, so an office behind one address is not held off by signing in. A ticket
    // is counted with the tickets, whatever it is refused for.
    let guard = if proven.is_some() {
        gateway.ticket_guard()
    } else {
        gateway.login_guard()
    };
    let source = guard.source(headers, connection);
    let counted = guard
        .probe(source)
        .await
        .map_err(ApiError::too_many_attempts)?;
    let done = next_step(
        gateway,
        &providers,
        connection,
        certificates,
        headers,
        request,
        Named {
            token: &token,
            method,
            context,
            source,
            proven,
        },
    )
    .await;
    counted.settle(&done).await;
    done
}

/// The waiting sign-in a step names, the method it presents, and where it comes from.
struct Named<'a> {
    token: &'a str,
    method: String,
    context: SignInContext,
    source: std::net::IpAddr,
    proven: Option<Proven>,
}

/// The step itself, once its address may try it.
async fn next_step(
    gateway: &Gateway,
    providers: &AccessProviders,
    connection: Option<SocketAddr>,
    certificates: Option<Vec<Vec<u8>>>,
    headers: &HeaderMap,
    request: LoginRequest,
    named: Named<'_>,
) -> Result<Response, ApiError> {
    let Named {
        token,
        method,
        context,
        source,
        proven,
    } = named;
    let until = proven.as_ref().and_then(|proven| proven.until_unix);
    let from_browser = headers.contains_key(ORIGIN);
    let flow = gateway.flow()?;
    // Only the kind of request that began a sign-in continues it.
    let Some(waiting) = waiting::find(gateway, from_browser, token).await? else {
        return Err(ApiError::ended());
    };
    let person = match waiting::person_id(&waiting) {
        Some(id) => person_by_id(providers, id).await?,
        None => None,
    };
    let Some(person) = person else {
        let (flow, token) = (flow.clone(), token.to_owned());
        let _ = waiting::run(move || flow.end(&token)).await;
        return Err(ApiError::ended());
    };
    let context = waiting.context(person.clone(), context);
    let offer = gateway
        .decide_sign_in(providers, context.clone())
        .await
        .and_then(|decision| {
            decision
                .methods
                .into_iter()
                .find(|offer| offer.method == method)
        })
        .ok_or_else(sign_in::not_accepted)?;
    // Counted before anything is asked, under the person, whatever the address: a refusal is
    // not judged, and the right code along with the wrong ones. A try held off here is checked
    // by nobody, so it never reaches the waiting sign-in's own count.
    let by_password = method == "password";
    let stepped = if by_password {
        None
    } else {
        Some(
            gateway
                .login_guard()
                .step(&person.id)
                .await
                .map_err(ApiError::too_many_attempts)?,
        )
    };
    let held = {
        let flow = flow.clone();
        waiting::run(move || flow.begin_try(waiting)).await
    };
    let trying = match held {
        Ok(Tried::Held(trying)) => trying,
        other => {
            // The sign-in is gone, its tries are used up, or the Registry did not answer: nothing
            // was judged, so the person's count is given back.
            if let Some(stepped) = stepped {
                stepped.not_judged().await;
            }
            return Err(match other {
                Err(error) => error,
                Ok(_) => ApiError::ended(),
            });
        }
    };
    if !request.name.is_empty() && !by_password && request.name != person.id {
        // A code is only ever checked for the person the sign-in named.
        return Err(ApiError::unauthorized());
    }
    let step: Result<SignInFactor, ApiError> = async {
        Ok(match method.as_str() {
            method_words::TOTP | method_words::RECOVERY_CODE => {
                second_factor_step(
                    gateway,
                    providers,
                    &person,
                    &method,
                    &offer.providers,
                    request.secret.clone(),
                    source,
                )
                .await?
            }
            method_words::PASSKEY => {
                passkey::step(
                    providers,
                    &person,
                    &offer.providers,
                    request.challenge.clone(),
                    request.secret.clone(),
                    source,
                )
                .await?
            }
            // Judged before this step began; `/v1/auth/login` carries no ticket to judge.
            method_words::NEGOTIATE => {
                let proven = proven.ok_or_else(ApiError::bad_request)?;
                let through = proven.step.provider().unwrap_or_default();
                if !negotiate::lists(&offer.providers, through) {
                    return Err(sign_in::not_accepted());
                }
                if proven.person.id != person.id {
                    return Err(ApiError::unauthorized());
                }
                proven.step
            }
            // A certificate the gateway's own TLS proved is named by the page authenticator.
            "certificate" if certificates.as_ref().is_some_and(|chain| !chain.is_empty()) => {
                certificate_step(providers, &person, certificates.unwrap_or_default(), source)
                    .await?
            }
            // `certificate` is only a chain the gateway's own TLS proved; a header never makes one.
            "certificate" => return Err(ApiError::unauthorized()),
            "proxy" => {
                let named = crate::proxy_person(gateway, providers, headers)
                    .await?
                    .ok_or_else(ApiError::unauthorized)?;
                if named.id != person.id {
                    return Err(ApiError::unauthorized());
                }
                sign_in::step(&method, None, &named)?
            }
            "password" => {
                let (named, provider, counted) = crate::authenticate_password(
                    gateway,
                    providers,
                    headers,
                    connection,
                    request.clone(),
                    &offer.providers,
                    true,
                )
                .await?;
                if named.id != person.id {
                    return Err(ApiError::unauthorized());
                }
                // The password is right, and for this person.
                counted.succeeded().await;
                sign_in::step(&method, provider.as_deref(), &named)?
            }
            _ => return Err(ApiError::bad_request()),
        })
    }
    .await;
    if let Some(stepped) = stepped {
        stepped.settle(&step).await;
    }
    let factor = match step {
        Ok(factor) => factor,
        Err(error) => {
            // A provider that could not answer judged nothing: the try is given back to the
            // waiting sign-in as well.
            if error.status.is_server_error() {
                let flow = flow.clone();
                let _ = waiting::run(move || flow.not_judged(trying)).await;
            }
            return Err(error);
        }
    };
    let marks = if by_password {
        Marks::default().password_at(unix_timestamp()? as i64)
    } else {
        Marks::default()
    };
    let kept = Factor {
        method: factor.method().to_owned(),
        provider: factor.provider().map(str::to_owned),
        person: factor.person().map(str::to_owned),
    };
    // The sign-in's first token ends with the soonest ticket among its steps.
    let note = match until {
        Some(until) => {
            let mut asked = waiting::Asked::from_value(trying.note()).unwrap_or_default();
            asked.until_unix = Some(asked.until_unix.map_or(until, |kept| kept.min(until)));
            Some(asked.to_value().map_err(|_| ApiError::internal())?)
        }
        None => None,
    };
    // A step that names another person than the sign-in is a wrong one.
    let mut step = trying
        .pass(kept, marks)
        .map_err(|_| ApiError::unauthorized())?;
    if let Some(note) = note {
        step = step.note(note);
    }
    loop {
        // A policy that cannot answer is "try again": the sign-in keeps waiting.
        let decision = gateway
            .decide_sign_in(providers, step.context(person.clone(), context.clone()))
            .await
            .ok_or_else(ApiError::unavailable)?;
        let flow = flow.clone();
        // One request takes a complete sign-in; a second finds it gone. A registry that fails
        // while one completes is a sign-in to begin again.
        let next = waiting::run(move || flow.settle(step, &decision))
            .await
            .map_err(|_| ApiError::ended())?;
        match next {
            Next::Complete { who, note } => {
                let asked = waiting::Asked::from_value(&note).unwrap_or_default();
                let wants_cookie = from_browser && asked.session_cookie != Some(false);
                let lifetime = Lifetime::of(gateway, asked.ttl_seconds)?.until(asked.until_unix)?;
                let factors = waiting::kept_steps(&who.steps)?;
                return complete_login(
                    gateway,
                    from_browser,
                    wants_cookie,
                    lifetime,
                    person,
                    factors,
                )
                .await;
            }
            Next::More {
                token,
                offers,
                ends,
            } => return waiting::next_step(&token, &offers, ends),
            // Another step arrived in the meantime: decide again on all of them.
            Next::Again(merged) => step = merged,
            Next::Refused | Next::Ended => return Err(ApiError::ended()),
        }
    }
}

/// The step a certificate the gateway's own TLS proved makes, when the page authenticator names
/// `person` by it.
async fn certificate_step(
    providers: &AccessProviders,
    person: &Person,
    chain: Vec<Vec<u8>>,
    source: std::net::IpAddr,
) -> Result<SignInFactor, ApiError> {
    let authenticator = providers
        .page_authenticator
        .clone()
        .ok_or_else(ApiError::unauthorized)?;
    let attempt = Attempt {
        peer: Some(source.to_string()),
        secure: Some(true),
        certificates: Some(chain.into_iter().map(Into::into).collect()),
        ..Attempt::default()
    };
    let verdict = tokio::task::spawn_blocking(move || authenticator.authenticate(attempt))
        .await
        .map_err(|_| ApiError::internal())?
        .map_err(|_| ApiError::internal())?;
    let Verdict::Valid(lookup) = verdict else {
        return Err(ApiError::unauthorized());
    };
    let named = tokio::task::spawn_blocking({
        let directory = providers.directory.clone();
        move || directory.lookup(lookup)
    })
    .await
    .map_err(|_| ApiError::internal())?
    .map_err(|_| ApiError::internal())?
    .ok_or_else(ApiError::unauthorized)?;
    if named.id != person.id {
        return Err(ApiError::unauthorized());
    }
    sign_in::step(
        "certificate",
        providers.page_authenticator_id.as_deref(),
        &named,
    )
}

/// Checks a code of `person`'s by the providers the offer lists.
async fn second_factor_step(
    gateway: &Gateway,
    providers: &AccessProviders,
    person: &Person,
    method: &str,
    offered: &[String],
    secret: String,
    source: std::net::IpAddr,
) -> Result<SignInFactor, ApiError> {
    let asked = asked(providers, offered);
    let attempt = Attempt {
        name: Some(person.id.clone()),
        secret: Some(secret),
        peer: Some(source.to_string()),
        secure: Some(true),
        method: Some(method.to_owned()),
        ..Attempt::default()
    };
    // A code (a recovery code is hashed) takes a place in the bound on checks, as a person at their
    // second step does.
    let place = gateway
        .hashing()
        .place(crate::hash_bound::Who::Known)
        .await
        .map_err(|busy| ApiError::busy(busy.retry_after))?;
    let verdict = place
        .run(move || {
            for signer in asked {
                match signer.authenticator.authenticate(attempt.clone())? {
                    Verdict::Unknown => {}
                    decided => return Ok((decided, signer.id)),
                }
            }
            Ok((Verdict::Unknown, None))
        })
        .await
        .map_err(|_| ApiError::internal())?
        .map_err(|_: ai6::guatiao::library::ProviderError| ApiError::internal())?;
    let (Verdict::Valid(lookup), provider) = verdict else {
        return Err(ApiError::unauthorized());
    };
    // The step must name the same person the sign-in is for.
    if lookup.by != "id" || lookup.value != person.id {
        return Err(ApiError::unauthorized());
    }
    sign_in::step(method, provider.as_deref(), person)
}

/// The provider settings of the one-time code provider as the `unex` record gives them: every
/// key optional, the provider's own default standing for what is left out.
#[derive(Default, Deserialize)]
#[serde(deny_unknown_fields)]
struct TotpSettings {
    issuer: Option<String>,
    algorithm: Option<String>,
    digits: Option<u32>,
    period: Option<u32>,
    skew: Option<u32>,
    recovery_codes: Option<u32>,
    enrol_seconds: Option<u32>,
    max_records: Option<usize>,
    lockout_after: Option<u32>,
    lockout_seconds: Option<u32>,
    lockout_longest_seconds: Option<u32>,
}

/// The one-time code provider over the Registry's tables, configured by `config`, ready to build.
///
/// # Errors
///
/// Why the configuration is refused.
pub fn totp_builder(
    registry: &Arc<dyn RegistryBackend>,
    config: Option<&ProviderConfig>,
    sealer: &Arc<FactorSealer>,
) -> Result<TotpBuilder, String> {
    let settings: TotpSettings = match config {
        Some(object) => ai6::guatiao_serde::adapt::from_value(object.value())
            .map_err(|error| error.to_string())?,
        None => TotpSettings::default(),
    };
    let mut builder = TotpAccounts::builder()
        .table(crate::totp_store::accounts(registry, sealer))
        .pending(crate::totp_store::enrolments(registry, sealer));
    if let Some(issuer) = settings.issuer {
        builder = builder.issuer(issuer);
    }
    if let Some(name) = settings.algorithm {
        builder = builder.algorithm(match name.as_str() {
            "sha1" => Algorithm::Sha1,
            "sha256" => Algorithm::Sha256,
            "sha512" => Algorithm::Sha512,
            other => return Err(format!("algorithm {other:?} is not sha1, sha256 or sha512")),
        });
    }
    if let Some(digits) = settings.digits {
        builder = builder.digits(digits);
    }
    if let Some(period) = settings.period {
        builder = builder.period(period);
    }
    if let Some(skew) = settings.skew {
        builder = builder.skew(skew);
    }
    if let Some(count) = settings.recovery_codes {
        builder = builder.recovery_codes(count);
    }
    if let Some(seconds) = settings.enrol_seconds {
        builder = builder.enrol_seconds(seconds);
    }
    if let Some(records) = settings.max_records {
        builder = builder.max_records(records);
    }
    if settings.lockout_after.is_some()
        || settings.lockout_seconds.is_some()
        || settings.lockout_longest_seconds.is_some()
    {
        let default = Lockout::DEFAULT;
        builder = builder.lockout(Lockout::new(
            settings.lockout_after.unwrap_or(default.after),
            settings.lockout_seconds.unwrap_or(default.first_seconds),
            settings
                .lockout_longest_seconds
                .unwrap_or(default.longest_seconds),
        ));
    }
    Ok(builder)
}

/// The one-time code provider over the Registry's tables, configured by `config`.
///
/// # Errors
///
/// Why the configuration is refused.
pub fn totp_provider(
    registry: &Arc<dyn RegistryBackend>,
    config: Option<&ProviderConfig>,
    sealer: &Arc<FactorSealer>,
) -> Result<Arc<TotpAccounts>, String> {
    totp_builder(registry, config, sealer)?
        .build()
        .map(Arc::new)
        .map_err(|error| error.to_string())
}

fn factors_of(gateway: &Gateway) -> Result<Arc<dyn Accounts>, ApiError> {
    gateway
        .access
        .as_ref()
        .and_then(|providers| providers.factors.clone())
        .ok_or_else(ApiError::not_found)
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Held {
    pending: String,
}

/// The proof a person who already has a factor gives to replace it, besides a fresh sign-in.
#[derive(Deserialize, Default)]
#[serde(deny_unknown_fields)]
pub(crate) struct Begin {
    /// A code from the factor they have now.
    #[serde(default)]
    code: Option<String>,
}

fn refused_because(reason: &str) -> AdminError {
    AdminError::Api(ApiError::refused(StatusCode::FORBIDDEN, reason.to_owned()))
}

fn refused_here() -> AdminError {
    refused_because("setting up a second factor is not accepted from here")
}

/// Refuses what cannot be a code before anything is counted or recorded.
fn code_shaped(code: &str) -> Result<(), AdminError> {
    if code.is_empty() || code.len() > 64 || code.chars().any(char::is_control) {
        return Err(AdminError::Refused("that is not a code".to_owned()));
    }
    Ok(())
}

fn no_store(mut response: Response) -> Response {
    response
        .headers_mut()
        .insert(CACHE_CONTROL, HeaderValue::from_static("no-store"));
    response
}

/// The person, and the sign-in the presented bearer belongs to.
struct Signed {
    person: Person,
    /// The steps the sign-in was opened with.
    factors: Vec<SignInFactor>,
    /// When the sign-in was made, Unix seconds.
    issued_at: f64,
    /// The IDs of this sign-in's own records, which a revocation of the person's others keeps.
    keep: Vec<String>,
}

async fn bearer_steps(gateway: &Gateway, headers: &HeaderMap) -> Result<Signed, ApiError> {
    let token = bearer(headers)?;
    let person = resolve_user(gateway, token).await?;
    let registry = registry(gateway)?;
    let digest = access_token_digest(token);
    let record = blocking(move || registry.find_access_token(&digest))
        .await?
        .ok_or_else(ApiError::unauthorized)?;
    let factors = record.factors().to_vec();
    if sign_in::from_station(&factors) {
        return Err(ApiError::forbidden());
    }
    let mut keep = vec![record.token_id().to_owned()];
    keep.extend(record.sign_in().map(str::to_owned));
    Ok(Signed {
        person,
        factors,
        issued_at: record.issued_at(),
        keep,
    })
}

/// Decides `purpose` for `person` with `factors`; whether the steps are enough.
async fn decided_for(
    gateway: &Gateway,
    headers: &HeaderMap,
    address: Option<SocketAddr>,
    purpose: &str,
    person: &Person,
    factors: &[SignInFactor],
) -> Result<bool, ApiError> {
    let providers = gateway.access.clone().ok_or_else(ApiError::unavailable)?;
    let context = SignInContext {
        done: Gateway::passed(factors),
        person: Some(person.clone()),
        ..gateway.sign_in_context(purpose, headers, address, sign_in::SERVICE)
    };
    Ok(gateway
        .decide_sign_in(&providers, context)
        .await
        .is_some_and(|decision| decision.complete))
}

/// Whether `id` has a factor, and whether one is being set up for them.
async fn held_by(accounts: Arc<dyn Accounts>, id: String) -> Result<(bool, bool), ApiError> {
    tokio::task::spawn_blocking(move || {
        Ok::<_, ai6::guatiao::library::ProviderError>((
            accounts.accounts()?.iter().any(|info| info.id == id),
            accounts
                .waiting()?
                .iter()
                .any(|waiting| waiting.shown == id),
        ))
    })
    .await
    .map_err(|_| ApiError::internal())?
    .map_err(|_| ApiError::unavailable())
}

/// Begins a secret for `person`; `proved_current` says the caller proved the secret it replaces.
async fn begin(
    gateway: &Gateway,
    person: &Person,
    accounts: Arc<dyn Accounts>,
    proved_current: bool,
) -> Result<Response, AdminError> {
    let refusal = gateway
        .access
        .as_ref()
        .and_then(|providers| providers.factor_sealer.as_ref())
        .map_or_else(
            || Some("no [unex] factor_key is configured".to_owned()),
            |sealer| sealer.refusal(),
        );
    if let Some(why) = refusal {
        return Err(AdminError::Conflict(format!(
            "one-time codes cannot be set up: {why}"
        )));
    }
    // The record of it comes first: an enrolment that cannot be recorded is not made.
    audit(
        gateway,
        person,
        "account.factor.enrol",
        None,
        CONFIG_ACCOUNTS,
        &person.id,
    )
    .await?;
    let put = AccountPut {
        name: person.id.clone(),
        display_name: Some(person.name.clone()),
        proved_current,
        ..AccountPut::default()
    };
    let outcome = tokio::task::spawn_blocking(move || accounts.put(put))
        .await
        .map_err(|_| AdminError::Api(ApiError::internal()))?
        .map_err(|_| AdminError::Api(ApiError::unavailable()))?;
    let uri = outcome
        .secret
        .ok_or(AdminError::Api(ApiError::internal()))?;
    Ok(no_store(
        Json(FactorBegun {
            uri,
            recovery_codes: outcome.codes.unwrap_or_default(),
        })
        .into_response(),
    ))
}

async fn confirm(
    gateway: &Gateway,
    person: &Person,
    accounts: Arc<dyn Accounts>,
    code: String,
) -> Result<Response, AdminError> {
    audit(
        gateway,
        person,
        "account.factor.confirm",
        None,
        CONFIG_ACCOUNTS,
        &person.id,
    )
    .await?;
    let put = AccountPut {
        name: person.id.clone(),
        secret: Some(code),
        ..AccountPut::default()
    };
    tokio::task::spawn_blocking(move || accounts.put(put))
        .await
        .map_err(|_| AdminError::Api(ApiError::internal()))?
        .map_err(|error| match error.status {
            Status::GUATIAO_ERR_BAD_VALUE => AdminError::Refused(
                "that code is not right, or the enrolment ran out; begin again".to_owned(),
            ),
            Status::GUATIAO_ERR_NOT_FOUND => {
                AdminError::Conflict("no enrolment is waiting; begin one".to_owned())
            }
            _ => AdminError::Api(ApiError::unavailable()),
        })?;
    Ok(no_store(
        Json(FactorConfirmed { enrolled: true }).into_response(),
    ))
}

/// Ends every sign-in of `person_id` but the ones in `keep`, audited first.
async fn end_logins(
    gateway: &Gateway,
    actor: &Person,
    person_id: &str,
    keep: Vec<String>,
) -> Result<(), AdminError> {
    audit(
        gateway,
        actor,
        "account.factor.revoke",
        None,
        CONFIG_ACCOUNTS,
        person_id,
    )
    .await?;
    let (registry, person_id) = (registry(gateway)?, person_id.to_owned());
    let devices = person_id.clone();
    blocking(move || registry.revoke_person_logins(&person_id, &keep)).await?;
    // Every sign-in but the ones kept ended, and the browsers known as the person's devices with
    // them.
    gateway.login_guard().forget_devices(&devices).await;
    Ok(())
}

/// `GET /v1/user/factors`.
pub(crate) async fn state(
    State(gateway): State<Gateway>,
    connection: Option<Extension<ConnectInfo<SocketAddr>>>,
    headers: HeaderMap,
) -> Result<Json<FactorState>, ApiError> {
    let signed = bearer_steps(&gateway, &headers).await?;
    let Ok(accounts) = factors_of(&gateway) else {
        return Ok(Json(FactorState {
            configured: false,
            enrolled: false,
            enrolling: false,
            may_enrol: false,
        }));
    };
    let may_enrol = decided_for(
        &gateway,
        &headers,
        address_of(connection),
        purposes::ENROL,
        &signed.person,
        &signed.factors,
    )
    .await?;
    let (enrolled, enrolling) = held_by(accounts, signed.person.id.clone()).await?;
    Ok(Json(FactorState {
        configured: true,
        enrolled,
        enrolling,
        may_enrol,
    }))
}

/// The signed-in person whom the policy lets set up a factor now (`purpose: enrol`), counted
/// against the login guard per person and per address before anything is recorded. The caller
/// settles the count by how the request ends.
async fn enrolling_person(
    gateway: &Gateway,
    connection: Option<Extension<ConnectInfo<SocketAddr>>>,
    headers: &HeaderMap,
) -> Result<(Signed, Arc<dyn Accounts>, std::net::IpAddr, Counted), AdminError> {
    let accounts = factors_of(gateway)?;
    let address = address_of(connection);
    let signed = bearer_steps(gateway, headers).await?;
    if !decided_for(
        gateway,
        headers,
        address,
        purposes::ENROL,
        &signed.person,
        &signed.factors,
    )
    .await?
    {
        return Err(refused_here());
    }
    let source = gateway.login_guard().source(headers, address);
    let counted = gateway
        .login_guard()
        .own(source, &signed.person.id)
        .await
        .map_err(ApiError::too_many_attempts)?;
    Ok((signed, accounts, source, counted))
}

/// `POST /v1/user/factors/totp`: begins an enrolment, or a rotation. Needs a sign-in the policy
/// lets enrol (`purpose: enrol`). A person who has a factor replaces it only with a code from it
/// (`{"code"}`) or from a sign-in made within `[login] enrol_fresh_seconds`.
pub(crate) async fn begin_enrolment(
    State(gateway): State<Gateway>,
    connection: Option<Extension<ConnectInfo<SocketAddr>>>,
    headers: HeaderMap,
    body: Option<Json<Begin>>,
) -> Result<Response, AdminError> {
    let (signed, accounts, source, counted) =
        enrolling_person(&gateway, connection, &headers).await?;
    let begun = begin_enrolment_of(&gateway, signed, accounts, source, body).await;
    // A code that was not right stays a failure.
    counted.settle(&begun).await;
    begun
}

async fn begin_enrolment_of(
    gateway: &Gateway,
    signed: Signed,
    accounts: Arc<dyn Accounts>,
    source: std::net::IpAddr,
    body: Option<Json<Begin>>,
) -> Result<Response, AdminError> {
    // Each beginning is recorded and kept until it ends, so it is counted however it goes.
    if let Some(wait) = gateway
        .login_guard()
        .asked(source, Some(&signed.person.id))
        .await
    {
        return Err(ApiError::too_many_attempts(wait).into());
    }
    let (enrolled, _) = held_by(accounts.clone(), signed.person.id.clone()).await?;
    if enrolled {
        let fresh = unix_timestamp()? - signed.issued_at
            <= gateway
                .login_guard()
                .login()
                .enrol_fresh_seconds
                .as_secs_f64();
        if !fresh {
            let code = body.and_then(|Json(begin)| begin.code).ok_or_else(|| {
                refused_because(
                    "replacing your second factor needs a code from it, or a recent sign-in",
                )
            })?;
            code_shaped(&code)?;
            let providers = gateway.access.clone().ok_or_else(ApiError::unavailable)?;
            second_factor_step(
                gateway,
                &providers,
                &signed.person,
                method_words::TOTP,
                &[],
                code,
                source,
            )
            .await
            .map_err(|error| {
                if error.status == StatusCode::SERVICE_UNAVAILABLE {
                    AdminError::Api(error)
                } else {
                    refused_because("that code is not right")
                }
            })?;
        }
    }
    // An enrolled person got here only with a current code or a fresh sign-in.
    begin(gateway, &signed.person, accounts, enrolled).await
}

/// `POST /v1/user/factors/totp/confirm`: the first code from the app makes the factor. Replacing
/// a factor ends the person's other sign-ins.
pub(crate) async fn confirm_enrolment(
    State(gateway): State<Gateway>,
    connection: Option<Extension<ConnectInfo<SocketAddr>>>,
    headers: HeaderMap,
    Json(body): Json<FactorCode>,
) -> Result<Response, AdminError> {
    code_shaped(&body.code)?;
    let (signed, accounts, _, counted) = enrolling_person(&gateway, connection, &headers).await?;
    let confirmed: Result<Response, AdminError> = async {
        let (replacing, _) = held_by(accounts.clone(), signed.person.id.clone()).await?;
        let answered = confirm(&gateway, &signed.person, accounts, body.code).await?;
        if replacing {
            end_logins(&gateway, &signed.person, &signed.person.id, signed.keep).await?;
        }
        Ok(answered)
    }
    .await;
    counted.settle(&confirmed).await;
    confirmed
}

/// The pending sign-in `token` names and its person, when the sign-in policy lets it set up a
/// factor now (`purpose: enrol_first`). The address is counted before the Registry is read, and
/// the person's own count after the person is known.
async fn enrolling_first(
    gateway: &Gateway,
    connection: Option<SocketAddr>,
    headers: &HeaderMap,
    token: &str,
    counted: bool,
) -> Result<(Person, Arc<dyn Accounts>), AdminError> {
    let from_browser = headers.contains_key(ORIGIN);
    if from_browser {
        require_origin(gateway, headers)?;
    }
    let accounts = factors_of(gateway)?;
    let providers = gateway.access.clone().ok_or_else(ApiError::unavailable)?;
    let source = gateway.login_guard().source(headers, connection);
    let probe = gateway
        .login_guard()
        .probe(source)
        .await
        .map_err(ApiError::too_many_attempts)?;
    let found = waiting::find(gateway, from_browser, token)
        .await
        .and_then(|waiting| waiting.ok_or_else(ApiError::ended));
    // Naming a sign-in that stands is no failure; the person's own count takes over from here.
    probe.settle(&found).await;
    let waiting = found?;
    let person = match waiting::person_id(&waiting) {
        Some(id) => person_by_id(&providers, id).await?,
        None => None,
    }
    .ok_or(AdminError::Api(ApiError::ended()))?;
    let context = waiting.context(
        person.clone(),
        gateway.sign_in_context(purposes::ENROL_FIRST, headers, connection, sign_in::SERVICE),
    );
    let allowed = gateway
        .decide_sign_in(&providers, context)
        .await
        .is_some_and(|decision| decision.complete);
    if !allowed {
        return Err(refused_here());
    }
    if let Some(wait) = gateway.login_guard().counted_name(&person.id).await {
        return Err(AdminError::Api(ApiError::too_many_attempts(wait)));
    }
    // A code tried here is a guess at the factor being made, so it is counted as any is: the try
    // stays counted whatever comes of it.
    if counted {
        let flow = gateway.flow()?;
        match waiting::run(move || flow.begin_try(waiting)).await? {
            Tried::Held(_) => {}
            Tried::Ended => return Err(AdminError::Api(ApiError::ended())),
        }
    }
    Ok((person, accounts))
}

/// `POST /v1/auth/enrol`: a sign-in that waits for a code begins setting one up, where a rule
/// of the policy names `enrol_first`. Whoever holds only the first factor never replaces a factor
/// that is there or being made: it is refused.
pub(crate) async fn begin_first(
    State(gateway): State<Gateway>,
    connection: Option<Extension<ConnectInfo<SocketAddr>>>,
    headers: HeaderMap,
    Json(body): Json<Held>,
) -> Result<Response, AdminError> {
    let (person, accounts) = enrolling_first(
        &gateway,
        address_of(connection),
        &headers,
        &body.pending,
        false,
    )
    .await?;
    let (enrolled, enrolling) = held_by(accounts.clone(), person.id.clone()).await?;
    if enrolled || enrolling {
        return Err(refused_because(
            "a second factor is already set up or being set up; sign in with it, or ask an \
             administrator to reset it",
        ));
    }
    begin(&gateway, &person, accounts, false).await
}

/// `POST /v1/auth/enrol/confirm`: the first code from the app. The sign-in then continues with
/// the next code.
pub(crate) async fn confirm_first(
    State(gateway): State<Gateway>,
    connection: Option<Extension<ConnectInfo<SocketAddr>>>,
    headers: HeaderMap,
    Json(body): Json<FactorCode>,
) -> Result<Response, AdminError> {
    code_shaped(&body.code)?;
    let token = body
        .pending
        .clone()
        .ok_or(AdminError::Api(ApiError::bad_request()))?;
    let (person, accounts) =
        enrolling_first(&gateway, address_of(connection), &headers, &token, true).await?;
    confirm(&gateway, &person, accounts, body.code).await
}

/// `DELETE /v1/user/access/factors/{person}`: an administrator's reset, after which the person
/// enrols again and every sign-in they have ends. Needs `account.manage` at `config:accounts`.
pub(crate) async fn reset(
    State(gateway): State<Gateway>,
    headers: HeaderMap,
    Path(person_id): Path<String>,
) -> Result<StatusCode, AdminError> {
    let admin = resolve_user(&gateway, bearer(&headers)?).await?;
    crate::authorize_resource_action(
        &gateway,
        admin.clone(),
        CONFIG_ACCOUNTS.to_owned(),
        "account.manage",
    )
    .await?;
    if person_id.trim().is_empty() || person_id.chars().any(char::is_control) {
        return Err(AdminError::Api(ApiError::bad_request()));
    }
    // A chief's second factor is reset by a chief, as their password is.
    let live = crate::access_admin::live(&gateway)?;
    let effective = live.effective();
    let editor = ai6::Editor::new(admin.clone(), &effective);
    let judged = crate::accounts::people_by_id(&gateway, &person_id).await?;
    if let Err(error) = crate::accounts::chief_guard_people(&effective, &editor, &judged) {
        audit(
            &gateway,
            &admin,
            "account.refused",
            None,
            CONFIG_ACCOUNTS,
            &format!("{person_id}: chief"),
        )
        .await?;
        return Err(error);
    }
    let accounts = factors_of(&gateway)?;
    audit(
        &gateway,
        &admin,
        "account.factor.reset",
        None,
        CONFIG_ACCOUNTS,
        &person_id,
    )
    .await?;
    let removed = person_id.clone();
    tokio::task::spawn_blocking(move || accounts.remove(removed))
        .await
        .map_err(|_| AdminError::Api(ApiError::internal()))?
        .map_err(|error| match error.status {
            Status::GUATIAO_ERR_NOT_FOUND => AdminError::Api(ApiError::not_found()),
            _ => AdminError::Api(ApiError::unavailable()),
        })?;
    end_logins(&gateway, &admin, &person_id, Vec::new()).await?;
    Ok(StatusCode::NO_CONTENT)
}
