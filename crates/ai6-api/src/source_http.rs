//! The HTTP layer the Source providers (GitHub, GitLab, Jira) share.
//!
//! A provider keeps what is the vendor's: its API address, how it authenticates, its status texts and
//! its pagination scheme. It describes the vendor in a [`Vendor`] and builds a [`SourceHttp`] around
//! the agent it made from the system's network; this module sends the request, reads the body as the
//! vendor's JSON into a typed struct, follows RFC 8288 `Link` headers, encodes path segments and
//! records how long a rate-limit refusal asks to wait.

use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use guatiao::Status;
use guatiao::library::ProviderError;
use serde::Serialize;
use serde::de::DeserializeOwned;
use ureq::http::HeaderMap;
use url::{Host, Url};

use crate::source::{SourceBatch, SourceItem};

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

    /// Accepts 2xx, records a 429 wait, or maps any other status through `describe` (default:
    /// `"{vendor} answered status {code}"`).
    ///
    /// # Errors
    ///
    /// Any non-2xx status.
    pub fn check(
        &self,
        response: &Response,
        describe: impl FnOnce(u16, &HeaderMap) -> Option<String>,
    ) -> Result<(), ProviderError> {
        let headers = response.headers();
        match response.status().as_u16() {
            200..=299 => Ok(()),
            429 => {
                let wait = self.rate_limited(headers);
                Err(failure(&format!(
                    "{} rate limit reached; retry after {wait}s",
                    self.vendor.name
                )))
            }
            other => Err(failure(&describe(other, headers).unwrap_or_else(|| {
                format!("{} answered status {other}", self.vendor.name)
            }))),
        }
    }

    /// Runs one poll, turning a recorded 429 refusal into [`SourceBatch::rate_limited`].
    ///
    /// # Errors
    ///
    /// Any error from `run` not caused by a recorded 429 refusal.
    pub fn poll(
        &self,
        run: impl FnOnce() -> Result<SourceBatch, ProviderError>,
    ) -> Result<SourceBatch, ProviderError> {
        self.clear_rate_limit();
        run().or_else(|error| match self.take_rate_limit() {
            None => Err(error),
            Some(wait) => Ok(SourceBatch::rate_limited(wait)),
        })
    }

    /// Reads up to `max_pages` pages following same-origin `Link: rel="next"` headers until
    /// exhausted, quota-limited or `keep_going` returns `false`. Reports whether another page remained.
    ///
    /// # Errors
    ///
    /// Any transport, status or JSON error from reading a page.
    pub fn link_pages<T: DeserializeOwned>(
        &self,
        api: &Url,
        url: &str,
        query: &[(&str, String)],
        max_pages: u64,
        mut get: impl FnMut(&str, &[(&str, String)]) -> Result<Response, ProviderError>,
        mut keep_going: impl FnMut(&[T]) -> bool,
    ) -> Result<(Vec<T>, bool), ProviderError> {
        let mut more = false;
        let (items, _) = paginate(max_pages, (url.to_owned(), true), |(url, first)| {
            let response = get(&url, if first { query } else { &[] })?;
            let next =
                next_link(header(response.headers(), "link")).filter(|n| same_origin(n, api));
            let exhausted = self.quota_exhausted(response.headers());
            let page: Vec<T> = read_json(response)?;
            let go_on = keep_going(&page);
            more = next.is_some();
            Ok((
                page,
                next.filter(|_| go_on && !exhausted).map(|n| (n, false)),
            ))
        })?;
        Ok((items, more))
    }

    /// An unsupported-operation error naming this vendor, what it cannot do and what it can.
    #[must_use]
    pub fn unsupported(&self, what: &str, can: &str) -> ProviderError {
        ProviderError::new(
            Status::GUATIAO_ERR_UNSUPPORTED,
            &format!("{} cannot {what}; it can {can}", self.vendor.name),
        )
    }
}

/// The `ureq` config Source providers share: a global timeout, no redirects, status as response.
#[must_use]
pub fn client_config(timeout: Duration) -> ureq::config::Config {
    ureq::config::Config::builder()
        .timeout_global(Some(timeout))
        .max_redirects(0)
        .http_status_as_error(false)
        .build()
}

/// Parses an API or site root (`https`, or `http` only on loopback), trimming trailing slashes.
///
/// # Errors
///
/// A malformed URL or a non-`https` URL whose host is not loopback, naming `setting`.
pub fn endpoint_url(setting: &str, text: &str) -> Result<Url, String> {
    let url = Url::parse(text.trim_end_matches('/')).map_err(|e| format!("{setting}: {e}"))?;
    let loopback = match url.host() {
        Some(Host::Domain(h)) => h.eq_ignore_ascii_case("localhost"),
        Some(Host::Ipv4(ip)) => ip.is_loopback(),
        Some(Host::Ipv6(ip)) => ip.is_loopback(),
        None => false,
    };
    if url.scheme() != "https" && !(url.scheme() == "http" && loopback) {
        return Err(format!(
            "{setting} must be https (http only on a loopback address)"
        ));
    }
    Ok(url)
}

/// Checks that a configured page is a plain `https` address with a host and no credentials.
///
/// # Errors
///
/// A malformed, non-`https`, hostless or credential-bearing URL.
pub fn https_page(text: &str) -> Result<(), String> {
    let url = Url::parse(text).map_err(|error| error.to_string())?;
    if url.scheme() != "https"
        || !url.has_host()
        || !url.username().is_empty()
        || url.password().is_some()
    {
        return Err("must be an https address without credentials".to_owned());
    }
    Ok(())
}

/// Whether `candidate` parses as a URL on the same origin (scheme, host and port) as `api`.
#[must_use]
pub fn same_origin(candidate: &str, api: &Url) -> bool {
    Url::parse(candidate).is_ok_and(|url| url.origin() == api.origin())
}

/// Reads up to `max_pages` pages starting from `first`, stopping when `read` returns no next
/// cursor. Returns the collected items and whether another page remained.
///
/// # Errors
///
/// Any error returned by `read`.
pub fn paginate<C, T>(
    max_pages: u64,
    first: C,
    mut read: impl FnMut(C) -> Result<(Vec<T>, Option<C>), ProviderError>,
) -> Result<(Vec<T>, bool), ProviderError> {
    let mut items = Vec::new();
    let mut cursor = Some(first);
    for _ in 0..max_pages {
        let Some(current) = cursor.take() else { break };
        let (page, next) = read(current)?;
        items.extend(page);
        cursor = next;
        if cursor.is_none() {
            break;
        }
    }
    Ok((items, cursor.is_some()))
}

/// Reads one settled poll batch: queries from `settle(cursor)` (falling back to `cursor`),
/// retries from `cursor` when a filled margin yields nothing past `cursor`, and advances
/// `cursor` monotonically by `is_after`.
///
/// # Errors
///
/// Any error returned by `fetch`.
pub fn settled_batch(
    cursor: Option<String>,
    settle: impl FnOnce(&str) -> Option<String>,
    is_after: impl Fn(&str, &str) -> bool,
    mut fetch: impl FnMut(Option<&str>) -> Result<(Vec<SourceItem>, bool), ProviderError>,
) -> Result<SourceBatch, ProviderError> {
    let settled = cursor
        .as_deref()
        .map(|c| settle(c).unwrap_or_else(|| c.to_owned()));
    let (mut items, more) = fetch(settled.as_deref())?;
    let past = |i: &SourceItem| cursor.as_deref().is_some_and(|c| is_after(&i.updated, c));
    if more && settled != cursor && !items.iter().any(past) {
        items = fetch(cursor.as_deref())?.0;
    }
    let mut next = cursor;
    for item in &items {
        if next.as_deref().is_none_or(|c| is_after(&item.updated, c)) {
            next = Some(item.updated.clone());
        }
    }
    Ok(SourceBatch {
        items,
        cursor: next,
        retry_after_secs: None,
    })
}

/// An invalid-input provider error (`GUATIAO_ERR_BAD_VALUE`).
#[must_use]
pub fn bad_value(message: &str) -> ProviderError {
    ProviderError::new(Status::GUATIAO_ERR_BAD_VALUE, message)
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
        for default in [7, 60, 300] {
            let http = SourceHttp::new(ureq::agent(), vendor("Vendor", default, None, None));
            assert_eq!(http.rate_limited(&headers(&[])), default);
            assert_eq!(http.take_rate_limit(), Some(default));
            assert_eq!(http.take_rate_limit(), None);
        }
        let http = SourceHttp::new(ureq::agent(), vendor("Vendor", 60, None, None));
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
            vendor(
                "GitHub",
                60,
                Some("x-ratelimit-remaining"),
                Some("x-ratelimit-reset"),
            ),
        );
        let spent = headers(&[("x-ratelimit-remaining", "0"), ("x-ratelimit-reset", "99")]);
        assert!(github.quota_exhausted(&spent));
        assert_eq!(github.quota_reset(&spent), Some("99"));
        assert!(!github.quota_exhausted(&headers(&[("x-ratelimit-remaining", "4")])));
        let none = SourceHttp::new(ureq::agent(), vendor("Jira", 60, None, None));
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

    fn vendor(
        name: &'static str,
        wait: u64,
        rem: Option<&'static str>,
        rst: Option<&'static str>,
    ) -> Vendor {
        Vendor {
            name,
            user_agent: "test",
            default_wait_secs: wait,
            remaining_header: rem,
            reset_header: rst,
        }
    }

    fn resp(status: u16, pairs: &[(&str, &str)], body: &str) -> Response {
        let b = ureq::http::Response::builder().status(status);
        pairs
            .iter()
            .fold(b, |b, (k, v)| b.header(*k, *v))
            .body(ureq::Body::builder().data(body.to_owned()))
            .unwrap()
    }

    #[test]
    fn addresses_origins_and_config() {
        let ok = |u| endpoint_url("site", u).is_ok();
        let u = endpoint_url("api_url", "https://a.com/v4/").unwrap();
        assert_eq!(u.as_str(), "https://a.com/v4");
        assert!(ok("http://127.0.0.1:9") && ok("http://localhost:8/a") && ok("http://[::1]:8"));
        let err = endpoint_url("site", "http://x.com").unwrap_err();
        assert!(err.starts_with("site must be https"), "{err}");
        let bad_err = endpoint_url("api_url", "bad").unwrap_err();
        assert!(bad_err.starts_with("api_url: "), "{bad_err}");
        assert!(https_page("https://x.com/b").is_ok());
        for bad in [
            "http://x.com",
            "https://u:p@x.com",
            "https://u@x.com",
            "bad",
        ] {
            assert!(https_page(bad).is_err(), "{bad}");
        }
        let api = Url::parse("https://a.com:8443/v4").unwrap();
        assert!(same_origin("https://a.com:8443/v4?p=2", &api));
        for bad in [
            "https://b.com:8443/v4",
            "http://a.com:8443/v4",
            "https://a.com/v4",
            "bad",
        ] {
            assert!(!same_origin(bad, &api), "{bad}");
        }
        let t = Duration::from_secs(17);
        let c = client_config(t);
        assert_eq!(c.timeouts().global, Some(t));
        assert_eq!(c.max_redirects(), 0);
        assert!(!c.http_status_as_error());
    }

    #[test]
    fn check_poll_and_errors() {
        let http = SourceHttp::new(ureq::agent(), vendor("Forge", 45, Some("x-rem"), None));
        assert!(http.check(&resp(201, &[], ""), |_, _| None).is_ok());
        let check = |s, h, f: fn(u16, &HeaderMap) -> Option<String>| {
            http.check(&resp(s, h, ""), f)
                .unwrap_err()
                .message
                .to_string()
        };
        let wait_msg = check(429, &[("retry-after", "19")], |_, _| None);
        assert_eq!(wait_msg, "Forge rate limit reached; retry after 19s");
        assert_eq!(http.take_rate_limit(), Some(19));
        let mapped = check(404, &[], |s, _| (s == 404).then(|| "Forge hid it".into()));
        assert_eq!(mapped, "Forge hid it");
        assert_eq!(check(502, &[], |_, _| None), "Forge answered status 502");
        assert_eq!(bad_value("x").status, Status::GUATIAO_ERR_BAD_VALUE);
        let u = http.unsupported("link", "comment");
        assert_eq!(u.status, Status::GUATIAO_ERR_UNSUPPORTED);
        assert_eq!(u.message.to_string(), "Forge cannot link; it can comment");
        let b = http.poll(|| {
            http.check(&resp(429, &[("retry-after", "11")], ""), |_, _| None)?;
            unreachable!()
        });
        assert_eq!(b.unwrap(), SourceBatch::rate_limited(11));
        assert_eq!(
            http.poll(|| Err(failure("x")))
                .unwrap_err()
                .message
                .to_string(),
            "x"
        );
    }

    #[test]
    fn paging_and_settled_batches() {
        let next = |p: u32| Ok((vec![p], (p < 2).then_some(p + 1)));
        assert_eq!(paginate(5, 0, next).unwrap(), (vec![0, 1, 2], false));
        let always = |p: u32| Ok((vec![p], Some(p + 1)));
        assert_eq!(paginate(2, 0, always).unwrap(), (vec![0, 1], true));

        let api = Url::parse("https://a.com").unwrap();
        let http = SourceHttp::new(ureq::agent(), vendor("Forge", 60, Some("x-rem"), None));
        let l1 = r#"<https://a.com/p?page=2>; rel="next""#;
        let l2 = r#"<https://evil.com/p?page=3>; rel="next""#;
        let run = |pages: Vec<Response>, q: &[(&str, String)]| {
            let (mut it, mut lens) = (pages.into_iter(), Vec::new());
            let mut get = |_: &str, q: &[(&str, String)]| {
                lens.push(q.len());
                Ok(it.next().unwrap())
            };
            let r = http.link_pages::<u32>(&api, "https://a.com/p", q, 5, &mut get, |_| true);
            (r.unwrap(), lens)
        };
        let q = [("per_page", "2".into())];
        let ps = vec![
            resp(200, &[("link", l1)], "[1,2]"),
            resp(200, &[("link", l2)], "[3]"),
        ];
        assert_eq!(run(ps, &q), ((vec![1, 2, 3], false), vec![1, 0]));
        let ex = vec![resp(200, &[("link", l1), ("x-rem", "0")], "[1]")];
        assert_eq!(run(ex, &[]).0, (vec![1], true));

        let mk = |u: &str| {
            let j =
                serde_json::json!({"id": u, "title": "", "body": "", "labels": [], "updated": u});
            serde_json::from_value::<SourceItem>(j).unwrap()
        };
        let c = Some("2026-10-04T11:15:00Z".into());
        let settle = |_: &str| Some("2026-10-04T11:14:00Z".into());
        let mut calls = 0;
        let mut fetch = |from: Option<&str>| {
            calls += 1;
            let (u, more) = if from == Some("2026-10-04T11:14:00Z") {
                ("2026-10-04T11:14:30Z", true)
            } else {
                ("2026-10-04T11:15:09Z", false)
            };
            Ok((vec![mk(u)], more))
        };
        let b = settled_batch(c.clone(), settle, |a, b| a > b, &mut fetch).unwrap();
        assert_eq!(
            (calls, b.cursor.as_deref()),
            (2, Some("2026-10-04T11:15:09Z"))
        );
        let mut old = |_: Option<&str>| Ok((vec![mk("2026-10-04T11:14:30Z")], false));
        let kept = settled_batch(c, settle, |a, b| a > b, &mut old).unwrap();
        assert_eq!(kept.cursor.as_deref(), Some("2026-10-04T11:15:00Z"));
    }
}
