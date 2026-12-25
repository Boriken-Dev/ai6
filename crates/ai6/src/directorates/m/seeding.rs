//! First-start seeding: what a fresh install is given so that one logged-in harness is enough.
//!
//! A Station that starts with no Agent on the roster is given one Agent per harness its provider
//! libraries found on the host, and, with no charge at all, M's charge (`m`) and the template every
//! Station is kept by (`station:*`), both kept by the first seeded Agent. Registering an Operation
//! that has no charge of its own is given `operation:<code>`, kept by an Agent of its own that holds
//! `00` on that Operation alone.
//!
//! Every record is written through the configuration provider's own writer, as one change that
//! holds only while each record is still absent: seeding happens once, only into an empty family,
//! and never overwrites a record. A provider that takes no changes is left as it is.

use guatiao::ToValue;

use crate::directorates::m::charges::{EVERY_STATION_SCOPE, M_SCOPE, OPERATION_PREFIX};
use crate::directorates::m::config::{ConfigProvider, ConfigRecord, ConfigScope, StoredRecord};
use crate::directorates::m::roster::{ClearanceLevel, RosterError, RosterErrorKind};
use crate::directorates::registry::backend::RegistryBackend;
use crate::directorates::registry::store::AuditRecord;

/// The audit action of a seeding.
pub const SEEDED_ACTION: &str = "config.seeded";

/// The audit resource of the roster's records.
pub const SEEDED_RESOURCE: &str = "config:roster";

/// The codename of the first seeded Agent; the next harness found takes the next number.
const FIRST_CODENAME: u32 = 7;

/// What M's charge and every Station's charge are told to do, after the platform's own duties.
const STANDING_ORDERS: &str = "Resume a stalled Mission once, then retry it. Settle held briefs \
    you can prove from the Run's report. Check a Mission's report against what it did before you \
    decide it is done.";

/// What an Operation's charge is told to do, after the platform's own duties.
const OPERATION_ORDERS: &str = "Check each of this Operation's Missions against its report \
    before you decide it is done; resume a stalled one once, then retry it; settle held briefs \
    you can prove from the Run's report.";

/// The keys a seeded Agent states: its harness and nothing about its model, so the harness's own
/// default applies.
#[derive(ToValue)]
struct SeededAgent {
    description: String,
    handler: String,
    clearance: ClearanceLevel,
}

/// The keys the keeper of an Operation's charge states: the first Agent, at `00`, posted to that
/// Operation alone (and those under it), so its `00` holds nowhere else.
#[derive(ToValue)]
struct SeededKeeper {
    description: String,
    extends: String,
    clearance: ClearanceLevel,
    posted_only_to: String,
}

/// The keys a seeded charge states: its Agent and its orders; every other setting is the charge's
/// default.
#[derive(ToValue)]
struct SeededCharge {
    agent: String,
    orders: String,
}

/// What a seeding wrote.
#[non_exhaustive]
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Seeded {
    /// The Agents written, by codename.
    pub agents: Vec<String>,
    /// The charges written, by scope.
    pub charges: Vec<String>,
}

impl Seeded {
    /// Whether nothing was written.
    pub fn is_empty(&self) -> bool {
        self.agents.is_empty() && self.charges.is_empty()
    }

    /// What the audit row says: the records written.
    pub fn target(&self) -> String {
        let mut parts = Vec::new();
        if !self.agents.is_empty() {
            parts.push(format!("agents {}", self.agents.join(" ")));
        }
        if !self.charges.is_empty() {
            parts.push(format!("charges {}", self.charges.join(" ")));
        }
        parts.join("; ")
    }

    /// Writes the audit row of this seeding by `actor`, when it wrote anything.
    ///
    /// # Errors
    ///
    /// The Registry's error.
    pub fn audit(&self, registry: &dyn RegistryBackend, actor: &str) -> std::io::Result<()> {
        if self.is_empty() {
            return Ok(());
        }
        let at = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_err(std::io::Error::other)?
            .as_secs_f64();
        registry.record_audit(&AuditRecord {
            id: format!("seeded-{}", uuid::Uuid::new_v4().simple()),
            actor: actor.to_owned(),
            action: SEEDED_ACTION.to_owned(),
            operation: String::new(),
            resource: Some(SEEDED_RESOURCE.to_owned()),
            target: self.target(),
            at,
        })
    }
}

type Writes = Vec<(ConfigRecord, String, StoredRecord)>;
type Absent = Vec<(ConfigRecord, String, Option<StoredRecord>)>;

fn record<T: ToValue>(typed: &T) -> Result<StoredRecord, RosterError> {
    StoredRecord::of(typed).map_err(RosterError::unavailable)
}

/// The keys of `record` at the global scope, or `None` when the provider takes no changes.
fn held(
    provider: &dyn ConfigProvider,
    record: ConfigRecord,
) -> Result<Option<Vec<(String, StoredRecord)>>, RosterError> {
    match provider.definitions(record, &ConfigScope::Global) {
        Ok(held) if held.writable => Ok(Some(held.records)),
        Ok(_) => Ok(None),
        Err(error) if error.kind() == RosterErrorKind::ReadOnly => Ok(None),
        Err(error) => Err(error),
    }
}

fn store(
    provider: &dyn ConfigProvider,
    writes: Writes,
    absent: Absent,
) -> Result<bool, RosterError> {
    match provider.put_all_if(&ConfigScope::Global, &writes, &absent) {
        Ok(_) => Ok(true),
        // Another writer, or another Station, wrote one of them first: it wins.
        Err(error) if error.kind() == RosterErrorKind::Conflict => Ok(false),
        Err(error) if error.kind() == RosterErrorKind::ReadOnly => Ok(false),
        Err(error) => Err(error),
    }
}

/// The codename of the `index`th seeded Agent: `007`, `008`, and on.
fn codename(index: usize) -> String {
    format!("00{}", FIRST_CODENAME as usize + index)
}

/// Seeds an empty roster from the harnesses `handlers` names (the handler provider IDs whose
/// harness the scan found on this host), and charges `m` and `station:*` when there is no charge at
/// all. `handlers` is sorted and without repeats; the first seeded Agent keeps the charges.
///
/// Nothing is written when the roster has an Agent, when no harness was found, or when the
/// provider takes no changes; the charges are written only with the Agents, as one change.
///
/// # Errors
///
/// The provider's error other than a record that appeared meanwhile.
pub fn seed_first_start(
    provider: &dyn ConfigProvider,
    handlers: &[String],
) -> Result<Seeded, RosterError> {
    if handlers.is_empty() {
        return Ok(Seeded::default());
    }
    let (Some(agents), Some(charges)) = (
        held(provider, ConfigRecord::Agent)?,
        held(provider, ConfigRecord::Charge)?,
    ) else {
        return Ok(Seeded::default());
    };
    if !agents.is_empty() {
        return Ok(Seeded::default());
    }
    let mut writes = Writes::new();
    let mut absent = Absent::new();
    let mut seeded = Seeded::default();
    for (index, handler) in handlers.iter().enumerate() {
        let id = codename(index);
        writes.push((
            ConfigRecord::Agent,
            id.clone(),
            record(&SeededAgent {
                description: format!("The {handler} harness found on this host."),
                handler: handler.clone(),
                clearance: ClearanceLevel::Field,
            })?,
        ));
        absent.push((ConfigRecord::Agent, id.clone(), None));
        seeded.agents.push(id);
    }
    if charges.is_empty() {
        let keeper = codename(0);
        for scope in [M_SCOPE, EVERY_STATION_SCOPE] {
            writes.push((
                ConfigRecord::Charge,
                scope.to_owned(),
                record(&SeededCharge {
                    agent: keeper.clone(),
                    orders: STANDING_ORDERS.to_owned(),
                })?,
            ));
            absent.push((ConfigRecord::Charge, scope.to_owned(), None));
            seeded.charges.push(scope.to_owned());
        }
    }
    if store(provider, writes, absent)? {
        Ok(seeded)
    } else {
        Ok(Seeded::default())
    }
}

/// The Agent an Operation's keeper is made from: the one M's charge names, else the first Agent;
/// `None` when the roster has none.
fn base_agent(
    agents: &[(String, StoredRecord)],
    charges: &[(String, StoredRecord)],
) -> Option<String> {
    charges
        .iter()
        .find(|(scope, _)| scope == M_SCOPE)
        .and_then(|(_, charge)| charge.get_str("agent"))
        .filter(|named| agents.iter().any(|(id, _)| id == named))
        .map(str::to_owned)
        .or_else(|| agents.first().map(|(id, _)| id.clone()))
}

/// The scope of an Operation's charge.
fn operation_scope(operation: &str) -> String {
    format!("{OPERATION_PREFIX}{operation}")
}

/// Whether registering `operation` would be given a charge: the Operation has none, the provider
/// takes changes, and the roster has an Agent to make its keeper of. A person's own charge is never
/// overwritten, and deleting the seeded one is the way to go without: it is seeded at registration
/// only.
///
/// # Errors
///
/// The provider's error.
pub fn operation_charge_wanted(
    provider: &dyn ConfigProvider,
    operation: &str,
) -> Result<bool, RosterError> {
    let (Some(agents), Some(charges)) = (
        held(provider, ConfigRecord::Agent)?,
        held(provider, ConfigRecord::Charge)?,
    ) else {
        return Ok(false);
    };
    let scope = operation_scope(operation);
    Ok(base_agent(&agents, &charges).is_some() && !charges.iter().any(|(held, _)| *held == scope))
}

/// Gives the registered Operation `operation` its charge `operation:<code>`, kept by an Agent made
/// from the first Agent that holds `00`, and by that Agent only on this Operation (the Agent cannot
/// be posted to one whose clearance ceiling is below `00`). Writes nothing, and answers an empty
/// [`Seeded`], for an Operation that already has a charge.
///
/// # Errors
///
/// The provider's error other than a record that appeared meanwhile.
pub fn seed_operation_charge(
    provider: &dyn ConfigProvider,
    operation: &str,
) -> Result<Seeded, RosterError> {
    let (Some(agents), Some(charges)) = (
        held(provider, ConfigRecord::Agent)?,
        held(provider, ConfigRecord::Charge)?,
    ) else {
        return Ok(Seeded::default());
    };
    let scope = operation_scope(operation);
    let Some(base) = base_agent(&agents, &charges) else {
        return Ok(Seeded::default());
    };
    if charges.iter().any(|(held, _)| *held == scope) {
        return Ok(Seeded::default());
    }
    let keeper = format!("{base}-{operation}");
    let mut writes = Writes::new();
    let mut absent = Absent::new();
    let mut seeded = Seeded::default();
    // A keeper written by an earlier registration stays as it is.
    if !agents.iter().any(|(id, _)| *id == keeper) {
        writes.push((
            ConfigRecord::Agent,
            keeper.clone(),
            record(&SeededKeeper {
                description: format!(
                    "Keeps the charge of Operation {operation}, at 00 there alone."
                ),
                extends: base,
                clearance: ClearanceLevel::DoubleO,
                posted_only_to: operation.to_owned(),
            })?,
        ));
        absent.push((ConfigRecord::Agent, keeper.clone(), None));
        seeded.agents.push(keeper.clone());
    }
    writes.push((
        ConfigRecord::Charge,
        scope.clone(),
        record(&SeededCharge {
            agent: keeper,
            orders: OPERATION_ORDERS.to_owned(),
        })?,
    ));
    absent.push((ConfigRecord::Charge, scope.clone(), None));
    seeded.charges.push(scope);
    if store(provider, writes, absent)? {
        Ok(seeded)
    } else {
        Ok(Seeded::default())
    }
}

#[cfg(all(test, feature = "sqlite"))]
mod tests {
    use super::*;
    use crate::directorates::m::charges::coverage_gaps;
    use crate::directorates::m::config::SqlProvider;
    use crate::directorates::registry::store::AuditStore as _;

    fn global() -> ConfigScope {
        ConfigScope::Global
    }

    fn register(provider: &SqlProvider, operation: &str, ceiling: &str) {
        provider
            .put(
                ConfigRecord::Operation,
                &global(),
                operation,
                &StoredRecord::new().with("clearance", ceiling),
            )
            .unwrap();
    }

    fn database(directory: &tempfile::TempDir) -> SqlProvider {
        SqlProvider::open(&format!(
            "sqlite:{}",
            directory.path().join("config.db").display()
        ))
        .unwrap()
    }

    fn handlers(ids: &[&str]) -> Vec<String> {
        ids.iter().map(|id| (*id).to_owned()).collect()
    }

    #[test]
    fn a_fresh_install_is_given_an_agent_per_harness_and_the_charges_m_and_every_station_need() {
        let directory = tempfile::tempdir().unwrap();
        let provider = database(&directory);
        let before = provider.load("").unwrap();
        assert_eq!(
            coverage_gaps(before.roster.charges().keys(), ["station-a"]),
            ["m", "station:station-a"],
            "nothing is seeded yet: the gap that `charge-missing` reports"
        );

        let seeded = seed_first_start(&provider, &handlers(&["claude", "codex"])).unwrap();
        assert_eq!(seeded.agents, ["007", "008"]);
        assert_eq!(seeded.charges, ["m", "station:*"]);
        assert_eq!(seeded.target(), "agents 007 008; charges m station:*");

        let roster = provider.load("").unwrap().roster;
        assert_eq!(
            coverage_gaps(roster.charges().keys(), ["station-a"]),
            Vec::<String>::new()
        );
        assert_eq!(
            roster.agent(None, "007").unwrap().handler.as_deref(),
            Some("claude")
        );
        assert_eq!(
            roster.agent(None, "008").unwrap().handler.as_deref(),
            Some("codex")
        );
        for scope in ["m", "station:*"] {
            assert_eq!(roster.charges()[scope].settings.agent, "007");
            assert!(!roster.charges()[scope].settings.orders.is_empty());
        }
    }

    #[test]
    fn a_second_start_seeds_nothing_and_a_record_is_never_overwritten() {
        let directory = tempfile::tempdir().unwrap();
        let provider = database(&directory);
        assert!(
            !seed_first_start(&provider, &handlers(&["claude"]))
                .unwrap()
                .is_empty()
        );
        let written = |record| provider.definitions(record, &global()).unwrap();
        let (agents, charges) = (written(ConfigRecord::Agent), written(ConfigRecord::Charge));
        let again = seed_first_start(&provider, &handlers(&["claude", "codex"])).unwrap();
        assert!(again.is_empty(), "{again:?}");
        assert_eq!(written(ConfigRecord::Agent), agents);
        assert_eq!(written(ConfigRecord::Charge), charges);
        assert_eq!(agents.records.len(), 1, "only the first start's Agent");
    }

    #[test]
    fn nothing_is_seeded_without_a_harness_or_into_a_family_that_has_a_record() {
        let directory = tempfile::tempdir().unwrap();
        let provider = database(&directory);
        assert!(seed_first_start(&provider, &[]).unwrap().is_empty());
        assert!(
            provider
                .definitions(ConfigRecord::Agent, &global())
                .unwrap()
                .records
                .is_empty()
        );
        // A person's own Agent: the roster is theirs.
        provider
            .put(
                ConfigRecord::Agent,
                &global(),
                "Q",
                &StoredRecord::new().with("handler", "codex"),
            )
            .unwrap();
        assert!(
            seed_first_start(&provider, &handlers(&["claude"]))
                .unwrap()
                .is_empty()
        );
        let roster = provider.load("").unwrap().roster;
        assert_eq!(roster.agent_ids().collect::<Vec<_>>(), ["Q"]);
        assert!(
            roster.charges().is_empty(),
            "no charge, no Agent to keep it"
        );
    }

    #[test]
    fn a_persons_own_charge_is_kept_and_no_template_is_added_beside_it() {
        let directory = tempfile::tempdir().unwrap();
        let provider = database(&directory);
        // The Agent must exist for a charge to load, so the person's charge comes with their own
        // Agent; the roster is not empty then, and nothing is seeded.
        provider
            .put(
                ConfigRecord::Agent,
                &global(),
                "Q",
                &StoredRecord::new().with("handler", "codex"),
            )
            .unwrap();
        provider
            .put(
                ConfigRecord::Charge,
                &global(),
                "m",
                &StoredRecord::new()
                    .with("agent", "Q")
                    .with("orders", "mine"),
            )
            .unwrap();
        assert!(
            seed_first_start(&provider, &handlers(&["claude"]))
                .unwrap()
                .is_empty()
        );
        let roster = provider.load("").unwrap().roster;
        assert_eq!(roster.charges()["m"].settings.orders, "mine");
        assert!(!roster.charges().contains_key("station:*"));
    }

    #[test]
    fn registering_an_operation_seeds_its_charge_with_a_keeper_that_holds_00_on_it_alone() {
        let directory = tempfile::tempdir().unwrap();
        let provider = database(&directory);
        seed_first_start(&provider, &handlers(&["claude"])).unwrap();
        register(&provider, "G", "00");
        register(&provider, "H", "field");
        assert!(operation_charge_wanted(&provider, "G").unwrap());

        let seeded = seed_operation_charge(&provider, "G").unwrap();
        assert_eq!(seeded.agents, ["007-G"]);
        assert_eq!(seeded.charges, ["operation:G"]);

        let roster = provider.load("").unwrap().roster;
        assert_eq!(roster.charges()["operation:G"].settings.agent, "007-G");
        let keeper = roster.agent(Some("G"), "007-G").unwrap();
        assert_eq!(keeper.clearance, "00");
        assert_eq!(
            keeper.handler.as_deref(),
            Some("claude"),
            "it is the first Agent's harness"
        );
        assert_eq!(roster.agent(None, "007").unwrap().clearance, "field");
        assert!(
            roster.agent(Some("H"), "007-G").is_err(),
            "no other Operation lets it work at 00"
        );
        assert!(!roster.charges().contains_key("operation:H"));

        // Seeded once: the charge is there now, and deleting it is the way to go without.
        assert!(!operation_charge_wanted(&provider, "G").unwrap());
        assert!(seed_operation_charge(&provider, "G").unwrap().is_empty());
    }

    #[test]
    fn the_keeper_does_not_resolve_at_00_on_another_operation_whose_ceiling_is_00() {
        let directory = tempfile::tempdir().unwrap();
        let provider = database(&directory);
        seed_first_start(&provider, &handlers(&["claude"])).unwrap();
        register(&provider, "G", "00");
        register(&provider, "K", "00");
        provider
            .put(
                ConfigRecord::Operation,
                &global(),
                "G-child",
                &StoredRecord::new()
                    .with("clearance", "00")
                    .with("parent", "G"),
            )
            .unwrap();
        seed_operation_charge(&provider, "G").unwrap();

        let roster = provider.load("").unwrap().roster;
        assert_eq!(
            roster.agent(Some("G"), "007-G").unwrap().clearance,
            "00",
            "on its own Operation it works"
        );
        assert!(
            roster.agent(Some("G-child"), "007-G").is_ok(),
            "and on one under it"
        );
        let refused = roster.agent(Some("K"), "007-G").unwrap_err().to_string();
        assert!(refused.contains("alone"), "{refused}");
        // A roster read before the posting changed says so too, so the source is asked again.
        assert!(super::super::roster::lacks_a_name(&refused), "{refused}");
        // Posted by name to the other Operation's roster, it is still refused there.
        let mut other = roster.operation("K").unwrap().clone();
        other.roster = vec!["007-G".to_owned()];
        let posted = crate::directorates::m::roster::Roster::builder()
            .operation(roster.operation("G").unwrap().clone())
            .operation(other)
            .agent(roster.agent(None, "007").unwrap())
            .agent(roster.agent(None, "007-G").unwrap())
            .build()
            .unwrap();
        assert!(posted.agent(Some("K"), "007-G").is_err());
        // Nor does it become the keeper of that Operation's charge.
        let charge = roster.charges()["operation:G"].clone();
        let mut elsewhere = crate::directorates::m::charges::Charge::new(
            "operation:K".parse().unwrap(),
            charge.settings,
        );
        elsewhere.settings.agent = "007-G".to_owned();
        let refused = crate::directorates::m::roster::Roster::builder()
            .operation(roster.operation("K").unwrap().clone())
            .agent(roster.agent(None, "007").unwrap())
            .agent(roster.agent(None, "007-G").unwrap())
            .charge(elsewhere)
            .build();
        assert!(refused.unwrap_err().to_string().contains("alone"));
    }

    #[test]
    fn a_charge_a_person_named_for_an_operation_is_not_replaced() {
        let directory = tempfile::tempdir().unwrap();
        let provider = database(&directory);
        seed_first_start(&provider, &handlers(&["claude"])).unwrap();
        register(&provider, "G", "00");
        provider
            .put(
                ConfigRecord::Agent,
                &global(),
                "Moneypenny",
                &StoredRecord::new()
                    .with("handler", "claude")
                    .with("clearance", "00"),
            )
            .unwrap();
        provider
            .put(
                ConfigRecord::Charge,
                &global(),
                "operation:G",
                &StoredRecord::new().with("agent", "Moneypenny"),
            )
            .unwrap();
        assert!(!operation_charge_wanted(&provider, "G").unwrap());
        assert!(seed_operation_charge(&provider, "G").unwrap().is_empty());
        let roster = provider.load("").unwrap().roster;
        assert_eq!(roster.charges()["operation:G"].settings.agent, "Moneypenny");
        assert!(roster.agent(None, "007-G").is_err());
    }

    #[test]
    fn no_operation_charge_is_seeded_while_the_roster_has_no_agent() {
        let directory = tempfile::tempdir().unwrap();
        let provider = database(&directory);
        register(&provider, "G", "00");
        assert!(!operation_charge_wanted(&provider, "G").unwrap());
        assert!(seed_operation_charge(&provider, "G").unwrap().is_empty());
    }

    #[test]
    fn a_seeding_is_audited_once_with_what_it_wrote_and_an_empty_one_is_not() {
        let directory = tempfile::tempdir().unwrap();
        let registry =
            crate::directorates::registry::store::FileRegistry::open(directory.path().join("r"));
        Seeded::default().audit(&registry, "station-a").unwrap();
        assert!(registry.audit_records().unwrap().is_empty());
        let seeded = Seeded {
            agents: vec!["007".to_owned()],
            charges: vec!["m".to_owned(), "station:*".to_owned()],
        };
        seeded.audit(&registry, "station-a").unwrap();
        let audits = registry.audit_records().unwrap();
        let [row] = audits.as_slice() else {
            panic!("{audits:?}")
        };
        assert_eq!(
            (
                row.action.as_str(),
                row.actor.as_str(),
                row.resource.as_deref()
            ),
            (SEEDED_ACTION, "station-a", Some(SEEDED_RESOURCE))
        );
        assert_eq!(row.target, "agents 007; charges m station:*");
    }
}
