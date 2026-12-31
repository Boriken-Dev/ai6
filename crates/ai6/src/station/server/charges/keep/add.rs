//! M adds a Station: on a host it reaches over ssh or as a Theater, every step of
//! `docs/getting-started.md` that a person would take there.
//!
//! The steps are the host looked over, the `station` record, the release this Headquarters runs, the
//! bootstrap file and the secrets it names, a certificate signed with M's key, the service, and the
//! release installed and started by the host's own `ai6 theater repair`. What is there already is
//! kept, so the same call goes on where an earlier one stopped, and does nothing to a Station that
//! checks in. The whole is judged once, by the profile's `repair.*` facts for the verbs it takes, and
//! each act on the host is audited first as `station.host.act`.

use std::collections::BTreeMap;
use std::net::SocketAddr;
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use super::AreaDesk;
use crate::directorates::m::config::{ConfigRecord, ConfigScope, StationRuntime, StoredRecord};
use crate::directorates::m::knowledge::fenced;
use crate::directorates::m::policies::RepairWay;
use crate::directorates::m::reports::ReportFiling;
use crate::directorates::m::roster::RosterErrorKind;
use crate::directorates::m::theaters::{SshAccess, Theater, TheaterAccess};
use crate::directorates::q::provision::{
    MODE_PRIVATE, MODE_PROGRAM, MODE_SHARED, Placing, ProvisionStep, StepStatus, failure, place,
    probe, run, script,
};
use crate::directorates::q::sealing::{CERTIFICATE_FILE, StationKeys, TRUST_FILE, TrustFile};
use crate::directorates::q::transport::{Output, TransportClient, describe};
use crate::directorates::registry::reports::ReportScope;
use crate::directorates::registry::store::validate_station_id;
use crate::station::limits::{NodeLimits, ProvisionLimits};
use crate::station::node::act::{self, Act};
use crate::station::node::add::{self, Facts, Gateway, Places, Release};
use crate::station::node::host::{Outcome, RegistrySink};
use crate::station::node::repair::{
    CURRENT, HEALTH_POLL, INCOMING, Report as NodeReport, sha256_hex,
};
use crate::station::server::unix_now;

/// The kind of the Report an added Station files.
const KIND: &str = "station-added";

/// The audit action of an addition beginning, and of its ending, with how.
const BEGIN: &str = "station.add.begin";
const END: &str = "station.add.end";

/// The service of a Station whose record names none: a new Station's host runs Linux, whatever this one runs.
const UNIT: &str = "ai6-station.service";

/// Lines of the new Station's log an answer quotes when it does not start.
const LOG_LINES: &str = "20";

/// Prints a file, and nothing when there is none.
const SHOW: &str = r#"[ -f "$1" ] || exit 0
cat "$1"
"#;

/// Prints the name of what a link points at, and nothing when there is none.
const NAMED: &str = r#"[ -L "$1" ] || exit 0
basename "$(readlink "$1")"
"#;

/// Makes directories that only the account reads.
const DIRECTORIES: &str = r#"umask 077
mkdir -p "$@"
"#;

/// Has the service manager start the unit `$2` at boot, reading its file again; prints `changed` when it did something.
/// `$1` is `user` for the account's own manager, `$3` is `same` when the unit's file is what it was.
const ENABLE: &str = r#"if [ "$1" = user ]; then
  [ -n "$XDG_RUNTIME_DIR" ] || XDG_RUNTIME_DIR="/run/user/$(id -u)"
  export XDG_RUNTIME_DIR
  ctl() { systemctl --user "$@"; }
else
  ctl() { systemctl "$@"; }
fi
[ "$3" = same ] && ctl is-enabled "$2" >/dev/null 2>&1 && exit 0
ctl daemon-reload && ctl enable "$2" >/dev/null && echo changed
"#;

/// Lets the account's services run while nobody is signed in; prints `changed` when they could not before.
const LINGER: &str = r#"user=$(id -un)
[ "$(loginctl show-user "$user" --property=Linger 2>/dev/null)" = Linger=yes ] && exit 0
{ loginctl enable-linger "$user" 2>/dev/null || sudo -n loginctl enable-linger "$user"; } && echo changed
"#;

/// The Station to add, and where.
#[derive(Debug, Clone, Default, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub(in crate::station::server) struct NewStation {
    /// The new Station's ID.
    id: String,
    /// The host, reached over ssh from this Headquarters: `[user@]host[:port]`. Give it or `theater`.
    host: Option<String>,
    /// The Theater that is the host, by the way its record says.
    theater: Option<String>,
    /// The Station that manages `theater`; this Headquarters when left out.
    station: Option<String>,
    /// With `host`: the private key file on this Headquarters; the account's own keys when left out.
    identity: Option<String>,
    /// With `host`: its key as `sha256:HEX`; a host with another key is refused.
    host_key: Option<String>,
    /// With `host`: takes the key the host shows at first contact.
    #[serde(default)]
    trust_on_first_use: bool,
    /// `control` (may be Headquarters) and `execution` (runs Missions); both when left out.
    #[serde(default)]
    roles: Vec<String>,
    /// Its placement labels.
    #[serde(default)]
    labels: BTreeMap<String, String>,
    /// The address its own listener takes, `127.0.0.1:7081` when left out; on this machine a free port.
    listen: Option<String>,
    /// A directory on this Headquarters with the `bin` and `lib` of the release to put there; the release this
    /// Headquarters runs when left out. Needed when the host has another CPU or system.
    release: Option<String>,
    /// Only says what each step would do.
    #[serde(default)]
    dry_run: bool,
    /// Why, for a profile that holds it for a person's decision.
    reason: Option<String>,
    /// The request a person approved for this Station.
    request: Option<String>,
}

/// How an addition came out.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
enum Ending {
    /// It checks in now.
    Added,
    /// It checked in already; nothing was done.
    Unchanged,
    /// What a call without `dry_run` would do.
    Planned,
    /// A step failed; the same call goes on from there.
    Failed,
}

/// What an addition did, step by step.
#[derive(Debug, Serialize)]
struct Added<'a> {
    station: &'a str,
    result: Ending,
    #[serde(skip_serializing_if = "Option::is_none")]
    why: Option<String>,
    steps: Vec<ProvisionStep>,
    #[serde(skip_serializing_if = "Option::is_none")]
    report: Option<String>,
}

impl NewStation {
    fn check(&self) -> Result<(), String> {
        validate_station_id(&self.id).map_err(|error| error.to_string())?;
        if !ConfigScope::is_plain(&self.id) {
            return Err("a Station's ID has no / or \\ and is not . or ..".to_owned());
        }
        if self.host.is_some() == self.theater.is_some() {
            return Err(
                "name where the Station goes: host ([user@]host[:port]) or theater".to_owned(),
            );
        }
        self.listener().map(drop)
    }

    fn listener(&self) -> Result<Option<SocketAddr>, String> {
        self.listen
            .as_deref()
            .map(|text| {
                text.parse()
                    .map_err(|_| format!("listen {text:?} is not an IP address and port"))
            })
            .transpose()
    }

    /// `host` as an ssh login.
    fn login(&self, host: &str) -> Result<SshAccess, String> {
        let (user, address) = match host.rsplit_once('@') {
            Some((user, address)) => (Some(user), address),
            None => (None, host),
        };
        let (name, port) = match address
            .strip_prefix('[')
            .and_then(|rest| rest.split_once(']'))
        {
            Some((name, rest)) => (name, rest.strip_prefix(':')),
            None => match address.split_once(':') {
                // A bare IPv6 address has more colons, and no port.
                Some((name, port)) if !port.contains(':') => (name, Some(port)),
                _ => (address, None),
            },
        };
        if name.is_empty() || host.chars().any(|c| c.is_whitespace() || c.is_control()) {
            return Err(format!("host {host:?} is not [user@]host[:port]"));
        }
        let mut access = SshAccess::new(name);
        access.user = user.filter(|user| !user.is_empty()).map(str::to_owned);
        access.port = port
            .map(|port| {
                port.parse()
                    .map_err(|_| format!("host {host:?}: {port:?} is no port"))
            })
            .transpose()?;
        access.identity = self.identity.clone();
        access.host_key = self.host_key.clone();
        access.trust_on_first_use = self.trust_on_first_use;
        Ok(access)
    }

    /// What a person's decision covers.
    fn words(&self) -> Vec<String> {
        let mut words = vec![format!("station={}", self.id)];
        for (name, value) in [
            ("host", &self.host),
            ("station", &self.station),
            ("theater", &self.theater),
            ("identity", &self.identity),
            ("host_key", &self.host_key),
            ("listen", &self.listen),
            ("release", &self.release),
        ] {
            words.extend(value.iter().map(|value| format!("{name}={value}")));
        }
        if self.trust_on_first_use {
            words.push("trust_on_first_use".to_owned());
        }
        words.extend(self.roles.iter().map(|role| format!("role={role}")));
        words.extend(
            self.labels
                .iter()
                .map(|(name, value)| format!("label={name}={value}")),
        );
        words
    }
}

/// What `station_add` answers while the addition goes on.
#[derive(serde::Serialize)]
struct StillAdding {
    station: String,
    result: &'static str,
    next: &'static str,
}

impl AreaDesk {
    /// Adds a Station as M and answers within `[charges] heal_answer_wait`; an addition that takes
    /// longer goes on, and the next call for that Station reads how it ended. Blocks.
    pub(in crate::station::server) fn add_station(
        &self,
        new: NewStation,
    ) -> Result<String, String> {
        if !self.is_m() {
            return Err("only M's charge adds a Station".to_owned());
        }
        new.check()?;
        let within = self.state.station.limits().charges.heal_answer_wait.0;
        // An ID has no colon, so this is no Station's heal.
        let key = format!("add:{}:{}", new.dry_run, new.id);
        let id = new.id.clone();
        self.heals.answering(
            &key,
            within,
            {
                let desk = self.clone();
                move || desk.add_station_now(&new)
            },
            || StillAdding {
                station: id,
                result: "adding",
                next: "it goes on: call station_add for this Station again to read how it ended",
            },
        )
    }

    /// [`add_station`](Self::add_station), waited for to its end.
    pub(in crate::station::server) fn add_station_now(
        &self,
        new: &NewStation,
    ) -> Result<String, String> {
        self.admit()?;
        if new.id == self.state.station_id {
            return Err("this Headquarters is that Station".to_owned());
        }
        if let Some(held) = self.held_for(new)? {
            return Ok(fenced("station_add", &held));
        }
        let (theater, client) = match (&new.host, &new.theater) {
            (Some(host), _) => {
                let theater = Theater::new(
                    format!("add-{}", new.id),
                    TheaterAccess::Ssh(new.login(host)?),
                );
                let client = self
                    .state
                    .plugins
                    .theater_transport(&theater.id, &theater.access)?;
                (theater, Arc::new(client))
            }
            (None, theater) => {
                let station = new.station.as_deref().unwrap_or(&self.state.station_id);
                let (theater, client) = self.way_to(station, theater.as_deref())?;
                let theater =
                    theater.unwrap_or_else(|| Theater::new(station, TheaterAccess::Local));
                (theater, client)
            }
        };
        let limits = self.state.station.limits();
        let mut adding = Adding {
            desk: self,
            new,
            actor: self.actor(),
            theater,
            client,
            provision: limits.provision.clone(),
            node: limits.node.clone(),
            steps: Vec::new(),
        };
        let target = new.words().join(" ");
        if !new.dry_run {
            self.audit(BEGIN, None, &target)?;
        }
        let (result, why) = match adding.run() {
            Ok(ending) => (ending, None),
            Err(why) => (Ending::Failed, Some(why)),
        };
        let steps = adding.steps;
        if new.dry_run {
            let result = match result {
                Ending::Added => Ending::Planned,
                ending => ending,
            };
            return Ok(fenced(
                "station_add",
                &Added {
                    station: &new.id,
                    result,
                    why,
                    steps,
                    report: None,
                },
            ));
        }
        let ending = match (&result, &why) {
            (Ending::Added, _) => "added".to_owned(),
            (Ending::Unchanged, _) => "unchanged".to_owned(),
            (_, why) => format!("failed {}", why.as_deref().unwrap_or_default()),
        };
        self.audit(END, None, &format!("station={} {ending}", new.id))?;
        let report = if result == Ending::Added {
            Some(self.file_added(new, &steps)?)
        } else {
            None
        };
        Ok(fenced(
            "station_add",
            &Added {
                station: &new.id,
                result,
                why,
                steps,
                report,
            },
        ))
    }

    /// What the profile in force makes of adding `new`: `None` when it may go on, else the refusal or
    /// the one request filed for all of it. A dry run only runs commands that read.
    fn held_for(&self, new: &NewStation) -> Result<Option<Outcome>, String> {
        let policy = self.state.config.effective_policy();
        let verbs: &[&str] = if new.dry_run {
            &["exec"]
        } else {
            &["exec", "write", "install"]
        };
        let mut way = RepairWay::Take;
        for verb in verbs {
            match policy.judge_station_repair(verb)? {
                RepairWay::Take => {}
                RepairWay::Refuse(reason) => return Ok(Some(Outcome::Refused { reason })),
                held @ RepairWay::Decide(_) => way = held,
            }
        }
        self.hosts().gate(
            way,
            (&self.actor(), &new.id),
            ("install", &new.words()),
            new.reason.as_deref().unwrap_or_default(),
            new.request.as_deref(),
            None,
        )
    }

    fn file_added(&self, new: &NewStation, steps: &[ProvisionStep]) -> Result<String, String> {
        let failed = steps.iter().any(|step| step.status == StepStatus::Failed);
        let filing = ReportFiling {
            title: format!("Station {} was added, and checks in", new.id),
            text: format!(
                "What M did on the host, in order (each act is audited as station.host.act):\n{}",
                steps
                    .iter()
                    .map(|step| format!("- {}: {}", step.name, step.detail))
                    .collect::<Vec<_>>()
                    .join("\n")
            ),
            severity: Some(if failed { "warning" } else { "info" }.to_owned()),
            kind: Some(KIND.to_owned()),
            ..ReportFiling::default()
        };
        let notice = crate::station::server::charges::notice::Notice {
            filing,
            subject: Some(format!("{KIND}|{}|{}", ReportScope::M, new.id)),
            condition: None,
        };
        Ok(self.place_notice(notice, None)?.id)
    }
}

/// What the call says of the new Station's record; nothing for what it leaves out.
#[derive(Serialize)]
struct Given<'a> {
    #[serde(skip_serializing_if = "<[String]>::is_empty")]
    roles: &'a [String],
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    labels: &'a BTreeMap<String, String>,
}

/// The `station` record of the new Station: as it is stored, and as it is to be.
struct Record {
    stored: Option<StoredRecord>,
    wanted: StoredRecord,
    /// The service that runs the Station.
    unit: String,
    /// It may be elected Headquarters.
    headquarters: bool,
}

/// An addition under way.
struct Adding<'a> {
    desk: &'a AreaDesk,
    new: &'a NewStation,
    actor: String,
    theater: Theater,
    client: Arc<TransportClient>,
    provision: ProvisionLimits,
    node: NodeLimits,
    steps: Vec<ProvisionStep>,
}

impl Adding<'_> {
    /// Takes every step; `Err` is why it stopped, after the step that failed was noted.
    fn run(&mut self) -> Result<Ending, String> {
        let (facts, free_mb) = self.look()?;
        let seen = self.desk.last_seen(&self.new.id)?;
        let fresh = seen.is_some_and(|at| unix_now() - at < self.node.health_wait.0.as_secs_f64());
        let mut places = Places::of(&facts, None)?;
        let there = self.there(&places)?;
        if fresh {
            if there.is_none() {
                return Err(format!(
                    "Station {} checks in already, and not from this account of this host: choose another ID",
                    self.new.id
                ));
            }
            self.note("station", StepStatus::Ok, "it is here and checks in");
            return Ok(Ending::Unchanged);
        }
        let record = self.record(&facts, &mut places)?;
        self.store(&record)?;
        let release = self.deliver(&facts, &places, free_mb)?;
        let config = places.bootstrap();
        let program = match &release {
            Some(release) => format!("{}/{INCOMING}/{}/bin/ai6", places.install, release.id),
            None => format!("{}/{CURRENT}/bin/ai6", places.install),
        };
        // A Station that has checked in runs by a bootstrap file that works, whoever wrote it.
        if there.is_some() && seen.is_some() {
            self.note(
                "bootstrap file",
                StepStatus::Ok,
                format!("{config} is kept"),
            );
        } else {
            self.bootstrap(&facts, &places, there.flatten())?;
        }
        self.certify(&places, (&program, &config), record.headquarters)?;
        self.service(&places, &record.unit)?;
        self.start(&places, (&program, &config), release.as_ref(), seen)?;
        Ok(Ending::Added)
    }

    fn note(&mut self, name: &str, status: StepStatus, detail: impl Into<String>) {
        self.steps.push(ProvisionStep::new(name, status, detail));
    }

    /// Notes a step that failed and ends the addition with it.
    fn stop<T>(&mut self, name: &str, why: impl Into<String>) -> Result<T, String> {
        let why = why.into();
        self.note(name, StepStatus::Failed, why.clone());
        Err(format!("{name}: {why}"))
    }

    /// Does `call` on the host, its record written first.
    fn audited<T>(
        &self,
        verb: &str,
        argv: &[String],
        call: impl FnOnce() -> Result<T, String>,
    ) -> Result<T, String> {
        let sink = RegistrySink(Arc::clone(&self.desk.state.intake));
        let record = Act::new(&self.actor, &self.new.id, verb, argv)
            .target(self.new.host.as_deref().or(self.new.theater.as_deref()))
            .limit(self.node.command_audit_bytes as usize);
        act::audited(&sink, &record, call).map_err(|error| error.to_string())
    }

    fn exec(&self, argv: Vec<String>, timeout: Duration) -> Result<Output, String> {
        self.audited("exec", &argv.clone(), || run(&self.client, argv, timeout))
    }

    /// What the shell text `body` printed, given `arguments`.
    fn ask(&self, body: &str, arguments: &[&str]) -> Result<String, String> {
        let output = self.exec(
            script(body, arguments.iter().copied()),
            self.provision.command_timeout.0,
        )?;
        if output.code == Some(0) {
            Ok(String::from_utf8_lossy(&output.stdout.0).trim().to_owned())
        } else {
            Err(failure(&output))
        }
    }

    /// Puts a file on the host unless it is there. The record of a private one says only its path.
    fn put(&self, file: &Placing<'_>, bytes: Vec<u8>) -> Result<ProvisionStep, String> {
        let mut words = vec![file.destination.to_owned()];
        if file.mode != MODE_PRIVATE {
            words.push(format!("bytes={}", bytes.len()));
            words.push(format!("sha256={}", sha256_hex(&bytes)));
        }
        let step = self.audited("write", &words, || {
            Ok(place(&self.client, file, bytes, (false, &self.provision)))
        })?;
        if step.status == StepStatus::Failed {
            return Err(step.detail);
        }
        Ok(step)
    }

    /// The host looked over: what it is, and the megabytes free in the account's home.
    fn look(&mut self) -> Result<(Facts, Option<u64>), String> {
        let looked = self.looked();
        match looked {
            Ok((facts, free)) => {
                let room = free.map_or(String::new(), |free| format!(", {free} MB free"));
                self.note(
                    "host",
                    StepStatus::Ok,
                    format!("linux on {}, as {}{room}", facts.arch, facts.user),
                );
                Ok((facts, free))
            }
            Err(why) => self.stop("host", why),
        }
    }

    fn looked(&self) -> Result<(Facts, Option<u64>), String> {
        let words = ["probe".to_owned()];
        let report = self.audited("exec", &words, || {
            let capabilities = self.client.probe().map_err(|error| describe(&error))?;
            let report = probe(&self.client, &capabilities, &self.theater, &self.provision);
            match report.error {
                Some(error) => Err(error),
                None => Ok(report),
            }
        })?;
        match report.os.as_deref() {
            Some("linux") => {}
            os => {
                return Err(format!(
                    "it runs {}, and a Station is added to Linux hosts with systemd: set it up as docs/getting-started.md says",
                    os.unwrap_or("a system that cannot be told")
                ));
            }
        }
        let facts = Facts::parse(&self.ask(add::LOOK, &[])?);
        if !facts.systemd {
            return Err(
                "it has no systemd to run the Station's service: a container runs `ai6 serve` as its own program"
                    .to_owned(),
            );
        }
        Ok((facts, report.free_mb))
    }

    /// Whether the account has this Station's bootstrap file, with the listener it names. Another
    /// Station's stops the addition.
    #[allow(clippy::option_option)]
    fn there(&mut self, places: &Places) -> Result<Option<Option<SocketAddr>>, String> {
        let path = places.bootstrap();
        let text = match self.ask(SHOW, &[&path]) {
            Ok(text) if text.is_empty() => return Ok(None),
            Ok(text) => text,
            Err(why) => return self.stop("bootstrap file", why),
        };
        match add::station_of(&text) {
            Some((id, listen)) if id == self.new.id => Ok(Some(listen)),
            Some((id, _)) => self.stop(
                "bootstrap file",
                format!("{path} is Station {id}'s: this account runs one Station; sign in as another for a second"),
            ),
            None => self.stop(
                "bootstrap file",
                format!("{path} is there and names no Station: it is not replaced"),
            ),
        }
    }

    /// The `station` record as stored and as this host needs it, and `places` by the release directory
    /// it already names.
    fn record(&mut self, facts: &Facts, places: &mut Places) -> Result<Record, String> {
        let made = self.recorded(facts, places);
        match made {
            Ok(record) => Ok(record),
            Err(why) => self.stop("station record", why),
        }
    }

    fn recorded(&self, facts: &Facts, places: &mut Places) -> Result<Record, String> {
        let source = self
            .desk
            .state
            .config
            .provider()
            .ok_or("this Headquarters reads no configuration source")?;
        let stored_at = |scope: &ConfigScope| {
            source
                .definitions(ConfigRecord::Station, scope)
                .map(|found| {
                    found
                        .records
                        .into_iter()
                        .find(|(key, _)| key == ConfigRecord::SINGLETON_KEY)
                        .map(|(_, record)| record)
                })
                .map_err(|error| error.to_string())
        };
        let stored = stored_at(&ConfigScope::Station(self.new.id.clone()))?;
        // A Station's own record stands in the place of the one of every Station, so it starts as a copy of it.
        let mut wanted = match &stored {
            Some(record) => record.clone(),
            None => stored_at(&ConfigScope::Global)?.unwrap_or_default(),
        };
        let mut node = match wanted.get("node") {
            Some(table) => StoredRecord::from_value(table)?,
            None => StoredRecord::new(),
        };
        if stored.is_none() {
            // Those of the host the shared record was written for.
            for key in [
                "install_dir",
                "restart_request",
                "station_unit",
                "node_unit",
            ] {
                node.remove(key);
            }
            let given = StoredRecord::from_serde(&Given {
                roles: &self.new.roles,
                labels: &self.new.labels,
            })?;
            for key in ["roles", "labels"] {
                if let Some(value) = given.get(key) {
                    wanted.insert(key, value.clone());
                }
            }
        }
        match node.get_str("install_dir").map(str::to_owned) {
            Some(held) => *places = Places::of(facts, Some(held))?,
            None => node.insert("install_dir", places.install.as_str()),
        }
        if places.user_units {
            node.insert("user_units", true);
        } else {
            node.remove("user_units");
        }
        let unit = node.get_str("station_unit").unwrap_or(UNIT).to_owned();
        wanted.insert("node", node.value().clone());
        let runtime: StationRuntime = wanted.read()?;
        runtime.validate()?;
        Ok(Record {
            stored,
            headquarters: runtime
                .roles
                .is_none_or(|roles| roles.iter().any(|role| role == "control")),
            wanted,
            unit,
        })
    }

    fn store(&mut self, record: &Record) -> Result<(), String> {
        let name = "station record";
        if record.stored.as_ref() == Some(&record.wanted) {
            self.note(name, StepStatus::Ok, "it is kept");
            return Ok(());
        }
        let what = if record.stored.is_some() {
            "where its releases and its service are"
        } else {
            "its roles, labels, and where its releases and its service are"
        };
        if self.new.dry_run {
            self.note(name, StepStatus::WouldChange, format!("would store {what}"));
            return Ok(());
        }
        let Some(source) = self.desk.state.config.provider() else {
            return self.stop(name, "this Headquarters reads no configuration source");
        };
        match source.put_if(
            ConfigRecord::Station,
            &ConfigScope::Station(self.new.id.clone()),
            ConfigRecord::SINGLETON_KEY,
            record.stored.as_ref(),
            &record.wanted,
        ) {
            Ok(_) => {
                self.note(name, StepStatus::Changed, format!("stored {what}"));
                Ok(())
            }
            Err(error) if error.kind() == RosterErrorKind::ReadOnly => self.stop(
                name,
                format!(
                    "the configuration is a directory of files, which nothing here writes: put this [station] table in \
                     stations/{}/station.toml and call again: {}",
                    self.new.id, record.wanted
                ),
            ),
            Err(error) => self.stop(name, error.to_string()),
        }
    }

    /// Puts the release where the host installs it from; `None` when the host has one to run.
    fn deliver(
        &mut self,
        facts: &Facts,
        places: &Places,
        free_mb: Option<u64>,
    ) -> Result<Option<Release>, String> {
        let name = "release";
        let link = format!("{}/{CURRENT}", places.install);
        let current = match self.ask(NAMED, &[&link]) {
            Ok(current) => current,
            Err(why) => return self.stop(name, why),
        };
        if !current.is_empty() && self.new.release.is_none() {
            self.note(name, StepStatus::Ok, format!("{current} is installed"));
            return Ok(None);
        }
        let release = match (&self.new.release, &self.desk.state.station.bootstrap) {
            (Some(dir), _) => Release::in_dir(Path::new(dir)),
            (None, own) => Release::running(
                &own.as_ref()
                    .map(|own| own.value.station.plugins.scan_paths())
                    .unwrap_or_default(),
            ),
        };
        let release = match release {
            Ok(release) => release,
            Err(why) => return self.stop(name, why),
        };
        if release.id == current {
            self.note(name, StepStatus::Ok, format!("{current} is installed"));
            return Ok(None);
        }
        if let Some(why) = release.misfit(&facts.arch) {
            return self.stop(name, why);
        }
        let megabytes = release.size().div_ceil(1024 * 1024);
        // The install copies what was delivered before it removes it.
        if let Some(free) = free_mb.filter(|free| *free < megabytes * 2) {
            return self.stop(
                name,
                format!("it needs {} MB and {free} are free", megabytes * 2),
            );
        }
        let what = format!(
            "{} ({} files, {megabytes} MB)",
            release.id,
            release.files.len()
        );
        if self.new.dry_run {
            self.note(
                name,
                StepStatus::WouldChange,
                format!("would copy {what} and install it in {}", places.install),
            );
            return Ok(Some(release));
        }
        let mut copied = 0;
        for (file, source) in &release.files {
            let destination = format!("{}/{INCOMING}/{}/{}", places.install, release.id, file.path);
            let placed = std::fs::read(source)
                .map_err(|error| format!("{}: {error}", source.display()))
                .and_then(|bytes| {
                    self.put(
                        &Placing {
                            name,
                            source: &source.display().to_string(),
                            destination: &destination,
                            mode: if file.executable {
                                MODE_PROGRAM
                            } else {
                                MODE_SHARED
                            },
                        },
                        bytes,
                    )
                });
            match placed {
                Ok(step) => copied += usize::from(step.status == StepStatus::Changed),
                Err(why) => return self.stop(name, why),
            }
        }
        let status = if copied == 0 {
            StepStatus::Ok
        } else {
            StepStatus::Changed
        };
        self.note(name, status, format!("{what}: {copied} files copied"));
        Ok(Some(release))
    }

    /// Writes the bootstrap file, last of all the files it names.
    fn bootstrap(
        &mut self,
        facts: &Facts,
        places: &Places,
        listened: Option<SocketAddr>,
    ) -> Result<(), String> {
        let name = "bootstrap file";
        let path = places.bootstrap();
        let state = &self.desk.state;
        let Some(own) = &state.station.bootstrap else {
            return self.stop(
                name,
                "this Headquarters did not start from a bootstrap file",
            );
        };
        #[cfg(feature = "publisher")]
        let gateway = state.publisher.as_ref().map(|publisher| {
            let (origin, token, _) = publisher.link();
            Gateway {
                origin,
                token: token.into(),
            }
        });
        #[cfg(not(feature = "publisher"))]
        let gateway: Option<Gateway> = None;
        let here = facts.is_here();
        let listen = match self.new.listener()?.or(listened) {
            // The usual port is this Station's own on this machine.
            None if here => std::net::TcpListener::bind("127.0.0.1:0")
                .and_then(|free| free.local_addr())
                .ok(),
            listen => listen,
        };
        let written =
            match add::write_bootstrap(own, gateway.as_ref(), places, (&self.new.id, listen), here)
            {
                Ok(written) => written,
                Err(why) => return self.stop(name, why),
            };
        let mut said = vec![format!(
            "{path} with {} files it names",
            written.carried.len()
        )];
        said.extend(
            written
                .unpublished
                .map(|why| format!("it will not publish to Universal Exports: {why}")),
        );
        let said = said.join("; ");
        if self.new.dry_run {
            self.note(name, StepStatus::WouldChange, format!("would write {said}"));
            return Ok(());
        }
        let result = self
            .ask(DIRECTORIES, &[&places.config, &places.state])
            .and_then(|_| {
                let mut changed = false;
                let own_file = (add::file_name(), written.text.as_bytes());
                let files = written
                    .carried
                    .iter()
                    .map(|file| (file.name, &file.bytes[..]))
                    .chain(std::iter::once(own_file));
                for (file, bytes) in files {
                    let step = self.put(
                        &Placing {
                            name,
                            source: "this Headquarters",
                            destination: &format!("{}/{file}", places.config),
                            mode: MODE_PRIVATE,
                        },
                        bytes.to_vec(),
                    )?;
                    changed |= step.status == StepStatus::Changed;
                }
                Ok(changed)
            });
        match result {
            Ok(changed) => {
                let status = if changed {
                    StepStatus::Changed
                } else {
                    StepStatus::Ok
                };
                self.note(name, status, said);
                Ok(())
            }
            Err(why) => self.stop(name, why),
        }
    }

    /// Gives the Station this Headquarters' trust and a certificate M's key signs for the keys it made.
    fn certify(
        &mut self,
        places: &Places,
        (program, config): (&str, &str),
        headquarters: bool,
    ) -> Result<(), String> {
        let name = "certificate";
        let trust = match self.trust() {
            Ok(trust) => trust,
            Err(why) => return self.stop(name, why),
        };
        if trust.roots.is_empty() {
            self.note(
                name,
                StepStatus::Ok,
                "no root is pinned here, so Stations hold none",
            );
            return Ok(());
        }
        let certificate = format!("{}/{CERTIFICATE_FILE}", places.state);
        match self.ask(SHOW, &[&certificate]) {
            Ok(held) if held.is_empty() => {}
            Ok(_) => {
                self.note(name, StepStatus::Ok, format!("{certificate} is kept"));
                return Ok(());
            }
            Err(why) => return self.stop(name, why),
        }
        let kind = if headquarters {
            "a Station that may be Headquarters"
        } else {
            "a Station"
        };
        if self.new.dry_run {
            self.note(
                name,
                StepStatus::WouldChange,
                format!("would certify the keys the host makes, as those of {kind}"),
            );
            return Ok(());
        }
        match self.certified(places, &trust, (program, config), headquarters) {
            Ok(()) => {
                self.note(
                    name,
                    StepStatus::Changed,
                    format!("certified the keys the host made, as those of {kind}"),
                );
                Ok(())
            }
            Err(why) => self.stop(name, why),
        }
    }

    fn trust(&self) -> Result<TrustFile, String> {
        let Some(own) = &self.desk.state.station.bootstrap else {
            return Ok(TrustFile::default());
        };
        let dir = own.identity_dir().map_err(|error| error.to_string())?;
        TrustFile::open(&dir.join(TRUST_FILE)).map_err(|error| error.to_string())
    }

    fn certified(
        &self,
        places: &Places,
        trust: &TrustFile,
        (program, config): (&str, &str),
        headquarters: bool,
    ) -> Result<(), String> {
        let argv = [program, "secret-trust", "station-keys", "--config", config]
            .map(str::to_owned)
            .to_vec();
        let output = self.exec(argv, self.provision.command_timeout.0)?;
        if output.code != Some(0) {
            return Err(failure(&output));
        }
        let keys = StationKeys::parse(&String::from_utf8_lossy(&output.stdout.0))
            .filter(|keys| keys.station == self.new.id)
            .ok_or("the host's `ai6` did not say this Station's keys")?;
        let state = &self.desk.state;
        let vault = state
            .station
            .credentials
            .accounts
            .logins
            .vault()
            .ok_or("this Headquarters has no vault, which holds M's key")?;
        let held = vault.certify_new_station(&keys, headquarters, unix_now())?;
        let mut trust = trust.clone();
        // A file of this host's.
        trust.signer_file = None;
        let trust = crate::station::state_encoding::encode(&trust).map_err(|e| e.to_string())?;
        for (file, bytes) in [
            (TRUST_FILE, trust),
            (CERTIFICATE_FILE, held.to_json().into_bytes()),
        ] {
            self.put(
                &Placing {
                    name: "certificate",
                    source: "this Headquarters",
                    destination: &format!("{}/{file}", places.state),
                    mode: MODE_PRIVATE,
                },
                bytes,
            )?;
        }
        Ok(())
    }

    /// Writes the unit and has it start at boot, and for an account's own unit while nobody is signed in.
    fn service(&mut self, places: &Places, unit: &str) -> Result<(), String> {
        let name = "service";
        let path = places.unit(unit);
        if self.new.dry_run {
            self.note(
                name,
                StepStatus::WouldChange,
                format!("would write {path} and enable it"),
            );
            return Ok(());
        }
        let result = self
            .put(
                &Placing {
                    name,
                    source: "this Headquarters",
                    destination: &path,
                    mode: MODE_SHARED,
                },
                places.unit_text(&self.new.id).into_bytes(),
            )
            .and_then(|step| {
                let changed = step.status == StepStatus::Changed;
                let whose = if places.user_units { "user" } else { "system" };
                let file = if changed { "new" } else { "same" };
                let said = self.ask(ENABLE, &[whose, unit, file])?;
                Ok(changed || !said.is_empty())
            });
        match result {
            Ok(true) => self.note(name, StepStatus::Changed, format!("{path} is enabled")),
            Ok(false) => self.note(name, StepStatus::Ok, format!("{path} is enabled")),
            Err(why) => return self.stop(name, why),
        }
        if places.user_units {
            let name = "service without a login";
            match self.ask(LINGER, &[]) {
                Ok(said) if said.is_empty() => {
                    self.note(name, StepStatus::Ok, "the account's services keep running");
                }
                Ok(_) => self.note(
                    name,
                    StepStatus::Changed,
                    "the account's services now keep running",
                ),
                // The Station runs all the same, for as long as the account is signed in.
                Err(why) => self.note(
                    name,
                    StepStatus::Failed,
                    format!(
                        "the Station stops when the account signs out, until root runs `loginctl enable-linger` for it: {why}"
                    ),
                ),
            }
        }
        Ok(())
    }

    /// Installs the delivered release, or restarts the one that is there, and waits for a check-in
    /// after `seen`.
    fn start(
        &mut self,
        places: &Places,
        (program, config): (&str, &str),
        release: Option<&Release>,
        seen: Option<f64>,
    ) -> Result<(), String> {
        let name = "start";
        let wait = self.node.health_wait.0;
        if self.new.dry_run {
            self.note(
                name,
                StepStatus::WouldChange,
                format!(
                    "would start the Station and wait {}s for it to check in",
                    wait.as_secs()
                ),
            );
            return Ok(());
        }
        let started = match release {
            Some(release) => self.install(places, (program, config), release),
            None => self
                .repair((program, config), "exec", &["restart"])
                .map(drop),
        };
        let since = seen.unwrap_or(f64::NEG_INFINITY);
        let up = started.and_then(|()| {
            if self
                .desk
                .checks_in_after(&self.new.id, since, (wait, HEALTH_POLL))?
            {
                Ok(())
            } else {
                Err(format!(
                    "the Station did not check in within {}s",
                    wait.as_secs()
                ))
            }
        });
        match up {
            Ok(()) => {
                self.note(name, StepStatus::Changed, "the Station runs and checks in");
                Ok(())
            }
            Err(why) => {
                // After an install the program is where the release went.
                let installed = format!("{}/{CURRENT}/bin/ai6", places.install);
                let log = self
                    .repair(
                        (&installed, config),
                        "exec",
                        &["logs", "--lines", LOG_LINES],
                    )
                    .ok()
                    .and_then(|output| match serde_json::from_slice(&output.stdout.0) {
                        Ok(NodeReport::Logs(logs)) => Some(format!("; its log:\n{}", logs.text)),
                        _ => None,
                    })
                    .unwrap_or_default();
                self.stop(name, format!("{why}{log}"))
            }
        }
    }

    /// The host's own `ai6 theater repair` with `words`.
    fn repair(
        &self,
        (program, config): (&str, &str),
        verb: &str,
        words: &[&str],
    ) -> Result<Output, String> {
        let mut argv = vec![
            program.to_owned(),
            "theater".to_owned(),
            "repair".to_owned(),
        ];
        argv.extend(words.iter().map(|word| (*word).to_owned()));
        argv.extend(["--config".to_owned(), config.to_owned()]);
        // An install that does not come up waits once and starts the release before.
        let timeout = self
            .node
            .health_wait
            .0
            .saturating_add(self.node.host_wait.0);
        let output = self.audited(verb, &argv.clone(), || run(&self.client, argv, timeout))?;
        if output.code == Some(0) || !output.stdout.0.is_empty() {
            Ok(output)
        } else {
            Err(failure(&output))
        }
    }

    fn install(&self, places: &Places, at: (&str, &str), release: &Release) -> Result<(), String> {
        let manifest = release.manifest()?;
        let digest = sha256_hex(&manifest);
        let path = format!("{}/{INCOMING}/{}.json", places.install, release.id);
        self.put(
            &Placing {
                name: "release",
                source: "this Headquarters",
                destination: &path,
                mode: MODE_SHARED,
            },
            manifest,
        )?;
        let output = self.repair(
            at,
            "install",
            &[
                "install",
                &release.id,
                "--manifest",
                &path,
                "--manifest-sha256",
                &digest,
            ],
        )?;
        match serde_json::from_slice(&output.stdout.0) {
            Ok(NodeReport::Install(moved)) if moved.ok => {
                // The install keeps a copy of its own.
                let _ = self.ask("rm -f \"$1\"\n", &[&path]);
                Ok(())
            }
            Ok(NodeReport::Install(moved)) => Err(moved
                .reason
                .unwrap_or_else(|| "the release was not installed".to_owned())),
            _ => Err(failure(&output)),
        }
    }
}
