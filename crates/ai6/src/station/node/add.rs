// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! What a new Station's host is given: where things go there, the release, the bootstrap file with the secrets it
//! names, and the service.
//!
//! This is the half that knows no Station: it reads what Headquarters runs with and writes texts. Who may add a
//! Station, the acts on its host and their order are M's (`station_add`). The release is laid out, installed and
//! restarted by [`repair`](super::repair) on the host itself.

use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::net::SocketAddr;
use std::path::{Path, PathBuf};

use serde::Serialize;
use sha2::{Digest, Sha256};
use zeroize::Zeroizing;

use super::repair::{Manifest, ManifestFile};
use crate::bootstrap::format::{self, Format};
use crate::bootstrap::{Bootstrap, FILE_NAME, Located, SecretRef, is_sql_location};

/// The programs of a release.
const PROGRAMS: [&str; 3] = ["ai6", "ai6ctl", "universal-exports"];

/// Prints what a host is, one tab-separated fact a line.
pub(crate) const LOOK: &str = r#"printf 'arch\t%s\n' "$(uname -m)"
printf 'uid\t%s\n' "$(id -u)"
printf 'user\t%s\n' "$(id -un)"
printf 'home\t%s\n' "$HOME"
printf 'machine\t%s\n' "$(cat /etc/machine-id 2>/dev/null)"
command -v systemctl >/dev/null 2>&1 && printf 'systemd\tyes\n'
exit 0
"#;

/// What a host is.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Facts {
    /// The CPU, as Rust names it.
    pub arch: String,
    pub root: bool,
    pub user: String,
    pub home: String,
    /// Its `/etc/machine-id`, empty when it has none.
    pub machine: String,
    pub systemd: bool,
}

impl Facts {
    /// Reads what [`LOOK`] printed.
    pub(crate) fn parse(text: &str) -> Self {
        let facts: BTreeMap<&str, &str> = text
            .lines()
            .filter_map(|line| line.split_once('\t'))
            .map(|(name, value)| (name, value.trim()))
            .collect();
        let of = |name: &str| facts.get(name).copied().unwrap_or_default().to_owned();
        Self {
            arch: match of("arch").as_str() {
                "arm64" => "aarch64".to_owned(),
                "amd64" => "x86_64".to_owned(),
                arch => arch.to_owned(),
            },
            root: of("uid") == "0",
            user: of("user"),
            home: of("home"),
            machine: of("machine"),
            systemd: of("systemd") == "yes",
        }
    }

    /// Whether it is the machine this process runs on.
    pub(crate) fn is_here(&self) -> bool {
        !self.machine.is_empty()
            && std::fs::read_to_string("/etc/machine-id")
                .is_ok_and(|own| own.trim() == self.machine)
    }
}

/// Where a Station's things go on its host: the system's directories for root, the account's own for another.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Places {
    /// `[node] install_dir`.
    pub install: String,
    /// The directory of the bootstrap file.
    pub config: String,
    /// The state directory, which holds the keys too.
    pub state: String,
    /// The directory of the service units.
    pub units: String,
    /// Whether the units are the account's own.
    pub user_units: bool,
}

impl Places {
    /// The places on a host that is as `facts` say; `install` is where its record already has the releases.
    ///
    /// # Errors
    ///
    /// A path a service unit cannot hold as it is.
    pub(crate) fn of(facts: &Facts, install: Option<String>) -> Result<Self, String> {
        let home = facts.home.trim_end_matches('/');
        let places = if facts.root {
            Self {
                install: install.unwrap_or_else(|| "/opt/ai6".to_owned()),
                config: "/etc/ai6".to_owned(),
                state: "/var/lib/ai6".to_owned(),
                units: "/etc/systemd/system".to_owned(),
                user_units: false,
            }
        } else {
            Self {
                install: install.unwrap_or_else(|| format!("{home}/.local/share/ai6")),
                config: format!("{home}/.config/ai6"),
                state: format!("{home}/.local/state/AI6"),
                units: format!("{home}/.config/systemd/user"),
                user_units: true,
            }
        };
        for path in [&places.install, &places.config, &places.state] {
            let plain = path.starts_with('/')
                && path
                    .chars()
                    .all(|c| !c.is_control() && !matches!(c, '"' | '\\' | '%' | '$'));
            if !plain {
                return Err(format!(
                    "{path:?} cannot be a Station's directory: it is not absolute, or has a character a service unit reads as its own"
                ));
            }
        }
        Ok(places)
    }

    /// The bootstrap file.
    pub(crate) fn bootstrap(&self) -> String {
        format!("{}/{FILE_NAME}", self.config)
    }

    /// The unit file of the service `unit`.
    pub(crate) fn unit(&self, unit: &str) -> String {
        format!("{}/{unit}", self.units)
    }

    /// The service that runs `station` from the release `current` names.
    pub(crate) fn unit_text(&self, station: &str) -> String {
        format!(
            "[Unit]\nDescription=AI6 Station {station}\nWants=network-online.target\nAfter=network-online.target\n\n\
             [Service]\nExecStart=\"{}/{}/bin/ai6\" serve --config \"{}\"\nRestart=always\nRestartSec=5\n\n\
             [Install]\nWantedBy={}\n",
            self.install,
            super::repair::CURRENT,
            self.bootstrap(),
            if self.user_units {
                "default.target"
            } else {
                "multi-user.target"
            },
        )
    }
}

/// A file that goes to the new host, readable by the Station's account alone.
pub(crate) struct Carried {
    /// Its name in the directory of the bootstrap file.
    pub name: &'static str,
    pub bytes: Zeroizing<Vec<u8>>,
}

/// The Universal Exports a Station publishes to, and the token it does so with.
#[derive(Clone)]
pub(crate) struct Gateway {
    pub origin: url::Url,
    pub token: Zeroizing<String>,
}

/// The bootstrap file of a new Station.
pub(crate) struct Written {
    pub text: Zeroizing<String>,
    /// The files it names, to put there before it.
    pub carried: Vec<Carried>,
    /// Why the Station will not publish to Universal Exports, when it will not.
    pub unpublished: Option<&'static str>,
}

/// `[provider]` and `[registry]` as they are written.
#[derive(Serialize, Default)]
struct Opened {
    #[serde(skip_serializing_if = "Option::is_none")]
    location: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    password: Option<FileSecret>,
    /// Every Station that takes turns as Headquarters has the same one.
    #[serde(skip_serializing_if = "Option::is_none")]
    headquarters_lease: Option<crate::bounds::Seconds>,
}

#[derive(Serialize)]
struct FileSecret {
    provider: &'static str,
    key: String,
}

#[derive(Serialize)]
struct OwnTable<'a> {
    id: &'a str,
    state_dir: &'a str,
    #[serde(skip_serializing_if = "Option::is_none")]
    listen: Option<String>,
}

#[derive(Serialize)]
struct UnexTable {
    url: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    ca_file: Option<String>,
    station_token: FileSecret,
}

#[derive(Serialize)]
struct FileText<'a> {
    provider: Opened,
    #[serde(skip_serializing_if = "Option::is_none")]
    registry: Option<Opened>,
    station: OwnTable<'a>,
    #[serde(skip_serializing_if = "Option::is_none")]
    unex: Option<UnexTable>,
}

/// Writes the files one table's location and password need.
struct Carrying<'a> {
    places: &'a Places,
    here: bool,
    carried: Vec<Carried>,
}

impl Carrying<'_> {
    fn secret(&mut self, name: &'static str, value: &str) -> FileSecret {
        self.file(name, value.as_bytes().to_vec());
        FileSecret {
            provider: "file",
            key: format!("{}/{name}", self.places.config),
        }
    }

    fn file(&mut self, name: &'static str, bytes: Vec<u8>) -> String {
        self.carried.push(Carried {
            name,
            bytes: Zeroizing::new(bytes),
        });
        format!("{}/{name}", self.places.config)
    }

    /// `location` as the new host opens it, with the password `password` reads.
    fn opened(
        &mut self,
        table: &str,
        location: &str,
        password: Option<&SecretRef>,
        names: [&'static str; 4],
    ) -> Result<Opened, String> {
        let [password_file, root, certificate, key] = names;
        let mut location = location.to_owned();
        if location.contains("://") {
            let mut url = url::Url::parse(&location)
                .map_err(|_| format!("[{table}] location is no URL this can carry"))?;
            if !self.here && is_loopback(&url) {
                return Err(format!(
                    "[{table}] location names this Headquarters' own loopback, which another host cannot reach: name the \
                     database by an address both reach"
                ));
            }
            let mut pairs: Vec<(String, String)> = url
                .query_pairs()
                .map(|(name, value)| (name.into_owned(), value.into_owned()))
                .collect();
            for (name, value) in &mut pairs {
                let as_file = match name.as_str() {
                    "sslrootcert" => root,
                    "sslcert" => certificate,
                    "sslkey" => key,
                    _ => continue,
                };
                // `sslrootcert=system` names no file.
                if !Path::new(value.as_str()).is_absolute() {
                    continue;
                }
                let bytes = std::fs::read(value.as_str())
                    .map_err(|error| format!("[{table}] location, {name}: {error}"))?;
                *value = self.file(as_file, bytes);
            }
            if !pairs.is_empty() {
                url.query_pairs_mut().clear().extend_pairs(&pairs);
            }
            location = url.to_string();
        } else if !self.here {
            return Err(format!(
                "[{table}] location is a file or directory of this Headquarters, which another host cannot open: Stations on \
                 several hosts share a PostgreSQL database"
            ));
        }
        let password = password
            .map(|reference| {
                let value = reference
                    .read()
                    .map_err(|error| format!("[{table}] password: {error}"))?;
                Ok::<_, String>(self.secret(password_file, &value))
            })
            .transpose()?;
        Ok(Opened {
            location: Some(location),
            password,
            headquarters_lease: None,
        })
    }
}

fn is_loopback(url: &url::Url) -> bool {
    match url.host() {
        Some(url::Host::Ipv4(address)) => address.is_loopback(),
        Some(url::Host::Ipv6(address)) => address.is_loopback(),
        Some(url::Host::Domain(name)) => {
            // A scheme the URL standard does not know keeps an address as a name.
            name == "localhost"
                || name
                    .parse::<std::net::IpAddr>()
                    .is_ok_and(|address| address.is_loopback())
        }
        None => true,
    }
}

/// The bootstrap file of `station` at `places`: the configuration and the Registry `own` opens, and `gateway`. `here`
/// says the host is this machine, whose loopback both reach.
///
/// # Errors
///
/// A location another host cannot open, or a file or secret `own` names that cannot be read. No message holds a value.
pub(crate) fn write_bootstrap(
    own: &Located<Bootstrap>,
    gateway: Option<&Gateway>,
    places: &Places,
    (station, listen): (&str, Option<SocketAddr>),
    here: bool,
) -> Result<Written, String> {
    let mut carrying = Carrying {
        places,
        here,
        carried: Vec::new(),
    };
    let value = &own.value;
    let location = own.provider_location().map_err(|error| error.to_string())?;
    let provider = carrying.opened(
        "provider",
        &location,
        value.provider.password.as_ref(),
        [
            "db-password",
            "db-ca.pem",
            "db-client.pem",
            "db-client.key.pem",
        ],
    )?;
    // A database that holds the configuration holds the Registry too, unless a table says otherwise.
    let kept = own.registry_location().map_err(|error| error.to_string())?;
    let mut registry = if is_sql_location(&location) && kept == location {
        Opened::default()
    } else {
        carrying.opened(
            "registry",
            &kept,
            own.registry_password(),
            [
                "registry-password",
                "registry-ca.pem",
                "registry-client.pem",
                "registry-client.key.pem",
            ],
        )?
    };
    registry.headquarters_lease = value.registry.headquarters_lease;
    let mut unpublished = None;
    let unex = match gateway {
        None => {
            unpublished = Some("this Headquarters publishes to no Universal Exports");
            None
        }
        Some(gateway) if !here && is_loopback(&gateway.origin) => {
            unpublished = Some(
                "Universal Exports answers on this Headquarters' own loopback only: give its public origin as [unex] url",
            );
            None
        }
        Some(gateway) => {
            let ca_file = value
                .unex
                .ca_file
                .as_ref()
                .map(|path| {
                    std::fs::read(path)
                        .map(|bytes| carrying.file("unex-ca.pem", bytes))
                        .map_err(|error| format!("[unex] ca_file: {error}"))
                })
                .transpose()?;
            Some(UnexTable {
                url: gateway.origin.to_string(),
                ca_file,
                station_token: carrying.secret("station-token", &gateway.token),
            })
        }
    };
    let text = format::to_string(
        Format::Toml,
        &FileText {
            provider,
            registry: (registry.location.is_some() || registry.headquarters_lease.is_some())
                .then_some(registry),
            station: OwnTable {
                id: station,
                state_dir: &places.state,
                listen: listen.map(|address| address.to_string()),
            },
            unex,
        },
    )
    .map_err(|error| error.to_string())?;
    Ok(Written {
        text: Zeroizing::new(text),
        carried: carrying.carried,
        unpublished,
    })
}

/// The bootstrap file's name.
pub(crate) const fn file_name() -> &'static str {
    FILE_NAME
}

/// The Station the bootstrap file `text` is for, and the listener it names.
pub(crate) fn station_of(text: &str) -> Option<(String, Option<SocketAddr>)> {
    let value: Bootstrap = format::read(Path::new(FILE_NAME), text).ok()?;
    Some((value.station.id?, value.station.listen))
}

/// A release to deliver: every file with where it is here.
#[derive(Debug)]
pub(crate) struct Release {
    pub id: String,
    pub files: Vec<(ManifestFile, PathBuf)>,
}

impl Release {
    /// The release in `dir`, which has `bin` and `lib` as an install keeps them.
    ///
    /// # Errors
    ///
    /// A directory or file that cannot be read, or no `bin/ai6` there.
    pub(crate) fn in_dir(dir: &Path) -> Result<Self, String> {
        let mut found = BTreeMap::new();
        for part in ["bin", "lib"] {
            let from = dir.join(part);
            if from.is_dir() {
                walk(&from, part, &mut found)?;
            }
        }
        Self::of(found).map_err(|error| format!("{}: {error}", dir.display()))
    }

    /// The release this program runs from: the programs beside it, and the provider libraries of `libraries`, which are
    /// put where a program looks for them when no setting says.
    ///
    /// # Errors
    ///
    /// A file that cannot be read, or a program that is not `ai6`.
    pub(crate) fn running(libraries: &[PathBuf]) -> Result<Self, String> {
        let program = std::env::current_exe().map_err(|error| error.to_string())?;
        let bin = program.parent().ok_or("this program has no directory")?;
        let mut found = BTreeMap::new();
        for name in PROGRAMS {
            let path = bin.join(format!("{name}{}", std::env::consts::EXE_SUFFIX));
            if path.is_file() {
                found.insert(format!("bin/{name}{}", std::env::consts::EXE_SUFFIX), path);
            }
        }
        let is_library = |path: &Path| {
            path.is_file()
                && path
                    .to_string_lossy()
                    .ends_with(std::env::consts::DLL_SUFFIX)
        };
        for path in libraries {
            let held = if path.is_dir() {
                std::fs::read_dir(path)
                    .map_err(|error| format!("{}: {error}", path.display()))?
                    .flatten()
                    .map(|entry| entry.path())
                    .collect()
            } else {
                vec![path.clone()]
            };
            for library in held.into_iter().filter(|path| is_library(path)) {
                if let Some(name) = library.file_name().and_then(|name| name.to_str()) {
                    found
                        .entry(format!("lib/ai6/{name}"))
                        .or_insert_with(|| library.clone());
                }
            }
        }
        Self::of(found)
    }

    fn of(found: BTreeMap<String, PathBuf>) -> Result<Self, String> {
        if !found.contains_key("bin/ai6") && !found.contains_key("bin/ai6.exe") {
            return Err(
                "no bin/ai6: name a directory that holds a release's bin and lib".to_owned(),
            );
        }
        let mut names = Sha256::new();
        let mut files = Vec::new();
        for (path, source) in found {
            let bytes =
                std::fs::read(&source).map_err(|error| format!("{}: {error}", source.display()))?;
            let digest = super::repair::sha256_hex(&bytes);
            names.update(format!("{digest}  {path}\n"));
            files.push((
                ManifestFile::new(path.clone(), digest, path.starts_with("bin/")),
                source,
            ));
        }
        let whole = data_encoding::HEXLOWER.encode(&names.finalize());
        Ok(Self {
            // Two deliveries of the same files are the same release.
            id: format!("{}-{}", env!("CARGO_PKG_VERSION"), &whole[..12]),
            files,
        })
    }

    /// Bytes of all its files.
    pub(crate) fn size(&self) -> u64 {
        self.files
            .iter()
            .filter_map(|(_, source)| std::fs::metadata(source).ok())
            .map(|found| found.len())
            .sum()
    }

    /// The manifest `ai6 theater repair install` checks it by.
    pub(crate) fn manifest(&self) -> Result<Vec<u8>, String> {
        let files = self.files.iter().map(|(file, _)| file.clone()).collect();
        serde_json::to_vec(&Manifest::new(self.id.clone(), files))
            .map_err(|error| error.to_string())
    }

    /// Why its `ai6` does not run on a Linux host of `arch`; `None` when it does.
    pub(crate) fn misfit(&self, arch: &str) -> Option<String> {
        let (_, program) = self
            .files
            .iter()
            .find(|(file, _)| file.path.starts_with("bin/ai6"))?;
        let mut head = [0_u8; 20];
        let read = std::fs::File::open(program)
            .and_then(|mut file| std::io::Read::read_exact(&mut file, &mut head));
        let built = match (read, &head[..4], u16::from_le_bytes([head[18], head[19]])) {
            (Ok(()), b"\x7fELF", 0x3e) => "x86_64",
            (Ok(()), b"\x7fELF", 0xb7) => "aarch64",
            (Ok(()), b"\x7fELF", _) => "another CPU",
            _ => "another system",
        };
        (built != arch).then(|| {
            let mut said = String::new();
            let _ = write!(
                said,
                "the release here is for {built} and the host runs linux on {arch}: give `release`, a directory on this \
                 Headquarters with the bin and lib of a build for it"
            );
            said
        })
    }
}

/// Every file under `dir`, by its path in the release.
fn walk(dir: &Path, prefix: &str, found: &mut BTreeMap<String, PathBuf>) -> Result<(), String> {
    let entries = std::fs::read_dir(dir).map_err(|error| format!("{}: {error}", dir.display()))?;
    for entry in entries {
        let path = entry
            .map_err(|error| format!("{}: {error}", dir.display()))?
            .path();
        let name = path
            .file_name()
            .and_then(|name| name.to_str())
            .ok_or_else(|| format!("{} is not named in UTF-8", path.display()))?;
        let relative = format!("{prefix}/{name}");
        if path.is_dir() {
            walk(&path, &relative, found)?;
        } else {
            found.insert(relative, path);
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests;
