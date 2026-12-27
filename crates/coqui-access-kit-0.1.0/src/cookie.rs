//! Session cookies and browser origin checks.
//!
//! A session cookie carries a token issued by [`crate::session::Sessions`] with `Secure`,
//! `HttpOnly` and (unless partitioned for cross-site framing) `SameSite=Strict`; only
//! [`SessionCookie::over_plain_http`] leaves `Secure` out. [`SessionCookie::read`] returns `None` whenever the cookie appears more than once in a
//! request, because a second value can be planted by a sibling host. [`own_page`] checks that
//! browser requests that change state or open streams come from one of the host's own pages.

use std::time::Duration;

const HOST_PREFIX: &str = "__Host-";
const SECURE_PREFIX: &str = "__Secure-";

fn is_token_byte(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || b"!#$%&'*+-.^_`|~".contains(&byte)
}

/// Builds `Set-Cookie` header values for a session token and reads that cookie back from
/// request headers.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SessionCookie {
    name: String,
    path: String,
    partitioned: bool,
    plain_http: bool,
}

impl SessionCookie {
    /// A session cookie named `name`, which must begin with `"__Host-"` (fixed to `Path=/`)
    /// or `"__Secure-"`.
    ///
    /// # Errors
    ///
    /// Returns a reason when `name` lacks one of those prefixes, has nothing after the prefix,
    /// or contains characters not allowed in an HTTP cookie name.
    pub fn new(name: &str) -> Result<Self, String> {
        let suffix = name
            .strip_prefix(HOST_PREFIX)
            .or_else(|| name.strip_prefix(SECURE_PREFIX))
            .ok_or_else(|| {
                format!("cookie name must start with \"{HOST_PREFIX}\" or \"{SECURE_PREFIX}\"")
            })?;
        if suffix.is_empty() || !name.bytes().all(is_token_byte) {
            return Err("not a valid cookie name".to_owned());
        }
        Ok(Self::named(name, false))
    }

    /// A session cookie for a server a browser reaches over plain HTTP, written without
    /// `Secure` so that the browser keeps it. It stays `HttpOnly` and `SameSite=Strict`.
    ///
    /// **This gives up the transport.** Anybody on the network can read the token and replay
    /// it, and can set or replace the cookie. Use [`SessionCookie::new`] wherever there is
    /// TLS. It takes [`SessionCookie::path`], for a host served under a prefix.
    ///
    /// # A host reached both ways
    ///
    /// Such a host holds two cookies and picks one for each request by whether the browser
    /// sent it over TLS: a believed proxy's word where it gave one (the scheme
    /// `coqui-access-claims` reads as `Caller::scheme`), else the host's own connection. A
    /// proxy that ends TLS and reports no scheme leaves the host writing the cookie without
    /// `Secure`. It sets, reads and clears the cookie picked and never falls back to the
    /// other, and gives [`own_page`] the origin of that transport.
    ///
    /// The two names differ, so what was set over plain HTTP, by the host or by somebody on the
    /// network, is not read as the `Secure` cookie. That keeps the cookies apart, not the
    /// tokens: a token read off the plain network opens its session over TLS too.
    ///
    /// ```
    /// use coqui_access_kit::cookie::SessionCookie;
    ///
    /// # fn main() -> Result<(), String> {
    /// let secure = SessionCookie::new("__Secure-app")?.path("/app")?;
    /// let plain = SessionCookie::over_plain_http("app")?.path("/app")?;
    ///
    /// // `proxy_says_tls` is `None` when no believed proxy reported a scheme.
    /// let pick = |proxy_says_tls: Option<bool>, own_tls: bool| {
    ///     if proxy_says_tls.unwrap_or(own_tls) { &secure } else { &plain }
    /// };
    ///
    /// let set_over_plain: [(&str, &[u8]); 1] = [("cookie", b"app=token")];
    /// assert_eq!(pick(None, false).read(&set_over_plain), Some("token"));
    /// assert_eq!(pick(None, true).read(&set_over_plain), None);
    /// // The proxy's word is the browser's side, whatever the host's own connection is.
    /// assert!(!pick(Some(true), false).is_plain_http());
    /// assert!(pick(Some(false), true).is_plain_http());
    /// # Ok(())
    /// # }
    /// ```
    ///
    /// # Errors
    ///
    /// Returns a reason when `name` begins with `"__Host-"` or `"__Secure-"` in any letter
    /// case (a browser refuses such a cookie without `Secure`), is empty, or contains
    /// characters not allowed in an HTTP cookie name.
    pub fn over_plain_http(name: &str) -> Result<Self, String> {
        let prefixed = [HOST_PREFIX, SECURE_PREFIX].iter().any(|prefix| {
            name.as_bytes()
                .get(..prefix.len())
                .is_some_and(|start| start.eq_ignore_ascii_case(prefix.as_bytes()))
        });
        if prefixed {
            return Err(format!(
                "a cookie without `Secure` cannot be named \"{HOST_PREFIX}\" or \"{SECURE_PREFIX}\""
            ));
        }
        if name.is_empty() || !name.bytes().all(is_token_byte) {
            return Err("not a valid cookie name".to_owned());
        }
        Ok(Self::named(name, true))
    }

    fn named(name: &str, plain_http: bool) -> Self {
        Self {
            name: name.to_owned(),
            path: "/".to_owned(),
            partitioned: false,
            plain_http,
        }
    }

    /// Whether the cookie is written without `Secure`
    /// ([`SessionCookie::over_plain_http`]), for a host to report.
    pub fn is_plain_http(&self) -> bool {
        self.plain_http
    }

    /// Sets the `Path` attribute (not on a `"__Host-"` cookie).
    ///
    /// # Errors
    ///
    /// Returns a reason when called on a `"__Host-"` cookie or when `path` does not start with
    /// `"/"` or contains `";"` or control characters.
    pub fn path(mut self, path: &str) -> Result<Self, String> {
        if self.name.starts_with(HOST_PREFIX) {
            return Err(format!("\"{HOST_PREFIX}\" cookies always use path \"/\""));
        }
        if !path.starts_with('/') || path.bytes().any(|b| b == b';' || b < 0x20 || b == 0x7f) {
            return Err("not a valid cookie path".to_owned());
        }
        self.path = path.to_owned();
        Ok(self)
    }

    /// Marks the cookie `SameSite=None; Partitioned` instead of `SameSite=Strict`, for pages
    /// framed by another site.
    ///
    /// # Errors
    ///
    /// Returns a reason on a cookie made with [`SessionCookie::over_plain_http`]: a browser
    /// takes neither attribute without `Secure`.
    pub fn partitioned(mut self) -> Result<Self, String> {
        if self.plain_http {
            return Err("a partitioned cookie needs `Secure`".to_owned());
        }
        self.partitioned = true;
        Ok(self)
    }

    /// Formats the `Set-Cookie` header value storing `token` for `lasts`.
    pub fn set(&self, token: &str, lasts: Duration) -> String {
        self.format_cookie(token, lasts.as_secs())
    }

    /// Formats the `Set-Cookie` header value clearing this cookie.
    pub fn clear(&self) -> String {
        self.format_cookie("", 0)
    }

    fn format_cookie(&self, value: &str, max_age: u64) -> String {
        let same_site = if self.partitioned {
            "SameSite=None; Partitioned"
        } else {
            "SameSite=Strict"
        };
        let secure = if self.plain_http { "" } else { "; Secure" };
        format!(
            "{name}={value}; Path={path}; HttpOnly{secure}; {same_site}; Max-Age={max_age}",
            name = self.name,
            path = self.path,
        )
    }

    /// Reads this cookie's value from `headers` (`Cookie` names matched without ASCII case),
    /// returning `None` when absent, empty, non-UTF-8, or sent more than once.
    pub fn read<'h>(&self, headers: &[(&str, &'h [u8])]) -> Option<&'h str> {
        let target = self.name.as_bytes();
        let mut found: Option<&'h str> = None;
        let mut seen = false;
        for (header_name, header_value) in headers {
            if !header_name.eq_ignore_ascii_case("cookie") {
                continue;
            }
            for pair in header_value.split(|&byte| byte == b';') {
                let pair = pair.trim_ascii();
                if pair.is_empty() {
                    continue;
                }
                let Some(eq) = pair.iter().position(|&byte| byte == b'=') else {
                    continue;
                };
                if pair[..eq].trim_ascii() != target {
                    continue;
                }
                if seen {
                    return None;
                }
                seen = true;
                let value = pair[eq + 1..].trim_ascii();
                if value.is_empty() {
                    continue;
                }
                found = std::str::from_utf8(value).ok();
            }
        }
        found
    }
}

/// Whether the browser request comes from one of the host's own pages: `Origin` appears
/// exactly once and matches one of `own` (scheme and host compared ASCII case-insensitively),
/// and `Sec-Fetch-Site`, when sent, appears once with value `same-origin`.
///
/// `own` must contain only addresses the host vouches for (its configured address, or one
/// made from `Host` after verifying that name against its own list). An `http://host:port`
/// address is one as any other; a browser sends it no `Sec-Fetch-Site`.
pub fn own_page(headers: &[(&str, &[u8])], own: &[&str]) -> bool {
    let mut origin_header: Option<&[u8]> = None;
    let mut fetch_site_header: Option<&[u8]> = None;
    for (name, value) in headers {
        if name.eq_ignore_ascii_case("origin") {
            if origin_header.is_some() {
                return false;
            }
            origin_header = Some(*value);
        } else if name.eq_ignore_ascii_case("sec-fetch-site") {
            if fetch_site_header.is_some() {
                return false;
            }
            fetch_site_header = Some(*value);
        }
    }

    if let Some(site_bytes) = fetch_site_header {
        let Ok(site) = std::str::from_utf8(site_bytes) else {
            return false;
        };
        if !site.trim().eq_ignore_ascii_case("same-origin") {
            return false;
        }
    }

    let Some(origin_bytes) = origin_header else {
        return false;
    };
    let Ok(origin_text) = std::str::from_utf8(origin_bytes) else {
        return false;
    };
    let Some(presented) = OriginParts::parse(origin_text.trim()) else {
        return false;
    };
    own.iter()
        .filter_map(|allowed| OriginParts::parse(allowed.trim()))
        .any(|allowed| allowed.matches(&presented))
}

#[derive(Debug, Clone, Copy)]
struct OriginParts<'a> {
    scheme: &'a str,
    host: &'a str,
    port: Option<u16>,
}

impl<'a> OriginParts<'a> {
    fn parse(text: &'a str) -> Option<Self> {
        if text.is_empty() || text.eq_ignore_ascii_case("null") {
            return None;
        }
        let (scheme, authority) = text.split_once("://")?;
        let valid_scheme = scheme
            .as_bytes()
            .first()
            .is_some_and(u8::is_ascii_alphabetic)
            && scheme
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'+' | b'-' | b'.'));
        if !valid_scheme || authority.is_empty() {
            return None;
        }
        if authority
            .bytes()
            .any(|b| matches!(b, b'/' | b'?' | b'#' | b'@' | b'\\') || b <= 0x20 || b == 0x7f)
        {
            return None;
        }
        let (host, port) = if authority.starts_with('[') {
            let end = authority.find(']')?;
            let host = &authority[..=end];
            if host.len() <= 2 {
                return None;
            }
            let rest = &authority[end + 1..];
            let port = if rest.is_empty() {
                None
            } else {
                let digits = rest.strip_prefix(':')?;
                if digits.is_empty() || !digits.bytes().all(|b| b.is_ascii_digit()) {
                    return None;
                }
                Some(digits.parse::<u16>().ok()?)
            };
            (host, port)
        } else if let Some((host, digits)) = authority.split_once(':') {
            if host.is_empty() || digits.is_empty() || !digits.bytes().all(|b| b.is_ascii_digit()) {
                return None;
            }
            (host, Some(digits.parse::<u16>().ok()?))
        } else {
            (authority, None)
        };

        let port = match port {
            Some(443) if scheme.eq_ignore_ascii_case("https") => None,
            Some(80) if scheme.eq_ignore_ascii_case("http") => None,
            other => other,
        };
        Some(Self { scheme, host, port })
    }

    fn matches(&self, other: &Self) -> bool {
        self.scheme.eq_ignore_ascii_case(other.scheme)
            && self.host.eq_ignore_ascii_case(other.host)
            && self.port == other.port
    }
}
