//! Sleepers: standing orders that queue a brief on a schedule or when a Source reports an event.
//!
//! An Operation lists them under `sleepers.<name>` in the `operations` file. A sleeper fires
//! only after an operator authorizes its exact definition, and it fires once per scheduled
//! window: the brief's key is derived from the window, so any Station that evaluates the
//! same window, before or after a Headquarters failover, submits the same key and the
//! Registry accepts it once. An event Sleeper's key is derived from the event's item and the
//! revision of it the Source saw, so it fires once per event in the same way.

use crate::TimelineDetailKey;
use crate::directorates::registry::brief_state::BriefState;
use std::collections::BTreeMap;
use std::fmt;
use std::fs;
use std::io;

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use super::approvals::{ApprovalStore, decision_pause};
use super::bona_fides::{Origin, Provenance, now_secs};
use super::brief_data::{BriefData, OriginEvent, OriginManual, SleeperOrigin};
use super::limits::SleeperLimits;
use super::mission_ids::{MissionEntry, MissionHandle};
use super::newer::{self, Kind};
use super::store::{
    Brief, FileRegistry, Reentry, hex_digest, invalid_data, safe_component, unix_time,
    validate_station_id,
};
use super::sweeps::{self, SweepDelta};
use super::timeline::{TimelineEvent, record_event_locked};
use crate::directorates::m::config::ConfigProvider;
use crate::directorates::m::roster::Roster;
use crate::directorates::medical::exposure::brief_exposure;
use crate::directorates::q::LoadoutCatalog;
use crate::directorates::q::loadout_check::{LoadoutAsk, check_loadouts};
use crate::directorates::registry::backend::*;

/// The Brief `source` of every brief a sleeper queues.
pub const SLEEPER_BRIEF_SOURCE: &str = "sleeper";

/// A standing order, as written under `sleepers.<name>`.
#[derive(
    Debug,
    Clone,
    PartialEq,
    Eq,
    Serialize,
    Deserialize,
    guatiao::ToValue,
    guatiao::FromValue,
    guatiao::Schema,
    guatiao_intake::Form,
)]
#[serde(deny_unknown_fields)]
#[map(deny_unknown_fields)]
pub struct Sleeper {
    /// When it runs, as five cron fields in UTC: minute, hour, day of month, month, day of week.
    /// Empty for an order that runs on an event (`on`).
    #[serde(default)]
    #[schema(title = "Schedule")]
    #[map(default)]
    #[form(placeholder = "0 6 * * 1")]
    pub schedule: String,
    /// The event that runs it instead of a schedule: `source:PROVIDER:EVENT`, where PROVIDER
    /// is a provider ID or the name of a source of the Operation and EVENT is what the
    /// provider calls the event (`source:github:check_failed`). A Source item that reports
    /// the event fires the Sleeper instead of becoming a Report of its own. Editing it
    /// withdraws the authorization, as editing the schedule does.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schema(title = "Event")]
    #[form(placeholder = "source:github:check_failed")]
    pub on: Option<String>,
    /// What each brief it queues is called.
    #[schema(title = "Brief title")]
    pub title: String,
    /// What each brief asks for.
    #[serde(default)]
    #[schema(title = "Instructions")]
    #[map(default)]
    #[form(widget = "textarea")]
    pub prompt: String,
    /// The Agent that takes it, when it is always the same one.
    #[serde(default)]
    #[schema(title = "Agent", format = "record:agents")]
    pub agent: Option<String>,
    /// The role it asks for, when no one Agent is named.
    #[serde(default)]
    #[schema(title = "Role", format = "record:roles")]
    pub role: Option<String>,
    /// Among briefs waiting, the highest goes first.
    #[serde(default)]
    #[schema(title = "Priority")]
    #[map(default)]
    pub priority: i64,
    /// The Stations its briefs are limited to; empty adds no limit. It can only narrow the
    /// Operation's own list.
    #[serde(default)]
    #[schema(title = "Stations", format = "reported:stations")]
    #[map(default)]
    pub stations: Vec<String>,
    /// One standing Mission for the Sleeper, each window a new run of it, instead of a Mission
    /// per window. A window that comes while an
    /// run is in flight is skipped, unless that run has stalled: the window then supersedes
    /// it. A failed run leaves the order standing.
    #[serde(default, skip_serializing_if = "is_false")]
    #[schema(title = "One standing Mission")]
    #[map(default)]
    pub standing: bool,
    /// Each window's run resumes the last run's Run when its handler can and
    /// that run did not fail, else starts a new one, as it does when the resume is refused.
    /// Needs `standing`.
    #[serde(default, skip_serializing_if = "is_false")]
    #[schema(title = "Resume the last run's Run")]
    #[map(default)]
    pub resume: bool,
    /// The Source whose items each brief lists: those that changed since the last window that
    /// settled `done`, oldest first and bounded by `[registry.limits.sleepers] sweep_items`, with
    /// how many were left out. It is the name of a Source of the Operation, whose items its
    /// Reports hold; a schedule runs it, not an event (`on`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schema(title = "Source to sweep")]
    pub sweep: Option<String>,
    /// The catalog loadouts (`[loadout.<id>]`) each brief asks for, in the order they combine;
    /// empty asks for none. They are checked as a person's assignment to a Mission is: the role
    /// must accept them, the catalog must declare and combine them, and the person who
    /// authorizes the order must be able to read them. A refusal is written on the window that
    /// would have fired, and editing the list withdraws the authorization, as editing the
    /// schedule does.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    #[schema(title = "Loadouts", format = "record:loadouts")]
    #[map(default)]
    pub loadouts: Vec<String>,
}

/// Leaves an unset flag out of a definition, so its fingerprint, and the approval that names
/// it, stay as they were before the flag existed.
fn is_false(value: &bool) -> bool {
    !*value
}

impl Sleeper {
    /// Checks the definition without any Registry; the roster calls this when it loads. The
    /// Registry also checks the prompt's size when the sleeper is authorized.
    ///
    /// # Errors
    ///
    /// Returns a message for a bad cron expression or event, both or neither of them, an empty
    /// title, a `stations` entry that is not a Station ID, or `resume` without `standing`.
    pub fn validate(&self) -> Result<(), String> {
        match (&self.on, self.schedule.trim().is_empty()) {
            (Some(on), true) => {
                EventTrigger::parse(on).map_err(|e| format!("on: {e}"))?;
            }
            (Some(_), false) => return Err("set a schedule or an event (on), not both".to_owned()),
            (None, _) => {
                Cron::parse(&self.schedule).map_err(|e| format!("schedule: {e}"))?;
            }
        }
        if self.title.trim().is_empty() {
            return Err("title must not be empty".to_owned());
        }
        if self.resume && !self.standing {
            return Err("resume needs standing = true".to_owned());
        }
        if let Some(source) = &self.sweep {
            if source.trim().is_empty() {
                return Err("sweep must name a Source".to_owned());
            }
            if self.on.is_some() {
                return Err("sweep needs a schedule, not an event (on)".to_owned());
            }
        }
        if let Some(station) = self
            .stations
            .iter()
            .find(|station| validate_station_id(station).is_err())
        {
            return Err(format!(
                "stations entry {station:?} is not a valid Station ID"
            ));
        }
        if self
            .loadouts
            .iter()
            .any(|loadout| loadout.trim().is_empty())
        {
            return Err("loadouts must not name an empty loadout".to_owned());
        }
        Ok(())
    }

    /// A digest of everything an authorization covers; editing the order changes it.
    pub fn fingerprint(&self) -> String {
        hex_digest(&Sha256::digest(
            serde_json::to_vec(self).unwrap_or_default(),
        ))
    }

    /// What starts it, as written: the event, or the schedule of an order with none.
    pub fn when(&self) -> &str {
        self.on.as_deref().unwrap_or(&self.schedule)
    }

    /// The event this order waits for, when it runs on one.
    pub fn trigger(&self) -> Option<EventTrigger> {
        EventTrigger::parse(self.on.as_deref()?).ok()
    }

    /// The latest scheduled minute (Unix seconds) at or before `now` that may still fire: after
    /// `since` and within `limits.catch_up`; an older window is skipped rather than fired late.
    pub fn due_window(&self, now: i64, since: i64, limits: &SleeperLimits) -> Option<i64> {
        let window = self.latest_window(now, limits)?;
        let age = now - window;
        let within = match limits.catch_up {
            Some(bound) => bound.allows_secs(age as f64),
            None => self
                .window_before(window, limits)
                .is_none_or(|before| age <= window - before),
        };
        (window > since && within).then_some(window)
    }

    /// The latest scheduled minute (Unix seconds) at or before `now`.
    pub fn latest_window(&self, now: i64, limits: &SleeperLimits) -> Option<i64> {
        Cron::parse(&self.schedule)
            .ok()?
            .latest_at_or_before(now, limits.lookback_days)
    }

    /// The first scheduled minute after `now` (Unix seconds); none for an order that waits for an
    /// event, or whose schedule has no minute within `limits.lookback_days` days.
    pub fn next_window(&self, now: i64, limits: &SleeperLimits) -> Option<i64> {
        Cron::parse(&self.schedule)
            .ok()?
            .earliest_after(now, limits.lookback_days)
    }

    /// The scheduled minute before `window`.
    pub fn window_before(&self, window: i64, limits: &SleeperLimits) -> Option<i64> {
        self.latest_window(window - 60, limits)
    }

    /// Why the loadouts this order asks for cannot be given to its Missions, when they cannot:
    /// the check a person's assignment to a Mission gets ([`crate::check_loadouts`]), with the
    /// role and Agent the order names and the exposure its brief carries. `catalog` is the one
    /// of the Station that would run it, `None` when that is not known. `author_may_read` says
    /// whether the person who authors the order may read the loadouts.
    pub fn loadout_problem(
        &self,
        (operation, name): (&str, &str),
        (roster, catalog): (&Roster, Option<&LoadoutCatalog>),
        registry: &dyn RegistryBackend,
        (author_may_read, now): (bool, i64),
    ) -> Option<String> {
        if self.loadouts.is_empty() {
            return None;
        }
        let brief = sleeper_brief(operation, name, self, now);
        let exposed = !brief_exposure(&brief, &registry.limits().runs).is_empty();
        check_loadouts(
            roster,
            catalog,
            registry,
            &LoadoutAsk {
                operation,
                role: self.role.as_deref(),
                agent: self.agent.as_deref(),
                loadouts: &self.loadouts,
                exposed,
                author_may_name: author_may_read,
                now: now as f64,
            },
        )
        .err()
        .map(|refusal| format!("its loadouts are refused: {refusal}"))
    }

    /// [`loadout_problem`](Self::loadout_problem) for a caller that has no Station of its own:
    /// the roster and catalog are those of the one Station the order limits its briefs to,
    /// loaded from `provider`, else the `global` ones when it limits them to none. For several
    /// Stations the catalog is left to the one that claims the brief.
    pub fn loadout_problem_via(
        &self,
        ids: (&str, &str),
        provider: &dyn ConfigProvider,
        global: (&Roster, &LoadoutCatalog),
        registry: &dyn RegistryBackend,
        asked: (bool, i64),
    ) -> Option<String> {
        if self.loadouts.is_empty() {
            return None;
        }
        let held;
        let chosen = match self.stations.as_slice() {
            [] => (global.0, Some(global.1)),
            [one] => match provider.load(one) {
                Ok(loaded) => {
                    held = loaded;
                    (&held.roster, Some(&held.settings.loadouts))
                }
                Err(_) => (global.0, None),
            },
            _ => (global.0, None),
        };
        self.loadout_problem(ids, chosen, registry, asked)
    }

    /// Checks the prompt against `limits`.
    pub(super) fn check_size(&self, limits: &SleeperLimits) -> Result<(), String> {
        if limits.prompt_bytes.allows(self.prompt.len()) {
            Ok(())
        } else {
            Err(format!("prompt is over {} bytes", limits.prompt_bytes))
        }
    }
}

/// The event an order waits for, as `on` spells it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EventTrigger {
    /// A provider ID or the name of a source of the Operation.
    pub source: String,
    /// What the provider calls the event.
    pub event: String,
}

impl EventTrigger {
    /// Reads `source:PROVIDER:EVENT`.
    ///
    /// # Errors
    ///
    /// Returns a message when the text is not three parts, the first of them `source`, with
    /// the other two made of letters, digits, `-`, `_` and `.`.
    pub fn parse(text: &str) -> Result<Self, String> {
        let part_ok = |part: &str| {
            !part.is_empty()
                && part
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'))
        };
        match text.split(':').collect::<Vec<_>>().as_slice() {
            ["source", source, event] if part_ok(source) && part_ok(event) => Ok(Self {
                source: (*source).to_owned(),
                event: (*event).to_owned(),
            }),
            _ => Err(format!("{text:?} is not source:PROVIDER:EVENT")),
        }
    }
}

/// One firing of an event order: the Source item that reported the event.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SleeperEvent {
    /// The source of the Operation that polled it.
    pub instance: String,
    /// What the provider calls the event.
    pub event: String,
    /// The item's ID at the provider.
    pub item: String,
    /// The item's last change as the provider spells it: a new revision of the item is a new
    /// event, and the same one polled again is not.
    pub revision: String,
}

impl SleeperEvent {
    /// The label that stands for this event where a scheduled window's would stand: it names
    /// the brief and its Mission, so the same event offered again finds them.
    pub fn label(&self) -> String {
        let digest = Sha256::digest(
            serde_json::to_vec(&(&self.instance, &self.event, &self.item, &self.revision))
                .unwrap_or_default(),
        );
        format!("event-{}", &hex_digest(&digest)[..16])
    }
}

/// An operator's approval of one exact sleeper definition.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SleeperAuthorization {
    /// The [`Sleeper::fingerprint`] that was approved.
    pub fingerprint: String,
    /// Who approved it.
    pub authorized_by: String,
    /// When, in Unix seconds.
    pub at: i64,
    /// What the Headquarters Station has reckoned of the order's windows; an approval given again
    /// keeps it, and a revoke ends it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mark: Option<SleeperMark>,
    /// An operator stopped the order minting briefs; the definition and this approval stand,
    /// and an approval given again keeps it stopped.
    #[serde(default, skip_serializing_if = "is_false")]
    pub disabled: bool,
    /// An operator's request to run the order now that waits for the running Run to be
    /// superseded; the Headquarters Station fires it when the Run is out of the way and then
    /// clears it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fire_request: Option<FireRequest>,
}

/// An operator's request to run an order now, outside its schedule, that could not fire at
/// once because its standing Mission has a Run in flight and the operator chose to supersede it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FireRequest {
    /// The manual window's label (see [`manual_label`]), which names the brief it queues.
    pub label: String,
    /// Who asked.
    pub by: String,
    /// When, in Unix seconds.
    pub at: i64,
    /// Whether the Run in flight is to be superseded; a request without it waits for the Run
    /// to end.
    pub supersede: bool,
}

/// What the Headquarters Station last reckoned of a Sleeper's windows, so one that passes unfired
/// is on the timeline whichever Station is Headquarters and however long none was.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SleeperMark {
    /// Windows at or before this never fire: the first approval's time, in Unix seconds. An
    /// approval given again for an edited order leaves it, so what the order missed in between
    /// may still fire once.
    pub since: i64,
    /// The latest window reckoned with, in Unix seconds.
    pub window: i64,
    /// Whether that window fired or is already on the timeline as skipped.
    pub settled: bool,
    /// Why that window has not fired so far.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub why: Option<String>,
}

impl SleeperMark {
    /// The mark of an order first reckoned with at `window`, which may fire only after `since`.
    pub fn new(since: i64, window: i64) -> Self {
        Self {
            since,
            window,
            settled: window <= since,
            why: None,
        }
    }
}

/// What offering a window to the Registry did.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Fire {
    /// The window's brief was queued.
    Queued,
    /// The window's brief already exists, queued, running or finished.
    AlreadyFired,
    /// A standing Sleeper's run of an earlier window is still queued, held or running, so
    /// this window has not fired.
    InFlight,
    /// A standing Sleeper's Mission was deleted, so no window of it fires until the Sleeper is
    /// given a new one ([`SleeperStore::renew_standing_mission`]).
    MissionDeleted,
}

/// The new Mission of a standing Sleeper, and the deleted one it takes the place of.
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RenewedMission {
    /// The Mission that was deleted: its record of deletion, its handles and its audit stay.
    pub deleted: MissionHandle,
    /// The Mission the Sleeper's windows are runs of from now on.
    pub successor: MissionHandle,
}

/// A parsed five-field cron expression, evaluated in UTC.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Cron {
    minutes: u64,
    hours: u32,
    days: u32,
    months: u16,
    weekdays: u8,
    any_day: bool,
    any_weekday: bool,
}

/// Why a cron expression was refused.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CronError(String);

impl fmt::Display for CronError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for CronError {}

fn bad(message: impl Into<String>) -> CronError {
    CronError(message.into())
}

fn field(text: &str, min: u32, max: u32, name: &str) -> Result<(u64, bool), CronError> {
    let mut bits = 0_u64;
    let mut star = false;
    for item in text.split(',') {
        let (range, step) = match item.split_once('/') {
            Some((range, step)) => {
                let step: u32 = step
                    .parse()
                    .ok()
                    .filter(|step| *step > 0)
                    .ok_or_else(|| bad(format!("{name}: bad step in {item:?}")))?;
                (range, step)
            }
            None => (item, 1),
        };
        let (low, high) = if range == "*" {
            star = star || step == 1;
            (min, max)
        } else if let Some((low, high)) = range.split_once('-') {
            (number(low, name)?, number(high, name)?)
        } else {
            let value = number(range, name)?;
            (value, if item.contains('/') { max } else { value })
        };
        if low < min || high > max || low > high {
            return Err(bad(format!("{name}: {item:?} is outside {min}-{max}")));
        }
        let mut value = low;
        while value <= high {
            bits |= 1 << value;
            value += step;
        }
    }
    Ok((bits, star))
}

fn number(text: &str, name: &str) -> Result<u32, CronError> {
    text.parse()
        .map_err(|_| bad(format!("{name}: {text:?} is not a number")))
}

impl Cron {
    /// Parses `minute hour day-of-month month day-of-week`. Each field takes `*`, numbers,
    /// `a-b` ranges, `,` lists and `/step`. Day-of-week is 0-7 (0 and 7 are Sunday). When
    /// both day fields are restricted, a day matches if either does.
    ///
    /// # Errors
    ///
    /// Returns [`CronError`] for the wrong field count or a value out of range.
    pub fn parse(expression: &str) -> Result<Self, CronError> {
        let fields: Vec<&str> = expression.split_whitespace().collect();
        let [minute, hour, day, month, weekday] = fields.as_slice() else {
            return Err(bad("expected five fields: minute hour day month weekday"));
        };
        let (minutes, _) = field(minute, 0, 59, "minute")?;
        let (hours, _) = field(hour, 0, 23, "hour")?;
        let (days, any_day) = field(day, 1, 31, "day")?;
        let (months, _) = field(month, 1, 12, "month")?;
        let (mut weekdays, any_weekday) = field(weekday, 0, 7, "weekday")?;
        if weekdays & (1 << 7) != 0 {
            weekdays = (weekdays & !(1 << 7)) | 1;
        }
        Ok(Self {
            minutes,
            hours: hours as u32,
            days: days as u32,
            months: months as u16,
            weekdays: weekdays as u8,
            any_day,
            any_weekday,
        })
    }

    fn day_matches(&self, month: u32, day: u32, weekday: u32) -> bool {
        if self.months & (1 << month) == 0 {
            return false;
        }
        let day_ok = self.days & (1 << day) != 0;
        let weekday_ok = self.weekdays & (1 << weekday) != 0;
        match (self.any_day, self.any_weekday) {
            (false, false) => day_ok || weekday_ok,
            (false, true) => day_ok,
            (true, false) => weekday_ok,
            (true, true) => true,
        }
    }

    /// The latest scheduled minute at or before `now` (Unix seconds), looking back
    /// `lookback_days` days.
    pub fn latest_at_or_before(&self, now: i64, lookback_days: u32) -> Option<i64> {
        let today = now.div_euclid(86_400);
        let minute_now = now.rem_euclid(86_400) / 60;
        for back in 0..=i64::from(lookback_days) {
            let day = today - back;
            let (_, month, date) = civil_from_days(day);
            let weekday = (day + 4).rem_euclid(7) as u32; // 1970-01-01 was a Thursday
            if !self.day_matches(month, date, weekday) {
                continue;
            }
            let last = if back == 0 { minute_now } else { 1439 };
            for minute_of_day in (0..=last).rev() {
                let (hour, minute) = (minute_of_day / 60, minute_of_day % 60);
                if self.hours & (1 << hour) != 0 && self.minutes & (1 << minute) != 0 {
                    return Some(day * 86_400 + minute_of_day * 60);
                }
            }
        }
        None
    }

    /// The first scheduled minute after `now` (Unix seconds), looking ahead `lookahead_days`
    /// days.
    pub fn earliest_after(&self, now: i64, lookahead_days: u32) -> Option<i64> {
        let today = now.div_euclid(86_400);
        let minute_now = now.rem_euclid(86_400) / 60;
        for ahead in 0..=i64::from(lookahead_days) {
            let day = today + ahead;
            let (_, month, date) = civil_from_days(day);
            let weekday = (day + 4).rem_euclid(7) as u32;
            if !self.day_matches(month, date, weekday) {
                continue;
            }
            let first = if ahead == 0 { minute_now + 1 } else { 0 };
            for minute_of_day in first..1440 {
                let (hour, minute) = (minute_of_day / 60, minute_of_day % 60);
                if self.hours & (1 << hour) != 0 && self.minutes & (1 << minute) != 0 {
                    return Some(day * 86_400 + minute_of_day * 60);
                }
            }
        }
        None
    }
}

/// Days since 1970-01-01 to (year, month, day) in the proleptic Gregorian calendar; a day past
/// the years `time` represents (+-9999) stays at the nearest one.
pub(super) fn civil_from_days(days: i64) -> (i64, u32, u32) {
    let julian = days.saturating_add(UNIX_EPOCH_JULIAN_DAY);
    let date = i32::try_from(julian)
        .ok()
        .and_then(|julian| time::Date::from_julian_day(julian).ok())
        .unwrap_or(if days < 0 {
            time::Date::MIN
        } else {
            time::Date::MAX
        });
    (
        i64::from(date.year()),
        u32::from(u8::from(date.month())),
        u32::from(date.day()),
    )
}

/// The Julian day number of 1970-01-01.
const UNIX_EPOCH_JULIAN_DAY: i64 = 2_440_588;

/// `20261025T0300Z` for a window start.
pub fn window_label(window: i64) -> String {
    let (year, month, day) = civil_from_days(window.div_euclid(86_400));
    let minute = window.rem_euclid(86_400) / 60;
    format!(
        "{year:04}{month:02}{day:02}T{:02}{:02}Z",
        minute / 60,
        minute % 60
    )
}

/// `manual-20261025T030012Z`: the label of a window an operator ran by hand at `at`, to the
/// second. It never equals a scheduled window's, so the next scheduled one still fires.
pub fn manual_label(at: i64) -> String {
    let (year, month, day) = civil_from_days(at.div_euclid(86_400));
    let second = at.rem_euclid(86_400);
    format!(
        "manual-{year:04}{month:02}{day:02}T{:02}{:02}{:02}Z",
        second / 3600,
        second % 3600 / 60,
        second % 60
    )
}

/// Builds the brief a sleeper queues for one window.
pub fn sleeper_brief(operation: &str, name: &str, sleeper: &Sleeper, window: i64) -> Brief {
    labelled_brief(
        operation,
        name,
        sleeper,
        &window_label(window),
        Started::Schedule,
        None,
    )
}

/// Builds the brief a sleeper queues for the window or event `label` names. An event's brief
/// names the item and the event, both cut to one line, and quotes none of the item's own words.
fn labelled_brief(
    operation: &str,
    name: &str,
    sleeper: &Sleeper,
    label: &str,
    started: Started<'_>,
    sweep: Option<&SweepDelta>,
) -> Brief {
    let label = label.to_owned();
    let mut origin = SleeperOrigin {
        definition: None,
        event: None,
        manual: None,
        sweep: None,
        name: name.to_owned(),
        operation: operation.to_owned(),
        resume: sleeper.resume,
        standing: sleeper.standing,
        window: label.clone(),
    };
    let mut body = sleeper.prompt.clone();
    if let Started::Manual(by) = started {
        origin.manual = Some(OriginManual { by: by.to_owned() });
    }
    if let Some(delta) = sweep {
        origin.sweep = Some(delta.origin());
        body.push_str("\n\n");
        body.push_str(&delta.text());
    }
    if let Started::Event(event) = started {
        let one_line = |text: &str| -> String {
            text.chars()
                .map(|c| if c.is_control() { ' ' } else { c })
                .collect()
        };
        origin.event = Some(OriginEvent {
            event: event.event.clone(),
            item: event.item.clone(),
            source: event.instance.clone(),
        });
        body.push_str(&format!(
            "\n\nThis run was started by the event {} that source {} reported for {}.",
            one_line(&event.event),
            one_line(&event.instance),
            one_line(&event.item)
        ));
    }
    let id = format!(
        "{}.{}.{label}",
        safe_component(operation),
        safe_component(name)
    );
    let data = BriefData {
        sleeper: Some(origin),
        loadouts: (!sleeper.loadouts.is_empty()).then(|| sleeper.loadouts.clone()),
        ..BriefData::default()
    };
    Brief {
        title: sleeper.title.clone(),
        body,
        id,
        mission_id: None,
        handle: None,
        name: None,
        source: SLEEPER_BRIEF_SOURCE.to_owned(),
        operation: Some(operation.to_owned()),
        agent: sleeper.agent.clone(),
        role: sleeper.role.clone(),
        tags: Vec::new(),
        stations: sleeper.stations.clone(),
        web: None,
        priority: sleeper.priority,
        url: None,
        data,
        created: label,
        version: 1,
        provenance: None,
    }
}

impl FileRegistry {
    fn sleeper_path(&self, operation: &str, name: &str) -> std::path::PathBuf {
        self.root.join("sleepers").join(format!(
            "{}--{}.authorized.json",
            safe_component(operation),
            safe_component(name)
        ))
    }
}

/// Sleeper authorizations and the windows they have fired.
pub trait SleeperStore {
    /// Records an operator's approval of this exact definition, keeping the mark of the approval
    /// it replaces.
    ///
    /// # Errors
    ///
    /// Returns an error for an invalid sleeper or when the Registry cannot be written.
    fn authorize_sleeper(
        &self,
        operation: &str,
        name: &str,
        sleeper: &Sleeper,
        authorized_by: &str,
        at: i64,
    ) -> io::Result<()>;

    /// Returns the stored approval, if any.
    ///
    /// # Errors
    ///
    /// Returns an error when the file exists but cannot be read.
    fn sleeper_authorization(
        &self,
        operation: &str,
        name: &str,
    ) -> io::Result<Option<SleeperAuthorization>>;

    /// Withdraws an approval and its mark; returns whether one existed.
    ///
    /// # Errors
    ///
    /// Returns an error when the Registry cannot be written.
    fn revoke_sleeper(&self, operation: &str, name: &str) -> io::Result<bool>;

    /// Stops (`disabled`) or resumes the order's windows without touching its definition or
    /// approval, and puts it on the timeline; returns whether it has an approval.
    ///
    /// # Errors
    ///
    /// Returns an error when the Registry cannot be read or written.
    fn set_sleeper_disabled(
        &self,
        operation: &str,
        name: &str,
        disabled: bool,
        by: &str,
        at: i64,
    ) -> io::Result<bool>;

    /// Records what the Headquarters Station has reckoned of the order's windows, on its approval;
    /// returns whether it has one.
    ///
    /// # Errors
    ///
    /// Returns an error when the Registry cannot be read or written.
    fn mark_sleeper(&self, operation: &str, name: &str, mark: &SleeperMark) -> io::Result<bool>;

    /// Queues the brief for `window` (see [`sleeper_brief`]) unless it already exists in any
    /// Registry state. Its
    /// [`Provenance`] names the sleeper, its definition's fingerprint and `received_by`, the
    /// Station that fired it.
    ///
    /// # Errors
    ///
    /// Returns an error for an invalid brief or Registry I/O failures.
    fn fire_sleeper(
        &self,
        operation: &str,
        name: &str,
        sleeper: &Sleeper,
        window: i64,
        received_by: &str,
    ) -> io::Result<Fire>;

    /// Queues the brief for `event` as [`fire_sleeper`](Self::fire_sleeper) does for a window:
    /// unless it already exists in any Registry state.
    ///
    /// # Errors
    ///
    /// Returns an error for an invalid brief or Registry I/O failures.
    fn fire_sleeper_event(
        &self,
        operation: &str,
        name: &str,
        sleeper: &Sleeper,
        event: &SleeperEvent,
        received_by: &str,
    ) -> io::Result<Fire>;

    /// Queues the brief of a window an operator runs by hand, named by the first of `window`
    /// (see [`manual_label`]) and run by the second, as [`fire_sleeper`](Self::fire_sleeper) does for a scheduled one: the
    /// order's schedule and its marks are untouched. A standing order's next Run is queued
    /// only when its Mission has none in flight (`Fire::InFlight`). The brief's provenance
    /// names `by`.
    ///
    /// # Errors
    ///
    /// Returns an error for an invalid brief or Registry I/O failures.
    fn fire_sleeper_manual(
        &self,
        operation: &str,
        name: &str,
        sleeper: &Sleeper,
        window: (&str, &str),
        received_by: &str,
    ) -> io::Result<Fire>;

    /// Sets or clears the order's pending request to run now; returns whether it has an
    /// approval.
    ///
    /// # Errors
    ///
    /// Returns an error when the Registry cannot be read or written.
    fn set_sleeper_fire_request(
        &self,
        operation: &str,
        name: &str,
        request: Option<&FireRequest>,
    ) -> io::Result<bool>;

    /// The Mission of the standing order `name`, by the handle it had, when it was deleted; `None`
    /// when it was not, or the order has none yet.
    ///
    /// # Errors
    ///
    /// Returns an error when the Registry cannot be read.
    fn deleted_standing_mission(
        &self,
        operation: &str,
        name: &str,
    ) -> io::Result<Option<MissionHandle>>;

    /// Gives the standing order `name`, whose Mission was deleted, a new one with a handle of its
    /// own, in one step, and puts it on the timeline (`sleeper`, `renewed`) as done `by` at `at`.
    /// The next window that is due is its first run. The deleted Mission's record stays, and so
    /// does the order's approval. `None`, with nothing changed, when its Mission was not deleted.
    ///
    /// # Errors
    ///
    /// Returns an error when the Registry cannot be read or written.
    fn renew_standing_mission(
        &self,
        operation: &str,
        name: &str,
        by: &str,
        at: i64,
    ) -> io::Result<Option<RenewedMission>>;
}

/// Why nothing starts `sleeper`, and it is not authorized, while its standing Mission is a
/// deleted one: a sentence about the order, naming the Mission. `None` for an order that is not
/// standing or whose Mission was not deleted.
///
/// # Errors
///
/// Returns an error when the Registry cannot be read.
pub fn deleted_mission_problem<R: SleeperStore + ?Sized>(
    registry: &R,
    operation: &str,
    name: &str,
    sleeper: &Sleeper,
) -> io::Result<Option<String>> {
    if !sleeper.standing {
        return Ok(None);
    }
    Ok(registry
        .deleted_standing_mission(operation, name)?
        .map(|mission| {
            format!(
                "its standing Mission {} was deleted, and nothing starts it again; renew the \
                 Sleeper to give it a new Mission",
                mission.handle
            )
        }))
}

/// The Missions of `operation` its standing orders in `sleepers` go on running in, each with the
/// order's name: what retention leaves however long ago one settled. An order an operator disabled
/// names none.
///
/// # Errors
///
/// Returns an error when the Registry cannot be read.
pub fn standing_missions<R: BriefStore + SleeperStore + ?Sized>(
    registry: &R,
    operation: &str,
    sleepers: &BTreeMap<String, Sleeper>,
) -> io::Result<BTreeMap<String, String>> {
    let mut missions = BTreeMap::new();
    for (name, _) in sleepers.iter().filter(|(_, sleeper)| sleeper.standing) {
        let disabled = registry
            .sleeper_authorization(operation, name)?
            .is_some_and(|approval| approval.disabled);
        if disabled {
            continue;
        }
        let entry = MissionEntry::standing(operation, name);
        if let Some(mission) = registry.entered_mission_id(&entry)? {
            missions.insert(mission, name.clone());
        }
    }
    Ok(missions)
}

/// The timeline's word of a standing order given a new Mission.
pub(super) fn renewed_event(
    (operation, name): (&str, &str),
    renewed: &RenewedMission,
    by: &str,
    at: i64,
) -> TimelineEvent {
    TimelineEvent::new("sleeper", "renewed", operation, at as f64)
        .actor(by)
        .mission(renewed.successor.mission_id.clone())
        .detail(TimelineDetailKey::Sleeper, name)
        .detail(TimelineDetailKey::Previous, renewed.deleted.handle.clone())
}

/// Where one window of a sleeper enters: its own Mission, or for a standing Sleeper the one
/// Mission all its windows are runs of.
pub(super) fn round_entry(
    operation: &str,
    name: &str,
    sleeper: &Sleeper,
    label: &str,
) -> MissionEntry {
    if sleeper.standing {
        MissionEntry::standing(operation, name)
    } else {
        MissionEntry::sleeper(operation, name, label)
    }
}

/// What asking to run an order now came to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RunNow {
    /// The brief of the manual window with this label was queued.
    Fired(String),
    /// The order's standing Mission has a Run in flight and the request is to supersede it: the
    /// Station that holds the Run ends it and the Headquarters Station fires the manual window
    /// with this label after.
    Requested(String),
    /// Nothing was queued, for this reason in AI6's words.
    Refused(String),
}

/// Reads a standing order's current Mission and the decision holding its route.
pub(crate) fn standing_decision_pause<R: ApprovalStore + BriefStore + ?Sized>(
    registry: &R,
    operation: &str,
    name: &str,
    sleeper: &Sleeper,
    now: f64,
) -> io::Result<Option<String>> {
    if !sleeper.standing {
        return Ok(None);
    }
    match registry.entered_mission_id(&MissionEntry::standing(operation, name))? {
        Some(mission) => decision_pause(registry, operation, &mission, now),
        None => Ok(None),
    }
}

/// Runs the order now, outside its schedule, for `by`, as the operator verbs do: only its current
/// definition, and only when it has an approval of it (an edited or revoked one is refused,
/// naming why). A disabled order may be run by hand. A standing order with a Run in flight is
/// refused, naming its Mission, unless `supersede` asks for that Run to be superseded: that
/// needs the Run claimed by a Station, and leaves a [`FireRequest`] on the approval.
/// With `pause_lane`, an open green ink decision holds the standing Mission's route.
///
/// # Errors
///
/// Returns an error for an invalid brief or Registry I/O failures.
pub fn run_sleeper_now<R: ApprovalStore + BriefStore + SleeperStore + ?Sized>(
    registry: &R,
    (operation, name, sleeper): (&str, &str, &Sleeper),
    (by, at, supersede): (&str, i64, bool),
    received_by: &str,
    pause_lane: bool,
) -> io::Result<RunNow> {
    let Some(approval) = registry.sleeper_authorization(operation, name)? else {
        return Ok(RunNow::Refused(
            "it is not authorized; authorize it first".to_owned(),
        ));
    };
    if approval.fingerprint != sleeper.fingerprint() {
        return Ok(RunNow::Refused(
            "it was edited since it was authorized; authorize it again".to_owned(),
        ));
    }
    if pause_lane
        && let Some(reason) =
            standing_decision_pause(registry, operation, name, sleeper, at as f64)?
    {
        return Ok(RunNow::Refused(reason));
    }
    let label = manual_label(at);
    match registry.fire_sleeper_manual(operation, name, sleeper, (&label, by), received_by)? {
        Fire::Queued | Fire::AlreadyFired => Ok(RunNow::Fired(label)),
        Fire::MissionDeleted => Ok(RunNow::Refused(
            deleted_mission_problem(registry, operation, name, sleeper)?
                .unwrap_or_else(|| "its standing Mission was deleted".to_owned()),
        )),
        Fire::InFlight => {
            let mission = registry.entered_mission_id(&MissionEntry::standing(operation, name))?;
            let state = match &mission {
                Some(id) => registry.filed_brief(id)?.map(|filed| filed.state),
                None => None,
            };
            let running = format!(
                "its standing Mission {} has a Run in flight",
                mission.as_deref().unwrap_or("(unknown)")
            );
            if !supersede {
                return Ok(RunNow::Refused(format!(
                    "{running}; run it now again with supersede to end that Run first"
                )));
            }
            if state != Some(BriefState::Claimed) {
                return Ok(RunNow::Refused(format!(
                    "{running}, but no Station holds it, so it cannot be superseded"
                )));
            }
            if approval.fire_request.is_some() {
                return Ok(RunNow::Refused(format!(
                    "{running}, and an earlier run now is already waiting for it to be superseded"
                )));
            }
            let request = FireRequest {
                label: label.clone(),
                by: by.to_owned(),
                at,
                supersede,
            };
            registry.set_sleeper_fire_request(operation, name, Some(&request))?;
            Ok(RunNow::Requested(label))
        }
    }
}

/// The window a Sleeper's brief was queued for.
pub fn window_of(brief: &Brief) -> Option<&str> {
    brief
        .data
        .sleeper
        .as_ref()
        .map(|origin| origin.window.as_str())
}

/// Queues one window of a sleeper in `registry`, as [`SleeperStore::fire_sleeper`] says.
pub(super) fn fire_round<R: RegistryBackend + ?Sized>(
    registry: &R,
    ids: (&str, &str, &Sleeper),
    window: i64,
    received_by: &str,
) -> io::Result<Fire> {
    fire_labelled(
        registry,
        ids,
        &window_label(window),
        Started::Schedule,
        received_by,
    )
}

/// Queues one event of a sleeper in `registry`, as [`SleeperStore::fire_sleeper_event`] says.
pub(super) fn fire_event_round<R: RegistryBackend + ?Sized>(
    registry: &R,
    ids: (&str, &str, &Sleeper),
    event: &SleeperEvent,
    received_by: &str,
) -> io::Result<Fire> {
    fire_labelled(
        registry,
        ids,
        &event.label(),
        Started::Event(event),
        received_by,
    )
}

/// Queues one window an operator ran by hand in `registry`, as [`SleeperStore::fire_sleeper_manual`]
/// says.
pub(super) fn fire_manual_round<R: RegistryBackend + ?Sized>(
    registry: &R,
    ids: (&str, &str, &Sleeper),
    (label, by): (&str, &str),
    received_by: &str,
) -> io::Result<Fire> {
    fire_labelled(registry, ids, label, Started::Manual(by), received_by)
}

/// What a window was started by, besides its schedule.
#[derive(Clone, Copy)]
pub(super) enum Started<'a> {
    Schedule,
    Event(&'a SleeperEvent),
    Manual(&'a str),
}

/// Gives the standing Mission's queued, unclaimed run the pin `brief` asks for, keeping the run as
/// queued otherwise (its window, its prompt): an edit of the pin reaches a run no Station has
/// claimed yet. A claimed run keeps what it started with.
fn retarget_queued<R: BriefStore + ?Sized>(
    registry: &R,
    brief: &Brief,
    entry: &MissionEntry,
    (name, sleeper, received_by): (&str, &Sleeper, &str),
) -> io::Result<bool> {
    let Some(id) = registry.entered_mission_id(entry)? else {
        return Ok(false);
    };
    let Some(filed) = registry
        .filed_brief(&id)?
        .filter(|filed| filed.state == BriefState::New)
    else {
        return Ok(false);
    };
    let mut queued = filed.brief;
    queued.agent.clone_from(&brief.agent);
    queued.role.clone_from(&brief.role);
    queued.stations.clone_from(&brief.stations);
    queued.priority = brief.priority;
    queued.data.loadouts.clone_from(&brief.data.loadouts);
    if let Some(origin) = queued.data.sleeper.as_mut() {
        origin.definition = Some(sleeper.fingerprint());
    }
    queued.provenance = Some(
        Provenance::new(Origin::Sleeper, &queued, received_by, now_secs())
            .principal(name)
            .reference(sleeper.fingerprint()),
    );
    registry.retarget_queued_brief(&queued, entry)
}

fn fire_labelled<R: RegistryBackend + ?Sized>(
    registry: &R,
    (operation, name, sleeper): (&str, &str, &Sleeper),
    label: &str,
    started: Started<'_>,
    received_by: &str,
) -> io::Result<Fire> {
    // A scheduled or hand-run window of a sweep lists its Source's items since the settled cursor.
    let delta = match (&sleeper.sweep, started) {
        (Some(source), Started::Schedule | Started::Manual(_)) => {
            Some(sweeps::delta(registry, (operation, name), source)?)
        }
        _ => None,
    };
    let brief = fired_brief(
        (operation, name, sleeper),
        label,
        started,
        received_by,
        delta.as_ref(),
    );
    let entry = round_entry(operation, name, sleeper, label);
    let queued = |queued: &Brief| -> io::Result<Fire> {
        confirm_queued(registry, queued)?;
        if let Some(delta) = &delta {
            sweeps::wait_on(registry, (operation, name), (&queued.key(), label), delta)?;
        }
        Ok(Fire::Queued)
    };
    let enter = || match registry.enter_brief(&brief, &entry) {
        Ok(entered) => queued(&entered),
        Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {
            let deleted = sleeper.standing
                && registry
                    .deleted_standing_mission(operation, name)?
                    .is_some();
            Ok(if deleted {
                Fire::MissionDeleted
            } else {
                Fire::AlreadyFired
            })
        }
        Err(error) => Err(error),
    };
    if !sleeper.standing {
        return enter();
    }
    retarget_queued(registry, &brief, &entry, (name, sleeper, received_by))?;
    let this_window = |filed: &Brief| window_of(filed) == Some(label);
    match registry.reenter_brief(&brief, &entry, &|filed| !this_window(filed))? {
        Reentry::Queued(entered) => queued(&entered),
        Reentry::Unchanged(filed) if this_window(&filed.brief) || filed.state.is_over() => {
            Ok(Fire::AlreadyFired)
        }
        Reentry::Unchanged(_) => Ok(Fire::InFlight),
        _ => enter(),
    }
}

/// Reads back a brief just queued and refuses when the Registry files it as finished or not at
/// all: a queue that wrote a revision but left the state behind would otherwise report a window
/// fired that no Station can ever claim.
pub(super) fn confirm_queued<R: BriefStore + ?Sized>(
    registry: &R,
    queued: &Brief,
) -> io::Result<()> {
    match registry.filed_brief(&queued.key())? {
        Some(filed) if filed.state.is_over() => Err(io::Error::other(format!(
            "the brief was queued but is filed {}, so no Station can claim it",
            filed.state
        ))),
        Some(_) => Ok(()),
        None => Err(io::Error::other(
            "the brief was queued but the Registry does not hold it",
        )),
    }
}

/// The brief a sleeper queues for one window, with its provenance.
pub(super) fn fired_brief(
    (operation, name, sleeper): (&str, &str, &Sleeper),
    label: &str,
    started: Started<'_>,
    received_by: &str,
    sweep: Option<&SweepDelta>,
) -> Brief {
    let mut brief = labelled_brief(operation, name, sleeper, label, started, sweep);
    if let Some(origin) = brief.data.sleeper.as_mut() {
        origin.definition = Some(sleeper.fingerprint());
    }
    brief.provenance = Some(
        Provenance::new(Origin::Sleeper, &brief, received_by, now_secs())
            .principal(name)
            .reference(sleeper.fingerprint()),
    );
    brief
}

impl SleeperStore for FileRegistry {
    fn authorize_sleeper(
        &self,
        operation: &str,
        name: &str,
        sleeper: &Sleeper,
        authorized_by: &str,
        at: i64,
    ) -> io::Result<()> {
        sleeper.validate().map_err(invalid_data)?;
        sleeper
            .check_size(&self.current_limits().sleepers)
            .map_err(invalid_data)?;
        let _lock = self.lock()?;
        let replaced = self.sleeper_authorization(operation, name)?;
        let record = SleeperAuthorization {
            fingerprint: sleeper.fingerprint(),
            authorized_by: authorized_by.to_owned(),
            at,
            disabled: replaced.as_ref().is_some_and(|approval| approval.disabled),
            mark: replaced.and_then(|approval| approval.mark),
            fire_request: None,
        };
        let bytes = serde_json::to_vec_pretty(&record).map_err(io::Error::other)?;
        self.write_atomic(&self.sleeper_path(operation, name), &bytes)?;
        let event = TimelineEvent::new("sleeper", "authorized", operation, at as f64)
            .actor(authorized_by)
            .detail(TimelineDetailKey::Sleeper, name);
        // The approval stands either way; its timeline entry is a record, not a condition.
        let _ = record_event_locked(self, &event);
        Ok(())
    }

    fn sleeper_authorization(
        &self,
        operation: &str,
        name: &str,
    ) -> io::Result<Option<SleeperAuthorization>> {
        match fs::read(self.sleeper_path(operation, name)) {
            Ok(bytes) => newer::read(Kind::Sleeper, &format!("{operation}/{name}"), &bytes)
                .map(Some)
                .map_err(|e| invalid_data(e.to_string())),
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
            Err(error) => Err(error),
        }
    }

    fn revoke_sleeper(&self, operation: &str, name: &str) -> io::Result<bool> {
        let _lock = self.lock()?;
        match fs::remove_file(self.sleeper_path(operation, name)) {
            Ok(()) => {
                if let Ok(at) = unix_time() {
                    let event = TimelineEvent::new("sleeper", "revoked", operation, at)
                        .detail(TimelineDetailKey::Sleeper, name);
                    let _ = record_event_locked(self, &event);
                }
                Ok(true)
            }
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(false),
            Err(error) => Err(error),
        }
    }

    fn set_sleeper_disabled(
        &self,
        operation: &str,
        name: &str,
        disabled: bool,
        by: &str,
        at: i64,
    ) -> io::Result<bool> {
        let _lock = self.lock()?;
        let Some(mut approval) = self.sleeper_authorization(operation, name)? else {
            return Ok(false);
        };
        approval.disabled = disabled;
        let bytes = serde_json::to_vec_pretty(&approval).map_err(io::Error::other)?;
        self.write_atomic(&self.sleeper_path(operation, name), &bytes)?;
        let kind = if disabled { "disabled" } else { "enabled" };
        let event = TimelineEvent::new("sleeper", kind, operation, at as f64)
            .actor(by)
            .detail(TimelineDetailKey::Sleeper, name);
        let _ = record_event_locked(self, &event);
        Ok(true)
    }

    fn mark_sleeper(&self, operation: &str, name: &str, mark: &SleeperMark) -> io::Result<bool> {
        let _lock = self.lock()?;
        let Some(mut approval) = self.sleeper_authorization(operation, name)? else {
            return Ok(false);
        };
        approval.mark = Some(mark.clone());
        let bytes = serde_json::to_vec_pretty(&approval).map_err(io::Error::other)?;
        self.write_atomic(&self.sleeper_path(operation, name), &bytes)?;
        Ok(true)
    }

    fn fire_sleeper(
        &self,
        operation: &str,
        name: &str,
        sleeper: &Sleeper,
        window: i64,
        received_by: &str,
    ) -> io::Result<Fire> {
        fire_round(self, (operation, name, sleeper), window, received_by)
    }

    fn fire_sleeper_event(
        &self,
        operation: &str,
        name: &str,
        sleeper: &Sleeper,
        event: &SleeperEvent,
        received_by: &str,
    ) -> io::Result<Fire> {
        fire_event_round(self, (operation, name, sleeper), event, received_by)
    }

    fn fire_sleeper_manual(
        &self,
        operation: &str,
        name: &str,
        sleeper: &Sleeper,
        window: (&str, &str),
        received_by: &str,
    ) -> io::Result<Fire> {
        fire_manual_round(self, (operation, name, sleeper), window, received_by)
    }

    fn deleted_standing_mission(
        &self,
        operation: &str,
        name: &str,
    ) -> io::Result<Option<MissionHandle>> {
        let _lock = self.lock()?;
        self.deleted_entry_locked(&MissionEntry::standing(operation, name))
    }

    fn renew_standing_mission(
        &self,
        operation: &str,
        name: &str,
        by: &str,
        at: i64,
    ) -> io::Result<Option<RenewedMission>> {
        let entry = MissionEntry::standing(operation, name);
        let _lock = self.lock()?;
        let Some(deleted) = self.deleted_entry_locked(&entry)? else {
            return Ok(None);
        };
        let renewed = RenewedMission {
            deleted,
            successor: self.give_locked(&entry)?,
        };
        let _ = record_event_locked(self, &renewed_event((operation, name), &renewed, by, at));
        Ok(Some(renewed))
    }

    fn set_sleeper_fire_request(
        &self,
        operation: &str,
        name: &str,
        request: Option<&FireRequest>,
    ) -> io::Result<bool> {
        let _lock = self.lock()?;
        let Some(mut approval) = self.sleeper_authorization(operation, name)? else {
            return Ok(false);
        };
        approval.fire_request = request.cloned();
        let bytes = serde_json::to_vec_pretty(&approval).map_err(io::Error::other)?;
        self.write_atomic(&self.sleeper_path(operation, name), &bytes)?;
        Ok(true)
    }
}

#[cfg(test)]
pub(super) mod tests {
    #[test]
    fn civil_days_cross_the_century_and_leap_boundaries() {
        use super::civil_from_days;
        assert_eq!(civil_from_days(0), (1970, 1, 1));
        assert_eq!(civil_from_days(-1), (1969, 12, 31));
        assert_eq!(civil_from_days(11_016), (2000, 2, 29));
        assert_eq!(civil_from_days(47_540), (2100, 2, 28));
        assert_eq!(civil_from_days(47_541), (2100, 3, 1));
        assert_eq!(civil_from_days(-25_508), (1900, 3, 1));
        assert_eq!(civil_from_days(i64::MAX).0, 9999);
        assert_eq!(civil_from_days(i64::MIN).0, -9999);
    }

    use super::*;
    use crate::directorates::registry::suite::{Store, backend_tests};

    backend_tests!(
        a_deleted_standing_mission_is_named_and_only_a_renewal_starts_another,
        a_window_fires_once_however_many_stations_evaluate_it,
        approval_covers_one_exact_definition,
        a_standing_sleeper_s_windows_are_runs_of_one_mission,
        a_pin_change_retargets_the_queued_standing_brief_and_the_next_run,
        a_loadout_edit_retargets_the_queued_standing_brief_and_the_next_run,
        an_existing_sleeper_keeps_its_authorisation,
        a_standing_sleeper_whose_mission_failed_or_was_cancelled_mints_again_at_its_next_window,
        a_standing_sleeper_past_the_run_limit_still_requeues_a_lapse,
        a_requeued_standing_run_is_waiting_to_be_claimed_and_a_failed_brief_is_refused,
        a_mark_lives_on_its_approval,
        an_event_fires_once_per_revision_and_a_standing_order_runs_each_in_turn,
        an_order_run_now_is_a_manual_window_that_leaves_the_schedule_alone,
        a_standing_order_run_now_names_its_run_in_flight_and_may_supersede_a_claimed_one,
        a_sweep_brief_lists_items_since_the_settled_cursor,
        a_failed_window_leaves_the_cursor,
        a_sweep_brief_says_how_many_items_the_bound_left_out,
    );

    fn a_deleted_standing_mission_is_named_and_only_a_renewal_starts_another(store: &dyn Store) {
        let registry = store.handle();
        let standing = Sleeper {
            standing: true,
            ..nightly()
        };
        let window = |day: i64| at("2026-10-25") + 3 * 3600 + day * 86_400;
        let fire = |sleeper: &Sleeper, name: &str, day: i64| {
            registry
                .fire_sleeper("G", name, sleeper, window(day), "hq")
                .unwrap()
        };
        let deleted = || registry.deleted_standing_mission("G", "deps").unwrap();
        let renew = || {
            registry
                .renew_standing_mission("G", "deps", "ana", window(2))
                .unwrap()
        };
        assert_eq!(deleted(), None, "it has no Mission yet");
        assert_eq!(renew(), None, "nothing to take the place of");

        registry
            .authorize_sleeper("G", "deps", &standing, "operator", window(0) - 60)
            .unwrap();
        assert_eq!(fire(&standing, "deps", 0), Fire::Queued);
        let first = registry.list_new().unwrap().remove(0).mission_handle();
        assert_eq!(renew(), None, "a Mission that is there is not replaced");
        settle_queued(registry.as_ref(), true);
        registry.delete_mission(&first.mission_id, None).unwrap();

        // A window, a run by hand and the approval given again all leave it deleted.
        assert_eq!(deleted().as_ref(), Some(&first));
        assert_eq!(fire(&standing, "deps", 1), Fire::MissionDeleted);
        let RunNow::Refused(why) = run_sleeper_now(
            registry.as_ref(),
            ("G", "deps", &standing),
            ("ana", window(1) + 60, false),
            "universal-exports",
            true,
        )
        .unwrap() else {
            panic!("a deleted Mission is not run");
        };
        assert!(
            why.contains(&first.handle) && why.contains("was deleted"),
            "{why}"
        );
        registry
            .authorize_sleeper("G", "deps", &standing, "operator", window(1) + 90)
            .unwrap();
        assert_eq!(fire(&standing, "deps", 1), Fire::MissionDeleted);
        assert!(registry.list_new().unwrap().is_empty());

        // A one-shot order has a Mission for each window: a deleted one had fired.
        assert_eq!(fire(&nightly(), "once", 0), Fire::Queued);
        let once = registry.list_new().unwrap().remove(0).key();
        settle_queued(registry.as_ref(), true);
        registry.delete_mission(&once, None).unwrap();
        assert_eq!(fire(&nightly(), "once", 0), Fire::AlreadyFired);
        assert_eq!(
            deleted_mission_problem(registry.as_ref(), "G", "once", &nightly()).unwrap(),
            None
        );

        let renewed = renew().expect("its Mission was deleted");
        assert_eq!(renewed.deleted, first);
        assert_ne!(renewed.successor.mission_id, first.mission_id);
        assert_ne!(renewed.successor.handle, first.handle);
        assert_eq!(renew(), None, "once");
        assert_eq!(deleted(), None);
        assert!(registry.mission_deleted(&first.mission_id).unwrap());
        assert_eq!(
            registry
                .resolve_mission(&first.handle)
                .unwrap()
                .map(|mission| mission.mission_id),
            Some(first.mission_id.clone()),
            "the deleted Mission keeps its handle"
        );
        let told: Vec<_> = registry
            .timeline_events("G")
            .unwrap()
            .into_iter()
            .filter(|event| event.kind == "sleeper" && event.action == "renewed")
            .collect();
        assert_eq!(told.len(), 1);
        assert_eq!(told[0].actor.as_deref(), Some("ana"));
        assert_eq!(
            told[0].mission.as_deref(),
            Some(renewed.successor.mission_id.as_str())
        );
        assert_eq!(told[0].detail[TimelineDetailKey::Previous], first.handle);

        assert_eq!(fire(&standing, "deps", 1), Fire::Queued);
        let queued = registry.list_new().unwrap().remove(0);
        assert_eq!(queued.mission_handle(), renewed.successor);
        settle_queued(registry.as_ref(), true);
        assert_eq!(
            fire(&standing, "deps", 2),
            Fire::Queued,
            "a run of the same"
        );
        assert_eq!(
            registry.list_new().unwrap().remove(0).key(),
            renewed.successor.mission_id
        );
    }

    fn sweep_item(id: &str, updated: &str) -> crate::SourceItem {
        crate::SourceItem {
            id: id.to_owned(),
            title: format!("Title of {id}"),
            body: format!("Body of {id} nobody lists"),
            url: Some(format!("https://example.invalid/{id}")),
            labels: Vec::new(),
            author: None,
            updated: updated.to_owned(),
            code: None,
            code_tag: None,
            event: None,
        }
    }

    fn sweeping() -> Sleeper {
        Sleeper {
            sweep: Some("gh".to_owned()),
            ..nightly()
        }
    }

    /// Files the item as the Source `gh` of Operation `G` polled it.
    fn polled(registry: &dyn RegistryBackend, id: &str, updated: &str) {
        crate::directorates::registry::source_items::offer(
            registry,
            "G",
            "gh",
            &sweep_item(id, updated),
            100.0,
        )
        .unwrap();
    }

    /// Takes the one queued brief and settles it: `done`, or failed.
    fn settle_queued(registry: &dyn RegistryBackend, done: bool) {
        let lease = registry
            .claim_with_lease(
                None,
                "hq",
                crate::DEFAULT_LEASE,
                crate::LeaseMeta::default(),
            )
            .unwrap()
            .unwrap();
        let claimed = registry.read_claimed(lease.key()).unwrap().unwrap();
        let outcome = if done {
            crate::MissionOutcome::bare(true)
        } else {
            crate::MissionOutcome::failed("the sweep did not finish")
        };
        registry
            .finish(&claimed, &outcome, done, None, None)
            .unwrap();
    }

    fn sweep_day(day: i64) -> i64 {
        at("2026-10-25") + 3 * 3600 + day * 86_400
    }

    fn mark(id: &str, updated: &str) -> crate::SweepMark {
        crate::SweepMark {
            updated: updated.to_owned(),
            item: id.to_owned(),
        }
    }

    fn a_sweep_brief_lists_items_since_the_settled_cursor(store: &dyn Store) {
        let registry = store.handle();
        let sleeper = sweeping();
        polled(registry.as_ref(), "o/r#1", "2026-01-01T00:00:00Z");
        polled(registry.as_ref(), "o/r#2", "2026-01-02T00:00:00Z");
        polled(registry.as_ref(), "o/r#3", "2026-01-03T00:00:00Z");
        // An item of another Source is not the sweep's.
        crate::directorates::registry::source_items::offer(
            registry.as_ref(),
            "G",
            "other",
            &sweep_item("x/y#9", "2026-01-09T00:00:00Z"),
            100.0,
        )
        .unwrap();
        let fire = |day: i64| {
            registry
                .fire_sleeper("G", "deps", &sleeper, sweep_day(day), "hq")
                .unwrap()
        };

        assert_eq!(fire(0), Fire::Queued);
        let first = registry.list_new().unwrap().remove(0);
        for id in ["o/r#1", "o/r#2", "o/r#3"] {
            assert!(first.body.contains(id), "{id} is listed: {}", first.body);
        }
        assert!(first.body.contains("Title of o/r#2"), "{}", first.body);
        assert!(
            first.body.contains("https://example.invalid/o/r#2"),
            "{}",
            first.body
        );
        assert!(
            first.body.contains("2026-01-02T00:00:00Z"),
            "{}",
            first.body
        );
        assert!(!first.body.contains("x/y#9"), "another Source's item");
        assert!(!first.body.contains("nobody lists"), "no item body");
        let listed = first.data.sleeper.as_ref().unwrap().sweep.as_ref().unwrap();
        assert_eq!((listed.listed, listed.left_out), (3, 0));
        assert_eq!(
            listed.through,
            Some(mark("o/r#3", "2026-01-03T00:00:00Z")),
            "the last item listed"
        );
        assert_eq!(
            sweeps::sweep_cursor(registry.as_ref(), "G", "deps").unwrap(),
            None,
            "listed is not settled"
        );

        settle_queued(registry.as_ref(), true);
        assert_eq!(
            sweeps::sweep_cursor(registry.as_ref(), "G", "deps").unwrap(),
            Some(mark("o/r#3", "2026-01-03T00:00:00Z")),
            "a window settled done moves the cursor to its last item"
        );

        // One item is new and one changed; the older ones are not listed again.
        polled(registry.as_ref(), "o/r#4", "2026-01-04T00:00:00Z");
        polled(registry.as_ref(), "o/r#1", "2026-01-05T00:00:00Z");
        assert_eq!(fire(1), Fire::Queued);
        let second = registry.list_new().unwrap().remove(0);
        assert!(second.body.contains("o/r#4"), "{}", second.body);
        assert!(second.body.contains("o/r#1\t"), "{}", second.body);
        assert!(!second.body.contains("o/r#2"), "{}", second.body);
        assert!(!second.body.contains("o/r#3"), "{}", second.body);
        let listed = second
            .data
            .sleeper
            .as_ref()
            .unwrap()
            .sweep
            .as_ref()
            .unwrap();
        assert_eq!(listed.listed, 2);
        let positions = |text: &str| (text.find("o/r#4").unwrap(), text.find("o/r#1\t").unwrap());
        let (four, one) = positions(&second.body);
        assert!(four < one, "oldest change first: {}", second.body);
    }

    fn a_failed_window_leaves_the_cursor(store: &dyn Store) {
        let registry = store.handle();
        let sleeper = sweeping();
        polled(registry.as_ref(), "o/r#1", "2026-01-01T00:00:00Z");
        polled(registry.as_ref(), "o/r#2", "2026-01-02T00:00:00Z");
        assert_eq!(
            registry
                .fire_sleeper("G", "deps", &sleeper, sweep_day(0), "hq")
                .unwrap(),
            Fire::Queued
        );
        settle_queued(registry.as_ref(), false);
        assert_eq!(
            sweeps::sweep_cursor(registry.as_ref(), "G", "deps").unwrap(),
            None,
            "a failed window moves nothing"
        );

        polled(registry.as_ref(), "o/r#3", "2026-01-03T00:00:00Z");
        assert_eq!(
            registry
                .fire_sleeper("G", "deps", &sleeper, sweep_day(1), "hq")
                .unwrap(),
            Fire::Queued
        );
        let retry = registry.list_new().unwrap().remove(0);
        for id in ["o/r#1", "o/r#2", "o/r#3"] {
            assert!(
                retry.body.contains(id),
                "{id} is listed again: {}",
                retry.body
            );
        }
        settle_queued(registry.as_ref(), true);
        assert_eq!(
            sweeps::sweep_cursor(registry.as_ref(), "G", "deps").unwrap(),
            Some(mark("o/r#3", "2026-01-03T00:00:00Z"))
        );

        // A window still in flight has moved nothing either.
        polled(registry.as_ref(), "o/r#4", "2026-01-04T00:00:00Z");
        assert_eq!(
            registry
                .fire_sleeper("G", "deps", &sleeper, sweep_day(2), "hq")
                .unwrap(),
            Fire::Queued
        );
        assert_eq!(
            sweeps::sweep_cursor(registry.as_ref(), "G", "deps").unwrap(),
            Some(mark("o/r#3", "2026-01-03T00:00:00Z")),
            "the listed item is not settled until its window is"
        );
    }

    fn a_sweep_brief_says_how_many_items_the_bound_left_out(store: &dyn Store) {
        let registry = store.handle_with(crate::directorates::registry::limits::RegistryLimits {
            sleepers: SleeperLimits {
                sweep_items: crate::bounds::Limit::at(2),
                ..SleeperLimits::default()
            },
            ..Default::default()
        });
        let sleeper = sweeping();
        for (id, day) in [
            ("o/r#1", "01"),
            ("o/r#2", "02"),
            ("o/r#3", "03"),
            ("o/r#4", "04"),
        ] {
            polled(registry.as_ref(), id, &format!("2026-01-{day}T00:00:00Z"));
        }
        assert_eq!(
            registry
                .fire_sleeper("G", "deps", &sleeper, sweep_day(0), "hq")
                .unwrap(),
            Fire::Queued
        );
        let brief = registry.list_new().unwrap().remove(0);
        let listed = brief.data.sleeper.as_ref().unwrap().sweep.as_ref().unwrap();
        assert_eq!((listed.listed, listed.left_out), (2, 2));
        assert!(brief.body.contains("o/r#2"), "{}", brief.body);
        assert!(!brief.body.contains("o/r#3"), "{}", brief.body);
        assert!(
            brief.body.contains("2 more were left out"),
            "{}",
            brief.body
        );
        settle_queued(registry.as_ref(), true);
        assert_eq!(
            sweeps::sweep_cursor(registry.as_ref(), "G", "deps").unwrap(),
            Some(mark("o/r#2", "2026-01-02T00:00:00Z")),
            "the next sweep begins where this one ended"
        );
    }

    #[test]
    fn a_sweep_names_a_source_and_a_schedule() {
        assert!(sweeping().validate().is_ok());
        let blank = Sleeper {
            sweep: Some(" ".to_owned()),
            ..nightly()
        };
        assert!(blank.validate().unwrap_err().contains("sweep"));
        let on_event = Sleeper {
            schedule: String::new(),
            on: Some("source:github:check_failed".to_owned()),
            ..sweeping()
        };
        assert!(on_event.validate().unwrap_err().contains("sweep"));
        assert_ne!(sweeping().fingerprint(), nightly().fingerprint());
    }

    /// 2026-10-25T10:00:00Z
    const NOW: i64 = 1_792_922_400;

    fn an_event_fires_once_per_revision_and_a_standing_order_runs_each_in_turn(store: &dyn Store) {
        let registry = store.handle();
        let order = Sleeper {
            schedule: String::new(),
            on: Some("source:github:check_failed".to_owned()),
            ..nightly()
        };
        let event = |revision: &str| SleeperEvent {
            instance: "gh".to_owned(),
            event: "check_failed".to_owned(),
            item: "o/r#5".to_owned(),
            revision: revision.to_owned(),
        };
        let fire = |sleeper: &Sleeper, revision: &str, by: &str| {
            registry
                .fire_sleeper_event("G", "ci", sleeper, &event(revision), by)
                .unwrap()
        };
        assert_eq!(fire(&order, "r1", "hq"), Fire::Queued);
        assert_eq!(
            fire(&order, "r1", "hq-2"),
            Fire::AlreadyFired,
            "another Station offering the same event"
        );
        assert_eq!(fire(&order, "r2", "hq"), Fire::Queued, "a new revision");
        let queued = registry.list_new().unwrap();
        assert_eq!(queued.len(), 2);
        let first = queued
            .iter()
            .find(|brief| window_of(brief) == Some(event("r1").label().as_str()))
            .expect("the event stands where a window would");
        assert_eq!(first.source, SLEEPER_BRIEF_SOURCE);
        assert_eq!(
            first
                .data
                .sleeper
                .as_ref()
                .and_then(|origin| origin.event.as_ref())
                .map(|event| event.item.as_str()),
            Some("o/r#5")
        );
        assert_eq!(
            first.provenance.as_ref().unwrap().principal.as_deref(),
            Some("ci")
        );

        // A standing order has one Mission, each event a run of it, one at a time.
        let standing = Sleeper {
            standing: true,
            ..order
        };
        assert_eq!(fire(&standing, "s1", "hq"), Fire::Queued);
        assert_eq!(fire(&standing, "s2", "hq"), Fire::InFlight);
        assert_eq!(fire(&standing, "s1", "hq"), Fire::AlreadyFired);
    }

    fn an_order_run_now_is_a_manual_window_that_leaves_the_schedule_alone(store: &dyn Store) {
        let registry = store.handle();
        let order = nightly();
        let now = at("2026-10-25") + 10 * 3600;
        let run = |sleeper: &Sleeper, at: i64, supersede: bool| {
            run_sleeper_now(
                registry.as_ref(),
                ("G", "deps", sleeper),
                ("ana", at, supersede),
                "universal-exports",
                true,
            )
            .unwrap()
        };
        let RunNow::Refused(why) = run(&order, now, false) else {
            panic!("no approval");
        };
        assert!(why.contains("not authorized"), "{why}");

        registry
            .authorize_sleeper("G", "deps", &order, "operator", now - 3600)
            .unwrap();
        let edited = Sleeper {
            title: "Changed".to_owned(),
            ..nightly()
        };
        let RunNow::Refused(why) = run(&edited, now, false) else {
            panic!("an edit withdraws the approval");
        };
        assert!(why.contains("edited"), "{why}");

        assert_eq!(
            run(&order, now, false),
            RunNow::Fired("manual-20261025T100000Z".to_owned())
        );
        let queued = registry.list_new().unwrap();
        assert_eq!(queued.len(), 1);
        assert_eq!(window_of(&queued[0]), Some("manual-20261025T100000Z"));
        assert_eq!(
            queued[0]
                .data
                .sleeper
                .as_ref()
                .and_then(|origin| origin.manual.as_ref())
                .map(|manual| manual.by.as_str()),
            Some("ana")
        );
        // The next scheduled window still fires, as its own Mission.
        let window = at("2026-10-26") + 3 * 3600;
        assert_eq!(
            registry
                .fire_sleeper("G", "deps", &order, window, "hq")
                .unwrap(),
            Fire::Queued
        );
        assert_eq!(registry.list_new().unwrap().len(), 2);
    }

    fn a_standing_order_run_now_names_its_run_in_flight_and_may_supersede_a_claimed_one(
        store: &dyn Store,
    ) {
        let registry = store.handle();
        let standing = Sleeper {
            standing: true,
            ..nightly()
        };
        let now = at("2026-10-25") + 10 * 3600;
        let run = |at: i64, supersede: bool| {
            run_sleeper_now(
                registry.as_ref(),
                ("G", "deps", &standing),
                ("ana", at, supersede),
                "universal-exports",
                true,
            )
            .unwrap()
        };
        registry
            .authorize_sleeper("G", "deps", &standing, "operator", now - 3600)
            .unwrap();
        assert!(matches!(run(now, false), RunNow::Fired(_)));
        let RunNow::Refused(why) = run(now + 60, false) else {
            panic!("a run is queued");
        };
        assert!(
            why.contains("G-deps-1") || why.contains("in flight"),
            "{why}"
        );
        let RunNow::Refused(why) = run(now + 60, true) else {
            panic!("an unclaimed run cannot be superseded");
        };
        assert!(why.contains("no Station holds it"), "{why}");

        let key = registry.list_new().unwrap().remove(0).key();
        registry
            .claim_with_lease(
                Some(&key),
                "hq",
                crate::DEFAULT_LEASE,
                crate::LeaseMeta::default(),
            )
            .unwrap()
            .unwrap();
        assert_eq!(
            run(now + 120, true),
            RunNow::Requested("manual-20261025T100200Z".to_owned())
        );
        let waiting = registry
            .sleeper_authorization("G", "deps")
            .unwrap()
            .unwrap();
        assert_eq!(waiting.fire_request.unwrap().by, "ana");
        let RunNow::Refused(why) = run(now + 180, true) else {
            panic!("one request waits at a time");
        };
        assert!(why.contains("already waiting"), "{why}");
    }

    fn a_mark_lives_on_its_approval(store: &dyn Store) {
        let registry = store.handle();
        let order = nightly();
        let mark = SleeperMark {
            why: Some("not authorized".to_owned()),
            ..SleeperMark::new(100, 200)
        };
        assert!(!registry.mark_sleeper("G", "deps", &mark).unwrap());
        registry
            .authorize_sleeper("G", "deps", &order, "operator", 100)
            .unwrap();
        assert_eq!(
            registry
                .sleeper_authorization("G", "deps")
                .unwrap()
                .unwrap()
                .mark,
            None
        );
        assert!(registry.mark_sleeper("G", "deps", &mark).unwrap());
        registry
            .authorize_sleeper("G", "deps", &order, "operator", 300)
            .unwrap();
        let approval = store
            .handle()
            .sleeper_authorization("G", "deps")
            .unwrap()
            .unwrap();
        assert_eq!((approval.at, approval.mark.as_ref()), (300, Some(&mark)));
        registry.revoke_sleeper("G", "deps").unwrap();
        registry
            .authorize_sleeper("G", "deps", &order, "operator", 400)
            .unwrap();
        assert_eq!(
            registry
                .sleeper_authorization("G", "deps")
                .unwrap()
                .unwrap()
                .mark,
            None,
            "a revoke ends what was owed"
        );
    }

    fn a_standing_sleeper_s_windows_are_runs_of_one_mission(store: &dyn Store) {
        let headquarters = store.handle();
        let takeover = store.handle();
        let standing = Sleeper {
            standing: true,
            ..nightly()
        };
        let window = |day: i64| at("2026-10-25") + 3 * 3600 + day * 86_400;
        let fire = |registry: &dyn RegistryBackend, at: i64| {
            registry
                .fire_sleeper("G", "deps", &standing, at, "hq")
                .unwrap()
        };
        assert_eq!(fire(headquarters.as_ref(), window(0)), Fire::Queued);
        assert_eq!(fire(takeover.as_ref(), window(0)), Fire::AlreadyFired);
        assert_eq!(
            fire(takeover.as_ref(), window(1)),
            Fire::InFlight,
            "the next window comes while the first run is queued"
        );
        let first = headquarters.list_new().unwrap().remove(0);
        assert_eq!(first.shown_handle(), "G-deps-1");
        assert_eq!(window_of(&first), Some(window_label(window(0)).as_str()));
        let key = first.key();

        for attempt in 1..=3 {
            let lease = headquarters
                .claim_with_lease(
                    None,
                    "hq",
                    crate::DEFAULT_LEASE,
                    crate::LeaseMeta::default(),
                )
                .unwrap()
                .unwrap();
            assert_eq!((lease.key(), lease.number()), (key.as_str(), 1));
            let claimed = headquarters.read_claimed(&key).unwrap().unwrap();
            assert_eq!(
                window_of(&claimed),
                Some(window_label(window(i64::from(attempt) - 1)).as_str())
            );
            assert_eq!(claimed.provenance.as_ref().unwrap().origin, Origin::Sleeper);
            assert_eq!(
                fire(takeover.as_ref(), window(i64::from(attempt) - 1)),
                Fire::AlreadyFired
            );
            headquarters
                .finish(
                    &claimed,
                    &crate::MissionOutcome::bare(true),
                    true,
                    None,
                    None,
                )
                .unwrap();
            assert_eq!(
                fire(takeover.as_ref(), window(i64::from(attempt) - 1)),
                Fire::AlreadyFired,
                "a finished window does not fire again"
            );
            if attempt < 3 {
                assert_eq!(
                    fire(takeover.as_ref(), window(i64::from(attempt))),
                    Fire::Queued
                );
                let queued = headquarters.list_new().unwrap();
                assert_eq!(queued.len(), 1);
                assert_eq!(
                    (queued[0].key(), queued[0].shown_handle()),
                    (key.clone(), "G-deps-1".to_owned())
                );
            }
        }
    }

    fn a_pin_change_retargets_the_queued_standing_brief_and_the_next_run(store: &dyn Store) {
        let registry = store.handle();
        let pinned = |agent: &str| Sleeper {
            standing: true,
            agent: Some(agent.to_owned()),
            role: None,
            ..nightly()
        };
        let window = |day: i64| at("2026-10-25") + 3 * 3600 + day * 86_400;
        let fire = |sleeper: &Sleeper, day: i64| {
            registry
                .fire_sleeper("G", "deps", sleeper, window(day), "hq")
                .unwrap()
        };
        assert_eq!(fire(&pinned("007"), 0), Fire::Queued);
        // The pin is edited while the run waits for a Station: the run takes it.
        assert_eq!(fire(&pinned("008"), 1), Fire::InFlight);
        let queued = registry.list_new().unwrap().remove(0);
        assert_eq!(queued.agent.as_deref(), Some("008"));
        assert_eq!(
            window_of(&queued),
            Some(window_label(window(0)).as_str()),
            "it is still the first window's run"
        );
        assert_eq!(
            queued.provenance.as_ref().unwrap().reference.as_deref(),
            Some(pinned("008").fingerprint().as_str())
        );

        // A claimed run keeps its pin; the next run has the new one.
        let lease = registry
            .claim_with_lease(
                None,
                "hq",
                crate::DEFAULT_LEASE,
                crate::LeaseMeta::default(),
            )
            .unwrap()
            .unwrap();
        assert_eq!(fire(&pinned("009"), 1), Fire::InFlight);
        let claimed = registry.read_claimed(lease.key()).unwrap().unwrap();
        assert_eq!(claimed.agent.as_deref(), Some("008"));
        registry
            .finish(
                &claimed,
                &crate::MissionOutcome::bare(true),
                true,
                None,
                None,
            )
            .unwrap();
        assert_eq!(fire(&pinned("009"), 1), Fire::Queued);
        assert_eq!(
            registry.list_new().unwrap()[0].agent.as_deref(),
            Some("009")
        );
    }

    fn a_loadout_edit_retargets_the_queued_standing_brief_and_the_next_run(store: &dyn Store) {
        let registry = store.handle();
        let equipped = |loadouts: &[&str]| Sleeper {
            standing: true,
            agent: Some("007".to_owned()),
            role: None,
            loadouts: loadouts.iter().map(|name| (*name).to_owned()).collect(),
            ..nightly()
        };
        let window = |day: i64| at("2026-10-25") + 3 * 3600 + day * 86_400;
        let fire = |sleeper: &Sleeper, day: i64| {
            registry
                .fire_sleeper("G", "deps", sleeper, window(day), "hq")
                .unwrap()
        };
        assert_eq!(fire(&equipped(&["review-tools"]), 0), Fire::Queued);
        let queued = registry.list_new().unwrap().remove(0);
        assert_eq!(queued.data.loadouts, Some(vec!["review-tools".to_owned()]));
        assert_eq!(queued.data.loadouts_for_mission(), ["review-tools"]);

        // The list is edited while the run waits for a Station: the run takes it.
        assert_eq!(
            fire(&equipped(&["review-tools", "read-only"]), 1),
            Fire::InFlight
        );
        let queued = registry.list_new().unwrap().remove(0);
        assert_eq!(
            queued.data.loadouts,
            Some(vec!["review-tools".to_owned(), "read-only".to_owned()])
        );
        assert_eq!(
            window_of(&queued),
            Some(window_label(window(0)).as_str()),
            "it is still the first window's run"
        );

        // Emptied, the next run asks for none.
        let lease = registry
            .claim_with_lease(
                None,
                "hq",
                crate::DEFAULT_LEASE,
                crate::LeaseMeta::default(),
            )
            .unwrap()
            .unwrap();
        let claimed = registry.read_claimed(lease.key()).unwrap().unwrap();
        registry
            .finish(
                &claimed,
                &crate::MissionOutcome::bare(true),
                true,
                None,
                None,
            )
            .unwrap();
        assert_eq!(fire(&equipped(&[]), 1), Fire::Queued);
        assert_eq!(registry.list_new().unwrap()[0].data.loadouts, None);
    }

    /// What an older build wrote for an order that has none of the flags added since, and the
    /// digest of it that approvals recorded in production name.
    const OLD_RECORD: &str = r#"{"schedule":"0 3 * * *","title":"Update dependencies","prompt":"Update the lockfile.","agent":null,"role":null,"priority":0,"stations":[]}"#;
    const OLD_DIGEST: &str = "d2cd826833a7066fa65abb639aa2eee2af1637cc5c0e902f23f67d9ef6d47974";
    /// The same with every flag an older build wrote.
    const OLD_FLAGGED: &str = r#"{"schedule":"0 3 * * *","title":"Update dependencies","prompt":"Update the lockfile.","agent":"007","role":"intake","priority":2,"stations":["hq"],"standing":true}"#;
    const OLD_FLAGGED_DIGEST: &str =
        "4c17d60889c909de8750f0bde3ddbc2e990c1e85c57b0d07535c06bff0bad3a7";

    fn an_existing_sleeper_keeps_its_authorisation(store: &dyn Store) {
        let registry = store.handle();
        for (record, digest) in [(OLD_RECORD, OLD_DIGEST), (OLD_FLAGGED, OLD_FLAGGED_DIGEST)] {
            let old: Sleeper = serde_json::from_str(record).unwrap();
            assert!(old.loadouts.is_empty());
            assert_eq!(
                old.fingerprint(),
                digest,
                "a Sleeper with no loadouts is fingerprinted as it was before they existed"
            );
            assert_eq!(
                serde_json::to_string(&old).unwrap(),
                record,
                "and is written as it was"
            );
        }
        let old: Sleeper = serde_json::from_str(OLD_RECORD).unwrap();
        registry
            .authorize_sleeper("G", "deps", &old, "operator", 100)
            .unwrap();
        let approval = registry
            .sleeper_authorization("G", "deps")
            .unwrap()
            .unwrap();
        assert_eq!(
            approval.fingerprint, OLD_DIGEST,
            "the approval production holds"
        );

        // That approval still covers the definition: it runs now and its windows fire.
        let now = at("2026-10-25") + 10 * 3600;
        let RunNow::Fired(_) = run_sleeper_now(
            registry.as_ref(),
            ("G", "deps", &old),
            ("ana", now, false),
            "universal-exports",
            true,
        )
        .unwrap() else {
            panic!("the approval of an older build was withdrawn");
        };
        assert_eq!(
            registry
                .fire_sleeper("G", "deps", &old, now / 60 * 60 + 86_400, "hq")
                .unwrap(),
            Fire::Queued
        );

        // Naming a loadout is an edit, as editing the schedule is.
        let equipped = Sleeper {
            loadouts: vec!["review-tools".to_owned()],
            ..old.clone()
        };
        assert_ne!(equipped.fingerprint(), approval.fingerprint);
        let RunNow::Refused(why) = run_sleeper_now(
            registry.as_ref(),
            ("G", "deps", &equipped),
            ("ana", now + 60, false),
            "universal-exports",
            true,
        )
        .unwrap() else {
            panic!("naming a loadout is an edit");
        };
        assert!(why.contains("edited"), "{why}");
    }

    fn a_standing_sleeper_whose_mission_failed_or_was_cancelled_mints_again_at_its_next_window(
        store: &dyn Store,
    ) {
        let registry = store.handle();
        let pinned = |agent: &str| Sleeper {
            standing: true,
            agent: Some(agent.to_owned()),
            role: None,
            ..nightly()
        };
        let window = |day: i64| at("2026-10-25") + 3 * 3600 + day * 86_400;
        let fire = |sleeper: &Sleeper, day: i64| {
            registry
                .fire_sleeper("G", "deps", sleeper, window(day), "hq")
                .unwrap()
        };
        for (day, reason) in [(0, "no Agent could be placed"), (1, "cancelled")] {
            assert_eq!(fire(&pinned("007"), day), Fire::Queued);
            let lease = registry
                .claim_with_lease(
                    None,
                    "hq",
                    crate::DEFAULT_LEASE,
                    crate::LeaseMeta::default(),
                )
                .unwrap()
                .unwrap();
            let claimed = registry.read_claimed(lease.key()).unwrap().unwrap();
            if reason == "cancelled" {
                registry.request_cancel(lease.key(), 1.0).unwrap();
            }
            registry
                .finish(
                    &claimed,
                    &crate::MissionOutcome::failed(reason),
                    false,
                    None,
                    None,
                )
                .unwrap();
            assert_eq!(
                fire(&pinned("007"), day),
                Fire::AlreadyFired,
                "the same window is not run again"
            );
        }
        // The pin is fixed and authorized again: the next window queues the run with it.
        assert_eq!(fire(&pinned("008"), 2), Fire::Queued);
        assert_eq!(
            registry.list_new().unwrap()[0].agent.as_deref(),
            Some("008")
        );
    }

    fn a_requeued_standing_run_is_waiting_to_be_claimed_and_a_failed_brief_is_refused(
        store: &dyn Store,
    ) {
        let registry = store.handle();
        let standing = Sleeper {
            standing: true,
            ..nightly()
        };
        let window = |day: i64| at("2026-10-25") + 3 * 3600 + day * 86_400;
        let fire = |day: i64| {
            registry
                .fire_sleeper("G", "deps", &standing, window(day), "hq")
                .unwrap()
        };
        assert_eq!(fire(0), Fire::Queued);
        let lease = registry
            .claim_with_lease(
                None,
                "hq",
                crate::DEFAULT_LEASE,
                crate::LeaseMeta::default(),
            )
            .unwrap()
            .unwrap();
        let claimed = registry.read_claimed(lease.key()).unwrap().unwrap();
        registry
            .finish(
                &claimed,
                &crate::MissionOutcome::failed("cancelled"),
                false,
                None,
                None,
            )
            .unwrap();
        let refused = confirm_queued(registry.as_ref(), &claimed).unwrap_err();
        assert!(refused.to_string().contains("filed failed"), "{refused}");

        assert_eq!(fire(1), Fire::Queued, "the next window queues it again");
        let filed = registry.filed_brief(lease.key()).unwrap().unwrap();
        assert_eq!(
            filed.state,
            BriefState::New,
            "its state moved with its revision"
        );
        assert!(
            registry
                .list_new()
                .unwrap()
                .iter()
                .any(|brief| brief.key() == lease.key()),
            "a Station can claim it"
        );
        confirm_queued(registry.as_ref(), &claimed).unwrap();
        assert_eq!(fire(2), Fire::InFlight, "unclaimed, the window after waits");
    }

    fn a_standing_sleeper_past_the_run_limit_still_requeues_a_lapse(store: &dyn Store) {
        use crate::directorates::registry::store::LeaseRecovery;
        use crate::directorates::registry::suite::lapse;
        const LIMIT: u32 = 2;
        let registry = store.handle();
        let standing = Sleeper {
            standing: true,
            ..nightly()
        };
        let window = |day: i64| at("2026-10-25") + 3 * 3600 + day * 86_400;
        let fire = |day: i64| {
            registry
                .fire_sleeper("G", "deps", &standing, window(day), "hq")
                .unwrap()
        };
        let claim = || {
            registry
                .claim_with_lease(
                    None,
                    "hq",
                    crate::DEFAULT_LEASE,
                    crate::LeaseMeta::default(),
                )
                .unwrap()
                .expect("the window's attempt is queued")
        };
        for day in 0..=i64::from(LIMIT) {
            assert_eq!(fire(day), Fire::Queued);
            let lease = claim();
            assert_eq!(lease.number(), 1, "window {day}");
            let claimed = registry.read_claimed(lease.key()).unwrap().unwrap();
            registry
                .finish(
                    &claimed,
                    &crate::MissionOutcome::bare(true),
                    true,
                    None,
                    None,
                )
                .unwrap();
        }

        assert_eq!(fire(i64::from(LIMIT) + 1), Fire::Queued);
        let lease = claim();
        let key = lease.key().to_owned();
        let lapsed = lapse(registry.as_ref(), &key, "hq");
        assert_eq!(
            registry.recover(&lapsed, LIMIT, "other").unwrap(),
            Some(LeaseRecovery::Requeued),
            "a window's first lapse, however many windows came before"
        );
        let again = claim();
        assert_eq!((again.key(), again.number()), (key.as_str(), 2));
        let lapsed = lapse(registry.as_ref(), &key, "hq");
        assert_eq!(
            registry.recover(&lapsed, LIMIT, "other").unwrap(),
            Some(LeaseRecovery::Failed),
            "the limit still bounds the lapses of one run"
        );
    }

    #[test]
    fn standing_and_resume_leave_an_existing_approval_standing_unless_set() {
        let plain = nightly();
        let json = serde_json::to_string(&plain).unwrap();
        assert!(
            !json.contains("standing") && !json.contains("resume"),
            "an existing definition fingerprints as it did: {json}"
        );
        let standing = Sleeper {
            standing: true,
            ..nightly()
        };
        assert_ne!(standing.fingerprint(), plain.fingerprint());
        let resume = Sleeper {
            resume: true,
            ..nightly()
        };
        assert!(resume.validate().unwrap_err().contains("standing"));
        let both = Sleeper {
            resume: true,
            ..standing
        };
        assert!(both.validate().is_ok());
        let brief = sleeper_brief("G", "deps", &both, NOW);
        let origin = brief.data.sleeper.as_ref().unwrap();
        assert!(origin.standing);
        assert!(origin.resume);
    }

    fn at(day: &str) -> i64 {
        // Midnight of an ISO date.
        time::Date::parse(day, &time::format_description::well_known::Iso8601::DATE)
            .unwrap()
            .midnight()
            .assume_utc()
            .unix_timestamp()
    }

    fn label(cron: &str, now: i64) -> Option<String> {
        Cron::parse(cron)
            .unwrap()
            .latest_at_or_before(now, 366)
            .map(window_label)
    }

    #[test]
    fn the_calendar_helper_agrees_with_the_fixture_time() {
        assert_eq!(at("2026-10-25") + 10 * 3600, NOW);
        assert_eq!(window_label(NOW), "20261025T1000Z");
    }

    #[test]
    fn daily_and_stepped_schedules_find_their_latest_window() {
        assert_eq!(label("0 3 * * *", NOW).as_deref(), Some("20261025T0300Z"));
        assert_eq!(
            label("0 3 * * *", at("2026-10-25") + 2 * 3600 + 59 * 60).as_deref(),
            Some("20261024T0300Z")
        );
        assert_eq!(
            label("*/15 * * * *", NOW + 14 * 60).as_deref(),
            Some("20261025T1000Z")
        );
        assert_eq!(
            label("*/15 * * * *", NOW + 15 * 60).as_deref(),
            Some("20261025T1015Z")
        );
        assert_eq!(
            label("30 9,17 * * *", NOW).as_deref(),
            Some("20261025T0930Z")
        );
    }

    #[test]
    fn the_next_window_is_the_first_minute_after_now() {
        let limits = SleeperLimits::default();
        let order = nightly();
        let day = at("2026-10-25");
        assert_eq!(
            order.next_window(day + 3 * 3600 - 1, &limits),
            Some(day + 3 * 3600)
        );
        assert_eq!(
            order.next_window(day + 3 * 3600, &limits),
            Some(day + 86_400 + 3 * 3600),
            "a window that has come is not next"
        );
        let on_event = Sleeper {
            schedule: String::new(),
            on: Some("source:github:check_failed".to_owned()),
            ..nightly()
        };
        assert_eq!(on_event.next_window(day, &limits), None);
    }

    #[test]
    fn weekday_month_and_year_boundaries() {
        // 2026-10-25 is a Sunday; the previous weekday morning is Friday the 23rd.
        assert_eq!(label("0 9 * * 1-5", NOW).as_deref(), Some("20261023T0900Z"));
        assert_eq!(label("0 9 * * 7", NOW).as_deref(), Some("20261025T0900Z"));
        assert_eq!(label("0 0 1 * *", NOW).as_deref(), Some("20261001T0000Z"));
        assert_eq!(
            label("0 0 29 2 *", NOW),
            None,
            "the last leap day is over a year back"
        );
        assert_eq!(label("0 0 1 1 *", NOW).as_deref(), Some("20260101T0000Z"));
    }

    #[test]
    fn a_restricted_day_and_weekday_match_either() {
        // The 1st of the month, or any Monday.
        assert_eq!(label("0 0 1 * 1", NOW).as_deref(), Some("20261019T0000Z"));
    }

    #[test]
    fn bad_expressions_are_refused() {
        for bad in [
            "",
            "* * * *",
            "* * * * * *",
            "60 * * * *",
            "* 24 * * *",
            "* * 0 * *",
            "* * * 13 *",
            "*/0 * * * *",
            "a * * * *",
            "5-1 * * * *",
        ] {
            assert!(Cron::parse(bad).is_err(), "{bad:?}");
        }
        assert_eq!(
            Cron::parse("0 0 30 2 *")
                .unwrap()
                .latest_at_or_before(NOW, 366),
            None
        );
    }

    pub(in crate::directorates::registry) fn nightly() -> Sleeper {
        Sleeper {
            schedule: "0 3 * * *".to_owned(),
            title: "Update dependencies".to_owned(),
            prompt: "Update the lockfile and open a branch.".to_owned(),
            agent: None,
            role: Some("maintenance".to_owned()),
            priority: 1,
            stations: Vec::new(),
            standing: false,
            resume: false,
            on: None,
            sweep: None,
            loadouts: Vec::new(),
        }
    }

    #[test]
    fn narrowing_changes_the_fingerprint() {
        let before = nightly().fingerprint();
        let narrowed = Sleeper {
            stations: vec!["station-a".to_owned()],
            ..nightly()
        };
        assert_ne!(narrowed.fingerprint(), before);
        let bad = Sleeper {
            stations: vec![String::new()],
            ..nightly()
        };
        assert!(bad.validate().unwrap_err().contains("stations"));
    }

    #[test]
    fn a_narrowed_sleeper_s_brief_carries_its_stations() {
        let narrowed = Sleeper {
            stations: vec!["station-a".to_owned(), "station-b".to_owned()],
            ..nightly()
        };
        let brief = sleeper_brief("G", "deps", &narrowed, NOW);
        assert_eq!(brief.stations, ["station-a", "station-b"]);
        assert_eq!(brief.id, "G.deps.20261025T1000Z");
    }

    fn a_window_fires_once_however_many_stations_evaluate_it(store: &dyn Store) {
        let first_hq = store.handle();
        let second_hq = store.handle();
        let sleeper = nightly();
        let window = sleeper
            .due_window(NOW, 0, &SleeperLimits::default())
            .unwrap();

        assert_eq!(
            first_hq
                .fire_sleeper("G", "deps", &sleeper, window, "station-a")
                .unwrap(),
            Fire::Queued
        );
        assert_eq!(
            second_hq
                .fire_sleeper("G", "deps", &sleeper, window, "station-a")
                .unwrap(),
            Fire::AlreadyFired
        );
        let queued = first_hq.list_new().unwrap();
        assert_eq!(queued.len(), 1);
        assert_eq!(queued[0].shown_handle(), "G-deps-1");
        assert_eq!(queued[0].role.as_deref(), Some("maintenance"));
        assert_eq!(queued[0].operation.as_deref(), Some("G"));
        let provenance = queued[0]
            .provenance
            .as_ref()
            .expect("a sleeper brief's origin");
        assert_eq!(provenance.origin, Origin::Sleeper);
        assert_eq!(provenance.principal.as_deref(), Some("deps"));
        assert_eq!(
            provenance.reference.as_deref(),
            Some(sleeper.fingerprint().as_str())
        );

        // Running and finished briefs still count as fired.
        let brief = first_hq.claim_new(None).unwrap().unwrap();
        assert_eq!(
            second_hq
                .fire_sleeper("G", "deps", &sleeper, window, "station-a")
                .unwrap(),
            Fire::AlreadyFired
        );
        first_hq
            .finish(&brief, &crate::MissionOutcome::bare(true), true, None, None)
            .unwrap();
        assert_eq!(
            second_hq
                .fire_sleeper("G", "deps", &sleeper, window, "station-a")
                .unwrap(),
            Fire::AlreadyFired
        );
        assert!(second_hq.list_new().unwrap().is_empty());

        // The next night is a new window.
        let next = sleeper
            .due_window(NOW + 86_400, 0, &SleeperLimits::default())
            .unwrap();
        assert_eq!(
            second_hq
                .fire_sleeper("G", "deps", &sleeper, next, "station-a")
                .unwrap(),
            Fire::Queued
        );
    }

    #[test]
    fn only_windows_after_the_approval_and_within_their_period_may_fire() {
        let sleeper = nightly();
        let three = at("2026-10-25") + 3 * 3600;
        assert_eq!(
            sleeper.due_window(NOW, three, &SleeperLimits::default()),
            None,
            "approved after the 03:00 window"
        );
        assert_eq!(
            sleeper.due_window(NOW, three - 1, &SleeperLimits::default()),
            Some(three)
        );
        assert_eq!(
            sleeper.due_window(three + 24 * 60 * 60 + 60, 0, &SleeperLimits::default()),
            Some(three + 86_400),
            "the next night's window is the latest"
        );
        let weekly = Sleeper {
            schedule: "0 3 * * 0".to_owned(),
            ..nightly()
        };
        assert_eq!(
            weekly.due_window(NOW + 3 * 86_400, 0, &SleeperLimits::default()),
            Some(three),
            "a weekly window may be days late"
        );
        let weekdays = Sleeper {
            schedule: "0 9 * * 1-5".to_owned(),
            ..nightly()
        };
        assert_eq!(
            weekdays.due_window(NOW, 0, &SleeperLimits::default()),
            None,
            "Friday's window is over a day after Thursday's, and a day is its period"
        );
    }

    #[test]
    fn catch_up_bounds_a_late_window_or_keeps_no_limit() {
        let three = at("2026-10-25") + 3 * 3600;
        let bounded = |bound| SleeperLimits {
            catch_up: Some(bound),
            ..SleeperLimits::default()
        };
        let hour = bounded(crate::bounds::TimeLimit::secs(3600));
        assert_eq!(
            nightly().due_window(three + 3600, 0, &hour),
            Some(three),
            "at the bound"
        );
        assert_eq!(
            nightly().due_window(three + 3601, 0, &hour),
            None,
            "past the bound"
        );
        let weekdays = Sleeper {
            schedule: "0 9 * * 1-5".to_owned(),
            ..nightly()
        };
        let none = bounded(crate::bounds::TimeLimit::UNBOUNDED);
        assert_eq!(
            weekdays.due_window(NOW, 0, &none),
            Some(at("2026-10-23") + 9 * 3600),
            "no limit takes the window its own period would not"
        );
    }

    fn approval_covers_one_exact_definition(store: &dyn Store) {
        let registry = store.handle();
        let sleeper = nightly();
        assert!(
            registry
                .sleeper_authorization("G", "deps")
                .unwrap()
                .is_none()
        );
        registry
            .authorize_sleeper("G", "deps", &sleeper, "operator", 100)
            .unwrap();
        let stored = registry
            .sleeper_authorization("G", "deps")
            .unwrap()
            .unwrap();
        assert_eq!(stored.fingerprint, sleeper.fingerprint());
        assert_eq!(stored.at, 100);
        let edited = Sleeper {
            prompt: "Something else.".to_owned(),
            ..nightly()
        };
        assert_ne!(edited.fingerprint(), stored.fingerprint);
        assert!(registry.revoke_sleeper("G", "deps").unwrap());
        assert!(!registry.revoke_sleeper("G", "deps").unwrap());
        let events = registry.timeline_events("G").unwrap();
        assert_eq!(
            events
                .iter()
                .map(|event| (
                    event.action.as_str(),
                    event.detail[TimelineDetailKey::Sleeper].as_str()
                ))
                .collect::<Vec<_>>(),
            [("authorized", "deps"), ("revoked", "deps")]
        );
        assert_eq!(events[0].actor.as_deref(), Some("operator"));
        assert!(
            registry
                .authorize_sleeper(
                    "G",
                    "bad",
                    &Sleeper {
                        schedule: "nope".to_owned(),
                        ..nightly()
                    },
                    "o",
                    1
                )
                .is_err()
        );
    }
}
