//! `[oo]`: Outer Office's settings, declared here for the app, its settings page and the docs.
//! Universal Exports validates personal preferences against this declaration. The app takes
//! this schema with its build (`clients/outer-office/lib/settings/oo_settings.g.dart`).
//!
//! Each default is the value the app applies when the file says nothing. What a bound below says
//! is what the value can mean: a negative wait, a width of 0, a page of no items.

use guatiao::schema::KindBuilder;
use guatiao::{Alloc, FromValue, MapError, Schema, ToValue, Value, ValueError};
use guatiao_intake::Form;

use crate::bounds::Seconds;

/// The smallest amount the app can tell from 0: it holds a time in microseconds.
const SMALLEST: f64 = 0.000_001;

/// A number more than 0.
mod more_than_zero {
    use super::{Alloc, FromValue, KindBuilder, MapError, SMALLEST, ToValue, Value, ValueError};

    pub(super) fn to_value_in(value: &f64, alloc: Alloc) -> Result<Value, ValueError> {
        value.to_value_in(alloc)
    }

    pub(super) fn from_value(value: &Value) -> Result<f64, MapError> {
        let number = f64::from_value(value)?;
        if number >= SMALLEST {
            Ok(number)
        } else {
            Err(MapError::bad_value("a number more than 0"))
        }
    }

    pub(super) fn kind(alloc: Alloc) -> KindBuilder {
        KindBuilder::float_bounds_in(alloc, Some(SMALLEST), None)
    }
}

/// A number of seconds more than 0.
mod seconds_more_than_zero {
    use super::{Alloc, KindBuilder, MapError, Value, ValueError};

    pub(super) fn to_value_in(value: &f64, alloc: Alloc) -> Result<Value, ValueError> {
        super::more_than_zero::to_value_in(value, alloc)
    }

    pub(super) fn from_value(value: &Value) -> Result<f64, MapError> {
        super::more_than_zero::from_value(value)
    }

    pub(super) fn kind(alloc: Alloc) -> KindBuilder {
        super::more_than_zero::kind(alloc).format("seconds")
    }
}

/// The sizes a terminal's text may have.
mod text_size {
    use super::{Alloc, FromValue, KindBuilder, MapError, ToValue, Value, ValueError};

    const LEAST: u64 = 6;
    const MOST: u64 = 40;

    pub(super) fn to_value_in(value: &u64, alloc: Alloc) -> Result<Value, ValueError> {
        value.to_value_in(alloc)
    }

    pub(super) fn from_value(value: &Value) -> Result<u64, MapError> {
        match u64::from_value(value)? {
            number @ LEAST..=MOST => Ok(number),
            _ => Err(MapError::bad_value("a size from 6 to 40")),
        }
    }

    pub(super) fn kind(alloc: Alloc) -> KindBuilder {
        KindBuilder::int_bounds_in(alloc, Some(6), Some(40))
    }
}

/// A whole number of 1 or more.
mod one_or_more {
    use super::{Alloc, FromValue, KindBuilder, MapError, ToValue, Value, ValueError};

    pub(super) fn to_value_in(value: &u64, alloc: Alloc) -> Result<Value, ValueError> {
        value.to_value_in(alloc)
    }

    pub(super) fn from_value(value: &Value) -> Result<u64, MapError> {
        match u64::from_value(value)? {
            0 => Err(MapError::bad_value("a whole number of 1 or more")),
            number => Ok(number),
        }
    }

    pub(super) fn kind(alloc: Alloc) -> KindBuilder {
        KindBuilder::int_bounds_in(alloc, Some(1), None)
    }
}

/// `[oo.appearance]`.
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Eq, ToValue, FromValue, Schema, Form)]
#[map(deny_unknown_fields)]
pub struct OoAppearance {
    /// The look a person who has chosen none starts with; what a person chooses wins.
    #[schema(title = "Theme")]
    #[map(default)]
    pub look: OoLook,
    /// Which side of the look is drawn for a person who has not chosen; what a person chooses wins.
    #[schema(title = "Mode")]
    #[map(default)]
    pub mode: OoMode,
    /// Whether the wallpaper is painted where one may be.
    #[schema(title = "Wallpaper")]
    #[map(default = OoAppearance::default().backdrop)]
    pub backdrop: bool,
    /// How much space rows in a table occupy.
    #[schema(title = "Table density")]
    #[map(default)]
    pub table_density: OoTableDensity,
    /// Whether the Missions queue is shown as a table on a wide page.
    #[schema(title = "Missions table")]
    #[map(default)]
    pub missions_as_table: bool,
    /// Whether the Runs page is shown as a table instead of grouped by what needs a person.
    #[schema(title = "Runs table")]
    #[map(default)]
    pub runs_as_table: bool,
}

impl Default for OoAppearance {
    fn default() -> Self {
        Self {
            look: OoLook::default(),
            mode: OoMode::default(),
            backdrop: true,
            table_density: OoTableDensity::default(),
            missions_as_table: false,
            runs_as_table: false,
        }
    }
}

/// A look of Outer Office, each with a light side and a dark one.
#[non_exhaustive]
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, ToValue, FromValue, Schema)]
pub enum OoLook {
    /// Office: clear daylight, or navy and warm gold.
    #[default]
    #[map(rename = "office")]
    Office,
    /// Dossier: paper in brown ink, or evening plum and copper.
    #[map(rename = "dossier")]
    Dossier,
    /// Black Ops: quiet greys, or quiet charcoal.
    #[map(rename = "black-ops")]
    BlackOps,
    /// Red File: restrained crimson, on white paper or in the dark.
    #[map(rename = "red-file")]
    RedFile,
    /// High contrast: black, white and strong colours.
    #[map(rename = "contrast")]
    Contrast,
}

/// Which side of the look is drawn.
#[non_exhaustive]
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, ToValue, FromValue, Schema)]
pub enum OoMode {
    /// As the system is set.
    #[default]
    #[map(rename = "system")]
    System,
    /// Always light.
    #[map(rename = "light")]
    Light,
    /// Always dark.
    #[map(rename = "dark")]
    Dark,
}

/// The `look` and `mode` of `[oo.appearance]` that draw what `theme`, the setting before them, drew.
pub(crate) fn look_and_mode(theme: &str) -> Option<(&'static str, &'static str)> {
    Some(match theme {
        "night-ops" => ("office", "dark"),
        "light" => ("office", "light"),
        "classic" => ("dossier", "light"),
        "dusk" => ("dossier", "dark"),
        "black-ops" => ("black-ops", "dark"),
        "red-file" => ("red-file", "dark"),
        "system" => ("office", "system"),
        _ => return None,
    })
}

/// The row density a person chooses for tables.
#[non_exhaustive]
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, ToValue, FromValue, Schema)]
pub enum OoTableDensity {
    /// One line per row.
    #[map(rename = "compact")]
    Compact,
    /// More space for a second line.
    #[default]
    #[map(rename = "comfortable")]
    Comfortable,
}

/// Where Moneypenny's chat opens.
#[non_exhaustive]
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, ToValue, FromValue, Schema)]
pub enum OoChatLayout {
    /// Hidden.
    #[default]
    #[map(rename = "collapsed")]
    Collapsed,
    /// Beside the page.
    #[map(rename = "docked")]
    Docked,
    /// In the centre area.
    #[map(rename = "expanded")]
    Expanded,
    /// A panel floating over the page, moved and resized by the person.
    #[map(rename = "floating")]
    Floating,
    /// In her own window.
    #[map(rename = "popped")]
    Popped,
}

/// The side of the window the docked chat sits on.
#[non_exhaustive]
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, ToValue, FromValue, Schema)]
pub enum OoChatSide {
    /// Left of the page.
    #[map(rename = "left")]
    Left,
    /// Right of the page.
    #[default]
    #[map(rename = "right")]
    Right,
}

/// `[oo.chat]`: Moneypenny's chat, in logical pixels. `width` lies between `min_width` and
/// `max_width`, or the file is refused.
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, ToValue, FromValue, Schema, Form)]
#[map(deny_unknown_fields)]
pub struct OoChat {
    /// Where the chat is shown when the person signs in.
    #[schema(title = "Chat layout")]
    #[map(default)]
    pub layout: OoChatLayout,
    /// Whether pages Moneypenny offers open without a click.
    #[schema(title = "Open Moneypenny's links at once")]
    #[map(default)]
    pub follow_at_once: bool,
    /// The conversation the person last opened. Default: none.
    #[schema(title = "Last conversation", advanced)]
    pub last_conversation: Option<String>,
    /// How far the person has read what each charge said to them, each a charge's scope, a space and
    /// a Unix time in seconds; the app writes it. Default: none.
    #[schema(title = "Read up to", advanced)]
    #[map(default)]
    pub read: Vec<String>,
    /// How narrow the docked chat may be dragged.
    #[schema(title = "Narrowest docked chat")]
    #[map(with = more_than_zero, default = OoChat::default().min_width)]
    pub min_width: f64,
    /// How wide the docked chat may be dragged.
    #[schema(title = "Widest docked chat")]
    #[map(with = more_than_zero, default = OoChat::default().max_width)]
    pub max_width: f64,
    /// Which side of the window the docked chat sits on.
    #[schema(title = "Side of the docked chat")]
    #[map(default)]
    pub side: OoChatSide,
    /// The docked chat's width until the person drags it; what they drag to wins.
    #[schema(title = "Width of the docked chat")]
    #[map(with = more_than_zero, default = OoChat::default().width)]
    pub width: f64,
    /// How far an arrow key moves the drag handle.
    #[schema(title = "An arrow key moves it")]
    #[map(with = more_than_zero, default = OoChat::default().width_step)]
    pub width_step: f64,
    /// The page keeps at least this much beside the docked chat.
    #[schema(title = "Page kept beside the chat")]
    #[map(with = more_than_zero, default = OoChat::default().min_page_width)]
    pub min_page_width: f64,
    /// The widest column her text keeps to when expanded.
    #[schema(title = "Widest column of her text")]
    #[map(with = more_than_zero, default = OoChat::default().text_width)]
    pub text_width: f64,
    /// The width her own window opens at (desktop).
    #[schema(title = "Width of her own window")]
    #[map(with = more_than_zero, default = OoChat::default().window_width)]
    pub window_width: f64,
    /// The height her own window opens at (desktop).
    #[schema(title = "Height of her own window")]
    #[map(with = more_than_zero, default = OoChat::default().window_height)]
    pub window_height: f64,
    /// The floating chat's distance from the page's left edge, until the person moves it. Default: none, the lower right corner.
    #[schema(title = "Floating chat, from the left")]
    pub float_left: Option<f64>,
    /// The floating chat's distance from the page's top edge, until the person moves it. Default: none, the lower right corner.
    #[schema(title = "Floating chat, from the top")]
    pub float_top: Option<f64>,
    /// The floating chat's width until the person resizes it; it stays inside the window.
    #[schema(title = "Width of the floating chat")]
    #[map(with = more_than_zero, default = OoChat::default().float_width)]
    pub float_width: f64,
    /// The floating chat's height until the person resizes it; it stays inside the window.
    #[schema(title = "Height of the floating chat")]
    #[map(with = more_than_zero, default = OoChat::default().float_height)]
    pub float_height: f64,
    /// How short the floating chat may be made.
    #[schema(title = "Shortest floating chat")]
    #[map(with = more_than_zero, default = OoChat::default().min_height)]
    pub min_height: f64,
    /// Milliseconds the chat takes to move; none when the system asks for no animations.
    #[schema(title = "The chat moves in")]
    #[map(default = OoChat::default().transition_ms)]
    pub transition_ms: u64,
    /// Seconds her socket may take to say it is ready before it counts as failed.
    #[schema(title = "Her socket says it is ready within", format = "seconds")]
    #[map(with = seconds_more_than_zero, default = OoChat::default().connect_timeout)]
    pub connect_timeout: f64,
    /// Seconds before her socket's first reconnect; each next one doubles, up to
    /// `retry_max_delay`.
    #[schema(title = "First reconnect after", format = "seconds")]
    #[map(with = seconds_more_than_zero, default = OoChat::default().retry_delay)]
    pub retry_delay: f64,
    /// The longest wait between reconnects.
    #[schema(title = "Longest wait between reconnects", format = "seconds")]
    #[map(with = seconds_more_than_zero, default = OoChat::default().retry_max_delay)]
    pub retry_max_delay: f64,
}

impl Default for OoChat {
    fn default() -> Self {
        Self {
            layout: OoChatLayout::default(),
            follow_at_once: false,
            last_conversation: None,
            read: Vec::new(),
            min_width: 320.0,
            max_width: 720.0,
            side: OoChatSide::default(),
            width: 400.0,
            width_step: 16.0,
            min_page_width: 360.0,
            text_width: 960.0,
            window_width: 520.0,
            window_height: 760.0,
            float_left: None,
            float_top: None,
            float_width: 420.0,
            float_height: 560.0,
            min_height: 240.0,
            transition_ms: 200,
            connect_timeout: 10.0,
            retry_delay: 1.0,
            retry_max_delay: 16.0,
        }
    }
}

/// `[oo.routes]`.
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Eq, ToValue, FromValue, Schema, Form)]
#[map(deny_unknown_fields)]
pub struct OoRoutes {
    /// Bytes of the `text` filter of a page link; a web URL or one of Moneypenny's links with a
    /// longer one is refused like any other bad link. Keep it equal to the `unex` record's
    /// `route_text_bytes`, or her links that one accepts and this one does not show as a refused
    /// view.
    #[schema(title = "Longest text filter in a link", format = "bytes")]
    #[map(with = one_or_more, default = OoRoutes::default().text_bytes)]
    pub text_bytes: u64,
}

impl Default for OoRoutes {
    fn default() -> Self {
        Self { text_bytes: 128 }
    }
}

/// `[oo.art]`.
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Eq, ToValue, FromValue, Schema, Form)]
#[map(deny_unknown_fields)]
pub struct OoArt {
    /// Pixels of the widest hero picture ever fetched; a site on slow links sets 1920.
    #[schema(title = "Widest hero picture")]
    #[map(with = one_or_more, default = OoArt::default().max_width)]
    pub max_width: u64,
}

impl Default for OoArt {
    fn default() -> Self {
        Self { max_width: 3840 }
    }
}

/// `[oo.refresh]`: how often each page asks again; `0` turns that refresh off.
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, ToValue, FromValue, Schema, Form)]
#[map(deny_unknown_fields)]
pub struct OoRefresh {
    /// What the page shown displays from the board of Runs, Stations and Missions.
    #[schema(title = "The page shown")]
    #[map(default = OoRefresh::default().runs)]
    pub runs: Seconds,
    /// The overview's recent activity.
    #[schema(title = "The overview")]
    #[map(default = OoRefresh::default().overview)]
    pub overview: Seconds,
    /// An Operation's timeline.
    #[schema(title = "A timeline")]
    #[map(default = OoRefresh::default().timeline)]
    pub timeline: Seconds,
    /// The account pools.
    #[schema(title = "The account pools")]
    #[map(default = OoRefresh::default().pools)]
    pub pools: Seconds,
    /// What the bell and the search need and the page shown does not display: Runs, Stations,
    /// held briefs, green ink requests and Mission proposals; `0` reads them with every refresh.
    #[schema(title = "The bell and the search")]
    #[map(default = OoRefresh::default().slow)]
    pub slow: Seconds,
    /// Who the person is and what they may do; `0` reads it only at sign-in and when the operator
    /// menu opens.
    #[schema(title = "Who the person is")]
    #[map(default = OoRefresh::default().profile)]
    pub profile: Seconds,
    /// Everything, while the tab or window cannot be seen; `0` reads nothing until it can.
    #[schema(title = "While nothing can be seen")]
    #[map(default = OoRefresh::default().hidden)]
    pub hidden: Seconds,
    /// A Station that has not checked in for this many `runs` intervals shows as silent.
    #[schema(title = "Intervals before a Station is silent")]
    #[map(with = one_or_more, default = OoRefresh::default().silent_intervals)]
    pub silent_intervals: u64,
    /// How long before the access token ends the app renews it, and before the sign-in itself ends
    /// the person is told; `0` does neither, and the sign-in ends with the token. A shorter
    /// lifetime than this is renewed halfway through.
    #[schema(title = "Renew a sign-in before it ends")]
    #[map(default = OoRefresh::default().renew_before)]
    pub renew_before: Seconds,
    /// How soon a failed renewal is tried again when `runs` is off; else it is tried again at
    /// `runs`.
    #[schema(title = "Retry a failed renewal after", format = "seconds")]
    #[map(with = seconds_more_than_zero, default = OoRefresh::default().renew_retry)]
    pub renew_retry: f64,
}

impl Default for OoRefresh {
    fn default() -> Self {
        Self {
            runs: Seconds::new(3),
            overview: Seconds::new(10),
            timeline: Seconds::new(10),
            pools: Seconds::new(15),
            slow: Seconds::new(15),
            profile: Seconds::new(60),
            hidden: Seconds::new(60),
            silent_intervals: 3,
            renew_before: Seconds::new(600),
            renew_retry: 30.0,
        }
    }
}

/// `[oo.controls]`: following a Mission control until the Station reports.
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, ToValue, FromValue, Schema, Form)]
#[map(deny_unknown_fields)]
pub struct OoControls {
    /// How long to follow a control for the Station's outcome; `0` returns once it is queued.
    #[schema(title = "Follow a control for")]
    #[map(default = OoControls::default().wait)]
    pub wait: Seconds,
    /// How often to ask for its status meanwhile.
    #[schema(title = "Ask for its status every", format = "seconds")]
    #[map(with = seconds_more_than_zero, default = OoControls::default().poll)]
    pub poll: f64,
    /// How long a proposal of Moneypenny's may stay applying before its card says the outcome is
    /// unknown.
    #[schema(title = "A proposal may stay applying", format = "seconds")]
    #[map(with = seconds_more_than_zero, default = OoControls::default().confirming)]
    pub confirming: f64,
}

impl Default for OoControls {
    fn default() -> Self {
        Self {
            wait: Seconds::new(10),
            poll: 0.5,
            confirming: 30.0,
        }
    }
}

/// `[oo.pages]`: how much a page asks for. What the gateway allows is the `unex` record's.
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Eq, ToValue, FromValue, Schema, Form)]
#[map(deny_unknown_fields)]
pub struct OoPages {
    /// Items in one page of an Operation's timeline.
    #[schema(title = "Timeline items in a page")]
    #[map(with = one_or_more, default = OoPages::default().timeline)]
    pub timeline: u64,
    /// Records in the audit log.
    #[schema(title = "Audit records shown")]
    #[map(with = one_or_more, default = OoPages::default().audit)]
    pub audit: u64,
    /// Items of recent activity, Operations and Stations a summary lists.
    #[schema(title = "Items in a summary")]
    #[map(with = one_or_more, default = OoPages::default().summary)]
    pub summary: u64,
    /// Results the top bar's search lists at once.
    #[schema(title = "Search results listed")]
    #[map(with = one_or_more, default = OoPages::default().search)]
    pub search: u64,
}

impl Default for OoPages {
    fn default() -> Self {
        Self {
            timeline: 50,
            audit: 100,
            summary: 5,
            search: 24,
        }
    }
}

/// `[oo.terminal]`: the live Run terminal.
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, ToValue, FromValue, Schema, Form)]
#[map(deny_unknown_fields)]
pub struct OoTerminal {
    /// Lines the terminal keeps.
    #[schema(title = "Lines kept")]
    #[map(with = one_or_more, default = OoTerminal::default().scrollback_lines)]
    pub scrollback_lines: u64,
    /// Bytes of output kept while the terminal has not drawn them yet; of more, the oldest is
    /// dropped and the terminal says that output is missing.
    #[schema(title = "Output kept while it waits to be drawn, in bytes")]
    #[map(with = one_or_more, default = OoTerminal::default().waiting_output_bytes)]
    pub waiting_output_bytes: u64,
    /// The size of the text, from 6 to 40. A person who changes it in a terminal keeps their own.
    #[schema(title = "Text size")]
    #[map(with = text_size, default = OoTerminal::default().font_size)]
    pub font_size: u64,
    /// How long the socket may take to open.
    #[schema(title = "The socket opens within", format = "seconds")]
    #[map(with = seconds_more_than_zero, default = OoTerminal::default().connect_timeout)]
    pub connect_timeout: f64,
    /// The wait before the first reconnect; each next one doubles, up to `retry_max_delay`.
    #[schema(title = "First reconnect after", format = "seconds")]
    #[map(with = seconds_more_than_zero, default = OoTerminal::default().retry_delay)]
    pub retry_delay: f64,
    /// The longest wait between reconnects.
    #[schema(title = "Longest wait between reconnects", format = "seconds")]
    #[map(with = seconds_more_than_zero, default = OoTerminal::default().retry_max_delay)]
    pub retry_max_delay: f64,
}

impl Default for OoTerminal {
    fn default() -> Self {
        Self {
            scrollback_lines: 10_000,
            waiting_output_bytes: 4 * 1024 * 1024,
            font_size: 13,
            connect_timeout: 10.0,
            retry_delay: 1.0,
            retry_max_delay: 16.0,
        }
    }
}

/// `[oo.limits]`: how much a text field takes, in characters (a green ink note in bytes); `0` takes
/// the bound away.
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Eq, ToValue, FromValue, Schema, Form)]
#[map(deny_unknown_fields)]
pub struct OoInputs {
    /// A new Mission's title.
    #[schema(title = "A new Mission's title")]
    #[map(default = OoInputs::default().mission_title_chars)]
    pub mission_title_chars: u64,
    /// A new Mission's instructions.
    #[schema(title = "A new Mission's instructions")]
    #[map(default = OoInputs::default().mission_prompt_chars)]
    pub mission_prompt_chars: u64,
    /// The reason for lowering an Agent's clearance.
    #[schema(title = "The reason for lowering a clearance")]
    #[map(default = OoInputs::default().reason_chars)]
    pub reason_chars: u64,
    /// A green ink note, in bytes: the gateway's `[unex.text] green_ink_note_bytes`, so a note is
    /// checked before it is sent.
    #[schema(title = "A green ink note, in bytes")]
    #[map(default = OoInputs::default().note_bytes)]
    pub note_bytes: u64,
}

impl Default for OoInputs {
    fn default() -> Self {
        Self {
            mission_title_chars: 512,
            mission_prompt_chars: 65_536,
            reason_chars: 512,
            note_bytes: 1_024,
        }
    }
}

/// What a web page may fetch from outside, `[oo.assets] cdn`.
#[non_exhaustive]
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, ToValue, FromValue, Schema)]
pub enum OoCdn {
    /// Nothing: every file comes from the page's own origin.
    #[default]
    #[map(rename = "none")]
    #[schema(label = "Nothing from outside")]
    None,
    /// Its fonts.
    #[map(rename = "fonts")]
    #[schema(label = "Fonts")]
    Fonts,
    /// Its fonts and its engine.
    #[map(rename = "all")]
    #[schema(label = "Fonts and the engine")]
    All,
}

/// `[oo.assets]`: read by the web page's bootstrap, before the app runs.
#[non_exhaustive]
#[derive(Debug, Clone, Default, PartialEq, Eq, ToValue, FromValue, Schema, Form)]
#[map(deny_unknown_fields)]
pub struct OoAssets {
    /// What the web page may fetch from outside its own origin; the desktop app reads nothing here.
    #[schema(title = "Fetched from outside")]
    #[map(default)]
    pub cdn: OoCdn,
}

/// `[oo.agents]`: the agents a person adds by hand, and where a web page may reach them.
#[non_exhaustive]
#[derive(Debug, Clone, Default, PartialEq, Eq, ToValue, FromValue, Schema, Form)]
#[map(deny_unknown_fields)]
pub struct OoAgents {
    /// Origins the web page may dial an agent at, each `wss://host` or `ws://host` with an optional
    /// port; the reverse proxy's `connect-src` must name the same. A bare `wss:` allows any host, and
    /// the Your agents page says so. The desktop app reads nothing here. Default: none.
    #[schema(title = "Origins a web page may reach agents at")]
    #[map(default)]
    pub origins: Vec<String>,
    /// Whether an agent whose `initialize` says `identity.verified` is false may be connected. Off,
    /// it is refused; on, it is connected, and the Your agents page says that such agents may be.
    /// Default: off.
    #[schema(title = "Connect agents that cannot prove who they are")]
    #[map(default)]
    pub unverified: bool,
    /// Whether the desktop app may look for `ai6ctl` on `PATH` when `AI6CTL` names none and it is
    /// not beside the app. Off, it uses only those two places; on, any program of that name earlier
    /// on `PATH` runs with the app's agent keys, and the Your agents page says so.
    /// The web page reads nothing here. Default: off.
    #[schema(title = "Find ai6ctl on PATH")]
    #[map(default)]
    pub ai6ctl_from_path: bool,
}

/// Deployment roots for the device's secret-prompt trust store.
#[non_exhaustive]
#[derive(Debug, Clone, Default, PartialEq, ToValue, FromValue, Schema, Form)]
#[map(deny_unknown_fields)]
pub struct OoSecretPrompts {
    /// Ed25519 public keys this deployment trusts to certify secret-prompt identities.
    #[schema(title = "Secret prompt trust roots")]
    #[map(default)]
    pub roots: Vec<String>,
}

/// `[oo.notices]`: what Outer Office tells a person while no window of it is looked at. Each is off
/// until the person turns it on, and a device is asked to allow notices only in that click.
#[non_exhaustive]
#[derive(Debug, Clone, Default, PartialEq, Eq, ToValue, FromValue, Schema, Form)]
#[map(deny_unknown_fields)]
pub struct OoNotices {
    /// Whether a notice says that a step of a Run waits for this person's approval (green ink).
    /// It names the kind and the count, never the request. Default: off.
    #[schema(title = "A step waits for my approval")]
    #[map(default)]
    pub approvals: bool,
    /// Whether a notice says that Moneypenny has answered. It names the kind, never the message.
    /// Default: off.
    #[schema(title = "Moneypenny has answered")]
    #[map(default)]
    pub answers: bool,
}

/// `[oo]`: everything in `ai6.cfg` Outer Office reads besides `[unex] url` and `ca_file`.
#[non_exhaustive]
#[derive(Debug, Clone, Default, PartialEq, ToValue, FromValue, Schema, Form)]
#[map(deny_unknown_fields)]
pub struct OoSettings {
    /// `[oo.appearance]`.
    #[schema(title = "Appearance")]
    #[map(default)]
    #[form(form = OoAppearance)]
    pub appearance: OoAppearance,
    /// `[oo.chat]`: Moneypenny's chat, in logical pixels.
    #[schema(title = "Moneypenny's chat")]
    #[map(default)]
    #[form(form = OoChat)]
    pub chat: OoChat,
    /// `[oo.routes]`.
    #[schema(title = "Page links")]
    #[map(default)]
    #[form(form = OoRoutes)]
    pub routes: OoRoutes,
    /// `[oo.art]`.
    #[schema(title = "Hero pictures")]
    #[map(default)]
    #[form(form = OoArt)]
    pub art: OoArt,
    /// `[oo.refresh]`: how often each page asks again; `0` turns that refresh off.
    #[schema(title = "How often pages ask again")]
    #[map(default)]
    #[form(form = OoRefresh)]
    pub refresh: OoRefresh,
    /// `[oo.controls]`: following a Mission control until the Station reports.
    #[schema(title = "Following a control")]
    #[map(default)]
    #[form(form = OoControls)]
    pub controls: OoControls,
    /// `[oo.pages]`: how much a page asks for.
    #[schema(title = "How much a page asks for")]
    #[map(default)]
    #[form(form = OoPages)]
    pub pages: OoPages,
    /// `[oo.terminal]`: the live Run terminal.
    #[schema(title = "The live terminal")]
    #[map(default)]
    #[form(form = OoTerminal)]
    pub terminal: OoTerminal,
    /// `[oo.limits]`: how much a text field takes, in characters (a green ink note in bytes); `0` takes
    /// the bound away.
    #[schema(title = "How much a text field takes")]
    #[map(default)]
    #[form(form = OoInputs)]
    pub limits: OoInputs,
    /// `[oo.assets]`: read by the web page's bootstrap, before the app runs.
    #[schema(title = "What a web page fetches")]
    #[map(default)]
    #[form(form = OoAssets)]
    pub assets: OoAssets,
    /// `[oo.agents]`: agents added by hand and the origins a web page may reach.
    #[schema(title = "Agents added by hand")]
    #[map(default)]
    #[form(form = OoAgents)]
    pub agents: OoAgents,
    /// `[oo.secret_prompts]`: deployment roots, kept on each frontend.
    #[schema(title = "Secret prompts")]
    #[map(default)]
    #[form(form = OoSecretPrompts)]
    pub secret_prompts: OoSecretPrompts,
    /// `[oo.notices]`: what to tell a person while no window of the app is looked at.
    #[schema(title = "Notices while you are away")]
    #[map(default)]
    #[form(form = OoNotices)]
    pub notices: OoNotices,
}

impl OoSettings {
    /// Reads `[oo]` settings from JSON, including the relationships between chat widths.
    ///
    /// # Errors
    ///
    /// Names an invalid setting when the object has an unknown field or an out-of-bounds value.
    pub fn from_json<'de>(value: impl serde::Deserializer<'de>) -> Result<Self, String> {
        let settings: Self = crate::directorates::m::records::from_json(value)?;
        let chat = &settings.chat;
        if !(chat.min_width..=chat.max_width).contains(&chat.width) {
            return Err("oo.chat.width must be between min_width and max_width".to_owned());
        }
        Ok(settings)
    }
}

/// `#[map(with = ..)]` of [`Bootstrap::oo`](super::Bootstrap::oo): a Rust program keeps the table
/// as it was written and leaves its keys to the app, and its schema is [`OoSettings`]'.
pub(super) mod as_written {
    pub(crate) use guatiao_serde::adapt::{from_value, to_value_in};

    pub(crate) fn kind(alloc: guatiao::Alloc) -> guatiao::schema::KindBuilder {
        <super::OoSettings as guatiao::Schema>::kind(alloc)
    }
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use super::*;

    fn defaults() -> serde_json::Value {
        crate::directorates::m::records::to_json(&OoSettings::default()).unwrap()
    }

    /// Every `[oo.TABLE] KEY` of a document is one the declaration knows, at its default.
    fn says_the_defaults(document: &serde_json::Value, what: &str) {
        let defaults = defaults();
        let oo = document["oo"].as_object().expect(what);
        for (table, keys) in oo {
            for (key, value) in keys.as_object().expect(what) {
                let known = crate::settings::schema(&format!("oo.{table}.{key}"));
                assert!(known.is_some(), "{what}: oo.{table}.{key} is not declared");
                if let Some(default) = defaults[table].get(key) {
                    let same = default == value || default.as_f64() == value.as_f64();
                    assert!(same, "{what}: oo.{table}.{key} is {value}, not {default}");
                }
            }
        }
    }

    fn repository(path: &str) -> String {
        std::fs::read_to_string(
            Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("../..")
                .join(path),
        )
        .unwrap()
    }

    #[test]
    fn the_example_and_the_docs_show_the_defaults_as_they_say() {
        let example = crate::bootstrap::format::parse(
            Path::new("ai6.cfg"),
            &repository("examples/config/ai6.cfg"),
        )
        .unwrap();
        let example = serde_json::to_value(guatiao_serde::Serializable::from(&example)).unwrap();
        says_the_defaults(&example, "examples/config/ai6.cfg");
        let read = OoSettings::from_value(&guatiao_serde::from_serde(&example["oo"]).unwrap());
        assert!(read.is_ok(), "{read:?}");

        let docs = repository("docs/clients.md");
        let start = docs.find("```toml\n[unex]\nurl =").expect("the sample") + "```toml\n".len();
        let sample = &docs[start..];
        let sample = &sample[..sample.find("```").unwrap()];
        let sample: serde_json::Value = toml::from_str(sample).unwrap();
        says_the_defaults(&sample, "docs/clients.md");
    }

    #[test]
    fn what_cannot_mean_anything_is_refused_and_the_rest_reads() {
        let read = |text: &str| -> Result<OoSettings, String> {
            crate::directorates::m::records::from_toml(text)
        };
        let set =
            read("[chat]\nwidth = 500\n[refresh]\noverview = 0\n[pages]\naudit = 500\n").unwrap();
        assert_eq!(set.chat.width, 500.0);
        assert_eq!(set.refresh.overview, Seconds::new(0));
        assert_eq!(set.pages.audit, 500);
        assert_eq!(set.pages.timeline, OoPages::default().timeline);
        for (refused, key) in [
            ("[chat]\nwidth = 0\n", "chat.width"),
            ("[chat]\nconnect_timeout = -1\n", "chat.connect_timeout"),
            ("[pages]\naudit = 0\n", "pages.audit"),
            ("[refresh]\nruns = -1\n", "refresh.runs"),
            ("[chat]\nno_such = 1\n", "no_such"),
        ] {
            let refusal = read(refused).unwrap_err();
            assert!(refusal.contains(key), "{refused}: {refusal}");
        }
    }

    #[test]
    fn every_theme_there_was_is_a_look_and_a_mode() {
        for (theme, look, mode) in [
            ("night-ops", OoLook::Office, OoMode::Dark),
            ("light", OoLook::Office, OoMode::Light),
            ("classic", OoLook::Dossier, OoMode::Light),
            ("dusk", OoLook::Dossier, OoMode::Dark),
            ("black-ops", OoLook::BlackOps, OoMode::Dark),
            ("red-file", OoLook::RedFile, OoMode::Dark),
            ("system", OoLook::Office, OoMode::System),
        ] {
            let (is_look, is_mode) = look_and_mode(theme).unwrap();
            let written = format!("[appearance]\nlook = \"{is_look}\"\nmode = \"{is_mode}\"\n");
            let read: OoSettings = crate::directorates::m::records::from_toml(&written).unwrap();
            assert_eq!(
                (read.appearance.look, read.appearance.mode),
                (look, mode),
                "{theme}"
            );
        }
        assert_eq!(look_and_mode("office"), None);
    }

    #[test]
    fn notices_are_off_until_a_person_turns_a_kind_on() {
        let read = |text: &str| -> Result<OoSettings, String> {
            crate::directorates::m::records::from_toml(text)
        };
        let none = read("").unwrap().notices;
        assert!(!none.approvals && !none.answers);
        let one = read("[notices]\napprovals = true\n").unwrap().notices;
        assert!(one.approvals && !one.answers);
        let other = read("[notices]\nanswers = true\n").unwrap().notices;
        assert!(!other.approvals && other.answers);
        let refusal = read("[notices]\nrequest_text = true\n").unwrap_err();
        assert!(refusal.contains("request_text"), "{refusal}");
    }
    #[test]
    fn every_key_has_a_title_a_default_and_its_unit_and_a_form_that_fits() {
        crate::directorates::m::records::oo_settings_form().unwrap();
        let schema = serde_json::to_value(guatiao_serde::Serializable::from(
            &crate::settings::schema("oo").unwrap(),
        ))
        .unwrap();
        let tables = schema["properties"].as_object().unwrap();
        assert_eq!(tables.len(), 13);
        for (table, node) in tables {
            assert!(node["title"].is_string(), "{table}");
            for (key, field) in node["properties"].as_object().unwrap() {
                assert!(field["title"].is_string(), "{table}.{key}");
                let default = field.get("default").is_some()
                    || field["description"]
                        .as_str()
                        .unwrap_or_default()
                        .contains("Default:");
                assert!(default, "{table}.{key}: {field}");
            }
        }
        let seconds = &tables["refresh"]["properties"]["runs"];
        assert_eq!(seconds["format"], "seconds", "{seconds}");
        assert_eq!(seconds["minimum"], 0.0, "{seconds}");
        let positive = &tables["controls"]["properties"]["poll"];
        assert_eq!(positive["format"], "seconds", "{positive}");
        assert!(positive["minimum"].as_f64().unwrap() > 0.0, "{positive}");
        assert_eq!(tables["pages"]["properties"]["audit"]["minimum"], 1);
    }
}
