//! Session cookies and browser origin checks.
//!
//! A session cookie carries a token issued by [`crate::session::Sessions`] with `Secure`,
//! `HttpOnly` and (unless partitioned for cross-site framing) `SameSite=Strict`.
//! [`SessionCookie::read`] returns `None` whenever the cookie appears more than once in a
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
        Ok(Self {
            name: name.to_owned(),
            path: "/".to_owned(),
            partitioned: false,
        })
    }

    /// Sets the `Path` attribute (`"__Secure-"` cookies only).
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
    #[must_use]
    pub fn partitioned(mut self) -> Self {
        self.partitioned = true;
        self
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
        format!(
            "{name}={value}; Path={path}; HttpOnly; Secure; {same_site}; Max-Age={max_age}",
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
/// made from `Host` after verifying that name against its own list).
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
