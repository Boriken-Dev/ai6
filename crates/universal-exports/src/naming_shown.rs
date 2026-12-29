//! What a save by a person with the right to the secrets says yes to besides what it changes, as the person is shown it,
//! and the digest that ties the yes to it.

use std::collections::BTreeSet;
use std::sync::OnceLock;

use ai6::directorates::q::moving::moving_variables;
use ai6::guatiao::{List, TryAsRef, Value};
use ai6::{ConfigRecord, ConfigScope, StoredRecord};
use hmac::{Hmac, KeyInit, Mac};
use ring::rand::{SecureRandom, SystemRandom};
use sha2::Sha256;

use super::sent::{Sent, sorted};
use super::{MANAGE, SECRETS, table, text};
use crate::Gateway;
use crate::config_secrets::{redact_family, redact_settings};
use crate::roster::target_of;

/// What the key of these digests is made under, from the key the gateways share.
const APPROVES_LABEL: &str = "ai6 approves v1";
const REDACTED: &str = "<redacted>";

/// A place a save says yes to though it stood there before.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub(super) struct Stands {
    record: ConfigRecord,
    scope: ConfigScope,
    key: String,
    place: String,
    /// What says where credentials go there, whole. Never shown.
    value: String,
    /// The place with its value, as a read of the record shows it.
    shown: String,
    /// Whether something else of the record was approved before.
    differs: bool,
}

impl Stands {
    /// `sent`, a place of a record; `visible` is the same of the record as a read shows it.
    pub(super) fn sent(
        (record, scope, key): (ConfigRecord, &ConfigScope, &str),
        sent: &Sent,
        visible: Option<&Sent>,
        differs: bool,
    ) -> Self {
        let whole = StoredRecord::new()
            .with("secret", sent.secret.as_deref().unwrap_or_default())
            .with("goes", sorted(&sent.goes().into()));
        Self {
            record,
            scope: scope.clone(),
            key: key.to_owned(),
            place: sent.place.clone(),
            value: whole.to_string(),
            shown: visible.map_or_else(
                || format!("{} ({REDACTED})", sent.place),
                |visible| {
                    let mut said = Vec::new();
                    settings("", &sorted(&visible.goes().into()), &mut said);
                    match &visible.secret {
                        Some(secret) if said.is_empty() => format!("{} = {secret:?}", sent.place),
                        Some(secret) => {
                            format!("{} = {secret:?} (with {})", sent.place, said.join(", "))
                        }
                        None if said.is_empty() => sent.place.clone(),
                        None => said.join(", "),
                    }
                },
            ),
            differs,
        }
    }

    /// The variable `name` of the environment of `definition`, an Agent's or a loadout's.
    pub(super) fn variable(
        (record, scope, key): (ConfigRecord, &ConfigScope, &str),
        name: &str,
        definition: &StoredRecord,
    ) -> Self {
        let values = |definition: &StoredRecord| {
            moving_variables(record, definition)
                .remove(name)
                .unwrap_or_default()
        };
        let mut visible = definition.clone();
        redact_family(record, &mut visible);
        // Headers may hold a credential whatever they are called.
        let said: Vec<String> = if name.to_ascii_uppercase().contains("HEADER") {
            vec![format!("{REDACTED:?}")]
        } else {
            values(&visible)
                .iter()
                .map(|value| format!("{:?}", without_login(value)))
                .collect()
        };
        let mut whole = List::new();
        for value in values(definition) {
            whole.push(value);
        }
        Self {
            record,
            scope: scope.clone(),
            key: key.to_owned(),
            place: name.to_owned(),
            value: StoredRecord::new().with("values", whole).to_string(),
            shown: format!("{name} = {}", said.join(" and ")),
            differs: false,
        }
    }

    fn target(&self) -> String {
        target_of(self.record, &self.scope, &self.key)
    }
}

/// `definition` with every credential a read of it, or its history, holds back.
pub(super) fn hidden(
    record: ConfigRecord,
    definition: &StoredRecord,
    reports: &ai6::providers::Reports,
) -> StoredRecord {
    let mut visible = definition.clone();
    redact_settings(record, &mut visible, reports);
    redact_family(record, &mut visible);
    visible
}

/// Each setting of `value`, at the dotted keys `at`, with what it holds.
fn settings(at: &str, value: &Value, found: &mut Vec<String>) {
    if let Some(held) = table(value) {
        for entry in held.iter() {
            let key = entry.key();
            let at = if at.is_empty() {
                key.to_owned()
            } else {
                format!("{at}.{key}")
            };
            settings(&at, entry.value(), found);
        }
    } else {
        found.push(format!("{at} = {}", written(value)));
    }
}

/// `value` on one line, its texts quoted with what cannot be seen written out.
fn written(value: &Value) -> String {
    if let Some(text) = text(value) {
        format!("{:?}", without_login(text))
    } else if let Some(items) = TryAsRef::<List>::try_as_ref(value) {
        let items: Vec<String> = items.iter().map(written).collect();
        format!("[{}]", items.join(", "))
    } else if table(value).is_some() {
        let mut found = Vec::new();
        settings("", value, &mut found);
        format!("{{{}}}", found.join(", "))
    } else {
        serde_json::to_string(&guatiao_serde::Serializable::from(value)).unwrap_or_default()
    }
}

/// `text` without what an address in it may hold of a login or a key: the part before its host, and its query.
fn without_login(text: &str) -> String {
    let (scheme, rest) = match text.split_once("://") {
        Some((scheme, rest)) => (format!("{scheme}://"), rest),
        None => (String::new(), text),
    };
    let host_ends = rest.find(['/', '?', '#']).unwrap_or(rest.len());
    let login_ends = match rest[..host_ends].rfind('@') {
        // `git@host:path` holds the name of a user alone.
        Some(at) if scheme.is_empty() && !rest[..at].contains(':') => None,
        Some(at) => Some(at),
        // A password with a slash in it hides the host: what is before is then no port.
        None => rest[..host_ends]
            .rsplit_once(':')
            .filter(|(_, port)| !port.is_empty() && !port.bytes().all(|byte| byte.is_ascii_digit()))
            .and_then(|_| rest.rfind('@')),
    };
    let (login, rest) = match login_ends {
        Some(at) => (format!("{REDACTED}@"), &rest[at + 1..]),
        None => (String::new(), rest),
    };
    let (path, query) = match rest.find('?').filter(|_| !scheme.is_empty()) {
        Some(at) => (&rest[..at], format!("?{REDACTED}")),
        None => (rest, String::new()),
    };
    format!("{scheme}{login}{path}{query}")
}

/// What a save waits for: a yes to these places, as they are now.
#[derive(Debug, Default)]
pub(crate) struct Asks {
    /// What the person reads, a line for each record.
    pub(crate) lines: Vec<String>,
    /// The digest of the places and their values, which the yes gives back; `None` when there is nothing to say yes to.
    pub(crate) approves: Option<String>,
}

impl Asks {
    /// Whether the save may be made: it asks nothing, or `confirm` says yes and `approves` is the digest of what is asked
    /// now.
    pub(crate) fn answered(&self, confirm: bool, approves: Option<&str>) -> bool {
        self.approves
            .as_deref()
            .is_none_or(|asked| confirm && approves == Some(asked))
    }
}

/// What `stood` asks of a person who may read the families `readable`.
pub(super) fn asks(gateway: &Gateway, stood: &[Stands], readable: &BTreeSet<ConfigRecord>) -> Asks {
    Asks {
        lines: each_record(stood, readable)
            .into_iter()
            .map(|(target, places)| {
                format!(
                    "{target}: saving also approves {places}, which was there before, may say where credentials are \
                     sent, and was not saved by anybody with {MANAGE} on {SECRETS} yet"
                )
            })
            .collect(),
        approves: (!stood.is_empty()).then(|| digest(&key(gateway), stood)),
    }
}

/// The lines a save that is made answers of `stood`.
pub(super) fn approved(stood: &[Stands], readable: &BTreeSet<ConfigRecord>) -> Vec<String> {
    each_record(stood, readable)
        .into_iter()
        .map(|(target, places)| format!("{target}: approved {places}, which was there before"))
        .collect()
}

/// The places of `stood` by their names alone, for the audit.
pub(super) fn names(stood: &[Stands]) -> String {
    each(stood, |stands| stands.place.clone())
        .into_iter()
        .map(|(target, places)| format!("{target}: {places}"))
        .collect::<Vec<_>>()
        .join("; ")
}

fn each_record(stood: &[Stands], readable: &BTreeSet<ConfigRecord>) -> Vec<(String, String)> {
    each(stood, |stands| {
        let differs = if stands.differs {
            " (differs from what was last approved)"
        } else {
            ""
        };
        if readable.contains(&stands.record) {
            format!("{}{differs}", stands.shown)
        } else {
            format!(
                "{} (its value is not shown to a person who may not read the {} records){differs}",
                stands.place, stands.record
            )
        }
    })
}

/// Each record of `stood`, as a person reads it, with what `say` says of its places.
fn each(stood: &[Stands], say: impl Fn(&Stands) -> String) -> Vec<(String, String)> {
    let mut found: Vec<(String, Vec<String>)> = Vec::new();
    for stands in stood {
        let (target, said) = (stands.target(), say(stands));
        match found.iter_mut().find(|(seen, _)| *seen == target) {
            Some((_, places)) => places.push(said),
            None => found.push((target, vec![said])),
        }
    }
    found
        .into_iter()
        .map(|(target, places)| (target, places.join(", ")))
        .collect()
}

/// The key of the digests: from the one the gateways share, else this process's own. It leaves no gateway, so a digest
/// tells nobody whether a guess at a value that was not shown is right.
fn key(gateway: &Gateway) -> [u8; 32] {
    static OWN: OnceLock<[u8; 32]> = OnceLock::new();
    gateway
        .relay()
        .and_then(|relay| relay.subkey(APPROVES_LABEL))
        .unwrap_or_else(|| {
            *OWN.get_or_init(|| {
                let mut key = [0u8; 32];
                SystemRandom::new()
                    .fill(&mut key)
                    .expect("the system gives random bytes");
                key
            })
        })
}

/// The digest of `stood` under `key`: every record, place and whole value, in an order of their own.
fn digest(key: &[u8; 32], stood: &[Stands]) -> String {
    let mut stood: Vec<&Stands> = stood.iter().collect();
    stood.sort();
    let mut mac = Hmac::<Sha256>::new_from_slice(key).expect("a key of any length is taken");
    for stands in stood {
        for part in [
            stands.record.name(),
            &stands.scope.as_text(),
            &stands.key,
            &stands.place,
            &stands.value,
        ] {
            mac.update(&(part.len() as u64).to_be_bytes());
            mac.update(part.as_bytes());
        }
    }
    data_encoding::HEXLOWER.encode(&mac.finalize().into_bytes())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_address_is_shown_without_its_login_and_query() {
        for (held, shown) in [
            ("http://proxy.example:3128", "http://proxy.example:3128"),
            (
                "http://me:pass@proxy.example",
                "http://<redacted>@proxy.example",
            ),
            (
                "https://token@git.example/x",
                "https://<redacted>@git.example/x",
            ),
            (
                "http://me:pa/ss@proxy.example",
                "http://<redacted>@proxy.example",
            ),
            (
                "me:pass@proxy.example:3128",
                "<redacted>@proxy.example:3128",
            ),
            (
                "https://a.example/x?key=1",
                "https://a.example/x?<redacted>",
            ),
            (
                "git+https://a.example/wiki@main",
                "git+https://a.example/wiki@main",
            ),
            ("git@a.example:o/n", "git@a.example:o/n"),
            ("/etc/ca.pem", "/etc/ca.pem"),
        ] {
            assert_eq!(without_login(held), shown, "{held}");
        }
    }

    #[test]
    fn the_digest_is_of_every_part_and_of_the_key() {
        let one = |place: &str, value: &str| Stands {
            record: ConfigRecord::Theater,
            scope: ConfigScope::Global,
            key: "lab".to_owned(),
            place: place.to_owned(),
            value: value.to_owned(),
            shown: String::new(),
            differs: false,
        };
        let (a, b) = (one("access", "x"), one("egress", "y"));
        let of = |stood: &[Stands]| digest(&[7; 32], stood);
        assert_eq!(of(&[a.clone(), b.clone()]), of(&[b.clone(), a.clone()]));
        assert_ne!(of(&[a.clone(), b.clone()]), of(std::slice::from_ref(&a)));
        assert_ne!(of(&[one("access", "z")]), of(std::slice::from_ref(&a)));
        assert_ne!(of(&[one("acces", "sx")]), of(std::slice::from_ref(&a)));
        assert_ne!(digest(&[8; 32], std::slice::from_ref(&a)), of(&[a]));
    }
}
