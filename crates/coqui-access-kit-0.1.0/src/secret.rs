//! Secrets that are made, not chosen, and what is kept of them.

use data_encoding::{BASE64URL_NOPAD, HEXLOWER};
use hmac::{Hmac, KeyInit, Mac};
use sha2::{Digest, Sha256};
use subtle::ConstantTimeEq;

/// Bytes of a [`mac`] tag.
pub const MAC_BYTES: usize = 32;

fn keyed(key: &[u8], domain: &str, parts: &[&[u8]]) -> Hmac<Sha256> {
    // HMAC takes a key of any length.
    let mut mac = Hmac::<Sha256>::new_from_slice(key).expect("HMAC accepts any key length");
    mac.update(domain.as_bytes());
    mac.update(&[0]);
    for part in parts {
        mac.update(&(part.len() as u64).to_be_bytes());
        mac.update(part);
    }
    mac
}

/// HMAC-SHA256 under `key` of `domain`, a zero byte, then each of `parts` as its length (`u64`,
/// big-endian) and its bytes.
///
/// The length prefixes keep `["ab", "c"]` and `["a", "bc"]` apart, and the domain keeps a tag made
/// for one purpose from being presented for another.
pub fn mac(key: &[u8], domain: &str, parts: &[&[u8]]) -> [u8; MAC_BYTES] {
    keyed(key, domain, parts).finalize().into_bytes().into()
}

/// Whether `given` is the [`mac`] of the same arguments, compared in constant time; a tag of
/// another length is `false`.
pub fn verify_mac(key: &[u8], domain: &str, parts: &[&[u8]], given: &[u8]) -> bool {
    keyed(key, domain, parts).verify_slice(given).is_ok()
}

/// Characters of base64url text that 32 random bytes take.
pub const SECRET_CHARS: usize = 43;

/// Makes a secret: `prefix` followed by 256 random bits as 43 URL-safe base64 characters.
///
/// Random and that long, it needs no slow hash to be kept: keep [`hash`] of it.
///
/// # Errors
///
/// Returns an error when the operating system random source is unavailable.
pub fn generate(prefix: &str) -> Result<String, String> {
    let mut random = [0u8; 32];
    getrandom::fill(&mut random).map_err(|_| "system random source is unavailable".to_owned())?;
    Ok(format!("{prefix}{}", BASE64URL_NOPAD.encode(&random)))
}

/// Makes a random 128-bit identifier as 32 lowercase hexadecimal characters.
///
/// # Errors
///
/// Returns an error when the operating system random source is unavailable.
pub fn identifier() -> Result<String, String> {
    let mut random = [0u8; 16];
    getrandom::fill(&mut random).map_err(|_| "system random source is unavailable".to_owned())?;
    Ok(HEXLOWER.encode(&random))
}

/// What a secret is kept as: its SHA-256 as 64 lowercase hexadecimal characters.
///
/// With a `domain`, the digest is over `domain`, a zero byte, then the secret, so a digest
/// kept for one purpose cannot be presented for another.
pub fn hash(secret: &str, domain: Option<&str>) -> String {
    let mut digest = Sha256::new();
    if let Some(domain) = domain {
        digest.update(domain.as_bytes());
        digest.update([0]);
    }
    digest.update(secret.as_bytes());
    HEXLOWER.encode(&digest.finalize())
}

/// The SHA-256 of `bytes` as 64 lowercase hexadecimal characters.
pub fn hash_bytes(bytes: &[u8]) -> String {
    HEXLOWER.encode(&Sha256::digest(bytes))
}

/// Compares two strings in time that does not depend on where they differ.
pub fn same(a: &str, b: &str) -> bool {
    bool::from(a.as_bytes().ct_eq(b.as_bytes()))
}

/// Whether `value` is a SHA-256 digest as [`hash`] writes it.
pub fn is_hash(value: &str) -> bool {
    value.len() == 64
        && value
            .bytes()
            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_secret_is_prefixed_long_random_and_url_safe() {
        let (one, other) = (generate("ck_").unwrap(), generate("ck_").unwrap());
        assert_ne!(one, other);
        for secret in [&one, &other] {
            assert_eq!(secret.len(), 3 + SECRET_CHARS);
            let letters = secret.strip_prefix("ck_").unwrap();
            assert!(
                letters
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
            );
        }
    }

    #[test]
    fn hashes_are_sha256_hex_and_domain_separated() {
        assert_eq!(
            hash("abc", None),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
        assert_ne!(hash("abc", Some("login")), hash("abc", Some("ticket")));
        assert_ne!(hash("abc", Some("login")), hash("abc", None));
        assert!(is_hash(&hash("x", None)));
        assert!(!is_hash("ABC"));
    }

    #[test]
    fn mac_is_hmac_sha256_over_the_framed_bytes() {
        // RFC 4231 test case 2, through the same HMAC with the framing written out.
        let key = b"Jefe";
        let mut framed = b"login\0".to_vec();
        for part in [&b"what do ya want "[..], b"for nothing?"] {
            framed.extend((part.len() as u64).to_be_bytes());
            framed.extend(part);
        }
        let mut reference = Hmac::<Sha256>::new_from_slice(key).unwrap();
        reference.update(&framed);
        let expected: [u8; MAC_BYTES] = reference.finalize().into_bytes().into();
        let tag = mac(key, "login", &[b"what do ya want ", b"for nothing?"]);
        assert_eq!(tag, expected);
        assert!(verify_mac(
            key,
            "login",
            &[b"what do ya want ", b"for nothing?"],
            &tag
        ));
    }

    #[test]
    fn hmac_sha256_matches_rfc_4231_case_2() {
        let mut plain = Hmac::<Sha256>::new_from_slice(b"Jefe").unwrap();
        plain.update(b"what do ya want for nothing?");
        assert_eq!(
            HEXLOWER.encode(&plain.finalize().into_bytes()),
            "5bdcc146bf60754e6a042426089575c75a003f089d2739839dec58b964ec3843"
        );
    }

    #[test]
    fn verify_mac_refuses_what_is_not_the_tag() {
        let tag = mac(b"key", "d", &[b"ab", b"c"]);
        assert!(verify_mac(b"key", "d", &[b"ab", b"c"], &tag));
        assert!(!verify_mac(b"other", "d", &[b"ab", b"c"], &tag));
        assert!(!verify_mac(b"key", "e", &[b"ab", b"c"], &tag));
        assert!(!verify_mac(b"key", "d", &[b"a", b"bc"], &tag));
        assert!(!verify_mac(b"key", "d", &[b"ab", b"c"], &tag[..31]));
        assert!(!verify_mac(b"key", "d", &[b"ab", b"c"], &[]));
        let mut flipped = tag;
        flipped[0] ^= 1;
        assert!(!verify_mac(b"key", "d", &[b"ab", b"c"], &flipped));
    }

    #[test]
    fn a_secret_decodes_back_to_32_bytes() {
        let secret = generate("").unwrap();
        assert_eq!(BASE64URL_NOPAD.decode(secret.as_bytes()).unwrap().len(), 32);
        assert_eq!(BASE64URL_NOPAD.encode(&[0xfb, 0xff]), "-_8");
    }

    #[test]
    fn comparison_and_identifiers() {
        assert!(same("abc", "abc"));
        assert!(!same("abc", "abd") && !same("abc", "ab"));
        let id = identifier().unwrap();
        assert_eq!(id.len(), 32);
        assert_ne!(id, identifier().unwrap());
    }
}
