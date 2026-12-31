//! Repairing another Station's host through its node: what M's tools and a person's routes ask,
//! and the one place that judges it.
//!
//! Every act runs on the target's host over its node ([`StationHost`](super::theater::StationHost)),
//! never from the gateway. Each is judged by the profile in force
//! ([`EffectivePolicy::judge_station_repair`]): taken, held for a person's decision, or refused.
//! A held act files a [`RepairRequest`]; a person decides it, and the same act asked again with the
//! request's ID runs once, for exactly the arguments decided on. An act that runs is written to the
//! audit log first ([`act::audited`]) with the asker as actor, and does not run when the record
//! cannot be written.

use std::sync::Arc;
use std::time::Duration;

use super::act::{self, Act};
use super::audit::{AuditSink, record};
use super::local::unix_now;
use super::repair::{ServiceControl, SystemService};
use crate::directorates::m::policies::{EffectivePolicy, RepairWay};
use crate::directorates::m::theaters::{Theater, TheaterAccess};
use crate::directorates::q::transport::{Output, RunSpec, TransportClient};
use crate::directorates::registry::backend::RegistryBackend;
use crate::directorates::registry::repair_requests::{
    RepairRequest, RepairRequestStore as _, Taken,
};
use crate::directorates::registry::store::AuditRecord;
use crate::station::limits::NodeLimits;

use crate::wire::station_host::PROGRAM;
pub use crate::wire::station_host::{
    Ask, DECIDE_ACTION, HostAnswer, HostReply, HostRequest, LogRead, LogUnit, Outcome,
    REQUEST_ACTION,
};

impl HostReply {
    pub(crate) fn of(verb: &str, output: &Output) -> Self {
        Self {
            verb: verb.to_owned(),
            ok: output.code == Some(0) && !output.timed_out,
            code: output.code,
            stdout: String::from_utf8_lossy(&output.stdout.0).into_owned(),
            stderr: String::from_utf8_lossy(&output.stderr.0).into_owned(),
            truncated: output.truncated,
            timed_out: output.timed_out,
        }
    }
}

/// Runs a command on another Station's host.
pub trait HostRun: Send + Sync {
    /// Runs `spec` on `station`'s host, through its node.
    ///
    /// # Errors
    ///
    /// Why the host cannot be reached or the command not started.
    fn run(&self, station: &str, spec: &RunSpec) -> Result<Output, String>;

    /// The program and bootstrap file `station`'s node says its repairs run with; neither when it
    /// says none or cannot be asked.
    ///
    /// # Errors
    ///
    /// Why the node's record cannot be read.
    fn locate(&self, station: &str) -> Result<(Option<String>, Option<String>), String> {
        let _ = station;
        Ok((None, None))
    }

    /// The way to files, commands and terminals on `station`'s host, or on `theater`, a Theater
    /// that Station manages (its record, read from the Registry).
    ///
    /// # Errors
    ///
    /// Why the host or the Theater cannot be reached, or that this service reaches commands only.
    fn client(&self, station: &str, theater: Option<&Theater>) -> Result<TransportClient, String> {
        let _ = (station, theater);
        Err("this host service runs commands only".to_owned())
    }

    /// The service manager of the host this Station itself runs on, asked as `limits` say.
    fn own_service(&self, limits: &NodeLimits) -> Arc<dyn ServiceControl> {
        Arc::new(SystemService::new(limits.answer_grace.0).by(limits))
    }
}

/// [`HostRun`] over the Theater of the other Station's host.
pub struct NodeRun {
    plugins: Arc<crate::station::plugins::Plugins>,
}

impl NodeRun {
    /// Runs through `plugins`, which found the other Stations' nodes in the Registry.
    #[must_use]
    pub fn new(plugins: Arc<crate::station::plugins::Plugins>) -> Self {
        Self { plugins }
    }
}

impl HostRun for NodeRun {
    fn locate(&self, station: &str) -> Result<(Option<String>, Option<String>), String> {
        let address = self.plugins.station_node_address(station)?;
        Ok((address.program, address.config))
    }

    fn run(&self, station: &str, spec: &RunSpec) -> Result<Output, String> {
        let client = self
            .plugins
            .repair_transport(&format!("host-{station}"), station)?;
        client.run(spec).map_err(|error| error.message().to_owned())
    }

    /// A Theater is reached by the way its record names, from this Station: a Station's host
    /// (`access = { station }`) through that Station's node, the managing Station's own machine
    /// (`access = local`, which the managing Station's node stands for) through its node, and any
    /// other access (ssh, a container, a guest) as the managing Station would build it. Always
    /// dialed with this Station's repair key, which is Headquarters while it holds the lease.
    fn client(&self, station: &str, theater: Option<&Theater>) -> Result<TransportClient, String> {
        let node = |id: &str, host: &str| self.plugins.repair_transport(id, host);
        match theater.map(|theater| (&theater.id, &theater.access)) {
            None => node(&format!("host-{station}"), station),
            Some((id, TheaterAccess::Station(host))) => node(&format!("theater-{id}"), host),
            Some((id, TheaterAccess::Local)) => node(&format!("theater-{id}"), station),
            Some((id, access)) => self.plugins.theater_transport(id, access),
        }
    }
}

/// An audit sink that files into a Registry.
pub(crate) struct RegistrySink(pub(crate) Arc<dyn RegistryBackend>);

impl AuditSink for RegistrySink {
    fn record(&self, record: &AuditRecord) -> std::io::Result<()> {
        self.0.record_audit(record)
    }
}

/// Asks other Stations' hosts to do things, as the profile in force allows.
pub struct HostService {
    run: Arc<dyn HostRun>,
    registry: Arc<dyn RegistryBackend>,
    policy: Arc<EffectivePolicy>,
    request_life: Duration,
    wait: Duration,
    output: u64,
    command_bytes: usize,
    mask: Option<Mask>,
}

/// Replaces the secret values the asker holds in a text that is kept.
pub(crate) type Mask = Arc<dyn Fn(&str) -> String + Send + Sync>;

impl HostService {
    /// A service that runs through `run`, files requests in `registry`, is judged by `policy` and
    /// lets a request for a decision stand for `request_life`.
    #[must_use]
    pub fn new(
        run: Arc<dyn HostRun>,
        registry: Arc<dyn RegistryBackend>,
        policy: Arc<EffectivePolicy>,
        request_life: Duration,
    ) -> Self {
        let defaults = crate::station::limits::NodeLimits::default();
        Self {
            run,
            registry,
            policy,
            request_life,
            wait: defaults.host_wait.0,
            output: defaults.host_output.get().unwrap_or(u64::MAX),
            command_bytes: defaults.command_audit_bytes as usize,
            mask: None,
        }
    }

    /// Keeps no value `mask` replaces: not in an audit record, nor in a request a person reads. The
    /// act itself runs with the words it was given.
    #[must_use]
    #[cfg_attr(not(feature = "cables-mcp"), allow(dead_code))]
    pub(crate) fn masking(mut self, mask: Mask) -> Self {
        self.mask = Some(mask);
        self
    }

    /// `text` as a record keeps it.
    pub(crate) fn masked(&self, text: &str) -> String {
        self.mask
            .as_ref()
            .map_or_else(|| text.to_owned(), |mask| mask(text))
    }

    /// Each of `words` as a record keeps it.
    pub(crate) fn masked_words(&self, words: &[String]) -> Vec<String> {
        words.iter().map(|word| self.masked(word)).collect()
    }

    /// Runs a command for `[node] host_wait`, keeps `[node] host_output` bytes of each stream and
    /// records `[node] command_audit_bytes` of the command, as `limits` say.
    #[must_use]
    pub fn limited(mut self, limits: &crate::station::limits::NodeLimits) -> Self {
        self.wait = limits.host_wait.0;
        self.output = limits.host_output.get().unwrap_or(u64::MAX);
        self.command_bytes = limits.command_audit_bytes as usize;
        self
    }

    /// `actor` asks for `ask` on `station`'s host, for `reason`. A verb the profile holds for a
    /// decision files a request unless `approved` names one a person approved for these arguments,
    /// which is used once.
    ///
    /// # Errors
    ///
    /// Why the ask cannot be made at all: not well formed, the Registry or the audit log cannot
    /// be written, the host cannot be reached. A refusal or a wait is an [`Outcome`].
    pub fn ask(
        &self,
        actor: &str,
        station: &str,
        ask: &Ask,
        reason: &str,
        approved: Option<&str>,
    ) -> Result<Outcome, String> {
        ask.check()?;
        if station.is_empty() || station.chars().any(char::is_control) {
            return Err("a Station ID is not empty and has no control characters".to_owned());
        }
        let verb = ask.verb();
        let way = self.policy.judge_station_repair(verb)?;
        if let Some(held) = self.gate(
            way,
            (actor, station),
            (verb, &ask.args()),
            reason,
            approved,
            Some(ask),
        )? {
            return Ok(held);
        }
        self.run_on(actor, station, ask).map(Outcome::Ran)
    }

    /// What the profile's `way` makes of an act of `actor` at `station` that does `verb` with
    /// `args`: `None` when it runs (the profile takes it, or `approved` names a request a person
    /// approved for exactly these arguments, which is used once), otherwise the refusal, or the
    /// request now filed for a person's decision.
    ///
    /// # Errors
    ///
    /// Why a request cannot be filed or an approval cannot be read.
    pub fn gate(
        &self,
        way: RepairWay,
        (actor, station): (&str, &str),
        (verb, args): (&str, &[String]),
        reason: &str,
        approved: Option<&str>,
        ask: Option<&Ask>,
    ) -> Result<Option<Outcome>, String> {
        let (args, reason) = (&self.masked_words(args)[..], &self.masked(reason)[..]);
        match way {
            RepairWay::Refuse(reason) => return Ok(Some(Outcome::Refused { reason })),
            RepairWay::Take => {}
            RepairWay::Decide(finding) => {
                let Some(id) = approved else {
                    return self
                        .wait((actor, station), (verb, args), reason, finding.line(), ask)
                        .map(Some);
                };
                let now = unix_now();
                let taken = self
                    .registry
                    .take_repair_approval(id, station, verb, args, now)
                    .map_err(|error| error.to_string())?;
                match taken {
                    Taken::Done(_) => {}
                    Taken::OtherStation | Taken::Unknown => {
                        return Ok(Some(Outcome::Refused {
                            reason: format!(
                                "request {id} is not an approval for Station {station}"
                            ),
                        }));
                    }
                    Taken::NotApproved(state) => {
                        return Ok(Some(Outcome::Refused {
                            reason: format!("request {id} is {state}, not approved"),
                        }));
                    }
                    Taken::OtherArguments => {
                        return Ok(Some(Outcome::Refused {
                            reason: format!(
                                "request {id} was decided for other arguments than these: ask again"
                            ),
                        }));
                    }
                }
            }
        }
        Ok(None)
    }

    /// Files a request for a person's decision, or finds the one already waiting for the same.
    fn wait(
        &self,
        (actor, station): (&str, &str),
        (verb, args): (&str, &[String]),
        reason: &str,
        rule: String,
        ask: Option<&Ask>,
    ) -> Result<Outcome, String> {
        if reason.trim().is_empty() {
            return Err(format!(
                "a {verb} waits for a person's decision, which is asked with a reason: say why"
            ));
        }
        let now = unix_now();
        let digest = RepairRequest::digest(station, verb, args);
        let held = self
            .registry
            .repair_requests()
            .map_err(|error| error.to_string())?
            .into_iter()
            .find(|held| {
                held.station == station
                    && held.args_sha256 == digest
                    && held.asked_by == actor
                    && held.state_at(now)
                        == crate::directorates::registry::repair_requests::RepairState::Pending
            });
        if let Some(held) = held {
            return Ok(Outcome::Waiting {
                request: Box::new(held),
                rule,
            });
        }
        // What a person approves is what the install changes, read from the host now: the manifest
        // there must be the one named, or nothing is filed.
        let summary = match ask {
            Some(Ask::Install {
                manifest,
                manifest_sha256,
                ..
            }) => Some(self.manifest_summary(actor, station, manifest, manifest_sha256)?),
            _ => None,
        };
        let mut request = RepairRequest::ask(
            format!("repair-{}", uuid::Uuid::new_v4().simple()),
            station,
            verb,
            args.to_vec(),
            actor,
            reason,
        )
        .at(now, self.request_life.as_secs_f64());
        if let Some(summary) = summary {
            request = request.summarised(summary);
        }
        let sink = RegistrySink(Arc::clone(&self.registry));
        let detail = format!(
            "request={} verb={} args={}",
            request.id,
            request.verb,
            request.args.join(" ")
        );
        sink.record(&record(station, actor, REQUEST_ACTION, &detail))
            .map_err(|error| format!("the request was not filed, since its audit record could not be written ({error})"))?;
        let made = self
            .registry
            .put_repair_request(&request)
            .map_err(|error| error.to_string())?;
        if !made {
            return Err("the request's ID was already in use".to_owned());
        }
        Ok(Outcome::Waiting {
            request: Box::new(request),
            rule,
        })
    }

    /// What the manifest at `manifest` on `station`'s host lists, read by the host's own `ai6`, and
    /// checked to be the one whose SHA-256 is `wanted`.
    fn manifest_summary(
        &self,
        actor: &str,
        station: &str,
        manifest: &str,
        wanted: &str,
    ) -> Result<String, String> {
        let (program, config) = self.run.locate(station)?;
        let mut argv = vec![
            program.unwrap_or_else(|| PROGRAM.to_owned()),
            "theater".to_owned(),
            "repair".to_owned(),
            "manifest".to_owned(),
            "--manifest".to_owned(),
            manifest.to_owned(),
        ];
        if let Some(config) = config {
            argv.extend(["--config".to_owned(), config]);
        }
        let spec = RunSpec {
            argv: argv.clone(),
            timeout_ms: u64::try_from(self.wait.as_millis()).unwrap_or(u64::MAX),
            max_output: self.output,
            ..RunSpec::default()
        };
        let sink = RegistrySink(Arc::clone(&self.registry));
        let act = Act::new(actor, station, "manifest", &argv).limit(self.command_bytes);
        let output = act::audited(&sink, &act, || self.run.run(station, &spec))
            .map_err(|error| error.to_string())?;
        let report: super::repair::Report =
            serde_json::from_slice(&output.stdout.0).map_err(|_| {
                "the host's `ai6` did not read the manifest: nothing is filed".to_owned()
            })?;
        let super::repair::Report::Manifest(read) = report else {
            return Err("the host's `ai6` did not read the manifest: nothing is filed".to_owned());
        };
        if !read.sha256.eq_ignore_ascii_case(wanted) {
            return Err(format!(
                "the manifest on that host has SHA-256 {}, not the {wanted} named: nothing is filed",
                read.sha256
            ));
        }
        Ok(read.summary)
    }

    /// Runs `ask` on `station`'s host, its record written first.
    fn run_on(&self, actor: &str, station: &str, ask: &Ask) -> Result<HostReply, String> {
        let (program, config) = self.run.locate(station)?;
        let command = ask.command_at(program.as_deref(), config.as_deref());
        let (cwd, timeout_ms) = match ask {
            Ask::Exec {
                cwd, timeout_ms, ..
            } => (cwd.clone(), *timeout_ms),
            _ => (None, 0),
        };
        let spec = RunSpec {
            argv: command.clone(),
            cwd: cwd.clone(),
            timeout_ms: if timeout_ms == 0 {
                u64::try_from(self.wait.as_millis()).unwrap_or(u64::MAX)
            } else {
                timeout_ms
            },
            max_output: self.output,
            ..RunSpec::default()
        };
        let sink = RegistrySink(Arc::clone(&self.registry));
        let recorded = self.masked_words(&command);
        let act = Act::new(actor, station, ask.verb(), &recorded)
            .cwd(cwd.as_deref())
            .limit(self.command_bytes);
        let output = act::audited(&sink, &act, || self.run.run(station, &spec))
            .map_err(|error| error.to_string())?;
        Ok(HostReply::of(ask.verb(), &output))
    }
}

/// The record of a person's decision on request `id` of `station`, written before it is made.
#[must_use]
pub fn decision_record(station: &str, by: &str, id: &str, approve: bool) -> AuditRecord {
    record(
        station,
        by,
        DECIDE_ACTION,
        &format!(
            "request={id} decision={}",
            if approve { "approved" } else { "denied" }
        ),
    )
}

#[cfg(test)]
pub(crate) mod tests;
