//! The bounds and pace of Universal Exports that the `unex` record sets, one table per area:
//! `[gateway]`, `[controls]`, `[timeline]`, `[search]`, `[attach]`, `[login]` and `[text]`. Each default is the value
//! applied when the record says nothing, and the record applies at restart.
//!
//! Counts and sizes are [`Limit`]s and ceilings on durations are [`TimeLimit`]s: `null` (or
//! `"none"` in TOML) takes the bound away. Other durations are [`Seconds`], whole or
//! fractional.

use guatiao::{FromValue, Schema, ToValue};

use crate::bounds::{Limit, Seconds, TimeLimit};
use crate::station::settings_status::SettingsNotice;

const KIB: u64 = 1024;
const MIB: u64 = 1024 * 1024;
const DAY: u64 = 24 * 60 * 60;

/// Every table of the `unex` record that bounds or paces the gateway.
#[non_exhaustive]
#[derive(Clone, Debug, Default, PartialEq)]
pub struct UnexLimits {
    /// `[gateway]`: live Runs, connections and frames.
    pub gateway: UnexGatewayLimits,
    /// `[controls]`: the operator controls waiting for a Station.
    pub controls: ControlLimits,
    /// `[timeline]`: a Mission's timeline pages.
    pub timeline: UnexTimelineLimits,
    /// `[search]`: searching Missions.
    pub search: UnexSearchLimits,
    /// `[attach]`: people attached to a Run through the gateway.
    pub attach: UnexAttachLimits,
    /// `[login]`: how password and key tries are told apart and counted.
    pub login: LoginTable,
    /// `[text]`: the longest single request fields.
    pub text: TextLimits,
    /// `[pairing]`: operator pairing requests relayed through the gateway.
    pub pairing: UnexPairingLimits,
    /// `[liaison]`: waits and pages of the links to other gateways.
    pub liaison: UnexLiaisonLimits,
    /// `[secret_prompts]`: the device keys of the people who answer secret prompts.
    pub secret_prompts: UnexSecretPromptLimits,
    /// `[relay]`: how gateways sharing a Registry send each other mail and frames.
    pub relay: UnexRelayLimits,
    /// `[moved_credentials]`: the sweep of credentials the gateway moved out of pool records.
    pub moved_credentials: UnexMovedCredentialLimits,
    /// `[account_sign_ins]`: sign-ins to pool accounts that people run from their screen.
    pub account_sign_ins: UnexAccountSignInLimits,
    /// `[negotiate]`: single sign-on with the browser's own Kerberos ticket.
    pub negotiate: UnexNegotiate,
}

/// `[gateway]`.
#[non_exhaustive]
#[derive(Clone, Debug, PartialEq, Eq, ToValue, FromValue, Schema, coqui_builder::Describe)]
#[map(deny_unknown_fields)]
pub struct UnexGatewayLimits {
    /// Live Runs.
    #[schema(title = "Live Runs")]
    #[map(default = UnexGatewayLimits::default().runs)]
    #[builder(rank = "descending")]
    pub runs: Limit,
    /// Runs the Mission board lists from the Registry's records, the most recently updated
    /// ones; a Run still live is always listed.
    #[schema(title = "Runs on the Mission board")]
    #[map(default = UnexGatewayLimits::default().board_runs)]
    #[builder(rank = "descending")]
    pub board_runs: Limit,
    /// Simultaneous browser connections to one Run.
    #[schema(title = "Browser connections per Run")]
    #[map(default = UnexGatewayLimits::default().clients_per_run)]
    #[builder(rank = "descending")]
    pub clients_per_run: Limit,
    /// Value frames kept per Run for a client that joins late.
    #[schema(title = "Frames kept for a late client")]
    #[map(default = UnexGatewayLimits::default().scrollback_events)]
    #[builder(rank = "descending")]
    pub scrollback_events: Limit,
    /// Bytes of one WebSocket or ingress frame. A Station is told at registration how much terminal
    /// output that leaves room for, and splits longer output to fit.
    #[schema(title = "Largest frame", format = "bytes")]
    #[map(default = UnexGatewayLimits::default().frame_bytes)]
    #[builder(rank = "descending")]
    pub frame_bytes: Limit,
    /// Browser input frames accepted per connection per second.
    #[schema(title = "Browser input frames a second")]
    #[map(default = UnexGatewayLimits::default().input_frames_per_second)]
    #[builder(rank = "descending")]
    pub input_frames_per_second: Limit,
    /// Input waiting at once for each Station (and for the Runs no Station holds), at least 1; `[unex.relay] mail_per_addressee` bounds it as well.
    #[schema(title = "Queue to the Stations")]
    #[map(default = UnexGatewayLimits::default().input_queue)]
    pub input_queue: u64,
    /// Capacity of each per-Run viewer queue, at least 1.
    #[schema(title = "Queue per Run viewer")]
    #[map(default = UnexGatewayLimits::default().fanout)]
    pub fanout: u64,
    /// Bytes the gateway may hold in buffers across every Run and connection; the configuration
    /// is refused when its limits could exceed it.
    #[schema(title = "All the gateway's buffers", format = "bytes")]
    #[map(default = UnexGatewayLimits::default().buffer_budget_bytes)]
    #[builder(rank = "descending")]
    pub buffer_budget_bytes: Limit,
    /// Browser connections the gateway keeps slots for; the configuration is refused when its
    /// Runs times connections per Run could exceed it.
    #[schema(title = "Browser connection slots")]
    #[map(default = UnexGatewayLimits::default().client_slots)]
    #[builder(rank = "descending")]
    pub client_slots: Limit,
    /// Seconds an attach token lives, more than 0.
    #[schema(title = "An attach token lasts")]
    #[map(default = UnexGatewayLimits::default().attach_token_ttl)]
    pub attach_token_ttl: Seconds,
    /// Seconds a terminal write lease lives, more than 0.
    #[schema(title = "A terminal write lease lasts")]
    #[map(default = UnexGatewayLimits::default().write_lease_ttl)]
    pub write_lease_ttl: Seconds,
    /// Characters the Station token holds at least; a smaller value accepts a shorter token.
    #[schema(title = "Shortest Station token", format = "bytes")]
    #[map(default = UnexGatewayLimits::default().station_token_min_bytes)]
    #[builder(rank = "ascending")]
    pub station_token_min_bytes: u64,
    /// Bytes of the public origin.
    #[schema(title = "Longest public origin", format = "bytes")]
    #[map(default = UnexGatewayLimits::default().origin_bytes)]
    #[builder(rank = "descending")]
    pub origin_bytes: Limit,
    /// Seconds a sign-in that names no lifetime gets, and each of its renewals gives from then, more
    /// than 0 and within `access_token_max_ttl`. Longer: a stolen token works that long.
    #[schema(title = "A sign-in lasts")]
    #[map(default = UnexGatewayLimits::default().access_token_ttl)]
    #[builder(rank = "descending")]
    pub access_token_ttl: Seconds,
    /// The longest lifetime a request for a token may name, in seconds; a renewal gives that
    /// lifetime again, within this.
    #[schema(title = "Longest token a request may ask for")]
    #[map(default = UnexGatewayLimits::default().access_token_max_ttl)]
    #[builder(rank = "descending")]
    pub access_token_max_ttl: TimeLimit,
    /// Seconds a sign-in may go without a renewal before it ends; each renewal, which an open app
    /// makes while its person works, moves the deadline on. A token lasts the shorter of this and
    /// `access_token_ttl`. `"none"` turns the idle limit off.
    #[schema(title = "Idle sign-in ends after")]
    #[map(default = UnexGatewayLimits::default().session_idle)]
    #[builder(rank = "descending")]
    pub session_idle: TimeLimit,
    /// How long renewing keeps a sign-in going, in seconds from when it was made; the password is not
    /// asked again until then. `0` turns renewal off, `"none"` (the default) lets it run on while the
    /// person keeps working.
    #[schema(title = "Longest renewed sign-in")]
    #[map(default = UnexGatewayLimits::default().session_max)]
    #[builder(rank = "descending")]
    pub session_max: TimeLimit,
    /// Whether a browser's sign-in also gets an HttpOnly cookie, so a reload signs it back in up
    /// to `session_max` after signing in; with `false`, or `session_max` at `0`, a sign-in lives
    /// in the app's memory alone.
    #[schema(title = "Keep a browser's sign-in in a cookie")]
    #[map(default = UnexGatewayLimits::default().session_cookie)]
    pub session_cookie: bool,
    /// Seconds between audit records of one person's reads of one resource allowed only by one
    /// compartment; the app polls, so `0` writes one for every read.
    #[schema(title = "Between audit records of a compartment read")]
    #[map(default = UnexGatewayLimits::default().compartment_audit)]
    #[builder(rank = "descending")]
    pub compartment_audit: Seconds,
    /// Seconds `GET /ready` keeps its answer, so a probe asks the Registry no more often than that;
    /// `0` asks for every probe.
    #[schema(title = "The readiness answer is kept")]
    #[map(default = UnexGatewayLimits::default().ready_answer_life)]
    pub ready_answer_life: Seconds,
    /// Bytes the write buffer of a browser's socket holds at least, whatever `frame_bytes`
    /// (it holds twice that when that is more).
    #[schema(title = "Smallest socket write buffer", format = "bytes")]
    #[map(default = UnexGatewayLimits::default().socket_buffer_bytes)]
    pub socket_buffer_bytes: Limit,
    /// Browser Noise keys one sign-in may pair.
    #[schema(title = "Browser keys per sign-in")]
    #[map(default = UnexGatewayLimits::default().browser_keys_per_sign_in)]
    #[builder(rank = "descending")]
    pub browser_keys_per_sign_in: Limit,
    /// Browser links served at once that have proven a paired key.
    #[schema(title = "Proven browser links at once")]
    #[map(default = UnexGatewayLimits::default().browser_links)]
    #[builder(rank = "descending")]
    pub browser_links: Limit,
    /// Browser links held at once that have not yet proven a paired key. They never take a
    /// place from a proven link, so strangers cannot starve a signed-in browser.
    #[schema(title = "Unproven browser links at once")]
    #[map(default = UnexGatewayLimits::default().browser_unproven_links)]
    #[builder(rank = "descending")]
    pub browser_unproven_links: Limit,
    /// Unproven browser links one client address may hold at once. Behind a front proxy the
    /// address is the one `client_address_header` names.
    #[schema(title = "Unproven browser links per address")]
    #[map(default = UnexGatewayLimits::default().browser_unproven_per_address)]
    #[builder(rank = "descending")]
    pub browser_unproven_per_address: Limit,
    /// Proven browser links one sign-in may hold at once.
    #[schema(title = "Browser links per sign-in")]
    #[map(default = UnexGatewayLimits::default().browser_links_per_sign_in)]
    #[builder(rank = "descending")]
    pub browser_links_per_sign_in: Limit,
    /// Seconds a browser link has, from its first byte, to prove its key and name its sign-in
    /// before it is dropped; one deadline for the whole of it. Longer: an unproven link is held that long.
    #[schema(title = "A browser link must prove itself within")]
    #[map(default = UnexGatewayLimits::default().browser_proof_wait)]
    #[builder(rank = "descending")]
    pub browser_proof_wait: Seconds,
    /// Streams one browser link can open at once.
    #[schema(title = "Streams per browser link")]
    #[map(default = UnexGatewayLimits::default().browser_streams)]
    #[builder(rank = "descending")]
    pub browser_streams: Limit,
    /// Station links served at once that have proved the key their Station enrolled. A Station
    /// holds one: a new link of the same Station takes the place of its old one.
    #[schema(title = "Proven Station links at once")]
    #[map(default = UnexGatewayLimits::default().station_links)]
    #[builder(rank = "descending")]
    pub station_links: Limit,
    /// Station links held at once that have not yet proved a key. They never take a place from a
    /// proven link.
    #[schema(title = "Unproven Station links at once")]
    #[map(default = UnexGatewayLimits::default().station_unproven_links)]
    #[builder(rank = "descending")]
    pub station_unproven_links: Limit,
    /// Seconds a Station link has, from its first byte, to prove its key and name its Station
    /// before it is dropped; one deadline for the whole of it.
    #[schema(title = "A Station link must prove itself within")]
    #[map(default = UnexGatewayLimits::default().station_proof_wait)]
    #[builder(rank = "descending")]
    pub station_proof_wait: Seconds,
    /// Seconds between the gateway's checks that a Station's link may still be served: that its
    /// key is still the one enrolled and that no newer link of the Station has taken its place.
    /// A link that fails the check ends within this time.
    #[schema(title = "Check a Station link every")]
    #[map(default = UnexGatewayLimits::default().station_recheck)]
    #[builder(rank = "descending")]
    pub station_recheck: Seconds,
    /// Seconds the gateway's copy of the Station enrolments may go without a successful read of
    /// the Registry before every Station link it serves ends: a link is served only on what the
    /// Registry said lately. At least `station_recheck`. Longer: an older answer is served on.
    #[schema(title = "A Station link needs a Registry read within")]
    #[map(default = UnexGatewayLimits::default().station_link_staleness)]
    #[builder(rank = "descending")]
    pub station_link_staleness: Seconds,
    /// Seconds between the gateway's heartbeats on a Station link; a link that answers none
    /// within `station_link_heartbeat_misses` of them is taken as lost and ends.
    #[schema(title = "Heartbeat on a Station link")]
    #[map(default = UnexGatewayLimits::default().station_link_heartbeat)]
    pub station_link_heartbeat: Seconds,
    /// Heartbeats a Station link may miss before it is taken as lost.
    #[schema(title = "Heartbeats a Station link may miss")]
    #[map(default = UnexGatewayLimits::default().station_link_heartbeat_misses)]
    pub station_link_heartbeat_misses: u32,
    /// Links of Stations' nodes held at once (`[node] dial = ["gateway"]`), through which a Station's
    /// host is reached. A node holds one: a new link of the same Station's node takes the place of
    /// its old one. They are checked and kept by the `station_*` settings above.
    #[schema(title = "Links of Stations' nodes at once")]
    #[map(default = UnexGatewayLimits::default().node_links)]
    #[builder(rank = "descending")]
    pub node_links: Limit,
    /// Streams to Stations' nodes this gateway carries at once, each joined to one a Station or a
    /// person opened; one past it is refused.
    #[schema(title = "Streams to nodes at once")]
    #[map(default = UnexGatewayLimits::default().node_joins)]
    #[builder(rank = "descending")]
    pub node_joins: Limit,
    /// Streams to Stations' nodes one Station, or one person, may hold at once. A link carries at
    /// most 16 of them whatever this says.
    #[schema(title = "Streams to nodes for each asker")]
    #[map(default = UnexGatewayLimits::default().node_joins_per_opener)]
    #[builder(rank = "descending")]
    pub node_joins_per_opener: Limit,
    /// Seconds between the gateway's checks, for each person who enrolled a Bohío client key and
    /// holds a grant to a Station's node, that the person still holds `station.host` on that
    /// Station. A person's key is accepted by a node only while the latest check says yes.
    #[schema(title = "Check who may reach a Station's host every")]
    #[map(default = UnexGatewayLimits::default().host_recheck)]
    pub host_recheck: Seconds,
    /// Seconds a check that a person holds `station.host` stands once the gateway made it; a
    /// node refuses the person's keys when the newest answer is older. At least `host_recheck`.
    #[schema(title = "A check of who may reach a Station's host stands for")]
    #[map(default = UnexGatewayLimits::default().host_answer_life)]
    pub host_answer_life: Seconds,
    /// Seconds a Bohío client key a person enrolled waits for a node to see it complete a
    /// handshake, which proves its holder has the private key; an enrolment not proved by then
    /// lapses.
    #[schema(title = "A Bohío client key must prove itself within")]
    #[map(default = UnexGatewayLimits::default().bohio_key_proof_wait)]
    pub bohio_key_proof_wait: Seconds,
    /// Bohío client keys one person may hold at once, pending and proved; one past it is refused.
    #[schema(title = "Bohío client keys one person may hold")]
    #[map(default = UnexGatewayLimits::default().host_keys_per_person)]
    pub host_keys_per_person: u32,
    /// Seconds a person's request that a Station's host run a repair waits for the Headquarters
    /// Station's answer; an install and its health wait are part of it.
    #[schema(title = "A repair of a Station's host may take")]
    #[map(default = UnexGatewayLimits::default().host_act_wait)]
    pub host_act_wait: Seconds,
    /// Requests for a Station's host that wait for an answer at once through one gateway; a
    /// request past it is refused with a wait.
    #[schema(title = "Repairs of Station hosts waiting at once")]
    #[map(default = UnexGatewayLimits::default().host_acts_waiting)]
    #[builder(rank = "descending")]
    pub host_acts_waiting: Limit,
    /// The Bohío permissions the gateway grants, on the node of another Station's host, to each Station
    /// that manages a Theater whose `access` names that host (`access = { station = "<id>" }`),
    /// written when the Theater is stored and taken away when it is removed or changes. An exec or a
    /// shell is judged by the policy in force as a grant a person makes is.
    #[schema(title = "Permissions of a Station on a Theater's host")]
    #[map(default = UnexGatewayLimits::default().theater_grant)]
    pub theater_grant: Vec<String>,
    /// The directories the file operations of those grants reach.
    #[schema(title = "Directories of a Station on a Theater's host")]
    #[map(default = UnexGatewayLimits::default().theater_grant_roots)]
    pub theater_grant_roots: Vec<String>,
    /// Attach tokens, connection tickets and socket opens one client address may try in a
    /// minute (an IPv6 address counts as its /64 network), at least 1. A try
    /// past it is refused with a wait, whatever it names.
    #[schema(title = "Attach tries from one address")]
    #[map(default = UnexGatewayLimits::default().attach_tries)]
    pub attach_tries: u64,
    /// Requests to `/v1/mcp` per person in one minute across all credentials and gateways.
    /// Default: the `assistant.external.tool_calls_per_minute` setting (120).
    #[schema(title = "Outside assistant requests a minute per person")]
    pub mcp_requests_per_minute: Option<u64>,
    /// Seconds a request to read an account's usage waits for a Station's answer, more than 0;
    /// past it the person is told the read is still asked for, and the answer shows later.
    #[schema(title = "A usage read waits")]
    #[map(default = UnexGatewayLimits::default().usage_wait)]
    pub usage_wait: Seconds,
    /// Seconds the link key another host's gateway recorded still counts, more than 0. Past it that
    /// host is taken as retired, and a different key there is no longer reported. Read when a
    /// gateway starts.
    #[schema(title = "Another gateway's link key counts for")]
    #[map(default = UnexGatewayLimits::default().link_key_kept)]
    #[builder(rank = "ascending")]
    pub link_key_kept: Seconds,
}

impl Default for UnexGatewayLimits {
    fn default() -> Self {
        Self {
            runs: Limit::at(16),
            board_runs: Limit::at(2_000),
            clients_per_run: Limit::at(12),
            scrollback_events: Limit::at(64),
            frame_bytes: Limit::at(256 * KIB),
            input_frames_per_second: Limit::at(40),
            input_queue: 64,
            fanout: 8,
            buffer_budget_bytes: Limit::at(512 * MIB),
            client_slots: Limit::at(100_000),
            attach_token_ttl: Seconds::new(300),
            write_lease_ttl: Seconds::new(30),
            station_token_min_bytes: 32,
            origin_bytes: Limit::at(2048),
            access_token_ttl: Seconds::new(3_600),
            access_token_max_ttl: TimeLimit::secs(DAY),
            session_idle: TimeLimit::secs(1_800),
            session_max: TimeLimit::UNBOUNDED,
            session_cookie: true,
            compartment_audit: Seconds::new(60),
            ready_answer_life: Seconds::new(5),
            socket_buffer_bytes: Limit::at(256 * KIB),
            browser_keys_per_sign_in: Limit::at(16),
            browser_links: Limit::at(64),
            browser_unproven_links: Limit::at(8),
            browser_unproven_per_address: Limit::at(2),
            browser_links_per_sign_in: Limit::at(4),
            browser_proof_wait: Seconds::new(10),
            browser_streams: Limit::at(8),
            station_links: Limit::at(64),
            station_unproven_links: Limit::at(8),
            station_proof_wait: Seconds::new(10),
            station_recheck: Seconds::new(1),
            station_link_staleness: Seconds::new(3),
            station_link_heartbeat: Seconds::new(15),
            station_link_heartbeat_misses: 3,
            node_links: Limit::at(64),
            node_joins: Limit::at(32),
            node_joins_per_opener: Limit::at(8),
            host_recheck: Seconds::new(10),
            host_answer_life: Seconds::new(60),
            bohio_key_proof_wait: Seconds::new(600),
            host_keys_per_person: 8,
            host_act_wait: Seconds::new(180),
            host_acts_waiting: Limit::at(16),
            theater_grant: ["info", "fs.read", "fs.write", "exec", "shell"]
                .map(str::to_owned)
                .to_vec(),
            theater_grant_roots: vec!["/".to_owned()],
            attach_tries: 60,
            mcp_requests_per_minute: None,
            usage_wait: Seconds::new(20),
            link_key_kept: Seconds::new(30 * DAY),
        }
    }
}

/// `[controls]`.
#[non_exhaustive]
#[derive(Clone, Debug, PartialEq, Eq, ToValue, FromValue, Schema, coqui_builder::Describe)]
#[map(deny_unknown_fields)]
pub struct ControlLimits {
    /// Controls held for status reads and replays; past it the oldest closed one goes, or the control
    /// is refused.
    #[schema(title = "Controls held")]
    #[map(default = ControlLimits::default().controls)]
    #[builder(rank = "descending")]
    pub controls: Limit,
    /// Controls one Station may have open.
    #[schema(title = "Open controls per Station")]
    #[map(default = ControlLimits::default().pending_per_station)]
    #[builder(rank = "descending")]
    pub pending_per_station: Limit,
    /// Seconds an open control waits for its Station before it expires.
    #[schema(title = "An open control waits")]
    #[map(default = ControlLimits::default().ttl)]
    #[builder(rank = "descending")]
    pub ttl: Seconds,
    /// Seconds a Station's poll waits for a control when it names no wait.
    #[schema(title = "A Station's poll waits")]
    #[map(default = ControlLimits::default().poll_wait)]
    pub poll_wait: Seconds,
    /// The longest wait a Station's poll may ask for, in seconds.
    #[schema(title = "Longest poll a Station may ask for")]
    #[map(default = ControlLimits::default().max_poll_wait)]
    #[builder(rank = "descending")]
    pub max_poll_wait: TimeLimit,
    /// Bytes of an idempotency key.
    #[schema(title = "Longest idempotency key", format = "bytes")]
    #[map(default = ControlLimits::default().idempotency_key_bytes)]
    #[builder(rank = "descending")]
    pub idempotency_key_bytes: Limit,
    /// Characters of an operator's reason; longer text is cut.
    #[schema(title = "Longest operator reason")]
    #[map(default = ControlLimits::default().reason_chars)]
    #[builder(rank = "descending")]
    pub reason_chars: Limit,
}

impl Default for ControlLimits {
    fn default() -> Self {
        Self {
            controls: Limit::at(1_024),
            pending_per_station: Limit::at(64),
            ttl: Seconds::new(120),
            poll_wait: Seconds::new(1),
            max_poll_wait: TimeLimit::secs(25),
            idempotency_key_bytes: Limit::at(128),
            reason_chars: Limit::at(512),
        }
    }
}

/// `[attach]`: people attached to a Run through the gateway.
#[non_exhaustive]
#[derive(Clone, Debug, PartialEq, Eq, ToValue, FromValue, Schema, coqui_builder::Describe)]
#[map(deny_unknown_fields)]
pub struct UnexAttachLimits {
    /// People attached to one Run at once, per gateway.
    #[schema(title = "People attached to a Run")]
    #[map(default = UnexAttachLimits::default().clients)]
    #[builder(rank = "descending")]
    pub clients: Limit,
    /// Requests of attached people waiting for their Station to take them, for each Station.
    /// With a shared Registry, `[unex.relay] mail_per_addressee` also bounds the Station's mail,
    /// and commands expire unread after `[unex.relay] mail_ttl`.
    #[schema(title = "Requests waiting for a Station")]
    #[map(default = UnexAttachLimits::default().queue)]
    #[builder(rank = "descending")]
    pub queue: Limit,
    /// Frames queued for one attached person's socket; one who falls further behind is let go and may
    /// attach again.
    #[schema(title = "Frames queued for one person")]
    #[map(default = UnexAttachLimits::default().backlog)]
    #[builder(rank = "descending")]
    pub backlog: Limit,
    /// Bytes of one prompt.
    #[schema(title = "Longest prompt", format = "bytes")]
    #[map(default = UnexAttachLimits::default().prompt_bytes)]
    #[builder(rank = "descending")]
    pub prompt_bytes: Limit,
    /// Bytes a frame may hold beyond the largest prompt written out in JSON (six bytes for each byte
    /// of the prompt, at worst): what a hello, an answer or any other frame needs.
    #[schema(title = "Slack of a frame", format = "bytes")]
    #[map(default = UnexAttachLimits::default().frame_slack)]
    pub frame_slack: Limit,
    /// Bytes the socket takes of one frame before it is closed. A frame past what a prompt within
    /// `prompt_bytes` takes, and within this, is answered with an error and the socket stays open.
    #[schema(title = "Largest frame the socket takes", format = "bytes")]
    #[map(default = UnexAttachLimits::default().socket_bytes)]
    #[builder(rank = "descending")]
    pub socket_bytes: Limit,
    /// Seconds a socket may take to say who it is.
    #[schema(title = "Longest wait for a hello")]
    #[map(default = UnexAttachLimits::default().hello_timeout)]
    pub hello_timeout: Seconds,
    /// The longest wait a Station's poll for requests may ask for, in seconds.
    #[schema(title = "Longest poll a Station may ask for")]
    #[map(default = UnexAttachLimits::default().max_wait)]
    pub max_wait: Seconds,
    /// Seconds a Station's poll waits when it names no wait.
    #[schema(title = "A Station's poll waits")]
    #[map(default = UnexAttachLimits::default().poll_wait)]
    pub poll_wait: Seconds,
    /// Seconds between looks at whether an attached person's sign-in and right to converse stand; one
    /// who no longer holds them stops receiving.
    #[schema(title = "Sign-in and role checked every")]
    #[map(default = UnexAttachLimits::default().recheck_every)]
    pub recheck_every: Seconds,
    /// Seconds a detach waits for the Station to answer the prompts the person made just before it,
    /// so a prompt followed at once by a detach is not lost; one still unanswered when it ends is
    /// told as an error. `none` waits until the Station answers.
    #[schema(title = "Detach waits for the Station")]
    #[map(default = UnexAttachLimits::default().detach_wait)]
    #[builder(rank = "descending")]
    pub detach_wait: TimeLimit,
    /// Turns one page of a person's conversation with a charge holds.
    #[schema(title = "Turns on a page of a charge's chat")]
    #[map(default = UnexAttachLimits::default().conversation_turns)]
    #[builder(rank = "descending")]
    pub conversation_turns: Limit,
}

impl Default for UnexAttachLimits {
    fn default() -> Self {
        Self {
            clients: Limit::at(16),
            queue: Limit::at(256),
            backlog: Limit::at(1_024),
            prompt_bytes: Limit::at(16 * KIB),
            frame_slack: Limit::at(4 * KIB),
            socket_bytes: Limit::at(MIB),
            hello_timeout: Seconds::new(10),
            max_wait: Seconds::new(25),
            poll_wait: Seconds::new(1),
            recheck_every: Seconds::new(30),
            detach_wait: TimeLimit::secs(30),
            conversation_turns: Limit::at(20),
        }
    }
}

/// `[timeline]`.
#[non_exhaustive]
#[derive(Clone, Debug, PartialEq, Eq, ToValue, FromValue, Schema, coqui_builder::Describe)]
#[map(deny_unknown_fields)]
pub struct UnexTimelineLimits {
    /// Items in a page when the request names no limit, at least 1.
    #[schema(title = "Items in a page")]
    #[map(default = UnexTimelineLimits::default().page)]
    pub page: u64,
    /// The most items a page may ask for.
    #[schema(title = "Most items a page may ask for")]
    #[map(default = UnexTimelineLimits::default().max_page)]
    #[builder(rank = "descending")]
    pub max_page: Limit,
    /// Characters of one item's text; longer text is cut.
    #[schema(title = "Longest item text")]
    #[map(default = UnexTimelineLimits::default().text_chars)]
    #[builder(rank = "descending")]
    pub text_chars: Limit,
    /// Records in a page of the audit log when the request names no limit, at least 1.
    #[schema(title = "Audit records in a page")]
    #[map(default = UnexTimelineLimits::default().audit_page)]
    pub audit_page: u64,
    /// The most records a page of the audit log may ask for.
    #[schema(title = "Most audit records a page may ask for")]
    #[map(default = UnexTimelineLimits::default().max_audit_page)]
    #[builder(rank = "descending")]
    pub max_audit_page: Limit,
    /// Audit records one request reads to fill a page: past it the answer stops and gives the
    /// cursor to go on from.
    #[schema(title = "Audit records read for a page")]
    #[map(default = UnexTimelineLimits::default().audit_scan)]
    #[builder(rank = "descending")]
    pub audit_scan: Limit,
    /// Items the attention summary lists; past it the oldest go, and the summary says so.
    #[schema(title = "Attention items listed")]
    #[map(default = UnexTimelineLimits::default().attention_items)]
    pub attention_items: Limit,
    /// How far back, in seconds, the attention summary looks for a condition that has since
    /// passed, such as a refused configuration a later revision replaced. `"none"` looks as far
    /// as the audit log goes.
    #[schema(title = "Past conditions the attention summary shows")]
    #[map(default = UnexTimelineLimits::default().attention_history)]
    pub attention_history: TimeLimit,
    /// Missions whose briefs one brief or tasks read looks at, the ones that changed last first;
    /// the rest are counted and the answer says it is incomplete.
    #[schema(title = "Mission briefs read for a brief")]
    #[map(default = UnexTimelineLimits::default().attention_reads)]
    pub attention_reads: Limit,
}

impl Default for UnexTimelineLimits {
    fn default() -> Self {
        Self {
            page: 50,
            max_page: Limit::at(200),
            text_chars: Limit::at(256),
            audit_page: 100,
            max_audit_page: Limit::at(500),
            audit_scan: Limit::at(10_000),
            attention_items: Limit::at(100),
            attention_history: TimeLimit::secs(7 * DAY),
            attention_reads: Limit::at(500),
        }
    }
}

/// `[search]`: how many Missions a search returns and how much of the Registry it reads.
#[non_exhaustive]
#[derive(Clone, Debug, PartialEq, Eq, ToValue, FromValue, Schema, coqui_builder::Describe)]
#[map(deny_unknown_fields)]
pub struct UnexSearchLimits {
    /// Missions in a page when the request names no limit, at least 1.
    #[schema(title = "Missions in a page")]
    #[map(default = UnexSearchLimits::default().page)]
    pub page: u64,
    /// The most Missions a page may ask for.
    #[schema(title = "Most Missions a page may ask for")]
    #[map(default = UnexSearchLimits::default().max_page)]
    #[builder(rank = "descending")]
    pub max_page: Limit,
    /// The most briefs one search reads from the Registry; a Mission beyond them is not found.
    #[schema(title = "Briefs one search reads")]
    #[map(default = UnexSearchLimits::default().scan)]
    #[builder(rank = "descending")]
    pub scan: Limit,
    /// The most bytes any one search filter may carry.
    #[schema(title = "Longest search filter", format = "bytes")]
    #[map(default = UnexSearchLimits::default().filter_bytes)]
    #[builder(rank = "descending")]
    pub filter_bytes: Limit,
}

impl Default for UnexSearchLimits {
    fn default() -> Self {
        Self {
            page: 25,
            max_page: Limit::at(200),
            scan: Limit::at(20_000),
            filter_bytes: Limit::at(256),
        }
    }
}

/// `[login]`. The tries allowed from one address are the flat `login_tries_per_address`; the
/// rest of the limits on tries are the keys below.
///
/// `address_window`, `name_window` and `forget_every` are kept so that a record that holds them is
/// still read; they no longer do anything (see their docs), and the gateway names each one that differs
/// from its default in a notice.
#[non_exhaustive]
#[derive(Clone, Debug, PartialEq, Eq, ToValue, FromValue, Schema, coqui_builder::Describe)]
#[map(deny_unknown_fields)]
pub struct LoginTable {
    /// Bytes of an account name the tries are counted under; longer names are cut.
    #[schema(title = "Longest account name counted", format = "bytes")]
    #[map(default = LoginTable::default().name_bytes)]
    #[builder(rank = "descending")]
    pub name_bytes: Limit,
    /// No longer used: waiting sign-ins and counts of tries are swept by the clock. Read and named
    /// in a notice when it is not 256.
    #[schema(title = "Tries between sweeps of old counters (no longer used)")]
    #[map(default = LoginTable::default().forget_every)]
    pub forget_every: u64,
    /// No longer counts anything: every try is counted over `window`. Read and named in a notice
    /// when it is not 60 seconds.
    #[schema(title = "One address's tries are counted over (no longer used)")]
    #[map(default = LoginTable::default().address_window)]
    pub address_window: Seconds,
    /// No longer counts anything: every try is counted over `window`. Read and named in a notice
    /// when it is not 600 seconds.
    #[schema(title = "One account name's tries are counted over (no longer used)")]
    #[map(default = LoginTable::default().name_window)]
    pub name_window: Seconds,
    /// Seconds a sign-in that has passed its first step waits for the next one.
    #[schema(title = "A sign-in waits for its next step")]
    #[map(default = LoginTable::default().pending_seconds)]
    #[builder(rank = "descending")]
    pub pending_seconds: Seconds,
    /// Tries at the next step one waiting sign-in allows before it ends; every try is also
    /// counted against the account.
    #[schema(title = "Tries at a waiting sign-in's next step")]
    #[map(default = LoginTable::default().pending_tries)]
    #[builder(rank = "descending")]
    pub pending_tries: u64,
    /// Seconds a sign-in stays fresh enough to replace its person's second factor without a
    /// code from the one they have.
    #[schema(title = "A sign-in may replace a second factor for")]
    #[map(default = LoginTable::default().enrol_fresh_seconds)]
    #[builder(rank = "descending")]
    pub enrol_fresh_seconds: Seconds,
    /// The most certificate pins, and the most certificate-field entries, one account may hold.
    #[schema(title = "Pins one account may hold")]
    #[map(default = LoginTable::default().max_pins)]
    #[builder(rank = "descending")]
    pub max_pins: u64,
    /// Seconds a failed try counts. Every limit below is over this window.
    #[schema(title = "A failed try counts for")]
    #[map(default = LoginTable::default().window)]
    pub window: Seconds,
    /// The failures one address may make at one account in a window.
    #[schema(title = "Failures one address may make at one account")]
    #[map(default = LoginTable::default().per_account)]
    pub per_account: u64,
    /// The failures one IPv6 /48 network may make at any account in a window. One /48 holds
    /// 65,536 /64s, each counted as an address.
    #[schema(title = "Failures one IPv6 /48 network may make")]
    #[map(default = LoginTable::default().per_network)]
    pub per_network: u64,
    /// The failures at one account from everywhere in a window, devices that have signed in as
    /// it apart. Keep it well above what a person makes by mistake: past it the person on a new
    /// device waits until the window passes or an administrator unlocks the account.
    #[schema(title = "Failures at one account from everywhere")]
    #[map(default = LoginTable::default().per_account_all)]
    pub per_account_all: u64,
    /// The failures one device that has signed in as an account may make at it in a window. The
    /// limits above do not touch such a device.
    #[schema(title = "Failures one known device may make")]
    #[map(default = LoginTable::default().per_device)]
    pub per_device: u64,
    /// The failures every visitor whose address is not known may make together in a window.
    #[schema(title = "Failures all visitors of unknown address may make")]
    #[map(default = LoginTable::default().per_unknown)]
    pub per_unknown: u64,
    /// The failures at an account, from anywhere, after which each further try waits longer.
    #[schema(title = "Failures after which tries slow down")]
    #[map(default = LoginTable::default().slow_after)]
    pub slow_after: u64,
    /// Seconds each such try waits longer than the one before.
    #[schema(title = "Seconds each slowed try waits longer")]
    #[map(default = LoginTable::default().slow)]
    pub slow: Seconds,
    /// The longest a slowed try waits, in seconds.
    #[schema(title = "Longest a slowed try waits")]
    #[map(default = LoginTable::default().slow_most)]
    pub slow_most: Seconds,
    /// The least time a refusal takes to be answered, in seconds, so that a refusal and a wrong
    /// secret take alike.
    #[schema(title = "Least time a refusal takes")]
    #[map(default = LoginTable::default().refusal)]
    pub refusal: Seconds,
    /// The failures of the steps after the first that one person may make in a window.
    #[schema(title = "Failures at a person's later steps in a window")]
    #[map(default = LoginTable::default().per_person)]
    pub per_person: u64,
    /// The failures of the steps after the first that one person may make in a day.
    #[schema(title = "Failures at a person's later steps in a day")]
    #[map(default = LoginTable::default().per_person_day)]
    pub per_person_day: u64,
    /// Seconds the day of `per_person_day` lasts.
    #[schema(title = "How long the day of the daily limit is")]
    #[map(default = LoginTable::default().day)]
    pub day: Seconds,
    /// The tries that may wait at once in one gateway, each holding a connection; one past it is
    /// refused and not counted.
    #[schema(title = "Slowed tries that may wait at once")]
    #[map(default = LoginTable::default().held_most)]
    pub held_most: u64,
    /// The password checks one gateway process runs at once: a sign-in, a password step, a second-factor
    /// code and the making of a new password hash each take one place while they hash. Each check
    /// takes the memory its hash names (19 MiB for the default Argon2id), so this times that memory is what
    /// the checks may hold together, on top of what the gateway uses at rest; a hash that names more
    /// memory takes the same one place. A check past it waits `checks_wait`, then is refused as busy and
    /// is not counted as a failed try.
    #[schema(title = "Password checks at once")]
    #[map(default = LoginTable::default().checks_most)]
    pub checks_most: u64,
    /// Seconds a password check waits for a place among `checks_most` before it is refused as busy
    /// (503, try again).
    #[schema(title = "Seconds a password check waits for a place")]
    #[map(default = LoginTable::default().checks_wait)]
    pub checks_wait: Seconds,
    /// The places of `checks_most` kept for people the gateway already knows: a browser that holds a
    /// device mark of the account, a sign-in at its second step, and an administrator making a
    /// password. Tries of anybody else never take them, so a flood of strangers' tries does not keep
    /// these out. 0 keeps none; it is less than `checks_most`.
    #[schema(title = "Password check places kept for known people")]
    #[map(default = LoginTable::default().checks_kept)]
    pub checks_kept: u64,
    /// The records of addresses, networks and accounts kept at most; the oldest goes first, and
    /// never one that is refusing somebody.
    #[schema(title = "Records of tries kept")]
    #[map(default = LoginTable::default().records_most)]
    pub records_most: u64,
    /// Days a browser that has signed in is known as that account's device; 0 marks no device.
    #[schema(title = "Days a browser is known as a device")]
    #[map(default = LoginTable::default().device_days)]
    pub device_days: u64,
}

impl Default for LoginTable {
    fn default() -> Self {
        Self {
            name_bytes: Limit::at(64),
            forget_every: 256,
            address_window: Seconds::new(60),
            name_window: Seconds::new(600),
            pending_seconds: Seconds::new(300),
            pending_tries: 5,
            enrol_fresh_seconds: Seconds::new(300),
            max_pins: 4,
            window: Seconds::new(900),
            per_account: 5,
            per_network: 50,
            per_account_all: 100,
            per_device: 5,
            per_unknown: 100,
            slow_after: 4,
            slow: Seconds::new(2),
            slow_most: Seconds::new(30),
            refusal: Seconds::new(2),
            per_person: 5,
            per_person_day: 20,
            day: Seconds::new(DAY),
            held_most: 64,
            checks_most: 8,
            checks_wait: Seconds::new(2),
            checks_kept: 2,
            records_most: 10_000,
            device_days: 30,
        }
    }
}

/// `[text]`.
#[non_exhaustive]
#[derive(Clone, Debug, PartialEq, Eq, ToValue, FromValue, Schema, coqui_builder::Describe)]
#[map(deny_unknown_fields)]
pub struct TextLimits {
    /// Characters of the reason that lowers an Agent's clearance.
    #[schema(title = "Longest reason for lowering a clearance")]
    #[map(default = TextLimits::default().agent_reason_chars)]
    #[builder(rank = "descending")]
    pub agent_reason_chars: Limit,
    /// The longest a green ink grant or a clearance may last, in seconds.
    #[schema(title = "Longest green ink grant or clearance")]
    #[map(default = TextLimits::default().green_ink_max_grant)]
    #[builder(rank = "descending")]
    pub green_ink_max_grant: TimeLimit,
    /// Bytes of a green ink note, counted as the Registry counts it.
    #[schema(title = "Longest green ink note")]
    #[map(default = TextLimits::default().green_ink_note_bytes)]
    #[builder(rank = "descending")]
    pub green_ink_note_bytes: Limit,
    /// How far back the list of expired green ink requests reaches when it is not told.
    #[schema(title = "Expired green ink listed by default")]
    #[map(default = TextLimits::default().green_ink_expired_window)]
    #[builder(rank = "descending")]
    pub green_ink_expired_window: TimeLimit,
    /// Characters of the reason for a held brief's decision.
    #[schema(title = "Longest reason for a held brief's decision")]
    #[map(default = TextLimits::default().held_reason_chars)]
    #[builder(rank = "descending")]
    pub held_reason_chars: Limit,
    /// Bytes of the target of the audit records the gateway writes; longer text is cut. At most 512
    /// when written: the Registry keeps no more of one, whatever an older record says here.
    #[schema(title = "Longest audit target of the gateway", format = "bytes")]
    #[map(default = TextLimits::default().roster_target_bytes)]
    #[builder(rank = "descending")]
    pub roster_target_bytes: Limit,
    /// Bytes of the cause the attention summary names for a source it could not read; longer text
    /// is cut.
    #[schema(
        title = "Longest cause of an unread attention source",
        format = "bytes"
    )]
    #[map(default = TextLimits::default().attention_cause_bytes)]
    #[builder(rank = "descending")]
    pub attention_cause_bytes: Limit,
    /// Bytes of a roster record's key.
    #[schema(title = "Longest roster key", format = "bytes")]
    #[map(default = TextLimits::default().roster_key_bytes)]
    #[builder(rank = "descending")]
    pub roster_key_bytes: Limit,
    /// How many definitions of a roster record the store keeps for `ai6ctl history` and `restore`: the
    /// last ones, each with its revision, time and person; `0` keeps none.
    #[schema(title = "Definitions kept of a roster record")]
    #[map(default = TextLimits::default().roster_history)]
    #[builder(rank = "descending")]
    pub roster_history: Limit,
    /// Bytes of a role name, an Operation ID or an account name in the access and account routes.
    #[schema(title = "Longest role, Operation or account name", format = "bytes")]
    #[map(default = TextLimits::default().access_name_bytes)]
    #[builder(rank = "descending")]
    pub access_name_bytes: Limit,
    /// Characters of the title of a Mission a person starts.
    #[schema(title = "Longest Mission title")]
    #[map(default = TextLimits::default().mission_title_chars)]
    #[builder(rank = "descending")]
    pub mission_title_chars: Limit,
    /// Bytes of the instructions of a Mission a person starts.
    #[schema(title = "Longest Mission instructions", format = "bytes")]
    #[map(default = TextLimits::default().mission_prompt_bytes)]
    #[builder(rank = "descending")]
    pub mission_prompt_bytes: Limit,
    /// Bytes of one document's Markdown (a brief, a green ink request, a held brief, a review, a
    /// charge's report or a Report); the author's body is cut to fit after the frontmatter.
    #[schema(title = "Longest document", format = "bytes")]
    #[map(default = TextLimits::default().document_bytes)]
    #[builder(rank = "descending")]
    pub document_bytes: Limit,
    /// References resolved in one document; those past it stay plain text.
    #[schema(title = "References resolved in a document")]
    #[map(default = TextLimits::default().document_references)]
    #[builder(rank = "descending")]
    pub document_references: Limit,
    /// Seconds a document waits for the Headquarters Station to name the boards of the Sources a
    /// Mission or Operation reference leads to; past it the reference carries none.
    #[schema(title = "A document waits for boards")]
    #[map(default = TextLimits::default().document_board_wait)]
    pub document_board_wait: Seconds,
    /// Bytes of the reason a person gives when they decide over a review; a longer one is
    /// refused.
    #[schema(title = "Longest reason over a review", format = "bytes")]
    #[map(default = TextLimits::default().review_reason_bytes)]
    pub review_reason_bytes: Limit,
    /// Bytes of each text of a grant to a Station's host: its ID, a directory, a program, a
    /// forward rule, and the label of a person's key. A longer one is refused.
    #[schema(title = "Longest text of a host grant", format = "bytes")]
    #[map(default = TextLimits::default().host_grant_bytes)]
    pub host_grant_bytes: Limit,
}

impl Default for TextLimits {
    fn default() -> Self {
        Self {
            agent_reason_chars: Limit::at(512),
            green_ink_max_grant: TimeLimit::secs(365 * DAY),
            green_ink_note_bytes: Limit::at(1_024),
            green_ink_expired_window: TimeLimit::secs(30 * DAY),
            held_reason_chars: Limit::at(1_024),
            roster_target_bytes: Limit::at(512),
            attention_cause_bytes: Limit::at(160),
            roster_key_bytes: Limit::at(128),
            roster_history: Limit::at(10),
            access_name_bytes: Limit::at(128),
            mission_title_chars: Limit::at(512),
            mission_prompt_bytes: Limit::at(64 * KIB),
            document_bytes: Limit::at(MIB),
            document_references: Limit::at(256),
            document_board_wait: Seconds::new(5),
            review_reason_bytes: Limit::at(2048),
            host_grant_bytes: Limit::at(256),
        }
    }
}

/// `[pairing]`: operator pairing requests relayed through the gateway.
#[non_exhaustive]
#[derive(Clone, Debug, PartialEq, Eq, ToValue, FromValue, Schema, coqui_builder::Describe)]
#[map(deny_unknown_fields)]
pub struct UnexPairingLimits {
    /// Operator pairing requests waiting for one Station at once.
    #[schema(title = "Pairing requests per Station")]
    #[map(default = UnexPairingLimits::default().pending_per_station)]
    #[builder(rank = "descending")]
    pub pending_per_station: Limit,
    /// Operator pairing requests one person may have waiting at once.
    #[schema(title = "Pairing requests per person")]
    #[map(default = UnexPairingLimits::default().pending_per_person)]
    #[builder(rank = "descending")]
    pub pending_per_person: Limit,
    /// Seconds an operator pairing request waits for its Station to answer.
    #[schema(title = "A pairing request waits")]
    #[map(default = UnexPairingLimits::default().wait)]
    #[builder(rank = "descending")]
    pub wait: Seconds,
}

impl Default for UnexPairingLimits {
    fn default() -> Self {
        Self {
            pending_per_station: Limit::at(8),
            pending_per_person: Limit::at(4),
            wait: Seconds::new(30),
        }
    }
}

/// `[liaison]`: how long a link to another gateway waits, and the pages of what it lists.
#[non_exhaustive]
#[derive(Clone, Debug, PartialEq, Eq, ToValue, FromValue, Schema, coqui_builder::Describe)]
#[map(deny_unknown_fields)]
pub struct UnexLiaisonLimits {
    /// Seconds a dial to another gateway has to connect.
    #[schema(title = "A dial waits")]
    #[map(default = UnexLiaisonLimits::default().dial_wait)]
    #[builder(rank = "descending")]
    pub dial_wait: Seconds,
    /// Seconds the other end of a link has to prove itself.
    #[schema(title = "A proof waits")]
    #[map(default = UnexLiaisonLimits::default().proof_wait)]
    #[builder(rank = "descending")]
    pub proof_wait: Seconds,
    /// Rows of a page of what a link lists when the request names no size.
    #[schema(title = "Rows in a page")]
    #[map(default = UnexLiaisonLimits::default().page)]
    #[builder(rank = "descending")]
    pub page: Limit,
    /// Rows of the longest page a request may ask of a link; a request for more is answered with
    /// this many.
    #[schema(title = "Rows in the longest page")]
    #[map(default = UnexLiaisonLimits::default().max_page)]
    #[builder(rank = "descending")]
    pub max_page: Limit,
    /// Times a peer's answer to a Cable is tried again when it could not be written, one look for
    /// Cables apart; past it the sender gets no reply and the audit log says so. 0 tries once.
    #[schema(title = "An answer is written again")]
    #[map(default = UnexLiaisonLimits::default().answer_tries)]
    pub answer_tries: u32,
}

impl Default for UnexLiaisonLimits {
    fn default() -> Self {
        Self {
            dial_wait: Seconds::new(10),
            proof_wait: Seconds::new(10),
            page: Limit::at(50),
            max_page: Limit::at(100),
            answer_tries: 30,
        }
    }
}

/// `[secret_prompts]`: the device keys of the people who answer an Agent's request for a secret.
#[non_exhaustive]
#[derive(Clone, Debug, PartialEq, Eq, ToValue, FromValue, Schema, coqui_builder::Describe)]
#[map(deny_unknown_fields)]
pub struct UnexSecretPromptLimits {
    /// Seconds a device certificate the gateway signs holds, more than 0. Longer: a
    /// stolen device and its certificate answer prompts until it ends or a root revokes it.
    #[schema(title = "A device certificate lasts")]
    #[map(default = UnexSecretPromptLimits::default().device_certificate_lifetime)]
    #[builder(rank = "descending")]
    pub device_certificate_lifetime: Seconds,
    /// Seconds a device has to prove it holds its key after the gateway gave it a nonce, more
    /// than 0. Longer: an unused nonce is taken that much later.
    #[schema(title = "A device proof waits")]
    #[map(default = UnexSecretPromptLimits::default().nonce_wait)]
    #[builder(rank = "descending")]
    pub nonce_wait: Seconds,
    /// Nonces one person may hold at once, for devices that are enrolling; at least 1. More: one person holds that many open.
    #[schema(title = "Device nonces per person")]
    #[map(default = UnexSecretPromptLimits::default().nonces_per_person)]
    #[builder(rank = "descending")]
    pub nonces_per_person: Limit,
    /// Bytes of an answer the gateway takes to a prompt: a schema's worth of ciphertext and the
    /// words round it, at most coqui-acp's `schema_bytes` and room for the envelope. Larger, or
    /// `none`, lets one answer take that much of the gateway.
    #[schema(title = "Largest prompt answer", format = "bytes")]
    #[map(default = UnexSecretPromptLimits::default().message_bytes)]
    #[builder(rank = "descending")]
    pub message_bytes: Limit,
    /// Seconds between the writes that record a claimant's reads of a Run's prompts (their
    /// `seen`), more than 0: a claimant who reads sooner than that leaves the record as it is. It
    /// paces writes and bounds nothing, but a Station counts a claimant as present for its own
    /// `presence` after the last write, so keep this well below that (a quarter of it).
    #[schema(title = "A claimant's read is recorded every")]
    #[map(default = UnexSecretPromptLimits::default().seen_every)]
    pub seen_every: Seconds,
}

impl Default for UnexSecretPromptLimits {
    fn default() -> Self {
        Self {
            device_certificate_lifetime: Seconds::new(8 * 60 * 60),
            nonce_wait: Seconds::new(60),
            nonces_per_person: Limit::at(8),
            message_bytes: Limit::at(80 * KIB),
            seen_every: Seconds::new(15),
        }
    }
}

/// The fewest frames of a stream that `[relay] frames_rows` may be written as.
pub const FRAMES_ROWS_LEAST: u64 = 16;

/// The most frames of a stream that `[relay] frames_rows` may be written as: a gateway holds that
/// many for each stream it watches.
pub const FRAMES_ROWS_MOST: u64 = 65_536;

/// `[relay] frames_rows`: a whole number from [`FRAMES_ROWS_LEAST`] to [`FRAMES_ROWS_MOST`] in the
/// record's schema, so a write outside it is refused naming the bound. A read takes the number as
/// stored, whatever it is: a record an earlier build wrote with another one still reads, and the
/// gateway still starts.
mod frames_rows {
    use coqui_builder::describe::LeafError;
    use guatiao::schema::KindBuilder;
    use guatiao::{Alloc, FromValue, MapError, ToValue, Value, ValueError};

    pub(super) const TYPE: &str = "u64";

    pub(super) fn to_value_in(value: &u64, alloc: Alloc) -> Result<Value, ValueError> {
        value.to_value_in(alloc)
    }

    pub(super) fn from_value(value: &Value) -> Result<u64, MapError> {
        u64::from_value(value)
    }

    pub(super) fn kind(alloc: Alloc) -> KindBuilder {
        KindBuilder::int_bounds_in(
            alloc,
            i64::try_from(super::FRAMES_ROWS_LEAST).ok(),
            i64::try_from(super::FRAMES_ROWS_MOST).ok(),
        )
    }

    pub(super) fn to_text(value: &u64) -> String {
        value.to_string()
    }

    pub(super) fn from_text(text: &str) -> Result<u64, LeafError> {
        text.trim()
            .parse()
            .map_err(|_| LeafError::Invalid { type_name: TYPE })
    }
}

/// `[relay]`: how the gateways that share a Registry send each other mail and frames through it.
///
/// Every key but `mail_ttl` paces the relay or bounds what one gateway holds for it, so none of
/// those changes what may be read; a `mail_ttl` longer than the default does, since it bounds how long mail waits
/// in the database. What the Registry is asked is fixed by these and not by the traffic: per gateway, one read of the
/// new mail per `poll`, one write of its presence per `presence_every`, and a full read of each
/// family it mirrors per `resync`.
#[non_exhaustive]
#[derive(Clone, Debug, PartialEq, Eq, ToValue, FromValue, Schema, coqui_builder::Describe)]
#[map(deny_unknown_fields)]
pub struct UnexRelayLimits {
    /// Seconds between a gateway's reads of what other gateways left for it in the Registry, more
    /// than 0. Shorter answers sooner and asks the Registry more often.
    #[schema(title = "The Registry is read every")]
    #[map(default = UnexRelayLimits::default().poll)]
    pub poll: Seconds,
    /// Seconds between a gateway's full reads of what it mirrors, more than 0: the one way it
    /// sees a removal.
    #[schema(title = "A full read every")]
    #[map(default = UnexRelayLimits::default().resync)]
    pub resync: Seconds,
    /// Seconds between the writes that say a gateway is up, more than 0.
    #[schema(title = "A gateway says it is up every")]
    #[map(default = UnexRelayLimits::default().presence_every)]
    pub presence_every: Seconds,
    /// Seconds after its last presence a gateway still counts as up, at least `presence_every`.
    #[schema(title = "A gateway counts as up for")]
    #[map(default = UnexRelayLimits::default().presence_ttl)]
    pub presence_ttl: Seconds,
    /// Seconds a piece of mail waits for its taker before it is dropped, more than 0. Longer:
    /// mail, sealed under the relay key, sits in the database that long.
    #[schema(title = "Mail waits")]
    #[map(default = UnexRelayLimits::default().mail_ttl)]
    #[builder(rank = "descending")]
    pub mail_ttl: Seconds,
    /// Pieces of new mail one read asks for, at least 1; more are read at once the next time.
    #[schema(title = "Mail read at once")]
    #[map(default = UnexRelayLimits::default().mail_page)]
    pub mail_page: u64,
    /// Pieces of mail one addressee may have waiting, at least 1; a sender past it is refused.
    #[schema(title = "Mail waiting per addressee")]
    #[map(default = UnexRelayLimits::default().mail_per_addressee)]
    pub mail_per_addressee: u64,
    /// Seconds between the writes of the frames a gateway holds for another that shows them, more
    /// than 0.
    #[schema(title = "Frames are written every")]
    #[map(default = UnexRelayLimits::default().frames_flush)]
    pub frames_flush: Seconds,
    /// Frames the Registry keeps of one stream, and a gateway keeps to write when another starts
    /// to watch, from 16 to 65,536 when written. A number an earlier build stored outside that
    /// still reads: the gateway starts, says so, and holds a watcher's buffer to those bounds.
    #[schema(title = "Frames kept per stream")]
    #[map(with = frames_rows, default = UnexRelayLimits::default().frames_rows)]
    pub frames_rows: u64,
    /// Bytes of frames kept of one stream, in the Registry and in the gateway, at least 1.
    #[schema(title = "Frame bytes kept per stream", format = "bytes")]
    #[map(default = UnexRelayLimits::default().frames_bytes)]
    pub frames_bytes: u64,
    /// Seconds a gateway's watch of a stream holds without being renewed, more than 0.
    #[schema(title = "A watch holds for")]
    #[map(default = UnexRelayLimits::default().watch_ttl)]
    pub watch_ttl: Seconds,
    /// Seconds a gateway's hold on a conversation holds without being renewed, more than 0.
    #[schema(title = "A hold lasts")]
    #[map(default = UnexRelayLimits::default().hold_ttl)]
    pub hold_ttl: Seconds,
    /// Seconds a viewer's gateway waits for a frame that another gateway holds before it sends the
    /// frames after it with a gap, more than 0. A Station that publishes through several gateways
    /// has each frame reach the viewers in order; a frame that does not come is a gap after this.
    #[schema(title = "A missing frame is waited for")]
    #[map(default = UnexRelayLimits::default().gap_wait)]
    pub gap_wait: Seconds,
    /// Seconds a viewer who attaches waits for the frames another gateway holds of a Run before
    /// it is sent what the gateway has, more than 0.
    #[schema(title = "A new viewer waits for earlier frames")]
    #[map(default = UnexRelayLimits::default().catch_up)]
    pub catch_up: Seconds,
    /// Seconds a login try, a Station proof or a Liaison claim waits for the Registry to count it,
    /// more than 0. A Registry that has not answered by then refuses the try (or the proof), as it
    /// does one it cannot write, and does not leave the request waiting.
    #[schema(title = "A count in the Registry waits")]
    #[map(default = UnexRelayLimits::default().registry_wait)]
    pub registry_wait: Seconds,
    /// Seconds between two log lines about mail the relay refused, and between two about a Registry
    /// that fails; what happens between them is counted and not logged. 0 logs each.
    #[schema(title = "Relay failures are logged at most every")]
    #[map(default = UnexRelayLimits::default().failure_log_interval)]
    #[builder(rank = "descending")]
    pub failure_log_interval: Seconds,
    /// Times a gateway tries to take a Run's write lease, or a Cable to carry, when who holds it
    /// changes meanwhile, at least 1. Past it the other gateway keeps it. With 1, what a gateway that
    /// stopped held is not taken over.
    #[schema(title = "Tries to take what another gateway held")]
    #[map(default = UnexRelayLimits::default().holder_tries)]
    pub holder_tries: u32,
}

impl Default for UnexRelayLimits {
    fn default() -> Self {
        Self {
            poll: Seconds(std::time::Duration::from_millis(250)),
            resync: Seconds::new(60),
            presence_every: Seconds::new(5),
            presence_ttl: Seconds::new(15),
            mail_ttl: Seconds::new(60),
            mail_page: 256,
            mail_per_addressee: 256,
            frames_flush: Seconds(std::time::Duration::from_millis(100)),
            frames_rows: 2_000,
            frames_bytes: 4 * MIB,
            watch_ttl: Seconds::new(15),
            hold_ttl: Seconds::new(30),
            gap_wait: Seconds::new(1),
            catch_up: Seconds::new(5),
            registry_wait: Seconds::new(5),
            failure_log_interval: Seconds::new(30),
            holder_tries: 3,
        }
    }
}

/// `[moved_credentials]`: the sweep that finishes the removal of the Registry secrets the gateway made from credentials
/// written in pool records.
#[non_exhaustive]
#[derive(Clone, Debug, PartialEq, Eq, ToValue, FromValue, Schema, coqui_builder::Describe)]
#[map(deny_unknown_fields)]
pub struct UnexMovedCredentialLimits {
    /// Seconds between sweeps, more than 0. A sweep retires secrets no pool names, asks the Stations to remove the
    /// values of retired ones and deletes their records.
    #[schema(title = "The sweep runs every")]
    #[map(default = UnexMovedCredentialLimits::default().sweep_every)]
    pub sweep_every: Seconds,
    /// Times the removal of one retired value is asked before the sweep stops asking and reports it, at least 1. More:
    /// a value that cannot be removed is asked about for longer; `none` never stops.
    #[schema(title = "Removals asked before giving up")]
    #[map(default = UnexMovedCredentialLimits::default().remove_attempts)]
    #[builder(rank = "descending")]
    pub remove_attempts: Limit,
    /// Times the gateway tries to write in a secret's record which record names it, when another
    /// change to that secret comes between, at least 1. Past it the person is told to save again.
    #[schema(title = "Tries to write where a secret is named")]
    #[map(default = UnexMovedCredentialLimits::default().mark_tries)]
    pub mark_tries: u32,
}

impl Default for UnexMovedCredentialLimits {
    fn default() -> Self {
        Self {
            sweep_every: Seconds::new(30),
            remove_attempts: Limit::at(5),
            mark_tries: 5,
        }
    }
}

/// `[account_sign_ins]`: sign-ins to pool accounts that a Station runs for a person at their screen.
#[non_exhaustive]
#[derive(Clone, Debug, PartialEq, Eq, ToValue, FromValue, Schema, coqui_builder::Describe)]
#[map(deny_unknown_fields)]
pub struct UnexAccountSignInLimits {
    /// Seconds a sign-in goes on with no screen of its person connected, before it is ended and leaves nothing; `none`
    /// leaves it to the Station's own time limit (`[accounts] sign_in_timeout`).
    #[schema(title = "A sign-in waits for its person")]
    #[map(default = UnexAccountSignInLimits::default().away)]
    #[builder(rank = "descending")]
    pub away: TimeLimit,
    /// Seconds the end of a sign-in can still be read by the person who started it, so that a screen that comes back
    /// learns how it went.
    #[schema(title = "How a sign-in ended is kept")]
    #[map(default = UnexAccountSignInLimits::default().kept)]
    pub kept: Seconds,
    /// Sign-ins one person may have under way at once, at least 1.
    #[schema(title = "Sign-ins of one person")]
    #[map(default = UnexAccountSignInLimits::default().per_person)]
    #[builder(rank = "descending")]
    pub per_person: Limit,
    /// Seconds a sign-in waits for its Station to take it up, more than 0; past it it never starts.
    #[schema(title = "A Station takes a sign-in up within")]
    #[map(default = UnexAccountSignInLimits::default().take_wait)]
    pub take_wait: Seconds,
    /// Bytes of one message of a person's connection, which holds a filled form at most.
    #[schema(title = "Largest message of a sign-in", format = "bytes")]
    #[map(default = UnexAccountSignInLimits::default().message_bytes)]
    #[builder(rank = "descending")]
    pub message_bytes: Limit,
}

impl Default for UnexAccountSignInLimits {
    fn default() -> Self {
        Self {
            away: TimeLimit::secs(300),
            kept: Seconds::new(120),
            per_person: Limit::at(4),
            take_wait: Seconds::new(30),
            message_bytes: Limit::at(64 * KIB),
        }
    }
}

/// `[negotiate]`: `POST /v1/auth/negotiate`, where a client signs in with the Kerberos ticket its machine already
/// holds. It answers when `authenticators` names a provider that negotiates, and the sign-in policy judges it as it does
/// a password.
#[non_exhaustive]
#[derive(Clone, Debug, PartialEq, Eq, ToValue, FromValue, Schema, coqui_builder::Describe)]
#[map(deny_unknown_fields)]
pub struct UnexNegotiate {
    /// The PEM file of the certificate clients see, its own certificate first: the proxy's where a proxy ends TLS. A
    /// client binds its ticket to that certificate, so a ticket relayed from another server is refused. The file is read
    /// again when it changes, so a renewed certificate needs no restart; naming another file does. Default: none, and then
    /// the provider's `channel_binding` must be `off`, or this way in is left out.
    #[schema(title = "Certificate clients see", format = "file-path")]
    pub binding_certificate: Option<String>,
    /// Longest time the first token of such a sign-in lasts, however long the ticket or the gateway would let it;
    /// `none` leaves those two alone.
    #[schema(title = "Longest first token")]
    #[map(default = UnexNegotiate::default().max_ttl)]
    #[builder(rank = "descending")]
    pub max_ttl: TimeLimit,
    /// Seconds the cookie of a sign-in that takes a second round trip lasts, more than 0.
    #[schema(title = "A second round trip waits")]
    #[map(default = UnexNegotiate::default().context_seconds)]
    #[builder(rank = "descending")]
    pub context_seconds: Seconds,
    /// Longest `Authorization` header read, in bytes, at least 1. A ticket that lists many groups is long; a proxy in
    /// front has a limit of its own.
    #[schema(title = "Longest ticket header", format = "bytes")]
    #[map(default = UnexNegotiate::default().header_bytes)]
    #[builder(rank = "descending")]
    pub header_bytes: Limit,
    /// Whether a request that did not come over HTTPS may sign in this way.
    #[schema(title = "Accept requests without HTTPS")]
    #[map(default)]
    pub plain: bool,
}

impl Default for UnexNegotiate {
    fn default() -> Self {
        Self {
            binding_certificate: None,
            max_ttl: TimeLimit::UNBOUNDED,
            context_seconds: Seconds::new(30),
            header_bytes: Limit::at(90_000),
            plain: false,
        }
    }
}

impl UnexRelayLimits {
    /// Checks what a write of the record may hold that a stored one may not have been held to:
    /// `frames_rows` within [`FRAMES_ROWS_LEAST`] and [`FRAMES_ROWS_MOST`].
    ///
    /// # Errors
    ///
    /// Names the key and the bounds.
    pub fn check_written(&self) -> Result<(), String> {
        if (FRAMES_ROWS_LEAST..=FRAMES_ROWS_MOST).contains(&self.frames_rows) {
            return Ok(());
        }
        Err(format!(
            "relay.frames_rows is {}: a write takes {FRAMES_ROWS_LEAST} to {FRAMES_ROWS_MOST}",
            self.frames_rows
        ))
    }

    /// Checks what cannot work: a zero where nothing could pass or fit, a zero pace, a presence that
    /// lapses before it is renewed.
    ///
    /// # Errors
    ///
    /// Names the first key that is not acceptable.
    pub fn validate(&self) -> Result<(), String> {
        for (key, value) in [
            ("mail_page", self.mail_page),
            ("mail_per_addressee", self.mail_per_addressee),
            ("frames_rows", self.frames_rows),
            ("frames_bytes", self.frames_bytes),
            ("holder_tries", u64::from(self.holder_tries)),
        ] {
            if value == 0 {
                return Err(format!("relay.{key}: at least 1"));
            }
        }
        for (key, value) in [
            ("poll", self.poll),
            ("resync", self.resync),
            ("presence_every", self.presence_every),
            ("presence_ttl", self.presence_ttl),
            ("mail_ttl", self.mail_ttl),
            ("frames_flush", self.frames_flush),
            ("watch_ttl", self.watch_ttl),
            ("hold_ttl", self.hold_ttl),
            ("gap_wait", self.gap_wait),
            ("catch_up", self.catch_up),
            ("registry_wait", self.registry_wait),
        ] {
            if value.0.is_zero() {
                return Err(format!("relay.{key}: more than 0"));
            }
            // A wait the clock cannot add to now would panic where it is used.
            if std::time::Instant::now().checked_add(value.0).is_none()
                || std::time::SystemTime::now().checked_add(value.0).is_none()
            {
                return Err(format!("relay.{key}: too long to add to the time"));
            }
        }
        if self.presence_ttl.0 < self.presence_every.0 {
            return Err("relay.presence_ttl: at least presence_every".to_owned());
        }
        Ok(())
    }
}

/// Refuses a zero for each named [`Limit`]: nothing could pass it.
fn at_least_one(prefix: &str, limits: &[(&str, Limit)]) -> Result<(), String> {
    match limits.iter().find(|(_, limit)| limit.get() == Some(0)) {
        Some((key, _)) => Err(format!("{prefix}.{key}: at least 1")),
        None => Ok(()),
    }
}

impl UnexLimits {
    /// Checks what cannot work: a zero where nothing could pass or fit.
    ///
    /// # Errors
    /// Names the first key that is not acceptable.
    pub fn validate(&self) -> Result<(), String> {
        let gateway = &self.gateway;
        at_least_one(
            "gateway",
            &[
                ("runs", gateway.runs),
                ("clients_per_run", gateway.clients_per_run),
                ("scrollback_events", gateway.scrollback_events),
                ("frame_bytes", gateway.frame_bytes),
                ("input_frames_per_second", gateway.input_frames_per_second),
                ("browser_keys_per_sign_in", gateway.browser_keys_per_sign_in),
                ("browser_links", gateway.browser_links),
                ("browser_unproven_links", gateway.browser_unproven_links),
                (
                    "browser_unproven_per_address",
                    gateway.browser_unproven_per_address,
                ),
                (
                    "browser_links_per_sign_in",
                    gateway.browser_links_per_sign_in,
                ),
                ("browser_streams", gateway.browser_streams),
                ("station_links", gateway.station_links),
                ("station_unproven_links", gateway.station_unproven_links),
                ("node_links", gateway.node_links),
                ("node_joins", gateway.node_joins),
                ("node_joins_per_opener", gateway.node_joins_per_opener),
            ],
        )?;
        for (key, value) in [
            ("input_queue", gateway.input_queue),
            ("fanout", gateway.fanout),
            ("attach_tries", gateway.attach_tries),
            (
                "station_link_heartbeat_misses",
                u64::from(gateway.station_link_heartbeat_misses),
            ),
        ] {
            if value == 0 {
                return Err(format!("gateway.{key}: at least 1"));
            }
        }
        for (key, value) in [
            ("attach_token_ttl", gateway.attach_token_ttl),
            ("write_lease_ttl", gateway.write_lease_ttl),
            ("access_token_ttl", gateway.access_token_ttl),
            ("browser_proof_wait", gateway.browser_proof_wait),
            ("station_proof_wait", gateway.station_proof_wait),
            ("station_recheck", gateway.station_recheck),
            ("station_link_staleness", gateway.station_link_staleness),
            ("station_link_heartbeat", gateway.station_link_heartbeat),
            ("host_recheck", gateway.host_recheck),
            ("host_answer_life", gateway.host_answer_life),
            ("bohio_key_proof_wait", gateway.bohio_key_proof_wait),
            ("host_act_wait", gateway.host_act_wait),
            ("usage_wait", gateway.usage_wait),
            ("link_key_kept", gateway.link_key_kept),
        ] {
            if value.0.is_zero() {
                return Err(format!("gateway.{key}: more than 0"));
            }
            if std::time::Instant::now().checked_add(value.0).is_none() {
                return Err(format!("gateway.{key}: too long to add to the time"));
            }
        }
        if gateway.host_answer_life.0 < gateway.host_recheck.0 {
            return Err("gateway.host_answer_life: at least host_recheck".to_owned());
        }
        if gateway.station_link_staleness.0 < gateway.station_recheck.0 {
            return Err("gateway.station_link_staleness: at least station_recheck".to_owned());
        }
        // A sign-in naming no lifetime gets `access_token_ttl`, which the bound would refuse.
        if !gateway
            .access_token_max_ttl
            .allows(gateway.access_token_ttl.0)
        {
            return Err("gateway.access_token_ttl: at most access_token_max_ttl".to_owned());
        }
        if self.gateway.mcp_requests_per_minute == Some(0) {
            return Err("gateway.mcp_requests_per_minute: at least 1".to_owned());
        }
        if self.timeline.page == 0 {
            return Err("timeline.page: at least 1".to_owned());
        }
        if self.timeline.audit_page == 0 {
            return Err("timeline.audit_page: at least 1".to_owned());
        }
        at_least_one(
            "timeline",
            &[
                ("max_page", self.timeline.max_page),
                ("audit_scan", self.timeline.audit_scan),
            ],
        )?;
        if self.search.page == 0 {
            return Err("search.page: at least 1".to_owned());
        }
        at_least_one(
            "search",
            &[
                ("max_page", self.search.max_page),
                ("scan", self.search.scan),
                ("filter_bytes", self.search.filter_bytes),
            ],
        )?;
        at_least_one(
            "attach",
            &[
                ("clients", self.attach.clients),
                ("queue", self.attach.queue),
            ],
        )?;
        // A prompt that fits must fit the socket, escaped.
        let attach = &self.attach;
        let widest = attach
            .prompt_bytes
            .or_max()
            .saturating_mul(6)
            .saturating_add(attach.frame_slack.or_max());
        if attach
            .socket_bytes
            .get()
            .is_some_and(|socket| socket < widest as u64)
        {
            return Err(
                "attach.socket_bytes: at least 6 times prompt_bytes plus frame_slack".to_owned(),
            );
        }
        if self.login.pending_seconds.0.is_zero() {
            return Err("login.pending_seconds: more than 0".to_owned());
        }
        if self.login.pending_tries == 0 {
            return Err("login.pending_tries: at least 1".to_owned());
        }
        let login = &self.login;
        for (key, value) in [
            ("per_account", login.per_account),
            ("per_network", login.per_network),
            ("per_account_all", login.per_account_all),
            ("per_device", login.per_device),
            ("per_unknown", login.per_unknown),
            ("per_person", login.per_person),
            ("per_person_day", login.per_person_day),
            ("held_most", login.held_most),
            ("checks_most", login.checks_most),
            ("records_most", login.records_most),
        ] {
            if value == 0 {
                return Err(format!("login.{key}: at least 1"));
            }
        }
        if login.checks_kept != 0 && login.checks_kept >= login.checks_most {
            return Err("login.checks_kept: less than login.checks_most".to_owned());
        }
        if login.window.0.is_zero() {
            return Err("login.window: more than 0".to_owned());
        }
        if login.day.0 < login.window.0 {
            return Err("login.day: at least login.window".to_owned());
        }
        at_least_one(
            "pairing",
            &[
                ("pending_per_station", self.pairing.pending_per_station),
                ("pending_per_person", self.pairing.pending_per_person),
            ],
        )?;
        if self.pairing.wait.0.is_zero() {
            return Err("pairing.wait: more than 0".to_owned());
        }
        at_least_one(
            "liaison",
            &[
                ("page", self.liaison.page),
                ("max_page", self.liaison.max_page),
            ],
        )?;
        for (key, wait) in [
            ("dial_wait", self.liaison.dial_wait),
            ("proof_wait", self.liaison.proof_wait),
        ] {
            if wait.0.is_zero() {
                return Err(format!("liaison.{key}: more than 0"));
            }
        }
        at_least_one(
            "text",
            &[
                ("review_reason_bytes", self.text.review_reason_bytes),
                ("host_grant_bytes", self.text.host_grant_bytes),
            ],
        )?;
        at_least_one(
            "secret_prompts",
            &[
                ("nonces_per_person", self.secret_prompts.nonces_per_person),
                ("message_bytes", self.secret_prompts.message_bytes),
            ],
        )?;
        at_least_one(
            "moved_credentials",
            &[("remove_attempts", self.moved_credentials.remove_attempts)],
        )?;
        if self.moved_credentials.sweep_every.0.is_zero() {
            return Err("moved_credentials.sweep_every: more than 0".to_owned());
        }
        if self.moved_credentials.mark_tries == 0 {
            return Err("moved_credentials.mark_tries: at least 1".to_owned());
        }
        at_least_one(
            "account_sign_ins",
            &[
                ("per_person", self.account_sign_ins.per_person),
                ("message_bytes", self.account_sign_ins.message_bytes),
            ],
        )?;
        if self.account_sign_ins.take_wait.0.is_zero() {
            return Err("account_sign_ins.take_wait: more than 0".to_owned());
        }
        at_least_one(
            "negotiate",
            &[("header_bytes", self.negotiate.header_bytes)],
        )?;
        if self.negotiate.context_seconds.0.is_zero() {
            return Err("negotiate.context_seconds: more than 0".to_owned());
        }
        if self
            .negotiate
            .max_ttl
            .get()
            .is_some_and(|most| most.is_zero())
        {
            return Err("negotiate.max_ttl: more than 0".to_owned());
        }
        for (key, value) in [
            (
                "device_certificate_lifetime",
                self.secret_prompts.device_certificate_lifetime,
            ),
            ("nonce_wait", self.secret_prompts.nonce_wait),
            ("seen_every", self.secret_prompts.seen_every),
        ] {
            if value.0.is_zero() {
                return Err(format!("secret_prompts.{key}: more than 0"));
            }
            // A wait the clock cannot add to now would panic where it is used.
            if std::time::Instant::now().checked_add(value.0).is_none()
                || std::time::SystemTime::now().checked_add(value.0).is_none()
            {
                return Err(format!("secret_prompts.{key}: too long to add to the time"));
            }
        }
        self.relay.validate()?;
        Ok(())
    }

    /// The line for `[gateway] mcp_requests_per_minute` when it is set and is not `effective`, the
    /// `[assistant.external] tool_calls_per_minute` it overrides: the request ceiling in force
    /// differs from the one the assistant settings give. Neither is judged here; the notice is data
    /// for a settings report.
    #[must_use]
    pub fn mcp_ceiling_differs(&self, effective: Limit) -> Option<SettingsNotice> {
        let set = self.gateway.mcp_requests_per_minute?;
        (effective.get() != Some(set)).then(|| {
            SettingsNotice::non_default("unex.gateway.mcp_requests_per_minute", set, effective)
                .detail("the assistant.external.tool_calls_per_minute it overrides")
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::directorates::m::config::UnexRecord;

    fn unex_findings(limits: &UnexLimits) -> crate::directorates::m::policies::Findings {
        let record = UnexRecord {
            gateway: limits.gateway.clone(),
            controls: limits.controls.clone(),
            timeline: limits.timeline.clone(),
            search: limits.search.clone(),
            attach: limits.attach.clone(),
            login: limits.login.clone(),
            text: limits.text.clone(),
            pairing: limits.pairing.clone(),
            liaison: limits.liaison.clone(),
            secret_prompts: limits.secret_prompts.clone(),
            relay: limits.relay.clone(),
            moved_credentials: limits.moved_credentials.clone(),
            account_sign_ins: limits.account_sign_ins.clone(),
            negotiate: limits.negotiate.clone(),
            ..UnexRecord::default()
        };
        crate::directorates::m::policies::EffectivePolicy::shipped_default()
            .judge_section("unex", &record)
            .unwrap()
    }

    #[test]
    fn a_gateway_request_ceiling_that_differs_from_the_assistants_is_named_and_zero_is_refused() {
        let mut limits = UnexLimits::default();
        assert_eq!(limits.mcp_ceiling_differs(Limit::at(120)), None);
        limits.gateway.mcp_requests_per_minute = Some(120);
        assert_eq!(limits.mcp_ceiling_differs(Limit::at(120)), None);
        limits.gateway.mcp_requests_per_minute = Some(100_000);
        let notice = limits.mcp_ceiling_differs(Limit::at(120)).unwrap();
        assert_eq!(
            notice.line(),
            "unex.gateway.mcp_requests_per_minute = 100000 (default: 120): the \
             assistant.external.tool_calls_per_minute it overrides"
        );
        // A smaller value differs as well.
        limits.gateway.mcp_requests_per_minute = Some(3);
        assert!(limits.mcp_ceiling_differs(Limit::at(120)).is_some());
        limits.gateway.mcp_requests_per_minute = Some(0);
        assert_eq!(
            limits.validate().unwrap_err(),
            "gateway.mcp_requests_per_minute: at least 1"
        );
    }

    #[test]
    fn the_sweep_of_moved_credentials_is_strict_by_default_and_asking_longer_is_reported() {
        let strict = UnexLimits::default();
        assert_eq!(strict.moved_credentials.sweep_every, Seconds::new(30));
        assert_eq!(strict.moved_credentials.remove_attempts, Limit::at(5));
        assert!(unex_findings(&strict).is_empty());
        let mut more = UnexLimits::default();
        more.moved_credentials.remove_attempts = Limit::at(50);
        let findings = unex_findings(&more);
        assert!(
            findings
                .iter()
                .any(|f| f.key == "moved_credentials.remove_attempts"),
            "{findings:?}"
        );
        let mut never = UnexLimits::default();
        never.moved_credentials.remove_attempts = Limit::UNBOUNDED;
        assert!(!unex_findings(&never).is_empty());
        let mut slower = UnexLimits::default();
        slower.moved_credentials.sweep_every = Seconds::new(600);
        assert!(unex_findings(&slower).is_empty(), "the pace is no bound");
        let mut none = UnexLimits::default();
        none.moved_credentials.remove_attempts = Limit::at(0);
        assert_eq!(
            none.validate(),
            Err("moved_credentials.remove_attempts: at least 1".to_owned())
        );
        let mut idle = UnexLimits::default();
        idle.moved_credentials.sweep_every = Seconds::new(0);
        assert_eq!(
            idle.validate(),
            Err("moved_credentials.sweep_every: more than 0".to_owned())
        );
    }

    #[test]
    fn defaults_have_no_findings_and_a_higher_bound_is_reported() {
        assert!(unex_findings(&UnexLimits::default()).is_empty());
        let mut limits = UnexLimits::default();
        limits.gateway.frame_bytes = Limit::UNBOUNDED;
        limits.gateway.station_token_min_bytes = 8;
        limits.controls.pending_per_station = Limit::at(128);
        limits.controls.poll_wait = Seconds::new(9);
        limits.gateway.session_idle = TimeLimit::secs(7_200);
        limits.gateway.access_token_ttl = Seconds::new(7_200);
        let found = unex_findings(&limits);
        let keys: Vec<&str> = found.iter().map(|f| f.key.as_str()).collect();
        assert_eq!(found.len(), 5, "{keys:?}");
        for expected in [
            "gateway.session_idle",
            "gateway.access_token_ttl",
            "gateway.frame_bytes",
            "gateway.station_token_min_bytes",
            "controls.pending_per_station",
        ] {
            assert!(keys.contains(&expected), "{expected}: {keys:?}");
        }
    }

    #[test]
    fn the_relay_table_has_strict_defaults_no_findings_and_refuses_what_cannot_work() {
        let read = crate::directorates::m::records::from_toml::<UnexRecord>;
        let defaults = UnexRelayLimits::default();
        assert_eq!(
            defaults.poll,
            Seconds(std::time::Duration::from_millis(250))
        );
        assert_eq!(defaults.mail_per_addressee, 256);
        assert!(unex_findings(&UnexLimits::default()).is_empty());
        let limits = read("[relay]\npoll = 0.05\nmail_page = 8\nframes_bytes = 4096\n")
            .unwrap()
            .limits();
        assert_eq!(limits.relay.mail_page, 8);
        assert_eq!(limits.relay.frames_bytes, 4096);
        assert!(limits.validate().is_ok());
        assert!(
            unex_findings(&limits).is_empty(),
            "pacing and bounding what one gateway holds reports nothing"
        );
        assert!(read("[relay]\nno_such = 1\n").is_err());
        // Mail waiting longer than the default keeps a sealed bearer in the database longer.
        let longer = read("[relay]\nmail_ttl = 600\n").unwrap().limits();
        let found = unex_findings(&longer);
        assert_eq!(found.len(), 1, "{found:?}");
        assert_eq!(found[0].key, "relay.mail_ttl");
        let shorter = read("[relay]\nmail_ttl = 5\n").unwrap().limits();
        assert!(unex_findings(&shorter).is_empty());
        for (key, table, wanted) in [
            ("mail_page", "mail_page = 0", "relay.mail_page: at least 1"),
            (
                "mail_per_addressee",
                "mail_per_addressee = 0",
                "relay.mail_per_addressee: at least 1",
            ),
            (
                "frames_rows",
                "frames_rows = 0",
                "relay.frames_rows: at least 1",
            ),
            (
                "frames_bytes",
                "frames_bytes = 0",
                "relay.frames_bytes: at least 1",
            ),
            ("poll", "poll = 0", "relay.poll: more than 0"),
            ("mail_ttl", "mail_ttl = 0", "relay.mail_ttl: more than 0"),
            (
                "presence_ttl",
                "presence_every = 5\npresence_ttl = 1",
                "relay.presence_ttl: at least presence_every",
            ),
        ] {
            let zero = read(&format!("[relay]\n{table}\n")).unwrap().limits();
            assert_eq!(zero.validate(), Err(wanted.to_owned()), "{key}");
        }
    }

    #[test]
    fn the_waits_tries_and_texts_of_the_gateway_keep_their_defaults_and_refuse_what_cannot_work() {
        let read = crate::directorates::m::records::from_toml::<UnexRecord>;
        let limits = UnexLimits::default();
        assert_eq!(limits.gateway.usage_wait, Seconds::new(20));
        assert_eq!(limits.gateway.link_key_kept, Seconds::new(2_592_000));
        assert_eq!(limits.text.review_reason_bytes, Limit::at(2048));
        assert_eq!(limits.text.host_grant_bytes, Limit::at(256));
        assert_eq!(limits.liaison.answer_tries, 30);
        assert_eq!(limits.relay.failure_log_interval, Seconds::new(30));
        assert_eq!(limits.relay.holder_tries, 3);
        assert_eq!(limits.moved_credentials.mark_tries, 5);
        for (table, key) in [
            ("gateway", "usage_wait"),
            ("gateway", "link_key_kept"),
            ("text", "review_reason_bytes"),
            ("text", "host_grant_bytes"),
            ("relay", "holder_tries"),
            ("moved_credentials", "mark_tries"),
        ] {
            let zero = read(&format!("[{table}]\n{key} = 0\n")).unwrap().limits();
            let refused = zero.validate().unwrap_err();
            assert!(refused.contains(&format!("{table}.{key}")), "{refused}");
        }
        // One try of an answer, and a line for each failure, are choices.
        let none = read("[liaison]\nanswer_tries = 0\n[relay]\nfailure_log_interval = 0\n")
            .unwrap()
            .limits();
        assert_eq!(none.validate(), Ok(()));
        assert!(unex_findings(&none).is_empty());
    }

    #[test]
    fn a_shorter_memory_of_a_link_key_and_a_rarer_log_line_are_findings() {
        let mut limits = UnexLimits::default();
        limits.gateway.link_key_kept = Seconds::new(60 * DAY);
        limits.relay.failure_log_interval = Seconds::new(5);
        assert!(unex_findings(&limits).is_empty(), "they say more");
        limits.gateway.link_key_kept = Seconds::new(DAY);
        limits.relay.failure_log_interval = Seconds::new(3_600);
        let mut keys: Vec<String> = unex_findings(&limits)
            .found
            .into_iter()
            .map(|finding| finding.key)
            .collect();
        keys.sort();
        assert_eq!(
            keys,
            ["gateway.link_key_kept", "relay.failure_log_interval"]
        );
    }

    #[test]
    fn tables_read_numbers_none_and_refuse_nonsense() {
        let read = crate::directorates::m::records::from_toml::<UnexRecord>;
        let limits = read(
            "[gateway]\nframe_bytes = \"none\"\nattach_token_ttl = 600\n[controls]\npending_per_station = 1\n",
        )
        .unwrap()
        .limits();
        assert_eq!(limits.gateway.frame_bytes, Limit::UNBOUNDED);
        assert_eq!(limits.gateway.attach_token_ttl, Seconds::new(600));
        assert_eq!(limits.controls.pending_per_station, Limit::at(1));
        assert!(limits.validate().is_ok());
        assert!(read("[gateway]\nno_such = 1\n").is_err());
        let mut zero = UnexLimits::default();
        zero.gateway.runs = Limit::at(0);
        assert_eq!(zero.validate(), Err("gateway.runs: at least 1".to_owned()));
        let mut token = UnexLimits::default();
        token.gateway.access_token_ttl = Seconds::new(0);
        assert_eq!(
            token.validate(),
            Err("gateway.access_token_ttl: more than 0".to_owned())
        );
        token.gateway.access_token_ttl = Seconds::new(7_200);
        token.gateway.access_token_max_ttl = TimeLimit::secs(3_600);
        assert_eq!(
            token.validate(),
            Err("gateway.access_token_ttl: at most access_token_max_ttl".to_owned())
        );
        let mut off = UnexLimits::default();
        off.gateway.session_max = TimeLimit::secs(0);
        assert!(off.validate().is_ok(), "no renewal is a choice");
        assert!(unex_findings(&off).is_empty(), "and a stricter one");
        let table = read("[gateway]\nsession_cookie = false\n")
            .unwrap()
            .limits();
        assert!(!table.gateway.session_cookie);
        assert!(UnexLimits::default().gateway.session_cookie);
        assert!(unex_findings(&table).is_empty(), "memory alone is stricter");
    }

    #[test]
    fn a_station_link_needs_a_registry_read_within_a_strict_default_that_longer_widens() {
        let mut limits = UnexLimits::default();
        assert_eq!(
            limits.gateway.station_link_staleness,
            Seconds::new(3),
            "three times the default recheck"
        );
        assert!(unex_findings(&limits).is_empty());
        limits.gateway.station_link_staleness = Seconds::new(30);
        let findings = unex_findings(&limits);
        assert!(
            findings
                .iter()
                .any(|f| f.key == "gateway.station_link_staleness"),
            "longer is outside policy: {findings:?}"
        );
        assert!(limits.validate().is_ok());
        limits.gateway.station_link_staleness = Seconds::new(0);
        assert_eq!(
            limits.validate(),
            Err("gateway.station_link_staleness: more than 0".to_owned()),
            "0 is refused"
        );
        limits.gateway.station_link_staleness = Seconds::new(1);
        limits.gateway.station_recheck = Seconds::new(5);
        assert_eq!(
            limits.validate(),
            Err("gateway.station_link_staleness: at least station_recheck".to_owned()),
            "a copy that is always older than its refresh serves nothing"
        );
        let mut host = UnexLimits::default();
        host.gateway.host_recheck = Seconds::new(30);
        host.gateway.host_answer_life = Seconds::new(10);
        assert_eq!(
            host.validate(),
            Err("gateway.host_answer_life: at least host_recheck".to_owned()),
            "an answer that lapses before it is asked again leaves the way shut between checks"
        );
        host.gateway.host_recheck = Seconds::new(0);
        assert_eq!(
            host.validate(),
            Err("gateway.host_recheck: more than 0".to_owned())
        );
        let mut heartbeat = UnexLimits::default();
        heartbeat.gateway.station_link_heartbeat_misses = 0;
        assert_eq!(
            heartbeat.validate(),
            Err("gateway.station_link_heartbeat_misses: at least 1".to_owned())
        );
    }

    #[test]
    fn negotiate_keeps_its_defaults_refuses_what_cannot_work_and_reports_what_differs() {
        let limits = UnexLimits::default();
        assert_eq!(limits.negotiate.binding_certificate, None);
        assert_eq!(limits.negotiate.max_ttl, TimeLimit::UNBOUNDED);
        assert_eq!(limits.negotiate.context_seconds, Seconds::new(30));
        assert_eq!(limits.negotiate.header_bytes, Limit::at(90_000));
        assert!(!limits.negotiate.plain);
        assert!(limits.validate().is_ok());
        assert!(unex_findings(&limits).is_empty());

        let read = |text: &str| UnexLimits {
            negotiate: crate::directorates::m::records::from_toml(text).unwrap(),
            ..UnexLimits::default()
        };
        for key in ["max_ttl", "context_seconds", "header_bytes"] {
            let refused = read(&format!("{key} = 0")).validate().unwrap_err();
            assert!(refused.contains(&format!("negotiate.{key}")), "{refused}");
        }
        for (key, text) in [
            ("context_seconds", "context_seconds = 300"),
            ("header_bytes", "header_bytes = \"none\""),
            ("plain", "plain = true"),
        ] {
            let found = unex_findings(&read(text));
            assert!(
                found.iter().any(|f| f.key == format!("negotiate.{key}")),
                "{key}: {found:?}"
            );
        }
        // A certificate, and a shorter token than the ticket allows, are no departure.
        let bound = read("binding_certificate = \"front.pem\"\nmax_ttl = 3600");
        assert!(bound.validate().is_ok());
        assert!(unex_findings(&bound).is_empty());
    }

    #[test]
    fn liaison_limits_keep_their_defaults_take_a_record_and_refuse_what_cannot_work() {
        let limits = UnexLimits::default();
        assert_eq!(limits.liaison.dial_wait, Seconds::new(10));
        assert_eq!(limits.liaison.proof_wait, Seconds::new(10));
        assert_eq!(limits.liaison.page, Limit::at(50));
        assert_eq!(limits.liaison.max_page, Limit::at(100));
        assert!(unex_findings(&limits).is_empty());
        let record: UnexLiaisonLimits = crate::directorates::m::records::from_toml(
            "dial_wait = 2.5\nproof_wait = 4\npage = 10\nmax_page = 20",
        )
        .unwrap();
        assert_eq!(record.dial_wait.0, std::time::Duration::from_millis(2500));
        assert_eq!(record.page, Limit::at(10));
        assert_eq!(record.max_page, Limit::at(20));
        for (key, field) in [
            ("page", "page = 0"),
            ("max_page", "max_page = 0"),
            ("dial_wait", "dial_wait = 0"),
            ("proof_wait", "proof_wait = 0"),
        ] {
            let zero = UnexLimits {
                liaison: crate::directorates::m::records::from_toml(field).unwrap(),
                ..UnexLimits::default()
            };
            let refused = zero.validate().unwrap_err();
            assert!(refused.contains(&format!("liaison.{key}")), "{refused}");
        }
    }

    #[test]
    fn pairing_limits_keep_strict_defaults_validate_bounds_and_report_findings() {
        let mut limits = UnexLimits::default();
        assert_eq!(limits.pairing.pending_per_station, Limit::at(8));
        assert_eq!(limits.pairing.pending_per_person, Limit::at(4));
        assert_eq!(limits.pairing.wait, Seconds::new(30));
        assert!(unex_findings(&limits).is_empty());

        limits.pairing.pending_per_station = Limit::at(16);
        limits.pairing.pending_per_person = Limit::at(12);
        let findings = unex_findings(&limits);
        assert!(
            findings
                .iter()
                .any(|f| f.key == "pairing.pending_per_station"),
            "{findings:?}"
        );
        assert!(
            findings
                .iter()
                .any(|f| f.key == "pairing.pending_per_person"),
            "{findings:?}"
        );

        let mut zero_station = UnexLimits::default();
        zero_station.pairing.pending_per_station = Limit::at(0);
        assert_eq!(
            zero_station.validate(),
            Err("pairing.pending_per_station: at least 1".to_owned())
        );
        let mut zero_person = UnexLimits::default();
        zero_person.pairing.pending_per_person = Limit::at(0);
        assert_eq!(
            zero_person.validate(),
            Err("pairing.pending_per_person: at least 1".to_owned())
        );
        let mut zero_wait = UnexLimits::default();
        zero_wait.pairing.wait = Seconds::new(0);
        assert_eq!(
            zero_wait.validate(),
            Err("pairing.wait: more than 0".to_owned())
        );
    }

    #[test]
    fn secret_prompt_limits_are_strict_by_default_refuse_zero_and_report_longer_as_looser() {
        let read = crate::directorates::m::records::from_toml::<UnexRecord>;
        let strict = UnexLimits::default();
        assert_eq!(
            strict.secret_prompts.device_certificate_lifetime,
            Seconds::new(28_800)
        );
        assert_eq!(strict.secret_prompts.nonce_wait, Seconds::new(60));
        assert!(unex_findings(&strict).is_empty());

        let longer =
            read("[secret_prompts]\ndevice_certificate_lifetime = 86400\nnonce_wait = 300\n")
                .unwrap()
                .limits();
        assert!(longer.validate().is_ok());
        let findings = unex_findings(&longer);
        assert!(
            findings
                .iter()
                .any(|f| f.key == "secret_prompts.device_certificate_lifetime"),
            "{findings:?}"
        );
        assert!(
            findings
                .iter()
                .any(|f| f.key == "secret_prompts.nonce_wait"),
            "{findings:?}"
        );
        let shorter = read("[secret_prompts]\ndevice_certificate_lifetime = 600\n")
            .unwrap()
            .limits();
        assert!(unex_findings(&shorter).is_empty(), "shorter is stricter");
        assert!(read("[secret_prompts]\nno_such = 1\n").is_err());

        let mut none = UnexLimits::default();
        none.secret_prompts.device_certificate_lifetime = Seconds::new(0);
        assert_eq!(
            none.validate(),
            Err("secret_prompts.device_certificate_lifetime: more than 0".to_owned())
        );
        let mut none = UnexLimits::default();
        none.secret_prompts.nonce_wait = Seconds::new(0);
        assert_eq!(
            none.validate(),
            Err("secret_prompts.nonce_wait: more than 0".to_owned())
        );
    }

    #[test]
    fn a_wait_the_clock_cannot_add_to_now_is_refused_where_it_is_set() {
        let huge = Seconds(std::time::Duration::from_secs(u64::MAX));
        let mut nonce = UnexLimits::default();
        nonce.secret_prompts.nonce_wait = huge;
        assert_eq!(
            nonce.validate(),
            Err("secret_prompts.nonce_wait: too long to add to the time".to_owned())
        );
        let mut lifetime = UnexLimits::default();
        lifetime.secret_prompts.device_certificate_lifetime = huge;
        assert_eq!(
            lifetime.validate(),
            Err(
                "secret_prompts.device_certificate_lifetime: too long to add to the time"
                    .to_owned()
            )
        );
        let mut proof = UnexLimits::default();
        proof.gateway.browser_proof_wait = huge;
        assert_eq!(
            proof.validate(),
            Err("gateway.browser_proof_wait: too long to add to the time".to_owned())
        );
        // A long wait the clock can hold is accepted.
        let mut long = UnexLimits::default();
        long.secret_prompts.nonce_wait = Seconds::new(86_400);
        assert!(long.validate().is_ok());
    }

    #[test]
    fn device_nonces_per_person_default_to_eight_refuse_zero_and_report_more_as_looser() {
        let read = crate::directorates::m::records::from_toml::<UnexRecord>;
        let strict = UnexLimits::default();
        assert_eq!(strict.secret_prompts.nonces_per_person, Limit::at(8));
        assert!(unex_findings(&strict).is_empty());
        let more = read("[secret_prompts]\nnonces_per_person = 20\n")
            .unwrap()
            .limits();
        assert!(more.validate().is_ok());
        let findings = unex_findings(&more);
        assert!(
            findings
                .iter()
                .any(|f| f.key == "secret_prompts.nonces_per_person"),
            "{findings:?}"
        );
        let none = read("[secret_prompts]\nnonces_per_person = \"none\"\n")
            .unwrap()
            .limits();
        assert!(!unex_findings(&none).is_empty(), "no bound is reported");
        let mut zero = UnexLimits::default();
        zero.secret_prompts.nonces_per_person = Limit::at(0);
        assert_eq!(
            zero.validate(),
            Err("secret_prompts.nonces_per_person: at least 1".to_owned())
        );
    }

    #[test]
    fn the_largest_prompt_answer_is_80_kib_zero_is_refused_and_more_is_looser() {
        let read = crate::directorates::m::records::from_toml::<UnexRecord>;
        let strict = UnexLimits::default();
        assert_eq!(strict.secret_prompts.message_bytes, Limit::at(80 * KIB));
        let more = read(
            "[secret_prompts]
message_bytes = 1048576
",
        )
        .unwrap()
        .limits();
        let findings = unex_findings(&more);
        assert!(
            findings
                .iter()
                .any(|f| f.key == "secret_prompts.message_bytes"),
            "{findings:?}"
        );
        let mut zero = UnexLimits::default();
        zero.secret_prompts.message_bytes = Limit::at(0);
        assert_eq!(
            zero.validate(),
            Err("secret_prompts.message_bytes: at least 1".to_owned())
        );
    }
}
