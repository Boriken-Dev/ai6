//! `ai6ctl --negotiate`: a token for one command, got with the Kerberos ticket this computer
//! already holds (HTTP `Negotiate`, RFC 4559), and revoked when the command ends.
//!
//! coqui-syshttp makes the tickets: SSPI on Windows, the system's GSSAPI elsewhere. It does not bind
//! one to the server's certificate and does not say whether the server proved itself, so a gateway
//! that requires the binding refuses, and what vouches for the server here is its TLS certificate.

use std::time::Duration;

use ai6::wire::login::{IssuedAccessToken, NegotiateRequest};
use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use coqui_syshttp::{OriginAuth, OriginLogin};
use reqwest::header::{
    AUTHORIZATION, COOKIE, HeaderMap, HeaderValue, SET_COOKIE, WWW_AUTHENTICATE,
};
use reqwest::{Client, StatusCode, Url};
use serde::Deserialize;
use tokio::task::JoinHandle;

use crate::login::{self, Reply};

/// `negotiate` here is `--negotiate` for every command.
pub(crate) const AUTH_ENV: &str = "UNEX_AUTH";

/// The seconds a token is asked to last: one whose command was killed ends soon by itself, and a
/// longer command renews it.
const TTL_SECONDS: u64 = 60;

/// How every NTLM message begins, bare or inside a SPNEGO token.
const NTLM_SIGNATURE: &[u8] = b"NTLMSSP\0";

/// The client's side of a `Negotiate` exchange.
pub(crate) trait Ticket: Send {
    /// The `Authorization` that answers a `401` with these `WWW-Authenticate` values; `None` when
    /// there is nothing more to say.
    fn next(&mut self, challenges: &[&str]) -> Result<Option<String>, String>;

    /// Takes the server's closing token out of the answer that was not a `401`.
    fn close(&mut self, challenges: &[&str]) -> Result<(), String>;
}

impl Ticket for OriginLogin {
    fn next(&mut self, challenges: &[&str]) -> Result<Option<String>, String> {
        self.answer(challenges)
            .map(|answer| answer.map(|answer| answer.authorization().to_owned()))
            .map_err(|error| format!("this computer has no ticket for Universal Exports: {error}"))
    }

    fn close(&mut self, challenges: &[&str]) -> Result<(), String> {
        self.finish(challenges)
            .map_err(|error| format!("Universal Exports did not prove itself: {error}"))
    }
}

/// Whether to sign in by ticket: the flag, else `UNEX_AUTH`.
pub(crate) fn asked(flag: bool, variable: Option<&str>) -> Result<bool, String> {
    match variable {
        _ if flag => Ok(true),
        None | Some("") => Ok(false),
        Some("negotiate") => Ok(true),
        Some(_) => Err(format!("{AUTH_ENV} takes only `negotiate`")),
    }
}

/// The system's tickets for the service `spn` names (`HTTP/NAME`), else for `HTTP/` and the host of
/// `server` as it is written.
pub(crate) fn system_ticket(server: &Url, spn: Option<&str>) -> Result<OriginLogin, String> {
    if !coqui_syshttp::auth::negotiate_available() {
        return Err(
            "this build of ai6ctl cannot use a ticket: build it with the feature `negotiate`"
                .to_owned(),
        );
    }
    let host = service_host(server, spn)?;
    let no_host = || "the service to ask a ticket for names no host".to_owned();
    OriginAuth::builder()
        .negotiate([host])
        .build()
        .map_err(|_| no_host())?
        .login(&format!("{}://{host}/", server.scheme()))
        .map_err(|_| no_host())?
        .ok_or_else(no_host)
}

/// The host of the service a ticket is for; coqui-syshttp puts `HTTP/` before it.
fn service_host<'a>(server: &'a Url, spn: Option<&'a str>) -> Result<&'a str, String> {
    match spn {
        Some(spn) => spn
            .split_once('/')
            .filter(|(class, host)| {
                class.eq_ignore_ascii_case("HTTP") && !host.is_empty() && !host.contains(['/', '@'])
            })
            .map(|(_, host)| host)
            .ok_or_else(|| "[unex] spn must be HTTP/NAME".to_owned()),
        None => server
            .host_str()
            .ok_or_else(|| "the origin of Universal Exports names no host".to_owned()),
    }
}

/// Refuses to send anything but Kerberos: NTLM, which Windows falls back to by itself, can be
/// passed on to another server.
fn kerberos_alone(authorization: &str) -> Result<(), String> {
    let kerberos = authorization
        .strip_prefix("Negotiate ")
        .and_then(|token| STANDARD.decode(token).ok())
        .is_some_and(|token| {
            !token
                .windows(NTLM_SIGNATURE.len())
                .any(|part| part == NTLM_SIGNATURE)
        });
    if kerberos {
        return Ok(());
    }
    Err(
        "this computer has no Kerberos ticket for Universal Exports, and NTLM is not sent: check \
         that it is signed in to the domain, and that the domain knows the host of the origin (or \
         [unex] spn)"
            .to_owned(),
    )
}

fn challenges(headers: &HeaderMap) -> Vec<String> {
    headers
        .get_all(WWW_AUTHENTICATE)
        .iter()
        .filter_map(|value| value.to_str().ok().map(str::to_owned))
        .collect()
}

/// The cookies an answer sets, as the next request sends them back.
fn cookies(headers: &HeaderMap) -> Option<HeaderValue> {
    let pairs: Vec<&str> = headers
        .get_all(SET_COOKIE)
        .iter()
        .filter_map(|value| value.to_str().ok()?.split(';').next())
        .collect();
    if pairs.is_empty() {
        return None;
    }
    let mut value = HeaderValue::from_str(&pairs.join("; ")).ok()?;
    value.set_sensitive(true);
    Some(value)
}

fn route(server: &Url, path: &str) -> Url {
    let mut url = server.clone();
    url.set_path(path);
    url
}

/// The rounds of `POST /v1/auth/negotiate`, up to the answer that ends them.
async fn exchange(client: &Client, server: &Url, ticket: &mut dyn Ticket) -> Result<Reply, String> {
    let body = NegotiateRequest {
        ttl_seconds: Some(TTL_SECONDS),
        ..NegotiateRequest::default()
    };
    let mut sent = HeaderMap::new();
    loop {
        let response = client
            .post(route(server, "/v1/auth/negotiate"))
            .headers(std::mem::take(&mut sent))
            .json(&body)
            .send()
            .await
            .map_err(|error| crate::contact_failure(&error))?;
        let status = response.status();
        let said = challenges(response.headers());
        let said: Vec<&str> = said.iter().map(String::as_str).collect();
        match status {
            // Without a challenge a `401` is the gateway's last word on the ticket.
            StatusCode::UNAUTHORIZED => {
                let next = if said.is_empty() {
                    None
                } else {
                    ticket.next(&said)?
                };
                let next = next.ok_or(
                    "Universal Exports refused this computer's ticket: it is no account's there, \
                     or the gateway wants it bound to its certificate, which ai6ctl cannot do",
                )?;
                kerberos_alone(&next)?;
                let mut value = HeaderValue::from_str(&next)
                    .map_err(|_| "the ticket does not fit in a header".to_owned())?;
                value.set_sensitive(true);
                sent.insert(AUTHORIZATION, value);
                if let Some(value) = cookies(response.headers()) {
                    sent.insert(COOKIE, value);
                }
            }
            StatusCode::NOT_FOUND => {
                return Err("this gateway takes no ticket: use `ai6ctl login`".to_owned());
            }
            StatusCode::CREATED | StatusCode::ACCEPTED => {
                let proof = ticket.close(&said);
                let reply = login::read(response).await;
                if let Err(error) = proof {
                    if let Ok(issued) = serde_json::from_slice::<IssuedAccessToken>(&reply.1) {
                        revoke(client, server, &issued.token).await;
                    }
                    return Err(error);
                }
                return Ok(reply);
            }
            _ => return Ok(login::read(response).await),
        }
    }
}

/// A sign-in made for one command.
pub(crate) struct SignedIn {
    client: Client,
    server: Url,
    token: String,
    renewing: JoinHandle<()>,
}

/// Signs in by `ticket`, and by a code after it where the sign-in policy asks for one.
pub(crate) async fn sign_in(
    client: &Client,
    server: &Url,
    ticket: &mut dyn Ticket,
) -> Result<SignedIn, String> {
    let reply = exchange(client, server, ticket).await?;
    let issued = login::next_steps(client, server, reply, false).await?;
    let renewing = tokio::spawn(renew(
        client.clone(),
        server.clone(),
        issued.token.clone(),
        issued.expires_in,
    ));
    Ok(SignedIn {
        client: client.clone(),
        server: server.clone(),
        token: issued.token,
        renewing,
    })
}

impl SignedIn {
    pub(crate) fn token(&self) -> &str {
        &self.token
    }

    /// Runs `command` and revokes the token, whether it did its work, failed or was `interrupted`,
    /// which is `None`.
    pub(crate) async fn during(
        &self,
        command: impl Future<Output = Result<(), String>>,
        interrupted: impl Future<Output = ()>,
    ) -> Option<Result<(), String>> {
        let ended = tokio::select! {
            result = command => Some(result),
            () = interrupted => None,
        };
        self.end().await;
        ended
    }

    /// Revokes the token.
    pub(crate) async fn end(&self) {
        self.renewing.abort();
        revoke(&self.client, &self.server, &self.token).await;
    }
}

async fn revoke(client: &Client, server: &Url, token: &str) {
    let answer = client
        .post(route(server, "/v1/auth/logout"))
        .bearer_auth(token)
        .send()
        .await;
    // A `401` is a token that has ended already.
    let ended = answer.is_ok_and(|response| {
        response.status().is_success() || response.status() == StatusCode::UNAUTHORIZED
    });
    if !ended {
        eprintln!("ai6ctl: could not revoke the token of this command; it ends by itself");
    }
}

/// Renews `token` halfway through what is `left` of it, until it is refused.
async fn renew(client: Client, server: Url, token: String, mut left: f64) {
    /// The part of a renewal's answer this reads.
    #[derive(Deserialize)]
    struct Renewed {
        expires_in: f64,
    }
    loop {
        let wait = Duration::try_from_secs_f64(left / 2.0).unwrap_or_default();
        tokio::time::sleep(wait.max(Duration::from_secs(1))).await;
        let answer = client
            .post(route(&server, "/v1/auth/renew"))
            .bearer_auth(&token)
            .send()
            .await;
        left = match answer {
            Ok(response) if response.status() == StatusCode::UNAUTHORIZED => return,
            Ok(response) if response.status().is_success() => response
                .json::<Renewed>()
                .await
                .map_or(left / 2.0, |renewed| renewed.expires_in),
            _ => left / 2.0,
        };
    }
}

#[cfg(test)]
mod tests {
    use std::sync::{Arc, Mutex};

    use axum::Router;
    use axum::extract::State;
    use axum::http::Uri;
    use axum::response::{IntoResponse, Response};
    use axum::routing::any;
    use serde_json::{Value, json};

    use super::*;

    /// One request the stand-in gateway got.
    #[derive(Debug, Clone, PartialEq)]
    struct Asked {
        path: String,
        authorization: Option<String>,
        cookie: Option<String>,
        body: Value,
    }

    type Seen = Arc<Mutex<Vec<Asked>>>;

    fn line(token: &str) -> String {
        format!("Negotiate {}", STANDARD.encode(token))
    }

    /// Answers as the gateway's route does: `alice` signs in, `first` takes another round that
    /// `second` ends, `coded` needs a code after the ticket, and any other ticket is refused.
    async fn gateway(
        State((seen, lasts)): State<(Seen, f64)>,
        uri: Uri,
        headers: HeaderMap,
        body: String,
    ) -> Response {
        let text = |name| {
            headers
                .get(name)
                .map(|value: &HeaderValue| value.to_str().unwrap().to_owned())
        };
        let asked = Asked {
            path: uri.path().to_owned(),
            authorization: text(AUTHORIZATION),
            cookie: text(COOKIE),
            body: serde_json::from_str(&body).unwrap_or(Value::Null),
        };
        seen.lock().unwrap().push(asked.clone());
        let issued = json!({
            "token_id": "t", "token": "for-one-command", "expires_at": 100.0,
            "expires_in": lasts, "ends_at": null, "idle_ends_at": null,
        });
        let proof = [(WWW_AUTHENTICATE, line("mutual"))];
        let created = (StatusCode::CREATED, proof.clone(), axum::Json(issued));
        match uri.path() {
            "/v1/auth/negotiate" => {
                let sent = asked.authorization.as_deref();
                if sent.is_none() {
                    let ask = [(WWW_AUTHENTICATE, "Negotiate")];
                    (StatusCode::UNAUTHORIZED, ask).into_response()
                } else if sent == Some(&line("alice"))
                    || (sent == Some(&line("second"))
                        && asked.cookie.as_deref() == Some("round=one"))
                {
                    created.into_response()
                } else if sent == Some(&line("first")) {
                    let next = [
                        (WWW_AUTHENTICATE, line("more")),
                        (SET_COOKIE, "round=one; Secure; HttpOnly".to_owned()),
                    ];
                    (StatusCode::UNAUTHORIZED, next).into_response()
                } else if sent == Some(&line("password-next")) {
                    let waits = json!({
                        "pending": "waiting", "methods": ["password"], "expires_in": 300.0
                    });
                    (StatusCode::ACCEPTED, proof, axum::Json(waits)).into_response()
                } else {
                    StatusCode::UNAUTHORIZED.into_response()
                }
            }
            "/v1/auth/logout" => StatusCode::NO_CONTENT.into_response(),
            "/v1/auth/renew" => axum::Json(json!({ "expires_in": 3600.0 })).into_response(),
            _ => StatusCode::NOT_FOUND.into_response(),
        }
    }

    async fn serve(lasts: f64) -> (Url, Seen) {
        let seen = Seen::default();
        let app = Router::new()
            .fallback(any(gateway))
            .with_state((seen.clone(), lasts));
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        (Url::parse(&base).unwrap(), seen)
    }

    /// Tickets of these texts, one a round, and whether the server's proof is any good.
    struct Tickets {
        left: Vec<&'static str>,
        proven: bool,
        closed_with: Vec<String>,
    }

    impl Tickets {
        fn of<const N: usize>(mut left: [&'static str; N]) -> Self {
            left.reverse();
            Self {
                left: left.to_vec(),
                proven: true,
                closed_with: Vec::new(),
            }
        }
    }

    impl Ticket for Tickets {
        fn next(&mut self, _challenges: &[&str]) -> Result<Option<String>, String> {
            Ok(self.left.pop().map(line))
        }

        fn close(&mut self, challenges: &[&str]) -> Result<(), String> {
            self.closed_with = challenges.iter().map(|&one| one.to_owned()).collect();
            self.proven
                .then_some(())
                .ok_or_else(|| "not proven".to_owned())
        }
    }

    fn client() -> Client {
        coqui_syshttp::reqwest::builder()
            .failover(false)
            .build()
            .unwrap()
    }

    fn paths(seen: &Seen) -> Vec<String> {
        let seen = seen.lock().unwrap();
        seen.iter().map(|asked| asked.path.clone()).collect()
    }

    fn revoked(seen: &Seen) -> Vec<Option<String>> {
        let seen = seen.lock().unwrap();
        seen.iter()
            .filter(|asked| asked.path == "/v1/auth/logout")
            .map(|asked| asked.authorization.clone())
            .collect()
    }

    const NEGOTIATE: &str = "/v1/auth/negotiate";

    #[tokio::test]
    async fn a_ticket_gets_a_token_that_is_revoked_when_the_command_ends_or_fails() {
        for outcome in [Ok(()), Err("Run was not found".to_owned())] {
            let (server, seen) = serve(60.0).await;
            let mut ticket = Tickets::of(["alice"]);
            let signed_in = sign_in(&client(), &server, &mut ticket).await.unwrap();
            assert_eq!(signed_in.token(), "for-one-command");
            assert_eq!(ticket.closed_with, [line("mutual")]);
            {
                let seen = seen.lock().unwrap();
                assert_eq!(seen[0].authorization, None, "asked before a ticket is sent");
                assert_eq!(seen[1].authorization, Some(line("alice")));
                assert_eq!(seen[1].body, json!({ "ttl_seconds": 60 }));
            }
            let command = async { outcome.clone() };
            let ended = signed_in.during(command, std::future::pending()).await;
            assert_eq!(ended, Some(outcome));
            assert_eq!(revoked(&seen), [Some("Bearer for-one-command".to_owned())]);
        }
    }

    #[tokio::test]
    async fn an_interrupted_command_has_its_token_revoked_too() {
        let (server, seen) = serve(60.0).await;
        let signed_in = sign_in(&client(), &server, &mut Tickets::of(["alice"]))
            .await
            .unwrap();
        let ended = signed_in.during(std::future::pending(), async {}).await;
        assert_eq!(ended, None);
        assert_eq!(revoked(&seen).len(), 1);
    }

    #[tokio::test]
    async fn a_refused_ticket_is_not_sent_again() {
        let (server, seen) = serve(60.0).await;
        let mut ticket = Tickets::of(["nobody", "alice"]);
        let error = sign_in(&client(), &server, &mut ticket).await.err();
        assert!(error.unwrap().contains("refused this computer's ticket"));
        assert_eq!(paths(&seen), [NEGOTIATE, NEGOTIATE]);
    }

    #[tokio::test]
    async fn a_second_round_brings_the_exchange_s_cookie_back() {
        let (server, seen) = serve(60.0).await;
        let mut ticket = Tickets::of(["first", "second"]);
        let signed_in = sign_in(&client(), &server, &mut ticket).await.unwrap();
        signed_in.end().await;
        let seen = seen.lock().unwrap();
        assert_eq!(seen[1].cookie, None);
        assert_eq!(seen[2].cookie.as_deref(), Some("round=one"));
    }

    #[tokio::test]
    async fn a_server_that_fails_to_prove_itself_gives_no_token() {
        let (server, seen) = serve(60.0).await;
        let mut ticket = Tickets::of(["alice"]);
        ticket.proven = false;
        let error = sign_in(&client(), &server, &mut ticket).await.err();
        assert_eq!(error.as_deref(), Some("not proven"));
        assert_eq!(revoked(&seen).len(), 1);
    }

    #[tokio::test]
    async fn a_next_step_this_command_cannot_take_is_named() {
        let (server, _) = serve(60.0).await;
        let mut ticket = Tickets::of(["password-next"]);
        let error = sign_in(&client(), &server, &mut ticket).await.err();
        assert!(error.unwrap().contains("offers password as the next step"));
    }

    #[tokio::test]
    async fn a_command_that_outlasts_its_token_renews_it() {
        let (server, seen) = serve(0.5).await;
        let signed_in = sign_in(&client(), &server, &mut Tickets::of(["alice"]))
            .await
            .unwrap();
        let renewed = async {
            while !paths(&seen).iter().any(|path| path == "/v1/auth/renew") {
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
            Ok(())
        };
        let ended = tokio::time::timeout(
            Duration::from_secs(20),
            signed_in.during(renewed, std::future::pending()),
        );
        assert_eq!(ended.await, Ok(Some(Ok(()))));
        assert_eq!(paths(&seen).last().unwrap(), "/v1/auth/logout");
    }

    #[tokio::test]
    async fn ntlm_is_never_sent() {
        let (server, seen) = serve(60.0).await;
        for ntlm in ["NTLMSSP\0\u{1}", "`spnego`NTLMSSP\0\u{1}"] {
            let error = sign_in(&client(), &server, &mut Tickets::of([ntlm])).await;
            assert!(error.err().unwrap().contains("NTLM is not sent"));
        }
        assert!(kerberos_alone(&format!("NTLM {}", STANDARD.encode("ticket"))).is_err());
        let seen = seen.lock().unwrap();
        assert!(seen.iter().all(|asked| asked.authorization.is_none()));
    }

    #[test]
    fn a_ticket_is_asked_for_the_host_as_written_or_the_service_named() {
        let server = Url::parse("https://ai6.example:8443").unwrap();
        assert_eq!(service_host(&server, None).unwrap(), "ai6.example");
        let named = service_host(&server, Some("HTTP/front.example"));
        assert_eq!(named.unwrap(), "front.example");
        for bad in [
            "front.example",
            "host/front.example",
            "HTTP/",
            "HTTP/a@REALM",
            "HTTP/a/b",
        ] {
            assert!(service_host(&server, Some(bad)).is_err(), "{bad}");
        }
    }

    #[test]
    fn the_variable_stands_for_the_flag() {
        assert_eq!(asked(false, None), Ok(false));
        assert_eq!(asked(false, Some("")), Ok(false));
        assert_eq!(asked(false, Some("negotiate")), Ok(true));
        assert_eq!(asked(true, Some("password")), Ok(true));
        assert!(asked(false, Some("password")).is_err());
    }
}
