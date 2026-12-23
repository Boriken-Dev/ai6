//! Secrets kept sealed: a record's secret fields encrypted under a key the host holds, so the
//! store keeps none in the clear.
//!
//! AES-256-GCM (RustCrypto `aes-gcm`) under a key derived with HKDF-SHA256 from each key the
//! host gives, a fresh 12-byte random nonce per seal, and the record's place (kind, key and
//! part) as the associated data: a sealed secret moved to another record, kind or field does
//! not open. The text is [`PREFIX`] then the nonce, the cipher text and the tag in base64url.

use core::fmt;
use std::borrow::Cow;

use aes_gcm::aead::Aead;
use aes_gcm::aead::Payload;
use aes_gcm::{Aes256Gcm, KeyInit, Nonce};
use data_encoding::BASE64URL_NOPAD;
use hkdf::Hkdf;
use sha2::Sha256;
use zeroize::{Zeroize, Zeroizing};

use crate::table::Keyed;

/// What a sealed text starts with: the scheme and its version, so another can follow.
pub const PREFIX: &str = "aes256gcm1:";

/// The fewest bytes a key may have.
pub const LEAST_KEY_BYTES: usize = 32;

/// The salt of the derivation when the host names no domain of its own.
const SALT: &[u8] = b"coqui-access-kit seal";

/// The nonce's length, in bytes.
const NONCE_BYTES: usize = 12;

/// The tag's length, in bytes.
const TAG_BYTES: usize = 16;

/// Why a secret could not be sealed or opened. Never holds a secret or a key.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum SealError {
    /// The sealer holds no key: nothing is sealed and nothing opens.
    NoKey,
    /// A key given is shorter than `least` bytes.
    WeakKey {
        /// The fewest bytes a key may have.
        least: usize,
    },
    /// The text is not sealed, was sealed under no key the sealer holds, or for another place.
    Unreadable,
    /// The place holds a NUL, or the system could not make a nonce or seal.
    Failed,
}

impl fmt::Display for SealError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NoKey => formatter.write_str("no key seals secrets"),
            Self::WeakKey { least } => {
                write!(formatter, "a sealing key holds fewer than {least} bytes")
            }
            Self::Unreadable => formatter.write_str("a sealed secret does not open"),
            Self::Failed => formatter.write_str("a secret could not be sealed"),
        }
    }
}

impl core::error::Error for SealError {}

/// One key as the cipher holds it; the derived bytes are zeroed once it is made, and the
/// cipher zeroes its own on drop.
struct SealKey {
    cipher: Aes256Gcm,
}

/// The keys that seal and open secrets: the first seals, every one opens, so a key can be
/// changed by putting the new one first and keeping the old one until every record was
/// written again.
///
/// `Debug` shows how many keys it holds, never one of them.
pub struct Sealer {
    /// The keys as given, kept to derive again under another domain; zeroed on drop.
    given: Vec<Zeroizing<Vec<u8>>>,
    keys: Vec<SealKey>,
}

impl fmt::Debug for Sealer {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("Sealer")
            .field("keys", &self.keys.len())
            .finish_non_exhaustive()
    }
}

fn derive(given: &[u8], salt: &[u8]) -> Result<SealKey, SealError> {
    let mut derived = Zeroizing::new([0u8; 32]);
    Hkdf::<Sha256>::new(Some(salt), given)
        .expand(b"aes-256-gcm", derived.as_mut_slice())
        .map_err(|_| SealError::Failed)?;
    let cipher = Aes256Gcm::new_from_slice(derived.as_slice()).map_err(|_| SealError::Failed)?;
    derived.zeroize();
    Ok(SealKey { cipher })
}

impl Sealer {
    /// A sealer over `keys`, the first sealing, each derived under the kit's own salt. No key
    /// is a sealer that seals nothing and opens nothing ([`SealError::NoKey`]): a table sealed
    /// with it refuses its reads and writes rather than keep a secret in the clear.
    ///
    /// # Errors
    ///
    /// [`SealError::WeakKey`] when a key is shorter than [`LEAST_KEY_BYTES`].
    pub fn new(keys: &[&[u8]]) -> Result<Self, SealError> {
        if keys.iter().any(|key| key.len() < LEAST_KEY_BYTES) {
            return Err(SealError::WeakKey {
                least: LEAST_KEY_BYTES,
            });
        }
        let given: Vec<_> = keys
            .iter()
            .map(|key| Zeroizing::new(key.to_vec()))
            .collect();
        let keys = given
            .iter()
            .map(|key| derive(key, SALT))
            .collect::<Result<_, _>>()?;
        Ok(Self { given, keys })
    }

    /// The same keys derived under `domain` as well as the kit's salt, so two hosts given one
    /// key do not open each other's secrets.
    #[must_use]
    pub fn derived_as(self, domain: &str) -> Self {
        let mut salt = SALT.to_vec();
        salt.push(0);
        salt.extend_from_slice(domain.as_bytes());
        let keys = self
            .given
            .iter()
            .filter_map(|key| derive(key, &salt).ok())
            .collect();
        Self {
            given: self.given,
            keys,
        }
    }

    /// Whether it holds a key to seal with.
    pub fn is_ready(&self) -> bool {
        !self.keys.is_empty()
    }

    /// `plain` sealed for `context`, under the first key.
    ///
    /// # Errors
    ///
    /// [`SealError::NoKey`] without a key, [`SealError::Failed`] when the system has no random
    /// source.
    pub fn seal(&self, context: &str, plain: &str) -> Result<String, SealError> {
        let key = self.keys.first().ok_or(SealError::NoKey)?;
        let mut nonce = [0u8; NONCE_BYTES];
        getrandom::fill(&mut nonce).map_err(|_| SealError::Failed)?;
        let sealed = key
            .cipher
            .encrypt(
                &Nonce::from(nonce),
                Payload {
                    msg: plain.as_bytes(),
                    aad: context.as_bytes(),
                },
            )
            .map_err(|_| SealError::Failed)?;
        let mut text = nonce.to_vec();
        text.extend_from_slice(&sealed);
        Ok(format!("{PREFIX}{}", BASE64URL_NOPAD.encode(&text)))
    }

    /// What `sealed` holds for `context`, opened with whichever key sealed it.
    ///
    /// # Errors
    ///
    /// [`SealError::NoKey`] without a key; [`SealError::Unreadable`] when no key opens it for
    /// `context`, or it is not a sealed text.
    pub fn open(&self, context: &str, sealed: &str) -> Result<String, SealError> {
        if self.keys.is_empty() {
            return Err(SealError::NoKey);
        }
        let bytes = sealed
            .strip_prefix(PREFIX)
            .and_then(|body| BASE64URL_NOPAD.decode(body.as_bytes()).ok())
            .filter(|bytes| bytes.len() >= NONCE_BYTES + TAG_BYTES)
            .ok_or(SealError::Unreadable)?;
        let (nonce, body) = bytes.split_at(NONCE_BYTES);
        let nonce: [u8; NONCE_BYTES] = nonce.try_into().map_err(|_| SealError::Unreadable)?;
        let nonce = Nonce::from(nonce);
        for key in &self.keys {
            if let Ok(plain) = key.cipher.decrypt(
                &nonce,
                Payload {
                    msg: body,
                    aad: context.as_bytes(),
                },
            ) {
                let plain = Zeroizing::new(plain);
                return String::from_utf8(plain.to_vec()).map_err(|refused| {
                    let mut bytes = refused.into_bytes();
                    bytes.zeroize();
                    SealError::Unreadable
                });
            }
        }
        Err(SealError::Unreadable)
    }

    /// Seals every secret of `record`, in place, for its place: `kind`, its key and each part.
    ///
    /// # Errors
    ///
    /// As [`seal`](Sealer::seal), and [`SealError::Failed`] for a kind, key or part that holds
    /// a NUL.
    pub fn seal_record<T: Sealable>(&self, kind: &str, record: &mut T) -> Result<(), SealError> {
        let key = record.key().into_owned();
        for (part, secret) in record.secrets_mut() {
            let context = context(kind, &key, &part)?;
            let sealed = self.seal(&context, secret)?;
            secret.zeroize();
            *secret = sealed;
        }
        Ok(())
    }

    /// Opens every secret of `record`, in place, as [`seal_record`](Sealer::seal_record)
    /// sealed them.
    ///
    /// # Errors
    ///
    /// As [`open`](Sealer::open), and [`SealError::Failed`] for a place that holds a NUL.
    pub fn open_record<T: Sealable>(&self, kind: &str, record: &mut T) -> Result<(), SealError> {
        let key = record.key().into_owned();
        for (part, secret) in record.secrets_mut() {
            let context = context(kind, &key, &part)?;
            *secret = self.open(&context, secret)?;
        }
        Ok(())
    }
}

/// `kind NUL key NUL part`: the place a secret is sealed for. A NUL in any of them is refused,
/// so no two places share one.
///
/// # Errors
///
/// [`SealError::Failed`] for a NUL.
pub fn context(kind: &str, key: &str, part: &str) -> Result<String, SealError> {
    if [kind, key, part].iter().any(|text| text.contains('\0')) {
        return Err(SealError::Failed);
    }
    Ok(format!("{kind}\0{key}\0{part}"))
}

/// A record with secrets a [`Sealer`] seals in place: each by the name of its part, which with
/// the record's kind and key is what it is sealed for.
pub trait Sealable: Keyed {
    /// Each secret of the record, by its part's name, to be sealed or opened in place. An
    /// absent secret is not listed; the same part names the same field every time.
    fn secrets_mut(&mut self) -> Vec<(Cow<'_, str>, &mut String)>;
}

#[cfg(test)]
mod tests {
    use super::*;

    const ONE: &[u8] = b"the first key, of thirty-two bytes!";
    const TWO: &[u8] = b"the second key, also long enough!!";

    #[derive(Debug, Clone, PartialEq, Eq)]
    struct Factor {
        account: String,
        secret: String,
        spare: Option<String>,
    }

    impl Keyed for Factor {
        fn key(&self) -> Cow<'_, str> {
            Cow::Borrowed(&self.account)
        }
    }

    impl Sealable for Factor {
        fn secrets_mut(&mut self) -> Vec<(Cow<'_, str>, &mut String)> {
            let mut secrets = vec![(Cow::Borrowed("secret"), &mut self.secret)];
            if let Some(spare) = &mut self.spare {
                secrets.push((Cow::Borrowed("spare"), spare));
            }
            secrets
        }
    }

    fn factor(account: &str) -> Factor {
        Factor {
            account: account.to_owned(),
            secret: "JBSWY3DPEHPK3PXP".to_owned(),
            spare: Some("spare-secret".to_owned()),
        }
    }

    #[test]
    fn a_secret_opens_only_under_its_key_and_its_place() {
        let sealer = Sealer::new(&[ONE]).unwrap();
        let place = context("totp", "id-alice", "secret").unwrap();
        let sealed = sealer.seal(&place, "JBSWY3DPEHPK3PXP").unwrap();
        assert!(sealed.starts_with(PREFIX));
        assert!(!sealed.contains("JBSWY3DPEHPK3PXP"));
        assert_eq!(sealer.open(&place, &sealed).unwrap(), "JBSWY3DPEHPK3PXP");
        let other = Sealer::new(&[TWO]).unwrap();
        assert_eq!(other.open(&place, &sealed), Err(SealError::Unreadable));
        for moved in [
            context("totp", "id-bob", "secret").unwrap(),
            context("pins", "id-alice", "secret").unwrap(),
            context("totp", "id-alice", "spare").unwrap(),
        ] {
            assert_eq!(sealer.open(&moved, &sealed), Err(SealError::Unreadable));
        }
        assert_eq!(
            sealer.open(&place, "JBSWY3DPEHPK3PXP"),
            Err(SealError::Unreadable),
            "a secret in the clear is not a sealed one"
        );
        assert_eq!(
            sealer.open(&place, PREFIX),
            Err(SealError::Unreadable),
            "too short to hold a nonce and a tag"
        );
    }

    #[test]
    fn every_seal_has_a_fresh_nonce() {
        let sealer = Sealer::new(&[ONE]).unwrap();
        let first = sealer.seal("c", "same").unwrap();
        assert_ne!(first, sealer.seal("c", "same").unwrap());
    }

    #[test]
    fn a_changed_key_opens_the_old_and_seals_with_the_new() {
        let old = Sealer::new(&[ONE]).unwrap();
        let sealed_before = old.seal("c", "kept").unwrap();
        let changed = Sealer::new(&[TWO, ONE]).unwrap();
        assert_eq!(changed.open("c", &sealed_before).unwrap(), "kept");
        let sealed_after = changed.seal("c", "kept").unwrap();
        assert_eq!(
            old.open("c", &sealed_after),
            Err(SealError::Unreadable),
            "sealed under the new key"
        );
        assert_eq!(
            Sealer::new(&[TWO])
                .unwrap()
                .open("c", &sealed_after)
                .unwrap(),
            "kept"
        );
    }

    #[test]
    fn a_domain_separates_hosts_given_one_key() {
        let one = Sealer::new(&[ONE]).unwrap().derived_as("host one");
        let two = Sealer::new(&[ONE]).unwrap().derived_as("host two");
        let sealed = one.seal("c", "kept").unwrap();
        assert_eq!(one.open("c", &sealed).unwrap(), "kept");
        assert_eq!(two.open("c", &sealed), Err(SealError::Unreadable));
        assert_eq!(
            Sealer::new(&[ONE]).unwrap().open("c", &sealed),
            Err(SealError::Unreadable)
        );
    }

    #[test]
    fn a_short_key_is_refused_and_no_key_seals_nothing() {
        assert_eq!(
            Sealer::new(&[&ONE[..31]]).unwrap_err(),
            SealError::WeakKey { least: 32 }
        );
        assert_eq!(
            Sealer::new(&[ONE, b"short"]).unwrap_err(),
            SealError::WeakKey { least: 32 }
        );
        let none = Sealer::new(&[]).unwrap();
        assert!(!none.is_ready());
        assert_eq!(none.seal("c", "secret"), Err(SealError::NoKey));
        assert_eq!(none.open("c", "aes256gcm1:AAAA"), Err(SealError::NoKey));
        let mut record = factor("id-alice");
        assert_eq!(none.seal_record("totp", &mut record), Err(SealError::NoKey));
    }

    #[test]
    fn a_place_holding_a_nul_is_refused() {
        assert_eq!(context("a\0b", "c", "d"), Err(SealError::Failed));
        assert_eq!(context("a", "b\0c", "d"), Err(SealError::Failed));
        assert_eq!(context("a", "b", "c\0d"), Err(SealError::Failed));
        let sealer = Sealer::new(&[ONE]).unwrap();
        let mut record = factor("id\0alice");
        assert_eq!(
            sealer.seal_record("totp", &mut record),
            Err(SealError::Failed)
        );
    }

    #[test]
    fn a_record_is_sealed_part_by_part_and_moved_it_does_not_open() {
        let sealer = Sealer::new(&[ONE]).unwrap();
        let mut record = factor("id-alice");
        sealer.seal_record("totp", &mut record).unwrap();
        assert!(record.secret.starts_with(PREFIX));
        assert!(record.spare.as_deref().unwrap().starts_with(PREFIX));
        let mut opened = record.clone();
        sealer.open_record("totp", &mut opened).unwrap();
        assert_eq!(opened, factor("id-alice"));
        let mut moved = record.clone();
        moved.account = "id-bob".to_owned();
        assert_eq!(
            sealer.open_record("totp", &mut moved),
            Err(SealError::Unreadable)
        );
        let mut swapped = record.clone();
        core::mem::swap(&mut swapped.secret, swapped.spare.as_mut().unwrap());
        assert_eq!(
            sealer.open_record("totp", &mut swapped),
            Err(SealError::Unreadable)
        );
        assert_eq!(
            sealer.open_record("pins", &mut record.clone()),
            Err(SealError::Unreadable)
        );
    }

    #[test]
    fn nothing_secret_shows_in_a_debug_line_or_an_error() {
        let sealer = Sealer::new(&[ONE, TWO]).unwrap();
        let shown = format!("{sealer:?}");
        assert!(shown.contains('2'), "{shown}");
        for key in [ONE, TWO] {
            assert!(!shown.contains(core::str::from_utf8(key).unwrap()));
        }
        for error in [
            SealError::NoKey,
            SealError::WeakKey { least: 32 },
            SealError::Unreadable,
            SealError::Failed,
        ] {
            assert!(!error.to_string().contains("key, of"));
        }
    }
}
