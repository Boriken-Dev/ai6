// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Which Claude account a Claude Code login belongs to: the profile Claude's OAuth API gives the
//! login's own access token. A login file holds only opaque tokens, so this is how a copy a Run
//! wrote back is held to the pool account's.

use std::time::Duration;

use coqui_acp_claude::account_usage::{DEFAULT_ENDPOINT, OAUTH_BETA};
use coqui_acp_claude::accounts::CREDENTIALS_FILE;
use serde::Deserialize;

use crate::directorates::q::logins::{AccountReader, LoginFiles};

/// Where the OAuth API gives the profile of the token it is asked with.
const PROFILE_PATH: &str = "/api/oauth/profile";

/// What one read waits for the API.
const TIMEOUT: Duration = Duration::from_secs(15);

/// The most of the answer that is read; a profile is a few hundred bytes.
const LARGEST_ANSWER: u64 = 256 * 1024;

/// Reads whose Claude account a login is, for a Station's [`LoginDesk`](super::LoginDesk): Claude
/// Code's logins by the OAuth API's profile, any other kind of login unasked (`Ok(None)`).
#[derive(Debug, Clone, Default)]
pub(crate) struct ClaudeAccountReader {
    /// The API's address; Anthropic's when none.
    endpoint: Option<String>,
}

impl ClaudeAccountReader {
    /// A reader that asks `endpoint`, in place of Anthropic's address.
    #[cfg(test)]
    pub(crate) fn at(endpoint: impl Into<String>) -> Self {
        Self {
            endpoint: Some(endpoint.into()),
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
    fn account_of(&self, login: &LoginFiles) -> Result<Option<String>, String> {
        let Some(bytes) = login
            .files()
            .find(|name| name.rsplit('/').next() == Some(CREDENTIALS_FILE))
            .and_then(|name| login.get(name))
        else {
            // Not a Claude Code login: another kind's files name their account.
            return Ok(None);
        };
        let file: CredentialsFile = serde_json::from_slice(bytes)
            .map_err(|_| "the Claude login file is not readable".to_owned())?;
        let token = file
            .oauth
            .and_then(|oauth| oauth.access_token)
            .filter(|token| !token.is_empty())
            .ok_or_else(|| "the Claude login holds no access token".to_owned())?;
        let base = self
            .endpoint
            .as_deref()
            .unwrap_or(DEFAULT_ENDPOINT)
            .trim_end_matches('/');
        let agent = crate::http::agent(
            ureq::config::Config::builder()
                .timeout_global(Some(TIMEOUT))
                .http_status_as_error(false)
                .build(),
        );
        let mut response = agent
            .get(&format!("{base}{PROFILE_PATH}"))
            .header("Authorization", &format!("Bearer {token}"))
            .header("anthropic-beta", OAUTH_BETA)
            .call()
            .map_err(|_| "Claude's profile could not be reached".to_owned())?;
        let status = response.status().as_u16();
        if status != 200 {
            return Err(format!(
                "Claude refused to name the account (status {status})"
            ));
        }
        let text = response
            .body_mut()
            .with_config()
            .limit(LARGEST_ANSWER)
            .read_to_string()
            .map_err(|_| "Claude's profile could not be read".to_owned())?;
        let profile: Profile = serde_json::from_str(&text)
            .map_err(|_| "Claude's profile is not what was expected".to_owned())?;
        profile
            .account
            .and_then(|account| account.uuid)
            .filter(|uuid| !uuid.is_empty())
            .map(Some)
            .ok_or_else(|| "Claude's profile names no account".to_owned())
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
    fn a_refused_or_unreadable_profile_is_an_error_that_names_no_token() {
        let (endpoint, served) = api(vec![
            (401, r#"{"error":"invalid token"}"#),
            (200, r#"{"account":{}}"#),
            (200, "not json"),
        ]);
        let reader = ClaudeAccountReader::at(endpoint);
        for expected in ["status 401", "names no account", "not what was expected"] {
            let error = reader.account_of(&login(TOKEN)).unwrap_err();
            assert!(error.contains(expected), "{error}");
            assert!(!error.contains(TOKEN), "{error}");
        }
        served.join().unwrap();
        // No token, or not JSON: nothing is asked.
        let reader = ClaudeAccountReader::at("http://127.0.0.1:1");
        assert!(reader.account_of(&login("")).is_err());
        let broken = LoginFiles::from_file(CREDENTIALS_FILE, b"not json".to_vec());
        assert!(reader.account_of(&broken).is_err());
    }

    #[test]
    fn a_login_that_is_not_claude_codes_is_not_asked() {
        let codex = LoginFiles::from_file(".codex/auth.json", b"{}".to_vec());
        let reader = ClaudeAccountReader::at("http://127.0.0.1:1");
        assert_eq!(reader.account_of(&codex), Ok(None));
    }
}
