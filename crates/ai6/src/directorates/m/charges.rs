//! Charges: one standing Run per scope that supervises its area, woken by the area's events.
//!
//! M's charge (`m`) keeps the whole deployment from the Headquarters Station, an Operation's charge
//! (`operation:P`) its Operation from a Station the Operation allows, and a Station's charge
//! (`station:S`) that Station from itself. A charge is not a Mission: it has no brief, placement,
//! run, scorecard credit or board card, and no Sleeper queues it. `[charge.<scope>]` names the
//! Agent that keeps it and paces it ([`ChargeDefinition`]); the Station runs it.

use std::collections::BTreeMap;
use std::fmt;
use std::str::FromStr;
use std::time::Duration;

use guatiao::{FromValue, Schema, ToValue};
use guatiao_intake::Form;

use crate::bounds::{Limit, Seconds, TimeLimit};
use crate::directorates::registry::approvals::OnExpiry;

/// The scope of M's charge.
pub const M_SCOPE: &str = "m";
/// The prefix of an Operation's charge scope.
pub const OPERATION_PREFIX: &str = "operation:";
/// The prefix of a Station's charge scope.
pub const STATION_PREFIX: &str = "station:";
/// The scope of the template charge every Station without its own record is kept by.
pub const EVERY_STATION_SCOPE: &str = "station:*";

/// The area a charge keeps.
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum ChargeScope {
    /// The whole deployment: M's charge, run by the Headquarters Station.
    M,
    /// One Operation, by codename.
    Operation(String),
    /// One Station, by ID.
    Station(String),
    /// The template (`station:*`): the charge of every Station with no record of its own. It
    /// never runs itself; a Station runs it under its own scope.
    EveryStation,
}

impl ChargeScope {
    /// The Operation the scope is, for an Operation's charge.
    pub fn operation(&self) -> Option<&str> {
        match self {
            Self::Operation(operation) => Some(operation),
            _ => None,
        }
    }

    /// The Station the scope is, for a Station's charge.
    pub fn station(&self) -> Option<&str> {
        match self {
            Self::Station(station) => Some(station),
            _ => None,
        }
    }
}

impl fmt::Display for ChargeScope {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::M => formatter.write_str(M_SCOPE),
            Self::Operation(operation) => write!(formatter, "{OPERATION_PREFIX}{operation}"),
            Self::Station(station) => write!(formatter, "{STATION_PREFIX}{station}"),
            Self::EveryStation => formatter.write_str(EVERY_STATION_SCOPE),
        }
    }
}

/// Whether `name` can follow a scope prefix: non-empty, at most 128 bytes, no whitespace, control
/// character or `:`.
pub(crate) fn is_scope_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 128
        && !name
            .chars()
            .any(|c| c.is_whitespace() || c.is_control() || c == ':')
}

impl FromStr for ChargeScope {
    type Err = String;

    /// `m`, `operation:<codename>` or `station:<id>`; a name holds no whitespace, control or `:`.
    fn from_str(text: &str) -> Result<Self, Self::Err> {
        let name = |rest: &str, what: &str| {
            is_scope_name(rest)
                .then(|| rest.to_owned())
                .ok_or_else(|| format!("charge scope {text:?} names no valid {what}"))
        };
        if text == M_SCOPE {
            Ok(Self::M)
        } else if let Some(rest) = text.strip_prefix(OPERATION_PREFIX) {
            name(rest, "Operation").map(Self::Operation)
        } else if text == EVERY_STATION_SCOPE {
            Ok(Self::EveryStation)
        } else if let Some(rest) = text.strip_prefix(STATION_PREFIX) {
            name(rest, "Station").map(Self::Station)
        } else {
            Err(format!(
                "charge scope {text:?} is not m, operation:<codename> or station:<id>"
            ))
        }
    }
}

/// One charge's settings: the keys of a `[charge.<scope>]` table. Every bound can be lifted with
/// `none`.
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Eq, ToValue, FromValue, Schema, Form)]
#[map(deny_unknown_fields)]
pub struct ChargeDefinition {
    /// The Agent that keeps the charge, by codename: its handler, model, effort, route and pool
    /// account run the charge's Run.
    #[schema(title = "Agent")]
    pub agent: String,
    /// Operator standing orders the charge reads at every wake, after the platform's own duties;
    /// they extend its duties, never its tools or area. An edit applies at its next wake.
    #[schema(title = "Standing orders")]
    #[form(widget = "textarea")]
    #[map(default = ChargeDefinition::DEFAULTS.orders)]
    pub orders: String,
    /// Characters the standing orders may run to; `none` lifts the bound.
    #[schema(title = "Longest standing orders")]
    #[map(default = ChargeDefinition::DEFAULTS.orders_chars)]
    pub orders_chars: Limit,
    /// A second, cheap Agent that takes every wake first, in a Run of its own, with read-only tools
    /// over the charge's area and two decisions: it settles the wake, or escalates it to the
    /// charge's own Agent. It never acts. Without one, the charge's Agent takes every wake.
    #[schema(title = "Triage Agent")]
    pub triage: Option<String>,
    /// The catalog loadouts (`[loadout.<id>]`) the charge's own Runs are handed, combined in the
    /// order listed: their environment, and their secrets, leased as a Mission's Run is given them
    /// and renewed while the charge runs. A change of one, or of a secret, opens the charge's
    /// harness again. The tools of a charge are its own, so no server, overlay or sandbox of a
    /// loadout is applied, and no Agent's record names any. The triage Agent gets the environment
    /// alone.
    #[schema(title = "Loadouts", advanced, format = "record:loadouts")]
    #[map(default)]
    pub loadouts: Vec<String>,
    /// For M's or a Station's charge, the Operation its Cables are sent and received in, under
    /// that Operation's Cable grants; without one, no Cable wakes it. An Operation's charge is in
    /// its own Operation, which this may only repeat.
    #[schema(title = "Cables in Operation", advanced)]
    pub operation: Option<String>,
    /// Seconds after its last wake that the charge is woken with nothing else to tell it, while
    /// its area has open work (a Mission that is not over, a Report not yet assessed, a request
    /// waiting); `none` wakes it only on events.
    #[schema(title = "Woken at least every")]
    #[map(default = ChargeDefinition::DEFAULTS.wake_every)]
    pub wake_every: TimeLimit,
    /// As `wake_every`, while its area has no open work; `none` takes no timer turn then. Events
    /// still wake the charge.
    #[schema(title = "Woken at least every, when idle")]
    #[map(default = ChargeDefinition::DEFAULTS.wake_every_idle)]
    pub wake_every_idle: TimeLimit,
    /// Longest seconds between timer wakes while the only open work is the charge's own notices
    /// and nothing they are about changed since its last timer turn: each such turn doubles the
    /// wait, from `wake_every` up to this. A change in what a notice is about, or any other work,
    /// starts again from `wake_every`. `none` keeps the wait at `wake_every`.
    #[schema(title = "Longest wait when nothing changed")]
    #[map(default = ChargeDefinition::DEFAULTS.wake_backoff_max)]
    pub wake_backoff_max: TimeLimit,
    /// Whether a turn that only a person's "run now" woke restarts the timer: with `false`, the next
    /// timer turn falls due as if the person had not asked.
    #[schema(title = "A wake by a person restarts the timer")]
    #[map(default = ChargeDefinition::DEFAULTS.wake_restarts_timer)]
    pub wake_restarts_timer: bool,
    /// Seconds past the due time of its next timer wake that a charge may hold its lease with no
    /// turn started before its Station reports itself degraded naming it, and M's charge is told
    /// (condition `charge-wake-missed`). `none` never flags one. Evidence only: the schedule is
    /// not changed.
    #[schema(title = "Wake missed after")]
    #[map(default = ChargeDefinition::DEFAULTS.wake_missed_after)]
    pub wake_missed_after: TimeLimit,
    /// Turns the charge takes in any hour, each wake one turn; past it, events wait for the hour to
    /// make room.
    #[schema(title = "Turns an hour")]
    #[map(default = ChargeDefinition::DEFAULTS.max_turns_per_hour)]
    pub max_turns_per_hour: Limit,
    /// Turns the triage Agent takes in any hour, each wake one turn; past it, events wait for the
    /// hour to make room. Counted apart from `max_turns_per_hour`, which only the charge's own
    /// Agent's turns count against.
    #[schema(title = "Triage turns an hour")]
    #[map(default = ChargeDefinition::DEFAULTS.triage_turns_per_hour)]
    pub triage_turns_per_hour: Limit,
    /// Seconds one triage turn may run before the Station interrupts it.
    #[schema(title = "Longest triage turn")]
    #[map(default = ChargeDefinition::DEFAULTS.triage_turn_timeout)]
    pub triage_turn_timeout: TimeLimit,
    /// Whether triage may settle a wake that carries anything besides a timer. By default only a
    /// wake of a timer alone can end at triage; every other event (a stuck Mission, a Cable, a
    /// control, a Report to assess) always reaches the charge's own Agent.
    #[schema(title = "Triage may settle any wake")]
    #[map(default = ChargeDefinition::DEFAULTS.triage_settles_events)]
    pub triage_settles_events: bool,
    /// Events one turn is given; the rest wait for the next turn.
    #[schema(title = "Events one turn is given")]
    #[map(default = ChargeDefinition::DEFAULTS.max_events_per_turn)]
    pub max_events_per_turn: Limit,
    /// Events waiting for a turn; past it the oldest are dropped, and the charge's logbook says how
    /// many.
    #[schema(title = "Events waiting")]
    #[map(default = ChargeDefinition::DEFAULTS.max_waiting_events)]
    pub max_waiting_events: Limit,
    /// Seconds one turn may run before the Station interrupts it.
    #[schema(title = "Longest turn")]
    #[map(default = ChargeDefinition::DEFAULTS.turn_timeout)]
    pub turn_timeout: TimeLimit,
    /// Seconds the Station running the charge holds it without renewing before another Station may
    /// take it over.
    #[schema(title = "Held without renewing for", advanced)]
    #[map(default = ChargeDefinition::DEFAULTS.lease)]
    pub lease: Seconds,
    /// For a Station's charge: seconds a Run of that Station may make no progress before the
    /// charge is told it is stalled and may surrender its claim; `none` leaves it to the Run's own
    /// stall judgement.
    #[schema(title = "Run stalled after")]
    #[map(default = ChargeDefinition::DEFAULTS.stall_after)]
    pub stall_after: TimeLimit,
    /// For M's charge: seconds a Source poll may run, or a Source stay unpolled past its interval,
    /// before the charge is told the poll is frozen; `none` never flags one.
    #[schema(title = "Source poll frozen after")]
    #[map(default = ChargeDefinition::DEFAULTS.poll_frozen_after)]
    pub poll_frozen_after: TimeLimit,
    /// For M's charge: seconds a Sleeper's approved order may stand with a window that has not
    /// fired (its last run still in flight, or the scheduler down), counted from when the Station
    /// first saw it so, before the charge is told the standing order stopped firing; `none` never
    /// flags one.
    #[schema(title = "Sleeper unsettled after")]
    #[map(default = ChargeDefinition::DEFAULTS.sleeper_unsettled_after)]
    pub sleeper_unsettled_after: TimeLimit,
    /// Seconds a Mission may stand `working` (or be claimed) with no Run holding it, because its
    /// Run's lease lapsed or ended without settling it, before the charge is told it is stuck;
    /// `none` never flags one.
    #[schema(title = "Run lost after")]
    #[map(default = ChargeDefinition::DEFAULTS.stuck_run_lost_after)]
    pub stuck_run_lost_after: TimeLimit,
    /// Seconds a Mission may stand `verifying`, counted from when the Station first saw it so,
    /// before the charge is told it is stuck; `none` never flags one.
    #[schema(title = "Verifying stuck after")]
    #[map(default = ChargeDefinition::DEFAULTS.stuck_verifying_after)]
    pub stuck_verifying_after: TimeLimit,
    /// Seconds a Mission may wait in the queue before the charge is told it is stuck; `none` never
    /// flags one.
    #[schema(title = "Queued stuck after")]
    #[map(default = ChargeDefinition::DEFAULTS.stuck_queued_after)]
    pub stuck_queued_after: TimeLimit,
    /// Seconds a Mission may stand `blocked` or `held`, counted from when the Station first saw it
    /// (a held Mission, from when its Run ended), before the charge is told it is stuck; `none`
    /// never flags one.
    #[schema(title = "Blocked or held stuck after")]
    #[map(default = ChargeDefinition::DEFAULTS.stuck_blocked_after)]
    pub stuck_blocked_after: TimeLimit,
    /// For M's charge: seconds another charge may stand with its lease lapsed, or its last turn
    /// failed, before M is told it is stuck; `none` never flags one.
    #[schema(title = "Charge stuck after")]
    #[map(default = ChargeDefinition::DEFAULTS.stuck_charge_after)]
    pub stuck_charge_after: TimeLimit,
    /// For an Operation's charge: wakes a decided, unused approval of its Missions may stand
    /// through, after the wake that offered it, before the charge is told it is unconsumed
    /// (condition `approval-unconsumed`); `none` never flags one.
    #[schema(title = "Approval unconsumed after wakes")]
    #[map(default = ChargeDefinition::DEFAULTS.approval_unconsumed_wakes)]
    pub approval_unconsumed_wakes: Limit,
    /// For an Operation's charge: what becomes of a request its Agents file for a person when it
    /// names no `on_expiry` and expires undecided. `park` leaves it expired for a person to
    /// re-arm, `re_ask` files it again with a new deadline, and `enact_recommendation` takes its
    /// recommended option, which for a step that needs green ink the effective policy must accept
    /// (`approvals.enact_on_expiry_for_green_ink`). It is also what becomes of a Report's question
    /// this charge refers to a person: only `enact_recommendation` here lets the charge's own
    /// recommendation settle one that nobody decided.
    #[schema(title = "Default on expiry of a request")]
    #[map(default = ChargeDefinition::DEFAULTS.default_on_expiry)]
    pub default_on_expiry: OnExpiry,
    /// Open Reports a charge is given to assess in one turn, oldest first; it decides each with
    /// `assess_report`, and `no_action` closes a routine one. `none` gives it every open Report.
    #[schema(title = "Reports assessed a turn")]
    #[map(default = ChargeDefinition::DEFAULTS.max_reports_per_turn)]
    pub max_reports_per_turn: Limit,
    /// Stations, and Missions, of those a Report names, that an event tells the present state of
    /// for each Report it lists (a timer's notices to settle, the Reports to assess); the rest
    /// are left out. `none` lifts the bound.
    #[schema(title = "Named per Report")]
    #[map(default = ChargeDefinition::DEFAULTS.max_named_per_report)]
    pub max_named_per_report: Limit,
    /// Turns in a row that end failed, or take no harness, before the Station reports itself
    /// degraded naming the charge; an operator's acknowledgement or a turn that ends well starts
    /// the count again. `0` flags the first, `none` never flags one.
    #[schema(title = "Failed turns before degraded")]
    #[map(default = ChargeDefinition::DEFAULTS.failing_after)]
    pub failing_after: Limit,
    /// Times the charge may redispatch one Mission for another run, as its own decisions: past it
    /// the Mission goes to M's charge, and when M's own count is reached, to a person. A Mission
    /// sent back for a claim its report made and the evidence does not bear out does not go round
    /// for ever. `none` lifts the bound.
    #[schema(title = "Redispatches of one Mission")]
    #[map(default = ChargeDefinition::DEFAULTS.max_redispatches)]
    pub max_redispatches: Limit,
    /// Characters of text one of the charge's acts records in the audit log and on the timeline
    /// (a target, a reason); the rest is cut. `none` records it whole.
    #[schema(title = "Text one act records")]
    #[map(default = ChargeDefinition::DEFAULTS.max_text_chars)]
    pub max_text_chars: Limit,
}

impl ChargeDefinition {
    /// The settings a charge has unless its table says otherwise, its Agent unnamed.
    pub const DEFAULTS: Self = Self {
        agent: String::new(),
        orders: String::new(),
        orders_chars: Limit::at(8_000),
        triage: None,
        loadouts: Vec::new(),
        operation: None,
        wake_every: TimeLimit::secs(3_600),
        wake_every_idle: TimeLimit::UNBOUNDED,
        wake_backoff_max: TimeLimit::secs(21_600),
        wake_restarts_timer: false,
        wake_missed_after: TimeLimit::secs(600),
        max_turns_per_hour: Limit::at(30),
        triage_turns_per_hour: Limit::at(30),
        triage_turn_timeout: TimeLimit::secs(300),
        triage_settles_events: false,
        max_events_per_turn: Limit::at(50),
        max_waiting_events: Limit::at(500),
        turn_timeout: TimeLimit::secs(1_800),
        lease: Seconds::new(60),
        stall_after: TimeLimit::secs(600),
        poll_frozen_after: TimeLimit::secs(600),
        sleeper_unsettled_after: TimeLimit::secs(3_600),
        stuck_run_lost_after: TimeLimit::secs(600),
        stuck_verifying_after: TimeLimit::secs(600),
        stuck_queued_after: TimeLimit::secs(900),
        stuck_blocked_after: TimeLimit::secs(600),
        stuck_charge_after: TimeLimit::secs(600),
        approval_unconsumed_wakes: Limit::at(2),
        default_on_expiry: OnExpiry::ReAsk,
        max_reports_per_turn: Limit::at(10),
        max_named_per_report: Limit::at(10),
        failing_after: Limit::at(3),
        max_redispatches: Limit::at(3),
        max_text_chars: Limit::at(500),
    };

    /// A charge kept by `agent`, every other setting at its default.
    pub fn new(agent: impl Into<String>) -> Self {
        Self {
            agent: agent.into(),
            ..Self::DEFAULTS
        }
    }

    /// Sets how long after its last wake the charge is woken with nothing else to tell it.
    #[must_use]
    pub fn wake_every(mut self, every: TimeLimit) -> Self {
        self.wake_every = every;
        self
    }

    /// Sets the turns it takes in any hour.
    #[must_use]
    pub fn max_turns_per_hour(mut self, turns: Limit) -> Self {
        self.max_turns_per_hour = turns;
        self
    }

    /// Names the Agent that takes every wake first.
    #[must_use]
    pub fn triage(mut self, agent: impl Into<String>) -> Self {
        self.triage = Some(agent.into());
        self
    }

    /// Sets how long its Station holds it without renewing.
    #[must_use]
    pub fn lease(mut self, lease: Duration) -> Self {
        self.lease = Seconds(lease);
        self
    }

    /// The Operation its Cables go in, for a charge of `scope`: an Operation's own, else the one
    /// its table names.
    pub fn cable_operation<'a>(&'a self, scope: &'a ChargeScope) -> Option<&'a str> {
        scope.operation().or(self.operation.as_deref())
    }

    /// Checks what no setting can mean for a charge of `scope`: no Agent, or an Operation's charge
    /// naming another Operation for its Cables.
    ///
    /// # Errors
    ///
    /// Names the setting.
    pub fn validate(&self, scope: &ChargeScope) -> Result<(), String> {
        if self.agent.trim().is_empty() {
            return Err("names no agent".to_owned());
        }
        let written = self.orders.chars().count();
        if !self.orders_chars.allows(written) {
            return Err(format!(
                "has standing orders of {written} characters, past `orders_chars` ({})",
                self.orders_chars.or_max()
            ));
        }
        if self
            .triage
            .as_deref()
            .is_some_and(|agent| agent.trim().is_empty())
        {
            return Err("names a blank triage agent".to_owned());
        }
        if let (Some(own), Some(named)) = (scope.operation(), self.operation.as_deref())
            && own != named
        {
            return Err(format!(
                "is an Operation's charge, so its Cables are in {own:?}, not {named:?}"
            ));
        }
        Ok(())
    }
}

/// A charge on the roster: its scope and its settings.
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Charge {
    /// What it keeps.
    pub scope: ChargeScope,
    /// How it is kept.
    pub settings: ChargeDefinition,
}

impl Charge {
    /// The charge of `scope` with `settings`.
    pub fn new(scope: ChargeScope, settings: ChargeDefinition) -> Self {
        Self { scope, settings }
    }
}

/// The charges of `records`, `[charge.<scope>]` tables as a record holds them, by scope. Each is
/// checked against the roster when the roster is built.
///
/// # Errors
///
/// Names the first scope that is not one, or the first key that is not acceptable.
pub fn charges_from_records(
    records: impl IntoIterator<Item = (String, crate::directorates::m::config::StoredRecord)>,
) -> Result<BTreeMap<String, Charge>, String> {
    let mut charges = BTreeMap::new();
    for (key, definition) in records {
        let scope: ChargeScope = key.parse()?;
        let settings: ChargeDefinition = definition
            .read()
            .map_err(|reason| format!("charge {key:?}: {reason}"))?;
        charges.insert(scope.to_string(), Charge::new(scope, settings));
    }
    Ok(charges)
}

/// The scopes left uncovered when `charges` (their scopes, as `m`, `operation:<codename>`,
/// `station:<id>` or `station:*`) are the ones there are: `m` when it is absent, and each of
/// `known_stations` with neither its own `station:<id>` charge nor the `station:*` template.
/// The write boundary refuses a change that adds one; an Operation's charge stays optional.
pub fn coverage_gaps<C: AsRef<str>, S: AsRef<str>>(
    charges: impl IntoIterator<Item = C>,
    known_stations: impl IntoIterator<Item = S>,
) -> Vec<String> {
    let held: std::collections::BTreeSet<String> = charges
        .into_iter()
        .map(|scope| scope.as_ref().to_owned())
        .collect();
    let mut gaps = Vec::new();
    if !held.contains(M_SCOPE) {
        gaps.push(M_SCOPE.to_owned());
    }
    let templated = held.contains(EVERY_STATION_SCOPE);
    for station in known_stations {
        let scope = format!("{STATION_PREFIX}{}", station.as_ref());
        if !templated && !held.contains(&scope) && !gaps.contains(&scope) {
            gaps.push(scope);
        }
    }
    gaps
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn station_star_is_the_template_and_parses_as_every_station() {
        assert_eq!(
            "station:*".parse::<ChargeScope>(),
            Ok(ChargeScope::EveryStation)
        );
        assert_eq!(ChargeScope::EveryStation.to_string(), "station:*");
        assert_eq!(ChargeScope::EveryStation.station(), None);
        // Only the whole word is the template: another name is a Station's.
        assert_eq!(
            "station:a*".parse::<ChargeScope>(),
            Ok(ChargeScope::Station("a*".to_owned()))
        );
        assert!("station:".parse::<ChargeScope>().is_err());
    }

    #[test]
    fn a_scope_reads_as_it_is_written() {
        for (text, scope) in [
            ("m", ChargeScope::M),
            ("operation:G", ChargeScope::Operation("G".to_owned())),
            ("station:hq-1", ChargeScope::Station("hq-1".to_owned())),
        ] {
            assert_eq!(text.parse::<ChargeScope>(), Ok(scope.clone()));
            assert_eq!(scope.to_string(), text);
        }
        for bad in [
            "",
            "M",
            "operation:",
            "station:a b",
            "operation:a:b",
            "theater:x",
        ] {
            assert!(bad.parse::<ChargeScope>().is_err(), "{bad:?}");
        }
    }

    #[test]
    fn an_operation_charge_keeps_its_cables_in_its_own_operation() {
        let scope = ChargeScope::Operation("G".to_owned());
        let mut settings = ChargeDefinition::new("00");
        assert_eq!(settings.cable_operation(&scope), Some("G"));
        settings.operation = Some("H".to_owned());
        assert!(settings.validate(&scope).is_err());
        let station = ChargeScope::Station("s".to_owned());
        assert!(settings.validate(&station).is_ok());
        assert_eq!(settings.cable_operation(&station), Some("H"));
        assert!(ChargeDefinition::new(" ").validate(&station).is_err());
    }

    #[test]
    fn an_over_long_orders_text_is_refused_naming_the_setting() {
        let scope = ChargeScope::M;
        let mut settings = ChargeDefinition::new("00");
        settings.orders = "x".repeat(8_001);
        let refused = settings.validate(&scope).unwrap_err();
        assert!(refused.contains("orders_chars"), "{refused}");
        settings.orders = "x".repeat(8_000);
        assert!(
            settings.validate(&scope).is_ok(),
            "the default bound is 8000"
        );
    }

    #[test]
    fn orders_chars_of_none_lifts_the_bound_and_a_smaller_one_tightens_it() {
        let scope = ChargeScope::M;
        let mut settings = ChargeDefinition::new("00");
        settings.orders = "x".repeat(50_000);
        assert!(settings.validate(&scope).is_err());
        settings.orders_chars = Limit::UNBOUNDED;
        assert!(settings.validate(&scope).is_ok());
        settings.orders_chars = Limit::at(10);
        assert!(settings.validate(&scope).is_err());
    }

    #[test]
    fn coverage_gaps_name_m_and_each_station_with_no_cover() {
        let gaps = |charges: &[&str], stations: &[&str]| coverage_gaps(charges.iter(), stations);
        assert_eq!(gaps(&["m", "station:a"], &["a"]), Vec::<String>::new());
        assert_eq!(gaps(&["station:a"], &["a"]), ["m"]);
        assert_eq!(gaps(&["m"], &["a", "b"]), ["station:a", "station:b"]);
        assert_eq!(gaps(&["m", "station:*"], &["a", "b"]), Vec::<String>::new());
        assert_eq!(
            gaps(&["m", "operation:G"], &[]),
            Vec::<String>::new(),
            "an Operation's charge is optional"
        );
    }
}
