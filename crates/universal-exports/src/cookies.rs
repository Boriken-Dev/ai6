//! The browser side of a session: the cookies, the origin checks and the login refusals journaled.

use super::*;

/// The page cookie of a browser's sign-in that `issued` was issued in: it names the sign-in
/// (`sign_in`, the session cookie's record) when there is one, else the token itself, and lasts as
/// long as what it names may.
pub(super) fn page_cookie_for(
    gateway: &Gateway,
    issued: &IssuedAccessToken,
    sign_in: Option<&str>,
) -> Option<HeaderValue> {
    let seconds = match sign_in {
        Some(_) => issued
            .ends_at
            .map_or(f64::MAX, |ends| ends - issued_now(issued)),
        None => issued.expires_in,
    };
    page_access::set_page_cookie(gateway, sign_in.unwrap_or(&issued.token_id), seconds)
}

/// A session cookie just stored: its record's ID and the header that hands it to the browser.
pub(super) struct NewSessionCookie {
    pub(super) sign_in: String,
    pub(super) header: HeaderValue,
}

/// Whether a browser's sign-in gets a session cookie: with renewal off the sign-in ends with its
/// first token, and there is nothing to come back to.
pub(super) fn session_cookies_on(table: &ai6::UnexGatewayLimits) -> bool {
    table.session_cookie && table.session_max.get() != Some(Duration::ZERO)
}

/// Moves a sign-in's session cookie on to `idle` seconds from `now`, and never past `ends`: the
/// cookie stands while the sign-in is used, and a failure to write that down is not the
/// request's.
pub(super) async fn keep_cookie(
    registry: Arc<dyn RegistryBackend>,
    cookie: &str,
    now: f64,
    idle: Option<f64>,
    ends: f64,
) {
    let until = idle.map_or(ends, |idle| (now + idle).min(ends));
    let until = if until.is_finite() { until } else { f64::MAX };
    let cookie = cookie.to_owned();
    let _ = tokio::task::spawn_blocking(move || registry.extend_access_token(&cookie, until)).await;
}

/// Stores a sign-in's session cookie, which ends `session_max` after `issued_at` and never
/// later, and `idle` seconds after `issued_at` unless the sign-in is renewed.
pub(super) async fn store_session_cookie(
    registry: Arc<dyn RegistryBackend>,
    person_id: &str,
    issued_at: f64,
    session_max: TimeLimit,
    idle: Option<f64>,
    factors: Vec<SignInFactor>,
) -> Result<NewSessionCookie, ApiError> {
    let lifetime = session_max.as_secs_f64();
    // No bound leaves nothing to write down but the largest time there is. Past about a year a
    // browser keeps a cookie only as long as it chooses, whatever Max-Age says.
    let ends = if lifetime.is_finite() {
        issued_at + lifetime
    } else {
        f64::MAX
    };
    let expires_at = idle.map_or(ends, |idle| (issued_at + idle).min(ends));
    let max_age = lifetime.ceil().min(f64::from(u32::MAX)) as u64;
    let value = new_secret();
    let sign_in = Uuid::new_v4().to_string();
    let record = AccessTokenRecord::try_new(
        sign_in.clone(),
        session_cookie_digest(&value),
        person_id,
        issued_at,
        expires_at,
        None,
    )
    .map_err(|_| ApiError::bad_request())?
    .into_builder()
    .factors(factors)
    .build()
    .into_session_cookie();
    tokio::task::spawn_blocking(move || registry.store_access_token(&record))
        .await
        .map_err(|_| ApiError::internal())?
        .map_err(|_| ApiError::internal())?;
    Ok(NewSessionCookie {
        sign_in,
        header: session_cookie_header(&value, max_age)?,
    })
}

pub(super) fn close_policy() -> Message {
    Message::Close(Some(CloseFrame {
        code: 1008,
        reason: "write authorization is required".into(),
    }))
}

pub(super) fn require_origin(gateway: &Gateway, headers: &HeaderMap) -> Result<(), ApiError> {
    origin_check(gateway, headers).map_err(|_| ApiError::forbidden())
}

/// Which check a refused login failed. The caller is told only that the request is not
/// authorized; the journal gets the name.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum LoginCheck {
    /// The request names no `Origin`.
    OriginMissing,
    /// The `Origin` is not the public origin.
    OriginMismatch,
    /// `X-Forwarded-Proto` is not `https`.
    ForwardedProto,
    /// The proxy secret header is absent or differs from the configured secret.
    ProxySecret,
    /// The proxy's identity header is empty, too long, lists several names or is not text.
    ProxyIdentity,
    /// The directory holds nobody the proxy's identity names.
    DirectoryMiss,
}

impl LoginCheck {
    fn name(self) -> &'static str {
        match self {
            Self::OriginMissing => "origin header missing",
            Self::OriginMismatch => "origin is not the public origin",
            Self::ForwardedProto => "forwarded protocol is not https",
            Self::ProxySecret => "proxy secret does not match",
            Self::ProxyIdentity => "proxy identity header is unusable",
            Self::DirectoryMiss => "directory has no such person",
        }
    }
}

fn origin_check(gateway: &Gateway, headers: &HeaderMap) -> Result<(), LoginCheck> {
    let origin = headers
        .get(ORIGIN)
        .and_then(|value| value.to_str().ok())
        .ok_or(LoginCheck::OriginMissing)?;
    if origin != gateway.public_origin() {
        return Err(LoginCheck::OriginMismatch);
    }
    let forwarded_proto = headers
        .get("x-forwarded-proto")
        .and_then(|value| value.to_str().ok());
    // A loopback origin is plain HTTP, reached with no proxy to say otherwise.
    let wanted = if gateway.public_origin().starts_with("http://") {
        [None, Some("http")]
    } else {
        [Some("https"), Some("https")]
    };
    if !wanted.contains(&forwarded_proto) {
        return Err(LoginCheck::ForwardedProto);
    }
    Ok(())
}

/// Whether `authority` (host and optional port of an origin) is this machine: `localhost` or a
/// loopback address.
pub(super) fn is_loopback_authority(authority: &str) -> bool {
    let host = match authority.strip_prefix('[') {
        Some(rest) => rest.split(']').next().unwrap_or_default(),
        None => authority.split(':').next().unwrap_or_default(),
    };
    !authority.contains(['/', '?', '#', '@'])
        && (host == "localhost"
            || host
                .parse::<std::net::IpAddr>()
                .is_ok_and(|address| address.is_loopback()))
}

/// Writes one journal line for a refused login, naming the check and nothing the request sent.
pub(super) fn journal_login_refusal(check: LoginCheck) {
    let line = format!("universal-exports: login refused: {}", check.name());
    #[cfg(test)]
    JOURNALED.lock().unwrap().push(line.clone());
    tracing::info!("{line}");
}

/// What the tests read back of the journal.
#[cfg(test)]
pub(super) static JOURNALED: std::sync::Mutex<Vec<String>> = std::sync::Mutex::new(Vec::new());

/// [`require_origin`] for a login route: a refusal is journaled with the failing check.
pub(super) fn require_login_origin(gateway: &Gateway, headers: &HeaderMap) -> Result<(), ApiError> {
    origin_check(gateway, headers).map_err(|check| {
        journal_login_refusal(check);
        ApiError::forbidden()
    })
}

pub(super) fn bearer(headers: &HeaderMap) -> Result<&str, ApiError> {
    headers
        .get(AUTHORIZATION)
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.strip_prefix("Bearer "))
        .filter(|value| !value.is_empty())
        .ok_or_else(ApiError::unauthorized)
}

pub(super) fn attach_cookie(cookie: &str) -> Option<&str> {
    named_cookie(cookie, "ai6_attach")
}

pub(super) fn named_cookie<'a>(cookie: &'a str, wanted: &str) -> Option<&'a str> {
    cookie.split(';').find_map(|part| {
        let (name, value) = part.trim().split_once('=')?;
        (name == wanted && !value.is_empty()).then_some(value)
    })
}

/// The session cookie's value, when exactly one cookie of that name came. A client speaking
/// HTTP/2 may split `Cookie` over several headers; two of the name (one planted from a sibling
/// subdomain beside the real one) count as none, since which is the person's cannot be told.
pub(super) fn session_cookie(headers: &HeaderMap) -> Option<&str> {
    let mut named = headers
        .get_all(COOKIE)
        .iter()
        .filter_map(|value| value.to_str().ok())
        .flat_map(|cookie| cookie.split(';'))
        .filter_map(|part| part.trim().split_once('='))
        .filter(|(name, _)| *name == SESSION_COOKIE)
        .map(|(_, value)| value);
    let only = named.next()?;
    if named.next().is_some() {
        return None;
    }
    Some(only).filter(|value| !value.is_empty())
}

fn session_cookie_header(value: &str, max_age: u64) -> Result<HeaderValue, ApiError> {
    HeaderValue::from_str(&format!(
        "{SESSION_COOKIE}={value}; Path=/v1/auth; HttpOnly; Secure; SameSite=Strict; \
         Max-Age={max_age}"
    ))
    .map_err(|_| ApiError::internal())
}

/// Tells the browser to drop the cookie.
pub(super) fn ended_cookie() -> Result<HeaderValue, ApiError> {
    session_cookie_header("", 0)
}

#[cfg(test)]
mod tests {
    use super::super::*;
    use ai6::{FileRegistry, RoleAuthorizer};
    use ai6_diptel::{
        LifecycleEvent, RunState, TerminalData, TerminalDirection, TerminalResize,
        lifecycle_frames, resize_frames, terminal_frames,
    };
    use guatiao::library::ProviderError;
    use tokio_tungstenite::tungstenite::client::IntoClientRequest;
    use super::super::test_support::*;

    fn cookies(lines: &[&str]) -> HeaderMap {
        let mut headers = HeaderMap::new();
        for line in lines {
            headers.append(COOKIE, line.parse().unwrap());
        }
        headers
    }

    #[test]
    fn the_session_cookie_is_the_prefixed_one_and_only_when_it_came_once() {
        assert_eq!(
            session_cookie(&cookies(&["a=b; __Secure-ai6_session=one; c=d"])),
            Some("one")
        );
        // The old name is not read.
        assert_eq!(session_cookie(&cookies(&["ai6_session=old"])), None);
        // Two of the name, in one line or split over lines, count as none.
        assert_eq!(
            session_cookie(&cookies(&[
                "__Secure-ai6_session=planted; __Secure-ai6_session=real"
            ])),
            None
        );
        assert_eq!(
            session_cookie(&cookies(&[
                "__Secure-ai6_session=planted",
                "__Secure-ai6_session=real"
            ])),
            None
        );
        assert_eq!(session_cookie(&cookies(&["__Secure-ai6_session="])), None);
    }

    #[tokio::test]
    async fn a_web_login_sets_exactly_the_session_cookie_and_keeps_only_its_digest() {
        let signing = Signing::new(|gateway| gateway.session_max = TimeLimit::secs(7_200)).await;
        let response = signing
            .page_post("/v1/auth/login")
            .json(&serde_json::json!({"name": "alice", "secret": "right"}))
            .send()
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::CREATED);
        let set = set_cookie_of(&response).unwrap();
        let mut parts = set.split("; ");
        let (name, value) = parts.next().unwrap().split_once('=').unwrap();
        assert_eq!(name, "__Secure-ai6_session");
        assert_eq!(value.len(), secret::SECRET_CHARS, "{set}");
        assert_eq!(
            parts.collect::<Vec<_>>(),
            [
                "Path=/v1/auth",
                "HttpOnly",
                "Secure",
                "SameSite=Strict",
                "Max-Age=7200"
            ]
        );
        let body: serde_json::Value = response.json().await.unwrap();
        let token = body["token"].as_str().unwrap();
        assert_ne!(token, value);

        // Its record ends with the sign-in and holds only the digest, and the bearer names it.
        let record = signing
            .registry
            .find_session_cookie(&session_cookie_digest(value))
            .unwrap()
            .unwrap();
        assert!((record.expires_at() - (record.issued_at() + 7_200.0)).abs() < 1e-3);
        let bearer = signing.record_of(token).unwrap();
        assert_eq!(bearer.sign_in(), Some(record.token_id()));
        assert!((bearer.issued_at() - record.issued_at()).abs() < 1e-6);
        for entry in std::fs::read_dir(signing._directory.path().join("access-tokens")).unwrap() {
            let text = std::fs::read_to_string(entry.unwrap().path()).unwrap();
            assert!(!text.contains(value), "the value is never written");
        }

        // A client that is no browser, and a page that asks not to, get none.
        let api = signing.login(None).await;
        assert_eq!(api.status(), StatusCode::CREATED);
        assert!(set_cookie_of(&api).is_none());
        let api: serde_json::Value = api.json().await.unwrap();
        let bearer = signing.record_of(api["token"].as_str().unwrap()).unwrap();
        assert_eq!(bearer.sign_in(), None);
        let declined = signing
            .page_post("/v1/auth/login")
            .json(&serde_json::json!({
                "name": "alice", "secret": "right", "session_cookie": false
            }))
            .send()
            .await
            .unwrap();
        assert_eq!(declined.status(), StatusCode::CREATED);
        assert!(set_cookie_of(&declined).is_none());

        // A failed sign-in gets none.
        let refused = signing
            .page_post("/v1/auth/login")
            .json(&serde_json::json!({"name": "alice", "secret": "wrong"}))
            .send()
            .await
            .unwrap();
        assert_eq!(refused.status(), StatusCode::UNAUTHORIZED);
        assert!(set_cookie_of(&refused).is_none());
    }

    #[tokio::test]
    async fn with_the_setting_off_a_sign_in_lives_in_memory_alone() {
        for off in [
            Signing::new(|gateway| gateway.session_cookie = false).await,
            Signing::new(|gateway| gateway.session_max = TimeLimit::secs(0)).await,
        ] {
            let response = off
                .page_post("/v1/auth/login")
                .json(&serde_json::json!({"name": "alice", "secret": "right"}))
                .send()
                .await
                .unwrap();
            assert_eq!(response.status(), StatusCode::CREATED);
            assert!(set_cookie_of(&response).is_none());
            let body: serde_json::Value = response.json().await.unwrap();
            let token = body["token"].as_str().unwrap();
            assert_eq!(off.record_of(token).unwrap().sign_in(), None);

            // One from before the setting changed is refused and cleared.
            let now = unix_timestamp().ok().unwrap();
            let refused = off.resume(&off.cookie(now - 10.0, now + 3_600.0)).await;
            assert_eq!(refused.status(), StatusCode::UNAUTHORIZED);
            assert_clears_cookie(&refused);
        }
    }
}
