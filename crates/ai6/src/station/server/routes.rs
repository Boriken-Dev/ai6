//! Which of an Agent's routes a Run takes: what each route's standing is on this Station, the
//! one chosen by the Agent's `balance`, and where a resume may go.
//!
//! A route counts when its handler runs here, it can hold the Run's clearance, what it names
//! is configured, and its account source has room. The choice only reads: the claim that follows
//! is one Registry write ([`accounts`](super::accounts)), so two Stations never both take the last
//! place, and the one that loses tries again. A route with no pool gets an account of its own
//! that hands over nothing, so a limit on it is seen by every Station.

use crate::TimelineDetailKey;
use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};

use sha2::{Digest, Sha256};

use super::DaemonState;
use super::accounts;
use crate::bounds::Limit;
use crate::directorates::m::placement::AgentFacts;
use crate::directorates::m::roster::{Agent, AgentRoute, RouteRef};
use crate::directorates::q::{Account, AccountKind, AccountPool, RouteStanding, choose_route};
use crate::directorates::registry::accounts::AccountBook;
use crate::directorates::registry::holds::RosterHold;
use crate::directorates::registry::timeline::TimelineEvent;
use crate::station::overlays::{Store, required_closure};
use crate::wire::times::moment;

/// The timeline kind of a route event.
const TIMELINE_KIND: &str = "route";
/// What every route with no pool calls its one account.
const IMPLICIT_ACCOUNT: &str = "login";
/// Starts the pool ID of a route with no pool.
const IMPLICIT_PREFIX: &str = "route-";

/// Where a route would run.
pub(super) struct Place<'a> {
    /// Why a route's handler cannot run here; `None` when it can.
    pub(super) refuses: &'a dyn Fn(&AgentRoute) -> Option<String>,
    /// The clearance its handler must be able to hold; `None` when none is asked of it here (a
    /// runner hosts the handler, or an assistant Run, which is restricted by its mode).
    pub(super) clearance: Option<&'a str>,
    /// The Run is a review, which is issued no credential.
    pub(super) review: bool,
    /// The catalog loadouts its Mission is assigned, whose overlays count as private work too;
    /// empty for a Run assigned none.
    pub(super) loadouts: &'a [String],
    /// Why the Run is private work whatever its Operation and overlays are: a person's
    /// conversation with Moneypenny, which the `assistant` record keeps private. `None` when
    /// nothing else makes it so.
    pub(super) private: Option<&'a str>,
}

/// The route a Run runs on, and what is needed to run on it.
#[derive(Debug, Clone)]
pub(super) struct OnRoute {
    /// The route, complete.
    pub(super) route: AgentRoute,
    /// The account of a route with no pool, claimed like any other.
    pub(super) implicit: Option<AccountPool>,
}

/// What a survey of an Agent's routes found.
pub(super) struct Survey {
    /// The routes with room, in the order they are listed.
    open: Vec<(OnRoute, RouteStanding)>,
    /// Each other route and why it does not count.
    closed: Vec<(RouteRef, String)>,
    /// For a closed route whose every account is limited with a named end: when the first comes back.
    returns: Vec<(RouteRef, Return)>,
}

/// When a route that its accounts' limits close comes back, by the clock the limits are judged by.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct Return {
    /// The first end of the limits on its accounts, as Unix seconds of the database's clock.
    pub(super) at: f64,
    /// The account that comes back first: `pool/account`, or the route's own login.
    pub(super) account: String,
    /// The route it closes.
    pub(super) route: RouteRef,
}

/// Every route of an Agent is out at its accounts' limits, and the first of them comes back.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct OutUntil {
    /// The first return of any route.
    pub(super) back: Return,
    /// The instant the ends are judged against, as Unix seconds of the database's clock.
    pub(super) now: f64,
}

impl Survey {
    /// Each route that does not count and why, for a person to read.
    pub(super) fn reasons(&self) -> String {
        self.closed
            .iter()
            .map(|(route, reason)| format!("{route}: {reason}"))
            .collect::<Vec<_>>()
            .join("; ")
    }

    /// The open route `reference` names.
    fn open_named(&self, reference: &RouteRef) -> Option<&OnRoute> {
        self.open
            .iter()
            .map(|(on, _)| on)
            .find(|on| on.route.reference() == *reference)
    }
}

/// The account of a route of `agent` with no pool: its ID comes from what names the route, so
/// every Station that lists the route counts the same row, and a route that changes starts clean.
pub(super) fn implicit_pool(agent: &str, route: &AgentRoute) -> AccountPool {
    let mut digest = Sha256::new();
    for part in [
        agent,
        route.handler.as_str(),
        route.model.as_deref().unwrap_or_default(),
    ] {
        digest.update(part.as_bytes());
        digest.update([0]);
    }
    let id: String = data_encoding::HEXLOWER.encode(&digest.finalize()[..8]);
    let account = Account::new(IMPLICIT_ACCOUNT, AccountKind::HarnessLogin)
        .label("agent", agent)
        .label("handler", &route.handler);
    let account = match &route.model {
        Some(model) => account.label("model", model),
        None => account,
    };
    AccountPool::new(format!("{IMPLICIT_PREFIX}{id}"), &route.handler).account(account)
}

/// Whether `pool` names a route's own account rather than a configured pool.
pub(super) fn is_implicit(pool: &str) -> bool {
    pool.starts_with(IMPLICIT_PREFIX)
}

/// A route's own account again, from what a Run record names, for a harness that already runs
/// on it.
pub(super) fn implicit_pool_named(pool: &str, handler: &str) -> AccountPool {
    AccountPool::new(pool, handler)
        .account(Account::new(IMPLICIT_ACCOUNT, AccountKind::HarnessLogin))
}

/// Why a Run of `agent` in `operation` is private work, when it is: `reason`, its Operation is
/// marked private, or an overlay its loadout or Operation issues is.
fn private_work(
    state: &DaemonState,
    operation: Option<&str>,
    loadouts: &[String],
    reason: Option<&str>,
) -> Option<String> {
    if let Some(reason) = reason {
        return Some(reason.to_owned());
    }
    // An Operation that cannot be read is private work: the check fails closed.
    let operation = match operation.map(|id| state.roster.operation(id)) {
        Some(Ok(operation)) => Some(operation),
        Some(Err(_)) => return Some(format!("its Operation {operation:?} cannot be read")),
        None => None,
    };
    if let Some(operation) = operation.as_ref().filter(|operation| operation.private) {
        return Some(format!("Operation {:?} is private", operation.id));
    }
    let catalog = state.station.credentials.catalog()?;
    let loadout = catalog
        .combine(loadouts)
        .ok()
        .flatten()
        .map(|loadout| loadout.overlay_names().to_vec())
        .unwrap_or_default();
    let added = operation.map(|operation| operation.overlays.clone());
    let named: Vec<String> = loadout
        .iter()
        .chain(added.iter().flatten())
        .cloned()
        .collect();
    // Every overlay the Run is issued: what the named ones require comes with them, as far as
    // this Station already holds them. Run start checks what it is actually issued.
    let store = state.station.state_dir().ok().map(|dir| {
        Store::new(
            &dir,
            state.station.overlay_base.as_deref(),
            &state.station.limits().overlays,
        )
    });
    let issued = required_closure(&named, |identity| {
        Ok::<_, std::convert::Infallible>(catalog.overlay(identity).and_then(|record| {
            store
                .as_ref()
                .and_then(|store| store.held_requires(identity, record))
        }))
    })
    .unwrap_or(named);
    issued
        .iter()
        .find(|name| {
            catalog
                .overlay(name)
                .is_some_and(|record| record.is_private())
        })
        .map(|name| format!("overlay {name:?} is private"))
}

/// Why a conversation with Moneypenny is private work, when the `assistant` record keeps her
/// conversations private. A person's conversation names no Operation, so nothing else says it.
#[cfg(any(feature = "publisher", test))]
pub(super) fn conversation_privacy(state: &DaemonState) -> Option<&'static str> {
    state.roster.assistant().conversations_private().then_some(
        "it is a conversation with Moneypenny, and assistant.conversations_private keeps those private",
    )
}

/// Why a Run on `route`, which trains on what it is sent, may not be issued `overlay`, which is
/// private.
pub(super) fn private_overlay_refusal(route: &AgentRoute, overlay: &str) -> String {
    format!(
        "route {} trains on what it is sent, and the Run is issued overlay {overlay:?}, which is \
         private: unmark the route, or the overlay",
        route.reference()
    )
}

/// The standing of `route`: `Err` says why it does not count.
fn standing_of(
    state: &DaemonState,
    operation: Option<&str>,
    agent: &Agent,
    route: &AgentRoute,
    place: &Place<'_>,
    now_on: &NowOn,
    returns: &mut Option<Return>,
) -> Result<(OnRoute, RouteStanding), String> {
    if let Some(reason) = (place.refuses)(route) {
        return Err(reason);
    }
    if let Some(hold) = super::stewardship::covering(&now_on.holds, &agent.id, &route.reference()) {
        return Err(format!("held by {}: {}", hold.by, hold.reason));
    }
    if let Some(clearance) = place.clearance {
        let handler = state
            .plugins
            .handler_from_settings(&route.handler, &route.handler_settings)
            .map_err(|error| format!("its handler could not be built: {error}"))?;
        if let Some(refusal) = crate::station::unasked::clearance_refusal(
            &state.config.effective_policy(),
            &route.handler,
            handler.as_ref(),
            clearance,
        )? {
            return Err(refusal);
        }
    }
    if route.trains_on_input
        && let Some(why) = private_work(state, operation, place.loadouts, place.private)
    {
        return Err(format!(
            "its source trains on what it is sent, and {why}: unmark the route, or the private work"
        ));
    }
    let catalog = state.station.credentials.catalog();
    if let Some(catalog) = catalog {
        catalog.check_run_env(&route.env, Limit::UNBOUNDED)?;
    }
    for name in &route.secrets {
        match catalog {
            Some(catalog) if catalog.knows_secret(name) && !catalog.secret(name).green_ink() => {}
            Some(catalog) if catalog.knows_secret(name) => {
                return Err(format!(
                    "secret {name:?} is a green ink secret, which only an approval leases"
                ));
            }
            _ => return Err(format!("secret {name:?} is not configured on this Station")),
        }
    }
    if let Some(reason) = super::model_checks::refusal(state, agent, route) {
        return Err(format!("its model is not available: {reason}"));
    }
    let routed = agent.on_route(route);
    let (now, states) = (now_on.book.now, now_on.book.accounts.as_slice());
    let unknown_use = state.station.limits().accounts.unknown_use_permille;
    let (best, implicit) = match accounts::source_of(state, operation, &routed) {
        accounts::Source::Refused(reason) => return Err(reason),
        accounts::Source::Pools(ids) => {
            let Some(catalog) = catalog else {
                return Err("its pool is not configured on this Station".to_owned());
            };
            let pools: Vec<&AccountPool> = ids.iter().filter_map(|id| catalog.pool(id)).collect();
            let Some(best) =
                accounts::best_account(&pools, states, now, unknown_use, &state.station_id)
            else {
                *returns = accounts::frees_first(&pools, states, now).map(|(at, account)| Return {
                    at,
                    account,
                    route: route.reference(),
                });
                return Err(accounts::no_room(&pools, states, now));
            };
            (Some(best), None)
        }
        accounts::Source::Unpooled => {
            let pool = implicit_pool(&agent.id, route);
            let row = states
                .iter()
                .find(|row| row.account.pool == pool.id())
                .cloned();
            if let Some(until) = row
                .as_ref()
                .filter(|row| row.is_limited(now))
                .and_then(|row| row.limited_until)
            {
                *returns = Some(Return {
                    at: until,
                    account: format!("the login of route {}", route.reference()),
                    route: route.reference(),
                });
                return Err(format!("its limit resets at {}", moment(until)));
            }
            (row, Some(pool))
        }
    };
    if place.review && (!route.secrets.is_empty() || implicit.is_none()) {
        return Err("a review is issued no credential, and this route needs one".to_owned());
    }
    let standing = RouteStanding {
        // A use reported as unknown stays unknown here too: `unknown_use` weighs it.
        used_permille: best
            .as_ref()
            .filter(|row| !row.windows.is_empty())
            .map(|row| row.highest_use_for(route.model.as_deref(), now, unknown_use)),
        active: best.as_ref().map_or(0, |row| row.runs_on_login(now)),
        last_used: best.as_ref().and_then(|row| row.last_used),
        priority: route.priority,
    };
    Ok((
        OnRoute {
            route: route.clone(),
            implicit,
        },
        standing,
    ))
}

/// The standing of each of `agent`'s routes at `place`.
pub(super) fn survey(
    state: &DaemonState,
    operation: Option<&str>,
    agent: &Agent,
    place: &Place<'_>,
) -> Survey {
    survey_at(
        state,
        operation,
        agent,
        place,
        &NowOn::read(state, operation),
    )
}

/// What the Registry says of the accounts and of an Operation's holds, read once for all the Agents
/// and routes a choice compares: from a Station far from its database each reading is half a second.
struct NowOn {
    book: AccountBook,
    holds: Vec<RosterHold>,
}

impl NowOn {
    fn read(state: &DaemonState, operation: Option<&str>) -> Self {
        Self {
            book: accounts::book(state),
            holds: super::stewardship::holds(state, operation),
        }
    }
}

/// [`survey`] by what was already read.
fn survey_at(
    state: &DaemonState,
    operation: Option<&str>,
    agent: &Agent,
    place: &Place<'_>,
    now_on: &NowOn,
) -> Survey {
    let mut survey = Survey {
        open: Vec::new(),
        closed: Vec::new(),
        returns: Vec::new(),
    };
    for route in agent.route_list() {
        let mut returns = None;
        match standing_of(state, operation, agent, &route, place, now_on, &mut returns) {
            Ok(open) => survey.open.push(open),
            Err(reason) => {
                survey.closed.push((route.reference(), reason));
                if let Some(back) = returns {
                    survey.returns.push((route.reference(), back));
                }
            }
        }
    }
    survey
}

/// Whether no route of `agent` can take a Run now, every one that could in time being shut by its
/// accounts' limits, and when the first comes back: the Registry's marks, judged by its own clock. A
/// route this Station cannot run (no such handler here) does not count, since no wait frees it.
/// `None` when a route has room, or one is closed for what a wait does not end (a hold, a place
/// taken, a limit with no end named), so the caller's own wait stands.
pub(super) fn out_until(
    state: &DaemonState,
    operation: Option<&str>,
    agent: &Agent,
    loadouts: &[String],
) -> Option<OutUntil> {
    let available = super::available_handlers(state);
    let refuses = |route: &AgentRoute| {
        (!available.contains(&route.handler))
            .then(|| format!("this Station has no {:?} handler", route.handler))
    };
    let place = Place {
        refuses: &refuses,
        clearance: None,
        review: false,
        loadouts,
        private: None,
    };
    let now_on = NowOn::read(state, operation);
    let found = survey_at(state, operation, agent, &place, &now_on);
    if !found.open.is_empty() {
        return None;
    }
    for route in agent.route_list() {
        let reference = route.reference();
        let timed = found.returns.iter().any(|back| back.1.route == reference);
        if !timed && refuses(&route).is_none() {
            return None;
        }
    }
    let back = found
        .returns
        .iter()
        .map(|(_, back)| back)
        .min_by(|a, b| a.at.total_cmp(&b.at))?
        .clone();
    Some(OutUntil {
        back,
        now: now_on.book.now,
    })
}

/// Why no route of `agent` can take a Run, for the Mission's or the conversation's record.
fn none_open(agent: &Agent, survey: &Survey) -> String {
    format!(
        "no route of Agent {:?} has room: {}",
        agent.id,
        survey.reasons()
    )
}

/// The route `balance` picks among `survey`'s, keeping nothing.
fn pick(state: &DaemonState, agent: &Agent, survey: &Survey) -> Option<OnRoute> {
    let standings: Vec<RouteStanding> = survey.open.iter().map(|(_, standing)| *standing).collect();
    let unknown_use = state.station.limits().accounts.unknown_use_permille;
    let chosen = choose_route(&agent.strategies(), &standings, unknown_use)?;
    Some(survey.open[chosen].0.clone())
}

/// Fills in what placement compares among Agents of equal priority: how much quota the account
/// of each Agent's next Run has used (the one its `balance` would pick) and when that account last
/// took a Run. An Agent no route of which has room is left as it is, and so is judged as before.
pub(super) fn spread_facts(state: &DaemonState, operation: &str, agents: &mut [AgentFacts]) {
    let unknown_use = state.station.limits().accounts.unknown_use_permille;
    let place = Place {
        refuses: &|_| None,
        clearance: None,
        review: false,
        loadouts: &[],
        private: None,
    };
    let now_on = NowOn::read(state, Some(operation));
    for facts in agents {
        let Ok(agent) = state.roster.agent(Some(operation), &facts.id) else {
            continue;
        };
        let found = survey_at(state, Some(operation), &agent, &place, &now_on);
        let standings: Vec<RouteStanding> =
            found.open.iter().map(|(_, standing)| *standing).collect();
        let Some(chosen) = choose_route(&agent.strategies(), &standings, unknown_use) else {
            continue;
        };
        let standing = standings[chosen];
        facts.used_permille = standing.used_permille;
        facts.last_used_ms = standing.last_used.map(|at| (at * 1000.0) as u64);
    }
}

/// Reads the usage of every account the routes of `agent` draw on, before a route is chosen: the
/// choice weighs what each account's quota says. An account read lately is not read again. Blocks.
pub(super) fn read_usage(state: &DaemonState, operation: Option<&str>, agent: &Agent) {
    let Some(catalog) = state.station.credentials.catalog() else {
        return;
    };
    let mut ids = std::collections::BTreeSet::new();
    for route in agent.route_list() {
        if let accounts::Source::Pools(found) =
            accounts::source_of(state, operation, &agent.on_route(&route))
        {
            ids.extend(found);
        }
    }
    let pools: Vec<&AccountPool> = ids.iter().filter_map(|id| catalog.pool(id)).collect();
    super::usage_reads::before_claim(state, &pools);
}

/// The route a new Run of the routed `agent` takes at `place`.
///
/// # Errors
///
/// Why no route has room, naming each and why.
pub(super) fn choose(
    state: &DaemonState,
    operation: Option<&str>,
    agent: &Agent,
    place: &Place<'_>,
) -> Result<OnRoute, String> {
    let found = survey(state, operation, agent, place);
    pick(state, agent, &found).ok_or_else(|| none_open(agent, &found))
}

/// Whether a route of `agent` is closed for now by its account alone: at a limit that resets, or
/// with no place free.
pub(super) fn waits_for_an_account(
    state: &DaemonState,
    operation: Option<&str>,
    agent: &Agent,
) -> bool {
    let AccountBook {
        now,
        accounts: states,
    } = accounts::book(state);
    let unknown_use = state.station.limits().accounts.unknown_use_permille;
    agent.route_list().iter().any(|route| {
        match accounts::source_of(state, operation, &agent.on_route(route)) {
            accounts::Source::Refused(_) => false,
            accounts::Source::Pools(ids) => {
                let Some(catalog) = state.station.credentials.catalog() else {
                    return false;
                };
                let pools: Vec<&AccountPool> =
                    ids.iter().filter_map(|id| catalog.pool(id)).collect();
                !pools.is_empty()
                    && accounts::best_account(&pools, &states, now, unknown_use, &state.station_id)
                        .is_none()
            }
            accounts::Source::Unpooled => {
                let pool = implicit_pool(&agent.id, route);
                states
                    .iter()
                    .any(|row| row.account.pool == pool.id() && row.is_limited(now))
            }
        }
    })
}

/// Whether a Mission of `agent_id` has another way to its model than the one a start failed on:
/// a second route, or a second account in the pools its one route draws from.
pub(super) fn has_another_way(
    state: &DaemonState,
    operation: Option<&str>,
    agent_id: &str,
) -> bool {
    let Ok(agent) = state.roster.agent(operation, agent_id) else {
        return false;
    };
    let routes = agent.route_list();
    let [route] = routes.as_slice() else {
        return !routes.is_empty();
    };
    let accounts::Source::Pools(ids) =
        accounts::source_of(state, operation, &agent.on_route(route))
    else {
        return false;
    };
    let Some(catalog) = state.station.credentials.catalog() else {
        return false;
    };
    let pools = ids.iter().filter_map(|id| catalog.pool(id));
    pools.map(|pool| pool.accounts().count()).sum::<usize>() > 1
}

/// The routes whose start failed for a queued Mission, so its next try takes another. A failure
/// is not a quota: nothing expires, and once every route that has room has failed the memory is
/// dropped and the routes are tried again.
#[derive(Debug, Default)]
pub(super) struct Failed(Mutex<BTreeMap<String, Vec<RouteRef>>>);

impl Failed {
    fn of(&self, mission: &str) -> Vec<RouteRef> {
        self.0
            .lock()
            .ok()
            .and_then(|failed| failed.get(mission).cloned())
            .unwrap_or_default()
    }

    fn note(&self, mission: &str, route: RouteRef) {
        if let Ok(mut failed) = self.0.lock() {
            let routes = failed.entry(mission.to_owned()).or_default();
            if !routes.contains(&route) {
                routes.push(route);
            }
        }
    }

    /// Keeps only the Missions `keep` names.
    pub(super) fn retain(&self, keep: impl Fn(&str) -> bool) {
        if let Ok(mut failed) = self.0.lock() {
            failed.retain(|mission, _| keep(mission));
        }
    }

    fn forget(&self, mission: &str) {
        if let Ok(mut failed) = self.0.lock() {
            failed.remove(mission);
        }
    }
}

/// A route a Mission's start is trying: dropped before [`Trying::started`], it is remembered as
/// failed for that Mission.
pub(super) struct Trying {
    failed: Arc<Failed>,
    mission: String,
    route: RouteRef,
    armed: bool,
}

impl Trying {
    /// Starts trying `on` for `mission`.
    pub(super) fn new(state: &DaemonState, mission: &str, on: &OnRoute) -> Self {
        Self {
            failed: state.failed_routes.clone(),
            mission: mission.to_owned(),
            route: on.route.reference(),
            armed: true,
        }
    }

    /// The start worked: nothing is remembered against any route of the Mission.
    pub(super) fn started(&mut self) {
        self.armed = false;
        self.failed.forget(&self.mission);
    }
}

impl Drop for Trying {
    fn drop(&mut self) {
        if self.armed {
            self.failed.note(&self.mission, self.route.clone());
        }
    }
}

/// [`choose`] for a Mission's start: routes whose start failed earlier are passed over while
/// another has room; when none does, they are tried again.
///
/// # Errors
///
/// Why no route has room, naming each and why.
pub(super) fn choose_for_start(
    state: &DaemonState,
    operation: Option<&str>,
    agent: &Agent,
    place: &Place<'_>,
    mission: &str,
) -> Result<OnRoute, String> {
    let failed = state.failed_routes.of(mission);
    if !failed.is_empty() {
        let refuses = |route: &AgentRoute| {
            failed
                .contains(&route.reference())
                .then(|| "its start failed earlier".to_owned())
                .or_else(|| (place.refuses)(route))
        };
        let avoiding = Place {
            refuses: &refuses,
            clearance: place.clearance,
            review: place.review,
            loadouts: place.loadouts,
            private: place.private,
        };
        if let Ok(on) = choose(state, operation, agent, &avoiding) {
            return Ok(on);
        }
        state.failed_routes.forget(mission);
    }
    choose(state, operation, agent, place)
}

/// The route a conversation of the routed `agent` runs on at `place`: `earlier`, the route it last
/// ran on, while that has room, which is the one way to keep its Run; else the one
/// `balance` picks. Whether it stayed.
///
/// # Errors
///
/// Why no route has room, naming each and why.
pub(super) fn for_conversation(
    state: &DaemonState,
    operation: Option<&str>,
    agent: &Agent,
    earlier: Option<&RouteRef>,
    place: &Place<'_>,
) -> Result<(OnRoute, bool), String> {
    let found = survey(state, operation, agent, place);
    if let Some(on) = earlier.and_then(|earlier| found.open_named(earlier)) {
        return Ok((on.clone(), true));
    }
    let on = pick(state, agent, &found).ok_or_else(|| none_open(agent, &found))?;
    Ok((on, false))
}

/// Why a brief for the routed `agent` waits: no route has room as far as the deciding Station
/// can tell. Which Station runs it, and so which handlers it has, is decided later.
pub(super) fn hold(state: &DaemonState, operation: Option<&str>, agent: &Agent) -> Option<String> {
    let place = Place {
        refuses: &|_| None,
        clearance: None,
        review: false,
        loadouts: &[],
        private: None,
    };
    let found = survey(state, operation, agent, &place);
    found.open.is_empty().then(|| none_open(agent, &found))
}

/// What a limited Run of the routed `agent` may do next: whether any route has room, and
/// whether one of `handler` has an account a Run can move to.
pub(super) fn room_after_limit(
    state: &DaemonState,
    operation: Option<&str>,
    agent: &Agent,
    handler: &str,
) -> (bool, bool) {
    let available = super::available_handlers(state);
    let place = Place {
        refuses: &|route| (!available.contains(&route.handler)).then(|| "no handler".to_owned()),
        clearance: None,
        review: false,
        loadouts: &[],
        private: None,
    };
    let found = survey(state, operation, agent, &place);
    let carrying = found
        .open
        .iter()
        .filter(|(on, _)| on.route.handler == handler)
        .any(|(on, _)| accounts::route_carries_run(state, operation, agent, &on.route));
    (!found.open.is_empty(), carrying)
}

/// Where a resume of `agent`'s Run on `earlier` goes.
#[derive(Debug, Clone)]
pub(super) enum ResumeOn {
    /// The route it ran on has room, or it holds its place there.
    Stay(OnRoute),
    /// Another route of the same handler, whose account the Run can move to.
    Move(OnRoute),
    /// No route it can move to has room, but another has: a new run, saying why.
    NewRun(String),
    /// No route has room: it waits, saying why.
    Wait(String),
}

/// Applies the resume rule: a Run stays on its route, since its history belongs to the harness
/// and the source; without room it moves only to a route of the same handler whose accounts carry
/// that history; otherwise another route means a new run. `carried` says whether the account
/// the Run last held is of a kind that carries it.
pub(super) fn for_resume(
    state: &DaemonState,
    operation: Option<&str>,
    agent: &Agent,
    earlier: &RouteRef,
    carried: bool,
    place: &Place<'_>,
) -> ResumeOn {
    let found = survey(state, operation, agent, place);
    if let Some(on) = found.open_named(earlier) {
        return ResumeOn::Stay(on.clone());
    }
    if carried
        && let Some((on, _)) = found.open.iter().find(|(on, _)| {
            on.route.handler == earlier.handler
                && accounts::route_carries_run(state, operation, agent, &on.route)
        })
    {
        return ResumeOn::Move(on.clone());
    }
    let why = found
        .closed
        .iter()
        .find(|(route, _)| route == earlier)
        .map_or_else(
            || format!("route {earlier} is no longer on Agent {:?}", agent.id),
            |(_, reason)| format!("route {earlier} cannot take it: {reason}"),
        );
    if found.open.is_empty() {
        ResumeOn::Wait(none_open(agent, &found))
    } else {
        ResumeOn::NewRun(why)
    }
}

/// Records on the Mission's timeline which route it took, and when a route was passed over why.
pub(super) fn record_chosen(
    state: &DaemonState,
    operation: Option<&str>,
    mission: &str,
    agent: &str,
    action: &str,
    on: &OnRoute,
) {
    let Some(operation) = operation else {
        return;
    };
    let route = on.route.reference();
    let mut event = TimelineEvent::new(TIMELINE_KIND, action, operation, state.clock.now() as f64)
        .station(state.station_id.clone())
        .mission(mission)
        .actor(agent)
        .detail(TimelineDetailKey::Handler, route.handler.as_str());
    if let Some(model) = &route.model {
        event = event.detail(TimelineDetailKey::Model, model.as_str());
    }
    if let Some(pool) = &route.pool {
        event = event.detail(TimelineDetailKey::Pool, pool.as_str());
    }
    if let Err(error) = state.intake.record_event(&event) {
        tracing::warn!(%error, "route of Mission {mission:?} was not recorded on the timeline");
    }
}

/// The routes of a roster with no pool, each with its account and who may draw on it, so the board
/// can show their limits like any account's.
pub(super) fn implicit_accounts(
    state: &DaemonState,
) -> BTreeMap<String, (AccountPool, Vec<String>)> {
    let mut found: BTreeMap<String, (AccountPool, Vec<String>)> = BTreeMap::new();
    let mut note = |agent: &Agent, operation: Option<&str>| {
        for route in agent.route_list() {
            let routed = agent.on_route(&route);
            if matches!(
                accounts::source_of(state, operation, &routed),
                accounts::Source::Unpooled
            ) {
                let pool = implicit_pool(&agent.id, &route);
                let entry = found
                    .entry(pool.id().to_owned())
                    .or_insert_with(|| (pool, Vec::new()));
                entry.1.extend(operation.map(str::to_owned));
            }
        }
    };
    for id in state.roster.agent_ids() {
        if let Ok(agent) = state.roster.agent(None, id)
            && agent.is_routed()
        {
            note(&agent, None);
        }
    }
    for operation in state.roster.operations() {
        for agent in state
            .roster
            .agents_for_operation(&operation.id)
            .unwrap_or_default()
        {
            if agent.is_routed() {
                note(&agent, Some(&operation.id));
            }
        }
    }
    found
}
