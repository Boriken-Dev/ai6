//! The HTTP layer the Source providers (GitHub, GitLab, Jira) share.
//!
//! A provider keeps what is the vendor's: its API address, how it authenticates, its status texts and
//! its pagination scheme. It describes the vendor in a [`Vendor`] and builds a [`SourceHttp`] around
//! the agent it made from the system's network; this module sends the request, reads the body as the
//! vendor's JSON into a typed struct, follows RFC 8288 `Link` headers, encodes path segments and
//! records how long a rate-limit refusal asks to wait.

use std::sync::atomic::{AtomicU64, Ordering};

use guatiao::Status;
use guatiao::library::ProviderError;
use serde::Serialize;
use serde::de::DeserializeOwned;
use ureq::http::HeaderMap;

/// A response whose body has not been read.
pub type Response = ureq::http::Response<ureq::Body>;

/// What differs between one vendor's API and another's.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Vendor {
    /// The vendor's name as its messages say it ("GitHub").
    pub name: &'static str,
    /// The `User-Agent` of every request.
    pub user_agent: &'static str,
    /// Seconds a rate-limit refusal that names no `Retry-After` waits; at least 1.
    pub default_wait_secs: u64,
    /// The header holding the requests left in the quota window, when the vendor sends one.
    pub remaining_header: Option<&'static str>,
    /// The header holding when the quota window resets, when the vendor sends one.
    pub reset_header: Option<&'static str>,
}

/// One Source provider's requests: its agent, its vendor table and the wait its last rate-limit
/// refusal asked for.
#[derive(Debug)]
pub struct SourceHttp {
    agent: ureq::Agent,
    vendor: Vendor,
    rate_limited: AtomicU64,
}

impl SourceHttp {
    /// The requests of `vendor` over `agent`, which the provider built from the system's network
    /// with its own timeout and no redirects.
    #[must_use]
    pub fn new(agent: ureq::Agent, vendor: Vendor) -> Self {
        Self {
            agent,
            vendor,
            rate_limited: AtomicU64::new(0),
        }
    }

    /// The vendor table.
    #[must_use]
    pub fn vendor(&self) -> &Vendor {
        &self.vendor
    }

    /// One request answered with whatever status the vendor gave. `query` is appended to `url`,
    /// `headers` carry the credential and the vendor's own headers, and `body` is sent as JSON.
    ///
    /// # Errors
    ///
    /// A malformed address, a body that is not serializable or a request that did not complete.
    pub fn send<B: Serialize + ?Sized>(
        &self,
        method: &str,
        url: &str,
        query: &[(&str, String)],
        headers: &[(&str, String)],
        body: Option<&B>,
    ) -> Result<Response, ProviderError> {
        let mut url = url::Url::parse(url).map_err(|e| failure(&format!("bad address: {e}")))?;
        for (key, value) in query {
            url.query_pairs_mut().append_pair(key, value);
        }
        let mut request = ureq::http::Request::builder()
            .method(method)
            .uri(url.as_str())
            .header("User-Agent", self.vendor.user_agent);
        for (name, value) in headers {
            request = request.header(*name, value);
        }
        let bytes = match body {
            Some(body) => {
                request = request.header("Content-Type", "application/json");
                serde_json::to_vec(body).map_err(|e| failure(&e.to_string()))?
            }
            None => Vec::new(),
        };
        let request = request
            .body(bytes)
            .map_err(|e| failure(&format!("bad request: {e}")))?;
        self.agent
            .run(request)
            .map_err(|e| failure(&format!("request failed: {e}")))
    }

    /// Records a rate-limit refusal (status 429) and returns the seconds it asks to wait: its
    /// `Retry-After`, or the vendor table's default.
    pub fn rate_limited(&self, headers: &HeaderMap) -> u64 {
        let wait = retry_wait(headers, self.vendor.default_wait_secs);
        self.rate_limited.store(wait, Ordering::Relaxed);
        wait
    }

    /// Forgets the wait a refusal asked for.
    pub fn clear_rate_limit(&self) {
        self.rate_limited.store(0, Ordering::Relaxed);
    }

    /// The wait the last refusal asked for, forgetting it; `None` when none did.
    pub fn take_rate_limit(&self) -> Option<u64> {
        match self.rate_limited.swap(0, Ordering::Relaxed) {
            0 => None,
            wait => Some(wait),
        }
    }

    /// Whether the response says no request is left in the quota window.
    #[must_use]
    pub fn quota_exhausted(&self, headers: &HeaderMap) -> bool {
        self.vendor
            .remaining_header
            .and_then(|name| header(headers, name))
            == Some("0")
    }

    /// When the quota window resets, as the vendor spells it.
    #[must_use]
    pub fn quota_reset<'a>(&self, headers: &'a HeaderMap) -> Option<&'a str> {
        self.vendor
            .reset_header
            .and_then(|name| header(headers, name))
    }
}

/// The seconds a rate-limit refusal asks to wait: its `Retry-After` when that is a number of
/// seconds, otherwise `default_secs`; never less than 1.
#[must_use]
pub fn retry_wait(headers: &HeaderMap, default_secs: u64) -> u64 {
    header(headers, "retry-after")
        .and_then(|value| value.trim().parse::<u64>().ok())
        .unwrap_or(default_secs)
        .max(1)
}

/// A header's text, `None` when it is absent or not text.
#[must_use]
pub fn header<'a>(headers: &'a HeaderMap, name: &str) -> Option<&'a str> {
    headers.get(name).and_then(|value| value.to_str().ok())
}

/// The error a provider answers with for a message of its own.
#[must_use]
pub fn failure(message: &str) -> ProviderError {
    ProviderError::new(Status::GUATIAO_ERR_INTERNAL, message)
}

/// The response body read as the vendor's JSON into `T`.
///
/// # Errors
///
/// A body that is not `T`.
pub fn read_json<T: DeserializeOwned>(mut response: Response) -> Result<T, ProviderError> {
    response
        .body_mut()
        .read_json()
        .map_err(|e| failure(&format!("unreadable response: {e}")))
}

/// Percent-encodes one path segment; a `/` becomes `%2F`.
#[must_use]
pub fn encode_segment(text: &str) -> String {
    let mut out = String::new();
    for byte in text.bytes() {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.' | b'~') {
            out.push(byte as char);
        } else {
            out.push_str(&format!("%{byte:02X}"));
        }
    }
    out
}

/// The target of the first link of an RFC 8288 `Link` header whose `rel` names `next`.
///
/// A target may hold a comma, a parameter's quoted value may hold commas and semicolons, a `rel` may
/// list several relation types (`rel="prev next"`) and be quoted or a bare token, and its name is
/// compared without regard to case.
#[must_use]
pub fn next_link(header: Option<&str>) -> Option<String> {
    let mut rest = header?;
    loop {
        rest = rest.trim_start_matches(|c: char| c == ',' || c.is_whitespace());
        let (target, mut tail) = rest.strip_prefix('<')?.split_once('>')?;
        let mut is_next = false;
        while let Some(params) = tail.trim_start().strip_prefix(';') {
            let params = params.trim_start();
            let end = params.find([';', ',', '=']).unwrap_or(params.len());
            let name = params[..end].trim();
            tail = &params[end..];
            let mut value = "";
            if let Some(after) = tail.strip_prefix('=') {
                let after = after.trim_start();
                if let Some(quoted) = after.strip_prefix('"') {
                    let mut escaped = false;
                    let mut close = quoted.len();
                    for (at, c) in quoted.char_indices() {
                        if escaped {
                            escaped = false;
                        } else if c == '\\' {
                            escaped = true;
                        } else if c == '"' {
                            close = at;
                            break;
                        }
                    }
                    value = &quoted[..close];
                    tail = quoted.get(close + 1..).unwrap_or("");
                } else {
                    let end = after.find([';', ',']).unwrap_or(after.len());
                    value = after[..end].trim();
                    tail = &after[end..];
                }
            }
            if name.eq_ignore_ascii_case("rel")
                && value
                    .split_ascii_whitespace()
                    .any(|relation| relation.eq_ignore_ascii_case("next"))
            {
                is_next = true;
            }
        }
        if is_next {
            return Some(target.trim().to_owned());
        }
        rest = tail;
        if rest.trim().is_empty() {
            return None;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn headers(pairs: &[(&str, &str)]) -> HeaderMap {
        let mut map = HeaderMap::new();
        for (name, value) in pairs {
            map.insert(
                ureq::http::HeaderName::from_bytes(name.as_bytes()).unwrap(),
                ureq::http::HeaderValue::from_str(value).unwrap(),
            );
        }
        map
    }

    #[test]
    fn a_429_without_retry_after_waits_the_default_the_provider_configured() {
        let table = |default_wait_secs| Vendor {
            name: "Vendor",
            user_agent: "test",
            default_wait_secs,
            remaining_header: None,
            reset_header: None,
        };
        for default in [7, 60, 300] {
            let http = SourceHttp::new(ureq::agent(), table(default));
            assert_eq!(http.rate_limited(&headers(&[])), default);
            assert_eq!(http.take_rate_limit(), Some(default));
            assert_eq!(http.take_rate_limit(), None);
        }
        let http = SourceHttp::new(ureq::agent(), table(60));
        assert_eq!(http.rate_limited(&headers(&[("retry-after", "12")])), 12);
        assert_eq!(http.rate_limited(&headers(&[("retry-after", "0")])), 1);
        // A date is not a number of seconds: the default stands.
        let date = headers(&[("retry-after", "Wed, 21 Oct 2026 07:28:00 GMT")]);
        assert_eq!(http.rate_limited(&date), 60);
        http.clear_rate_limit();
        assert_eq!(http.take_rate_limit(), None);
    }

    #[test]
    fn the_quota_headers_are_the_vendors_own() {
        let github = SourceHttp::new(
            ureq::agent(),
            Vendor {
                name: "GitHub",
                user_agent: "test",
                default_wait_secs: 60,
                remaining_header: Some("x-ratelimit-remaining"),
                reset_header: Some("x-ratelimit-reset"),
            },
        );
        let spent = headers(&[("x-ratelimit-remaining", "0"), ("x-ratelimit-reset", "99")]);
        assert!(github.quota_exhausted(&spent));
        assert_eq!(github.quota_reset(&spent), Some("99"));
        assert!(!github.quota_exhausted(&headers(&[("x-ratelimit-remaining", "4")])));
        let none = SourceHttp::new(
            ureq::agent(),
            Vendor {
                name: "Jira",
                user_agent: "test",
                default_wait_secs: 60,
                remaining_header: None,
                reset_header: None,
            },
        );
        assert!(!none.quota_exhausted(&spent));
        assert_eq!(none.quota_reset(&spent), None);
    }

    #[test]
    fn next_link_follows_an_rfc_8288_header_with_two_relations_next_not_first() {
        let header = concat!(
            r#"<https://h/x?page=1>; rel="first"; title="a, b; c", "#,
            r#"<https://h/x?page=3&q=a,b>; type="text/html"; rel="prev next", "#,
            r#"<https://h/x?page=9>; rel="last""#,
        );
        assert_eq!(
            next_link(Some(header)).as_deref(),
            Some("https://h/x?page=3&q=a,b")
        );
    }

    #[test]
    fn next_link_reads_bare_and_mixed_case_relations_and_ignores_the_rest() {
        assert_eq!(
            next_link(Some("<https://h/n>; REL=next")).as_deref(),
            Some("https://h/n")
        );
        assert_eq!(
            next_link(Some(
                r#"<https://h/p>; rel="prev",<https://h/n>;rel="next""#
            ))
            .as_deref(),
            Some("https://h/n")
        );
        assert_eq!(next_link(Some(r#"<https://h/x>; rel="last""#)), None);
        assert_eq!(next_link(Some(r#"<https://h/x>; title="next""#)), None);
        assert_eq!(next_link(Some("")), None);
        assert_eq!(next_link(Some("not a link")), None);
        assert_eq!(next_link(None), None);
    }

    #[test]
    fn a_path_segment_is_percent_encoded() {
        assert_eq!(encode_segment("g/sub p"), "g%2Fsub%20p");
        assert_eq!(encode_segment("a-b_c.d~e"), "a-b_c.d~e");
    }
}
