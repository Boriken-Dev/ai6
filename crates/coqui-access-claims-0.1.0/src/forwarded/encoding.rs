//! The text a proxy writes a client certificate chain as.

use coqui_access::Limit;
use coqui_builder::Leaf;
use data_encoding::BASE64;
use percent_encoding::percent_decode_str;
use rustls_pki_types::CertificateDer;
use rustls_pki_types::pem::PemObject;

const BEGIN: &str = "-----BEGIN CERTIFICATE-----";
const END: &str = "-----END CERTIFICATE-----";

/// How the certificate header is written.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Leaf)]
#[map(rename_all = "kebab-case")]
pub enum CertificateEncoding {
    /// Told by its content: base64 DER (certificates separated by commas), or PEM, whether
    /// percent-encoded or folded onto one line by tabs or spaces. Never Envoy's header, which
    /// is asked for by name.
    #[default]
    Auto,
    /// Percent-encoded PEM, the leaf first and any chain after it: nginx
    /// `$ssl_client_escaped_cert`, AWS ALB `X-Amzn-Mtls-Clientcert`.
    PemUrl,
    /// Base64 DER, certificates separated by commas: Traefik `X-Forwarded-Tls-Client-Cert`,
    /// HAProxy `ssl_c_der,base64`.
    DerBase64,
    /// Envoy `x-forwarded-client-cert`: the `Cert` of the last element, which the proxy next
    /// to this service wrote, as percent-encoded PEM.
    Xfcc,
}

impl CertificateEncoding {
    /// The certificates (DER, leaf first) `text` holds, at most `most` of them; `None` when it
    /// cannot be read in this encoding.
    pub(super) fn decode(self, text: &str, most: Limit) -> Option<Vec<Vec<u8>>> {
        let chain = match self {
            Self::Auto => {
                let text = if text.contains('%') {
                    percent(text)?
                } else {
                    text.to_owned()
                };
                if text.contains("-----BEGIN") {
                    pem(&text, most)?
                } else {
                    base64_list(&text, most)?
                }
            }
            Self::PemUrl => pem(&percent(text)?, most)?,
            Self::DerBase64 => base64_list(text, most)?,
            Self::Xfcc => pem(&percent(&xfcc_certificate(text)?)?, most)?,
        };
        (!chain.is_empty()).then_some(chain)
    }
}

/// `text` with each `%XX` turned into its byte and every other character, `+` included, left
/// as it is; `None` for a `%` without two hex digits or a result that is not UTF-8.
fn percent(text: &str) -> Option<String> {
    let bytes = text.as_bytes();
    let well_formed = bytes
        .iter()
        .enumerate()
        .filter(|(_, byte)| **byte == b'%')
        .all(|(at, _)| {
            bytes
                .get(at + 1..at + 3)
                .is_some_and(|pair| pair.iter().all(u8::is_ascii_hexdigit))
        });
    if !well_formed {
        return None;
    }
    percent_decode_str(text)
        .decode_utf8()
        .ok()
        .map(|decoded| decoded.into_owned())
}

/// Base64 DER certificates separated by commas, white space inside one dropped.
fn base64_list(text: &str, most: Limit) -> Option<Vec<Vec<u8>>> {
    let parts: Vec<&str> = text.split(',').collect();
    if !most.allows(parts.len()) {
        return None;
    }
    parts
        .into_iter()
        .map(|part| {
            let compact: String = part.split_whitespace().collect();
            BASE64.decode(compact.as_bytes()).ok()
        })
        .collect()
}

/// The DER of each `CERTIFICATE` block of `text`, in order. Only white space may stand between
/// blocks, and white space inside a block is dropped, so line breaks, tab-indented lines and a
/// header folded onto one line read alike.
fn pem(text: &str, most: Limit) -> Option<Vec<Vec<u8>>> {
    let mut rest = text;
    let mut chain = Vec::new();
    while let Some(start) = rest.find(BEGIN) {
        if !rest[..start].trim().is_empty() {
            return None;
        }
        let body = &rest[start + BEGIN.len()..];
        let stop = body.find(END)?;
        let encoded: String = body[..stop].split_whitespace().collect();
        chain.push(block(&encoded)?);
        if !most.allows(chain.len()) {
            return None;
        }
        rest = &body[stop + END.len()..];
    }
    rest.trim().is_empty().then_some(chain)
}

/// One block's DER, read by the PEM reader from its body set in lines of 64 characters.
fn block(encoded: &str) -> Option<Vec<u8>> {
    if !encoded.is_ascii() {
        return None;
    }
    let mut text = format!("{BEGIN}\n");
    for line in encoded.as_bytes().chunks(64) {
        text.push_str(std::str::from_utf8(line).ok()?);
        text.push('\n');
    }
    text.push_str(END);
    text.push('\n');
    CertificateDer::from_pem_slice(text.as_bytes())
        .ok()
        .map(|der| der.to_vec())
}

/// The `Cert` value of the last element of an `x-forwarded-client-cert` header.
fn xfcc_certificate(value: &str) -> Option<String> {
    let element = split_outside_quotes(value, ',').pop()?;
    split_outside_quotes(&element, ';')
        .into_iter()
        .find_map(|pair| {
            let (key, value) = pair.split_once('=')?;
            key.trim()
                .eq_ignore_ascii_case("cert")
                .then(|| unquote(value.trim()))
        })
}

/// Splits on `separator` outside double quotes; a backslash escapes the next character inside
/// them.
fn split_outside_quotes(value: &str, separator: char) -> Vec<String> {
    let (mut parts, mut part, mut quoted, mut escaped) = (Vec::new(), String::new(), false, false);
    for character in value.chars() {
        if escaped {
            escaped = false;
        } else if quoted && character == '\\' {
            escaped = true;
        } else if character == '"' {
            quoted = !quoted;
        } else if character == separator && !quoted {
            parts.push(std::mem::take(&mut part));
            continue;
        }
        part.push(character);
    }
    parts.push(part);
    parts
}

fn unquote(value: &str) -> String {
    let Some(inner) = value
        .strip_prefix('"')
        .and_then(|rest| rest.strip_suffix('"'))
    else {
        return value.to_owned();
    };
    let mut out = String::with_capacity(inner.len());
    let mut chars = inner.chars();
    while let Some(character) = chars.next() {
        if character == '\\' {
            out.extend(chars.next());
        } else {
            out.push(character);
        }
    }
    out
}
