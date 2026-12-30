//! Theaters: where a Run's harness runs, and how a Station reaches each one.
//!
//! Each Station reads its own `theaters` file (any format; TOML here):
//!
//! ```toml
//! [theater.build-box]
//! access = { ssh = { host = "build.example.net", user = "ci", port = 22, host_key = "sha256:…" } }
//! labels = { os = "linux", gpu = "yes" }
//! agents = "auto"
//! egress = "direct"
//! harnesses = ["claude"]
//! runner = { command = "/opt/ai6/bin/ai6", plugin_paths = ["/opt/ai6/lib"] }
//! ```
//!
//! A Station's own host is always reachable as the implicit `local` Theater; declaring
//! `[theater.local]` adds labels or a runner to it.
//!
//! `access` names a transport, the way in: `"local"`, `{ ssh = { … } }`, or
//! `{ transport = { provider = "…", config = { … } } }` for any other transport provider.
//! `{ ephemeral = { provider = "…", config = { … } } }` makes the Theater a template: each
//! Mission bound to it gets a fresh Theater from a Theater provider (see
//! [`EphemeralAccess`]). `{ station = "<id>" }` is another Station's host, reached through the
//! Bohío node that Station serves, with the grants that node holds for this Station.
//! `{ node = { endpoint = "…", server = "sha256:…", through = "…" } }` is a machine whose Bohío
//! node is no Station's (see [`NodeAccess`]).
//! `{ sources = { source = { gw = { provider = "ssh", … } }, exec = ["gw"], fs = ["gw"] } }` is
//! what the loaded providers of Bohío's source kinds reach (see [`SourcesAccess`]).
//! The transport reports what it can do (see
//! [`Capabilities`]). The other keys state
//! facts a transport cannot probe: `agents` says where the harness may run, `egress` how the
//! Theater reaches the provider's API, `harnesses` which harnesses are installed there,
//! `workdir` where a Mission works when its Operation does not name a path on that Theater,
//! and `runner` how to reach the `ai6 runner` that supervises harnesses there (see
//! [`RunnerSettings`]).
//!
//! `requires` says what the Theater must have before Runs run there and `provision` how
//! to install it (see [`Requirements`] and [`ProvisionSpec`]); the Station probes the
//! Theater and publishes what it found, and `ai6 theater provision` fits it out.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::directorates::q::provision::{ProbeReport, ProvisionSpec, Requirements};
use crate::directorates::q::transport::Capabilities;
use crate::provider_settings::ChosenSettings;

/// The Theater every Station reaches without configuration: its own host.
pub const LOCAL_THEATER: &str = "local";

/// How a Station reaches a Theater.
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TheaterAccess {
    /// The Station's own host.
    Local,
    /// A host reached over SSH.
    Ssh(SshAccess),
    /// A host reached by another transport provider.
    Transport(TransportAccess),
    /// A template: each Mission gets a fresh Theater made from it, destroyed afterwards.
    Ephemeral(EphemeralAccess),
    /// Another Station's host, reached through the Bohio node that Station serves: its ID.
    Station(String),
    /// A machine reached through a Bohio node that is no Station's.
    Node(NodeAccess),
    /// What the loaded providers of Bohio's source kinds reach, through a node made in the Station.
    Sources(SourcesAccess),
}

/// A machine whose Bohío node is no Station's:
/// `access = { node = { endpoint = "tcp://build.example:7000", server = "sha256:…" } }`.
///
/// The node proves the id `server` on every link, whatever carries it, and is shown this Station's
/// own node key: what is granted to that key there is what the Theater can do.
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NodeAccess {
    /// Where the node listens; with `through`, an address as the carrying node dials it.
    pub endpoint: String,
    /// The id the node must prove: `sha256:` and 64 hex digits.
    pub server: String,
    /// The Theater whose node carries the link; none to dial the endpoint from this Station.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub through: Option<String>,
}

/// Bohío's own `[source.<name>]` tables and `[access]` lists, for the node a Station makes for this Theater alone:
///
/// ```toml
/// [theater.lab.access.sources]
/// source = { gw = { provider = "ssh", host = "lab.example", password = { secret = "lab" } } }
/// terminal = ["gw"]
/// exec = ["gw"]
/// fs = ["gw"]
/// ```
///
/// Each source names a loaded provider of Bohío's kinds, with that provider's settings beside the name, and each list
/// says which sources serve a capability, the first by default. A capability whose list is absent is not offered: the
/// Station's own machine, which is what an absent list means to a node of its own, is never one of these sources.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct SourcesAccess(ChosenSettings);

/// One source of a [`SourcesAccess`].
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq)]
pub struct TheaterSource {
    /// The name the lists give it.
    pub name: String,
    /// The provider ID.
    pub provider: String,
    /// The provider's settings.
    pub settings: guatiao::Map,
}

/// The capabilities a Theater offers, by the names of Bohío's `[access]` lists.
const SERVED: [&str; 4] = ["terminal", "exec", "fs", "desktop"];
/// Bohío's words for the machine its node runs on, as a source and as a provider.
const THIS_MACHINE: [&str; 2] = ["native", "bohio-native"];

impl SourcesAccess {
    /// The tables as they are written: `source`, and the lists beside it.
    pub fn new(tables: ChosenSettings) -> Self {
        Self(tables)
    }

    /// The tables as they are written.
    pub fn tables(&self) -> &ChosenSettings {
        &self.0
    }

    /// The sources, in the order of their record; one that is no table with a provider is left out, which no record
    /// that was read has.
    #[must_use]
    pub fn each(&self) -> Vec<TheaterSource> {
        let table = |value| guatiao::TryAsRef::<guatiao::Map>::try_as_ref(value);
        let mut sources = Vec::new();
        for entry in self.0.get("source").and_then(table).into_iter().flatten() {
            let Some(written) = table(entry.value()) else {
                continue;
            };
            let Some(Ok(provider)) = written.get("provider").map(<&str>::try_from) else {
                continue;
            };
            let mut settings = guatiao::Map::new();
            for setting in written.iter().filter(|setting| setting.key() != "provider") {
                settings.set(setting.key(), setting.value().clone());
            }
            sources.push(TheaterSource {
                name: entry.key().to_owned(),
                provider: provider.to_owned(),
                settings,
            });
        }
        sources
    }

    /// The names each capability's list holds.
    fn listed(&self) -> Result<Vec<(&'static str, Vec<String>)>, String> {
        let mut lists = Vec::new();
        for capability in SERVED {
            let Some(written) = self.0.get(capability) else {
                continue;
            };
            let names = <Vec<String> as guatiao::FromValue>::from_value(written).map_err(|_| {
                format!("sources.{capability} must be a list of the names under sources.source")
            })?;
            lists.push((capability, names));
        }
        Ok(lists)
    }

    /// The lists as Bohío takes them, each absent one empty.
    #[cfg(feature = "host-node")]
    pub(crate) fn lists(&self) -> Result<bohio::config::AccessConfig, String> {
        let mut access = bohio::config::AccessConfig::default();
        let mut lists: BTreeMap<_, _> = self.listed()?.into_iter().collect();
        let mut names = |capability| Some(lists.remove(capability).unwrap_or_default());
        access.terminal = names("terminal");
        access.exec = names("exec");
        access.fs = names("fs");
        access.desktop = names("desktop");
        Ok(access)
    }

    /// Refuses tables a node cannot be made from.
    fn check(&self) -> Result<(), String> {
        let tables = <&guatiao::Map>::try_from(self.0.value())
            .map_err(|_| "sources must be a table".to_owned())?;
        if let Some(other) = tables
            .iter()
            .map(guatiao::Entry::key)
            .find(|key| *key != "source" && !SERVED.contains(key))
        {
            return Err(format!(
                "sources has no {other:?}: a Theater offers {}",
                SERVED.join(", ")
            ));
        }
        let written = tables
            .get("source")
            .and_then(|source| <&guatiao::Map>::try_from(source).ok())
            .filter(|source| !source.is_empty())
            .ok_or("sources.source must be a table with at least one source")?;
        let sources = self.each();
        for entry in written.iter() {
            let name = entry.key();
            let Some(source) = sources.iter().find(|source| source.name == name) else {
                return Err(format!(
                    "sources.source.{name} must be a table that names a provider"
                ));
            };
            if THIS_MACHINE.contains(&name) || THIS_MACHINE.contains(&source.provider.as_str()) {
                return Err(format!(
                    "sources.source.{name}: this Station's own machine is the Theater `local`, never a source"
                ));
            }
            if source.provider.is_empty() {
                return Err(format!(
                    "sources.source.{name}.provider must name a provider"
                ));
            }
        }
        let lists = self.listed()?;
        for (capability, names) in &lists {
            if let Some(unknown) = names
                .iter()
                .find(|name| sources.iter().all(|source| source.name != **name))
            {
                return Err(format!(
                    "sources.{capability} names {unknown:?}, which sources.source does not hold"
                ));
            }
        }
        if lists.iter().all(|(_, names)| names.is_empty()) {
            return Err(format!(
                "sources offers nothing: name a source in one of {}",
                SERVED.join(", ")
            ));
        }
        Ok(())
    }
}

/// The endpoints a Theater's node may listen at. `stdio://` and `serial://` are not: the Station
/// would run a program, or open a device, that a Theater's record names.
const NODE_SCHEMES: [&str; 5] = ["tcp", "ws", "wss", "webtransport", "pipe"];
/// The endpoints another node carries a link to.
const CARRIED_SCHEMES: [&str; 2] = ["tcp", "pipe"];

impl NodeAccess {
    /// The node at `endpoint` that proves the id `server`.
    pub fn new(endpoint: impl Into<String>, server: impl Into<String>) -> Self {
        Self {
            endpoint: endpoint.into(),
            server: server.into(),
            through: None,
        }
    }

    /// The link is carried by the node of `theater`.
    #[must_use]
    pub fn through(mut self, theater: impl Into<String>) -> Self {
        self.through = Some(theater.into());
        self
    }

    /// Refuses what is not a node's address and id. The words never hold the address, which may
    /// have been written with a password in it.
    fn check(&self) -> Result<(), String> {
        let named = |schemes: &[&str]| {
            let words: Vec<String> = schemes.iter().map(|word| format!("{word}://")).collect();
            words.join(", ")
        };
        let scheme = self
            .endpoint
            .split_once("://")
            .map_or("", |(scheme, _)| scheme);
        if !NODE_SCHEMES.contains(&scheme) {
            return Err(format!(
                "node endpoint must begin with one of {}",
                named(&NODE_SCHEMES)
            ));
        }
        if self.through.is_some() && !CARRIED_SCHEMES.contains(&scheme) {
            return Err(format!(
                "node endpoint must begin with one of {} when `through` names a Theater: a node carries a link to no other",
                named(&CARRIED_SCHEMES)
            ));
        }
        if self.endpoint.contains('@')
            || self
                .endpoint
                .chars()
                .any(|c| c.is_whitespace() || c.is_control())
        {
            return Err(
                "node endpoint must hold no space, user or password: the two nodes' keys prove the link"
                    .to_owned(),
            );
        }
        if !is_sha256_pin(&self.server) {
            return Err("node server must be \"sha256:\" and 64 hex digits".to_owned());
        }
        Ok(())
    }
}

/// The host an endpoint of a node names: `tcp://HOST:PORT`, `ws://`, `wss://` and the like. A pipe
/// or a serial line names none.
pub(crate) fn endpoint_host(endpoint: &str) -> Option<&str> {
    let (scheme, rest) = endpoint.split_once("://")?;
    if matches!(scheme, "pipe" | "serial" | "stdio") {
        return None;
    }
    let authority = rest.split(['/', '?']).next()?;
    let host = match authority.strip_prefix('[') {
        Some(inner) => inner.split(']').next()?,
        None => authority
            .rsplit_once(':')
            .map_or(authority, |(host, _)| host),
    };
    (!host.is_empty()).then_some(host)
}

impl TheaterAccess {
    /// Whether the way in is a Bohio node: another Station's, or one that is no Station's.
    #[must_use]
    pub fn is_node(&self) -> bool {
        matches!(self, Self::Station(_) | Self::Node(_))
    }

    /// The transport provider that reaches the Theater and its settings. An
    /// ephemeral template has none: the Theaters made from it do.
    pub fn transport(&self) -> Result<(String, ChosenSettings), TheaterError> {
        match self {
            Self::Local => Ok(("native".to_owned(), ChosenSettings::new())),
            Self::Ssh(ssh) => Ok(("ssh".to_owned(), ssh.provider_settings())),
            Self::Transport(access) => Ok((access.provider.clone(), access.config.clone())),
            Self::Ephemeral(_) => Err(TheaterError(
                "an ephemeral Theater is made per Mission; reach the Theater made from it"
                    .to_owned(),
            )),
            Self::Station(_) => Err(TheaterError(
                "a Station's host is reached through its node, which the Station finds in the Registry"
                    .to_owned(),
            )),
            Self::Node(_) => Err(TheaterError(
                "a node's machine is reached over a link to that node, not by a transport provider"
                    .to_owned(),
            )),
            Self::Sources(_) => Err(TheaterError(
                "a Theater's sources are reached through the node a Station makes for it, not by a transport provider"
                    .to_owned(),
            )),
        }
    }
}

/// Theaters an ephemeral template keeps after their Mission failed, unless it says otherwise.
pub const DEFAULT_KEEP_FAILED: usize = 3;
/// Hours a kept Theater stays, unless its template says otherwise.
pub const DEFAULT_KEEP_FAILED_HOURS: u64 = 24;

/// A template for Theaters made fresh for each Mission by a Theater provider:
/// `access = { ephemeral = { provider = "container", config = { … } } }`.
///
/// A Theater made from it is destroyed once its Mission is done or abandoned. One whose
/// Mission failed is kept for inspection, at most `keep_failed` of them and for at most
/// `keep_failed_hours`, the oldest going first.
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct EphemeralAccess {
    /// The Theater provider ID.
    pub provider: String,
    /// The provider's settings; the provider validates them and refuses unknown keys.
    #[serde(default)]
    pub config: ChosenSettings,
    /// How many failed Missions' Theaters to keep; [`DEFAULT_KEEP_FAILED`] when absent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub keep_failed: Option<usize>,
    /// How long a kept Theater stays, in hours; [`DEFAULT_KEEP_FAILED_HOURS`] when absent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub keep_failed_hours: Option<u64>,
}

impl EphemeralAccess {
    /// A template for `provider` with no settings and the default bounds.
    pub fn new(provider: impl Into<String>) -> Self {
        Self {
            provider: provider.into(),
            config: ChosenSettings::new(),
            keep_failed: None,
            keep_failed_hours: None,
        }
    }

    /// Sets one provider setting.
    #[must_use]
    pub fn setting(mut self, key: impl Into<String>, value: impl Into<guatiao::Value>) -> Self {
        let key: String = key.into();
        self.config.insert(&key, value);
        self
    }

    /// Keeps at most `count` failed Missions' Theaters, each for at most `hours`.
    #[must_use]
    pub fn keeping_failed(mut self, count: usize, hours: u64) -> Self {
        self.keep_failed = Some(count);
        self.keep_failed_hours = Some(hours);
        self
    }

    /// The provider's settings.
    pub fn settings(&self) -> &ChosenSettings {
        &self.config
    }
}

/// A transport provider other than `local` and `ssh`, with its settings.
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TransportAccess {
    /// The transport provider ID.
    pub provider: String,
    /// The provider's settings; the provider validates them and refuses unknown keys.
    #[serde(default)]
    pub config: ChosenSettings,
}

impl TransportAccess {
    /// Settings for `provider` with no configuration.
    pub fn new(provider: impl Into<String>) -> Self {
        Self {
            provider: provider.into(),
            config: ChosenSettings::new(),
        }
    }

    /// Sets one provider setting.
    #[must_use]
    pub fn setting(mut self, key: impl Into<String>, value: impl Into<guatiao::Value>) -> Self {
        let key: String = key.into();
        self.config.insert(&key, value);
        self
    }
}

/// SSH connection settings for a Theater.
///
/// The private key stays in a file on the Station: only its path is configured, never the
/// key or a passphrase.
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SshAccess {
    /// Host name or address.
    pub host: String,
    /// Remote user; the Station's own user name when absent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub user: Option<String>,
    /// Remote port; 22 when absent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub port: Option<u16>,
    /// Path of the private key file; `~/.ssh/id_ed25519`, `id_rsa` or `id_ecdsa` when
    /// absent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub identity: Option<String>,
    /// The host's key as `sha256:HEX`, the SHA-256 of its public key blob. A connection
    /// whose key differs is refused.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub host_key: Option<String>,
    /// Accept the host's key at first contact when none is pinned. Whoever answers
    /// first is taken as the host; the key seen is published so it can be pinned afterwards.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub trust_on_first_use: bool,
    /// Seconds to wait for the connection and login; 15 when absent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub connect_timeout_secs: Option<u64>,
    /// Milliseconds output and the end of the channel are awaited after a command has exited;
    /// 1000 when absent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub exit_grace_ms: Option<u64>,
    /// Seconds between keepalive probes of an idle connection, `0` for none; 30 when absent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub keepalive_secs: Option<u64>,
    /// Unanswered keepalive probes before the connection is dropped; 3 when absent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub keepalive_max: Option<usize>,
}

impl SshAccess {
    /// Settings for `host` with every other option at its default.
    pub fn new(host: impl Into<String>) -> Self {
        Self {
            host: host.into(),
            user: None,
            port: None,
            identity: None,
            host_key: None,
            trust_on_first_use: false,
            connect_timeout_secs: None,
            exit_grace_ms: None,
            keepalive_secs: None,
            keepalive_max: None,
        }
    }

    /// Sets the remote user.
    #[must_use]
    pub fn user(mut self, user: impl Into<String>) -> Self {
        self.user = Some(user.into());
        self
    }

    /// Sets the remote port.
    #[must_use]
    pub fn port(mut self, port: u16) -> Self {
        self.port = Some(port);
        self
    }

    /// Sets the private key file.
    #[must_use]
    pub fn identity(mut self, identity: impl Into<String>) -> Self {
        self.identity = Some(identity.into());
        self
    }

    /// Pins the host key (`sha256:HEX`).
    #[must_use]
    pub fn host_key(mut self, host_key: impl Into<String>) -> Self {
        self.host_key = Some(host_key.into());
        self
    }

    /// Accepts the host's key at first contact when none is pinned.
    #[must_use]
    pub fn trusting_on_first_use(mut self) -> Self {
        self.trust_on_first_use = true;
        self
    }

    /// Sets how long to wait for the connection and login.
    #[must_use]
    pub fn connect_timeout_secs(mut self, secs: u64) -> Self {
        self.connect_timeout_secs = Some(secs);
        self
    }

    /// The settings of the `ssh` provider that carry this access: its own keys, spelled as the provider spells them.
    /// Trust on first contact is the provider's `tofu` check, and a pinned key wins over it.
    pub fn provider_settings(&self) -> ChosenSettings {
        let mut settings = ChosenSettings::new();
        settings.insert("host", self.host.clone());
        if let Some(user) = &self.user {
            settings.insert("user", user.clone());
        }
        if let Some(port) = self.port {
            settings.insert("port", port);
        }
        if let Some(identity) = &self.identity {
            settings.insert("identity", identity.clone());
        }
        if let Some(key) = &self.host_key {
            settings.insert("host_key", key.clone());
        } else if self.trust_on_first_use {
            settings.insert("host_key_check", "tofu");
        }
        if let Some(secs) = self.connect_timeout_secs {
            settings.insert("connect_timeout", secs);
        }
        if let Some(millis) = self.exit_grace_ms {
            settings.insert("exit_grace", format!("{millis}ms"));
        }
        if let Some(secs) = self.keepalive_secs {
            settings.insert("keepalive", secs);
        }
        if let Some(max) = self.keepalive_max {
            settings.insert("keepalive_max", max);
        }
        settings
    }
}

/// Where a Theater lets the agent harness run.
#[non_exhaustive]
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
#[derive(guatiao::ToValue, guatiao::FromValue, guatiao::Schema)]
#[map(rename_all = "kebab-case")]
pub enum AgentMode {
    /// Field mode when the Theater can host the harness, remote-hands mode otherwise.
    #[default]
    Auto,
    /// The harness runs on the Theater; the Theater is refused when it cannot host it.
    Local,
    /// The harness runs on the Station and acts on the Theater through its transport.
    RemoteHands,
}

/// Whether a Run on a Theater must reach its Cable endpoint.
#[non_exhaustive]
#[derive(
    Debug,
    Clone,
    Copy,
    Default,
    PartialEq,
    Eq,
    Serialize,
    Deserialize,
    guatiao::ToValue,
    guatiao::FromValue,
    guatiao::Schema,
    coqui_builder::Describe,
)]
#[serde(rename_all = "kebab-case")]
#[map(rename_all = "kebab-case")]
pub enum CableReach {
    /// A way to the endpoint is part of what the Theater must offer: field mode without one
    /// is ruled out, with the reason.
    #[default]
    Required,
    /// A Run that has no way to its endpoint starts without one.
    Optional,
}

impl CableReach {
    fn is_required(&self) -> bool {
        *self == Self::Required
    }
}

/// Whether a Station accepts a runner built from something other than its own build, when both
/// speak the same wire.
#[non_exhaustive]
#[derive(
    Debug,
    Clone,
    Copy,
    Default,
    PartialEq,
    Eq,
    Serialize,
    Deserialize,
    guatiao::ToValue,
    guatiao::FromValue,
    guatiao::Schema,
    coqui_builder::Describe,
)]
#[serde(rename_all = "kebab-case")]
#[map(rename_all = "kebab-case")]
pub enum RunnerBuildMatch {
    /// The runner should be this Station's own build: a different one is reported against the
    /// policy in force, which may refuse it.
    #[default]
    Same,
    /// Any build that speaks the wire is accepted, and none is reported.
    Any,
}

impl RunnerBuildMatch {
    fn is_same(&self) -> bool {
        *self == Self::Same
    }
}

/// How a Theater reaches the provider's API.
#[non_exhaustive]
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Egress {
    /// Straight to the internet.
    #[default]
    Direct,
    /// Through an HTTP proxy at this URL.
    Proxy(String),
    /// Through a CONNECT proxy the Station provides over the transport's `forward`.
    Station,
    /// Not at all: no internet, so the harness cannot run there.
    #[serde(rename = "none")]
    Isolated,
}

impl Egress {
    /// The URL-free kind, safe to publish.
    pub fn kind(&self) -> EgressKind {
        match self {
            Self::Direct => EgressKind::Direct,
            Self::Proxy(_) => EgressKind::Proxy,
            Self::Station => EgressKind::Station,
            Self::Isolated => EgressKind::Isolated,
        }
    }
}

/// An [`Egress`] without its URL, as a Station publishes it.
#[non_exhaustive]
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[derive(guatiao::ToValue, guatiao::FromValue, guatiao::Schema)]
#[map(rename_all = "snake_case")]
pub enum EgressKind {
    /// Straight to the internet.
    #[default]
    Direct,
    /// Through an HTTP proxy.
    Proxy,
    /// Through a Station-provided proxy.
    Station,
    /// Not at all.
    #[serde(rename = "none")]
    #[map(rename = "none")]
    Isolated,
}

/// A runner on a Theater: the `ai6` binary in its runner mode supervises the harness there and
/// spools its events, so a Run outlives the Station that started it and a Station that
/// comes back (or another one) re-attaches and replays what it missed.
///
/// `runner = {}` uses every default.
#[non_exhaustive]
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RunnerSettings {
    /// The `ai6` command on the Theater: `ai6` on its `PATH`, or the Station's own binary on
    /// the Station's own host, when absent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub command: Option<String>,
    /// The runner's state directory on the Theater; the runner's own default when absent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub state_dir: Option<String>,
    /// Directories or library files on the Theater that the runner loads providers from.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub plugin_paths: Vec<String>,
    /// The terminal provider the runner uses; when absent, an available one that suits the
    /// handler (`pipe` for a JSON harness, else `pty`, preferred).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub terminal: Option<String>,
    /// How long, in milliseconds, a Station waits to connect to the runner (and, through a
    /// transport, for `ai6 runner connect` to be ready); 30000 when absent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub connect_timeout_ms: Option<u64>,
    /// How long the runner may take to answer `initialize`; 20000 when absent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub initialize_timeout_ms: Option<u64>,
    /// How long the runner may take to answer any other request; 30000 when absent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub request_timeout_ms: Option<u64>,
}

impl RunnerSettings {
    /// Sets the `ai6` command on the Theater.
    #[must_use]
    pub fn command(mut self, command: impl Into<String>) -> Self {
        self.command = Some(command.into());
        self
    }

    /// Sets the runner's state directory.
    #[must_use]
    pub fn state_dir(mut self, state_dir: impl Into<String>) -> Self {
        self.state_dir = Some(state_dir.into());
        self
    }

    /// Adds a directory or library file the runner loads providers from.
    #[must_use]
    pub fn plugin_path(mut self, path: impl Into<String>) -> Self {
        self.plugin_paths.push(path.into());
        self
    }

    /// Pins the terminal provider the runner uses.
    #[must_use]
    pub fn terminal(mut self, terminal: impl Into<String>) -> Self {
        self.terminal = Some(terminal.into());
        self
    }
}

/// A host or sandbox where a Run's harness can run.
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Theater {
    /// Theater identifier, unique within one Station's configuration.
    pub id: String,
    /// How the Station reaches it.
    pub access: TheaterAccess,
    /// Labels an Operation's `station_labels` may match, overlaid on the Station's own.
    #[serde(default)]
    pub labels: BTreeMap<String, String>,
    /// Where the harness may run.
    #[serde(default)]
    pub agents: AgentMode,
    /// How the Theater reaches the provider's API.
    #[serde(default)]
    pub egress: Egress,
    /// Harnesses (AgentHandler provider IDs) installed on the Theater.
    #[serde(default)]
    pub harnesses: Vec<String>,
    /// The directory a remote-hands Mission works in when its Operation names no path on
    /// this Theater; the transport's own default when absent.
    #[serde(default)]
    pub workdir: Option<String>,
    /// The runner that supervises harnesses on the Theater; without one, the Station
    /// supervises them itself.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub runner: Option<RunnerSettings>,
    /// What the Theater must have before Runs run there; nothing is checked when absent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub requires: Option<Requirements>,
    /// How `ai6 theater provision` installs what the Theater lacks.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub provision: Option<ProvisionSpec>,
    /// Whether a Run here must reach its Cable endpoint.
    #[serde(default, skip_serializing_if = "CableReach::is_required")]
    pub cables: CableReach,
    /// Whether a runner built from something other than this Station's own build is accepted
    /// when it speaks the same wire; a different wire is always refused.
    #[serde(default, skip_serializing_if = "RunnerBuildMatch::is_same")]
    pub runner_build: RunnerBuildMatch,
}

impl Theater {
    /// A Theater with no labels and every other setting at its default.
    pub fn new(id: impl Into<String>, access: TheaterAccess) -> Self {
        Self {
            id: id.into(),
            access,
            labels: BTreeMap::new(),
            agents: AgentMode::default(),
            egress: Egress::default(),
            harnesses: Vec::new(),
            workdir: None,
            runner: None,
            requires: None,
            provision: None,
            cables: CableReach::default(),
            runner_build: RunnerBuildMatch::default(),
        }
    }

    /// Declares what the Theater must have before Runs run there.
    #[must_use]
    pub fn requirements(mut self, requires: Requirements) -> Self {
        self.requires = Some(requires);
        self
    }

    /// Declares how to install what the Theater lacks.
    #[must_use]
    pub fn provision(mut self, provision: ProvisionSpec) -> Self {
        self.provision = Some(provision);
        self
    }

    /// Has a runner supervise the harnesses on the Theater.
    #[must_use]
    pub fn runner(mut self, runner: RunnerSettings) -> Self {
        self.runner = Some(runner);
        self
    }

    /// Adds or replaces a label.
    #[must_use]
    pub fn label(mut self, key: impl Into<String>, value: impl Into<String>) -> Self {
        self.labels.insert(key.into(), value.into());
        self
    }

    /// Sets where the harness may run.
    #[must_use]
    pub fn agents(mut self, agents: AgentMode) -> Self {
        self.agents = agents;
        self
    }

    /// Sets how the Theater reaches the provider's API.
    #[must_use]
    pub fn egress(mut self, egress: Egress) -> Self {
        self.egress = egress;
        self
    }

    /// Declares a harness installed on the Theater.
    #[must_use]
    pub fn harness(mut self, harness: impl Into<String>) -> Self {
        self.harnesses.push(harness.into());
        self
    }

    /// Sets the directory a remote-hands Mission works in.
    #[must_use]
    pub fn workdir(mut self, workdir: impl Into<String>) -> Self {
        self.workdir = Some(workdir.into());
        self
    }

    /// Sets whether a Run here must reach its Cable endpoint.
    #[must_use]
    pub fn cables(mut self, cables: CableReach) -> Self {
        self.cables = cables;
        self
    }

    /// Sets whether a runner of another build than the Station's own is accepted.
    #[must_use]
    pub fn runner_build(mut self, runner_build: RunnerBuildMatch) -> Self {
        self.runner_build = runner_build;
        self
    }

    /// The non-secret description a Station publishes at check-in. The transport's
    /// capabilities are not known here; the Station adds them.
    pub fn summary(&self) -> TheaterSummary {
        let (access, host, provider) = match &self.access {
            TheaterAccess::Local => (TheaterKind::Local, None, None),
            TheaterAccess::Ssh(ssh) => (TheaterKind::Ssh, Some(ssh.host.clone()), None),
            TheaterAccess::Transport(transport) => (
                TheaterKind::Transport,
                None,
                Some(transport.provider.clone()),
            ),
            TheaterAccess::Ephemeral(template) => (
                TheaterKind::Ephemeral,
                None,
                Some(template.provider.clone()),
            ),
            TheaterAccess::Station(station) => (
                TheaterKind::Station,
                Some(station.clone()),
                Some("bohio".to_owned()),
            ),
            // Published as a transport: a kind of its own would hide this Station's whole
            // check-in from an earlier version, which leaves out a record it cannot read.
            TheaterAccess::Node(node) => (
                TheaterKind::Transport,
                endpoint_host(&node.endpoint).map(str::to_owned),
                Some("bohio".to_owned()),
            ),
            // As a node's machine; no host, since AI6 does not know which setting of a provider names one.
            TheaterAccess::Sources(_) => (TheaterKind::Transport, None, Some("bohio".to_owned())),
        };
        TheaterSummary {
            id: self.id.clone(),
            access,
            host,
            provider,
            labels: self.labels.clone(),
            capabilities: None,
            agents: self.agents,
            egress: self.egress.kind(),
            harnesses: self.harnesses.clone(),
            workdir: self.workdir.clone(),
            runner: self.runner.is_some(),
            unavailable: None,
            notices: Vec::new(),
            requires: self.requires.clone(),
            report: None,
            made_for: None,
            resources: None,
            runs: 0,
            cables: self.cables,
        }
    }

    fn validate(&self) -> Result<(), TheaterError> {
        let id = &self.id;
        if id.is_empty()
            || id.len() > 128
            || !id
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'_' | b'-'))
        {
            return Err(TheaterError(format!(
                "Theater ID {id:?} must use 1 to 128 letters, digits, '.', '_' or '-'"
            )));
        }
        // A leading '-' would be read by a command-line client as an option.
        let word = |value: &str| {
            !value.is_empty()
                && !value.starts_with('-')
                && !value.chars().any(|c| c.is_whitespace() || c.is_control())
        };
        match &self.access {
            TheaterAccess::Local => {}
            TheaterAccess::Ssh(ssh) => {
                if !word(&ssh.host) {
                    return Err(TheaterError(format!(
                        "Theater {id:?}: ssh host must be a non-empty word not starting with '-'"
                    )));
                }
                if ssh.user.as_deref().is_some_and(|user| !word(user)) {
                    return Err(TheaterError(format!(
                        "Theater {id:?}: ssh user must be a non-empty word not starting with '-'"
                    )));
                }
                if ssh.port == Some(0) {
                    return Err(TheaterError(format!(
                        "Theater {id:?}: ssh port must be 1 through 65535"
                    )));
                }
                if ssh.identity.as_deref().is_some_and(str::is_empty) {
                    return Err(TheaterError(format!(
                        "Theater {id:?}: ssh identity must not be empty"
                    )));
                }
                if ssh.connect_timeout_secs == Some(0) {
                    return Err(TheaterError(format!(
                        "Theater {id:?}: ssh connect_timeout_secs must be at least 1"
                    )));
                }
                if let Some(pin) = &ssh.host_key
                    && !is_sha256_pin(pin)
                {
                    return Err(TheaterError(format!(
                        "Theater {id:?}: ssh host_key must be \"sha256:\" and 64 hex digits"
                    )));
                }
            }
            TheaterAccess::Transport(transport) => {
                if !word(&transport.provider) {
                    return Err(TheaterError(format!(
                        "Theater {id:?}: transport provider must be a non-empty word not starting with '-'"
                    )));
                }
                // The one transport whose settings type this crate links: its settings are read
                // here, so a wrong one is refused with the member named, not when a Run needs it.
                #[cfg(feature = "host-providers")]
                if transport.provider == "ssh" {
                    transport
                        .config
                        .read::<bohio_ssh::SshSettings>()
                        .map_err(|error| {
                            TheaterError(format!("Theater {id:?}: ssh transport settings: {error}"))
                        })?;
                }
            }
            TheaterAccess::Node(node) => {
                node.check()
                    .map_err(|why| TheaterError(format!("Theater {id:?}: {why}")))?;
                if node.through.as_ref() == Some(id) {
                    return Err(TheaterError(format!(
                        "Theater {id:?}: a Theater is not reached through itself"
                    )));
                }
            }
            TheaterAccess::Sources(sources) => {
                sources
                    .check()
                    .map_err(|why| TheaterError(format!("Theater {id:?}: {why}")))?;
                if id == LOCAL_THEATER {
                    return Err(TheaterError(
                        "the Theater `local` is the Station's own host and has no sources"
                            .to_owned(),
                    ));
                }
            }
            TheaterAccess::Station(station) => {
                if crate::directorates::registry::store::validate_station_id(station).is_err() {
                    return Err(TheaterError(format!(
                        "Theater {id:?}: station {station:?} is not a Station ID"
                    )));
                }
            }
            TheaterAccess::Ephemeral(template) => {
                if !word(&template.provider) {
                    return Err(TheaterError(format!(
                        "Theater {id:?}: ephemeral provider must be a non-empty word not starting with '-'"
                    )));
                }
                if id == LOCAL_THEATER {
                    return Err(TheaterError(
                        "the Theater `local` is the Station's own host and cannot be ephemeral"
                            .to_owned(),
                    ));
                }
            }
        }
        if self.harnesses.iter().any(|harness| !word(harness)) {
            return Err(TheaterError(format!(
                "Theater {id:?}: harnesses must be non-empty words"
            )));
        }
        match &self.egress {
            Egress::Proxy(url) if !word(url) => {
                return Err(TheaterError(format!(
                    "Theater {id:?}: egress proxy must be a URL"
                )));
            }
            _ => {}
        }
        if self.workdir.as_deref().is_some_and(str::is_empty) {
            return Err(TheaterError(format!(
                "Theater {id:?}: workdir must not be empty"
            )));
        }
        if let Some(runner) = &self.runner {
            let text = |value: &str| !value.is_empty() && !value.chars().any(char::is_control);
            if runner
                .command
                .as_deref()
                .is_some_and(|command| !text(command))
            {
                return Err(TheaterError(format!(
                    "Theater {id:?}: runner command must be non-empty text"
                )));
            }
            if runner.state_dir.as_deref().is_some_and(|dir| !text(dir))
                || runner.plugin_paths.iter().any(|path| !text(path))
            {
                return Err(TheaterError(format!(
                    "Theater {id:?}: runner paths must be non-empty text"
                )));
            }
            if runner
                .terminal
                .as_deref()
                .is_some_and(|terminal| !word(terminal))
            {
                return Err(TheaterError(format!(
                    "Theater {id:?}: runner terminal must be a provider ID"
                )));
            }
        }
        if let Some(requires) = &self.requires {
            requires
                .validate()
                .map_err(|error| TheaterError(format!("Theater {id:?}: {error}")))?;
        }
        if let Some(provision) = &self.provision {
            provision
                .validate()
                .map_err(|error| TheaterError(format!("Theater {id:?}: {error}")))?;
        }
        Ok(())
    }
}

/// Whether `pin` is `sha256:` followed by 64 hexadecimal digits.
pub fn is_sha256_pin(pin: &str) -> bool {
    pin.strip_prefix("sha256:")
        .is_some_and(|hex| hex.len() == 64 && hex.bytes().all(|byte| byte.is_ascii_hexdigit()))
}

/// The transport of a published Theater.
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[derive(guatiao::ToValue, guatiao::FromValue, guatiao::Schema)]
#[map(rename_all = "snake_case")]
pub enum TheaterKind {
    /// The Station's own host.
    Local,
    /// A host reached over SSH.
    Ssh,
    /// A host reached by another transport provider; see [`TheaterSummary::provider`].
    Transport,
    /// A template whose Theaters a Theater provider makes per Mission; see
    /// [`TheaterSummary::provider`].
    Ephemeral,
    /// Another Station's host, reached through its Bohio node; [`TheaterSummary::host`] is the
    /// Station.
    Station,
}

/// What a Station tells the Registry about one Theater it reaches: no user, port, key path,
/// proxy URL or transport settings.
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TheaterSummary {
    /// Theater identifier.
    pub id: String,
    /// How the Station reaches it.
    pub access: TheaterKind,
    /// SSH host, for an `ssh` Theater.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub host: Option<String>,
    /// The transport provider ID, for a `transport` Theater.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub provider: Option<String>,
    /// Theater labels.
    pub labels: BTreeMap<String, String>,
    /// What the transport can do; absent when the Station could not learn it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub capabilities: Option<Capabilities>,
    /// Where the harness may run.
    pub agents: AgentMode,
    /// How the Theater reaches the provider's API.
    pub egress: EgressKind,
    /// Harnesses installed on the Theater.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub harnesses: Vec<String>,
    /// The directory a remote-hands Mission works in when its Operation names no path.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub workdir: Option<String>,
    /// A runner supervises harnesses on the Theater, so its Runs outlive the Station.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub runner: bool,
    /// Why the Station cannot reach the Theater now: no transport provider, or the last
    /// contact failed. Absent when it can.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub unavailable: Option<String>,
    /// Settings the Station reports against their defaults, and credentials found on the Theater
    /// outside AI6's leases.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub notices: Vec<crate::station::settings_status::SettingsNotice>,
    /// What the Theater must have before Runs run there.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub requires: Option<Requirements>,
    /// What the Station's last probe of the Theater found; absent until one finishes.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub report: Option<ProbeReport>,
    /// The Mission an ephemeral Theater was made for; placement never chooses it for another.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub made_for: Option<String>,
    /// The Theater's CPUs, load and memory as last sampled: the Station's own for its host,
    /// else the Station's probe of it. Absent until a sample succeeds.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub resources: Option<crate::directorates::m::placement::Resources>,
    /// Runs the Station is running on the Theater.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub runs: usize,
    /// Whether a Run here must reach its Cable endpoint.
    #[serde(default, skip_serializing_if = "CableReach::is_required")]
    pub cables: CableReach,
}

fn is_zero(count: &usize) -> bool {
    *count == 0
}

impl TheaterSummary {
    /// The implicit `local` Theater, which carries no labels of its own.
    pub fn local() -> Self {
        Theater::new(LOCAL_THEATER, TheaterAccess::Local).summary()
    }
}

/// The Theaters a Station declares. Its own host is always reachable as `local` as well.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Theaters {
    declared: BTreeMap<String, Theater>,
}

/// A Theater record could not be read or is invalid.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TheaterError(String);

impl std::fmt::Display for TheaterError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for TheaterError {}

impl Theaters {
    /// The Theaters of a TOML document's `[theater.<id>]` tables, read as a configuration
    /// provider reads them.
    #[cfg(test)]
    pub(crate) fn parse(text: &str) -> Result<Self, TheaterError> {
        let document =
            crate::bootstrap::format::parse_as(crate::bootstrap::format::Format::Toml, text)
                .map_err(|e| TheaterError(e.to_string()))?;
        Self::from_value(&document)
    }

    /// The Theaters of `theater` records, each the keys of a `[theater.<id>]` table, as a
    /// configuration provider holds them.
    ///
    /// # Errors
    ///
    /// A record that is no Theater.
    pub fn from_records(
        records: impl IntoIterator<Item = (String, crate::directorates::m::config::StoredRecord)>,
    ) -> Result<Self, TheaterError> {
        let mut theater = guatiao::Map::new();
        for (key, definition) in records {
            theater.set(&key, definition.value().clone());
        }
        let mut document = guatiao::Map::new();
        document.set("theater", theater);
        Self::from_value(&document.into())
    }

    /// The Station whose host the `[theater.<id>]` record `value` reaches
    /// (`access = { station = "<id>" }`); none for any other access, or a record that is not a
    /// Theater.
    #[must_use]
    pub fn host_station_of(id: &str, value: &guatiao::Value) -> Option<String> {
        match Self::from_record_value(id, value).ok()?.access {
            TheaterAccess::Station(station) => Some(station),
            _ => None,
        }
    }

    /// Reads one `[theater.<id>]` record `value` for policy evaluation.
    pub(crate) fn from_record_value(
        id: &str,
        value: &guatiao::Value,
    ) -> Result<Theater, TheaterError> {
        let mut theater = guatiao::Map::new();
        theater.set(id, value.clone());
        let mut document = guatiao::Map::new();
        document.set("theater", theater);
        let mut theaters = Self::from_value(&document.into())?;
        theaters
            .declared
            .remove(id)
            .ok_or_else(|| TheaterError(format!("Theater {id:?}: missing record")))
    }

    /// The Theaters of a document read into guatiao's value, whatever format it came in: the one
    /// reader of a Theater record.
    fn from_value(document: &guatiao::Value) -> Result<Self, TheaterError> {
        #[derive(Deserialize)]
        #[serde(deny_unknown_fields)]
        struct Document {
            #[serde(default)]
            theater: BTreeMap<String, Definition>,
        }
        #[derive(Deserialize)]
        #[serde(deny_unknown_fields)]
        struct Definition {
            access: TheaterAccess,
            #[serde(default)]
            labels: BTreeMap<String, String>,
            #[serde(default)]
            agents: AgentMode,
            #[serde(default)]
            egress: Egress,
            #[serde(default)]
            harnesses: Vec<String>,
            #[serde(default)]
            workdir: Option<String>,
            #[serde(default)]
            runner: Option<RunnerSettings>,
            #[serde(default)]
            requires: Option<Requirements>,
            #[serde(default)]
            provision: Option<ProvisionSpec>,
            #[serde(default)]
            cables: CableReach,
            #[serde(default)]
            runner_build: RunnerBuildMatch,
        }
        let document: Document =
            guatiao_serde::adapt::from_value(document).map_err(|e| TheaterError(e.to_string()))?;
        let mut theaters = Self::default();
        for (id, definition) in document.theater {
            let mut access = definition.access;
            let settings = match &mut access {
                TheaterAccess::Transport(transport) => Some(&mut transport.config),
                TheaterAccess::Sources(SourcesAccess(tables)) => Some(tables),
                _ => None,
            };
            if let Some(settings) = settings {
                settings.held_by(crate::directorates::m::config::ConfigRecord::Theater, &id);
            }
            theaters.insert(Theater {
                id,
                access,
                labels: definition.labels,
                agents: definition.agents,
                egress: definition.egress,
                harnesses: definition.harnesses,
                workdir: definition.workdir,
                runner: definition.runner,
                requires: definition.requires,
                provision: definition.provision,
                cables: definition.cables,
                runner_build: definition.runner_build,
            })?;
        }
        Ok(theaters)
    }

    /// Declares a Theater, replacing one with the same ID.
    pub fn insert(&mut self, theater: Theater) -> Result<(), TheaterError> {
        theater.validate()?;
        self.declared.insert(theater.id.clone(), theater);
        Ok(())
    }

    /// Declares every Theater of `other`, which wins on a shared ID.
    pub fn merge(&mut self, other: Theaters) {
        self.declared.extend(other.declared);
    }

    /// Every Theater the Station reaches: those declared, plus the implicit `local` unless
    /// it was declared.
    pub fn reachable(&self) -> Vec<Theater> {
        let mut theaters = self.declared.clone();
        theaters
            .entry(LOCAL_THEATER.to_owned())
            .or_insert_with(|| Theater::new(LOCAL_THEATER, TheaterAccess::Local));
        theaters.into_values().collect()
    }

    /// One reachable Theater by ID.
    pub fn find(&self, id: &str) -> Option<Theater> {
        self.reachable()
            .into_iter()
            .find(|theater| theater.id == id)
    }

    /// The Theaters whose nodes carry the link to `theater`, the nearest to it first; none when
    /// the Station dials it itself.
    ///
    /// # Errors
    ///
    /// One of them is not declared, is not reached through a node, or is `theater` or one named
    /// before it.
    pub fn carriers(&self, theater: &Theater) -> Result<Vec<Theater>, TheaterError> {
        let mut carriers: Vec<Theater> = Vec::new();
        let mut at = theater.clone();
        while let TheaterAccess::Node(NodeAccess {
            through: Some(next),
            ..
        }) = &at.access
        {
            let refused = |why: &str| {
                TheaterError(format!(
                    "Theater {:?} is reached through Theater {next:?}, which {why}",
                    at.id
                ))
            };
            if *next == theater.id || carriers.iter().any(|carrier| carrier.id == *next) {
                return Err(refused("is reached through it"));
            }
            let carrier = self
                .find(next)
                .ok_or_else(|| refused("this Station's configuration does not declare"))?;
            if !carrier.access.is_node() {
                return Err(refused(
                    "has no node to carry a link: its access must be `station` or `node`",
                ));
            }
            carriers.push(carrier.clone());
            at = carrier;
        }
        Ok(carriers)
    }

    /// The reachable Theaters as published at check-in, without transport capabilities.
    pub fn summaries(&self) -> Vec<TheaterSummary> {
        self.reachable().iter().map(Theater::summary).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn local_is_implicit_and_declarable() {
        let theaters = Theaters::default();
        assert_eq!(theaters.summaries(), vec![TheaterSummary::local()]);

        let theaters =
            Theaters::parse("[theater.local]\naccess = \"local\"\nlabels = { zone = \"a\" }\n")
                .unwrap();
        let all = theaters.summaries();
        assert_eq!(all.len(), 1);
        assert_eq!(all[0].labels["zone"], "a");
    }

    #[test]
    fn parses_ssh_theaters_and_publishes_only_the_host() {
        let theaters = Theaters::parse(
            "[theater.box]\naccess = { ssh = { host = \"b.example\", user = \"ci\", port = 2222, identity = \"~/.ssh/k\" } }\nlabels = { os = \"linux\" }\n",
        )
        .unwrap();
        let remote = theaters.find("box").unwrap();
        let TheaterAccess::Ssh(ssh) = &remote.access else {
            panic!("expected ssh access");
        };
        assert_eq!(ssh.user.as_deref(), Some("ci"));
        assert_eq!(ssh.port, Some(2222));
        assert_eq!(
            serde_json::to_value(remote.summary()).unwrap(),
            serde_json::json!({
                "id": "box", "access": "ssh", "host": "b.example", "labels": {"os": "linux"},
                "agents": "auto", "egress": "direct"
            })
        );
        assert_eq!(theaters.summaries().len(), 2);
    }

    #[test]
    fn declared_facts_default_and_are_published_without_secrets() {
        let theaters = Theaters::parse(
            r#"
[theater.phone]
access = { transport = { provider = "adb", config = { serial = "emulator-5554" } } }
agents = "remote-hands"
workdir = "/sdcard/work"

[theater.lab]
access = { ssh = { host = "lab.example" } }
egress = { proxy = "http://user:secret@proxy.example:3128" }
harnesses = ["claude", "codex"]
"#,
        )
        .unwrap();
        let phone = theaters.find("phone").unwrap();
        assert_eq!(phone.agents, AgentMode::RemoteHands);
        assert_eq!(phone.egress, Egress::Direct);
        assert_eq!(phone.workdir.as_deref(), Some("/sdcard/work"));
        assert_eq!(
            transport_json(&phone.access),
            serde_json::json!({"provider": "adb", "settings": {"serial": "emulator-5554"}})
        );
        let lab = theaters.find("lab").unwrap();
        assert_eq!(lab.harnesses, ["claude", "codex"]);
        let published = serde_json::to_string(&lab.summary()).unwrap();
        assert!(published.contains(r#""egress":"proxy""#));
        assert!(!published.contains("secret"));
        assert!(
            serde_json::to_string(&phone.summary())
                .unwrap()
                .contains(r#""provider":"adb""#)
        );
    }

    #[test]
    fn a_runner_is_declared_with_defaults_and_published_as_a_fact() {
        let theaters = Theaters::parse(
            r#"
[theater.local]
access = "local"
runner = {}

[theater.box]
access = { ssh = { host = "b.example" } }
runner = { command = "/opt/ai6/bin/ai6", state_dir = "/var/lib/ai6/runner", plugin_paths = ["/opt/ai6/lib"], terminal = "pty" }
"#,
        )
        .unwrap();
        let local = theaters.find("local").unwrap();
        assert_eq!(local.runner, Some(RunnerSettings::default()));
        let remote = theaters.find("box").unwrap();
        let runner = remote.runner.clone().unwrap();
        assert_eq!(runner.command.as_deref(), Some("/opt/ai6/bin/ai6"));
        assert_eq!(runner.plugin_paths, ["/opt/ai6/lib"]);
        let published = serde_json::to_value(remote.summary()).unwrap();
        assert_eq!(published["runner"], true);
        assert!(!published.to_string().contains("/opt/ai6"));
        assert!(
            Theaters::parse("[theater.box]\naccess = \"local\"\nrunner = { tmux = true }\n")
                .is_err(),
            "unknown runner settings are refused"
        );
        assert!(
            Theaters::parse("[theater.box]\naccess = \"local\"\nrunner = { command = \"\" }\n")
                .is_err()
        );
    }

    #[test]
    fn requirements_are_published_and_the_provision_spec_is_not() {
        let theaters = Theaters::parse(
            r#"
[theater.box]
access = { ssh = { host = "b.example" } }

[theater.box.requires]
os = "linux"
harnesses = ["claude>=2.1"]
tools = ["git"]
disk_mb = 512

[theater.box.provision]
runner = "/srv/builds/ai6"
install = { git = "sudo dnf install -y git" }
"#,
        )
        .unwrap();
        let theater = theaters.find("box").unwrap();
        let requires = theater.requires.clone().unwrap();
        assert_eq!(requires.harnesses[0].to_string(), "claude>=2.1");
        assert_eq!(requires.disk_mb, Some(512));
        let provision = theater.provision.clone().unwrap();
        assert_eq!(provision.install["git"], "sudo dnf install -y git");
        let published = serde_json::to_value(theater.summary()).unwrap();
        assert_eq!(
            published["requires"],
            serde_json::json!({"os": "linux", "harnesses": ["claude>=2.1"], "tools": ["git"], "disk_mb": 512})
        );
        assert!(!published.to_string().contains("dnf"));
        for bad in [
            "[theater.x]\naccess = \"local\"\nrequires = { tools = [\"git\", \"git\"] }\n",
            "[theater.x]\naccess = \"local\"\nrequires = { tools = [\"git>=x\"] }\n",
            "[theater.x]\naccess = \"local\"\nrequires = { cpu = 4 }\n",
            "[theater.x]\naccess = \"local\"\nprovision = { install = { git = \"\" } }\n",
        ] {
            assert!(Theaters::parse(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn an_ephemeral_template_names_its_provider_and_bounds_what_it_keeps() {
        let theaters = Theaters::parse(
            r#"
[theater.scratch]
access = { ephemeral = { provider = "container", config = { image = "fedora:44", engine = "podman" }, keep_failed = 1 } }
agents = "remote-hands"
"#,
        )
        .unwrap();
        let scratch = theaters.find("scratch").unwrap();
        let TheaterAccess::Ephemeral(template) = &scratch.access else {
            panic!("expected an ephemeral template");
        };
        assert_eq!(
            (template.keep_failed, template.keep_failed_hours),
            (Some(1), None)
        );
        assert_eq!(
            serde_json::to_value(template.settings()).unwrap(),
            serde_json::json!({"engine": "podman", "image": "fedora:44"})
        );
        assert!(scratch.access.transport().is_err());
        let published = serde_json::to_value(scratch.summary()).unwrap();
        assert_eq!(published["access"], "ephemeral");
        assert_eq!(published["provider"], "container");
        assert!(!published.to_string().contains("fedora"));
        for bad in [
            "[theater.x]\naccess = { ephemeral = { provider = \"\" } }\n",
            "[theater.x]\naccess = { ephemeral = { provider = \"c\", keep = 1 } }\n",
            "[theater.local]\naccess = { ephemeral = { provider = \"c\" } }\n",
        ] {
            assert!(Theaters::parse(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn ssh_access_becomes_the_ssh_providers_settings() {
        let access = TheaterAccess::Ssh(
            SshAccess::new("h.example")
                .user("ci")
                .port(2222)
                .host_key(format!("sha256:{}", "ab".repeat(32))),
        );
        let (provider, settings) = access.transport().unwrap();
        assert_eq!(provider, "ssh");
        assert_eq!(
            serde_json::to_value(&settings).unwrap(),
            serde_json::json!({
                "host": "h.example",
                "user": "ci",
                "port": 2222,
                "host_key": format!("sha256:{}", "ab".repeat(32)),
            })
        );
        assert_eq!(
            TheaterAccess::Local.transport().unwrap(),
            ("native".to_owned(), ChosenSettings::new())
        );
        let (_, loose) = TheaterAccess::Ssh(SshAccess::new("h").trusting_on_first_use())
            .transport()
            .unwrap();
        assert_eq!(loose.get_str("host_key_check"), Some("tofu"));
    }

    #[test]
    fn ssh_run_bounds_reach_the_ssh_providers_settings() {
        let access: SshAccess = toml::from_str(
            "host = \"h\"
exit_grace_ms = 50
keepalive_secs = 0
keepalive_max = 9
",
        )
        .unwrap();
        assert_eq!(
            (
                access.exit_grace_ms,
                access.keepalive_secs,
                access.keepalive_max
            ),
            (Some(50), Some(0), Some(9))
        );
        let (_, settings) = TheaterAccess::Ssh(access).transport().unwrap();
        assert_eq!(serde_json::to_value(&settings).unwrap()["keepalive"], 0);
        assert_eq!(settings.get_str("exit_grace"), Some("50ms"));
        assert!(SshAccess::new("h").exit_grace_ms.is_none());
    }

    #[test]
    fn trust_on_first_use_is_reported_and_a_pin_removes_it() {
        let policy = crate::directorates::m::policies::EffectivePolicy::shipped_default();
        let judge = |theater: &Theater| {
            policy
                .judge_keyed(
                    "theater",
                    Some(&theater.id),
                    None,
                    &format!("theater:{}", theater.id),
                    &crate::directorates::m::policies::views::TheaterKeys::of(theater),
                )
                .unwrap()
        };
        let loose = Theater::new(
            "a",
            TheaterAccess::Ssh(SshAccess::new("h").trusting_on_first_use()),
        );
        let findings = judge(&loose);
        assert_eq!(findings.len(), 1, "{findings:?}");
        assert_eq!(findings[0].key, "ssh_trust_on_first_use");
        let pinned = Theater::new(
            "a",
            TheaterAccess::Ssh(
                SshAccess::new("h")
                    .trusting_on_first_use()
                    .host_key(format!("sha256:{}", "0".repeat(64))),
            ),
        );
        assert!(judge(&pinned).is_empty());
        assert!(judge(&Theater::new("a", TheaterAccess::Local)).is_empty());
    }

    #[test]
    fn rejects_invalid_theaters() {
        for text in [
            "[theater.x]\n",
            "[theater.x]\naccess = \"remote\"\n",
            "[theater.x]\naccess = { ssh = { host = \"-oProxyCommand=x\" } }\n",
            "[theater.x]\naccess = { ssh = { host = \"h\", port = 0 } }\n",
            "[theater.x]\naccess = { ssh = { host = \"h\", host_key = \"md5:aa\" } }\n",
            "[theater.x]\naccess = { ssh = { host = \"h\", host_key = \"sha256:abc\" } }\n",
            "[theater.\"a b\"]\naccess = \"local\"\n",
            "[theater.x]\naccess = \"local\"\nunknown = 1\n",
            "[theater.x]\naccess = \"local\"\nagents = \"remote\"\n",
            "[theater.x]\naccess = \"local\"\negress = \"open\"\n",
            "[theater.x]\naccess = \"local\"\negress = { proxy = \"\" }\n",
            "[theater.x]\naccess = \"local\"\nworkdir = \"\"\n",
            "[theater.x]\naccess = { transport = { provider = \"\" } }\n",
            "[theater.x]\naccess = { transport = { provider = \"adb\", other = 1 } }\n",
        ] {
            assert!(Theaters::parse(text).is_err(), "{text}");
        }
    }

    #[test]
    fn merge_prefers_code_declared_theaters() {
        let mut file = Theaters::parse("[theater.a]\naccess = \"local\"\n").unwrap();
        let mut code = Theaters::default();
        code.insert(Theater::new("a", TheaterAccess::Local).label("k", "v"))
            .unwrap();
        file.merge(code);
        assert_eq!(file.find("a").unwrap().labels["k"], "v");
    }

    /// `mixed_settings` as the record stores it: keys in the order they were written, numbers as written.
    const MIXED_WRITTEN: &str = "{\"zeta\":\"last\",\"alpha\":1,\"negative\":-7,\"big\":9007199254740993,\"huge\":18446744073709551615,\"ratio\":1.5,\"whole\":2.0,\"on\":true,\"none\":null,\"list\":[1,\"two\",{\"k\":[]}],\"nested\":{\"z\":1,\"a\":{\"y\":\"x\"}},\"text\":\"café ☃\"}";
    /// A provider's settings of every shape a record may hold, keys deliberately out of order.
    fn mixed_settings() -> serde_json::Value {
        serde_json::json!({
            "zeta": "last",
            "alpha": 1,
            "negative": -7,
            "big": 9_007_199_254_740_993_i64,
            "huge": 18_446_744_073_709_551_615_u64,
            "ratio": 1.5,
            "whole": 2.0,
            "on": true,
            "none": null,
            "list": [1, "two", {"k": []}],
            "nested": {"z": 1, "a": {"y": "x"}},
            "text": "caf\u{e9} \u{2603}"
        })
    }

    fn transport_json(access: &TheaterAccess) -> serde_json::Value {
        let (provider, settings) = access.transport().unwrap();
        serde_json::json!({"provider": provider, "settings": serde_json::to_value(&settings).unwrap()})
    }

    #[test]
    fn fixed_json_a_stored_theater_record_keeps_its_provider_settings() {
        let theaters = Theaters::from_records([
            (
                "lab".to_owned(),
                crate::directorates::m::config::stored::json!({
                    "access": {"transport": {"provider": "mock-box", "config": mixed_settings()}},
                    "labels": {"os": "linux"}
                }),
            ),
            (
                "maker".to_owned(),
                crate::directorates::m::config::stored::json!({
                    "access": {"ephemeral": {
                        "provider": "container",
                        "config": {"image": "fedora:44", "run_args": ["--cpus", "2"], "limit": 4096},
                        "keep_failed": 2
                    }}
                }),
            ),
        ])
        .unwrap();
        let lab = theaters.find("lab").unwrap();
        assert_eq!(
            serde_json::to_string(&transport_json(&lab.access)["settings"]).unwrap(),
            MIXED_WRITTEN
        );
        assert_eq!(
            transport_json(&lab.access),
            serde_json::json!({"provider": "mock-box", "settings": mixed_settings()})
        );
        assert_eq!(
            serde_json::to_value(&lab.access).unwrap(),
            serde_json::json!({"transport": {"provider": "mock-box", "config": mixed_settings()}})
        );
        let maker = theaters.find("maker").unwrap();
        assert_eq!(
            serde_json::to_value(&maker.access).unwrap(),
            serde_json::json!({"ephemeral": {
                "provider": "container",
                "config": {"image": "fedora:44", "run_args": ["--cpus", "2"], "limit": 4096},
                "keep_failed": 2
            }})
        );
        let TheaterAccess::Ephemeral(template) = &maker.access else {
            panic!("expected a template");
        };
        assert_eq!(
            serde_json::to_value(template.settings()).unwrap(),
            serde_json::json!({"image": "fedora:44", "run_args": ["--cpus", "2"], "limit": 4096})
        );
    }

    #[test]
    fn fixed_json_theaters_toml_and_ssh_settings_for_the_providers() {
        let theaters = Theaters::parse(
            r#"
[theater.phone]
access = { transport = { provider = "adb", config = { serial = "emulator-5554", port = 5037, wait = 1.5, tags = ["a", "b"], extra = { z = 1, a = 2 } } } }

[theater.box]
access = { ssh = { host = "b.example", user = "ci", port = 2222, host_key = "sha256:0000000000000000000000000000000000000000000000000000000000000000", connect_timeout_secs = 9, exit_grace_ms = 250, keepalive_secs = 30, keepalive_max = 3 } }

[theater.tofu]
access = { ssh = { host = "t.example", trust_on_first_use = true } }
"#,
        )
        .unwrap();
        assert_eq!(
            transport_json(&theaters.find("phone").unwrap().access),
            serde_json::json!({"provider": "adb", "settings": {
                "serial": "emulator-5554", "port": 5037, "wait": 1.5, "tags": ["a", "b"],
                "extra": {"z": 1, "a": 2}
            }})
        );
        assert_eq!(
            transport_json(&theaters.find("box").unwrap().access),
            serde_json::json!({"provider": "ssh", "settings": {
                "host": "b.example", "user": "ci", "port": 2222,
                "host_key": "sha256:0000000000000000000000000000000000000000000000000000000000000000",
                "connect_timeout": 9, "exit_grace": "250ms", "keepalive": 30, "keepalive_max": 3
            }})
        );
        assert_eq!(
            transport_json(&theaters.find("tofu").unwrap().access),
            serde_json::json!({"provider": "ssh", "settings": {
                "host": "t.example", "host_key_check": "tofu"
            }})
        );
        assert_eq!(
            transport_json(&TheaterAccess::Local),
            serde_json::json!({"provider": "native", "settings": {}})
        );
    }

    #[cfg(feature = "host-providers")]
    #[test]
    fn the_ssh_transport_settings_are_read_into_their_type_when_the_record_is() {
        let refused = Theaters::parse(
            "[theater.box]\naccess = { transport = { provider = \"ssh\", config = { host = \"h\", port = \"22\" } } }\n",
        )
        .unwrap_err()
        .to_string();
        assert!(
            refused.contains("box") && refused.contains("port"),
            "names the Theater and the member: {refused}"
        );
        assert!(
            Theaters::parse(
                "[theater.box]\naccess = { transport = { provider = \"ssh\", config = { host = \"h\", port = 22 } } }\n",
            )
            .is_ok()
        );
    }

    #[test]
    fn a_provider_setting_that_is_not_a_table_is_refused_when_the_record_is_read() {
        let refused = Theaters::parse(
            "[theater.box]\naccess = { transport = { provider = \"adb\", config = 5 } }\n",
        )
        .unwrap_err()
        .to_string();
        assert!(
            refused.contains("a table of settings"),
            "names what it wants: {refused}"
        );
    }

    #[test]
    fn a_station_s_host_is_named_by_the_station_and_reached_through_its_node() {
        let theaters = Theaters::parse("[theater.b-host]\naccess = { station = \"b\" }\n").unwrap();
        let theater = theaters.find("b-host").unwrap();
        assert_eq!(theater.access, TheaterAccess::Station("b".to_owned()));
        let summary = theater.summary();
        assert_eq!(summary.access, TheaterKind::Station);
        assert_eq!(summary.host.as_deref(), Some("b"));
        assert_eq!(summary.provider.as_deref(), Some("bohio"));
        // The Registry finds the node; the access itself names no transport.
        assert!(theater.access.transport().is_err());
        // An empty Station is not one.
        let refused = Theaters::parse("[theater.x]\naccess = { station = \"\" }\n")
            .unwrap_err()
            .to_string();
        assert!(
            refused.contains("x") && refused.contains("Station ID"),
            "{refused}"
        );
    }
}

#[cfg(test)]
mod node_tests {
    use super::*;

    fn id() -> String {
        format!("sha256:{}", "ab".repeat(32))
    }

    fn table(theater: &str, endpoint: &str, server: &str, through: Option<&str>) -> String {
        let through = through.map_or_else(String::new, |id| format!(", through = {id:?}"));
        format!(
            "[theater.{theater}]\naccess = {{ node = {{ endpoint = {endpoint:?}, server = {server:?}{through} }} }}\n"
        )
    }

    fn refused(text: &str) -> String {
        Theaters::parse(text).unwrap_err().to_string()
    }

    #[test]
    fn a_node_that_is_no_stations_is_named_by_its_address_and_id() {
        let text = table("far", "tcp://build.example:7000", &id(), Some("edge"));
        let far = Theaters::parse(&text).unwrap().find("far").unwrap();
        assert_eq!(
            far.access,
            TheaterAccess::Node(NodeAccess::new("tcp://build.example:7000", id()).through("edge"))
        );
        assert!(far.access.is_node());
        assert!(far.access.transport().is_err());
        // The words a Station of an earlier version reads: its check-in is read whole there.
        let summary = far.summary();
        assert_eq!(summary.access, TheaterKind::Transport);
        assert_eq!(summary.provider.as_deref(), Some("bohio"));
        assert_eq!(summary.host.as_deref(), Some("build.example"));
        // No Station's host: the gateway makes no grant for it.
        let record: toml::Value = toml::from_str(&text).unwrap();
        let value: guatiao::Value =
            guatiao_serde::from_serde(record["theater"]["far"].clone()).unwrap();
        assert!(Theaters::from_record_value("far", &value).is_ok());
        assert_eq!(Theaters::host_station_of("far", &value), None);
    }

    #[test]
    fn a_nodes_id_is_always_named_and_its_address_is_one_a_link_is_made_to() {
        let good = "tcp://build.example:7000";
        let missing = format!("[theater.x]\naccess = {{ node = {{ endpoint = {good:?} }} }}\n");
        assert!(
            refused(&missing).contains("server"),
            "{}",
            refused(&missing)
        );
        for (endpoint, server, through, word) in [
            (good, "sha256:ab", None, "64 hex digits"),
            (good, "", None, "64 hex digits"),
            ("", &*id(), None, "must begin with"),
            ("build.example:7000", &id(), None, "must begin with"),
            ("stdio://bohio serve", &id(), None, "must begin with"),
            ("serial:///dev/ttyUSB0", &id(), None, "must begin with"),
            (
                "tcp://user:hidden@build.example:7000",
                &id(),
                None,
                "user or password",
            ),
            (
                "wss://build.example/node",
                &id(),
                Some("edge"),
                "carries a link to no other",
            ),
            (good, &id(), Some("x"), "through itself"),
        ] {
            let why = refused(&table("x", endpoint, server, through));
            assert!(
                why.contains("\"x\"") && why.contains(word),
                "{endpoint}: {why}"
            );
            assert!(
                !why.contains("hidden"),
                "a refusal held the password: {why}"
            );
        }
        for endpoint in ["wss://build.example/node", "ws://[::1]:0", "pipe://node"] {
            Theaters::parse(&table("x", endpoint, &id(), None)).unwrap();
        }
    }

    /// Its id is always named, and a runner there is not this Station's own: a policy that judges
    /// first contact or the Station's own runner has nothing to judge.
    #[test]
    fn a_node_theater_has_no_key_a_policy_judges_but_its_cables() {
        use crate::directorates::m::policies::views::TheaterKeys;
        let theater = Theater::new(
            "far",
            TheaterAccess::Node(NodeAccess::new("tcp://build.example:7000", id())),
        )
        .runner(RunnerSettings::default().command("/opt/ai6"));
        assert_eq!(TheaterKeys::of(&theater), TheaterKeys::default());
        let optional = TheaterKeys::of(&theater.cables(CableReach::Optional));
        assert_eq!(optional.cables, CableReach::Optional);
    }

    #[test]
    fn the_nodes_that_carry_a_link_are_nodes_and_never_a_ring() {
        let at = "tcp://build.example:7000";
        let text = [
            table("far", at, &id(), Some("mid")),
            table("mid", at, &id(), Some("edge")),
            "[theater.edge]\naccess = { station = \"b\" }\n".to_owned(),
            table("lost", at, &id(), Some("nowhere")),
            table("here", at, &id(), Some("local")),
            table("one", at, &id(), Some("two")),
            table("two", at, &id(), Some("one")),
            table("aside", at, &id(), Some("one")),
        ]
        .concat();
        let theaters = Theaters::parse(&text).unwrap();
        let carriers = |id: &str| {
            theaters
                .carriers(&theaters.find(id).unwrap())
                .map(|found| {
                    found
                        .into_iter()
                        .map(|theater| theater.id)
                        .collect::<Vec<_>>()
                })
                .map_err(|error| error.to_string())
        };
        assert_eq!(carriers("far").unwrap(), ["mid", "edge"]);
        assert_eq!(carriers("edge").unwrap(), [""; 0]);
        assert!(
            carriers("lost")
                .unwrap_err()
                .contains("\"nowhere\", which this Station")
        );
        assert!(carriers("here").unwrap_err().contains("no node to carry"));
        for ring in ["one", "two", "aside"] {
            let why = carriers(ring).unwrap_err();
            assert!(why.contains("reached through it"), "{ring}: {why}");
        }
    }

    /// The walk ends at the Theater that closes the ring, the first time it comes back to one, whether that is where it
    /// began or one on the way.
    #[test]
    fn a_ring_is_refused_at_the_theater_that_closes_it() {
        let at = "tcp://build.example:7000";
        let text = [
            table("one", at, &id(), Some("two")),
            table("two", at, &id(), Some("three")),
            table("three", at, &id(), Some("one")),
            table("aside", at, &id(), Some("one")),
        ]
        .concat();
        let theaters = Theaters::parse(&text).unwrap();
        for (from, closes, back_to) in [
            ("one", "three", "one"),
            ("two", "one", "two"),
            ("three", "two", "three"),
            ("aside", "three", "one"),
        ] {
            let why = theaters
                .carriers(&theaters.find(from).unwrap())
                .unwrap_err()
                .to_string();
            assert_eq!(
                why,
                format!(
                    "Theater {closes:?} is reached through Theater {back_to:?}, which is reached through it"
                ),
                "from {from}"
            );
        }
    }
}

#[cfg(test)]
mod vocabulary_tests {
    use super::*;
    use ai6_diptel::{from_word, word_of};

    #[test]
    fn agent_mode_vocabulary() {
        for (variant, word) in [
            (AgentMode::Auto, "auto"),
            (AgentMode::Local, "local"),
            (AgentMode::RemoteHands, "remote-hands"),
        ] {
            assert_eq!(word_of(&variant), word);
            assert_eq!(from_word::<AgentMode>(word), Some(variant));
        }
        assert_eq!(from_word::<AgentMode>("unknown-word"), None);
    }

    #[test]
    fn cable_reach_vocabulary() {
        for (variant, word) in [
            (CableReach::Required, "required"),
            (CableReach::Optional, "optional"),
        ] {
            assert_eq!(word_of(&variant), word);
            assert_eq!(from_word::<CableReach>(word), Some(variant));
        }
        assert_eq!(from_word::<CableReach>("unknown-word"), None);
    }

    #[test]
    fn runner_build_match_vocabulary() {
        for (variant, word) in [
            (RunnerBuildMatch::Same, "same"),
            (RunnerBuildMatch::Any, "any"),
        ] {
            assert_eq!(word_of(&variant), word);
            assert_eq!(from_word::<RunnerBuildMatch>(word), Some(variant));
        }
        assert_eq!(from_word::<RunnerBuildMatch>("unknown-word"), None);
    }

    #[test]
    fn egress_kind_vocabulary() {
        for (variant, word) in [
            (EgressKind::Direct, "direct"),
            (EgressKind::Proxy, "proxy"),
            (EgressKind::Station, "station"),
            (EgressKind::Isolated, "none"),
        ] {
            assert_eq!(word_of(&variant), word);
            assert_eq!(from_word::<EgressKind>(word), Some(variant));
        }
        assert_eq!(from_word::<EgressKind>("unknown-word"), None);
    }

    #[test]
    fn theater_kind_vocabulary() {
        for (variant, word) in [
            (TheaterKind::Local, "local"),
            (TheaterKind::Ssh, "ssh"),
            (TheaterKind::Transport, "transport"),
            (TheaterKind::Ephemeral, "ephemeral"),
            (TheaterKind::Station, "station"),
        ] {
            assert_eq!(word_of(&variant), word);
            assert_eq!(from_word::<TheaterKind>(word), Some(variant));
        }
        assert_eq!(from_word::<TheaterKind>("unknown-word"), None);
    }
}
