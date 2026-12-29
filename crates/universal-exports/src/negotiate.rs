//! `POST /v1/auth/negotiate`: signing in with the Kerberos ticket the client's machine already
//! holds, by the HTTP `Negotiate` scheme (RFC 4559).
//!
//! The ticket travels in `Authorization` and is judged by a `coqui_negotiator` provider; the
//! directory names the person, and the sign-in policy decides `negotiate` as it does any other
//! method. An exchange that takes another round trip is kept by the provider under a name this
//! gateway hands the client in a cookie. No token, header or cookie is ever logged.
//!
//! A `401` with `WWW-Authenticate: Negotiate` asks for a ticket, or for the next one; a `401`
//! without it refuses the one that came.

use std::path::PathBuf;
use std::sync::{Mutex, PoisonError};

use super::*;

use ai6::directorates::m::access::{
    Negotiated, Negotiation, NegotiationStep, Negotiator, methods, purposes,
};
use ai6::guatiao::library::ProviderError;
use ai6::wire::login::NegotiateRequest;
use ai6::{Limit, UnexNegotiate};
use axum::http::header::WWW_AUTHENTICATE;
use base64::Engine as _;
use base64::engine::general_purpose::{STANDARD, URL_SAFE_NO_PAD};
use rustls::pki_types::CertificateDer;
use rustls::pki_types::pem::PemObject as _;
use sha2::{Sha224, Sha384, Sha512};
use x509_parser::prelude::{FromDer as _, X509Certificate};
use x509_parser::signature_algorithm::SignatureAlgorithm;

/// The ID the Negotiate provider is listed under in `authenticators` and in a sign-in policy.
pub const NEGOTIATE: &str = ai6::directorates::m::config::SignInProvider::NEGOTIATE;

/// The scheme's name in `Authorization` and `WWW-Authenticate`.
const SCHEME: &str = "Negotiate";

/// The cookie that names an exchange between its round trips; only this route reads it.
const CONTEXT_COOKIE: &str = "__Secure-ai6_negotiate";

/// The Negotiate provider, and what it is told of the connection a ticket came on.
#[derive(Clone)]
pub(super) struct Negotiating {
    /// The ID a sign-in policy lists it by.
    pub(super) id: String,
    pub(super) negotiator: Arc<dyn Negotiator>,
    /// The channel binding of the certificate clients see; none when no certificate is named.
    pub(super) binding: Option<Arc<ChannelBinding>>,
}

/// The channel binding a Negotiate provider is told with each ticket: bytes that stay, or that of
/// the certificate a file holds.
///
/// Of a file, the certificate it holds now is the only one a ticket may be bound to. One bound to
/// the certificate before it cannot be told from one passed on by whoever still answers with that
/// certificate, so it is refused as any other binding is.
#[derive(Debug)]
pub struct ChannelBinding(Bound);

#[derive(Debug)]
enum Bound {
    To(Vec<u8>),
    ToFile(PathBuf, Mutex<Certificate>),
}

/// The certificate file as it was last read whole.
#[derive(Debug)]
struct Certificate {
    pem: Vec<u8>,
    binding: Vec<u8>,
    /// Whether the file last read did not say what to bind to, which is logged once.
    unread: bool,
}

impl From<Vec<u8>> for ChannelBinding {
    fn from(binding: Vec<u8>) -> Self {
        Self(Bound::To(binding))
    }
}

impl ChannelBinding {
    /// The binding of the first certificate of the PEM file `path`, taken up again when the file
    /// holds another: a renewal needs no restart.
    ///
    /// # Errors
    ///
    /// Why the file cannot be read, or what [`tls_server_end_point`] says of it.
    pub fn of_certificate(path: impl Into<PathBuf>) -> Result<Self, String> {
        let path = path.into();
        let pem = std::fs::read(&path).map_err(|error| error.to_string())?;
        let held = Certificate {
            binding: tls_server_end_point(&pem)?,
            pem,
            unread: false,
        };
        Ok(Self(Bound::ToFile(path, Mutex::new(held))))
    }

    /// The binding now. It reads the file, so it is called where blocking is allowed. A file that
    /// cannot be read, or that is half written, leaves the last good one in force.
    pub fn current(&self) -> Vec<u8> {
        let (path, held) = match &self.0 {
            Bound::To(binding) => return binding.clone(),
            Bound::ToFile(path, held) => (path, held),
        };
        let mut held = held.lock().unwrap_or_else(PoisonError::into_inner);
        // Compared whole: a time or a length can be the same for another certificate.
        let read = std::fs::read(path)
            .map_err(|error| error.to_string())
            .and_then(|pem| {
                if pem == held.pem {
                    return Ok(None);
                }
                tls_server_end_point(&pem).map(|binding| Some((pem, binding)))
            });
        match read {
            Ok(renewed) => {
                if let Some((pem, binding)) = renewed {
                    held.pem = pem;
                    held.binding = binding;
                    tracing::info!(
                        "[unex.negotiate] binding_certificate {}: tickets are bound to the \
                         certificate it holds now",
                        path.display()
                    );
                }
                held.unread = false;
            }
            Err(error) => {
                if !std::mem::replace(&mut held.unread, true) {
                    tracing::warn!(
                        "[unex.negotiate] binding_certificate {}: {error}; tickets stay bound to \
                         the last certificate read from it",
                        path.display()
                    );
                }
            }
        }
        held.binding.clone()
    }
}

/// The step a ticket proved, for a sign-in to begin with or to go on with.
pub(super) struct Proven {
    pub(super) person: Person,
    pub(super) step: SignInFactor,
    /// When the first token of the sign-in ends at the latest, Unix seconds.
    pub(super) until_unix: Option<i64>,
}

/// `POST /v1/auth/negotiate`; a refusal says its word beside its status.
pub(super) async fn negotiate(
    State(gateway): State<Gateway>,
    connection: Option<Extension<ConnectInfo<SocketAddr>>>,
    headers: HeaderMap,
    Json(request): Json<NegotiateRequest>,
) -> Response {
    let address = connection.map(|Extension(ConnectInfo(address))| address);
    let mut response = match round(&gateway, address, &headers, request).await {
        Ok(response) => response,
        Err(error) => error.in_sign_in().into_response(),
    };
    // An answer that names no next round ends the exchange the cookie named.
    let goes_on = response
        .headers()
        .get_all(SET_COOKIE)
        .iter()
        .any(|cookie| cookie.as_bytes().starts_with(CONTEXT_COOKIE.as_bytes()));
    if !goes_on
        && context_of(&headers).is_some()
        && let Ok(ended) = context_cookie("", 0)
    {
        response.headers_mut().append(SET_COOKIE, ended);
    }
    response
}

/// One round trip: asks for a ticket, sends the provider's next token, or ends the sign-in's step.
async fn round(
    gateway: &Gateway,
    address: Option<SocketAddr>,
    headers: &HeaderMap,
    request: NegotiateRequest,
) -> Result<Response, ApiError> {
    let from_browser = headers.contains_key(ORIGIN);
    if from_browser {
        require_login_origin(gateway, headers)?;
    }
    let settings = gateway.config.unex().negotiate.clone();
    let secure = headers
        .get("x-forwarded-proto")
        .is_some_and(|proto| proto == "https");
    if !secure && !settings.plain {
        journal_login_refusal(LoginCheck::ForwardedProto);
        return Err(ApiError::forbidden());
    }
    let providers = gateway.access.clone().ok_or_else(ApiError::not_found)?;
    let negotiating = providers
        .negotiating
        .clone()
        .ok_or_else(ApiError::not_found)?;
    let lifetime = Lifetime::of(gateway, request.ttl_seconds)?;
    let context = gateway.sign_in_context(purposes::SIGN_IN, headers, address, sign_in::SERVICE);
    // Decided before the provider is asked or a try is counted: a refusal costs the address
    // nothing. The next step of a sign-in under way is decided with its person, further on.
    if request.pending.is_none() {
        offered(gateway, &providers, &negotiating.id, context.clone()).await?;
    }
    let Some(ticket) = presented(headers, settings.header_bytes)? else {
        return challenge(None);
    };
    let guard = gateway.ticket_guard();
    let source = guard.source(headers, address);
    let counted = guard
        .probe(source)
        .await
        .map_err(ApiError::too_many_attempts)?;
    // Only a sign-in under way brings a ticket to the provider. One that ended and one that never
    // was are answered alike.
    if let Some(pending) = &request.pending {
        let under_way = waiting::find(gateway, from_browser, pending)
            .await
            .and_then(|found| found.map(drop).ok_or_else(ApiError::ended));
        if let Err(error) = under_way {
            let refused = Err(error);
            counted.settle(&refused).await;
            return refused;
        }
    }
    let negotiation = Negotiation {
        token: ticket.into(),
        context: context_of(headers),
        peer: Some(source.to_string()),
        secure: Some(secure),
        channel_binding: None,
    };
    let ended = match ask(&negotiating, negotiation).await {
        Ok(NegotiationStep::Continue(next)) => {
            // No guess and no failure, but the provider now keeps something for this address:
            // counted as a passkey challenge is, apart from those. One too many stays a failure
            // as well.
            if let Some(wait) = guard.asked(source, None).await {
                return Err(ApiError::too_many_attempts(wait));
            }
            counted.not_judged().await;
            let mut response = challenge(Some(&next.token.0))?;
            let seconds = settings.context_seconds.0.as_secs_f64().ceil() as u64;
            response
                .headers_mut()
                .append(SET_COOKIE, context_cookie(&next.context, seconds)?);
            return Ok(response);
        }
        Ok(NegotiationStep::Done(negotiated)) => Ok(negotiated),
        Err(error) => Err(error),
    };
    let named = match ended {
        Ok(negotiated) => {
            let reply = negotiated.token.clone();
            proven(&providers, &negotiating.id, negotiated, &settings)
                .await
                .map(|proven| (proven, reply))
        }
        Err(error) => Err(error),
    };
    // A right ticket is no failure, whatever the policy still asks for after it.
    counted.settle(&named).await;
    let (proven, reply) = named?;
    let mut response = match request.pending {
        Some(pending) => {
            let next = LoginRequest {
                pending: Some(pending),
                method: Some(methods::NEGOTIATE.to_owned()),
                ..LoginRequest::default()
            };
            second_factor::continue_login(gateway, address, None, headers, next, Some(proven))
                .await?
        }
        None => {
            let asked = waiting::Asked {
                ttl_seconds: request.ttl_seconds,
                session_cookie: request.session_cookie,
                until_unix: proven.until_unix,
            };
            first_step(
                gateway,
                &providers,
                from_browser,
                lifetime,
                context,
                proven,
                asked,
            )
            .await?
        }
    };
    // The provider's last token, by which the client knows the server it asked.
    if let Some(reply) = reply {
        response
            .headers_mut()
            .insert(WWW_AUTHENTICATE, scheme_line(Some(&reply.0))?);
    }
    Ok(response)
}

/// Decides a sign-in whose first step is a ticket: complete, waiting for its next step, or refused.
async fn first_step(
    gateway: &Gateway,
    providers: &AccessProviders,
    from_browser: bool,
    lifetime: Lifetime,
    context: SignInContext,
    proven: Proven,
    asked: waiting::Asked,
) -> Result<Response, ApiError> {
    let Proven { person, step, .. } = proven;
    let factors = vec![step];
    let decision = gateway
        .decide_sign_in(
            providers,
            SignInContext {
                done: Gateway::passed(&factors),
                person: Some(person.clone()),
                ..context
            },
        )
        .await;
    match decision {
        Some(decision) if decision.complete => {
            let wants_cookie = from_browser && asked.session_cookie != Some(false);
            let lifetime = lifetime.until(asked.until_unix)?;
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
                    asked,
                    Marks::default(),
                )
                .await
        }
        _ => Err(ApiError::unauthorized()),
    }
}

/// `ttl`, or what is left until `until_unix` when that is sooner.
///
/// # Errors
///
/// `401` when that time has passed.
pub(super) fn capped(ttl: Duration, until_unix: Option<i64>) -> Result<Duration, ApiError> {
    let Some(until) = until_unix else {
        return Ok(ttl);
    };
    let left = until as f64 - unix_timestamp()?;
    if left <= 0.0 {
        return Err(ApiError::unauthorized());
    }
    Ok(Duration::try_from_secs_f64(left).map_or(ttl, |left| ttl.min(left)))
}

/// Refuses unless the policy offers `negotiate` for `context` through the provider `id`.
async fn offered(
    gateway: &Gateway,
    providers: &AccessProviders,
    id: &str,
    context: SignInContext,
) -> Result<(), ApiError> {
    gateway
        .decide_sign_in(providers, context)
        .await
        .into_iter()
        .flat_map(|decision| decision.methods)
        .find(|offer| offer.method == methods::NEGOTIATE)
        .filter(|offer| lists(&offer.providers, id))
        .map(|_| ())
        .ok_or_else(sign_in::not_accepted)
}

/// Whether an offer that names `providers` is for the provider `id`; one that names none is for
/// every provider.
pub(super) fn lists(providers: &[String], id: &str) -> bool {
    providers.is_empty() || providers.iter().any(|listed| listed == id)
}

/// Asks the provider, whose own failure is no verdict on the client: `503`, and why in the log.
async fn ask(
    negotiating: &Negotiating,
    mut negotiation: Negotiation,
) -> Result<NegotiationStep, ApiError> {
    let negotiator = Arc::clone(&negotiating.negotiator);
    // A request that did not come over TLS was bound to no certificate.
    let binding = negotiating
        .binding
        .clone()
        .filter(|_| negotiation.secure == Some(true));
    tokio::task::spawn_blocking(move || {
        negotiation.channel_binding = binding.map(|binding| binding.current().into());
        negotiator.negotiate(negotiation)
    })
    .await
    .map_err(|_| ApiError::internal())?
    .map_err(|error: ProviderError| {
        tracing::warn!(
            provider = negotiating.id,
            "single sign-on could not judge a ticket: {error}"
        );
        let mut refusal = ApiError::refused(
            StatusCode::SERVICE_UNAVAILABLE,
            "single sign-on is not available now; try again or sign in another way".to_owned(),
        );
        if coqui_access::error::is_busy(&error) {
            refusal.retry_after_seconds = Some(1);
        }
        refusal
    })
}

/// The person an exchange proved, as the directory has them, and how long their first token may
/// last by the ticket and by `max_ttl`.
async fn proven(
    providers: &AccessProviders,
    id: &str,
    negotiated: Negotiated,
    settings: &UnexNegotiate,
) -> Result<Proven, ApiError> {
    let Verdict::Valid(lookup) = negotiated.verdict else {
        return Err(ApiError::unauthorized());
    };
    let directory = providers.directory.clone();
    let person = tokio::task::spawn_blocking(move || directory.lookup(lookup))
        .await
        .map_err(|_| ApiError::internal())?
        .map_err(|_| ApiError::internal())?
        .ok_or_else(|| {
            journal_login_refusal(LoginCheck::DirectoryMiss);
            ApiError::unauthorized()
        })?;
    let now = unix_timestamp()? as i64;
    let most = settings.max_ttl.get().map(|most| {
        let seconds = i64::try_from(most.as_secs().max(1)).unwrap_or(i64::MAX);
        now.saturating_add(seconds)
    });
    let until_unix = match (negotiated.expires_unix, most) {
        (Some(ticket), Some(most)) => Some(ticket.min(most)),
        (ticket, most) => ticket.or(most),
    };
    capped(Duration::MAX, until_unix)?;
    Ok(Proven {
        step: sign_in::step(methods::NEGOTIATE, Some(id), &person)?,
        person,
        until_unix,
    })
}

/// The ticket of the request, decoded; `None` when it carries none of this scheme.
fn presented(headers: &HeaderMap, most: Limit) -> Result<Option<Vec<u8>>, ApiError> {
    let Some(value) = headers.get(AUTHORIZATION) else {
        return Ok(None);
    };
    if !most.allows(value.len()) {
        return Err(ApiError::refused(
            StatusCode::REQUEST_HEADER_FIELDS_TOO_LARGE,
            "the ticket is longer than this gateway reads".to_owned(),
        ));
    }
    let Some((scheme, token)) = value
        .to_str()
        .ok()
        .and_then(|value| value.trim().split_once(' '))
    else {
        return Ok(None);
    };
    let token = token.trim();
    if !scheme.eq_ignore_ascii_case(SCHEME) || token.is_empty() {
        return Ok(None);
    }
    STANDARD
        .decode(token)
        .map(Some)
        .map_err(|_| ApiError::bad_request())
}

/// The `401` that asks for a ticket, or, with the provider's `token`, for the next one.
fn challenge(token: Option<&[u8]>) -> Result<Response, ApiError> {
    let line = scheme_line(token)?;
    let mut response = ApiError::unauthorized().into_response();
    response.headers_mut().insert(WWW_AUTHENTICATE, line);
    Ok(response)
}

fn scheme_line(token: Option<&[u8]>) -> Result<HeaderValue, ApiError> {
    let Some(token) = token else {
        return Ok(HeaderValue::from_static(SCHEME));
    };
    let mut line = HeaderValue::from_str(&format!("{SCHEME} {}", STANDARD.encode(token)))
        .map_err(|_| ApiError::internal())?;
    line.set_sensitive(true);
    Ok(line)
}

/// The provider's name of the exchange this request goes on with.
fn context_of(headers: &HeaderMap) -> Option<String> {
    let value = URL_SAFE_NO_PAD
        .decode(only_cookie(headers, CONTEXT_COOKIE)?)
        .ok()?;
    String::from_utf8(value).ok()
}

/// The cookie that names an exchange; `0` seconds and no name end it.
fn context_cookie(context: &str, seconds: u64) -> Result<HeaderValue, ApiError> {
    let value = URL_SAFE_NO_PAD.encode(context);
    let mut cookie = HeaderValue::from_str(&format!(
        "{CONTEXT_COOKIE}={value}; Path=/v1/auth/negotiate; HttpOnly; Secure; SameSite=Strict; \
         Max-Age={seconds}"
    ))
    .map_err(|_| ApiError::internal())?;
    cookie.set_sensitive(true);
    Ok(cookie)
}

/// The channel binding of a TLS server that presents the first certificate of `pem`:
/// `tls-server-end-point:` and the certificate's hash, by the hash of its own signature, and
/// SHA-256 where that is MD5 or SHA-1 (RFC 5929 section 4.1).
///
/// # Errors
///
/// What is wrong with the PEM, or that the certificate's signature names no single hash, for
/// which no binding is defined (Ed25519).
pub fn tls_server_end_point(pem: &[u8]) -> Result<Vec<u8>, String> {
    let certificate = CertificateDer::pem_slice_iter(pem)
        .next()
        .ok_or("the file holds no certificate")?
        .map_err(|error| format!("the certificate: {error}"))?;
    let (_, parsed) = X509Certificate::from_der(&certificate)
        .map_err(|error| format!("the certificate: {error}"))?;
    let signature = &parsed.signature_algorithm;
    let named = match SignatureAlgorithm::try_from(signature) {
        Ok(SignatureAlgorithm::RSASSA_PSS(parameters)) => {
            parameters.hash_algorithm_oid().to_id_string()
        }
        _ => signature.algorithm.to_id_string(),
    };
    let hash = match named.as_str() {
        // MD5 and SHA-1 with RSA, SHA-1 with ECDSA, and SHA-1 as PSS names it by default; then
        // SHA-256 with RSA, with ECDSA, and by itself.
        "1.2.840.113549.1.1.4"
        | "1.2.840.113549.1.1.5"
        | "1.2.840.10045.4.1"
        | "1.3.14.3.2.26"
        | "1.2.840.113549.1.1.11"
        | "1.2.840.10045.4.3.2"
        | "2.16.840.1.101.3.4.2.1" => Sha256::digest(&certificate).to_vec(),
        "1.2.840.113549.1.1.14" | "1.2.840.10045.4.3.1" | "2.16.840.1.101.3.4.2.4" => {
            Sha224::digest(&certificate).to_vec()
        }
        "1.2.840.113549.1.1.12" | "1.2.840.10045.4.3.3" | "2.16.840.1.101.3.4.2.2" => {
            Sha384::digest(&certificate).to_vec()
        }
        "1.2.840.113549.1.1.13" | "1.2.840.10045.4.3.4" | "2.16.840.1.101.3.4.2.3" => {
            Sha512::digest(&certificate).to_vec()
        }
        other => {
            return Err(format!(
                "the certificate's signature algorithm ({other}) names no hash a channel binding \
                 is defined for"
            ));
        }
    };
    let mut binding = b"tls-server-end-point:".to_vec();
    binding.extend(hash);
    Ok(binding)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_context_goes_out_in_a_cookie_and_comes_back_as_it_was() {
        let cookie = context_cookie("one; two=\u{e9}", 30).ok().unwrap();
        let cookie = cookie.to_str().unwrap();
        let (pair, rest) = cookie.split_once("; ").unwrap();
        assert_eq!(
            rest,
            "Path=/v1/auth/negotiate; HttpOnly; Secure; SameSite=Strict; Max-Age=30"
        );
        let mut headers = HeaderMap::new();
        headers.append(COOKIE, pair.parse().unwrap());
        assert_eq!(context_of(&headers).as_deref(), Some("one; two=\u{e9}"));
        // Two of the name are none: which is this exchange's cannot be told.
        headers.append(COOKIE, pair.parse().unwrap());
        assert_eq!(context_of(&headers), None);
    }

    #[test]
    fn only_a_ticket_of_the_scheme_is_presented_and_only_up_to_the_bound() {
        let of = |value: &str, most: Limit| {
            let mut headers = HeaderMap::new();
            headers.insert(AUTHORIZATION, value.parse().unwrap());
            presented(&headers, most).map_err(|error| error.status)
        };
        let any = Limit::UNBOUNDED;
        assert_eq!(of("Negotiate dGlja2V0", any), Ok(Some(b"ticket".to_vec())));
        assert_eq!(of("negotiate  dGlja2V0", any), Ok(Some(b"ticket".to_vec())));
        for none in ["Negotiate", "Negotiate ", "Bearer dGlja2V0"] {
            assert_eq!(of(none, any), Ok(None), "{none:?}");
        }
        assert_eq!(of("Negotiate *", any), Err(StatusCode::BAD_REQUEST));
        assert_eq!(
            of("Negotiate dGlja2V0", Limit::at(17)),
            Err(StatusCode::REQUEST_HEADER_FIELDS_TOO_LARGE)
        );
        assert!(of("Negotiate dGlja2V0", Limit::at(18)).is_ok());
    }

    /// Counts the warnings of the thread it is the default of.
    struct Warnings(Arc<std::sync::atomic::AtomicUsize>);

    impl tracing::Subscriber for Warnings {
        fn enabled(&self, _: &tracing::Metadata<'_>) -> bool {
            true
        }
        fn new_span(&self, _: &tracing::span::Attributes<'_>) -> tracing::span::Id {
            tracing::span::Id::from_u64(1)
        }
        fn record(&self, _: &tracing::span::Id, _: &tracing::span::Record<'_>) {}
        fn record_follows_from(&self, _: &tracing::span::Id, _: &tracing::span::Id) {}
        fn event(&self, event: &tracing::Event<'_>) {
            if *event.metadata().level() == tracing::Level::WARN {
                self.0.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            }
        }
        fn enter(&self, _: &tracing::span::Id) {}
        fn exit(&self, _: &tracing::span::Id) {}
    }

    #[test]
    fn a_certificate_file_that_cannot_be_read_is_said_once_until_it_can() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("front.pem");
        let made = rcgen::generate_simple_self_signed(vec!["ai6.example.test".to_owned()]).unwrap();
        std::fs::write(&path, made.cert.pem()).unwrap();
        let binding = ChannelBinding::of_certificate(&path).unwrap();
        let good = binding.current();
        assert_eq!(
            good,
            tls_server_end_point(made.cert.pem().as_bytes()).unwrap()
        );
        let said = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        tracing::subscriber::with_default(Warnings(Arc::clone(&said)), || {
            let warned = |times: usize| {
                assert_eq!(binding.current(), good);
                assert_eq!(said.load(std::sync::atomic::Ordering::SeqCst), times);
            };
            warned(0);
            std::fs::write(&path, "").unwrap();
            warned(1);
            std::fs::remove_file(&path).unwrap();
            warned(1);
            std::fs::write(&path, made.cert.pem()).unwrap();
            warned(1);
            std::fs::write(&path, "half").unwrap();
            warned(2);
        });
        assert!(ChannelBinding::of_certificate(&path).is_err());
        assert_eq!(ChannelBinding::from(vec![1, 2]).current(), [1, 2]);
    }

    #[test]
    fn a_first_token_ends_with_the_ticket() {
        let hour = Duration::from_secs(3_600);
        let now = unix_timestamp().ok().unwrap() as i64;
        assert_eq!(capped(hour, None).ok(), Some(hour));
        assert_eq!(capped(hour, Some(i64::MAX)).ok(), Some(hour));
        let soon = capped(hour, Some(now + 60)).ok().unwrap();
        assert!(soon <= Duration::from_secs(60) && soon > Duration::from_secs(55));
        assert_eq!(
            capped(hour, Some(now)).map_err(|error| error.status),
            Err(StatusCode::UNAUTHORIZED)
        );
    }
}
