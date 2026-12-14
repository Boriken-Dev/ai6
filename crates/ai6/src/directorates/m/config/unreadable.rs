//! Records a release can no longer read. A provider hands out the configuration without them and
//! names each, so one stored record that went stale costs that record and not the process.

use std::fmt;

use super::{ConfigRecord, Layer, StoredRecord};
use crate::directorates::m::access::OperationAccess;
use crate::directorates::m::cache::CacheRecord;
use crate::directorates::m::compartments::Compartments;
use crate::directorates::m::cover::cover_from;
use crate::directorates::m::review::policies_from_records;
use crate::directorates::m::roster;
use crate::directorates::m::theaters::Theaters;
use crate::directorates::q;

/// A stored record left out of a snapshot because it cannot be read.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RefusedRecord {
    /// The family's name, as in [`ConfigRecord::name`].
    pub family: String,
    /// The record's key.
    pub key: String,
    /// Why it was refused: the key or position it fails at, never its values.
    pub reason: String,
}

impl fmt::Display for RefusedRecord {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(formatter, "{} {:?}: {}", self.family, self.key, self.reason)
    }
}

fn definitions(view: &Layer, record: ConfigRecord) -> Vec<(String, StoredRecord)> {
    view.get(&record)
        .map(|records| {
            records
                .iter()
                .map(|(key, definition)| (key.clone(), definition.clone()))
                .collect()
        })
        .unwrap_or_default()
}

/// The families whose record is never left out when it cannot be read: leaving one out would
/// loosen a check, so the configuration is refused whole instead. Each is the prefix its error
/// carries, and what leaving it out would do.
pub(super) const FAIL_CLOSED: [(&str, &str); 7] = [
    (
        "tls",
        "without its TLS policy the Station would accept peers it is meant to refuse",
    ),
    (
        "access",
        "without its access policy the roles that bound who may act would be gone or replaced by the built-in ones",
    ),
    (
        "plugin",
        "without its pins a provider library would load without the check the pins make",
    ),
    (
        "station",
        "without its runtime settings the Station would run on defaults the operator never chose",
    ),
    (
        "unex",
        "it sets a custom authorizer, a sign-in policy or a proxy header, which the defaults would not enforce",
    ),
    (
        "registry",
        "the Registry's limits and the provider's own settings bound everything else",
    ),
    (
        "roster",
        "the roster's settings bound how Operations are read",
    ),
];

/// `error`'s text with why its record was not left out, when it comes from a
/// [`FAIL_CLOSED`] family.
pub(super) fn fail_closed_note(error: &str) -> Option<String> {
    FAIL_CLOSED.iter().find_map(|(family, why)| {
        error
            .contains(&format!(": {family}: "))
            .then(|| format!("{error} (the {family} record is not left out: {why})"))
    })
}

/// The records of `definitions` that `read` refuses, each with its reason.
fn failing(
    definitions: &[(String, StoredRecord)],
    read: impl Fn(&str, &StoredRecord) -> Result<(), String>,
) -> Vec<(String, String)> {
    definitions
        .iter()
        .filter_map(|(key, definition)| {
            read(key, definition)
                .err()
                .map(|reason| (key.clone(), reason))
        })
        .collect()
}

/// Whether a record sets one of the keys that narrow who may sign in or act: a record that
/// does, and cannot be read, is not left out.
fn narrows(definition: &StoredRecord) -> bool {
    const NARROWING: [&str; 3] = ["authorizer", "sign_in_policy", "proxy_user_header"];
    definition
        .map()
        .is_some_and(|map| map.iter().any(|entry| NARROWING.contains(&entry.key())))
}

/// `view` without the Operation, Agent and role records that cannot be read, the theater, cover,
/// review, compartment, loadout-family, cable, cache and unex records that cannot be read, and the
/// charges and access records of an Operation left out; and what was left out.
pub(super) fn without_unreadable(
    view: &Layer,
    source: &dyn fmt::Display,
) -> (Layer, Vec<RefusedRecord>) {
    let mut kept = view.clone();
    let mut refused = Vec::new();
    let mut leave_out = |record: ConfigRecord, found: Vec<(String, String)>| {
        for (key, reason) in found {
            if let Some(records) = kept.get_mut(&record) {
                records.remove(&key);
            }
            refused.push(RefusedRecord {
                family: record.name().to_owned(),
                key,
                reason,
            });
        }
    };
    let settings = definitions(view, ConfigRecord::Roster)
        .into_iter()
        .next()
        .map(|(_, definition)| definition);
    if let Ok(settings) = roster::roster_settings(settings.as_ref(), source) {
        leave_out(
            ConfigRecord::Operation,
            roster::unreadable_operations(
                &definitions(view, ConfigRecord::Operation),
                &settings,
                source,
            ),
        );
    }
    leave_out(
        ConfigRecord::Agent,
        roster::unreadable_agents(&definitions(view, ConfigRecord::Agent)),
    );
    let fragments = definitions(view, ConfigRecord::Fragment);
    leave_out(
        ConfigRecord::Fragment,
        roster::unreadable_fragments(&fragments),
    );
    leave_out(
        ConfigRecord::Role,
        roster::unreadable_roles(
            &definitions(view, ConfigRecord::Role),
            &roster::fragment_texts(&fragments),
            source,
        ),
    );
    // The families read apart from the roster: one record at a time, so a record gone stale costs
    // itself. What names it goes with it below.
    leave_out(
        ConfigRecord::Theater,
        failing(
            &definitions(view, ConfigRecord::Theater),
            |key, definition| {
                Theaters::from_records([(key.to_owned(), definition.clone())])
                    .map(drop)
                    .map_err(|reason| reason.to_string())
            },
        ),
    );
    leave_out(
        ConfigRecord::Cover,
        failing(
            &definitions(view, ConfigRecord::Cover),
            |key, definition| {
                cover_from(key.to_owned(), definition)
                    .map(drop)
                    .map_err(|reason| reason.to_string())
            },
        ),
    );
    leave_out(
        ConfigRecord::Review,
        failing(
            &definitions(view, ConfigRecord::Review),
            |key, definition| {
                policies_from_records([(key.to_owned(), definition.clone())]).map(drop)
            },
        ),
    );
    leave_out(
        ConfigRecord::Compartment,
        failing(
            &definitions(view, ConfigRecord::Compartment),
            |key, definition| {
                Compartments::from_records([(key.to_owned(), definition.clone())])
                    .map(drop)
                    .map_err(|reason| reason.to_string())
            },
        ),
    );
    leave_out(
        ConfigRecord::OperationAccess,
        failing(
            &definitions(view, ConfigRecord::OperationAccess),
            |_, definition| {
                OperationAccess::from_record(definition)
                    .map(drop)
                    .map_err(|reason| reason.to_string())
            },
        ),
    );
    if let Ok(registry) = super::registry_record(view) {
        let families: Vec<_> = [
            ConfigRecord::Loadout,
            ConfigRecord::Sandbox,
            ConfigRecord::Mcp,
            ConfigRecord::Overlay,
            ConfigRecord::Secret,
            ConfigRecord::SecretProvider,
            ConfigRecord::Pool,
        ]
        .into_iter()
        .map(|record| (record.name(), definitions(view, record)))
        .collect();
        for (family, key, reason) in q::unreadable_records(&families, &registry.provider) {
            if let Some(record) = ConfigRecord::from_name(&family) {
                leave_out(record, vec![(key, reason)]);
            }
        }
    }
    // A Cable grant, a cache setting and the gateway's sign-in are read apart too. Each falls
    // back to its default, which grants no more than the record did, unless the record narrows
    // who may sign in or act: that one is never left out.
    for (record, read) in [
        (
            ConfigRecord::Cables,
            (|definition: &StoredRecord| {
                super::cable_config(definition)
                    .map(drop)
                    .map_err(|reason| reason.to_string())
            }) as fn(&StoredRecord) -> Result<(), String>,
        ),
        (ConfigRecord::Cache, |definition| {
            definition.read::<CacheRecord>().map(drop)
        }),
        (ConfigRecord::Unex, |definition| {
            if narrows(definition) {
                return Ok(());
            }
            definition.read::<super::UnexRecord>().map(drop)
        }),
    ] {
        leave_out(
            record,
            failing(&definitions(view, record), |_, definition| read(definition)),
        );
    }
    // What names a refused record goes with it, and what names that in turn: the rest would be
    // refused for them, and a start must not exit on a stored record. A record names another as
    // the family's convention has it (`places_naming`), a charge by its `operation:<id>` key, and
    // an Operation's access record by its key.
    let mut frontier: Vec<(ConfigRecord, String)> = refused
        .iter()
        .filter_map(|record| {
            ConfigRecord::from_name(&record.family).map(|family| (family, record.key.clone()))
        })
        .collect();
    while let Some((family, key)) = frontier.pop() {
        // An Agent whose loadout is refused is refused too: with no loadout it would run with no
        // sandbox, secrets or MCP policy, not stop.
        if family == ConfigRecord::Loadout
            && let Some(agents) = kept.get_mut(&ConfigRecord::Agent)
            && agents.remove(&key).is_some()
        {
            refused.push(RefusedRecord {
                family: ConfigRecord::Agent.name().to_owned(),
                key: key.clone(),
                reason: format!("its loadout {key:?} is refused"),
            });
            frontier.push((ConfigRecord::Agent, key.clone()));
        }
        for other in ConfigRecord::ALL {
            if other.is_singleton() || other.is_whole_file() {
                continue;
            }
            let Some(records) = kept.get(&other) else {
                continue;
            };
            let dependents: Vec<String> = records
                .iter()
                .filter(|(name, definition)| {
                    if other == family && **name == key {
                        return false;
                    }
                    let keyed = family == ConfigRecord::Operation
                        && match other {
                            ConfigRecord::Charge => **name == format!("operation:{key}"),
                            ConfigRecord::OperationAccess => **name == key,
                            _ => false,
                        };
                    let mut places = Vec::new();
                    if !family.is_singleton() && !family.is_whole_file() {
                        super::places_naming(
                            definition.value(),
                            &key,
                            "",
                            &super::NOT_RECORD_NAMES,
                            &mut places,
                        );
                    }
                    keyed || !places.is_empty()
                })
                .map(|(name, _)| name.clone())
                .collect();
            for name in dependents {
                if let Some(records) = kept.get_mut(&other) {
                    records.remove(&name);
                }
                refused.push(RefusedRecord {
                    family: other.name().to_owned(),
                    key: name.clone(),
                    reason: format!("it names {} {key:?}, which is refused", family.name()),
                });
                frontier.push((other, name));
            }
        }
    }
    (kept, refused)
}
