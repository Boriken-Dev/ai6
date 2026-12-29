// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Which Claude account a Claude Code login belongs to: the profile Claude's OAuth API gives the
//! login's own access token. A login file holds only opaque tokens, so this is how a copy a Run
//! wrote back is held to the pool account's.

use std::sync::{PoisonError, RwLock};

use coqui_acp_claude::account_usage::{DEFAULT_ENDPOINT, OAUTH_BETA};
use coqui_acp_claude::accounts::CREDENTIALS_FILE;
use serde::Deserialize;

use crate::bounds::{Limit, Seconds};
use crate::directorates::q::logins::{AccountReader, LoginFiles, ReadFailure};
use crate::station::limits::AccountLimits;

/// Where the OAuth API gives the profile of the token it is asked with.
const PROFILE_PATH: &str = "/api/oauth/profile";

/// `[accounts] login_read_timeout` and `login_read_bytes`: what one read waits for the API, and
/// the most of its answer that is read.
#[derive(Debug, Clone, Copy)]
struct ReadBounds {
    timeout: Seconds,
    bytes: Limit,
}

impl ReadBounds {
    fn of(limits: &AccountLimits) -> Self {
        Self {
            timeout: limits.login_read_timeout,
            bytes: limits.login_read_bytes,
        }
    }
}

/// Reads whose Claude account a login is, for a Station's [`LoginDesk`](super::LoginDesk): Claude
/// Code's logins by the OAuth API's profile, any other kind of login unasked (`Ok(None)`).
#[derive(Debug)]
pub(crate) struct ClaudeAccountReader {
    /// The API's address; Anthropic's when none.
    endpoint: Option<String>,
    bounds: RwLock<ReadBounds>,
}

impl Default for ClaudeAccountReader {
    fn default() -> Self {
        Self {
            endpoint: None,
            bounds: RwLock::new(ReadBounds::of(&AccountLimits::default())),
        }
    }
}

impl ClaudeAccountReader {
    /// A reader that asks `endpoint`, in place of Anthropic's address.
    #[cfg(test)]
    pub(crate) fn at(endpoint: impl Into<String>) -> Self {
        Self {
            endpoint: Some(endpoint.into()),
            ..Self::default()
        }
    }
}

/// The part of Claude's `claudeAiOauth` login this reads.
#[derive(Deserialize)]
struct CredentialsFile {
    #[serde(rename = "claudeAiOauth")]
    oauth: Option<OauthLogin>,
}

#[derive(Deserialize)]
struct OauthLogin {
    #[serde(rename = "accessToken")]
    access_token: Option<String>,
}

/// The part of the profile this reads: who the account is.
#[derive(Deserialize)]
struct Profile {
    account: Option<ProfileAccount>,
}

#[derive(Deserialize)]
struct ProfileAccount {
    uuid: Option<String>,
}

impl AccountReader for ClaudeAccountReader {
    fn set_limits(&self, limits: &AccountLimits) {
        *self.bounds.write().unwrap_or_else(PoisonError::into_inner) = ReadBounds::of(limits);
    }

    fn account_of(&self, login: &LoginFiles) -> Result<Option<String>, ReadFailure> {
        let Some(bytes) = login
            .files()
            .find(|name| name.rsplit('/').next() == Some(CREDENTIALS_FILE))
            .and_then(|name| login.get(name))
        else {
            // Not a Claude Code login: another kind's files name their account.
            return Ok(None);
        };
        let file: CredentialsFile = serde_json::from_slice(bytes).map_err(|_| {
            ReadFailure::Refused("the Claude login file is not readable".to_owned())
        })?;
        let token = file
            .oauth
            .and_then(|oauth| oauth.access_token)
            .filter(|token| !token.is_empty())
            .ok_or_else(|| {
                ReadFailure::Refused("the Claude login holds no access token".to_owned())
            })?;
        let base = self
            .endpoint
            .as_deref()
            .unwrap_or(DEFAULT_ENDPOINT)
            .trim_end_matches('/');
        let bounds = *self.bounds.read().unwrap_or_else(PoisonError::into_inner);
        let agent = crate::http::agent(
            ureq::config::Config::builder()
                .timeout_global(Some(bounds.timeout.0))
                .http_status_as_error(false)
                .build(),
        );
        let mut response = agent
            .get(&format!("{base}{PROFILE_PATH}"))
            .header("Authorization", &format!("Bearer {token}"))
            .header("anthropic-beta", OAUTH_BETA)
            .call()
            .map_err(|_| {
                ReadFailure::Unavailable("Claude's profile could not be reached".to_owned())
            })?;
        let status = response.status().as_u16();
        if status != 200 {
            let why = format!("Claude did not name the account (status {status})");
            // Rate limits and the provider's own failures say nothing about the login.
            return Err(if status == 429 || status >= 500 {
                ReadFailure::Unavailable(why)
            } else {
                ReadFailure::Refused(why)
            });
        }
        let text = response
            .body_mut()
            .with_config()
            .limit(bounds.bytes.get().unwrap_or(u64::MAX))
            .read_to_string()
            .map_err(|_| {
                ReadFailure::Unavailable("Claude's profile could not be read".to_owned())
            })?;
        let profile: Profile = serde_json::from_str(&text).map_err(|_| {
            ReadFailure::Refused("Claude's profile is not what was expected".to_owned())
        })?;
        profile
            .account
            .and_then(|account| account.uuid)
            .filter(|uuid| !uuid.is_empty())
            .map(Some)
            .ok_or_else(|| ReadFailure::Refused("Claude's profile names no account".to_owned()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{BufRead, BufReader, Read, Write};

    const TOKEN: &str = "sk-ant-oat01-NEVER-PRINTED";

    /// A stand-in for the OAuth API: answers each request with `answers[i]` and returns what it
    /// was asked (request line and headers).
    fn api(
        answers: Vec<(u16, &'static str)>,
    ) -> (String, std::thread::JoinHandle<Vec<Vec<String>>>) {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let address = format!("http://{}", listener.local_addr().unwrap());
        let served = std::thread::spawn(move || {
            let mut asked = Vec::new();
            for (status, body) in answers {
                let (stream, _) = listener.accept().unwrap();
                let mut reader = BufReader::new(stream.try_clone().unwrap());
                let mut lines = Vec::new();
                loop {
                    let mut line = String::new();
                    reader.read_line(&mut line).unwrap();
                    let line = line.trim_end().to_owned();
                    if line.is_empty() {
                        break;
                    }
                    lines.push(line);
                }
                let mut stream = stream;
                write!(
                    stream,
                    "HTTP/1.1 {status} X\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                )
                .unwrap();
                let _ = stream.read(&mut [0; 1]);
                asked.push(lines);
            }
            asked
        });
        (address, served)
    }

    fn login(token: &str) -> LoginFiles {
        let file =
            serde_json::json!({"claudeAiOauth": {"accessToken": token, "refreshToken": "r"}});
        LoginFiles::from_file(
            &format!(".claude/{CREDENTIALS_FILE}"),
            file.to_string().into_bytes(),
        )
    }

    #[test]
    fn the_profile_of_a_claude_login_names_its_account_with_the_login_s_own_token() {
        let (endpoint, served) = api(vec![(
            200,
            r#"{"account":{"uuid":"acct-1234","email":"a@b.example"},"organization":{"uuid":"o"}}"#,
        )]);
        let found = ClaudeAccountReader::at(endpoint).account_of(&login(TOKEN));
        assert_eq!(found, Ok(Some("acct-1234".to_owned())));
        let asked = served.join().unwrap();
        assert!(
            asked[0][0].starts_with("GET /api/oauth/profile "),
            "{asked:?}"
        );
        assert!(
            asked[0]
                .iter()
                .any(|line| line.eq_ignore_ascii_case(&format!("authorization: Bearer {TOKEN}"))),
            "the token went as the bearer"
        );
    }

    #[test]
    fn a_profile_the_provider_refuses_is_refused_and_names_no_token() {
        let (endpoint, served) = api(vec![
            (401, r#"{"error":"invalid token"}"#),
            (403, r#"{"error":"no scope"}"#),
            (200, r#"{"account":{}}"#),
            (200, "not json"),
        ]);
        let reader = ClaudeAccountReader::at(endpoint);
        for expected in [
            "status 401",
            "status 403",
            "names no account",
            "not what was expected",
        ] {
            let Err(ReadFailure::Refused(why)) = reader.account_of(&login(TOKEN)) else {
                panic!("{expected}: not refused");
            };
            assert!(why.contains(expected), "{why}");
            assert!(!why.contains(TOKEN), "{why}");
        }
        served.join().unwrap();
        // No token, or not JSON: nothing is asked.
        let reader = ClaudeAccountReader::at("http://127.0.0.1:1");
        assert!(matches!(
            reader.account_of(&login("")),
            Err(ReadFailure::Refused(_))
        ));
        let broken = LoginFiles::from_file(CREDENTIALS_FILE, b"not json".to_vec());
        assert!(matches!(
            reader.account_of(&broken),
            Err(ReadFailure::Refused(_))
        ));
    }

    #[test]
    fn a_profile_that_cannot_answer_now_is_unavailable_not_refused() {
        let (endpoint, served) = api(vec![
            (429, r#"{"error":"slow down"}"#),
            (503, "unavailable"),
            (500, "oops"),
        ]);
        let reader = ClaudeAccountReader::at(endpoint);
        for _ in 0..3 {
            let Err(ReadFailure::Unavailable(why)) = reader.account_of(&login(TOKEN)) else {
                panic!("not unavailable");
            };
            assert!(!why.contains(TOKEN), "{why}");
        }
        served.join().unwrap();
        // Nothing listens: the network failed.
        let unreachable = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let address = format!("http://{}", unreachable.local_addr().unwrap());
        drop(unreachable);
        assert!(matches!(
            ClaudeAccountReader::at(address).account_of(&login(TOKEN)),
            Err(ReadFailure::Unavailable(_))
        ));
    }

    #[test]
    fn a_login_that_is_not_claude_codes_is_not_asked() {
        let codex = LoginFiles::from_file(".codex/auth.json", b"{}".to_vec());
        let reader = ClaudeAccountReader::at("http://127.0.0.1:1");
        assert_eq!(reader.account_of(&codex), Ok(None));
    }

    #[test]
    fn a_read_is_bounded_by_the_accounts_settings() {
        let profile = r#"{"account":{"uuid":"acct-1234"}}"#;
        let (endpoint, served) = api(vec![(200, profile), (200, profile)]);
        let reader = ClaudeAccountReader::at(endpoint);
        let mut limits = AccountLimits {
            login_read_bytes: Limit::at(8),
            ..AccountLimits::default()
        };
        reader.set_limits(&limits);
        assert!(reader.account_of(&login(TOKEN)).is_err(), "past its bytes");
        reader.set_limits(&AccountLimits::default());
        assert_eq!(
            reader.account_of(&login(TOKEN)),
            Ok(Some("acct-1234".to_owned()))
        );
        served.join().unwrap();

        // One that takes the connection and answers nothing.
        let silent = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let reader = ClaudeAccountReader::at(format!("http://{}", silent.local_addr().unwrap()));
        limits.login_read_timeout = Seconds(std::time::Duration::from_millis(200));
        reader.set_limits(&limits);
        let began = std::time::Instant::now();
        assert!(matches!(
            reader.account_of(&login(TOKEN)),
            Err(ReadFailure::Unavailable(_))
        ));
        assert!(began.elapsed() < std::time::Duration::from_secs(10));
    }

    #[test]
    fn the_desk_hands_its_reader_the_settings_in_force() {
        #[derive(Default)]
        struct Told(std::sync::Mutex<Vec<Limit>>);
        impl AccountReader for Told {
            fn account_of(&self, _: &LoginFiles) -> Result<Option<String>, ReadFailure> {
                Ok(None)
            }
            fn set_limits(&self, limits: &AccountLimits) {
                self.0.lock().unwrap().push(limits.login_read_bytes);
            }
        }
        let told = std::sync::Arc::new(Told::default());
        let desk = super::super::LoginDesk::builder()
            .account_reader(told.clone())
            .build();
        let limits = AccountLimits {
            login_read_bytes: Limit::at(9),
            ..AccountLimits::default()
        };
        let _ = desk.reader(&limits);
        assert_eq!(*told.0.lock().unwrap(), [Limit::at(9)]);
    }
}
