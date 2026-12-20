//! Keys a parent Operation locks: the value it holds is a ceiling for every Operation under it.
//!
//! A child may set a locked key tighter, never looser. Only keys with an order of strictness can
//! be locked ([`LockableKey::ALL`]). The check reads the resolved Operations, so a value a child inherits
//! and one it sets count alike, and `inherit = false` is no way out: the key it then leaves unset
//! is the loosest value there is.

use std::collections::BTreeMap;

use ai6_diptel::{from_word, word_of};
use guatiao::{FromValue, Schema, ToValue};

use crate::directorates::m::assistant::NetworkPolicy;
use crate::directorates::m::roster::{
    ClearanceLevel, Operation, Roster, RosterError, clearance_rank,
};
use crate::directorates::m::web::{hosts_within, reach};
use crate::directorates::medical::usage::usd_text;

/// A setting an Operation may lock for its descendants.
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq, ToValue, FromValue, Schema)]
pub enum LockableKey {
    /// The clearance setting.
    #[map(rename = "clearance")]
    Clearance,
    /// The max_concurrent setting.
    #[map(rename = "max_concurrent")]
    MaxConcurrent,
    /// The private setting.
    #[map(rename = "private")]
    Private,
    /// The web setting.
    #[map(rename = "web")]
    Web,
    /// The budget.run_tokens setting.
    #[map(rename = "budget.run_tokens")]
    RunTokens,
    /// The budget.mission_tokens setting.
    #[map(rename = "budget.mission_tokens")]
    MissionTokens,
    /// The budget.mission_cost_usd setting.
    #[map(rename = "budget.mission_cost_usd")]
    MissionCostUsd,
    /// The budget.operation_cost_usd_per_day setting.
    #[map(rename = "budget.operation_cost_usd_per_day")]
    OperationCostUsdPerDay,
}

impl LockableKey {
    /// Every setting that may be locked.
    pub const ALL: [Self; 8] = [
        Self::Clearance,
        Self::MaxConcurrent,
        Self::Private,
        Self::Web,
        Self::RunTokens,
        Self::MissionTokens,
        Self::MissionCostUsd,
        Self::OperationCostUsdPerDay,
    ];
}

/// Refuses a `locked` list that names a key with no order of strictness.
///
/// # Errors
///
/// Returns a message naming the first key that cannot be locked.
pub fn validate(locked: &[String]) -> Result<(), String> {
    match locked
        .iter()
        .find(|key| from_word::<LockableKey>(key).is_none())
    {
        Some(key) => Err(format!(
            "locked: {key:?} cannot be locked; the lockable keys are {}",
            LockableKey::ALL
                .iter()
                .map(word_of)
                .collect::<Vec<_>>()
                .join(", ")
        )),
        None => Ok(()),
    }
}

/// How one Operation holds a lockable key, comparable with an ancestor's.
#[derive(Debug, Clone, PartialEq)]
enum Held {
    /// A number where lower is tighter; `None` is no limit.
    Limit(Option<u64>, Unit),
    /// A clearance level, by rank, and its name.
    Level(usize, String),
    /// Whether the key is on, where on is tighter.
    On(bool),
    /// How far its Missions' web tools reach, the hosts a `limited` one reaches, and what none
    /// of them may reach.
    Web(NetworkPolicy, Vec<String>, Vec<String>),
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum Unit {
    Count,
    Usd,
}

impl Held {
    fn of(operation: &Operation, key: LockableKey) -> Option<Self> {
        let budget = &operation.budget;
        Some(match key {
            LockableKey::Clearance => Self::Level(
                clearance_rank(&operation.clearance).ok()?,
                operation.clearance.clone(),
            ),
            LockableKey::MaxConcurrent => Self::Limit(
                operation.max_concurrent.map(|limit| limit as u64),
                Unit::Count,
            ),
            LockableKey::Private => Self::On(operation.private),
            LockableKey::Web => Self::Web(
                reach(operation.web, &operation.web_hosts),
                operation.web_hosts.clone(),
                operation.web_denied.clone(),
            ),
            LockableKey::RunTokens => Self::Limit(budget.run_tokens, Unit::Count),
            LockableKey::MissionTokens => Self::Limit(budget.mission_tokens, Unit::Count),
            LockableKey::MissionCostUsd => Self::Limit(budget.mission_cost_micro_usd, Unit::Usd),
            LockableKey::OperationCostUsdPerDay => {
                Self::Limit(budget.operation_cost_micro_usd_per_day, Unit::Usd)
            }
        })
    }

    /// Whether `self` is looser than the `ceiling` an ancestor holds.
    fn exceeds(&self, ceiling: &Self) -> bool {
        match (self, ceiling) {
            (Self::Limit(own, _), Self::Limit(Some(ceiling), _)) => {
                own.is_none_or(|own| own > *ceiling)
            }
            (Self::Level(own, _), Self::Level(ceiling, _)) => own > ceiling,
            (Self::On(own), Self::On(ceiling)) => *ceiling && !own,
            (Self::Web(own, hosts, denied), Self::Web(ceiling, ceiling_hosts, ceiling_denied)) => {
                own > ceiling
                    || (*own == NetworkPolicy::Limited
                        && *ceiling == NetworkPolicy::Limited
                        && !hosts_within(hosts, ceiling_hosts))
                    // What the ancestor keeps web off stays off: the child's list holds all of it.
                    || (*own != NetworkPolicy::Denied
                        && *ceiling != NetworkPolicy::Denied
                        && ceiling_denied.iter().any(|entry| !denied.contains(entry)))
            }
            _ => false,
        }
    }

    fn show(&self) -> String {
        match self {
            Self::Limit(None, _) => "no limit".to_owned(),
            Self::Limit(Some(value), Unit::Count) => value.to_string(),
            Self::Limit(Some(value), Unit::Usd) => format!("${}", usd_text(*value)),
            Self::Level(_, name) => name.clone(),
            Self::On(on) => on.to_string(),
            Self::Web(NetworkPolicy::Limited, hosts, denied) => format!(
                "limited to {} and denying {}",
                hosts.join(", "),
                denied.join(", ")
            ),
            Self::Web(policy, _, denied) => {
                format!(
                    "{} and denying {}",
                    ai6_diptel::word_of(policy),
                    denied.join(", ")
                )
            }
        }
    }
}

/// Refuses the first Operation that holds a key looser than an ancestor locks it, naming the
/// key and both Operations.
///
/// # Errors
///
/// Returns the refusal as a roster error.
pub(crate) fn check<'a>(
    operations: impl IntoIterator<Item = &'a Operation>,
) -> Result<(), RosterError> {
    let operations: BTreeMap<&str, &Operation> = operations
        .into_iter()
        .map(|operation| (operation.id.as_str(), operation))
        .collect();
    for (&id, &operation) in &operations {
        let mut ancestor = operation.parent.as_deref();
        // The tree was checked before; the bound only guards the loop.
        for _ in 0..operations.len() {
            let Some(parent) = ancestor.and_then(|parent| operations.get(parent)) else {
                break;
            };
            for key in &parent.locked {
                let Some(locked) = from_word::<LockableKey>(key) else {
                    continue;
                };
                let (Some(own), Some(ceiling)) =
                    (Held::of(operation, locked), Held::of(parent, locked))
                else {
                    continue;
                };
                if own.exceeds(&ceiling) {
                    return Err(crate::directorates::m::roster::error(format!(
                        "Operation {id:?}: {key} is {} but its ancestor {:?} locks it at {} \
                         (a child may set it tighter, never looser)",
                        own.show(),
                        parent.id,
                        ceiling.show()
                    )));
                }
            }
            ancestor = parent.parent.as_deref();
        }
    }
    Ok(())
}

/// What a change to the roster does to the ceilings a parent holds over its subtree, one line
/// each, sorted by Operation: a subtree cap
/// raised or lifted, a key dropped from `locked`, a locked value raised (the ceiling of every
/// Operation under it), and an Operation removed while it held a cap or a lock. Tightening,
/// a new lock, a new Operation and a move to another parent give none.
pub fn ceiling_changes(before: &Roster, after: &Roster) -> Vec<String> {
    let mut lines = Vec::new();
    for old in before.operations() {
        let id = &old.id;
        let Ok(new) = after.operation(id) else {
            let mut held = Vec::new();
            if old.subtree.is_limited() {
                held.push("its subtree cap".to_owned());
            }
            if !old.locked.is_empty() {
                held.push(format!("locks ({})", old.locked.join(", ")));
            }
            if !held.is_empty() {
                lines.push(format!(
                    "Operation {id:?} was removed with {}",
                    held.join(" and ")
                ));
            }
            continue;
        };
        if let Some(line) = cap_raised(
            "max_concurrent",
            old.subtree.max_concurrent.map(|cap| cap as u64),
            new.subtree.max_concurrent.map(|cap| cap as u64),
            false,
        ) {
            lines.push(format!("Operation {id:?}: subtree {line}"));
        }
        if let Some(line) = cap_raised(
            "cost_usd_per_day",
            old.subtree.cost_micro_usd_per_day,
            new.subtree.cost_micro_usd_per_day,
            true,
        ) {
            lines.push(format!("Operation {id:?}: subtree {line}"));
        }
        for key in &old.locked {
            let Some(locked) = from_word::<LockableKey>(key) else {
                continue;
            };
            let (Some(was), Some(now)) = (Held::of(old, locked), Held::of(new, locked)) else {
                continue;
            };
            if !new.locked.contains(key) {
                lines.push(format!(
                    "Operation {id:?} no longer locks {key} (was {})",
                    was.show()
                ));
            } else if now.exceeds(&was) {
                lines.push(format!(
                    "Operation {id:?}: locked {key} raised from {} to {}, the ceiling of every \
                     Operation under it",
                    was.show(),
                    now.show()
                ));
            }
        }
    }
    lines.sort();
    lines
}

/// The wording of one subtree cap that rose or was lifted; `None` when it tightened, was newly
/// set or did not change.
fn cap_raised(key: &str, was: Option<u64>, now: Option<u64>, usd: bool) -> Option<String> {
    let show = |value: u64| {
        if usd {
            format!("${}", usd_text(value))
        } else {
            value.to_string()
        }
    };
    match (was, now) {
        (Some(was), None) => Some(format!("{key} lifted (was {})", show(was))),
        (Some(was), Some(now)) if now > was => {
            Some(format!("{key} raised from {} to {}", show(was), show(now)))
        }
        _ => None,
    }
}

/// What binds an Operation placed under another, for one locked key.
#[derive(Debug, Clone, PartialEq)]
pub struct Ceiling {
    /// The locked key (one of [`LockableKey::ALL`]).
    pub key: String,
    /// The Operation whose value is the ceiling.
    pub ancestor: String,
    /// The ceiling as a person reads it (`field`, `4`, `$5.00`).
    pub shown: String,
    /// The values a child may hold.
    pub bound: Bound,
}

/// The values a child may hold under a [`Ceiling`].
#[derive(Debug, Clone, PartialEq)]
pub enum Bound {
    /// A number no higher than `most`, in micro-dollars when `usd`; a child that sets none is
    /// looser than any ceiling unless it inherits one.
    AtMost {
        /// The highest value.
        most: u64,
        /// Whether `most` is micro-dollars.
        usd: bool,
    },
    /// One of these names, tightest first.
    OneOf(Vec<String>),
    /// Only on.
    On,
}

/// The ceilings that bind an Operation placed under `id`: for each lockable key, the tightest
/// value among `id` and its ancestors that lock it, the nearest on a tie. A key whose holder
/// sets no value sets no ceiling.
pub fn ceilings_below(roster: &Roster, id: &str) -> Vec<Ceiling> {
    let Ok(start) = roster.operation(id) else {
        return Vec::new();
    };
    let holders: Vec<&Operation> = std::iter::once(start)
        .chain(
            roster
                .lineage(id)
                .into_iter()
                .filter_map(|ancestor| roster.operation(ancestor).ok()),
        )
        .collect();
    let mut ceilings = Vec::new();
    for locked_key in LockableKey::ALL {
        let key = word_of(&locked_key);
        let mut kept: Option<(&Operation, Held)> = None;
        for holder in &holders {
            if !holder.locked.iter().any(|locked| locked == &key) {
                continue;
            }
            let Some(held) = Held::of(holder, locked_key) else {
                continue;
            };
            if matches!(held, Held::Limit(None, _) | Held::On(false)) {
                continue;
            }
            if kept.as_ref().is_none_or(|(_, kept)| kept.exceeds(&held)) {
                kept = Some((holder, held));
            }
        }
        if let Some((holder, held)) = kept {
            ceilings.push(Ceiling {
                key,
                ancestor: holder.id.clone(),
                shown: held.show(),
                bound: held.bound(),
            });
        }
    }
    ceilings
}

impl Held {
    /// The values a child may hold under this ceiling.
    fn bound(&self) -> Bound {
        match self {
            Self::Limit(most, unit) => Bound::AtMost {
                most: most.unwrap_or(u64::MAX),
                usd: *unit == Unit::Usd,
            },
            Self::Level(rank, _) => Bound::OneOf(
                ClearanceLevel::ALL
                    .iter()
                    .take(rank + 1)
                    .map(word_of)
                    .collect(),
            ),
            Self::On(_) => Bound::On,
            Self::Web(policy, _, _) => Bound::OneOf(
                [
                    NetworkPolicy::Denied,
                    NetworkPolicy::Limited,
                    NetworkPolicy::Open,
                ]
                .into_iter()
                .filter(|level| level <= policy)
                .map(|level| ai6_diptel::word_of(&level))
                .collect(),
            ),
        }
    }
}

#[cfg(test)]
mod vocabulary_tests {
    use super::*;
    use ai6_diptel::{from_word, word_of};

    #[test]
    fn lockablekey_vocabulary() {
        for (variant, word) in [
            (LockableKey::Clearance, "clearance"),
            (LockableKey::MaxConcurrent, "max_concurrent"),
            (LockableKey::Private, "private"),
            (LockableKey::Web, "web"),
            (LockableKey::RunTokens, "budget.run_tokens"),
            (LockableKey::MissionTokens, "budget.mission_tokens"),
            (LockableKey::MissionCostUsd, "budget.mission_cost_usd"),
            (
                LockableKey::OperationCostUsdPerDay,
                "budget.operation_cost_usd_per_day",
            ),
        ] {
            assert_eq!(word_of(&variant), word);
            assert_eq!(from_word::<LockableKey>(word), Some(variant));
        }
        assert_eq!(from_word::<LockableKey>("unknown-word"), None);
    }
}
