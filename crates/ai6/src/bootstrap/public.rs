//! The public `ai6.cfg` beside a web page, written from a host's file by `ai6 config public`.
//!
//! A page can fetch only what is served, and a host's file names files and addresses that are not
//! the public's business. So this is an allow list, and a new key is private until it is named
//! here: the gateway's address and when a page signs in by ticket, and of `[oo]` its tables' numbers
//! and booleans and the text settings `PUBLIC_TEXT` names, the declared choices of look, mode, table density and chat layout, and the lists of
//! origins `PUBLIC_ORIGINS` names. Every other value a person writes under `[oo]` is left out, so a secret
//! filed there by mistake goes no further.

use std::fmt;

use guatiao::{FromValue, Value};
use serde::de::{IgnoredAny, MapAccess, Visitor};
use serde::ser::SerializeMap;
use serde::{Deserialize, Deserializer, Serialize, Serializer};

use super::format::{self, Format, FormatError};
use super::{Bootstrap, SignInByTicket};

/// The text settings under `[oo]` the public file keeps, as `(table, key)`, each a single word.
const PUBLIC_TEXT: [(&str, &str); 1] = [("assets", "cdn")];

/// The lists of origins under `[oo]` the public file keeps, as `(table, key)`: a web page reads
/// them to know which agents it may dial. An entry that could carry a credential keeps the whole
/// list out.
const PUBLIC_ORIGINS: [(&str, &str); 1] = [("agents", "origins")];

/// Why a public file could not be written. It names the key, never the value.
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PublicError {
    /// The `[unex]` key named, `public_origin` or `url`, holds more than an origin, which may be a
    /// credential.
    NotAnOrigin(&'static str),
    /// The document could not be written.
    Format(FormatError),
}

impl fmt::Display for PublicError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NotAnOrigin(key) => write!(
                formatter,
                "[unex] {key} holds a credential, a query or a fragment, which a public file must \
                 not; name the origin alone"
            ),
            Self::Format(error) => error.fmt(formatter),
        }
    }
}

impl std::error::Error for PublicError {}

/// The public file of `bootstrap`, and the keys of `[oo]` it left out.
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PublicFile {
    /// The document, as TOML.
    pub text: String,
    /// Each key under `[oo]` the allow list refused, such as `oo.chat.note`, never its value.
    pub left_out: Vec<String>,
    /// What to write in place of a `theme` the file still has.
    pub instead: Option<String>,
}

/// What to write in place of `[oo.appearance] theme`, when `oo` has it: its value is quoted only when
/// it is one of the themes there were.
// typed-boundary: free-form Outer Office's own `[oo]` settings, read for one key of an earlier form
fn instead_of_theme(oo: &serde_json::Map<String, serde_json::Value>) -> Option<String> {
    let theme = oo.get("appearance")?.get("theme")?;
    Some(
        match theme
            .as_str()
            .and_then(|theme| Some((theme, super::oo::look_and_mode(theme)?)))
        {
            Some((theme, (look, mode))) => format!(
                "[oo.appearance] theme is look and mode now: in place of theme = \"{theme}\" write \
                 look = \"{look}\" and mode = \"{mode}\""
            ),
            None => "[oo.appearance] theme is look and mode now: write look = \"office\" and \
                     mode = \"system\", or others of their choices"
                .to_owned(),
        },
    )
}

/// Whether `url` is an origin with nothing else that could carry a secret.
fn is_plain_origin(url: &str) -> bool {
    let authority = url.split_once("://").map_or(url, |(_, rest)| rest);
    !authority.contains(['@', '?', '#'])
}

/// Whether a text setting is one word: what no credential of any strength looks like in practice,
/// and all the page's text settings take.
fn is_word(text: &str) -> bool {
    !text.is_empty()
        && text
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
}

/// A setting under `[oo]` as the allow list sees it: a number and a boolean are kept, a text or a
/// list of texts is kept when its key says so, and anything else (a table) is only named.
#[derive(Deserialize, Serialize)]
#[serde(untagged)]
enum Setting {
    Flag(bool),
    Number(serde_json::Number),
    Text(String),
    Texts(Vec<String>),
    #[serde(skip_serializing)]
    Other(IgnoredAny),
}

/// What an `[oo]` entry holds: a table of settings, or something that is not a table.
#[derive(Deserialize)]
#[serde(untagged)]
enum Entry {
    Table(Ordered<Setting>),
    Other(IgnoredAny),
}

/// What a file served as the public one holds under one name at its top.
#[derive(Deserialize)]
#[serde(untagged)]
enum Section {
    Table(Ordered<Member>),
    Other(IgnoredAny),
}

/// What a section of such a file holds under one name.
#[derive(Deserialize)]
#[serde(untagged)]
enum Member {
    Table(Ordered<Setting>),
    Text(String),
    Other(IgnoredAny),
}

/// Members in the order the file wrote them.
struct Ordered<T>(Vec<(String, T)>);

impl<T> Default for Ordered<T> {
    fn default() -> Self {
        Self(Vec::new())
    }
}

impl<'de, T: Deserialize<'de>> Deserialize<'de> for Ordered<T> {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct Members<T>(std::marker::PhantomData<T>);
        impl<'de, T: Deserialize<'de>> Visitor<'de> for Members<T> {
            type Value = Ordered<T>;

            fn expecting(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
                formatter.write_str("a table")
            }

            fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Self::Value, A::Error> {
                let mut members = Vec::new();
                while let Some(member) = map.next_entry::<String, T>()? {
                    members.push(member);
                }
                Ok(Ordered(members))
            }
        }
        deserializer.deserialize_map(Members(std::marker::PhantomData))
    }
}

impl<T: Serialize> Serialize for Ordered<T> {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let mut map = serializer.serialize_map(Some(self.0.len()))?;
        for (key, value) in &self.0 {
            map.serialize_entry(key, value)?;
        }
        map.end()
    }
}

/// The public file: the gateway's address and the `[oo]` tables that remain.
#[derive(Serialize)]
struct PublicDocument {
    #[serde(skip_serializing_if = "Option::is_none")]
    unex: Option<PublicUnex>,
    #[serde(skip_serializing_if = "Ordered::is_empty")]
    oo: Ordered<Ordered<Setting>>,
}

#[derive(Serialize)]
struct PublicUnex {
    #[serde(skip_serializing_if = "Option::is_none")]
    url: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    negotiate: Option<&'static str>,
}

impl<T> Ordered<T> {
    fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
}

/// Whether the allow list keeps `key` of the `[oo]` table `name`, holding `setting`.
fn setting_allowed(name: &str, key: &str, setting: &Setting) -> bool {
    match setting {
        Setting::Number(_) | Setting::Flag(_) => true,
        Setting::Text(text) => match (name, key) {
            ("appearance", "look") => {
                super::oo::OoLook::from_value(&Value::from(text.as_str())).is_ok()
            }
            ("appearance", "mode") => {
                super::oo::OoMode::from_value(&Value::from(text.as_str())).is_ok()
            }
            ("appearance", "table_density") => {
                super::oo::OoTableDensity::from_value(&Value::from(text.as_str())).is_ok()
            }
            ("chat", "layout") => {
                super::oo::OoChatLayout::from_value(&Value::from(text.as_str())).is_ok()
            }
            _ => PUBLIC_TEXT.contains(&(name, key)) && is_word(text),
        },
        Setting::Texts(origins) => {
            PUBLIC_ORIGINS.contains(&(name, key))
                && origins.iter().all(|origin| is_plain_origin(origin))
        }
        Setting::Other(_) => false,
    }
}

/// What the allow list keeps of one `[oo]` table.
fn public_table(
    name: &str,
    table: Ordered<Setting>,
    left_out: &mut Vec<String>,
) -> Ordered<Setting> {
    let mut kept = Vec::new();
    for (key, setting) in table.0 {
        if setting_allowed(name, &key, &setting) {
            kept.push((key, setting));
        } else {
            left_out.push(format!("oo.{name}.{key}"));
        }
    }
    Ordered(kept)
}

/// Writes the public file of `bootstrap`. Its `[unex] url` is the host's `[unex] public_origin`,
/// the address browsers reach the gateway at, else the host's `[unex] url`.
///
/// # Errors
///
/// [`PublicError::NotAnOrigin`] when the address it would write holds a credential, a query or a
/// fragment.
pub fn public_file(bootstrap: &Bootstrap) -> Result<PublicFile, PublicError> {
    let address = match (&bootstrap.unex.public_origin, &bootstrap.unex.url) {
        (Some(origin), _) => Some(("public_origin", origin)),
        (None, Some(url)) => Some(("url", url)),
        (None, None) => None,
    };
    let url = match address {
        Some((key, url)) if !is_plain_origin(url) => return Err(PublicError::NotAnOrigin(key)),
        Some((_, url)) => Some(url.clone()),
        None => None,
    };
    let negotiate = bootstrap.unex.negotiate.map(SignInByTicket::as_str);
    let unex = (url.is_some() || negotiate.is_some()).then_some(PublicUnex { url, negotiate });
    let mut left_out = Vec::new();
    let mut oo = Vec::new();
    for (name, entry) in &bootstrap.oo {
        // `oo` is held as written: a table of tables is read as the settings it holds.
        let Ok(Entry::Table(table)) = Entry::deserialize(entry.clone()) else {
            left_out.push(format!("oo.{name}"));
            continue;
        };
        let kept = public_table(name, table, &mut left_out);
        if !kept.is_empty() {
            oo.push((name.clone(), kept));
        }
    }
    let document = PublicDocument {
        unex,
        oo: Ordered(oo),
    };
    let text = format::to_string(Format::Toml, &document).map_err(PublicError::Format)?;
    Ok(PublicFile {
        text,
        left_out,
        instead: instead_of_theme(&bootstrap.oo),
    })
}

/// Why a file served as the public `ai6.cfg` is not one. Each says which key, or what kind of
/// answer; none carries a value or any of the text it could not read.
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CheckError {
    /// An HTML page: the web server answered with its app page, not the file.
    AppPage,
    /// Text that is not UTF-8 or does not read as TOML.
    Unreadable,
    /// Keys the allow list would not write, each as a dotted path such as `oo.chat.token`.
    Refused(Vec<String>),
}

impl fmt::Display for CheckError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::AppPage => formatter.write_str(
                "the answer is an HTML page, not the public config: check the web server's \
                 fallback for ai6.cfg",
            ),
            Self::Unreadable => formatter.write_str("the text does not read as TOML"),
            Self::Refused(keys) => write!(
                formatter,
                "not on the public allow list: {}",
                keys.join(", ")
            ),
        }
    }
}

impl std::error::Error for CheckError {}

/// Checks `served`, the bytes a web server answers for the public `ai6.cfg` with `content_type`,
/// against the allow list [`public_file`] writes by. Returns how many keys it holds.
///
/// # Errors
///
/// [`CheckError::AppPage`] for an HTML content type or text that starts with `<`,
/// [`CheckError::Unreadable`] for text that is not a TOML document, and
/// [`CheckError::Refused`] naming every key [`public_file`] would leave out (and any section it
/// would not write at all).
pub fn check_public(served: &[u8], content_type: Option<&str>) -> Result<usize, CheckError> {
    let html_type = content_type.is_some_and(|kind| {
        let kind = kind.to_ascii_lowercase();
        kind.contains("text/html") || kind.contains("application/xhtml+xml")
    });
    if html_type {
        return Err(CheckError::AppPage);
    }
    let text = std::str::from_utf8(served).map_err(|_| CheckError::Unreadable)?;
    if text
        .trim_start_matches('\u{feff}')
        .trim_start()
        .starts_with('<')
    {
        return Err(CheckError::AppPage);
    }
    let sections: Ordered<Section> =
        format::from_str(Format::Toml, text).map_err(|_| CheckError::Unreadable)?;
    let mut kept = 0;
    let mut refused = Vec::new();
    for (section, held) in sections.0 {
        match (section.as_str(), held) {
            ("unex", Section::Table(members)) => {
                for (key, member) in members.0 {
                    match member {
                        Member::Text(url) if key == "url" && is_plain_origin(&url) => kept += 1,
                        Member::Text(when)
                            if key == "negotiate"
                                && SignInByTicket::from_value(&Value::from(when.as_str()))
                                    .is_ok() =>
                        {
                            kept += 1;
                        }
                        _ => refused.push(format!("unex.{key}")),
                    }
                }
            }
            ("oo", Section::Table(tables)) => {
                for (name, member) in tables.0 {
                    let Member::Table(table) = member else {
                        refused.push(format!("oo.{name}"));
                        continue;
                    };
                    for (key, setting) in &table.0 {
                        if setting_allowed(&name, key, setting) {
                            kept += 1;
                        } else {
                            refused.push(format!("oo.{name}.{key}"));
                        }
                    }
                }
            }
            _ => refused.push(section),
        }
    }
    if refused.is_empty() {
        Ok(kept)
    } else {
        refused.sort();
        Err(CheckError::Refused(refused))
    }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;
    use std::path::Path;

    use serde_json::Value;

    use super::*;

    /// A value a person could keep in a file, and what no public file may hold.
    const PLANTED: &str = "pl4nted-s3cret-value";

    /// Every section filled, with [`PLANTED`] wherever a person could put a value.
    fn whole() -> String {
        format!(
            r#"
[provider]
location = "postgres://user:{PLANTED}@db/ai6"
password = {{ provider = "inline", value = "{PLANTED}" }}
poll = 5

[registry]
location = "postgres://user:{PLANTED}@db/registry"
password = {{ provider = "file", key = "{PLANTED}" }}
headquarters_lease = 60


[unex]
url = "http://{PLANTED}.internal:7082"
ca_file = "{PLANTED}.pem"
negotiate = "after_success"
spn = "HTTP/{PLANTED}"
station_token = {{ provider = "inline", value = "{PLANTED}" }}
listen = "127.0.0.1:7082"
public_origin = "https://ai6.example"
proxy_secret = {{ provider = "inline", value = "{PLANTED}" }}
proxy_secret_min_bytes = 32
state_dir = "/{PLANTED}"

[unex.plugins]
paths = ["/{PLANTED}"]
profile = "strict"

[unex.access]
chief = ["account:{PLANTED}"]

[unex.pages]
dir = "/{PLANTED}"
origin = "https://{PLANTED}.example"
listen = "127.0.0.1:7083"

[station]
id = "{PLANTED}"
state_dir = "/{PLANTED}"
listen = "127.0.0.1:7081"

[station.plugins]
paths = ["/{PLANTED}"]
profile = "strict"

[station.identity]
dir = "/{PLANTED}"

[station.secrets]
dir = "/{PLANTED}"

[oo]
note = "{PLANTED}"

[oo.appearance]
look = "dossier"
mode = "dark"
note = "{PLANTED}"

[oo.assets]
cdn = "none"

[oo.chat]
width = 400
token = "{PLANTED}"
nested = {{ value = "{PLANTED}" }}
listed = ["{PLANTED}"]

[oo.refresh]
runs = 3

[oo.limits]
reason_chars = 512
"#
        )
    }

    fn bootstrap(text: &str) -> Bootstrap {
        format::read(Path::new("ai6.cfg"), text).unwrap()
    }

    /// Every key of a document, as a dotted path.
    fn keys_of(value: &Value, path: &str, found: &mut BTreeSet<String>) {
        if let Value::Object(map) = value {
            for (key, value) in map {
                let at = if path.is_empty() {
                    key.clone()
                } else {
                    format!("{path}.{key}")
                };
                keys_of(value, &at, found);
                if !value.is_object() {
                    found.insert(at);
                }
            }
        }
    }

    #[test]
    fn the_public_file_holds_no_key_outside_the_allow_list_from_a_file_with_every_section_filled() {
        let public = public_file(&bootstrap(&whole())).unwrap();
        assert!(!public.text.contains(PLANTED), "{}", public.text);
        let document: Value = format::from_str(Format::Toml, &public.text).unwrap();
        let mut found = BTreeSet::new();
        keys_of(&document, "", &mut found);
        let expected: BTreeSet<String> = [
            "unex.url",
            "unex.negotiate",
            "oo.appearance.look",
            "oo.appearance.mode",
            "oo.assets.cdn",
            "oo.chat.width",
            "oo.refresh.runs",
            "oo.limits.reason_chars",
        ]
        .map(str::to_owned)
        .into();
        assert_eq!(found, expected, "{}", public.text);
        for key in [
            "oo.note",
            "oo.appearance.note",
            "oo.chat.token",
            "oo.chat.nested",
            "oo.chat.listed",
        ] {
            assert!(public.left_out.iter().any(|left| left == key), "{key}");
        }
        assert!(
            !format!("{public:?}").contains(PLANTED),
            "what it left out is named, not quoted"
        );
    }

    #[test]
    fn the_public_file_reads_back_as_a_bootstrap_file() {
        let public = public_file(&bootstrap(&whole())).unwrap();
        let read = bootstrap(&public.text);
        assert_eq!(read.unex.url.as_deref(), Some("https://ai6.example"));
        assert_eq!(read.unex.station_token, None);
        assert_eq!(read.unex.negotiate, Some(SignInByTicket::AfterSuccess));
        assert_eq!(read.unex.spn, None);
        assert!(check_public(public.text.as_bytes(), None).is_ok());
        assert_eq!(read.provider.password, None);
    }

    #[test]
    fn a_text_setting_that_is_not_a_word_stays_private() {
        let public = public_file(&bootstrap(&format!(
            "[oo.appearance]\nlook = \"{PLANTED} and more\"\nmode = \"{PLANTED}\"\n"
        )))
        .unwrap();
        assert!(!public.text.contains(PLANTED), "{}", public.text);
        assert_eq!(
            public.left_out,
            ["oo.appearance.look", "oo.appearance.mode"]
        );
    }

    #[test]
    fn a_theme_is_left_out_and_what_to_write_instead_is_said() {
        let said = |theme: &str| {
            let public = public_file(&bootstrap(&format!(
                "[oo.appearance]\ntheme = \"{theme}\"\n"
            )))
            .unwrap();
            assert_eq!(public.left_out, ["oo.appearance.theme"]);
            assert_eq!(public.text.trim(), "");
            public.instead.unwrap()
        };
        let dusk = said("dusk");
        assert!(
            dusk.contains("look = \"dossier\" and mode = \"dark\""),
            "{dusk}"
        );
        let other = said(PLANTED);
        assert!(!other.contains(PLANTED), "{other}");
        assert!(other.contains("look = \"office\""), "{other}");
        assert_eq!(public_file(&bootstrap(&whole())).unwrap().instead, None);
    }

    #[test]
    fn public_chat_layout_and_table_density_keep_only_declared_choices() {
        let public = public_file(&bootstrap(&format!(
            "[oo.appearance]\ntable_density = \"compact\"\n[oo.chat]\nlayout = \"docked\"\nlast_conversation = \"{PLANTED}\"\n"
        )))
        .unwrap();
        assert!(!public.text.contains(PLANTED));
        assert_eq!(public.left_out, ["oo.chat.last_conversation"]);
        let read = bootstrap(&public.text);
        assert_eq!(read.oo["appearance"]["table_density"], "compact");
        assert_eq!(read.oo["chat"]["layout"], "docked");
        let invalid = public_file(&bootstrap(&format!(
            "[oo.appearance]\ntable_density = \"{PLANTED}\"\n[oo.chat]\nlayout = \"{PLANTED}\"\n"
        )))
        .unwrap();
        assert!(!invalid.text.contains(PLANTED));
        assert_eq!(
            invalid.left_out,
            ["oo.appearance.table_density", "oo.chat.layout"]
        );
    }

    #[test]
    fn the_origins_a_web_page_may_dial_agents_at_come_through_as_a_list() {
        let public = public_file(&bootstrap(
            "[oo.agents]\norigins = [\"wss://a.example\", \"ws://b.example:9\"]\nunverified = true\n",
        ))
        .unwrap();
        assert!(public.left_out.is_empty(), "{:?}", public.left_out);
        let read = bootstrap(&public.text);
        assert_eq!(
            read.oo["agents"]["origins"],
            serde_json::json!(["wss://a.example", "ws://b.example:9"]),
            "{}",
            public.text
        );
        assert_eq!(read.oo["agents"]["unverified"], true);
    }

    #[test]
    fn a_list_that_is_not_origins_or_could_carry_a_credential_stays_private() {
        let public = public_file(&bootstrap(&format!(
            "[oo.agents]\norigins = [\"wss://user:{PLANTED}@a.example\"]\n[oo.chat]\nlisted = [\"{PLANTED}\"]\n"
        )))
        .unwrap();
        assert!(!public.text.contains(PLANTED), "{}", public.text);
        assert_eq!(public.left_out, ["oo.agents.origins", "oo.chat.listed"]);
    }

    #[test]
    fn a_url_that_could_carry_a_credential_is_refused_and_not_quoted() {
        for url in [
            format!("https://user:{PLANTED}@ai6.example"),
            format!("https://ai6.example/?token={PLANTED}"),
            format!("https://ai6.example/#{PLANTED}"),
        ] {
            for key in ["url", "public_origin"] {
                let refused =
                    public_file(&bootstrap(&format!("[unex]\n{key} = \"{url}\"\n"))).unwrap_err();
                assert_eq!(refused, PublicError::NotAnOrigin(key));
                assert!(!format!("{refused} {refused:?}").contains(PLANTED));
            }
        }
    }

    #[test]
    fn the_page_reaches_the_gateway_at_its_public_origin_not_the_host_s_own_address() {
        let public = public_file(&bootstrap(
            "[unex]\nurl = \"http://127.0.0.1:7082\"\npublic_origin = \"https://ai6.example\"\n",
        ))
        .unwrap();
        assert_eq!(
            bootstrap(&public.text).unex.url.as_deref(),
            Some("https://ai6.example")
        );
        assert!(!public.text.contains("127.0.0.1"), "{}", public.text);

        // With no public origin, the host's address is the one there is.
        let public = public_file(&bootstrap("[unex]\nurl = \"https://ai6.example\"\n")).unwrap();
        assert_eq!(
            bootstrap(&public.text).unex.url.as_deref(),
            Some("https://ai6.example")
        );
    }

    /// What `[oo]` can hold, written out as the file the page fetches.
    #[test]
    fn the_public_file_is_written_as_recorded() {
        let mut text = String::new();
        for source in [
            whole(),
            "[unex]\nurl = \"https://ai6.example\"\n[oo]\nflat = 1\nlist = [1]\n[oo.zeta]\nb = true\na = 1.5\nn = -3\nbig = 18446744073709551615\ntheme = \"x\"\nflag = false\n[oo.alpha]\nz = 2\ny = [1, 2]\nx = { k = 1 }\nname = \"v\"\n[oo.appearance]\nlook = \"two words\"\nmode = \"light\"\n[oo.assets]\ncdn = \"ok_word-1\"\nother = \"ok\"\n".to_owned(),
            "[station]\nid = \"a\"\n".to_owned(),
        ] {
            let public = public_file(&bootstrap(&source)).unwrap();
            text.push_str(&format!(
                "== text\n{}== left out\n{:?}\n",
                public.text, public.left_out
            ));
        }
        crate::golden::check("bootstrap_public_files.txt", &text);
    }
    #[test]
    fn a_file_with_nothing_public_writes_an_empty_document() {
        let public = public_file(&bootstrap("[station]\nid = \"a\"\n")).unwrap();
        assert_eq!(public.text.trim(), "");
    }

    #[test]
    fn the_check_accepts_what_the_writer_writes() {
        let public = public_file(&bootstrap(&whole())).unwrap();
        let kept = check_public(public.text.as_bytes(), Some("text/plain")).unwrap();
        assert_eq!(kept, 8, "{}", public.text);
        assert_eq!(check_public(b"", None), Ok(0));
    }

    #[test]
    fn the_check_refuses_an_html_page_by_its_type_or_its_first_character() {
        let page = b"<!DOCTYPE html><html><body>app</body></html>";
        assert_eq!(check_public(page, None), Err(CheckError::AppPage));
        assert_eq!(
            check_public(
                b"[unex]\nurl = \"https://ai6.example\"\n",
                Some("Text/HTML; charset=utf-8")
            ),
            Err(CheckError::AppPage)
        );
        assert_eq!(check_public(b"\n  <html>", None), Err(CheckError::AppPage));
        assert!(
            CheckError::AppPage
                .to_string()
                .contains("check the web server's fallback")
        );
    }

    #[test]
    fn the_check_refuses_unreadable_text_without_quoting_it() {
        for served in [
            format!("[oo.chat\ntoken = \"{PLANTED}\"\n").into_bytes(),
            format!("token = {PLANTED}\n").into_bytes(),
            vec![0xff, 0xfe, 0x00],
        ] {
            let error = check_public(&served, None).unwrap_err();
            assert_eq!(error, CheckError::Unreadable);
            let said = format!("{error} {error:?}");
            assert!(!said.contains(PLANTED), "{said}");
        }
    }

    #[test]
    fn the_check_names_each_key_outside_the_allow_list_and_never_a_value() {
        let served = format!(
            r#"
[unex]
url = "https://ai6.example"
station_token = "{PLANTED}"

[oo.chat]
width = 420
token = "{PLANTED}"

[oo.appearance]
look = "dossier"
mode = "dark"
note = "{PLANTED} with words"

[provider]
password = "{PLANTED}"
"#
        );
        let error = check_public(served.as_bytes(), None).unwrap_err();
        assert_eq!(
            error,
            CheckError::Refused(
                [
                    "oo.appearance.note",
                    "oo.chat.token",
                    "provider",
                    "unex.station_token"
                ]
                .map(str::to_owned)
                .into()
            )
        );
        let said = format!("{error} {error:?}");
        assert!(!said.contains(PLANTED), "{said}");
        assert!(said.contains("oo.chat.token"), "{said}");
    }

    /// The contract with Outer Office, whose tests read this file.
    #[test]
    fn the_app_s_copy_of_a_public_file_is_current() {
        let examples = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples/config/ai6.cfg");
        let text = std::fs::read_to_string(examples).unwrap();
        let written = public_file(&bootstrap(&text)).unwrap().text;
        let copy = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../clients/outer-office/test/fixtures/public_ai6.cfg");
        if std::env::var_os("AI6_WRITE_PUBLIC_FIXTURE").is_some() {
            std::fs::write(&copy, &written).unwrap();
        }
        assert_eq!(std::fs::read_to_string(copy).unwrap(), written);
    }
}
