//! Outer Office's pages, the fields a route to each takes and the words of each choice.
//!
//! Universal Exports checks the routes Moneypenny proposes against this table, and the app's copy,
//! `clients/outer-office/lib/wire/app_routes.g.dart`, is generated from it.

/// The states of a Mission or Run on the board, in the board's order.
pub const STATES: [&str; 11] = [
    "queued",
    "working",
    "blocked",
    "stalled",
    "parked",
    "quarantined",
    "held",
    "verifying",
    "done",
    "failed",
    "abandoned",
];

/// What the Missions and Tasks pages sort by.
pub const MISSION_SORTS: &[&str] = &["updated", "created", "state", "operation", "mission"];
/// What the Runs page sorts by.
pub const RUN_SORTS: &[&str] = &["updated", "created", "state", "operation", "mission", "run"];
/// The two directions of a sort.
pub const ORDERS: &[&str] = &["asc", "desc"];

/// The tabs of the Accounts page before its configuration, in order; the first is the page's own.
pub const ACCOUNT_TABS: &[&str] = &["logins", "pools", "usage"];
/// Which door a Mission was queued through, as `GET /v1/missions?via=` takes it.
pub const MISSION_VIA: &[&str] = &["moneypenny", "assistant"];
/// What the Agents page sorts by.
pub const AGENT_SORTS: &[&str] = &["agent", "handler", "model", "done"];
/// What the Pools page sorts by.
pub const POOL_SORTS: &[&str] = &[
    "pool", "handler", "kind", "login", "service", "state", "left", "checked", "logins",
];
/// What the Timeline sorts by.
pub const TIMELINE_SORTS: &[&str] = &["when", "operation", "event", "action"];
/// What the Audit page sorts by.
pub const AUDIT_SORTS: &[&str] = &["when", "actor", "action", "scope"];
/// What the Reports page sorts by.
pub const REPORT_SORTS: &[&str] = &[
    "priority",
    "operation",
    "state",
    "title",
    "source",
    "updated",
];
/// What the Access page sorts by.
pub const ACCESS_SORTS: &[&str] = &[
    "priority", "subject", "scope", "role", "name", "groups", "status",
];
/// The tabs of a charge's page.
pub const CHARGE_TABS: &[&str] = &["live", "decisions", "logbook"];
/// The tabs of a Station's hub.
pub const STATION_TABS: &[&str] = &[
    "overview",
    "theaters",
    "charge",
    "settings",
    "overrides",
    "placement",
    "pairing",
    "host",
    "audit",
];
/// The tabs of an Operation's hub.
pub const OPERATION_TABS: &[&str] = &[
    "overview",
    "missions",
    "reports",
    "agents",
    "charge",
    "access",
    "memory",
    "timeline",
    "configuration",
];
/// The Agents page's two lists, then the tabs of an Agent's hub.
pub const AGENT_TABS: &[&str] = &[
    "agents",
    "roles",
    "standing",
    "routes",
    "scorecard",
    "loadout",
    "missions",
    "configuration",
];
/// The tabs of the Green Ink page.
pub const GREEN_INK_TABS: &[&str] = &["inbox", "expired", "classes"];
/// The tabs of the Briefings page.
pub const BRIEFING_TABS: &[&str] = &["proposals", "held"];
/// The tabs of the Access page.
pub const ACCESS_TABS: &[&str] = &["roles", "rules", "accounts", "check"];
/// The tabs of a Mission's page.
pub const MISSION_TABS: &[&str] = &[
    "brief",
    "live",
    "runs",
    "verification",
    "review",
    "issues",
    "timeline",
];
/// The tabs of a person's page.
pub const PROFILE_TABS: &[&str] = &[
    "overview",
    "permissions",
    "keys",
    "compartments",
    "memory",
    "preferences",
    "audit",
];
/// The families the Roster page names, by the name of each.
pub const ROSTER_KINDS: &[&str] = &[
    "operation",
    "agent",
    "role",
    "cover",
    "review",
    "assistant",
    "roster",
    "charge",
    "theater",
    "loadout",
    "sandbox",
    "mcp",
    "overlay",
    "secret",
    "secret_provider",
    "pool",
    "plugin",
    "tls",
    "cables",
    "station",
    "unex",
    "registry",
    "cache",
];

/// The sections of the System settings page.
pub const SYSTEM_SECTIONS: &[&str] = &[
    "unex",
    "registry",
    "cache",
    "tls",
    "cables",
    "plugins",
    "assistant",
    "reviews",
    "covers",
    "charges",
    "roster",
];

/// What a field holds.
#[derive(Debug, Clone, Copy)]
pub enum Kind {
    /// An identifier, by the views' rule.
    Identifier,
    /// Free text of 1 byte to the `text_bytes` limit, without control or invisible characters.
    Text,
    /// 1 to 11 distinct board states: a JSON array, comma-joined in a link.
    States,
    /// Distinct identifiers, one or more: a JSON array, comma-joined in a link. A table's facet.
    List,
    /// One of these words.
    OneOf(&'static [&'static str]),
}

/// A page of the app.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Page {
    /// `overview`.
    Overview,
    /// `operations`.
    Operations,
    /// `missions`.
    Missions,
    /// `runs`.
    Runs,
    /// `stations`.
    Stations,
    /// `agents`.
    Agents,
    /// `green_ink`.
    GreenInk,
    /// `briefings`.
    Briefings,
    /// `reports`.
    Reports,
    /// `roster`.
    Roster,
    /// `pools`.
    Pools,
    /// `timeline`.
    Timeline,
    /// `audit`.
    Audit,
    /// `access`.
    Access,
    /// `compartments`.
    Compartments,
    /// `pages`.
    Pages,
    /// `charges`.
    Charges,
    /// `sleepers`.
    Sleepers,
    /// `loadouts`.
    Loadouts,
    /// `overlays`.
    Overlays,
    /// `mcp_servers`.
    McpServers,
    /// `sandboxes`.
    Sandboxes,
    /// `secrets`.
    Secrets,
    /// `theaters`.
    Theaters,
    /// `system_settings`.
    SystemSettings,
    /// `new_mission`.
    NewMission,
    /// `profile`.
    Profile,
    /// `own-agent`.
    OwnAgent,
    /// `tasks`.
    Tasks,
}

impl Page {
    /// Every page.
    pub const ALL: [Self; 29] = [
        Self::Overview,
        Self::Operations,
        Self::Missions,
        Self::Runs,
        Self::Stations,
        Self::Agents,
        Self::GreenInk,
        Self::Briefings,
        Self::Reports,
        Self::Roster,
        Self::Pools,
        Self::Timeline,
        Self::Audit,
        Self::Access,
        Self::Compartments,
        Self::Pages,
        Self::Charges,
        Self::Sleepers,
        Self::Loadouts,
        Self::Overlays,
        Self::McpServers,
        Self::Sandboxes,
        Self::Secrets,
        Self::Theaters,
        Self::SystemSettings,
        Self::NewMission,
        Self::Profile,
        Self::OwnAgent,
        Self::Tasks,
    ];

    /// The page's name in both forms.
    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Self::Overview => "overview",
            Self::Operations => "operations",
            Self::Missions => "missions",
            Self::Runs => "runs",
            Self::Stations => "stations",
            Self::Agents => "agents",
            Self::GreenInk => "green_ink",
            Self::Briefings => "briefings",
            Self::Reports => "reports",
            Self::Roster => "roster",
            Self::Pools => "pools",
            Self::Timeline => "timeline",
            Self::Audit => "audit",
            Self::Access => "access",
            Self::Compartments => "compartments",
            Self::Pages => "pages",
            Self::Charges => "charges",
            Self::Sleepers => "sleepers",
            Self::Loadouts => "loadouts",
            Self::Overlays => "overlays",
            Self::McpServers => "mcp_servers",
            Self::Sandboxes => "sandboxes",
            Self::Secrets => "secrets",
            Self::Theaters => "theaters",
            Self::SystemSettings => "system_settings",
            Self::NewMission => "new_mission",
            Self::Profile => "profile",
            Self::OwnAgent => "own-agent",
            Self::Tasks => "tasks",
        }
    }

    /// The page `name` names.
    ///
    /// # Errors
    ///
    /// Says that there is no such page.
    pub fn named(name: &str) -> Result<Self, String> {
        Self::ALL
            .into_iter()
            .find(|page| page.name() == name)
            .ok_or_else(|| format!("unknown page {name}"))
    }

    /// The page's fields, in link order.
    #[must_use]
    pub fn fields(self) -> &'static [(&'static str, Kind)] {
        use Kind::{Identifier, List, OneOf, States, Text};
        const CONFIGURATION: (&str, Kind) = ("section", OneOf(&["configuration"]));
        const RECORD_KEY: (&str, Kind) = ("key", Identifier);
        const STATION: (&str, Kind) = ("station_id", Identifier);
        match self {
            Self::Overview => &[],
            Self::Operations => &[
                ("operation_id", Identifier),
                ("tab", OneOf(OPERATION_TABS)),
                CONFIGURATION,
                RECORD_KEY,
            ],
            Self::Missions => &[
                ("operation_id", Identifier),
                ("state", States),
                ("station_id", Identifier),
                ("agent", Identifier),
                ("text", Text),
                ("sort", OneOf(MISSION_SORTS)),
                ("order", OneOf(ORDERS)),
                ("mission_id", Identifier),
                ("subtree", OneOf(&["true"])),
                ("compartment", Identifier),
                ("reviews", OneOf(&["show"])),
                ("tab", OneOf(MISSION_TABS)),
                ("mine", OneOf(&["true"])),
                ("via", OneOf(MISSION_VIA)),
            ],
            Self::Runs => &[
                ("operation_id", Identifier),
                ("state", OneOf(&STATES)),
                ("station_id", Identifier),
                ("agent", Identifier),
                ("sort", OneOf(RUN_SORTS)),
                ("order", OneOf(ORDERS)),
                ("run_id", Identifier),
                ("text", Text),
            ],
            Self::Stations => &[
                ("station_id", Identifier),
                ("tab", OneOf(STATION_TABS)),
                ("theater_id", Identifier),
                CONFIGURATION,
                RECORD_KEY,
            ],
            Self::Agents => &[
                ("tab", OneOf(AGENT_TABS)),
                ("operation_id", Identifier),
                ("agent", Identifier),
                ("role", Identifier),
                ("mission_id", Identifier),
                ("handler", List),
                ("text", Text),
                ("sort", OneOf(AGENT_SORTS)),
                ("order", OneOf(ORDERS)),
                ("section", OneOf(&["configuration", "role_configuration"])),
                RECORD_KEY,
            ],
            Self::GreenInk => &[
                ("tab", OneOf(GREEN_INK_TABS)),
                ("operation_id", Identifier),
                ("request_id", Identifier),
                ("agent", Identifier),
                ("mission_id", Identifier),
            ],
            Self::Briefings => &[
                ("tab", OneOf(BRIEFING_TABS)),
                ("operation_id", Identifier),
                ("item_id", Identifier),
            ],
            Self::Reports => &[
                ("report_id", Identifier),
                ("operation", List),
                ("state", List),
                ("origin", List),
                ("classification", List),
                ("report_kind", List),
                ("topic", List),
                ("priority", List),
                ("text", Text),
                ("sort", OneOf(REPORT_SORTS)),
                ("order", OneOf(ORDERS)),
            ],
            Self::Roster => &[
                ("kind", OneOf(ROSTER_KINDS)),
                ("key", Identifier),
                ("station_id", Identifier),
            ],
            Self::Pools => &[
                ("operation_id", Identifier),
                ("tab", OneOf(ACCOUNT_TABS)),
                ("pool", Identifier),
                ("mission_id", Identifier),
                ("handler", List),
                ("text", Text),
                ("sort", OneOf(POOL_SORTS)),
                ("order", OneOf(ORDERS)),
                CONFIGURATION,
                RECORD_KEY,
                STATION,
            ],
            Self::Timeline => &[
                ("operation_id", Identifier),
                ("mission_id", Identifier),
                ("event", List),
                ("text", Text),
                ("sort", OneOf(TIMELINE_SORTS)),
                ("order", OneOf(ORDERS)),
            ],
            Self::Audit => &[
                ("operation_id", Identifier),
                ("station_id", Identifier),
                ("actor", List),
                ("action", List),
                ("text", Text),
                ("sort", OneOf(AUDIT_SORTS)),
                ("order", OneOf(ORDERS)),
            ],
            Self::Access => &[
                ("tab", OneOf(ACCESS_TABS)),
                ("operation_id", Identifier),
                ("subject", List),
                ("text", Text),
                ("sort", OneOf(ACCESS_SORTS)),
                ("order", OneOf(ORDERS)),
            ],
            Self::Compartments => &[("compartment_id", Identifier)],
            Self::Pages => &[("page_id", Identifier)],
            Self::NewMission => &[("operation_id", Identifier)],
            Self::Profile => &[("tab", OneOf(PROFILE_TABS)), ("person_id", Identifier)],
            Self::Sleepers => &[("operation_id", Identifier), ("sleeper", Identifier)],
            Self::Loadouts | Self::Overlays | Self::McpServers | Self::Theaters => {
                &[CONFIGURATION, RECORD_KEY, STATION]
            }
            Self::Sandboxes => &[RECORD_KEY, STATION],
            Self::Secrets => &[
                ("section", OneOf(&["secrets", "secret_providers"])),
                RECORD_KEY,
                STATION,
            ],
            Self::SystemSettings => &[("section", OneOf(SYSTEM_SECTIONS)), RECORD_KEY, STATION],
            Self::Charges => &[
                ("charge", OneOf(&["m"])),
                ("operation_id", Identifier),
                ("station_id", Identifier),
                ("tab", OneOf(CHARGE_TABS)),
            ],
            Self::OwnAgent => &[],
            Self::Tasks => &[
                ("text", Text),
                ("sort", OneOf(MISSION_SORTS)),
                ("order", OneOf(ORDERS)),
            ],
        }
    }

    /// The field `key` of this page.
    ///
    /// # Errors
    ///
    /// Says that the page has no such field.
    pub fn field(self, key: &str) -> Result<(&'static str, Kind), String> {
        self.fields()
            .iter()
            .find(|(name, _)| *name == key)
            .copied()
            .ok_or_else(|| format!("{} has no {key}", self.name()))
    }
}
