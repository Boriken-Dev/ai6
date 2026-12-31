//! An item of a vault as a sealed value keeps it. One secret text alone (an item of kind [`TOKEN`] with the one field [`VALUE`])
//! is the value itself. Any other item is Guácara's record of it in Guatiao's wire format, as base64 behind [`PREFIX`].

use guacara_api::Field;
use guacara_api::kept::{KeptField, KeptItem};
use guatiao::value::wire;
use guatiao::{Alloc, FromValue, ToValue};
use zeroize::Zeroizing;

use super::{VaultError, base64_text, from_base64};

/// What a value that holds a whole item begins with.
const PREFIX: &str = "guacara-item:";
/// The kind of an item that is one secret text.
pub(super) const TOKEN: &str = "token";
/// The field that text is.
pub(super) const VALUE: &str = "value";

/// The item that is the secret `text` alone.
fn token(text: &str, revision: u64) -> KeptItem {
    let mut item = KeptItem::new(revision);
    TOKEN.clone_into(&mut item.kind);
    item.fields.push(KeptField::from(&Field::new(VALUE, text)));
    item
}

/// The text `item` is, when it is one secret text and nothing else.
fn alone(item: &KeptItem) -> Option<&str> {
    let [field] = item.fields.as_slice() else {
        return None;
    };
    let plain = KeptField::from(&Field::new(VALUE, ""));
    let same = item.kind == TOKEN
        && item.title.is_none()
        && item.hosts.is_empty()
        && field.name == VALUE
        && field.kind == plain.kind
        && !field.public
        && field.encoding.is_none();
    // A text that begins as an item does would be read back as one.
    (same && !field.value.expose().starts_with(PREFIX)).then(|| field.value.expose().as_str())
}

/// The item the opened value `text` holds, at `revision`.
pub(super) fn decode(text: &str, revision: u64) -> Result<KeptItem, VaultError> {
    let Some(encoded) = text.strip_prefix(PREFIX) else {
        return Ok(token(text, revision));
    };
    let bytes = Zeroizing::new(from_base64(encoded).ok_or(VaultError::Unreadable)?);
    let value = wire::decode_in(Alloc::wiping(), &bytes).map_err(|_| VaultError::Unreadable)?;
    let mut item = KeptItem::from_value(&value).map_err(|_| VaultError::Unreadable)?;
    item.revision = revision;
    Ok(item)
}

/// The text that keeps `item`. Its revision and its scope are the sealed record's to say.
pub(super) fn encode(item: &KeptItem) -> Result<Zeroizing<String>, VaultError> {
    if let Some(text) = alone(item) {
        return Ok(Zeroizing::new(text.to_owned()));
    }
    let mut item = item.clone();
    item.revision = 0;
    item.places.clear();
    let value = item
        .to_value_in(Alloc::wiping())
        .map_err(|_| VaultError::Sealing)?;
    let bytes = Zeroizing::new(wire::to_bytes_exact(&value).map_err(|_| VaultError::Sealing)?);
    let encoded = Zeroizing::new(base64_text(&bytes));
    let mut text = Zeroizing::new(String::with_capacity(PREFIX.len() + encoded.len()));
    text.push_str(PREFIX);
    text.push_str(&encoded);
    Ok(text)
}

/// The field `name` of `item`, or its main one: what a secret that names this item reads.
pub(super) fn field<'a>(item: &'a KeptItem, name: Option<&str>) -> Option<&'a KeptField> {
    match name {
        Some(name) => item.fields.iter().find(|field| field.name == name),
        None => item.main(),
    }
}

/// `item` with `value` in its field `name`, or in its main one; what else the field says of itself stays.
pub(super) fn set(item: &mut KeptItem, name: Option<&str>, value: &str) {
    let mut new = match field(item, name) {
        Some(kept) => Field::from(kept),
        None => Field::new(name.unwrap_or(VALUE), ""),
    };
    new.value = guatiao::Secret::new(value.to_owned());
    let new = KeptField::from(&new);
    match item.fields.iter_mut().find(|kept| kept.name == new.name) {
        Some(kept) => *kept = new,
        None => item.fields.push(new),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_secret_text_is_kept_as_it_is_and_any_other_item_whole() {
        let opened = decode("hunter2", 7).unwrap();
        assert_eq!((opened.kind.as_str(), opened.revision), (TOKEN, 7));
        assert_eq!(field(&opened, None).unwrap().value.expose(), "hunter2");
        assert_eq!(encode(&opened).unwrap().as_str(), "hunter2");

        let mut login = KeptItem::new(3);
        login.title = Some("Mail".to_owned());
        set(&mut login, Some("password"), "hunter2");
        let kept = encode(&login).unwrap();
        assert!(kept.starts_with(PREFIX) && !kept.contains("hunter2"));
        let back = decode(&kept, 4).unwrap();
        assert_eq!((back.title.as_deref(), back.revision), (Some("Mail"), 4));
        assert_eq!(field(&back, None).unwrap().value.expose(), "hunter2");
        assert!(field(&back, Some("other")).is_none());
    }

    #[test]
    fn a_secret_text_that_looks_like_an_item_comes_back_as_it_was() {
        let looks = format!("{PREFIX}AAAA");
        let mut item = decode("x", 0).unwrap();
        set(&mut item, None, &looks);
        let kept = encode(&item).unwrap();
        assert_ne!(kept.as_str(), looks);
        let back = decode(&kept, 0).unwrap();
        assert_eq!(field(&back, None).unwrap().value.expose(), &looks);
        assert!(matches!(decode(&looks, 0), Err(VaultError::Unreadable)));
    }
}
