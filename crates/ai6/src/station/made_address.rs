//! The address `station:ID`, and the one shape of `ext::` address a Station makes for it.
//!
//! An Operation's `repository` or `checkpoint_remote` may name a Station of the fleet instead of
//! a server: the Station turns the word into a program Git starts for one call (`ext::`), which
//! reaches that Station's node over the link this one holds. Records and reports keep the word;
//! this is the only place that says what it becomes, and the only shape of `ext::` address a
//! provider lets Git follow.

/// What an address begins with when it names a Station.
pub const WORD: &str = "station:";

/// The Station `text` names, when it is exactly `station:ID` with an ID of letters, digits, `.`,
/// `_` and `-` that does not begin with `-` or `.`.
#[must_use]
pub fn station_named(text: &str) -> Option<&str> {
    let id = text.trim().strip_prefix(WORD)?;
    let plain = !id.is_empty()
        && !id.starts_with(['-', '.'])
        && id
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-'));
    plain.then_some(id)
}

/// The name of the bare repository a Station keeps for `operation`, below its kept folder.
///
/// # Errors
///
/// That the Operation's ID is not a name a folder can hold.
pub fn kept_name(operation: &str) -> Result<String, String> {
    let plain = !operation.is_empty()
        && !operation.starts_with(['-', '.'])
        && operation
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-'));
    if plain {
        Ok(format!("{operation}.git"))
    } else {
        Err(format!(
            "Operation {operation:?} has no name a kept repository can have: letters, digits, `.`, `_` and `-`"
        ))
    }
}

/// The address Git is given to reach `endpoint` (`PORT.TOKEN`) of the pipe the Station made, by
/// `program`, the `ai6` that runs. Git splits it at spaces and reads `\` and `%` in it.
#[must_use]
pub fn ext_address(program: &str, endpoint: &str) -> String {
    let mut escaped = String::with_capacity(program.len());
    for c in program.chars() {
        match c {
            // Git for Windows reads no `\` escape, and hands the path to a system that takes a space
            // in it; elsewhere a space is escaped.
            ' ' if !cfg!(windows) => escaped.push_str("\\ "),
            '%' => escaped.push_str("%%"),
            // A Windows path is given with `/`, which it takes, since Git reads `\` as an escape.
            '\\' if cfg!(windows) => escaped.push('/'),
            '\\' => escaped.push_str("\\\\"),
            c => escaped.push(c),
        }
    }
    format!("ext::{escaped} theater git-stream {endpoint} %S")
}

/// Whether `text` is an address [`ext_address`] makes: the `ai6` program by an absolute path, the
/// `theater git-stream` words, a pipe's endpoint and the service. Git is allowed `ext` for no
/// other address.
#[must_use]
pub fn is_made(text: &str) -> bool {
    let Some(rest) = text
        .strip_prefix("ext::")
        .and_then(|r| r.strip_suffix(" %S"))
    else {
        return false;
    };
    let Some((head, endpoint)) = rest.rsplit_once(' ') else {
        return false;
    };
    let Some(program) = head.strip_suffix(" theater git-stream") else {
        return false;
    };
    let Some((port, token)) = endpoint.split_once('.') else {
        return false;
    };
    let endpoint_ok = (1..=5).contains(&port.len())
        && port.bytes().all(|b| b.is_ascii_digit())
        && token.len() == 32
        && token
            .bytes()
            .all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'));
    endpoint_ok && is_program(program)
}

/// Whether `program`, as written into an address, is the `ai6` by an absolute path.
fn is_program(program: &str) -> bool {
    let mut plain = String::with_capacity(program.len());
    let mut chars = program.chars();
    while let Some(c) = chars.next() {
        match (c, chars.clone().next()) {
            ('\\', Some(next)) => {
                plain.push(next);
                chars.next();
            }
            ('%', Some('%')) => {
                plain.push('%');
                chars.next();
            }
            ('%' | '\\', _) => return false,
            (' ', _) if cfg!(windows) => plain.push(' '),
            (' ', _) => return false,
            (c, _) => plain.push(c),
        }
    }
    if plain.chars().any(char::is_control) {
        return false;
    }
    let absolute = plain.starts_with('/')
        || plain.as_bytes().get(..3).is_some_and(|head| {
            head[0].is_ascii_alphabetic() && head[1] == b':' && head[2] == b'/'
        });
    let file = plain.rsplit('/').next().unwrap_or("");
    let stem = file.strip_suffix(".exe").unwrap_or(file);
    absolute && stem == "ai6"
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_station_and_an_id_names_a_station() {
        assert_eq!(station_named("station:station-b"), Some("station-b"));
        assert_eq!(station_named(" station:a.b_c "), Some("a.b_c"));
        for not in [
            "station:",
            "station:-x",
            "station:.x",
            "station:a/b",
            "station:a b",
            "station:a:b",
            "Station:a",
            "https://example.invalid/station:a",
            "origin",
        ] {
            assert_eq!(station_named(not), None, "{not}");
        }
    }

    #[test]
    fn a_kept_repository_is_named_after_its_operation_and_nothing_else() {
        assert_eq!(kept_name("guatiao").unwrap(), "guatiao.git");
        for bad in ["", "..", ".x", "a/b", "a\\b", "-x", "a b"] {
            assert!(kept_name(bad).is_err(), "{bad:?}");
        }
    }

    #[test]
    fn git_is_allowed_ext_for_the_address_a_station_made_and_no_other() {
        let endpoint = format!("4242.{}", "ab".repeat(16));
        for program in [
            "/usr/local/bin/ai6",
            "C:/Program Files/ai6/ai6.exe",
            "/tmp/a 100%/ai6",
        ] {
            let made = ext_address(program, &endpoint);
            assert!(is_made(&made), "{made}");
        }
        for not in [
            "ext::sh -c touch% /tmp/x",
            "ext::/bin/sh theater git-stream 1.abababababababababababababababab %S",
            "ext::ai6 theater git-stream 1.abababababababababababababababab %S",
            "ext::/usr/bin/ai6 theater git-stream 1.abab %S",
            "ext::/usr/bin/ai6 theater git-stream 1.abababababababababababababababab %S extra",
            "ext::/usr/bin/ai6 -c x theater git-stream 1.abababababababababababababababab %S",
            "ext::/usr/bin/ai6 theater git-stream 1.ABABABABABABABABABABABABABABABAB %S",
            "ext::/usr/bin/ai6 theater git-stream 123456.abababababababababababababababab %S",
            "https://example.invalid/r.git",
            "station:a",
        ] {
            assert!(!is_made(not), "{not}");
        }
    }
}
