use ai6::station::settings_status::{log, log_line};
use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::sync::Arc;
use std::time::Duration;

use ai6::bootstrap::{Bootstrap, Located, SecretRef, is_sql_location};
use ai6::station::identity;
use ai6::station::pairing_wire::{DeskDevice, DeskPin, DeskRefusal, DeskStatus};
use clap::{Args, Parser, Subcommand, ValueEnum};

mod dial;
mod station_rotation;

#[derive(Debug, Parser)]
#[command(
    name = "ai6",
    version,
    about = "The AI6 Mission daemon",
    after_help = "Settings needed before the configuration provider is reached come from ai6.cfg: --config, else AI6_CONFIG, else ai6.cfg in the user's then the system's configuration directory. Universal Exports publication is its [unex] url and station_token."
)]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Debug, Subcommand)]
enum Command {
    /// Run the daemon's private local service.
    Serve(Box<ServeArgs>),
    /// Print or create this station's certificate identity.
    Identity {
        #[command(flatten)]
        bootstrap: BootstrapArg,
        #[command(subcommand)]
        command: Option<IdentityCommand>,
    },
    /// Manage pinned station certificates.
    Peer {
        #[command(flatten)]
        bootstrap: BootstrapArg,
        #[command(subcommand)]
        command: PeerCommand,
    },
    /// The token every request to this Station's `/internal` API carries.
    ApiToken {
        #[command(flatten)]
        bootstrap: BootstrapArg,
        #[command(subcommand)]
        command: ApiTokenCommand,
    },
    /// Authorize or revoke standing orders (sleepers) of the configured Operations.
    Sleeper {
        #[command(flatten)]
        bootstrap: BootstrapArg,
        #[command(subcommand)]
        command: SleeperCommand,
    },
    /// List, add or release Agent quarantines in the shared Registry.
    Quarantine {
        #[command(flatten)]
        bootstrap: BootstrapArg,
        #[command(subcommand)]
        command: QuarantineCommand,
    },
    /// Harness logins kept sealed in the Registry: add one from this host, change which Stations
    /// hold it, forget it.
    Pools {
        #[command(flatten)]
        bootstrap: BootstrapArg,
        #[command(subcommand)]
        command: PoolsCommand,
    },
    /// Who may write the Registry's scope-key records and secret requests: the root a person
    /// trusts, M's key and the certificates between them.
    SecretTrust {
        #[command(flatten)]
        bootstrap: BootstrapArg,
        #[command(subcommand)]
        command: SecretTrustCommand,
    },
    /// The bootstrap file this command reads.
    Config {
        #[command(subcommand)]
        command: ConfigCommand,
    },
    /// The field runner: supervise agent harnesses on this host so Runs outlive their Station.
    Runner {
        #[command(subcommand)]
        command: RunnerCommand,
    },
    /// Fit out the Theaters declared in the `theaters` file or the roster.
    Theater {
        #[command(subcommand)]
        command: TheaterCommand,
    },
    /// What a harness's hook runs in remote-hands mode: it answers one tool call of the harness, or runs one command in the
    /// Theater, through the Station's channel. Started by the harness, never by a person.
    #[command(hide = true)]
    HookForward {
        /// The file that holds the channel's address and secret.
        #[arg(long)]
        channel: PathBuf,
        /// What the hook asks: `env-tool`, `env-exec` or `env-start`.
        kind: String,
        /// For `env-exec`, the command the Station prepared.
        id: Option<String>,
    },
    /// Green ink on the harness side.
    GreenInk {
        #[command(subcommand)]
        command: GreenInkCommand,
    },
    /// A harness hook entry for the overlay hooks that are on for one event of a Run. Reads the
    /// harness's hook input on standard input and runs --hooks (a JSON list of the Station's
    /// `RunHook`s); prints what the harness reads, and on standard error what failed or was not
    /// applied. Always exits 0: a guard that fails denies through its output.
    OverlayHook {
        /// The harness: `claude-code`.
        #[arg(long)]
        harness: String,
        /// The hooks of the event, as JSON.
        #[arg(long)]
        hooks: String,
    },
    /// Moneypenny's harness hooks and settings (`[assistant]` of the `agents` file).
    Assistant {
        #[command(subcommand)]
        command: AssistantCommand,
    },
    /// Provider library keys, signatures and pins (a `plugins` file).
    Plugins {
        #[command(subcommand)]
        command: PluginsCommand,
    },
    /// A checkout's harness configuration (`[operation.ID.harness]`).
    Harness {
        #[command(subcommand)]
        command: HarnessCommand,
    },
    /// Overlays loadouts and Operations issue (`[overlay.NAME]`).
    Overlay {
        #[command(subcommand)]
        command: OverlayCommand,
    },
    /// The Registry's database.
    Registry {
        #[command(flatten)]
        bootstrap: BootstrapArg,
        #[command(subcommand)]
        command: RegistryCommand,
    },
}

/// What a command does to the databases of the roster and the Registry as it opens them.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Opens {
    /// Nothing is made, moved or rewritten, and a SQL one takes no write.
    Reading,
    /// The schema is made, or moved to this build's, which an earlier build cannot open.
    Writing,
}

impl Command {
    /// How this command opens the roster and the Registry. Only a verb named here writes them: one
    /// that is not reads, so that it leaves the database to the build a Station runs on.
    fn opens(&self) -> Opens {
        let writes = match self {
            Self::Serve(_) => true,
            Self::Sleeper { command, .. } => matches!(
                command,
                SleeperCommand::Authorize { .. }
                    | SleeperCommand::Revoke { .. }
                    | SleeperCommand::Fire { .. }
                    | SleeperCommand::Renew { .. }
            ),
            Self::Quarantine { command, .. } => matches!(
                command,
                QuarantineCommand::Add { .. } | QuarantineCommand::Release { .. }
            ),
            Self::Pools { command, .. } => matches!(
                command,
                PoolsCommand::AddLogin { .. }
                    | PoolsCommand::SignIn { .. }
                    | PoolsCommand::AddStation { .. }
                    | PoolsCommand::RemoveStation { .. }
                    | PoolsCommand::RemoveLogin { .. }
            ),
            // `check` writes too: its audit entry.
            Self::SecretTrust { command, .. } => matches!(
                command,
                SecretTrustCommand::ForgetMarks { .. }
                    | SecretTrustCommand::CertifyStation { publish: true, .. }
                    | SecretTrustCommand::RotateStation { .. }
                    | SecretTrustCommand::Revoke { publish: true, .. }
                    | SecretTrustCommand::SealKey { .. }
                    | SecretTrustCommand::Resign
                    | SecretTrustCommand::Check { .. }
            ),
            Self::Registry { command, .. } => matches!(
                command,
                RegistryCommand::Move
                    | RegistryCommand::MoveBack
                    | RegistryCommand::Brief { settle: true, .. }
                    | RegistryCommand::StationOff { .. }
                    | RegistryCommand::StationOn { .. }
            ),
            Self::Plugins { command } => {
                matches!(command, PluginsCommand::Pin { import: true, .. })
            }
            // The node keeps its own record in the Registry while it serves.
            Self::Theater { command } => {
                matches!(command, TheaterCommand::Serve { command: None, .. })
            }
            _ => false,
        };
        if writes {
            Opens::Writing
        } else {
            Opens::Reading
        }
    }
}

/// An act on the database the Registry is kept in.
#[derive(Debug, Clone, Subcommand)]
enum RegistryCommand {
    /// Move the rows an earlier build kept as text into this build's tables, now and from here. A
    /// start does it by itself; one far from its database waits for a process beside it instead.
    Move,
    /// Give the database back to the build before this one, with what was written since. Stop
    /// every Station and the gateway first; the next start of this build moves the rows again.
    MoveBack,
    /// Show a stored Mission record that this build cannot read, and settle it. With no key,
    /// lists the briefs that do not read (`ai6 config check` names them too). With a key, shows
    /// what the parts of that record that read say of it. With `--settle` it files the Mission
    /// as ended by hand, as failed unless it had ended, keeping the columns it has that read,
    /// after writing every stored value of the record to `--keep`; the Mission's Runs, ledgers,
    /// reviews and handles stay, and the audit log names who did it. One key at a time; nothing
    /// settles by itself.
    Brief {
        /// The Mission's key, as `ai6 config check` names it.
        key: Option<String>,
        /// Settle the record.
        #[arg(long, requires_all = ["key", "keep"])]
        settle: bool,
        /// A file to write the record's stored values to before it is settled; it must not exist.
        #[arg(long, value_name = "FILE", requires = "settle")]
        keep: Option<PathBuf>,
        /// Why, for the Mission's outcome.
        #[arg(long, requires = "settle")]
        reason: Option<String>,
        /// Who settles it, for the Mission's outcome and the audit log (default: the user).
        #[arg(long, requires = "settle")]
        by: Option<String>,
    },
    /// Turn Stations off: each takes no new Mission, and nobody is woken for its silence or heals
    /// it. Its Runs go on. Needs no gateway, so a deploy that stops the gateway can say so; it
    /// writes only to a database of this build's schema.
    StationOff {
        /// The Stations' IDs.
        #[arg(required = true, value_name = "STATION")]
        stations: Vec<String>,
        /// For how long (`90`, `30m`, `24h`, `7d`); it is on again then, or when it checks in after
        /// it was silent. Without it a Station is off until it is turned on.
        #[arg(long = "for", value_name = "TIME", value_parser = ai6::parse_pairing_duration)]
        length: Option<std::time::Duration>,
        /// Why, shown wherever the Station is.
        #[arg(long)]
        reason: String,
        /// Who turns it off (default: the user).
        #[arg(long)]
        by: Option<String>,
    },
    /// Turn Stations on: they take Missions, and one that is silent is down.
    StationOn {
        /// The Stations' IDs.
        #[arg(required = true, value_name = "STATION")]
        stations: Vec<String>,
        /// Who turns it on, for the audit log (default: the user).
        #[arg(long)]
        by: Option<String>,
    },
}

/// Where the bootstrap file is.
#[derive(Debug, Args)]
struct BootstrapArg {
    /// The bootstrap file, which must exist (default: AI6_CONFIG, else ai6.cfg in the user's,
    /// then the system's configuration directory; with none, every setting at its default).
    #[arg(long, value_name = "PATH", global = true)]
    config: Option<PathBuf>,
}

#[derive(Debug, Subcommand)]
enum SecretTrustCommand {
    /// Make an Ed25519 key in a new file and print its public key and nothing of the key. A root
    /// belongs on a host nobody serves from; M's key and a gateway's are made the same way.
    Keygen {
        /// The file to write, which must not exist.
        #[arg(long, value_name = "PATH")]
        out: PathBuf,
    },
    /// Print a certificate for a key, signed by the root key in a file: what it may sign, from
    /// when, until when, and a serial that goes up each time the subject's key is replaced.
    Certify {
        /// The root's key file.
        #[arg(long, value_name = "PATH")]
        root: PathBuf,
        /// Whose key it is: `m`, `gateway`.
        #[arg(long)]
        subject: String,
        /// The certified public key, `ed25519:HEX`.
        #[arg(long, value_name = "KEY")]
        key: String,
        /// `scope-key-records` and `station-sealing` (M), `secret-requests` (M, the gateway),
        /// `secret-frontends` (the gateway: certifies the device keys of the people who answer
        /// secret prompts).
        #[arg(long = "purpose", required = true)]
        purposes: Vec<String>,
        /// Raised each time the subject's key is replaced.
        #[arg(long)]
        serial: u64,
        /// Valid from now for this many days.
        #[arg(long)]
        days: f64,
    },
    /// Print this host's Station keys, made on first use: its sealing key and the key it signs its
    /// answers with, for `certify-station`. Run it on the Station's own host and carry what it
    /// prints to the certifying host yourself: the Registry's copy is what anyone could write.
    StationKeys,
    /// Certify a Station's keys, signed by the root or by M's key certified for
    /// `station-sealing`: only a Station so certified is wrapped a scope key, sealed a secret
    /// request or, with `--headquarters`, sealed M's key.
    CertifyStation {
        /// The issuing key's file: the root's, or M's.
        #[arg(long, value_name = "PATH")]
        issuer: PathBuf,
        /// M's certificate (the JSON `certify` printed), when the issuer is M's key.
        #[arg(long, value_name = "PATH")]
        issuer_certificate: Option<PathBuf>,
        /// The Station's ID.
        #[arg(long)]
        station: String,
        /// Its sealing key, as `station-keys` printed it.
        #[arg(long, value_name = "KEY")]
        sealing_key: String,
        /// Its answer key, `ed25519:HEX`, as `station-keys` printed it.
        #[arg(long, value_name = "KEY")]
        signing_key: String,
        /// Also certify its prompt key, `p256:BASE64URL` as `station-keys` printed it: the key it
        /// binds secret prompts with. A Station built before secret prompts refuses the
        /// certificate, so upgrade every Station first.
        #[arg(long, value_name = "KEY")]
        prompt_key: Option<String>,
        /// Certify the Station with no prompt key although the Registry's current certificate for
        /// it names one. Hosts that saw that certificate refuse a later one of the same serial or
        /// lower, so a certificate without a prompt key needs a higher serial than the last.
        #[arg(long)]
        drop_prompt_key: bool,
        /// Make it Headquarters-eligible: M's key may be sealed to it.
        #[arg(long)]
        headquarters: bool,
        /// Raised each time the Station's keys are certified again.
        #[arg(long)]
        serial: u64,
        /// Valid from now for this many days.
        #[arg(long)]
        days: f64,
        /// Write the certificate here. Use the Station's sealing.cert for initial provisioning
        /// or a staging file for rotate-station.
        #[arg(long, value_name = "PATH")]
        out: Option<PathBuf>,
        /// Store it in the Registry this host's bootstrap file reaches, where every Station and the
        /// gateway read it.
        #[arg(long)]
        publish: bool,
    },
    /// Remove this Station's `sealing.marks` after the Registry was restored from a backup, which
    /// makes the Station refuse every sealed record. Refused while the Station runs; says what
    /// protection goes and until when; asks for a yes at a terminal and needs `--yes` without
    /// one; writes the audit line to the Registry first, and where that cannot be written leaves
    /// the marks.
    ForgetMarks {
        /// Confirm without asking, as a script must.
        #[arg(long)]
        yes: bool,
    },
    /// Verify a replacement Station certificate with Universal Exports and activate it live.
    RotateStation {
        /// Certificate issued by certify-station for this Station's existing keys.
        #[arg(long, value_name = "PATH")]
        certificate: PathBuf,
        /// Activate even when the replacement expires earlier than the current certificate.
        #[arg(long)]
        force: bool,
    },
    /// Revoke a certificate: the root signs that serial N of a subject's certificate no longer
    /// holds. Every Station and the gateway that read the Registry refuse it from then on, before
    /// it expires; one that never reads the record is bounded only by the certificate's expiry.
    Revoke {
        /// The root's key file.
        #[arg(long, value_name = "PATH")]
        root: PathBuf,
        /// Whose certificate: `m`, `gateway`, `station:ID`, `person:ID` (a device certificate), or
        /// `device:sha256:HEX` (a device key, whatever its serial: `--serial 0`).
        #[arg(long)]
        subject: String,
        /// The serial of the certificate that is revoked.
        #[arg(long)]
        serial: u64,
        /// Write the revocation here.
        #[arg(long, value_name = "PATH")]
        out: Option<PathBuf>,
        /// Store it in the Registry this host's bootstrap file reaches.
        #[arg(long)]
        publish: bool,
        /// Revoke even when publishing would revoke the serial a Station currently uses.
        #[arg(long)]
        force: bool,
    },
    /// Write this Station's trust file: the roots it pins, or that it accepts records unsigned.
    Pin {
        /// The file to write (`sealing.trust` in the Station's sealing directory).
        #[arg(long, value_name = "PATH")]
        out: PathBuf,
        /// A root's public key, `ed25519:HEX`; repeat for several.
        #[arg(long = "root", value_name = "KEY")]
        roots: Vec<String>,
        /// Accept scope-key records and secret requests unsigned, and sign none (the Station
        /// reports this at each start).
        #[arg(long, conflicts_with = "roots")]
        unsigned: bool,
        /// Wrap scope keys, seal harness logins and seal requests to a Station's published
        /// sealing key when no certificate vouches for it (the Station reports this).
        #[arg(long)]
        uncertified_stations: bool,
        /// How far apart two clocks may be, in seconds, when a request's or a certificate's times
        /// are checked (default 120).
        #[arg(long, value_name = "SECONDS")]
        clock_skew: Option<f64>,
        /// The longest a secret request may stay valid for this Station to act on it, in seconds
        /// (default 600).
        #[arg(long, value_name = "SECONDS")]
        request_lifetime_max: Option<f64>,
        /// A file holding M's key, with its certificate in FILE.cert, which a vault or HSM agent
        /// writes, instead of the key sealed in the Registry.
        #[arg(long, value_name = "PATH")]
        signer_file: Option<String>,
        /// Do not refuse a certificate a root revoked (the Station reports this).
        #[arg(long)]
        ignore_revocations: bool,
        /// How often the Registry's revocations are read again, in seconds (default 5).
        #[arg(long, value_name = "SECONDS")]
        revocation_refresh: Option<f64>,
        /// The longest a device certificate may be valid for this host to take it, besides the clock
        /// skew, in seconds (default 28800; the host reports a larger one).
        #[arg(long, value_name = "SECONDS")]
        device_lifetime_max: Option<f64>,
    },
    /// Seal M's key to the Headquarters-eligible Stations in the Registry, with its certificate:
    /// each to the sealing key a certificate with `--headquarters` names, and none without one.
    /// Any of them can sign, which a vault or HSM does not allow.
    SealKey {
        #[arg(long, value_name = "PATH")]
        key: PathBuf,
        /// The certificate JSON `certify` printed, in a file.
        #[arg(long, value_name = "PATH")]
        certificate: PathBuf,
        /// A Headquarters-eligible Station; repeat for each.
        #[arg(long = "station", required = true)]
        stations: Vec<String>,
    },
    /// Sign every scope key record again with M's key in the Registry, after the root certified
    /// its next key.
    Resign,
    /// Open a named sealed value on this Station's host and print only its scope, revision and
    /// SHA-256 digest (never the value), recording an audit entry. Refuses values this Station is
    /// not a recipient of.
    Check {
        /// The sealed value's name.
        name: String,
        /// Require the value to be in this scope (`global`, `operation:<id>`, `compartment:<id>`).
        #[arg(long)]
        scope: Option<String>,
    },
}

#[derive(Debug, Subcommand)]
enum ConfigCommand {
    /// Print one section's JSON Schema, as its declaration states it: titles, descriptions,
    /// defaults, units and bounds. With no section, list every section and its title.
    Schema {
        /// A dotted path: `provider`, `registry.limits.runs`, `oo.chat`, `record.station`,
        /// `record.unex.gateway`, `record.operation.issues`.
        section: Option<String>,
    },
    /// Read the stored configuration as a Station starting on this build would, changing
    /// nothing, and print each record this build cannot read and so would leave out. A record
    /// the checks depend on (the TLS policy, the access policy) is not left out: the whole
    /// configuration is refused and the reason printed. Then judge the configuration, the
    /// bootstrap file, the standing facts and the provider libraries against the policy in force
    /// (the install's, the system file's limits and the `policies` record) and print one line per
    /// finding, `refuse` or `report` with its layer. Exits non-zero when anything is unreadable
    /// or refused, so a deployment can run it before it activates a build.
    Check {
        /// The Station whose own records are read over the global ones (default: `[station] id`
        /// of the bootstrap file, else the global records alone).
        #[arg(long, value_name = "STATION")]
        station: Option<String>,
        #[command(flatten)]
        bootstrap: BootstrapArg,
    },
    /// Print the bootstrap file in use, or `none (defaults)`.
    Path {
        #[command(flatten)]
        bootstrap: BootstrapArg,
    },
    /// Write the public ai6.cfg a web page reads beside index.html, from this host's file: the
    /// gateway's address ([unex] public_origin, else url) and what the page needs of [oo], and
    /// nothing else. With `--check`, read a public file as it is served instead and say whether it
    /// is one.
    Public {
        /// Where to write it (default: standard output); this host's own file is refused.
        #[arg(long, value_name = "PATH", conflicts_with = "check")]
        output: Option<PathBuf>,
        /// Check a served public file, a path or an http(s) address, and write nothing: it is
        /// refused when it is an HTML page, does not read as TOML, or holds a key the allow list
        /// would not write. The reason names keys, never values.
        #[arg(long, value_name = "FILE|URL")]
        check: Option<String>,
        #[command(flatten)]
        bootstrap: BootstrapArg,
    },
}

#[derive(Debug, Subcommand)]
enum OverlayCommand {
    /// Read an overlay directory as a Station reads it, running nothing: print its files, each
    /// with its SHA-256, and the `pin` its `[overlay.NAME]` needs, the AOS tree digest. Exits
    /// non-zero without a pin when its overlay.cfg does not read or validate, or a skill fails
    /// the SKILL.md checks.
    Pin {
        /// The overlay's root directory.
        dir: PathBuf,
    },
}

#[derive(Debug, Subcommand)]
enum HarnessCommand {
    /// Print the files of a working directory's harness configuration, each with its SHA-256,
    /// and the `pin` that loads it under `project_settings = "pinned"`.
    Pin {
        /// The working directory (a checkout).
        dir: PathBuf,
    },
}

#[derive(Debug, Subcommand)]
enum PluginsCommand {
    /// Make a publisher's Ed25519 key in a new file, and print its `publisher` line and nothing
    /// of the key itself. It belongs on the host that builds libraries, never on a Station.
    Keygen {
        /// The file to write, which must not exist.
        #[arg(long, value_name = "PATH")]
        out: PathBuf,
    },
    /// Write FILE.sig beside each AI6 provider library: the key's signature of its file name and
    /// SHA-256, valid for that name alone.
    Sign {
        /// The file holding the private key (PKCS#8, DER or PEM).
        #[arg(long, value_name = "PATH")]
        key: PathBuf,
        /// Library files to sign.
        #[arg(required = true)]
        paths: Vec<PathBuf>,
    },
    /// Print the `plugins` file entries that pin each AI6 provider library by its SHA-256, or
    /// accepts what a publisher signed for its name.
    Pin {
        /// Accept whatever this key signed instead of one digest: `ed25519:HEX` or the private
        /// key's file. Anything it signed for that name then loads, older builds included.
        #[arg(long, value_name = "KEY")]
        publisher: Option<String>,
        /// Store the entries as `plugin` records of the configuration provider, which must take
        /// changes (SQL), in place of printing them: each replaces the record of its file name,
        /// and the other records stay. Prints each library's change.
        #[arg(long)]
        import: bool,
        /// With --import, `station:<id>` for one Station's own records (default: the global ones).
        #[arg(long, requires = "import")]
        scope: Option<String>,
        /// With --import at the global scope: `keep` lists the Station records that pin another
        /// digest and changes none (default); `replace` rewrites those whose Station reported
        /// the new library's digest.
        #[arg(long, requires = "import", value_enum, default_value = "keep")]
        station_pins: StationPins,
        /// How the entries are printed; any of them is a `plugins` file a Station or `--pins` reads.
        #[arg(
            short = 'o',
            long,
            value_enum,
            default_value = "toml",
            conflicts_with = "import"
        )]
        output: PinFormat,
        #[command(flatten)]
        bootstrap: BootstrapArg,
        /// Library files to pin.
        #[arg(required = true)]
        paths: Vec<PathBuf>,
    },
    /// Print what a strict scan would say about each library under the provider's `plugin`
    /// records, loading nothing and writing no copy. Exits 1 when one would be refused, or
    /// there is none to check.
    Check {
        #[command(flatten)]
        bootstrap: BootstrapArg,
        /// Libraries or directories to check (default: the bootstrap file's `[station.plugins] paths`).
        paths: Vec<PathBuf>,
    },
}

#[derive(Debug, Subcommand)]
enum GreenInkCommand {
    /// Claude Code's PreToolUse hook for shell commands. Reads the hook's JSON on standard
    /// input; for a command that pushes to a protected ref, deletes a ref, merges a pull
    /// request or creates a release without a live approval, prints a decision that denies it
    /// and tells the Agent to call request_approval, and so it does for input it cannot read.
    /// Prints nothing otherwise. Asks the Station at --cable-url (else AI6_CABLE_MCP_URL) with
    /// AI6_CABLE_MCP_TOKEN; always exits 0.
    Gate {
        /// The Run's Cable endpoint, as the handler saw it.
        #[arg(long)]
        cable_url: Option<String>,
    },
}

#[derive(Debug, Subcommand)]
enum AssistantCommand {
    /// Claude Code's PreToolUse hook for Moneypenny's WebFetch. Reads the hook's JSON on
    /// standard input; denies a fetch whose host, or an address it resolves to, is in --deny,
    /// or, when --hosts is given, whose host is not one of them (`*.example.com` covers the
    /// names under it), and denies input it cannot read. Prints nothing otherwise; always
    /// exits 0.
    WebGate {
        /// The hosts she may fetch from, separated by commas; none allows any host --deny does
        /// not name.
        #[arg(long, value_delimiter = ',')]
        hosts: Vec<String>,
        /// What she may never fetch, separated by commas, whatever --hosts says: categories
        /// (loopback, private, link-local, metadata), networks (10.0.0.0/8), addresses and
        /// host names.
        #[arg(long, value_delimiter = ',')]
        deny: Vec<String>,
    },
}

#[derive(Debug, Subcommand)]
enum TheaterCommand {
    /// Install what a Theater lacks over its transport: the programs its `requires` names and
    /// its runner. Each step prints ok, changed or failed; a second run on a fit Theater
    /// changes nothing. Exits non-zero when a step failed, or with --check when one would
    /// change.
    Provision {
        /// The Theater's ID.
        theater: String,
        /// Look only: report what would change and write nothing on the Theater.
        #[arg(long)]
        check: bool,
        #[command(flatten)]
        bootstrap: BootstrapArg,
        /// A directory or library path to scan for the Theater's transport provider, besides
        /// the bootstrap file's `[station.plugins] paths`.
        #[arg(long = "plugin-path")]
        plugin_paths: Vec<PathBuf>,
        /// How provider libraries are checked: strict, report or off (default: `[station.plugins]
        /// profile`, else strict with `plugin` records and report without).
        #[arg(long, value_name = "PROFILE")]
        plugin_profile: Option<ai6::PluginProfile>,
    },
    /// Serve this host's Bohío node: the Station's own way in for other Stations, for Headquarters
    /// and for people, decided by AI6's grants. It holds the node lock and runs until stopped; it
    /// outlives the Station, so a Station that is down can still be reached and repaired.
    Serve {
        #[command(flatten)]
        bootstrap: BootstrapArg,
        #[command(subcommand)]
        command: Option<NodeCommand>,
    },
    /// Grant a Bohío peer a right to this host's node, from this host: the way in for bootstrap,
    /// and when the Registry cannot be reached. It applies at the peer's next request, and the
    /// Registry is told of it the next time the node reads it.
    Grant {
        /// The peer's Bohío id: `sha256:` and 64 hex digits.
        peer: String,
        /// What it may do, as Bohío names the permissions (`info`, `fs.read`, `fs.write`, `exec`,
        /// `shell`, `session`, ...), separated by commas.
        #[arg(long, value_delimiter = ',', required = true)]
        allow: Vec<String>,
        /// A directory its file operations are confined to; repeat for more.
        #[arg(long = "fs-root", value_name = "DIR")]
        fs_root: Vec<String>,
        /// A program `exec` and `shell` may start; repeat for more. None lets them run any.
        #[arg(long = "program", value_name = "NAME")]
        program: Vec<String>,
        /// Where `forward.connect` may reach, as Bohío writes the rules (`HOST:PORT`, a CIDR network,
        /// `unix:PATH`); repeat for more. None allows nothing.
        #[arg(long = "forward-connect", value_name = "RULE")]
        forward_connect: Vec<String>,
        /// What `forward.listen` may bind (`127.0.0.1:0`, `127.0.0.1:18090-18099`, `unix:PATH`);
        /// repeat for more. None allows nothing.
        #[arg(long = "forward-listen", value_name = "RULE")]
        forward_listen: Vec<String>,
        /// How long the grant lasts: seconds, or a number and s, m, h or d. Without it, until
        /// taken away.
        #[arg(long, value_name = "DURATION")]
        expires: Option<String>,
        #[command(flatten)]
        bootstrap: BootstrapArg,
    },
    /// List who may reach this host's node: the grants made on this host and, when the Registry
    /// can be read, the Registry's grants for this node.
    Grants {
        #[command(flatten)]
        bootstrap: BootstrapArg,
    },
    /// Repair this host's Station from this host: its status and log, its configuration check, a
    /// restart, an install of a release and a return to an earlier one, each answering with one JSON
    /// object. A release's files are put in `releases/<release>.partial` under `[node] install_dir`
    /// first; `install` checks each against the manifest before anything changes and takes the
    /// release back when the Station is not up and checking in within `[node] health_wait`. Exits
    /// non-zero when the verb did not do what it was asked.
    Repair {
        #[command(subcommand)]
        verb: RepairVerb,
        #[command(flatten)]
        bootstrap: BootstrapArg,
    },
    /// Offer a local stdio ACP agent over a gateway's agent link, dialing out so a firewall or
    /// NAT in between is no matter. Proves this machine's key, relays the agent's lines
    /// unread, and dials again after a lost link. Ends with the agent's status, or 2 when the
    /// remote is not accepted.
    Dial(Box<dial::DialArgs>),
    /// What Git starts to reach another Station's repository (`station:ID`): joins its standard
    /// input and output to the pipe the Station made for that one call, and ends with the status
    /// of the git at the far end. The Station writes the command; a person never does.
    #[command(hide = true)]
    GitStream {
        /// The pipe's endpoint, `PORT.TOKEN`.
        endpoint: String,
        /// What Git asks for: `git-upload-pack` or `git-receive-pack`.
        service: String,
    },
}

/// What `ai6 theater repair` can do.
#[derive(Debug, Subcommand)]
enum RepairVerb {
    /// Whether the Station's unit runs and checks in, which release it runs, which are installed.
    Status,
    /// The newest lines of the Station's log.
    Logs {
        /// How many lines at most.
        #[arg(long, default_value_t = ai6::wire::station_host::LOG_LINES)]
        lines: u32,
        /// Whose log: `station`, or `node` for its Bohío node's.
        #[arg(long, default_value = "station")]
        unit: ai6::wire::station_host::LogUnit,
        /// Only what was written in the last so many seconds.
        #[arg(long, value_name = "SECONDS")]
        since: Option<u64>,
        /// Only the lines that hold this text, in upper or lower case alike; `[node] log_search`
        /// lines are looked through at most.
        #[arg(long, value_name = "TEXT")]
        contains: Option<String>,
    },
    /// Run the current release's `ai6 config check`.
    ConfigCheck,
    /// Restart the Station's unit.
    Restart,
    /// Return to an earlier release: the one named, else the one before the current.
    Rollback {
        /// The release to return to.
        release: Option<String>,
    },
    /// Read a manifest and print what installing it would put on the host: the release, the
    /// manifest's SHA-256 and every file with its own. Changes nothing.
    Manifest {
        /// The manifest file.
        #[arg(long, value_name = "FILE")]
        manifest: PathBuf,
    },
    /// Install a release whose files are in `<install_dir>/incoming/<release>`, and run it.
    Install {
        /// The release's name: letters, digits, '.', '_' and '-'.
        release: String,
        /// The manifest: a JSON file listing every file of the release and its SHA-256.
        #[arg(long, value_name = "FILE")]
        manifest: PathBuf,
        /// The SHA-256 the manifest must have, when a decision approved one.
        #[arg(long = "manifest-sha256", value_name = "HEX")]
        manifest_sha256: Option<String>,
    },
}

/// What `ai6 theater serve` can do besides serving.
#[derive(Debug, Subcommand)]
enum NodeCommand {
    /// Print this node's id, `sha256:` and 64 hex digits, which a client pins; its key is made
    /// first when there is none.
    Id,
    /// Take away every grant made on this host to a peer. A grant in the Registry is taken away
    /// through the gateway.
    Revoke {
        /// The peer's Bohío id: `sha256:` and 64 hex digits.
        peer: String,
    },
}

/// What `ai6 plugins pin --import` does with a Station's own record that pins another digest.
#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
enum StationPins {
    /// List them and change none.
    Keep,
    /// Rewrite each where that Station reported the new library's digest; list the rest.
    Replace,
}

/// The formats `ai6 plugins pin` prints entries in.
#[derive(Debug, Clone, Copy, ValueEnum)]
enum PinFormat {
    /// TOML.
    Toml,
    /// JSON.
    Json,
    /// YAML.
    Yaml,
}

impl PinFormat {
    const fn format(self) -> ai6::bootstrap::format::Format {
        match self {
            Self::Toml => ai6::bootstrap::format::Format::Toml,
            Self::Json => ai6::bootstrap::format::Format::Json,
            Self::Yaml => ai6::bootstrap::format::Format::Yaml,
        }
    }
}

/// How a runner checks provider libraries before they load.
#[derive(Debug, Args)]
struct PinArgs {
    /// The pin set, as `[[library]]` entries in a cfg, toml, json, yaml or yml file (by its
    /// extension); a file named here must exist (default: `plugins` with one of those extensions
    /// in the user's configuration directory, when there is one). A Station passes the pins it
    /// resolved.
    #[arg(long = "pins", value_name = "PATH")]
    plugin_pins: Option<PathBuf>,
    /// How provider libraries are checked: strict (only pinned or signed ones load), report (all
    /// load; unpinned ones are reported) or off (default: strict with a pin set and report
    /// without).
    #[arg(long, value_name = "PROFILE")]
    plugin_profile: Option<ai6::PluginProfile>,
}

#[derive(Debug, Subcommand)]
enum RunnerCommand {
    /// Serve the runner until interrupted; the harnesses it supervises end with it.
    Serve(RunnerServeArgs),
    /// Relay this process's standard input and output to the runner on this host over ACP,
    /// authenticated with the runner's token.
    ///
    /// A Station that reaches this host through a transport speaks ACP to the runner this way.
    /// A terminal is put in raw mode and `ai6-runner-connect-ready` is printed first. Exits 3
    /// when no runner answers.
    Connect {
        /// The runner's state directory (default: `runner` in AI6's state directory).
        #[arg(long)]
        state_dir: Option<PathBuf>,
    },
}

#[derive(Debug, Args)]
struct RunnerServeArgs {
    /// State directory for the token, the address and spooled events (default: `runner` in
    /// AI6's state directory).
    #[arg(long)]
    state_dir: Option<PathBuf>,
    /// Loopback address to listen on (default: a port the host chooses).
    #[arg(long)]
    listen: Option<SocketAddr>,
    /// A directory or library path to scan for AgentHandler and Terminal providers.
    #[arg(long = "plugin-path")]
    plugin_paths: Vec<PathBuf>,
    /// Pin the terminal provider harnesses run in (default: an available one that suits the
    /// handler: without a terminal, preferring `pipe`, for a JSON harness; else preferring `pty`).
    #[arg(long)]
    terminal: Option<String>,
    #[command(flatten)]
    pins: PinArgs,
    /// The settings a Station hands its runners, as JSON: the `[runner]` table and the
    /// `[providers.<id>]` tables of its `station` record; `-` reads them from standard input
    /// (default: every key at its default). They are recorded in the state directory, where
    /// `runner connect` reads them.
    #[arg(long, value_name = "PATH")]
    settings: Option<PathBuf>,
    /// Start in the background, detached from this terminal, and print where it listens.
    #[arg(long)]
    detach: bool,
}

#[derive(Debug, Subcommand)]
enum QuarantineCommand {
    /// List every quarantined Agent, with who raised it and why.
    List,
    /// Quarantine an Agent: its work stops and no new work goes to it.
    Add {
        /// Agent codename.
        agent: String,
        /// Why; recorded with the quarantine.
        reason: String,
        /// Quarantine it in this Operation only (default: every Operation).
        #[arg(long, conflicts_with = "all")]
        operation: Option<String>,
        /// Quarantine it in every Operation.
        #[arg(long)]
        all: bool,
    },
    /// Release an Agent; its stopped Missions return to the queue.
    Release {
        /// Agent codename.
        agent: String,
        /// Release the quarantine of this Operation.
        #[arg(long, conflicts_with = "all")]
        operation: Option<String>,
        /// Release the quarantine that covers every Operation.
        #[arg(long)]
        all: bool,
        /// Why it is lifted, 1 to 512 characters; kept with the lifter in the audit history.
        #[arg(long)]
        reason: String,
        /// Stop counting the incidents that caused the quarantine, so one more does not
        /// quarantine the Agent again at once. Without `--reset` or `--keep` the Operation's
        /// `reset_on_lift` setting decides (off keeps them).
        #[arg(long, conflicts_with = "keep")]
        reset: bool,
        /// Keep counting those incidents, whatever the Operation's `reset_on_lift` says.
        #[arg(long)]
        keep: bool,
    },
}

/// A person's act on a `harness-login` account's login, audited before it is made. A login's
/// contents are never printed.
#[derive(Debug, Subcommand)]
enum PoolsCommand {
    /// List the accounts that keep a login in the Registry: which Stations may hold it, when it
    /// ends, its last renewal, and whether a person is needed.
    List,
    /// Seal the login a CLI left on this host as the account's. The files are the ones the
    /// account declares as `files`, read from this host's home; nothing is taken from them.
    AddLogin {
        /// The pool ID.
        pool: String,
        /// The account's name in the pool.
        account: String,
        /// The pool's handler (`claude`, `codex`, `acp`, ...); refused when the pool serves
        /// another, so a login is not sealed under the wrong account.
        #[arg(long)]
        handler: String,
        /// The home directory holding the files (default: this user's home).
        #[arg(long, value_name = "DIR")]
        from: Option<PathBuf>,
        /// A Station that may hold the login; repeat for several (default: every Station with a certificate, now or
        /// later, or with --replace whoever may hold it now).
        #[arg(long = "station", value_name = "STATION")]
        stations: Vec<String>,
        /// Replace the login the account already holds.
        #[arg(long)]
        replace: bool,
    },
    /// Sign in to the account through its provider (Claude's or Codex's page, LiteLLM's SSO, an Open WebUI password) and
    /// seal what it made, for an account that keeps a Claude or Codex login file or says `credentials = "sign-in"`. The
    /// provider's steps are shown here
    /// and its questions asked here, one line each on standard input; a secret is read with the echo off where the
    /// terminal can. Nothing it made is printed.
    SignIn {
        /// The pool ID.
        pool: String,
        /// The account's name in the pool.
        account: String,
        /// The sign-in method (default: the first the provider offers for the account's kind).
        #[arg(long)]
        method: Option<String>,
        /// What the method asks first, as `NAME=VALUE`; the account's own settings fill the rest. Repeat for several.
        /// Only what the method lists, and never a secret: the value shows in shell history and process lists, and a
        /// secret is typed at the prompt.
        #[arg(long = "input", value_name = "NAME=VALUE")]
        inputs: Vec<String>,
        /// A Station that may hold the credentials; repeat for several (default: every Station with a certificate, now
        /// or later, or with --replace whoever may hold them now).
        #[arg(long = "station", value_name = "STATION")]
        stations: Vec<String>,
        /// Replace the credentials the account already holds, for whoever may hold them now unless `--station` names
        /// others.
        #[arg(long)]
        replace: bool,
        /// Sign in at an address that is plain `http` to a host that is not this computer (refused otherwise): what is
        /// typed and made there crosses the network in the clear. Audited.
        #[arg(long)]
        allow_plain_http: bool,
    },
    /// Let one more Station hold the login, or every one. Run on a host whose Station already holds it.
    AddStation {
        /// The pool ID.
        pool: String,
        /// The account's name in the pool.
        account: String,
        /// The Station to seal the login to; it must hold a Station certificate (or
        /// `uncertified_stations` in `sealing.trust`).
        #[arg(required_unless_present = "every", conflicts_with = "every")]
        station: Option<String>,
        /// Every Station with a certificate, also one certified later.
        #[arg(long)]
        every: bool,
    },
    /// Stop sealing the login to a Station, dropping its copy. Run on a host whose Station holds
    /// it. What that Station already opened stays with it, so replace the login if it is not
    /// to be trusted.
    RemoveStation {
        /// The pool ID.
        pool: String,
        /// The account's name in the pool.
        account: String,
        /// The Station to stop sealing to.
        station: String,
    },
    /// Forget the account's login. With `--sign-out`, first sign it out at the provider with the
    /// account's `logout_command`; when that fails the login is kept.
    RemoveLogin {
        /// The pool ID.
        pool: String,
        /// The account's name in the pool.
        account: String,
        /// Also sign out at the provider.
        #[arg(long)]
        sign_out: bool,
    },
}

#[derive(Debug, Subcommand)]
enum SleeperCommand {
    /// List every sleeper and whether its current definition is authorized.
    List,
    /// Authorize the sleeper as it is written now; editing it later withdraws this.
    Authorize {
        /// Operation ID or name.
        operation: String,
        /// Sleeper name.
        name: String,
    },
    /// Withdraw a sleeper's authorization.
    Revoke {
        /// Operation ID or name.
        operation: String,
        /// Sleeper name.
        name: String,
    },
    /// Run an authorized sleeper now, outside its schedule; its next scheduled window still fires.
    Fire {
        /// Operation ID or name.
        operation: String,
        /// Sleeper name.
        name: String,
        /// End the standing Mission's Run in flight first; without it that Run is left alone and
        /// the command is refused.
        #[arg(long)]
        supersede: bool,
    },
    /// Give a standing sleeper whose Mission was deleted a new one; the deleted Mission's record
    /// and the authorization stay.
    Renew {
        /// Operation ID or name.
        operation: String,
        /// Sleeper name.
        name: String,
    },
}

#[derive(Debug, Args)]
struct ServeArgs {
    #[command(flatten)]
    bootstrap: BootstrapArg,
    /// Where the configuration provider is: a configuration directory, `sqlite:PATH` or a
    /// `postgres://` URL (default: the bootstrap file's `[provider] location`, else the
    /// directory holding it, else the user's configuration directory).
    #[arg(long, value_name = "LOCATION")]
    provider: Option<String>,
    /// Where the shared Registry is: a directory, `sqlite:PATH` or a `postgres://` URL
    /// (default: `[registry] location`, else the provider's database when it is SQL, else
    /// `registry` in the state directory).
    #[arg(long, value_name = "LOCATION")]
    registry: Option<String>,
    /// Where the Station keeps its state (default: `state_dir`, else the platform's state
    /// directory).
    #[arg(long, value_name = "PATH")]
    state_dir: Option<PathBuf>,
    /// Station identity in the shared Registry (default: `station`, else kept in the state
    /// directory across restarts).
    #[arg(long)]
    station: Option<String>,
    /// Local address for the daemon service (default: `listen`, else 127.0.0.1:7081).
    #[arg(long)]
    listen: Option<SocketAddr>,
    /// Where to listen for other Stations, over TLS (default: `[station.peers] listen`, else
    /// nowhere). Pairing (`ai6 peer invite`, `join`, `pin`, `approve`) and `ai6-station/1` are served
    /// there.
    #[arg(long, value_name = "ADDRESS")]
    peer_listen: Option<SocketAddr>,
    /// A directory or library path to scan for Guatiao AgentHandler providers, besides the
    /// bootstrap file's `[station.plugins] paths`.
    #[arg(long = "plugin-path")]
    plugin_paths: Vec<PathBuf>,
    /// How provider libraries are checked: strict (only pinned or signed ones load, from a
    /// verified copy), report (all load; unpinned ones are reported) or off (default:
    /// `[station.plugins] profile`, else strict with `plugin` records and report without).
    #[arg(long, value_name = "PROFILE")]
    plugin_profile: Option<ai6::PluginProfile>,
}

#[derive(Debug, Subcommand)]
enum ApiTokenCommand {
    /// Replace the token with a new one. The old token stops working at once, and a running
    /// Station honors the new one from its next request, with no restart. Every client of
    /// `/internal` (the harness gate, the cables tunnel, tools of yours) reads the `api-token`
    /// file in the state directory again; that file holds the only copy, and this prints its
    /// path, never the token.
    Rotate,
}

#[derive(Debug, Subcommand)]
enum IdentityCommand {
    /// Convert the state files an earlier release wrote as JSON (the sealing trust, marks and
    /// revocations, the identity succession and the peers' addresses) to the encoding this release
    /// reads. Run it with the Station stopped, before the new binary starts. Each old file is
    /// kept as `<name>.before-guatiao` until the next start reads the new one; a second run
    /// changes nothing.
    Rewrite {
        /// A gateway's pinned trust file (`AI6_EXPORTS_SECRET_TRUST`): rewrite it and the
        /// revocations kept beside it instead of this Station's files.
        #[arg(long, value_name = "PATH")]
        trust_file: Option<PathBuf>,
    },
}

#[derive(Debug, Subcommand)]
enum PeerCommand {
    /// Accept a certificate shown in the waiting peer list.
    Accept {
        /// Full certificate fingerprint (sha256:HEX, bare hex or grouped base32) printed by the
        /// connecting station.
        id: String,
    },
    /// List certificates waiting for acceptance.
    Waiting,
    /// Make an invitation and print the link to hand to the Station that is to join. Whoever
    /// holds the link before it is used up or expires can join, so hand it over by a channel only
    /// its reader can see. Needs no running Station.
    Invite {
        /// How many Stations may join with it.
        #[arg(long, default_value_t = 1)]
        uses: u32,
        /// How long it is good for: seconds, or a number and `m`, `h` or `d`.
        #[arg(long, value_name = "TIME", default_value = "24h")]
        valid_for: String,
        /// What it is for, shown in the invitation list (one line).
        #[arg(long)]
        label: Option<String>,
        /// Where this Station listens, for the link's address hint (default: `[station.peers]
        /// listen`, when it names one that is not a wildcard).
        #[arg(long, value_name = "HOST:PORT")]
        address: Option<String>,
    },
    /// Join the Station a link names: with its invitation when the link holds a secret, else by
    /// the device flow, which prints a code for that Station's operator to approve. With `--pin`,
    /// the first argument is the Station's address and the PIN is the one `ai6 peer pin` shows
    /// there.
    Join {
        /// The link `ai6 peer invite` printed (`ai6-join:sha256:HEX/SECRET@HOST:PORT`), or with
        /// `--pin` the address.
        link: Option<String>,
        /// Where the Station listens, when the link names no address.
        #[arg(long, value_name = "HOST:PORT")]
        address: Option<String>,
        /// The PIN shown at the Station.
        #[arg(long, value_name = "PIN")]
        pin: Option<String>,
        /// What the device flow tells that Station's operator this one is (it proves nothing).
        #[arg(long)]
        label: Option<String>,
    },
    /// Connect to a Station over `ai6-station/1`, pinned by its id, and print what it says: a
    /// check that both of you accepted each other.
    Ping {
        /// The Station's certificate id.
        id: String,
        /// Where it listens.
        address: String,
    },
    /// Show a PIN at the running Station for a joiner to type (`join --pin`), or with `--clear`
    /// withdraw it. Only with `peers.pin = true` in the `station` record.
    Pin {
        /// Withdraw the PIN shown.
        #[arg(long)]
        clear: bool,
    },
    /// What the running Station pairs by and who waits at it; with a code a device-flow joiner
    /// showed, which Station that is (its id, address and label) before you decide.
    Pending {
        /// The code the joining Station shows.
        code: Option<String>,
    },
    /// Approve the device-flow joiner showing `code`; it is pinned from then on.
    Approve {
        /// The code the joining Station shows.
        code: String,
    },
    /// Refuse the device-flow joiner showing `code`.
    Deny {
        /// The code the joining Station shows.
        code: String,
    },
}

/// Sends the libraries' `tracing` events to standard error: `RUST_LOG` sets the filter, and with
/// none this crate's events at `info` and above print, as its log lines did before.
fn install_logging() {
    let filter = tracing_subscriber::EnvFilter::try_from_default_env().unwrap_or_else(|_| {
        tracing_subscriber::EnvFilter::new("warn,ai6=info,universal_exports=info")
    });
    tracing_subscriber::fmt()
        .with_env_filter(filter)
        .with_writer(std::io::stderr)
        .init();
}

/// The stack Linux gives a main thread. Windows gives one 1 MB, which a debug build overflows.
const COMMAND_STACK: usize = 8 * 1024 * 1024;

fn main() -> ExitCode {
    std::thread::Builder::new()
        // The name a panic's message gives.
        .name("main".to_owned())
        .stack_size(COMMAND_STACK)
        .spawn(command_line)
        .expect("the thread of the command line starts")
        .join()
        .unwrap_or_else(|panic| std::panic::resume_unwind(panic))
}

#[tokio::main]
async fn command_line() -> ExitCode {
    install_logging();
    let command = Cli::parse().command;
    let opens = command.opens();
    match command {
        Command::Config {
            command: command @ (ConfigCommand::Schema { .. } | ConfigCommand::Public { .. }),
        } => match config_command(command) {
            Ok(output) => {
                print!("{output}");
                ExitCode::SUCCESS
            }
            Err(error) => {
                eprintln!("ai6: {error}");
                ExitCode::FAILURE
            }
        },
        Command::Config {
            command: ConfigCommand::Check { station, bootstrap },
        } => match config_check(station.as_deref(), &bootstrap) {
            Ok(code) => code,
            Err(error) => {
                eprintln!("ai6: {error}");
                ExitCode::FAILURE
            }
        },
        Command::Config {
            command: ConfigCommand::Path { bootstrap },
        } => match ai6::bootstrap::SearchPath::new(
            ai6::bootstrap::FILE_NAME,
            ai6::bootstrap::CONFIG_ENV,
            bootstrap.config.as_deref(),
        )
        .locate()
        {
            Ok(Some(path)) => {
                println!("{}", path.display());
                ExitCode::SUCCESS
            }
            Ok(None) => {
                println!("none (defaults)");
                ExitCode::SUCCESS
            }
            Err(error) => {
                eprintln!("ai6: {error}");
                ExitCode::FAILURE
            }
        },
        Command::Identity {
            bootstrap,
            command: Some(IdentityCommand::Rewrite { trust_file }),
        } => match rewrite_state_files(&bootstrap, trust_file.as_deref()) {
            Ok(output) => {
                print!("{output}");
                ExitCode::SUCCESS
            }
            Err(error) => {
                eprintln!("ai6: {error}");
                ExitCode::FAILURE
            }
        },
        Command::Identity {
            bootstrap,
            command: None,
        } => match station_identity(&bootstrap) {
            Ok(identity) => {
                println!("{}", identity.fingerprint());
                ExitCode::SUCCESS
            }
            Err(error) => {
                eprintln!("ai6: could not load station identity: {error}");
                ExitCode::FAILURE
            }
        },
        Command::Peer { bootstrap, command } => {
            match peer_command(&bootstrap, opens, command).await {
                Ok(output) => {
                    print!("{output}");
                    ExitCode::SUCCESS
                }
                Err(error) => {
                    eprintln!("ai6: peer operation failed: {error}");
                    ExitCode::FAILURE
                }
            }
        }
        Command::ApiToken { bootstrap, command } => match api_token_command(&bootstrap, command) {
            Ok(output) => {
                print!("{output}");
                ExitCode::SUCCESS
            }
            Err(error) => {
                eprintln!("ai6: api-token operation failed: {error}");
                ExitCode::FAILURE
            }
        },
        Command::Sleeper { bootstrap, command } => {
            match sleeper_command(&bootstrap, opens, command) {
                Ok(output) => {
                    print!("{output}");
                    ExitCode::SUCCESS
                }
                Err(error) => {
                    eprintln!("ai6: sleeper operation failed: {error}");
                    ExitCode::FAILURE
                }
            }
        }
        Command::SecretTrust { bootstrap, command } => {
            match secret_trust_command(&bootstrap, opens, command) {
                Ok(output) => {
                    print!("{output}");
                    ExitCode::SUCCESS
                }
                Err(error) => {
                    eprintln!("ai6: secret-trust failed: {error}");
                    ExitCode::FAILURE
                }
            }
        }
        Command::Pools { bootstrap, command } => match pools_command(&bootstrap, opens, command) {
            Ok(output) => {
                print!("{output}");
                ExitCode::SUCCESS
            }
            Err(error) => {
                eprintln!("ai6: pools operation failed: {error}");
                ExitCode::FAILURE
            }
        },
        Command::Registry { bootstrap, command } => {
            match registry_command(&bootstrap, opens, command) {
                Ok(said) => {
                    println!("{said}");
                    ExitCode::SUCCESS
                }
                Err(error) => {
                    eprintln!("ai6 registry: {error}");
                    ExitCode::FAILURE
                }
            }
        }
        Command::Quarantine { bootstrap, command } => {
            match quarantine_command(&bootstrap, opens, command) {
                Ok(output) => {
                    print!("{output}");
                    ExitCode::SUCCESS
                }
                Err(error) => {
                    eprintln!("ai6: quarantine operation failed: {error}");
                    ExitCode::FAILURE
                }
            }
        }
        Command::Runner { command } => runner_command(command).await,
        Command::HookForward { channel, kind, id } => {
            let status = coqui_acp_env::intercept::forward(
                "ai6",
                &kind,
                &channel,
                id.as_deref(),
                std::io::stdin(),
                &mut std::io::stdout(),
                &mut std::io::stderr(),
            );
            ExitCode::from(status)
        }
        Command::GreenInk {
            command: GreenInkCommand::Gate { cable_url },
        } => green_ink_gate(cable_url).await,
        Command::OverlayHook { harness, hooks } => overlay_hook(&harness, &hooks),
        Command::Assistant { command } => match command {
            AssistantCommand::WebGate { hosts, deny } => assistant_web_gate(&hosts, &deny),
        },
        Command::Plugins { command } => {
            match tokio::task::spawn_blocking(move || plugins_command(opens, command)).await {
                Ok(code) => code,
                Err(error) => {
                    eprintln!("ai6: plugins command failed: {error}");
                    ExitCode::FAILURE
                }
            }
        }
        Command::Harness {
            command: HarnessCommand::Pin { dir },
        } => match ai6::ProjectManifest::read(&dir) {
            Ok(manifest) => {
                for (path, digest) in &manifest.files {
                    println!("# {digest}  {path}");
                }
                println!("pin = \"{}\"", manifest.digest());
                ExitCode::SUCCESS
            }
            Err(error) => {
                eprintln!("ai6: {}: {error}", dir.display());
                ExitCode::FAILURE
            }
        },
        Command::Overlay {
            command: OverlayCommand::Pin { dir },
        } => overlay_pin(&dir),
        Command::Theater {
            command: TheaterCommand::Serve { bootstrap, command },
        } => theater_serve(&bootstrap, opens, command).await,
        Command::Theater { command } => {
            match tokio::task::spawn_blocking(move || theater_command(opens, command)).await {
                Ok(code) => code,
                Err(error) => {
                    eprintln!("ai6: theater command failed: {error}");
                    ExitCode::FAILURE
                }
            }
        }
        Command::Serve(args) => serve(*args).await,
    }
}

/// Runs `ai6 serve`: the bootstrap file with the command line over it.
async fn serve(args: ServeArgs) -> ExitCode {
    let ServeArgs {
        bootstrap,
        provider,
        registry,
        state_dir,
        station,
        listen,
        peer_listen,
        plugin_paths,
        plugin_profile,
    } = args;
    let mut located = match Bootstrap::find_degraded(bootstrap.config.as_deref()) {
        Ok(located) => located,
        Err(error) => {
            eprintln!("ai6: {error}");
            return ExitCode::FAILURE;
        }
    };
    let settings = &mut located.value;
    settings.provider.location = provider.or(settings.provider.location.take());
    settings.registry.location = registry.or(settings.registry.location.take());
    let own = &mut settings.station;
    own.state_dir = state_dir.or(own.state_dir.take());
    own.id = station.or(own.id.take());
    own.listen = listen.or(own.listen);
    own.peers.listen = peer_listen.or(own.peers.listen);
    own.plugins.paths.extend(plugin_paths);
    own.plugins.profile = plugin_profile.or(own.plugins.profile);
    if let Some(note) = located.provider_note() {
        eprintln!("ai6: {note}");
    }
    let opened = match open_station_retrying(&located, shutdown_signal()).await {
        Ok(opened) => opened,
        Err(error) => {
            eprintln!("ai6: {error}");
            return ExitCode::FAILURE;
        }
    };
    // A second install that shares the state folder is told so; it is never refused.
    match ai6::station::second_install::claim_state_dir(
        ai6::station::second_install::Program::Station,
        &opened.state_dir,
        located.path.as_deref(),
        located.registry_location().ok().as_deref(),
    ) {
        Ok(Some(said)) => eprintln!("ai6: warning: {said}"),
        Ok(None) => {}
        Err(error) => eprintln!(
            "ai6: warning: {}: which bootstrap file the state folder is for could not be kept: \
             {error}",
            opened.state_dir.display()
        ),
    }
    // The Station owns its identity and keys: what is open to other users is closed before use.
    let kept = ai6::station::private_files::keep_private(&opened.state_dir, &opened.identity_dir);
    if let Some(report) = kept.report() {
        eprintln!("{}", log_line("ai6", &report));
    }
    for notice in kept.notices() {
        eprintln!("{}", log_line("ai6", &notice));
    }
    let system_policies = match located.system_policies() {
        Ok(system) => system,
        Err(error) => {
            eprintln!("ai6: error: {error}");
            return ExitCode::FAILURE;
        }
    };
    let bootstrap_keys = ai6::directorates::m::policies::BootstrapKeys::of(&located);
    let publisher = match publisher_config(&located) {
        Ok(config) => config,
        Err(error) => {
            eprintln!("ai6: Universal Exports configuration failed: {error}");
            return ExitCode::FAILURE;
        }
    };
    for refused in &located.refused {
        eprintln!("ai6: starting degraded, {refused}");
    }
    let shares = ai6::station::share::Shares::new(opened.state_dir.join("shared"));
    let (node_hosting, config_read) = host_node_in_process(&located, &opened, &shares);
    let node_links = ai6::station::node::theater::NodeLinks::default();
    if let Some(ai6::station::node::serve::Hosting::Serving(running, _)) = &node_hosting {
        node_links.set(Arc::clone(running.node()));
    }
    let node_handoff = match &node_hosting {
        Some(ai6::station::node::serve::Hosting::Serving(running, _)) => running.handoff(),
        _ => ai6::station::node::shared_port::Handoff::none(),
    };
    let station_config = ai6::StationConfig::builder()
        .node_links(node_links)
        .shares(shares)
        .node_handoff(node_handoff.clone())
        .node_hosting(
            node_hosting
                .as_ref()
                .map(|_| ai6::station::node::HOSTING_IN_PROCESS),
        )
        .state_dir(&opened.state_dir)
        .protected_path(&opened.identity_dir)
        .sealing_dir(&opened.identity_dir)
        .protected_path(&opened.config_dir)
        .key_file_notices(kept.notices())
        .bootstrap_refusals(bootstrap_refusals(&located))
        .bootstrap(located.clone())
        .config_poll(located.value.provider.poll())
        .headquarters_lease(opened.lease)
        .build();
    let peers = match peer_service(&located, &opened) {
        Ok(peers) => peers,
        Err(error) => {
            eprintln!("ai6: the peer listener could not be set up: {error}");
            return ExitCode::FAILURE;
        }
    };
    let mut config = ai6::ServeConfig::new(located.listen())
        .plugin_paths(located.value.station.plugins.scan_paths())
        .station_config(station_config)
        .config_dir(&opened.config_dir)
        .secrets_dir(&opened.secrets_dir)
        .config_provider(opened.provider)
        .registry(opened.registry)
        .bootstrap_keys(bootstrap_keys);
    if let Some((station, snapshot)) = config_read {
        config = config.config_read(station, snapshot);
    }
    if let Some(system_policies) = system_policies {
        config = config.system_policies(system_policies);
    }
    if let Some(profile) = located.value.station.plugins.profile {
        config = config.plugin_profile(profile);
    }
    if let Some(station) = &located.value.station.id {
        config = config.station_id(station);
    }
    if let Some(publisher) = publisher {
        config = config.publisher(publisher);
    }
    if let Some(peers) = peers {
        eprintln!(
            "ai6: listening for Stations on {} as {}",
            peers.listen(),
            peers.id()
        );
        peers.node_handoff(node_handoff);
        config = config.peers(peers);
    }
    let served = ai6::serve_with_options(config, shutdown_signal()).await;
    drop(node_hosting);
    match served {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("ai6: error: {error}");
            ExitCode::FAILURE
        }
    }
}

/// The bootstrap file `--config` names, else the one the search finds, else the defaults.
fn load_bootstrap(bootstrap: &BootstrapArg) -> Result<Located<Bootstrap>, String> {
    Bootstrap::find(bootstrap.config.as_deref()).map_err(|error| error.to_string())
}

/// What a degraded read of the bootstrap file left out, as the Station reports it.
fn bootstrap_refusals(located: &Located<Bootstrap>) -> Vec<ai6::Degradation> {
    located
        .refused
        .iter()
        .map(|field| {
            ai6::Degradation::new(
                "bootstrap",
                format!("{}: {}", field.file.display(), field.field),
                field.reason.clone(),
                vec![format!("what `{}` would have set", field.field)],
            )
        })
        .collect()
}

/// What a Station opens from its bootstrap file before it serves.
struct Opened {
    provider: Arc<dyn ai6::ConfigProvider>,
    registry: Arc<dyn ai6::RegistryBackend>,
    /// Where Theaters, loadouts, Cables and pins are read until they are provider records:
    /// the provider's directory, else the bootstrap file's, else the user's.
    config_dir: PathBuf,
    state_dir: PathBuf,
    identity_dir: PathBuf,
    secrets_dir: PathBuf,
    lease: Duration,
}

fn open_station(located: &Located<Bootstrap>, opens: Opens) -> Result<Opened, String> {
    check_lease(located)?;
    let provider = open_provider(&station_provider_location(located)?, &located.value, opens)?;
    let registry = open_registry(located, opens)?;
    assemble_station(located, provider, registry)
}

/// [`open_station`] for `ai6 serve`: an unreachable provider or Registry is tried again under
/// `[provider]`'s retry settings until `stop` is ready, and a refusal retrying cannot fix exits at
/// once.
async fn open_station_retrying(
    located: &Located<Bootstrap>,
    stop: impl Future<Output = ()>,
) -> Result<Opened, String> {
    check_lease(located)?;
    let retry = located.value.provider.start_retry()?;
    let provider_location = station_provider_location(located)?;
    let mut stop = std::pin::pin!(stop);
    let provider = retrying("configuration provider", retry, &mut stop, || {
        open_provider(&provider_location, &located.value, Opens::Writing)
    })
    .await?;
    let registry = retrying("Registry", retry, &mut stop, || {
        open_registry(located, Opens::Writing)
    })
    .await?;
    assemble_station(located, provider, registry)
}

/// Runs `open` until it succeeds, waiting between attempts as `retry` says and saying so on
/// standard error each time; ends with the last failure when the time to keep trying is spent,
/// when it cannot be retried, or when `stop` is ready.
async fn retrying<T>(
    what: &str,
    retry: ai6::bootstrap::StartRetry,
    stop: &mut (impl Future<Output = ()> + Unpin),
    mut open: impl FnMut() -> Result<T, OpenFailure>,
) -> Result<T, String> {
    let mut waited = Duration::ZERO;
    let mut attempt = 1_u32;
    loop {
        let failure = match open() {
            Ok(opened) => return Ok(opened),
            Err(failure) if !failure.retryable => return Err(failure.message),
            Err(failure) => failure.message,
        };
        let Some(wait) = retry.wait_after(attempt, waited) else {
            return Err(failure);
        };
        eprintln!(
            "ai6: attempt {attempt} to open the {what} failed: {failure}; trying again in {}",
            humanize(wait)
        );
        tokio::select! {
            () = tokio::time::sleep(wait) => {}
            () = &mut *stop => return Err(format!("stopped while waiting to open the {what}: {failure}")),
        }
        waited = waited.saturating_add(wait);
        attempt = attempt.saturating_add(1);
    }
}

/// `wait` as seconds for a log line.
fn humanize(wait: Duration) -> String {
    format!("{} s", wait.as_secs_f64())
}

fn check_lease(located: &Located<Bootstrap>) -> Result<(), String> {
    if located.value.registry.headquarters_lease().is_zero() {
        return Err("[registry] headquarters_lease must be positive".to_owned());
    }
    Ok(())
}

fn station_provider_location(located: &Located<Bootstrap>) -> Result<String, String> {
    located
        .provider_location()
        .map_err(|error| error.to_string())
}

/// A Station's parts, once its provider and Registry are open.
fn assemble_station(
    located: &Located<Bootstrap>,
    provider: Arc<dyn ai6::ConfigProvider>,
    registry: Arc<dyn ai6::RegistryBackend>,
) -> Result<Opened, String> {
    let text = |error: ai6::bootstrap::BootstrapError| error.to_string();
    let lease = located.value.registry.headquarters_lease();
    let provider_location = station_provider_location(located)?;
    let config_dir = if is_sql_location(&provider_location) {
        match located.dir() {
            Some(dir) => dir.to_path_buf(),
            None => ai6::bootstrap::platform_config_dir().map_err(text)?,
        }
    } else {
        PathBuf::from(&provider_location)
    };
    Ok(Opened {
        provider,
        registry,
        config_dir,
        state_dir: located.state_dir().map_err(text)?,
        identity_dir: located.identity_dir().map_err(text)?,
        secrets_dir: located.secrets_dir().map_err(text)?,
        lease,
    })
}

/// Runs `ai6 config schema|path|public`.
fn config_command(command: ConfigCommand) -> Result<String, String> {
    match command {
        ConfigCommand::Schema { section } => match section {
            None => Ok(ai6::settings::sections()
                .into_iter()
                .map(|(name, title)| format!("{name}\t{title}\n"))
                .collect()),
            Some(section) => {
                let schema = ai6::settings::schema(&section).ok_or_else(|| {
                    format!("no section {section:?}; `ai6 config schema` lists them")
                })?;
                serde_json::to_string_pretty(&guatiao_serde::Serializable::from(&schema))
                    .map(|text| format!("{text}\n"))
                    .map_err(|error| error.to_string())
            }
        },
        ConfigCommand::Path { .. } | ConfigCommand::Check { .. } => Ok(String::new()),
        ConfigCommand::Public {
            check: Some(served),
            ..
        } => check_public_config(&served),
        ConfigCommand::Public {
            output, bootstrap, ..
        } => public_config(output.as_deref(), &bootstrap),
    }
}

/// Runs `ai6 config public --check`: `served` is a file, or an `http://` or `https://` address
/// fetched through the system's trust and proxy. What it prints and fails with names keys, never a
/// value, and never the address.
fn check_public_config(served: &str) -> Result<String, String> {
    let (bytes, content_type) = if served.starts_with("http://") || served.starts_with("https://") {
        let agent = ai6::http::agent(
            ureq::config::Config::builder()
                .http_status_as_error(false)
                .build(),
        );
        let mut response = agent
            .get(served)
            .call()
            .map_err(|error| format!("the address did not answer: {error}"))?;
        let status = response.status().as_u16();
        if !(200..300).contains(&status) {
            return Err(format!("the address answered HTTP {status}, not the file"));
        }
        let content_type = response
            .headers()
            .get("content-type")
            .and_then(|value| value.to_str().ok())
            .map(str::to_owned);
        let bytes = response
            .body_mut()
            .read_to_vec()
            .map_err(|error| format!("the answer could not be read: {error}"))?;
        (bytes, content_type)
    } else {
        let bytes = std::fs::read(served).map_err(|error| format!("{served}: {error}"))?;
        (bytes, None)
    };
    let kept = ai6::bootstrap::public::check_public(&bytes, content_type.as_deref())
        .map_err(|error| error.to_string())?;
    Ok(format!(
        "the public config holds {kept} keys, every one on the allow list\n"
    ))
}

/// Runs `ai6 config check`: loads the stored configuration the way a Station starting here does
/// (`load_degraded`), prints each record left out and why, never its values, the ID of each green ink
/// record the Registry holds that does not read and how many are in an earlier shape (it writes
/// nothing: a Station's open rewrites those), then judges what it
/// loaded against the policy in force (the install's, the system file's and the stored `policies`
/// record), as a Station starting on it would. Fails when a record is left out, when a row cannot
/// move to this build's tables, when the configuration cannot be loaded at all, or when the policy
/// refuses anything.
fn config_check(station: Option<&str>, bootstrap: &BootstrapArg) -> Result<ExitCode, String> {
    // Read as `serve` reads it: a key this release does not declare is left out and reported, and
    // the file still serves, so it still checks.
    let located =
        Bootstrap::find_degraded(bootstrap.config.as_deref()).map_err(|error| error.to_string())?;
    for refused in &located.refused {
        println!("starting degraded, {refused}");
    }
    if let Some(note) = located.provider_note() {
        println!("{note}");
    }
    let provider_location = station_provider_location(&located)?;
    // A database that is not there yet, or holds nothing, is judged below, not refused here.
    let provider = open_provider_with(&provider_location, &located.value, Opens::Reading)
        .map_err(|failure| failure.message)?;
    // A Registry that does not open fails the check with the reason: nothing below is judged on a
    // store that could not be read.
    let registry =
        open_registry_with(&located, Opens::Reading).map_err(|failure| failure.message)?;
    let schemas = schema_moves(&located, &provider_location)?;
    for note in &schemas.notes {
        println!("{note}");
    }
    let station = station
        .or(located.value.station.id.as_deref())
        .unwrap_or_default();
    let snapshot = provider.load_degraded(station).map_err(|error| {
        let reason = format!(
            "the configuration cannot be read, and no record can be left out to read it: {error}"
        );
        match ai6::directorates::m::config::removed_key_note(&error.to_string()) {
            Some(note) => format!("{reason}\n{note}"),
            None => reason,
        }
    })?;
    for record in &snapshot.refused {
        println!("unreadable {record}");
    }
    let mut keys: Vec<String> = snapshot
        .refused
        .iter()
        .map(|record| format!("{} {}", record.family, record.key))
        .collect();
    // A green ink record this build cannot read is left out of a Mission's history, and named here
    // by its ID only; one in an earlier shape is counted, and left for a Station's open to rewrite.
    if let Ok(found) = registry.check_approvals() {
        if found.rewritten > 0 {
            println!(
                "green ink records in an earlier shape: {} (a Station or the gateway rewrites \
                 them as it opens the Registry)",
                found.rewritten
            );
        }
        for id in found.unreadable {
            println!("unreadable green ink record {id}");
            keys.push(format!("green ink {id}"));
        }
    }
    // A Mission record that does not read is named by its key: `ai6 registry brief` shows and
    // settles it.
    if let Ok(found) =
        ai6::directorates::registry::backend::BriefMendStore::unreadable_briefs(&*registry, 200)
    {
        for key in found {
            println!("unreadable brief {key} (`ai6 registry brief {key}` shows it)");
            keys.push(format!("brief {key}"));
        }
    }
    let unreadable = ai6::unreadable_notice(&keys);
    if let Some(notice) = &unreadable {
        println!("{notice}: this build would leave them out");
    }
    // A state file in the encoding of an earlier release is named by its path; this reads and
    // writes nothing.
    let mut state_files_stale = false;
    if let Ok(dir) = located.identity_dir() {
        let found =
            ai6::station::state_rewrite::inspect(&ai6::station::state_rewrite::station_files(&dir));
        for entry in found {
            use ai6::station::state_rewrite::Outcome;
            match entry.outcome {
                Outcome::Old => {
                    state_files_stale = true;
                    println!(
                        "{} is in the encoding of an earlier release: stop the Station and run `ai6 identity rewrite`",
                        entry.path.display()
                    );
                }
                Outcome::Unreadable => {
                    state_files_stale = true;
                    println!(
                        "{} reads in no encoding this build knows",
                        entry.path.display()
                    );
                }
                _ => {}
            }
        }
    }
    let mut check = ai6::station::config_check::check_station(&located, &snapshot, station);
    check
        .errors
        .extend(ai6::station::config_check::inline_secrets(
            provider.as_ref(),
            station,
        ));
    // The Registry holds the nodes' records; one that cannot be read leaves the note out.
    if let Ok(docs) =
        ai6::directorates::registry::node_grants::NodeGrantStore::host_documents(&*registry)
    {
        // A record counts only when the roots this Station pins vouch for its signature.
        let nodes = located
            .identity_dir()
            .ok()
            .and_then(|dir| ai6::station::node::run::open_node_vault(&dir, &registry, station).ok())
            .map_or_else(Vec::new, |vault| {
                ai6::station::node::trust::assemble(
                    &docs,
                    Some(&ai6::directorates::registry::node_seal::VaultChecker(vault)),
                    &std::collections::BTreeMap::new(),
                    ai6::station::node::local::unix_now(),
                    ai6::station::node::trust::DEFAULT_CLOCK_SKEW,
                )
                .nodes
            });
        check
            .notices
            .extend(ai6::station::config_check::ssh_theaters_on_station_hosts(
                &snapshot.settings.theaters,
                &nodes,
            ));
    }
    for line in check.lines() {
        println!("{line}");
    }
    if schemas.rows_stop {
        println!("this build would stop at its first start: mend or remove the rows named above");
    }
    if unreadable.is_none()
        && !check.refused()
        && !state_files_stale
        && !schemas.rows_stop
        && !schemas.at_fault
    {
        println!("every record reads and the policy refuses nothing");
        Ok(ExitCode::SUCCESS)
    } else {
        Ok(ExitCode::FAILURE)
    }
}

/// Runs `ai6 config public`. A key the allow list refused is named on standard error, so a person
/// who expected it to reach the page finds out; its value is not.
fn public_config(output: Option<&Path>, bootstrap: &BootstrapArg) -> Result<String, String> {
    let located = load_bootstrap(bootstrap)?;
    let public =
        ai6::bootstrap::public::public_file(&located.value).map_err(|error| error.to_string())?;
    for key in &public.left_out {
        eprintln!("ai6: warning: {key} is left out because it is not on the public allow list");
    }
    if let Some(instead) = &public.instead {
        eprintln!("ai6: warning: {instead}");
    }
    let Some(output) = output else {
        return Ok(public.text);
    };
    let same = located.path.as_deref().is_some_and(|own| {
        let canonical = |path: &Path| std::fs::canonicalize(path).ok();
        canonical(own).is_some() && canonical(own) == canonical(output)
    });
    if same {
        return Err(format!(
            "{} is this host's own file, which a public one must not replace",
            output.display()
        ));
    }
    std::fs::write(output, public.text)
        .map_err(|error| format!("{}: {error}", output.display()))?;
    Ok(format!("Wrote {}\n", output.display()))
}

/// The Station this command acts for: the bootstrap file's `[station] id`, else the ID a Station
/// keeps in its state directory, else none (`""`, the global records).
fn station_of(located: &Located<Bootstrap>, opened: &Opened) -> String {
    station_in(located, &opened.state_dir)
}

/// [`station_of`], given the state directory.
fn station_in(located: &Located<Bootstrap>, state_dir: &Path) -> String {
    if let Some(station) = &located.value.station.id {
        return station.clone();
    }
    std::fs::read_to_string(state_dir.join("station-id"))
        .map(|text| text.trim().to_owned())
        .unwrap_or_default()
}

/// Opens the configuration provider at `location`, connecting a SQL one with its `[registry]`
/// timeouts and `[provider]` password. One opened to read has its schema neither made nor moved
/// ([`ai6::SqlOptionsBuilder::migrate`]), and is refused when it holds none.
fn open_provider(
    location: &str,
    bootstrap: &Bootstrap,
    opens: Opens,
) -> Result<Arc<dyn ai6::ConfigProvider>, OpenFailure> {
    let provider = open_provider_with(location, bootstrap, opens)?;
    if opens == Opens::Reading {
        let options = provider_options(bootstrap, opens)?;
        holds_schema(&options, location).map_err(|error| provider_failure(location, &error))?;
    }
    Ok(provider)
}

/// Refuses a SQL database that holds no schema yet: a command that reads makes none, and its first
/// statement would fail in the database's own words.
fn holds_schema(options: &ai6::SqlOptions, location: &str) -> std::io::Result<()> {
    if is_sql_location(location)
        && options
            .schema_move(location)?
            .is_some_and(|moved| moved.from == 0)
    {
        return Err(std::io::Error::new(
            std::io::ErrorKind::NotFound,
            "it holds no tables of AI6 yet: the start of a Station makes them, and so does `ai6 \
             registry move`",
        ));
    }
    Ok(())
}

/// A database `located` names: its location, where its password comes from, and what a message
/// calls the password and the database.
struct NamedDatabase<'a> {
    location: String,
    password: Option<&'a SecretRef>,
    what: &'static str,
    name: &'static str,
}

/// The SQL databases of the roster at `provider_location` and of the Registry, once when they are
/// one.
fn sql_databases<'a>(
    located: &'a Located<Bootstrap>,
    provider_location: &str,
) -> Vec<NamedDatabase<'a>> {
    let mut found = vec![NamedDatabase {
        location: provider_location.to_owned(),
        password: located.value.provider.password.as_ref(),
        what: "provider",
        name: "configuration provider",
    }];
    if let Ok(location) = located.registry_location()
        && location != provider_location
    {
        found.push(NamedDatabase {
            location,
            password: located.registry_password(),
            what: "Registry",
            name: "Registry",
        });
    }
    found.retain(|database| {
        ["sqlite:", "postgres://", "postgresql://"]
            .iter()
            .any(|scheme| database.location.starts_with(scheme))
    });
    found
}

/// What [`schema_moves`] found.
#[derive(Default)]
struct Schemas {
    notes: Vec<String>,
    /// Whether a row would stop the open that moves it.
    rows_stop: bool,
    /// Whether a table of this build's is not as it declares it.
    at_fault: bool,
}

/// What a Station's open would move in the schema of the roster and of the Registry, one line
/// for each database that is behind this build, and what the tables of one at this build lack; the
/// check changes nothing. A newer schema is refused, naming both versions.
fn schema_moves(located: &Located<Bootstrap>, provider_location: &str) -> Result<Schemas, String> {
    let mut found = Schemas::default();
    let notes = &mut found.notes;
    for NamedDatabase {
        location,
        password,
        what,
        name,
    } in sql_databases(located, provider_location)
    {
        let options = sql_options(&located.value.registry, password, what)?
            .into_builder()
            .migrate(false)
            .build();
        let moved = options.schema_move(&location).map_err(|error| {
            let shown = coqui_db::location::redact(&location);
            format!("the {name} at {shown} cannot be read: {error}")
        })?;
        if let Some(moved) = moved {
            notes.push(format!("the {name}: {moved}"));
            let to_move = options.rows_to_move(&location).map_err(|error| {
                let shown = coqui_db::location::redact(&location);
                format!("the {name} at {shown} cannot be read: {error}")
            })?;
            if let Some(to_move) = to_move {
                if to_move.rows > 0 {
                    notes.push(format!(
                        "the {name}: rows its first start moves to this build's tables: {}",
                        to_move.rows
                    ));
                }
                notes.extend(to_move.drops.iter().map(|dropped| {
                    format!(
                        "the {name}: its first start drops {} ({} rows), which an earlier build \
                         kept for a way back to the build before it; from then on `ai6 registry \
                         move-back` leads to the build that ran last and no further",
                        dropped.table, dropped.rows
                    )
                }));
                found.rows_stop |= !to_move.unmovable.is_empty();
                notes.extend(to_move.unmovable.iter().map(|row| {
                    format!(
                        "the {name}: the first start would stop at the row keyed {:?} of {}: {}",
                        row.key, row.table, row.reason
                    )
                }));
            }
        } else if let Some(fault) = options.tables_at_fault(&location).map_err(|error| {
            let shown = coqui_db::location::redact(&location);
            format!("the {name} at {shown} cannot be read: {error}")
        })? {
            found.at_fault = true;
            notes.push(format!(
                "the {name}: its tables are not as this build made them, which a start does not \
                 look for and the first use of them meets: {fault}"
            ));
        }
    }
    Ok(found)
}

/// [`open_provider`] for a check, which reads what is there of a database with no schema too.
fn open_provider_with(
    location: &str,
    bootstrap: &Bootstrap,
    opens: Opens,
) -> Result<Arc<dyn ai6::ConfigProvider>, OpenFailure> {
    provider_options(bootstrap, opens)?
        .open_config(location)
        .map_err(|error| provider_failure(location, &error))
}

fn provider_options(bootstrap: &Bootstrap, opens: Opens) -> Result<ai6::SqlOptions, String> {
    Ok(sql_options(
        &bootstrap.registry,
        bootstrap.provider.password.as_ref(),
        "provider",
    )?
    .into_builder()
    .migrate(opens == Opens::Writing)
    .build())
}

fn provider_failure(location: &str, error: &std::io::Error) -> OpenFailure {
    let shown = coqui_db::location::redact(location);
    OpenFailure::of(
        format!("the configuration provider at {shown} cannot be opened: {error}"),
        error,
    )
}

/// Why a provider or Registry did not open, and whether trying again could help.
struct OpenFailure {
    message: String,
    retryable: bool,
    /// Whether it is a database nobody has made yet.
    unmade: bool,
}

impl OpenFailure {
    /// A failure `error` explains: retryable when the server could not be reached for now (the
    /// SQL backends report that as `ConnectionRefused`).
    fn of(message: String, error: &std::io::Error) -> Self {
        Self {
            message,
            retryable: error.kind() == std::io::ErrorKind::ConnectionRefused,
            unmade: error.kind() == std::io::ErrorKind::NotFound,
        }
    }
}

impl From<String> for OpenFailure {
    fn from(message: String) -> Self {
        Self {
            message,
            retryable: false,
            unmade: false,
        }
    }
}

impl From<OpenFailure> for String {
    fn from(failure: OpenFailure) -> Self {
        failure.message
    }
}

/// Opens the Registry the bootstrap file names. One opened to read is left as it is, the records an
/// earlier build wrote in it too, and is refused when it is a database that holds no schema.
fn open_registry(
    located: &Located<Bootstrap>,
    opens: Opens,
) -> Result<Arc<dyn ai6::RegistryBackend>, OpenFailure> {
    let registry = open_registry_with(located, opens)?;
    if opens == Opens::Reading {
        let (location, options) = registry_options(located, opens)?;
        holds_schema(&options, &location).map_err(|error| registry_failure(&location, &error))?;
    }
    Ok(registry)
}

/// [`open_registry`] for a check, which reads what is there of a database with no schema too.
fn open_registry_with(
    located: &Located<Bootstrap>,
    opens: Opens,
) -> Result<Arc<dyn ai6::RegistryBackend>, OpenFailure> {
    let (location, options) = registry_options(located, opens)?;
    options
        .open_registry(&location)
        .map_err(|error| registry_failure(&location, &error))
}

/// Where the Registry is, and what it is opened with.
fn registry_options(
    located: &Located<Bootstrap>,
    opens: Opens,
) -> Result<(String, ai6::SqlOptions), String> {
    let location = located
        .registry_location()
        .map_err(|error| error.to_string())?;
    let options = sql_options(
        &located.value.registry,
        located.registry_password(),
        "Registry",
    )?
    .into_builder()
    .migrate(opens == Opens::Writing)
    .build();
    Ok((location, options))
}

fn registry_failure(location: &str, error: &std::io::Error) -> OpenFailure {
    let shown = coqui_db::location::redact(location);
    OpenFailure::of(
        format!("the Registry at {shown} cannot be opened: {error}"),
        error,
    )
}

/// The provider library policy of this host for `snapshot`: its `plugin` records, under
/// `[station.plugins] profile` when set.
fn plugin_policy(
    located: &Located<Bootstrap>,
    state_dir: &Path,
    snapshot: &ai6::ConfigSnapshot,
) -> ai6::station::plugins::PluginPolicy {
    let policy = ai6::station::plugins::PluginPolicy::builder(snapshot.settings.pins.clone())
        .pin_origins(snapshot.settings.pin_origins.clone())
        .work_dir(state_dir.join("plugins"))
        .policy_handle(ai6::station::config_check::handle_for(
            located,
            snapshot.settings.policies.clone(),
        ));
    match located.value.station.plugins.profile {
        Some(profile) => policy.profile(profile),
        None => policy,
    }
    .build()
}

fn load_plugin_policy(
    pins: Option<&Path>,
    default_pins: Option<&Path>,
    profile: Option<ai6::PluginProfile>,
    state_dir: &Path,
) -> Result<ai6::station::plugins::PluginPolicy, String> {
    ai6::station::plugins::PluginPolicy::load(pins, default_pins, profile)
        .map(|policy| {
            policy
                .into_builder()
                .work_dir(state_dir.join("plugins"))
                .build()
        })
        .map_err(|error| error.to_string())
}

/// Runs `ai6 plugins keygen|sign|pin|check`. Neither a private key nor a command-line `KEY` that
/// turned out not to be one is ever printed.
fn plugins_command(opens: Opens, command: PluginsCommand) -> ExitCode {
    use ai6::station::plugins::{self, PublisherSigner};
    let failed = |subject: &Path, error: std::io::Error| {
        eprintln!("ai6: {}: {error}", subject.display());
        ExitCode::FAILURE
    };
    match command {
        PluginsCommand::Keygen { out } => match PublisherSigner::generate(&out) {
            Ok(signer) => {
                println!("publisher = \"{}\"", signer.public_key());
                if cfg!(windows) {
                    eprintln!(
                        "ai6: {} takes the access list of its directory: keep it where only you can read it",
                        out.display()
                    );
                }
                ExitCode::SUCCESS
            }
            Err(error) => failed(&out, error),
        },
        PluginsCommand::Sign { key, paths } => {
            let signer = match PublisherSigner::read(&key) {
                Ok(signer) => signer,
                Err(error) => return failed(&key, error),
            };
            for path in &paths {
                match signer.sign(path) {
                    Ok(signature) => println!("{}", signature.display()),
                    Err(error) => return failed(path, error),
                }
            }
            ExitCode::SUCCESS
        }
        PluginsCommand::Pin {
            publisher,
            import,
            scope,
            station_pins,
            output,
            bootstrap,
            paths,
        } => {
            let publisher = match publisher.as_deref().map(publisher_of).transpose() {
                Ok(publisher) => publisher,
                Err(error) => {
                    eprintln!("ai6: --publisher: {error}");
                    return ExitCode::FAILURE;
                }
            };
            let mut pins = ai6::PinSet::new();
            for path in &paths {
                let entry = match publisher {
                    Some(key) => plugins::publisher_entry(path, key),
                    None => plugins::pin_entry(path),
                };
                match entry {
                    Ok(entry) => pins = pins.library(entry),
                    Err(error) => return failed(path, error),
                }
            }
            print_pin_findings(&pins);
            if import {
                return match import_pins(
                    &pins,
                    scope.as_deref().unwrap_or_default(),
                    station_pins,
                    &bootstrap,
                    opens,
                ) {
                    Ok(changes) => {
                        print!("{changes}");
                        ExitCode::SUCCESS
                    }
                    Err(error) => {
                        eprintln!("ai6: {error}");
                        ExitCode::FAILURE
                    }
                };
            }
            match ai6::bootstrap::format::to_string(output.format(), &pins) {
                Ok(text) => {
                    print!("{text}");
                    ExitCode::SUCCESS
                }
                Err(error) => {
                    eprintln!("ai6: {error}");
                    ExitCode::FAILURE
                }
            }
        }
        PluginsCommand::Check { bootstrap, paths } => match plugins_check(&bootstrap, opens, paths)
        {
            Ok(code) => code,
            Err(error) => {
                eprintln!("ai6: {error}");
                ExitCode::FAILURE
            }
        },
    }
}

/// Prints, on standard error, what the shipped `default` policy says of the pin set itself: a
/// publisher's signature that admits a library with no digest beside it, and the like.
fn print_pin_findings(pins: &ai6::PinSet) {
    let facts = ai6::directorates::m::policies::facts::StationFacts::of(
        &ai6::Roster::default(),
        None,
        Some(pins),
        None,
        false,
    );
    if let Ok(findings) =
        ai6::directorates::m::policies::EffectivePolicy::shipped_default().judge_facts(&facts)
    {
        for finding in findings.found {
            eprintln!("ai6: {}", finding.line());
        }
    }
}

/// Runs `ai6 plugins pin --import`: stores each entry of `pins` as the `plugin` record of its file
/// name at `scope`, as one change, and returns a line per library saying whether it was added,
/// changed or already so. A record that already says the same is not written again.
fn import_pins(
    pins: &ai6::PinSet,
    scope: &str,
    station_pins: StationPins,
    bootstrap: &BootstrapArg,
    opens: Opens,
) -> Result<String, String> {
    use ai6::{ConfigRecord, ConfigScope};
    let scope = ConfigScope::parse(scope)
        .ok_or_else(|| format!("--scope {scope:?}: \"\" or station:<id>"))?;
    let mut files: Vec<&str> = pins
        .libraries
        .iter()
        .map(|library| library.file.as_str())
        .collect();
    files.sort_unstable();
    if let Some(twice) = files.windows(2).find(|pair| pair[0] == pair[1]) {
        return Err(format!("two libraries are named {:?}", twice[0]));
    }
    let located = load_bootstrap(bootstrap)?;
    let location = located
        .provider_location()
        .map_err(|error| error.to_string())?;
    let provider = open_provider(&location, &located.value, opens)?;
    let held = provider
        .definitions(ConfigRecord::Plugin, &scope)
        .map_err(|error| error.to_string())?;
    if !held.writable {
        return Err(format!(
            "the configuration provider at {} takes no changes: add the entries `ai6 plugins pin` \
             prints to its plugins file instead",
            coqui_db::location::redact(&location)
        ));
    }
    let mut report = String::new();
    let mut records = Vec::new();
    for library in &pins.libraries {
        let stored = held
            .records
            .iter()
            .find(|(file, _)| *file == library.file)
            .map(|(_, definition)| {
                let entry = definition.clone().with("file", library.file.as_str());
                entry.read::<ai6::LibraryPin>().map_or_else(
                    |_| "an entry it cannot read".to_owned(),
                    |old| pin_terms(&old),
                )
            });
        let now = pin_terms(library);
        match stored {
            Some(before) if before == now => {
                report.push_str(&format!("unchanged {}: {now}\n", library.file));
                continue;
            }
            Some(before) => {
                report.push_str(&format!("changed {}: {before} -> {now}\n", library.file));
            }
            None => report.push_str(&format!("added {}: {now}\n", library.file)),
        }
        let mut definition = ai6::StoredRecord::from_serde(library)?;
        definition.remove("file");
        records.push((ConfigRecord::Plugin, library.file.clone(), definition));
    }
    if !records.is_empty() {
        if held.records.is_empty() {
            let refused = ai6::station::plugins::refused_by_first_pin(
                &located.value.station.plugins.scan_paths(),
                pins,
            );
            if !refused.is_empty() {
                report.push_str(
                    "the first pin makes the Station run `strict`: these libraries it now finds are \
                     not loaded unless you pin them too:\n",
                );
                for library in &refused {
                    report.push_str(&format!("  {library}\n"));
                }
            }
        }
        provider
            .put_all(&scope, &records)
            .map_err(|error| error.to_string())?;
        let station = match &scope {
            ConfigScope::Station(id) => id.clone(),
            _ => String::new(),
        };
        provider.load(&station).map_err(|error| error.to_string())?;
    }
    report.push_str(&format!(
        "{} of {} plugin records written at {scope}; a Station applies them at restart\n",
        records.len(),
        pins.libraries.len()
    ));
    if scope == ConfigScope::Global {
        report.push_str(&station_pin_report(
            provider.as_ref(),
            &located,
            pins,
            station_pins,
        )?);
    }
    Ok(report)
}

/// The Stations whose own `plugin` record for a file of `pins` pins another digest than the global
/// record just written: listed, and under `replace` rewritten where that Station reported the
/// new library's digest.
fn station_pin_report(
    provider: &dyn ai6::ConfigProvider,
    located: &Located<Bootstrap>,
    pins: &ai6::PinSet,
    mode: StationPins,
) -> Result<String, String> {
    let mut new = Vec::new();
    for library in &pins.libraries {
        let mut definition = ai6::StoredRecord::from_serde(library)?;
        definition.remove("file");
        new.push((library.file.clone(), definition));
    }
    let conflicts =
        ai6::station_pin_conflicts(provider, &new).map_err(|error| error.to_string())?;
    let mut report = String::new();
    if conflicts.is_empty() {
        return Ok(report);
    }
    let (replaced, left) = if mode == StationPins::Replace {
        // Read alone, whatever the roster's database is opened for.
        let registry = open_registry(located, Opens::Reading).map_err(String::from)?;
        let reports =
            ai6::reported_libraries(registry.as_ref()).map_err(|error| error.to_string())?;
        ai6::replace_station_pins(provider, conflicts, &new, &reports)
            .map_err(|error| error.to_string())?
    } else {
        (Vec::new(), conflicts)
    };
    for pin in &replaced {
        report.push_str(&format!("replaced {pin}\n"));
    }
    if !left.is_empty() {
        report.push_str(
            "these Stations keep their own pin, which overrides the global one (`--station-pins \
             replace` rewrites it where the Station reported the new library):\n",
        );
        for pin in &left {
            report.push_str(&format!("  {pin}\n"));
        }
    }
    Ok(report)
}

/// What a pin-set entry accepts, in words: `pin sha256:..`, `publisher ed25519:..`, or both
/// joined by `or`, or by `and` under `require = "both"`; then, for a script library, the
/// provider kinds it may reach (`reach KIND, KIND`), so a change of reach is a change.
fn pin_terms(library: &ai6::LibraryPin) -> String {
    let terms: Vec<String> = [
        library.pin.map(|pin| format!("pin {pin}")),
        library.publisher.map(|key| format!("publisher {key}")),
    ]
    .into_iter()
    .flatten()
    .collect();
    let joiner = if library.require == ai6::Require::Both {
        " and "
    } else {
        " or "
    };
    let mut reach: Vec<&str> = library.reach.iter().map(String::as_str).collect();
    reach.sort_unstable();
    reach.dedup();
    let mut terms = terms.join(joiner);
    if !reach.is_empty() {
        terms.push_str(&format!(" reach {}", reach.join(", ")));
    }
    terms
}

/// The publisher `--publisher` names: `ed25519:HEX`, else the public half of the key in that file.
fn publisher_of(text: &str) -> Result<ai6::PublisherKey, String> {
    if let Ok(key) = text.parse() {
        return Ok(key);
    }
    ai6::station::plugins::PublisherSigner::read(Path::new(text))
        .map(|signer| signer.public_key())
        .map_err(|error| format!("not ed25519:HEX, nor a key file ({})", error.kind()))
}

/// Prints the verdict on each library named, or on `[station.plugins] paths`, against the `plugin` records
/// of this host's Station. Opens the configuration provider and nothing else.
fn plugins_check(
    bootstrap: &BootstrapArg,
    opens: Opens,
    paths: Vec<PathBuf>,
) -> Result<ExitCode, String> {
    let located = load_bootstrap(bootstrap)?;
    let location = located
        .provider_location()
        .map_err(|error| error.to_string())?;
    let provider = open_provider(&location, &located.value, opens)?;
    let state_dir = located.state_dir().map_err(|error| error.to_string())?;
    let snapshot = provider
        .load(&station_in(&located, &state_dir))
        .map_err(|error| error.to_string())?;
    let paths = if paths.is_empty() {
        located.value.station.plugins.scan_paths()
    } else {
        paths
    };
    let pins = snapshot.settings.pins.unwrap_or_default();
    let summary = ai6::station::plugins::check_libraries(&paths, &pins);
    print_pin_findings(&pins);
    for library in &summary.checked {
        println!("{}  {}  {}", library.path, library.digest, library.verdict);
    }
    for skipped in &summary.skipped {
        println!("skipped: {skipped}");
    }
    for problem in summary.failed.iter().chain(&summary.unreadable) {
        eprintln!("ai6: {problem}");
    }
    for notice in &summary.notices {
        log("ai6", notice.clone());
    }
    if summary.checked.is_empty() {
        eprintln!("ai6: no AI6 provider library to check");
    }
    let refused = summary
        .checked
        .iter()
        .any(|library| !library.verdict.starts_with("accepted"));
    Ok(
        if refused
            || summary.checked.is_empty()
            || !summary.failed.is_empty()
            || !summary.unreadable.is_empty()
        {
            ExitCode::FAILURE
        } else {
            ExitCode::SUCCESS
        },
    )
}

/// Reads the hook input, asks the gate, and prints a denial when it holds the command; a
/// failure to read the input or to decide denies too.
async fn green_ink_gate(cable_url: Option<String>) -> ExitCode {
    use ai6::directorates::section_00::gate::{GateClient, deny, pre_tool_use};
    use std::io::Read;
    let mut input = String::new();
    if std::io::stdin().read_to_string(&mut input).is_err() {
        println!(
            "{}",
            deny(
                "Green ink: the hook input could not be read, so the command is held. No                  request was filed: the Station was not asked."
            )
        );
        return ExitCode::SUCCESS;
    }
    let decision = tokio::task::spawn_blocking(move || {
        let client = GateClient::from_process_environment(cable_url);
        pre_tool_use(&input, client.as_ref())
    })
    .await
    .unwrap_or_else(|_| {
        Some(deny(
            "Green ink: the gate failed while deciding, so the command is held. No request was              filed: the Station was not asked.",
        ))
    });
    if let Some(decision) = decision {
        println!("{decision}");
    }
    ExitCode::SUCCESS
}

/// Runs the overlay hooks of one event for the harness's hook input on standard input.
fn overlay_hook(harness: &str, hooks: &str) -> ExitCode {
    use ai6::directorates::section_00::overlay_hook::claude_code;
    use std::io::Read;
    let mut input = String::new();
    // Unreadable input is a hook run with no input: each hook is still told what is known.
    if std::io::stdin().read_to_string(&mut input).is_err() {
        input.clear();
    }
    let hooks: Vec<ai6::RunHook> = match serde_json::from_str(hooks) {
        Ok(hooks) if harness == "claude-code" => hooks,
        Ok(_) => {
            eprintln!("ai6 overlay-hook: no hooks for harness {harness:?}");
            return ExitCode::SUCCESS;
        }
        Err(error) => {
            eprintln!("ai6 overlay-hook: the hooks could not be read: {error}");
            return ExitCode::SUCCESS;
        }
    };
    let (answer, lines) = claude_code(&hooks, &input);
    for line in lines {
        eprintln!("{line}");
    }
    if !answer.is_empty() {
        println!("{answer}");
    }
    ExitCode::SUCCESS
}

/// Reads the hook input and prints a denial when the fetch's host is one of `deny`, or not one
/// of `hosts` when it is given; a failure to read the input denies too.
fn assistant_web_gate(hosts: &[String], deny: &[String]) -> ExitCode {
    use ai6::directorates::section_00::gate::web_fetch_gate;
    use std::io::Read;
    let mut input = String::new();
    // Unreadable input is not hook input, which the gate denies.
    if std::io::stdin().read_to_string(&mut input).is_err() {
        input.clear();
    }
    if let Some(decision) = web_fetch_gate(&input, hosts, deny) {
        println!("{decision}");
    }
    ExitCode::SUCCESS
}

async fn runner_command(command: RunnerCommand) -> ExitCode {
    let resolve = |state_dir: Option<PathBuf>| match state_dir {
        Some(dir) => Ok(dir),
        None => ai6::station::runner::default_state_dir(),
    };
    match command {
        RunnerCommand::Serve(args) => {
            let state_dir = match resolve(args.state_dir) {
                Ok(dir) => dir,
                Err(error) => {
                    eprintln!("ai6: runner state directory: {error}");
                    return ExitCode::FAILURE;
                }
            };
            let settings = match args.settings.as_deref() {
                None => ai6::station::runner::RunnerHandoff::default(),
                Some(path) => {
                    let read = if path == std::path::Path::new("-") {
                        let mut bytes = Vec::new();
                        std::io::Read::read_to_end(&mut std::io::stdin(), &mut bytes)
                            .and_then(|_| ai6::station::runner::RunnerHandoff::parse(&bytes))
                    } else {
                        ai6::station::runner::RunnerHandoff::read(path)
                    };
                    match read {
                        Ok(settings) => settings,
                        Err(error) => {
                            eprintln!("ai6: runner settings {}: {error}", path.display());
                            return ExitCode::FAILURE;
                        }
                    }
                }
            };
            if args.detach {
                let mut arguments: Vec<std::ffi::OsString> =
                    vec!["--state-dir".into(), state_dir.clone().into()];
                if args.settings.is_some() {
                    // Settings read from standard input reach the detached runner as a file.
                    let path = state_dir.join(ai6::station::runner::SETTINGS_FILE);
                    let written = settings.to_json_bytes().and_then(|bytes| {
                        std::fs::create_dir_all(&state_dir)?;
                        std::fs::write(&path, bytes)
                    });
                    if let Err(error) = written {
                        eprintln!("ai6: runner settings {}: {error}", path.display());
                        return ExitCode::FAILURE;
                    }
                    arguments.extend(["--settings".into(), path.into()]);
                }
                if let Some(listen) = args.listen {
                    arguments.extend(["--listen".into(), listen.to_string().into()]);
                }
                for path in &args.plugin_paths {
                    arguments.extend(["--plugin-path".into(), path.into()]);
                }
                if let Some(terminal) = &args.terminal {
                    arguments.extend(["--terminal".into(), terminal.into()]);
                }
                if let Some(pins) = &args.pins.plugin_pins {
                    arguments.extend(["--pins".into(), pins.into()]);
                }
                if let Some(profile) = args.pins.plugin_profile {
                    arguments.extend([
                        "--plugin-profile".into(),
                        ai6_diptel::word_of(&profile).into(),
                    ]);
                }
                let started = std::env::current_exe().and_then(|program| {
                    ai6::station::runner::spawn_detached(
                        &program,
                        &arguments,
                        &state_dir,
                        &settings.runner,
                    )
                });
                return match started {
                    Ok(info) => {
                        println!(
                            "{}",
                            serde_json::to_string(&info).unwrap_or_else(|_| info.address.clone())
                        );
                        ExitCode::SUCCESS
                    }
                    Err(error) => {
                        eprintln!("ai6: runner did not start: {error}");
                        ExitCode::FAILURE
                    }
                };
            }
            let default_pins = match ai6::bootstrap::platform_config_dir()
                .ok()
                .map(|dir| ai6::PinSet::file_in(&dir))
                .transpose()
            {
                Ok(found) => found.flatten(),
                Err(error) => {
                    eprintln!("ai6: provider library pins: {error}");
                    return ExitCode::FAILURE;
                }
            };
            let policy = match load_plugin_policy(
                args.pins.plugin_pins.as_deref(),
                default_pins.as_deref(),
                args.pins.plugin_profile,
                &state_dir,
            ) {
                Ok(policy) => policy,
                Err(error) => {
                    eprintln!("ai6: provider library pins: {error}");
                    return ExitCode::FAILURE;
                }
            };
            let mut config = ai6::station::runner::RunnerConfig::new(&state_dir)
                .plugin_paths(args.plugin_paths)
                .plugin_policy(policy)
                .limits(settings.runner)
                .provider_configs(settings.providers);
            if let Some(listen) = args.listen {
                config = config.listen(listen);
            }
            if let Some(terminal) = args.terminal {
                config = config.terminal(terminal);
            }
            match ai6::station::runner::serve(config, termination_signal()).await {
                Ok(()) => ExitCode::SUCCESS,
                Err(error) => {
                    eprintln!("ai6: runner failed: {error}");
                    ExitCode::FAILURE
                }
            }
        }
        RunnerCommand::Connect { state_dir } => {
            let state_dir = match resolve(state_dir) {
                Ok(dir) => dir,
                Err(error) => {
                    eprintln!("ai6: runner state directory: {error}");
                    return ExitCode::FAILURE;
                }
            };
            let settings = match ai6::station::runner::RunnerHandoff::in_state_dir(&state_dir) {
                Ok(settings) => settings,
                Err(error) => {
                    eprintln!("ai6: runner settings: {error}");
                    return ExitCode::FAILURE;
                }
            };
            let relayed = tokio::task::spawn_blocking(move || {
                ai6::station::runner::connect_stdio(&state_dir, &settings.runner)
            })
            .await;
            match relayed {
                Ok(Ok(())) => ExitCode::SUCCESS,
                Ok(Err(error)) => {
                    eprintln!("ai6: {error}");
                    ExitCode::from(ai6::station::runner::CONNECT_NOT_RUNNING)
                }
                Err(error) => {
                    eprintln!("ai6: runner connect failed: {error}");
                    ExitCode::FAILURE
                }
            }
        }
    }
}

/// Runs `ai6 theater …`. Blocks on the Theater's transport.
fn theater_command(opens: Opens, command: TheaterCommand) -> ExitCode {
    match command {
        TheaterCommand::Provision {
            theater,
            check,
            bootstrap,
            plugin_paths,
            plugin_profile,
        } => provision_command(
            &theater,
            check,
            (&bootstrap, opens),
            plugin_paths,
            plugin_profile,
        ),
        TheaterCommand::Dial(args) => dial::run(&args),
        // Served from `main`, which owns the stop signal.
        TheaterCommand::Serve { .. } => ExitCode::FAILURE,
        TheaterCommand::Grant {
            peer,
            allow,
            fs_root,
            program,
            forward_connect,
            forward_listen,
            expires,
            bootstrap,
        } => theater_grant(
            &bootstrap,
            &peer,
            allow,
            fs_root,
            program,
            (forward_connect, forward_listen),
            expires,
        ),
        TheaterCommand::Grants { bootstrap } => theater_grants(&bootstrap, opens),
        TheaterCommand::Repair { verb, bootstrap } => theater_repair(&bootstrap, opens, verb),
        TheaterCommand::GitStream { endpoint, service } => git_stream(&endpoint, &service),
    }
}

/// Runs `ai6 theater git-stream`.
fn git_stream(endpoint: &str, service: &str) -> ExitCode {
    match ai6::station::share::stream(
        endpoint,
        service,
        std::io::stdin(),
        &mut std::io::stdout(),
        &mut std::io::stderr(),
    ) {
        Ok(0) => ExitCode::SUCCESS,
        Ok(code) => ExitCode::from(u8::try_from(code).unwrap_or(1)),
        Err(error) => {
            eprintln!("ai6: {error}");
            ExitCode::FAILURE
        }
    }
}

/// The tables of the `station` record this Station reads, of which a node runs by `[node]` and by
/// the waits of `[publisher]`; `None` when the provider or the record cannot be read now.
fn node_record(
    located: &Located<Bootstrap>,
    state_dir: &Path,
    opens: Opens,
) -> Option<ai6::station::limits::StationLimits> {
    let location = station_provider_location(located).ok()?;
    let provider = open_provider(&location, &located.value, opens).ok()?;
    let station = station_in(located, state_dir);
    let snapshot = provider.load_degraded(&station).ok()?;
    Some(snapshot.settings.station.limits())
}

/// The Operations with a checkout that the configuration names, for a node that serves with no
/// Station beside it to say which checkouts it lends. Empty when the configuration cannot be read.
fn node_operations(
    located: &Located<Bootstrap>,
    state_dir: &Path,
    opens: Opens,
) -> Vec<ai6::station::share::Share> {
    let read = || -> Option<ai6::ConfigSnapshot> {
        let location = station_provider_location(located).ok()?;
        let provider = open_provider(&location, &located.value, opens).ok()?;
        provider.load_degraded(&station_in(located, state_dir)).ok()
    };
    read().map_or_else(Vec::new, |snapshot| {
        snapshot
            .roster
            .operations()
            .filter_map(|operation| {
                Some(ai6::station::share::Share {
                    operation: operation.id.clone(),
                    path: operation.path.clone()?,
                    stations: operation.stations.clone(),
                })
            })
            .collect()
    })
}

/// The address the node links to: `[unex] url`, else the gateway on this host. No `station_token` is
/// asked for, unlike for publishing: the node proves itself with its own key.
fn node_gateway_url(located: &Located<Bootstrap>) -> Result<Option<String>, String> {
    if let Some(url) = &located.value.unex.url {
        return Ok(Some(url.clone()));
    }
    Ok(ai6::bootstrap::local_token::local_station_channel(located)?.map(|(url, _)| url))
}

/// The Universal Exports this Station's node links to by `limits`; none when no address of one is
/// known. An address or a `ca_file` that cannot be used is said and leaves the node without that
/// link, since the node still serves the ways that do not need it.
fn node_gateway(
    located: &Located<Bootstrap>,
    limits: Option<ai6::station::limits::PublisherLimits>,
) -> Option<ai6::station::node::gateway::NodeGateway> {
    let unex = &located.value.unex;
    let found = || -> Result<Option<ai6::station::node::gateway::NodeGateway>, String> {
        let url = node_gateway_url(located)?;
        let Some(url) = url else {
            return Ok(None);
        };
        let certificates = unex
            .ca_file
            .as_deref()
            .map(ai6::bootstrap::read_ca_file)
            .transpose()
            .map_err(|error| format!("[unex] ca_file: {error}"))?
            .unwrap_or_default();
        let gateway = ai6::station::node::gateway::NodeGateway::try_new(&url, &certificates)
            .map_err(|error| error.to_string())?;
        Ok(Some(gateway.limits(limits.unwrap_or_default())))
    };
    found().unwrap_or_else(|why| {
        eprintln!("ai6: warning: the node keeps no link to Universal Exports: {why}");
        None
    })
}

/// What the node process runs by: this Station's ID, the Registry it opens, the sealing directory
/// whose trust roots every document of the Registry is checked against and whose key signs its
/// record, and the directories its default grant reaches.
///
/// The default grant's file roots are the Station's log directory, the directory incoming releases
/// are staged in and what `[node] file_roots` adds: never the state directory (the node's key, the
/// Station's identity and the Registry login), the configuration directory or the installed
/// releases, because whoever may read or write there is the Station.
fn node_run_config(
    station: &str,
    state_dir: &Path,
    identity_dir: Option<PathBuf>,
    config_path: Option<PathBuf>,
    node: &ai6::bootstrap::NodeBootstrap,
    limits: ai6::station::limits::NodeLimits,
    open: ai6::station::node::run::OpenRegistry,
) -> ai6::station::node::run::RunConfig {
    use ai6::station::node::roots::{Layout, default_roots};
    let layout = Layout::new(state_dir)
        .identity_dir(identity_dir.clone())
        .config_path(config_path.clone())
        .install_dir(limits.install_dir.as_deref().map(PathBuf::from));
    let roots = default_roots(&layout, &limits.file_roots);
    for why in &roots.refused {
        eprintln!("ai6: warning: [node] file_roots entry left out: {why}");
    }
    let mut config = ai6::station::node::run::RunConfig::new(state_dir, limits)
        .station(station)
        .registry(open)
        .config_path(config_path)
        .headquarters_stations(node.headquarters.clone())
        .headquarters_any(node.headquarters_any)
        .default_roots(roots.roots);
    if let Some(dir) = identity_dir {
        config = config.sealing_dir(dir);
    }
    config
}

/// Runs `ai6 theater grant`.
fn theater_grant(
    bootstrap: &BootstrapArg,
    peer: &str,
    allow: Vec<String>,
    fs_roots: Vec<String>,
    programs: Vec<String>,
    (forward_connect, forward_listen): (Vec<String>, Vec<String>),
    expires: Option<String>,
) -> ExitCode {
    use ai6::station::node::local::{LocalGrant, LocalGrants, unix_now};
    let run = || -> Result<String, String> {
        let located = load_bootstrap(bootstrap)?;
        let state_dir = located.state_dir().map_err(|error| error.to_string())?;
        let now = unix_now();
        let mut grant = LocalGrant::new(peer, allow, now);
        grant.made_by = std::env::var("USER")
            .or_else(|_| std::env::var("USERNAME"))
            .unwrap_or_default();
        grant.fs_roots = fs_roots;
        grant.programs = programs;
        grant.forward_connect = forward_connect;
        grant.forward_listen = forward_listen;
        if let Some(span) = expires {
            let span = ai6::station::node::grant::parse_span(&span)?;
            grant.expires_at = Some(now + span.as_secs_f64());
        }
        LocalGrants::new(&state_dir)
            .add(grant)
            .map_err(|error| error.to_string())?;
        Ok(format!("granted {peer} on this host's node\n"))
    };
    match run() {
        Ok(text) => {
            print!("{text}");
            ExitCode::SUCCESS
        }
        Err(error) => {
            eprintln!("ai6: {error}");
            ExitCode::FAILURE
        }
    }
}

/// Runs `ai6 theater grants`.
fn theater_grants(bootstrap: &BootstrapArg, opens: Opens) -> ExitCode {
    use ai6::directorates::registry::node_grants::NodeGrantStore as _;
    use ai6::station::node::local::LocalGrants;
    let located = match load_bootstrap(bootstrap) {
        Ok(located) => located,
        Err(error) => {
            eprintln!("ai6: {error}");
            return ExitCode::FAILURE;
        }
    };
    let state_dir = match located.state_dir() {
        Ok(dir) => dir,
        Err(error) => {
            eprintln!("ai6: {error}");
            return ExitCode::FAILURE;
        }
    };
    let local = match LocalGrants::new(&state_dir).all() {
        Ok(local) => local,
        Err(error) => {
            eprintln!("ai6: the grants made on this host cannot be read: {error}");
            return ExitCode::FAILURE;
        }
    };
    for held in &local {
        println!(
            "local     {}  allow {}{}{}{}{}{}",
            held.peer,
            held.allow.join(","),
            listed("fs-root", &held.fs_roots),
            listed("program", &held.programs),
            listed("forward-connect", &held.forward_connect),
            listed("forward-listen", &held.forward_listen),
            held.expires_at
                .map_or_else(String::new, |end| format!("  expires {end:.0}")),
        );
    }
    let station = station_in(&located, &state_dir);
    match open_registry(&located, opens) {
        Ok(registry) => match registry.node_grants() {
            Ok(grants) => {
                for held in grants
                    .iter()
                    .filter(|held| station.is_empty() || held.node.covers(&station))
                {
                    println!(
                        "registry  {}  node {}  to {}  allow {}{}{}{}{}",
                        held.id,
                        held.node,
                        held.subject,
                        held.allow.join(","),
                        listed("fs-root", &held.fs_roots),
                        listed("forward-connect", &held.forward_connect),
                        listed("forward-listen", &held.forward_listen),
                        held.expires_at
                            .map_or_else(String::new, |end| format!("  expires {end:.0}")),
                    );
                }
            }
            Err(error) => eprintln!("ai6: the Registry's grants cannot be read: {error}"),
        },
        Err(failure) => eprintln!("ai6: the Registry cannot be opened: {}", failure.message),
    }
    ExitCode::SUCCESS
}

/// `  label a,b` for a list a grant holds, nothing for an empty one.
fn listed(label: &str, entries: &[String]) -> String {
    if entries.is_empty() {
        String::new()
    } else {
        format!("  {label} {}", entries.join(","))
    }
}

/// The check-ins of the Station this host runs. The Registry is opened again at each question until it
/// opens: the Station an install starts makes or moves the schema that this command only reads.
struct StationCheckIns {
    located: Located<Bootstrap>,
    station: String,
    opens: Opens,
    registry: std::sync::Mutex<Option<ai6::station::node::repair::RegistryCheckIns>>,
}

impl StationCheckIns {
    /// Opens the Registry at once where it can: a handle opened now goes on reading after a later
    /// build moved the schema, and one opened then is refused.
    fn new(located: Located<Bootstrap>, station: String, opens: Opens) -> Self {
        let this = Self {
            located,
            station,
            opens,
            registry: std::sync::Mutex::new(None),
        };
        let first = this.open().ok();
        Self {
            registry: std::sync::Mutex::new(first),
            ..this
        }
    }

    fn open(&self) -> Result<ai6::station::node::repair::RegistryCheckIns, String> {
        let registry = open_registry(&self.located, self.opens)?;
        Ok(ai6::station::node::repair::RegistryCheckIns::new(
            registry,
            self.station.clone(),
        ))
    }
}

impl ai6::station::node::repair::CheckIns for StationCheckIns {
    fn last_seen(&self, within: Duration) -> Result<Option<f64>, String> {
        let mut registry = self
            .registry
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if registry.is_none() {
            *registry = Some(self.open()?);
        }
        registry
            .as_ref()
            .map_or(Ok(None), |registry| registry.last_seen(within))
    }
}

/// Runs `ai6 theater repair`: prints one JSON object, and the exit code says whether the verb did
/// what it was asked.
fn theater_repair(bootstrap: &BootstrapArg, opens: Opens, verb: RepairVerb) -> ExitCode {
    use ai6::station::node::repair::{
        HEALTH_POLL, Repair, RepairError, ServiceControl as _, SystemClock, SystemService,
        failure_json,
    };
    /// What a verb printed, whether it did what it was asked, and the unit to restart after the answer.
    type Done = (String, bool, Option<(String, SystemService)>);
    let run = || -> Result<Done, RepairError> {
        let located = load_bootstrap(bootstrap).map_err(RepairError::failed)?;
        let state_dir = located
            .state_dir()
            .map_err(|error| RepairError::failed(error.to_string()))?;
        let record = node_record(&located, &state_dir, opens).map(|limits| limits.node);
        let limits = ai6::station::node::settings::resolve(&state_dir, record)
            .map_err(|error| RepairError::failed(error.to_string()))?
            .limits;
        let station = station_in(&located, &state_dir);
        let bootstrap_file = located.path.clone();
        let check_ins = Arc::new(StationCheckIns::new(located, station, opens));
        let node_unit = limits.node_unit_name().to_owned();
        let control = SystemService::new(limits.answer_grace.0)
            .by(&limits)
            .configured_by(bootstrap_file);
        let repair = Repair::new(
            limits,
            Arc::new(control.clone()),
            check_ins,
            Arc::new(SystemClock),
            HEALTH_POLL,
        );
        let report = match verb {
            RepairVerb::Status => repair.status()?,
            RepairVerb::Logs {
                lines,
                unit,
                since,
                contains,
            } => repair.logs(
                &ai6::wire::station_host::LogRead::last(lines)
                    .unit(Some(unit))
                    .since(since)
                    .contains(contains),
            )?,
            RepairVerb::ConfigCheck => repair.config_check()?,
            RepairVerb::Restart => repair.restart()?,
            RepairVerb::Manifest { manifest } => repair.summarise(&manifest)?,
            RepairVerb::Rollback { release } => repair.rollback(release.as_deref())?,
            RepairVerb::Install {
                release,
                manifest,
                manifest_sha256,
            } => repair.install(&release, &manifest, manifest_sha256.as_deref())?,
        };
        let text = serde_json::to_string(&report)
            .map_err(|error| RepairError::failed(error.to_string()))?;
        // The node that answered runs the release it just moved to: it restarts its own unit once
        // the answer is out.
        Ok((
            text,
            report.ok(),
            report.restart_node().then_some((node_unit, control)),
        ))
    };
    match run() {
        Ok((text, ok, restart_node)) => {
            println!("{text}");
            let _ = std::io::Write::flush(&mut std::io::stdout());
            if let Some((unit, control)) = restart_node
                && let Err(error) = control.restart_after_answer(&unit)
            {
                eprintln!("ai6: the node's own restart could not be started: {error}");
            }
            if ok {
                ExitCode::SUCCESS
            } else {
                ExitCode::FAILURE
            }
        }
        Err(error) => {
            println!("{}", failure_json(&error));
            ExitCode::FAILURE
        }
    }
}

/// Runs `ai6 theater serve`.
async fn theater_serve(
    bootstrap: &BootstrapArg,
    opens: Opens,
    command: Option<NodeCommand>,
) -> ExitCode {
    let located = match load_bootstrap(bootstrap) {
        Ok(located) => located,
        Err(error) => {
            eprintln!("ai6: {error}");
            return ExitCode::FAILURE;
        }
    };
    let state_dir = match located.state_dir() {
        Ok(dir) => dir,
        Err(error) => {
            eprintln!("ai6: {error}");
            return ExitCode::FAILURE;
        }
    };
    match command {
        Some(NodeCommand::Id) => {
            return match ai6::station::node::key::id(&state_dir) {
                Ok(id) => {
                    println!("{id}");
                    ExitCode::SUCCESS
                }
                Err(error) => {
                    eprintln!("ai6: {error}");
                    ExitCode::FAILURE
                }
            };
        }
        Some(NodeCommand::Revoke { peer }) => {
            let local = ai6::station::node::local::LocalGrants::new(&state_dir);
            return match local.revoke(&peer) {
                Ok(true) => {
                    println!("revoked the grants made on this host to {peer}");
                    ExitCode::SUCCESS
                }
                Ok(false) => {
                    println!("no grant was made on this host to {peer}");
                    ExitCode::SUCCESS
                }
                Err(error) => {
                    eprintln!("ai6: {error}");
                    ExitCode::FAILURE
                }
            };
        }
        None => {}
    }
    let (record, publishing) = node_record(&located, &state_dir, opens)
        .map(|limits| (limits.node, limits.publisher))
        .unzip();
    let gateway = node_gateway(&located, publishing);
    let settings = match ai6::station::node::settings::resolve(&state_dir, record) {
        Ok(settings) => settings,
        Err(error) => {
            eprintln!("ai6: the node's settings: {error}");
            return ExitCode::FAILURE;
        }
    };
    match settings.source {
        ai6::station::node::settings::Source::Record => {}
        ai6::station::node::settings::Source::Cache => eprintln!(
            "ai6: info: the station record cannot be read; the node runs by the settings it kept"
        ),
        ai6::station::node::settings::Source::Defaults => eprintln!(
            "ai6: info: the station record cannot be read and none was kept; the node runs by its defaults"
        ),
    }
    let stop = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let watcher = {
        let stop = Arc::clone(&stop);
        tokio::spawn(async move {
            termination_signal().await;
            stop.store(true, std::sync::atomic::Ordering::SeqCst);
        })
    };
    let node = located.value.station.node.clone();
    let shares = ai6::station::share::Shares::new(state_dir.join("shared"));
    shares.set(node_operations(&located, &state_dir, opens));
    shares.make_kept();
    let config = node_run_config(
        &station_in(&located, &state_dir),
        &state_dir,
        located.identity_dir().ok(),
        located.path.clone(),
        &node,
        settings.limits,
        {
            let located = Arc::new(located);
            Arc::new(move || {
                open_registry(&located, opens)
                    .map_err(|failure| std::io::Error::other(failure.message))
            })
        },
    )
    .shares(shares)
    .gateway(gateway);
    let served = {
        let stop = Arc::clone(&stop);
        tokio::task::spawn_blocking(move || {
            ai6::station::node::run::run(config, &stop, |node| {
                let endpoints = match node.endpoints() {
                    [] => "no port of its own".to_owned(),
                    endpoints => endpoints.join(", "),
                };
                eprintln!(
                    "ai6: the node {} serves on {endpoints}; {}",
                    node.id(),
                    node.gateway()
                );
            })
        })
        .await
    };
    watcher.abort();
    match served {
        Ok(Ok(())) => ExitCode::SUCCESS,
        Ok(Err(error)) => {
            eprintln!("ai6: error: {error}");
            ExitCode::FAILURE
        }
        Err(error) => {
            eprintln!("ai6: theater serve failed: {error}");
            ExitCode::FAILURE
        }
    }
}

/// Serves the node on this Station's own threads when the bootstrap file's `[station.node]
/// in_process` says so and no `ai6 theater serve` holds the node lock, and says so. What it
/// returns stops the node when dropped.
fn host_node_in_process(
    located: &Located<Bootstrap>,
    opened: &Opened,
    shares: &ai6::station::share::Shares,
) -> (
    Option<ai6::station::node::serve::Hosting>,
    Option<(String, ai6::ConfigSnapshot)>,
) {
    if !located.value.station.node.in_process {
        return (None, None);
    }
    // The Station's own identity, made here when this is its first start: the node has no Registry
    // to read its grants from without one, and the Station takes the same one as it starts.
    let station = located
        .value
        .station
        .id
        .clone()
        .unwrap_or_else(|| ai6::station::server::daemon_station_id(&opened.state_dir));
    // The configuration is read once for the node and the Station.
    let read = opened.provider.load_degraded(&station).ok();
    let (record, publishing) = read
        .as_ref()
        .map(|snapshot| snapshot.settings.station.limits())
        .map(|limits| (limits.node, limits.publisher))
        .unzip();
    let read = read.map(|snapshot| (station.clone(), snapshot));
    let settings = match ai6::station::node::settings::resolve(&opened.state_dir, record) {
        Ok(settings) => settings,
        Err(error) => {
            eprintln!("ai6: warning: the node does not start: {error}");
            return (None, read);
        }
    };
    let registry = Arc::clone(&opened.registry);
    let config = node_run_config(
        &station,
        &opened.state_dir,
        Some(opened.identity_dir.clone()),
        located.path.clone(),
        &located.value.station.node,
        settings.limits,
        Arc::new(move || Ok(Arc::clone(&registry))),
    )
    .shares(shares.clone())
    .gateway(node_gateway(located, publishing));
    let hosting = match ai6::station::node::serve::host_unless_held(&opened.state_dir, || {
        ai6::station::node::run::start_node(&config)
    }) {
        Ok(hosting @ ai6::station::node::serve::Hosting::Serving(..)) => {
            eprintln!("ai6: info: serving the Bohío node in-process; it stops with the Station");
            Some(hosting)
        }
        Ok(ai6::station::node::serve::Hosting::Elsewhere) => None,
        Err(error) => {
            eprintln!("ai6: warning: the node does not start: {error}");
            None
        }
    };
    (hosting, read)
}

/// Runs `ai6 theater provision`.
fn provision_command(
    theater: &str,
    check: bool,
    (bootstrap, opens): (&BootstrapArg, Opens),
    plugin_paths: Vec<PathBuf>,
    plugin_profile: Option<ai6::PluginProfile>,
) -> ExitCode {
    let mut located = match load_bootstrap(bootstrap) {
        Ok(located) => located,
        Err(error) => {
            eprintln!("ai6: {error}");
            return ExitCode::FAILURE;
        }
    };
    let plugins = &mut located.value.station.plugins;
    plugins.paths.extend(plugin_paths);
    plugins.profile = plugin_profile.or(plugins.profile);
    // The roster alone declares a Theater: nothing here asks the Registry.
    let read = || -> Result<(PathBuf, ai6::ConfigSnapshot), String> {
        let state_dir = located.state_dir().map_err(|error| error.to_string())?;
        let provider = open_provider(&station_provider_location(&located)?, &located.value, opens)?;
        let snapshot = provider
            .load(&station_in(&located, &state_dir))
            .map_err(|error| error.to_string())?;
        Ok((state_dir, snapshot))
    };
    let (state_dir, snapshot) = match read() {
        Ok(read) => read,
        Err(error) => {
            eprintln!("ai6: {error}");
            return ExitCode::FAILURE;
        }
    };
    let Some(declared) = snapshot.settings.theaters.find(theater) else {
        eprintln!("ai6: the configuration declares no Theater {theater:?}");
        return ExitCode::FAILURE;
    };
    let policy = plugin_policy(&located, &state_dir, &snapshot);
    let plugins = policy.scan(&located.value.station.plugins.scan_paths());
    ai6::station::plugins::log_scan(plugins.scan_summary());
    let client = match plugins.theater_transport_among(&declared, &snapshot.settings.theaters) {
        Ok(client) => client,
        Err(error) => {
            eprintln!("ai6: Theater {theater:?}: {error}");
            let scan = plugins.scan_summary();
            for problem in scan.failed.iter().chain(&scan.unreadable) {
                eprintln!("ai6: plugin path: {problem}");
            }
            return ExitCode::FAILURE;
        }
    };
    let steps = ai6::directorates::q::provision::provision(
        &client,
        &declared,
        check,
        &snapshot.settings.station.limits().provision,
    );
    let mut unfit = false;
    for step in &steps {
        println!(
            "{:<12} {:<18} {}",
            ai6_diptel::word_of(&step.status),
            step.name,
            step.detail
        );
        unfit |= match step.status {
            ai6::StepStatus::Failed => true,
            ai6::StepStatus::WouldChange => check,
            _ => false,
        };
    }
    if unfit {
        ExitCode::FAILURE
    } else {
        ExitCode::SUCCESS
    }
}

/// Resolves on Ctrl-C, and on SIGTERM where there is one, so a service manager's stop is a
/// clean shutdown.
async fn termination_signal() {
    #[cfg(unix)]
    {
        use tokio::signal::unix::{SignalKind, signal};
        match signal(SignalKind::terminate()) {
            Ok(mut terminate) => {
                tokio::select! {
                    _ = terminate.recv() => {}
                    _ = shutdown_signal() => {}
                }
            }
            Err(_) => shutdown_signal().await,
        }
    }
    #[cfg(not(unix))]
    shutdown_signal().await;
}

/// Runs `ai6 identity rewrite`: one line per state file, and what happened to it.
fn rewrite_state_files(
    bootstrap: &BootstrapArg,
    trust_file: Option<&Path>,
) -> Result<String, String> {
    use ai6::station::state_rewrite::{gateway_files, rewrite, station_files};
    let files = match trust_file {
        Some(trust) => gateway_files(trust),
        None => {
            let located = load_bootstrap(bootstrap)?;
            station_files(&located.identity_dir().map_err(|error| error.to_string())?)
        }
    };
    let entries = rewrite(&files).map_err(|error| error.to_string())?;
    let mut said = String::new();
    for entry in &entries {
        said.push_str(&format!("{}\n", describe_state_file(entry)));
    }
    if entries
        .iter()
        .any(|entry| entry.outcome == ai6::station::state_rewrite::Outcome::Unreadable)
    {
        return Err(format!(
            "{said}a file above reads in neither encoding; it was left as it is"
        ));
    }
    Ok(said)
}

fn describe_state_file(entry: &ai6::station::state_rewrite::Entry) -> String {
    use ai6::station::state_rewrite::Outcome;
    let what = match entry.outcome {
        Outcome::Absent => "absent",
        Outcome::Current => "current",
        Outcome::Old => "in the earlier encoding",
        Outcome::Converted => {
            "converted (the earlier file is kept as .before-guatiao until the next start reads this one)"
        }
        Outcome::Unreadable => "reads in neither encoding",
        _ => "unknown",
    };
    format!("{}: {what}", entry.path.display())
}

fn station_identity(bootstrap: &BootstrapArg) -> Result<identity::Identity, String> {
    let located = load_bootstrap(bootstrap)?;
    let dir = located.identity_dir().map_err(|error| error.to_string())?;
    identity::open_identity(&dir).map_err(|error| error.to_string())
}

fn api_token_command(bootstrap: &BootstrapArg, command: ApiTokenCommand) -> Result<String, String> {
    let located = load_bootstrap(bootstrap)?;
    let path = located
        .state_dir()
        .map_err(|error| error.to_string())?
        .join(ai6::station::server::API_TOKEN_FILE);
    match command {
        ApiTokenCommand::Rotate => {
            if let Some(parent) = path.parent() {
                std::fs::create_dir_all(parent).map_err(|error| error.to_string())?;
            }
            ai6::station::runner::rotate_token_at(&path)
                .map_err(|error| format!("{}: {error}", path.display()))?;
            Ok(format!("the API token was rotated: {}\n", path.display()))
        }
    }
}

fn sleeper_command(
    bootstrap: &BootstrapArg,
    opens: Opens,
    command: SleeperCommand,
) -> Result<String, String> {
    let located = load_bootstrap(bootstrap)?;
    let location = located
        .provider_location()
        .map_err(|error| error.to_string())?;
    let provider = open_provider(&location, &located.value, opens)?;
    let snapshot = provider.load("").map_err(|e| e.to_string())?;
    let roster = snapshot.roster;
    let catalog = snapshot.settings.loadouts;
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |elapsed| elapsed.as_secs() as i64);
    // What keeps a sleeper's pin from placing, as a sentence, when something does.
    let pin_problem = |operation: &str, name: &str| -> Option<String> {
        roster
            .pin_problems(now)
            .into_iter()
            .find(|problem| {
                problem.operation == operation && problem.holder == format!("sleeper {name}")
            })
            .map(|problem| format!("pins Agent {}, which {}", problem.agent, problem.reason))
    };
    let registry = open_registry(&located, opens)?;
    // Why the loadouts a sleeper asks for are refused, as a person's assignment of them to a
    // Mission is. The catalog is the one of the Station its briefs are limited to, the global
    // one when they are not, and none (left to the Station that claims them) for several; the
    // operator at this command may read every loadout.
    let loadout_problem = |operation: &str, name: &str| -> Option<String> {
        let sleeper = roster
            .operation(operation)
            .ok()
            .and_then(|operation| operation.sleepers.get(name))?;
        sleeper.loadout_problem_via(
            (operation, name),
            provider.as_ref(),
            (&roster, &catalog),
            registry.as_ref(),
            (true, now),
        )
    };
    let deleted_problem = |operation: &str, name: &str, sleeper: &ai6::Sleeper| {
        ai6::deleted_mission_problem(registry.as_ref(), operation, name, sleeper)
            .map_err(|e| e.to_string())
    };
    let find = |operation: &str, name: &str| -> Result<(String, ai6::Sleeper, bool), String> {
        let operation = roster.operation(operation).map_err(|e| e.to_string())?;
        let sleeper = operation
            .sleepers
            .get(name)
            .ok_or_else(|| format!("Operation {} has no sleeper {name:?}", operation.id))?;
        Ok((
            operation.id.clone(),
            sleeper.clone(),
            operation.green_ink.pause_lane(),
        ))
    };
    match command {
        SleeperCommand::List => {
            let mut output = String::new();
            for operation in roster.operations() {
                for (name, sleeper) in &operation.sleepers {
                    let approval = registry
                        .sleeper_authorization(&operation.id, name)
                        .map_err(|e| e.to_string())?;
                    let state = match &approval {
                        Some(approval) if approval.fingerprint == sleeper.fingerprint() => {
                            format!("authorized by {}", approval.authorized_by)
                        }
                        Some(_) => "changed since it was authorized".to_owned(),
                        None => "waiting for authorization".to_owned(),
                    };
                    // The reason the latest window has not fired, while it has not.
                    let state = match approval
                        .as_ref()
                        .and_then(|approval| approval.mark.as_ref())
                        .filter(|mark| !mark.settled)
                        .and_then(|mark| mark.why.as_deref())
                    {
                        Some(why) => format!("{state}; why not fired: {why}"),
                        None => state,
                    };
                    let state = match pin_problem(&operation.id, name) {
                        Some(problem) => format!("{state}; its pin is unqualified: {problem}"),
                        None => state,
                    };
                    let state = match deleted_problem(&operation.id, name, sleeper)? {
                        Some(problem) => format!("{state}; {problem}"),
                        None => state,
                    };
                    let state = match loadout_problem(&operation.id, name) {
                        Some(problem) => format!("{state}; {problem}"),
                        None => state,
                    };
                    output.push_str(&format!(
                        "{} {name}  [{}]  {}  {state}\n",
                        operation.id,
                        sleeper.when(),
                        sleeper.title
                    ));
                }
            }
            if output.is_empty() {
                output.push_str("No sleepers are configured.\n");
            }
            Ok(output)
        }
        SleeperCommand::Authorize { operation, name } => {
            let (operation, sleeper, _) = find(&operation, &name)?;
            let by = std::env::var("USER")
                .or_else(|_| std::env::var("USERNAME"))
                .unwrap_or_else(|_| "operator".to_owned());
            if let Some(problem) = deleted_problem(&operation, &name, &sleeper)? {
                return Err(format!("sleeper {name}: {problem}"));
            }
            if let Some(problem) = pin_problem(&operation, &name) {
                return Err(format!("sleeper {name} {problem}"));
            }
            if let Some(problem) = loadout_problem(&operation, &name) {
                return Err(format!("sleeper {name}: {problem}"));
            }
            registry
                .authorize_sleeper(&operation, &name, &sleeper, &by, now)
                .map_err(|e| e.to_string())?;
            Ok(format!(
                "Authorized sleeper {name} of Operation {operation}: [{}] {}\n",
                sleeper.when(),
                sleeper.title
            ))
        }
        SleeperCommand::Revoke { operation, name } => {
            let (operation, _, _) = find(&operation, &name)?;
            let had = registry
                .revoke_sleeper(&operation, &name)
                .map_err(|e| e.to_string())?;
            Ok(if had {
                format!("Revoked sleeper {name} of Operation {operation}\n")
            } else {
                format!("Sleeper {name} of Operation {operation} was not authorized\n")
            })
        }
        SleeperCommand::Renew { operation, name } => {
            let (operation, _, _) = find(&operation, &name)?;
            let by = std::env::var("USER")
                .or_else(|_| std::env::var("USERNAME"))
                .unwrap_or_else(|_| "operator".to_owned());
            let not_deleted = || {
                format!(
                    "sleeper {name} of Operation {operation} has no standing Mission that was \
                     deleted"
                )
            };
            let gone = registry
                .deleted_standing_mission(&operation, &name)
                .map_err(|e| e.to_string())?
                .ok_or_else(not_deleted)?;
            // Audited first: a renewal that cannot be recorded is not made. The new Mission has no
            // handle until it is.
            let audit = ai6::directorates::registry::store::AuditRecord {
                id: format!("sleeper.renew-{}", uuid::Uuid::new_v4().simple()),
                actor: format!("operator:{by}"),
                action: "sleeper.renew".to_owned(),
                operation: operation.clone(),
                resource: None,
                target: format!("{name} in place of {}", gone.handle),
                at: now as f64,
            };
            registry.record_audit(&audit).map_err(|e| e.to_string())?;
            let renewed = registry
                .renew_standing_mission(&operation, &name, &by, now)
                .map_err(|e| e.to_string())?
                .ok_or_else(not_deleted)?;
            Ok(format!(
                "Sleeper {name} of Operation {operation} has a new standing Mission, {}, in place \
                 of {}, which was deleted\n",
                renewed.successor.handle, renewed.deleted.handle
            ))
        }
        SleeperCommand::Fire {
            operation,
            name,
            supersede,
        } => {
            let (operation, sleeper, pause_lane) = find(&operation, &name)?;
            if let Some(problem) = loadout_problem(&operation, &name) {
                return Err(format!(
                    "Sleeper {name} of Operation {operation} was not run: {problem}"
                ));
            }
            let by = std::env::var("USER")
                .or_else(|_| std::env::var("USERNAME"))
                .unwrap_or_else(|_| "operator".to_owned());
            let now = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_or(0, |elapsed| elapsed.as_secs() as i64);
            let ran = ai6::run_sleeper_now(
                registry.as_ref(),
                (&operation, &name, &sleeper),
                (&by, now, supersede),
                "cli",
                pause_lane,
            )
            .map_err(|e| e.to_string())?;
            match ran {
                ai6::RunNow::Fired(window) => Ok(format!(
                    "Sleeper {name} of Operation {operation} was queued now as window {window}\n"
                )),
                ai6::RunNow::Requested(window) => Ok(format!(
                    "Sleeper {name} of Operation {operation} will run now as window {window} \
                     once its Run in flight is superseded\n"
                )),
                ai6::RunNow::Refused(reason) => Err(format!(
                    "Sleeper {name} of Operation {operation} was not run: {reason}"
                )),
            }
        }
    }
}

/// Runs `ai6 secret-trust`. A private key is written to its file and never printed.
fn secret_trust_command(
    bootstrap: &BootstrapArg,
    opens: Opens,
    command: SecretTrustCommand,
) -> Result<String, String> {
    use ai6::directorates::q::sealing::{
        Certificate, PROMPT_KEY_FILE, PromptKey, PromptPublicKey, Purpose, Recipient,
        SEALING_KEY_FILE, SIGNING_KEY_FILE, SealingKey, SealingPublicKey, SigningKey,
        StationCertificate, TRUST_FILE, TrustFile,
    };
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0.0, |elapsed| elapsed.as_secs_f64());
    let read_key = |path: &Path| -> Result<SigningKey, String> {
        let text = std::fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))?;
        SigningKey::from_text(&text)
            .ok_or_else(|| format!("{} holds no signing key", path.display()))
    };
    match command {
        SecretTrustCommand::Keygen { out } => {
            let key = SigningKey::generate();
            // Made readable by this user alone, so the key is never in a file others can open.
            ai6::directorates::q::sealing::create_private_file(&out, key.to_text().as_bytes())
                .map_err(|e| format!("{}: {e}", out.display()))?;
            Ok(format!("{}\n", key.public_key().to_text()))
        }
        SecretTrustCommand::Certify {
            root,
            subject,
            key,
            purposes,
            serial,
            days,
        } => {
            let root = read_key(&root)?;
            let key = ai6::directorates::q::sealing::PublicKey::parse(&key)
                .ok_or("the key is no ed25519:HEX key")?;
            let purposes: std::collections::BTreeSet<Purpose> = purposes
                .iter()
                .map(|text| match ai6_diptel::from_word::<Purpose>(text) {
                    Some(
                        purpose @ (Purpose::ScopeKeyRecords
                        | Purpose::SecretRequests
                        | Purpose::StationSealing
                        | Purpose::SecretFrontends
                        | Purpose::HostGrants),
                    ) => Ok(purpose),
                    _ => Err(format!(
                        "{text:?} is no purpose here: scope-key-records, secret-requests, \
                         station-sealing, secret-frontends or host-grants (a Station is \
                         certified with certify-station)"
                    )),
                })
                .collect::<Result<_, _>>()?;
            // Certifying devices is the gateway's purpose, and M's key must never hold it: whoever
            // holds it can make any key a person's device.
            if purposes.contains(&Purpose::SecretFrontends)
                && (subject == "m"
                    || purposes.contains(&Purpose::ScopeKeyRecords)
                    || purposes.contains(&Purpose::StationSealing))
            {
                return Err(
                    "secret-frontends is the gateway's purpose: not for subject m, and \
                            not with scope-key-records or station-sealing"
                        .to_owned(),
                );
            }
            // Signing what every node answers by is the gateway's purpose: M's key, which a Station
            // takes up, never holds it.
            if purposes.contains(&Purpose::HostGrants)
                && (subject == "m"
                    || purposes.contains(&Purpose::ScopeKeyRecords)
                    || purposes.contains(&Purpose::StationSealing))
            {
                return Err(
                    "host-grants is the gateway's purpose: not for subject m, and not with \
                     scope-key-records or station-sealing"
                        .to_owned(),
                );
            }
            if !(days.is_finite() && days > 0.0) {
                return Err("--days must be above zero".to_owned());
            }
            let certificate = Certificate::issue(
                &root,
                &subject,
                &key,
                purposes,
                serial,
                (now, now + days * 86_400.0),
            );
            Ok(format!("{}\n", certificate.to_json()))
        }
        SecretTrustCommand::ForgetMarks { yes } => {
            use std::io::IsTerminal as _;
            let located = load_bootstrap(bootstrap)?;
            let opened = open_station(&located, opens)?;
            let station = station_of(&located, &opened);
            let mut ask = |costs: &str| -> Result<bool, String> {
                if !std::io::stdin().is_terminal() {
                    return Err(format!(
                        "{costs}\n\nThere is no terminal to ask at: run it again with --yes to \
                         confirm; the marks are left"
                    ));
                }
                eprintln!("{costs}\n\nType yes to remove them:");
                let mut line = String::new();
                std::io::stdin()
                    .read_line(&mut line)
                    .map_err(|error| error.to_string())?;
                Ok(line.trim() == "yes")
            };
            station_rotation::forget_marks(
                opened.registry.as_ref(),
                &opened.identity_dir,
                &station,
                located.listen(),
                yes,
                &mut ask,
                now,
            )
        }
        SecretTrustCommand::StationKeys => {
            let located = load_bootstrap(bootstrap)?;
            let dir = located.identity_dir().map_err(|error| error.to_string())?;
            let station = station_in(&located, &located.state_dir().map_err(|e| e.to_string())?);
            let sealing = SealingKey::open_or_create(&dir.join(SEALING_KEY_FILE))
                .map_err(|e| e.to_string())?;
            let signing = SigningKey::open_or_create(&dir.join(SIGNING_KEY_FILE))
                .map_err(|e| e.to_string())?;
            let prompt =
                PromptKey::open_or_create(&dir.join(PROMPT_KEY_FILE)).map_err(|e| e.to_string())?;
            Ok(format!(
                "station\t{station}\nsealing-key\t{}\nsigning-key\t{}\nprompt-key\t{}\n",
                sealing.public_key().to_text(),
                signing.public_key().to_text(),
                prompt.public_key().to_text()
            ))
        }
        SecretTrustCommand::CertifyStation {
            issuer,
            issuer_certificate,
            station,
            sealing_key,
            signing_key,
            prompt_key,
            drop_prompt_key,
            headquarters,
            serial,
            days,
            out,
            publish,
        } => {
            let issuer = read_key(&issuer)?;
            let issuer_certificate = issuer_certificate
                .map(|path| {
                    let text = std::fs::read_to_string(&path)
                        .map_err(|e| format!("{}: {e}", path.display()))?;
                    Certificate::from_json(&text)
                        .ok_or_else(|| format!("{} holds no certificate", path.display()))
                })
                .transpose()?;
            if let Some(held) = &issuer_certificate {
                if held.key != issuer.public_key().to_text() {
                    return Err("the issuer's certificate is for another key".to_owned());
                }
                if !held.purposes.contains(&Purpose::StationSealing) {
                    return Err(
                        "the issuer's certificate does not allow station-sealing: certify M's key \
                         with --purpose station-sealing \
                         (https://boriken-dev.github.io/ai6/certificate-trust/#step-2)"
                            .to_owned(),
                    );
                }
            }
            if SealingPublicKey::parse(&sealing_key).is_none() {
                return Err("the sealing key is no sealing key".to_owned());
            }
            // A prompt key is a floor that only rises: once a certificate names one, every host that
            // saw it refuses a later certificate of the same serial or lower, and a Station whose
            // certificate names none after one that did is refused as older. Dropping it is a
            // choice, made with `--drop-prompt-key`, when the Registry this host reaches holds a
            // certificate that names one.
            if prompt_key.is_none() && !drop_prompt_key && (publish || bootstrap.config.is_some()) {
                let located = load_bootstrap(bootstrap)?;
                let opened = open_station(&located, opens).map_err(|error| {
                    format!(
                        "{error}; --drop-prompt-key certifies without looking for a certificate \
                         that names a prompt key"
                    )
                })?;
                let current = ai6::directorates::q::sealing::station_certificate(
                    opened.registry.as_ref(),
                    &station,
                )
                .map_err(|e| e.to_string())?;
                if current.is_some_and(|held| held.certificate.prompt.is_some()) {
                    return Err(format!(
                        "the Registry's certificate for {station} names a prompt key, and this one \
                         would drop it: pass --prompt-key p256:KEY (as `station-keys` prints it) to \
                         keep it, or --drop-prompt-key to drop it on purpose"
                    ));
                }
            }
            let answers = ai6::directorates::q::sealing::PublicKey::parse(&signing_key)
                .ok_or("the signing key is no ed25519:HEX key")?;
            if !(days.is_finite() && days > 0.0) {
                return Err("--days must be above zero".to_owned());
            }
            let window = (now, now + days * 86_400.0);
            let certificate = match &prompt_key {
                Some(text) => {
                    let prompt = PromptPublicKey::parse(text)
                        .ok_or("the prompt key is no p256:BASE64URL key")?;
                    Certificate::issue_prompt_station(
                        &issuer,
                        &station,
                        &sealing_key,
                        &answers,
                        &prompt,
                        headquarters,
                        serial,
                        window,
                    )
                }
                None => Certificate::issue_station(
                    &issuer,
                    &station,
                    &sealing_key,
                    &answers,
                    headquarters,
                    serial,
                    window,
                ),
            };
            let held = StationCertificate {
                certificate,
                issuer: issuer_certificate,
            };
            let mut said = String::new();
            if let Some(out) = &out {
                ai6::directorates::q::sealing::write_sealing_file(out, held.to_json().as_bytes())
                    .map_err(|e| format!("{}: {e}", out.display()))?;
                said.push_str(&format!("Wrote {}\n", out.display()));
            }
            if publish {
                let located = load_bootstrap(bootstrap)?;
                let opened = open_station(&located, opens)?;
                let writer = station_of(&located, &opened);
                ai6::directorates::q::sealing::publish_station_certificate(
                    opened.registry.as_ref(),
                    &held,
                    &writer,
                    now,
                )
                .map_err(|e| e.to_string())?;
                said.push_str(&format!("Stored {station}'s certificate in the Registry\n"));
            }
            if said.is_empty() {
                said = format!("{}\n", held.to_json());
            }
            Ok(said)
        }
        SecretTrustCommand::RotateStation { certificate, force } => {
            station_rotation::activate(bootstrap, opens, &certificate, force, now)
        }
        SecretTrustCommand::Pin {
            out,
            roots,
            unsigned,
            uncertified_stations,
            clock_skew,
            request_lifetime_max,
            signer_file,
            ignore_revocations,
            revocation_refresh,
            device_lifetime_max,
        } => {
            let file = TrustFile {
                roots,
                unsigned,
                uncertified_stations,
                clock_skew,
                request_lifetime_max,
                signer_file,
                ignore_revocations,
                revocation_refresh,
                device_lifetime_max,
            };
            file.trust().map_err(|e| e.to_string())?;
            file.save(&out)
                .map_err(|e| format!("{}: {e}", out.display()))?;
            Ok(format!(
                "Wrote {} (the Station reads it at start)\n",
                out.display()
            ))
        }
        SecretTrustCommand::Revoke {
            root,
            subject,
            serial,
            out,
            publish,
            force,
        } => {
            let root = read_key(&root)?;
            // A device key is revoked for every serial it was or will be certified under.
            if let Some(id) = subject.strip_prefix("device:") {
                let hex = id.strip_prefix("sha256:").unwrap_or_default();
                // The identity a certificate audits is lowercase, and a revocation of another spelling
                // would revoke nothing: it is refused, not folded.
                if hex.len() != 64
                    || !hex
                        .bytes()
                        .all(|byte| matches!(byte, b'0'..=b'9' | b'a'..=b'f'))
                {
                    return Err(format!(
                        "a device is named device:sha256:HEX, 64 lowercase hexadecimal digits \
                         (device:sha256:{}), not {subject:?}",
                        hex.to_ascii_lowercase()
                    ));
                }
                if serial != 0 {
                    return Err(
                        "a device key is revoked for every serial: use --serial 0".to_owned()
                    );
                }
            }
            let revocation =
                ai6::directorates::q::sealing::Revocation::issue(&root, &subject, serial, now);
            let target = if publish {
                let located = load_bootstrap(bootstrap)?;
                let opened = open_station(&located, opens)?;
                let writer = station_of(&located, &opened);
                station_rotation::check_revoke_target(
                    opened.registry.as_ref(),
                    &opened.identity_dir,
                    &writer,
                    &subject,
                    serial,
                    force,
                )?;
                Some((opened, writer))
            } else {
                None
            };
            let mut said = String::new();
            if let Some(out) = &out {
                ai6::directorates::q::sealing::write_sealing_file(
                    out,
                    revocation.to_json().as_bytes(),
                )
                .map_err(|e| format!("{}: {e}", out.display()))?;
                said.push_str(&format!("Wrote {}\n", out.display()));
            }
            if let Some((opened, writer)) = target {
                let goes_on =
                    station_rotation::still_certified(opened.registry.as_ref(), &subject, serial)?;
                station_rotation::publish_revocation_audited(
                    opened.registry.as_ref(),
                    &opened.identity_dir,
                    &writer,
                    &revocation,
                    now,
                )?;
                said.push_str(&format!(
                    "Stored the revocation of {subject}'s serial {serial} in the Registry\n"
                ));
                said.push_str(&goes_on.unwrap_or_default());
            }
            if said.is_empty() {
                said = format!("{}\n", revocation.to_json());
            }
            Ok(said)
        }
        SecretTrustCommand::SealKey {
            key,
            certificate,
            stations,
        } => {
            let located = load_bootstrap(bootstrap)?;
            let opened = open_station(&located, opens)?;
            let station = station_of(&located, &opened);
            let key = read_key(&key)?;
            let certificate = std::fs::read_to_string(&certificate)
                .map_err(|e| format!("{}: {e}", certificate.display()))?;
            let certificate = Certificate::from_json(&certificate)
                .ok_or("the certificate file holds no certificate")?;
            if certificate.key != key.public_key().to_text() {
                return Err("the certificate is for another key".to_owned());
            }
            let policy = ai6::station::config_check::command_policy(
                &located,
                Some(opened.provider.as_ref()),
            );
            let vault =
                ai6::open_sealing_vault(&opened.identity_dir, &opened.registry, &station, &policy)
                    .map_err(|error| format!("this host's sealing key: {error}"))?;
            let eligible: Vec<Recipient> = stations.iter().map(Recipient::named).collect();
            vault
                .seal_m_key(&key, &certificate, &eligible, now)
                .map_err(|e| e.to_string())?;
            Ok(format!("M's key is sealed to {}\n", stations.join(", ")))
        }
        SecretTrustCommand::Resign => {
            let located = load_bootstrap(bootstrap)?;
            let opened = open_station(&located, opens)?;
            let station = station_of(&located, &opened);
            let policy = ai6::station::config_check::command_policy(
                &located,
                Some(opened.provider.as_ref()),
            );
            let vault =
                ai6::open_sealing_vault(&opened.identity_dir, &opened.registry, &station, &policy)
                    .map_err(|error| format!("this host's sealing key: {error}"))?;
            if !vault.can_sign() {
                return Err(format!(
                    "this host holds no key M signs with (see {TRUST_FILE} and \
                     https://boriken-dev.github.io/ai6/certificate-trust/#step-7)"
                ));
            }
            let done = vault.resign_scope_keys(now).map_err(|e| e.to_string())?;
            Ok(format!("Signed {done} scope key record(s) again\n"))
        }
        SecretTrustCommand::Check { name, scope } => {
            let located = load_bootstrap(bootstrap)?;
            let opened = open_station(&located, opens)?;
            let station = station_of(&located, &opened);
            if station.is_empty() {
                return Err(
                    "this host has no Station ID: set `[station] id` in the bootstrap file, or \
                     run `ai6 serve` once"
                        .to_owned(),
                );
            }
            let expected = scope
                .as_deref()
                .map(ai6::directorates::q::sealing::Scope::parse)
                .transpose()
                .map_err(|e| e.to_string())?;
            let vault =
                ai6::open_existing_sealing_vault(&opened.identity_dir, &opened.registry, &station)
                    .map_err(|error| format!("this host's sealing key: {error}"))?;
            let digest = vault
                .check_value(&name, expected.as_ref())
                .map_err(|e| e.to_string())?;
            let by = std::env::var("USER")
                .or_else(|_| std::env::var("USERNAME"))
                .ok()
                .map(|s| s.trim().to_owned())
                .filter(|s| !s.is_empty() && !s.chars().any(char::is_control))
                .unwrap_or_else(|| "operator".to_owned());
            let actor: String = format!("operator:{by}").chars().take(256).collect();
            let operation = match digest.scope.owner() {
                Some(("operation", id)) => id.to_owned(),
                _ => String::new(),
            };
            let target = ai6::bounds::one_line_cut(
                &format!(
                    "{} scope={} revision={} sha256={}",
                    digest.name, digest.scope, digest.revision, digest.sha256
                ),
                ai6::station::limits::AuditLimits::default().target_bytes,
            );
            let audit = ai6::directorates::registry::store::AuditRecord {
                id: format!("secret-check-{}", uuid::Uuid::new_v4().simple()),
                actor,
                action: "secret.check".to_owned(),
                operation,
                resource: Some(format!("station:{station}")),
                target,
                at: now.max(1.0),
            };
            opened
                .registry
                .record_audit(&audit)
                .map_err(|e| format!("the audit record was not written: {e}"))?;
            Ok(format!(
                "station\t{station}\nname\t{}\nscope\t{}\nrevision\t{}\nkey-id\t{}\nsha256\t{}\n",
                digest.name, digest.scope, digest.revision, digest.key_id, digest.sha256
            ))
        }
    }
}

/// Runs `ai6 pools`: the account's declaration comes from this Station's records, and a login is
/// sealed and opened with this host's sealing key.
fn registry_command(
    bootstrap: &BootstrapArg,
    opens: Opens,
    command: RegistryCommand,
) -> Result<String, String> {
    let located = load_bootstrap(bootstrap)?;
    let provider = located
        .provider_location()
        .map_err(|error| error.to_string())?;
    match command {
        RegistryCommand::Move => {
            let mut said = Vec::new();
            for NamedDatabase {
                location,
                password,
                what,
                name,
            } in sql_databases(&located, &provider)
            {
                let shown = coqui_db::location::redact(&location);
                sql_options(&located.value.registry, password, what)?
                    .move_rows(&location)
                    .map_err(|error| format!("the {name} at {shown} was not moved: {error}"))?;
                said.push(format!("The {name} at {shown} is of this build's schema."));
            }
            if said.is_empty() {
                return Err("neither the Registry nor the roster is a SQL database".to_owned());
            }
            Ok(said.join("\n"))
        }
        RegistryCommand::Brief {
            key,
            settle,
            keep,
            reason,
            by,
        } => mend_brief((&located, opens), key, settle, keep, reason, by),
        RegistryCommand::StationOff {
            stations,
            length,
            reason,
            by,
        } => {
            let registry = registry_of_this_build(&located, opens)?;
            turn_stations(registry.as_ref(), &stations, Some((length, &reason)), by)
        }
        RegistryCommand::StationOn { stations, by } => {
            let registry = registry_of_this_build(&located, opens)?;
            turn_stations(registry.as_ref(), &stations, None, by)
        }
        RegistryCommand::MoveBack => {
            let mut said = Vec::new();
            for NamedDatabase {
                location,
                password,
                what,
                name,
            } in sql_databases(&located, &provider)
            {
                let shown = coqui_db::location::redact(&location);
                match sql_options(&located.value.registry, password, what)?.move_back(&location) {
                    Ok(()) => said.push(format!(
                        "The {name} at {shown} is as the build before this one reads it."
                    )),
                    // Moved back already, by a run that stopped at the other database.
                    Err(error) if error.kind() == std::io::ErrorKind::InvalidInput => {
                        said.push(format!("The {name} at {shown}: {error}."));
                    }
                    Err(error) => {
                        return Err(format!("the {name} at {shown} was not moved back: {error}"));
                    }
                }
            }
            if said.is_empty() {
                return Err("neither the Registry nor the roster is a SQL database".to_owned());
            }
            said.push("A start of this build moves the rows again.".to_owned());
            Ok(said.join("\n"))
        }
    }
}

/// Opens the Registry, refusing a database whose schema this build would move: a command beside
/// running Stations of another build leaves their tables as they are.
fn registry_of_this_build(
    located: &Located<Bootstrap>,
    opens: Opens,
) -> Result<Arc<dyn ai6::RegistryBackend>, String> {
    let location = located
        .registry_location()
        .map_err(|error| error.to_string())?;
    if is_sql_location(&location) {
        let moved = sql_options(
            &located.value.registry,
            located.registry_password(),
            "Registry",
        )?
        .into_builder()
        .migrate(false)
        .build()
        .schema_move(&location)
        .map_err(|error| format!("the Registry cannot be read: {error}"))?;
        if let Some(moved) = moved {
            return Err(format!(
                "the Registry is of another build ({moved}): use that build's `ai6`"
            ));
        }
    }
    open_registry(located, opens).map_err(|failure| failure.message)
}

/// Who a command says acted: the name given, else the user it runs as.
fn acting(by: Option<String>) -> String {
    by.or_else(|| std::env::var("USER").ok())
        .or_else(|| std::env::var("USERNAME").ok())
        .unwrap_or_else(|| "operator".to_owned())
}

/// Seconds of this host's clock, for an audit record.
fn unix_seconds() -> f64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0.0, |elapsed| elapsed.as_secs_f64())
}

/// Runs `ai6 registry station-off` with a time and a reason, and `station-on` with none, audited as
/// the gateway's own are. A name no Station has is refused before any is changed.
fn turn_stations(
    registry: &dyn ai6::RegistryBackend,
    stations: &[String],
    off: Option<(Option<std::time::Duration>, &str)>,
    by: Option<String>,
) -> Result<String, String> {
    let by = acting(by);
    let known = registry
        .stations(std::time::Duration::MAX)
        .map_err(|error| format!("the Stations cannot be read: {error}"))?;
    if let Some(unknown) = stations
        .iter()
        .find(|name| !known.iter().any(|record| record.station() == name.as_str()))
    {
        let names: Vec<_> = known.iter().map(|record| record.station()).collect();
        return Err(format!(
            "no Station is named {unknown:?}; there are: {}",
            names.join(", ")
        ));
    }
    let mut said = Vec::new();
    for station in stations {
        let (action, target) = match &off {
            Some((length, reason)) => (
                "station.stop",
                ai6::directorates::registry::stops::audit_target(station, *length, reason),
            ),
            None => ("station.stop.clear", station.clone()),
        };
        registry
            .record_audit(&ai6::directorates::registry::store::AuditRecord {
                id: format!("{action}-{}", uuid::Uuid::new_v4().simple()),
                actor: format!("operator:{by}"),
                action: action.to_owned(),
                operation: String::new(),
                resource: Some(format!("station:{station}")),
                target,
                at: unix_seconds(),
            })
            .map_err(|error| {
                format!("{station} is as it was, the audit log takes no record: {error}")
            })?;
        said.push(match &off {
            Some((length, reason)) => {
                let stop = registry
                    .stop_station(station, *length, reason, &by)
                    .map_err(|error| format!("{station} was not turned off: {error}"))?;
                format!(
                    "{station} is {}",
                    ai6::wire::StationStopped::from(stop).line()
                )
            }
            None => match registry
                .resume_station(station)
                .map_err(|error| format!("{station} was not turned on: {error}"))?
            {
                Some(_) => format!("{station} is on"),
                None => format!("{station} was on already"),
            },
        });
    }
    Ok(said.join("\n"))
}

/// Runs `ai6 registry brief`: lists the stored briefs that do not read, shows one by the parts of
/// it that read, or settles it after writing its stored values to a file the person names.
fn mend_brief(
    (located, opens): (&Located<Bootstrap>, Opens),
    key: Option<String>,
    settle: bool,
    keep: Option<PathBuf>,
    reason: Option<String>,
    by: Option<String>,
) -> Result<String, String> {
    use std::io::Write as _;

    let registry = open_registry(located, opens).map_err(|failure| failure.message)?;
    let Some(key) = key else {
        let keys = registry
            .unreadable_briefs(200)
            .map_err(|error| format!("the briefs cannot be read: {error}"))?;
        if keys.is_empty() {
            return Ok("every stored brief reads".to_owned());
        }
        let mut said: Vec<String> = keys
            .iter()
            .map(|key| format!("unreadable brief {key}"))
            .collect();
        said.push("`ai6 registry brief KEY` shows one".to_owned());
        return Ok(said.join("\n"));
    };
    let glance = registry
        .glance_at_brief(&key)
        .map_err(|error| error.to_string())?
        .ok_or_else(|| format!("no brief is stored under {key}"))?;
    let mut said = vec![format!("brief {}", glance.key)];
    let shown = |label: &str, value: Option<String>| {
        value.map(|value| {
            format!(
                "  {label}: {}",
                ai6::bounds::first_chars(&value, ai6::Limit::at(200))
            )
        })
    };
    said.extend(shown("state", glance.state.clone()));
    said.extend(shown("title", glance.title.clone()));
    said.extend(shown("operation", glance.operation.clone()));
    said.extend(shown("agent", glance.agent.clone()));
    said.extend(shown("source", glance.source.clone()));
    said.extend(shown("created", glance.created.clone()));
    said.extend(shown(
        "claims",
        glance.claims.map(|claims| claims.to_string()),
    ));
    said.extend(shown("claimed by", glance.claimed_by.clone()));
    match &glance.reason {
        None => said.push("  it reads whole: there is nothing to settle".to_owned()),
        Some(reason) => said.push(format!("  it does not read: {reason}")),
    }
    if !settle {
        if glance.reason.is_some() {
            said.push(
                "`--settle --keep FILE` files it as ended by hand, after keeping every stored value of it in FILE"
                    .to_owned(),
            );
        }
        return Ok(said.join("\n"));
    }
    let keep = keep.ok_or("--settle needs --keep FILE")?;
    let by = acting(by);
    let reason = reason.unwrap_or_else(|| {
        "its stored record did not read, and was settled by hand with `ai6 registry brief`"
            .to_owned()
    });
    let at = unix_seconds();
    let settled = registry
        .settle_unreadable_brief(&key, &by, &reason, at, &mut |kept| {
            let named = |error: std::io::Error| {
                std::io::Error::new(error.kind(), format!("{}: {error}", keep.display()))
            };
            let text = serde_json::to_vec_pretty(kept).map_err(std::io::Error::other)?;
            let mut options = std::fs::OpenOptions::new();
            options.create_new(true).write(true);
            // The record may hold what only its Registry's readers may see.
            #[cfg(unix)]
            std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
            let mut file = options.open(&keep).map_err(named)?;
            file.write_all(&text).map_err(named)?;
            file.sync_all().map_err(named)?;
            Ok(())
        })
        .map_err(|error| format!("brief {key} was not settled: {error}"))?;
    said.push(format!(
        "{settled}; its stored values are in {}",
        keep.display()
    ));
    Ok(said.join("\n"))
}

fn pools_command(
    bootstrap: &BootstrapArg,
    opens: Opens,
    command: PoolsCommand,
) -> Result<String, String> {
    use ai6::directorates::q::login_admin as admin;
    use ai6::directorates::q::sealing::Recipient;
    use ai6::station::renewer::ProviderRenewer;

    let located = load_bootstrap(bootstrap)?;
    let opened = open_station(&located, opens)?;
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0.0, |elapsed| elapsed.as_secs_f64());
    if matches!(command, PoolsCommand::List) {
        let states = opened.registry.accounts().map_err(|e| e.to_string())?;
        let every = opened
            .registry
            .logins_of_every_station()
            .map_err(|e| e.to_string())?;
        let mut output = String::new();
        for state in states.iter().filter(|state| {
            state.login.is_some() || state.profile().is_some_and(|profile| profile.sealed_login)
        }) {
            let standing = match &state.login {
                Some(login) => ai6::directorates::q::login_standing::standing(
                    login,
                    every.contains(&state.account),
                    now,
                ),
                None => "NEEDS A PERSON: no login was added".to_owned(),
            };
            output.push_str(&format!("{}\t{standing}\n", state.account));
        }
        if output.is_empty() {
            output.push_str("No account keeps a login in the Registry.\n");
        }
        return Ok(output);
    }
    let station = station_of(&located, &opened);
    if station.is_empty() {
        return Err(
            "this host has no Station ID: set `[station] id` in the bootstrap file, or run \
             `ai6 serve` once"
                .to_owned(),
        );
    }
    let settings = opened
        .provider
        .load(&station)
        .map_err(|error| error.to_string())?
        .settings;
    let (pool_id, account_id) = match &command {
        PoolsCommand::List => unreachable!("handled above"),
        PoolsCommand::AddLogin { pool, account, .. }
        | PoolsCommand::SignIn { pool, account, .. }
        | PoolsCommand::AddStation { pool, account, .. }
        | PoolsCommand::RemoveStation { pool, account, .. }
        | PoolsCommand::RemoveLogin { pool, account, .. } => (pool.clone(), account.clone()),
    };
    let reference = ai6::AccountRef::new(&pool_id, &account_id);
    let pool = settings
        .loadouts
        .pool(&pool_id)
        .ok_or_else(|| format!("this Station's records declare no pool {pool_id:?}"))?;
    let declared = pool
        .get(&account_id)
        .ok_or_else(|| format!("pool {pool_id:?} declares no account {account_id:?}"))?;
    let policy =
        ai6::station::config_check::command_policy(&located, Some(opened.provider.as_ref()));
    let vault = ai6::open_sealing_vault(&opened.identity_dir, &opened.registry, &station, &policy)
        .map_err(|error| format!("this host's sealing key: {error}"))?;
    let actor = std::env::var("USER")
        .or_else(|_| std::env::var("USERNAME"))
        .unwrap_or_else(|_| "operator".to_owned());
    let refused = |error: admin::AdminError| error.to_string();
    match command {
        PoolsCommand::List => unreachable!("handled above"),
        PoolsCommand::AddLogin {
            handler,
            from,
            stations,
            replace,
            ..
        } => {
            if pool.handler() != handler {
                return Err(format!(
                    "pool {pool_id:?} serves the handler {:?}, not {handler:?}",
                    pool.handler()
                ));
            }
            let from = match from {
                Some(from) => from,
                None => std::env::var_os("HOME")
                    .or_else(|| std::env::var_os("USERPROFILE"))
                    .map(PathBuf::from)
                    .ok_or("no home directory: pass --from")?,
            };
            let recipients: Vec<Recipient> = stations.iter().map(Recipient::named).collect();
            admin::add_login(
                &vault,
                &actor,
                &reference,
                declared,
                admin::Source {
                    from: &from,
                    holders: holders(&recipients),
                    replace,
                },
                now,
            )
            .map_err(refused)?;
            Ok(format!(
                "Sealed {reference}'s login to {}\n",
                held_by(opened.registry.as_ref(), &reference)?
            ))
        }
        PoolsCommand::SignIn {
            method,
            inputs,
            stations,
            replace,
            allow_plain_http,
            ..
        } => {
            let mut asked = ai6::provider_settings::ChosenSettings::new();
            for input in inputs {
                let (name, value) = input
                    .split_once('=')
                    .filter(|(name, _)| !name.is_empty())
                    .ok_or_else(|| format!("--input {input:?} is not NAME=VALUE"))?;
                asked.insert(name, value);
            }
            let recipients: Vec<Recipient> = stations.iter().map(Recipient::named).collect();
            let plugins = ai6::station::plugins::PluginPolicy::default()
                .into_builder()
                .policy_handle(policy.clone())
                .build()
                .scan(&[]);
            if allow_plain_http
                && let Some(address) = ai6::station::sign_in::plain_http_address(declared, &asked)
            {
                eprintln!(
                    "warning: {address} is plain http to a host that is not this computer: what is typed and made there crosses the network in the clear"
                );
                admin::audit_plain_http_sign_in(
                    opened.registry.as_ref(),
                    &actor,
                    &reference,
                    &station,
                    now,
                )
                .map_err(refused)?;
            }
            let prompter = ai6::station::sign_in::Terminal::new(
                std::io::BufReader::new(std::io::stdin()),
                std::io::stderr(),
                ai6::station::sign_in::hide_echo,
            )
            .into_prompter();
            let signed = ai6::station::sign_in::sign_in(
                ai6::station::sign_in::SignIn {
                    plugins: &plugins,
                    programs: &ai6::station::renewer::HarnessPrograms::DEFAULT,
                    account: declared,
                    method: method.as_deref(),
                    inputs: &asked,
                    timeout: settings.station.accounts.sign_in_timeout.0,
                    allow_plain_http,
                    home: None,
                    keys: false,
                },
                prompter,
            )
            .map_err(|error| error.to_string())?;
            let login = signed
                .made
                .login()
                .ok_or("the sign-in made keys, which are kept as secrets")?;
            admin::add_sign_in(
                &vault,
                &actor,
                &reference,
                declared,
                &login,
                admin::SignInTo {
                    holders: holders(&recipients),
                    replace,
                },
                now,
            )
            .map_err(refused)?;
            let mut done = format!(
                "Signed {reference} in and sealed its credentials to {}\n",
                held_by(opened.registry.as_ref(), &reference)?
            );
            for (key, kept, written) in signed.differing(declared) {
                done.push_str(&format!(
                    "Note: the provider keeps `{key}` as {kept:?} and the record says {written:?}; Claude Code and Codex are given the record's, so write it as {kept:?}\n"
                ));
            }
            Ok(done)
        }
        PoolsCommand::AddStation { station: None, .. } => {
            admin::add_every_station(&vault, &actor, &reference, now).map_err(refused)?;
            Ok(format!(
                "{reference}'s login is now sealed to {}\n",
                held_by(opened.registry.as_ref(), &reference)?
            ))
        }
        PoolsCommand::AddStation {
            station: Some(other),
            ..
        } => {
            admin::add_station(&vault, &actor, &reference, &Recipient::named(&other), now)
                .map_err(refused)?;
            Ok(format!("{reference}'s login is now sealed to {other}\n"))
        }
        PoolsCommand::RemoveStation { station: other, .. } => {
            admin::remove_station(&vault, &actor, &reference, &other, now).map_err(refused)?;
            Ok(format!(
                "{reference}'s login is no longer sealed to {other}\n"
            ))
        }
        PoolsCommand::RemoveLogin { sign_out, .. } => {
            if sign_out {
                let scratch = opened.state_dir.join("accounts");
                admin::sign_out_and_forget(
                    &vault,
                    admin::Commands {
                        renewer: &ProviderRenewer::default(),
                        scratch: &scratch,
                        timeout: settings.station.accounts.renew_timeout.0,
                    },
                    &actor,
                    &reference,
                    declared,
                    now,
                )
                .map_err(refused)?;
                Ok(format!(
                    "Signed {reference} out at its provider and forgot its login\n"
                ))
            } else {
                admin::forget_login(opened.registry.as_ref(), &actor, &station, &reference, now)
                    .map_err(refused)?;
                Ok(format!(
                    "Forgot {reference}'s login; it is still signed in at its provider\n"
                ))
            }
        }
    }
}

/// Who `named` Stations are: none is whoever may hold the login now.
fn holders(
    named: &[ai6::directorates::q::sealing::Recipient],
) -> ai6::directorates::q::login_admin::Holders<'_> {
    use ai6::directorates::q::login_admin::Holders;
    if named.is_empty() {
        Holders::AsNow
    } else {
        Holders::Named(named)
    }
}

/// Who holds `account`'s login, as a person reads it.
fn held_by(
    registry: &dyn ai6::RegistryBackend,
    account: &ai6::AccountRef,
) -> Result<String, String> {
    let stations = registry
        .accounts()
        .map_err(|error| error.to_string())?
        .into_iter()
        .find(|state| state.account == *account)
        .and_then(|state| state.login)
        .map(|login| login.stations.join(", "))
        .unwrap_or_default();
    let every = registry
        .logins_of_every_station()
        .map_err(|error| error.to_string())?
        .contains(account);
    Ok(if every {
        format!("every Station with a certificate: {stations}")
    } else {
        stations
    })
}

fn quarantine_command(
    bootstrap: &BootstrapArg,
    opens: Opens,
    command: QuarantineCommand,
) -> Result<String, String> {
    let registry = open_registry(&load_bootstrap(bootstrap)?, opens)?;
    let scope = |operation: Option<String>, all: bool| -> Result<Option<String>, String> {
        match (operation, all) {
            (Some(operation), false) => Ok(Some(operation)),
            (None, true) => Ok(None),
            _ => Err("name an Operation with --operation, or pass --all".to_owned()),
        }
    };
    match command {
        QuarantineCommand::List => {
            let records = registry.quarantines().map_err(|e| e.to_string())?;
            if records.is_empty() {
                return Ok("No Agents are quarantined.\n".to_owned());
            }
            let mut output = String::from("AGENT\tOPERATION\tBY\tREASON\n");
            for record in records {
                output.push_str(&format!(
                    "{}\t{}\t{}\t{}\n",
                    record.agent,
                    record.operation.as_deref().unwrap_or("(all)"),
                    record.by,
                    record.reason
                ));
            }
            Ok(output)
        }
        QuarantineCommand::Add {
            agent,
            reason,
            operation,
            all,
        } => {
            let scope = if operation.is_none() && !all {
                None
            } else {
                scope(operation, all)?
            };
            let by = std::env::var("USER")
                .or_else(|_| std::env::var("USERNAME"))
                .unwrap_or_else(|_| "operator".to_owned());
            let now = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_or(0.0, |elapsed| elapsed.as_secs_f64());
            let record = ai6::Quarantine::new(&agent, scope.clone(), reason, by, now);
            registry
                .quarantine_agent(&record)
                .map_err(|e| e.to_string())?;
            Ok(format!(
                "Quarantined {agent} in {}\n",
                scope.as_deref().unwrap_or("every Operation")
            ))
        }
        QuarantineCommand::Release {
            agent,
            operation,
            all,
            reason,
            reset,
            keep,
        } => {
            let scope = scope(operation, all)?;
            let choice = if reset {
                Some(true)
            } else if keep {
                Some(false)
            } else {
                None
            };
            let reason = reason.trim().to_owned();
            if reason.is_empty()
                || reason.chars().count() > 512
                || reason.chars().any(char::is_control)
            {
                return Err("--reason is 1 to 512 characters without control characters".to_owned());
            }
            let at = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_or(1.0, |elapsed| elapsed.as_secs_f64());
            let had = registry
                .lift_quarantine(&agent, scope.as_deref(), choice, at)
                .map_err(|e| e.to_string())?;
            if had {
                let by = std::env::var("USER")
                    .or_else(|_| std::env::var("USERNAME"))
                    .unwrap_or_else(|_| "operator".to_owned());
                let audit = ai6::directorates::registry::store::AuditRecord {
                    id: format!("agent.quarantine.release-{}", uuid::Uuid::new_v4().simple()),
                    actor: format!("operator:{by}"),
                    action: "agent.quarantine.release".to_owned(),
                    operation: scope.clone().unwrap_or_default(),
                    resource: scope.is_none().then(|| "config:agent".to_owned()),
                    target: ai6::directorates::registry::quarantine::lift_audit_target(
                        &agent, choice, &reason,
                    ),
                    at,
                };
                registry.record_audit(&audit).map_err(|e| e.to_string())?;
            }
            Ok(if had {
                format!("Released {agent}\n")
            } else {
                format!("{agent} was not quarantined there\n")
            })
        }
    }
}

fn parse_valid_for(text: &str) -> Result<Duration, String> {
    let text = text.trim();
    let (digits, unit) = text.split_at(
        text.find(|character: char| !character.is_ascii_digit())
            .unwrap_or(text.len()),
    );
    let count: u64 = digits
        .parse()
        .map_err(|_| format!("{text:?} is not a time: write 90, 30m, 24h or 7d"))?;
    let seconds = match unit {
        "" | "s" => 1,
        "m" => 60,
        "h" => 60 * 60,
        "d" => 24 * 60 * 60,
        _ => return Err(format!("{text:?} is not a time: write 90, 30m, 24h or 7d")),
    };
    count
        .checked_mul(seconds)
        .map(Duration::from_secs)
        .ok_or_else(|| format!("{text:?} is too long"))
}

/// The address the running Station's `/internal` API is at, and its token.
fn station_api(located: &Located<Bootstrap>, state_dir: &Path) -> Result<(String, String), String> {
    let mut address = located.listen();
    if address.ip().is_unspecified() {
        address.set_ip(std::net::Ipv4Addr::LOCALHOST.into());
    }
    let file = state_dir.join(ai6::station::server::API_TOKEN_FILE);
    let token = std::fs::read_to_string(&file)
        .map_err(|error| format!("the Station's API token ({}): {error}", file.display()))?;
    Ok((format!("http://{address}"), token.trim().to_owned()))
}

/// One call to the running Station's pairing routes: the status it answered and its body, which is
/// empty when it could not be read.
fn station_call(
    (base, token): &(String, String),
    method: &str,
    path: &str,
) -> Result<(u16, String), String> {
    let agent: ureq::Agent = ai6::http::agent(
        ureq::config::Config::builder()
            .http_status_as_error(false)
            .build(),
    );
    let url = format!("{base}{path}");
    let authorization = format!("Bearer {token}");
    let mut response = match method {
        "GET" => agent.get(&url).header("Authorization", &authorization).call(),
        "DELETE" => agent
            .delete(&url)
            .header("Authorization", &authorization)
            .call(),
        _ => agent
            .post(&url)
            .header("Authorization", &authorization)
            .send_empty(),
    }
    .map_err(|error| {
        format!("this Station's API at {base} did not answer ({error}); is `ai6 serve` running with [station.peers] listen set?")
    })?;
    let status = response.status().as_u16();
    let body = response.body_mut().read_to_string().unwrap_or_default();
    Ok((status, body))
}

/// One call to the Station's pairing routes whose answer is a `T`, or why it refused.
fn station_pairing_call<T: serde::de::DeserializeOwned>(
    api: &(String, String),
    method: &str,
    path: &str,
) -> Result<T, String> {
    let (status, body) = station_call(api, method, path)?;
    if !(200..300).contains(&status) {
        return Err(station_refusal(status, path, &body));
    }
    serde_json::from_str(&body).map_err(|error| {
        format!("the Station's answer to {path} is not one this ai6 reads: {error}")
    })
}

/// One call to the Station's pairing routes that answers with no body, or why it refused.
fn station_pairing_send(api: &(String, String), method: &str, path: &str) -> Result<(), String> {
    let (status, body) = station_call(api, method, path)?;
    if (200..300).contains(&status) {
        Ok(())
    } else {
        Err(station_refusal(status, path, &body))
    }
}

/// Why the Station's API refused a call: `body` is what it answered.
fn station_refusal(status: u16, path: &str, body: &str) -> String {
    let said = serde_json::from_str::<DeskRefusal>(body).ok();
    let json = serde_json::from_str::<serde::de::IgnoredAny>(body).is_ok();
    match status {
        401 => "the Station's API refused its token".to_owned(),
        404 if !json => format!(
            "the Station answered 404 for {path}: it may run no peer listener (set [station.peers] listen and restart it)"
        ),
        _ => said.map_or_else(
            || format!("the Station answered {status}"),
            |said| said.error,
        ),
    }
}

/// A device-flow joiner as the Station shows it to the person who decides.
fn device_text(device: &DeskDevice) -> String {
    format!(
        "  Station  {}\n  from     {}\n  label    {:?} (the joiner's own word: it proves nothing)\n",
        device.id,
        device.source.as_deref().unwrap_or("an address not shown"),
        device.label,
    )
}

async fn peer_command(
    bootstrap: &BootstrapArg,
    opens: Opens,
    command: PeerCommand,
) -> Result<String, String> {
    let located = load_bootstrap(bootstrap)?;
    let dir = located.identity_dir().map_err(|error| error.to_string())?;
    let state_dir = located.state_dir().map_err(|error| error.to_string())?;
    // The pairing files are this host's own: nothing here asks the Registry.
    let location = station_provider_location(&located)?;
    let provider = match open_provider(&location, &located.value, opens) {
        Ok(provider) => Some(provider),
        // Two hosts may pair before a Station first starts on them: no record says anything yet.
        Err(failure) if failure.unmade && is_sql_location(&location) => {
            eprintln!(
                "ai6: there is no database at {} yet: the default settings and policy are used",
                coqui_db::location::redact(&location)
            );
            None
        }
        Err(failure) => return Err(failure.message),
    };
    let settings = match &provider {
        Some(provider) => {
            let loaded = provider.load(&station_in(&located, &state_dir));
            loaded.map_err(|error| error.to_string())?.settings
        }
        None => ai6::Settings::default(),
    };
    let policy = settings.tls_policy()?;
    let peers_limits = settings.station.limits().peers;
    let peers = identity::open_peers(&dir, &policy).map_err(|error| error.to_string())?;
    // What a pin is judged by before it is dialed: the policy of this host's own configuration.
    let effective = ai6::station::config_check::command_policy(&located, provider.as_deref()).get();
    match command {
        PeerCommand::Accept { id } => {
            let id = id
                .parse::<identity::PeerId>()
                .map_err(|error| error.to_string())?;
            peers.accept(&id).map_err(|error| error.to_string())?;
            Ok(format!("Accepted station {id}\n"))
        }
        PeerCommand::Waiting => {
            let waiting = peers.waiting().map_err(|error| error.to_string())?;
            if waiting.is_empty() {
                Ok("No Stations are waiting for acceptance.\n".to_owned())
            } else {
                Ok(format!(
                    "Stations waiting for acceptance:\n{}\n",
                    waiting
                        .iter()
                        .map(|entry| match entry.source {
                            Some(source) => format!("  {}  from {source}", entry.id),
                            None => format!("  {}", entry.id),
                        })
                        .collect::<Vec<_>>()
                        .join("\n")
                ))
            }
        }
        PeerCommand::Invite {
            uses,
            valid_for,
            label,
            address,
        } => {
            let identity = identity::open_identity(&dir).map_err(|error| error.to_string())?;
            let mut options = ai6::station::identity::InvitationOptions::default();
            options.uses = uses;
            options.valid_for = parse_valid_for(&valid_for)?;
            peers_limits
                .check_invitation(options.uses, options.valid_for)
                .map_err(|(_, error)| error)?;
            let invitation = peers
                .invite(
                    &ai6::station::identity::random(),
                    options,
                    label.as_deref().unwrap_or(""),
                )
                .map_err(|error| error.to_string())?;
            let address = address.or_else(|| {
                located
                    .value
                    .station
                    .peers
                    .listen
                    .filter(|listen| !listen.ip().is_unspecified())
                    .map(|listen| listen.to_string())
            });
            let link = ai6::station::pairing::JoinLink {
                inviter: identity.fingerprint(),
                secret: Some(invitation.secret),
                address,
            };
            Ok(format!(
                "Invitation {} for {uses} use(s), good for {valid_for}.\n\
                 Hand this link to the joining Station's operator by a channel only they can read; \
                 whoever holds it before it is used up or expires can join:\n{link}\n\
                 There: ai6 peer join LINK\n",
                invitation.id()
            ))
        }
        PeerCommand::Join {
            link,
            address,
            pin,
            label,
        } => {
            let identity = identity::open_identity(&dir).map_err(|error| error.to_string())?;
            let (joined, dialed) = match pin {
                Some(pin) => {
                    let address = address.or(link).ok_or(
                        "--pin needs the Station's address: ai6 peer join --pin PIN ADDRESS",
                    )?;
                    let joined = ai6::station::pairing::join_with_pin(
                        &identity,
                        &peers,
                        &policy,
                        &address,
                        &pin,
                        peers_limits.join_timeout.0,
                    )
                    .await;
                    (joined, address)
                }
                None => {
                    let link = ai6::station::pairing::JoinLink::parse(
                        &link.ok_or("give the link: ai6 peer join LINK")?,
                    )?;
                    let address = address
                        .or_else(|| link.address.clone())
                        .ok_or("the link names no address: add --address HOST:PORT")?;
                    let label = label.unwrap_or_else(|| "an AI6 Station".to_owned());
                    let joined = ai6::station::pairing::join(
                        &identity,
                        &peers,
                        &policy,
                        &link,
                        &address,
                        &label,
                        |code| {
                            eprintln!(
                                "Give this code to the operator of that Station, who runs `ai6 peer approve {code}` there:\n  {code}"
                            );
                        },
                        &effective,
                        peers_limits.join_timeout.0,
                    )
                    .await;
                    (joined, address)
                }
            };
            let joined = joined.map_err(|error| error.to_string())?;
            // Where the Station answered, so this one can later hand it a successor certificate.
            identity::PeerAddresses::at(&dir)
                .remember(&joined.peer, &dialed)
                .map_err(|error| error.to_string())?;
            Ok(format!(
                "Paired by {}: this Station now pins Station {}.\n",
                joined.mode, joined.peer
            ))
        }
        PeerCommand::Ping { id, address } => {
            let identity = identity::open_identity(&dir).map_err(|error| error.to_string())?;
            let id = id
                .parse::<identity::PeerId>()
                .map_err(|error| error.to_string())?;
            let said = ai6::station::pairing::greet(
                &identity,
                &id,
                &policy,
                &address,
                &effective,
                peers_limits.handshake_timeout.0,
            )
            .await
            .map_err(|error| error.to_string())?;
            identity::PeerAddresses::at(&dir)
                .remember(&id, &address)
                .map_err(|error| error.to_string())?;
            Ok(format!("{said}\n"))
        }
        PeerCommand::Pin { clear } => {
            let api = station_api(&located, &state_dir)?;
            if clear {
                station_pairing_send(&api, "DELETE", "/internal/pairing/pin")?;
                return Ok("The shown PIN is withdrawn.\n".to_owned());
            }
            let shown: DeskPin = station_pairing_call(&api, "POST", "/internal/pairing/pin")?;
            let listed: DeskStatus = station_pairing_call(&api, "GET", "/internal/pairing")?;
            Ok(pin_text(&shown, &listed))
        }
        PeerCommand::Pending { code } => {
            let api = station_api(&located, &state_dir)?;
            match code {
                Some(code) => {
                    let device: DeskDevice = station_pairing_call(
                        &api,
                        "GET",
                        &format!("/internal/pairing/devices/{code}"),
                    )?;
                    Ok(format!(
                        "A Station waits with that code:\n{}ai6 peer approve {code}, or ai6 peer deny {code}\n",
                        device_text(&device)
                    ))
                }
                None => {
                    let status: DeskStatus =
                        station_pairing_call(&api, "GET", "/internal/pairing")?;
                    Ok(pending_text(&status))
                }
            }
        }
        PeerCommand::Approve { code } => {
            let api = station_api(&located, &state_dir)?;
            let device: DeskDevice = station_pairing_call(
                &api,
                "POST",
                &format!("/internal/pairing/devices/{code}/approve"),
            )?;
            Ok(format!("Approved:\n{}", device_text(&device)))
        }
        PeerCommand::Deny { code } => {
            let api = station_api(&located, &state_dir)?;
            let device: DeskDevice = station_pairing_call(
                &api,
                "POST",
                &format!("/internal/pairing/devices/{code}/deny"),
            )?;
            Ok(format!("Denied:\n{}", device_text(&device)))
        }
    }
}

/// What `ai6 peer pin` prints of the PIN just shown and the Station's pairing status.
fn pin_text(shown: &DeskPin, listed: &DeskStatus) -> String {
    format!(
        "PIN {} (replaces any shown before; {} tries). Type it at the joining Station: \
         ai6 peer join --pin PIN ADDRESS\n",
        shown.pin, listed.options.pin_attempts,
    )
}

/// What `ai6 peer pending` prints of the Station's pairing status.
fn pending_text(status: &DeskStatus) -> String {
    let mut text = format!(
        "This Station {} pairs by: invitation {}, device flow {}, PIN {}.\n",
        status.id,
        on_off(status.options.invitation),
        on_off(status.options.device),
        on_off(status.options.pin),
    );
    if let Some(shown) = &status.pin {
        text.push_str(&format!("A PIN is shown: {}\n", shown.pin));
    }
    for slot in &status.slots {
        text.push_str(&format!("PIN slot {}: Station {}\n", slot.slot, slot.id));
    }
    text.push_str(
        "A device-flow joiner shows its code to its own operator, who gives it to you: \
         ai6 peer pending CODE.\n",
    );
    text
}

fn on_off(on: bool) -> &'static str {
    if on { "on" } else { "off" }
}

/// The listener for other Stations `[station.peers] listen` (or `--peer-listen`) asks for, under
/// the Station's TLS policy and `station` record's `[peers]` options; none when it names no
/// address.
fn peer_service(
    located: &Located<Bootstrap>,
    opened: &Opened,
) -> Result<Option<Arc<ai6::station::pairing::PeerService>>, String> {
    let listen = located.value.station.peers.listen;
    if listen.is_none() {
        return Ok(None);
    }
    let snapshot = opened
        .provider
        .load(&station_of(located, opened))
        .map_err(|error| error.to_string())?;
    let policy = snapshot.settings.tls_policy()?;
    ai6::station::pairing::PeerService::open(
        &opened.identity_dir,
        listen,
        &policy,
        &snapshot.settings.station.peers,
    )
}

/// Publication to Universal Exports: `[unex] url` with `station_token`, trusting `ca_file` as well
/// as the public roots. Either alone is another program's and publishes nothing; a bad `ca_file` is
/// refused either way.
fn publisher_config(
    located: &Located<Bootstrap>,
) -> Result<Option<ai6::station::publisher::Config>, String> {
    let unex = &located.value.unex;
    let certificates = unex
        .ca_file
        .as_deref()
        .map(ai6::bootstrap::read_ca_file)
        .transpose()
        .map_err(|error| format!("[unex] ca_file: {error}"))?;
    let (url, token) = match (&unex.url, &unex.station_token) {
        (Some(url), Some(token)) => (
            url.clone(),
            token
                .read()
                .map_err(|error| format!("[unex] station_token: {error}"))?,
        ),
        (_, Some(_)) => {
            eprintln!(
                "ai6: warning: [unex] station_token cannot be used without url, so nothing is published"
            );
            return Ok(None);
        }
        // No token named: a gateway on this host that made its own leaves it in its state
        // directory, and the Station publishes to it.
        (_, None) => match ai6::bootstrap::local_token::local_station_channel(located)? {
            Some(channel) => channel,
            None => return Ok(None),
        },
    };
    let config = ai6::station::publisher::Config::try_new(&url, token.as_str())
        .map_err(|error| error.to_string())?;
    Ok(Some(match certificates {
        Some(certificates) => config.ca_certificates(&certificates),
        None => config,
    }))
}

/// Options for a SQL Registry or configuration provider: timeouts from `[registry]`, and the
/// password `password` refers to.
fn sql_options(
    registry: &ai6::bootstrap::RegistrySettings,
    password: Option<&SecretRef>,
    what: &str,
) -> Result<ai6::SqlOptions, String> {
    let options = ai6::SqlOptions::builder(registry.headquarters_lease())
        .registry(registry)
        .databases(databases());
    match password {
        Some(password) => {
            let value = password
                .read()
                .map_err(|error| format!("the {what} password: {error}"))?;
            Ok(options.password(value.as_str()).build())
        }
        None => Ok(options.build()),
    }
}

/// The databases this process has opened: the Registry and the configuration provider of a Station
/// that name the same location share one handle, opened and checked once.
fn databases() -> &'static ai6::SqlDatabases {
    static DATABASES: std::sync::LazyLock<ai6::SqlDatabases> =
        std::sync::LazyLock::new(ai6::SqlDatabases::new);
    &DATABASES
}

async fn shutdown_signal() {
    if let Err(error) = tokio::signal::ctrl_c().await {
        eprintln!("ai6: could not install the Ctrl-C handler: {error}");
    }
}

/// `ai6 overlay pin DIR`.
fn overlay_pin(dir: &std::path::Path) -> ExitCode {
    let read = match ai6::directorates::q::overlays::read_overlay(dir, &Default::default()) {
        Ok(read) => read,
        Err(error) => {
            eprintln!("ai6: {}: {error}", dir.display());
            return ExitCode::FAILURE;
        }
    };
    for (path, digest) in &read.digest.files {
        println!("# {digest}  {path}");
    }
    let mut usable = true;
    for issue in &read.issues {
        let blocks = !coqui_aos::applies(std::slice::from_ref(issue));
        usable &= !blocks;
        eprintln!(
            "ai6: {}: manifest {}: {}{}",
            dir.display(),
            issue.at,
            issue.code,
            if blocks {
                ""
            } else {
                " (informational; it still applies)"
            }
        );
    }
    for (name, check) in &read.skills {
        if let Err(reason) = check {
            usable = false;
            eprintln!("ai6: {}: skill {name}: {reason}", dir.display());
        }
    }
    if !usable {
        return ExitCode::FAILURE;
    }
    println!("pin = \"{}\"", read.digest.digest);
    ExitCode::SUCCESS
}

#[cfg(test)]
mod tests {
    use clap::CommandFactory;

    use std::cell::Cell;
    use std::time::Duration;

    use ai6::bootstrap::{Bootstrap, Located, StartRetry, local_token};

    use super::{Cli, OpenFailure, node_gateway_url, pin_terms, retrying};

    #[test]
    fn cli_definition_is_consistent() {
        Cli::command().debug_assert();
    }

    #[test]
    fn a_node_links_by_the_url_of_a_station_that_has_no_token() {
        let dir = tempfile::tempdir().unwrap();
        let mut located = Located::<Bootstrap>::default();
        located.value.unex.state_dir = Some(dir.path().to_path_buf());
        assert_eq!(node_gateway_url(&located), Ok(None));

        local_token::open_or_create_station_token(dir.path()).unwrap();
        let here = local_token::loopback_origin(located.unex_listen());
        assert_eq!(node_gateway_url(&located), Ok(Some(here)));

        let other = tempfile::tempdir().unwrap();
        located.value.unex.state_dir = Some(other.path().to_path_buf());
        located.value.unex.url = Some("https://gateway.example".to_owned());
        assert!(located.value.unex.station_token.is_none());
        assert_eq!(
            node_gateway_url(&located),
            Ok(Some("https://gateway.example".to_owned()))
        );
    }

    /// The command lines that open the databases to write them.
    const WRITING: &[&str] = &[
        "serve",
        "sleeper authorize op name",
        "sleeper revoke op name",
        "sleeper fire op name",
        "sleeper renew op name",
        "quarantine add bond why",
        "quarantine release bond --all --reason why",
        "pools add-login pool account --handler claude",
        "pools sign-in pool account",
        "pools add-station pool account q",
        "pools remove-station pool account q",
        "pools remove-login pool account",
        "secret-trust certify-station --issuer m --station q --sealing-key k --signing-key k \
         --serial 1 --days 1 --publish",
        "secret-trust forget-marks",
        "secret-trust rotate-station --certificate c",
        "secret-trust revoke --root r --subject q --serial 1 --publish",
        "secret-trust seal-key --key k --certificate c --station q",
        "secret-trust resign",
        "secret-trust check name",
        "registry move",
        "registry move-back",
        "registry brief key --settle --keep file",
        "registry station-off s --reason r",
        "registry station-on s",
        "plugins pin --import lib",
        "theater serve",
    ];

    /// The command lines that leave the databases as they are.
    const READING: &[&str] = &[
        "identity",
        "identity rewrite",
        "peer accept id",
        "peer waiting",
        "peer invite",
        "peer join",
        "peer ping id address",
        "peer pin",
        "peer pending",
        "peer approve code",
        "peer deny code",
        "api-token rotate",
        "sleeper list",
        "quarantine list",
        "pools list",
        "secret-trust keygen --out o",
        "secret-trust certify --root r --subject m --key k --purpose p --serial 1 --days 1",
        "secret-trust station-keys",
        "secret-trust certify-station --issuer m --station q --sealing-key k --signing-key k \
         --serial 1 --days 1",
        "secret-trust revoke --root r --subject q --serial 1",
        "secret-trust pin --out o",
        "config schema",
        "config check",
        "config path",
        "config public",
        "runner serve",
        "runner connect",
        "theater provision t",
        "theater serve id",
        "theater serve revoke peer",
        "theater grant peer --allow exec",
        "theater grants",
        "theater repair status",
        "theater repair logs",
        "theater repair config-check",
        "theater repair restart",
        "theater repair rollback",
        "theater repair manifest --manifest m",
        "theater repair install r --manifest m",
        "hook-forward --channel c env-tool",
        "green-ink gate",
        "overlay-hook --harness claude-code --hooks []",
        "assistant web-gate",
        "plugins keygen --out o",
        "plugins sign --key k lib",
        "plugins pin lib",
        "plugins check",
        "harness pin dir",
        "overlay pin dir",
        "registry brief",
        "registry brief key",
    ];

    /// The verbs under `command`, each as the words that name it.
    fn verbs(command: &clap::Command, above: &str, found: &mut Vec<String>) {
        for verb in command.get_subcommands() {
            let words = format!("{above} {}", verb.get_name()).trim().to_owned();
            if !verb.has_subcommands() || !verb.is_subcommand_required_set() {
                found.push(words.clone());
            }
            verbs(verb, &words, found);
        }
    }

    #[test]
    fn a_verb_opens_the_databases_to_write_only_when_it_is_named_here() {
        for (lines, opens) in [
            (WRITING, super::Opens::Writing),
            (READING, super::Opens::Reading),
        ] {
            for line in lines {
                let words = std::iter::once("ai6").chain(line.split_whitespace());
                let cli = <Cli as clap::Parser>::try_parse_from(words)
                    .unwrap_or_else(|error| panic!("{line}: {error}"));
                assert_eq!(cli.command.opens(), opens, "ai6 {line}");
            }
        }
        let mut found = Vec::new();
        verbs(&Cli::command(), "", &mut found);
        assert!(found.len() > 50, "{found:?}");
        for verb in found {
            // A Theater is dialled with a device's key: no database is opened.
            if verb == "theater dial" {
                continue;
            }
            assert!(
                WRITING
                    .iter()
                    .chain(READING)
                    .any(|line| *line == verb || line.starts_with(&format!("{verb} "))),
                "`ai6 {verb}` is in neither list: say whether it writes the databases"
            );
        }
    }

    /// Serves `body` as `content_type` to the one request a listener on an ephemeral port gets,
    /// and returns the address.
    fn serve_once(content_type: &'static str, body: &'static str) -> String {
        use std::io::{Read, Write};
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let mut request = [0_u8; 2048];
            let _ = stream.read(&mut request);
            let answer = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: {content_type}\r\nContent-Length: {}\r\n\
                 Connection: close\r\n\r\n{body}",
                body.len()
            );
            let _ = stream.write_all(answer.as_bytes());
        });
        format!("http://{address}/ai6.cfg")
    }

    #[test]
    fn config_public_check_reads_a_file_and_an_address_and_names_keys_only() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("ai6.cfg");
        std::fs::write(&file, "[unex]\nurl = \"https://ai6.example\"\n").unwrap();
        let said = super::check_public_config(file.to_str().unwrap()).unwrap();
        assert!(said.contains("1 keys"), "{said}");

        std::fs::write(&file, "[oo.chat]\ntoken = \"pl4nted-s3cret\"\n").unwrap();
        let error = super::check_public_config(file.to_str().unwrap()).unwrap_err();
        assert!(error.contains("oo.chat.token"), "{error}");
        assert!(!error.contains("pl4nted-s3cret"), "{error}");

        // The app page a web server falls back to is told apart from a file that does not read.
        let page = serve_once("text/html", "<!doctype html><title>app</title>");
        let error = super::check_public_config(&page).unwrap_err();
        assert!(error.contains("HTML page"), "{error}");
        let served = serve_once("text/plain", "[unex]\nurl = \"https://ai6.example\"\n");
        assert!(super::check_public_config(&served).is_ok());

        // The flags that write and the flag that checks do not mix.
        assert!(
            <Cli as clap::Parser>::try_parse_from([
                "ai6", "config", "public", "--check", "x", "--output", "y"
            ])
            .is_err()
        );
    }

    #[test]
    fn a_pins_reach_is_part_of_what_it_says_so_narrowing_it_is_a_change() {
        let digest =
            ai6::LibraryPin::digest("lib.guatiao", coqui_peer::PeerId::from_bytes([7; 32]));
        let wide = digest
            .clone()
            .reach(["ai6_source", "guacara_secrets", "guacara_secrets"]);
        assert_ne!(pin_terms(&wide), pin_terms(&digest), "narrowing to none");
        assert_ne!(
            pin_terms(&wide),
            pin_terms(&digest.clone().reach(["ai6_source"])),
            "narrowing to less"
        );
        assert!(
            pin_terms(&wide).ends_with("reach ai6_source, guacara_secrets"),
            "{}",
            pin_terms(&wide)
        );
        assert_eq!(
            pin_terms(&wide),
            pin_terms(&digest.reach(["guacara_secrets", "ai6_source"])),
            "the order and repeats of a list say nothing"
        );
    }

    /// What the Station's pairing routes answer, as the commands show it.
    mod pairing_text {
        use std::io::{Read, Write};

        use super::super::*;

        fn read<T: serde::de::DeserializeOwned>(text: &str) -> T {
            serde_json::from_str(text).unwrap()
        }

        const DEVICE: &str =
            r#"{"id":"sha256:aa","source":"192.0.2.1:7","label":"joiner","expires":1700.5}"#;
        const NO_SOURCE: &str = r#"{"id":"sha256:bb","source":null,"label":"x","expires":1.0}"#;
        const STATUS: &str = r#"{"id":"sha256:me","listen":"127.0.0.1:0","options":{"invitation":true,"device":false,"pin":true,"pin_attempts":3},"pin":{"pin":"123456","expires":9.5},"slots":[{"slot":1,"id":"sha256:s1","source":null,"expires":2.0},{"slot":2,"id":"sha256:s2","source":"192.0.2.2:1","expires":3.0}]}"#;
        const QUIET: &str = r#"{"id":"sha256:me","listen":"127.0.0.1:0","options":{"invitation":false,"device":false,"pin":false,"pin_attempts":5},"pin":null,"slots":[]}"#;

        /// A Station that answers its next call with `status` and `body`; its base and a token.
        fn answering(status: &'static str, body: &'static str) -> (String, String) {
            let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
            let base = format!("http://{}", listener.local_addr().unwrap());
            std::thread::spawn(move || {
                let (mut stream, _) = listener.accept().unwrap();
                let mut seen = Vec::new();
                let mut chunk = [0_u8; 512];
                while !seen.windows(4).any(|window| window == b"\r\n\r\n") {
                    let read = stream.read(&mut chunk).unwrap();
                    if read == 0 {
                        break;
                    }
                    seen.extend_from_slice(&chunk[..read]);
                }
                let _ = write!(
                    stream,
                    "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                );
            });
            (base, "token".to_owned())
        }

        #[test]
        fn a_device_is_shown_as_the_station_names_it() {
            assert_eq!(
                device_text(&read(DEVICE)),
                "  Station  sha256:aa\n  from     192.0.2.1:7\n  label    \"joiner\" (the joiner's own word: it proves nothing)\n"
            );
            assert_eq!(
                device_text(&read(NO_SOURCE)),
                "  Station  sha256:bb\n  from     an address not shown\n  label    \"x\" (the joiner's own word: it proves nothing)\n"
            );
        }

        #[test]
        fn the_pairing_status_and_a_shown_pin_read_as_text() {
            assert_eq!(
                pending_text(&read(STATUS)),
                "This Station sha256:me pairs by: invitation on, device flow off, PIN on.\n\
                 A PIN is shown: 123456\n\
                 PIN slot 1: Station sha256:s1\n\
                 PIN slot 2: Station sha256:s2\n\
                 A device-flow joiner shows its code to its own operator, who gives it to you: ai6 peer pending CODE.\n"
            );
            assert_eq!(
                pending_text(&read(QUIET)),
                "This Station sha256:me pairs by: invitation off, device flow off, PIN off.\n\
                 A device-flow joiner shows its code to its own operator, who gives it to you: ai6 peer pending CODE.\n"
            );
            assert_eq!(
                pin_text(&read(r#"{"pin":"654321","expires":1.0}"#), &read(STATUS)),
                "PIN 654321 (replaces any shown before; 3 tries). Type it at the joining Station: ai6 peer join --pin PIN ADDRESS\n"
            );
        }

        #[test]
        fn a_refusal_says_what_the_station_said() {
            assert_eq!(
                station_refusal(401, "/p", ""),
                "the Station's API refused its token"
            );
            assert!(station_refusal(404, "/p", "").contains("404 for /p"));
            assert_eq!(
                station_refusal(404, "/p", r#"{"error":"no such code"}"#),
                "no such code"
            );
            assert_eq!(
                station_refusal(409, "/p", r#"{"error":"turn it on"}"#),
                "turn it on"
            );
            assert_eq!(
                station_refusal(500, "/p", r#"{"other":1}"#),
                "the Station answered 500"
            );
        }

        #[test]
        fn a_call_reads_the_answer_as_the_type_it_expects_or_says_why_not() {
            let device = station_pairing_call::<DeskDevice>(
                &answering("200 OK", DEVICE),
                "GET",
                "/internal/pairing/devices/X",
            )
            .unwrap();
            assert_eq!(device.id, "sha256:aa");
            // An answer that is not what the route sends is refused, not shown as blanks.
            for body in ["{}", "[]", "not json", r#"{"id":7}"#] {
                let error = station_pairing_call::<DeskDevice>(
                    &answering("200 OK", body),
                    "GET",
                    "/internal/pairing/devices/X",
                )
                .unwrap_err();
                assert!(error.contains("not one this ai6 reads"), "{body}: {error}");
            }
            let refused = station_pairing_call::<DeskDevice>(
                &answering("404 Not Found", r#"{"error":"no such code"}"#),
                "POST",
                "/internal/pairing/devices/X/approve",
            )
            .unwrap_err();
            assert_eq!(refused, "no such code");
            station_pairing_send(
                &answering("204 No Content", ""),
                "DELETE",
                "/internal/pairing/pin",
            )
            .unwrap();
            assert_eq!(
                station_pairing_send(
                    &answering("409 Conflict", r#"{"error":"turn it on"}"#),
                    "DELETE",
                    "/internal/pairing/pin"
                )
                .unwrap_err(),
                "turn it on"
            );
        }
    }

    fn quick(keep_trying_for: Option<Duration>) -> StartRetry {
        StartRetry::new(
            Duration::from_millis(1),
            1.0,
            Duration::from_millis(1),
            keep_trying_for,
        )
        .unwrap()
    }

    fn refused() -> OpenFailure {
        OpenFailure {
            message: "no route".to_owned(),
            retryable: true,
            unmade: false,
        }
    }

    #[tokio::test]
    async fn an_unreachable_location_is_tried_again_until_it_opens() {
        let attempts = Cell::new(0);
        let opened = retrying("Registry", quick(None), &mut std::future::pending(), || {
            attempts.set(attempts.get() + 1);
            if attempts.get() < 4 {
                Err(refused())
            } else {
                Ok("open")
            }
        })
        .await;
        assert_eq!(opened, Ok("open"));
        assert_eq!(attempts.get(), 4);
    }

    #[tokio::test]
    async fn a_refusal_retrying_cannot_fix_is_not_tried_again() {
        let attempts = Cell::new(0);
        let failed: Result<(), String> =
            retrying("Registry", quick(None), &mut std::future::pending(), || {
                attempts.set(attempts.get() + 1);
                Err(OpenFailure::from("malformed location".to_owned()))
            })
            .await;
        assert_eq!(failed, Err("malformed location".to_owned()));
        assert_eq!(attempts.get(), 1);
    }

    #[tokio::test]
    async fn the_last_error_ends_the_trying_when_its_time_is_spent() {
        let attempts = Cell::new(0);
        let failed: Result<(), String> = retrying(
            "Registry",
            quick(Some(Duration::from_millis(5))),
            &mut std::future::pending(),
            || {
                attempts.set(attempts.get() + 1);
                Err(refused())
            },
        )
        .await;
        assert_eq!(failed, Err("no route".to_owned()));
        assert!(attempts.get() > 1);
    }

    #[tokio::test]
    async fn a_stop_while_waiting_ends_the_trying_with_the_reason() {
        let slow = StartRetry::new(
            Duration::from_secs(3600),
            1.0,
            Duration::from_secs(3600),
            None,
        )
        .unwrap();
        let failed: Result<(), String> =
            retrying("Registry", slow, &mut std::future::ready(()), || {
                Err(refused())
            })
            .await;
        let said = failed.unwrap_err();
        assert!(
            said.contains("stopped while waiting") && said.contains("no route"),
            "{said}"
        );
    }

    /// `certify-station` certifies the keys it is given under M's key, with M's certificate in the
    /// chain, and refuses an M certificate that does not allow station-sealing.
    #[test]
    fn certify_station_issues_a_station_certificate_under_m_s_key() {
        use ai6::directorates::q::sealing::{
            Certificate, Purpose, SealingKey, SigningKey, StationCertificate,
        };
        let dir = tempfile::tempdir().unwrap();
        let root = SigningKey::generate();
        let m = SigningKey::generate();
        let m_path = dir.path().join("m.key");
        std::fs::write(&m_path, m.to_text().as_bytes()).unwrap();
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_secs_f64();
        let m_certificate = |purposes: &[Purpose]| {
            let path = dir.path().join(format!("m{}.cert", purposes.len()));
            let certificate = Certificate::issue(
                &root,
                "m",
                &m.public_key(),
                purposes.iter().copied().collect(),
                1,
                (now - 10.0, now + 86_400.0),
            );
            std::fs::write(&path, certificate.to_json()).unwrap();
            path
        };
        let sealing = SealingKey::generate().public_key().to_text();
        let answers = SigningKey::generate().public_key().to_text();
        let certify = |issuer_certificate: std::path::PathBuf| {
            super::secret_trust_command(
                &super::BootstrapArg { config: None },
                super::Opens::Reading,
                super::SecretTrustCommand::CertifyStation {
                    issuer: m_path.clone(),
                    issuer_certificate: Some(issuer_certificate),
                    station: "station-a".to_owned(),
                    sealing_key: sealing.clone(),
                    signing_key: answers.clone(),
                    prompt_key: None,
                    drop_prompt_key: false,
                    headquarters: true,
                    serial: 1,
                    days: 30.0,
                    out: None,
                    publish: false,
                },
            )
        };
        let printed = certify(m_certificate(&[
            Purpose::ScopeKeyRecords,
            Purpose::StationSealing,
        ]))
        .unwrap();
        let held = StationCertificate::from_json(printed.trim()).unwrap();
        assert_eq!(held.station(), Some("station-a"));
        assert!(held.certificate.purposes.contains(&Purpose::Headquarters));
        assert_eq!(held.certificate.sealing.as_deref(), Some(sealing.as_str()));
        let refused = certify(m_certificate(&[Purpose::ScopeKeyRecords])).unwrap_err();
        assert!(refused.contains("station-sealing"), "{refused}");
    }

    /// `certify-station --prompt-key` certifies a prompt key with its purpose, refuses text that
    /// is no P-256 key, and `certify --purpose secret-frontends` is a purpose a root may give.
    #[test]
    fn certify_station_certifies_a_prompt_key_and_certify_allows_secret_frontends() {
        use ai6::directorates::q::sealing::{
            Certificate, PromptKey, Purpose, SealingKey, SigningKey, StationCertificate,
        };
        let dir = tempfile::tempdir().unwrap();
        let root = SigningKey::generate();
        let root_path = dir.path().join("root.key");
        std::fs::write(&root_path, root.to_text().as_bytes()).unwrap();
        let sealing = SealingKey::generate().public_key().to_text();
        let answers = SigningKey::generate().public_key().to_text();
        let prompt = PromptKey::generate();
        let certify = |prompt_key: Option<String>| {
            super::secret_trust_command(
                &super::BootstrapArg { config: None },
                super::Opens::Reading,
                super::SecretTrustCommand::CertifyStation {
                    issuer: root_path.clone(),
                    issuer_certificate: None,
                    station: "station-a".to_owned(),
                    sealing_key: sealing.clone(),
                    signing_key: answers.clone(),
                    prompt_key,
                    drop_prompt_key: false,
                    headquarters: false,
                    serial: 1,
                    days: 30.0,
                    out: None,
                    publish: false,
                },
            )
        };
        let printed = certify(Some(prompt.public_key().to_text())).unwrap();
        let held = StationCertificate::from_json(printed.trim()).unwrap();
        assert_eq!(
            held.certificate.prompt.as_deref(),
            Some(prompt.public_key().to_base64url().as_str())
        );
        assert!(held.certificate.purposes.contains(&Purpose::SecretPrompts));
        let without = StationCertificate::from_json(certify(None).unwrap().trim()).unwrap();
        assert_eq!(without.certificate.prompt, None);
        assert!(
            !without
                .certificate
                .purposes
                .contains(&Purpose::SecretPrompts)
        );
        let refused = certify(Some("ed25519:00".to_owned())).unwrap_err();
        assert!(refused.contains("no p256:BASE64URL key"), "{refused}");

        let gateway = SigningKey::generate();
        let certify_gateway = |purpose: &str| {
            super::secret_trust_command(
                &super::BootstrapArg { config: None },
                super::Opens::Reading,
                super::SecretTrustCommand::Certify {
                    root: root_path.clone(),
                    subject: "gateway".to_owned(),
                    key: gateway.public_key().to_text(),
                    purposes: vec!["secret-requests".to_owned(), purpose.to_owned()],
                    serial: 1,
                    days: 30.0,
                },
            )
        };
        let printed = certify_gateway("secret-frontends").unwrap();
        let held = Certificate::from_json(printed.trim()).unwrap();
        assert!(held.purposes.contains(&Purpose::SecretFrontends));
        // A Station's purposes are not for `certify`.
        for purpose in ["secret-prompts", "secret-answers", "headquarters"] {
            assert!(certify_gateway(purpose).is_err(), "{purpose}");
        }
        // M's key may never certify devices, nor may one that holds M's purposes.
        let certify_with = |subject: &str, purposes: &[&str]| {
            super::secret_trust_command(
                &super::BootstrapArg { config: None },
                super::Opens::Reading,
                super::SecretTrustCommand::Certify {
                    root: root_path.clone(),
                    subject: subject.to_owned(),
                    key: gateway.public_key().to_text(),
                    purposes: purposes.iter().map(|text| (*text).to_owned()).collect(),
                    serial: 1,
                    days: 30.0,
                },
            )
        };
        for (subject, purposes) in [
            ("m", &["secret-frontends"][..]),
            ("m", &["scope-key-records", "secret-frontends"]),
            ("gateway", &["station-sealing", "secret-frontends"]),
            ("gateway", &["scope-key-records", "secret-frontends"]),
        ] {
            let refused = certify_with(subject, purposes).unwrap_err();
            assert!(
                refused.contains("gateway's purpose"),
                "{subject} {purposes:?}: {refused}"
            );
        }
        assert!(certify_with("gateway", &["secret-requests", "secret-frontends"]).is_ok());
        assert!(certify_with("m", &["scope-key-records", "secret-requests"]).is_ok());
    }

    /// A device key is revoked by its lowercase identity, for serial 0 only: another spelling is
    /// refused, naming the right one, and so is a serial.
    #[test]
    fn revoke_takes_a_device_key_in_lowercase_and_serial_zero_and_nothing_else() {
        use ai6::directorates::q::sealing::{Revocation, SigningKey};
        let dir = tempfile::tempdir().unwrap();
        let root = SigningKey::generate();
        let root_path = dir.path().join("root.key");
        std::fs::write(&root_path, root.to_text().as_bytes()).unwrap();
        let identity = "ab".repeat(32);
        let revoke = |subject: String, serial: u64| {
            super::secret_trust_command(
                &super::BootstrapArg { config: None },
                super::Opens::Reading,
                super::SecretTrustCommand::Revoke {
                    root: root_path.clone(),
                    subject,
                    serial,
                    out: None,
                    publish: false,
                    force: false,
                },
            )
        };
        let printed = revoke(format!("device:sha256:{identity}"), 0).unwrap();
        let revocation = Revocation::from_json(printed.trim()).unwrap();
        assert_eq!(revocation.subject, format!("device:sha256:{identity}"));
        let upper = identity.to_ascii_uppercase();
        let refused = revoke(format!("device:sha256:{upper}"), 0).unwrap_err();
        assert!(
            refused.contains("lowercase") && refused.contains(&format!("device:sha256:{identity}")),
            "{refused}"
        );
        for bad in [
            "device:sha256:abc",
            "device:abc",
            &format!("device:sha256:{}", "g".repeat(64)),
        ] {
            assert!(revoke(bad.to_owned(), 0).is_err(), "{bad}");
        }
        let refused = revoke(format!("device:sha256:{identity}"), 3).unwrap_err();
        assert!(refused.contains("--serial 0"), "{refused}");
        // Other subjects keep their serials.
        assert!(revoke("station:a".to_owned(), 3).is_ok());
    }

    /// What `ai6 config check` asks of the database. A check from a host far from it pays a round
    /// trip for each statement, so the count must not grow with the number of families, records or
    /// pools; the statements are counted on SQLite, which sends what PostgreSQL does but for the
    /// catalog reads.
    #[test]
    fn a_config_check_asks_the_database_for_a_count_that_does_not_grow_with_the_configuration() {
        let dir = tempfile::tempdir().unwrap();
        let location = format!("sqlite:{}", dir.path().join("ai6.db").display());
        let file = dir.path().join("ai6.cfg");
        std::fs::write(
            &file,
            format!(
                "[station]\nid = 'check-station'\nstate_dir = '{}'\n[provider]\nlocation = '{location}'\n",
                dir.path().join("state").display()
            ),
        )
        .unwrap();
        // A Station has made the tables: a check reads and changes nothing.
        ai6::SqlProvider::open(&location).unwrap();
        ai6::SqlRegistry::open(&location).unwrap();
        let bootstrap = super::BootstrapArg { config: Some(file) };
        // The first check opens the database for this process.
        let _ = super::config_check(None, &bootstrap);
        let before = super::databases().statements_at(&location);
        let _ = super::config_check(None, &bootstrap);
        let asked = super::databases().statements_at(&location) - before;
        eprintln!("a config check: {asked} statements");
        assert!(asked <= CHECK_STATEMENTS, "{asked} statements");
    }

    /// What a check may ask once the database is open: 24 were measured on SQLite with the
    /// configuration read as one statement and the nodes' documents as one; four more are room for
    /// what PostgreSQL reads from its catalog. A check that asks more has gone back to one question
    /// after another.
    const CHECK_STATEMENTS: u64 = 28;
}
