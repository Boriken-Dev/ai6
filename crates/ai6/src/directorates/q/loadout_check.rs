//! The one check a loadout assignment gets, whoever asks for it: a person making a Mission, the
//! preview an operator reads, and a Sleeper's order when it is authorized, previewed and fired.
//!
//! It decides whether the author may read the loadouts, whether the role accepts them, whether
//! the catalog resolves and combines them, and what the Agent would be handed at its clearance
//! and exposure.

use std::fmt;

use crate::directorates::m::promotion::grant_is_backed;
use crate::directorates::m::roster::Roster;
use crate::directorates::medical::exposure::Restriction;
use crate::directorates::q::{CREDENTIAL_VARIABLES, LoadoutCatalog};
use crate::directorates::registry::backend::RegistryBackend;
use crate::directorates::section_00::agent::clearance_runs_commands;
use crate::wire::quartermaster::{LoadoutEquipment, LoadoutPreview};

/// What is asked to equip a Mission with.
#[derive(Debug, Clone, Copy)]
pub struct LoadoutAsk<'a> {
    /// The Operation the Mission is of.
    pub operation: &'a str,
    /// The role it asks for; the Operation's intake role when none is named.
    pub role: Option<&'a str>,
    /// The Agent that takes it, when one is named. Without one, the clearance and equipment
    /// cannot be judged and no preview is made.
    pub agent: Option<&'a str>,
    /// The catalog loadouts, in the order they combine.
    pub loadouts: &'a [String],
    /// Whether the Mission's text has been exposed to outside text.
    pub exposed: bool,
    /// Whether whoever authors the assignment may read the loadouts (`config.read` on
    /// `config:loadout`); the caller reads that off its own authorization.
    pub author_may_read: bool,
    /// Now, in Unix seconds, for the Agent's clearance grants.
    pub now: f64,
}

/// Why an assignment of loadouts is refused.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LoadoutRefusal {
    /// The author may not read the loadouts.
    Unreadable,
    /// The role does not accept a loadout.
    Role {
        /// The role.
        role: String,
        /// The loadout it does not accept.
        loadout: String,
    },
    /// The catalog or the roster does not allow it, in AI6's words.
    Unavailable(String),
}

impl fmt::Display for LoadoutRefusal {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Unreadable => f.write_str("naming a loadout needs config.read on config:loadout"),
            Self::Role { role, loadout } => {
                write!(f, "role {role:?} does not accept the loadout {loadout:?}")
            }
            Self::Unavailable(reason) => f.write_str(reason),
        }
    }
}

impl std::error::Error for LoadoutRefusal {}

/// Checks `ask` against `roster`, and against `catalog` when the caller can say which catalog
/// the Station that runs it holds (`None` leaves that to the Station). Returns what the Agent is
/// handed, or `None` when no Agent or no catalog is given to judge it by.
///
/// # Errors
///
/// A [`LoadoutRefusal`] naming the first thing that is wrong.
pub fn check_loadouts(
    roster: &Roster,
    catalog: Option<&LoadoutCatalog>,
    registry: &dyn RegistryBackend,
    ask: &LoadoutAsk<'_>,
) -> Result<Option<LoadoutPreview>, LoadoutRefusal> {
    if !ask.loadouts.is_empty() && !ask.author_may_read {
        return Err(LoadoutRefusal::Unreadable);
    }
    let role = ask.role.map(str::to_owned).or_else(|| {
        roster
            .operation(ask.operation)
            .ok()
            .and_then(|operation| operation.intake_role.clone())
    });
    if let Some(role) = role
        && let Ok(role) = roster.role(&role)
        && let Some(refused) = ask.loadouts.iter().find(|id| !role.accepts_loadout(id))
    {
        return Err(LoadoutRefusal::Role {
            role: role.id.clone(),
            loadout: refused.clone(),
        });
    }
    let (Some(catalog), Some(agent)) = (catalog, ask.agent) else {
        if let Some(catalog) = catalog {
            catalog
                .combine(ask.loadouts)
                .map_err(|error| LoadoutRefusal::Unavailable(error.to_string()))?;
        }
        return Ok(None);
    };
    equipment_for(
        roster,
        catalog,
        registry,
        &Equip {
            operation: Some(ask.operation),
            agent,
            loadouts: ask.loadouts,
            charge: false,
            exposed: ask.exposed,
            now: ask.now,
        },
    )
    .map(Some)
    .map_err(LoadoutRefusal::Unavailable)
}

/// An assignment whose equipment is worked out.
#[derive(Debug, Clone, Copy)]
pub struct Equip<'a> {
    /// The Operation, when the work is of one.
    pub operation: Option<&'a str>,
    /// The Agent that takes it.
    pub agent: &'a str,
    /// The catalog loadouts, in the order they combine.
    pub loadouts: &'a [String],
    /// Whether it is a charge's own harness: it works at its configured clearance, carries the
    /// charge tools and is not launched with the Mission loadout adapter, so none of the
    /// catalog's equipment reaches it.
    pub charge: bool,
    /// Whether the work has been exposed to outside text.
    pub exposed: bool,
    /// Now, in Unix seconds.
    pub now: f64,
}

/// What `equip.agent` is handed for `equip.loadouts` at its effective clearance and the
/// Operation's exposure rules.
///
/// # Errors
///
/// The reason, when the Operation or the Agent is not on the roster, a loadout is not declared,
/// or two of them conflict.
pub fn equipment_for(
    roster: &Roster,
    catalog: &LoadoutCatalog,
    registry: &dyn RegistryBackend,
    equip: &Equip<'_>,
) -> Result<LoadoutPreview, String> {
    let operation = equip
        .operation
        .map(|id| roster.operation(id))
        .transpose()
        .map_err(|_| "Operation is not on the roster".to_owned())?;
    let agent = roster
        .agent(equip.operation, equip.agent)
        .map_err(|_| "The assigned Agent is not on the roster".to_owned())?;
    let clearance = if equip.charge {
        agent.clearance.clone()
    } else if let Some(operation) = operation {
        let grant = registry.clearance_grant(&operation.id, &agent.id);
        match grant {
            Ok(grant) => {
                let grant = grant
                    .filter(|grant| grant_is_backed(registry, grant, equip.now).unwrap_or(false));
                agent.effective_clearance(operation, grant.as_ref(), equip.now as i64)
            }
            Err(error) if error.kind() == std::io::ErrorKind::InvalidInput => {
                agent.effective_clearance(operation, None, equip.now as i64)
            }
            Err(_) => "desk".to_owned(),
        }
    } else {
        agent.clearance.clone()
    };
    let combined = catalog
        .combine(equip.loadouts)
        .map_err(|error| error.to_string())?;
    let mut equipment = combined
        .as_ref()
        .map(|loadout| LoadoutEquipment::describe(catalog, loadout))
        .transpose()
        .map_err(|_| "The loadout's equipment is unavailable".to_owned())?
        .unwrap_or_default();
    if equip.charge {
        equipment = LoadoutEquipment::default();
    } else if !clearance_runs_commands(&clearance) {
        equipment.mcp.clear();
        equipment.sandbox = None;
    }
    let lineage: Vec<String> = operation
        .map(|operation| roster.lineage(&operation.id))
        .unwrap_or_default()
        .into_iter()
        .map(str::to_owned)
        .collect();
    let restrictions: Vec<Restriction> = if equip.exposed && !equip.charge {
        operation
            .into_iter()
            .flat_map(|operation| operation.exposure.restrictions())
            .collect()
    } else {
        Vec::new()
    };
    let restricted = restrictions.contains(&Restriction::Secrets);
    equipment.secrets.retain(|reference| {
        let secret = catalog.secret(&reference.name);
        secret.serves(equip.operation, &lineage)
            && (!restricted
                || (!secret.green_ink()
                    && CREDENTIAL_VARIABLES.iter().any(|name| name == secret.env())))
    });
    Ok(LoadoutPreview {
        station: None,
        clearance,
        exposed: equip.exposed,
        restrictions,
        equipment,
    })
}
