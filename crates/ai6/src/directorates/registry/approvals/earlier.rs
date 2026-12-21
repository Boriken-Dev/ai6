//! Stored requests and decisions an earlier build wrote in a shape this one does not read.
//!
//! The Registry's reads decode the current shape only. This is the one place an earlier shape
//! is read: a migration at open rewrites such a record in the current shape, in place, and a
//! record it cannot make current stays as it is, to be named as unreadable.

use std::collections::BTreeMap;

use serde_json::value::RawValue;

use super::{Approval, ApprovalRequest};

/// The fields of a stored request that were renamed, as `(earlier name, current name)`.
///
/// `session` became `run` when a Session was renamed a Run.
const RENAMED: [(&str, &str); 1] = [("session", "run")];

/// What a stored record comes to.
#[derive(Debug, PartialEq)]
pub(crate) enum Earlier<T> {
    /// It reads as it is.
    Current,
    /// It was written in an earlier shape; this is the record in the current one.
    Rewritten(T),
    /// It reads neither as it is nor after the renames.
    Unreadable,
}

type Fields = BTreeMap<String, Box<RawValue>>;

/// What the stored `text` of a decision (`decided`) or a pending request comes to, with the
/// record's text in the current shape when an earlier build wrote it in another.
pub(crate) fn current_text(decided: bool, text: &str) -> Earlier<String> {
    if decided {
        text_of(approval(text))
    } else {
        text_of(request(text))
    }
}

fn text_of<T: serde::Serialize>(read: Earlier<T>) -> Earlier<String> {
    match read {
        Earlier::Current => Earlier::Current,
        Earlier::Rewritten(record) => {
            serde_json::to_string(&record).map_or(Earlier::Unreadable, Earlier::Rewritten)
        }
        Earlier::Unreadable => Earlier::Unreadable,
    }
}

/// A stored request of any shape this build knows.
fn request(text: &str) -> Earlier<ApprovalRequest> {
    decode(text, rename_in_request)
}

/// A stored decision of any shape this build knows.
fn approval(text: &str) -> Earlier<Approval> {
    decode(text, |text| {
        let mut fields = fields_of(text)?;
        let renamed = rename_in_request(fields.get("request")?.get())?;
        fields.insert("request".to_owned(), RawValue::from_string(renamed).ok()?);
        serde_json::to_string(&fields).ok()
    })
}

fn decode<T: serde::de::DeserializeOwned>(
    text: &str,
    rename: impl FnOnce(&str) -> Option<String>,
) -> Earlier<T> {
    if serde_json::from_str::<T>(text).is_ok() {
        return Earlier::Current;
    }
    rename(text)
        .and_then(|renamed| serde_json::from_str::<T>(&renamed).ok())
        .map_or(Earlier::Unreadable, Earlier::Rewritten)
}

fn fields_of(text: &str) -> Option<Fields> {
    serde_json::from_str(text).ok()
}

/// The request text with its renamed fields under their current names, or `None` when none was
/// found under an earlier name. A value is carried over as written.
fn rename_in_request(text: &str) -> Option<String> {
    let mut fields = fields_of(text)?;
    let mut changed = false;
    for (earlier, current) in RENAMED {
        if !fields.contains_key(current)
            && let Some(value) = fields.remove(earlier)
        {
            fields.insert(current.to_owned(), value);
            changed = true;
        }
    }
    if changed {
        serde_json::to_string(&fields).ok()
    } else {
        None
    }
}
