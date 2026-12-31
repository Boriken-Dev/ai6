//! Signing in: the methods offered, the steps, the tokens and cookies issued and their end.

use super::*;

#[derive(Deserialize)]
pub(super) struct IssueAccessTokenRequest {
    person_id: String,
    /// How long the token lasts; the gateway's `access_token_ttl` when it is left out.
    #[serde(default)]
    ttl_seconds: Option<u64>,
}

/// What `POST /v1/auth/renew` answers: the token's times, and no secret.
#[derive(Serialize)]
struct RenewedAccessToken {
    token_id: String,
    expires_at: f64,
    /// Seconds it has left, so a client schedules by this rather than by its own clock.
    expires_in: f64,
    /// When renewing stops ([`session_end`]).
    ends_at: Option<f64>,
    /// When the sign-in goes idle without another renewal; `None` with no idle limit.
    idle_ends_at: Option<f64>,
}

/// Seconds a sign-in may go without a renewal (`session_idle`); `None` with no limit.
fn idle_seconds(table: &ai6::UnexGatewayLimits) -> Option<f64> {
    table.session_idle.get().map(|idle| idle.as_secs_f64())
}

/// How long a token granted now lasts: `ttl`, or the idle limit when that is shorter, since a
/// token not renewed in time is a sign-in that went idle.
fn sign_in_ttl(table: &ai6::UnexGatewayLimits, ttl: Duration) -> Duration {
    table.session_idle.get().map_or(ttl, |idle| ttl.min(idle))
}

/// When renewing a token stops: `session_max` after it was issued, or its own expiry when that
/// is later (a lifetime asked for at sign-in, or renewal turned off). `None` with no bound.
fn session_end(issued_at: f64, expires_at: f64, session_max: TimeLimit) -> Option<f64> {
    session_max
        .get()
        .map(|max| (issued_at + max.as_secs_f64()).max(expires_at))
}

/// How long a token is issued for: `asked`, seconds within `access_token_max_ttl`, else the
/// gateway's `access_token_ttl`.
fn access_token_ttl(gateway: &Gateway, asked: Option<u64>) -> Result<Duration, ApiError> {
    let table = &gateway.config.unex().gateway;
    let Some(asked) = asked else {
        return Ok(table.access_token_ttl.0);
    };
    let asked = Duration::from_secs(asked);
    if !table.access_token_max_ttl.allows(asked) {
        return Err(ApiError::bad_request());
    }
    Ok(asked)
}

/// How long the token of a sign-in lasts.
#[derive(Debug, Clone, Copy)]
pub(super) struct Lifetime {
    /// From now to its first end.
    pub(super) ttl: Duration,
    /// What the request asked for, which each renewal gives again; `None` when it named none.
    pub(super) asked: Option<Duration>,
}

impl Lifetime {
    /// Of a sign-in that asks for `asked` seconds, or for none.
    ///
    /// # Errors
    ///
    /// `400` for more than `access_token_max_ttl`.
    pub(super) fn of(gateway: &Gateway, asked: Option<u64>) -> Result<Self, ApiError> {
        let ttl = access_token_ttl(gateway, asked)?;
        Ok(Self {
            ttl: sign_in_ttl(&gateway.config.unex().gateway, ttl),
            asked: asked.map(Duration::from_secs),
        })
    }

    /// This one with its first token ending at `until_unix` at the latest.
    ///
    /// # Errors
    ///
    /// `401` when that time has passed.
    pub(super) fn until(self, until_unix: Option<i64>) -> Result<Self, ApiError> {
        Ok(Self {
            ttl: negotiate::capped(self.ttl, until_unix)?,
            ..self
        })
    }
}

/// How long a renewal gives a token that was asked to last `asked`: that again, or
/// `access_token_max_ttl` where it has been lowered below it since; without one, the gateway's
/// `access_token_ttl`.
fn renewed_ttl(table: &ai6::UnexGatewayLimits, asked: Option<Duration>) -> Duration {
    let ttl = asked.map_or(table.access_token_ttl.0, |asked| {
        let most = table.access_token_max_ttl.get();
        most.map_or(asked, |most| asked.min(most))
    });
    sign_in_ttl(table, ttl)
}

#[derive(Serialize)]
pub(super) struct AccessSession {
    pub(super) token_id: String,
    pub(super) person_id: String,
    pub(super) expires_at: f64,
}

#[derive(Serialize)]
pub(super) struct RevokedAccessToken {
    revoked: bool,
}

pub(super) async fn issue_access_token(
    State(gateway): State<Gateway>,
    headers: HeaderMap,
    Extension(caller): Extension<StationCaller>,
    Json(request): Json<IssueAccessTokenRequest>,
) -> Result<(StatusCode, Json<IssuedAccessToken>), ApiError> {
    gateway
        .authenticate_station(bearer(&headers)?)
        .map_err(ApiError::from)?;
    caller.refuse_certified("POST /v1/station/access-tokens")?;
    let ttl = access_token_ttl(&gateway, request.ttl_seconds)?;
    let registry = gateway.registry.clone().ok_or_else(ApiError::internal)?;
    let session_max = gateway.config.unex().gateway.session_max;
    let lifetime = Lifetime {
        ttl,
        asked: request.ttl_seconds.map(Duration::from_secs),
    };
    let issued = issue_station_bearer(registry, request.person_id, lifetime, session_max).await?;
    Ok((StatusCode::CREATED, Json(issued)))
}

/// What `POST /v1/station/first-start-access-tokens` asks: the account to sign in.
#[derive(Deserialize)]
pub(super) struct FirstStartTokenRequest {
    person_id: String,
}

/// `POST /v1/station/first-start-access-tokens`: the sign-in of a first start, for the account
/// that runs the gateway, asked with the Station token only that account can read. It answers on
/// a gateway that is a first start and no other (on loopback, no Station token or key named), its
/// token lasts what an ordinary sign-in's does and no longer, no lifetime is asked for, and the
/// token and the Registry's audit both say what it is (`first-start`), not a sign-in.
pub(super) async fn issue_first_start_access_token(
    State(gateway): State<Gateway>,
    headers: HeaderMap,
    Extension(caller): Extension<StationCaller>,
    Json(request): Json<FirstStartTokenRequest>,
) -> Result<(StatusCode, Json<IssuedAccessToken>), ApiError> {
    gateway
        .authenticate_station(bearer(&headers)?)
        .map_err(ApiError::from)?;
    caller.refuse_certified("POST /v1/station/first-start-access-tokens")?;
    if !gateway.first_start_sign_in {
        return Err(ApiError::forbidden());
    }
    let table = &gateway.config.unex().gateway;
    let ttl = sign_in_ttl(table, table.access_token_ttl.0);
    let registry = gateway.registry.clone().ok_or_else(ApiError::internal)?;
    let issued_at = unix_timestamp()?;
    let issuer = SignInFactor::try_new(sign_in::FIRST_START, None, Some(request.person_id.clone()))
        .map_err(|_| ApiError::internal())?;
    let audit = AuditRecord {
        id: Uuid::new_v4().to_string(),
        actor: format!("station-token (first start) for {}", request.person_id),
        action: "access_token.first_start".to_owned(),
        operation: String::new(),
        resource: Some(format!("sign-in:{}", request.person_id)),
        target: request.person_id.clone(),
        at: issued_at,
    };
    let audited = registry.clone();
    tokio::task::spawn_blocking(move || audited.record_audit(&audit))
        .await
        .map_err(|_| ApiError::internal())?
        .map_err(|_| ApiError::internal())?;
    let session_max = table.session_max;
    let issued = store_bearer(
        registry,
        request.person_id,
        Times {
            issued_at,
            expires_at: issued_at + ttl.as_secs_f64(),
            now: issued_at,
            idle: None,
            asked: None,
        },
        session_max,
        None,
        vec![issuer],
        None,
    )
    .await?;
    Ok((StatusCode::CREATED, Json(issued)))
}

/// What `POST /v1/auth/login` accepts here, so a sign-in page asks for nothing it cannot use.
/// Says nothing about any account, so it needs no token.
#[derive(Serialize)]
pub(super) struct AuthMethods {
    /// What the sign-in policy offers this request: `password` (a name and a secret), `proxy` (an
    /// identity the reverse proxy asserts), `negotiate` (a Kerberos ticket, at
    /// `POST /v1/auth/negotiate`), or any other method the policy names.
    methods: Vec<String>,
    /// `next` while a sign-in that has passed some steps waits for the rest.
    #[serde(skip_serializing_if = "Option::is_none")]
    step: Option<&'static str>,
}

/// `GET /v1/auth/methods`; a refusal says its word beside its status.
pub(super) async fn auth_methods(
    state: State<Gateway>,
    connection: Option<Extension<ConnectInfo<SocketAddr>>>,
    headers: HeaderMap,
) -> Result<Json<AuthMethods>, ApiError> {
    methods_offered(state, connection, headers)
        .await
        .map_err(ApiError::in_sign_in)
}

/// `POST /v1/auth/login`; a refusal says its word beside its status.
pub(super) async fn login(
    state: State<Gateway>,
    connection: Option<Extension<ConnectInfo<SocketAddr>>>,
    certificates: Option<Extension<tls::ClientCertificates>>,
    headers: HeaderMap,
    request: Json<LoginRequest>,
) -> Result<Response, ApiError> {
    login_step(state, connection, certificates, headers, request)
        .await
        .map_err(ApiError::in_sign_in)
}

async fn methods_offered(
    State(gateway): State<Gateway>,
    connection: Option<Extension<ConnectInfo<SocketAddr>>>,
    headers: HeaderMap,
) -> Result<Json<AuthMethods>, ApiError> {
    let Some(providers) = gateway.access.clone() else {
        return Ok(Json(AuthMethods {
            methods: Vec::new(),
            step: None,
        }));
    };
    let address = connection.map(|Extension(ConnectInfo(address))| address);
    if let Some(token) = headers
        .get(second_factor::PENDING_HEADER)
        .and_then(|value| value.to_str().ok())
    {
        let methods =
            second_factor::offer_next(&gateway, &providers, &headers, address, token).await?;
        return Ok(Json(AuthMethods {
            methods,
            step: Some("next"),
        }));
    }
    let context = gateway.sign_in_context(
        ai6::directorates::m::access::purposes::SIGN_IN,
        &headers,
        address,
        sign_in::SERVICE,
    );
    let mut methods: Vec<String> = Vec::new();
    for offer in gateway
        .decide_sign_in(&providers, context)
        .await
        .map(|decision| decision.methods)
        .unwrap_or_default()
    {
        if !methods.contains(&offer.method) {
            methods.push(offer.method);
        }
    }
    Ok(Json(AuthMethods {
        methods,
        step: None,
    }))
}

async fn login_step(
    State(gateway): State<Gateway>,
    connection: Option<Extension<ConnectInfo<SocketAddr>>>,
    certificates: Option<Extension<tls::ClientCertificates>>,
    headers: HeaderMap,
    Json(request): Json<LoginRequest>,
) -> Result<Response, ApiError> {
    let address = connection.map(|Extension(ConnectInfo(address))| address);
    if request.method.as_deref() == Some(ai6::directorates::m::access::methods::NEGOTIATE) {
        return Err(ApiError::invalid(
            "a ticket is sent to POST /v1/auth/negotiate".to_owned(),
        ));
    }
    // A passkey names its own person: with no sign-in under way it is the first step.
    if request.pending.is_none()
        && request.method.as_deref() == Some(ai6::directorates::m::access::methods::PASSKEY)
    {
        return second_factor::passkey::first_step(&gateway, address, &headers, request).await;
    }
    // A next step of a sign-in that is under way, or a code with none under way.
    if request.pending.is_some()
        || request.method.as_deref().is_some_and(|method| {
            ai6::directorates::m::access::methods::NEEDS_ACCOUNT.contains(&method)
        })
    {
        let chain = certificates.map(|Extension(tls::ClientCertificates(chain))| chain);
        return second_factor::continue_login(&gateway, address, chain, &headers, request, None)
            .await;
    }
    // A browser always names the page's origin on a POST, and nothing else this gateway serves
    // does, so that is what tells a web sign-in from a desktop app's or an API client's.
    let from_browser = headers.contains_key(ORIGIN);
    if from_browser {
        require_login_origin(&gateway, &headers)?;
    }
    let lifetime = Lifetime::of(&gateway, request.ttl_seconds)?;
    let wants_cookie = from_browser && request.session_cookie != Some(false);
    let providers = gateway.access.clone().ok_or_else(ApiError::unavailable)?;
    // The method presented is decided before any provider is asked or any try is counted: a
    // refusal costs the address nothing.
    let proxied = providers
        .proxy_identity
        .as_ref()
        .is_some_and(|proxy| headers.contains_key(&proxy.header));
    let method = if proxied { "proxy" } else { "password" };
    let marks = if proxied {
        Marks::default()
    } else {
        Marks::default().password_at(unix_timestamp()? as i64)
    };
    let context = gateway.sign_in_context(
        ai6::directorates::m::access::purposes::SIGN_IN,
        &headers,
        address,
        sign_in::SERVICE,
    );
    let offer = gateway
        .decide_sign_in(&providers, context.clone())
        .await
        .and_then(|decision| {
            decision
                .methods
                .into_iter()
                .find(|offer| offer.method == method)
        })
        .ok_or_else(sign_in::not_accepted)?;
    let (person, step, counted) = if proxied {
        let person = proxy_person(&gateway, &providers, &headers)
            .await?
            .ok_or_else(ApiError::unauthorized)?;
        let step = sign_in::step(method, None, &person)?;
        (person, step, None)
    } else {
        let (person, provider, counted) = authenticate_password(
            &gateway,
            &providers,
            &headers,
            address,
            request.clone(),
            &offer.providers,
            false,
        )
        .await?;
        let step = match sign_in::step(method, provider.as_deref(), &person) {
            Ok(step) => step,
            Err(error) => {
                counted.not_judged().await;
                return Err(error);
            }
        };
        (person, step, Some(counted))
    };
    // A valid factor is decided again with the person. A complete sign-in is issued; one the
    // policy offers more steps to waits for them; anything else is answered as a wrong
    // password is.
    let factors = vec![step];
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
            let done = complete_login(
                &gateway,
                from_browser,
                wants_cookie,
                lifetime,
                person,
                factors,
            )
            .await;
            // A try that signed somebody in is no failure; one the gateway could not finish is
            // given back, not counted against the person.
            if let Some(counted) = counted {
                counted.settle(&done).await;
            }
            done
        }
        Some(decision) if !decision.methods.is_empty() => {
            // The password was right and the sign-in waits for its next step, which is counted
            // as the person's own: this try is judged by what comes next, not by itself.
            if let Some(counted) = counted {
                counted.not_judged().await;
            }
            gateway
                .wait_for_next_step(
                    &person,
                    factors,
                    decision,
                    from_browser,
                    waiting::Asked::from(&request),
                    marks,
                )
                .await
        }
        // A right password the policy gives nothing to is refused as a wrong one is, and counted
        // as one.
        _ => Err(ApiError::unauthorized()),
    }
}

/// Opens the sign-in `factors` completed for `person`: its token, and for a browser its
/// cookies.
pub(super) async fn complete_login(
    gateway: &Gateway,
    from_browser: bool,
    wants_cookie: bool,
    lifetime: Lifetime,
    person: Person,
    factors: Vec<SignInFactor>,
) -> Result<Response, ApiError> {
    let registry = gateway.registry.clone().ok_or_else(ApiError::unavailable)?;
    let table = &gateway.config.unex().gateway;
    let session_max = table.session_max;
    let issued_at = unix_timestamp()?;
    let named = person.clone();
    let cookie = if wants_cookie && session_cookies_on(table) {
        Some(
            store_session_cookie(
                registry.clone(),
                &person.id,
                issued_at,
                session_max,
                idle_seconds(table),
                factors.clone(),
            )
            .await?,
        )
    } else {
        None
    };
    let sign_in = cookie.as_ref().map(|cookie| cookie.sign_in.clone());
    let issued = store_bearer(
        registry,
        person.id,
        Times {
            issued_at,
            expires_at: issued_at + lifetime.ttl.as_secs_f64(),
            now: issued_at,
            idle: idle_seconds(table),
            asked: lifetime.asked,
        },
        session_max,
        sign_in.clone(),
        factors.clone(),
        None,
    )
    .await?;
    // Checked after the records are kept: a passkey removed while this sign-in finished ends it.
    second_factor::passkey::still_held(gateway, &named, &factors).await?;
    let page_cookie = from_browser
        .then(|| page_cookie_for(gateway, &issued, sign_in.as_deref()))
        .flatten();
    // A complete sign-in in a browser marks that browser as the person's device: a budget of its
    // own for later tries at their account, and nothing else.
    let device = if from_browser {
        gateway.login_guard().mark(&named).await
    } else {
        None
    };
    let mut response = (StatusCode::CREATED, Json(issued)).into_response();
    if let Some(cookie) = cookie {
        response.headers_mut().insert(SET_COOKIE, cookie.header);
    }
    if let Some(device) = device {
        response.headers_mut().append(SET_COOKIE, device);
    }
    page_access::append(response.headers_mut(), page_cookie);
    Ok(response)
}

/// The moment `issued` was answered at, by its own times.
pub(super) fn issued_now(issued: &IssuedAccessToken) -> f64 {
    issued.expires_at - issued.expires_in
}

/// The person a trusted reverse proxy asserts on this request; `None` when it asserts nobody.
pub(super) async fn proxy_person(
    gateway: &Gateway,
    providers: &AccessProviders,
    headers: &HeaderMap,
) -> Result<Option<Person>, ApiError> {
    let Some(proxy) = &providers.proxy_identity else {
        return Ok(None);
    };
    let Some(value) = headers.get(&proxy.header) else {
        return Ok(None);
    };
    require_login_origin(gateway, headers)?;
    // The secret alone proves the proxy here, whatever socket it came by: the peer is read as one
    // only the proxy reaches, as before.
    let sent: Vec<(&str, &[u8])> = headers
        .get_all(PROXY_SECRET_HEADER)
        .iter()
        .map(|value| (PROXY_SECRET_HEADER, value.as_bytes()))
        .collect();
    let proven = proxy.secret.as_ref().is_some_and(|proxies| {
        proxies
            .read(coqui_access_claims::forwarded::PeerTrust::Trusted, &sent)
            .believed
    });
    if !proven {
        journal_login_refusal(LoginCheck::ProxySecret);
        return Err(ApiError::unauthorized());
    }
    let unusable = || {
        journal_login_refusal(LoginCheck::ProxyIdentity);
        ApiError::unauthorized()
    };
    let value = value.to_str().map_err(|_| unusable())?;
    let value = value.trim();
    if value.is_empty() || value.len() > 512 || value.contains(',') {
        return Err(unusable());
    }
    let directory = providers.directory.clone();
    let lookup = Lookup {
        by: proxy.lookup_by.clone(),
        value: value.to_owned(),
        ..Default::default()
    };
    tokio::task::spawn_blocking(move || directory.lookup(lookup))
        .await
        .map_err(|_| ApiError::internal())?
        .map_err(|_| ApiError::internal())?
        .ok_or_else(|| {
            journal_login_refusal(LoginCheck::DirectoryMiss);
            ApiError::unauthorized()
        })
        .map(Some)
}

/// `POST /v1/auth/resume`: a fresh access token for the sign-in a session cookie holds, so a
/// reloaded page need not ask for the password. The sign-in's time keeps running from when it
/// was made. It answers as `login` does; a cookie that does not stand is cleared.
pub(super) async fn resume(
    State(gateway): State<Gateway>,
    connection: Option<Extension<ConnectInfo<SocketAddr>>>,
    headers: HeaderMap,
) -> Result<Response, ApiError> {
    // Unlike a bearer, a cookie goes along by itself, so the origin is not optional here.
    require_login_origin(&gateway, &headers)?;
    let value = session_cookie(&headers).ok_or_else(ApiError::unauthorized)?;
    let address = connection.map(|Extension(ConnectInfo(address))| address);
    if let Some((issued, sign_in)) = resumed_token(&gateway, &headers, address, value).await? {
        let page_cookie = page_cookie_for(&gateway, &issued, Some(&sign_in));
        let mut response = (StatusCode::CREATED, Json(issued)).into_response();
        page_access::append(response.headers_mut(), page_cookie);
        return Ok(response);
    }
    // Judged before being counted: the value cannot be guessed, so the count only slows a client
    // hammering this route, and must not keep out a good cookie behind the same address.
    let resume_guard = gateway.resume_guard();
    let source = resume_guard.source(&headers, address);
    let refusal = match resume_guard.counted_address(source).await {
        Some(wait) => ApiError::too_many_attempts(wait),
        None => ApiError::unauthorized(),
    };
    let mut response = refusal.into_response();
    response.headers_mut().append(SET_COOKIE, ended_cookie()?);
    Ok(response)
}

/// The token a session cookie's value gets, with the ID of its sign-in; `None` when it gets none: the setting is off, the
/// value is not a standing cookie, its time is up, its person has left the directory, or a
/// front proxy now says this browser is someone else.
async fn resumed_token(
    gateway: &Gateway,
    headers: &HeaderMap,
    address: Option<SocketAddr>,
    value: &str,
) -> Result<Option<(IssuedAccessToken, String)>, ApiError> {
    let table = &gateway.config.unex().gateway;
    if !session_cookies_on(table) {
        return Ok(None);
    }
    let registry = gateway.registry.clone().ok_or_else(ApiError::unavailable)?;
    let digest = session_cookie_digest(value);
    let found = registry.clone();
    let cookie = tokio::task::spawn_blocking(move || found.find_session_cookie(&digest))
        .await
        .map_err(|_| ApiError::internal())?
        .map_err(|_| ApiError::internal())?;
    let Some(cookie) = cookie else {
        return Ok(None);
    };
    let providers = gateway.access.clone().ok_or_else(ApiError::unavailable)?;
    let directory = providers.directory.clone();
    let person_id = cookie.person_id().to_owned();
    let person = tokio::task::spawn_blocking(move || {
        directory.lookup(Lookup {
            by: "id".to_owned(),
            value: person_id,
            ..Default::default()
        })
    })
    .await
    .map_err(|_| ApiError::internal())?
    .map_err(|_| ApiError::internal())?;
    let Some(person) = person else {
        return Ok(None);
    };
    let asserted = proxy_person(gateway, &providers, headers).await?;
    if asserted.is_some_and(|asserted| asserted.id != person.id) {
        return Ok(None);
    }
    let factors = cookie.factors();
    if !still_complete(
        gateway,
        &providers,
        headers,
        address,
        &person,
        factors,
        sign_in::SERVICE,
    )
    .await
    {
        return Ok(None);
    }
    let now = unix_timestamp()?;
    // The sign-in's end as it was set, or sooner if `session_max` has been lowered since.
    let ends = cookie
        .expires_at()
        .min(cookie.issued_at() + table.session_max.as_secs_f64());
    if ends <= now {
        return Ok(None);
    }
    let session_end = cookie.issued_at() + table.session_max.as_secs_f64();
    let ttl = sign_in_ttl(table, table.access_token_ttl.0).as_secs_f64();
    // A resumed sign-in is in use: its cookie goes on from now, and the new token with it.
    keep_cookie(
        registry.clone(),
        cookie.token_id(),
        now,
        idle_seconds(table),
        session_end,
    )
    .await;
    let kept = idle_seconds(table).map_or(session_end, |idle| (now + idle).min(session_end));
    let issued = store_bearer(
        registry,
        person.id,
        Times {
            issued_at: cookie.issued_at(),
            expires_at: (now + ttl).min(ends.max(kept)),
            now,
            idle: idle_seconds(table),
            asked: None,
        },
        table.session_max,
        Some(cookie.token_id().to_owned()),
        cookie.factors().to_vec(),
        None,
    )
    .await?;
    Ok(Some((issued, cookie.token_id().to_owned())))
}

/// `POST /v1/auth/renew`: moves the presented token's expiry on by the lifetime it was asked for,
/// else by `access_token_ttl`, up to `session_max` after it was issued. The value does not change, so what is bound to it keeps
/// working; the person must still be in the directory, and it is no try at a password.
pub(super) async fn renew(
    State(gateway): State<Gateway>,
    connection: Option<Extension<ConnectInfo<SocketAddr>>>,
    headers: HeaderMap,
) -> Result<Response, ApiError> {
    if headers.contains_key(ORIGIN) {
        require_origin(&gateway, &headers)?;
    }
    let token = bearer(&headers)?;
    let person = resolve_user(&gateway, token).await?;
    let registry = gateway.registry.clone().ok_or_else(ApiError::unavailable)?;
    let digest = access_token_digest(token);
    let found = tokio::task::spawn_blocking(move || {
        let Some(record) = registry.find_access_token(&digest)? else {
            return Ok(None);
        };
        let asked = registry.asked_ttl(record.token_id())?;
        std::io::Result::Ok(Some((record, asked)))
    });
    let (record, asked) = found
        .await
        .map_err(|_| ApiError::internal())?
        .map_err(|_| ApiError::internal())?
        .ok_or_else(ApiError::unauthorized)?;
    let providers = gateway.access.clone().ok_or_else(ApiError::unavailable)?;
    let address = connection.map(|Extension(ConnectInfo(address))| address);
    let factors = record.factors();
    if !still_complete(
        &gateway,
        &providers,
        &headers,
        address,
        &person,
        factors,
        sign_in::SERVICE,
    )
    .await
    {
        return Err(ApiError::unauthorized());
    }
    let from_station = sign_in::from_station(factors);
    let table = &gateway.config.unex().gateway;
    let session_max = table.session_max;
    let now = unix_timestamp()?;
    let session_end_at = record.issued_at() + session_max.as_secs_f64();
    let expires_at = (now + renewed_ttl(table, asked).as_secs_f64()).min(session_end_at);
    let registry = gateway.registry.clone().ok_or_else(ApiError::unavailable)?;
    let token_id = record.token_id().to_owned();
    let extended =
        tokio::task::spawn_blocking(move || registry.extend_access_token(&token_id, expires_at))
            .await
            .map_err(|_| ApiError::internal())?
            .map_err(|_| ApiError::internal())?
            .ok_or_else(ApiError::unauthorized)?;
    let ends_at = session_end(extended.issued_at(), extended.expires_at(), session_max);
    if let Some(cookie) = extended.sign_in() {
        keep_cookie(
            gateway.registry.clone().ok_or_else(ApiError::unavailable)?,
            cookie,
            now,
            idle_seconds(table),
            session_end_at,
        )
        .await;
    }
    let renewed = RenewedAccessToken {
        token_id: extended.token_id().to_owned(),
        expires_at: extended.expires_at(),
        expires_in: extended.expires_at() - unix_timestamp()?,
        ends_at,
        idle_ends_at: idle_seconds(table)
            .map(|idle| (now + idle).min(ends_at.unwrap_or(f64::INFINITY))),
    };
    // A browser's renewal keeps its page cookie as long as the sign-in it names.
    // A Station's token is no browser's sign-in: its renewal sets no page cookie.
    let page_cookie = (headers.contains_key(ORIGIN) && !from_station).then(|| {
        let seconds = match extended.sign_in() {
            Some(_) => renewed.ends_at.unwrap_or(f64::MAX) - unix_timestamp().unwrap_or(0.0),
            None => renewed.expires_in,
        };
        page_access::set_page_cookie(
            &gateway,
            extended.sign_in().unwrap_or(extended.token_id()),
            seconds,
        )
    });
    let mut response = Json(renewed).into_response();
    page_access::append(response.headers_mut(), page_cookie.flatten());
    Ok(response)
}

/// Whether the steps a sign-in was opened with still complete it for `service`, decided as it
/// stands now: the policy in force, the person as the directory has them, the address of this
/// request. A token a Station issued is not decided; a record with no steps at all is no sign-in
/// and holds nothing.
pub(super) async fn still_complete(
    gateway: &Gateway,
    providers: &AccessProviders,
    headers: &HeaderMap,
    address: Option<SocketAddr>,
    person: &Person,
    factors: &[SignInFactor],
    service: &str,
) -> bool {
    if sign_in::from_station(factors) {
        return true;
    }
    if factors.is_empty() {
        return false;
    }
    let context = SignInContext {
        done: Gateway::passed(factors),
        person: Some(person.clone()),
        ..gateway.sign_in_context(
            ai6::directorates::m::access::purposes::RESUME,
            headers,
            address,
            service,
        )
    };
    gateway
        .decide_sign_in(providers, context)
        .await
        .is_some_and(|decision| decision.complete)
}

/// The person a name and a password name, the ID of the provider that accepted them when it has
/// one, and the try the password was counted as: the caller settles it once the sign-in is decided
/// (`Counted::succeeded` for one that completes, `not_judged` for one that waits or that the
/// gateway could not finish), and a try it only drops stays a failure. Only `offered` providers
/// are asked, in that order; an empty list is every provider, in the gateway's own order.
pub(super) async fn authenticate_password(
    gateway: &Gateway,
    providers: &AccessProviders,
    headers: &HeaderMap,
    connection: Option<SocketAddr>,
    request: LoginRequest,
    offered: &[String],
    later_step: bool,
) -> Result<(Person, Option<String>, throttle::Counted), ApiError> {
    let asked: Vec<Signer> = if offered.is_empty() {
        providers.authenticators.clone()
    } else {
        offered
            .iter()
            .filter_map(|id| {
                providers
                    .authenticators
                    .iter()
                    .find(|signer| signer.id.as_deref() == Some(id))
                    .cloned()
            })
            .collect()
    };
    if providers.authenticators.is_empty() {
        return Err(ApiError::unauthorized());
    }
    let login_guard = gateway.login_guard();
    let source = login_guard.source(headers, connection);
    let device = login_guard.device(headers, &request.name).await;
    // A mark is made for one account and one browser, so its holder is who it says: known.
    let who = if device.is_some() || later_step {
        hash_bound::Who::Known
    } else {
        hash_bound::Who::Stranger
    };
    let counted = login_guard
        .password(source, &request.name, device)
        .await
        .map_err(ApiError::too_many_attempts)?;
    // A name that is tried often is slowed, and what waits holds its connection.
    tokio::time::sleep(counted.wait()).await;
    // A place in the bound on checks, taken after the slowing so that a try that waits holds none, and
    // kept until the hash is done, whatever becomes of this request.
    let place = match gateway.hashing().place(who).await {
        Ok(place) => place,
        Err(busy) => {
            // Nobody was judged: the try is given back, and the name is not looked at.
            counted.not_judged().await;
            return Err(ApiError::busy(busy.retry_after));
        }
    };
    let attempt = Attempt {
        name: Some(request.name),
        secret: Some(request.secret),
        peer: Some(source.to_string()),
        secure: Some(true),
        method: Some("password".to_owned()),
        ..Attempt::default()
    };
    // Each provider answers for what it claims: `Unknown` is "not mine", asked of the next, and
    // `Invalid` is "mine, and refused".
    let verdict = place
        .run(move || -> Result<_, ai6::guatiao::library::ProviderError> {
            for signer in asked {
                match signer.authenticator.authenticate(attempt.clone())? {
                    Verdict::Unknown => {}
                    decided => return Ok((decided, signer.id)),
                }
            }
            Ok((Verdict::Unknown, None))
        })
        .await;
    let verdict = match verdict {
        Ok(Ok(verdict)) => verdict,
        // A provider that did not answer judged nothing: the try is given back.
        Ok(Err(_)) | Err(_) => {
            counted.not_judged().await;
            return Err(ApiError::internal());
        }
    };
    let (Verdict::Valid(lookup), provider) = verdict else {
        return Err(ApiError::unauthorized());
    };
    let directory = providers.directory.clone();
    let found = tokio::task::spawn_blocking(move || directory.lookup(lookup)).await;
    let person = match found {
        Ok(Ok(Some(person))) => person,
        Ok(Ok(None)) => return Err(ApiError::unauthorized()),
        // A directory that did not answer judged nothing either.
        Ok(Err(_)) | Err(_) => {
            counted.not_judged().await;
            return Err(ApiError::internal());
        }
    };
    Ok((person, provider, counted))
}

#[cfg(test)]
pub(super) async fn issue_access_token_record(
    registry: Arc<dyn RegistryBackend>,
    person_id: String,
    ttl: Duration,
    session_max: TimeLimit,
) -> Result<IssuedAccessToken, ApiError> {
    let lifetime = Lifetime { ttl, asked: None };
    issue_station_bearer(registry, person_id, lifetime, session_max).await
}

async fn issue_station_bearer(
    registry: Arc<dyn RegistryBackend>,
    person_id: String,
    lifetime: Lifetime,
    session_max: TimeLimit,
) -> Result<IssuedAccessToken, ApiError> {
    let issued_at = unix_timestamp()?;
    // The record says a Station issued it: no sign-in made it, and none is decided again.
    let issuer = SignInFactor::try_new(sign_in::STATION, None, Some(person_id.clone()))
        .map_err(|_| ApiError::internal())?;
    store_bearer(
        registry,
        person_id,
        Times {
            issued_at,
            expires_at: issued_at + lifetime.ttl.as_secs_f64(),
            now: issued_at,
            idle: None,
            asked: lifetime.asked,
        },
        session_max,
        None,
        vec![issuer],
        None,
    )
    .await
}

/// A bearer token's times. A resumed token's `issued_at` is the sign-in's, which is what keeps
/// its renewals within `session_max` of that sign-in.
pub(super) struct Times {
    pub(super) issued_at: f64,
    pub(super) expires_at: f64,
    pub(super) now: f64,
    /// Seconds the sign-in may go idle from `now`; `None` with no limit.
    pub(super) idle: Option<f64>,
    /// The lifetime the request named, which the token's renewals keep.
    pub(super) asked: Option<Duration>,
}

/// A new secret: 256 random bits as URL-safe base64.
///
/// # Panics
///
/// When the operating system has no random source, as a random UUID does.
pub(crate) fn new_secret() -> String {
    secret::generate("").expect("the operating system's random source")
}

/// Stores a new bearer token, of the sign-in holding the session cookie `sign_in` when one is
/// named.
pub(super) async fn store_bearer(
    registry: Arc<dyn RegistryBackend>,
    person_id: String,
    times: Times,
    session_max: TimeLimit,
    sign_in: Option<String>,
    factors: Vec<SignInFactor>,
    station_run: Option<ai6::RunId>,
) -> Result<IssuedAccessToken, ApiError> {
    let Times {
        issued_at,
        expires_at,
        now,
        idle,
        asked,
    } = times;
    let token_id = Uuid::new_v4().to_string();
    let token = new_secret();
    let digest = access_token_digest(&token);
    let mut record = AccessTokenRecord::try_builder(
        token_id.clone(),
        digest,
        person_id,
        issued_at,
        expires_at,
        None,
    )
    .map_err(|_| ApiError::bad_request())?
    .factors(factors);
    if let Some(asked) = asked {
        record = record.asked_ttl(asked);
    }
    if let Some(run) = station_run {
        record = record.station_run(run).map_err(|_| ApiError::internal())?;
    }
    let mut record = record.build();
    if let Some(sign_in) = sign_in {
        record = record
            .in_sign_in(sign_in)
            .map_err(|_| ApiError::internal())?;
    }
    tokio::task::spawn_blocking(move || registry.store_access_token(&record))
        .await
        .map_err(|_| ApiError::internal())?
        .map_err(|_| ApiError::internal())?;
    Ok(IssuedAccessToken {
        token_id,
        token,
        expires_at,
        expires_in: expires_at - now,
        ends_at: session_end(issued_at, expires_at, session_max),
        idle_ends_at: idle.map(|idle| {
            (now + idle)
                .min(session_end(issued_at, expires_at, session_max).unwrap_or(f64::INFINITY))
        }),
    })
}

/// `POST /v1/auth/logout`: ends the sign-in of the presented token, of the session cookie when
/// the app's own page sends one, or both. The cookie counts by itself because a token can be over
/// by then, and signing out must still end what a reload would come back to.
pub(super) async fn logout(
    State(gateway): State<Gateway>,
    headers: HeaderMap,
) -> Result<Response, ApiError> {
    let registry = gateway.registry.clone().ok_or_else(ApiError::unavailable)?;
    let cookie = session_cookie(&headers);
    let mut ended = false;
    if let Some(value) = cookie.filter(|_| require_origin(&gateway, &headers).is_ok()) {
        let digest = session_cookie_digest(value);
        let found = registry.clone();
        let record = tokio::task::spawn_blocking(move || found.find_session_cookie(&digest))
            .await
            .map_err(|_| ApiError::internal())?
            .map_err(|_| ApiError::internal())?;
        if let Some(record) = record {
            ended |= revoke_token_record(&registry, record).await?;
        }
    }
    if let Ok(token) = bearer(&headers) {
        let digest = access_token_digest(token);
        let found = registry.clone();
        let record = tokio::task::spawn_blocking(move || found.find_access_token(&digest))
            .await
            .map_err(|_| ApiError::internal())?
            .map_err(|_| ApiError::internal())?;
        if let Some(record) = record {
            ended |= revoke_token_record(&registry, record).await?;
        }
    }
    let mut response = if ended {
        StatusCode::NO_CONTENT.into_response()
    } else {
        ApiError::unauthorized().into_response()
    };
    if cookie.is_some() {
        response.headers_mut().append(SET_COOKIE, ended_cookie()?);
    }
    // A browser's page cookie named this sign-in, which no longer stands either way.
    if headers.contains_key(ORIGIN) {
        page_access::append(
            response.headers_mut(),
            page_access::ended_page_cookie(&gateway),
        );
    }
    Ok(response)
}

async fn revoke_token_record(
    registry: &Arc<dyn RegistryBackend>,
    record: AccessTokenRecord,
) -> Result<bool, ApiError> {
    let registry = registry.clone();
    let token_id = record.token_id().to_owned();
    tokio::task::spawn_blocking(move || registry.revoke_access_token(&token_id))
        .await
        .map_err(|_| ApiError::internal())?
        .map_err(|_| ApiError::internal())
}

pub(super) async fn revoke_access_token(
    State(gateway): State<Gateway>,
    headers: HeaderMap,
    Extension(caller): Extension<StationCaller>,
    Path(token_id): Path<String>,
) -> Result<Json<RevokedAccessToken>, ApiError> {
    gateway
        .authenticate_station(bearer(&headers)?)
        .map_err(ApiError::from)?;
    caller.refuse_certified("DELETE /v1/station/access-tokens/{token_id}")?;
    let registry = gateway.registry.clone().ok_or_else(ApiError::internal)?;
    let revoked = tokio::task::spawn_blocking(move || registry.revoke_access_token(&token_id))
        .await
        .map_err(|_| ApiError::internal())?
        .map_err(|_| ApiError::internal())?;
    Ok(Json(RevokedAccessToken { revoked }))
}

pub(super) fn access_token_digest(token: &str) -> String {
    secret_digest(b"ai6-access-token\0", token)
}

/// Under its own prefix, so a cookie's value presented as a bearer token looks up a digest that
/// no record has.
pub(super) fn session_cookie_digest(value: &str) -> String {
    secret_digest(b"ai6-session-cookie\0", value)
}

fn secret_digest(purpose: &[u8], secret: &str) -> String {
    let mut hasher = Sha256::new();
    hasher.update(purpose);
    hasher.update(secret.as_bytes());
    PeerId::from_bytes(hasher.finalize().into()).hex()
}

pub(super) fn unix_timestamp() -> Result<f64, ApiError> {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|time| time.as_secs_f64())
        .map_err(|_| ApiError::internal())
}

pub(super) fn utc_timestamp() -> Result<String, ApiError> {
    let seconds = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_err(|_| ApiError::internal())?
        .as_secs();
    let at = time::OffsetDateTime::from_unix_timestamp(
        i64::try_from(seconds).map_err(|_| ApiError::internal())?,
    )
    .map_err(|_| ApiError::internal())?;
    at.format(&time::format_description::well_known::Rfc3339)
        .map_err(|_| ApiError::internal())
}

#[cfg(test)]
mod tests {
    use super::super::*;

    use super::super::test_support::*;
    use super::renewed_ttl;

    /// What the gateway keeps of a stored credential is looked up by these digests, so a token,
    /// cookie or ticket issued before secrets were 43 base64url characters (64 hexadecimal ones)
    /// must digest as it always did, or every stored sign-in, token and relay key is refused.
    #[test]
    fn stored_credential_digests_keep_their_format() {
        let earlier = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";
        assert_eq!(
            access_token_digest(earlier),
            "dd6a2949d50b8dcf297221a95444cd85c5c23759be8651c3f15150e993649de8"
        );
        assert_eq!(
            session_cookie_digest(earlier),
            "ecda923fdd00811ce1c7580c9c4d71f84806cccdad637a91c29260161ba8e63c"
        );
        assert_eq!(
            crate::run_share::digest(earlier),
            "a8ae6e6ee929abea3afcfc5258c8ccd6f85273e0d4626d26c7279f3250f77c8e"
        );
    }

    async fn body_of(response: reqwest::Response) -> serde_json::Value {
        assert_eq!(response.status(), StatusCode::OK);
        response.json().await.unwrap()
    }

    fn time_in(body: &serde_json::Value, key: &str) -> f64 {
        body[key]
            .as_f64()
            .unwrap_or_else(|| panic!("{key} in {body}"))
    }

    #[tokio::test]
    async fn renewal_keeps_the_same_token_up_to_the_cap() {
        let signing = Signing::new(|gateway| {
            gateway.access_token_ttl = ai6::Seconds::new(3_600);
            gateway.session_max = TimeLimit::secs(7_200);
        })
        .await;
        let before = unix_timestamp().ok().unwrap();

        // Signing in says when the token ends and when renewing does.
        let signed_in: serde_json::Value = signing.login(None).await.json().await.unwrap();
        let expires_at = time_in(&signed_in, "expires_at");
        assert!(expires_at >= before + 3_600.0, "{signed_in}");
        assert!(
            (time_in(&signed_in, "expires_in") - 3_600.0).abs() < 1e-3,
            "{signed_in}"
        );
        assert!(
            (time_in(&signed_in, "ends_at") - (expires_at + 3_600.0)).abs() < 1e-3,
            "{signed_in}"
        );

        // A renewal gives a whole lifetime from now, with the same token and no secret.
        let token = signing.token(before - 10.0, before + 120.0);
        let id = body_of(signing.session(&token).await).await["token_id"].clone();
        let renewed = body_of(signing.renew(&token).await).await;
        assert_eq!(renewed["token_id"], id);
        assert!(renewed.get("token").is_none(), "{renewed}");
        let renewed_until = time_in(&renewed, "expires_at");
        assert!(renewed_until >= before + 3_600.0, "{renewed}");
        let left = time_in(&renewed, "expires_in");
        assert!((3_590.0..=3_600.0).contains(&left), "{renewed}");
        assert!(
            (time_in(&renewed, "ends_at") - (before - 10.0 + 7_200.0)).abs() < 1e-3,
            "{renewed}"
        );
        let run = body_of(signing.session(&token).await).await;
        assert_eq!(run["token_id"], id);
        assert!((time_in(&run, "expires_at") - renewed_until).abs() < 1e-3);

        // Near the cap it stops there, and again it stays there.
        let issued_at = before - 5_000.0;
        let token = signing.token(issued_at, before + 120.0);
        for _ in 0..2 {
            let capped = body_of(signing.renew(&token).await).await;
            assert!(
                (time_in(&capped, "expires_at") - (issued_at + 7_200.0)).abs() < 1e-3,
                "{capped}"
            );
            assert!(
                (time_in(&capped, "ends_at") - (issued_at + 7_200.0)).abs() < 1e-3,
                "{capped}"
            );
        }

        // A browser's renewal must come from the public origin, like its sign-in.
        let foreign = reqwest::Client::new()
            .post(format!("{}/v1/auth/renew", signing.base))
            .bearer_auth(&token)
            .header(ORIGIN, "https://elsewhere.example")
            .header("x-forwarded-proto", "https")
            .send()
            .await
            .unwrap();
        assert_eq!(foreign.status(), StatusCode::FORBIDDEN);
        let own = reqwest::Client::new()
            .post(format!("{}/v1/auth/renew", signing.base))
            .bearer_auth(&token)
            .header(ORIGIN, "https://localhost")
            .header("x-forwarded-proto", "https")
            .send()
            .await
            .unwrap();
        assert_eq!(own.status(), StatusCode::OK);
    }

    #[tokio::test]
    async fn a_renewal_gives_the_lifetime_that_was_asked_for_and_else_the_gateways() {
        let signing = Signing::new(|gateway| {
            gateway.access_token_ttl = ai6::Seconds::new(3_600);
        })
        .await;
        // Shorter or longer than the gateway's own, and as often as it is renewed.
        for (asked, lasts) in [(Some(60), 60.0), (Some(5_400), 5_400.0), (None, 3_600.0)] {
            let signed_in: serde_json::Value = signing.login(asked).await.json().await.unwrap();
            for _ in 0..2 {
                let renewed = signing.renew(signed_in["token"].as_str().unwrap()).await;
                let left = time_in(&body_of(renewed).await, "expires_in");
                assert!(left <= lasts && left > lasts - 20.0, "{asked:?}: {left}");
            }
        }
        // A Station's token too, for whoever it asked it for.
        for (body, lasts) in [
            (
                serde_json::json!({"person_id": "alice-id", "ttl_seconds": 60}),
                60.0,
            ),
            (serde_json::json!({"person_id": "alice-id"}), 3_600.0),
        ] {
            let issued = reqwest::Client::new()
                .post(format!("{}/v1/station/access-tokens", signing.base))
                .bearer_auth("m-token-that-is-long-enough-for-testing")
                .json(&body)
                .send()
                .await
                .unwrap();
            assert_eq!(issued.status(), StatusCode::CREATED);
            let issued: serde_json::Value = issued.json().await.unwrap();
            let renewed = signing.renew(issued["token"].as_str().unwrap()).await;
            let left = time_in(&body_of(renewed).await, "expires_in");
            assert!(left <= lasts && left > lasts - 20.0, "{body}: {left}");
        }
        // One kept from before lifetimes were says none, and goes on by the gateway's.
        let now = unix_timestamp().ok().unwrap();
        let kept = signing.token(now, now + 60.0);
        let left = time_in(&body_of(signing.renew(&kept).await).await, "expires_in");
        assert!(left > 3_580.0, "{left}");
    }

    #[test]
    fn a_renewed_lifetime_is_bound_by_the_settings_in_force_now() {
        let mut table = ai6::UnexGatewayLimits::default();
        table.access_token_ttl = ai6::Seconds::new(3_600);
        table.access_token_max_ttl = TimeLimit::secs(7_200);
        table.session_idle = TimeLimit::UNBOUNDED;
        let secs = Duration::from_secs;
        assert_eq!(renewed_ttl(&table, Some(secs(60))), secs(60));
        assert_eq!(renewed_ttl(&table, Some(secs(9_000))), secs(7_200));
        assert_eq!(renewed_ttl(&table, None), secs(3_600));
        table.session_idle = TimeLimit::secs(900);
        assert_eq!(renewed_ttl(&table, Some(secs(60))), secs(60));
        assert_eq!(renewed_ttl(&table, Some(secs(9_000))), secs(900));
        assert_eq!(renewed_ttl(&table, None), secs(900));
    }

    #[tokio::test]
    async fn run_max_turns_renewal_off_or_lets_it_run_on() {
        let off = Signing::new(|gateway| gateway.session_max = TimeLimit::secs(0)).await;
        let signed_in: serde_json::Value = off.login(None).await.json().await.unwrap();
        let expires_at = time_in(&signed_in, "expires_at");
        assert!(
            (time_in(&signed_in, "ends_at") - expires_at).abs() < 1e-3,
            "it ends when the token does: {signed_in}"
        );
        let token = signed_in["token"].as_str().unwrap();
        let renewed = body_of(off.renew(token).await).await;
        assert!((time_in(&renewed, "expires_at") - expires_at).abs() < 1e-3);

        let unbound = Signing::new(|gateway| gateway.session_max = TimeLimit::UNBOUNDED).await;
        let now = unix_timestamp().ok().unwrap();
        let token = unbound.token(now - 1_000_000.0, now + 120.0);
        let renewed = body_of(unbound.renew(&token).await).await;
        assert!(renewed["ends_at"].is_null(), "{renewed}");
        assert!(
            time_in(&renewed, "expires_at") >= now + 3_600.0,
            "{renewed}"
        );
    }

    #[tokio::test]
    async fn a_requested_lifetime_is_bound_by_the_setting_and_has_no_floor() {
        let signing = Signing::new(|gateway| {
            gateway.access_token_max_ttl = TimeLimit::secs(100);
            gateway.access_token_ttl = ai6::Seconds::new(50);
        })
        .await;
        let before = unix_timestamp().ok().unwrap();
        let default: serde_json::Value = signing.login(None).await.json().await.unwrap();
        assert!(
            time_in(&default, "expires_at") < before + 100.0,
            "{default}"
        );
        assert_eq!(signing.login(Some(1)).await.status(), StatusCode::CREATED);
        assert_eq!(signing.login(Some(100)).await.status(), StatusCode::CREATED);
        assert_eq!(
            signing.login(Some(101)).await.status(),
            StatusCode::BAD_REQUEST
        );
        assert_eq!(
            signing.login(Some(0)).await.status(),
            StatusCode::BAD_REQUEST
        );
        let issued = reqwest::Client::new()
            .post(format!("{}/v1/station/access-tokens", signing.base))
            .bearer_auth("m-token-that-is-long-enough-for-testing")
            .json(&serde_json::json!({"person_id": "alice-id", "ttl_seconds": 101}))
            .send()
            .await
            .unwrap();
        assert_eq!(issued.status(), StatusCode::BAD_REQUEST);
    }

    #[tokio::test]
    async fn a_first_start_refused_for_the_shared_token_names_the_password_sign_in() {
        for first_start in [true, false] {
            let signing = Signing::started_on(
                |_| (),
                LoginLimits::default(),
                |providers| providers,
                first_start,
                |gateway| gateway.station_auth(SharedStationToken::Refused, DEFAULT_REPLAY_ENTRIES),
            )
            .await;
            let refused = first_start_token(&signing, "alice-id").await;
            if first_start {
                assert_eq!(refused.status(), StatusCode::UNAUTHORIZED);
                assert_eq!(
                    refused.text().await.unwrap(),
                    crate::station_auth::FIRST_START_NEEDS_PASSWORD
                );
                // Only who holds the token is told; and the sign-in it names works.
                let other = reqwest::Client::new()
                    .post(format!(
                        "{}/v1/station/first-start-access-tokens",
                        signing.base
                    ))
                    .bearer_auth("not-the-token")
                    .json(&serde_json::json!({ "person_id": "alice-id" }))
                    .send()
                    .await
                    .unwrap();
                assert_eq!(other.text().await.unwrap(), "authentication is required");
            } else {
                assert_eq!(refused.status(), StatusCode::FORBIDDEN);
            }
            assert_eq!(signing.login(None).await.status(), StatusCode::CREATED);
        }
    }

    #[tokio::test]
    async fn the_first_start_token_lasts_what_a_sign_in_does_and_says_what_it_is() {
        let signing = Signing::started(
            |gateway| {
                gateway.access_token_ttl = ai6::Seconds::new(3_600);
                gateway.session_idle = TimeLimit::secs(900);
            },
            LoginLimits::default(),
            |providers| providers,
            true,
        )
        .await;
        let before = unix_timestamp().ok().unwrap();
        let signed_in: serde_json::Value = signing.login(None).await.json().await.unwrap();
        let ordinary = time_in(&signed_in, "expires_at") - before;
        let issued = first_start_token(&signing, "alice-id").await;
        assert_eq!(issued.status(), StatusCode::CREATED);
        let issued: serde_json::Value = issued.json().await.unwrap();
        let lasts = time_in(&issued, "expires_at") - before;
        assert!(
            lasts <= ordinary + 1.0 && lasts <= 901.0,
            "first start {lasts} s, ordinary {ordinary} s"
        );
        // The record names the first start, not a Station's token and not a password.
        let record = signing
            .registry
            .find_access_token(&access_token_digest(issued["token"].as_str().unwrap()))
            .unwrap()
            .unwrap();
        assert_eq!(
            record
                .factors()
                .iter()
                .map(|factor| factor.method().to_owned())
                .collect::<Vec<_>>(),
            [sign_in::FIRST_START]
        );
        let audited = signing
            .registry
            .list_audit_by_action("access_token.first_start", 10)
            .unwrap();
        assert_eq!(audited.len(), 1, "{audited:?}");
        assert_eq!(audited[0].target, "alice-id");
        // It renews as a Station's token does: no sign-in is decided again.
        assert_eq!(
            reqwest::Client::new()
                .post(format!("{}/v1/auth/renew", signing.base))
                .bearer_auth(issued["token"].as_str().unwrap())
                .send()
                .await
                .unwrap()
                .status(),
            StatusCode::OK
        );
    }

    #[tokio::test]
    async fn a_revoked_or_expired_token_cannot_renew() {
        let signing = Signing::new(|_| {}).await;
        let now = unix_timestamp().ok().unwrap();
        let expired = signing.token(now - 7_200.0, now - 3_600.0);
        assert_eq!(
            signing.renew(&expired).await.status(),
            StatusCode::UNAUTHORIZED
        );
        assert_eq!(
            signing.session(&expired).await.status(),
            StatusCode::UNAUTHORIZED,
            "and it is still over"
        );

        let signed_in: serde_json::Value = signing.login(None).await.json().await.unwrap();
        let token = signed_in["token"].as_str().unwrap();
        assert_eq!(signing.renew(token).await.status(), StatusCode::OK);
        let signed_out = reqwest::Client::new()
            .post(format!("{}/v1/auth/logout", signing.base))
            .bearer_auth(token)
            .send()
            .await
            .unwrap();
        assert_eq!(signed_out.status(), StatusCode::NO_CONTENT);
        assert_eq!(
            signing.renew(token).await.status(),
            StatusCode::UNAUTHORIZED
        );
        assert_eq!(
            signing.session(token).await.status(),
            StatusCode::UNAUTHORIZED,
            "and it stays revoked"
        );

        assert_eq!(
            signing.renew("made-up").await.status(),
            StatusCode::UNAUTHORIZED
        );
        let no_token = reqwest::Client::new()
            .post(format!("{}/v1/auth/renew", signing.base))
            .send()
            .await
            .unwrap();
        assert_eq!(no_token.status(), StatusCode::UNAUTHORIZED);
    }

    #[tokio::test]
    async fn a_person_gone_from_the_directory_cannot_renew() {
        let signing = Signing::new(|_| {}).await;
        let now = unix_timestamp().ok().unwrap();
        let first = now + 600.0;
        let token = signing.token(now - 10.0, first);
        assert_eq!(signing.renew(&token).await.status(), StatusCode::OK);
        let held = time_in(&body_of(signing.session(&token).await).await, "expires_at");

        signing
            .gone
            .store(true, std::sync::atomic::Ordering::SeqCst);
        assert_eq!(
            signing.renew(&token).await.status(),
            StatusCode::UNAUTHORIZED
        );
        let unmoved = time_in(&body_of(signing.session(&token).await).await, "expires_at");
        assert!((unmoved - held).abs() < 1e-3, "nothing moved");
    }

    #[tokio::test]
    async fn a_resume_answers_as_login_does_with_a_new_token_of_the_same_sign_in() {
        let signing = Signing::new(|gateway| {
            gateway.access_token_ttl = ai6::Seconds::new(3_600);
            gateway.session_max = TimeLimit::secs(7_200);
        })
        .await;
        let (signed_in, cookie) = signing.web_login().await;
        let first = signed_in["token"].as_str().unwrap();

        let resumed = signing.resume(&cookie).await;
        assert_eq!(resumed.status(), StatusCode::CREATED);
        assert!(
            set_cookie_of(&resumed).is_none(),
            "the cookie stays as it is"
        );
        let resumed: serde_json::Value = resumed.json().await.unwrap();
        let second = resumed["token"].as_str().unwrap();
        assert_ne!(second, first);
        assert!((3_590.0..=3_600.0).contains(&time_in(&resumed, "expires_in")));
        assert!(time_in(&resumed, "expires_at") > time_in(&signed_in, "expires_at") - 1e-3);
        assert!(
            (time_in(&resumed, "ends_at") - time_in(&signed_in, "ends_at")).abs() < 1e-3,
            "it ends when the sign-in does: {resumed}"
        );
        let run = body_of(signing.session(second).await).await;
        assert_eq!(run["person_id"], "alice-id");
        assert_eq!(run["token_id"], resumed["token_id"]);
        assert_eq!(
            signing.session(first).await.status(),
            StatusCode::OK,
            "another tab's token carries on"
        );
        let first = signing.record_of(first).unwrap();
        let second = signing.record_of(second).unwrap();
        assert_eq!(second.sign_in(), first.sign_in());
        assert!((second.issued_at() - first.issued_at()).abs() < 1e-6);
    }

    #[tokio::test]
    async fn a_resume_cannot_pass_the_cap_of_the_original_sign_in() {
        let signing = Signing::new(|gateway| {
            gateway.access_token_ttl = ai6::Seconds::new(3_600);
            gateway.session_max = TimeLimit::secs(7_200);
        })
        .await;
        let now = unix_timestamp().ok().unwrap();

        // A hundred seconds of the sign-in left: the token gets those and no more, however many
        // times it is resumed, and renewing it cannot move it past them.
        let issued_at = now - 7_100.0;
        let ends = issued_at + 7_200.0;
        let cookie = signing.cookie(issued_at, ends);
        for _ in 0..2 {
            let resumed = signing.resume(&cookie).await;
            assert_eq!(resumed.status(), StatusCode::CREATED);
            let resumed: serde_json::Value = resumed.json().await.unwrap();
            assert!(
                (time_in(&resumed, "expires_at") - ends).abs() < 1e-3,
                "{resumed}"
            );
            assert!(
                (time_in(&resumed, "ends_at") - ends).abs() < 1e-3,
                "{resumed}"
            );
            assert!(time_in(&resumed, "expires_in") <= 100.0, "{resumed}");
            let renewed = body_of(signing.renew(resumed["token"].as_str().unwrap()).await).await;
            assert!(
                (time_in(&renewed, "expires_at") - ends).abs() < 1e-3,
                "{renewed}"
            );
        }

        // Past it: refused and cleared.
        let over = signing.cookie(now - 7_300.0, now - 100.0);
        let refused = signing.resume(&over).await;
        assert_eq!(refused.status(), StatusCode::UNAUTHORIZED);
        assert_clears_cookie(&refused);

        // A cookie written to last longer stops when `session_max` now says, lowered since.
        let lowered = signing.cookie(now - 7_300.0, now + 10_000.0);
        assert_eq!(
            signing.resume(&lowered).await.status(),
            StatusCode::UNAUTHORIZED
        );

        // With no bound there is nothing to pass, and the cookie says the longest it can.
        let unbound = Signing::new(|gateway| gateway.session_max = TimeLimit::UNBOUNDED).await;
        let response = unbound
            .page_post("/v1/auth/login")
            .json(&serde_json::json!({"name": "alice", "secret": "right"}))
            .send()
            .await
            .unwrap();
        let set = set_cookie_of(&response).unwrap();
        assert!(set.ends_with(&format!("Max-Age={}", u32::MAX)), "{set}");
        let cookie = set.split(';').next().unwrap();
        let resumed = unbound.resume(cookie).await;
        assert_eq!(resumed.status(), StatusCode::CREATED);
        let resumed: serde_json::Value = resumed.json().await.unwrap();
        assert!(resumed["ends_at"].is_null(), "{resumed}");
    }

    #[tokio::test]
    async fn a_revoked_sign_in_or_a_person_gone_cannot_resume() {
        let signing = Signing::new(|_| {}).await;
        let (signed_in, cookie) = signing.web_login().await;
        let resumed: serde_json::Value = signing.resume(&cookie).await.json().await.unwrap();

        // What Stations revoke by: the ID of any token of the sign-in.
        let revoked = reqwest::Client::new()
            .delete(format!(
                "{}/v1/station/access-tokens/{}",
                signing.base,
                signed_in["token_id"].as_str().unwrap()
            ))
            .bearer_auth("m-token-that-is-long-enough-for-testing")
            .send()
            .await
            .unwrap();
        assert_eq!(revoked.status(), StatusCode::OK);
        let refused = signing.resume(&cookie).await;
        assert_eq!(refused.status(), StatusCode::UNAUTHORIZED);
        assert_clears_cookie(&refused);
        assert_eq!(
            signing
                .session(resumed["token"].as_str().unwrap())
                .await
                .status(),
            StatusCode::UNAUTHORIZED,
            "the token a resume gave goes with it"
        );

        let (_, cookie) = signing.web_login().await;
        signing
            .gone
            .store(true, std::sync::atomic::Ordering::SeqCst);
        let refused = signing.resume(&cookie).await;
        assert_eq!(refused.status(), StatusCode::UNAUTHORIZED);
        assert_clears_cookie(&refused);
    }

    #[tokio::test]
    async fn renewals_within_the_idle_limit_keep_a_sign_in_alive_past_twelve_hours() {
        let signing = Signing::new(|gateway| {
            gateway.access_token_ttl = ai6::Seconds::new(3_600);
            gateway.session_idle = TimeLimit::secs(1_800);
            gateway.session_max = TimeLimit::UNBOUNDED;
        })
        .await;
        let now = unix_timestamp().ok().unwrap();

        // A token lasts the idle limit when that is shorter than its lifetime, and says when
        // the sign-in goes idle.
        let signed_in: serde_json::Value = signing.login(None).await.json().await.unwrap();
        assert!(
            (time_in(&signed_in, "expires_in") - 1_800.0).abs() < 1e-3,
            "{signed_in}"
        );
        assert!(
            (time_in(&signed_in, "idle_ends_at") - time_in(&signed_in, "expires_at")).abs() < 1.0,
            "{signed_in}"
        );
        assert!(signed_in["ends_at"].is_null(), "no fixed cut: {signed_in}");

        // Thirteen hours after signing in, a renewal still within the limit goes on.
        let token = signing.token(now - 13.0 * 3_600.0, now + 120.0);
        let renewed = body_of(signing.renew(&token).await).await;
        assert!(renewed["ends_at"].is_null(), "{renewed}");
        let left = time_in(&renewed, "expires_in");
        assert!((1_790.0..=1_800.0).contains(&left), "{renewed}");
        assert!(
            (time_in(&renewed, "idle_ends_at") - (now + 1_800.0)).abs() < 5.0,
            "{renewed}"
        );
        // And again, so a person who keeps working is never cut off.
        assert_eq!(signing.renew(&token).await.status(), StatusCode::OK);
    }

    #[tokio::test]
    async fn a_renewal_after_the_idle_deadline_is_refused() {
        let signing = Signing::new(|gateway| gateway.session_idle = TimeLimit::secs(1_800)).await;
        let now = unix_timestamp().ok().unwrap();
        let idle = signing.token(now - 2_000.0, now - 10.0);
        assert_eq!(
            signing.renew(&idle).await.status(),
            StatusCode::UNAUTHORIZED
        );
        let live = signing.token(now - 100.0, now + 100.0);
        assert_eq!(signing.renew(&live).await.status(), StatusCode::OK);
    }

    #[tokio::test]
    async fn a_set_run_max_still_ends_a_sign_in_that_keeps_working() {
        let signing = Signing::new(|gateway| {
            gateway.session_idle = TimeLimit::secs(1_800);
            gateway.session_max = TimeLimit::secs(7_200);
        })
        .await;
        let now = unix_timestamp().ok().unwrap();
        let issued_at = now - 7_000.0;
        let token = signing.token(issued_at, now + 120.0);
        let capped = body_of(signing.renew(&token).await).await;
        assert!(
            (time_in(&capped, "expires_at") - (issued_at + 7_200.0)).abs() < 1e-3,
            "{capped}"
        );
        assert!(
            (time_in(&capped, "idle_ends_at") - (issued_at + 7_200.0)).abs() < 1e-3,
            "{capped}"
        );
        let past = signing.token(now - 8_000.0, now + 120.0);
        let ended = body_of(signing.renew(&past).await).await;
        assert!(
            time_in(&ended, "expires_at") < now + 130.0,
            "it does not go on: {ended}"
        );
    }

    #[tokio::test]
    async fn a_cookie_resume_follows_the_idle_limit_and_a_renewal_keeps_the_cookie() {
        let signing = Signing::new(|gateway| {
            gateway.session_idle = TimeLimit::secs(1_800);
            gateway.session_max = TimeLimit::UNBOUNDED;
        })
        .await;
        let now = unix_timestamp().ok().unwrap();

        // A cookie nobody renewed has gone idle.
        let idle = signing.cookie(now - 13.0 * 3_600.0, now - 10.0);
        assert_eq!(
            signing.resume(&idle).await.status(),
            StatusCode::UNAUTHORIZED
        );

        // One still within the limit signs back in, however long ago the sign-in began, and is
        // kept for another idle limit from the resume.
        let value = new_secret();
        let record = AccessTokenRecord::try_builder(
            Uuid::new_v4().to_string(),
            session_cookie_digest(&value),
            "alice-id",
            now - 13.0 * 3_600.0,
            now + 600.0,
            None,
        )
        .unwrap()
        .factors(password_steps())
        .build()
        .into_session_cookie();
        signing.registry.store_access_token(&record).unwrap();
        let resumed = signing.resume(&format!("{SESSION_COOKIE}={value}")).await;
        assert_eq!(resumed.status(), StatusCode::CREATED);
        let body: serde_json::Value = resumed.json().await.unwrap();
        assert!(
            (time_in(&body, "expires_in") - 1_800.0).abs() < 5.0,
            "{body}"
        );
        let kept = signing
            .registry
            .find_session_cookie(&session_cookie_digest(&value))
            .unwrap()
            .unwrap();
        assert!((kept.expires_at() - (now + 1_800.0)).abs() < 5.0);

        // A renewal of a browser's sign-in moves its cookie on too.
        let cookie_id = Uuid::new_v4().to_string();
        let cookie_value = new_secret();
        let cookie = AccessTokenRecord::try_builder(
            cookie_id.clone(),
            session_cookie_digest(&cookie_value),
            "alice-id",
            now - 100.0,
            now + 100.0,
            None,
        )
        .unwrap()
        .factors(password_steps())
        .build()
        .into_session_cookie();
        signing.registry.store_access_token(&cookie).unwrap();
        let token = new_secret();
        let bearer = AccessTokenRecord::try_builder(
            Uuid::new_v4().to_string(),
            access_token_digest(&token),
            "alice-id",
            now - 100.0,
            now + 100.0,
            None,
        )
        .unwrap()
        .factors(password_steps())
        .build()
        .in_sign_in(cookie_id)
        .unwrap();
        signing.registry.store_access_token(&bearer).unwrap();
        assert_eq!(signing.renew(&token).await.status(), StatusCode::OK);
        let after = signing
            .registry
            .find_session_cookie(&session_cookie_digest(&cookie_value))
            .unwrap()
            .unwrap();
        assert!((after.expires_at() - (now + 1_800.0)).abs() < 5.0);
    }

    #[tokio::test]
    async fn a_resume_needs_the_public_origin() {
        let signing = Signing::new(|_| {}).await;
        let (_, cookie) = signing.web_login().await;
        let post = || {
            reqwest::Client::new()
                .post(format!("{}/v1/auth/resume", signing.base))
                .header(COOKIE, &cookie)
        };
        for (request, what) in [
            (
                post()
                    .header(ORIGIN, "https://elsewhere.example")
                    .header("x-forwarded-proto", "https"),
                "another site",
            ),
            (
                post()
                    .header(ORIGIN, "null")
                    .header("x-forwarded-proto", "https"),
                "a sandboxed page of Moneypenny's",
            ),
            (post().header("x-forwarded-proto", "https"), "no origin"),
            (post().header(ORIGIN, "https://localhost"), "not over HTTPS"),
            (
                post()
                    .header(ORIGIN, "https://localhost")
                    .header("x-forwarded-proto", "http"),
                "said to be HTTP",
            ),
        ] {
            let refused = request.send().await.unwrap();
            assert_eq!(refused.status(), StatusCode::FORBIDDEN, "{what}");
            assert!(set_cookie_of(&refused).is_none(), "{what} clears nothing");
            assert!(!refused.text().await.unwrap().contains("token"), "{what}");
        }
        assert_eq!(
            signing.resume(&cookie).await.status(),
            StatusCode::CREATED,
            "and it still works from the page"
        );
        let none = signing.page_post("/v1/auth/resume").send().await.unwrap();
        assert_eq!(none.status(), StatusCode::UNAUTHORIZED, "no cookie");
        assert!(set_cookie_of(&none).is_none());
    }

    #[tokio::test]
    async fn the_cookie_is_no_bearer_and_no_other_route_takes_it() {
        let signing = Signing::new(|_| {}).await;
        let (signed_in, cookie) = signing.web_login().await;
        let value = cookie.split_once('=').unwrap().1;
        let client = reqwest::Client::new();

        // Its value as a bearer token, everywhere one is taken.
        assert_eq!(
            signing.session(value).await.status(),
            StatusCode::UNAUTHORIZED
        );
        assert_eq!(
            signing.renew(value).await.status(),
            StatusCode::UNAUTHORIZED
        );
        for (path, post) in [
            ("/v1/user/profile", false),
            ("/v1/stations", false),
            ("/v1/auth/logout", true),
        ] {
            let url = format!("{}{path}", signing.base);
            let request = if post {
                client.post(url)
            } else {
                client.get(url)
            };
            let answer = request.bearer_auth(value).send().await.unwrap();
            assert_eq!(answer.status(), StatusCode::UNAUTHORIZED, "{path}");
        }
        // The cookie alone, as a route that wants a bearer sees it.
        for (path, post) in [
            ("/v1/auth/session", false),
            ("/v1/auth/renew", true),
            ("/v1/user/profile", false),
            ("/v1/stations", false),
        ] {
            let url = format!("{}{path}", signing.base);
            let request = if post {
                client.post(url)
            } else {
                client.get(url)
            };
            let answer = request
                .header(COOKIE, &cookie)
                .header(ORIGIN, "https://localhost")
                .header("x-forwarded-proto", "https")
                .send()
                .await
                .unwrap();
            assert_eq!(answer.status(), StatusCode::UNAUTHORIZED, "{path}");
        }
        // A bearer token is no cookie either.
        let token = signed_in["token"].as_str().unwrap();
        let as_cookie = format!("{SESSION_COOKIE}={token}");
        assert_eq!(
            signing.resume(&as_cookie).await.status(),
            StatusCode::UNAUTHORIZED
        );
        // None of that ended anything.
        assert_eq!(signing.session(token).await.status(), StatusCode::OK);
        assert_eq!(signing.resume(&cookie).await.status(), StatusCode::CREATED);
    }

    #[tokio::test]
    async fn signing_out_ends_the_cookie_and_every_token_of_that_sign_in() {
        let signing = Signing::new(|_| {}).await;
        let (signed_in, cookie) = signing.web_login().await;
        let first = signed_in["token"].as_str().unwrap();
        let resumed: serde_json::Value = signing.resume(&cookie).await.json().await.unwrap();
        let second = resumed["token"].as_str().unwrap();
        let (other, other_cookie) = signing.web_login().await;

        let signed_out = signing
            .page_post("/v1/auth/logout")
            .header(COOKIE, &cookie)
            .bearer_auth(second)
            .send()
            .await
            .unwrap();
        assert_eq!(signed_out.status(), StatusCode::NO_CONTENT);
        assert_clears_cookie(&signed_out);
        for token in [first, second] {
            assert_eq!(
                signing.session(token).await.status(),
                StatusCode::UNAUTHORIZED
            );
        }
        assert_eq!(
            signing.resume(&cookie).await.status(),
            StatusCode::UNAUTHORIZED
        );

        // That sign-in alone: one elsewhere carries on.
        assert_eq!(
            signing
                .session(other["token"].as_str().unwrap())
                .await
                .status(),
            StatusCode::OK
        );
        assert_eq!(
            signing.resume(&other_cookie).await.status(),
            StatusCode::CREATED
        );
    }

    #[tokio::test]
    async fn signing_out_with_a_token_past_its_time_still_ends_the_cookie() {
        let signing = Signing::new(|_| {}).await;
        let (signed_in, cookie) = signing.web_login().await;
        let token = signed_in["token"].as_str().unwrap();

        // From another site the cookie counts for nothing, and the person stays signed in.
        let foreign = reqwest::Client::new()
            .post(format!("{}/v1/auth/logout", signing.base))
            .header(COOKIE, &cookie)
            .header(ORIGIN, "https://elsewhere.example")
            .header("x-forwarded-proto", "https")
            .send()
            .await
            .unwrap();
        assert_eq!(foreign.status(), StatusCode::UNAUTHORIZED);
        assert_eq!(signing.session(token).await.status(), StatusCode::OK);

        let signed_out = signing
            .page_post("/v1/auth/logout")
            .header(COOKIE, &cookie)
            .bearer_auth("a-token-long-over")
            .send()
            .await
            .unwrap();
        assert_eq!(signed_out.status(), StatusCode::NO_CONTENT);
        assert_clears_cookie(&signed_out);
        assert_eq!(
            signing.resume(&cookie).await.status(),
            StatusCode::UNAUTHORIZED
        );
        assert_eq!(
            signing.session(token).await.status(),
            StatusCode::UNAUTHORIZED,
            "and the token that was still good goes with it"
        );
    }

    #[tokio::test]
    async fn refused_resumes_are_counted_apart_from_login_tries() {
        let signing = Signing::built(|_| {}, LoginLimits::tries(3, 3), |providers| providers).await;
        let (_, good) = signing.web_login().await;

        // No cookie is what every signed-out page sends: it is not counted.
        for _ in 0..5 {
            let none = signing.page_post("/v1/auth/resume").send().await.unwrap();
            assert_eq!(none.status(), StatusCode::UNAUTHORIZED);
        }
        let bad = format!("{SESSION_COOKIE}=made-up");
        for _ in 0..3 {
            assert_eq!(
                signing.resume(&bad).await.status(),
                StatusCode::UNAUTHORIZED
            );
        }
        let held = signing.resume(&bad).await;
        assert_eq!(held.status(), StatusCode::TOO_MANY_REQUESTS);
        assert!(held.headers().contains_key(RETRY_AFTER));
        assert_clears_cookie(&held);

        // Nobody behind that address pays for it: a good cookie resumes, the person's password
        // tries are untouched, and resuming spends none of them.
        for _ in 0..4 {
            assert_eq!(signing.resume(&good).await.status(), StatusCode::CREATED);
        }
        for _ in 0..2 {
            let (_, again) = signing.web_login().await;
            assert_eq!(signing.resume(&again).await.status(), StatusCode::CREATED);
        }
    }

    #[tokio::test]
    async fn a_resume_stops_when_the_front_proxy_says_this_is_someone_else() {
        let signing = Signing::built(
            |_| {},
            LoginLimits::default(),
            |providers| {
                providers
                    .proxy_identity(HeaderName::from_static("x-forwarded-user"), "name")
                    .proxy_secret(PROXY_TEST_SECRET, 32)
                    .unwrap()
            },
        )
        .await;
        let (_, cookie) = signing.web_login().await;
        let as_user = |user: &'static str| {
            signing
                .page_post("/v1/auth/resume")
                .header(COOKIE, &cookie)
                .header("x-forwarded-user", user)
                .header(PROXY_SECRET_HEADER, PROXY_TEST_SECRET)
        };
        let same = as_user("alice").send().await.unwrap();
        assert_eq!(same.status(), StatusCode::CREATED);
        let other = as_user("bob").send().await.unwrap();
        assert_eq!(other.status(), StatusCode::UNAUTHORIZED);
        assert_clears_cookie(&other);
        // A claim nobody can prove means nothing, and costs the person nothing.
        let forged = signing
            .page_post("/v1/auth/resume")
            .header(COOKIE, &cookie)
            .header("x-forwarded-user", "bob")
            .send()
            .await
            .unwrap();
        assert_eq!(forged.status(), StatusCode::UNAUTHORIZED);
        assert!(set_cookie_of(&forged).is_none());
        assert_eq!(signing.resume(&cookie).await.status(), StatusCode::CREATED);
    }
}
