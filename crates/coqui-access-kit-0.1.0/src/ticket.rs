//! Signed tickets: a text a URL carries for a short while, checked by its signature alone.
//!
//! A player or a device that can present no header is given an address with a ticket in it. Nothing
//! is kept to check one: whoever holds the key reads who it was issued to and until when, in any
//! process and after a restart. What it opens is its *scope*, which the text does not say and the
//! check is given, so a ticket for one thing never opens another.
//!
//! The text is base64url without padding of a version byte (1), the end (`i64`, big-endian, in
//! milliseconds since the Unix epoch), 16 random bytes naming the ticket, the holder's text and the
//! [`mac`](crate::secret::mac) of all of it and the scope. It is signed, not sealed: whoever sees it
//! reads the holder.

use core::fmt;

use data_encoding::BASE64URL_NOPAD;
use zeroize::Zeroizing;

use crate::secret;

/// The fewest bytes a signing key may have.
pub const LEAST_KEY_BYTES: usize = 32;

/// The most bytes a holder's text may have.
pub const MOST_HOLDER_BYTES: usize = 512;

const VERSION: u8 = 1;
const NAME_BYTES: usize = 16;
const HEAD: usize = 1 + 8 + NAME_BYTES;
/// Characters of the longest ticket: more is refused before it is decoded.
const MOST_CHARS: usize = (HEAD + MOST_HOLDER_BYTES + secret::MAC_BYTES).div_ceil(3) * 4;

/// Why tickets cannot be signed, or one could not be issued. Never holds a key.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum TicketError {
    /// No key was given.
    NoKey,
    /// A key given is shorter than `least` bytes.
    WeakKey {
        /// The fewest bytes a key may have.
        least: usize,
    },
    /// The holder's text is longer than `most` bytes.
    LongHolder {
        /// The most bytes it may have.
        most: usize,
    },
    /// The operating system's random source is unavailable.
    NoRandom,
}

impl fmt::Display for TicketError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NoKey => formatter.write_str("no key signs tickets"),
            Self::WeakKey { least } => {
                write!(formatter, "a signing key holds fewer than {least} bytes")
            }
            Self::LongHolder { most } => {
                write!(formatter, "a ticket's holder takes more than {most} bytes")
            }
            Self::NoRandom => formatter.write_str("system random source is unavailable"),
        }
    }
}

impl core::error::Error for TicketError {}

/// A ticket that was checked, or one just issued.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct Ticket {
    /// Who holds it, in the words the host issued it with: a session's id, a key's.
    ///
    /// A host with more than one kind of holder puts the kind first (`s:` and `k:`), so a key's id is
    /// never taken for a session's.
    ///
    /// Ask whether that still stands: a ticket ends with its holder only where the host does.
    pub holder: String,
    /// Its name, 32 lowercase hexadecimal characters: what a host records to revoke it.
    pub name: String,
    /// When it ends, in milliseconds since the Unix epoch: how long a revocation is kept.
    pub until_ms: i64,
}

/// The keys that sign tickets for one purpose: the first signs, every one checks, so a key can be
/// changed by putting the new one first and keeping the old one until its last ticket has ended.
///
/// `Debug` shows how many keys it holds, never one of them.
pub struct Tickets {
    domain: String,
    keys: Vec<Zeroizing<Vec<u8>>>,
}

impl fmt::Debug for Tickets {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("Tickets")
            .field("domain", &self.domain)
            .field("keys", &self.keys.len())
            .finish()
    }
}

impl Tickets {
    /// Tickets of `domain` (`"host/stream"`) under `keys`, which the host makes and keeps. Tickets
    /// of another domain do not open here, whatever the key: give each purpose its own.
    ///
    /// # Errors
    ///
    /// [`TicketError::NoKey`] without one, and [`TicketError::WeakKey`] when one is shorter than
    /// [`LEAST_KEY_BYTES`].
    pub fn new(domain: impl Into<String>, keys: &[&[u8]]) -> Result<Self, TicketError> {
        if keys.is_empty() {
            return Err(TicketError::NoKey);
        }
        if keys.iter().any(|key| key.len() < LEAST_KEY_BYTES) {
            return Err(TicketError::WeakKey {
                least: LEAST_KEY_BYTES,
            });
        }
        Ok(Self {
            domain: domain.into(),
            keys: keys
                .iter()
                .map(|key| Zeroizing::new(key.to_vec()))
                .collect(),
        })
    }

    /// A ticket that opens `scope` for `holder` until `until_ms`, as its text and what a check of
    /// it will answer. How long one may last is the host's to say.
    ///
    /// # Errors
    ///
    /// [`TicketError::LongHolder`], and [`TicketError::NoRandom`].
    pub fn issue(
        &self,
        holder: &str,
        scope: &str,
        until_ms: i64,
    ) -> Result<(String, Ticket), TicketError> {
        if holder.len() > MOST_HOLDER_BYTES {
            return Err(TicketError::LongHolder {
                most: MOST_HOLDER_BYTES,
            });
        }
        let mut name = [0u8; NAME_BYTES];
        getrandom::fill(&mut name).map_err(|_| TicketError::NoRandom)?;
        let mut wire = Vec::with_capacity(HEAD + holder.len() + secret::MAC_BYTES);
        wire.push(VERSION);
        wire.extend_from_slice(&until_ms.to_be_bytes());
        wire.extend_from_slice(&name);
        wire.extend_from_slice(holder.as_bytes());
        let key = self.keys.first().ok_or(TicketError::NoKey)?;
        let signature = secret::mac(key, &self.domain, &[&wire, scope.as_bytes()]);
        wire.extend_from_slice(&signature);
        let ticket = Ticket {
            holder: holder.to_owned(),
            name: named(&name),
            until_ms,
        };
        Ok((BASE64URL_NOPAD.encode(&wire), ticket))
    }

    /// The ticket `text` is, where it was signed here for `scope` and has not ended at `now_ms`.
    ///
    /// `None` does not say why, on purpose: whoever tries one learns nothing about it.
    ///
    /// A host that revokes tickets then looks for its [`name`](Ticket::name) among those it revoked,
    /// and one whose holders come and go asks whether the [`holder`](Ticket::holder) still stands.
    pub fn open(&self, text: &str, scope: &str, now_ms: i64) -> Option<Ticket> {
        if text.len() > MOST_CHARS {
            return None;
        }
        let wire = BASE64URL_NOPAD.decode(text.as_bytes()).ok()?;
        let (body, given) = wire.split_at_checked(wire.len().checked_sub(secret::MAC_BYTES)?)?;
        if *body.first()? != VERSION {
            return None;
        }
        let parts: [&[u8]; 2] = [body, scope.as_bytes()];
        let signed =
            |key: &Zeroizing<Vec<u8>>| secret::verify_mac(key, &self.domain, &parts, given);
        if !self.keys.iter().any(signed) {
            return None;
        }
        let until_ms = i64::from_be_bytes(body.get(1..9)?.try_into().ok()?);
        if until_ms <= now_ms {
            return None;
        }
        Some(Ticket {
            holder: core::str::from_utf8(body.get(HEAD..)?).ok()?.to_owned(),
            name: named(body.get(9..HEAD)?),
            until_ms,
        })
    }
}

fn named(name: &[u8]) -> String {
    data_encoding::HEXLOWER.encode(name)
}

#[cfg(test)]
mod tests {
    use super::*;

    const OLD: [u8; 32] = [1; 32];
    const NEW: [u8; 32] = [2; 32];
    const NOW: i64 = 1_800_000_000_000;

    fn tickets(keys: &[&[u8]]) -> Tickets {
        Tickets::new("host/stream", keys).unwrap()
    }

    #[test]
    fn a_ticket_opens_what_it_was_issued_for_until_it_ends() {
        let tickets = tickets(&[&NEW]);
        let (text, issued) = tickets.issue("s:one", "channel:7", NOW + 1_000).unwrap();
        assert_eq!(tickets.open(&text, "channel:7", NOW), Some(issued.clone()));
        assert_eq!(
            (issued.holder.as_str(), issued.until_ms),
            ("s:one", NOW + 1_000)
        );
        assert_eq!(issued.name.len(), 32);
        assert_eq!(tickets.open(&text, "channel:8", NOW), None);
        assert_eq!(tickets.open(&text, "channel:7", NOW + 1_000), None);
        // Two for one holder and one scope are two: each is revoked by itself.
        let (again, other) = tickets.issue("s:one", "channel:7", NOW + 1_000).unwrap();
        assert!(again != text && other.name != issued.name);
    }

    #[test]
    fn another_domain_or_another_key_opens_nothing() {
        let (text, _) = tickets(&[&NEW]).issue("s:one", "", NOW + 1).unwrap();
        let sign_in = Tickets::new("host/sign-in", &[&NEW]).unwrap();
        assert_eq!(sign_in.open(&text, "", NOW), None);
        assert_eq!(tickets(&[&OLD]).open(&text, "", NOW), None);
    }

    #[test]
    fn a_key_that_was_changed_still_opens_and_no_longer_signs() {
        let (text, _) = tickets(&[&OLD]).issue("k:a", "all", NOW + 1).unwrap();
        let both = tickets(&[&NEW, &OLD]);
        assert!(both.open(&text, "all", NOW).is_some());
        let (since, _) = both.issue("k:a", "all", NOW + 1).unwrap();
        assert!(tickets(&[&NEW]).open(&since, "all", NOW).is_some());
        assert_eq!(tickets(&[&OLD]).open(&since, "all", NOW), None);
    }

    #[test]
    fn no_byte_of_a_ticket_can_be_changed_and_no_text_breaks_the_check() {
        let tickets = tickets(&[&NEW]);
        let (text, _) = tickets.issue("s:\u{e9}", "a", NOW + 1).unwrap();
        let wire = BASE64URL_NOPAD.decode(text.as_bytes()).unwrap();
        for at in 0..wire.len() {
            let mut bent = wire.clone();
            bent[at] ^= 1;
            assert_eq!(
                tickets.open(&BASE64URL_NOPAD.encode(&bent), "a", NOW),
                None,
                "{at}"
            );
            let cut = BASE64URL_NOPAD.encode(&wire[..at]);
            assert_eq!(tickets.open(&cut, "a", NOW), None, "{at}");
        }
        for text in [
            "",
            "=",
            "\u{e9}",
            &"A".repeat(MOST_CHARS),
            &"A".repeat(1 << 20),
        ] {
            assert_eq!(tickets.open(text, "a", NOW), None);
        }
        // What a holder's text ends with is not what the scope begins with.
        let (text, _) = tickets.issue("ab", "c", NOW + 1).unwrap();
        assert_eq!(tickets.open(&text, "bc", NOW), None);
    }

    #[test]
    fn a_key_too_short_none_and_a_holder_too_long_are_refused() {
        let made = |keys: &[&[u8]]| Tickets::new("host", keys).map(|_| ());
        assert_eq!(made(&[]), Err(TicketError::NoKey));
        let weak = TicketError::WeakKey {
            least: LEAST_KEY_BYTES,
        };
        assert_eq!(made(&[&NEW, &[0; 31]]), Err(weak));
        let tickets = tickets(&[&NEW]);
        let longest = "h".repeat(MOST_HOLDER_BYTES);
        let (text, _) = tickets.issue(&longest, "a", NOW + 1).unwrap();
        assert!(text.len() <= MOST_CHARS && tickets.open(&text, "a", NOW).is_some());
        let most = MOST_HOLDER_BYTES;
        assert_eq!(
            tickets.issue(&format!("{longest}h"), "a", NOW + 1),
            Err(TicketError::LongHolder { most })
        );
    }

    #[test]
    fn debug_shows_no_key() {
        let shown = format!("{:?}", tickets(&[&NEW, &OLD]));
        assert_eq!(shown, "Tickets { domain: \"host/stream\", keys: 2 }");
    }
}
