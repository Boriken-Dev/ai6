//! The `Forwarded` header of RFC 7239, read from its right end.
//!
//! Elements are read last first, so that what a proxy appended is read the same whatever stands
//! before it: a quoted string a client left open cannot take in the element after it.

/// What is read of one element: `for`, `proto` and `host`, without quotes and escapes.
#[derive(Debug, Default)]
pub(super) struct Element {
    pub(super) node: Option<Vec<u8>>,
    pub(super) proto: Option<Vec<u8>>,
    pub(super) host: Option<Vec<u8>>,
}

/// The last element of `header`, and what stands before its comma (`None` when it is the first).
/// `None` when the element is not well formed or names `for`, `by`, `proto` or `host` twice.
pub(super) fn last_element(header: &[u8]) -> Option<(Element, Option<&[u8]>)> {
    let mut element = Element::default();
    let mut by = None;
    let mut rest = trim_end(header);
    loop {
        match rest.split_last() {
            None => return Some((element, None)),
            Some((b',', before)) => return Some((element, Some(before))),
            Some((b';', before)) => rest = trim_end(before),
            Some(_) => {
                let (before, value) = last_value(rest)?;
                let (before, name) = last_token(before.strip_suffix(b"=")?)?;
                let kept = match name.to_ascii_lowercase().as_slice() {
                    b"for" => Some(&mut element.node),
                    b"by" => Some(&mut by),
                    b"proto" => Some(&mut element.proto),
                    b"host" => Some(&mut element.host),
                    _ => None,
                };
                if let Some(kept) = kept
                    && kept.replace(value).is_some()
                {
                    return None;
                }
                rest = trim_end(before);
                if !matches!(rest.last(), None | Some(b',' | b';')) {
                    return None;
                }
            }
        }
    }
}

/// `text` without the spaces and tabs at its end.
fn trim_end(mut text: &[u8]) -> &[u8] {
    while let Some((b' ' | b'\t', before)) = text.split_last() {
        text = before;
    }
    text
}

/// The token `text` ends with, after what stands before it.
fn last_token(text: &[u8]) -> Option<(&[u8], &[u8])> {
    let start = text
        .iter()
        .rposition(|&byte| !super::is_token_byte(byte))
        .map_or(0, |at| at + 1);
    (start < text.len()).then(|| text.split_at(start))
}

/// The value `text` ends with, a token or a quoted string, after what stands before it.
fn last_value(text: &[u8]) -> Option<(&[u8], Vec<u8>)> {
    let Some(inside) = text.strip_suffix(b"\"") else {
        let (before, token) = last_token(text)?;
        return Some((before, token.to_vec()));
    };
    // The opening quote is the nearest one that is not escaped.
    let open = (0..inside.len()).rev().find(|&at| {
        let backslashes = inside[..at].iter().rev().take_while(|&&b| b == b'\\');
        inside[at] == b'"' && backslashes.count() % 2 == 0
    })?;
    Some((&inside[..open], unescaped(&inside[open + 1..])?))
}

/// A quoted string's text. `None` for a control character, or a `\` with nothing after it, which
/// means the quote that closed the string was escaped.
fn unescaped(quoted: &[u8]) -> Option<Vec<u8>> {
    let mut value = Vec::with_capacity(quoted.len());
    let mut bytes = quoted.iter().copied();
    while let Some(mut byte) = bytes.next() {
        if byte == b'\\' {
            byte = bytes.next()?;
        }
        if byte != b'\t' && (byte < b' ' || byte == 0x7f) {
            return None;
        }
        value.push(byte);
    }
    Some(value)
}
