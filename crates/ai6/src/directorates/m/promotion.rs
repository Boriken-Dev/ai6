//! Promotion: when M asks a person to raise an Agent's clearance in an Operation.
//!
//! Autonomy is earned per Operation. When an Agent's record there meets a step's thresholds,
//! M files a green ink request of kind [`CLEARANCE_KIND`] for the next clearance; nothing is
//! raised until a person signs it, and the grant it leads to never exceeds the Operation's
//! clearance. An Operation's [`PromotionPolicy`] sets the thresholds (`[operation.ID.promotion]`):
//! by default `desk` to `field` after 10 Missions done with no blown cover or quarantine in
//! 30 days, and `field` to `00` after 25 done, at most 10 % failed or blown and no incident
//! in 60 days. `missions = 0` turns a step off.

use ai6_diptel::{from_word, word_of};

use crate::directorates::m::roster::ClearanceLevel;
use crate::directorates::registry::agent_records::{AgentOutcome, AgentTally};
use crate::directorates::registry::approvals::{
    ApprovalStatus, ApprovalStore, Decision, EXPIRY_SIGNER,
};
use crate::directorates::registry::clearance::ClearanceGrant;

/// The green ink kind of a promotion request.
pub const CLEARANCE_KIND: &str = "clearance";
pub(crate) const PROMOTION_RUN: &str = "m";

pub(crate) fn promotion_mission(agent: &str) -> String {
    format!("promotion-{agent}")
}

pub(crate) fn promotion_target(agent: &str, clearance: &str, operation: &str) -> String {
    format!("{agent}:{clearance}@{operation}")
}

/// Whether a clearance grant is backed by a person's spent, live promotion approval.
/// A lower needs no approval.
///
/// # Errors
/// The Registry could not read the approval.
pub fn grant_is_backed(
    registry: &dyn ApprovalStore,
    grant: &ClearanceGrant,
    now: f64,
) -> std::io::Result<bool> {
    let Some(id) = &grant.approval else {
        return Ok(true);
    };
    let Some(ApprovalStatus::Decided(approval)) = registry.approval(&grant.operation, id, now)?
    else {
        return Ok(false);
    };
    let request = &approval.request;
    Ok(approval.decision == Decision::Approved
        && approval.revoked.is_none()
        && approval.spent_at.is_some()
        && approval.signer != EXPIRY_SIGNER
        && !approval.signer.starts_with("class:")
        && request.id == *id
        && request.agent == grant.agent
        && request.operation == grant.operation
        && request.run.as_str() == PROMOTION_RUN
        && request.mission.as_str() == promotion_mission(&grant.agent)
        && request.scope.kind == CLEARANCE_KIND
        && request.scope.target
            == promotion_target(&grant.agent, &grant.clearance, &grant.operation))
}
/// Missions done before a `desk` Agent is put up for `field`, by default.
pub const DEFAULT_FIELD_MISSIONS: u64 = 10;
/// Days without a blown cover or quarantine before a `desk` Agent is put up for `field`.
pub const DEFAULT_FIELD_QUIET_DAYS: u64 = 30;
/// Missions done before a `field` Agent is put up for `00`, by default.
pub const DEFAULT_00_MISSIONS: u64 = 25;
/// The highest share of failed or blown Missions for `00`, by default.
pub const DEFAULT_00_MAX_FAILURE_RATE: f64 = 0.1;
/// Days without any incident before a `field` Agent is put up for `00`.
pub const DEFAULT_00_QUIET_DAYS: u64 = 60;

/// What a record must show before M asks for one clearance step.
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq)]
pub struct PromotionStep {
    /// Missions done in the Operation; `0` turns the step off.
    pub missions: u64,
    /// The highest share of failed and blown Missions among those done, failed or blown;
    /// `None` allows any.
    pub max_failure_rate: Option<f64>,
    /// Days that must have passed since the latest of `quiet_on`.
    pub quiet_days: u64,
    /// The outcomes that may not have happened within `quiet_days`.
    pub quiet_on: Vec<AgentOutcome>,
}

impl PromotionStep {
    /// A step after `missions` Missions done, with no failure-rate limit or quiet period.
    pub fn after(missions: u64) -> Self {
        Self {
            missions,
            max_failure_rate: None,
            quiet_days: 0,
            quiet_on: Vec::new(),
        }
    }

    /// Why the record does not meet the step at `now`, or `None` when it does. `counted` is
    /// what the Missions and failure rate are judged on (the current model's Runs);
    /// `incidents` are the tallies the quiet period is judged on (every model's, and the
    /// outcomes that apply in every Operation).
    pub fn shortfall(
        &self,
        counted: &AgentTally,
        incidents: &[&AgentTally],
        now: f64,
    ) -> Option<String> {
        if self.missions == 0 {
            return Some("this step is turned off".to_owned());
        }
        if counted.done < self.missions {
            return Some(format!(
                "{} of {} Missions done",
                counted.done, self.missions
            ));
        }
        if let Some(limit) = self.max_failure_rate
            && counted.failure_rate().is_some_and(|rate| rate > limit)
        {
            return Some(format!("failure rate above {:.0} %", limit * 100.0));
        }
        let since = now - self.quiet_days as f64 * 86_400.0;
        let latest = incidents
            .iter()
            .filter_map(|tally| tally.latest(&self.quiet_on))
            .reduce(f64::max);
        if latest.is_some_and(|at| at > since) {
            return Some(format!("an incident within {} days", self.quiet_days));
        }
        None
    }

    fn describe(&self) -> String {
        let mut parts = vec![format!("{} Missions done", self.missions)];
        if let Some(limit) = self.max_failure_rate {
            parts.push(format!("at most {:.0} % failed or blown", limit * 100.0));
        }
        if self.quiet_days > 0 && !self.quiet_on.is_empty() {
            let names = self
                .quiet_on
                .iter()
                .map(ai6_diptel::word_of)
                .collect::<Vec<_>>()
                .join(", ");
            parts.push(format!("no {names} in {} days", self.quiet_days));
        }
        parts.join(", ")
    }
}

/// When M puts an Agent up for a higher clearance in an Operation.
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq)]
pub struct PromotionPolicy {
    /// `desk` to `field`.
    pub field: PromotionStep,
    /// `field` to `00`.
    pub double_o: PromotionStep,
}

impl Default for PromotionPolicy {
    fn default() -> Self {
        Self {
            field: PromotionStep {
                missions: DEFAULT_FIELD_MISSIONS,
                max_failure_rate: None,
                quiet_days: DEFAULT_FIELD_QUIET_DAYS,
                quiet_on: vec![AgentOutcome::Blown, AgentOutcome::Quarantined],
            },
            double_o: PromotionStep {
                missions: DEFAULT_00_MISSIONS,
                max_failure_rate: Some(DEFAULT_00_MAX_FAILURE_RATE),
                quiet_days: DEFAULT_00_QUIET_DAYS,
                quiet_on: AgentOutcome::ALL
                    .into_iter()
                    .filter(|outcome| outcome.is_incident())
                    .collect(),
            },
        }
    }
}

/// A clearance step an Agent's record has earned.
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Promotion {
    /// The clearance it works at now.
    pub from: String,
    /// The clearance M asks for.
    pub to: String,
    /// How many times over the record meets the step's Mission count; a refused request is
    /// asked again only when this grows.
    pub round: u64,
    /// What the record shows, for the signer.
    pub reason: String,
}

impl PromotionPolicy {
    /// The step from `current` that the record has earned at `now`, if it stays within
    /// `ceiling` (the Operation's clearance); `counted` and `incidents` as for
    /// [`PromotionStep::shortfall`].
    pub fn due(
        &self,
        current: &str,
        ceiling: &str,
        counted: &AgentTally,
        incidents: &[&AgentTally],
        now: f64,
    ) -> Option<Promotion> {
        let (step, to) = match from_word::<ClearanceLevel>(current)? {
            ClearanceLevel::Desk => (&self.field, ClearanceLevel::Field),
            ClearanceLevel::Field => (&self.double_o, ClearanceLevel::DoubleO),
            ClearanceLevel::DoubleO => return None,
        };
        if to > from_word::<ClearanceLevel>(ceiling)?
            || step.shortfall(counted, incidents, now).is_some()
        {
            return None;
        }
        let to = word_of(&to);
        Some(Promotion {
            from: current.to_owned(),
            to: to.clone(),
            round: counted.done / step.missions,
            reason: format!(
                "{} Missions done; meets {current} to {to}: {}",
                counted.done,
                step.describe()
            ),
        })
    }
}

/// Who a promotion is for, as the brief names it.
#[non_exhaustive]
#[derive(Debug, Clone, Copy)]
pub struct PromotionSubject<'a> {
    /// The Agent's codename.
    pub agent: &'a str,
    /// The model that occupies the codename now.
    pub model: Option<&'a str>,
    /// The Operation the clearance is raised in.
    pub operation: &'a str,
    /// The clearance the Operation allows at most.
    pub ceiling: &'a str,
}

/// One threshold of a step set against the record.
struct Row {
    threshold: &'static str,
    required: String,
    record: String,
    met: bool,
}

impl PromotionStep {
    fn rows(&self, counted: &AgentTally, incidents: &[&AgentTally], now: f64) -> Vec<Row> {
        let mut rows = vec![Row {
            threshold: "Missions done",
            required: format!("at least {}", self.missions),
            record: counted.done.to_string(),
            met: counted.done >= self.missions,
        }];
        if let Some(limit) = self.max_failure_rate {
            let rate = counted.failure_rate();
            rows.push(Row {
                threshold: "Failed or blown",
                required: format!("at most {:.0} %", limit * 100.0),
                record: rate.map_or("none ended".to_owned(), |rate| {
                    format!("{:.0} %", rate * 100.0)
                }),
                met: rate.is_none_or(|rate| rate <= limit),
            });
        }
        if self.quiet_days > 0 && !self.quiet_on.is_empty() {
            let latest = incidents
                .iter()
                .filter_map(|tally| tally.latest(&self.quiet_on))
                .reduce(f64::max);
            let names = self
                .quiet_on
                .iter()
                .map(ai6_diptel::word_of)
                .collect::<Vec<_>>()
                .join(", ");
            rows.push(Row {
                threshold: "Quiet days",
                required: format!("none of {names} in {} days", self.quiet_days),
                record: latest.map_or("none on record".to_owned(), |at| {
                    format!("last {:.0} days ago", ((now - at) / 86_400.0).max(0.0))
                }),
                met: latest.is_none_or(|at| at <= now - self.quiet_days as f64 * 86_400.0),
            });
        }
        rows
    }
}

impl PromotionPolicy {
    /// The brief a person decides a promotion from, as Markdown with frontmatter: who is put up
    /// for what, the record against each threshold, what the grant is bounded by, and what
    /// refusing does. `counted` and `incidents` are as for [`PromotionStep::shortfall`].
    pub fn brief(
        &self,
        promotion: &Promotion,
        subject: &PromotionSubject<'_>,
        counted: &AgentTally,
        incidents: &[&AgentTally],
        now: f64,
    ) -> String {
        let step = if promotion.from == "desk" {
            &self.field
        } else {
            &self.double_o
        };
        let PromotionSubject {
            agent,
            model,
            operation,
            ceiling,
        } = *subject;
        let (from, to) = (&promotion.from, &promotion.to);
        let model_line = model.map_or(String::new(), |model| format!("model: {model:?}\n"));
        let model_text = model.map_or(String::new(), |model| format!(" (model `{model}`)"));
        let mut table =
            String::from("| Threshold | Required | Record | Met |\n| --- | --- | --- | --- |\n");
        for row in step.rows(counted, incidents, now) {
            table.push_str(&format!(
                "| {} | {} | {} | {} |\n",
                row.threshold,
                row.required,
                row.record,
                if row.met { "yes" } else { "no" }
            ));
        }
        let next = (promotion.round + 1) * step.missions;
        format!(
            "---\nkind: \"clearance_promotion\"\nagent: {agent:?}\n{model_line}operation: {operation:?}\n\
             from: {from:?}\nto: {to:?}\n---\n\n\
             # Raise {agent} from {from} to {to} in {operation}\n\n\
             M puts up Agent `{agent}`{model_text} because its record in Operation `{operation}` \
             meets every threshold of the step.\n\n\
             ## Record\n\n{table}\n\
             ## What approval grants\n\n\
             Clearance `{to}` for `{agent}` in `{operation}` only, never above the Operation's \
             `{ceiling}`. It belongs to the model that holds the codename now; another model \
             does not inherit it, and a quarantine takes it back at once. A signature is spent \
             once.\n\n\
             ## If you refuse\n\n\
             `{agent}` stays at `{from}` and keeps working. M asks again only when the record \
             reaches {next} Missions done.\n\n\
             ## Links\n\n\
             - [Missions of {operation}](app:/missions?operation_id={operation})\n"
        )
    }
}

/// Outcome names as the schema and a stored record write them.
fn quiet_names(outcomes: &[AgentOutcome]) -> Vec<String> {
    outcomes.iter().map(word_of).collect()
}

/// Writes the keys a record set over `step`. A key left out keeps what `step` already holds.
fn apply_step(
    step: &mut PromotionStep,
    name: &str,
    missions: Option<u64>,
    max_failure_rate: Option<f64>,
    quiet_days: Option<u64>,
    quiet_on: Option<&[String]>,
) -> Result<(), String> {
    if let Some(missions) = missions {
        step.missions = missions;
    }
    if let Some(rate) = max_failure_rate {
        if !(0.0..=1.0).contains(&rate) {
            return Err(format!(
                "promotion {name} max_failure_rate must be between 0 and 1"
            ));
        }
        step.max_failure_rate = Some(rate);
    }
    if let Some(days) = quiet_days {
        step.quiet_days = days;
    }
    if let Some(names) = quiet_on {
        step.quiet_on = names
            .iter()
            .map(|name| {
                from_word::<AgentOutcome>(name)
                    .ok_or_else(|| format!("promotion {name:?} is not an Agent outcome"))
            })
            .collect::<Result<_, _>>()?;
    }
    Ok(())
}

/// The `field` step as written. A key left out stays unset until resolve fills it from the policy.
/// Separate from the 00 step so each schema can name its own default.
#[derive(
    Debug,
    Clone,
    Default,
    guatiao::ToValue,
    guatiao::FromValue,
    guatiao::Schema,
    guatiao_intake::Form,
)]
#[map(deny_unknown_fields)]
struct FieldStep {
    /// Missions an Agent must finish before it is put forward.
    #[schema(title = "Missions done", default = Some(PromotionPolicy::default().field.missions))]
    missions: Option<u64>,
    /// The most of its Missions that may have failed or blown their cover, from 0 to 1.
    #[schema(title = "Highest failure rate", default = PromotionPolicy::default().field.max_failure_rate)]
    max_failure_rate: Option<f64>,
    /// Days it must have gone without any of the outcomes below.
    #[schema(title = "Quiet days", default = Some(PromotionPolicy::default().field.quiet_days))]
    #[form(unit = "days")]
    quiet_days: Option<u64>,
    /// The outcomes that break its quiet days: done, failed, blown, stalled, quarantined,
    /// budget_stop or green_ink_rejected.
    #[schema(
        title = "Outcomes that count against it",
        default = Some(quiet_names(&PromotionPolicy::default().field.quiet_on))
    )]
    quiet_on: Option<Vec<String>>,
}

impl FieldStep {
    fn apply(&self, step: &mut PromotionStep) -> Result<(), String> {
        apply_step(
            step,
            "field",
            self.missions,
            self.max_failure_rate,
            self.quiet_days,
            self.quiet_on.as_deref(),
        )
    }
}

/// The `00` step as written; unset keys keep [`PromotionPolicy::default`]'s 00 step.
#[derive(
    Debug,
    Clone,
    Default,
    guatiao::ToValue,
    guatiao::FromValue,
    guatiao::Schema,
    guatiao_intake::Form,
)]
#[map(deny_unknown_fields)]
struct DoubleOStep {
    /// Missions an Agent must finish before it is put forward.
    #[schema(title = "Missions done", default = Some(PromotionPolicy::default().double_o.missions))]
    missions: Option<u64>,
    /// The most of its Missions that may have failed or blown their cover, from 0 to 1.
    #[schema(title = "Highest failure rate", default = PromotionPolicy::default().double_o.max_failure_rate)]
    max_failure_rate: Option<f64>,
    /// Days it must have gone without any of the outcomes below.
    #[schema(title = "Quiet days", default = Some(PromotionPolicy::default().double_o.quiet_days))]
    #[form(unit = "days")]
    quiet_days: Option<u64>,
    /// The outcomes that break its quiet days: done, failed, blown, stalled, quarantined,
    /// budget_stop or green_ink_rejected.
    #[schema(
        title = "Outcomes that count against it",
        default = Some(quiet_names(&PromotionPolicy::default().double_o.quiet_on))
    )]
    quiet_on: Option<Vec<String>>,
}

impl DoubleOStep {
    fn apply(&self, step: &mut PromotionStep) -> Result<(), String> {
        apply_step(
            step,
            "00",
            self.missions,
            self.max_failure_rate,
            self.quiet_days,
            self.quiet_on.as_deref(),
        )
    }
}

/// The promotion settings as written in configuration (`[operation.ID.promotion]`, with a
/// `field` and a `"00"` table).
#[derive(
    Debug,
    Clone,
    Default,
    guatiao::ToValue,
    guatiao::FromValue,
    guatiao::Schema,
    guatiao_intake::Form,
)]
#[map(deny_unknown_fields)]
pub struct PromotionDefinition {
    /// When a desk Agent is put forward for field clearance.
    #[schema(title = "To field")]
    #[map(default)]
    #[form(form)]
    field: FieldStep,
    /// When a field Agent is put forward for 00 clearance.
    #[schema(title = "To 00")]
    #[map(rename = "00", default)]
    #[form(form)]
    double_o: DoubleOStep,
}

impl PromotionDefinition {
    /// Applies the written values over the defaults.
    ///
    /// # Errors
    ///
    /// Returns a message naming the key for a failure rate outside 0 to 1 or an unknown
    /// outcome in `quiet_on`.
    pub fn resolve(&self) -> Result<PromotionPolicy, String> {
        let mut policy = PromotionPolicy::default();
        self.field.apply(&mut policy.field)?;
        self.double_o.apply(&mut policy.double_o)?;
        Ok(policy)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const DAY: f64 = 86_400.0;

    fn tally(done: u64, failed: u64) -> AgentTally {
        AgentTally {
            done,
            failed,
            ..AgentTally::default()
        }
    }

    #[test]
    fn a_desk_agent_is_put_up_for_field_after_ten_clean_missions() {
        let policy = PromotionPolicy::default();
        let now = 100.0 * DAY;
        let none = AgentTally::default();
        assert_eq!(policy.due("desk", "00", &tally(9, 0), &[&none], now), None);
        let due = policy
            .due("desk", "00", &tally(12, 3), &[&none], now)
            .unwrap();
        assert_eq!(
            (due.from.as_str(), due.to.as_str(), due.round),
            ("desk", "field", 1)
        );
        assert_eq!(
            policy.due("desk", "desk", &tally(12, 0), &[&none], now),
            None,
            "ceiling"
        );

        let mut blown = tally(12, 0);
        blown.blown = 1;
        blown.last.insert(AgentOutcome::Blown, now - 29.0 * DAY);
        assert_eq!(policy.due("desk", "00", &blown, &[&blown], now), None);
        blown.last.insert(AgentOutcome::Blown, now - 31.0 * DAY);
        assert!(policy.due("desk", "00", &blown, &[&blown], now).is_some());

        let mut quarantined = AgentTally::default();
        quarantined
            .last
            .insert(AgentOutcome::Quarantined, now - DAY);
        assert_eq!(
            policy.due("desk", "00", &tally(12, 0), &[&quarantined], now),
            None,
            "a quarantine of every Operation counts"
        );
    }

    #[test]
    fn field_to_00_needs_a_low_failure_rate_and_no_incident() {
        let policy = PromotionPolicy::default();
        let now = 200.0 * DAY;
        let none = AgentTally::default();
        assert!(
            policy
                .due("field", "00", &tally(27, 3), &[&none], now)
                .is_some()
        );
        assert_eq!(
            policy.due("field", "00", &tally(27, 4), &[&none], now),
            None
        );
        assert_eq!(
            policy.due("field", "field", &tally(50, 0), &[&none], now),
            None
        );
        let mut stalled = tally(50, 0);
        stalled.last.insert(AgentOutcome::Stalled, now - 59.0 * DAY);
        assert_eq!(policy.due("field", "00", &stalled, &[&stalled], now), None);
        assert_eq!(policy.due("00", "00", &tally(99, 0), &[&none], now), None);
        assert_eq!(
            policy
                .due("field", "00", &tally(50, 0), &[&none], now)
                .unwrap()
                .round,
            2
        );
    }

    #[test]
    fn steps_are_configurable_and_zero_turns_one_off() {
        let definition: PromotionDefinition = crate::directorates::m::records::from_toml(
            "[field]\nmissions = 0\n[\"00\"]\nmissions = 3\nmax_failure_rate = 0.5\nquiet_on = [\"blown\"]\n",
        )
        .unwrap();
        let policy = definition.resolve().unwrap();
        let none = AgentTally::default();
        assert_eq!(
            policy.due("desk", "00", &tally(100, 0), &[&none], 1.0),
            None
        );
        assert!(
            policy
                .due("field", "00", &tally(3, 3), &[&none], 1.0)
                .is_some()
        );
        for bad in [
            "[field]\nmax_failure_rate = 2.0\n",
            "[field]\nquiet_on = [\"late\"]\n",
        ] {
            let definition: PromotionDefinition =
                crate::directorates::m::records::from_toml(bad).unwrap();
            assert!(definition.resolve().is_err(), "{bad}");
        }
        assert!(
            crate::directorates::m::records::from_toml::<PromotionDefinition>(
                "[desk]\nmissions = 1\n"
            )
            .is_err()
        );
    }

    /// The schema default of `key` in `section`, or null when the schema names none.
    fn schema_default(section: &str, key: &str) -> guatiao::Value {
        let node = crate::settings::schema(section).unwrap_or_else(|| panic!("no {section}"));
        let fields =
            crate::settings::fields(&node).unwrap_or_else(|| panic!("{section} is not a table"));
        let field = fields
            .into_iter()
            .find(|field| field.key() == key)
            .unwrap_or_else(|| panic!("{section} has no {key}"));
        field
            .default()
            .cloned()
            .unwrap_or_else(guatiao::Value::null)
    }

    fn assert_step_defaults(section: &str, step: &PromotionStep) {
        use guatiao::ToValue;

        let missions = step.missions.to_value().unwrap();
        let days = step.quiet_days.to_value().unwrap();
        let rate = step
            .max_failure_rate
            .map(|rate| rate.to_value().unwrap())
            .unwrap_or_else(guatiao::Value::null);
        let quiet = quiet_names(&step.quiet_on).to_value().unwrap();
        assert_eq!(schema_default(section, "missions"), missions, "{section}");
        assert_eq!(schema_default(section, "quiet_days"), days, "{section}");
        assert_eq!(
            schema_default(section, "max_failure_rate"),
            rate,
            "{section}"
        );
        assert_eq!(schema_default(section, "quiet_on"), quiet, "{section}");
    }

    #[test]
    fn the_schema_defaults_are_the_policy_defaults() {
        let policy = PromotionPolicy::default();
        assert_step_defaults("record.operation.promotion.field", &policy.field);
        assert_step_defaults("record.operation.promotion.00", &policy.double_o);
    }

    #[test]
    fn a_record_that_names_one_value_keeps_the_policy_for_the_rest() {
        let definition: PromotionDefinition =
            crate::directorates::m::records::from_toml("[field]\nmissions = 4\n").unwrap();
        let policy = definition.resolve().unwrap();
        let mut expected = PromotionPolicy::default();
        expected.field.missions = 4;
        assert_eq!(policy, expected);
    }
}
