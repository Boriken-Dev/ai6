//! The loadout secrets of a charge: leased when its Run opens through the broker a Mission's Run uses, renewed while the
//! Run lives, and looked at before each turn, so a harness is opened again once its loadout or one of its secrets
//! changed.
//!
//! A secret that cannot be had does not keep the charge from its work, which may be to repair just that: the Run opens
//! without it, is told its name and why, and it is tried again before each turn.

use std::collections::{BTreeMap, BTreeSet};
use std::time::{Duration, Instant};

use super::{
    Issued, Leases, TIMELINE_KIND, TrackerCredentials, lineage_of, listed, registry_guard,
};
use crate::TimelineDetailKey;
use crate::directorates::m::roster::Agent;
use crate::directorates::q::{
    Loadout, LoadoutCatalog, SecretBroker, SecretDefinition, SecretLease, SecretLeaseRequest,
};
use crate::directorates::registry::store::AuditRecord;
use crate::directorates::registry::timeline::TimelineEvent;
use crate::station::server::DaemonState;
use crate::station::server::accounts::Holder;

/// The audit action of a charge's lease where no Operation has a timeline for it.
pub(in crate::station::server) const LEASED_ACTION: &str = "charge.secrets.leased";

/// What a charge's Run was opened with of its loadouts: names and definitions, never a value.
#[derive(Debug, Clone, Default, PartialEq)]
pub(in crate::station::server) struct ChargeSecrets {
    /// The loadouts joined, or why they cannot be.
    loadout: Option<Result<Loadout, String>>,
    /// Whether this Run is handed the secrets, or only the loadouts' environment.
    handed_over: bool,
    /// The secrets it holds, as they were defined when they were leased.
    held: Vec<SecretDefinition>,
    /// The secrets it does without.
    missing: Vec<Missing>,
}

/// A secret a charge's Run does without.
#[derive(Debug, Clone, PartialEq)]
struct Missing {
    definition: SecretDefinition,
    why: String,
    /// What has to change before it can be had.
    until: Until,
}

/// What a missing secret waits for.
#[derive(Debug, Clone, PartialEq)]
enum Until {
    /// Its provider gives it, which each turn asks again.
    Given,
    /// The configuration, at this revision when it was refused, is written again.
    Saved(Option<String>),
    /// Its definition or its loadout changes.
    Redefined,
}

impl ChargeSecrets {
    /// The loadouts `names` as `catalog` has them now, for a Run that is handed their secrets when `handed_over`.
    fn of(catalog: Option<&LoadoutCatalog>, names: &[String], handed_over: bool) -> Self {
        Self {
            loadout: catalog
                .and_then(|catalog| catalog.combine(names).transpose())
                .map(|joined| joined.map_err(|error| error.to_string())),
            handed_over,
            held: Vec::new(),
            missing: Vec::new(),
        }
    }

    /// What the Run is told of its secrets: each one's name and variable, and those it does without. `None` when its
    /// loadouts name none.
    pub(in crate::station::server) fn told(&self) -> Option<String> {
        let mut said = Vec::new();
        if !self.held.is_empty() {
            let named: Vec<String> = self
                .held
                .iter()
                .map(|secret| format!("{} in ${}", secret.name(), secret.env()))
                .collect();
            said.push(format!(
                "Your loadout's secrets are in your environment: {}. Use them by the variable's name in the commands \
                 your own harness runs, and never print one or write one down.",
                named.join(", ")
            ));
        }
        if !self.missing.is_empty() {
            let named: Vec<String> = self
                .missing
                .iter()
                .map(|missing| format!("{} ({})", missing.definition.name(), missing.why))
                .collect();
            said.push(format!(
                "You are without these secrets of your loadout: {}. Your harness is opened again when \
                 one can be had.",
                named.join(", ")
            ));
        }
        if self.handed_over
            && let Some(Err(why)) = &self.loadout
        {
            said.push(format!("Your loadouts give you no secret: {why}."));
        }
        (!said.is_empty()).then(|| said.join(" "))
    }
}

/// Leases the secrets of `loadouts` into `environment` for the charge held as `holder`, each on its own, and answers
/// what it holds and what it does without. `reserved` are the variables its pool account supplies, and `joined` is why
/// the loadouts' secrets are not handed over beside what they are joined with, when they are not.
pub(super) fn issue(
    state: &DaemonState,
    (catalog, broker): (&LoadoutCatalog, &SecretBroker),
    (holder, agent): (Holder<'_>, &Agent),
    loadouts: &[String],
    (reserved, joined): (Option<&BTreeSet<String>>, Result<(), String>),
    environment: &mut BTreeMap<String, String>,
    leases: &mut Leases,
) -> Result<ChargeSecrets, String> {
    let mut secrets = ChargeSecrets::of(Some(catalog), loadouts, true);
    let Some(Ok(loadout)) = secrets.loadout.clone() else {
        return Ok(secrets);
    };
    let trackers = TrackerCredentials::of(state, |name| std::env::var(name).ok());
    for name in loadout.secret_names() {
        let definition = catalog.secret(name);
        environment.remove(definition.env());
        let leased = if trackers.reserves(definition.env()) {
            Err(("its variable is a tracker's".to_owned(), Until::Redefined))
        } else if reserved.is_some_and(|reserved| reserved.contains(definition.env())) {
            Err((
                "its variable is the pool account's".to_owned(),
                Until::Redefined,
            ))
        } else if definition.green_ink() {
            Err((
                "it is given for an approved step of a Mission".to_owned(),
                Until::Redefined,
            ))
        } else if let Err(why) = &joined {
            Err((why.clone(), Until::Saved(state.config.status().revision)))
        } else {
            lease(state, broker, holder, &loadout, &definition).map_err(|why| (why, Until::Given))
        };
        match leased {
            Ok(lease) => {
                leases.hand_over(lease, None, std::slice::from_ref(&definition), environment)?;
                if let Some(issued) = leases.0.last_mut() {
                    issued.renewed = true;
                }
                secrets.held.push(definition);
            }
            Err((why, until)) => {
                tracing::warn!(
                    "charge {:?} opens without secret {name:?}: {why}",
                    holder.id
                );
                secrets.missing.push(Missing {
                    definition,
                    why,
                    until,
                });
            }
        }
    }
    if !secrets.held.is_empty() {
        let names: Vec<String> = secrets.held.iter().map(|d| d.name().to_owned()).collect();
        record(state, holder, &agent.id, &names);
    }
    Ok(secrets)
}

/// The loadouts of a charge's Run that is handed no secret of theirs.
pub(super) fn environment_only(state: &DaemonState, loadouts: &[String]) -> ChargeSecrets {
    ChargeSecrets::of(state.station.credentials.catalog(), loadouts, false)
}

/// Leases `definition` for the charge held as `holder`, for `[secrets] lease_ttl`.
fn lease(
    state: &DaemonState,
    broker: &SecretBroker,
    holder: Holder<'_>,
    loadout: &Loadout,
    definition: &SecretDefinition,
) -> Result<SecretLease, String> {
    let request = SecretLeaseRequest::with_ttl(
        state.station_id.clone(),
        holder.id,
        state.station.limits().secrets.lease_ttl.0,
    )
    .map_err(|error| error.to_string())?;
    // A charge of no Operation (M's, a Station's) is the deployment's own, so a secret's Operations do not bound it.
    let request = match holder.operation {
        Some(_) => request.in_operation(holder.operation, lineage_of(state, holder.operation)),
        None => request,
    };
    broker
        .lease_names(loadout, &[definition.name().to_owned()], request)
        .map_err(|error| error.to_string())
}

/// Why the Run of the charge held as `holder`, opened with `opened`, is to be opened again: its loadouts or a secret's
/// definition or value changed, a secret it did without can be had, or a lease its provider issued has less than
/// `needed` left. Names, never values. A secret that cannot be read now keeps the Run. Blocks on the providers.
pub(in crate::station::server) fn changed(
    state: &DaemonState,
    (holder, agent): (Holder<'_>, &str),
    loadouts: &[String],
    opened: &ChargeSecrets,
    needed: Option<Duration>,
) -> Option<String> {
    let desk = &state.station.credentials;
    let catalog = desk.catalog.as_ref();
    let now = ChargeSecrets::of(catalog.map(AsRef::as_ref), loadouts, opened.handed_over);
    if now.loadout != opened.loadout {
        return Some("its loadout changed".to_owned());
    }
    let (Some(catalog), Some(Ok(loadout))) = (catalog, &opened.loadout) else {
        return None;
    };
    if !opened.handed_over {
        return None;
    }
    let differs = |held: &SecretDefinition| catalog.secret(held.name()) != *held;
    if let Some(moved) = opened
        .held
        .iter()
        .chain(opened.missing.iter().map(|missing| &missing.definition))
        .find(|held| differs(held))
    {
        return Some(format!("its secret {} changed", moved.name()));
    }
    let limits = &state.station.limits().secrets;
    let broker = desk.broker(
        &state.plugins,
        catalog,
        limits.max_lease_ttl,
        Some(registry_guard(state, agent, holder)),
    );
    let half = limits.lease_ttl.0 / 2;
    let needed = needed.map_or(half, |needed| needed.min(half));
    for definition in &opened.held {
        let name = definition.name();
        match held_as(state, holder.id, name, needed) {
            Held::Ending => return Some(format!("its lease of secret {name} ends")),
            Held::Issued => {}
            Held::Read(held) => match lease(state, &broker, holder, loadout, definition) {
                Ok(read) => {
                    let same = read.expose(name, |value| value == held.as_str());
                    let _ = read.revoke();
                    if same == Ok(false) {
                        return Some(format!("the value of its secret {name} changed"));
                    }
                }
                Err(why) => {
                    tracing::warn!(
                        "secret {name:?} of charge {:?} was not read again: {why}",
                        holder.id
                    );
                }
            },
        }
    }
    let revision = state.config.status().revision;
    for missing in &opened.missing {
        let name = missing.definition.name();
        match &missing.until {
            Until::Redefined => {}
            Until::Saved(at) if *at == revision => {}
            Until::Saved(_) => return Some(format!("what held back its secret {name} was saved")),
            Until::Given => {
                if let Ok(read) = lease(state, &broker, holder, loadout, &missing.definition) {
                    let _ = read.revoke();
                    return Some(format!("its secret {name} can be read"));
                }
            }
        }
    }
    None
}

/// How a charge holds one secret now.
enum Held {
    /// Its value was read, and is this.
    Read(zeroize::Zeroizing<String>),
    /// Its provider issued it for longer than a turn needs.
    Issued,
    /// It holds none, or one its provider issued that ends too soon.
    Ending,
}

fn held_as(state: &DaemonState, id: &str, name: &str, needed: Duration) -> Held {
    let Ok(issued) = state.station.credentials.issued.lock() else {
        return Held::Ending;
    };
    let lease = issued
        .get(id)
        .into_iter()
        .flatten()
        .map(|issued| &issued.lease)
        .find(|lease| lease.names().iter().any(|held| held == name));
    let Some(lease) = lease else {
        return Held::Ending;
    };
    if lease.provider_issued() {
        let left = lease.expires_at().saturating_duration_since(Instant::now());
        return if lease.is_active() && left >= needed {
            Held::Issued
        } else {
            Held::Ending
        };
    }
    lease
        .expose(name, |value| zeroize::Zeroizing::new(value.to_owned()))
        .map_or(Held::Ending, Held::Read)
}

/// Extends each lease of a charge that lives on by `[secrets] lease_ttl`. One a provider issued ends when its provider
/// says, and the charge's next turn leases it anew ([`changed`]).
pub(super) fn renew(leases: &mut [Issued], ttl: Duration) {
    for issued in leases.iter().filter(|issued| issued.renewed) {
        issued.lease.renew(ttl);
    }
}

/// Records which secrets a charge's Run was leased, by name: on its Operation's timeline as a Mission's Run is, and in
/// the audit log for a charge of no Operation.
fn record(state: &DaemonState, holder: Holder<'_>, agent: &str, names: &[String]) {
    let now = state.clock.now() as f64;
    let named = listed(state, names);
    let written = match holder.operation {
        Some(operation) => state.intake.record_event(
            &TimelineEvent::new(TIMELINE_KIND, "leased", operation, now)
                .station(state.station_id.clone())
                .actor(agent)
                .detail(TimelineDetailKey::Detail, format!("charge {}", holder.id))
                .detail(TimelineDetailKey::Secrets, named),
        ),
        None => state.intake.record_audit(&AuditRecord {
            id: format!("{LEASED_ACTION}-{}", uuid::Uuid::new_v4().simple()),
            actor: format!("agent:{agent}"),
            action: LEASED_ACTION.to_owned(),
            operation: String::new(),
            resource: Some(format!("station:{}", state.station_id)),
            target: format!("charge={} secrets={named}", holder.id),
            at: now,
        }),
    };
    if let Err(error) = written {
        tracing::warn!(%error, "a charge's credential lease was not recorded");
    }
}
