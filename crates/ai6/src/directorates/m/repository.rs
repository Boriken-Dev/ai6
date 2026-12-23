//! The address of a repository, as an Operation's record names it, and what may be shown of one:
//! no text made here holds a password or a token.
#![cfg_attr(not(feature = "daemon"), allow(dead_code))]

/// Where a probe reads a remote: an address from the Operation's own record, never one a checkout
/// names. Only `https` and `ssh` addresses are taken; a local path exists only for tests.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Address {
    text: String,
    local: bool,
}

impl Address {
    /// `text` as an address to read: `https://` or `ssh://`, with no space or control character
    /// and not an option. `ext::`, `file::`, a path and an address that begins with `-` are refused.
    ///
    /// # Errors
    ///
    /// Why the address is not one a probe reads.
    pub(crate) fn parse(text: &str) -> Result<Self, String> {
        let text = text.trim();
        if text.starts_with('-') {
            return Err("the repository address is an option, not an address".to_owned());
        }
        if text.chars().any(|c| c.is_control() || c.is_whitespace()) {
            return Err("the repository address has a space or control character".to_owned());
        }
        if !(text.starts_with("https://") || text.starts_with("ssh://")) {
            return Err("only an https or ssh repository address is read".to_owned());
        }
        Ok(Self {
            text: text.to_owned(),
            local: false,
        })
    }

    /// `text` as the `repository` setting of an Operation's record: an address [`Address::parse`]
    /// reads, with no password or token in it; an `ssh` address may name a plain user. The refusal
    /// never repeats `text`, which may hold a secret.
    ///
    /// # Errors
    ///
    /// Why the setting is not accepted.
    pub(crate) fn parse_setting(text: &str) -> Result<Self, String> {
        let address = Self::parse(text)?;
        let rest = address.text.split_once("://").map_or("", |(_, rest)| rest);
        let authority = rest.split(['/', '?', '#']).next().unwrap_or("");
        if let Some((user, _)) = authority.rsplit_once('@') {
            // An ssh address may name its user (`git`), which is no secret; a password, a token
            // in its place and any user of an https address are refused.
            if !(address.text.starts_with("ssh://") && plain_user(user)) {
                return Err(
                    "the repository address carries a password, a token or a user that is not \
                     a plain ssh user name; give the address alone and let the Station's own \
                     credentials sign in"
                        .to_owned(),
                );
            }
        }
        if rest.contains(['?', '#']) {
            return Err(
                "the repository address has a query or fragment; give the address alone".to_owned(),
            );
        }
        Ok(address)
    }

    /// The address as written.
    pub(crate) fn as_str(&self) -> &str {
        &self.text
    }

    /// Whether it is a path on this machine, which only a test names.
    pub(crate) fn is_local(&self) -> bool {
        self.local
    }

    /// A repository on this machine, for tests that stand a remote up on disk.
    #[cfg(test)]
    pub(crate) fn local(path: &std::path::Path) -> Self {
        Self {
            text: path.to_string_lossy().into_owned(),
            local: true,
        }
    }
}

/// `text` with the user name and password of any address in it taken out, so that what a remote
/// said of a failure never carries a credential.
pub(crate) fn redact(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(at) = rest.find("://") {
        let (head, tail) = rest.split_at(at + 3);
        out.push_str(head);
        let end = tail
            .find(|c: char| c.is_whitespace() || c == '\'' || c == '"')
            .unwrap_or(tail.len());
        let authority_end = tail[..end].find('/').unwrap_or(end);
        // The user information ends at the last `@` before the path.
        let skip = tail[..authority_end].rfind('@').map_or(0, |at| at + 1);
        rest = &tail[skip..];
    }
    out.push_str(rest);
    out
}

/// Whether `user` is a plain user name: letters, digits, `.`, `_` and `-`, not starting with `-`.
fn plain_user(user: &str) -> bool {
    !user.is_empty()
        && !user.starts_with('-')
        && user
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-'))
}

/// `url` as an address a person can confirm as the `repository` setting: `user@host:path` becomes
/// `ssh://user@host/path`, an `ssh` address keeps a plain user and loses any password, and any
/// other address loses its user and password.
pub(crate) fn suggestion_of(url: &str) -> String {
    let scp = (!url.contains("://"))
        .then(|| url.split_once(':'))
        .flatten()
        .filter(|(host, _)| !host.contains('/') && !host.is_empty())
        .map(|(host, path)| format!("ssh://{host}/{}", path.trim_start_matches('/')));
    let url = scp.as_deref().unwrap_or(url);
    let Some(rest) = url.strip_prefix("ssh://") else {
        return redact(url);
    };
    let end = rest.find('/').unwrap_or(rest.len());
    let (authority, tail) = rest.split_at(end);
    match authority.rsplit_once('@') {
        Some((user, host)) => {
            let user = user.split(':').next().unwrap_or("");
            if plain_user(user) {
                format!("ssh://{user}@{host}{tail}")
            } else {
                format!("ssh://{host}{tail}")
            }
        }
        None => url.to_owned(),
    }
}

/// `address`, as a remote's address is recorded or shown: with no password or token, and a user
/// only in an `ssh` address, which needs it. A path and the `user@host:path` form hold no secret.
pub(crate) fn without_secret(address: &str) -> String {
    if address.contains("://") {
        suggestion_of(address)
    } else {
        address.to_owned()
    }
}

/// `text`, what was said of a failure at `address`, with the address's password or token taken out
/// wherever it stands (`ssh` says `user:password@host` with no scheme), and that of any other
/// address in it.
pub(crate) fn said_of(address: &str, text: &str) -> String {
    let secret = address.split_once("://").and_then(|(scheme, rest)| {
        let user = rest.split('/').next()?.rsplit_once('@')?.0;
        match user.split_once(':') {
            Some((_, password)) => Some(password),
            // Alone before the host of an `https` address it is a token; of an `ssh` one, a name.
            None => (scheme != "ssh").then_some(user),
        }
    });
    let text = redact(text);
    match secret.filter(|secret| !secret.is_empty()) {
        Some(secret) => text.replace(secret, "(hidden)"),
        None => text,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_repository_setting_takes_no_credential_and_never_repeats_what_it_refuses() {
        for kept in [
            "https://git.example.invalid/team/repo",
            "ssh://git.example.invalid:2222/team/repo.git",
        ] {
            assert_eq!(Address::parse_setting(kept).unwrap().as_str(), kept);
        }
        for kept in [
            "ssh://git@git.example.invalid/team/repo",
            "ssh://deploy.bot_1@git.example.invalid:2222/team/repo",
        ] {
            assert_eq!(Address::parse_setting(kept).unwrap().as_str(), kept);
        }
        for refused in [
            "https://ci:s3cret@git.example.invalid/team/repo",
            "https://s3cret-token@git.example.invalid/team/repo",
            "https://git@git.example.invalid/team/repo",
            "ssh://git:s3cret@git.example.invalid/team/repo",
            "ssh://-oProxyCommand=s3cret@git.example.invalid/team/repo",
            "https://git.example.invalid/team/repo?token=s3cret",
            "git@git.example.invalid:team/repo",
            "/srv/s3cret/repo",
        ] {
            let why = Address::parse_setting(refused).unwrap_err();
            assert!(!why.contains("s3cret") && !why.contains("git@"), "{why}");
        }
    }

    #[test]
    fn only_an_https_or_ssh_address_that_is_not_an_option_is_read() {
        for fine in [
            "https://example.invalid/o/r.git",
            "ssh://git@example.invalid/o/r.git",
        ] {
            assert!(Address::parse(fine).is_ok(), "{fine}");
        }
        for refused in [
            "-x",
            "--upload-pack=touch pwned",
            "ext::sh -c touch% pwned",
            "file::/tmp/x",
            "file:///tmp/x",
            "/tmp/x",
            "git://example.invalid/x.git",
            "http://example.invalid/x.git",
            "https://example.invalid/a b",
            "https://example.invalid/\n--x",
            "",
        ] {
            assert!(Address::parse(refused).is_err(), "{refused:?}");
        }
    }

    #[test]
    fn a_recorded_address_keeps_what_reaches_it_and_no_secret() {
        for (address, recorded) in [
            (
                "https://ci:s3cret@git.example.invalid/x",
                "https://git.example.invalid/x",
            ),
            (
                "https://git.example.invalid/x",
                "https://git.example.invalid/x",
            ),
            (
                "ssh://git:s3cret@git.example.invalid/x",
                "ssh://git@git.example.invalid/x",
            ),
            (
                "git@git.example.invalid:team/x",
                "git@git.example.invalid:team/x",
            ),
            ("/srv/x.git", "/srv/x.git"),
            ("C:\\x.git", "C:\\x.git"),
        ] {
            assert_eq!(without_secret(address), recorded);
        }
    }

    #[test]
    fn what_is_said_of_a_failure_at_an_address_never_holds_its_secret() {
        for (address, said, told) in [
            (
                "ssh://git:s3cret@host/x",
                "git:s3cret@host: Permission denied (publickey).",
                "git:(hidden)@host: Permission denied (publickey).",
            ),
            (
                "https://s3cret@host/x",
                "could not read Password for 'https://s3cret@host': s3cret",
                "could not read Password for 'https://host': (hidden)",
            ),
            (
                "ssh://git@host/x",
                "git@host: Permission denied (publickey).",
                "git@host: Permission denied (publickey).",
            ),
            ("/srv/x.git", "no such repository", "no such repository"),
        ] {
            assert_eq!(said_of(address, said), told);
        }
    }

    #[test]
    fn what_a_remote_says_of_a_failure_holds_no_user_or_password() {
        for (said, kept) in [
            (
                "fatal: unable to access 'https://user:s3cret@host.example/x.git/': nope",
                "'https://host.example/x.git/': nope",
            ),
            (
                "fatal: https://token@host/x and ssh://git:pw@h:22/y",
                "https://host/x and ssh://h:22/y",
            ),
            (
                "no address here, user@host stays",
                "no address here, user@host stays",
            ),
            ("https://host/path@kept", "https://host/path@kept"),
        ] {
            let redacted = redact(said);
            assert!(
                !redacted.contains("s3cret") && !redacted.contains("pw@"),
                "{redacted}"
            );
            assert!(redacted.contains(kept), "{redacted}");
        }
    }
}
