//! Quarantine: when an Agent is stopped everywhere, and what counts as a reason.
//!
//! The Registry keeps the quarantine records and the incidents that lead to them (see
//! [`crate::QuarantineStore::quarantine_agent`]). An Operation's [`QuarantinePolicy`] says how
//! many incidents within what window quarantine an Agent. Every threshold is a setting and
//! `0` turns the matching trigger off. A quarantine lifts by itself once `lift_after` has passed
//! with no new incident (`0` keeps it for an operator or M to release), and an operator or M may
//! release it earlier.

use serde::{Deserialize, Serialize};

/// Default window over which incidents are counted: 24 hours.
pub const DEFAULT_WINDOW_SECS: u64 = 24 * 60 * 60;
/// Default number of stalls or loops within the window that quarantine an Agent.
pub const DEFAULT_STALLS: u32 = 3;
/// Default number of budget hard stops within the window that quarantine an Agent.
pub const DEFAULT_BUDGET_STOPS: u32 = 2;

/// What an incident was.
#[non_exhaustive]
#[derive(
    Debug,
    Clone,
    Copy,
    PartialEq,
    Eq,
    Serialize,
    Deserialize,
    guatiao::ToValue,
    guatiao::FromValue,
    guatiao::Schema,
)]
#[serde(rename_all = "snake_case")]
#[map(rename_all = "snake_case")]
pub enum IncidentKind {
    /// The Watchdog found no activity and stopped the Run.
    Stall,
    /// The Watchdog found repeated output and stopped the Run.
    Loop,
    /// The Agent's commits violated the Operation's cover policy.
    Blown,
    /// A budget limit stopped the Run.
    Budget,
    /// A quarantine was lifted without saying whether the incidents before it still count; the
    /// Operation's `reset_on_lift` setting decides.
    Lifted,
    /// A quarantine was lifted and the incidents before it no longer count.
    LiftedReset,
    /// A quarantine was lifted and the incidents before it still count.
    LiftedKept,
}

impl IncidentKind {
    /// Whether this is the mark of a lift rather than something that happened to an Agent.
    pub fn is_lift(self) -> bool {
        matches!(self, Self::Lifted | Self::LiftedReset | Self::LiftedKept)
    }
}

/// One incident in an Agent's recent history.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Incident {
    /// What happened.
    pub kind: IncidentKind,
    /// When, as Unix seconds.
    pub at: f64,
    /// The Operation it happened in, when it had one.
    pub operation: Option<String>,
    /// The Mission it happened in.
    pub mission: String,
}

impl Incident {
    /// The mark a lift leaves in the Agent's history: `reset` is the lifter's choice (`None`
    /// leaves it to the Operation's `reset_on_lift`), `operation` the lifted record's scope.
    pub fn lift(operation: Option<String>, reset: Option<bool>, at: f64) -> Self {
        Self {
            kind: match reset {
                None => IncidentKind::Lifted,
                Some(true) => IncidentKind::LiftedReset,
                Some(false) => IncidentKind::LiftedKept,
            },
            at,
            operation,
            mission: String::new(),
        }
    }
}

/// How many incidents of each trigger an Agent has in the history the Registry keeps.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct IncidentCounts {
    /// Stalls and loops.
    pub stalls_and_loops: u32,
    /// Budget hard stops.
    pub budget_stops: u32,
    /// Blown covers.
    pub blown: u32,
}

impl IncidentCounts {
    /// The incidents of `operation` (every Operation's when `None`) after the last lift that
    /// reset the count. Unlike [`QuarantinePolicy::reason`] this ignores the window and the
    /// Operation's default: it shows what the Registry holds.
    pub fn of(incidents: &[Incident], operation: Option<&str>) -> Self {
        let scoped = |incident: &&Incident| {
            operation.is_none() || incident.operation.as_deref() == operation
        };
        let reset = incidents
            .iter()
            .filter(scoped)
            .filter(|incident| incident.kind == IncidentKind::LiftedReset)
            .map(|incident| incident.at)
            .fold(f64::MIN, f64::max);
        let mut counts = Self::default();
        for incident in incidents
            .iter()
            .filter(scoped)
            .filter(|incident| incident.at > reset)
        {
            match incident.kind {
                IncidentKind::Stall | IncidentKind::Loop => counts.stalls_and_loops += 1,
                IncidentKind::Budget => counts.budget_stops += 1,
                IncidentKind::Blown => counts.blown += 1,
                _ => {}
            }
        }
        counts
    }
}

/// When an Operation quarantines an Agent.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct QuarantinePolicy {
    /// How far back incidents count, in seconds.
    pub window_secs: u64,
    /// Stalls and loops within the window that quarantine; `0` never does.
    pub stalls: u32,
    /// Budget hard stops within the window that quarantine; `0` never does.
    pub budget_stops: u32,
    /// Whether one blown cover quarantines.
    pub blown: bool,
    /// Whether a Mission whose Agent is quarantined moves to the next qualified Agent for its
    /// role instead of waiting for the quarantine to be lifted.
    pub reroute: bool,
    /// Whether a lift that does not choose drops the incidents before it from the count. Off
    /// (the default) keeps them, so an Agent lifted with a full count trips again at the next
    /// incident; a lift may still choose either way.
    pub reset_on_lift: bool,
    /// How long after its last incident (or the quarantine, if later) an Agent is lifted by the
    /// Station with no one releasing it, in seconds; `0` never lifts by itself.
    pub lift_after_secs: u64,
}

impl Default for QuarantinePolicy {
    fn default() -> Self {
        Self {
            window_secs: DEFAULT_WINDOW_SECS,
            stalls: DEFAULT_STALLS,
            budget_stops: DEFAULT_BUDGET_STOPS,
            blown: true,
            reroute: true,
            reset_on_lift: false,
            lift_after_secs: DEFAULT_WINDOW_SECS,
        }
    }
}

impl QuarantinePolicy {
    /// Whether a quarantine begun at `at` lifts by itself at `now`: the policy lifts, and
    /// `lift_after_secs` has passed since the later of `at` and the Agent's latest incident of
    /// the Operation (lift marks are not incidents).
    pub fn lifts(&self, at: f64, incidents: &[Incident], now: f64) -> bool {
        let last = incidents
            .iter()
            .filter(|incident| !incident.kind.is_lift())
            .map(|incident| incident.at)
            .fold(at, f64::max);
        self.lift_after_secs > 0 && now - last >= self.lift_after_secs as f64
    }

    /// Why the Agent should be quarantined given its incidents, or `None`.
    ///
    /// `incidents` may include old ones; only those within the window before `now` count, and
    /// only those after the last lift that reset the count: a lift that chose `reset`, or one
    /// that did not choose while this policy's `reset_on_lift` is on. Lift marks themselves
    /// never count.
    pub fn reason(&self, incidents: &[Incident], now: f64) -> Option<String> {
        let reset = incidents
            .iter()
            .filter(|incident| match incident.kind {
                IncidentKind::LiftedReset => true,
                IncidentKind::Lifted => self.reset_on_lift,
                _ => false,
            })
            .map(|incident| incident.at)
            .fold(f64::MIN, f64::max);
        let since = now - self.window_secs as f64;
        let recent = || {
            incidents
                .iter()
                .filter(|incident| !incident.kind.is_lift())
                .filter(|incident| incident.at >= since && incident.at > reset)
        };
        let count = |kinds: &[IncidentKind]| {
            recent()
                .filter(|incident| kinds.contains(&incident.kind))
                .count() as u32
        };
        let hours = self.window_secs as f64 / 3600.0;
        if self.blown && count(&[IncidentKind::Blown]) > 0 {
            return Some("a blown cover".to_owned());
        }
        let stalls = count(&[IncidentKind::Stall, IncidentKind::Loop]);
        if self.stalls > 0 && stalls >= self.stalls {
            return Some(format!("{stalls} stalls or loops within {hours:.0} hours"));
        }
        let stops = count(&[IncidentKind::Budget]);
        if self.budget_stops > 0 && stops >= self.budget_stops {
            return Some(format!("{stops} budget hard stops within {hours:.0} hours"));
        }
        None
    }
}

/// The quarantine settings as written in configuration (`[operation.ID.quarantine]`).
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
pub struct QuarantineDefinition {
    /// How far back incidents count.
    #[schema(title = "Counting window", default = Some(DEFAULT_WINDOW_SECS as f64 / 3600.0))]
    #[form(unit = "hours")]
    window_hours: Option<f64>,
    /// Stalls or loops within the window that take an Agent off work; 0 turns this off.
    #[schema(title = "Stalls and loops", default = Some(DEFAULT_STALLS))]
    stalls: Option<u32>,
    /// Budget hard stops within the window that take an Agent off work; 0 turns this off.
    #[schema(title = "Budget stops", default = Some(DEFAULT_BUDGET_STOPS))]
    budget_stops: Option<u32>,
    /// Take an Agent off work for one blown cover.
    #[schema(title = "A blown cover", default = Some(QuarantinePolicy::default().blown))]
    blown: Option<bool>,
    /// Move a Mission whose Agent is quarantined to the next qualified Agent for its role; off
    /// holds it until an operator lifts the quarantine.
    #[schema(title = "Reroute Missions", default = Some(QuarantinePolicy::default().reroute))]
    reroute: Option<bool>,
    /// A lift that does not choose drops the incidents before it from the count; off keeps
    /// them, so a lifted Agent with a full count trips again at its next incident.
    #[schema(title = "Reset the count on lift", default = Some(QuarantinePolicy::default().reset_on_lift))]
    reset_on_lift: Option<bool>,
    /// Lift the quarantine by itself once this long has passed with no new incident; 0 leaves it
    /// to an operator or M. Default: the counting window.
    #[schema(title = "Lift by itself after", default = Some(DEFAULT_WINDOW_SECS as f64 / 3600.0))]
    #[form(unit = "hours")]
    lift_after_hours: Option<f64>,
}

impl QuarantineDefinition {
    /// Applies the written values over the defaults.
    ///
    /// # Errors
    ///
    /// Returns a message naming `window_hours` when it is not a positive number of hours.
    pub fn resolve(&self) -> Result<QuarantinePolicy, String> {
        let mut policy = QuarantinePolicy::default();
        if let Some(hours) = self.window_hours {
            if !hours.is_finite() || hours <= 0.0 {
                return Err("quarantine window_hours must be above zero".to_owned());
            }
            policy.window_secs = (hours * 3600.0).round() as u64;
        }
        policy.stalls = self.stalls.unwrap_or(policy.stalls);
        policy.budget_stops = self.budget_stops.unwrap_or(policy.budget_stops);
        policy.blown = self.blown.unwrap_or(policy.blown);
        policy.reroute = self.reroute.unwrap_or(policy.reroute);
        policy.reset_on_lift = self.reset_on_lift.unwrap_or(policy.reset_on_lift);
        // Unwritten, the quarantine lifts when the counting window has passed.
        policy.lift_after_secs = match self.lift_after_hours {
            Some(hours) if !hours.is_finite() || hours < 0.0 => {
                return Err("quarantine lift_after_hours must be zero or more".to_owned());
            }
            Some(hours) => (hours * 3600.0).round() as u64,
            None => policy.window_secs,
        };
        Ok(policy)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn incident(kind: IncidentKind, at: f64) -> Incident {
        Incident {
            kind,
            at,
            operation: Some("G".to_owned()),
            mission: "m".to_owned(),
        }
    }

    #[test]
    fn a_quarantine_lifts_once_the_window_passes_with_no_new_incident() {
        let policy = QuarantinePolicy::default();
        let day = DEFAULT_WINDOW_SECS as f64;
        let began = 1_000.0;
        assert!(!policy.lifts(began, &[], began + day - 1.0));
        assert!(policy.lifts(began, &[], began + day));
        // An incident after the quarantine began restarts the wait.
        let late = [incident(IncidentKind::Stall, began + 100.0)];
        assert!(!policy.lifts(began, &late, began + day));
        assert!(policy.lifts(began, &late, began + 100.0 + day));
        // A lift mark is not an incident.
        let mark = [Incident::lift(Some("G".to_owned()), None, began + 100.0)];
        assert!(policy.lifts(began, &mark, began + day));
        // 0 never lifts by itself.
        let manual = QuarantinePolicy {
            lift_after_secs: 0,
            ..policy
        };
        assert!(!manual.lifts(began, &[], began + 100.0 * day));
    }

    #[test]
    fn three_stalls_or_loops_in_a_day_quarantine_and_older_ones_do_not_count() {
        let policy = QuarantinePolicy::default();
        let now = 200_000.0;
        let day = DEFAULT_WINDOW_SECS as f64;
        let two = [
            incident(IncidentKind::Stall, now - 10.0),
            incident(IncidentKind::Loop, now - 20.0),
        ];
        assert_eq!(policy.reason(&two, now), None);
        let mut three = two.to_vec();
        three.push(incident(IncidentKind::Stall, now - 30.0));
        assert_eq!(
            policy.reason(&three, now).as_deref(),
            Some("3 stalls or loops within 24 hours")
        );
        three[2].at = now - day - 1.0;
        assert_eq!(policy.reason(&three, now), None);
    }

    #[test]
    fn a_blown_cover_and_repeated_budget_stops_quarantine() {
        let policy = QuarantinePolicy::default();
        let now = 10_000.0;
        assert_eq!(
            policy
                .reason(&[incident(IncidentKind::Blown, now)], now)
                .as_deref(),
            Some("a blown cover")
        );
        let one = [incident(IncidentKind::Budget, now)];
        assert_eq!(policy.reason(&one, now), None);
        let two = [one[0].clone(), incident(IncidentKind::Budget, now - 5.0)];
        assert!(
            policy
                .reason(&two, now)
                .unwrap()
                .contains("budget hard stops")
        );
    }

    #[test]
    fn a_lift_resets_the_count_by_choice_or_by_the_operations_default() {
        let now = 200_000.0;
        let mut history = vec![
            incident(IncidentKind::Stall, now - 30.0),
            incident(IncidentKind::Loop, now - 20.0),
            incident(IncidentKind::Stall, now - 10.0),
        ];
        let keep = QuarantinePolicy::default();
        let reset = QuarantinePolicy {
            reset_on_lift: true,
            ..keep
        };
        assert!(keep.reason(&history, now).is_some());
        let mark = |reset: Option<bool>| Incident::lift(Some("G".to_owned()), reset, now - 5.0);
        // Not choosing follows the Operation's default: strict keeps the incidents.
        history.push(mark(None));
        assert!(keep.reason(&history, now).is_some(), "kept by default");
        assert_eq!(reset.reason(&history, now), None, "reset by the setting");
        // An explicit choice wins over the setting, both ways.
        history[3] = mark(Some(true));
        assert_eq!(keep.reason(&history, now), None);
        history[3] = mark(Some(false));
        assert!(reset.reason(&history, now).is_some());
        // Incidents after a reset count on their own.
        history[3] = mark(Some(true));
        history.push(incident(IncidentKind::Stall, now - 2.0));
        assert_eq!(keep.reason(&history, now), None);
        assert_eq!(IncidentCounts::of(&history, Some("G")).stalls_and_loops, 1);
        assert_eq!(IncidentCounts::of(&history[..3], None).stalls_and_loops, 3);
    }

    #[test]
    fn zero_turns_a_trigger_off_and_the_window_is_a_setting() {
        let off: QuarantineDefinition = crate::directorates::m::records::from_toml(
            "stalls = 0\nbudget_stops = 0\nblown = false\nwindow_hours = 1\n",
        )
        .unwrap();
        let policy = off.resolve().unwrap();
        assert_eq!(policy.window_secs, 3600);
        let now = 100_000.0;
        let many = vec![
            incident(IncidentKind::Stall, now),
            incident(IncidentKind::Stall, now),
            incident(IncidentKind::Stall, now),
            incident(IncidentKind::Budget, now),
            incident(IncidentKind::Budget, now),
            incident(IncidentKind::Blown, now),
        ];
        assert_eq!(policy.reason(&many, now), None);
        assert!(
            crate::directorates::m::records::from_toml::<QuarantineDefinition>("stalls = -1")
                .is_err()
        );
        let bad: QuarantineDefinition =
            crate::directorates::m::records::from_toml("window_hours = 0").unwrap();
        assert!(bad.resolve().unwrap_err().contains("window_hours"));
    }
}
