//! Where a secret provider asks: the one reading of its settings that the right to change them, the switch
//! [`ASK_THIS_MACHINE`](super::ASK_THIS_MACHINE) and the policy facts go by.

use std::net::{IpAddr, Ipv4Addr};
use std::path::{Component, Path};
use std::sync::LazyLock;

use guacara_api::SettingUse;
use guatiao::schema::read::Kind;
use guatiao::schema::{FieldRef, SchemaRef};
use guatiao::{List, Map, TryAsRef, Value};
use guatiao_intake::vocab::format;

use crate::directorates::m::mission::is_absolute_anywhere;
use crate::directorates::m::provider_secrets::{
    credential_name, in_place, is_secret, leads_nowhere,
};
use crate::directorates::section_00::denied::DenyList;

/// How deep a schema is read; past it a setting is taken to say where the provider asks.
const DEPTH: usize = 16;
/// The `format`s a schema gives a text that is a path.
const PATH_FORMATS: [&str; 3] = [
    format::FILE_PATH,
    format::NEW_FILE_PATH,
    format::FOLDER_PATH,
];

/// Where a secret provider asks, as its record says it; [`asked_at`] reads it.
#[non_exhaustive]
#[derive(Clone, Default, PartialEq, Eq)]
pub struct AskedAt {
    /// The provider's ID, as `provider`, and each setting that says where it asks, as written or by its default.
    pub says: Map,
    /// The settings no schema declares, any of which may say it; not the texts whose name says they are credentials.
    pub may_say: Map,
    /// Whether what answers may be on this machine: the switch is on, or a setting is a pipe, a socket or a loopback
    /// address.
    pub this_machine: bool,
    /// The files and folders those settings name.
    pub paths: Vec<String>,
}

/// Where the secret provider `provider` asks with `settings`: which program or machine, whose account there, from which
/// file. `schemas` are the ones the hosts report for it, and `asks_here` the switch of its record.
///
/// A setting says it when its schema gives it a use (`x-guacara-use`) or marks it as a destination, and when it is a free
/// text the schema calls neither a secret nor a secret's name: a schema has no other word for a path, a folder or an
/// account. A number or a switch without such a mark says nothing of it.
#[must_use]
pub fn asked_at(provider: &str, asks_here: bool, settings: &Map, schemas: &[&Value]) -> AskedAt {
    let mut asked = AskedAt {
        this_machine: asks_here,
        ..AskedAt::default()
    };
    asked.says.set("provider", provider);
    for entry in settings.iter() {
        let text = TryAsRef::<str>::try_as_ref(entry.value()).is_some();
        if !(text && credential_name(entry.key())) {
            asked.may_say.set(entry.key(), entry.value().clone());
        }
    }
    for schema in schemas {
        let schema = in_place(schema);
        let Some(schema) = SchemaRef::new(&schema) else {
            continue;
        };
        for field in schema.fields() {
            let key = field.key();
            asked.may_say.remove(key);
            if !says_where(&field, 0) {
                continue;
            }
            let Some(value) = settings.get(key).or_else(|| field.default()) else {
                continue;
            };
            asked.says.set(key, value.clone());
            let used = use_of(&field);
            let mut texts = Vec::new();
            texts_of(value, &mut texts);
            for text in texts {
                asked.this_machine |= match used {
                    Some(word) if word == SettingUse::MACHINE_ADDRESS => is_this_machine(text),
                    Some(_) => false,
                    None => is_address(text) && is_this_machine(text),
                };
                if used == Some(SettingUse::MACHINE_IDENTITY)
                    || holds_paths(field.kind(), 0)
                    || (used.is_none() && is_path(text))
                {
                    asked.paths.push(text.to_owned());
                }
            }
        }
    }
    let mut texts = Vec::new();
    for entry in asked.may_say.iter() {
        texts_of(entry.value(), &mut texts);
    }
    asked.this_machine |= texts
        .iter()
        .any(|text| is_address(text) && is_this_machine(text));
    asked.paths.extend(
        texts
            .into_iter()
            .filter(|text| is_path(text))
            .map(str::to_owned),
    );
    asked.paths.sort_unstable();
    asked.paths.dedup();
    asked
}

impl std::fmt::Debug for AskedAt {
    /// The settings by their names alone: one that no schema declares may hold a credential.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let names = |held: &Map| -> Vec<String> {
            held.iter().map(|entry| entry.key().to_owned()).collect()
        };
        f.debug_struct("AskedAt")
            .field("says", &names(&self.says))
            .field("may_say", &names(&self.may_say))
            .field("this_machine", &self.this_machine)
            .field("paths", &self.paths.len())
            .finish()
    }
}

impl AskedAt {
    /// Whether it names a file or a folder that is neither `dir` nor inside it; without a `dir`, any.
    #[must_use]
    pub fn leaves(&self, dir: Option<&Path>) -> bool {
        self.paths.iter().map(Path::new).any(|path| {
            path.components().any(|part| part == Component::ParentDir)
                || dir.is_none_or(|dir| !path.starts_with(dir))
        })
    }
}

/// The word a schema gives the use of `field` with.
fn use_of<'a>(field: &FieldRef<'a>) -> Option<&'a str> {
    field
        .extra(SettingUse::KEY)
        .and_then(TryAsRef::<str>::try_as_ref)
}

/// Whether `field`, or a field inside it, says where its provider asks.
fn says_where(field: &FieldRef<'_>, depth: usize) -> bool {
    if use_of(field).is_some() || field.destination().is_some() || leads_nowhere(field) {
        return true;
    }
    !field.is_secret_name() && !is_secret(field) && kind_says(field.kind(), depth)
}

fn kind_says(kind: Kind<'_>, depth: usize) -> bool {
    let below =
        |value: &Value| FieldRef::new("", value).is_some_and(|field| says_where(&field, depth + 1));
    if depth >= DEPTH {
        return true;
    }
    match kind {
        Kind::Str { .. } | Kind::Unknown(_) => true,
        Kind::List { items, .. } => below(items),
        Kind::MapOf(map) => TryAsRef::<Map>::try_as_ref(map)
            .and_then(|map| map.get("additionalProperties"))
            .is_none_or(below),
        _ => {
            kind.fields().any(|field| says_where(&field, depth + 1))
                || kind
                    .arms()
                    .any(|arm| arm.fields().any(|field| says_where(&field, depth + 1)))
                || kind.alternatives().any(|kind| kind_says(kind, depth + 1))
        }
    }
}

/// Whether a schema calls the texts of `kind` paths.
fn holds_paths(kind: Kind<'_>, depth: usize) -> bool {
    match kind {
        Kind::Str { format, .. } => format.is_some_and(|format| PATH_FORMATS.contains(&format)),
        Kind::List { items, .. } => {
            depth < DEPTH
                && FieldRef::new("", items)
                    .is_some_and(|field| holds_paths(field.kind(), depth + 1))
        }
        _ => depth < DEPTH && kind.alternatives().any(|kind| holds_paths(kind, depth + 1)),
    }
}

/// Every text `value` holds. A secret reference is a table like another: its texts are names, and none is an address or
/// a path of the provider's.
fn texts_of<'a>(value: &'a Value, found: &mut Vec<&'a str>) {
    if let Some(text) = TryAsRef::<str>::try_as_ref(value) {
        found.push(text.trim());
    } else if let Some(items) = TryAsRef::<List>::try_as_ref(value) {
        items.iter().for_each(|item| texts_of(item, found));
    } else if let Some(held) = TryAsRef::<Map>::try_as_ref(value)
        && <crate::bootstrap::SecretRef as guatiao::FromValue>::from_value(value).is_err()
    {
        held.iter().for_each(|entry| texts_of(entry.value(), found));
    }
}

/// Whether `text` is written as a path.
fn is_path(text: &str) -> bool {
    !is_address(text)
        && (is_absolute_anywhere(text)
            || ["~", "./", "../", ".\\", "..\\", "\\"]
                .iter()
                .any(|start| text.starts_with(start))
            || matches!(text, "." | ".."))
}

/// Whether `text` is written as an address: one with its carrier, or a host and a port.
fn is_address(text: &str) -> bool {
    is_door(text)
        || text.contains("://")
        || text.rsplit_once(':').is_some_and(|(host, port)| {
            !host.is_empty() && !port.is_empty() && port.bytes().all(|byte| byte.is_ascii_digit())
        })
}

/// Whether `address` is a pipe or a socket of the machine it is used on.
fn is_door(address: &str) -> bool {
    ["pipe:", "unix:"].iter().any(|carrier| {
        address
            .get(..carrier.len())
            .is_some_and(|start| start.eq_ignore_ascii_case(carrier))
    })
}

/// Whether `address` (`HOST:PORT`, one with its carrier, a pipe or a socket) is one of the machine it is used on. A name
/// that only its resolver leads back to this machine is not told.
pub(super) fn is_this_machine(address: &str) -> bool {
    static LOOPBACK: LazyLock<DenyList> =
        LazyLock::new(|| DenyList::parse(&["loopback"]).unwrap_or_default());

    let address = address.trim();
    if is_door(address) {
        return true;
    }
    let rest = address.split_once("://").map_or(address, |(_, rest)| rest);
    let authority = rest.split(['/', '\\', '?', '#']).next().unwrap_or_default();
    let authority = authority.rsplit('@').next().unwrap_or_default();
    let host = match authority.strip_prefix('[') {
        Some(inner) => inner.split(']').next().unwrap_or_default(),
        // An address of IPv6 without brackets has no port.
        None if authority.parse::<IpAddr>().is_ok() => authority,
        None => authority.split(':').next().unwrap_or_default(),
    };
    let host = host.trim_end_matches('.').to_ascii_lowercase();
    match short_ipv4(&host) {
        Some(short) => LOOPBACK.denies_address(short.into()),
        None => LOOPBACK.denies_name(&host),
    }
}

/// `host` as the systems' resolvers read an IPv4 address of one to four numbers, each decimal, octal (`0`) or
/// hexadecimal (`0x`), the last filling what is left: `127.1`.
fn short_ipv4(host: &str) -> Option<Ipv4Addr> {
    let numbers: Vec<u32> = host
        .split('.')
        .map(|part| {
            let (digits, radix) = match part.strip_prefix("0x") {
                Some("") => return Some(0),
                Some(digits) => (digits, 16),
                None if part.len() > 1 && part.starts_with('0') => (&part[1..], 8),
                None => (part, 10),
            };
            // A sign is none of theirs.
            digits
                .bytes()
                .all(|digit| digit.is_ascii_hexdigit())
                .then(|| u32::from_str_radix(digits, radix).ok())?
        })
        .collect::<Option<_>>()?;
    let (last, first) = numbers.split_last()?;
    if first.len() > 3 {
        return None;
    }
    let mut whole: u32 = 0;
    for (at, number) in first.iter().enumerate() {
        whole |= u32::from(u8::try_from(*number).ok()?) << (24 - 8 * at);
    }
    let left = u32::MAX.checked_shr(8 * u32::try_from(first.len()).ok()?)?;
    (*last <= left).then(|| Ipv4Addr::from(whole | last))
}

#[cfg(test)]
#[path = "asked_tests.rs"]
mod tests;
