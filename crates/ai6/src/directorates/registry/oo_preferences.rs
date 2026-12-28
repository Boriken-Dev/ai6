//! Personal Outer Office preferences, keyed by the directory's person ID.

use std::collections::BTreeSet;
use std::path::PathBuf;
use std::sync::{Mutex, PoisonError};
use std::{fs, io};

use serde::Serialize;

use crate::bootstrap::oo::{OoSettings, look_and_mode};
use crate::directorates::m::records;
use crate::wire::{OpaqueJson, Ordered};

use super::principals::PrincipalRecord;
use super::store::FileRegistry;

/// The tables of `[oo]` as written, or the keys of one, in the order written.
type Members = Ordered<OpaqueJson>;

/// The keys of `[oo.chat]` whose values are checked against each other.
const CHAT_WIDTHS: [&str; 3] = ["width", "min_width", "max_width"];

/// Where a record that is no JSON object is kept, as text. No version has a table of this name.
const UNREAD: &str = "unread_record";

/// A validated `[oo]` definition. It keeps the keys the person actually set, in the order they
/// set them, so newly added settings can still take their defaults.
///
/// A stored record may hold a key this version does not know, or a value it does not take, because
/// another version wrote it. Such a key is not in force, is kept as written, and goes back into the
/// store with whatever the person saves next. So does a record that cannot be read at all, as text
/// in `unread_record`, and nothing of it is in force.
#[derive(Debug, Clone, PartialEq)]
pub struct OoPreferences {
    /// What is in force: every table and key of it is one [`OoSettings`] reads.
    written: Members,
    /// What this version cannot read, by table: the whole of a table it does not know, and of
    /// another the keys it does not take.
    kept: Members,
    /// Whether the record held a `theme`, which is read as `look` and `mode`.
    moved: bool,
}

impl OoPreferences {
    /// Reads the personal settings as a JSON object.
    ///
    /// # Errors
    ///
    /// Refuses invalid settings and `[oo.assets]`, which selects the web engine and fonts
    /// before the browser establishes the person's identity.
    pub fn from_json(definition: impl Serialize) -> Result<Self, String> {
        let definition = OpaqueJson::capture(definition).map_err(|error| error.to_string())?;
        let written = members(&definition)?;
        if written.get("assets").is_some() {
            return Err("oo.assets is set by the deployment before sign-in".to_owned());
        }
        OoSettings::from_json(serde::de::IntoDeserializer::into_deserializer(
            definition.as_deserializer(),
        ))?;
        Ok(Self {
            written,
            kept: Members::default(),
            moved: false,
        })
    }

    /// The validated definition as written, without what this version cannot read.
    pub fn into_json(self) -> OpaqueJson {
        OpaqueJson::capture(self.written).unwrap_or_default()
    }

    /// Whether the stored record still holds the `theme` these preferences read as `look` and
    /// `mode`. Saving them writes those two in its place.
    pub fn moved(&self) -> bool {
        self.moved
    }

    /// The record as it is stored: what is in force and what is kept.
    pub(super) fn text(&self) -> String {
        serde_json::to_string(&self.record()).unwrap_or_default()
    }

    /// Reads a stored record. A key this version cannot read costs that key, and a record that is
    /// no JSON object all of it; the log names each once.
    pub(super) fn read(text: &str) -> Self {
        let mut record = serde_json::from_str(text)
            .map_err(|error| error.to_string())
            .and_then(|json: OpaqueJson| members(&json))
            .unwrap_or_else(|_| {
                let mut unread = Members::default();
                unread.set(UNREAD, OpaqueJson::capture(text).unwrap_or_default());
                unread
            });
        let moved = move_theme(&mut record);
        let mut read = Self::sorted(record);
        read.moved = moved;
        static SAID: Mutex<BTreeSet<String>> = Mutex::new(BTreeSet::new());
        let fresh = read.unsaid(&mut SAID.lock().unwrap_or_else(PoisonError::into_inner));
        if !fresh.is_empty() {
            tracing::warn!(
                "stored Outer Office settings hold keys this version cannot read; they are kept \
                 as written and their defaults are in force: {}",
                fresh.join(", ")
            );
        }
        read
    }

    /// These preferences saved over `stored`: they replace what was in force there, and what this
    /// version could not read stays, unless they set it.
    pub(super) fn over(&self, stored: Option<&Self>) -> Self {
        let mut saved = self.clone();
        saved.moved = false;
        for (table, held) in stored.into_iter().flat_map(|stored| stored.kept.iter()) {
            let Some(set) = saved.written.get(table) else {
                saved.kept.set(table, held.clone());
                continue;
            };
            let (Ok(set), Ok(keys)) = (members(set), members(held)) else {
                continue;
            };
            for (key, value) in keys.iter().filter(|(key, _)| set.get(key).is_none()) {
                put_key(&mut saved.kept, table, key, value.clone());
            }
        }
        // A width kept from before must not make one the person sets now unreadable.
        if Self::sorted(saved.record()).written != self.written {
            for key in CHAT_WIDTHS {
                take_key(&mut saved.kept, "chat", key);
            }
        }
        saved
    }

    /// Sorts a stored record into what this version reads and what it only keeps.
    fn sorted(record: Members) -> Self {
        let mut sorted = Self {
            written: Members::default(),
            kept: Members::default(),
            moved: false,
        };
        for (table, held) in record.iter() {
            if table != "assets" && declared(table, held) {
                sorted.written.set(table, held.clone());
                continue;
            }
            let known = table != "assets" && declared(table, &object(Members::default()));
            let (true, Ok(keys)) = (known, members(held)) else {
                sorted.kept.set(table, held.clone());
                continue;
            };
            for (key, value) in keys.iter() {
                let mut alone = Members::default();
                alone.set(key, value.clone());
                let into = if declared(table, &object(alone)) {
                    &mut sorted.written
                } else {
                    &mut sorted.kept
                };
                put_key(into, table, key, value.clone());
            }
        }
        for unfit in [&CHAT_WIDTHS[..1], &CHAT_WIDTHS[1..]] {
            if OoSettings::from_json(serde::de::IntoDeserializer::into_deserializer(
                object(sorted.written.clone()).as_deserializer(),
            ))
            .is_ok()
            {
                break;
            }
            for key in unfit {
                if let Some(value) = take_key(&mut sorted.written, "chat", key) {
                    put_key(&mut sorted.kept, "chat", key, value);
                }
            }
        }
        sorted
    }

    /// What is in force and what is kept, as one record.
    fn record(&self) -> Members {
        let mut record = self.written.clone();
        for (table, held) in self.kept.iter() {
            match (record.get(table).is_some(), members(held)) {
                (true, Ok(keys)) => {
                    for (key, value) in keys.iter() {
                        put_key(&mut record, table, key, value.clone());
                    }
                }
                _ => record.set(table, held.clone()),
            }
        }
        record
    }

    /// The names of what is kept that `said` does not hold yet, which it holds from now on.
    fn unsaid(&self, said: &mut BTreeSet<String>) -> Vec<String> {
        let mut names = Vec::new();
        for (table, held) in self.kept.iter() {
            match members(held) {
                Ok(keys) if declared(table, &object(Members::default())) => {
                    names.extend(keys.iter().map(|(key, _)| format!("oo.{table}.{key}")));
                }
                _ => names.push(format!("oo.{table}")),
            }
        }
        names.retain(|name| said.insert(name.clone()));
        names
    }
}

/// The members of a JSON object.
fn members(json: &OpaqueJson) -> Result<Members, String> {
    if !json.is_object() {
        return Err("Outer Office settings must be an object".to_owned());
    }
    json.clone().decode().map_err(|error| error.to_string())
}

fn object(members: Members) -> OpaqueJson {
    OpaqueJson::capture(members).unwrap_or_default()
}

/// Whether [`OoSettings`] knows `[oo.table]` and takes everything `held` has in it, each key by
/// itself.
fn declared(table: &str, held: &OpaqueJson) -> bool {
    let mut alone = Members::default();
    alone.set(table, held.clone());
    records::from_written::<OoSettings>(&object(alone)).is_ok()
}

/// Puts `look` and `mode` in place of the `theme` of `[oo.appearance]`, and says whether there was
/// one. A record that has all three was last written by a version that knows `theme` alone.
fn move_theme(record: &mut Members) -> bool {
    let Some(theme) = take_key(record, "appearance", "theme") else {
        return false;
    };
    let theme: Option<String> = theme.decode().ok();
    if let Some((look, mode)) = theme.as_deref().and_then(look_and_mode) {
        for (key, value) in [("look", look), ("mode", mode)] {
            put_key(
                record,
                "appearance",
                key,
                OpaqueJson::capture(value).unwrap_or_default(),
            );
        }
    }
    true
}

/// Sets `key` of `table`, in its place.
fn put_key(into: &mut Members, table: &str, key: &str, value: OpaqueJson) {
    let mut keys = into
        .get(table)
        .and_then(|held| members(held).ok())
        .unwrap_or_default();
    keys.set(key, value);
    into.set(table, object(keys));
}

/// Takes `key` out of `table`, and the table with its last key.
fn take_key(from: &mut Members, table: &str, key: &str) -> Option<OpaqueJson> {
    let mut keys = members(from.get(table)?).ok()?;
    let value = keys.remove(key)?;
    if keys.is_empty() {
        from.remove(table);
    } else {
        from.set(table, object(keys));
    }
    Some(value)
}

/// The preferences a person has saved for Outer Office.
pub trait OoPreferenceStore {
    /// Reads `person`'s preferences, if they have a record. Of one that cannot be read nothing is
    /// in force.
    ///
    /// # Errors
    ///
    /// I/O errors.
    fn oo_preferences(&self, person: &str) -> io::Result<Option<OoPreferences>>;

    /// Atomically replaces `person`'s preferences. What the stored record holds that this version
    /// cannot read stays in it, the whole of one that is no JSON object included, here and in [`compare_oo_preferences`](Self::compare_oo_preferences).
    ///
    /// # Errors
    ///
    /// I/O errors.
    fn put_oo_preferences(&self, person: &str, preferences: &OoPreferences) -> io::Result<()>;

    /// Replaces the preferences only when they still equal `expected` (including no record).
    ///
    /// # Errors
    ///
    /// I/O errors.
    fn compare_oo_preferences(
        &self,
        person: &str,
        expected: Option<&OoPreferences>,
        preferences: &OoPreferences,
    ) -> io::Result<bool>;
}

impl FileRegistry {
    fn oo_preferences_path(&self, person: &str) -> PathBuf {
        self.root
            .join("oo-preferences")
            .join(format!("{}.json", PrincipalRecord::key(person)))
    }
}

impl OoPreferenceStore for FileRegistry {
    fn oo_preferences(&self, person: &str) -> io::Result<Option<OoPreferences>> {
        match fs::read(self.oo_preferences_path(person)) {
            Ok(text) => Ok(Some(OoPreferences::read(&String::from_utf8_lossy(&text)))),
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
            Err(error) => Err(error),
        }
    }

    fn put_oo_preferences(&self, person: &str, preferences: &OoPreferences) -> io::Result<()> {
        let _lock = self.lock()?;
        let stored = self.oo_preferences(person)?;
        self.write_atomic(
            &self.oo_preferences_path(person),
            preferences.over(stored.as_ref()).text().as_bytes(),
        )
    }

    fn compare_oo_preferences(
        &self,
        person: &str,
        expected: Option<&OoPreferences>,
        preferences: &OoPreferences,
    ) -> io::Result<bool> {
        let _lock = self.lock()?;
        let stored = self.oo_preferences(person)?;
        if stored.as_ref() != expected {
            return Ok(false);
        }
        self.write_atomic(
            &self.oo_preferences_path(person),
            preferences.over(stored.as_ref()).text().as_bytes(),
        )?;
        Ok(true)
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;
    use crate::directorates::registry::suite::{Store, backend_tests};

    fn oo_preferences_survive_reopen_and_stay_with_their_person(store: &dyn Store) {
        let old = store.handle();
        old.note_principal(&crate::PrincipalRecord::new("other", "Other", 1.0))
            .unwrap();
        assert!(old.oo_preferences("directory/person").unwrap().is_none());
        let first = OoPreferences::from_json(json!({"appearance": {"look": "office"}})).unwrap();
        old.put_oo_preferences("directory/person", &first).unwrap();
        let again = store.handle();
        assert_eq!(
            again.oo_preferences("directory/person").unwrap(),
            Some(first)
        );
        assert!(again.oo_preferences("other").unwrap().is_none());
        assert_eq!(again.principal("other").unwrap().unwrap().name, "Other");
        let second = OoPreferences::from_json(json!({"pages": {"audit": 30}})).unwrap();
        again
            .put_oo_preferences("directory/person", &second)
            .unwrap();
        assert_eq!(
            old.oo_preferences("directory/person").unwrap(),
            Some(second)
        );
        assert!(old.oo_preferences("other").unwrap().is_none());
    }

    fn oo_preferences_compare_and_replace(store: &dyn Store) {
        let first = store.handle();
        let other = store.handle();
        let light = OoPreferences::read(r#"{"appearance":{"look":"office","backdrop":false}}"#);
        let dusk = OoPreferences::read(r#"{"appearance":{"look":"dossier"}}"#);
        assert!(
            first
                .compare_oo_preferences("person", None, &light)
                .unwrap()
        );
        assert!(!other.compare_oo_preferences("person", None, &dusk).unwrap());
        assert_eq!(other.oo_preferences("person").unwrap(), Some(light.clone()));
        assert!(
            other
                .compare_oo_preferences("person", Some(&light), &dusk)
                .unwrap()
        );
        assert!(
            !first
                .compare_oo_preferences("person", Some(&light), &light)
                .unwrap()
        );
        assert_eq!(first.oo_preferences("person").unwrap(), Some(dusk));
    }

    /// A record as another version left it: a table, a key and a value this one does not know, a
    /// width past this one's bounds, and the deployment's own table.
    const FROM_ANOTHER_VERSION: &str = r#"{"appearance":{"look":"dossier","runs_as_grid":"wide","table_density":"cozy"},"chat":{"width":900,"side":"left"},"orbit":{"ring":{"a":[1,2]}},"assets":{"cdn":"all"},"pages":{"audit":30}}"#;

    fn stored(text: &str) -> serde_json::Value {
        serde_json::from_str(text).unwrap()
    }

    fn a_key_another_version_wrote_costs_that_key_and_is_never_lost(store: &dyn Store) {
        let registry = store.handle();
        let other = OoPreferences::read(FROM_ANOTHER_VERSION);
        assert_eq!(stored(&other.text()), stored(FROM_ANOTHER_VERSION));
        registry.put_oo_preferences("person", &other).unwrap();

        let read = store.handle().oo_preferences("person").unwrap().unwrap();
        assert_eq!(
            read.clone().into_json().json(),
            json!({
                "appearance": {"look": "dossier"},
                "chat": {"side": "left"},
                "pages": {"audit": 30},
            })
        );

        let light = OoPreferences::from_json(json!({"appearance": {"look": "office"}})).unwrap();
        assert!(
            registry
                .compare_oo_preferences("person", Some(&read), &light)
                .unwrap()
        );
        let after = store.handle().oo_preferences("person").unwrap().unwrap();
        assert_eq!(
            after.clone().into_json().json(),
            json!({"appearance": {"look": "office"}})
        );
        let kept = json!({
            "appearance": {"look": "office", "runs_as_grid": "wide", "table_density": "cozy"},
            "chat": {"width": 900},
            "orbit": {"ring": {"a": [1, 2]}},
            "assets": {"cdn": "all"},
        });
        assert_eq!(stored(&after.text()), kept);

        let compact =
            OoPreferences::from_json(json!({"appearance": {"table_density": "compact"}})).unwrap();
        registry.put_oo_preferences("person", &compact).unwrap();
        let after = store.handle().oo_preferences("person").unwrap().unwrap();
        assert_eq!(
            stored(&after.text())["appearance"],
            json!({"table_density": "compact", "runs_as_grid": "wide"})
        );
        assert_eq!(stored(&after.text())["orbit"], kept["orbit"]);
    }

    fn a_stored_theme_is_a_look_and_a_mode_and_goes_with_the_next_save(store: &dyn Store) {
        let registry = store.handle();
        let before: OpaqueJson = serde_json::from_str(
            r#"{"appearance":{"theme":"dusk","backdrop":false,"hologram":1}}"#,
        )
        .unwrap();
        // As a version that declared `theme` wrote it.
        let before = OoPreferences {
            written: members(&before).unwrap(),
            kept: Members::default(),
            moved: false,
        };
        registry.put_oo_preferences("person", &before).unwrap();
        let read = registry.oo_preferences("person").unwrap().unwrap();
        assert!(read.moved());
        assert_eq!(
            read.clone().into_json().json(),
            json!({"appearance": {"look": "dossier", "mode": "dark", "backdrop": false}})
        );
        assert!(
            registry
                .compare_oo_preferences("person", Some(&read), &read)
                .unwrap()
        );
        let after = store.handle().oo_preferences("person").unwrap().unwrap();
        assert!(!after.moved());
        assert_eq!(
            stored(&after.text()),
            json!({"appearance": {
                "look": "dossier", "mode": "dark", "backdrop": false, "hologram": 1,
            }})
        );
    }

    fn a_record_nobody_can_read_is_kept_by_every_save(store: &dyn Store) {
        let registry = store.handle();
        for (person, text) in [("one", "not json"), ("other", "[1,2]")] {
            registry
                .put_oo_preferences(person, &OoPreferences::read(text))
                .unwrap();
            let read = store.handle().oo_preferences(person).unwrap().unwrap();
            assert_eq!(read.clone().into_json().json(), json!({}));
            let light =
                OoPreferences::from_json(json!({"appearance": {"look": "office"}})).unwrap();
            assert!(
                registry
                    .compare_oo_preferences(person, Some(&read), &light)
                    .unwrap()
            );
            registry.put_oo_preferences(person, &light).unwrap();
            let after = store.handle().oo_preferences(person).unwrap().unwrap();
            assert_eq!(after.clone().into_json(), light.into_json());
            assert_eq!(stored(&after.text())["unread_record"], json!(text));
        }
    }

    backend_tests!(
        a_stored_theme_is_a_look_and_a_mode_and_goes_with_the_next_save,
        oo_preferences_survive_reopen_and_stay_with_their_person,
        oo_preferences_compare_and_replace,
        a_key_another_version_wrote_costs_that_key_and_is_never_lost,
        a_record_nobody_can_read_is_kept_by_every_save
    );

    #[test]
    fn a_width_another_version_wrote_never_undoes_one_the_person_sets() {
        let bounds = OoPreferences::read(r#"{"chat":{"min_width":900,"max_width":950}}"#);
        assert_eq!(bounds.clone().into_json().json(), json!({}));
        let width = OoPreferences::from_json(json!({"chat": {"width": 500}})).unwrap();
        assert_eq!(
            stored(&width.over(Some(&bounds)).text()),
            json!({"chat": {"width": 500}})
        );
        let look = OoPreferences::from_json(json!({"appearance": {"look": "dossier"}})).unwrap();
        assert_eq!(
            stored(&look.over(Some(&bounds)).text())["chat"],
            json!({"min_width": 900, "max_width": 950})
        );
    }

    #[test]
    fn a_theme_written_after_the_look_wins_and_an_unknown_one_is_the_default() {
        for (record, look, mode) in [
            (
                r#"{"appearance":{"look":"office","mode":"light","theme":"red-file"}}"#,
                json!("red-file"),
                json!("dark"),
            ),
            (
                r#"{"appearance":{"theme":"system"}}"#,
                json!("office"),
                json!("system"),
            ),
            (
                r#"{"appearance":{"theme":"no-such-theme"}}"#,
                json!(null),
                json!(null),
            ),
            (r#"{"appearance":{"theme":7}}"#, json!(null), json!(null)),
        ] {
            let read = OoPreferences::read(record);
            assert!(read.moved(), "{record}");
            assert!(!read.text().contains("theme"), "{record}");
            let read = read.into_json().json();
            assert_eq!(read["appearance"]["look"], look, "{record}");
            assert_eq!(read["appearance"]["mode"], mode, "{record}");
        }
    }

    #[test]
    fn the_log_names_each_key_it_does_not_use_once_and_no_value() {
        let read = OoPreferences::read(FROM_ANOTHER_VERSION);
        let mut said = BTreeSet::new();
        assert_eq!(
            read.unsaid(&mut said),
            [
                "oo.appearance.runs_as_grid",
                "oo.appearance.table_density",
                "oo.orbit",
                "oo.assets.cdn",
                "oo.chat.width",
            ]
        );
        assert!(read.unsaid(&mut said).is_empty());
    }

    #[test]
    fn what_a_person_submits_is_still_refused_by_name() {
        for (definition, name) in [
            (json!({"orbit": {}}), "orbit"),
            (
                json!({"appearance": {"runs_as_grid": true}}),
                "runs_as_grid",
            ),
            (json!({"chat": {"width": 900}}), "chat.width"),
        ] {
            let refusal = OoPreferences::from_json(definition).unwrap_err();
            assert!(refusal.contains(name), "{refusal}");
        }
    }

    #[test]
    fn preferences_keep_their_keys_in_the_order_written_and_refuse_as_recorded() {
        let mut text = String::new();
        for document in [
            r#"{}"#,
            r#"{"appearance":{"look":"dossier"},"chat":{"width":500.0,"min_width":300}}"#,
            r#"{"refresh":{"audit":30},"appearance":{"look":"office"}}"#,
            r#"{"appearance":{"look":"office"},"appearance":{"look":"dossier"}}"#,
            r#"{"chat":{"width":4e2,"max_width":1000,"min_width":1}}"#,
        ] {
            let value: serde_json::Value = serde_json::from_str(document).unwrap();
            let kept = OoPreferences::from_json(value);
            let line = match kept {
                Ok(kept) => {
                    let stored = kept.text();
                    let again = OoPreferences::read(&stored);
                    assert_eq!(again, kept);
                    format!(
                        "{stored} -> {}",
                        serde_json::to_string(&again.into_json()).unwrap()
                    )
                }
                Err(error) => format!("refused: {error}"),
            };
            text.push_str(&format!("{document}\n  {line}\n"));
        }
        for document in [
            r#"[]"#,
            r#"null"#,
            r#"{"assets":{}}"#,
            r#"{"assets":null}"#,
            r#"{"appearance":{"look":"nope"}}"#,
            r#"{"appearance":{"theme":"dusk"}}"#,
            r#"{"unknown":1}"#,
            r#"{"chat":{"width":1,"min_width":5}}"#,
        ] {
            let value: serde_json::Value = serde_json::from_str(document).unwrap();
            text.push_str(&format!(
                "{document}\n  {:?}\n",
                OoPreferences::from_json(value).map(|kept| kept.text())
            ));
        }
        for stored in ["", "[]", "not json", r#"{"assets":1}"#] {
            text.push_str(&format!(
                "read {stored:?}\n  {:?}\n",
                OoPreferences::read(stored).text()
            ));
        }
        crate::golden::check("oo_preferences_documents.txt", &text);
    }
}
