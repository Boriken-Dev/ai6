//! How a Station runs: [`StationLimits`], the tables of the `station` record that bound and
//! pace its work, one table per area, and the provider configurations it hands out. Each
//! default is the value a Station applies when the record says nothing; the record applies at
//! restart.
//!
//! Counts and sizes are [`Limit`]s and ceilings on durations are [`TimeLimit`]s: `null` (or
//! `"none"` in TOML) takes the bound away. Other durations are [`Seconds`], whole or
//! fractional. A queue is a plain count of at least one, since it is allocated up front.
//!
//! Each table's fields are declared once here, with their title and default: the schema, the
//! reference tables in `docs/records.md` and `ai6 config schema` read them.

use std::collections::BTreeMap;

use guatiao::{FromValue, Schema, ToValue};

use crate::bounds::{Limit, Seconds, TimeLimit};

const KIB: u64 = 1024;
const MIB: u64 = 1024 * 1024;
const DAY: u64 = 24 * 60 * 60;

/// Every table of the `station` record, as a Station keeps them while it runs.
#[non_exhaustive]
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct StationLimits {
    /// `[scheduler]`: the scheduler and its check-ins.
    pub scheduler: SchedulerLimits,
    /// `[publisher]`: publication to Universal Exports.
    pub publisher: PublisherLimits,
    /// `[sources]`: Source polling and Sleepers.
    pub sources: SourceLimits,
    /// `[transports]`: how often Theaters are looked over.
    pub transports: TransportLimits,
    /// `[recovery]`: re-attaching to Runs after a restart.
    pub recovery: RecoveryLimits,
    /// `[vetting]`: vetting briefs and Mission proposals.
    pub vetting: VettingLimits,
    /// `[review]`: reviews of Missions' plans and output.
    pub review: ReviewLimits,
    /// `[accounts]`: pool accounts.
    pub accounts: AccountLimits,
    /// `[approvals]`: green ink steps.
    pub approvals: ApprovalLimits,
    /// `[harness]`: a working directory's harness configuration.
    pub harness: HarnessLimits,
    /// `[overlays]`: reading the overlays loadouts and Operations issue.
    pub overlays: OverlayLimits,
    /// `[provision]`: probing and provisioning Theaters.
    pub provision: ProvisionLimits,
    /// `[secrets]`: loadout secret leases.
    pub secrets: SecretLimits,
    /// `[secret_prompts]`: how a Run's secret prompts reach a person and come back.
    pub secret_prompts: SecretPromptLimits,
    /// `[terminal_output]`: decoding harness output.
    pub terminal_output: TerminalOutputLimits,
    /// `[green_ink]`: the harness gate.
    pub green_ink: GreenInkLimits,
    /// `[detached]`: harnesses run detached over a transport.
    pub detached: DetachedLimits,
    /// `[web_proxy]`: the proxy a Mission's web tools go through.
    pub web_proxy: WebProxyLimits,
    /// `[runner]`: field runners, the Station's client of them and `ai6 runner serve`.
    pub runner: RunnerLimits,
    /// `[api]`: the Station's own HTTP API.
    pub api: ApiLimits,
    /// `[audit]`: audit record details.
    pub audit: AuditLimits,
    /// `[theaters]`: ephemeral Theaters.
    pub theaters: TheaterLimits,
    /// `[theater_tools]`: the Theater tools of remote-hands Runs.
    pub theater_tools: TheaterToolLimits,
    /// `[head_of_station]`: what the Station's charge reads and tidies.
    pub head_of_station: HeadOfStationLimits,
    /// `[charges]`: what a charge's logbook keeps of a turn.
    pub charges: ChargeLimits,
    /// `[safehouses]`: what a Run's record keeps of a safe house.
    pub safehouses: SafeHouseLimits,
    /// `[oversight]`: what an Operation's charge reads of its Operation.
    pub oversight: OversightLimits,
    /// `[probes]`: reading a Mission's deliverables back.
    pub probes: ProbeLimits,
    /// `[attach]`: people attached to a live Run.
    pub attach: AttachLimits,
    /// `[denials]`: the calls a harness refused.
    pub denials: DenialLimits,
    /// `[placement]`: how Agents of equal priority share Missions.
    pub placement: PlacementLimits,
    /// `[ledger]`: the Run ledger the Station keeps in the Registry.
    pub ledger: LedgerSettings,
    /// `[peers]`: how other Stations pair with this one, and how the peer listener bounds its
    /// connections.
    pub peers: PeerLimits,
    /// `[node]`: the Bohío node the Station's host serves, and what repairs it.
    pub node: NodeLimits,
    /// `[providers.<id>]`: the Guatiao configuration a Station hands provider `<id>` when it
    /// builds it with none of its own (handlers, terminals and safe houses).
    pub providers: BTreeMap<String, crate::provider_settings::ChosenSettings>,
}

impl StationLimits {
    /// Checks what cannot work: a queue, page or run count of zero.
    ///
    /// # Errors
    ///
    /// Names the first key that is not acceptable.
    pub fn validate(&self) -> Result<(), String> {
        for (key, value) in [
            (
                "scheduler.intake_runs",
                u64::from(self.scheduler.intake_runs),
            ),
            ("publisher.queue", self.publisher.queue as u64),
            (
                "publisher.control_queue",
                self.publisher.control_queue as u64,
            ),
            (
                "publisher.control_report_attempts",
                u64::from(self.publisher.control_report_attempts),
            ),
            (
                "recovery.give_up_tries",
                u64::from(self.recovery.give_up_tries),
            ),
            ("runner.replay_batch", self.runner.replay_batch as u64),
        ] {
            if value == 0 {
                return Err(format!("station.{key}: at least 1"));
            }
        }
        for (key, limit) in [
            ("scheduler.event_queue", self.scheduler.event_queue),
            ("publisher.terminal_bytes", self.publisher.terminal_bytes),
        ] {
            if limit.get() == Some(0) {
                return Err(format!("station.{key}: at least 1"));
            }
        }
        self.node.validate()?;
        if self.oversight.page == 0 {
            return Err("station.oversight.page: at least 1".to_owned());
        }
        for (key, limit) in [
            ("oversight.max_page", self.oversight.max_page),
            ("oversight.scan", self.oversight.scan),
        ] {
            if limit.get() == Some(0) {
                return Err(format!("station.{key}: at least 1"));
            }
        }
        for name in &self.harness.os_env {
            let credential = crate::directorates::q::harness_accounts::CREDENTIAL_VARIABLES
                .iter()
                .any(|variable| variable.eq_ignore_ascii_case(name));
            if name.is_empty()
                || name.contains('=')
                || credential
                || name.to_ascii_uppercase().starts_with("AI6_")
            {
                return Err(format!(
                    "station.harness.os_env: {name:?} is no platform variable (a credential's \
                     variable and AI6's own are left to the account and the Station)"
                ));
            }
        }
        if self.ledger.bytes_per_token == 0 {
            return Err("station.ledger.bytes_per_token: at least 1".to_owned());
        }
        if self.scheduler.retry_spread_permille > 1000 {
            return Err("station.scheduler.retry_spread_permille: 0 to 1000".to_owned());
        }
        if self.accounts.unknown_use_permille > 1000 {
            return Err("station.accounts.unknown_use_permille: 0 to 1000".to_owned());
        }
        if self.accounts.host_fetch_timeout.get() == Some(std::time::Duration::ZERO) {
            return Err(
                "station.accounts.host_fetch_timeout: seconds past 0, or \"none\"".to_owned(),
            );
        }
        self.secret_prompts.validate()?;
        if self.peers.pin_attempts == 0 {
            return Err("station.peers.pin_attempts: at least 1".to_owned());
        }
        if self.peers.max_connections == 0 {
            return Err("station.peers.max_connections: at least 1".to_owned());
        }
        if self.peers.pin_ttl.get() == Some(std::time::Duration::ZERO) {
            return Err("station.peers.pin_ttl: seconds past 0, or \"none\"".to_owned());
        }
        if self.peers.device_ttl.get() == Some(std::time::Duration::ZERO) {
            return Err("station.peers.device_ttl: seconds past 0, or \"none\"".to_owned());
        }
        if self.peers.invitation_uses.get() == Some(0) {
            return Err("station.peers.invitation_uses: at least 1, or \"none\"".to_owned());
        }
        if self.peers.invitation_ttl.get() == Some(std::time::Duration::ZERO) {
            return Err("station.peers.invitation_ttl: seconds past 0, or \"none\"".to_owned());
        }
        if self.peers.handshake_timeout.0.is_zero() {
            return Err("station.peers.handshake_timeout: seconds past 0".to_owned());
        }
        if self.peers.rotate_check.0.is_zero() {
            return Err("station.peers.rotate_check: seconds past 0".to_owned());
        }
        if self.peers.join_timeout.0.is_zero() {
            return Err("station.peers.join_timeout: seconds past 0".to_owned());
        }
        for (key, seconds) in [
            ("harness.interrupt_grace", self.harness.interrupt_grace),
            (
                "head_of_station.dark_window",
                self.head_of_station.dark_window,
            ),
            ("accounts.script_time", self.accounts.script_time),
            ("accounts.login_read_retry", self.accounts.login_read_retry),
            ("accounts.login_read_keep", self.accounts.login_read_keep),
            (
                "accounts.login_read_timeout",
                self.accounts.login_read_timeout,
            ),
            ("accounts.sign_in_timeout", self.accounts.sign_in_timeout),
            ("overlays.copy_timeout", self.overlays.copy_timeout),
            ("overlays.tools_timeout", self.overlays.tools_timeout),
            ("charges.unanswered_window", self.charges.unanswered_window),
            ("charges.heal_answer_wait", self.charges.heal_answer_wait),
            (
                "transports.host_probe_wait",
                self.transports.host_probe_wait,
            ),
            (
                "transports.node_offers_wait",
                self.transports.node_offers_wait,
            ),
            ("transports.sources_idle", self.transports.sources_idle),
            (
                "transports.sources_secret_wait",
                self.transports.sources_secret_wait,
            ),
        ] {
            if seconds.0.is_zero() {
                return Err(format!("station.{key}: seconds past 0"));
            }
        }
        if self.accounts.script_operations == 0 {
            return Err("station.accounts.script_operations: at least 1".to_owned());
        }
        for (key, count) in [
            ("accounts.usage_reads", self.accounts.usage_reads),
            ("charges.heal_log_lines", self.charges.heal_log_lines),
        ] {
            if count == 0 {
                return Err(format!("station.{key}: at least 1"));
            }
        }
        if self.transports.sources_opens_per_minute == 0 || self.transports.sources_at_once == 0 {
            return Err(
                "station.transports.sources_opens_per_minute and sources_at_once: at least 1"
                    .to_owned(),
            );
        }
        if self.oversight.missions_page == 0 {
            return Err("station.oversight.missions_page: at least 1".to_owned());
        }
        for (key, limit) in [
            ("charges.said_bytes", self.charges.said_bytes),
            ("charges.tool_error_bytes", self.charges.tool_error_bytes),
            ("charges.failure_chars", self.charges.failure_chars),
            ("ledger.held_lines", self.ledger.held_lines),
            ("probes.claims", self.probes.claims),
            ("sources.error_bytes", self.sources.error_bytes),
            ("accounts.login_read_bytes", self.accounts.login_read_bytes),
            ("accounts.error_bytes", self.accounts.error_bytes),
            (
                "accounts.usage_result_chars",
                self.accounts.usage_result_chars,
            ),
            (
                "safehouses.rollover_reason_chars",
                self.safehouses.rollover_reason_chars,
            ),
            (
                "ledger.subagent_text_bytes",
                self.ledger.subagent_text_bytes,
            ),
        ] {
            if limit.get() == Some(0) {
                return Err(format!("station.{key}: at least 1, or \"none\""));
            }
        }
        Ok(())
    }
}

/// `[scheduler]`.
#[non_exhaustive]
#[derive(Clone, Debug, PartialEq, Eq, ToValue, FromValue, Schema, coqui_builder::Describe)]
#[map(deny_unknown_fields)]
pub struct SchedulerLimits {
    /// Events of one Run queued for its event pump; past it the oldest is dropped.
    #[schema(title = "Events queued per Run")]
    #[map(default = SchedulerLimits::default().event_queue)]
    pub event_queue: Limit,
    /// Seconds between scheduler rounds.
    #[schema(title = "Between scheduler rounds")]
    #[map(default = SchedulerLimits::default().interval)]
    pub interval: Seconds,
    /// Seconds before a Mission whose start failed is tried again; each further failure in a row
    /// doubles the wait, up to `retry_backoff_max`. `0` retries on the next round.
    #[schema(title = "Retry a failed Mission start after")]
    #[map(default = SchedulerLimits::default().retry_backoff)]
    pub retry_backoff: Seconds,
    /// Seconds the wait between tries of a Mission start grows to, at most.
    #[schema(title = "Longest wait between start retries")]
    #[map(default = SchedulerLimits::default().retry_backoff_max)]
    pub retry_backoff_max: Seconds,
    /// Permille of the wait between tries of a Mission start that each Mission adds a share of its
    /// own to, so that those that failed together do not all come back at once: at 500 a wait of
    /// 600 seconds is 600 to 900. `0` adds nothing.
    #[schema(title = "Spread of the wait between start retries")]
    #[map(default = SchedulerLimits::default().retry_spread_permille)]
    pub retry_spread_permille: u16,
    /// Failed starts of one Mission in a row, each for the same reason, after which the Operation's
    /// charge and a person are told in a Report that names the reason and what to do: eight take
    /// ten to sixteen minutes at the default waits. The tries go on, and the Report closes when the
    /// Mission starts. A Mission that waits for a place or an account is not counted. `0` files none.
    #[schema(title = "Failed starts before a Report")]
    #[map(default = SchedulerLimits::default().start_report_after)]
    pub start_report_after: u32,
    /// Seconds between the Station's check-ins with the Registry.
    #[schema(title = "Between check-ins with the Registry")]
    #[map(default = SchedulerLimits::default().check_in)]
    pub check_in: Seconds,
    /// Seconds a lease on a Mission's brief or Run lasts unless the Station renews it at a
    /// check-in. A Station whose check-ins can take longer than this loses its Missions to
    /// recovery.
    #[schema(title = "A Mission lease lasts")]
    #[map(default = SchedulerLimits::default().lease)]
    pub lease: Seconds,
    /// Seconds before its end that a Station holding M's key renews its own certificate by itself,
    /// or half of the certificate's life when that is shorter. It also renews one that names no
    /// prompt key, at its next check-in. `0` leaves both to a charge or a person.
    #[schema(title = "Renew this Station's certificate before its end")]
    #[map(default = SchedulerLimits::default().renew_certificate_before)]
    pub renew_certificate_before: Seconds,
    /// Times a brief is placed before it is filed as failed.
    #[schema(title = "Tries to place a brief")]
    #[map(default = SchedulerLimits::default().intake_runs)]
    pub intake_runs: u32,
    /// Bytes of the Agent role catalog and of the placement policies a check-in carries; past it,
    /// each is left out.
    #[schema(
        title = "Largest role catalog and placement policies",
        format = "bytes"
    )]
    #[map(default = SchedulerLimits::default().role_catalog_bytes)]
    pub role_catalog_bytes: Limit,
    /// Bytes of the provider catalog (each loaded provider with its configuration's schema and
    /// form) a check-in carries; past it, the schemas and forms are left out.
    #[schema(title = "Largest provider catalog", format = "bytes")]
    #[map(default = SchedulerLimits::default().provider_catalog_bytes)]
    pub provider_catalog_bytes: Limit,
    /// Libraries found on the plugin paths but not loaded that a check-in lists for a person to
    /// approve; past it, the rest are left out.
    #[schema(title = "Most unloaded libraries listed")]
    #[map(default = SchedulerLimits::default().found_libraries)]
    pub found_libraries: Limit,
    /// Seconds a Run this Station holds may make no progress (no output, no event with content)
    /// before the Station gives its brief back to be placed again; `none` never does.
    #[schema(title = "A claim may make no progress for")]
    #[map(default = SchedulerLimits::default().claim_progress)]
    pub claim_progress: TimeLimit,
    /// Seconds a Station that gave a brief back for making no progress is left out when the brief
    /// is placed again.
    #[schema(title = "A Station that gave a brief back is left out for")]
    #[map(default = SchedulerLimits::default().claim_exclusion)]
    pub claim_exclusion: Seconds,
    /// Seconds before a brief whose claim the Registry failed with an error is claimed again; each
    /// failure in a row doubles the wait, up to `claim_backoff_max`. `0` retries on the next
    /// round. Each failure is logged with the Registry's error. A claim that failed because the
    /// Registry could not be reached is tried again on the next round once a check-in reaches it.
    #[schema(title = "Retry a failed brief claim after")]
    #[map(default = SchedulerLimits::default().claim_backoff)]
    pub claim_backoff: Seconds,
    /// Seconds the wait between tries of a brief's claim grows to, at most.
    #[schema(title = "Longest wait between claim retries")]
    #[map(default = SchedulerLimits::default().claim_backoff_max)]
    pub claim_backoff_max: Seconds,
    /// Seconds a Run this Station started may send no first event from its harness before it
    /// counts as a failed start: the Station gives its brief back to be placed again, this
    /// Station included. `none` never does.
    #[schema(title = "A started Run may stay silent for")]
    #[map(default = SchedulerLimits::default().start_deadline)]
    pub start_deadline: TimeLimit,
    /// Seconds an operator control may take to apply, and the longest the control loop may go
    /// without coming round, before the control is rejected back to the operator and the Station
    /// reports itself degraded; `none` never does.
    #[schema(title = "A control may take")]
    #[map(default = SchedulerLimits::default().control_timeout)]
    pub control_timeout: TimeLimit,
    /// Seconds the Station waits for each of its loops when it stops.
    #[schema(title = "Wait for each loop when stopping")]
    #[map(default = SchedulerLimits::default().shutdown_wait)]
    pub shutdown_wait: Seconds,
    /// The Operation a fault of AI6 itself is filed in: a charge is told to propose a Mission there
    /// for one, with what it found. The charge still needs what lets it propose (a compartment with
    /// `mission.propose`, for one of another Operation).
    /// Default: none, which has charges tell a person in a Report.
    #[schema(title = "Operation for faults of AI6")]
    pub faults_operation: Option<String>,
}

impl Default for SchedulerLimits {
    fn default() -> Self {
        Self {
            event_queue: Limit::at(256),
            interval: Seconds(std::time::Duration::from_millis(500)),
            retry_backoff: Seconds::new(5),
            retry_backoff_max: Seconds::new(600),
            retry_spread_permille: 500,
            start_report_after: 8,
            check_in: Seconds::new(15),
            lease: Seconds::new(180),
            renew_certificate_before: Seconds::new(7 * 24 * 60 * 60),
            intake_runs: 3,
            role_catalog_bytes: Limit::at(512 * KIB),
            provider_catalog_bytes: Limit::at(512 * KIB),
            found_libraries: Limit::at(64),
            claim_progress: TimeLimit::secs(30 * 60),
            claim_exclusion: Seconds::new(15 * 60),
            claim_backoff: Seconds::new(5),
            claim_backoff_max: Seconds::new(60),
            start_deadline: TimeLimit::secs(10 * 60),
            control_timeout: TimeLimit::secs(120),
            shutdown_wait: Seconds::new(2),
            faults_operation: None,
        }
    }
}

/// `[publisher]`.
#[non_exhaustive]
#[derive(Clone, Debug, PartialEq, Eq, ToValue, FromValue, Schema, coqui_builder::Describe)]
#[map(deny_unknown_fields)]
pub struct PublisherLimits {
    /// Seconds one request to Universal Exports may take.
    #[schema(title = "Longest request to Universal Exports")]
    #[map(default = PublisherLimits::default().request_timeout)]
    pub request_timeout: Seconds,
    /// Events waiting for Universal Exports; past it output gives way, oldest first, and a Run's
    /// latest state is kept.
    #[schema(title = "Events waiting to publish")]
    #[map(default = PublisherLimits::default().queue)]
    pub queue: usize,
    /// Bytes of terminal output in one published frame. Longer output goes as several, and what
    /// Universal Exports states at registration lowers it. With room for its header, the default is
    /// the gateway's default `frame_bytes`.
    #[schema(title = "Terminal output in one frame", format = "bytes")]
    #[map(default = PublisherLimits::default().terminal_bytes)]
    pub terminal_bytes: Limit,
    /// Bytes of terminal output kept for a Run not yet bound to its Mission; past it the oldest
    /// goes.
    #[schema(
        title = "Terminal output kept before a Mission binds",
        format = "bytes"
    )]
    #[map(default = PublisherLimits::default().pre_bind_terminal_bytes)]
    pub pre_bind_terminal_bytes: Limit,
    /// Recently published events kept across all live Runs for a gateway restart.
    #[schema(title = "Published events kept for replay")]
    #[map(default = PublisherLimits::default().replay_events)]
    pub replay_events: Limit,
    /// Bytes of published terminal output kept across all live Runs for a gateway restart.
    #[schema(title = "Published output kept for replay", format = "bytes")]
    #[map(default = PublisherLimits::default().replay_bytes)]
    pub replay_bytes: Limit,
    /// Recently published events kept for one Run, so a busy Run cannot push another's history
    /// out of the replay.
    #[schema(title = "Published events kept for replay per Run")]
    #[map(default = PublisherLimits::default().replay_events_per_run)]
    pub replay_events_per_run: Limit,
    /// Bytes of published terminal output kept for one Run.
    #[schema(title = "Published output kept for replay per Run", format = "bytes")]
    #[map(default = PublisherLimits::default().replay_bytes_per_run)]
    pub replay_bytes_per_run: Limit,
    /// Seconds before a failed publication is tried again; each try doubles it, up to
    /// `retry_max_delay`.
    #[schema(title = "Retry a failed publication after")]
    #[map(default = PublisherLimits::default().publish_retry_delay)]
    pub publish_retry_delay: Seconds,
    /// The longest pause between tries, of a publication or of an input or control poll.
    #[schema(title = "Longest pause between tries")]
    #[map(default = PublisherLimits::default().retry_max_delay)]
    pub retry_max_delay: Seconds,
    /// Seconds between registering every live Run again, which is how a gateway restarted during
    /// a quiet spell learns of them.
    #[schema(title = "Register live Runs again every")]
    #[map(default = PublisherLimits::default().refresh_every)]
    pub refresh_every: Seconds,
    /// Seconds before a failed input or control poll is tried again; each try doubles it, up to
    /// `retry_max_delay`.
    #[schema(title = "Retry a failed input or control poll after")]
    #[map(default = PublisherLimits::default().input_retry_delay)]
    pub input_retry_delay: Seconds,
    /// Seconds Universal Exports holds a control poll open; kept under `request_timeout`.
    #[schema(title = "Control poll held open")]
    #[map(default = PublisherLimits::default().control_wait)]
    pub control_wait: Seconds,
    /// Seconds Universal Exports holds an input poll open; a keystroke ends it at once, so a long
    /// wait costs no delay. The gateway's `max_poll_wait` bounds it.
    #[schema(title = "Input poll held open")]
    #[map(default = PublisherLimits::default().input_wait)]
    pub input_wait: Seconds,
    /// Mission controls queued for the scheduler.
    #[schema(title = "Mission controls queued")]
    #[map(default = PublisherLimits::default().control_queue)]
    pub control_queue: usize,
    /// Times the outcome of a control is reported.
    #[schema(title = "Tries to report a control's outcome")]
    #[map(default = PublisherLimits::default().control_report_attempts)]
    pub control_report_attempts: u32,
    /// Whether the Station holds one link to Universal Exports, proved by the key it enrolled,
    /// for its Runs, controls and terminal input. `auto` tries the link and publishes over HTTP
    /// while it is down; `on` insists on it and reports a Station that cannot hold it, still
    /// publishing over HTTP meanwhile so nothing is lost; `off` never dials.
    #[schema(title = "Link to Universal Exports")]
    #[map(default = PublisherLimits::default().gateway_link)]
    pub gateway_link: GatewayLink,
    /// Seconds a link has, from connecting, to prove the gateway's key and be welcomed.
    #[schema(title = "A link must be proved within")]
    #[map(default = PublisherLimits::default().link_proof_wait)]
    pub link_proof_wait: Seconds,
    /// Seconds between heartbeats on the link; a quiet link whose gateway answers none within
    /// `link_heartbeat_misses` of them is taken as lost.
    #[schema(title = "Heartbeat on the link")]
    #[map(default = PublisherLimits::default().link_heartbeat)]
    pub link_heartbeat: Seconds,
    /// Heartbeats the gateway may leave unanswered before the link is taken as lost.
    #[schema(title = "Heartbeats the link may miss")]
    #[map(default = PublisherLimits::default().link_heartbeat_misses)]
    pub link_heartbeat_misses: u32,
}

/// Whether a Station holds a link to Universal Exports, `[publisher] gateway_link`.
#[non_exhaustive]
#[derive(
    Clone, Copy, Debug, Default, PartialEq, Eq, ToValue, FromValue, Schema, coqui_builder::Describe,
)]
pub enum GatewayLink {
    /// Try the link, and publish over HTTP while it is down. The default.
    #[default]
    #[map(rename = "auto")]
    #[schema(label = "Try the link, fall back to HTTP")]
    Auto,
    /// Insist on the link: a Station that cannot hold it says so at check-in and in its log, and
    /// publishes over HTTP meanwhile.
    #[map(rename = "on")]
    #[schema(label = "Hold the link, report when it is down")]
    On,
    /// Never dial: every request is HTTP.
    #[map(rename = "off")]
    #[schema(label = "HTTP only")]
    Off,
}

impl GatewayLink {
    /// The setting's spelling.
    #[must_use]
    pub fn name(self) -> &'static str {
        match self {
            Self::Auto => "auto",
            Self::On => "on",
            Self::Off => "off",
        }
    }

    /// Whether the Station dials at all.
    #[must_use]
    pub fn dials(self) -> bool {
        self != Self::Off
    }
}

impl Default for PublisherLimits {
    fn default() -> Self {
        Self {
            request_timeout: Seconds::new(2),
            queue: 64,
            terminal_bytes: Limit::at(192 * 1024),
            pre_bind_terminal_bytes: Limit::at(MIB),
            replay_events: Limit::at(128),
            replay_bytes: Limit::at(8 * MIB),
            replay_events_per_run: Limit::at(32),
            replay_bytes_per_run: Limit::at(2 * MIB),
            publish_retry_delay: Seconds(std::time::Duration::from_millis(500)),
            retry_max_delay: Seconds::new(30),
            refresh_every: Seconds::new(15),
            input_retry_delay: Seconds(std::time::Duration::from_millis(100)),
            control_wait: Seconds::new(1),
            input_wait: Seconds::new(20),
            control_queue: 16,
            control_report_attempts: 3,
            gateway_link: GatewayLink::Auto,
            link_proof_wait: Seconds::new(10),
            link_heartbeat: Seconds::new(15),
            link_heartbeat_misses: 3,
        }
    }
}

/// `[sources]`.
#[non_exhaustive]
#[derive(Clone, Debug, PartialEq, Eq, ToValue, FromValue, Schema, coqui_builder::Describe)]
#[map(deny_unknown_fields)]
pub struct SourceLimits {
    /// Seconds between polls of a Source whose `interval_secs` is not set.
    #[schema(title = "Between polls of a Source")]
    #[map(default = SourceLimits::default().poll)]
    pub poll: Seconds,
    /// The shortest interval a Source is polled at, in seconds; a smaller `interval_secs` is raised
    /// to it, and 0 takes the floor away.
    #[schema(title = "Shortest poll of a Source")]
    #[map(default = SourceLimits::default().min_poll)]
    pub min_poll: Seconds,
    /// Seconds between rounds reporting finished briefs to their Sources.
    #[schema(title = "Report finished briefs every")]
    #[map(default = SourceLimits::default().report_every)]
    pub report_every: Seconds,
    /// Seconds between rounds firing Sleepers.
    #[schema(title = "Fire Sleepers every")]
    #[map(default = SourceLimits::default().sleeper_every)]
    pub sleeper_every: Seconds,
    /// Seconds between rounds sending the outbox of tracker writes.
    #[schema(title = "Send the tracker outbox every")]
    #[map(default = SourceLimits::default().outbox_every)]
    pub outbox_every: Seconds,
    /// Seconds between rounds reading new comments on the issues Missions are linked to.
    #[schema(title = "Read new issue comments every")]
    #[map(default = SourceLimits::default().reply_every)]
    pub reply_every: Seconds,
    /// Outbox entries sent in one round.
    #[schema(title = "Outbox entries sent per round")]
    #[map(default = SourceLimits::default().outbox_batch)]
    pub outbox_batch: Limit,
    /// Sends tried before an outbox entry fails.
    #[schema(title = "Tries to send an outbox entry")]
    #[map(default = SourceLimits::default().send_attempts)]
    pub send_attempts: Limit,
    /// Seconds before a failed send is tried again; each run doubles it.
    #[schema(title = "Retry a failed send after")]
    #[map(default = SourceLimits::default().retry_backoff)]
    pub retry_backoff: Seconds,
    /// Stored replies of linked issues shown at once: by `issue_read` the newest, and to a
    /// standing Sleeper's window the oldest it was not told yet; the rest wait for the next window.
    #[schema(title = "Replies shown of a linked issue")]
    #[map(default = SourceLimits::default().replies_read)]
    pub replies_read: Limit,
    /// Seconds between rounds reading the newest settled items again, so a label taken off one
    /// is seen and its return reopens it.
    #[schema(title = "Read settled items every")]
    #[map(default = SourceLimits::default().reopen_watch_every)]
    pub reopen_watch_every: Seconds,
    /// Settled items read in each of those rounds, per tracker instance, newest first; each is
    /// one request to the tracker.
    #[schema(title = "Settled items read per round")]
    #[map(default = SourceLimits::default().reopen_watch)]
    pub reopen_watch: Limit,
    /// Seconds one ask for a live tracker read waits at Universal Exports before asking again.
    #[schema(title = "Wait for a live tracker read")]
    #[map(default = SourceLimits::default().read_wait)]
    pub read_wait: Seconds,
    /// The most bytes of one live tracker read Universal Exports asks for.
    #[schema(title = "Longest live tracker read asked for", format = "bytes")]
    #[map(default = SourceLimits::default().read_bytes)]
    pub read_bytes: Limit,
    /// Poll intervals a Source may go without a finished poll before the Station is degraded and
    /// names it; `none` never flags one.
    #[schema(title = "Polls a Source may miss")]
    #[map(default = SourceLimits::default().missed_polls)]
    pub missed_polls: Limit,
    /// Seconds between checks that each tracker instance still takes writes; `none` never checks.
    #[schema(title = "Check a tracker's write path every")]
    #[map(default = SourceLimits::default().canary_every)]
    pub canary_every: TimeLimit,
    /// Seconds before a charge that could not be told of an item, or of a Report that is open again,
    /// is told again by the Headquarters Station; `none` tells it again only when the item changes.
    #[schema(title = "Tell a missed item again after")]
    #[map(default = SourceLimits::default().retry_untold_every)]
    pub retry_untold_every: TimeLimit,
    /// Seconds one poll of a Source may run, fetching included, before it is abandoned: the poll
    /// is marked failed, the desk goes on to the other Sources, and what the abandoned poll
    /// returns later is dropped. `none` waits without end, so one wedged poll stalls every Source.
    #[schema(title = "Longest poll of a Source")]
    #[map(default = SourceLimits::default().poll_deadline)]
    pub poll_deadline: TimeLimit,
    /// The longest, in seconds, a Source is left alone after its tracker asked for a wait (a rate
    /// limit's `Retry-After`): a longer ask is cut to this. 0 ignores what the tracker asks and
    /// polls at the normal interval.
    #[schema(title = "Longest wait a tracker may ask for")]
    #[map(default = SourceLimits::default().retry_after_max)]
    pub retry_after_max: Seconds,
    /// Bytes kept of why a Source's poll failed, or why its charge was not told of an item; a
    /// longer reason is cut and ends in `…`. `none` keeps it whole.
    #[schema(title = "Longest Source failure kept", format = "bytes")]
    #[map(default = SourceLimits::default().error_bytes)]
    pub error_bytes: Limit,
}

impl Default for SourceLimits {
    fn default() -> Self {
        Self {
            poll: Seconds::new(60),
            min_poll: Seconds::new(10),
            report_every: Seconds::new(15),
            sleeper_every: Seconds::new(20),
            outbox_every: Seconds::new(5),
            reply_every: Seconds::new(60),
            outbox_batch: Limit::at(20),
            send_attempts: Limit::at(5),
            retry_backoff: Seconds::new(30),
            replies_read: Limit::at(10),
            reopen_watch_every: Seconds::new(300),
            reopen_watch: Limit::at(20),
            read_wait: Seconds::new(20),
            read_bytes: Limit::at(16 * 1024),
            missed_polls: Limit::at(3),
            canary_every: TimeLimit::secs(15 * 60),
            retry_untold_every: TimeLimit::secs(60),
            poll_deadline: TimeLimit::secs(120),
            retry_after_max: Seconds::new(3_600),
            error_bytes: Limit::at(KIB),
        }
    }
}

/// `[transports]`.
#[non_exhaustive]
#[derive(Clone, Debug, PartialEq, Eq, ToValue, FromValue, Schema, coqui_builder::Describe)]
#[map(deny_unknown_fields)]
pub struct TransportLimits {
    /// Seconds before a Theater the Station could not reach, or found with a source unavailable, is probed again;
    /// each further miss doubles the wait, up to `reprobe_max`.
    #[schema(title = "Probe a failed Theater again after")]
    #[map(default = TransportLimits::default().reprobe_after)]
    pub reprobe_after: Seconds,
    /// The longest wait, in seconds, between probes of a Theater that stays unreachable.
    #[schema(title = "Longest wait between probes of a failed Theater")]
    #[map(default = TransportLimits::default().reprobe_max)]
    pub reprobe_max: Seconds,
    /// Seconds between looks over a Theater for its requirements and ambient credentials.
    #[schema(title = "Look a Theater over every")]
    #[map(default = TransportLimits::default().report_every)]
    pub report_every: Seconds,
    /// Seconds the `uname` that names a Theater's system may take, more than 0. A Theater that
    /// does not answer in time has no known system for now. Read as the Station starts.
    #[schema(title = "Longest look at a host's system", format = "seconds")]
    #[map(default = TransportLimits::default().host_probe_wait)]
    #[builder(rank = "descending")]
    pub host_probe_wait: Seconds,
    /// Seconds a Bohío node is given to say what it offers this Station, more than 0. Read as the
    /// Station starts.
    #[schema(title = "Longest wait for a node's offers", format = "seconds")]
    #[map(default = TransportLimits::default().node_offers_wait)]
    #[builder(rank = "descending")]
    pub node_offers_wait: Seconds,
    /// Seconds after which the node this Station made for a Theater with `sources` ends when nothing was asked of it
    /// and nothing runs there, more than 0; the next use makes it again. Read as the Station starts.
    #[schema(title = "Keep an unused Theater's own node", format = "seconds")]
    #[map(default = TransportLimits::default().sources_idle)]
    #[builder(rank = "descending")]
    pub sources_idle: Seconds,
    /// How many commands, terminals and transfers the Station may begin in a minute on a Theater with `sources`, at
    /// least 1. Read as the Station starts.
    #[schema(title = "Uses of a Theater's own node in a minute")]
    #[map(default = TransportLimits::default().sources_opens_per_minute)]
    #[builder(rank = "descending")]
    pub sources_opens_per_minute: u32,
    /// How many commands, terminals and transfers may be open at once on a Theater with `sources`, at least 1. Read as
    /// the Station starts.
    #[schema(title = "Uses of a Theater's own node at once")]
    #[map(default = TransportLimits::default().sources_at_once)]
    #[builder(rank = "descending")]
    pub sources_at_once: usize,
    /// Seconds the reading of a secret that a Theater's `sources` name may take, more than 0: it is read whenever
    /// something is opened there, which fails when it takes longer. Read as the Station starts.
    #[schema(title = "Longest wait for a source's secret", format = "seconds")]
    #[map(default = TransportLimits::default().sources_secret_wait)]
    #[builder(rank = "descending")]
    pub sources_secret_wait: Seconds,
}

impl Default for TransportLimits {
    fn default() -> Self {
        Self {
            reprobe_after: Seconds::new(60),
            reprobe_max: Seconds::new(600),
            report_every: Seconds::new(300),
            host_probe_wait: Seconds::new(10),
            node_offers_wait: Seconds::new(10),
            sources_idle: Seconds::new(120),
            sources_opens_per_minute: 60_000,
            sources_at_once: 256,
            sources_secret_wait: Seconds::new(10),
        }
    }
}

/// `[recovery]`.
#[non_exhaustive]
#[derive(Clone, Debug, PartialEq, Eq, ToValue, FromValue, Schema, coqui_builder::Describe)]
#[map(deny_unknown_fields)]
pub struct RecoveryLimits {
    /// Seconds before the first try to re-attach to a Run; each failed try doubles it.
    #[schema(title = "First re-attach try after")]
    #[map(default = RecoveryLimits::default().first_reattach_delay)]
    pub first_reattach_delay: Seconds,
    /// The longest wait between tries, in seconds.
    #[schema(title = "Longest wait between re-attach tries")]
    #[map(default = RecoveryLimits::default().max_reattach_delay)]
    pub max_reattach_delay: Seconds,
    /// Tries at a Registry step a concurrent renewal can refuse, when the Station gives a lease up.
    #[schema(title = "Tries to give a lease up")]
    #[map(default = RecoveryLimits::default().give_up_tries)]
    pub give_up_tries: u32,
    /// Seconds between writes of a Run's recent events to its record.
    #[schema(title = "Write a Run's recent events every")]
    #[map(default = RecoveryLimits::default().notes_every)]
    pub notes_every: Seconds,
    /// Seconds the look at whether a Run's Theater still answers may take.
    #[schema(title = "Longest look at a Theater")]
    #[map(default = RecoveryLimits::default().probe_timeout)]
    pub probe_timeout: Seconds,
    /// Tries at a `check_approval` round trip on the gate of a re-attached Run before it goes on;
    /// each failed try waits the first re-attach delay. `0` skips the check, which is
    /// reported on the Mission's timeline at each re-attach.
    #[schema(title = "Tries to check a re-attached Run's gate")]
    #[map(default = RecoveryLimits::default().gate_check_tries)]
    pub gate_check_tries: u32,
}

impl Default for RecoveryLimits {
    fn default() -> Self {
        Self {
            first_reattach_delay: Seconds::new(5),
            max_reattach_delay: Seconds::new(60),
            give_up_tries: 10,
            notes_every: Seconds::new(15),
            probe_timeout: Seconds::new(30),
            gate_check_tries: 3,
        }
    }
}

/// `[vetting]`.
#[non_exhaustive]
#[derive(Clone, Debug, PartialEq, Eq, ToValue, FromValue, Schema, coqui_builder::Describe)]
#[map(deny_unknown_fields)]
pub struct VettingLimits {
    /// Findings kept per verdict.
    #[schema(title = "Findings kept per verdict")]
    #[map(default = VettingLimits::default().findings)]
    pub findings: Limit,
    /// Other work a review brief lists for the reviewer.
    #[schema(title = "Other work a review brief lists")]
    #[map(default = VettingLimits::default().review_work)]
    pub review_work: Limit,
    /// Bytes of a finding's detail, of the lines a review brief quotes, and of a vetting timeline
    /// detail.
    #[schema(title = "Longest finding detail", format = "bytes")]
    #[map(default = VettingLimits::default().detail_bytes)]
    pub detail_bytes: Limit,
    /// Manipulation phrases an Operation may screen for; past it, or past `phrase_bytes`, screened
    /// briefs are held.
    #[schema(title = "Manipulation phrases per Operation")]
    #[map(default = VettingLimits::default().phrases)]
    pub phrases: Limit,
    /// Bytes of one such phrase.
    #[schema(title = "Longest manipulation phrase", format = "bytes")]
    #[map(default = VettingLimits::default().phrase_bytes)]
    pub phrase_bytes: Limit,
    /// Seconds of the rolling window hourly rates are counted over.
    #[schema(title = "Rates are counted over")]
    #[map(default = VettingLimits::default().rate_window)]
    pub rate_window: Seconds,
    /// Pending Mission proposals looked at per Operation each round, within
    /// `[registry.limits.proposals] results`.
    #[schema(title = "Proposals looked at per round")]
    #[map(default = VettingLimits::default().proposals)]
    pub proposals: Limit,
    /// Seconds the green ink request a class authorisation approves for a proposal lasts.
    #[schema(title = "A proposal's green ink request lasts")]
    #[map(default = VettingLimits::default().proposal_request_ttl)]
    pub proposal_request_ttl: Seconds,
    /// Seconds a proposal waits before M promotes it on its own.
    #[schema(title = "A proposal waits before it is promoted")]
    #[map(default = VettingLimits::default().proposal_settle)]
    pub proposal_settle: Seconds,
    /// Seconds between looks at rate holds for expiry.
    #[schema(title = "Look at rate holds every")]
    #[map(default = VettingLimits::default().expiry_sweep)]
    pub expiry_sweep: Seconds,
    /// Bytes at the end of a review's answer searched for its verdict; the answer ends the message.
    #[schema(title = "Review answer searched", format = "bytes")]
    #[map(default = VettingLimits::default().answer_tail_bytes)]
    pub answer_tail_bytes: Limit,
    /// Seconds a Source's issue templates, read through it, are remembered before they are read
    /// again; 0 reads them for every brief that needs them.
    #[schema(title = "Remember issue templates for")]
    #[map(default = VettingLimits::default().template_age)]
    pub template_age: Seconds,
}

impl Default for VettingLimits {
    fn default() -> Self {
        Self {
            findings: Limit::at(16),
            review_work: Limit::at(50),
            detail_bytes: Limit::at(256),
            phrases: Limit::at(256),
            phrase_bytes: Limit::at(256),
            rate_window: Seconds::new(3_600),
            proposals: Limit::at(500),
            proposal_request_ttl: Seconds::new(3_600),
            proposal_settle: Seconds::new(30),
            expiry_sweep: Seconds::new(60),
            answer_tail_bytes: Limit::at(16 * KIB),
            template_age: Seconds::new(3_600),
        }
    }
}

/// `[review]`.
#[non_exhaustive]
#[derive(Clone, Debug, PartialEq, Eq, ToValue, FromValue, Schema, coqui_builder::Describe)]
#[map(deny_unknown_fields)]
pub struct ReviewLimits {
    /// Bytes of a Mission's brief a reviewer is given.
    #[schema(title = "Goals a reviewer reads", format = "bytes")]
    #[map(default = ReviewLimits::default().goals_bytes)]
    pub goals_bytes: Limit,
    /// Bytes of an Agent's plan or final message a reviewer is given.
    #[schema(title = "Report a reviewer reads", format = "bytes")]
    #[map(default = ReviewLimits::default().submitted_bytes)]
    pub submitted_bytes: Limit,
    /// Bytes of a Mission's change a reviewer is given; a change cut here says so.
    #[schema(title = "Change a reviewer reads", format = "bytes")]
    #[map(default = ReviewLimits::default().diff_bytes)]
    pub diff_bytes: Limit,
    /// Commits listed for a reviewer.
    #[schema(title = "Commits a reviewer is shown")]
    #[map(default = ReviewLimits::default().commits)]
    pub commits: Limit,
    /// Reasons kept from one vote, and told to an author sent back.
    #[schema(title = "Reasons kept per vote")]
    #[map(default = ReviewLimits::default().reasons)]
    pub reasons: Limit,
    /// Bytes of one reason, and of a line a review records.
    #[schema(title = "Longest reason", format = "bytes")]
    #[map(default = ReviewLimits::default().reason_bytes)]
    pub reason_bytes: Limit,
    /// Bytes at the end of a reviewer's answer searched for its vote; the vote ends the message.
    #[schema(title = "Reviewer's answer searched", format = "bytes")]
    #[map(default = ReviewLimits::default().answer_tail_bytes)]
    pub answer_tail_bytes: Limit,
    /// Times a Station tries a write to a review another Station keeps writing first, before it
    /// logs that and leaves it for the next round.
    #[schema(title = "Tries of a contested write")]
    #[map(default = ReviewLimits::default().write_tries)]
    pub write_tries: Limit,
    /// How recent a Station's check-in must be for the handlers it reports to count when a panel
    /// is filled.
    #[schema(title = "Handlers reported within")]
    #[map(default = ReviewLimits::default().station_window)]
    pub station_window: Seconds,
}

impl Default for ReviewLimits {
    fn default() -> Self {
        Self {
            goals_bytes: Limit::at(32 * KIB),
            submitted_bytes: Limit::at(32 * KIB),
            diff_bytes: Limit::at(64 * KIB),
            commits: Limit::at(100),
            reasons: Limit::at(16),
            reason_bytes: Limit::at(KIB),
            answer_tail_bytes: Limit::at(16 * KIB),
            write_tries: Limit::at(16),
            station_window: Seconds::new(300),
        }
    }
}

/// `[accounts]`.
#[non_exhaustive]
#[derive(Clone, Debug, PartialEq, Eq, ToValue, FromValue, Schema, coqui_builder::Describe)]
#[map(deny_unknown_fields)]
pub struct AccountLimits {
    /// Seconds past a reported reset before a Run parked on a limit resumes.
    #[schema(title = "Wait past a reported reset")]
    #[map(default = AccountLimits::default().reset_grace)]
    pub reset_grace: Seconds,
    /// Thousandths used an account whose provider reported nothing counts as, 0 to 1,000.
    #[schema(title = "Use assumed when none is reported")]
    #[map(default = AccountLimits::default().unknown_use_permille)]
    pub unknown_use_permille: u16,
    /// Seconds a claim on an account lasts unless the Station renews it at check-in.
    #[schema(title = "A claim on an account lasts")]
    #[map(default = AccountLimits::default().claim_ttl)]
    pub claim_ttl: Seconds,
    /// The longest a limited account is kept out, in seconds, whatever reset time its provider
    /// reports.
    #[schema(title = "Longest a limited account stays out")]
    #[map(default = AccountLimits::default().limit_horizon)]
    pub limit_horizon: Seconds,
    /// Seconds a pool account's login command may take.
    #[schema(title = "Longest account login")]
    #[map(default = AccountLimits::default().login_timeout)]
    pub login_timeout: Seconds,
    /// Seconds a person's sign-in to an account may take from its start to its end, more than 0; past them it ends and
    /// nothing is kept. A one-time code is good for 15 minutes at Codex.
    #[schema(title = "Longest sign-in of a person")]
    #[map(default = AccountLimits::default().sign_in_timeout)]
    pub sign_in_timeout: Seconds,
    /// Seconds between this Station's looks at the models each account and route may use; 0 never
    /// looks on its own.
    #[schema(title = "Look at the models every")]
    #[map(default = AccountLimits::default().models_every)]
    pub models_every: Seconds,
    /// Accounts and routes a look at the models asks at once; `null` asks every one at once, and
    /// 0 asks none, so a look changes nothing.
    #[schema(title = "Model listings at once")]
    #[map(default = AccountLimits::default().model_probes)]
    pub model_probes: Limit,
    /// Seconds a look waits for one account's or route's model listing; one that takes longer
    /// keeps the list it had before, or is unknown.
    #[schema(title = "Longest model listing")]
    #[map(default = AccountLimits::default().model_probe_timeout)]
    pub model_probe_timeout: TimeLimit,
    /// Seconds between the Headquarters Station's rounds over the logins kept in the Registry; 0
    /// runs none.
    #[schema(title = "Between login renewal rounds")]
    #[map(default = AccountLimits::default().renew_every)]
    pub renew_every: Seconds,
    /// Seconds before a login's known end at which a round renews it: well before its harness's
    /// own threshold, so a Run's harness has no reason to.
    #[schema(title = "Renew a login this long before it ends")]
    #[map(default = AccountLimits::default().renew_within)]
    pub renew_within: Seconds,
    /// Seconds since a login was last renewed at which a round renews it, where its end cannot
    /// be read.
    #[schema(title = "Renew a login of unknown end after")]
    #[map(default = AccountLimits::default().renew_after)]
    pub renew_after: Seconds,
    /// Seconds a login's renewal command may take; never past its lease.
    #[schema(title = "Longest login renewal")]
    #[map(default = AccountLimits::default().renew_timeout)]
    pub renew_timeout: Seconds,
    /// Seconds a Station holds a login's renewal lease; another may take it after that.
    #[schema(title = "A login's renewal lease lasts")]
    #[map(default = AccountLimits::default().renew_lease)]
    pub renew_lease: Seconds,
    /// Seconds before the first retry of a failed renewal; each failure doubles it.
    #[schema(title = "First wait after a failed renewal")]
    #[map(default = AccountLimits::default().renew_backoff)]
    pub renew_backoff: Seconds,
    /// The longest wait between retries of a failed renewal, in seconds.
    #[schema(title = "Longest wait after a failed renewal")]
    #[map(default = AccountLimits::default().renew_backoff_max)]
    pub renew_backoff_max: Seconds,
    /// Failed renewals in a row before an account is marked as needing a person; `null` never
    /// marks one.
    #[schema(title = "Failed renewals before a person is needed")]
    #[map(default = AccountLimits::default().renew_attempts)]
    pub renew_attempts: Limit,
    /// Bytes an account provider written in a script may send in one request through the egress the Station
    /// lends it, and read of one answer; a request or an answer past it is refused. `null` bounds neither.
    #[schema(
        title = "Longest request and answer of a provider's fetch",
        format = "bytes"
    )]
    #[map(default = AccountLimits::default().host_fetch_bytes)]
    #[builder(rank = "descending")]
    pub host_fetch_bytes: Limit,
    /// Seconds one request an account provider written in a script makes through the egress the Station lends
    /// it may take, connecting and reading the answer included. `null` waits without end.
    #[schema(title = "Longest fetch of a provider")]
    #[map(default = AccountLimits::default().host_fetch_timeout)]
    #[builder(rank = "descending")]
    pub host_fetch_timeout: TimeLimit,
    /// Where an account provider written in a script may send a request: `account` (the default) only to the
    /// scheme, host and port of the account's own address settings and of its kind's endpoint defaults, or `any` to
    /// every address but link-local and cloud metadata ones, which are never reached. With `any` the
    /// account's credential can be sent anywhere the Station can reach.
    #[schema(title = "Addresses a provider's fetch may reach")]
    #[map(default = AccountLimits::default().host_fetch_origins)]
    pub host_fetch_origins: FetchOrigins,
    /// Secrets one call of an account provider written in a script may ask the host for; past it a lookup answers
    /// busy. `null` bounds it. 0 gives a provider no secret.
    #[schema(title = "Secret lookups of one provider call")]
    #[map(default = AccountLimits::default().host_secret_lookups)]
    #[builder(rank = "descending")]
    pub host_secret_lookups: Limit,
    /// Requests one call of an account provider written in a script may make; past it a fetch answers busy. `null`
    /// bounds it. 0 turns fetches off.
    #[schema(title = "Fetches of one provider call")]
    #[map(default = AccountLimits::default().host_fetches)]
    #[builder(rank = "descending")]
    pub host_fetches: Limit,
    /// Refused lookups of one call that are audited one by one; the rest are counted in one
    /// `account.host.refused.capped` record. `null` audits them all.
    #[schema(title = "Refusals of one provider call audited one by one")]
    #[map(default = AccountLimits::default().host_refusals_audited)]
    #[builder(rank = "descending")]
    pub host_refusals_audited: Limit,
    /// Operations one call of an account provider written in a script may run, at least 1. A
    /// provider's call reads a plan's usage, not a computation. Read as the Station starts.
    #[schema(title = "Operations of one provider call")]
    #[map(default = AccountLimits::default().script_operations)]
    #[builder(rank = "descending")]
    pub script_operations: u64,
    /// Seconds one call of an account provider written in a script may run, more than 0. Read as
    /// the Station starts.
    #[schema(title = "Longest provider call", format = "seconds")]
    #[map(default = AccountLimits::default().script_time)]
    #[builder(rank = "descending")]
    pub script_time: Seconds,
    /// Bytes of a provider's error that are kept and shown; a longer one is cut and ends in `...`.
    /// `none` keeps it whole.
    #[schema(title = "Longest provider error kept", format = "bytes")]
    #[map(default = AccountLimits::default().error_bytes)]
    #[builder(rank = "descending")]
    pub error_bytes: Limit,
    /// Characters of the result of a person's request to read an account's usage that are kept;
    /// the request says how many were cut. `none` keeps it whole.
    #[schema(title = "Longest usage request result kept")]
    #[map(default = AccountLimits::default().usage_result_chars)]
    #[builder(rank = "descending")]
    pub usage_result_chars: Limit,
    /// Seconds before a provider that could not say whose a login a Run renewed is (a timeout, a 429,
    /// a 5xx) is asked again; until it answers the renewed login is neither kept nor replaced.
    #[schema(title = "Ask again whose a renewed login is after")]
    #[map(default = AccountLimits::default().login_read_retry)]
    pub login_read_retry: Seconds,
    /// Seconds the home of a Mission that is over is kept for a renewed login whose account the
    /// provider could not say; after them the home is removed and that login with it.
    #[schema(title = "Keep a finished Mission's unread login for")]
    #[map(default = AccountLimits::default().login_read_keep)]
    pub login_read_keep: Seconds,
    /// Seconds one read of whose a Claude login is may take, more than 0; past it the login's
    /// account stays unknown until the next read.
    #[schema(title = "Longest read of a login's account")]
    #[map(default = AccountLimits::default().login_read_timeout)]
    pub login_read_timeout: Seconds,
    /// Bytes read of the provider's answer to whose a login is; a longer answer is not read, and
    /// the login's account stays unknown. `none` reads it whole.
    #[schema(title = "Largest answer to whose a login is", format = "bytes")]
    #[map(default = AccountLimits::default().login_read_bytes)]
    pub login_read_bytes: Limit,
    /// Accounts whose usage is read at once before a Run is given one of them, at least 1; the
    /// rest wait their turn, so fewer make a start with many accounts slower.
    #[schema(title = "Usage reads at once")]
    #[map(default = AccountLimits::default().usage_reads)]
    pub usage_reads: u32,
}

/// Where a script account provider's fetch may go, `[accounts] host_fetch_origins`.
#[non_exhaustive]
#[derive(
    Clone, Copy, Debug, Default, PartialEq, Eq, ToValue, FromValue, Schema, coqui_builder::Describe,
)]
pub enum FetchOrigins {
    /// Only the origins (scheme, host and port) of the account's own address settings and its kind's endpoint
    /// defaults. The default.
    #[default]
    #[map(rename = "account")]
    #[schema(label = "The account's own addresses")]
    Account,
    /// Any address but a link-local or cloud metadata one.
    #[map(rename = "any")]
    #[schema(label = "Any address")]
    Any,
}

impl Default for AccountLimits {
    fn default() -> Self {
        Self {
            reset_grace: Seconds::new(15),
            unknown_use_permille: 500,
            claim_ttl: Seconds(crate::directorates::registry::store::DEFAULT_LEASE),
            limit_horizon: Seconds::new(8 * DAY),
            login_timeout: Seconds::new(60),
            sign_in_timeout: Seconds::new(900),
            models_every: Seconds::new(3_600),
            model_probes: Limit::at(4),
            model_probe_timeout: TimeLimit::secs(20),
            renew_every: Seconds::new(600),
            renew_within: Seconds::new(3_600),
            renew_after: Seconds::new(6 * DAY),
            renew_timeout: Seconds::new(120),
            renew_lease: Seconds::new(300),
            renew_backoff: Seconds::new(300),
            renew_backoff_max: Seconds::new(6 * 3_600),
            renew_attempts: Limit::at(5),
            host_fetch_bytes: Limit::at(MIB),
            host_fetch_timeout: TimeLimit::secs(30),
            host_fetch_origins: FetchOrigins::Account,
            host_secret_lookups: Limit::at(8),
            host_fetches: Limit::at(16),
            host_refusals_audited: Limit::at(4),
            script_operations: 5_000_000,
            script_time: Seconds::new(120),
            error_bytes: Limit::at(512),
            usage_result_chars: Limit::at(300),
            login_read_retry: Seconds::new(60),
            login_read_keep: Seconds::new(3_600),
            login_read_timeout: Seconds::new(15),
            login_read_bytes: Limit::at(256 * KIB),
            usage_reads: 4,
        }
    }
}

/// `[approvals]`.
#[non_exhaustive]
#[derive(Clone, Debug, PartialEq, Eq, ToValue, FromValue, Schema, coqui_builder::Describe)]
#[map(deny_unknown_fields)]
pub struct ApprovalLimits {
    /// Bytes of the kind of a step an Agent asks about.
    #[schema(title = "Longest green ink step kind", format = "bytes")]
    #[map(default = ApprovalLimits::default().kind_bytes)]
    pub kind_bytes: Limit,
    /// Bytes of the target of a step an Agent asks about.
    #[schema(title = "Longest green ink step target", format = "bytes")]
    #[map(default = ApprovalLimits::default().target_bytes)]
    pub target_bytes: Limit,
    /// How deep nested shells (`sh -c "sh -c ..."`) and git aliases are followed when a command is
    /// read; the harness gate gets it in `AI6_GREEN_INK_NESTING`.
    #[schema(title = "Nesting followed when classifying a command")]
    #[map(default = ApprovalLimits::default().classify_nesting)]
    pub classify_nesting: usize,
    /// Steps one `check_approval` call may ask about.
    #[schema(title = "Steps checked at once")]
    #[map(default = ApprovalLimits::default().checked_steps)]
    pub checked_steps: Limit,
    /// Whether a step's target must name what a person can decide on (a pull request as `PR N`,
    /// a tag or ref name, an issue as `TRACKER:ITEM`), so a request that echoes garbage is
    /// refused when it is filed rather than signed blind. Off, any target without control
    /// characters is filed.
    #[schema(title = "Refuse step targets that name no decidable object")]
    #[map(default = ApprovalLimits::default().validate_targets)]
    pub validate_targets: bool,
    /// Whether a request for a step that needs green ink may ask, with its `on_expiry` of
    /// `enact_recommendation`, to have its recommended option taken as approved when it expires
    /// undecided. The expiry then signs it, never a person. The shipped `default` profile asks for
    /// `false`; `open` accepts `true`. Checked when the request is filed and again when it
    /// expires.
    #[schema(title = "Enact a recommendation when a green ink request expires")]
    #[map(default = ApprovalLimits::default().enact_on_expiry_for_green_ink)]
    pub enact_on_expiry_for_green_ink: bool,
    /// How many times a request with `on_expiry` of `re_ask` is asked again by its expiry before
    /// it parks for a person to re-arm. The shipped `default` profile accepts up to 3; `open`
    /// accepts any value.
    #[schema(title = "Times an expired request is asked again before it parks")]
    #[map(default = ApprovalLimits::default().re_asks)]
    #[builder(rank = "descending")]
    pub re_asks: Limit,
}

impl Default for ApprovalLimits {
    fn default() -> Self {
        Self {
            kind_bytes: Limit::at(32),
            target_bytes: Limit::at(256),
            classify_nesting: 4,
            checked_steps: Limit::at(64),
            validate_targets: true,
            enact_on_expiry_for_green_ink: false,
            re_asks: Limit::at(3),
        }
    }
}

/// How a long conversation is shortened, `[harness] compaction`.
#[non_exhaustive]
#[derive(
    Clone, Copy, Debug, Default, PartialEq, Eq, ToValue, FromValue, Schema, coqui_builder::Describe,
)]
pub enum CompactionMode {
    /// Compact in the running harness; clear it and carry on from a summary if that fails or
    /// is not enough; start a fresh Run only if the harness can do neither. The default.
    #[default]
    #[map(rename = "in_session")]
    #[schema(label = "Compact in the session")]
    InSession,
    /// Clear the running harness and carry on from a summary; a fresh Run if it cannot.
    #[map(rename = "clear")]
    #[schema(label = "Clear and reuse the process")]
    Clear,
    /// Always start a fresh Run with a summary.
    #[map(rename = "fresh")]
    #[schema(label = "Start a fresh Run")]
    Fresh,
}

/// `[harness]`.
#[non_exhaustive]
#[derive(Clone, Debug, PartialEq, Eq, ToValue, FromValue, Schema, coqui_builder::Describe)]
#[map(deny_unknown_fields)]
pub struct HarnessLimits {
    /// Bytes of one file of a project's harness configuration.
    #[schema(title = "Largest harness configuration file", format = "bytes")]
    #[map(default = HarnessLimits::default().manifest_file_bytes)]
    pub manifest_file_bytes: Limit,
    /// Bytes of the whole configuration.
    #[schema(title = "Largest harness configuration", format = "bytes")]
    #[map(default = HarnessLimits::default().manifest_bytes)]
    pub manifest_bytes: Limit,
    /// Files in the configuration.
    #[schema(title = "Files in a harness configuration")]
    #[map(default = HarnessLimits::default().manifest_files)]
    pub manifest_files: Limit,
    /// Tokens a long-lived conversation (a charge's, or a standing Mission's resumed Runs) may
    /// reach before its next turn starts a fresh session carrying a summary. `none` sets no size
    /// bound.
    #[schema(title = "Compact a conversation at (tokens)")]
    #[map(default = HarnessLimits::default().compact_at_tokens)]
    pub compact_at_tokens: Limit,
    /// The same, as a percent of the smallest `token_cap` among its Agent's routes; a route with
    /// no cap gives no bound. `none` ignores caps.
    #[schema(title = "Compact a conversation at (percent of the route's token cap)")]
    #[map(default = HarnessLimits::default().compact_at_cap_percent)]
    pub compact_at_cap_percent: Limit,
    /// How long a compaction or clear of a running session may go without its report before it
    /// counts as failed and the next step is taken. `none` waits for as long as the harness runs.
    #[schema(title = "Wait for a compaction report")]
    #[map(default = HarnessLimits::default().compact_wait)]
    pub compact_wait: TimeLimit,
    /// What a conversation that reached its size, or filled its model's window, does first.
    /// `in_session` compacts it in the running harness, then clears the harness and carries on
    /// from a summary, and starts a fresh Run only when neither works; `clear` skips the
    /// compaction; `fresh` always starts a fresh Run with a summary.
    #[schema(title = "How a long conversation is shortened")]
    #[map(default = HarnessLimits::default().compaction)]
    pub compaction: CompactionMode,
    /// Variables of the Station's own environment that every harness gets, none of them secret,
    /// unless its roster or loadout `env` sets the name. A harness is started with that `env`
    /// alone, and on Windows a process without these cannot start (`SystemRoot` is the one Bun
    /// refuses to run without). A name the Station lacks is skipped. Empty passes none.
    #[schema(title = "Platform variables a harness gets")]
    #[map(default = HarnessLimits::default().os_env)]
    pub os_env: Vec<String>,
    /// Seconds a request to list an MCP server's tools may take, from starting the server to its
    /// last page; one that takes longer stops the server and answers with the reason. It also
    /// bounds each server's answer before a Run whose harness cannot say which servers attached.
    /// `none` waits for as long as the server runs.
    #[schema(title = "Longest MCP tool listing")]
    #[map(default = HarnessLimits::default().mcp_tools_timeout)]
    pub mcp_tools_timeout: TimeLimit,
    /// Bytes of one line an MCP server sends while its tools are listed, and of the listing the
    /// Station answers with; a longer one is refused with this setting's name.
    #[schema(title = "Largest MCP tool listing", format = "bytes")]
    #[map(default = HarnessLimits::default().mcp_tools_bytes)]
    pub mcp_tools_bytes: Limit,
    /// Seconds an interrupted charge turn has to end before its harness is closed, more than 0.
    #[schema(title = "Time to end an interrupted turn", format = "seconds")]
    #[map(default = HarnessLimits::default().interrupt_grace)]
    #[builder(rank = "descending")]
    pub interrupt_grace: Seconds,
}

impl Default for HarnessLimits {
    fn default() -> Self {
        Self {
            manifest_file_bytes: Limit::at(MIB),
            manifest_bytes: Limit::at(16 * MIB),
            manifest_files: Limit::at(4_096),
            compact_at_tokens: Limit::UNBOUNDED,
            // The next turn adds to what the check measured, and a conversation past its cap
            // is refused every turn, so the margin is a quarter of it.
            compact_at_cap_percent: Limit::at(75),
            compaction: CompactionMode::InSession,
            compact_wait: TimeLimit::secs(600),
            os_env: ["SystemRoot", "windir", "ComSpec", "PATHEXT"]
                .map(str::to_owned)
                .to_vec(),
            mcp_tools_timeout: TimeLimit::secs(20),
            mcp_tools_bytes: Limit::at(4 * MIB),
            interrupt_grace: Seconds::new(10),
        }
    }
}

/// `[overlays]`.
#[non_exhaustive]
#[derive(Clone, Debug, PartialEq, Eq, ToValue, FromValue, Schema, coqui_builder::Describe)]
#[map(deny_unknown_fields)]
pub struct OverlayLimits {
    /// Bytes of an overlay's `overlay.cfg`, or of one of its `aos` env files.
    #[schema(title = "Largest overlay manifest", format = "bytes")]
    #[map(default = OverlayLimits::default().manifest_bytes)]
    #[builder(rank = "descending")]
    pub manifest_bytes: Limit,
    /// Nesting of a manifest's arrays and tables, its top table being the first level.
    #[schema(title = "Deepest overlay manifest")]
    #[map(default = OverlayLimits::default().manifest_depth)]
    #[builder(rank = "descending")]
    pub manifest_depth: Limit,
    /// Files and directories in one overlay, the excluded names (`.git`, `node_modules`, ...) not
    /// counted.
    #[schema(title = "Files in an overlay")]
    #[map(default = OverlayLimits::default().files)]
    #[builder(rank = "descending")]
    pub files: Limit,
    /// Bytes of one overlay's files together.
    #[schema(title = "Largest overlay", format = "bytes")]
    #[map(default = OverlayLimits::default().bytes)]
    #[builder(rank = "descending")]
    pub bytes: Limit,
    /// Bytes of one file of an overlay.
    #[schema(title = "Largest overlay file", format = "bytes")]
    #[map(default = OverlayLimits::default().file_bytes)]
    #[builder(rank = "descending")]
    pub file_bytes: Limit,
    /// Issue an overlay whose `[overlay.<name>]` has no pin, reporting it as `unpinned` each
    /// time; without this such an overlay is refused.
    #[schema(title = "Issue overlays without a pin")]
    #[map(default)]
    pub unpinned: bool,
    /// Bytes of the rules, routing and context a Run's overlays add to its initial context
    /// together. Past it the Run is refused, naming this setting, rather than its text cut.
    #[schema(title = "Largest overlay context", format = "bytes")]
    #[map(default = OverlayLimits::default().context_bytes)]
    #[builder(rank = "descending")]
    pub context_bytes: Limit,
    /// Seconds a fetch of one overlay's Git source may take.
    #[schema(title = "Longest overlay fetch")]
    #[map(default = OverlayLimits::default().fetch_timeout)]
    pub fetch_timeout: Seconds,
    /// Seconds installing one overlay's dependency file may take.
    #[schema(title = "Longest dependency install")]
    #[map(default = OverlayLimits::default().deps_timeout)]
    pub deps_timeout: Seconds,
    /// Seconds a Theater, or this host, has past a step's own limit to end what the step started
    /// and answer; past them the step fails with no result.
    #[schema(title = "Wait past an overlay step's limit")]
    #[map(default = OverlayLimits::default().step_grace)]
    pub step_grace: Seconds,
    /// Seconds one step of placing an overlay's copy on a Theater, or of checking it, may take, more
    /// than 0; past them the Run is refused.
    #[schema(title = "Longest step of an overlay's copy")]
    #[map(default = OverlayLimits::default().copy_timeout)]
    pub copy_timeout: Seconds,
    /// Seconds a look at a Theater for its overlay directory, its `PATH` and the tools an overlay
    /// needs may take, more than 0; past them the Run is refused.
    #[schema(title = "Longest look for an overlay's tools")]
    #[map(default = OverlayLimits::default().tools_timeout)]
    pub tools_timeout: Seconds,
    /// Bytes of each output stream kept from an overlay's setup, env script or package manager.
    #[schema(title = "Largest output of an overlay's step", format = "bytes")]
    #[map(default = OverlayLimits::default().output_bytes)]
    #[builder(rank = "descending")]
    pub output_bytes: Limit,
    /// Bytes of one knowledge file an overlay serves to a Run; a larger one is skipped.
    #[schema(title = "Largest knowledge file", format = "bytes")]
    #[map(default = OverlayLimits::default().knowledge_file_bytes)]
    pub knowledge_file_bytes: Limit,
    /// Bytes of one `kb_read` answer; a longer file is read in lines.
    #[schema(title = "Largest knowledge read", format = "bytes")]
    #[map(default = OverlayLimits::default().knowledge_read_bytes)]
    pub knowledge_read_bytes: Limit,
    /// Bytes of a knowledge file after its templates are rendered.
    #[schema(title = "Largest rendered knowledge file", format = "bytes")]
    #[map(default = OverlayLimits::default().knowledge_rendered_bytes)]
    pub knowledge_rendered_bytes: Limit,
    /// Characters of a `kb_search` query.
    #[schema(title = "Longest knowledge search")]
    #[map(default = OverlayLimits::default().knowledge_query_characters)]
    pub knowledge_query_characters: Limit,
    /// Passages one `kb_search` may ask for.
    #[schema(title = "Most knowledge passages")]
    #[map(default = OverlayLimits::default().knowledge_top)]
    pub knowledge_top: Limit,
    /// Bytes of the context a `kb_read` call gives a template.
    #[schema(title = "Largest knowledge call context", format = "bytes")]
    #[map(default = OverlayLimits::default().knowledge_context_bytes)]
    pub knowledge_context_bytes: Limit,
    /// Nesting of the context a `kb_read` call gives a template.
    #[schema(title = "Deepest knowledge call context")]
    #[map(default = OverlayLimits::default().knowledge_context_depth)]
    pub knowledge_context_depth: Limit,
    /// Nesting of `@path` includes and partials in a knowledge file.
    #[schema(title = "Deepest knowledge include")]
    #[map(default = OverlayLimits::default().knowledge_include_depth)]
    pub knowledge_include_depth: Limit,
    /// The `dotagents.pyz` on the Station that runs the `cmds/` of an overlay holding them. An
    /// overlay with `cmds/` is refused without it. Default: none.
    #[schema(title = "dotagents for overlay commands")]
    pub dotagents_pyz: Option<String>,
    /// The SHA-256 `dotagents_pyz` must have, `sha256:<hex>`; a mismatch refuses. Without one it is
    /// refused unless `unpinned` allows it. Default: none.
    #[schema(title = "Pin of dotagents")]
    pub dotagents_pin: Option<String>,
}

impl Default for OverlayLimits {
    fn default() -> Self {
        Self {
            manifest_bytes: Limit::at(MIB),
            manifest_depth: Limit::at(64),
            files: Limit::at(4_096),
            bytes: Limit::at(64 * MIB),
            file_bytes: Limit::at(16 * MIB),
            unpinned: false,
            // A harness on Windows takes its context on a command line of at most 32 KiB.
            context_bytes: Limit::at(24 * 1024),
            fetch_timeout: Seconds::new(300),
            deps_timeout: Seconds::new(600),
            step_grace: Seconds::new(30),
            copy_timeout: Seconds::new(600),
            tools_timeout: Seconds::new(60),
            output_bytes: Limit::at(MIB),
            knowledge_file_bytes: Limit::at(MIB),
            knowledge_read_bytes: Limit::at(64 * 1024),
            knowledge_rendered_bytes: Limit::at(MIB),
            knowledge_query_characters: Limit::at(1000),
            knowledge_top: Limit::at(100),
            knowledge_context_bytes: Limit::at(16 * 1024),
            knowledge_context_depth: Limit::at(8),
            knowledge_include_depth: Limit::at(5),
            dotagents_pyz: None,
            dotagents_pin: None,
        }
    }
}

impl OverlayLimits {
    /// The bounds on what an overlay serves as knowledge.
    pub fn knowledge_settings(&self) -> coqui_aos::KnowledgeSettings {
        let bound = |limit: Limit| {
            limit
                .get()
                .map_or(coqui_aos::Limit::UNBOUNDED, coqui_aos::Limit::at)
        };
        coqui_aos::KnowledgeSettings::default()
            .max_file_bytes(bound(self.knowledge_file_bytes))
            .max_read_bytes(bound(self.knowledge_read_bytes))
            .max_rendered_bytes(bound(self.knowledge_rendered_bytes))
            .max_query_characters(bound(self.knowledge_query_characters))
            .max_top(bound(self.knowledge_top))
            .max_context_bytes(bound(self.knowledge_context_bytes))
            .max_context_depth(bound(self.knowledge_context_depth))
            .max_include_depth(bound(self.knowledge_include_depth))
    }

    /// The AOS reader's settings: the bounds on an overlay's tree and manifest. Every other bound is
    /// the reader's default.
    pub fn settings(&self) -> coqui_aos::Settings {
        let bound = |limit: Limit| {
            limit
                .get()
                .map_or(coqui_aos::Limit::UNBOUNDED, coqui_aos::Limit::at)
        };
        coqui_aos::Settings::default()
            .manifest_bytes(bound(self.manifest_bytes))
            .manifest_depth(bound(self.manifest_depth))
            .tree_files(bound(self.files))
            .tree_bytes(bound(self.bytes))
            .file_bytes(bound(self.file_bytes))
    }
}

/// `[provision]`.
#[non_exhaustive]
#[derive(Clone, Debug, PartialEq, Eq, ToValue, FromValue, Schema, coqui_builder::Describe)]
#[map(deny_unknown_fields)]
pub struct ProvisionLimits {
    /// Seconds the requirements probe, and a resources sample, may take.
    #[schema(title = "Longest requirements probe")]
    #[map(default = ProvisionLimits::default().probe_timeout)]
    pub probe_timeout: Seconds,
    /// Seconds one provisioning command may take.
    #[schema(title = "Longest provisioning command")]
    #[map(default = ProvisionLimits::default().command_timeout)]
    pub command_timeout: Seconds,
    /// Bytes of a required program's name; a longer one fails the probe.
    #[schema(title = "Longest required program name", format = "bytes")]
    #[map(default = ProvisionLimits::default().name_bytes)]
    pub name_bytes: Limit,
    /// Characters of a program's version kept from the probe.
    #[schema(title = "Longest program version kept")]
    #[map(default = ProvisionLimits::default().version_chars)]
    pub version_chars: Limit,
}

impl Default for ProvisionLimits {
    fn default() -> Self {
        Self {
            probe_timeout: Seconds::new(60),
            command_timeout: Seconds::new(120),
            name_bytes: Limit::at(64),
            version_chars: Limit::at(200),
        }
    }
}

/// `[secrets]`.
#[non_exhaustive]
#[derive(Clone, Debug, PartialEq, Eq, ToValue, FromValue, Schema, coqui_builder::Describe)]
#[map(deny_unknown_fields)]
pub struct SecretLimits {
    /// Seconds the leases of a Run's loadout and pool account secrets last.
    #[schema(title = "A secret's lease lasts")]
    #[map(default = SecretLimits::default().lease_ttl)]
    pub lease_ttl: Seconds,
    /// The longest lease, in seconds; a green ink secret's lease lasts as long as its approval, up to
    /// it.
    #[schema(title = "Longest secret lease")]
    #[map(default = SecretLimits::default().max_lease_ttl)]
    pub max_lease_ttl: TimeLimit,
    /// Secrets shorter than this are not looked for in what an Agent writes outward: a short
    /// one would refuse ordinary words. Smaller: more of what an Agent writes is held for a match.
    #[schema(title = "Shortest secret looked for", format = "bytes")]
    #[map(default = SecretLimits::default().min_matched_bytes)]
    pub min_matched_bytes: u64,
    /// Mask the values a Run was given, and anything shaped like a credential, in the words the
    /// Station keeps of it: a charge's logbook, a Mission's reason and report. Off keeps them as
    /// the Run said them: a value it was given stays readable there.
    #[schema(title = "Mask credentials in retained text")]
    #[map(default = SecretLimits::default().redact_retained)]
    pub redact_retained: bool,
}

impl Default for SecretLimits {
    fn default() -> Self {
        Self {
            lease_ttl: Seconds::new(3_600),
            max_lease_ttl: TimeLimit::secs(3_600),
            min_matched_bytes: 6,
            redact_retained: true,
        }
    }
}

/// `[secret_prompts]`: how a Run's secret prompts reach a person and come back.
#[non_exhaustive]
#[derive(Clone, Debug, PartialEq, Eq, ToValue, FromValue, Schema, coqui_builder::Describe)]
#[map(deny_unknown_fields)]
pub struct SecretPromptLimits {
    /// Seconds between the Station's reads of the Registry for the answer to a prompt that waits;
    /// more than 0. A pace, not a bound.
    #[schema(title = "Between reads for an answer")]
    #[map(default = SecretPromptLimits::default().poll)]
    pub poll: Seconds,
    /// Seconds after the claimant's last read of a Run's prompts during which they still count as
    /// at their device; past it a request is answered `no_one_present`, more than 0. Longer: an
    /// Agent keeps asking a device nobody watches.
    #[schema(title = "A claimant counts as present for")]
    #[map(default = SecretPromptLimits::default().presence)]
    #[builder(rank = "descending")]
    pub presence: Seconds,
    /// The longest a prompt waits for its answer, in seconds, more than 0. Longer: a
    /// Run waits that long on a person, and a request stays open to be answered from a device
    /// that is lost in the meantime.
    #[schema(title = "A prompt waits at most")]
    #[map(default = SecretPromptLimits::default().longest_wait)]
    #[builder(rank = "descending")]
    pub longest_wait: Seconds,
    /// Bytes of one message a Station posts to the Registry: a schema and the Agent's words, at
    /// most coqui-acp's `schema_bytes` and room for the envelope. Larger or `none`: a larger message can be posted.
    #[schema(title = "Largest prompt message", format = "bytes")]
    #[map(default = SecretPromptLimits::default().message_bytes)]
    #[builder(rank = "descending")]
    pub message_bytes: Limit,
    /// Prompts of one Run waiting at once, at least 1. More or `none`: more requests can wait at once.
    #[schema(title = "Prompts waiting per Run")]
    #[map(default = SecretPromptLimits::default().pending_per_run)]
    #[builder(rank = "descending")]
    pub pending_per_run: Limit,
}

impl Default for SecretPromptLimits {
    fn default() -> Self {
        Self {
            poll: Seconds::new(1),
            presence: Seconds::new(60),
            longest_wait: Seconds::new(180),
            message_bytes: Limit::at(80 * KIB),
            pending_per_run: Limit::at(8),
        }
    }
}

impl SecretPromptLimits {
    /// Checks what cannot work: a wait or a pace of 0, or a bound of 0.
    ///
    /// # Errors
    ///
    /// Names the first key that is not acceptable.
    pub fn validate(&self) -> Result<(), String> {
        for (key, value) in [
            ("poll", self.poll),
            ("presence", self.presence),
            ("longest_wait", self.longest_wait),
        ] {
            if value.0.is_zero() {
                return Err(format!("station.secret_prompts.{key}: seconds past 0"));
            }
            // A wait the clock cannot add to now would not be a time a record could hold.
            if std::time::SystemTime::now().checked_add(value.0).is_none() {
                return Err(format!(
                    "station.secret_prompts.{key}: too long to add to the time"
                ));
            }
        }
        for (key, limit) in [
            ("message_bytes", self.message_bytes),
            ("pending_per_run", self.pending_per_run),
        ] {
            if limit.get() == Some(0) {
                return Err(format!("station.secret_prompts.{key}: at least 1"));
            }
        }
        Ok(())
    }
}

pub use ai6_api::terminal::TerminalOutputLimits;

/// `[green_ink]`.
#[non_exhaustive]
#[derive(Clone, Debug, PartialEq, Eq, ToValue, FromValue, Schema, coqui_builder::Describe)]
#[map(deny_unknown_fields)]
pub struct GreenInkLimits {
    /// Seconds the harness gate's exchange with the Station may take; the gate gets it in
    /// `AI6_GREEN_INK_TIMEOUT`.
    #[schema(title = "Longest harness gate exchange")]
    #[map(default = GreenInkLimits::default().gate_timeout)]
    pub gate_timeout: Seconds,
}

impl Default for GreenInkLimits {
    fn default() -> Self {
        Self {
            gate_timeout: Seconds::new(30),
        }
    }
}

/// `[detached]`.
#[non_exhaustive]
#[derive(Clone, Debug, PartialEq, Eq, ToValue, FromValue, Schema, coqui_builder::Describe)]
#[map(deny_unknown_fields)]
pub struct DetachedLimits {
    /// Seconds between reads of a detached harness's output.
    #[schema(title = "Read a detached harness's output every")]
    #[map(default = DetachedLimits::default().poll)]
    pub poll: Seconds,
    /// Seconds one of the wrapper's scripts may take over the transport.
    #[schema(title = "Longest wrapper script")]
    #[map(default = DetachedLimits::default().script_timeout)]
    pub script_timeout: Seconds,
    /// Characters of the Run's name in the wrapper's file names.
    #[schema(title = "Run name in the wrapper's files")]
    #[map(default = DetachedLimits::default().name_chars)]
    pub name_chars: Limit,
}

impl Default for DetachedLimits {
    fn default() -> Self {
        Self {
            poll: Seconds(std::time::Duration::from_millis(200)),
            script_timeout: Seconds::new(30),
            name_chars: Limit::at(64),
        }
    }
}

/// `[web_proxy]`: the proxy a Mission's web tools go through on the Station's host.
#[non_exhaustive]
#[derive(Clone, Debug, PartialEq, Eq, ToValue, FromValue, Schema, coqui_builder::Describe)]
#[map(deny_unknown_fields)]
pub struct WebProxyLimits {
    /// The handlers whose Runs go through the proxy: those whose web tool sends its requests
    /// through `HTTPS_PROXY`, as measured against the real harness. A Run of any other handler
    /// keeps the `assistant web-gate` hook as its only check.
    #[schema(title = "Handlers that use the proxy")]
    #[map(default = WebProxyLimits::default().handlers)]
    pub handlers: Vec<String>,
    /// Bytes a request's head (its request line and headers) may take.
    #[schema(title = "Largest request head")]
    #[map(default = WebProxyLimits::default().head_bytes)]
    pub head_bytes: Limit,
    /// Seconds a client may take to send its request head.
    #[schema(title = "Longest wait for a request head")]
    #[map(default = WebProxyLimits::default().head_timeout)]
    pub head_timeout: Seconds,
    /// Seconds the proxy may take to connect to one address of a host.
    #[schema(title = "Longest connect")]
    #[map(default = WebProxyLimits::default().connect_timeout)]
    pub connect_timeout: Seconds,
    /// Connections one Run's proxy serves at once; a request past it is answered busy.
    #[schema(title = "Connections per Run")]
    #[map(default = WebProxyLimits::default().connections)]
    pub connections: Limit,
    /// Hosts a harness reaches for its own work (its model's API) through the proxy like the
    /// rest of its traffic: they are checked neither against the Run's `web_hosts` nor against
    /// its `web_denied`. The authorities of the endpoints the Station itself puts in the Run's
    /// environment (the model's base URL, the Cable and Theater tool endpoints) are such hosts
    /// too, and each is listed in the Run's launch report; a URL in an Agent's own environment is
    /// not.
    #[schema(title = "Hosts a harness reaches for itself")]
    #[map(default = WebProxyLimits::default().harness_hosts)]
    pub harness_hosts: Vec<String>,
    /// Ports a tunnel (`CONNECT`) may reach; empty allows any port. A harness's own host is
    /// not held to them.
    #[schema(title = "Ports a tunnel may reach")]
    #[map(default = WebProxyLimits::default().connect_ports)]
    pub connect_ports: Vec<u16>,
    /// Seconds a tunnel or a relayed request may move no byte before the proxy closes it.
    #[schema(title = "Longest idle tunnel")]
    #[map(default = WebProxyLimits::default().tunnel_idle)]
    pub tunnel_idle: Seconds,
    /// Seconds a tunnel or a relayed request may last in all.
    #[schema(title = "Longest tunnel")]
    #[map(default = WebProxyLimits::default().tunnel_total)]
    pub tunnel_total: Seconds,
    /// Connections every Run's proxy may hold at once on this Station; one past it is answered busy.
    #[schema(title = "Connections on the Station")]
    #[map(default = WebProxyLimits::default().station_connections)]
    pub station_connections: Limit,
    /// Seconds a proxy waits after a failed `accept`, doubling at each failure in a row.
    #[schema(title = "Wait after a failed accept")]
    #[map(default = WebProxyLimits::default().accept_backoff)]
    pub accept_backoff: Seconds,
    /// The longest, in seconds, that wait grows to.
    #[schema(title = "Longest wait after a failed accept")]
    #[map(default = WebProxyLimits::default().accept_backoff_max)]
    pub accept_backoff_max: Seconds,
    /// Seconds a name lookup, and the wait for a lookup slot, may take.
    #[schema(title = "Longest lookup")]
    #[map(default = WebProxyLimits::default().lookup_timeout)]
    pub lookup_timeout: Seconds,
    /// Name lookups the Station's proxies make at once.
    #[schema(title = "Lookups at once")]
    #[map(default = WebProxyLimits::default().lookups)]
    pub lookups: Limit,
    /// Seconds between the reports of a Run's refused requests: each is one Mission timeline
    /// entry and one audit record, with the refusals since the last counted in it.
    #[schema(title = "Between refusal reports")]
    #[map(default = WebProxyLimits::default().refusal_report_every)]
    pub refusal_report_every: Seconds,
}

impl Default for WebProxyLimits {
    fn default() -> Self {
        Self {
            handlers: vec!["claude".to_owned()],
            head_bytes: Limit::at(16 * KIB),
            head_timeout: Seconds::new(30),
            connect_timeout: Seconds::new(15),
            connections: Limit::at(64),
            harness_hosts: vec![
                "api.anthropic.com".to_owned(),
                "platform.claude.com".to_owned(),
            ],
            connect_ports: vec![443, 80],
            tunnel_idle: Seconds::new(300),
            tunnel_total: Seconds::new(3600),
            station_connections: Limit::at(512),
            accept_backoff: Seconds(std::time::Duration::from_millis(50)),
            accept_backoff_max: Seconds::new(5),
            lookup_timeout: Seconds::new(10),
            lookups: Limit::at(16),
            refusal_report_every: Seconds::new(60),
        }
    }
}

/// `[runner]`: the Station hands it to every field runner it starts, which applies the keys
/// a runner serves by.
#[non_exhaustive]
#[derive(Clone, Debug, PartialEq, Eq, ToValue, FromValue, Schema, coqui_builder::Describe)]
#[map(deny_unknown_fields)]
pub struct RunnerLimits {
    /// Seconds a runner waits for a harness's next event before it checks whether to stop.
    #[schema(title = "Check whether to stop after waiting")]
    #[map(default = RunnerLimits::default().pump_poll)]
    pub pump_poll: Seconds,
    /// Seconds between a runner connection's looks for spooled events to send.
    #[schema(title = "Look for spooled events every")]
    #[map(default = RunnerLimits::default().feed_poll)]
    pub feed_poll: Seconds,
    /// Spooled events a runner connection takes from the spool at once.
    #[schema(title = "Spooled events taken at once")]
    #[map(default = RunnerLimits::default().replay_batch)]
    pub replay_batch: usize,
    /// Seconds an ended Run is kept by its runner.
    #[schema(title = "Keep an ended Run for")]
    #[map(default = RunnerLimits::default().keep_ended)]
    pub keep_ended: Seconds,
    /// Bytes of one request through a runner's Cable relay.
    #[schema(title = "Largest request through the Cable relay", format = "bytes")]
    #[map(default = RunnerLimits::default().cable_request_bytes)]
    pub cable_request_bytes: Limit,
    /// Seconds the Station may take to reach its own Cable endpoint for a request a runner
    /// relays.
    #[schema(title = "The Station reaches its Cable endpoint within")]
    #[map(default = RunnerLimits::default().cable_connect_timeout)]
    pub cable_connect_timeout: Seconds,
    /// Requests through a runner's Cable relay the Station answers at once for one Run;
    /// past it a request is refused until one ends.
    #[schema(title = "Cable relay requests open at once")]
    #[map(default = RunnerLimits::default().cable_streams)]
    pub cable_streams: Limit,
    /// Seconds one read by the Station of a runner's Run waits for an event.
    #[schema(title = "One read of a Run waits")]
    #[map(default = RunnerLimits::default().read_wait)]
    pub read_wait: Seconds,
    /// Seconds `ai6 runner connect` may take to reach the runner's loopback port.
    #[schema(title = "`ai6 runner connect` reaches the runner within")]
    #[map(default = RunnerLimits::default().connect_timeout)]
    pub connect_timeout: Seconds,
    /// Seconds a runner that accepted `ai6 runner connect` has to answer its authentication.
    #[schema(title = "A runner answers its authentication within")]
    #[map(default = RunnerLimits::default().answer_wait)]
    pub answer_wait: Seconds,
    /// Seconds a started runner has to answer.
    #[schema(title = "A started runner answers within")]
    #[map(default = RunnerLimits::default().start_wait)]
    pub start_wait: Seconds,
    /// Seconds starting a runner over a transport may take past `start_wait`.
    #[schema(title = "Extra time to start over a transport")]
    #[map(default = RunnerLimits::default().start_margin)]
    pub start_margin: Seconds,
    /// Seconds between looks at whether a runner started on this host serves yet.
    #[schema(title = "Look at whether a started runner serves every")]
    #[map(default = RunnerLimits::default().start_poll)]
    pub start_poll: Seconds,
    /// Seconds one read of `ai6 runner connect`'s terminal waits before it checks whether to stop or
    /// give up.
    #[schema(title = "One read of the connect terminal waits")]
    #[map(default = RunnerLimits::default().terminal_poll)]
    pub terminal_poll: Seconds,
    /// Seconds a connection another one took a Run from stays open, so the notice saying so is
    /// written before the socket closes under it.
    #[schema(title = "Keep a superseded connection open for")]
    #[map(default = RunnerLimits::default().superseded_close_wait)]
    pub superseded_close_wait: Seconds,
    /// Seconds at least between the Station's tries at a runner it cannot reach.
    #[schema(title = "Shortest pause between tries at a runner")]
    #[map(default = RunnerLimits::default().retry_pause)]
    pub retry_pause: Seconds,
}

impl Default for RunnerLimits {
    fn default() -> Self {
        Self {
            pump_poll: Seconds(std::time::Duration::from_millis(250)),
            feed_poll: Seconds(std::time::Duration::from_millis(50)),
            replay_batch: 256,
            keep_ended: Seconds::new(7 * DAY),
            cable_request_bytes: Limit::at(4 * MIB),
            cable_connect_timeout: Seconds::new(10),
            cable_streams: Limit::at(64),
            read_wait: Seconds::new(1),
            connect_timeout: Seconds::new(5),
            answer_wait: Seconds::new(10),
            start_wait: Seconds::new(30),
            start_margin: Seconds::new(30),
            start_poll: Seconds(std::time::Duration::from_millis(50)),
            terminal_poll: Seconds(std::time::Duration::from_millis(200)),
            superseded_close_wait: Seconds(std::time::Duration::from_millis(200)),
            retry_pause: Seconds(std::time::Duration::from_millis(100)),
        }
    }
}

/// `[api]`.
#[non_exhaustive]
#[derive(Clone, Debug, PartialEq, Eq, ToValue, FromValue, Schema, coqui_builder::Describe)]
#[map(deny_unknown_fields)]
pub struct ApiLimits {
    /// Bytes of a refused request's body the Station's own API reads before it answers.
    #[schema(title = "Refused request body read", format = "bytes")]
    #[map(default = ApiLimits::default().refused_body_drain_bytes)]
    pub refused_body_drain_bytes: Limit,
    /// Whether a read of a Mission's data through the Station's own API (the Mission, and its
    /// Cable inbox and held list) is written to the audit log before it is answered. Off, such a
    /// read leaves no record.
    #[schema(title = "Audit reads of Mission data on the Station API")]
    #[map(default = ApiLimits::default().audit_reads)]
    pub audit_reads: bool,
    /// How long the Station keeps its answer to `GET /ready`, so a probe asks the Registry no more
    /// often than that; 0 asks on every probe.
    #[schema(title = "Ready answer kept")]
    #[map(default = ApiLimits::default().ready_answer_life)]
    pub ready_answer_life: Seconds,
    /// The longest a request for a Run's next event waits for one, in seconds; a request that
    /// asks for more is answered with none after this. 0 answers every request at once.
    #[schema(title = "Longest wait for a Run's next event")]
    #[map(default = ApiLimits::default().event_wait)]
    pub event_wait: Seconds,
}

impl Default for ApiLimits {
    fn default() -> Self {
        Self {
            refused_body_drain_bytes: Limit::at(64 * KIB),
            audit_reads: true,
            ready_answer_life: Seconds::new(5),
            event_wait: Seconds::new(30),
        }
    }
}

/// `[audit]`.
#[non_exhaustive]
#[derive(Clone, Debug, PartialEq, Eq, ToValue, FromValue, Schema, coqui_builder::Describe)]
#[map(deny_unknown_fields)]
pub struct AuditLimits {
    /// Characters of the secret names a credential timeline event lists.
    #[schema(title = "Secret names a credential event lists")]
    #[map(default = AuditLimits::default().names_detail_chars)]
    pub names_detail_chars: Limit,
    /// Bytes of the target of the audit records the Station writes; a longer one is cut. At most
    /// 512 when written: the Registry keeps no more of one, whatever an older record says here.
    #[schema(title = "Longest audit target", format = "bytes")]
    #[map(default = AuditLimits::default().target_bytes)]
    pub target_bytes: Limit,
}

impl Default for AuditLimits {
    fn default() -> Self {
        Self {
            names_detail_chars: Limit::at(240),
            target_bytes: Limit::at(512),
        }
    }
}

/// `[theaters]`.
#[non_exhaustive]
#[derive(Clone, Debug, PartialEq, Eq, ToValue, FromValue, Schema, coqui_builder::Describe)]
#[map(deny_unknown_fields)]
pub struct TheaterLimits {
    /// Bytes of an ephemeral Theater's name; a longer one is cut and given a digest.
    #[schema(title = "Longest ephemeral Theater name", format = "bytes")]
    #[map(default = TheaterLimits::default().ephemeral_name_bytes)]
    pub ephemeral_name_bytes: Limit,
}

impl Default for TheaterLimits {
    fn default() -> Self {
        Self {
            ephemeral_name_bytes: Limit::at(100),
        }
    }
}

/// `[theater_tools]`.
#[non_exhaustive]
#[derive(Clone, Debug, PartialEq, Eq, ToValue, FromValue, Schema, coqui_builder::Describe)]
#[map(deny_unknown_fields)]
pub struct TheaterToolLimits {
    /// Bytes of each stream of a command's output the Theater tool `exec` returns.
    #[schema(title = "Output `exec` returns", format = "bytes")]
    #[map(default = TheaterToolLimits::default().output_bytes)]
    pub output_bytes: Limit,
    /// Bytes `fs_read` returns.
    #[schema(title = "What `fs_read` returns", format = "bytes")]
    #[map(default = TheaterToolLimits::default().read_bytes)]
    pub read_bytes: Limit,
    /// Seconds a command of the Theater tool `exec` may take.
    #[schema(title = "A command may take")]
    #[map(default = TheaterToolLimits::default().timeout)]
    pub timeout: Seconds,
    /// The longest a command may ask for, in seconds.
    #[schema(title = "Longest a command may ask for")]
    #[map(default = TheaterToolLimits::default().max_timeout)]
    pub max_timeout: TimeLimit,
    /// Seconds each git command the tools run for green ink may take.
    #[schema(title = "A git command may take")]
    #[map(default = TheaterToolLimits::default().git_timeout)]
    pub git_timeout: Seconds,
    /// Seconds a Run whose harness's own tools are taken over waits, before its first message, for
    /// the harness's hook to report that it is in force; past it the Run does not start. None waits
    /// as long as it takes. A Run never goes on without the take-over.
    #[schema(title = "A take-over hook may take to start")]
    #[map(default = TheaterToolLimits::default().take_over_wait)]
    pub take_over_wait: TimeLimit,
    /// Seconds a harness waits for a Theater tool past `max_timeout`, so the tool's own limit
    /// answers before the harness gives up. Read as a Run starts.
    #[schema(title = "Harness waits past a command's limit")]
    #[map(default = TheaterToolLimits::default().client_margin)]
    pub client_margin: Seconds,
}

impl Default for TheaterToolLimits {
    fn default() -> Self {
        Self {
            output_bytes: Limit::at(256 * KIB),
            read_bytes: Limit::at(256 * KIB),
            timeout: Seconds::new(120),
            max_timeout: TimeLimit::secs(3_600),
            git_timeout: Seconds::new(30),
            take_over_wait: TimeLimit::secs(30),
            client_margin: Seconds::new(30),
        }
    }
}

/// `[head_of_station]`.
#[non_exhaustive]
#[derive(Clone, Debug, PartialEq, Eq, ToValue, FromValue, Schema, coqui_builder::Describe)]
#[map(deny_unknown_fields)]
pub struct HeadOfStationLimits {
    /// Changes of a kept safe house listed in one report.
    #[schema(title = "Safe house changes in one report")]
    #[map(default = HeadOfStationLimits::default().listed_changes)]
    pub listed_changes: Limit,
    /// Directory entries one survey of a safe house walks before it reports a partial size.
    #[schema(title = "Directory entries one survey walks")]
    #[map(default = HeadOfStationLimits::default().survey_entries)]
    pub survey_entries: Limit,
    /// Bytes of the reason the charge gives when it asks to delete a safe house; longer is cut.
    #[schema(title = "Longest reason for a safe house deletion", format = "bytes")]
    #[map(default = HeadOfStationLimits::default().reason_bytes)]
    pub reason_bytes: Limit,
    /// Bytes of what a provisioning audit record names; longer is cut. At most 512 when written:
    /// the Registry keeps no more of one, whatever an older record says here.
    #[schema(title = "Longest provisioning audit target", format = "bytes")]
    #[map(default = HeadOfStationLimits::default().audit_target_bytes)]
    pub audit_target_bytes: Limit,
    /// Seconds back from now in which a Station that checked in and has not since is reported
    /// gone dark by M's charge, more than 0.
    #[schema(
        title = "How far back a dark Station is looked for",
        format = "seconds"
    )]
    #[map(default = HeadOfStationLimits::default().dark_window)]
    #[builder(rank = "descending")]
    pub dark_window: Seconds,
}

impl Default for HeadOfStationLimits {
    fn default() -> Self {
        Self {
            listed_changes: Limit::at(20),
            survey_entries: Limit::at(500_000),
            reason_bytes: Limit::at(2_000),
            audit_target_bytes: Limit::at(500),
            dark_window: Seconds::new(DAY),
        }
    }
}

/// `[charges]`.
#[non_exhaustive]
#[derive(Clone, Debug, PartialEq, Eq, ToValue, FromValue, Schema, coqui_builder::Describe)]
#[map(deny_unknown_fields)]
pub struct ChargeLimits {
    /// Bytes of what a charge said that its logbook keeps of one turn; a longer answer is cut and
    /// the entry says how many bytes were left out. `none` keeps it whole.
    #[schema(title = "Longest answer kept of a turn", format = "bytes")]
    #[map(default = ChargeLimits::default().said_bytes)]
    #[builder(rank = "descending")]
    pub said_bytes: Limit,
    /// Bytes of the first failed tool call's error that a failed turn quotes; a longer one is cut
    /// and says how many bytes were left out. `none` quotes it whole.
    #[schema(title = "Longest tool error quoted", format = "bytes")]
    #[map(default = ChargeLimits::default().tool_error_bytes)]
    pub tool_error_bytes: Limit,
    /// Characters of how a charge's failed turn ended that its record keeps; a longer text is cut
    /// and says how many characters were left out. `none` keeps it whole.
    #[schema(title = "Longest turn failure kept")]
    #[map(default = ChargeLimits::default().failure_chars)]
    pub failure_chars: Limit,
    /// Seconds an expired green ink request nobody answered is told to the charges, more than 0;
    /// an older one stays parked and is told no more.
    #[schema(title = "Tell of unanswered green ink for")]
    #[map(default = ChargeLimits::default().unanswered_window)]
    #[builder(rank = "ascending")]
    pub unanswered_window: Seconds,
    /// Entries of a charge's logbook `charge_detail` shows, newest first; the answer says how many
    /// it left out. `none` shows them all.
    #[schema(title = "Logbook entries `charge_detail` shows")]
    #[map(default = ChargeLimits::default().detail_entries)]
    pub detail_entries: Limit,
    /// Lines of a dark Station's log a heal reads, at least 1.
    #[schema(title = "Log lines a heal reads")]
    #[map(default = ChargeLimits::default().heal_log_lines)]
    pub heal_log_lines: u32,
    /// Of the lines a heal read, the last ones its Report quotes; the Report says how many it
    /// left out. `none` quotes them all.
    #[schema(title = "Log lines a heal's Report quotes")]
    #[map(default = ChargeLimits::default().heal_report_lines)]
    pub heal_report_lines: Limit,
    /// Seconds `station_heal` waits for a heal before it answers that the heal goes on, more than
    /// 0. A harness gives a tool call 60 seconds when nothing sets it: a longer wait than that can
    /// end in the harness's own timeout.
    #[schema(title = "Wait of `station_heal` for a heal")]
    #[map(default = ChargeLimits::default().heal_answer_wait)]
    pub heal_answer_wait: Seconds,
}

impl Default for ChargeLimits {
    fn default() -> Self {
        Self {
            said_bytes: Limit::at(KIB),
            tool_error_bytes: Limit::at(300),
            failure_chars: Limit::at(1_024),
            unanswered_window: Seconds::new(7 * DAY),
            detail_entries: Limit::at(10),
            heal_log_lines: 40,
            heal_report_lines: Limit::at(12),
            heal_answer_wait: Seconds::new(45),
        }
    }
}

/// `[safehouses]`.
#[non_exhaustive]
#[derive(Clone, Debug, PartialEq, Eq, ToValue, FromValue, Schema, coqui_builder::Describe)]
#[map(deny_unknown_fields)]
pub struct SafeHouseLimits {
    /// Characters of a provider's refusal that a rollover record keeps; the record says how many
    /// were cut. `none` keeps it whole.
    #[schema(title = "Longest refusal kept in a rollover record")]
    #[map(default = SafeHouseLimits::default().rollover_reason_chars)]
    #[builder(rank = "descending")]
    pub rollover_reason_chars: Limit,
}

impl Default for SafeHouseLimits {
    fn default() -> Self {
        Self {
            rollover_reason_chars: Limit::at(240),
        }
    }
}

/// `[oversight]`.
#[non_exhaustive]
#[derive(Clone, Debug, PartialEq, Eq, ToValue, FromValue, Schema, coqui_builder::Describe)]
#[map(deny_unknown_fields)]
pub struct OversightLimits {
    /// Items in a page when the charge names no limit, at least 1.
    #[schema(title = "Items in a page")]
    #[map(default = OversightLimits::default().page)]
    pub page: u64,
    /// The most items a page may ask for.
    #[schema(title = "Most items a page may ask for")]
    #[map(default = OversightLimits::default().max_page)]
    pub max_page: Limit,
    /// The most briefs one search reads from the Registry; a Mission beyond them is not found.
    #[schema(title = "Briefs one search reads")]
    #[map(default = OversightLimits::default().scan)]
    pub scan: Limit,
    /// Bytes of a brief, an outcome or a search text; a longer brief or outcome is cut and says so.
    #[schema(title = "Longest text read or searched", format = "bytes")]
    #[map(default = OversightLimits::default().text_bytes)]
    pub text_bytes: Limit,
    /// Missions another Operation's list gives a Run with a compartment when it names no number,
    /// at least 1; a number it names is held to `max_page`.
    #[schema(title = "Missions in a compartment listing")]
    #[map(default = OversightLimits::default().missions_page)]
    pub missions_page: u64,
}

impl Default for OversightLimits {
    fn default() -> Self {
        Self {
            page: 25,
            max_page: Limit::at(200),
            scan: Limit::at(20_000),
            text_bytes: Limit::at(16 * KIB),
            missions_page: 50,
        }
    }
}

/// `[denials]`.
#[non_exhaustive]
#[derive(Clone, Debug, PartialEq, Eq, ToValue, FromValue, Schema, coqui_builder::Describe)]
#[map(deny_unknown_fields)]
pub struct DenialLimits {
    /// Refused calls a Mission keeps of its last turn; past it the rest are counted and left out.
    #[schema(title = "Refused calls kept")]
    #[map(default = DenialLimits::default().kept)]
    pub kept: Limit,
    /// Bytes of what a refused call reached (a path, a command, an address) that are kept; the
    /// rest is cut, and a credential in it is replaced first.
    #[schema(title = "Longest target of a refused call", format = "bytes")]
    #[map(default = DenialLimits::default().target_bytes)]
    pub target_bytes: Limit,
    /// Tools a Mission needs to do any work. A Mission whose Run was taken up again after a
    /// Station restart and finishes with a call of one of them refused is failed, not done: the
    /// gate that holds its calls may have lost its Station. Empty never fails one.
    #[schema(title = "Core tools whose refusal fails a re-attached Mission")]
    #[map(default = DenialLimits::default().core_tools)]
    pub core_tools: Vec<String>,
}

impl Default for DenialLimits {
    fn default() -> Self {
        Self {
            kept: Limit::at(20),
            target_bytes: Limit::at(200),
            core_tools: ["Bash", "PowerShell", "Read", "Edit", "Write"]
                .map(str::to_owned)
                .to_vec(),
        }
    }
}

/// `[ledger]`.
#[non_exhaustive]
#[derive(Clone, Debug, PartialEq, Eq, ToValue, FromValue, Schema, coqui_builder::Describe)]
#[map(deny_unknown_fields)]
pub struct LedgerSettings {
    /// Whether the Station keeps each Mission's Runs' prompts and answers in the Registry as the
    /// Runs go, in the standard history format.
    #[schema(title = "Keep Run ledgers")]
    #[map(default = LedgerSettings::default().keep)]
    pub keep: bool,
    /// Lines gathered before they are written to the Registry; a Station killed mid-turn loses
    /// at most this many, and the seconds below.
    #[schema(title = "Ledger lines per write")]
    #[map(default = LedgerSettings::default().batch_lines)]
    pub batch_lines: u32,
    /// Seconds the oldest gathered line waits before the batch is written.
    #[schema(title = "Longest wait before a ledger write")]
    #[map(default = LedgerSettings::default().batch_wait)]
    pub batch_wait: Seconds,
    /// Seconds a piece of an answer is held for the pieces after it, which join it in one ledger
    /// line; a Station killed mid-turn loses what it holds. Whatever else the Run does writes the
    /// line first. `0` writes each piece as it arrives. People attached to the Run are sent every
    /// piece at once, whatever this says.
    #[schema(title = "Longest wait to join an answer's pieces")]
    #[map(default = LedgerSettings::default().join_wait)]
    pub join_wait: Seconds,
    /// Bytes of an answer's joined pieces past which the line is written at once, however short
    /// they waited. `0` gives each piece its own line, written with the batch as any other; `none`
    /// leaves it to the wait and to `[registry.limits.ledgers] line_bytes`, half of which a
    /// joined line never passes.
    #[schema(title = "Longest joined answer line", format = "bytes")]
    #[map(default = LedgerSettings::default().join_bytes)]
    pub join_bytes: Limit,
    /// Whether the values of the secrets the Station issued to a Run (its environment, at least
    /// `[secrets] min_matched_bytes` long) are replaced in the ledger, which records how many
    /// it replaced. Off keeps them as the Run saw them: anyone who can read the
    /// ledger can read them.
    #[schema(title = "Redact issued secrets in ledgers")]
    #[map(default = LedgerSettings::default().redact_issued_secrets)]
    pub redact_issued_secrets: bool,
    /// Bytes of a Mission's ledger a new Run is given, its newest whole turns after the latest
    /// compaction summary; the rest is left out, said so in the loss report, and the Run is asked
    /// to compact first. `none` gives it the whole current context.
    #[schema(title = "Ledger given to a new Run", format = "bytes")]
    #[map(default = LedgerSettings::default().seed_bytes)]
    pub seed_bytes: Limit,
    /// Whether a Run that continues a lost one, moves to another route or is moved by a person
    /// starts from the Mission's ledger. Off, it gets the hand-off note alone.
    #[schema(title = "Start new Runs from the ledger")]
    #[map(default = LedgerSettings::default().seed_new_runs)]
    pub seed_new_runs: bool,
    /// Whether a Run started from a ledger larger than `seed_bytes` is asked to compact as its
    /// first turn, with the harness's own command, before it takes its brief. Off, it starts
    /// with the newest turns and the brief at once, and its context says the rest was left out.
    #[schema(title = "Compact a seeded Run first")]
    #[map(default = LedgerSettings::default().compact_first)]
    pub compact_first: bool,
    /// Bytes of ledger text the Station counts as one token when it tells a seeded Run's
    /// compaction how large the history is. History text runs about four bytes to a token in
    /// English and fewer in other scripts and in code; a smaller value counts a larger history.
    #[schema(title = "Ledger bytes per token")]
    #[map(default = LedgerSettings::default().bytes_per_token)]
    pub bytes_per_token: u32,
    /// Subagents of one turn the ledger keeps of what the harness reports; the rest are left out
    /// and counted in the turn's `truncated`. `none` keeps every one.
    #[schema(title = "Subagents kept per turn")]
    #[map(default = LedgerSettings::default().subagents)]
    #[builder(rank = "descending")]
    pub subagents: Limit,
    /// Bytes of what one subagent answered that the ledger keeps; a longer answer is cut and
    /// counted in the turn's `truncated`. `none` keeps it whole.
    #[schema(title = "Longest subagent answer kept", format = "bytes")]
    #[map(default = LedgerSettings::default().subagent_text_bytes)]
    #[builder(rank = "descending")]
    pub subagent_text_bytes: Limit,
    /// Lines of one Mission's ledger held after the Registry refused a write of it, at least 1;
    /// past it the oldest go, and a line in the ledger says how many. `none` holds them all, in
    /// memory. A ledger whose writes are taken loses no line, whatever the number.
    #[schema(title = "Ledger lines held for the Registry")]
    #[map(default = LedgerSettings::default().held_lines)]
    pub held_lines: Limit,
}

impl Default for LedgerSettings {
    fn default() -> Self {
        Self {
            keep: true,
            batch_lines: 32,
            batch_wait: Seconds(std::time::Duration::from_secs(2)),
            join_wait: Seconds(std::time::Duration::from_secs(2)),
            join_bytes: Limit::at(16 * KIB),
            redact_issued_secrets: true,
            seed_bytes: Limit::at(384 * KIB),
            seed_new_runs: true,
            compact_first: true,
            bytes_per_token: 4,
            subagents: Limit::at(64),
            subagent_text_bytes: Limit::at(2 * KIB),
            held_lines: Limit::at(100_000),
        }
    }
}

/// `[placement]`.
#[non_exhaustive]
#[derive(Clone, Debug, PartialEq, Eq, ToValue, FromValue, Schema, coqui_builder::Describe)]
#[map(deny_unknown_fields)]
pub struct PlacementLimits {
    /// Whether Agents of equal priority share Missions: the one whose accounts have the most
    /// quota left goes first, and Agents with the same quota take turns, the one used longest ago
    /// first. Off, equal Agents keep the order of their codenames, as priority alone leaves them.
    #[schema(title = "Spread Missions over equal Agents")]
    #[map(default = PlacementLimits::default().spread)]
    pub spread: bool,
}

impl Default for PlacementLimits {
    fn default() -> Self {
        Self { spread: true }
    }
}

/// `[probes]`.
#[non_exhaustive]
#[derive(Clone, Debug, PartialEq, Eq, ToValue, FromValue, Schema, coqui_builder::Describe)]
#[map(deny_unknown_fields)]
pub struct ProbeLimits {
    /// Seconds a `git` read of a remote may take before the branch or commit is reported unread.
    #[schema(title = "Longest git probe")]
    #[map(default = ProbeLimits::default().git_timeout)]
    pub git_timeout: Seconds,
    /// Seconds an HTTP request for an artifact may take.
    #[schema(title = "Longest HTTP probe")]
    #[map(default = ProbeLimits::default().http_timeout)]
    pub http_timeout: Seconds,
    /// Seconds a read of a tracker item and its comments may take.
    #[schema(title = "Longest tracker probe")]
    #[map(default = ProbeLimits::default().tracker_timeout)]
    pub tracker_timeout: Seconds,
    /// Seconds a look at a file in a Mission's working directory may take.
    #[schema(title = "Longest file probe")]
    #[map(default = ProbeLimits::default().file_timeout)]
    pub file_timeout: Seconds,
    /// Comments of a tracker item a probe reads, the latest.
    #[schema(title = "Comments a probe reads")]
    #[map(default = ProbeLimits::default().comments)]
    pub comments: Limit,
    /// Seconds before a probe that could not run (a remote that did not answer, a tracker with no
    /// credential) is tried again while its Mission is verifying. Such a finding is `unknown`: it
    /// is never taken for a deliverable that is missing.
    #[schema(title = "Probe retried after")]
    #[map(default = ProbeLimits::default().retry_after)]
    pub retry_after: Seconds,
    /// Claims of one kind (branches pushed, bases merged into, files written, requests opened)
    /// read from a Run's report, at least 1; the timeline says how many more were not read.
    /// `none` reads them all.
    #[schema(title = "Claims read from a report")]
    #[map(default = ProbeLimits::default().claims)]
    pub claims: Limit,
}

impl Default for ProbeLimits {
    fn default() -> Self {
        Self {
            git_timeout: Seconds::new(30),
            http_timeout: Seconds::new(20),
            tracker_timeout: Seconds::new(30),
            file_timeout: Seconds::new(5),
            comments: Limit::at(100),
            retry_after: Seconds::new(60),
            claims: Limit::at(16),
        }
    }
}

/// `[attach]`: people attached to a live Run.
#[non_exhaustive]
#[derive(Clone, Debug, PartialEq, Eq, ToValue, FromValue, Schema, coqui_builder::Describe)]
#[map(deny_unknown_fields)]
pub struct AttachLimits {
    /// Frames of a Run's history kept to replay to a client that attaches; the oldest go first.
    #[schema(title = "Frames kept for a client that attaches")]
    #[map(default = AttachLimits::default().history_frames)]
    pub history_frames: Limit,
    /// Clients attached to one Run at once.
    #[schema(title = "Clients attached to a Run")]
    #[map(default = AttachLimits::default().clients)]
    pub clients: Limit,
    /// Frames queued for one attached client; one that falls further behind is let go and attaches
    /// again.
    #[schema(title = "Frames queued for a client")]
    #[map(default = AttachLimits::default().client_backlog)]
    pub client_backlog: Limit,
    /// Prompts of people waiting for a Run's turn to end; past it a prompt is refused.
    #[schema(title = "Prompts waiting for a turn")]
    #[map(default = AttachLimits::default().waiting_prompts)]
    pub waiting_prompts: Limit,
    /// Seconds a permission request waits for an attached person before it is decided as it
    /// would be with nobody attached.
    #[schema(title = "A permission request waits")]
    #[map(default = AttachLimits::default().permission_wait)]
    pub permission_wait: TimeLimit,
    /// Frames of one Run a delivery to Universal Exports carries at most.
    #[schema(title = "Frames in one delivery")]
    #[map(default = AttachLimits::default().delivery_frames)]
    pub delivery_frames: Limit,
    /// Tries to deliver a batch of frames before the client is let go.
    #[schema(title = "Tries to deliver frames")]
    #[map(default = AttachLimits::default().delivery_attempts)]
    pub delivery_attempts: Limit,
    /// Seconds a poll of Universal Exports for clients' requests waits.
    #[schema(title = "Longest wait for a client's request", format = "seconds")]
    #[map(default = AttachLimits::default().command_wait)]
    pub command_wait: Seconds,
    /// Seconds between tries after a poll or a delivery failed.
    #[schema(title = "Pause after a failed call", format = "seconds")]
    #[map(default = AttachLimits::default().retry_delay)]
    pub retry_delay: Seconds,
    /// Seconds one call to Universal Exports may take besides a poll's wait.
    #[schema(title = "Longest call", format = "seconds")]
    #[map(default = AttachLimits::default().call_margin)]
    pub call_margin: Seconds,
    /// Seconds between looks, by something that waits, at whether it should go on: a permission
    /// request at who is still attached, a client's delivery at whether the Station stops.
    #[schema(title = "Between looks while waiting", format = "seconds")]
    #[map(default = AttachLimits::default().poll_slice)]
    pub poll_slice: Seconds,
    /// Seconds between looks at whether the Station stops, while pausing after a failed call.
    #[schema(title = "Between looks while pausing", format = "seconds")]
    #[map(default = AttachLimits::default().pause_slice)]
    pub pause_slice: Seconds,
}

impl Default for AttachLimits {
    fn default() -> Self {
        Self {
            history_frames: Limit::at(1_000),
            clients: Limit::at(16),
            client_backlog: Limit::at(1_024),
            waiting_prompts: Limit::at(32),
            permission_wait: TimeLimit::secs(600),
            delivery_frames: Limit::at(64),
            delivery_attempts: Limit::at(5),
            command_wait: Seconds::new(20),
            retry_delay: Seconds::new(1),
            call_margin: Seconds::new(30),
            poll_slice: Seconds(std::time::Duration::from_millis(250)),
            pause_slice: Seconds(std::time::Duration::from_millis(50)),
        }
    }
}

/// `[peers]`: how other Stations pair with this one, and how the peer listener bounds its
/// connections. Where the listener binds stays in the bootstrap file's `[station.peers] listen`.
#[non_exhaustive]
#[derive(Clone, Debug, PartialEq, Eq, ToValue, FromValue, Schema, coqui_builder::Describe)]
#[map(deny_unknown_fields)]
pub struct PeerLimits {
    /// Whether a Station may join with an invitation (`ai6 peer invite`).
    #[schema(title = "Pair by invitation")]
    #[map(default = PeerLimits::default().invitation)]
    pub invitation: bool,
    /// Whether a Station may join by the device flow, waiting for an operator here to approve the
    /// code it shows.
    #[schema(title = "Pair by device flow")]
    #[map(default = PeerLimits::default().device)]
    pub device: bool,
    /// Whether a Station may join with a Station-shown PIN (`ai6 peer pin`) or a joiner-shown
    /// PIN. The PIN is a short secret, with `pin_attempts` as its only guard.
    #[schema(title = "Pair by PIN")]
    #[map(default = PeerLimits::default().pin)]
    pub pin: bool,
    /// Seconds a shown PIN lasts; `none` lasts until replaced.
    #[schema(title = "A PIN lasts")]
    #[map(default = PeerLimits::default().pin_ttl)]
    #[builder(rank = "descending")]
    pub pin_ttl: TimeLimit,
    /// Seconds a device-flow code waits for the operator; `none` waits for ever.
    #[schema(title = "A device code waits")]
    #[map(default = PeerLimits::default().device_ttl)]
    #[builder(rank = "descending")]
    pub device_ttl: TimeLimit,
    /// Tries one shown PIN allows before it is spent; with more than 1, a guess has that many chances.
    #[schema(title = "Tries for a PIN")]
    #[map(default = PeerLimits::default().pin_attempts)]
    #[builder(rank = "descending")]
    pub pin_attempts: u32,
    /// Maximum uses one invitation may allow; `none` sets no upper bound.
    #[schema(title = "Uses an invitation allows")]
    #[map(default = PeerLimits::default().invitation_uses)]
    #[builder(rank = "descending")]
    pub invitation_uses: Limit,
    /// Seconds an invitation may remain valid at most; `none` sets no upper bound.
    #[schema(title = "Longest invitation lifetime")]
    #[map(default = PeerLimits::default().invitation_ttl)]
    #[builder(rank = "descending")]
    pub invitation_ttl: TimeLimit,
    /// Connections served at once on the listener; more are closed unanswered.
    #[schema(title = "Connections at once")]
    #[map(default = PeerLimits::default().max_connections)]
    pub max_connections: u32,
    /// Seconds a connection has to finish its TLS handshake, and that `ai6 peer ping` waits for what
    /// the other Station says.
    #[schema(title = "Handshake time", format = "seconds")]
    #[map(default = PeerLimits::default().handshake_timeout)]
    pub handshake_timeout: Seconds,
    /// Seconds before its certificate ends that this Station makes a successor and announces it
    /// to the Stations that accepted it.
    #[schema(title = "Renew identity before expiry", format = "seconds")]
    #[map(default = PeerLimits::default().rotate_margin)]
    pub rotate_margin: Seconds,
    /// Seconds between this Station's looks at whether its certificate is due and its peers have
    /// the successor.
    #[schema(title = "Identity check interval", format = "seconds")]
    #[map(default = PeerLimits::default().rotate_check)]
    pub rotate_check: Seconds,
    /// Seconds a peer's old certificate stays accepted here after its successor is promoted. Longer: a
    /// leaked old key works that much longer.
    #[schema(title = "Old certificate stays accepted", format = "seconds")]
    #[map(default = PeerLimits::default().retire_after)]
    #[builder(rank = "descending")]
    pub retire_after: Seconds,
    /// Whether a peer's successor certificate waits for an operator here before it is accepted,
    /// instead of being promoted by the first handshake that proves it.
    #[schema(title = "Approve successor certificates")]
    #[map(default = PeerLimits::default().require_approval)]
    pub require_approval: bool,
    /// Whether a Station switches to its successor certificate while a peer it has no address for
    /// (and that has not connected to it) has not been handed it. That peer then
    /// refuses the Station until an operator pairs it again.
    #[schema(title = "Switch without unreached peers")]
    #[map(default = PeerLimits::default().switch_without_peers)]
    pub switch_without_peers: bool,
    /// Seconds a pairing may take as a whole, a joiner's wait for an operator's approval
    /// included, more than 0. A longer wait keeps a join open that much longer.
    #[schema(title = "A pairing may take", format = "seconds")]
    #[map(default = PeerLimits::default().join_timeout)]
    #[builder(rank = "descending")]
    pub join_timeout: Seconds,
}

impl Default for PeerLimits {
    fn default() -> Self {
        Self {
            invitation: true,
            device: true,
            pin: false,
            pin_ttl: TimeLimit::secs(600),
            device_ttl: TimeLimit::secs(600),
            pin_attempts: 1,
            invitation_uses: Limit::at(1),
            invitation_ttl: TimeLimit::secs(24 * 60 * 60),
            max_connections: 256,
            handshake_timeout: Seconds::new(10),
            rotate_margin: Seconds::new(30 * 24 * 60 * 60),
            rotate_check: Seconds::new(60 * 60),
            retire_after: Seconds::new(7 * 24 * 60 * 60),
            require_approval: false,
            switch_without_peers: false,
            join_timeout: Seconds::new(15 * 60),
        }
    }
}

impl PeerLimits {
    /// Checks an invitation's `uses` and `valid_for` against this Station's pairing bounds.
    ///
    /// # Errors
    ///
    /// `(400, ...)` naming the violated bound (`station.peers.invitation_uses` or
    /// `station.peers.invitation_ttl`) when exceeded, or when `uses == 0` / `valid_for == 0`.
    pub fn check_invitation(
        &self,
        uses: u32,
        valid_for: std::time::Duration,
    ) -> Result<(), (u16, String)> {
        if uses == 0 {
            return Err((400, "uses must be at least 1".to_owned()));
        }
        if valid_for.is_zero() {
            return Err((400, "valid_for must be greater than 0".to_owned()));
        }
        if !self.invitation_uses.allows(uses) {
            return Err((
                400,
                format!(
                    "invitation uses {uses} exceeds station.peers.invitation_uses ({})",
                    self.invitation_uses
                ),
            ));
        }
        if !self.invitation_ttl.allows(valid_for) {
            return Err((
                400,
                format!(
                    "invitation lifetime {}s exceeds station.peers.invitation_ttl ({})",
                    valid_for.as_secs(),
                    self.invitation_ttl
                ),
            ));
        }
        Ok(())
    }
}

/// `[node]`: the Bohío node this Station's host serves (`ai6 theater serve`, or the Station
/// itself when no service holds the node lock), who it dials, and the units and directory the
/// repair commands act on. The node reads them when it starts; a change applies at its restart.
#[non_exhaustive]
#[derive(Clone, Debug, PartialEq, Eq, ToValue, FromValue, Schema, coqui_builder::Describe)]
#[map(deny_unknown_fields)]
pub struct NodeLimits {
    /// Further endpoints the node listens on, each one a Bohío endpoint (`tcp://ADDRESS:PORT`),
    /// beside the Station's own ports: a Bohío link is also accepted on the Station's API and peers
    /// ports (first byte `0x00`), so none is needed. Empty opens no port of the node's own.
    #[schema(title = "Node listeners")]
    #[map(default = NodeLimits::default().listen)]
    pub listen: Vec<String>,
    /// What this node keeps a link to: `gateway` (the Universal Exports this Station publishes to,
    /// through which every Station and person the node's grants let in reaches it, also while its
    /// Station is stopped) or the ID of a Station whose node listens. A host that cannot take
    /// inbound connections lists `gateway` and publishes no endpoint; a Station that does not
    /// publish keeps no such link.
    #[schema(title = "Nodes this one dials")]
    #[map(default = NodeLimits::default().dial)]
    pub dial: Vec<String>,
    /// The service unit (Linux) or scheduled task (Windows) that runs the Station.
    /// Default: none, which is the platform's usual name, `ai6-station.service` or `AI6 Station`.
    #[schema(title = "Station service")]
    pub station_unit: Option<String>,
    /// The service unit (Linux) or scheduled task (Windows) that runs the node.
    /// Default: none, which is the platform's usual name, `ai6-theater.service` or `AI6 Node`.
    #[schema(title = "Node service")]
    pub node_unit: Option<String>,
    /// Whether those units are the account's own (`systemctl --user`), as for a Station that an
    /// account without root runs on a Linux host. Default: no, they are the system's.
    #[schema(title = "Units of the account")]
    #[map(default = NodeLimits::default().user_units)]
    pub user_units: bool,
    /// The file the node makes, empty, to have the Station's service restarted, on a Linux host
    /// where the node's account may not ask the service manager: a unit of the host's
    /// administrator watches for it, removes it and restarts the Station's service. The node's own
    /// service then has `Restart=always`, since the node restarts by ending.
    /// Default: none, which asks the service manager.
    #[schema(title = "Restart request file")]
    pub restart_request: Option<String>,
    /// Seconds a restart asked for with `restart_request` has, from the file being made to the
    /// Station's service running as a new process. More than the service's stop may take, and less
    /// than `host_wait`, so that Headquarters reads the answer.
    #[schema(title = "Restart request wait")]
    #[map(default = NodeLimits::default().restart_request_wait)]
    pub restart_request_wait: Seconds,
    /// The directory that holds the Station's releases, `current` and `node`.
    /// Default: none, which leaves installing and rolling back a release unsupported on this host.
    #[schema(title = "Release directory")]
    pub install_dir: Option<String>,
    /// How many releases stay installed, besides the ones `current` and `node` name.
    #[schema(title = "Releases kept")]
    #[map(default = NodeLimits::default().releases_keep)]
    pub releases_keep: u32,
    /// Seconds a new release has to show its Station up and checking in before it is rolled back.
    #[schema(title = "Release health wait", format = "seconds")]
    #[map(default = NodeLimits::default().health_wait)]
    pub health_wait: Seconds,
    /// Seconds between the node's reads of the grants in the Registry. A grant removed there
    /// ends at the next read; the last good copy answers while the Registry is dark.
    #[schema(title = "Grant refresh", format = "seconds")]
    #[map(default = NodeLimits::default().refresh)]
    pub refresh: Seconds,
    /// Seconds a request for a person's decision on a repair of a Station's host waits; one nobody
    /// decided by then is not taken.
    #[schema(title = "Repair request life", format = "seconds")]
    #[map(default = NodeLimits::default().repair_request_life)]
    pub repair_request_life: Seconds,
    /// Bytes of audit records the node keeps on disk while the Registry is dark; past it the
    /// oldest go and the count is recorded. `none` keeps them all.
    #[schema(title = "Audit spool", format = "bytes")]
    #[map(default = NodeLimits::default().spool_max)]
    pub spool_max: Limit,
    /// Whether Headquarters holds the default grant on this node (`info`, files under the roots
    /// below, `exec`, `shell`, `session`). Off, Headquarters holds only what a person's grant says.
    #[schema(title = "Headquarters default grant")]
    #[map(default = NodeLimits::default().headquarters_grant)]
    pub headquarters_grant: bool,
    /// Directories, besides the Station's log directory and the release staging directory
    /// (`<install_dir>/incoming`), that the default grant's file operations reach. The Station's
    /// state, identity and configuration directories and the installed releases are never default
    /// roots: nothing a peer can write there is believed.
    #[schema(title = "Default file roots")]
    #[map(default = NodeLimits::default().file_roots)]
    pub file_roots: Vec<String>,
    /// Seconds the node's last good copy of the Registry's grants answers while the Registry cannot
    /// be read; past it only the grants made on the host answer.
    #[schema(title = "Grant cache life", format = "seconds")]
    #[map(default = NodeLimits::default().cache_life)]
    pub cache_life: Seconds,
    /// Seconds a document of the Registry may be signed ahead of this node's clock before the node
    /// leaves it out: the allowed difference between the signer's clock and this node's. A signature
    /// further ahead would hold its document's place against every later one.
    #[schema(title = "Allowed clock skew", format = "seconds")]
    #[map(default = NodeLimits::default().clock_skew)]
    pub clock_skew: Seconds,
    /// Keys that proved themselves and were refused that the node remembers.
    #[schema(title = "Strangers kept")]
    #[map(default = NodeLimits::default().strangers_kept)]
    pub strangers_kept: u32,
    /// Seconds over which refused keys from one source are counted into a single audit record.
    #[schema(title = "Stranger audit window", format = "seconds")]
    #[map(default = NodeLimits::default().stranger_window)]
    pub stranger_window: Seconds,
    /// Audit records the node queues before it refuses what asks to be audited.
    #[schema(title = "Audit queue")]
    #[map(default = NodeLimits::default().audit_queue)]
    pub audit_queue: u32,
    /// Bytes of a command its audit record keeps, as far as the rest of the record leaves room
    /// within the 512 the Registry keeps; a longer one is cut beside the SHA-256 of all of it.
    #[schema(title = "Audited command bytes", format = "bytes")]
    #[map(default = NodeLimits::default().command_audit_bytes)]
    pub command_audit_bytes: u32,
    /// Consecutive check-ins a new release's Station must make, with its process restarted, before
    /// the release counts as healthy.
    #[schema(title = "Release health check-ins")]
    #[map(default = NodeLimits::default().health_stable)]
    pub health_stable: u32,
    /// Seconds a command asked of a host runs when the asker names no limit.
    #[schema(title = "Host command time", format = "seconds")]
    #[map(default = NodeLimits::default().host_wait)]
    pub host_wait: Seconds,
    /// Bytes of each output stream a command asked of a host keeps.
    #[schema(title = "Host command output", format = "bytes")]
    #[map(default = NodeLimits::default().host_output)]
    pub host_output: Limit,
    /// Lines of a service's log looked through for a text, the newest first, when a log is read for
    /// the lines that hold it; past it the search ends and its answer says so.
    #[schema(title = "Log lines searched")]
    #[map(default = NodeLimits::default().log_search)]
    pub log_search: Limit,
    /// Seconds the node waits after answering a repair before it restarts a service, so the answer
    /// leaves first.
    #[schema(title = "Repair answer grace", format = "seconds")]
    #[map(default = NodeLimits::default().answer_grace)]
    pub answer_grace: Seconds,
    /// Seconds a connection to a port the Station shares with its node (the API port, and the peers
    /// port) has to send its first byte, which tells a Bohío link from HTTP and from TLS; a silent
    /// connection is closed.
    #[schema(title = "First byte time", format = "seconds")]
    #[map(default = NodeLimits::default().first_byte_wait)]
    pub first_byte_wait: Seconds,
    /// Connections to the API port that may be waiting to send their first byte at one time; past
    /// it the one that has waited longest is closed. The peers port has `[station.peers]
    /// max_connections`.
    #[schema(title = "Silent connections")]
    #[map(default = NodeLimits::default().first_byte_waiting)]
    pub first_byte_waiting: u32,
}

impl Default for NodeLimits {
    fn default() -> Self {
        Self {
            listen: Vec::new(),
            dial: vec!["gateway".to_owned()],
            station_unit: None,
            node_unit: None,
            user_units: false,
            restart_request: None,
            restart_request_wait: Seconds::new(100),
            install_dir: None,
            releases_keep: 3,
            health_wait: Seconds::new(120),
            refresh: Seconds::new(30),
            repair_request_life: Seconds::new(86_400),
            spool_max: Limit::at(10 * MIB),
            headquarters_grant: true,
            file_roots: Vec::new(),
            cache_life: Seconds::new(86_400),
            clock_skew: Seconds::new(300),
            strangers_kept: 64,
            stranger_window: Seconds::new(60),
            audit_queue: 1024,
            command_audit_bytes: 2048,
            health_stable: 3,
            host_wait: Seconds::new(120),
            host_output: Limit::at(256 * 1024),
            log_search: Limit::at(200_000),
            answer_grace: Seconds::new(2),
            first_byte_wait: Seconds::new(10),
            first_byte_waiting: 256,
        }
    }
}

impl NodeLimits {
    /// The service that runs the Station: the one named, else the platform's usual.
    #[must_use]
    pub fn station_unit_name(&self) -> &str {
        self.station_unit.as_deref().unwrap_or(if cfg!(windows) {
            "AI6 Station"
        } else {
            "ai6-station.service"
        })
    }

    /// The service that runs the node: the one named, else the platform's usual.
    #[must_use]
    pub fn node_unit_name(&self) -> &str {
        self.node_unit.as_deref().unwrap_or(if cfg!(windows) {
            "AI6 Node"
        } else {
            "ai6-theater.service"
        })
    }

    /// Checks what cannot work: a count of zero, a pause of zero seconds, an empty name.
    ///
    /// # Errors
    ///
    /// Names the first key that is not acceptable.
    pub fn validate(&self) -> Result<(), String> {
        if self.releases_keep == 0 {
            return Err("station.node.releases_keep: at least 1".to_owned());
        }
        if self.refresh.0.is_zero() {
            return Err("station.node.refresh: seconds past 0".to_owned());
        }
        if self.health_wait.0.is_zero() {
            return Err("station.node.health_wait: seconds past 0".to_owned());
        }
        if self.repair_request_life.0.is_zero() {
            return Err("station.node.repair_request_life: seconds past 0".to_owned());
        }
        for (key, zero) in [
            ("cache_life", self.cache_life.0.is_zero()),
            ("stranger_window", self.stranger_window.0.is_zero()),
            ("host_wait", self.host_wait.0.is_zero()),
            (
                "restart_request_wait",
                self.restart_request_wait.0.is_zero(),
            ),
            ("first_byte_wait", self.first_byte_wait.0.is_zero()),
            ("first_byte_waiting", self.first_byte_waiting == 0),
            ("audit_queue", self.audit_queue == 0),
            ("health_stable", self.health_stable == 0),
            ("command_audit_bytes", self.command_audit_bytes == 0),
        ] {
            if zero {
                return Err(format!("station.node.{key}: above 0"));
            }
        }
        for (key, text) in [
            ("station_unit", &self.station_unit),
            ("node_unit", &self.node_unit),
        ] {
            if text.as_deref().is_some_and(|text| text.trim().is_empty()) {
                return Err(format!("station.node.{key}: not empty"));
            }
            // A unit's name reaches a service manager and, on Windows, a command line: it is a
            // name, not a command.
            if text.as_deref().is_some_and(|text| {
                text.len() > 128
                    || !text.chars().all(|c| {
                        c.is_ascii_alphanumeric() || matches!(c, ' ' | '.' | '_' | '@' | ':' | '-')
                    })
            }) {
                return Err(format!(
                    "station.node.{key}: letters, digits, space and . _ @ : -, at most 128"
                ));
            }
        }
        if self.install_dir.as_deref().is_some_and(|dir| {
            dir.chars()
                .any(|c| c.is_control() || matches!(c, '"' | '&' | '|' | '<' | '>' | '^' | '%'))
        }) {
            return Err(
                "station.node.install_dir: no control character and none of \" & | < > ^ %"
                    .to_owned(),
            );
        }
        if self
            .restart_request
            .as_deref()
            .is_some_and(|file| !file.starts_with('/') || file.chars().any(char::is_control))
        {
            return Err(
                "station.node.restart_request: an absolute path with no control character"
                    .to_owned(),
            );
        }
        if self.listen.iter().any(|entry| entry.trim().is_empty())
            || self.dial.iter().any(|entry| entry.trim().is_empty())
        {
            return Err("station.node: an empty listen or dial entry".to_owned());
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::directorates::m::config::StationRuntime;
    use crate::directorates::m::records::from_toml;
    use std::time::Duration;
    fn read(text: &str) -> Result<StationLimits, String> {
        from_toml::<StationRuntime>(text).map(|record| record.limits())
    }

    /// The values that were constants keep their value as defaults, are read from a `station`
    /// record, and a zero is refused.
    #[test]
    fn the_policy_constants_are_settings_whose_defaults_are_the_old_values() {
        let day = Duration::from_secs(86_400);
        let defaults = StationLimits::default();
        assert_eq!(defaults.harness.interrupt_grace.0, Duration::from_secs(10));
        assert_eq!(defaults.head_of_station.dark_window.0, day);
        assert_eq!(defaults.accounts.script_operations, 5_000_000);
        assert_eq!(defaults.accounts.script_time.0, Duration::from_secs(120));
        assert_eq!(defaults.accounts.error_bytes, Limit::at(512));
        assert_eq!(defaults.accounts.usage_result_chars, Limit::at(300));
        assert_eq!(
            defaults.accounts.login_read_retry.0,
            Duration::from_secs(60)
        );
        assert_eq!(
            defaults.accounts.login_read_keep.0,
            Duration::from_secs(3_600)
        );
        assert_eq!(defaults.peers.join_timeout.0, Duration::from_secs(900));
        assert_eq!(defaults.oversight.missions_page, 50);
        assert_eq!(defaults.ledger.subagents, Limit::at(64));
        assert_eq!(defaults.ledger.subagent_text_bytes, Limit::at(2_048));
        assert_eq!(
            defaults.transports.host_probe_wait.0,
            Duration::from_secs(10)
        );
        assert_eq!(
            defaults.transports.node_offers_wait.0,
            Duration::from_secs(10)
        );
        assert_eq!(defaults.transports.sources_idle, Seconds::new(120));
        assert_eq!(defaults.transports.sources_opens_per_minute, 60_000);
        assert_eq!(defaults.transports.sources_at_once, 256);
        assert_eq!(defaults.transports.sources_secret_wait, Seconds::new(10));
        assert_eq!(defaults.charges.said_bytes, Limit::at(1_024));
        assert_eq!(defaults.safehouses.rollover_reason_chars, Limit::at(240));
        assert_eq!(defaults.sources.error_bytes, Limit::at(1_024));
        assert_eq!(defaults.accounts.login_read_timeout, Seconds::new(15));
        assert_eq!(defaults.accounts.login_read_bytes, Limit::at(262_144));
        assert_eq!(defaults.accounts.usage_reads, 4);
        assert_eq!(defaults.overlays.step_grace, Seconds::new(30));
        assert_eq!(defaults.overlays.copy_timeout, Seconds::new(600));
        assert_eq!(defaults.overlays.tools_timeout, Seconds::new(60));
        assert_eq!(defaults.api.event_wait, Seconds::new(30));
        assert_eq!(defaults.theater_tools.client_margin, Seconds::new(30));
        assert_eq!(defaults.charges.tool_error_bytes, Limit::at(300));
        assert_eq!(defaults.charges.failure_chars, Limit::at(1_024));
        assert_eq!(defaults.charges.unanswered_window.0, 7 * day);
        assert_eq!(defaults.charges.detail_entries, Limit::at(10));
        assert_eq!(defaults.charges.heal_log_lines, 40);
        assert_eq!(defaults.charges.heal_report_lines, Limit::at(12));
        assert_eq!(defaults.charges.heal_answer_wait, Seconds::new(45));
        assert_eq!(defaults.ledger.held_lines, Limit::at(100_000));
        assert_eq!(defaults.probes.claims, Limit::at(16));

        let set = read(
            "[harness]\ninterrupt_grace = 3\n[head_of_station]\ndark_window = 3600\n\
             [accounts]\nscript_operations = 7\nscript_time = 9\nerror_bytes = 11\n\
             usage_result_chars = 12\nlogin_read_retry = 13\nlogin_read_keep = 14\n[peers]\njoin_timeout = 120\n\
             [oversight]\nmissions_page = 5\n[ledger]\nsubagents = 2\nsubagent_text_bytes = 3\n\
             [transports]\nhost_probe_wait = 4\nnode_offers_wait = 6\nsources_idle = 7\n\
             sources_opens_per_minute = 8\nsources_at_once = 9\nsources_secret_wait = 5\n\
             [charges]\nsaid_bytes = 8\n[safehouses]\nrollover_reason_chars = 9\n",
        )
        .unwrap();
        assert_eq!(set.harness.interrupt_grace.0, Duration::from_secs(3));
        assert_eq!(
            set.head_of_station.dark_window.0,
            Duration::from_secs(3_600)
        );
        assert_eq!(set.accounts.script_operations, 7);
        assert_eq!(set.accounts.script_time.0, Duration::from_secs(9));
        assert_eq!(set.accounts.error_bytes, Limit::at(11));
        assert_eq!(set.accounts.usage_result_chars, Limit::at(12));
        assert_eq!(set.accounts.login_read_retry.0, Duration::from_secs(13));
        assert_eq!(set.accounts.login_read_keep.0, Duration::from_secs(14));
        assert_eq!(set.peers.join_timeout.0, Duration::from_secs(120));
        assert_eq!(set.oversight.missions_page, 5);
        assert_eq!(set.ledger.subagents, Limit::at(2));
        assert_eq!(set.ledger.subagent_text_bytes, Limit::at(3));
        assert_eq!(set.transports.host_probe_wait.0, Duration::from_secs(4));
        assert_eq!(set.transports.node_offers_wait.0, Duration::from_secs(6));
        assert_eq!(set.transports.sources_idle, Seconds::new(7));
        assert_eq!(set.transports.sources_opens_per_minute, 8);
        assert_eq!(set.transports.sources_at_once, 9);
        assert_eq!(set.transports.sources_secret_wait, Seconds::new(5));
        assert_eq!(set.charges.said_bytes, Limit::at(8));
        assert_eq!(set.safehouses.rollover_reason_chars, Limit::at(9));

        for zero in [
            "[harness]\ninterrupt_grace = 0",
            "[accounts]\nscript_operations = 0",
            "[transports]\nsources_idle = 0",
            "[transports]\nsources_opens_per_minute = 0",
            "[transports]\nsources_at_once = 0",
            "[transports]\nsources_secret_wait = 0",
            "[accounts]\nscript_time = 0",
            "[accounts]\nlogin_read_retry = 0",
            "[accounts]\nlogin_read_keep = 0",
            "[oversight]\nmissions_page = 0",
            "[peers]\njoin_timeout = 0",
            "[charges]\nsaid_bytes = 0",
            "[charges]\ntool_error_bytes = 0",
            "[charges]\nfailure_chars = 0",
            "[charges]\nunanswered_window = 0",
            "[charges]\nheal_log_lines = 0",
            "[charges]\nheal_answer_wait = 0",
            "[ledger]\nheld_lines = 0",
            "[probes]\nclaims = 0",
            "[sources]\nerror_bytes = 0",
            "[accounts]\nlogin_read_timeout = 0",
            "[accounts]\nlogin_read_bytes = 0",
            "[accounts]\nusage_reads = 0",
            "[overlays]\ncopy_timeout = 0",
            "[overlays]\ntools_timeout = 0",
        ] {
            assert!(read(zero).unwrap().validate().is_err(), "{zero} is refused");
        }
    }

    fn station_findings(runtime: &StationRuntime) -> crate::directorates::m::policies::Findings {
        crate::directorates::m::policies::EffectivePolicy::shipped_default()
            .judge_section("station", runtime)
            .unwrap()
    }

    #[test]
    fn what_was_written_in_the_code_defaults_to_the_same_value() {
        assert_eq!(ApprovalLimits::default().checked_steps, Limit::at(64));
        assert_eq!(SourceLimits::default().replies_read, Limit::at(10));
        assert_eq!(
            VettingLimits::default().answer_tail_bytes,
            Limit::at(16_384)
        );
        assert_eq!(RecoveryLimits::default().probe_timeout, Seconds::new(30));
        let rounds = HeadOfStationLimits::default();
        assert_eq!(rounds.reason_bytes, Limit::at(2_000));
        assert_eq!(rounds.audit_target_bytes, Limit::at(500));
        assert_eq!(SecretLimits::default().min_matched_bytes, 6);
    }

    #[test]
    fn tables_read_a_few_keys_over_their_defaults() {
        let limits = read(
            "[scheduler]\ncheck_in = 0.2\n\
             [publisher]\nqueue = 1\n[secrets]\nmax_lease_ttl = \"none\"\n\
             [providers.pty]\nscrollback = 10\n",
        )
        .unwrap();
        assert_eq!(
            limits.scheduler.check_in,
            Seconds(std::time::Duration::from_millis(200))
        );
        assert_eq!(
            limits.scheduler.interval,
            SchedulerLimits::default().interval
        );
        assert_eq!(limits.publisher.queue, 1);
        assert_eq!(limits.secrets.max_lease_ttl, TimeLimit::UNBOUNDED);
        assert_eq!(
            serde_json::to_value(&limits.providers["pty"]).unwrap()["scrollback"],
            10
        );
        limits.validate().unwrap();
        assert!(read("[scheduler]\nunknown = 1\n").is_err());
        let zero = read("[publisher]\nqueue = 0\n").unwrap();
        assert!(zero.validate().unwrap_err().contains("publisher.queue"));
        let zero = read("[runner]\nreplay_batch = 0\n").unwrap();
        assert!(zero.validate().unwrap_err().contains("runner.replay_batch"));
    }

    #[test]
    fn a_provider_table_that_is_not_a_table_is_refused_when_the_record_is_read() {
        let refused = read("[providers]\npty = 3\n").unwrap_err();
        assert!(refused.contains("pty"), "{refused}");
        let kept = read("[providers.pty]\nshell = \"sh\"\nratio = 1.5\n").unwrap();
        assert_eq!(
            serde_json::to_value(&kept.providers).unwrap(),
            serde_json::json!({"pty": {"shell": "sh", "ratio": 1.5}})
        );
    }

    #[test]
    fn peer_limits_keep_strict_defaults_validate_bounds_and_report_findings() {
        let strict = PeerLimits::default();
        assert!(strict.invitation && strict.device && !strict.pin);
        assert_eq!(strict.pin_ttl, TimeLimit::secs(600));
        assert_eq!(strict.device_ttl, TimeLimit::secs(600));
        assert_eq!(strict.pin_attempts, 1);
        assert_eq!(strict.invitation_uses, Limit::at(1));
        assert_eq!(strict.invitation_ttl, TimeLimit::secs(86_400));
        assert_eq!(strict.max_connections, 256);
        assert_eq!(strict.handshake_timeout, Seconds::new(10));
        assert_eq!(strict.rotate_margin, Seconds::new(30 * 86_400));
        assert_eq!(strict.rotate_check, Seconds::new(3_600));
        assert_eq!(strict.retire_after, Seconds::new(7 * 86_400));
        assert!(!strict.require_approval);
        assert!(!strict.switch_without_peers);
        assert!(station_findings(&StationRuntime::default()).is_empty());

        // A shorter window and an earlier renewal are stricter; a longer window is reported.
        let stricter_rotation: StationRuntime = from_toml(
            "[peers]\nretire_after = 3600\nrotate_margin = 5184000\nrequire_approval = true\n",
        )
        .unwrap();
        stricter_rotation.limits().validate().unwrap();
        assert!(station_findings(&stricter_rotation).is_empty());
        let long_window: StationRuntime = from_toml("[peers]\nretire_after = 1209600\n").unwrap();
        let long_findings = station_findings(&long_window);
        assert!(
            long_findings.iter().any(|f| f.key == "peers.retire_after"),
            "{long_findings:?}"
        );
        assert!(
            read("[peers]\nrotate_check = 0\n")
                .unwrap()
                .validate()
                .unwrap_err()
                .contains("peers.rotate_check")
        );

        let loose: StationRuntime = from_toml(
            "[peers]\npin = true\npin_attempts = 5\npin_ttl = \"none\"\n\
             device_ttl = 86400\ninvitation_uses = 4\ninvitation_ttl = 172800\n\
             max_connections = 64\nhandshake_timeout = 3\n",
        )
        .unwrap();
        loose.limits().validate().unwrap();
        let findings = station_findings(&loose);
        let keys: Vec<&str> = findings.iter().map(|f| f.key.as_str()).collect();
        for expected in [
            "peers.pin",
            "peers.pin_attempts",
            "peers.pin_ttl",
            "peers.device_ttl",
            "peers.invitation_uses",
            "peers.invitation_ttl",
        ] {
            assert!(keys.contains(&expected), "{expected}: {keys:?}");
        }

        // Turning modes off is stricter and not reported.
        let stricter: StationRuntime =
            from_toml("[peers]\ninvitation = false\ndevice = false\n").unwrap();
        stricter.limits().validate().unwrap();
        assert!(station_findings(&stricter).is_empty());

        for (bad, key) in [
            ("[peers]\npin_attempts = 0\n", "peers.pin_attempts"),
            ("[peers]\ninvitation_uses = 0\n", "peers.invitation_uses"),
            ("[peers]\ninvitation_ttl = 0\n", "peers.invitation_ttl"),
            ("[peers]\nmax_connections = 0\n", "peers.max_connections"),
            ("[peers]\npin_ttl = 0\n", "peers.pin_ttl"),
            ("[peers]\ndevice_ttl = 0\n", "peers.device_ttl"),
            (
                "[peers]\nhandshake_timeout = 0\n",
                "peers.handshake_timeout",
            ),
        ] {
            let refused = read(bad).unwrap().validate().unwrap_err();
            assert!(refused.contains(key), "{bad}: {refused}");
        }
    }

    #[test]
    fn the_overlay_and_peer_findings_report_each_key_under_default_policy() {
        let runtime = StationRuntime {
            overlays: OverlayLimits {
                manifest_bytes: Limit::UNBOUNDED,
                manifest_depth: Limit::at(1000),
                files: Limit::at(10_000_000),
                bytes: Limit::UNBOUNDED,
                file_bytes: Limit::at(1 << 40),
                context_bytes: Limit::at(1 << 30),
                output_bytes: Limit::UNBOUNDED,
                unpinned: true,
                ..OverlayLimits::default()
            },
            peers: PeerLimits {
                pin: true,
                switch_without_peers: true,
                pin_attempts: 9,
                pin_ttl: TimeLimit::UNBOUNDED,
                device_ttl: TimeLimit::secs(999_999),
                invitation_uses: Limit::at(50),
                invitation_ttl: TimeLimit::UNBOUNDED,
                retire_after: Seconds::new(99 * 86_400),
                ..PeerLimits::default()
            },
            ..StationRuntime::default()
        };
        let findings = station_findings(&runtime);
        let keys: Vec<&str> = findings.iter().map(|f| f.key.as_str()).collect();
        for expected in [
            "overlays.manifest_bytes",
            "overlays.manifest_depth",
            "overlays.files",
            "overlays.bytes",
            "overlays.file_bytes",
            "overlays.context_bytes",
            "overlays.output_bytes",
            "overlays.unpinned",
            "peers.pin",
            "peers.switch_without_peers",
            "peers.pin_attempts",
            "peers.pin_ttl",
            "peers.device_ttl",
            "peers.invitation_uses",
            "peers.invitation_ttl",
            "peers.retire_after",
        ] {
            assert!(keys.contains(&expected), "{expected}: {keys:?}");
        }
        assert!(station_findings(&StationRuntime::default()).is_empty());
    }
}

#[cfg(test)]
mod recovery_limit_tests {
    #[test]
    fn skipping_the_gate_check_after_a_re_attach_is_reported() {
        let default = crate::directorates::m::config::StationRuntime::default();
        let policy = crate::directorates::m::policies::EffectivePolicy::shipped_default();
        assert!(
            policy
                .judge_section("station", &default)
                .unwrap()
                .is_empty()
        );
        let mut skipped = default;
        skipped.recovery.gate_check_tries = 0;
        let findings = policy.judge_section("station", &skipped).unwrap();
        assert_eq!(findings.len(), 1, "{findings:?}");
        assert_eq!(findings[0].key, "recovery.gate_check_tries");
    }
}

#[cfg(test)]
mod secret_prompt_limit_tests {
    use std::time::Duration;

    use super::*;

    #[test]
    fn the_defaults_are_the_strict_ones_and_report_nothing() {
        let limits = SecretPromptLimits::default();
        assert_eq!(limits.poll, Seconds::new(1));
        assert_eq!(limits.presence, Seconds::new(60));
        assert_eq!(limits.longest_wait, Seconds::new(180));
        assert_eq!(limits.message_bytes, Limit::at(80 * KIB));
        assert_eq!(limits.pending_per_run, Limit::at(8));
        assert!(
            crate::directorates::m::policies::EffectivePolicy::shipped_default()
                .judge_section(
                    "station",
                    &crate::directorates::m::config::StationRuntime::default(),
                )
                .unwrap()
                .is_empty()
        );
    }

    #[test]
    fn a_higher_bound_is_reported_and_a_pace_is_not() {
        let policy = crate::directorates::m::policies::EffectivePolicy::shipped_default();
        let mut paced = crate::directorates::m::config::StationRuntime::default();
        paced.secret_prompts.poll = Seconds::new(30);
        assert!(policy.judge_section("station", &paced).unwrap().is_empty());
        let loose = crate::directorates::m::config::StationRuntime {
            secret_prompts: SecretPromptLimits {
                presence: Seconds::new(600),
                longest_wait: Seconds::new(230),
                message_bytes: Limit::UNBOUNDED,
                pending_per_run: Limit::at(64),
                ..SecretPromptLimits::default()
            },
            ..Default::default()
        };
        let findings = policy.judge_section("station", &loose).unwrap();
        let keys: Vec<&str> = findings.iter().map(|f| f.key.as_str()).collect();
        for key in [
            "presence",
            "longest_wait",
            "message_bytes",
            "pending_per_run",
        ] {
            let expected = format!("secret_prompts.{key}");
            assert!(keys.contains(&expected.as_str()), "{key}: {keys:?}");
        }
        let mut stricter = crate::directorates::m::config::StationRuntime::default();
        stricter.secret_prompts.presence = Seconds::new(10);
        assert!(
            policy
                .judge_section("station", &stricter)
                .unwrap()
                .is_empty()
        );
    }

    #[test]
    fn what_cannot_work_is_refused() {
        for (key, limits) in [
            (
                "poll",
                SecretPromptLimits {
                    poll: Seconds::new(0),
                    ..SecretPromptLimits::default()
                },
            ),
            (
                "presence",
                SecretPromptLimits {
                    presence: Seconds::new(0),
                    ..SecretPromptLimits::default()
                },
            ),
            (
                "longest_wait",
                SecretPromptLimits {
                    longest_wait: Seconds(Duration::MAX),
                    ..SecretPromptLimits::default()
                },
            ),
            (
                "message_bytes",
                SecretPromptLimits {
                    message_bytes: Limit::at(0),
                    ..SecretPromptLimits::default()
                },
            ),
            (
                "pending_per_run",
                SecretPromptLimits {
                    pending_per_run: Limit::at(0),
                    ..SecretPromptLimits::default()
                },
            ),
        ] {
            let error = limits.validate().unwrap_err();
            assert!(
                error.starts_with(&format!("station.secret_prompts.{key}")),
                "{error}"
            );
        }
        assert!(SecretPromptLimits::default().validate().is_ok());
    }
}

#[cfg(test)]
mod account_fetch_limit_tests {
    use super::*;

    #[test]
    fn a_providers_fetch_is_held_to_a_megabyte_and_half_a_minute_and_reports_nothing() {
        let defaults = AccountLimits::default();
        assert_eq!(defaults.host_fetch_bytes, Limit::at(MIB));
        assert_eq!(defaults.host_fetch_timeout, TimeLimit::secs(30));
        assert!(
            crate::directorates::m::policies::EffectivePolicy::shipped_default()
                .judge_section(
                    "station",
                    &crate::directorates::m::config::StationRuntime::default(),
                )
                .unwrap()
                .is_empty()
        );
    }

    #[test]
    fn a_higher_fetch_limit_is_reported_and_a_tighter_one_is_not() {
        let policy = crate::directorates::m::policies::EffectivePolicy::shipped_default();
        let mut runtime = crate::directorates::m::config::StationRuntime {
            accounts: AccountLimits {
                host_fetch_bytes: Limit::at(2 * MIB),
                host_fetch_timeout: TimeLimit::UNBOUNDED,
                ..AccountLimits::default()
            },
            ..Default::default()
        };
        let findings = policy.judge_section("station", &runtime).unwrap();
        assert_eq!(findings.len(), 2, "{findings:?}");
        assert_eq!(findings[0].key, "accounts.host_fetch_bytes");
        assert_eq!(findings[1].key, "accounts.host_fetch_timeout");
        runtime.accounts.host_fetch_bytes = Limit::at(1);
        runtime.accounts.host_fetch_timeout = TimeLimit::secs(1);
        assert!(
            policy
                .judge_section("station", &runtime)
                .unwrap()
                .is_empty()
        );
        runtime.accounts.host_fetch_bytes = Limit::UNBOUNDED;
        let findings = policy.judge_section("station", &runtime).unwrap();
        assert_eq!(findings.len(), 1, "{findings:?}");
        assert_eq!(findings[0].key, "accounts.host_fetch_bytes");
    }

    #[test]
    fn the_calls_caps_and_the_origins_default_to_the_account_and_values_beyond_them_are_findings() {
        let policy = crate::directorates::m::policies::EffectivePolicy::shipped_default();
        let defaults = AccountLimits::default();
        assert_eq!(defaults.host_fetch_origins, FetchOrigins::Account);
        assert_eq!(
            (
                defaults.host_secret_lookups,
                defaults.host_fetches,
                defaults.host_refusals_audited
            ),
            (Limit::at(8), Limit::at(16), Limit::at(4))
        );
        let loose = crate::directorates::m::config::StationRuntime {
            accounts: AccountLimits {
                host_fetch_origins: FetchOrigins::Any,
                host_secret_lookups: Limit::at(9),
                host_fetches: Limit::UNBOUNDED,
                host_refusals_audited: Limit::at(5),
                ..AccountLimits::default()
            },
            ..Default::default()
        };
        let findings = policy.judge_section("station", &loose).unwrap();
        assert_eq!(findings.len(), 4, "{findings:?}");
        assert_eq!(findings[0].key, "accounts.host_fetch_origins");
        assert_eq!(findings[1].key, "accounts.host_fetches");
        assert_eq!(findings[2].key, "accounts.host_refusals_audited");
        assert_eq!(findings[3].key, "accounts.host_secret_lookups");
        let tight = crate::directorates::m::config::StationRuntime {
            accounts: AccountLimits {
                host_secret_lookups: Limit::at(0),
                host_fetches: Limit::at(1),
                host_refusals_audited: Limit::at(0),
                ..AccountLimits::default()
            },
            ..Default::default()
        };
        assert!(policy.judge_section("station", &tight).unwrap().is_empty());
    }

    #[test]
    fn a_fetch_that_may_take_no_time_is_refused_and_one_that_may_carry_no_bytes_is_not() {
        let mut station = StationLimits::default();
        station.accounts.host_fetch_timeout = TimeLimit::secs(0);
        let error = station.validate().unwrap_err();
        assert!(
            error.starts_with("station.accounts.host_fetch_timeout"),
            "{error}"
        );
        station.accounts.host_fetch_timeout = TimeLimit::secs(1);
        station.accounts.host_fetch_bytes = Limit::at(0);
        assert!(
            station.validate().is_ok(),
            "no bytes is a way to switch fetches off"
        );
    }
}
