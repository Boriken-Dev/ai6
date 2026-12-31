//! A stored Mission record that does not read, shown and settled without losing its history.
//!
//! A brief is a Mission's record. When a build cannot decode one (a column an earlier or later
//! build wrote in another shape), every reader passes it over and a cancel cannot reach it.
//! [`BriefMendStore`] lists those records, shows what a record still says in the parts of it that
//! read, and settles one named record: it hands the record's stored values to the caller to
//! keep, files the Mission as ended by hand with the reason, and writes an audit entry, all or
//! nothing. Everything beside the record (its Runs, ledgers, reviews, handles, audit) stays as it
//! was. Nothing here runs by itself: a person names one key.

use std::fmt;
use std::fs;
use std::io;
use std::path::Path;

use serde::{Deserialize, Serialize};

use super::bona_fides;
use super::outcome::{Ended, MissionOutcome};
use super::store::{AuditRecord, Brief, FileRegistry, safe_component, validate_registry_key};

/// What the parts of a stored brief that read say of it.
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BriefGlance {
    /// The Mission's key.
    pub key: String,
    /// Where the brief is, as stored; empty when even that does not read.
    pub state: Option<String>,
    /// Its title, as stored.
    pub title: Option<String>,
    /// The Operation it is for.
    pub operation: Option<String>,
    /// The Agent it is for.
    pub agent: Option<String>,
    /// Where it came from.
    pub source: Option<String>,
    /// When it was made.
    pub created: Option<String>,
    /// How many times it was claimed.
    pub claims: Option<i64>,
    /// The Station that holds its claim.
    pub claimed_by: Option<String>,
    /// Whether the whole record reads: when it does there is nothing to settle.
    pub reads: bool,
    /// Why the whole does not read, naming no value.
    pub reason: Option<String>,
}

/// One stored value of a record, as the Registry holds it.
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", content = "value", rename_all = "snake_case")]
pub enum KeptValue {
    /// Nothing.
    Null,
    /// A whole number.
    Int(i64),
    /// A number.
    Real(f64),
    /// Text.
    Text(String),
    /// Bytes, in hexadecimal.
    Bytes(String),
}

/// One column or file part of a [`KeptRecord`].
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct KeptColumn {
    /// The column's name, or the file's.
    pub name: String,
    /// What it held.
    pub value: KeptValue,
}

/// The values of a record exactly as they were stored, for the person to keep before it is
/// settled.
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct KeptRecord {
    /// The table, or `files` for a Registry of files.
    pub table: String,
    /// The Mission's key.
    pub key: String,
    /// Every column in the table's order.
    pub columns: Vec<KeptColumn>,
}

/// What a settle did.
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Settled {
    /// The Mission's key.
    pub key: String,
    /// The state the record was in, as stored.
    pub was: Option<String>,
    /// The state it is in now.
    pub now: String,
}

impl fmt::Display for Settled {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            formatter,
            "brief {} was {}, and is {} now",
            self.key,
            self.was.as_deref().unwrap_or("of no state that reads"),
            self.now
        )
    }
}

/// Showing and settling the stored briefs that do not read.
pub trait BriefMendStore {
    /// The keys of at most `limit` stored briefs that do not read, in key order.
    ///
    /// # Errors
    ///
    /// Returns an error when the Registry cannot be read.
    fn unreadable_briefs(&self, limit: usize) -> io::Result<Vec<String>>;

    /// What the parts of the record under `key` that read say of it; `None` when nothing is
    /// stored under the key.
    ///
    /// # Errors
    ///
    /// Returns an error for an invalid key or when the Registry cannot be read.
    fn glance_at_brief(&self, key: &str) -> io::Result<Option<BriefGlance>>;

    /// Settles the stored brief `key` that does not read, as ended by hand by `by` at `at`
    /// (Unix seconds). `keep` is called with the record's stored values before anything changes
    /// and a failure of it changes nothing. The brief keeps what reads of it (its key, title,
    /// Operation, Agent, handle, claim count), is filed as failed unless it had ended, with
    /// `reason` as why, and holds no lease; an audit entry names the Mission and `by`. A record
    /// that reads is refused.
    ///
    /// # Errors
    ///
    /// Returns [`io::ErrorKind::NotFound`] when nothing is stored under `key`,
    /// [`io::ErrorKind::InvalidInput`] when the record reads, and any other error with nothing
    /// changed.
    fn settle_unreadable_brief(
        &self,
        key: &str,
        by: &str,
        reason: &str,
        at: f64,
        keep: &mut dyn FnMut(&KeptRecord) -> io::Result<()>,
    ) -> io::Result<Settled>;
}

/// The outcome a settle files: the Mission ended by hand, and why.
pub(super) fn settled_outcome(
    key: &str,
    mission_id: Option<&str>,
    by: &str,
    reason: &str,
    done: bool,
) -> MissionOutcome {
    let ended = Ended {
        mission_id: Some(mission_id.unwrap_or(key).to_owned()),
        reason: Some(reason.to_owned()),
        settled_by: Some(by.to_owned()),
        ..Ended::default()
    };
    if done {
        MissionOutcome::Done(ended)
    } else {
        MissionOutcome::Failed(ended)
    }
}

/// The audit entry of a settle. An Operation the audit log does not take is left out: the record it is of is a
/// broken one, and the entry names the Mission.
pub(super) fn settle_audit(key: &str, operation: Option<&str>, by: &str, at: f64) -> AuditRecord {
    let entry = AuditRecord {
        id: format!("settle-{}", uuid::Uuid::new_v4().simple()),
        actor: by.to_owned(),
        action: "registry.brief_settled".to_owned(),
        operation: operation.unwrap_or_default().to_owned(),
        resource: Some(format!("mission:{key}")),
        target: key.to_owned(),
        at,
    };
    if entry.validate().is_ok() {
        return entry;
    }
    AuditRecord {
        operation: String::new(),
        ..entry
    }
}

/// What a file's brief says in the fields that read; a field of the wrong type is as absent.
#[derive(Debug, Default, Deserialize)]
struct Outline {
    #[serde(default, deserialize_with = "text")]
    title: Option<String>,
    #[serde(default, deserialize_with = "text")]
    operation: Option<String>,
    #[serde(default, deserialize_with = "text")]
    agent: Option<String>,
    #[serde(default, deserialize_with = "text")]
    source: Option<String>,
    #[serde(default, deserialize_with = "text")]
    created: Option<String>,
    #[serde(default, deserialize_with = "text")]
    id: Option<String>,
}

/// A field as a brief may hold it: a text, or anything else, which is none.
#[derive(Deserialize)]
#[serde(untagged)]
enum Said {
    Text(String),
    Other(serde::de::IgnoredAny),
}

fn text<'de, D: serde::Deserializer<'de>>(deserializer: D) -> Result<Option<String>, D::Error> {
    Ok(match Said::deserialize(deserializer)? {
        Said::Text(text) => Some(text),
        Said::Other(_) => None,
    })
}

const STATES: [&str; 5] = ["new", "held", "claimed", "done", "failed"];

impl FileRegistry {
    /// The stored file of the brief `key` and the state it is under.
    fn brief_file(&self, key: &str) -> Option<(&'static str, std::path::PathBuf)> {
        STATES.iter().find_map(|state| {
            let path = self.root.join(state).join(format!("{key}.json"));
            path.is_file().then_some((*state, path))
        })
    }
}

fn reads(state: &str, bytes: &[u8]) -> Result<(), String> {
    let parsed = if state == "held" {
        serde_json::from_slice::<super::vetting::HeldBrief>(bytes)
            .map(|held| held.brief)
            .map_err(|error| error.to_string())
    } else {
        serde_json::from_slice::<Brief>(bytes).map_err(|error| error.to_string())
    };
    parsed.and_then(|brief| brief.validate().map_err(|error| error.to_string()))
}

impl BriefMendStore for FileRegistry {
    fn unreadable_briefs(&self, limit: usize) -> io::Result<Vec<String>> {
        let mut found = Vec::new();
        for state in STATES {
            let Ok(entries) = fs::read_dir(self.root.join(state)) else {
                continue;
            };
            for entry in entries {
                let path = entry?.path();
                let Some(key) = path
                    .file_name()
                    .and_then(|name| name.to_str())
                    .and_then(|name| name.strip_suffix(".json"))
                    .filter(|key| !key.ends_with(".outcome"))
                else {
                    continue;
                };
                if fs::read(&path).is_ok_and(|bytes| reads(state, &bytes).is_ok()) {
                    continue;
                }
                found.push(key.to_owned());
            }
        }
        found.sort();
        found.dedup();
        found.truncate(limit);
        Ok(found)
    }

    fn glance_at_brief(&self, key: &str) -> io::Result<Option<BriefGlance>> {
        validate_registry_key(key)?;
        let Some((state, path)) = self.brief_file(key) else {
            return Ok(None);
        };
        let bytes = fs::read(&path)?;
        let outline = serde_json::from_slice::<Outline>(&bytes).unwrap_or_default();
        let outcome = reads(state, &bytes);
        Ok(Some(BriefGlance {
            key: key.to_owned(),
            state: Some(state.to_owned()),
            title: outline.title,
            operation: outline.operation,
            agent: outline.agent,
            source: outline.source,
            created: outline.created,
            claims: None,
            claimed_by: None,
            reads: outcome.is_ok(),
            reason: outcome.err(),
        }))
    }

    fn settle_unreadable_brief(
        &self,
        key: &str,
        by: &str,
        reason: &str,
        at: f64,
        keep: &mut dyn FnMut(&KeptRecord) -> io::Result<()>,
    ) -> io::Result<Settled> {
        validate_registry_key(key)?;
        let _lock = self.lock()?;
        let Some((state, path)) = self.brief_file(key) else {
            return Err(io::Error::new(
                io::ErrorKind::NotFound,
                format!("no brief is stored under {key}"),
            ));
        };
        let bytes = fs::read(&path)?;
        if reads(state, &bytes).is_ok() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                format!("brief {key} reads: there is nothing to settle"),
            ));
        }
        keep(&KeptRecord {
            table: "files".to_owned(),
            key: key.to_owned(),
            columns: vec![KeptColumn {
                name: format!("{state}/{key}.json"),
                value: KeptValue::Bytes(data_encoding::HEXLOWER.encode(&bytes)),
            }],
        })?;
        let outline = serde_json::from_slice::<Outline>(&bytes).unwrap_or_default();
        let operation = outline.operation.clone();
        // Audited first: a settle that stops after this is repeated to the end.
        let entry = settle_audit(key, operation.as_deref(), by, at);
        entry.validate()?;
        self.record_audit_locked(&entry)?;
        let ended = matches!(state, "done" | "failed");
        let now = if state == "done" { "done" } else { "failed" };
        let mut brief = Brief {
            title: outline
                .title
                .filter(|title| !title.trim().is_empty())
                .unwrap_or_else(|| "(a record that did not read)".to_owned()),
            body: String::new(),
            id: outline
                .id
                .filter(|id| !id.is_empty())
                .unwrap_or_else(|| key.to_owned()),
            mission_id: Some(key.to_owned()),
            handle: None,
            name: None,
            source: outline
                .source
                .filter(|source| !source.is_empty())
                .unwrap_or_else(|| "unknown".to_owned()),
            operation,
            agent: outline.agent,
            role: None,
            tags: Vec::new(),
            stations: Vec::new(),
            web: None,
            priority: 0,
            url: None,
            data: Default::default(),
            created: outline.created.unwrap_or_default(),
            version: 1,
            provenance: None,
        };
        // A key that is no Mission's file name stands in for the Mission's own.
        if safe_component(key) != key {
            brief.mission_id = None;
        }
        brief.validate()?;
        let outcome = settled_outcome(key, None, by, reason, state == "done");
        let target = self.root.join(now).join(format!("{key}.json"));
        let outcome_path = self.root.join(now).join(format!("{key}.outcome.json"));
        fs::create_dir_all(self.root.join(now))?;
        self.write_atomic(
            &outcome_path,
            &outcome.to_pretty().map_err(io::Error::other)?,
        )?;
        let (record, _) = bona_fides::seal(&brief)?;
        self.write_atomic(
            &target,
            &serde_json::to_vec_pretty(&record).map_err(io::Error::other)?,
        )?;
        if !ended || path != target {
            remove_if_there(&path)?;
        }
        remove_if_there(&self.root.join("leases").join(format!("{key}.json")))?;
        remove_if_there(&super::store::cancel_path(&self.root, key))?;
        Ok(Settled {
            key: key.to_owned(),
            was: Some(state.to_owned()),
            now: now.to_owned(),
        })
    }
}

fn remove_if_there(path: &Path) -> io::Result<()> {
    match fs::remove_file(path) {
        Err(error) if error.kind() != io::ErrorKind::NotFound => Err(error),
        _ => Ok(()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::directorates::registry::backend::*;
    use crate::directorates::registry::suite::brief;

    #[test]
    fn a_brief_file_that_does_not_read_is_listed_shown_and_settled_whole() {
        let root = tempfile::tempdir().unwrap();
        let registry = FileRegistry::open(root.path());
        let mut queued = brief("a");
        queued.title = "Title of a".to_owned();
        queued.operation = Some("G".to_owned());
        registry.submit_brief(&queued).unwrap();
        registry.submit_brief(&brief("b")).unwrap();
        assert!(registry.unreadable_briefs(10).unwrap().is_empty());

        // A payload that is no brief: its title and Operation still read.
        let path = root.path().join("new").join("manual--a.json");
        let spoiled = br#"{"title": "Title of a", "operation": "G", "id": "a", "source": "manual", "agent": [7], "tags": 7}"#;
        fs::write(&path, spoiled).unwrap();
        assert_eq!(registry.unreadable_briefs(10).unwrap(), ["manual--a"]);
        let glance = registry.glance_at_brief("manual--a").unwrap().unwrap();
        assert!(!glance.reads);
        assert_eq!(glance.title.as_deref(), Some("Title of a"));
        assert_eq!(glance.operation.as_deref(), Some("G"));
        assert_eq!(glance.agent, None, "a field that is no text is as absent");
        assert_eq!(glance.state.as_deref(), Some("new"));

        let mut nothing = |_: &KeptRecord| Ok(());
        assert_eq!(
            registry
                .settle_unreadable_brief("manual--b", "ada", "why", 5.0, &mut nothing)
                .unwrap_err()
                .kind(),
            io::ErrorKind::InvalidInput
        );
        let mut fails = |_: &KeptRecord| Err(io::Error::other("no room"));
        registry
            .settle_unreadable_brief("manual--a", "ada", "why", 5.0, &mut fails)
            .unwrap_err();
        assert!(path.is_file(), "nothing changed when keeping failed");

        let mut kept = None;
        let settled = registry
            .settle_unreadable_brief("manual--a", "ada", "did not read", 5.0, &mut |held| {
                kept = Some(held.clone());
                Ok(())
            })
            .unwrap();
        assert_eq!(
            (settled.was.as_deref(), settled.now.as_str()),
            (Some("new"), "failed")
        );
        let KeptValue::Bytes(hex) = &kept.unwrap().columns[0].value else {
            panic!("the file is kept as bytes");
        };
        assert_eq!(
            data_encoding::HEXLOWER.decode(hex.as_bytes()).unwrap(),
            spoiled
        );
        assert!(!path.exists());
        assert!(registry.unreadable_briefs(10).unwrap().is_empty());
        let filed = registry.filed_brief("manual--a").unwrap().unwrap();
        assert_eq!(filed.state, crate::BriefState::Failed);
        assert_eq!(filed.brief.title, "Title of a");
        assert_eq!(filed.outcome.unwrap().reason(), Some("did not read"));
        assert_eq!(
            registry.filed_brief("manual--b").unwrap().unwrap().state,
            crate::BriefState::New
        );
        assert_eq!(registry.audit_records().unwrap().len(), 1);
    }
}
