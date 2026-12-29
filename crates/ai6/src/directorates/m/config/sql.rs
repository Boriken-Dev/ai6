//! Configuration kept in a SQL database, so every Station of an HA deployment reads the same
//! records: [`SqlProvider`].

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::io;

use super::{
    ConfigDefinitions, ConfigProvider, ConfigRecord, ConfigRevision, ConfigScope, ConfigShow,
    ConfigSnapshot, ConfigVersion, FamilyAsRead, Layer, RENAMED_TABLES, StoredRecord, assemble,
    assemble_loading, check_placement, conflict, merged, note_pin_origins,
};
use crate::directorates::m::roster::{RosterError, RosterErrorKind, error, error_of};
use crate::directorates::registry::sql::SqlOptions;
use crate::directorates::registry::sql::db::{Clock, Database, Tx};

const SOURCE: &str = "SQL configuration";

/// The table of a family: `ai6_config_<name>`, from a fixed list of names.
fn table(record: ConfigRecord) -> String {
    format!("ai6_config_{}", record.name())
}

/// One stored record: its scope's text form, key and definition text.
type Row = (String, String, String);

/// A record as a change leaves it, or as it must be stored for the change to be made; `None` for one that is not there.
type Change = (ConfigRecord, String, Option<StoredRecord>);

/// Every row of one family's table.
fn family(tx: &mut Tx<'_>, record: ConfigRecord) -> io::Result<Vec<Row>> {
    let sql = format!(
        "SELECT scope, key, definition FROM {} ORDER BY scope, key",
        table(record)
    );
    tx.query(&sql, &[])?
        .into_iter()
        .map(|row| Ok((row.text(0)?, row.text(1)?, row.text(2)?)))
        .collect()
}

/// Every record, as read in one transaction.
struct Records {
    revision: i64,
    rows: Vec<(ConfigRecord, Row)>,
}

/// A table of a family a release renamed that still holds records: they would be ignored, so
/// the rename is named instead.
fn refuse_renamed_tables(db: &Database, tx: &mut Tx<'_>) -> io::Result<()> {
    let present = db.objects(tx)?;
    for (old, new) in RENAMED_TABLES {
        let name = format!("ai6_config_{old}");
        if present.contains(&name) && !tx.query(&format!("SELECT 1 FROM {name}"), &[])?.is_empty() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                format!("{SOURCE}: `[{old}]` is now `[{new}]`; the records in {name} are not read"),
            ));
        }
    }
    Ok(())
}

/// The one statement that reads the revision and the rows of `families`: a row of the first branch
/// is the `config` clock (its revision as the definition's text), a row of the others is a record
/// of the family at its position in `families` plus one. Ordered as the families were read one by
/// one: by family, then scope and key.
fn rows_sql(families: &[ConfigRecord]) -> String {
    let mut sql = String::from(
        "SELECT CAST(0 AS BIGINT) AS family, '' AS scope, '' AS key, \
         CAST(revision AS TEXT) AS definition FROM ai6_clock WHERE name = 'config'",
    );
    for (position, record) in families.iter().enumerate() {
        sql.push_str(&format!(
            " UNION ALL SELECT {}, scope, key, definition FROM {}",
            position + 1,
            table(*record)
        ));
    }
    sql.push_str(" ORDER BY 1, 2, 3");
    sql
}

/// The revision and the rows of `families`, in one statement and so one snapshot of the database:
/// a write cannot land between the revision and the rows, as it could when each family was its
/// own statement, so the revision is never older than the rows it comes with.
fn rows_of(tx: &mut Tx<'_>, families: &[ConfigRecord]) -> io::Result<Records> {
    let mut revision: i64 = 0;
    let mut rows = Vec::new();
    for row in tx.query(&rows_sql(families), &[])? {
        let position = row.int(0)?;
        if position == 0 {
            revision = row.text(3)?.parse::<i64>().map_err(|_| {
                io::Error::new(
                    io::ErrorKind::InvalidData,
                    "the config clock is not a number",
                )
            })?;
            continue;
        }
        let record = usize::try_from(position - 1)
            .ok()
            .and_then(|index| families.get(index))
            .copied()
            .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidData, "a record of no family"))?;
        rows.push((record, (row.text(1)?, row.text(2)?, row.text(3)?)));
    }
    Ok(Records { revision, rows })
}

/// Every record, with the revision it is at.
fn records(tx: &mut Tx<'_>) -> io::Result<Records> {
    rows_of(tx, &ConfigRecord::ALL)
}

/// Refuses a write of a value outside what the record's schema takes for it, where one an earlier
/// build stored still reads: what is stored already may be written back, so the rest of its record
/// can be changed.
fn check_written(
    tx: &mut Tx<'_>,
    (record, scope, key): (ConfigRecord, &str, &str),
    definition: &StoredRecord,
) -> io::Result<()> {
    let mut refused = refused_values(record, definition);
    if refused.is_empty() {
        return Ok(());
    }
    let stored = family(tx, record)?
        .into_iter()
        .find(|(row_scope, row_key, _)| row_scope == scope && row_key == key)
        .and_then(|(_, _, text)| StoredRecord::from_text(&text).ok())
        .map(|stored| refused_values(record, &stored))
        .unwrap_or_default();
    refused.retain(|reason| !stored.contains(reason));
    match refused.first() {
        None => Ok(()),
        Some(reason) => Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            format!("{SOURCE}: {record}: {reason}"),
        )),
    }
}

/// Why each value of `definition` that a write does not take is refused, naming its key and what it
/// holds. A record that does not read has none: the load that follows every write refuses it.
fn refused_values(record: ConfigRecord, definition: &StoredRecord) -> Vec<String> {
    use crate::directorates::registry::store::check_audit_target_setting as audit_target;
    let checks = match record {
        ConfigRecord::Unex => definition.read::<crate::UnexRecord>().map(|unex| {
            vec![
                unex.relay.check_written(),
                audit_target("text.roster_target_bytes", unex.text.roster_target_bytes),
            ]
        }),
        ConfigRecord::Station => definition.read::<super::StationRuntime>().map(|station| {
            let limits = station.limits();
            vec![
                audit_target("audit.target_bytes", limits.audit.target_bytes),
                audit_target(
                    "head_of_station.audit_target_bytes",
                    limits.head_of_station.audit_target_bytes,
                ),
            ]
        }),
        ConfigRecord::Assistant => definition
            .read::<crate::AssistantSettings>()
            .map(|assistant| {
                vec![audit_target(
                    "gateway.audit_target_bytes",
                    assistant.gateway().audit_target_bytes,
                )]
            }),
        _ => return Vec::new(),
    };
    let checks = checks.unwrap_or_default();
    checks.into_iter().filter_map(Result::err).collect()
}

/// The records by scope.
fn layers(records: &Records) -> Result<BTreeMap<ConfigScope, Layer>, RosterError> {
    let mut layers: BTreeMap<ConfigScope, Layer> = BTreeMap::new();
    for (record, (scope, key, text)) in &records.rows {
        let scope = ConfigScope::parse(scope)
            .ok_or_else(|| error(format!("{SOURCE}: {record} {key:?}: scope {scope:?}")))?;
        check_placement(*record, &scope, key, &SOURCE)?;
        let definition = StoredRecord::from_text(text)
            .map_err(|reason| error(format!("{SOURCE}: {record} {key:?}: {reason}")))?;
        layers
            .entry(scope)
            .or_default()
            .entry(*record)
            .or_default()
            .insert(key.clone(), definition);
    }
    Ok(layers)
}

fn revision_of(number: i64) -> Result<ConfigRevision, RosterError> {
    u64::try_from(number)
        .map(ConfigRevision::new)
        .map_err(|_| error(format!("{SOURCE}: invalid revision")))
}

/// `station`'s view (`""`: global only), checked and built. A view that is loaded leaves out
/// the records it cannot read; one that checks a change refuses it whole.
fn snapshot(
    records: &Records,
    station: &str,
    loading: bool,
) -> Result<ConfigSnapshot, RosterError> {
    let layers = layers(records)?;
    let global = layers
        .get(&ConfigScope::Global)
        .cloned()
        .unwrap_or_default();
    let scope = ConfigScope::of_station(station);
    let own = layers.get(&scope).filter(|_| !station.is_empty());
    let view = match own {
        Some(own) => merged(&global, own),
        None => global.clone(),
    };
    let build = if loading { assemble_loading } else { assemble };
    let mut snapshot = build(revision_of(records.revision)?, &view, &SOURCE)?;
    note_pin_origins(&mut snapshot, &global, own.map(|layer| (&scope, layer)));
    snapshot.settings.reviewed_writes = true;
    Ok(snapshot)
}

fn failed(reason: io::Error) -> RosterError {
    error_of(RosterErrorKind::Unavailable, format!("{SOURCE}: {reason}"))
}

/// Configuration kept in a SQLite or PostgreSQL database: one table per family,
/// `ai6_config_<name>` ([`ConfigRecord::name`]), each row a record's scope (`""` or
/// `station:<id>`), key and definition, a JSON object with the keys of its table in the
/// family file. A singleton family's one record is keyed
/// [`ConfigRecord::SINGLETON_KEY`].
///
/// Its revision is the `config` row of `ai6_clock`, which every
/// [`put`](ConfigProvider::put) and [`remove`](ConfigProvider::remove) advances; a writer
/// outside AI6 advances it in the same transaction, or Stations do not see the change. A
/// change is checked in that transaction against every view it touches: the global one and
/// each Station's with records of its own for a global change, the Station's for one of its
/// own. The database can be the Registry's.
pub struct SqlProvider {
    db: std::sync::Arc<Database>,
    history: std::sync::Mutex<Option<History>>,
}

/// How many definitions of a record are kept, and how each is shown.
#[derive(Clone)]
struct History {
    keep: usize,
    show: ConfigShow,
}

/// What `table`'s row of `scope` and `key` holds now, as text, with the revision it was stored at.
fn live_row(
    tx: &mut Tx<'_>,
    record: ConfigRecord,
    scope: &str,
    key: &str,
) -> io::Result<Option<(String, i64)>> {
    let sql = format!(
        "SELECT definition, revision FROM {} WHERE scope = $1 AND key = $2",
        table(record)
    );
    tx.query_opt(&sql, &[scope.into(), key.into()])?
        .map(|row| Ok((row.text(0)?, row.int(1)?)))
        .transpose()
}

/// Keeps what a write is about to do to a record in its history: the definition the record
/// holds now, when none is kept yet, and `new`, unless it is what was kept last. The oldest
/// beyond `history.keep` go. Called before the live row is written, in the write's transaction.
fn archive(
    tx: &mut Tx<'_>,
    history: &History,
    (record, scope, key): (ConfigRecord, &str, &str),
    new: Option<&StoredRecord>,
    (revision, actor): (i64, &str),
) -> io::Result<()> {
    if history.keep == 0 {
        return Ok(());
    }
    let name = record.name();
    let latest = tx.query_opt(
        "SELECT definition FROM ai6_config_history WHERE record = $1 AND scope = $2 AND key = $3 \
         ORDER BY revision DESC LIMIT 1",
        &[name.into(), scope.into(), key.into()],
    )?;
    let shown = |text: &str| -> Option<String> {
        let mut definition = StoredRecord::from_text(text).ok()?;
        (history.show)(record, new, &mut definition);
        Some(definition.text())
    };
    let insert = |tx: &mut Tx<'_>, text: String, (at_revision, at, person): (i64, f64, &str)| {
        tx.execute(
            "INSERT INTO ai6_config_history \
             (record, scope, key, revision, written_at, person, definition) \
             VALUES ($1, $2, $3, $4, $5, $6, $7) ON CONFLICT (record, scope, key, revision) DO NOTHING",
            &[
                name.into(),
                scope.into(),
                key.into(),
                at_revision.into(),
                at.into(),
                person.into(),
                text.into(),
            ],
        )
    };
    let mut newest = latest.map(|row| row.text(0)).transpose()?;
    if newest.is_none()
        && let Some((text, held_at)) = live_row(tx, record, scope, key)?
        && let Some(text) = shown(&text)
    {
        insert(tx, text.clone(), (held_at, 0.0, ""))?;
        newest = Some(text);
    }
    if let Some(new) = new {
        let mut definition = new.clone();
        (history.show)(record, Some(new), &mut definition);
        let text = definition.text();
        if newest.as_deref() != Some(text.as_str()) {
            let at = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_or(0.0, |since| since.as_secs_f64());
            insert(tx, text, (revision, at, actor))?;
        }
    }
    reshow(tx, history, (record, scope, key), new)?;
    let keep = i64::try_from(history.keep).unwrap_or(i64::MAX);
    tx.execute(
        "DELETE FROM ai6_config_history WHERE record = $1 AND scope = $2 AND key = $3 AND revision NOT IN \
         (SELECT revision FROM ai6_config_history WHERE record = $4 AND scope = $5 AND key = $6 \
          ORDER BY revision DESC LIMIT $7)",
        &[
            name.into(),
            scope.into(),
            key.into(),
            name.into(),
            scope.into(),
            key.into(),
            keep.into(),
        ],
    )?;
    Ok(())
}

/// Each version kept of one record that `history.show` shows otherwise now, with `live` the record's
/// definition, by its revision and as it is shown: a version kept before the live record named a secret, or
/// before this build judged the family. Showing a shown version again changes nothing.
fn shown_otherwise(
    tx: &mut Tx<'_>,
    history: &History,
    (record, scope, key): (ConfigRecord, &str, &str),
    live: Option<&StoredRecord>,
) -> io::Result<Vec<(i64, String)>> {
    let kept = tx.query(
        "SELECT revision, definition FROM ai6_config_history WHERE record = $1 AND scope = $2 AND key = $3",
        &[record.name().into(), scope.into(), key.into()],
    )?;
    let mut changed = Vec::new();
    for row in kept {
        let (at, text) = (row.int(0)?, row.text(1)?);
        let Ok(kept) = StoredRecord::from_text(&text) else {
            continue;
        };
        let mut definition = kept.clone();
        (history.show)(record, live, &mut definition);
        // Compared as records: a version whose text another build spelled otherwise is left alone.
        if definition != kept {
            changed.push((at, definition.text()));
        }
    }
    Ok(changed)
}

/// Keeps every version [`shown_otherwise`] names as it is shown now; whether there was one.
fn reshow(
    tx: &mut Tx<'_>,
    history: &History,
    place: (ConfigRecord, &str, &str),
    live: Option<&StoredRecord>,
) -> io::Result<bool> {
    let changed = shown_otherwise(tx, history, place, live)?;
    let (record, scope, key) = place;
    for (at, text) in &changed {
        tx.execute(
            "UPDATE ai6_config_history SET definition = $1 \
             WHERE record = $2 AND scope = $3 AND key = $4 AND revision = $5",
            &[
                text.as_str().into(),
                record.name().into(),
                scope.into(),
                key.into(),
                (*at).into(),
            ],
        )?;
    }
    Ok(!changed.is_empty())
}

impl fmt::Debug for SqlProvider {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("SqlProvider")
            .finish_non_exhaustive()
    }
}

impl SqlProvider {
    /// [`reshow`] for every record that has versions kept. The configuration is written, and its revision
    /// moves, only when a version changes.
    fn reshow_all(&self, history: &History) -> io::Result<()> {
        type Place = (ConfigRecord, String, String);
        fn live(tx: &mut Tx<'_>, (record, scope, key): &Place) -> io::Result<Option<StoredRecord>> {
            Ok(live_row(tx, *record, scope, key)?
                .and_then(|(text, _)| StoredRecord::from_text(&text).ok()))
        }
        let places: Vec<Place> = self.db.read(|tx| {
            let rows = tx.query(
                "SELECT DISTINCT record, scope, key FROM ai6_config_history",
                &[],
            )?;
            let mut places = Vec::new();
            for row in rows {
                let Some(record) = ConfigRecord::from_name(&row.text(0)?) else {
                    continue;
                };
                let place = (record, row.text(1)?, row.text(2)?);
                let live = live(tx, &place)?;
                if !shown_otherwise(tx, history, (record, &place.1, &place.2), live.as_ref())?
                    .is_empty()
                {
                    places.push(place);
                }
            }
            Ok::<_, io::Error>(places)
        })?;
        if places.is_empty() {
            return Ok(());
        }
        self.db.write(Clock::Config, |tx, _| {
            for place in &places {
                let live = live(tx, place)?;
                reshow(tx, history, (place.0, &place.1, &place.2), live.as_ref())?;
            }
            Ok::<_, io::Error>(())
        })
    }

    /// Opens the configuration at `location` with the default [`SqlOptions`].
    ///
    /// # Errors
    ///
    /// As [`SqlOptions::open_sql_config`].
    pub fn open(location: &str) -> io::Result<Self> {
        SqlOptions::default().open_sql_config(location)
    }
}

impl SqlOptions {
    /// Opens the configuration at `location` (`sqlite:PATH` or a `postgres://` URL, read as
    /// [`SqlOptions::open_sql_registry`] reads it) with these options, creating or upgrading its
    /// tables.
    ///
    /// # Errors
    ///
    /// As [`SqlOptions::open_sql_registry`].
    pub fn open_sql_config(&self, location: &str) -> io::Result<SqlProvider> {
        Ok(SqlProvider {
            db: self.databases_of().open(location, self)?,
            history: std::sync::Mutex::new(None),
        })
    }
}

impl SqlProvider {
    /// The history the gateway asked to be kept, when it did.
    fn history_now(&self) -> Option<History> {
        self.history
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone()
    }

    /// The database this roster is kept in.
    #[cfg(test)]
    pub(crate) fn database(&self) -> std::sync::Arc<Database> {
        self.db.clone()
    }

    /// Applies `change` and checks every view at `scope` it touches, all in one
    /// transaction, which is rolled back when nothing changed or a view is not acceptable.
    fn change(
        &self,
        scope: &ConfigScope,
        change: impl FnOnce(&mut Tx<'_>, i64) -> io::Result<bool> + Send,
    ) -> Result<Option<ConfigRevision>, RosterError> {
        self.change_or_check(scope, true, change)
    }

    /// [`change`](Self::change), or with `keep` false only the check: the transaction is rolled
    /// back after every view is found acceptable, and the answer is `None`.
    fn change_or_check(
        &self,
        scope: &ConfigScope,
        keep: bool,
        change: impl FnOnce(&mut Tx<'_>, i64) -> io::Result<bool> + Send,
    ) -> Result<Option<ConfigRevision>, RosterError> {
        let scope = scope.clone();
        let outcome = self.db.write(Clock::Config, move |tx, revision| {
            if !change(tx, revision)? {
                return Err(io::Error::new(io::ErrorKind::NotFound, "unchanged"));
            }
            let records = records(tx)?;
            let invalid = |reason: RosterError| {
                io::Error::new(io::ErrorKind::InvalidInput, reason.to_string())
            };
            let stations: BTreeSet<String> = match &scope {
                ConfigScope::Station(id) => [id.clone()].into(),
                ConfigScope::Global => records
                    .rows
                    .iter()
                    .filter_map(|(_, (scope, _, _))| match ConfigScope::parse(scope) {
                        Some(ConfigScope::Station(id)) => Some(id),
                        _ => None,
                    })
                    .chain([String::new()])
                    .collect(),
            };
            let mut revision = None;
            for station in stations {
                revision = Some(
                    snapshot(&records, &station, false)
                        .map_err(invalid)?
                        .revision,
                );
            }
            if !keep {
                return Err(io::Error::new(io::ErrorKind::NotFound, "checked"));
            }
            Ok(revision.unwrap_or_default())
        });
        match outcome {
            Ok(revision) => Ok(Some(revision)),
            Err(reason) if reason.kind() == io::ErrorKind::NotFound => Ok(None),
            Err(reason) if reason.kind() == io::ErrorKind::InvalidInput => {
                Err(error(reason.to_string()))
            }
            Err(reason) if reason.kind() == io::ErrorKind::AlreadyExists => {
                Err(error_of(RosterErrorKind::Conflict, reason.to_string()))
            }
            Err(reason) => Err(failed(reason)),
        }
    }

    /// [`put_all`](ConfigProvider::put_all), kept only with `keep`.
    fn store_all(
        &self,
        scope: &ConfigScope,
        records: &[(ConfigRecord, String, StoredRecord)],
        expected: &[(ConfigRecord, String, Option<StoredRecord>)],
        keep: bool,
    ) -> Result<Option<ConfigRevision>, RosterError> {
        let changes: Vec<_> = records
            .iter()
            .map(|(record, key, definition)| (*record, key.clone(), Some(definition.clone())))
            .collect();
        self.change_all(scope, &changes, (expected, &[]), keep)
    }

    /// [`change_if`](ConfigProvider::change_if), kept only with `keep`.
    fn change_all(
        &self,
        scope: &ConfigScope,
        changes: &[Change],
        (expected, families): (&[Change], &[FamilyAsRead]),
        keep: bool,
    ) -> Result<Option<ConfigRevision>, RosterError> {
        for (record, key, definition) in changes {
            let Some(definition) = definition else {
                continue;
            };
            if key.trim().is_empty() || !definition.is_object() {
                return Err(error(format!(
                    "{SOURCE}: a {record} needs a key and a JSON object"
                )));
            }
            check_placement(*record, scope, key, &SOURCE)?;
        }
        let scope_text = scope.as_text();
        let (history, actor) = (self.history_now(), super::actor());
        self.change_or_check(scope, keep, move |tx, revision| {
            for (record, key, want) in expected {
                let stored = family(tx, *record)?
                    .into_iter()
                    .find(|(row_scope, row_key, _)| *row_scope == scope_text && row_key == key)
                    .map(|(_, _, text)| StoredRecord::from_text(&text))
                    .transpose()
                    .map_err(|reason| io::Error::new(io::ErrorKind::InvalidData, reason))?;
                if stored.as_ref() != want.as_ref() {
                    return Err(io::Error::new(io::ErrorKind::AlreadyExists, "changed"));
                }
            }
            for read in families {
                let rows = family(tx, read.record)?;
                let same = read
                    .holds(rows)
                    .map_err(|reason| io::Error::new(io::ErrorKind::InvalidData, reason))?;
                if !same {
                    return Err(io::Error::new(
                        io::ErrorKind::AlreadyExists,
                        super::conflict_in(read.record).to_string(),
                    ));
                }
            }
            let mut changed = false;
            for (record, key, definition) in changes {
                let Some(definition) = definition else {
                    if keep && let Some(history) = &history {
                        archive(
                            tx,
                            history,
                            (*record, &scope_text, key),
                            None,
                            (revision, &actor),
                        )?;
                    }
                    let sql = format!(
                        "DELETE FROM {} WHERE scope = $1 AND key = $2",
                        table(*record)
                    );
                    let at = [scope_text.clone().into(), key.as_str().into()];
                    changed |= tx.execute(&sql, &at)? > 0;
                    continue;
                };
                check_written(tx, (*record, &scope_text, key), definition)?;
                if keep && let Some(history) = &history {
                    archive(
                        tx,
                        history,
                        (*record, &scope_text, key),
                        Some(definition),
                        (revision, &actor),
                    )?;
                }
                let sql = format!(
                    "INSERT INTO {} (scope, key, definition, revision) VALUES ($1, $2, $3, $4) \
                     ON CONFLICT (scope, key) DO UPDATE SET definition = excluded.definition, \
                     revision = excluded.revision",
                    table(*record)
                );
                changed |= tx.execute(
                    &sql,
                    &[
                        scope_text.clone().into(),
                        key.as_str().into(),
                        definition.text().into(),
                        revision.into(),
                    ],
                )? > 0;
            }
            Ok(changed)
        })
    }
}

impl ConfigProvider for SqlProvider {
    fn load(&self, station: &str) -> Result<ConfigSnapshot, RosterError> {
        let rows = self
            .db
            .read(|tx| {
                refuse_renamed_tables(&self.db, tx)?;
                records(tx)
            })
            .map_err(failed)?;
        snapshot(&rows, station, false)
    }

    fn load_degraded(&self, station: &str) -> Result<ConfigSnapshot, RosterError> {
        let rows = self
            .db
            .read(|tx| {
                refuse_renamed_tables(&self.db, tx)?;
                records(tx)
            })
            .map_err(failed)?;
        snapshot(&rows, station, true)
    }

    fn changes_since(
        &self,
        station: &str,
        since: ConfigRevision,
    ) -> Result<Option<ConfigSnapshot>, RosterError> {
        if self.revision(station)? == since {
            return Ok(None);
        }
        self.load(station).map(Some)
    }

    fn revision(&self, _station: &str) -> Result<ConfigRevision, RosterError> {
        let rows = self
            .db
            .read_one("SELECT revision FROM ai6_clock WHERE name = 'config'", &[])
            .map_err(failed)?;
        revision_of(match rows.first() {
            Some(row) => row.int(0).map_err(failed)?,
            None => 0,
        })
    }

    fn definitions(
        &self,
        record: ConfigRecord,
        scope: &ConfigScope,
    ) -> Result<ConfigDefinitions, RosterError> {
        // One statement, with no transaction around it: one round trip, and the revision and the
        // rows of one snapshot.
        let Records { revision, rows } = self
            .db
            .read_lone(|tx| rows_of(tx, &[record]))
            .map_err(failed)?;
        let wanted = scope.as_text();
        let records = rows
            .into_iter()
            .map(|(_, row)| row)
            .filter(|(scope, _, _)| *scope == wanted)
            .map(|(_, key, text)| {
                StoredRecord::from_text(&text)
                    .map(|definition| (key.clone(), definition))
                    .map_err(|reason| error(format!("{SOURCE}: {record} {key:?}: {reason}")))
            })
            .collect::<Result<Vec<_>, _>>()?;
        Ok(ConfigDefinitions {
            revision: revision_of(revision)?,
            records,
            writable: true,
        })
    }

    fn put(
        &self,
        record: ConfigRecord,
        scope: &ConfigScope,
        key: &str,
        definition: &StoredRecord,
    ) -> Result<ConfigRevision, RosterError> {
        if key.trim().is_empty() || !definition.is_object() {
            return Err(error(format!(
                "{SOURCE}: a {record} needs a key and a JSON object"
            )));
        }
        check_placement(record, scope, key, &SOURCE)?;
        let text = definition.text();
        let sql = format!(
            "INSERT INTO {} (scope, key, definition, revision) VALUES ($1, $2, $3, $4) \
             ON CONFLICT (scope, key) DO UPDATE SET definition = excluded.definition, \
             revision = excluded.revision",
            table(record)
        );
        let scope_text = scope.as_text();
        let (history, actor) = (self.history_now(), super::actor());
        let kept = definition.clone();
        self.change(scope, move |tx, revision| {
            check_written(tx, (record, &scope_text, key), &kept)?;
            if let Some(history) = &history {
                archive(
                    tx,
                    history,
                    (record, &scope_text, key),
                    Some(&kept),
                    (revision, &actor),
                )?;
            }
            Ok(tx.execute(
                &sql,
                &[scope_text.into(), key.into(), text.into(), revision.into()],
            )? > 0)
        })?
        .ok_or_else(|| {
            error_of(
                RosterErrorKind::Unavailable,
                format!("{SOURCE}: the {record} {key:?} was not stored"),
            )
        })
    }

    fn put_if(
        &self,
        record: ConfigRecord,
        scope: &ConfigScope,
        key: &str,
        expected: Option<&StoredRecord>,
        definition: &StoredRecord,
    ) -> Result<ConfigRevision, RosterError> {
        if key.trim().is_empty() || !definition.is_object() {
            return Err(error(format!(
                "{SOURCE}: a {record} needs a key and a JSON object"
            )));
        }
        check_placement(record, scope, key, &SOURCE)?;
        let text = definition.text();
        let sql = format!(
            "INSERT INTO {} (scope, key, definition, revision) VALUES ($1, $2, $3, $4) \n             ON CONFLICT (scope, key) DO UPDATE SET definition = excluded.definition, \n             revision = excluded.revision",
            table(record)
        );
        let scope_text = scope.as_text();
        let (history, actor) = (self.history_now(), super::actor());
        let kept = definition.clone();
        self.change(scope, move |tx, revision| {
            let stored = family(tx, record)?
                .into_iter()
                .find(|(row_scope, row_key, _)| *row_scope == scope_text && row_key == key)
                .map(|(_, _, text)| StoredRecord::from_text(&text))
                .transpose()
                .map_err(|reason| io::Error::new(io::ErrorKind::InvalidData, reason))?;
            if stored.as_ref() != expected {
                return Err(io::Error::new(io::ErrorKind::AlreadyExists, "changed"));
            }
            check_written(tx, (record, &scope_text, key), &kept)?;
            if let Some(history) = &history {
                archive(
                    tx,
                    history,
                    (record, &scope_text, key),
                    Some(&kept),
                    (revision, &actor),
                )?;
            }
            Ok(tx.execute(
                &sql,
                &[scope_text.into(), key.into(), text.into(), revision.into()],
            )? > 0)
        })
        .map_err(|failure| {
            if failure.kind() == RosterErrorKind::Conflict {
                conflict(record, key)
            } else {
                failure
            }
        })?
        .ok_or_else(|| {
            error_of(
                RosterErrorKind::Unavailable,
                format!("{SOURCE}: the {record} {key:?} was not stored"),
            )
        })
    }

    fn remove(
        &self,
        record: ConfigRecord,
        scope: &ConfigScope,
        key: &str,
    ) -> Result<Option<ConfigRevision>, RosterError> {
        let sql = format!(
            "DELETE FROM {} WHERE scope = $1 AND key = $2",
            table(record)
        );
        let scope_text = scope.as_text();
        let (history, actor) = (self.history_now(), super::actor());
        self.change(scope, move |tx, revision| {
            if let Some(history) = &history {
                archive(
                    tx,
                    history,
                    (record, &scope_text, key),
                    None,
                    (revision, &actor),
                )?;
            }
            Ok(tx.execute(&sql, &[scope_text.into(), key.into()])? > 0)
        })
    }

    fn keep_history(&self, keep: usize, show: ConfigShow) {
        let history = History { keep, show };
        // What is already kept is shown as this build shows it, once, so a version kept by an older one
        // loses what it did not hide. A handle that cannot write leaves them as they are.
        if keep > 0
            && let Err(reason) = self.reshow_all(&history)
            && reason.kind() != io::ErrorKind::PermissionDenied
        {
            eprintln!(
                "ai6: the versions kept of the configuration's records are not all shown as this build shows them: {reason}"
            );
        }
        *self
            .history
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = Some(history);
    }

    fn versions(
        &self,
        record: ConfigRecord,
        scope: &ConfigScope,
        key: &str,
    ) -> Result<Vec<ConfigVersion>, RosterError> {
        let (name, scope_text, key_text) = (record.name(), scope.as_text(), key.to_owned());
        self.db
            .read(move |tx| {
                tx.query(
                    "SELECT revision, written_at, person, definition FROM ai6_config_history 
                     WHERE record = $1 AND scope = $2 AND key = $3 ORDER BY revision DESC",
                    &[name.into(), scope_text.into(), key_text.clone().into()],
                )?
                .into_iter()
                .map(|row| {
                    let definition = StoredRecord::from_text(&row.text(3)?)
                        .map_err(|reason| io::Error::new(io::ErrorKind::InvalidData, reason))?;
                    Ok(ConfigVersion::new(
                        record,
                        &key_text,
                        (
                            u64::try_from(row.int(0)?).unwrap_or(0),
                            row.real(1)? as i64,
                            &row.text(2)?,
                        ),
                        definition,
                    ))
                })
                .collect::<io::Result<Vec<_>>>()
            })
            .map_err(failed)
    }

    fn reviewed_destinations(&self) -> Result<super::ReviewedDestinations, RosterError> {
        let rows = self
            .db
            .read(|tx| {
                tx.query(
                    "SELECT record, scope, key, digest FROM ai6_config_destinations",
                    &[],
                )?
                .into_iter()
                .map(|row| Ok((row.text(0)?, row.text(1)?, row.text(2)?, row.text(3)?)))
                .collect::<io::Result<Vec<_>>>()
            })
            .map_err(failed)?;
        let mut found = super::ReviewedDestinations::new();
        for (record, scope, key, digest) in rows {
            // One of a family or a scope this build does not know belongs to a newer one.
            let Some(record) = ConfigRecord::from_name(&record) else {
                continue;
            };
            let Some(scope) = ConfigScope::parse(&scope) else {
                continue;
            };
            found
                .entry((record, scope, key))
                .or_default()
                .insert(digest);
        }
        Ok(found)
    }

    fn note_destinations(
        &self,
        record: ConfigRecord,
        scope: &ConfigScope,
        key: &str,
        digests: &BTreeSet<String>,
    ) -> Result<(), RosterError> {
        let place = (record, scope.clone(), key.to_owned());
        let held = self.reviewed_destinations()?.remove(&place);
        // Every write tells the Stations to read again.
        if held.unwrap_or_default() == *digests {
            return Ok(());
        }
        let (name, scope, key) = (record.name(), scope.as_text(), key.to_owned());
        self.db
            .write(Clock::Config, |tx, _| {
                tx.execute(
                    "DELETE FROM ai6_config_destinations \
                     WHERE record = $1 AND scope = $2 AND key = $3",
                    &[name.into(), scope.clone().into(), key.clone().into()],
                )?;
                for digest in digests {
                    tx.execute(
                        "INSERT INTO ai6_config_destinations (record, scope, key, digest) \
                         VALUES ($1, $2, $3, $4)",
                        &[
                            name.into(),
                            scope.clone().into(),
                            key.clone().into(),
                            digest.clone().into(),
                        ],
                    )?;
                }
                Ok(())
            })
            .map_err(failed)
    }

    /// Stores every record in one transaction, checked once at the end.
    fn put_all(
        &self,
        scope: &ConfigScope,
        records: &[(ConfigRecord, String, StoredRecord)],
    ) -> Result<Option<ConfigRevision>, RosterError> {
        self.store_all(scope, records, &[], true)
    }

    fn put_all_if(
        &self,
        scope: &ConfigScope,
        records: &[(ConfigRecord, String, StoredRecord)],
        expected: &[(ConfigRecord, String, Option<StoredRecord>)],
    ) -> Result<Option<ConfigRevision>, RosterError> {
        self.store_all(scope, records, expected, true)
    }

    fn change_if(
        &self,
        scope: &ConfigScope,
        changes: &[(ConfigRecord, String, Option<StoredRecord>)],
        expected: &[(ConfigRecord, String, Option<StoredRecord>)],
        families: &[FamilyAsRead],
    ) -> Result<Option<ConfigRevision>, RosterError> {
        self.change_all(scope, changes, (expected, families), true)
    }

    fn check_all(
        &self,
        scope: &ConfigScope,
        records: &[(ConfigRecord, String, StoredRecord)],
    ) -> Result<(), RosterError> {
        self.store_all(scope, records, &[], false).map(|_| ())
    }

    fn scopes(&self) -> Result<Vec<ConfigScope>, RosterError> {
        let records = self.db.read(records).map_err(failed)?;
        let mut scopes: BTreeSet<ConfigScope> = [ConfigScope::Global].into();
        for (_, (scope, _, _)) in &records.rows {
            if let Some(scope) = ConfigScope::parse(scope) {
                scopes.insert(scope);
            }
        }
        Ok(scopes.into_iter().collect())
    }
}

#[cfg(test)]
mod tests {
    use super::super::{references_to, replace_station_pins, station_pin_conflicts};
    use super::*;
    use crate::directorates::m::config::stored::json;

    const GLOBAL: ConfigScope = ConfigScope::Global;

    fn seed(provider: &SqlProvider) {
        for (record, key, definition) in [
            (
                ConfigRecord::Operation,
                "G",
                json!({"roster": ["007", "008"]}),
            ),
            (
                ConfigRecord::Role,
                "case-officer",
                json!({"purpose": "Runs a Mission end to end.", "policy": "Report to M."}),
            ),
            (
                ConfigRecord::Agent,
                "007",
                json!({"handler": "mock-agent", "roles": ["case-officer"], "priority": 5}),
            ),
            (
                ConfigRecord::Agent,
                "008",
                json!({"extends": "007", "priority": 1}),
            ),
            (
                ConfigRecord::Cover,
                "house",
                json!({"description": "House style.", "trailers": ["Assisted-by"]}),
            ),
        ] {
            provider.put(record, &GLOBAL, key, &definition).unwrap();
        }
    }

    /// A charge that names an Agent is given the loadout named for it, once, after the loadouts
    /// it already names; a charge of another Agent keeps what it has.
    fn a_charge_gets_the_loadout_named_for_its_agent_once(location: &str) {
        use crate::directorates::q::loadout_migration::migrate_charges;
        let provider = SqlProvider::open(location).unwrap();
        seed(&provider);
        // An Agent that keeps a charge holds the clearance it needs.
        provider
            .put(
                ConfigRecord::Agent,
                &GLOBAL,
                "007",
                &json!({
                    "handler": "mock-agent",
                    "roles": ["case-officer"],
                    "priority": 5,
                    "clearance": "00"
                }),
            )
            .unwrap();
        for (key, definition) in [
            (
                "operation:G",
                json!({"agent": "007", "loadouts": ["review-tools"]}),
            ),
            ("m", json!({"agent": "008"})),
        ] {
            provider
                .put(ConfigRecord::Charge, &GLOBAL, key, &definition)
                .unwrap();
        }
        let loadouts = || {
            provider
                .definitions(ConfigRecord::Charge, &GLOBAL)
                .unwrap()
                .records
                .into_iter()
                .map(|(key, record)| {
                    let charge = record.read::<crate::ChargeDefinition>().unwrap();
                    (key, charge.loadouts)
                })
                .collect::<Vec<_>>()
        };
        let keyed = vec!["007".to_owned()];
        assert_eq!(migrate_charges(&provider, &keyed).unwrap(), 1);
        let expected = vec![
            ("m".to_owned(), Vec::<String>::new()),
            (
                "operation:G".to_owned(),
                vec!["review-tools".to_owned(), "007".to_owned()],
            ),
        ];
        assert_eq!(loadouts(), expected);
        assert_eq!(
            migrate_charges(&provider, &keyed).unwrap(),
            0,
            "a second pass"
        );
        assert_eq!(loadouts(), expected);
    }

    /// Moneypenny's settings name the loadout named for her codename, once, after the loadouts
    /// they already name; with no entry named for her, or none of her settings stored yet, nothing
    /// is written for one that is not there.
    fn moneypenny_gets_the_loadout_named_for_her_once(location: &str) {
        use crate::directorates::q::loadout_migration::migrate_assistant;
        let provider = SqlProvider::open(location).unwrap();
        seed(&provider);
        let names = |provider: &SqlProvider| {
            provider
                .definitions(ConfigRecord::Assistant, &GLOBAL)
                .unwrap()
                .records
                .into_iter()
                .map(|(_, record)| {
                    record
                        .read::<crate::AssistantSettings>()
                        .unwrap()
                        .loadouts()
                        .to_vec()
                })
                .collect::<Vec<_>>()
        };
        let other = vec!["007".to_owned()];
        assert!(!migrate_assistant(&provider, &other).unwrap());
        assert!(
            names(&provider).is_empty(),
            "no entry is hers: nothing is written"
        );

        // No settings stored yet: the entry makes them.
        let keyed = vec!["007".to_owned(), "moneypenny".to_owned()];
        assert!(migrate_assistant(&provider, &keyed).unwrap());
        assert_eq!(names(&provider), [["moneypenny"]]);
        assert!(!migrate_assistant(&provider, &keyed).unwrap(), "once");

        // Settings that name others keep them, and hers follows.
        provider
            .put(
                ConfigRecord::Assistant,
                &GLOBAL,
                "settings",
                &json!({"loadouts": ["read-only"]}),
            )
            .unwrap();
        assert!(migrate_assistant(&provider, &keyed).unwrap());
        assert_eq!(names(&provider), [["read-only", "moneypenny"]]);
        assert!(!migrate_assistant(&provider, &keyed).unwrap());
        assert_eq!(names(&provider), [["read-only", "moneypenny"]]);
    }

    fn a_roster_is_built_from_typed_rows_and_shared_by_revision(location: &str) {
        let station_a = SqlProvider::open(location).unwrap();
        let empty = station_a.load("").unwrap();
        assert_eq!(empty.roster.operations().count(), 0);
        assert!(
            station_a
                .changes_since("", empty.revision)
                .unwrap()
                .is_none()
        );

        seed(&station_a);
        let station_b = SqlProvider::open(location).unwrap();
        let seeded = station_b
            .changes_since("b", empty.revision)
            .unwrap()
            .unwrap();
        assert_ne!(seeded.revision, empty.revision);
        assert_eq!(station_a.revision("a").unwrap(), seeded.revision);
        assert_eq!(seeded.roster.operation("G").unwrap().roster, ["007", "008"]);
        let inherited = seeded.roster.agent(Some("G"), "008").unwrap();
        assert_eq!(
            (inherited.handler.as_deref(), inherited.priority),
            (Some("mock-agent"), 1),
            "008 extends 007"
        );
        assert!(seeded.roster.cover("house").is_ok());
        assert!(
            seeded.roster.cover("covert").is_ok(),
            "built-in covers stay"
        );
        assert!(
            station_a
                .changes_since("a", seeded.revision)
                .unwrap()
                .is_none()
        );

        let agents = station_a.definitions(ConfigRecord::Agent, &GLOBAL).unwrap();
        assert_eq!(agents.revision, seeded.revision);
        assert_eq!(
            agents.records,
            [
                (
                    "007".to_owned(),
                    json!({"handler": "mock-agent", "roles": ["case-officer"], "priority": 5})
                ),
                ("008".to_owned(), json!({"extends": "007", "priority": 1})),
            ]
        );

        assert!(
            station_b
                .remove(ConfigRecord::Cover, &GLOBAL, "house")
                .unwrap()
                .is_some()
        );
        assert_eq!(
            station_b
                .remove(ConfigRecord::Cover, &GLOBAL, "house")
                .unwrap(),
            None
        );
        let changed = station_a
            .changes_since("a", seeded.revision)
            .unwrap()
            .unwrap();
        assert!(changed.roster.cover("house").is_err());
    }

    fn a_tree_of_operations_loads_the_same_through_sql_files_and_code(location: &str) {
        let provider = SqlProvider::open(location).unwrap();
        let south_record = json!({"path": "/srv/fortitude-south", "parent": "FORTITUDE"});
        assert!(
            provider
                .put(
                    ConfigRecord::Operation,
                    &GLOBAL,
                    "SOUTH",
                    &json!({"parent": "FORTITUDE"})
                )
                .is_err(),
            "its parent is not stored yet"
        );
        for (key, definition) in [
            (
                "BODYGUARD",
                json!({"station_labels": {"site": "london"}, "green_ink": {"preset": "licensed"}}),
            ),
            ("FORTITUDE", json!({"parent": "BODYGUARD"})),
            ("SOUTH", south_record),
        ] {
            provider
                .put(ConfigRecord::Operation, &GLOBAL, key, &definition)
                .unwrap();
        }
        let from_sql = provider.load("").unwrap().roster;
        assert_eq!(from_sql.lineage("SOUTH"), ["FORTITUDE", "BODYGUARD"]);
        let south = from_sql.operation("SOUTH").unwrap();
        assert_eq!(south.station_labels["site"], "london");
        assert_eq!(
            south.origins().get("green_ink.preset").map(String::as_str),
            Some("BODYGUARD")
        );

        let refused = provider
            .remove(ConfigRecord::Operation, &GLOBAL, "FORTITUDE")
            .unwrap_err();
        assert!(
            refused.to_string().contains("not a registered Operation"),
            "{refused}"
        );
        let shallow = json!({"max_operation_depth": 2});
        let key = ConfigRecord::SINGLETON_KEY;
        assert!(
            provider
                .put(ConfigRecord::Roster, &GLOBAL, key, &shallow)
                .is_err()
        );
        provider
            .put(
                ConfigRecord::Roster,
                &GLOBAL,
                key,
                &json!({"max_operation_depth": "none"}),
            )
            .unwrap();
        let unbounded = provider.load("").unwrap().roster;
        assert_eq!(
            unbounded.settings().max_operation_depth,
            crate::bounds::Limit::UNBOUNDED
        );

        let dir = tempfile::tempdir().unwrap();
        crate::directorates::m::config::export(&provider, dir.path()).unwrap();
        let from_files = super::super::FileProvider::new(dir.path())
            .load("")
            .unwrap()
            .roster;
        let from_code = crate::Roster::builder()
            .operation(crate::Operation::new("BODYGUARD"))
            .operation(crate::Operation::new("FORTITUDE").parent("BODYGUARD"))
            .operation({
                let mut south = crate::Operation::new("SOUTH").parent("FORTITUDE");
                south.path = Some("/srv/fortitude-south".into());
                south
            })
            .max_operation_depth(crate::bounds::Limit::UNBOUNDED)
            .build()
            .unwrap();
        for id in ["BODYGUARD", "FORTITUDE", "SOUTH"] {
            assert_eq!(from_files.operation(id), unbounded.operation(id), "{id}");
        }
        // Records built in code take nothing from their parent: only the tree is the same.
        for roster in [&from_files, &from_code] {
            assert_eq!(roster.settings(), unbounded.settings());
            assert_eq!(roster.subtree("BODYGUARD"), unbounded.subtree("BODYGUARD"));
            assert_eq!(roster.lineage("SOUTH"), unbounded.lineage("SOUTH"));
        }
    }

    fn an_unacceptable_change_is_refused_and_changes_nothing(location: &str) {
        let provider = SqlProvider::open(location).unwrap();
        seed(&provider);
        let good = provider.load("").unwrap();
        for (record, scope, key, definition) in [
            (
                ConfigRecord::Agent,
                GLOBAL,
                "009",
                json!({"clearance": "root"}),
            ),
            (
                ConfigRecord::Operation,
                GLOBAL,
                "L",
                json!({"on_blown": "shrug"}),
            ),
            (
                ConfigRecord::Operation,
                GLOBAL,
                "M",
                json!({"repos": ["x"]}),
            ),
            (
                ConfigRecord::Role,
                GLOBAL,
                "spy",
                json!({"purpose": "", "policy": "p"}),
            ),
            (
                ConfigRecord::Agent,
                GLOBAL,
                "010",
                json!({"extends": "nobody"}),
            ),
            (ConfigRecord::Cover, GLOBAL, "odd", json!({"unknown": true})),
            (ConfigRecord::Agent, GLOBAL, "011", json!("not an object")),
            (
                ConfigRecord::Agent,
                ConfigScope::of_station("a"),
                "012",
                json!({"handler": "mock-agent"}),
            ),
            (
                ConfigRecord::Theater,
                ConfigScope::of_station("a"),
                "box",
                json!({"access": {"carrier-pigeon": {}}}),
            ),
        ] {
            let refused = provider.put(record, &scope, key, &definition).unwrap_err();
            assert_eq!(
                refused.kind(),
                RosterErrorKind::Invalid,
                "{record:?} {key} {definition}: {refused}"
            );
        }
        let refused = provider
            .remove(ConfigRecord::Agent, &GLOBAL, "007")
            .unwrap_err();
        assert!(refused.to_string().contains("007"), "{refused}");
        assert_eq!(refused.kind(), RosterErrorKind::Invalid);
        assert!(provider.changes_since("", good.revision).unwrap().is_none());
    }

    fn a_station_pin_shadows_a_new_global_one_and_is_replaced_only_where_reported(location: &str) {
        let provider = SqlProvider::open(location).unwrap();
        let digest = |byte: &str| format!("sha256:{}", byte.repeat(32));
        let pin = |byte: &str| json!({"pin": digest(byte)});
        for (scope, byte) in [
            (GLOBAL, "aa"),
            (ConfigScope::of_station("a"), "aa"),
            (ConfigScope::of_station("b"), "aa"),
        ] {
            provider
                .put(ConfigRecord::Plugin, &scope, "x.so", &pin(byte))
                .unwrap();
        }
        let new = vec![(
            "x.so".to_owned(),
            StoredRecord::from_serde(&pin("bb")).unwrap(),
        )];
        provider
            .put(ConfigRecord::Plugin, &GLOBAL, "x.so", &pin("bb"))
            .unwrap();
        // The view of a Station with its own record says so, and names the global pin.
        let own = provider.load("a").unwrap().settings.pin_origins;
        assert_eq!(
            own["x.so"].to_string(),
            format!(
                "pinned by the station:a record, revision {}; the global record pins {}",
                provider.load("a").unwrap().revision.get(),
                digest("bb")
            )
        );
        let conflicts = station_pin_conflicts(&provider, &new).unwrap();
        let named: Vec<_> = conflicts.iter().map(|pin| pin.station.as_str()).collect();
        assert_eq!(named, ["a", "b"]);
        let reports =
            std::collections::BTreeSet::from([("a".to_owned(), "x.so".to_owned(), digest("bb"))]);
        let (replaced, left) = replace_station_pins(&provider, conflicts, &new, &reports).unwrap();
        assert_eq!(replaced.len(), 1);
        assert_eq!(left.len(), 1);
        let held = |station: &str| {
            provider
                .definitions(ConfigRecord::Plugin, &ConfigScope::of_station(station))
                .unwrap()
                .records[0]
                .1
                .get_str("pin")
                .map(str::to_owned)
        };
        assert_eq!(held("a"), Some(digest("bb")));
        assert_eq!(
            held("b"),
            Some(digest("aa")),
            "a Station that reported nothing is left alone"
        );
    }

    fn a_station_scoped_record_changes_only_that_station(location: &str) {
        let provider = SqlProvider::open(location).unwrap();
        let theater = |host: &str| json!({"access": {"ssh": {"host": host}}});
        provider
            .put(
                ConfigRecord::Theater,
                &GLOBAL,
                "box",
                &theater("global.example"),
            )
            .unwrap();
        provider
            .put(
                ConfigRecord::Theater,
                &ConfigScope::of_station("a"),
                "box",
                &theater("a.example"),
            )
            .unwrap();
        let host = |station: &str| {
            let snapshot = provider.load(station).unwrap();
            format!(
                "{:?}",
                snapshot.settings.theaters.find("box").unwrap().access
            )
        };
        assert!(host("a").contains("a.example"));
        assert!(host("b").contains("global.example"));
        assert_eq!(
            provider
                .definitions(ConfigRecord::Theater, &ConfigScope::of_station("a"))
                .unwrap()
                .records
                .len(),
            1
        );
        // A global change is checked against Station a's view too.
        let refused = provider
            .put(
                ConfigRecord::Operation,
                &GLOBAL,
                "G",
                &json!({"theater": 3}),
            )
            .unwrap_err();
        assert_eq!(refused.kind(), RosterErrorKind::Invalid);
    }

    fn an_assistant_row_gives_the_roster_its_settings(location: &str) {
        let provider = SqlProvider::open(location).unwrap();
        seed(&provider);
        let seeded = provider.load("").unwrap();
        assert_eq!(
            seeded.roster.assistant(),
            &crate::AssistantSettings::default()
        );
        assert!(
            provider
                .definitions(ConfigRecord::Assistant, &GLOBAL)
                .unwrap()
                .records
                .is_empty()
        );

        let settings = json!({
            "personal_repo": "/srv/mp/{person_digest}.git",
            "allow_elevated": true,
            "shared": {"ops": {"repo": "/srv/ops.git", "write": true}},
        });
        let key = ConfigRecord::SINGLETON_KEY;
        provider
            .put(ConfigRecord::Assistant, &GLOBAL, key, &settings)
            .unwrap();
        let other_station = SqlProvider::open(location).unwrap();
        let set = other_station
            .changes_since("", seeded.revision)
            .unwrap()
            .unwrap();
        let assistant = set.roster.assistant();
        assert!(assistant.allow_elevated());
        assert_eq!(
            assistant.personal_repo(),
            Some("/srv/mp/{person_digest}.git")
        );
        assert!(assistant.shared()["ops"].write());
        let findings = crate::directorates::m::policies::EffectivePolicy::shipped_default()
            .judge_assistant(assistant)
            .unwrap();
        assert_eq!(findings.len(), 2, "{findings:?}");
        assert_eq!(
            other_station
                .definitions(ConfigRecord::Assistant, &GLOBAL)
                .unwrap()
                .records,
            [(key.to_owned(), settings)]
        );

        for (key, definition, names) in [
            ("moneypenny", json!({}), "\"settings\""),
            (
                key,
                json!({"personal_repo": "ext::sh"}),
                "assistant.personal_repo",
            ),
            (key, json!({"allow_elevated": "yes"}), "assistant"),
            (key, json!({"unknown": true}), "unknown"),
            (
                key,
                json!({"shared": {"org": {"repo": "/srv/org.git"}}}),
                "assistant.shared",
            ),
        ] {
            let refused = provider
                .put(ConfigRecord::Assistant, &GLOBAL, key, &definition)
                .unwrap_err();
            assert_eq!(refused.kind(), RosterErrorKind::Invalid, "{refused}");
            assert!(refused.to_string().contains(names), "{refused}");
        }
        assert!(provider.changes_since("", set.revision).unwrap().is_none());

        assert!(
            provider
                .remove(ConfigRecord::Assistant, &GLOBAL, key)
                .unwrap()
                .is_some()
        );
        let removed = provider.changes_since("", set.revision).unwrap().unwrap();
        assert_eq!(
            removed.roster.assistant(),
            &crate::AssistantSettings::default()
        );
    }

    fn a_record_is_stored_only_when_it_is_what_the_writer_read(location: &str) {
        let provider = SqlProvider::open(location).unwrap();
        let key = ConfigRecord::SINGLETON_KEY;
        let first = json!({"role": {"viewer": {"actions": ["mission.read"]}}});
        let second = json!({"role": {"viewer": {"actions": ["mission.read", "run.read"]}}});
        let access = ConfigRecord::Access;
        provider.put_if(access, &GLOBAL, key, None, &first).unwrap();
        let stale = provider
            .put_if(access, &GLOBAL, key, None, &second)
            .unwrap_err();
        assert_eq!(stale.kind(), RosterErrorKind::Conflict, "{stale}");
        let wrong = provider
            .put_if(access, &GLOBAL, key, Some(&second), &second)
            .unwrap_err();
        assert_eq!(wrong.kind(), RosterErrorKind::Conflict);
        provider
            .put_if(access, &GLOBAL, key, Some(&first), &second)
            .unwrap();
        let stored = provider.definitions(access, &GLOBAL).unwrap().records;
        assert_eq!(stored, [(key.to_owned(), second.clone())]);
        let invalid = provider
            .put_if(
                access,
                &GLOBAL,
                key,
                Some(&second),
                &json!({"role": {"x": {"actions": []}}}),
            )
            .unwrap_err();
        assert_eq!(invalid.kind(), RosterErrorKind::Invalid, "{invalid}");
        let still = provider.definitions(access, &GLOBAL).unwrap().records;
        assert_eq!(
            still,
            [(key.to_owned(), second)],
            "a refused write changes nothing"
        );
    }

    fn run(case: fn(&str)) {
        #[cfg(feature = "sqlite")]
        {
            let store = crate::directorates::registry::suite::SqliteStore::new();
            case(&store.location());
        }
        #[cfg(feature = "postgres")]
        match crate::directorates::registry::suite::PostgresStore::new() {
            Some(store) => case(&store.location()),
            None => eprintln!(
                "skipped the PostgreSQL run: {} is not set",
                crate::directorates::registry::suite::POSTGRES_URL_ENV
            ),
        }
    }

    /// What a load asks of a database far away: the renamed-table check and the one statement
    /// for the revision and every family, whatever the number of families.
    fn a_load_asks_for_the_snapshot_in_one_statement(location: &str) {
        let provider = SqlProvider::open(location).unwrap();
        seed(&provider);
        let database = provider.database();
        let asked = |work: &dyn Fn()| {
            let before = database.tally();
            work();
            let after = database.tally();
            (
                after.transactions - before.transactions,
                after.statements - before.statements,
            )
        };
        let (transactions, statements) = asked(&|| {
            provider.load("").unwrap();
        });
        let (degraded_transactions, degraded) = asked(&|| {
            provider.load_degraded("").unwrap();
        });
        eprintln!("a load: {transactions} transactions, {statements} statements");
        // Before: the clock and each of the 28 families was a statement of its own.
        assert_eq!(transactions, 1);
        assert!(statements <= 3, "{statements} statements");
        assert_eq!(
            (degraded_transactions, degraded),
            (transactions, statements)
        );
        // A family and the revision it is at, read for an administrator or a check: one statement.
        let (_, one) = asked(&|| {
            provider.definitions(ConfigRecord::Agent, &GLOBAL).unwrap();
        });
        assert_eq!(one, 1);
    }

    #[test]
    fn a_load_asks_for_the_snapshot_in_one_statement_on_every_database() {
        run(a_load_asks_for_the_snapshot_in_one_statement);
    }

    /// The statement that reads every family reads each family's rows: a record in each table
    /// comes back as the family reading it alone reads it.
    fn the_snapshot_statement_reads_what_each_family_holds(location: &str) {
        let provider = SqlProvider::open(location).unwrap();
        seed(&provider);
        let read = provider
            .db
            .read(|tx| {
                let together = records(tx)?;
                let mut alone = Vec::new();
                for record in ConfigRecord::ALL {
                    alone.extend(family(tx, record)?.into_iter().map(|row| (record, row)));
                }
                Ok::<_, io::Error>((together, alone))
            })
            .unwrap();
        assert!(!read.1.is_empty());
        assert_eq!(read.0.rows, read.1);
        assert_eq!(
            revision_of(read.0.revision).unwrap(),
            provider.revision("").unwrap()
        );
    }

    #[test]
    fn the_snapshot_statement_reads_what_each_family_holds_on_every_database() {
        run(the_snapshot_statement_reads_what_each_family_holds);
    }

    /// A record that cannot be read may be the one that names what is being removed.
    fn a_record_that_cannot_be_read_stops_the_search(location: &str) {
        let provider = SqlProvider::open(location).unwrap();
        seed(&provider);
        assert_eq!(
            references_to(&provider, ConfigRecord::Agent, &GLOBAL, "007")
                .unwrap()
                .len(),
            2,
            "008 extends it and G holds it"
        );
        provider
            .db
            .write(Clock::Config, |tx, _| {
                tx.execute("UPDATE ai6_config_role SET definition = 'not json'", &[])
            })
            .unwrap();
        assert!(references_to(&provider, ConfigRecord::Agent, &GLOBAL, "007").is_err());
    }

    /// A fragment a role's policy writes is named by that role.
    fn a_fragment_in_use_is_named_by_its_roles(location: &str) {
        let provider = SqlProvider::open(location).unwrap();
        provider
            .put(
                ConfigRecord::Fragment,
                &GLOBAL,
                "brief",
                &json!({"text": "shared"}),
            )
            .unwrap();
        provider
            .put(
                ConfigRecord::Fragment,
                &GLOBAL,
                "idle",
                &json!({"text": "unused"}),
            )
            .unwrap();
        provider
            .put(
                ConfigRecord::Role,
                &GLOBAL,
                "officer",
                &json!({"purpose": "p", "policy": "Start. {{ fragment.brief }} {{fragment.brief}}"}),
            )
            .unwrap();
        let used = references_to(&provider, ConfigRecord::Fragment, &GLOBAL, "brief").unwrap();
        assert_eq!(used.len(), 1, "{used:?}");
        assert_eq!(used[0].to_string(), "role officer (global): policy");
        assert!(
            references_to(&provider, ConfigRecord::Fragment, &GLOBAL, "idle")
                .unwrap()
                .is_empty()
        );
    }

    #[test]
    fn a_fragment_in_use_is_named_by_its_roles_on_every_database() {
        run(a_fragment_in_use_is_named_by_its_roles);
    }

    #[test]
    fn a_record_that_cannot_be_read_stops_the_search_on_every_database() {
        run(a_record_that_cannot_be_read_stops_the_search);
    }

    fn store_raw(provider: &SqlProvider, table: &str, key: &str, definition: &str) {
        let (table, key, definition) = (table.to_owned(), key.to_owned(), definition.to_owned());
        provider
            .db
            .write(Clock::Config, move |tx, revision| {
                tx.execute(
                    &format!("DELETE FROM {table} WHERE key = $1"),
                    &[key.as_str().into()],
                )?;
                tx.execute(
                    &format!(
                        "INSERT INTO {table} (scope, key, definition, revision) \
                         VALUES ('', $1, $2, $3)"
                    ),
                    &[
                        key.as_str().into(),
                        definition.as_str().into(),
                        crate::directorates::registry::sql::db::Value::Int(revision),
                    ],
                )
            })
            .unwrap();
    }

    /// An Operation stored with its workspace fields under `workspace.settings`, and one a
    /// release cannot read at all.
    fn a_stored_record_a_release_cannot_read_is_refused_alone(location: &str) {
        let provider = SqlProvider::open(location).unwrap();
        seed(&provider);
        store_raw(
            &provider,
            "ai6_config_operation",
            "G",
            r#"{"roster": ["007"], "workspace": {"provider": "git", "settings": {"base": "trunk"}}}"#,
        );
        store_raw(
            &provider,
            "ai6_config_operation",
            "H",
            r#"{"roster": ["007"], "workspace": {"mystery": 1}}"#,
        );
        assert!(
            provider.load("").is_err(),
            "a running Station refuses the whole revision"
        );
        let loaded = provider
            .load_degraded("")
            .expect("the gateway and Station still start");
        assert_eq!(
            loaded.roster.operation("G").unwrap().workspace.base,
            "trunk",
            "the current shape reads"
        );
        assert!(loaded.roster.operation("H").is_err(), "left out");
        assert_eq!(loaded.refused.len(), 1, "{:?}", loaded.refused);
        let refused = &loaded.refused[0];
        assert_eq!(
            (refused.family.as_str(), refused.key.as_str()),
            ("operation", "H")
        );
        assert!(refused.reason.contains("mystery"), "{}", refused.reason);

        // A change is still checked whole: the unreadable record is no reason to take it.
        let refusal = provider
            .put(
                ConfigRecord::Operation,
                &GLOBAL,
                "J",
                &json!({"workspace": {"mystery": 1}}),
            )
            .unwrap_err();
        assert_eq!(refusal.kind(), RosterErrorKind::Invalid, "{refusal}");
    }

    #[test]
    fn a_sql_record_a_release_cannot_read_is_refused_alone() {
        run(a_stored_record_a_release_cannot_read_is_refused_alone);
    }

    /// A theater, a loadout-family record and the gateway's sign-in a release cannot read are
    /// left out and named, and one whose absence would drop a check is not.
    fn a_stale_record_of_a_family_read_apart_is_left_out_and_one_that_drops_a_check_is_not(
        location: &str,
    ) {
        let provider = SqlProvider::open(location).unwrap();
        seed(&provider);
        store_raw(
            &provider,
            "ai6_config_theater",
            "good",
            r#"{"access": {"ssh": {"host": "a.example"}}}"#,
        );
        store_raw(
            &provider,
            "ai6_config_theater",
            "stale",
            r#"{"mystery": "hunter2"}"#,
        );
        store_raw(
            &provider,
            "ai6_config_sandbox",
            "stale",
            r#"{"mystery": 1}"#,
        );
        store_raw(
            &provider,
            "ai6_config_loadout",
            "008",
            r#"{"sandbox": "stale"}"#,
        );
        store_raw(
            &provider,
            "ai6_config_unex",
            ConfigRecord::SINGLETON_KEY,
            r#"{"mystery": 1}"#,
        );
        assert!(provider.load("").is_err());
        let loaded = provider
            .load_degraded("")
            .expect("the rest of the configuration loads");
        let mut named: Vec<(&str, &str)> = loaded
            .refused
            .iter()
            .map(|record| (record.family.as_str(), record.key.as_str()))
            .collect();
        named.sort_unstable();
        assert_eq!(
            named,
            [
                ("agent", "008"),
                ("loadout", "008"),
                // The seeded Operation names Agent 008, so it goes with it.
                ("operation", "G"),
                ("sandbox", "stale"),
                ("theater", "stale"),
                ("unex", ConfigRecord::SINGLETON_KEY),
            ]
        );
        assert!(loaded.settings.theaters.find("good").is_some());
        assert!(
            !loaded
                .refused
                .iter()
                .any(|record| record.to_string().contains("hunter2"))
        );

        // A narrowing sign-in record is never left out, and the answer says why.
        store_raw(
            &provider,
            "ai6_config_unex",
            ConfigRecord::SINGLETON_KEY,
            r#"{"authorizer": 3}"#,
        );
        let refused = provider.load_degraded("").unwrap_err().to_string();
        assert!(
            refused.contains("the unex record is not left out"),
            "{refused}"
        );
    }

    #[test]
    fn a_sql_stale_record_of_a_family_read_apart_is_left_out_and_one_that_drops_a_check_is_not() {
        run(a_stale_record_of_a_family_read_apart_is_left_out_and_one_that_drops_a_check_is_not);
    }

    /// A pool stores the account kinds the release declares; a kind it does not declare, as an
    /// earlier release spelled one, is refused as unknown.
    fn a_stored_pool_reads_the_current_account_kinds_and_refuses_an_unknown_one(location: &str) {
        let provider = SqlProvider::open(location).unwrap();
        seed(&provider);
        store_raw(
            &provider,
            "ai6_config_secret",
            "carol",
            r#"{"env": "CAROL_KEY"}"#,
        );
        store_raw(
            &provider,
            "ai6_config_pool",
            "codex-team",
            r#"{"handler": "codex", "account": {"carol": {"kind": "openai-api-key"}, "dave": {"kind": "codex-access-token"}}}"#,
        );
        let loaded = provider.load("").expect("the pool loads");
        let pool = loaded
            .settings
            .loadouts
            .pool("codex-team")
            .expect("the pool");
        let carol = pool
            .get("carol")
            .and_then(crate::directorates::q::Account::provided);
        assert_eq!(
            carol.map(|provided| (provided.provider_id(), provided.kind_id())),
            Some(("openai_accounts", "openai-api-key")),
            "the table of kinds names the provider"
        );
        assert_eq!(
            pool.get("dave").map(crate::directorates::q::Account::kind),
            Some(crate::directorates::q::AccountKind::CodexAccessToken)
        );
        store_raw(
            &provider,
            "ai6_config_pool",
            "codex-team",
            r#"{"handler": "codex", "account": {"carol": {"kind": "codex-api-key"}}}"#,
        );
        let refused = provider
            .load("")
            .expect_err("the old kind is not read")
            .to_string();
        assert!(
            refused.contains("kind \"codex-api-key\" is unknown")
                && refused.contains("openai-api-key"),
            "{refused}"
        );
    }

    #[test]
    fn a_sql_pool_reads_the_current_account_kinds_and_refuses_an_unknown_one() {
        run(a_stored_pool_reads_the_current_account_kinds_and_refuses_an_unknown_one);
    }

    fn a_stored_family_a_release_renamed_is_refused_by_name(location: &str) {
        let provider = SqlProvider::open(location).unwrap();
        seed(&provider);
        assert!(provider.load("").is_ok());
        provider
            .db
            .write(Clock::Config, |tx, _| {
                tx.execute(
                    "CREATE TABLE ai6_config_watch (scope TEXT NOT NULL DEFAULT '', \
                     key TEXT NOT NULL, definition TEXT NOT NULL, revision BIGINT NOT NULL, \
                     PRIMARY KEY (scope, key))",
                    &[],
                )
            })
            .unwrap();
        assert!(provider.load("").is_ok(), "an empty old table says nothing");
        store_raw(&provider, "ai6_config_watch", "operation:G", "{}");
        let refused = provider.load("").unwrap_err().to_string();
        assert!(refused.contains("`[watch]` is now `[charge]`"), "{refused}");
    }

    #[test]
    fn a_stored_family_a_release_renamed_is_refused_by_name_on_every_database() {
        run(a_stored_family_a_release_renamed_is_refused_by_name);
    }

    #[test]
    fn a_stored_charge_gets_the_loadout_named_for_its_agent_once() {
        run(a_charge_gets_the_loadout_named_for_its_agent_once);
    }

    #[test]
    fn the_first_station_migrates_charges_with_loadouts_stored_at_another_station() {
        run(|location| {
            use crate::directorates::m::mission::MissionStore;
            use crate::directorates::q::loadout_migration::migrate;
            let provider = SqlProvider::open(location).unwrap();
            seed(&provider);
            provider
                .put(
                    ConfigRecord::Agent,
                    &GLOBAL,
                    "007",
                    &json!({
                        "handler": "mock-agent", "roles": ["case-officer"], "clearance": "00"
                    }),
                )
                .unwrap();
            provider
                .put(
                    ConfigRecord::Charge,
                    &GLOBAL,
                    "station:south",
                    &json!({"agent": "007"}),
                )
                .unwrap();
            provider
                .put(
                    ConfigRecord::Loadout,
                    &ConfigScope::of_station("south"),
                    "007",
                    &json!({}),
                )
                .unwrap();
            provider
                .put(
                    ConfigRecord::Loadout,
                    &ConfigScope::of_station("north"),
                    "general-tools",
                    &json!({}),
                )
                .unwrap();
            let registry = SqlOptions::default().open_sql_registry(location).unwrap();
            let north = provider.load("north").unwrap().settings.loadouts;
            let south = provider.load("south").unwrap().settings.loadouts;
            assert!(north.entry("007").is_err());
            assert!(north.entry("general-tools").is_ok());
            migrate(
                &north,
                &registry,
                &mut MissionStore::default(),
                &provider,
                "north",
            );
            migrate(
                &south,
                &registry,
                &mut MissionStore::default(),
                &provider,
                "south",
            );
            let charges = provider.definitions(ConfigRecord::Charge, &GLOBAL).unwrap();
            let charge = charges.records[0]
                .1
                .read::<crate::ChargeDefinition>()
                .unwrap();
            assert_eq!(charge.loadouts, ["007"]);
        });
    }

    #[test]
    fn a_stored_moneypenny_gets_the_loadout_named_for_her_once() {
        run(moneypenny_gets_the_loadout_named_for_her_once);
    }

    #[test]
    fn a_sql_roster_is_built_from_typed_rows_and_shared_by_revision() {
        run(a_roster_is_built_from_typed_rows_and_shared_by_revision);
    }

    #[test]
    fn a_tree_of_operations_loads_the_same_through_every_provider() {
        run(a_tree_of_operations_loads_the_same_through_sql_files_and_code);
    }

    #[test]
    fn an_unacceptable_sql_change_is_refused_and_changes_nothing() {
        run(an_unacceptable_change_is_refused_and_changes_nothing);
    }

    #[test]
    fn a_sql_station_pin_shadows_a_new_global_one_and_is_replaced_only_where_reported() {
        run(a_station_pin_shadows_a_new_global_one_and_is_replaced_only_where_reported);
    }

    #[test]
    fn a_sql_station_scoped_record_changes_only_that_station() {
        run(a_station_scoped_record_changes_only_that_station);
    }

    #[test]
    fn a_sql_record_is_stored_only_when_it_is_what_the_writer_read() {
        run(a_record_is_stored_only_when_it_is_what_the_writer_read);
    }

    /// Stores two secrets and a pool together, only while the pool is what the writer read.
    fn a_conditional_put_all_stores_only_while_each_record_is_as_expected(location: &str) {
        let provider = SqlProvider::open(location).unwrap();
        let secret = |name: &str| json!({"provider": "registry", "key": name});
        let pool = |scope: &str| {
            json!({"handler": "claude", "credential_scope": scope,
                "account": {"a": {"kind": "claude-oauth-token"}}})
        };
        let batch = |scope: &str| {
            vec![
                (ConfigRecord::Secret, "one".to_owned(), secret("one")),
                (ConfigRecord::Pool, "gw".to_owned(), pool(scope)),
            ]
        };
        let was =
            |held: Option<crate::StoredRecord>| vec![(ConfigRecord::Pool, "gw".to_owned(), held)];
        let held = || {
            provider
                .definitions(ConfigRecord::Pool, &GLOBAL)
                .unwrap()
                .records
        };
        // There is none yet: a writer that read one is refused, and nothing is stored.
        let refused = provider
            .put_all_if(&GLOBAL, &batch("global"), &was(Some(pool("global"))))
            .unwrap_err();
        assert_eq!(refused.kind(), RosterErrorKind::Conflict, "{refused}");
        assert!(held().is_empty());
        assert!(
            provider
                .definitions(ConfigRecord::Secret, &GLOBAL)
                .unwrap()
                .records
                .is_empty()
        );
        // One that read none stores both, together.
        provider
            .put_all_if(&GLOBAL, &batch("global"), &was(None))
            .unwrap();
        assert_eq!(held().len(), 1);
        assert_eq!(
            provider
                .definitions(ConfigRecord::Secret, &GLOBAL)
                .unwrap()
                .records
                .len(),
            1
        );
        // A second writer that read none now finds one, and changes nothing.
        let refused = provider
            .put_all_if(&GLOBAL, &batch("operation:G"), &was(None))
            .unwrap_err();
        assert_eq!(refused.kind(), RosterErrorKind::Conflict, "{refused}");
        assert_eq!(held()[0].1.get_str("credential_scope"), Some("global"));
        // One that read what is there stores.
        provider
            .put_all_if(&GLOBAL, &batch("operation:G"), &was(Some(pool("global"))))
            .unwrap();
        assert_eq!(held()[0].1.get_str("credential_scope"), Some("operation:G"));
    }

    #[test]
    fn a_sql_conditional_put_all_stores_only_while_each_record_is_as_expected() {
        run(a_conditional_put_all_stores_only_while_each_record_is_as_expected);
    }

    /// A removal and a write are made only while the families they were judged on are what was read, in every scope.
    fn a_change_is_made_only_while_the_families_it_was_judged_on_are_as_read(location: &str) {
        let provider = SqlProvider::open(location).unwrap();
        let borr = ConfigScope::of_station("borr");
        let server = |program: &str| json!({"command": [program]});
        let mcp = ConfigRecord::Mcp;
        let read = |scope: Option<&ConfigScope>| {
            vec![
                FamilyAsRead::read(&provider, mcp, scope).unwrap(),
                FamilyAsRead::read(&provider, ConfigRecord::Loadout, scope).unwrap(),
            ]
        };
        // The loadout families hold more than MCP servers, or they do not load.
        let secret = json!({"provider": "registry", "key": "one"});
        provider
            .put(ConfigRecord::Secret, &GLOBAL, "one", &secret)
            .unwrap();
        provider.put(mcp, &GLOBAL, "files", &server("one")).unwrap();
        provider.put(mcp, &borr, "files", &server("own")).unwrap();
        let removal = [(mcp, "files".to_owned(), None)];
        let held = |scope: &ConfigScope| provider.definitions(mcp, scope).unwrap().records;
        // Another writer names the server in a loadout meanwhile: the Station's own stays.
        let judged = [read(Some(&GLOBAL)), read(Some(&borr))].concat();
        provider
            .put(
                ConfigRecord::Loadout,
                &borr,
                "tools",
                &json!({"mcp": ["files"]}),
            )
            .unwrap();
        let refused = provider
            .change_if(&borr, &removal, &[], &judged)
            .unwrap_err();
        assert_eq!(refused.kind(), RosterErrorKind::Conflict, "{refused}");
        assert_eq!(held(&borr).len(), 1);
        // A global write judged on every scope is refused when a Station's record changes.
        let judged = read(None);
        provider.put(mcp, &borr, "files", &server("other")).unwrap();
        let write = [(mcp, "files".to_owned(), Some(server("two")))];
        let refused = provider
            .change_if(&GLOBAL, &write, &[], &judged)
            .unwrap_err();
        assert_eq!(refused.kind(), RosterErrorKind::Conflict, "{refused}");
        assert_eq!(held(&GLOBAL)[0].1, server("one"));
        // A record that is not what was expected refuses a removal too.
        let was = [(mcp, "files".to_owned(), Some(server("own")))];
        let refused = provider.change_if(&borr, &removal, &was, &[]).unwrap_err();
        assert_eq!(refused.kind(), RosterErrorKind::Conflict, "{refused}");
        // Read afresh, both are made; a removal of nothing changes nothing.
        let judged = read(None);
        assert!(
            provider
                .change_if(&GLOBAL, &write, &[], &judged)
                .unwrap()
                .is_some()
        );
        assert_eq!(held(&GLOBAL)[0].1, server("two"));
        let judged = [read(Some(&GLOBAL)), read(Some(&borr))].concat();
        assert!(
            provider
                .change_if(&borr, &removal, &[], &judged)
                .unwrap()
                .is_some()
        );
        assert!(held(&borr).is_empty());
        assert!(
            provider
                .change_if(&borr, &removal, &[], &[])
                .unwrap()
                .is_none()
        );
    }

    #[test]
    fn a_sql_change_is_made_only_while_the_families_it_was_judged_on_are_as_read() {
        run(a_change_is_made_only_while_the_families_it_was_judged_on_are_as_read);
    }

    #[test]
    fn an_assistant_row_gives_a_sql_roster_its_settings() {
        run(an_assistant_row_gives_the_roster_its_settings);
    }

    fn the_registry_record_sets_what_the_provider_reads(location: &str) {
        let provider = SqlProvider::open(location).unwrap();
        assert_eq!(
            provider.load("").unwrap().settings.limits,
            crate::ConfigLimits::default()
        );
        provider
            .put(
                ConfigRecord::Registry,
                &GLOBAL,
                ConfigRecord::SINGLETON_KEY,
                &json!({"provider": {"loadout_bytes": 4096}, "limits": {"runs": {"records": 7}}}),
            )
            .unwrap();
        let held = provider.load("").unwrap().settings;
        assert_eq!(held.limits.loadout_bytes, crate::bounds::Limit::at(4096));
        assert_eq!(
            held.registry.limits.runs.records,
            crate::bounds::Limit::at(7)
        );

        // A loadout document larger than the stored limit is refused when it is written.
        let paths: Vec<String> = (0..600).map(|n| format!("/usr/share/p{n}")).collect();
        let refused = provider
            .put(
                ConfigRecord::Sandbox,
                &GLOBAL,
                "wide",
                &json!({"read_only": paths}),
            )
            .unwrap_err();
        assert!(refused.to_string().contains("loadouts"), "{refused}");
        assert!(
            provider
                .definitions(ConfigRecord::Sandbox, &GLOBAL)
                .unwrap()
                .records
                .is_empty(),
            "nothing was stored"
        );

        // A record that is not a registry record is refused, naming it.
        let refused = provider
            .put(
                ConfigRecord::Registry,
                &GLOBAL,
                ConfigRecord::SINGLETON_KEY,
                &json!({"limits": {"nothing": 1}}),
            )
            .unwrap_err();
        assert!(refused.to_string().contains("registry"), "{refused}");
        assert_eq!(
            provider.load("").unwrap().settings.limits.loadout_bytes,
            crate::bounds::Limit::at(4096),
            "the stored record stands"
        );

        provider
            .remove(ConfigRecord::Registry, &GLOBAL, ConfigRecord::SINGLETON_KEY)
            .unwrap();
        assert_eq!(
            provider.load("").unwrap().settings.limits,
            crate::ConfigLimits::default()
        );
    }

    /// A `frames_rows` an earlier build stored outside what a write accepts now still loads, and the
    /// gateway's own check of the record lets it start.
    fn a_stored_frames_rows_outside_its_bounds_still_loads(location: &str) {
        let provider = SqlProvider::open(location).unwrap();
        for rows in [7_u64, 100_000] {
            store_raw(
                &provider,
                &table(ConfigRecord::Unex),
                ConfigRecord::SINGLETON_KEY,
                &json!({"relay": {"frames_rows": rows}}).to_string(),
            );
            let unex = provider.load("").unwrap().settings.unex;
            assert_eq!(unex.relay.frames_rows, rows);
            assert_eq!(unex.limits().validate(), Ok(()));
        }
        // The rest of that record can be changed; another number outside the bounds is refused.
        let write = |rows: u64, gap_wait: u64| {
            provider.put(
                ConfigRecord::Unex,
                &GLOBAL,
                ConfigRecord::SINGLETON_KEY,
                &json!({"relay": {"frames_rows": rows, "gap_wait": gap_wait}}),
            )
        };
        write(100_000, 7).unwrap();
        for (rows, named) in [(100_001, "65536"), (15, "16")] {
            let refused = write(rows, 7).unwrap_err().to_string();
            assert!(
                refused.contains(named) && refused.contains("frames_rows"),
                "{refused}"
            );
        }
        write(65_536, 7).unwrap();
        let refused = provider
            .put_all(
                &GLOBAL,
                &[(
                    ConfigRecord::Unex,
                    ConfigRecord::SINGLETON_KEY.to_owned(),
                    json!({"relay": {"frames_rows": 100_000}}),
                )],
            )
            .unwrap_err()
            .to_string();
        assert!(refused.contains("65536"), "{refused}");
    }

    /// A setting of how long an audit target may be that is above what the Registry keeps still loads
    /// when it is stored, and is refused, naming the bound, when it is written.
    fn a_longer_audit_target_than_the_registry_keeps_loads_and_is_not_written(location: &str) {
        let provider = SqlProvider::open(location).unwrap();
        for (record, table_name, key) in [
            (ConfigRecord::Station, "audit", "target_bytes"),
            (
                ConfigRecord::Station,
                "head_of_station",
                "audit_target_bytes",
            ),
            (ConfigRecord::Unex, "text", "roster_target_bytes"),
            (ConfigRecord::Assistant, "gateway", "audit_target_bytes"),
        ] {
            let stored = |value: &serde_json::Value| json!({table_name: {key: value}});
            for above in [serde_json::json!(2_000), serde_json::json!("none")] {
                store_raw(
                    &provider,
                    &table(record),
                    ConfigRecord::SINGLETON_KEY,
                    &stored(&above).to_string(),
                );
                provider
                    .load("")
                    .unwrap_or_else(|why| panic!("{record} {key} {above}: {why}"));
            }
            let write = |value: serde_json::Value| {
                provider.put(
                    record,
                    &GLOBAL,
                    ConfigRecord::SINGLETON_KEY,
                    &stored(&value),
                )
            };
            // What is stored may be written back, so the rest of the record can be changed.
            write("none".into()).unwrap();
            for above in [513, 2_000] {
                let refused = write(above.into()).unwrap_err().to_string();
                assert!(
                    refused.contains("512") && refused.contains(&format!("{table_name}.{key}")),
                    "{refused}"
                );
            }
            write(512.into()).unwrap();
            let refused = write("none".into()).unwrap_err().to_string();
            assert!(refused.contains("at most 512"), "{refused}");
            provider
                .remove(record, &GLOBAL, ConfigRecord::SINGLETON_KEY)
                .unwrap();
        }
    }

    #[test]
    fn a_longer_audit_target_than_the_registry_keeps_loads_and_is_not_written_on_every_database() {
        run(a_longer_audit_target_than_the_registry_keeps_loads_and_is_not_written);
    }

    #[test]
    fn a_stored_frames_rows_outside_its_bounds_still_loads_on_every_database() {
        run(a_stored_frames_rows_outside_its_bounds_still_loads);
    }

    /// The `policies` record is one global row, checked against the install when it is written.
    fn the_policies_record_is_stored_read_and_checked(location: &str) {
        let provider = SqlProvider::open(location).unwrap();
        assert_eq!(
            provider.load("").unwrap().settings.policies,
            crate::directorates::m::policies::PoliciesRecord::default()
        );
        provider
            .put(
                ConfigRecord::Policies,
                &GLOBAL,
                ConfigRecord::SINGLETON_KEY,
                &json!({"use": "lab", "policy": {"lab": {"from": "default", "rules": {"station": {"peers.pin": {"expect": "equal", "value": "true", "note": "ours"}}}}}}),
            )
            .unwrap();
        let held = provider.load("").unwrap().settings.policies;
        assert_eq!(held.using, "lab");
        assert_eq!(held.policy["lab"].base.as_deref(), Some("default"));

        // A policy in use that is nobody's is refused, naming the family; the stored record stands.
        let refused = provider
            .put(
                ConfigRecord::Policies,
                &GLOBAL,
                ConfigRecord::SINGLETON_KEY,
                &json!({"use": "nobody"}),
            )
            .unwrap_err();
        assert!(refused.to_string().contains("policies"), "{refused}");
        assert_eq!(provider.load("").unwrap().settings.policies.using, "lab");

        provider
            .remove(ConfigRecord::Policies, &GLOBAL, ConfigRecord::SINGLETON_KEY)
            .unwrap();
        assert_eq!(
            provider.load("").unwrap().settings.policies.using,
            "default"
        );
    }

    #[test]
    fn the_policies_record_is_stored_read_and_checked_on_every_database() {
        run(the_policies_record_is_stored_read_and_checked);
    }

    #[test]
    fn the_registry_record_sets_what_a_sql_provider_reads_on_every_database() {
        run(the_registry_record_sets_what_the_provider_reads);
    }

    /// The rows a `put` writes, as the text a database holds, and the family files an export of
    /// them writes.
    fn stored_rows_and_exported_files_are_the_recorded_text(location: &str) {
        let provider = SqlProvider::open(location).unwrap();
        seed(&provider);
        let rows = provider
            .db
            .read(|tx| {
                let mut all = Vec::new();
                for record in ConfigRecord::ALL {
                    all.extend(family(tx, record)?.into_iter().map(|row| (record, row)));
                }
                Ok::<_, io::Error>(all)
            })
            .unwrap();
        let mut text = String::new();
        for (record, (scope, key, definition)) in rows {
            text.push_str(&format!(
                "{}\t{scope:?}\t{key}\t{definition}\n",
                table(record)
            ));
        }
        super::super::fixtures::expected("sql_rows.txt", &text);

        let dir = tempfile::tempdir().unwrap();
        super::super::export(&provider, dir.path()).unwrap();
        let mut names: Vec<_> = std::fs::read_dir(dir.path())
            .unwrap()
            .map(|entry| entry.unwrap().file_name().into_string().unwrap())
            .collect();
        names.sort();
        let mut exported = String::new();
        for name in names {
            exported.push_str(&format!("### {name}\n"));
            exported.push_str(&std::fs::read_to_string(dir.path().join(name)).unwrap());
        }
        super::super::fixtures::expected("export.txt", &exported);
    }

    /// Rows of every family, stored as text, read as the layer the file fixtures record.
    fn rows_of_every_family_are_the_layer_with_the_recorded_digests(location: &str) {
        let provider = SqlProvider::open(location).unwrap();
        for (record, key, definition) in super::super::fixtures::records() {
            store_raw(&provider, &table(record), &key, &definition.to_string());
        }
        let records = provider.db.read::<Records, io::Error>(records).unwrap();
        let layers = layers(&records).unwrap();
        let layer = layers.get(&ConfigScope::Global).cloned().unwrap();
        super::super::fixtures::expected(
            "fingerprints.txt",
            &super::super::fixtures::digests(&layer),
        );
        assert_eq!(layer, super::super::fixtures::layer());
    }

    #[test]
    fn sql_rows_and_an_export_are_the_recorded_text_on_every_database() {
        run(stored_rows_and_exported_files_are_the_recorded_text);
    }

    #[test]
    fn sql_rows_of_every_family_have_the_recorded_digests_on_every_database() {
        run(rows_of_every_family_are_the_layer_with_the_recorded_digests);
    }

    /// The last definitions of a record are kept, oldest dropped, each shown through the hook; a
    /// record that held a definition before versions were kept has it kept first; and a database
    /// made before the table existed opens, and gains it.
    fn a_history_keeps_the_last_definitions_and_an_older_database_gains_its_table(location: &str) {
        let provider = SqlProvider::open(location).unwrap();
        let role = |purpose: &str| json!({"purpose": purpose, "policy": "Report."});
        provider
            .put(
                ConfigRecord::Role,
                &ConfigScope::Global,
                "r",
                &role("before"),
            )
            .unwrap();
        // From now on, three are kept, and a secret is not among them.
        provider.keep_history(
            3,
            std::sync::Arc::new(
                |_record: ConfigRecord,
                 _live: Option<&StoredRecord>,
                 definition: &mut StoredRecord| {
                    definition.insert("policy", "<redacted>");
                },
            ),
        );
        let _acting = crate::directorates::m::config::acting_as("someone");
        for round in 0..4 {
            provider
                .put(
                    ConfigRecord::Role,
                    &ConfigScope::Global,
                    "r",
                    &role(&format!("round {round}")),
                )
                .unwrap();
        }
        let kept = provider
            .versions(ConfigRecord::Role, &ConfigScope::Global, "r")
            .unwrap();
        let purposes: Vec<_> = kept
            .iter()
            .map(|version| version.definition.get_str("purpose").unwrap().to_owned())
            .collect();
        assert_eq!(
            purposes,
            ["round 3", "round 2", "round 1"],
            "the last three"
        );
        assert!(kept.iter().all(|version| version.person == "someone"
            && version.definition.get_str("policy") == Some("<redacted>")));
        assert!(kept[0].revision > kept[1].revision);

        // Opened again and shown alike, nothing is written; shown otherwise, each version kept is, once.
        let clock = || {
            provider
                .db
                .write(Clock::Config, |_, revision| {
                    Err::<(), _>(io::Error::other(revision.to_string()))
                })
                .unwrap_err()
                .to_string()
        };
        let before = clock();
        let shows = |field: &'static str| -> ConfigShow {
            std::sync::Arc::new(move |_, live: Option<&StoredRecord>, definition| {
                assert!(live.is_some(), "the record as it stands is given");
                definition.insert(field, "<redacted>");
            })
        };
        SqlProvider::open(location)
            .unwrap()
            .keep_history(3, shows("policy"));
        assert_eq!(clock(), before, "nothing to hide moves no revision");
        SqlProvider::open(location)
            .unwrap()
            .keep_history(3, shows("purpose"));
        assert_ne!(clock(), before);
        let hidden = provider
            .versions(ConfigRecord::Role, &ConfigScope::Global, "r")
            .unwrap();
        assert_eq!(hidden.len(), 3);
        assert!(
            hidden
                .iter()
                .all(|version| version.definition.get_str("purpose") == Some("<redacted>"))
        );

        // A record first written before any version was kept has that definition kept first.
        provider
            .put(
                ConfigRecord::Role,
                &ConfigScope::Global,
                "old",
                &role("one"),
            )
            .unwrap();
        let none = provider
            .versions(ConfigRecord::Role, &ConfigScope::Global, "old")
            .unwrap();
        assert_eq!(none.len(), 1, "the new definition");
        provider
            .remove(ConfigRecord::Role, &ConfigScope::Global, "old")
            .unwrap();
        assert_eq!(
            provider
                .versions(ConfigRecord::Role, &ConfigScope::Global, "old")
                .unwrap()
                .len(),
            1,
            "a removal keeps what the record held"
        );

        // An older database has no such table: opening it makes one and loses nothing.
        provider
            .db
            .write(Clock::Config, |tx, _| {
                tx.execute("DROP TABLE ai6_config_history", &[])
            })
            .unwrap();
        let reopened = SqlProvider::open(location).unwrap();
        assert!(
            reopened
                .versions(ConfigRecord::Role, &ConfigScope::Global, "r")
                .unwrap()
                .is_empty()
        );
        assert_eq!(
            reopened
                .definitions(ConfigRecord::Role, &ConfigScope::Global)
                .unwrap()
                .records
                .len(),
            1
        );
    }

    fn the_destinations_a_person_saved_are_kept_and_an_older_database_gains_their_table(
        location: &str,
    ) {
        let provider = SqlProvider::open(location).unwrap();
        let digests = |of: &[&str]| -> BTreeSet<String> {
            of.iter().map(|digest| (*digest).to_owned()).collect()
        };
        let station = ConfigScope::Station("s".to_owned());
        let place = |scope: &ConfigScope| (ConfigRecord::Theater, scope.clone(), "t".to_owned());
        assert!(provider.reviewed_destinations().unwrap().is_empty());
        for (scope, of) in [
            (&ConfigScope::Global, digests(&["a", "b"])),
            (&station, digests(&["a"])),
            (&ConfigScope::Global, digests(&["b", "c"])),
        ] {
            provider
                .note_destinations(ConfigRecord::Theater, scope, "t", &of)
                .unwrap();
        }
        let kept = provider.reviewed_destinations().unwrap();
        assert_eq!(kept[&place(&ConfigScope::Global)], digests(&["b", "c"]));
        assert_eq!(kept[&place(&station)], digests(&["a"]));
        provider
            .note_destinations(ConfigRecord::Theater, &station, "t", &BTreeSet::new())
            .unwrap();
        assert_eq!(provider.reviewed_destinations().unwrap().len(), 1);

        // An older database has no such table: opening it makes one.
        provider
            .db
            .write(Clock::Config, |tx, _| {
                tx.execute("DROP TABLE ai6_config_destinations", &[])
            })
            .unwrap();
        let reopened = SqlProvider::open(location).unwrap();
        assert!(reopened.reviewed_destinations().unwrap().is_empty());
    }

    #[test]
    fn sql_keeps_the_destinations_a_person_saved_and_an_older_database_gains_their_table() {
        run(the_destinations_a_person_saved_are_kept_and_an_older_database_gains_their_table);
    }

    #[test]
    fn a_sql_history_keeps_the_last_definitions_and_an_older_database_gains_its_table() {
        run(a_history_keeps_the_last_definitions_and_an_older_database_gains_its_table);
    }
}
