//! The step that follows an Agent no longer having a loadout.
//!
//! Before, a Run whose Mission named no loadout was handed the catalog entry named for its Agent's
//! codename. Now a Mission is handed only the loadouts it is assigned, so each entry named for an
//! Agent is written into the loadouts of the open work of that Agent: its queued and claimed
//! briefs, the Missions its Station holds that are not finished, the charges it keeps and
//! Moneypenny's settings record, whose `loadouts` list takes the entry named for her. The step
//! writes records only: a Run in progress and its leases are untouched.
//!
//! The step runs once. A marker kept in the Registry says each part is done, so a Mission a person
//! creates afterwards with an explicit Agent and no loadouts is never given the entry: the briefs
//! and charges the Stations share are marked once for the Registry, and the Missions a Station
//! holds once for that Station.

use std::collections::BTreeSet;
use std::io;

use crate::directorates::m::assistant::AssistantSettings;
use crate::directorates::m::charges::ChargeDefinition;
use crate::directorates::m::config::{ConfigProvider, ConfigRecord, ConfigScope, StoredRecord};
use crate::directorates::m::mission::{MissionState, MissionStore};
use crate::directorates::m::roster::RosterError;
use crate::directorates::registry::backend::{BriefStore, RegistryBackend};
use crate::directorates::registry::sources::SourceStore;

use super::LoadoutCatalog;

/// What a pass of the step changed.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Migrated {
    /// Open briefs that now name the loadout of their Agent.
    pub(crate) briefs: u64,
    /// Missions the Station holds that now name it.
    pub(crate) missions: u64,
    /// Charges that now name it.
    pub(crate) charges: u64,
    /// Whether Moneypenny's settings now name the entry named for her.
    pub(crate) assistant: bool,
}

impl Migrated {
    /// Whether the pass changed nothing.
    pub(crate) fn is_empty(&self) -> bool {
        *self == Self::default()
    }
}

/// The catalog entries a record's Agent can be named for: every entry's ID. An entry named
/// as a record's Agent is the Agent-keyed loadout the record used to be handed.
pub(crate) fn agent_keyed(catalog: &LoadoutCatalog) -> Vec<String> {
    catalog
        .loadouts()
        .map(|entry| entry.id().to_owned())
        .collect()
}

/// The shared work may have been equipped by any Station of this Registry. Read every
/// stored catalog before marking the shared part, even when this Station has no entries.
fn shared_keyed(config: &dyn ConfigProvider, local: &[String]) -> Result<Vec<String>, RosterError> {
    let mut keyed: BTreeSet<String> = local.iter().cloned().collect();
    for scope in config.scopes()? {
        let station = match &scope {
            ConfigScope::Global => "",
            ConfigScope::Station(id) => id,
        };
        keyed.extend(agent_keyed(&config.load(station)?.settings.loadouts));
    }
    Ok(keyed.into_iter().collect())
}

/// Writes each loadout named for an Agent into the briefs of the Registry that are open and name
/// that Agent. A brief whose loadouts a charge assigned keeps what the charge chose.
///
/// # Errors
///
/// Registry I/O failures.
pub(crate) fn migrate_briefs(registry: &dyn BriefStore, keyed: &[String]) -> io::Result<u64> {
    if keyed.is_empty() {
        return Ok(0);
    }
    registry.append_agent_loadouts(keyed)
}

/// Writes each loadout named for an Agent into the Missions of `missions` that are not finished
/// and are assigned that Agent, unless a charge assigned the Mission's loadouts (its brief says
/// so): what a charge chose stands.
///
/// # Errors
///
/// Registry I/O failures, or the Mission book not taking the change.
pub(crate) fn migrate_missions(
    registry: &dyn BriefStore,
    missions: &mut MissionStore,
    keyed: &[String],
) -> io::Result<u64> {
    if keyed.is_empty() {
        return Ok(0);
    }
    let mut changed = 0;
    for mission in missions.list() {
        let open = !matches!(
            mission.state,
            MissionState::Done
                | MissionState::Failed
                | MissionState::Blown
                | MissionState::Abandoned
        );
        let Some(agent) = mission.agent_id.as_deref().filter(|agent| {
            open && keyed.iter().any(|named| named == agent)
                && !mission.loadouts.iter().any(|name| name == agent)
        }) else {
            continue;
        };
        let assigned = registry
            .filed_brief(mission.mission_id.as_str())?
            .is_some_and(|filed| filed.brief.data.assigned_loadouts.is_some());
        if assigned {
            continue;
        }
        let mut loadouts = mission.loadouts.clone();
        loadouts.push(agent.to_owned());
        missions
            .record_loadouts(mission.mission_id.as_str(), &loadouts)
            .map_err(|error| io::Error::other(format!("Mission book: {error:?}")))?;
        changed += 1;
    }
    Ok(changed)
}

/// Writes each loadout named for an Agent into the `loadouts` of the charge records that name
/// that Agent. A provider that takes no changes leaves them as they are.
///
/// # Errors
///
/// The provider failing to read or store a record.
pub(crate) fn migrate_charges(
    config: &dyn ConfigProvider,
    keyed: &[String],
) -> Result<u64, RosterError> {
    let stored = config.definitions(ConfigRecord::Charge, &ConfigScope::Global)?;
    if !stored.writable {
        return Ok(0);
    }
    let mut changed = 0;
    for (key, record) in &stored.records {
        let Ok(charge) = record.read::<ChargeDefinition>() else {
            continue;
        };
        let agent = charge.agent.as_str();
        if !keyed.iter().any(|named| named == agent)
            || charge.loadouts.iter().any(|name| name == agent)
        {
            continue;
        }
        let mut loadouts = charge.loadouts.clone();
        loadouts.push(agent.to_owned());
        let Ok(list) = StoredRecord::from_serde(&loadouts) else {
            continue;
        };
        let mut next = record.clone();
        next.insert("loadouts", list.value().clone());
        config.put_if(
            ConfigRecord::Charge,
            &ConfigScope::Global,
            key,
            Some(record),
            &next,
        )?;
        changed += 1;
    }
    Ok(changed)
}

/// Where the Registry keeps that a part of the step is done: a Source cursor under a key no
/// Operation can have, since a Registry already holds one for each (Operation, provider) and a
/// side file would be kept apart from it. The cursor's text is [`DONE`].
const MARKER_OPERATION: &str = "#data-step";

/// Moneypenny's codename: the Agent her conversations are the work of, and the name of the entry
/// that is hers.
const ASSISTANT_CODENAME: &str = "moneypenny";

/// Writes the loadout named for Moneypenny's codename into the `loadouts` of her settings record,
/// after the ones it names, because her conversations take their loadouts from there. A provider
/// that takes no changes leaves it as it is. `true` when the record changed.
///
/// # Errors
///
/// The provider failing to read or store the record.
pub(crate) fn migrate_assistant(
    config: &dyn ConfigProvider,
    keyed: &[String],
) -> Result<bool, RosterError> {
    if !keyed.iter().any(|named| named == ASSISTANT_CODENAME) {
        return Ok(false);
    }
    let stored = config.definitions(ConfigRecord::Assistant, &ConfigScope::Global)?;
    if !stored.writable {
        return Ok(false);
    }
    let current = stored
        .records
        .iter()
        .find(|(key, _)| key == ConfigRecord::SINGLETON_KEY);
    let (expected, mut loadouts, mut next) = match current {
        Some((_, record)) => {
            let Ok(settings) = record.read::<AssistantSettings>() else {
                return Ok(false);
            };
            (Some(record), settings.loadouts().to_vec(), record.clone())
        }
        None => (None, Vec::new(), StoredRecord::new()),
    };
    if loadouts.iter().any(|name| name == ASSISTANT_CODENAME) {
        return Ok(false);
    }
    loadouts.push(ASSISTANT_CODENAME.to_owned());
    let Ok(list) = StoredRecord::from_serde(&loadouts) else {
        return Ok(false);
    };
    next.insert("loadouts", list.value().clone());
    config.put_if(
        ConfigRecord::Assistant,
        &ConfigScope::Global,
        ConfigRecord::SINGLETON_KEY,
        expected,
        &next,
    )?;
    Ok(true)
}

/// The marker of the briefs and charges every Station of the Registry shares.
const SHARED_PART: &str = "loadouts-named-for-an-agent";

/// What a marker holds.
const DONE: &str = "done";

/// The marker of the Missions the Station `station` holds.
fn station_part(station: &str) -> String {
    format!("{SHARED_PART}@{station}")
}

/// Whether each of `parts` of the step is marked done, from one read of the markers. A Registry
/// that cannot say is taken as done, so a failing read never runs a step that already ran; it is
/// logged.
fn are_done(registry: &dyn SourceStore, parts: &[&str]) -> Vec<bool> {
    match registry.source_cursors_of(MARKER_OPERATION, parts) {
        Ok(markers) => markers.iter().map(Option::is_some).collect(),
        Err(error) => {
            tracing::warn!("the loadout step's marker could not be read: {error}");
            vec![true; parts.len()]
        }
    }
}

/// Marks the part `part` of the step done; a Registry that cannot take it is logged, and the part
/// runs again at the next start.
fn mark_done(registry: &dyn SourceStore, part: &str) {
    if let Err(error) = registry.set_source_cursor(MARKER_OPERATION, part, DONE) {
        tracing::warn!("the loadout step's marker could not be written: {error}");
    }
}

/// The whole step: briefs, Missions, charges and Moneypenny's settings, each part once. A part that cannot be written is
/// logged and left unmarked, so it is tried again at the next start; the others go on. `station`
/// is the Station whose Mission book `missions` is.
pub(crate) fn migrate(
    catalog: &LoadoutCatalog,
    registry: &dyn RegistryBackend,
    missions: &mut MissionStore,
    config: &dyn ConfigProvider,
    station: &str,
) -> Migrated {
    let keyed = agent_keyed(catalog);
    let mut done = Migrated::default();
    let part = station_part(station);
    let marked = are_done(registry, &[SHARED_PART, &part]);
    if !marked[0] {
        match shared_keyed(config, &keyed) {
            Ok(shared) => migrate_shared(registry, config, &shared, &mut done),
            Err(error) => {
                tracing::warn!("the shared loadout step could not read every catalog: {error}")
            }
        }
    }
    if !marked[1] {
        match migrate_missions(registry, missions, &keyed) {
            Ok(count) => {
                done.missions = count;
                mark_done(registry, &part);
            }
            Err(error) => {
                tracing::warn!("loadouts named for an Agent could not reach its Missions: {error}");
            }
        }
    }
    done
}

fn migrate_shared(
    registry: &dyn RegistryBackend,
    config: &dyn ConfigProvider,
    keyed: &[String],
    done: &mut Migrated,
) {
    if keyed.is_empty() {
        mark_done(registry, SHARED_PART);
        return;
    }
    let mut whole = true;
    match migrate_briefs(registry, keyed) {
        Ok(count) => done.briefs = count,
        Err(error) => {
            whole = false;
            tracing::warn!("loadouts named for an Agent could not reach its briefs: {error}");
        }
    }
    match migrate_charges(config, keyed) {
        Ok(count) => done.charges = count,
        Err(error) => {
            whole = false;
            tracing::warn!("loadouts named for an Agent could not reach its charges: {error}");
        }
    }
    match migrate_assistant(config, keyed) {
        Ok(changed) => done.assistant = changed,
        Err(error) => {
            whole = false;
            tracing::warn!(
                "the loadout named for Moneypenny could not reach her settings: {error}"
            );
        }
    }
    if whole {
        mark_done(registry, SHARED_PART);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::MissionId;
    use crate::directorates::m::config::FileProvider;
    use crate::directorates::registry::backend::{MissionEntry, RegistryBackend};
    use crate::directorates::registry::outcome::{Ended, MissionOutcome};
    use crate::directorates::registry::suite::{Store, backend_tests, brief};

    backend_tests!(
        an_agent_keyed_loadout_migrates_into_its_open_missions_loadouts,
        the_step_runs_once_and_leaves_later_work_alone
    );

    fn names(list: &[&str]) -> Vec<String> {
        list.iter().map(|name| (*name).to_owned()).collect()
    }

    fn an_agent_keyed_loadout_migrates_into_its_open_missions_loadouts(store: &dyn Store) {
        let handle = store.handle();
        let registry: &dyn RegistryBackend = handle.as_ref();
        let enter =
            |id: &str, agent: Option<&str>, asked: Option<&[&str]>, chosen: Option<&[&str]>| {
                let mut source = brief(id);
                source.operation = Some("G".to_owned());
                source.agent = agent.map(str::to_owned);
                source.data.loadouts = asked.map(names);
                source.data.assigned_loadouts = chosen.map(names);
                registry
                    .enter_brief(&source, &MissionEntry::person(Some("G")))
                    .unwrap()
                    .key()
            };
        let queued = enter("queued", Some("007"), None, None);
        let asked = enter("asked", Some("007"), Some(&["read-only"]), None);
        let named = enter("named", Some("007"), Some(&["007"]), None);
        let chosen = enter("chosen", Some("007"), None, Some(&[]));
        let other = enter("other", Some("008"), None, None);
        let unassigned = enter("unassigned", None, None, None);
        let running = enter("running", Some("007"), None, None);
        registry.claim_new(Some(&running)).unwrap().unwrap();
        let closed = enter("closed", Some("007"), None, None);
        let claimed = registry.claim_new(Some(&closed)).unwrap().unwrap();
        let outcome = MissionOutcome::Done(Ended::default());
        registry
            .finish(&claimed, &outcome, true, None, None)
            .unwrap();

        let read = |key: &str| {
            let filed = registry.filed_brief(key).unwrap().unwrap();
            (
                filed.state,
                filed.brief.data.loadouts,
                filed.brief.data.assigned_loadouts,
            )
        };
        let before: Vec<_> = [&other, &unassigned, &closed, &chosen, &named]
            .iter()
            .map(|key| read(key))
            .collect();

        let keyed = names(&["007"]);
        assert_eq!(migrate_briefs(registry, &keyed).unwrap(), 3);
        // A Mission that names none is given the entry; one that names others has it appended;
        // a claimed one is open too.
        assert_eq!(
            read(&queued),
            (crate::BriefState::New, Some(names(&["007"])), None)
        );
        assert_eq!(
            read(&asked),
            (
                crate::BriefState::New,
                Some(names(&["read-only", "007"])),
                None
            )
        );
        assert_eq!(
            read(&running),
            (crate::BriefState::Claimed, Some(names(&["007"])), None)
        );
        // Another Agent's, one with no Agent, a finished one, one whose loadouts a charge chose
        // (none included) and one that already names the entry are left as they are.
        let after: Vec<_> = [&other, &unassigned, &closed, &chosen, &named]
            .iter()
            .map(|key| read(key))
            .collect();
        assert_eq!(before, after);
        assert_eq!(read(&closed).0, crate::BriefState::Done);

        // A second pass changes nothing, and the entry is never named twice.
        let once: Vec<_> = [&queued, &asked, &running]
            .iter()
            .map(|key| read(key))
            .collect();
        assert_eq!(migrate_briefs(registry, &keyed).unwrap(), 0);
        let twice: Vec<_> = [&queued, &asked, &running]
            .iter()
            .map(|key| read(key))
            .collect();
        assert_eq!(once, twice);
    }

    /// Work a person creates after the first pass, with an explicit Agent and no loadouts, is left
    /// alone at the next start, whichever Registry holds the marker; so is the next Station's
    /// shared work, while its own Mission book still gets its pass.
    fn the_step_runs_once_and_leaves_later_work_alone(store: &dyn Store) {
        let handle = store.handle();
        let registry: &dyn RegistryBackend = handle.as_ref();
        let catalog = LoadoutCatalog::from_text(
            crate::bootstrap::format::Format::Toml,
            "[loadout.007]\nenv = { A = \"b\" }\n",
        )
        .unwrap();
        let root = tempfile::tempdir().unwrap();
        let config = FileProvider::new(root.path());
        let enter = |id: &str| {
            let mut source = brief(id);
            source.operation = Some("G".to_owned());
            source.agent = Some("007".to_owned());
            registry
                .enter_brief(&source, &MissionEntry::person(Some("G")))
                .unwrap()
                .key()
        };
        let loadouts = |key: &str| {
            registry
                .filed_brief(key)
                .unwrap()
                .unwrap()
                .brief
                .data
                .loadouts
        };
        let open = |missions: &mut MissionStore, id: &str| {
            missions
                .create(
                    MissionId::try_new(id).unwrap(),
                    Some("G".to_owned()),
                    "work".to_owned(),
                    Some("007".to_owned()),
                    None,
                )
                .unwrap();
        };

        let before = enter("before");
        let mut missions = MissionStore::default();
        open(&mut missions, "held-before");
        let first = migrate(&catalog, registry, &mut missions, &config, "north");
        assert_eq!((first.briefs, first.missions), (1, 1));
        assert_eq!(loadouts(&before), Some(names(&["007"])));

        // The next start: what a person made since is theirs.
        let later = enter("later");
        open(&mut missions, "held-later");
        let second = migrate(&catalog, registry, &mut missions, &config, "north");
        assert!(second.is_empty(), "{second:?}");
        assert_eq!(loadouts(&later), None);
        assert!(missions.get("held-later").unwrap().loadouts.is_empty());
        assert_eq!(missions.get("held-before").unwrap().loadouts, ["007"]);

        // Another Station of the Registry: the shared briefs were done, its own book is not.
        let mut other = MissionStore::default();
        open(&mut other, "held-elsewhere");
        let third = migrate(&catalog, registry, &mut other, &config, "south");
        assert_eq!((third.briefs, third.missions), (0, 1));
        assert_eq!(loadouts(&later), None);
        assert!(migrate(&catalog, registry, &mut other, &config, "south").is_empty());
    }

    #[test]
    fn the_missions_a_station_holds_get_the_entry_once_and_a_file_provider_s_charges_stay() {
        let catalog = LoadoutCatalog::from_text(
            crate::bootstrap::format::Format::Toml,
            "[loadout.007]\nenv = { A = \"b\" }\n[loadout.review-tools]\n",
        )
        .unwrap();
        assert_eq!(agent_keyed(&catalog), ["007", "review-tools"]);
        let keyed = names(&["007"]);

        // The Missions the Station holds: an open one gets it, a finished one and another
        // Agent's do not.
        let book = tempfile::tempdir().unwrap();
        let registry = crate::directorates::registry::store::FileRegistry::open(book.path());
        let mut missions = MissionStore::default();
        for (id, agent) in [("open", "007"), ("ended", "007"), ("other", "008")] {
            missions
                .create(
                    MissionId::try_new(id).unwrap(),
                    Some("G".to_owned()),
                    "work".to_owned(),
                    Some(agent.to_owned()),
                    None,
                )
                .unwrap();
        }
        missions.fail_for("ended", "gave up").unwrap();
        let loadouts =
            |missions: &MissionStore, id: &str| missions.get(id).unwrap().loadouts.clone();
        assert_eq!(
            migrate_missions(&registry, &mut missions, &keyed).unwrap(),
            1
        );
        assert_eq!(loadouts(&missions, "open"), ["007"]);
        assert!(loadouts(&missions, "ended").is_empty());
        assert!(loadouts(&missions, "other").is_empty());
        assert_eq!(
            migrate_missions(&registry, &mut missions, &keyed).unwrap(),
            0
        );
        assert_eq!(loadouts(&missions, "open"), ["007"], "once");

        // A provider whose files people keep by hand takes no change: the charges stay as written.
        let root = tempfile::tempdir().unwrap();
        let charges = "[charge.m]\nagent = \"007\"\n";
        std::fs::write(root.path().join("charges.toml"), charges).unwrap();
        let provider = FileProvider::new(root.path());
        assert_eq!(migrate_charges(&provider, &keyed).unwrap(), 0);
        assert_eq!(
            std::fs::read_to_string(root.path().join("charges.toml")).unwrap(),
            charges
        );
    }
}
