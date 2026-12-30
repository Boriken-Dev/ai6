//! The secret values replaced in what the Station keeps of a Run's words: its ledger, its reasons, its Reports.
//!
//! They are held in memory alone, by Mission (or by what a charge's or an assistant's Run is held under). Each Run of a
//! Mission adds its own, so the late words of an earlier one are masked while the next one works.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::{Arc, Mutex};

use crate::TimelineDetailKey;
use crate::directorates::m::mission::Mission;
use crate::directorates::m::roster::Agent;
use crate::directorates::q::outbound::SecretSet;
use crate::directorates::q::{AccountKind, Loadout, SecretDefinition};
use crate::directorates::registry::approvals::{Approval, ApprovalStatus};
use crate::directorates::registry::runs::RunRecord;
use crate::directorates::registry::timeline::TimelineEvent;
use crate::station::server::accounts::{self, Holder};
use crate::station::server::routes::{self, OnRoute};
use crate::station::server::{DaemonState, is_terminal_state, provided};

use super::{TIMELINE_KIND, TrackerCredentials, lineage_of, listed, registry_guard};

/// What is masked for one Mission, or for what else a Run is held under.
#[derive(Default)]
pub(super) struct Masked {
    values: SecretSet,
    /// Whether its last Run stopped here since a value was added.
    released: bool,
    /// Whether a round found its Mission over since.
    over: bool,
}

/// The values masked, by what their Run is held under.
pub(super) type Masks = Arc<Mutex<BTreeMap<String, Masked>>>;

/// Adds `values` to what is masked for `id`.
pub(super) fn add(state: &DaemonState, id: &str, values: impl IntoIterator<Item = String>) {
    let set = SecretSet::new(values, state.station.limits().secrets.min_matched_bytes);
    if let Ok(mut masks) = state.station.credentials.masks.lock() {
        let masked = masks.entry(id.to_owned()).or_default();
        masked.values.extend(set);
        (masked.released, masked.over) = (false, false);
    }
}

/// What is masked for `id`.
pub(super) fn of(state: &DaemonState, id: &str) -> SecretSet {
    let masks = state.station.credentials.masks.lock().ok();
    masks
        .and_then(|masks| masks.get(id).map(|masked| masked.values.clone()))
        .unwrap_or_default()
}

/// Notes that the Run held under `id` stopped here. What is no Mission of this Station is forgotten at once; a
/// Mission's values stay for the words still to come, until [`forget_over`].
pub(super) fn release(state: &DaemonState, id: &str) {
    let missions = state.missions.lock().ok();
    let mission = missions.is_some_and(|missions| missions.get(id).is_some());
    if let Ok(mut masks) = state.station.credentials.masks.lock() {
        if !mission {
            masks.remove(id);
        } else if let Some(masked) = masks.get_mut(id) {
            masked.released = true;
        }
    }
}

/// Forgets what is masked for the Missions that are over and hold no Run here. It takes two rounds, so how a Mission
/// ended is filed before its values go.
pub(super) fn forget_over(state: &DaemonState) {
    let released: Vec<String> = match state.station.credentials.masks.lock() {
        Ok(masks) => masks
            .iter()
            .filter(|(_, masked)| masked.released)
            .map(|(id, _)| id.clone())
            .collect(),
        Err(_) => return,
    };
    if released.is_empty() {
        return;
    }
    let over: BTreeSet<String> = match state.missions.lock() {
        Ok(missions) => released
            .into_iter()
            .filter(|id| {
                missions
                    .get(id)
                    .is_none_or(|mission| is_terminal_state(mission.state))
            })
            .collect(),
        Err(_) => return,
    };
    if let Ok(mut masks) = state.station.credentials.masks.lock() {
        masks.retain(|id, masked| {
            let ended = masked.released && over.contains(id);
            let seen = std::mem::replace(&mut masked.over, ended);
            !(ended && seen)
        });
    }
}

/// Reads again what the Run `run` of `mission`, taken up from its runner, was given when it was launched, and masks it:
/// the secrets of the loadouts and the route its record names, and its account's credential. Its harness holds them, and
/// no launch of this process issued them. Nothing is leased, no approval is spent, and no value reaches the Run's
/// environment. What cannot be read is on the timeline by name. Blocks on the secret providers.
pub(in super::super) fn remember_reattached(
    state: &DaemonState,
    mission: &Mission,
    agent: &Agent,
    on: Option<&OnRoute>,
    run: &RunRecord,
) {
    let desk = &state.station.credentials;
    let catalog = desk.catalog.clone().unwrap_or_default();
    let holder = Holder::from(mission);
    let mut finder = desk.finder(state.plugins.clone(), catalog.clone());
    finder.guard = Some(registry_guard(state, &agent.id, holder));
    let read = |loadout: &Loadout, name: &str| -> Option<String> {
        if !catalog.may_give(loadout, name) {
            return None;
        }
        let definition = catalog.secret(name);
        let source = definition.source();
        let keeper = finder.keeper(&source.provider, &mut Vec::new()).ok()?;
        keeper.check_fields(&source.fields).ok()?;
        let read = keeper.read(&source.key, &source.fields).ok()?;
        Some(read.value.expose().clone()).filter(|value| !value.is_empty())
    };

    let lineage = lineage_of(state, holder.operation);
    let trackers = TrackerCredentials::of(state, |name| std::env::var(name).ok());
    let reserved = accounts::credential_variables(state, &catalog, holder.operation, agent);
    let reaches = |definition: &SecretDefinition| {
        !trackers.reserves(definition.env())
            && reserved
                .as_ref()
                .is_none_or(|reserved| !reserved.contains(definition.env()))
            && (holder.operation.is_none() || definition.serves(holder.operation, &lineage))
    };
    let spent = spent_approvals(state, holder);
    // A green ink secret reached the Run only under an approval that was spent; one whose approvals cannot be read may
    // have.
    let unlocked = |definition: &SecretDefinition| {
        !definition.green_ink()
            || spent.as_ref().is_none_or(|spent| {
                spent.iter().any(|approval| {
                    definition
                        .unlocked_by(&approval.request.scope.kind, &approval.request.scope.target)
                })
            })
    };

    let mut wanted: Vec<(Loadout, String)> = Vec::new();
    let mut changed: Vec<String> = Vec::new();
    if mission.trial.is_none() {
        let launched: Vec<(&str, Option<&str>)> = if run.loadouts.is_empty() {
            let assigned = mission.loadouts.iter();
            assigned.map(|id| (id.as_str(), None)).collect()
        } else {
            let ran = run.loadouts.iter();
            ran.map(|ran| (ran.id.as_str(), Some(ran.revision.as_str())))
                .collect()
        };
        for (id, revision) in launched {
            let Ok(loadout) = catalog.entry(id) else {
                changed.push(id.to_owned());
                continue;
            };
            if revision.is_some_and(|ran| catalog.revision(loadout).ok().as_deref() != Some(ran)) {
                changed.push(id.to_owned());
            }
            for name in loadout.secret_names() {
                let definition = catalog.secret(name);
                if reaches(&definition) && unlocked(&definition) {
                    wanted.push((loadout.clone(), name.clone()));
                }
            }
        }
    }
    if let Some(on) = on {
        let route = Loadout::for_route(&agent.id, &on.route.secrets);
        let names = on.route.secrets.iter();
        wanted.extend(
            names
                .filter(|name| reaches(&catalog.secret(name)))
                .map(|name| (route.clone(), name.clone())),
        );
    }

    let mut values = Vec::new();
    let mut unread: BTreeSet<String> = BTreeSet::new();
    for (loadout, name) in &wanted {
        match read(loadout, name) {
            Some(value) => values.push(value),
            None => {
                unread.insert(name.clone());
            }
        }
    }
    let mut unread_account = None;
    if let Some(account) = &run.account
        && !routes::is_implicit(&account.pool)
    {
        let configured = catalog
            .pool(&account.pool)
            .and_then(|pool| Some((pool, pool.get(&account.account)?)));
        let given = configured.and_then(|(pool, found)| match found.kind() {
            // The harness reads a login from its files: a Run is given a directory, and no value.
            AccountKind::HarnessLogin | AccountKind::ConfigDir => Some(Vec::new()),
            AccountKind::Provided => {
                provided::held_value(state, pool, found, &read).map(|value| vec![value])
            }
            _ => {
                let loadout = Loadout::for_account(pool, found)?;
                let names = loadout.secret_names().iter();
                names.map(|name| read(&loadout, name)).collect()
            }
        });
        match given {
            Some(given) => values.extend(given),
            None => unread_account = Some(account.to_string()),
        }
    }
    add(state, holder.id, values);
    if !unread.is_empty() || !changed.is_empty() || unread_account.is_some() {
        say_unmasked(state, mission, &unread, unread_account, &changed);
    }
}

/// The approvals of `holder`'s Mission that a credential was leased under; `None` when they cannot be read.
fn spent_approvals(state: &DaemonState, holder: Holder<'_>) -> Option<Vec<Approval>> {
    let Some(operation) = holder.operation else {
        return Some(Vec::new());
    };
    let now = state.clock.now() as f64;
    let statuses = state
        .intake
        .mission_approvals(operation, holder.id, now)
        .ok()?;
    let decided = statuses.into_iter().filter_map(|status| match status {
        ApprovalStatus::Decided(approval) => Some(approval),
        _ => None,
    });
    Some(
        decided
            .filter(|approval| approval.spent_at.is_some())
            .collect(),
    )
}

/// Puts on `mission`'s timeline what its re-attached Run may hold and is not masked: the secrets `unread`, the account
/// and the loadouts `changed` since the Run was launched. Names only.
fn say_unmasked(
    state: &DaemonState,
    mission: &Mission,
    unread: &BTreeSet<String>,
    account: Option<String>,
    changed: &[String],
) {
    let mission_id = mission.mission_id.as_str();
    let mut note = String::from("the kept words of the re-attached Run are not masked for these");
    if !changed.is_empty() {
        note = format!(
            "the loadouts {} are not what the re-attached Run was launched with: a secret only \
             the earlier ones name is not masked in its kept words",
            changed.join(", ")
        );
    }
    tracing::warn!(
        "Mission {mission_id:?}: {note} (secrets {unread:?}, account {:?})",
        account.as_deref().unwrap_or("none")
    );
    let Some(operation) = mission.operation_id.as_deref() else {
        return;
    };
    let now = state.clock.now() as f64;
    let mut event = TimelineEvent::new(TIMELINE_KIND, "unmasked", operation, now)
        .station(state.station_id.clone())
        .mission(mission_id)
        .detail(TimelineDetailKey::Note, note);
    if !unread.is_empty() {
        event = event.detail(TimelineDetailKey::Secrets, listed(state, unread));
    }
    if let Some(account) = account {
        event = event.detail(TimelineDetailKey::Account, account);
    }
    if let Err(error) = state.intake.record_event(&event) {
        tracing::warn!(%error, "what a re-attached Run is not masked for was not recorded on the timeline");
    }
}
