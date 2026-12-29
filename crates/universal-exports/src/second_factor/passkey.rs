//! Passkeys (WebAuthn) at the gateway: the provider over the Registry's tables, the challenge a
//! sign-in asks for, the passkey as a first step and as a step after another, and a person's
//! own passkeys.
//!
//! A passkey names its own person, so it is offered before any step has named someone; after a
//! password it is asked of the person that step named. The answer is checked by the provider
//! (`coqui-access-passkey`), which takes a challenge once; the gateway counts every answer
//! against the address, as it counts a password. The challenge, the registrations waiting and
//! the passkeys are in the Registry, so a ceremony one gateway begins another finishes.
//!
//! A passkey provider account is named by the person's ID, so what the provider's directory
//! answers (`name`) is the ID the gateway's own directory is asked for.

use std::net::{IpAddr, SocketAddr};
use std::sync::Arc;
use std::time::Duration;

use ai6::directorates::m::access::{SignInContext, methods, purposes};
use ai6::guatiao::Status;
use ai6::guatiao::library::ProviderError;
use ai6::wire::login::{
    LoginRequest, PasskeyBegun, PasskeyChallenge, PasskeyChallengeRequest, PasskeyEnded,
    PasskeyFinish, PasskeyLabel, PasskeyList, PasskeyView,
};
use ai6::{
    AccountPut, Accounts, Attempt, CONFIG_ACCOUNTS, Directory, Person, RegistryBackend,
    SignInFactor, UnexPasskey, Verdict,
};
use axum::extract::{ConnectInfo, Path, State};
use axum::http::HeaderMap;
use axum::http::header::ORIGIN;
use axum::response::{IntoResponse, Response};
use axum::{Extension, Json};
use coqui_access::{Authenticator, ChallengeRequest, Challenger, Limit};
use coqui_access_passkey::{
    Algorithm, Attestation, OnRegression, Passkeys, ResidentKey, UserVerification,
    default_ceremony_limits,
};

use super::{Signed, address_of, bearer_steps, decided_for, no_store, person_by_id};
use crate::access_admin::{AdminError, audit};
use crate::factor_seal::FactorSealer;
use crate::throttle::Counted;
use crate::{
    AccessProviders, ApiError, Gateway, Lifetime, complete_login, require_login_origin, sign_in,
    unix_timestamp, waiting,
};

/// The ID the passkey provider is listed under in a sign-in policy.
pub const PASSKEY: &str = "coqui_access_passkey";

/// The longest passkey ID a route takes: an authenticator's credential ID, base64url.
const ID_BYTES: usize = 1_024;

fn word<T>(setting: &str, value: &str, choices: &[(&str, T)], words: &str) -> Result<T, String>
where
    T: Copy,
{
    choices
        .iter()
        .find(|(name, _)| *name == value)
        .map(|(_, choice)| *choice)
        .ok_or_else(|| format!("passkey.{setting} {value:?} is not {words}"))
}

/// The passkey provider over the Registry's tables, configured by `settings`, ready to use.
///
/// `rp_id` and `origins` default from `public_origin`, the gateway's own.
///
/// # Errors
///
/// Why the settings are refused.
pub fn passkey_provider(
    registry: &Arc<dyn RegistryBackend>,
    settings: &UnexPasskey,
    public_origin: &str,
    sealer: &Arc<FactorSealer>,
) -> Result<Arc<Passkeys>, String> {
    let origin = url::Url::parse(public_origin)
        .map_err(|_| "[unex] public_origin is not a URL".to_owned())?;
    let rp_id = match &settings.rp_id {
        Some(id) => id.clone(),
        None => origin
            .host_str()
            .map(str::to_owned)
            .ok_or_else(|| "[unex] public_origin names no host".to_owned())?,
    };
    let mut builder = Passkeys::builder()
        .rp_id(rp_id)
        .table(crate::passkey_store::accounts(registry, sealer))
        .pending(crate::passkey_store::registrations(registry, sealer))
        .ceremonies(crate::passkey_store::ceremonies(registry, sealer));
    if let Some(name) = &settings.rp_name {
        builder = builder.rp_name(name.clone());
    }
    if settings.origins.is_empty() {
        builder = builder.origin(origin.origin().ascii_serialization());
    }
    for origin in &settings.origins {
        builder = builder.origin(origin.clone());
    }
    if let Some(value) = &settings.user_verification {
        builder = builder.user_verification(word(
            "user_verification",
            value,
            &[
                ("required", UserVerification::Required),
                ("preferred", UserVerification::Preferred),
                ("discouraged", UserVerification::Discouraged),
            ],
            "required, preferred or discouraged",
        )?);
    }
    if let Some(value) = &settings.resident_key {
        builder = builder.resident_key(word(
            "resident_key",
            value,
            &[
                ("required", ResidentKey::Required),
                ("discouraged", ResidentKey::Discouraged),
            ],
            "required or discouraged",
        )?);
    }
    if let Some(value) = &settings.attestation {
        builder = builder.attestation(word(
            "attestation",
            value,
            &[
                ("none", Attestation::None),
                ("indirect", Attestation::Indirect),
                ("direct", Attestation::Direct),
            ],
            "none, indirect or direct",
        )?);
    }
    if !settings.algorithms.is_empty() {
        let mut algorithms = Vec::new();
        for value in &settings.algorithms {
            algorithms.push(word(
                "algorithms",
                value,
                &[
                    ("es256", Algorithm::Es256),
                    ("es384", Algorithm::Es384),
                    ("rs256", Algorithm::Rs256),
                    ("eddsa", Algorithm::Eddsa),
                ],
                "es256, es384, rs256 or eddsa",
            )?);
        }
        builder = builder.algorithms(algorithms);
    }
    builder = builder.reject_synced(settings.reject_synced);
    if let Some(seconds) = settings.enrol_seconds {
        builder = builder.enrol_seconds(seconds);
    }
    if let Some(seconds) = settings.ceremony_seconds {
        builder = builder.ceremony_seconds(seconds);
    }
    if let Some(count) = settings.max_credentials {
        builder = builder.max_credentials(Limit::at(count));
    }
    if settings.ceremonies_per_source.is_some() || settings.ceremonies_total.is_some() {
        let mut limits = default_ceremony_limits();
        if let Some(count) = settings.ceremonies_per_source {
            limits.per_source = usize::try_from(count).unwrap_or(usize::MAX);
        }
        if let Some(count) = settings.ceremonies_total {
            limits.total = usize::try_from(count).unwrap_or(usize::MAX);
        }
        builder = builder.ceremony_limits(limits);
    }
    if let Some(value) = &settings.counter_regression {
        builder = builder.counter_regression(word(
            "counter_regression",
            value,
            &[
                ("disable", OnRegression::Disable),
                ("refuse", OnRegression::Refuse),
            ],
            "disable or refuse",
        )?);
    }
    builder
        .build()
        .map(Arc::new)
        .map_err(|error| error.to_string())
}

/// The passkey provider this gateway loads.
fn passkeys_of(providers: &AccessProviders) -> Result<(String, Arc<Passkeys>), ApiError> {
    providers.passkeys.clone().ok_or_else(ApiError::not_found)
}

/// A provider call that failed, as a person sees it: a refusal the person caused, or no answer.
fn failed(error: &ProviderError) -> ApiError {
    if coqui_access::error::is_busy(error) {
        return ApiError::too_many_attempts(Duration::from_secs(1));
    }
    if error.status == Status::GUATIAO_ERR_NOT_FOUND {
        return ApiError::unauthorized();
    }
    ApiError::unavailable()
}

/// Whether the policy offers a passkey for `context`, and the providers it names for it.
async fn offered(
    gateway: &Gateway,
    providers: &AccessProviders,
    context: SignInContext,
) -> Result<Vec<String>, ApiError> {
    gateway
        .decide_sign_in(providers, context)
        .await
        .and_then(|decision| {
            decision
                .methods
                .into_iter()
                .find(|offer| offer.method == methods::PASSKEY)
        })
        .map(|offer| offer.providers)
        .ok_or_else(sign_in::not_accepted)
}

/// Refuses a passkey the offer does not list the provider for.
fn listed(id: &str, providers: &[String]) -> Result<(), ApiError> {
    if providers.is_empty() || providers.iter().any(|listed| listed == id) {
        Ok(())
    } else {
        Err(sign_in::not_accepted())
    }
}

/// `POST /v1/auth/passkey/challenge`: the challenge a sign-in's passkey answers, as the options
/// for `navigator.credentials.get` in the provider's own text.
///
/// With a `pending` sign-in the challenge is the named person's; without, any passkey of the
/// gateway answers it. The policy must offer a passkey for the request, and the address pays one
/// try for each challenge.
pub(crate) async fn challenge(
    state: State<Gateway>,
    connection: Option<Extension<ConnectInfo<SocketAddr>>>,
    headers: HeaderMap,
    body: Option<Json<PasskeyChallengeRequest>>,
) -> Result<Response, ApiError> {
    challenge_for(state, connection, headers, body)
        .await
        .map_err(ApiError::in_sign_in)
}

async fn challenge_for(
    State(gateway): State<Gateway>,
    connection: Option<Extension<ConnectInfo<SocketAddr>>>,
    headers: HeaderMap,
    body: Option<Json<PasskeyChallengeRequest>>,
) -> Result<Response, ApiError> {
    let address = address_of(connection);
    let from_browser = headers.contains_key(ORIGIN);
    if from_browser {
        require_login_origin(&gateway, &headers)?;
    }
    let providers = gateway.access.clone().ok_or_else(ApiError::unavailable)?;
    let (id, passkeys) = passkeys_of(&providers)?;
    let request = body.map(|Json(request)| request).unwrap_or_default();
    let context = gateway.sign_in_context(purposes::SIGN_IN, &headers, address, sign_in::SERVICE);
    let source = gateway.login_guard().source(&headers, address);
    let name = match request.pending.as_deref() {
        None => {
            // A method the policy does not offer from here costs the address nothing.
            listed(&id, &offered(&gateway, &providers, context).await?)?;
            if let Some(wait) = gateway.login_guard().asked(source, None).await {
                return Err(ApiError::too_many_attempts(wait));
            }
            None
        }
        Some(token) => {
            if let Some(wait) = gateway.login_guard().asked(source, None).await {
                return Err(ApiError::too_many_attempts(wait));
            }
            let waiting = waiting::find(&gateway, from_browser, token)
                .await?
                .ok_or_else(ApiError::ended)?;
            let person = match waiting::person_id(&waiting) {
                Some(id) => person_by_id(&providers, id).await?,
                None => None,
            }
            .ok_or_else(ApiError::ended)?;
            let context = waiting.context(person.clone(), context);
            listed(&id, &offered(&gateway, &providers, context).await?)?;
            Some(person.id)
        }
    };
    let asked = ChallengeRequest {
        method: Some(methods::PASSKEY.to_owned()),
        name,
        peer: Some(source.to_string()),
    };
    let made = tokio::task::spawn_blocking(move || passkeys.challenge(asked))
        .await
        .map_err(|_| ApiError::internal())?
        .map_err(|error| failed(&error))?;
    let left = made.expires_unix as f64 - unix_timestamp()?;
    Ok(no_store(
        Json(PasskeyChallenge {
            challenge: made.challenge,
            options: made.options,
            expires_in: left.max(0.0),
        })
        .into_response(),
    ))
}

/// The person a passkey answer names, when it is right for `challenge`, the gateway's own
/// directory having the last word. The caller counts the try.
async fn named_by(
    providers: &AccessProviders,
    passkeys: &Arc<Passkeys>,
    challenge: Option<String>,
    answer: String,
    source: IpAddr,
) -> Result<(Person, Option<String>), ApiError> {
    let challenge = challenge
        .filter(|challenge| !challenge.is_empty())
        .ok_or_else(ApiError::bad_request)?;
    if answer.is_empty() {
        return Err(ApiError::bad_request());
    }
    let attempt = Attempt {
        secret: Some(answer),
        challenge: Some(challenge),
        peer: Some(source.to_string()),
        secure: Some(true),
        method: Some(methods::PASSKEY.to_owned()),
        ..Attempt::default()
    };
    let provider = passkeys.clone();
    let (kept, credential) = tokio::task::spawn_blocking(
        move || -> Result<Option<(Person, Option<String>)>, ProviderError> {
            let Verdict::Valid(lookup) = provider.authenticate(attempt)? else {
                return Ok(None);
            };
            // The passkey the answer was made with, as the provider says it.
            let credential = lookup
                .claims
                .as_ref()
                .and_then(|claims| claims.values.get(CREDENTIAL_CLAIM))
                .and_then(|values| values.first().cloned());
            Ok(provider.lookup(lookup)?.map(|person| (person, credential)))
        },
    )
    .await
    .map_err(|_| ApiError::internal())?
    .map_err(|error: ProviderError| failed(&error))?
    .ok_or_else(ApiError::unauthorized)?;
    // The provider's account is named by the person's ID.
    let person = person_by_id(providers, kept.name)
        .await?
        .ok_or_else(ApiError::unauthorized)?;
    Ok((person, credential))
}

/// The claim in which a passkey sign-in carries the ID of the passkey it used.
const CREDENTIAL_CLAIM: &str = "passkey.credential";

/// The step a passkey made, naming the passkey where the provider said which.
fn passkey_step(
    id: &str,
    person: &Person,
    credential: Option<String>,
) -> Result<SignInFactor, ApiError> {
    let step = sign_in::step(methods::PASSKEY, Some(id), person)?;
    match credential {
        Some(credential) => step
            .with_credential(credential)
            .map_err(|_| ApiError::internal()),
        None => Ok(step),
    }
}

/// The step a passkey makes after an earlier step named `person`: the answer must be theirs.
pub(super) async fn step(
    providers: &AccessProviders,
    person: &Person,
    allowed: &[String],
    challenge: Option<String>,
    answer: String,
    source: IpAddr,
) -> Result<SignInFactor, ApiError> {
    let (id, passkeys) = passkeys_of(providers)?;
    listed(&id, allowed)?;
    let (named, credential) = named_by(providers, &passkeys, challenge, answer, source).await?;
    if named.id != person.id {
        return Err(ApiError::unauthorized());
    }
    passkey_step(&id, &named, credential)
}

/// `POST /v1/auth/login` with `method: "passkey"` and no sign-in under way: the passkey is the
/// first step, and names the person.
pub(crate) async fn first_step(
    gateway: &Gateway,
    connection: Option<SocketAddr>,
    headers: &HeaderMap,
    request: LoginRequest,
) -> Result<Response, ApiError> {
    let from_browser = headers.contains_key(ORIGIN);
    if from_browser {
        require_login_origin(gateway, headers)?;
    }
    let lifetime = Lifetime::of(gateway, request.ttl_seconds)?;
    let wants_cookie = from_browser && request.session_cookie != Some(false);
    let providers = gateway.access.clone().ok_or_else(ApiError::unavailable)?;
    let (id, passkeys) = passkeys_of(&providers)?;
    // Decided before the provider is asked or a try is counted: a refusal costs the address
    // nothing.
    let context = gateway.sign_in_context(purposes::SIGN_IN, headers, connection, sign_in::SERVICE);
    listed(&id, &offered(gateway, &providers, context.clone()).await?)?;
    let source = gateway.login_guard().source(headers, connection);
    let counted = gateway
        .login_guard()
        .probe(source)
        .await
        .map_err(ApiError::too_many_attempts)?;
    let named = named_by(
        &providers,
        &passkeys,
        request.challenge.clone(),
        request.secret.clone(),
        source,
    )
    .await;
    // A right passkey is no failure, whatever the policy still asks for after it.
    counted.settle(&named).await;
    let (person, credential) = named?;
    let factors = vec![passkey_step(&id, &person, credential)?];
    let decision = gateway
        .decide_sign_in(
            &providers,
            SignInContext {
                done: Gateway::passed(&factors),
                person: Some(person.clone()),
                ..context
            },
        )
        .await;
    match decision {
        Some(decision) if decision.complete => {
            complete_login(
                gateway,
                from_browser,
                wants_cookie,
                lifetime,
                person,
                factors,
            )
            .await
        }
        Some(decision) if !decision.methods.is_empty() => {
            gateway
                .wait_for_next_step(
                    &person,
                    factors,
                    decision,
                    from_browser,
                    waiting::Asked::from(&request),
                    coqui_access_kit::flow::Marks::default(),
                )
                .await
        }
        _ => Err(ApiError::unauthorized()),
    }
}

/// What a person does with their own passkeys.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Doing {
    /// Adding one: judged under `enrol` where a `sign_in_policy` is configured.
    Adding,
    /// Naming one or taking one away, which any sign-in the policy still accepts does: a lost
    /// device must not stay a way in because nobody may add another.
    Keeping,
}

/// Whether the policy lets this sign-in add a passkey from here.
async fn may_add(
    gateway: &Gateway,
    headers: &HeaderMap,
    address: Option<SocketAddr>,
    signed: &Signed,
) -> Result<bool, ApiError> {
    let providers = gateway.access.clone().ok_or_else(ApiError::unavailable)?;
    decided_for(
        gateway,
        headers,
        address,
        providers.passkey_registration_purpose(),
        &signed.person,
        &signed.factors,
    )
    .await
}

/// The signed-in person whom the policy lets do this from here, with the provider, and the count
/// of this request, which the caller settles by how it ends.
async fn managing(
    doing: Doing,
    gateway: &Gateway,
    connection: Option<Extension<ConnectInfo<SocketAddr>>>,
    headers: &HeaderMap,
) -> Result<(Signed, Arc<Passkeys>, IpAddr, Counted), AdminError> {
    let address = address_of(connection);
    let providers = gateway.access.clone().ok_or_else(ApiError::unavailable)?;
    let (_, passkeys) = passkeys_of(&providers)?;
    let signed = bearer_steps(gateway, headers).await?;
    match doing {
        Doing::Adding if !may_add(gateway, headers, address, &signed).await? => {
            return Err(super::refused_because(
                "the sign-in policy lets nobody add a passkey with this sign-in from here: it \
                 needs a rule for `enrol` that does, which an administrator writes",
            ));
        }
        // Signed in by a method the policy still allows from here, as a renewal asks.
        Doing::Keeping
            if !decided_for(
                gateway,
                headers,
                address,
                purposes::RESUME,
                &signed.person,
                &signed.factors,
            )
            .await? =>
        {
            return Err(super::refused_because(
                "passkeys are not managed from this sign-in",
            ));
        }
        Doing::Adding | Doing::Keeping => {}
    }
    let refusal = providers.factor_sealer.as_ref().map_or_else(
        || Some("no [unex] factor_key is configured".to_owned()),
        |sealer| sealer.refusal(),
    );
    if let Some(why) = refusal {
        return Err(AdminError::Conflict(format!(
            "passkeys cannot be kept: {why}"
        )));
    }
    let source = gateway.login_guard().source(headers, address);
    let counted = gateway
        .login_guard()
        .own(source, &signed.person.id)
        .await
        .map_err(ApiError::too_many_attempts)?;
    Ok((signed, passkeys, source, counted))
}

async fn put(passkeys: Arc<Passkeys>, put: AccountPut) -> Result<Option<String>, ProviderError> {
    tokio::task::spawn_blocking(move || passkeys.put(put).map(|outcome| outcome.secret))
        .await
        .map_err(|_| ProviderError::internal("a passkey call did not finish"))?
}

fn view(
    passkeys: &Passkeys,
    person: &Person,
    current: &[SignInFactor],
) -> Result<Vec<PasskeyView>, ApiError> {
    // A step that names no passkey may have been any of them, and ends with any.
    let opened = |id: &str| {
        current.iter().any(|step| {
            step.method() == methods::PASSKEY && step.credential().is_none_or(|used| used == id)
        })
    };
    let accounts = passkeys.accounts().map_err(|_| ApiError::unavailable())?;
    Ok(accounts
        .into_iter()
        .find(|account| account.name == person.id)
        .and_then(|account| account.credentials)
        .unwrap_or_default()
        .into_iter()
        .map(|credential| PasskeyView {
            opened_this_sign_in: opened(&credential.id),
            id: credential.id,
            label: credential.label,
            made_unix: credential.made_unix,
            used_unix: credential.used_unix,
            disabled: credential.disabled.unwrap_or(false),
            synced: credential.synced,
        })
        .collect())
}

async fn listing(
    passkeys: Arc<Passkeys>,
    person: Person,
    current: Vec<SignInFactor>,
    may_register: bool,
    ended: Option<PasskeyEnded>,
) -> Result<Response, ApiError> {
    let list = tokio::task::spawn_blocking(move || view(&passkeys, &person, &current))
        .await
        .map_err(|_| ApiError::internal())??;
    Ok(no_store(
        Json(PasskeyList {
            configured: true,
            passkeys: list,
            may_register,
            ended,
        })
        .into_response(),
    ))
}

/// What a person's passkey ID may be: the characters of base64url, bounded.
fn passkey_id(id: &str) -> Result<(), AdminError> {
    let fits = !id.is_empty()
        && id.len() <= ID_BYTES
        && id
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-' || byte == b'_');
    if fits {
        Ok(())
    } else {
        Err(AdminError::Api(ApiError::not_found()))
    }
}

/// Whether `id` is one of `person`'s own passkeys: another person's, or none, is not found.
async fn owned(passkeys: Arc<Passkeys>, person: Person, id: &str) -> Result<(), AdminError> {
    let own = tokio::task::spawn_blocking(move || view(&passkeys, &person, &[]))
        .await
        .map_err(|_| AdminError::Api(ApiError::internal()))??;
    if own.iter().any(|passkey| passkey.id == id) {
        Ok(())
    } else {
        Err(AdminError::Api(ApiError::not_found()))
    }
}

/// What a provider's refusal of a registration or a change says to the person.
fn refusal(error: &ProviderError) -> AdminError {
    match error.status {
        Status::GUATIAO_ERR_BAD_VALUE => AdminError::Refused(
            "that passkey is refused, or the registration ran out; begin again".to_owned(),
        ),
        Status::GUATIAO_ERR_NOT_FOUND => {
            AdminError::Conflict("no such passkey, or no registration is waiting".to_owned())
        }
        _ => AdminError::Api(ApiError::unavailable()),
    }
}

/// `GET /v1/user/passkeys`: the signed-in person's own passkeys.
pub(crate) async fn list(
    State(gateway): State<Gateway>,
    connection: Option<Extension<ConnectInfo<SocketAddr>>>,
    headers: HeaderMap,
) -> Result<Response, ApiError> {
    let address = address_of(connection);
    let providers = gateway.access.clone().ok_or_else(ApiError::unavailable)?;
    let Ok((_, passkeys)) = passkeys_of(&providers) else {
        return Ok(no_store(
            Json(PasskeyList {
                configured: false,
                passkeys: Vec::new(),
                may_register: false,
                ended: None,
            })
            .into_response(),
        ));
    };
    let signed = bearer_steps(&gateway, &headers).await?;
    let may_register = may_add(&gateway, &headers, address, &signed).await?;
    listing(passkeys, signed.person, signed.factors, may_register, None).await
}

/// `POST /v1/user/passkeys/begin`: the options for `navigator.credentials.create`. The person
/// must be signed in by a method the policy still allows.
pub(crate) async fn begin(
    State(gateway): State<Gateway>,
    connection: Option<Extension<ConnectInfo<SocketAddr>>>,
    headers: HeaderMap,
) -> Result<Response, AdminError> {
    let (signed, passkeys, source, counted) =
        managing(Doing::Adding, &gateway, connection, &headers).await?;
    let person = signed.person;
    let done: Result<Response, AdminError> = async {
        // What is begun is kept until it ends, so beginning is counted however it goes.
        if let Some(wait) = gateway.login_guard().asked(source, Some(&person.id)).await {
            return Err(ApiError::too_many_attempts(wait).into());
        }
        let begun = AccountPut {
            name: person.id.clone(),
            display_name: Some(
                person
                    .display_name
                    .clone()
                    .unwrap_or_else(|| person.name.clone()),
            ),
            ..AccountPut::default()
        };
        let options = put(passkeys, begun)
            .await
            .map_err(|error| refusal(&error))?
            .ok_or(AdminError::Api(ApiError::internal()))?;
        Ok(no_store(Json(PasskeyBegun { options }).into_response()))
    }
    .await;
    counted.settle(&done).await;
    done
}

/// `POST /v1/user/passkeys/finish`: the browser's answer to what `begin` gave. Audited
/// `passkey.registered` before it is kept.
pub(crate) async fn finish(
    State(gateway): State<Gateway>,
    connection: Option<Extension<ConnectInfo<SocketAddr>>>,
    headers: HeaderMap,
    Json(finish): Json<PasskeyFinish>,
) -> Result<Response, AdminError> {
    let (signed, passkeys, _, counted) =
        managing(Doing::Adding, &gateway, connection, &headers).await?;
    let person = signed.person;
    let done: Result<Response, AdminError> = async {
        audit(
            &gateway,
            &person,
            "passkey.registered",
            None,
            CONFIG_ACCOUNTS,
            &person.id,
        )
        .await?;
        let confirmed = AccountPut {
            name: person.id.clone(),
            secret: Some(finish.answer),
            display_name: finish.label,
            ..AccountPut::default()
        };
        put(passkeys.clone(), confirmed)
            .await
            .map_err(|error| refusal(&error))?;
        Ok(listing(passkeys, person, signed.factors, true, None).await?)
    }
    .await;
    counted.settle(&done).await;
    done
}

/// `PATCH /v1/user/passkeys/{id}`: what the person calls one of their passkeys.
pub(crate) async fn relabel(
    State(gateway): State<Gateway>,
    connection: Option<Extension<ConnectInfo<SocketAddr>>>,
    headers: HeaderMap,
    Path(id): Path<String>,
    Json(change): Json<PasskeyLabel>,
) -> Result<Response, AdminError> {
    passkey_id(&id)?;
    let address = address_of(connection);
    let (signed, passkeys, _, counted) =
        managing(Doing::Keeping, &gateway, connection, &headers).await?;
    let may_register = may_add(&gateway, &headers, address, &signed).await?;
    let person = signed.person;
    let done: Result<Response, AdminError> = async {
        owned(passkeys.clone(), person.clone(), &id).await?;
        let changed = AccountPut {
            name: person.id.clone(),
            secret: Some(format!("label:{id}")),
            display_name: Some(change.label),
            ..AccountPut::default()
        };
        put(passkeys.clone(), changed)
            .await
            .map_err(|error| refusal(&error))?;
        Ok(listing(passkeys, person, signed.factors, may_register, None).await?)
    }
    .await;
    counted.settle(&done).await;
    done
}

/// `DELETE /v1/user/passkeys/{id}`: takes one of the person's passkeys away. Audited
/// `passkey.removed` before it goes.
pub(crate) async fn remove(
    State(gateway): State<Gateway>,
    connection: Option<Extension<ConnectInfo<SocketAddr>>>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> Result<Response, AdminError> {
    passkey_id(&id)?;
    let address = address_of(connection);
    let (signed, passkeys, _, counted) =
        managing(Doing::Keeping, &gateway, connection, &headers).await?;
    let may_register = may_add(&gateway, &headers, address, &signed).await?;
    let person = signed.person;
    // This sign-in goes with the passkey when it was opened with it, or with one nothing names.
    let this_sign_in = signed.factors.iter().any(|step| {
        step.method() == methods::PASSKEY && step.credential().is_none_or(|used| used == id)
    });
    let current = signed.factors;
    let done: Result<Response, AdminError> = async {
        owned(passkeys.clone(), person.clone(), &id).await?;
        audit(
            &gateway,
            &person,
            "passkey.removed",
            None,
            CONFIG_ACCOUNTS,
            &person.id,
        )
        .await?;
        let removed = AccountPut {
            name: person.id.clone(),
            secret: Some(format!("remove:{id}")),
            ..AccountPut::default()
        };
        put(passkeys.clone(), removed)
            .await
            .map_err(|error| refusal(&error))?;
        // After the passkey is gone, so a sign-in that finishes meanwhile is stopped by
        // `still_held` or caught here. Every gateway reads the same Registry.
        let (store, person_id, credential) =
            (super::registry(&gateway)?, person.id.clone(), id.clone());
        let ended =
            super::blocking(move || store.revoke_passkey_logins(&person_id, &credential)).await?;
        audit(
            &gateway,
            &person,
            "passkey.sign_ins_ended",
            None,
            CONFIG_ACCOUNTS,
            &format!(
                "{}: {} opened with it, {} of an unknown passkey",
                person.id, ended.opened, ended.unknown
            ),
        )
        .await?;
        let ended = PasskeyEnded {
            opened: ended.opened,
            unknown: ended.unknown,
            this_sign_in,
        };
        Ok(listing(passkeys, person, current, may_register, Some(ended)).await?)
    }
    .await;
    counted.settle(&done).await;
    done
}

/// Refuses a sign-in, already kept, that a passkey which is gone or disabled opened: one that passed
/// the passkey before it was removed and finished after. It is ended with the rest that passkey
/// opened, and refused. A step that names no passkey is not asked. Checked after the records are
/// kept, so a removal either sweeps them or is seen here.
pub(crate) async fn still_held(
    gateway: &Gateway,
    person: &Person,
    factors: &[SignInFactor],
) -> Result<(), ApiError> {
    let used: Vec<&str> = factors
        .iter()
        .filter(|step| step.method() == methods::PASSKEY)
        .filter_map(SignInFactor::credential)
        .collect();
    if used.is_empty() {
        return Ok(());
    }
    let providers = gateway.access.clone().ok_or_else(ApiError::unavailable)?;
    let (_, passkeys) = passkeys_of(&providers)?;
    let owner = person.clone();
    let held = tokio::task::spawn_blocking(move || view(&passkeys, &owner, &[]))
        .await
        .map_err(|_| ApiError::internal())??;
    let Some(gone) = used.iter().find(|id| {
        !held
            .iter()
            .any(|passkey| passkey.id == **id && !passkey.disabled)
    }) else {
        return Ok(());
    };
    // The sign-in is kept already: end it with the rest the passkey opened.
    let (store, person_id, gone) = (
        super::registry(gateway)?,
        person.id.clone(),
        (*gone).to_owned(),
    );
    super::blocking(move || store.revoke_passkey_logins(&person_id, &gone)).await?;
    Err(ApiError::unauthorized())
}
