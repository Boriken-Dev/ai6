//! Universal Exports gateway command.

use ai6::station::settings_status::{NoticeKind, SettingsNotice, log};
use std::path::PathBuf;
use std::process::ExitCode;
use std::sync::Arc;
use std::time::Duration;

use ai6::directorates::m::access::Negotiator;
use ai6::guatiao::Value;
use ai6::{Authenticator, Authorizer, ConfigProvider, Directory, UnexRecord};
use clap::{Parser, Subcommand};
use coqui_access_kit::CacheOptions;
use universal_exports::{
    AccessProviders, AssistantConfig, ChannelBinding, EitherAuthorizer, Gateway, GatewayConfig,
    GatewayLimits, KeyProvider, LiveAccess, LiveSignIn, LoginLimits, SignInLoader, ViewLimits,
    nothing_offered,
};

#[derive(Debug, Parser)]
#[command(
    name = "universal-exports",
    about = "Serve the authenticated AI6 Universal Exports gateway",
    after_help = "Settings needed before the configuration provider is reached come from ai6.cfg: --config, else AI6_CONFIG, else ai6.cfg in the user's then the system's configuration directory. Its [unex] station_token is the Stations' credential. Sign-in, login limits and the assistant are the provider's unex record; the role policy is its access record."
)]
struct Cli {
    /// The bootstrap file, which must exist (default: AI6_CONFIG, else ai6.cfg in the user's,
    /// then the system's configuration directory).
    #[arg(long, value_name = "PATH", global = true)]
    config: Option<PathBuf>,
    /// Where the configuration provider is: a configuration directory (read-only),
    /// `sqlite:PATH` or a `postgres://` URL; its roster is served for administration under
    /// /v1/user/roster (default: `[provider] location`, else the directory holding the
    /// bootstrap file, else the user's configuration directory).
    #[arg(long, value_name = "LOCATION", global = true)]
    provider: Option<String>,
    /// Where the shared Registry is (default: `[registry] location`, else the provider's
    /// database when it is SQL, else `registry` in the state directory).
    #[arg(long, value_name = "LOCATION", global = true)]
    registry: Option<String>,
    /// The loopback address used behind the trusted HTTPS reverse proxy (default: `[unex]
    /// listen`, else 127.0.0.1:7082).
    #[arg(long, value_name = "ADDRESS", global = true)]
    listen: Option<std::net::SocketAddr>,
    /// The public HTTPS origin used to validate browser requests (default: `[unex]
    /// public_origin`; one of them is required).
    #[arg(long, global = true)]
    public_origin: Option<String>,
    /// A directory or library containing Guatiao providers, besides `[unex.plugins] paths`; may
    /// be repeated.
    #[arg(long = "plugin-path", value_name = "PATH", global = true)]
    plugin_paths: Vec<PathBuf>,
    /// How provider libraries are checked: strict, report or off (default: `[unex.plugins]
    /// profile`, else strict with `plugin` records and report without).
    #[arg(long, value_name = "PROFILE", global = true)]
    plugin_profile: Option<ai6::PluginProfile>,
    #[command(subcommand)]
    command: Option<Command>,
}

#[derive(Debug, Subcommand)]
enum Command {
    /// Inspect the configuration without serving.
    Config {
        #[command(subcommand)]
        command: ConfigCommand,
    },
}

#[derive(Debug, Subcommand)]
enum ConfigCommand {
    /// Read the stored configuration as the gateway starting on this build would, changing
    /// nothing, and judge it against the policy in force (the install's, the system file's limits
    /// and the `policies` record): one `refuse` or `report` line per finding with its layer, and
    /// an `error` line for what would stop the start. Exits non-zero when anything is refused or
    /// unreadable, so a deployment can run it before it restarts the gateway.
    Check,
    /// Make each key `ai6.cfg` names that its provider does not hold yet, store it there, and
    /// print one line per key; a key held already is left as it is. The gateway itself makes no
    /// key at start. Exits non-zero when a key cannot be made or one that is not named is absent.
    MakeKeys,
}

/// What the gateway reads from `ai6.cfg` with the command line over it.
struct Settings {
    located: ai6::bootstrap::Located<ai6::bootstrap::Bootstrap>,
}

fn settings(cli: &Cli) -> Result<Settings, String> {
    let mut located = ai6::bootstrap::Bootstrap::find_degraded(cli.config.as_deref())
        .map_err(|error| error.to_string())?;
    let value = &mut located.value;
    if let Some(provider) = &cli.provider {
        value.provider.location = Some(provider.clone());
    }
    if let Some(registry) = &cli.registry {
        value.registry.location = Some(registry.clone());
    }
    let unex = &mut value.unex;
    unex.listen = cli.listen.or(unex.listen);
    unex.public_origin = cli.public_origin.clone().or(unex.public_origin.take());
    unex.plugins.paths.extend(cli.plugin_paths.iter().cloned());
    unex.plugins.profile = cli.plugin_profile.or(unex.plugins.profile);
    located
        .unex_state_dir()
        .map_err(|error| error.to_string())?;
    Ok(Settings { located })
}

/// What keeps the gateway from being whole while it serves: what its settings file holds that
/// this release does not declare, and the stored records it left out because they cannot be
/// read. Each is journaled; the gateway reports them to a person who reads Stations.
fn degradations(settings: &Settings, snapshot: &ai6::ConfigSnapshot) -> Vec<ai6::Degradation> {
    let mut degraded = Vec::new();
    for field in &settings.located.refused {
        eprintln!("universal-exports: starting degraded, {field}");
        degraded.push(ai6::Degradation::new(
            "bootstrap",
            format!("{}: {}", field.file.display(), field.field),
            field.reason.clone(),
            vec![format!("what `{}` would have set", field.field)],
        ));
    }
    for record in &snapshot.refused {
        eprintln!("universal-exports: configuration record refused, serving without it: {record}");
        degraded.push(ai6::Degradation::new(
            "config-record",
            format!("{} {}", record.family, record.key),
            format!("refused, it cannot be read: {}", record.reason),
            vec![format!("what depends on this {}", record.family)],
        ));
    }
    degraded
}

/// SQL options from `[registry]` (timeouts) and the password `secret` refers to.
fn sql_options(
    settings: &Settings,
    secret: Option<&ai6::bootstrap::SecretRef>,
    what: &str,
) -> Result<ai6::SqlOptions, String> {
    let registry = &settings.located.value.registry;
    let options = ai6::SqlOptions::builder(registry.headquarters_lease())
        .registry(registry)
        .databases(databases());
    match secret {
        Some(secret) => {
            let password = secret
                .read()
                .map_err(|error| format!("the {what} password: {error}"))?;
            Ok(options.password(password.as_str()).build())
        }
        None => Ok(options.build()),
    }
}

/// The databases this process has opened: the Registry and the configuration provider that name the
/// same location share one handle, opened and checked once.
fn databases() -> &'static ai6::SqlDatabases {
    static DATABASES: std::sync::LazyLock<ai6::SqlDatabases> =
        std::sync::LazyLock::new(ai6::SqlDatabases::new);
    &DATABASES
}

/// Opens the configuration provider `ai6.cfg` names.
fn open_provider(settings: &Settings) -> Result<Arc<dyn ConfigProvider>, String> {
    open_provider_with(settings, true)
}

/// The provider for a command that changes nothing: a SQL roster is opened without its schema made
/// or moved; one behind this build is reported, one ahead of it is refused.
fn open_provider_reading(settings: &Settings) -> Result<Arc<dyn ConfigProvider>, String> {
    open_provider_with(settings, false)
}

fn open_provider_with(
    settings: &Settings,
    migrate: bool,
) -> Result<Arc<dyn ConfigProvider>, String> {
    let location = settings
        .located
        .provider_location()
        .map_err(|error| error.to_string())?;
    let shown = coqui_db::location::redact(&location);
    let options = sql_options(
        settings,
        settings.located.value.provider.password.as_ref(),
        "provider",
    )?;
    let options = options.into_builder().migrate(migrate).build();
    let sql = location.starts_with("sqlite:")
        || location.starts_with("postgres://")
        || location.starts_with("postgresql://");
    if !migrate
        && sql
        && let Some(moved) = options.schema_move(&location).map_err(|error| {
            format!("the configuration provider at {shown} cannot be read: {error}")
        })?
    {
        println!("the configuration provider: {moved}");
    }
    let provider = options.open_config(&location).map_err(|error| {
        format!("the configuration provider at {shown} cannot be opened: {error}")
    })?;
    Ok(provider)
}

/// The sealing trust `AI6_EXPORTS_SECRET_TRUST` names, with the revocations kept beside the file.
fn secret_trust(path: &std::ffi::OsStr) -> Result<ai6::directorates::q::sealing::Trust, String> {
    ai6::directorates::q::sealing::TrustFile::open(std::path::Path::new(path))
        .and_then(|file| file.trust())
        .and_then(|trust| {
            trust
                .into_builder()
                .revocations_kept(
                    &std::path::Path::new(path)
                        .with_file_name(ai6::directorates::q::sealing::REVOKED_FILE),
                )
                .map(|trust| trust.build())
        })
        .map_err(|error| format!("AI6_EXPORTS_SECRET_TRUST: {error}"))
}

/// Whether the shared Station token is still accepted: `AI6_EXPORTS_SHARED_STATION_TOKEN`, else
/// automatic. The choice is a local setting, never a Registry record, so a Station that writes the
/// Registry cannot widen it.
fn shared_station_token() -> Result<universal_exports::SharedStationToken, String> {
    match std::env::var("AI6_EXPORTS_SHARED_STATION_TOKEN") {
        Ok(text) => universal_exports::SharedStationToken::parse(&text)
            .ok_or_else(|| "AI6_EXPORTS_SHARED_STATION_TOKEN is not auto, on or off".to_owned()),
        Err(_) => Ok(universal_exports::SharedStationToken::default()),
    }
}

/// What the gateway's settings are judged with besides its records: how this process was
/// started. `shared_token_accepted` is whether the shared Station token is accepted now.
fn gateway_subject(
    settings: &Settings,
    snapshot: &ai6::ConfigSnapshot,
    own_tls: bool,
    shared_token_accepted: bool,
    sealing: ai6::directorates::m::policies::SealingFacts,
) -> universal_exports::GatewaySubject {
    let mut gateway = ai6::directorates::m::policies::facts::GatewayFacts::default();
    gateway.shared_station_token_accepted = shared_token_accepted;
    gateway.agent_link_sees_proxy_address =
        !own_tls && snapshot.settings.unex.client_address_header.is_none();
    gateway.public_pages_on_api_origin = snapshot.roster.assistant().pages().public
        && settings.located.value.unex.pages.origin.is_none();
    universal_exports::GatewaySubject {
        bootstrap: ai6::directorates::m::policies::UnexBootstrapKeys::of(&settings.located),
        gateway,
        sealing,
    }
}

/// `universal-exports config check`: loads the stored configuration as the gateway starting here
/// does, prints each record left out, then judges it against the policy in force with the facts of
/// how this process would start, and prints every finding. Fails when a record is left out, when
/// the configuration cannot be read, or when the policy refuses anything.
fn config_check(cli: &Cli) -> Result<ExitCode, String> {
    let settings = settings(cli)?;
    let mut errors: Vec<String> = Vec::new();
    let system = settings
        .located
        .system_policies()
        .map_err(|error| error.to_string())?;
    let policy = universal_exports::GatewayPolicy::new(system);
    let own_tls = own_tls(&settings)?.is_some();
    let listen = settings.located.unex_listen();
    if !own_tls && listen.ip() != std::net::IpAddr::V4(std::net::Ipv4Addr::LOCALHOST) {
        errors.push(format!(
            "[unex] listen must be a 127.0.0.1 address behind the reverse proxy, not {listen}, \
             unless [unex.tls] gives the gateway TLS of its own"
        ));
    }
    // On loopback with no `station_token`, the gateway makes its own keys at start; the check
    // changes nothing and says so.
    let first_start = on_loopback(listen) && settings.located.value.unex.station_token.is_none();
    if let Err(error) = gateway_origin(&settings, listen, own_tls) {
        errors.push(error);
    } else if settings.located.value.unex.public_origin.is_none() {
        println!("[unex] public_origin: not set; it is http://{listen} on loopback");
    }
    match gateway_station_token(&settings, listen, false) {
        Err(error) => errors.push(error),
        Ok(None) => println!(
            "[unex] station_token: not set; the gateway makes one in its state directory, for its owner alone, at start"
        ),
        Ok(Some(_)) if first_start => {
            println!("[unex] station_token: not set; the one kept in the state directory is used");
        }
        Ok(Some(_)) => {}
    }
    let provider = open_provider_reading(&settings)?;
    let snapshot = provider
        .load_degraded("")
        .map_err(|error| format!("the configuration provider: {error}"))?;
    for record in &snapshot.refused {
        println!("unreadable {record}");
    }
    if let Some(notice) = loopback_proxies_notice(&snapshot.settings.unex) {
        println!("{notice}");
    }
    if let Some(notice) = retired_login_keys_notice(&snapshot.settings.unex) {
        println!("{notice}");
    }
    if let Some(notice) = unproven_address_notice(
        &snapshot.settings.unex,
        settings.located.value.unex.proxy_secret.is_some(),
    ) {
        println!("{notice}");
    }
    // The gateway's keys: how a deployment that keeps them in files moves them into a secret
    // provider, and the key that would stop the start.
    {
        use universal_exports::gateway_keys::{KeyStanding, describe_standing, standing};
        let secrets = GatewaySecrets::new(&settings, &snapshot);
        let listening = settings.located.value.unex.liaison.listen.is_some();
        match gateway_key_settings(&settings) {
            Ok(keys) => {
                for (setting, key) in keys.all() {
                    if setting == "[unex.liaison] identity" && !listening {
                        continue;
                    }
                    let pages = setting == "[unex] pages_key";
                    let contents = if pages {
                        "its 32 bytes as base64 text"
                    } else {
                        "its contents"
                    };
                    match standing(&secrets, setting, key, pages) {
                        Ok(held) => {
                            let (line, refused) = describe_standing(setting, key, &held, contents);
                            if refused && first_start && held == KeyStanding::Missing {
                                println!(
                                    "key {setting}: not named and not there; the gateway makes it at \
                                     start (a loopback first start)"
                                );
                            } else if refused {
                                errors.push(line);
                            } else {
                                println!("{line}");
                            }
                        }
                        Err(error) => errors.push(error),
                    }
                }
            }
            Err(error) => errors.push(error),
        }
    }
    let sealing = match std::env::var_os("AI6_EXPORTS_SECRET_TRUST") {
        Some(path) => match secret_trust(&path) {
            Ok(trust) => (
                ai6::directorates::m::policies::SealingFacts::of_trust(&trust),
                trust.pins_roots(),
            ),
            Err(error) => {
                errors.push(error);
                (Default::default(), false)
            }
        },
        None => (Default::default(), false),
    };
    let shared = match shared_station_token() {
        Ok(shared) => shared,
        Err(error) => {
            errors.push(error);
            universal_exports::SharedStationToken::default()
        }
    };
    let accepted = match shared {
        universal_exports::SharedStationToken::Allowed => true,
        universal_exports::SharedStationToken::Refused => false,
        _ => !sealing.1,
    };
    policy.subject(gateway_subject(
        &settings, &snapshot, own_tls, accepted, sealing.0,
    ));
    let mut check = policy.check(Some(provider.as_ref()), &snapshot);
    check.errors.extend(errors);
    for line in check.lines() {
        println!("{line}");
    }
    if snapshot.refused.is_empty() && !check.refused() {
        println!("every record reads and the policy refuses nothing");
        Ok(ExitCode::SUCCESS)
    } else {
        Ok(ExitCode::FAILURE)
    }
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
    let cli = Cli::parse();
    if let Some(Command::Config { command }) = &cli.command {
        let done = match command {
            ConfigCommand::Check => config_check(&cli),
            ConfigCommand::MakeKeys => make_keys(&cli),
        };
        return match done {
            Ok(code) => code,
            Err(error) => {
                eprintln!("universal-exports: {error}");
                ExitCode::FAILURE
            }
        };
    }
    match run(cli).await {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("universal-exports: {error}");
            ExitCode::FAILURE
        }
    }
}

async fn run(cli: Cli) -> Result<(), String> {
    let settings = settings(&cli)?;
    // The machine's own limits on the policy: a file that exists and does not read stops the start.
    let system_policies = settings
        .located
        .system_policies()
        .map_err(|error| error.to_string())?;
    let gateway_policy = Arc::new(universal_exports::GatewayPolicy::new(system_policies));
    let listen = settings.located.unex_listen();
    let tls = own_tls(&settings)?;
    if tls.is_none() && listen.ip() != std::net::IpAddr::V4(std::net::Ipv4Addr::LOCALHOST) {
        return Err(format!(
            "[unex] listen must be a 127.0.0.1 address behind the reverse proxy, not {listen}, \
             unless [unex.tls] gives the gateway TLS of its own"
        ));
    }
    // A gateway on loopback with no keys of its own makes the origin and the token for itself.
    let first_start = on_loopback(listen) && settings.located.value.unex.station_token.is_none();
    let public_origin = gateway_origin(&settings, listen, tls.is_some())?;
    let station_token = gateway_station_token(&settings, listen, true)?
        .ok_or("[unex] station_token is required in ai6.cfg")?;
    claim_state_dir(&settings)?;
    if let Some(note) = settings.located.provider_note() {
        eprintln!("universal-exports: {note}");
    }
    let provider = open_provider(&settings)?;
    let mut snapshot = provider
        .load_degraded("")
        .map_err(|error| format!("the configuration provider: {error}"))?;
    // With no way in named, the host's own accounts sign people in, and the account running the
    // gateway is chief: the first screen is a sign-in that works.
    let mut host_chiefs = settings.located.value.unex.access.chief.clone();
    let mut sign_in_default = false;
    let mut pam = HostPam::default();
    if on_loopback(listen) && !user_access_configured(&snapshot.settings.unex) {
        pam = host_pam();
        match first_sign_in(&settings, &snapshot, &pam) {
            FirstSignIn::Chief(subject) => {
                eprintln!(
                    "universal-exports: sign-in is the host's own accounts, and {subject} \
                     (the account running the gateway) is chief"
                );
                if !host_chiefs.contains(&subject) {
                    host_chiefs.push(subject);
                }
                sign_in_default = true;
            }
            FirstSignIn::NoChief(why) => {
                eprintln!(
                    "universal-exports: sign-in is the host's own accounts; nobody is chief: {why}; \
                     set [unex.access] chief in ai6.cfg"
                );
                sign_in_default = true;
            }
            // The library is there: what it refuses is said where the providers are built.
            FirstSignIn::Refused => sign_in_default = true,
            FirstSignIn::NoLibrary(why) => eprintln!(
                "universal-exports: no sign-in: the library of the host's own accounts \
                 ({SYSTEM_PROVIDER}) was not found beside the program or in <program>/../lib/ai6 \
                 ({why}); name [unex.plugins] paths or an authenticator"
            ),
        }
    }
    if sign_in_default {
        if let Some(notice) = &pam.notice {
            eprintln!("universal-exports: {notice}");
        }
        default_sign_in_on(&mut snapshot.settings.unex, listen, &pam);
    }
    let record = snapshot.settings.unex.clone();
    if let Some(notice) = loopback_proxies_notice(&record) {
        eprintln!("universal-exports: {notice}");
    }
    if let Some(notice) = retired_login_keys_notice(&record) {
        eprintln!("universal-exports: {notice}");
    }
    if let Some(notice) =
        unproven_address_notice(&record, settings.located.value.unex.proxy_secret.is_some())
    {
        eprintln!("universal-exports: {notice}");
    }
    record
        .limits()
        .validate()
        .map_err(|error| format!("unex.{error}"))?;
    if let Some(notice) = universal_exports::relay::frames_rows_notice(record.relay.frames_rows) {
        eprintln!("universal-exports: {notice}");
    }
    let config = GatewayConfig::new(
        public_origin,
        station_token,
        GatewayLimits::from(&record.gateway),
        record.gateway.attach_token_ttl.0,
        record.gateway.write_lease_ttl.0,
    )
    .map_err(|error| format!("gateway configuration failed: {error}"))?
    .unex_limits(record.limits())
    .login_limits(LoginLimits {
        proxy_secret: proxy_secret_of(&settings)?,
        ..login_limits(&record)?
    });
    let registry_location = settings
        .located
        .unex_registry_location()
        .map_err(|error| error.to_string())?;
    let registry = sql_options(&settings, settings.located.registry_password(), "Registry")
        .and_then(|options| {
            options
                .open_registry(&registry_location)
                .map_err(|error| error.to_string())
        })
        .map_err(|error| format!("shared access-token Registry is unavailable: {error}"))?;
    // The Registry opens with the defaults and takes the `registry` record, now and at each poll.
    snapshot.settings.registry.apply_to(registry.as_ref());
    let followed_registry = registry.clone();
    check_host_chiefs(&host_chiefs)?;
    let live = Arc::new(
        LiveAccess::new(provider.clone(), host_chiefs, record.authorizer.clone())
            .map_err(|error| format!("user access configuration failed: {error}"))?,
    );
    if user_access_configured(&record) {
        let seeded = {
            let (live, snapshot) = (live.clone(), snapshot.clone());
            let registry = registry.clone();
            tokio::task::spawn_blocking(move || live.seed(&snapshot, &registry))
                .await
                .map_err(|error| error.to_string())?
                .map_err(|error| format!("seeding the access policy failed: {error}"))?
        };
        if seeded {
            snapshot = provider
                .load_degraded("")
                .map_err(|error| format!("the configuration provider: {error}"))?;
            if sign_in_default {
                default_sign_in_on(&mut snapshot.settings.unex, listen, &pam);
            }
        }
    }
    live.apply(&snapshot);
    let mut left_out = Vec::new();
    let access = configured_access(
        &settings,
        &snapshot,
        &live,
        &provider,
        &registry,
        &mut left_out,
    )
    .map_err(|error| format!("user access configuration failed: {error}"))?;
    if access.is_some() && live.has_no_chief() {
        eprintln!(
            "universal-exports: access: no chief; nobody can change access; set [unex.access] chief in ai6.cfg"
        );
    }
    let mut sign_in = None;
    let has_keys = access
        .as_ref()
        .is_some_and(|(access, ..)| access.has_keys());
    let mut gateway = match access {
        Some((access, accounts, catalog, in_force)) => {
            sign_in = Some(in_force);
            let gateway = Gateway::with_registry(config, registry)
                .access_providers(access)
                .access_admin(live.clone())
                .own_providers(catalog);
            match accounts {
                Some(accounts) => gateway.accounts(accounts),
                None => gateway,
            }
        }
        None => Gateway::with_registry(config, registry),
    };
    if let Some(path) = std::env::var_os("AI6_EXPORTS_SECRET_REQUESTER") {
        let signer = ai6::directorates::q::sealing::Signer::from_file(std::path::Path::new(&path))
            .map_err(|error| format!("AI6_EXPORTS_SECRET_REQUESTER: {error}"))?;
        let lifetime = match std::env::var("AI6_EXPORTS_SECRET_REQUEST_LIFETIME") {
            Ok(text) => text
                .parse::<f64>()
                .ok()
                .filter(|seconds| *seconds > 0.0)
                .ok_or(
                    "AI6_EXPORTS_SECRET_REQUEST_LIFETIME is not a number of seconds above zero",
                )?,
            Err(_) => ai6::directorates::q::sealing::DEFAULT_REQUEST_LIFETIME,
        };
        gateway = gateway.secret_requester(signer, lifetime);
    }
    // The roots are a local file the operator writes, never a Registry record, so a Station that
    // writes the Registry cannot widen what the gateway seals a value to.
    let mut sealing_facts = ai6::directorates::m::policies::SealingFacts::default();
    if let Some(path) = std::env::var_os("AI6_EXPORTS_SECRET_TRUST") {
        let trust = secret_trust(&path)?
            .into_builder()
            .policy(gateway_policy.handle())
            .build();
        sealing_facts = ai6::directorates::m::policies::SealingFacts::of_trust(&trust);
        gateway = gateway.secret_trust(trust);
        for warning in gateway.secret_prompt_warnings() {
            log("universal-exports", warning);
        }
    }
    for line in unset_secret_lines(
        first_start,
        std::env::var_os("AI6_EXPORTS_SECRET_TRUST").is_some(),
        std::env::var_os("AI6_EXPORTS_SECRET_REQUESTER").is_some(),
    ) {
        eprintln!("universal-exports: {line}");
    }
    // Whether the shared Station token is still accepted, and how many proofs it remembers. The
    // choice is a local setting, never a Registry record, so a Station that writes the Registry
    // cannot widen it.
    let shared = shared_station_token()?;
    let proof_nonces = match std::env::var("AI6_EXPORTS_STATION_PROOF_NONCES") {
        Ok(text) => text
            .parse::<usize>()
            .ok()
            .filter(|count| *count > 0)
            .ok_or("AI6_EXPORTS_STATION_PROOF_NONCES is not a count above zero")?,
        Err(_) => universal_exports::DEFAULT_REPLAY_ENTRIES,
    };
    gateway = gateway.station_auth(shared, proof_nonces);
    let mut degraded = degradations(&settings, &snapshot);
    degraded.extend(left_out);
    // How this process runs, judged with its settings by the effective policy: a refusing rule
    // stops the start before anything is served.
    {
        gateway_policy.subject(gateway_subject(
            &settings,
            &snapshot,
            tls.is_some(),
            gateway.shared_station_token_accepted(),
            sealing_facts,
        ));
        let refused = gateway_policy.follow(Some(provider.as_ref()), &snapshot);
        if let Some(first) = refused.first() {
            return Err(first.clone());
        }
        gateway = gateway.policy(gateway_policy.clone());
    }
    let relay_key_path = settings
        .located
        .relay_key()
        .map_err(|error| format!("[unex] relay_key: {error}"))?;
    // The gateway owns its key files: what is open to other users is closed before they are used.
    let key_settings = gateway_key_settings(&settings)?;
    // A first start names none of its keys: only then does the gateway give the account that runs it
    // a sign-in by the Station token (`ai6ctl login --first-start`).
    gateway = gateway.first_start_sign_in(first_start_sign_in(listen, &settings, &key_settings));
    let mut key_files = universal_exports::KeyFiles::new().file(relay_key_path.clone());
    for (_, key) in key_settings.all() {
        if let Some(file) = key.file() {
            key_files = key_files.file(file);
        }
    }
    let kept = key_files.keep_private();
    if let Some(report) = kept.report() {
        log("universal-exports", report);
    }
    for notice in kept.weakenings() {
        log("universal-exports", notice);
    }
    for (path, why) in &kept.refused {
        degraded.push(ai6::Degradation::new(
            "key-file",
            path.display().to_string(),
            format!("it is open to other users and could not be made private: {why}"),
            vec!["the key staying readable by this user alone".to_owned()],
        ));
    }
    // Every key is read now, so a start that has none stops here: a key file open to other users
    // was closed above, before it is read.
    let keys = {
        let secrets = GatewaySecrets::new(&settings, &snapshot);
        hold_gateway_keys(&secrets, &settings, &key_settings, first_start)?
    };
    // Every gateway sharing the Registry holds this key; the first to start makes it.
    if let Some(directory) = relay_key_path.parent() {
        std::fs::create_dir_all(directory)
            .map_err(|error| format!("[unex] relay_key: {}: {error}", directory.display()))?;
    }
    let relay_key = universal_exports::relay::RelayKey::open_or_create(&relay_key_path)?;
    gateway = gateway.relay_key(relay_key);
    // A key that is not the one the other gateways hold is reported and the gateway keeps running,
    // relaying nothing; a Registry that cannot say yet is asked again by the relay itself.
    if let Some(relay) = gateway.relay() {
        match relay.check_key() {
            Ok(()) => {}
            Err(universal_exports::relay::RelayError::KeyMismatch(fingerprint)) => {
                let what = format!(
                    "this gateway's relay key (fingerprint {fingerprint}) is not the one the other \
                     gateways of this Registry hold"
                );
                log(
                    "universal-exports",
                    SettingsNotice::fallback(
                        NoticeKind::Other("relay_key_mismatch".to_owned()),
                        "unex.relay_key",
                    )
                    .value(&fingerprint)
                    .detail("not the key the other gateways of this Registry hold"),
                );
                degraded.push(ai6::Degradation::new(
                    "gateway-relay-key",
                    relay_key_path.display().to_string(),
                    what,
                    vec![
                        "mail and frames between this gateway and the others, which it neither \
                         sends nor takes until every gateway holds the same [unex] relay_key"
                            .to_owned(),
                    ],
                ));
            }
            Err(error) => log(
                "universal-exports",
                SettingsNotice::fallback(NoticeKind::Unavailable, "unex.relay_key")
                    .detail(format!("not checked yet: {error}")),
            ),
        }
    }
    gateway = gateway
        .roster(provider.clone())
        // This gateway loads no Source provider: the Stations publish what theirs say.
        .source_facts(universal_exports::published_source_facts(
            followed_registry.clone(),
        ))
        .degraded(degraded.clone())
        .job_poll_max_wait(snapshot.roster.assistant().gateway().max_wait.0);
    // She is always wired in, so a later change to the record can switch her on, off or to another
    // Agent; until it does, a disabled one answers as if absent.
    {
        let configured = if record.assistant {
            assistant_config(&snapshot)?
        } else {
            AssistantConfig::default()
        };
        gateway = gateway.assistant_config(configured);
        gateway.set_assistant(record.assistant, None);
        gateway = gateway
            .agent_links_with(keys.agent_link.clone())
            .map_err(|error| format!("[unex] agent_link_identity: {error}"))?;
        let pages = &settings.located.value.unex.pages;
        let pages_dir = settings
            .located
            .pages_dir()
            .map_err(|error| format!("[unex.pages] dir: {error}"))?;
        eprintln!(
            "universal-exports: pages are kept in {}",
            pages_dir.display()
        );
        let mut config = universal_exports::PagesConfig::new(pages_dir).key(keys.pages.clone());
        if let Some(origin) = &pages.origin {
            let listen = settings.located.pages_listen();
            if listen.ip() != std::net::IpAddr::V4(std::net::Ipv4Addr::LOCALHOST) {
                return Err(format!(
                    "[unex.pages] listen must be a 127.0.0.1 address behind the reverse proxy, not \
                     {listen}"
                ));
            }
            config = config.origin(origin.clone(), listen);
        }
        gateway = gateway
            .pages(config)
            .map_err(|error| format!("pages: {error}"))?;
        if let Some(origin) = &pages.origin {
            let listen = settings.located.pages_listen();
            let own = gateway.clone();
            eprintln!("universal-exports: pages are served at {origin} (listening on {listen})");
            tokio::spawn(async move {
                if let Err(error) = own.serve_pages(listen, shutdown_signal()).await {
                    eprintln!("universal-exports: the pages listener failed: {error}");
                }
            });
        }
    }
    let liaison_settings = &settings.located.value.unex.liaison;
    if liaison_settings.listen.is_some() || !liaison_settings.peer.is_empty() {
        gateway = gateway.liaison_config(
            universal_exports::liaison::LiaisonConfig::from_settings(liaison_settings)
                .map_err(|error| error.to_string())?,
        );
    }
    // Held until the gateway stops; dropping it closes the link listener.
    let _liaison = match liaison_settings.listen {
        Some(listen) => Some(start_liaison(
            &gateway,
            listen,
            tls.clone(),
            keys.liaison
                .clone()
                .ok_or("[unex.liaison] identity: no key was held")?,
            liaison_settings.peer.len(),
        )?),
        None => None,
    };
    let browser = &settings.located.value.unex;
    gateway = gateway
        .browser_links_with(keys.browser_link.clone(), browser.webtransport)
        .map_err(|error| format!("[unex] browser_link_identity: {error}"))?;
    // Replicas behind one origin share this key: a Station pins what the gateway it enrolled at
    // answers with, and another replica must answer with the same.
    match gateway.record_link_key() {
        Ok(others) if !others.is_empty() => {
            let reason = format!(
                "this gateway's link key differs from the one recorded by {}: a Station that                  enrolled at one gateway would be answered with a key it has not pinned by the                  other; every gateway behind one origin holds the same [unex] browser_link_identity",
                others.join(", ")
            );
            log(
                "universal-exports",
                SettingsNotice::fallback(
                    NoticeKind::Other("gateway_link_key_differs".to_owned()),
                    "the gateway link key",
                )
                .detail(reason.clone()),
            );
            degraded.push(ai6::Degradation::new(
                "gateway-link-key",
                "the gateway link key",
                reason,
                vec!["Station links dialled at another gateway behind the same origin".to_owned()],
            ));
            gateway = gateway.degraded(degraded.clone());
        }
        Ok(_) => {}
        Err(error) => log(
            "universal-exports",
            SettingsNotice::fallback(NoticeKind::Unavailable, "the gateway link key")
                .detail(format!("could not be recorded in the Registry: {error}")),
        ),
    }
    let _browser_webtransport = if browser.webtransport {
        let tls = tls.clone().ok_or("[unex] webtransport needs [unex.tls]")?;
        let listener = gateway
            .start_browser_webtransport(browser.webtransport_listen.unwrap_or(listen), tls)
            .map_err(|error| {
                format!(
                    "browser WebTransport on {} ([unex] webtransport_listen): {error}",
                    browser.webtransport_listen.unwrap_or(listen)
                )
            })?;
        eprintln!(
            "universal-exports: browser WebTransport listens on {}",
            listener.local_addr()
        );
        Some(listener)
    } else {
        None
    };
    let _station_webtransport = match browser.link.webtransport {
        Some(address) => {
            let tls = tls
                .clone()
                .ok_or("[unex.link] webtransport needs [unex.tls]")?;
            let listener = gateway
                .start_station_webtransport(address, tls)
                .map_err(|error| {
                    format!(
                        "Station link WebTransport on {address} ([unex.link] webtransport): {error}"
                    )
                })?;
            eprintln!(
                "universal-exports: Station links over WebTransport listen on {}",
                listener.local_addr()
            );
            Some(listener)
        }
        None => None,
    };
    let poll = settings.located.value.provider.poll();
    if !poll.is_zero() {
        tokio::spawn(follow_policy(
            provider,
            live,
            sign_in,
            has_keys,
            Applied {
                proxy_secret: proxy_secret_of(&settings)?,
                registry: followed_registry,
                gateway: gateway.config().clone(),
                server: gateway.clone(),
            },
            snapshot.clone(),
            poll,
        ));
    }
    // Any replica finishes the retirements that writes of pools began, at its own interval: the provider poll may be off.
    {
        let sweeping = gateway.clone();
        let every = record.moved_credentials.sweep_every.0;
        tokio::spawn(async move {
            loop {
                tokio::time::sleep(every).await;
                match sweeping.sweep_moved_credentials().await {
                    Ok(report) => {
                        if !report.retired.is_empty()
                            || !report.removed.is_empty()
                            || !report.orphans.is_empty()
                            || !report.waiting.is_empty()
                        {
                            eprintln!(
                                "universal-exports: moved credentials: retired {:?}, removed {:?}, left without a pool {:?}, waiting {:?}",
                                report.retired, report.removed, report.orphans, report.waiting
                            );
                        }
                    }
                    Err(error) => {
                        eprintln!(
                            "universal-exports: the sweep of moved credentials failed: {error}"
                        );
                    }
                }
            }
        });
    }
    match tls {
        Some(config) => {
            let listener = tokio::net::TcpListener::bind(listen)
                .await
                .map_err(|error| {
                    let error = ai6::station::second_install::listen_error(
                        error,
                        listen,
                        "[unex] listen, or --listen",
                    );
                    format!("gateway listener failed: {error}")
                })?;
            eprintln!("universal-exports: serving TLS of its own on {listen}");
            gateway.serve_tls(listener, config, shutdown_signal()).await
        }
        None => {
            gateway
                .serve_loopback(listen.port(), shutdown_signal())
                .await
        }
    }
    .map_err(|error| format!("gateway listener failed: {error}"))
}

/// Keeps which bootstrap file the gateway's state folder is for, and tells a second install that
/// shares it. It is never refused.
fn claim_state_dir(settings: &Settings) -> Result<(), String> {
    let state_dir = settings
        .located
        .unex_state_dir()
        .map_err(|error| error.to_string())?;
    match ai6::station::second_install::claim_state_dir(
        ai6::station::second_install::Program::Gateway,
        &state_dir,
        settings.located.path.as_deref(),
        settings.located.unex_registry_location().ok().as_deref(),
    ) {
        Ok(Some(said)) => eprintln!("universal-exports: warning: {said}"),
        Ok(None) => {}
        Err(error) => eprintln!(
            "universal-exports: warning: {}: which bootstrap file the state folder is for could \
             not be kept: {error}",
            state_dir.display()
        ),
    }
    Ok(())
}

/// What the start says of the two settings that let a person be asked for a secret, when they are
/// not set. A first start, which sets neither, says it once and plainly, with what to do when
/// secrets are wanted; any other start, which chose its settings, is told each one it left out.
fn unset_secret_lines(first_start: bool, trust_set: bool, requester_set: bool) -> Vec<String> {
    if first_start && !trust_set && !requester_set {
        return vec![
            "secrets are not set up on this first start, so a request for a secret value is \
             refused. Nothing is wrong: to be asked for secrets, set AI6_EXPORTS_SECRET_TRUST to a \
             trust file (`ai6 secret-trust pin`) and AI6_EXPORTS_SECRET_REQUESTER to a certified \
             key: https://boriken-dev.github.io/ai6/certificate-trust/#step-4"
                .to_owned(),
        ];
    }
    let mut lines = Vec::new();
    if !trust_set {
        lines.push(
            "secret requests are refused: set AI6_EXPORTS_SECRET_TRUST to a trust file \
             (`ai6 secret-trust pin`) naming the root that certifies M and the Stations: \
             https://boriken-dev.github.io/ai6/certificate-trust/#step-4"
                .to_owned(),
        );
    }
    if !requester_set {
        lines.push(
            "secret requests are left unsigned: set AI6_EXPORTS_SECRET_REQUESTER to a certified \
             key, or a Station that pins a root refuses them: \
             https://boriken-dev.github.io/ai6/certificate-trust/#step-4"
                .to_owned(),
        );
    }
    lines
}

/// Whether this start is one `ai6ctl login --first-start` may sign in to: on loopback, with none of
/// `[unex]`'s token, keys, public origin and proxy secret named. Everything it holds it made itself,
/// and nobody has set it up to be reached from elsewhere, through a reverse proxy included.
fn first_start_sign_in(
    listen: std::net::SocketAddr,
    settings: &Settings,
    keys: &GatewayKeySettings,
) -> bool {
    let unex = &settings.located.value.unex;
    on_loopback(listen)
        && unex.station_token.is_none()
        && unex.factor_key.is_none()
        && unex.relay_key.is_none()
        && unex.public_origin.is_none()
        && unex.proxy_secret.is_none()
        && keys.all().iter().all(|(_, key)| !key.named)
}

/// The keys the gateway keeps, as `ai6.cfg` names them or as earlier releases kept them in files.
struct GatewayKeySettings {
    agent_link: ai6::bootstrap::GatewayKey,
    browser_link: ai6::bootstrap::GatewayKey,
    liaison: ai6::bootstrap::GatewayKey,
    pages: ai6::bootstrap::GatewayKey,
}

impl GatewayKeySettings {
    /// Each key with the setting that names it.
    fn all(&self) -> [(&'static str, &ai6::bootstrap::GatewayKey); 4] {
        [
            ("[unex] agent_link_identity", &self.agent_link),
            ("[unex] browser_link_identity", &self.browser_link),
            ("[unex.liaison] identity", &self.liaison),
            ("[unex] pages_key", &self.pages),
        ]
    }
}

fn gateway_key_settings(settings: &Settings) -> Result<GatewayKeySettings, String> {
    let located = &settings.located;
    Ok(GatewayKeySettings {
        agent_link: located
            .agent_link_identity()
            .map_err(|error| format!("[unex] agent_link_identity: {error}"))?,
        browser_link: located
            .browser_link_identity()
            .map_err(|error| format!("[unex] browser_link_identity: {error}"))?,
        liaison: located
            .liaison_identity()
            .map_err(|error| format!("[unex.liaison] identity: {error}"))?,
        pages: located
            .pages_key()
            .map_err(|error| format!("[unex] pages_key: {error}"))?,
    })
}

/// The keys the gateway holds once it has started.
struct GatewayKeys {
    agent_link: cabuya::auth::Identity,
    browser_link: cabuya::auth::Identity,
    /// Held only when Liaison listens.
    liaison: Option<cabuya::auth::Identity>,
    pages: universal_exports::PagesKey,
}

/// `universal-exports config make-keys`: makes each named key its provider does not hold yet, as
/// [`hold_gateway_keys`] reads them (Liaison's only when it listens), and says what it did.
fn make_keys(cli: &Cli) -> Result<ExitCode, String> {
    use universal_exports::gateway_keys::{link_key, pages_key};
    let settings = settings(cli)?;
    let provider = open_provider(&settings)?;
    let snapshot = provider
        .load_degraded("")
        .map_err(|error| format!("the configuration provider: {error}"))?;
    let secrets = GatewaySecrets::new(&settings, &snapshot);
    let keys = gateway_key_settings(&settings)?;
    let listening = settings.located.value.unex.liaison.listen.is_some();
    let mut failed = false;
    for (setting, key) in keys.all() {
        if setting == "[unex.liaison] identity" && !listening {
            continue;
        }
        let made = if setting == "[unex] pages_key" {
            pages_key(&secrets, setting, key, true).map(|held| held.made)
        } else {
            link_key(&secrets, setting, key, cabuya::auth::Method::DEFAULT, true)
                .map(|held| held.made)
        };
        let at = key.reference.describe();
        match made {
            Ok(true) => println!("made {setting} in {at}"),
            Ok(false) => println!("held {setting} in {at}"),
            Err(error) => {
                failed = true;
                println!("error {error}");
            }
        }
    }
    Ok(if failed {
        ExitCode::FAILURE
    } else {
        ExitCode::SUCCESS
    })
}

/// Reads each key, or stops: a key the gateway does not find is not made at start, whether
/// `ai6.cfg` names it (`config make-keys` makes that) or not. A loopback first start, which has no
/// `[unex] station_token` either, passes `make` and has each made, owner-only.
fn hold_gateway_keys(
    secrets: &dyn universal_exports::gateway_keys::KeySecrets,
    settings: &Settings,
    keys: &GatewayKeySettings,
    make: bool,
) -> Result<GatewayKeys, String> {
    use cabuya::auth::Method;
    use universal_exports::gateway_keys::{link_key, pages_key};
    // A first start keeps each key at the place it would be read from, so the next start finds it.
    // A key file already there stays as nobody named it, so it is read in the form it has: the
    // pages key may be 32 raw bytes, which are no text.
    let kept = |key: &ai6::bootstrap::GatewayKey| {
        if make && !key.file().is_some_and(|file| file.is_file()) {
            ai6::bootstrap::GatewayKey::named(key.reference.clone())
        } else {
            key.clone()
        }
    };
    let hold_link = |setting: &str, key: &ai6::bootstrap::GatewayKey| {
        Ok::<_, String>(link_key(secrets, setting, &kept(key), Method::DEFAULT, make)?.key)
    };
    let agent_link = hold_link("[unex] agent_link_identity", &keys.agent_link)?;
    let browser_link = hold_link("[unex] browser_link_identity", &keys.browser_link)?;
    let liaison = match settings.located.value.unex.liaison.listen {
        Some(_) => Some(hold_link("[unex.liaison] identity", &keys.liaison)?),
        None => None,
    };
    let pages = pages_key(secrets, "[unex] pages_key", &kept(&keys.pages), make)?.key;
    Ok(GatewayKeys {
        agent_link,
        browser_link,
        liaison,
        pages,
    })
}

/// The secrets the gateway's keys are held in: the `file` and `env` providers it reads before
/// anything loads, and any other provider a library gives it, scanned the first time one is named.
struct GatewaySecrets<'a> {
    settings: &'a Settings,
    snapshot: &'a ai6::ConfigSnapshot,
    plugins: std::cell::OnceCell<Arc<ai6::station::plugins::Plugins>>,
}

impl<'a> GatewaySecrets<'a> {
    fn new(settings: &'a Settings, snapshot: &'a ai6::ConfigSnapshot) -> Self {
        Self {
            settings,
            snapshot,
            plugins: std::cell::OnceCell::new(),
        }
    }

    /// The provider `source` names, built from the libraries the gateway loads.
    fn keeper(
        &self,
        source: &ai6::directorates::q::secret_kind::SecretSource,
    ) -> Result<ai6::SecretKeeper, String> {
        let plugins = self.plugins.get_or_init(|| {
            Arc::new(
                plugin_policy(self.settings, self.snapshot)
                    .scan(&self.settings.located.value.unex.plugins.scan_paths()),
            )
        });
        let built = plugins
            .secret_provider(&source.provider, None)
            .map_err(|_| format!("secret provider {:?} could not be built", source.provider))?;
        let keeper = ai6::SecretKeeper::new(built)?;
        keeper.check_fields(&source.fields)?;
        Ok(keeper)
    }
}

/// The provider a reference names when it is not one every program has.
fn loaded_source(
    reference: &ai6::bootstrap::SecretRef,
) -> Option<&ai6::directorates::q::secret_kind::SecretSource> {
    match reference {
        ai6::bootstrap::SecretRef::Provider(source)
            if !ai6::directorates::q::secret_kind::BUILT_IN.contains(&source.provider.as_str()) =>
        {
            Some(source)
        }
        _ => None,
    }
}

impl universal_exports::gateway_keys::KeySecrets for GatewaySecrets<'_> {
    fn read(
        &self,
        reference: &ai6::bootstrap::SecretRef,
    ) -> Result<Option<ai6::directorates::m::provider_secrets::Zeroizing<String>>, String> {
        let Some(source) = loaded_source(reference) else {
            return universal_exports::gateway_keys::BuiltInSecrets.read(reference);
        };
        let keeper = self.keeper(source)?;
        match keeper.read(&source.key, &source.fields) {
            Ok(read) => Ok(Some(
                ai6::directorates::m::provider_secrets::Zeroizing::new(read.value.expose().clone()),
            )),
            Err(error) if error.status == ai6::guatiao::Status::GUATIAO_ERR_NOT_FOUND => Ok(None),
            Err(_) => Err(format!(
                "{} could not be read; the provider's reason is withheld",
                reference.describe()
            )),
        }
    }

    fn store_new(&self, reference: &ai6::bootstrap::SecretRef, text: &str) -> Result<bool, String> {
        let Some(source) = loaded_source(reference) else {
            return universal_exports::gateway_keys::BuiltInSecrets.store_new(reference, text);
        };
        let keeper = self.keeper(source)?;
        match keeper.store(&source.key, &source.fields, text, None) {
            Ok(_) => Ok(true),
            Err(ai6::directorates::q::secret_kind::SecretStoreError::Conflict) => Ok(false),
            Err(ai6::directorates::q::secret_kind::SecretStoreError::NotOffered) => Err(format!(
                "{} cannot be written: its provider does not store secrets, so the key must be \
                 stored there by hand",
                reference.describe()
            )),
            Err(_) => Err(format!(
                "{} could not be written; the provider's reason is withheld",
                reference.describe()
            )),
        }
    }
}

/// `[unex.liaison]`: serves A2A to the paired peers on links at `listen`, over TLS when the
/// gateway has its own, and carries Cables sent to them, proving itself with `identity`.
fn start_liaison(
    gateway: &universal_exports::Gateway,
    listen: std::net::SocketAddr,
    tls: Option<Arc<rustls::ServerConfig>>,
    identity: cabuya::auth::Identity,
    peers: usize,
) -> Result<universal_exports::liaison::LinkListener, String> {
    let liaison = gateway.liaison().ok_or("[unex.liaison] is not set up")?;

    let listener =
        universal_exports::liaison::LinkListener::start_with(&liaison, listen, tls, identity)
            .map_err(|error| format!("[unex.liaison] listen {listen}: {error}"))?;
    eprintln!(
        "universal-exports: Liaison serves A2A links on {} as {} to {peers} paired peer(s)",
        listener.local_addr(),
        listener.peer_id()
    );
    Ok(listener)
}

/// `[unex.tls]`: the TLS configuration of a gateway that serves TLS itself; `None` without one.
fn own_tls(settings: &Settings) -> Result<Option<std::sync::Arc<rustls::ServerConfig>>, String> {
    let tls = &settings.located.value.unex.tls;
    let (certificate, key) = match (&tls.certificate, &tls.key) {
        (None, None) => return Ok(None),
        (Some(certificate), Some(key)) => (certificate, key),
        _ => return Err("[unex.tls] needs both certificate and key".to_owned()),
    };
    let read = |path: &std::path::Path| {
        std::fs::read(path).map_err(|error| format!("[unex.tls] {}: {error}", path.display()))
    };
    universal_exports::tls_server_config(&read(certificate)?, &read(key)?)
        .map(|config| Some(std::sync::Arc::new(config)))
        .map_err(|error| format!("[unex.tls]: {error}"))
}

/// Moneypenny's settings from `snapshot`: the `unex` record's Agent and route text size, the
/// roster's `[assistant]` limits and views, and the `cables` record's message limits.
fn assistant_config(snapshot: &ai6::ConfigSnapshot) -> Result<AssistantConfig, String> {
    let record = &snapshot.settings.unex;
    let assistant_record = snapshot.roster.assistant();
    let (body_bytes, _, default_ttl) = snapshot.settings.cables.message_limits();
    let mut assistant = AssistantConfig::new(record.assistant_agent.clone())
        .map_err(|error| format!("the assistant Agent is not valid: {error}"))?
        .view_limits(view_limits(assistant_record.views())?)
        .limits(assistant_record.limits().clone())
        .and_then(|assistant| assistant.gateway_limits(assistant_record.gateway().clone()))
        .and_then(|assistant| assistant.own_agent_limits(assistant_record.own_agent().clone()))
        .and_then(|assistant| assistant.external_limits(assistant_record.external().clone()))
        .map_err(|error| format!("assistant: {error}"))?
        .cable_limits(body_bytes, default_ttl)
        .timeline_limits(record.timeline.clone());
    if let Some(bytes) = record.route_text_bytes {
        assistant = assistant.route_text_bytes(usize::try_from(bytes).unwrap_or(usize::MAX));
    }
    Ok(assistant)
}

/// What a followed record is applied to: the Registry and the gateway's limits.
struct Applied {
    /// `[unex] proxy_secret`, when one is configured: kept in the login limits a change of the record applies.
    proxy_secret: Option<universal_exports::ProxySecret>,
    registry: Arc<dyn ai6::RegistryBackend>,
    gateway: Arc<universal_exports::GatewayConfig>,
    server: Gateway,
}

/// Reads the provider every `every` and applies a changed `access` or `operation_access`
/// record and the `unex` record's `sign_in_policy`, and gives `registry` the limits of a changed
/// `registry` record, and the `unex` limits read per request; a changed record of a family only a restart applies (the rest of `unex`,
/// `plugin`) is logged as needing one. A configuration the provider refuses keeps the policy in
/// force, and the access admin shows why.
async fn follow_policy(
    provider: Arc<dyn ConfigProvider>,
    live: Arc<LiveAccess>,
    sign_in: Option<Arc<LiveSignIn>>,
    has_keys: bool,
    applied: Applied,
    started: ai6::ConfigSnapshot,
    every: Duration,
) {
    let mut since = started.revision;
    let mut limits = started.settings.registry.clone();
    let mut unex_limits = started.settings.unex.limits();
    let mut gateway_applied = gateway_live(&started.settings.unex, &applied.proxy_secret).ok();
    let mut assistant_applied = (
        started.settings.unex.assistant,
        started
            .settings
            .unex
            .assistant
            .then(|| assistant_config(&started).ok())
            .flatten(),
    );
    let started = Arc::new(started);
    let mut refused = None;
    let mut refused_policy: Option<String> = None;
    let mut restart: Vec<ai6::ConfigRecord> = Vec::new();
    loop {
        tokio::time::sleep(every).await;
        let (provider, live, base) = (provider.clone(), live.clone(), started.clone());
        let outcome = {
            let live = live.clone();
            let sign_in = sign_in.clone();
            let policy = applied.server.policies().clone();
            let proxy_secret = applied.proxy_secret.clone();
            tokio::task::spawn_blocking(move || {
                let snapshot = match provider.changes_since("", since) {
                    Ok(Some(snapshot)) => snapshot,
                    Ok(None) => {
                        // A changed system file is judged like a revision.
                        let refused = policy.recheck(provider.as_ref());
                        return if refused.is_empty() {
                            Ok(None)
                        } else {
                            Err(refused.join("; "))
                        };
                    }
                    Err(error) => return Err(error.to_string()),
                };
                // The policy judges the revision first: one it refuses is not applied.
                let refused = policy.follow(Some(provider.as_ref()), &snapshot);
                if !refused.is_empty() {
                    return Err(refused.join("; "));
                }
                // The sign-in policy is applied live; the rest of the record waits for a restart.
                let mut unex = base.settings.unex.to_running(&snapshot.settings.unex);
                unex.sign_in_policy = snapshot.settings.unex.sign_in_policy.clone();
                let changed: Vec<ai6::ConfigRecord> = base
                    .changed_families(&snapshot)
                    .into_iter()
                    .filter(|record| match record {
                        ai6::ConfigRecord::Unex => unex != snapshot.settings.unex,
                        ai6::ConfigRecord::Plugin => true,
                        _ => false,
                    })
                    .collect();
                live.apply(&snapshot);
                // Read again under the lock a route's change holds, not taken from this snapshot,
                // which a change since may have outdated.
                let policy = match &sign_in {
                    Some(sign_in) => sign_in
                        .refresh()
                        .map(|applied| (applied, sign_in.offers_nothing())),
                    None => Ok((false, false)),
                };
                let live_gateway = gateway_live(&snapshot.settings.unex, &proxy_secret);
                let assistant = (
                    snapshot.settings.unex.assistant,
                    if snapshot.settings.unex.assistant {
                        assistant_config(&snapshot).map(Some)
                    } else {
                        Ok(None)
                    },
                );
                Ok(Some((
                    snapshot.revision,
                    changed,
                    snapshot.settings.registry,
                    base.settings
                        .unex
                        .to_running(&snapshot.settings.unex)
                        .limits(),
                    assistant,
                    live_gateway,
                    policy,
                )))
            })
            .await
        };
        match outcome {
            Ok(Ok(Some((revision, changed, record, running, assistant, live_gateway, policy)))) => {
                since = revision;
                refused = None;
                match policy {
                    Ok((true, nothing)) => {
                        eprintln!("universal-exports: sign-in policy applied");
                        if nothing {
                            eprintln!("{}", nothing_offered(has_keys));
                        }
                        refused_policy = None;
                    }
                    Ok((false, _)) => refused_policy = None,
                    Err(reason) => {
                        if refused_policy.as_ref() != Some(&reason) {
                            eprintln!(
                                "universal-exports: sign-in policy does not stand, so no sign-in \
                                 is offered until it does: {reason}"
                            );
                            refused_policy = Some(reason);
                        }
                    }
                }
                match assistant {
                    (enabled, Ok(config)) => {
                        let next = (enabled, config.or_else(|| assistant_applied.1.clone()));
                        if next != assistant_applied {
                            applied.server.set_assistant(next.0, next.1.clone());
                            eprintln!("universal-exports: assistant settings applied");
                            assistant_applied = next;
                        }
                    }
                    (_, Err(reason)) => eprintln!(
                        "universal-exports: assistant settings refused, keeping the ones it runs: {reason}"
                    ),
                }
                match live_gateway {
                    Ok(next) => {
                        if gateway_applied.as_ref() != Some(&next) {
                            let refused = applied
                                .gateway
                                .set_lifetimes(next.lifetimes.0, next.lifetimes.1)
                                .and_then(|()| {
                                    applied
                                        .gateway
                                        .set_secret_limits(next.secrets.0, next.secrets.1)
                                })
                                .err();
                            match refused {
                                None => {
                                    applied.server.set_login_limits(&next.login);
                                    eprintln!("universal-exports: gateway settings applied");
                                    gateway_applied = Some(next);
                                }
                                Some(error) => eprintln!(
                                    "universal-exports: gateway settings refused, keeping the ones it runs: {error}"
                                ),
                            }
                        }
                    }
                    Err(reason) => eprintln!(
                        "universal-exports: gateway settings refused, keeping the ones it runs: {reason}"
                    ),
                }
                // A relay table that cannot work is refused, and the one the gateway runs by stays.
                let running = match running.relay.validate() {
                    Ok(()) => running,
                    Err(reason) => {
                        eprintln!(
                            "universal-exports: relay settings refused, keeping the ones it runs: unex.{reason}"
                        );
                        let mut kept = running;
                        kept.relay = unex_limits.relay.clone();
                        kept
                    }
                };
                if running != unex_limits {
                    applied.gateway.set_unex_limits(running.clone());
                    eprintln!("universal-exports: limits applied");
                    unex_limits = running;
                }
                if record != limits {
                    record.apply_to(applied.registry.as_ref());
                    eprintln!("universal-exports: Registry limits applied");
                    limits = record;
                }
                eprintln!(
                    "universal-exports: configuration revision {} applied",
                    revision.get()
                );
                for record in &changed {
                    if !restart.contains(record) {
                        eprintln!(
                            "universal-exports: {record} changed; restart universal-exports to \
                             apply it"
                        );
                    }
                }
                restart = changed;
            }
            Ok(Ok(None)) => {}
            Ok(Err(error)) => {
                if refused.as_ref() != Some(&error) {
                    eprintln!(
                        "universal-exports: configuration refused, keeping the one it runs: {error}"
                    );
                    live.mark_invalid(&error);
                    refused = Some(error);
                }
            }
            Err(error) => eprintln!("universal-exports: configuration poll failed: {error}"),
        }
    }
}

/// Moneypenny's view bounds from `[assistant.views]`, each absent one at its default.
fn view_limits(record: &ai6::AssistantViewLimits) -> Result<ViewLimits, String> {
    let mut limits = ViewLimits::default();
    for (key, value, limit) in [
        ("blocks", record.blocks, &mut limits.blocks),
        ("view_bytes", record.view_bytes, &mut limits.view_bytes),
        ("text_bytes", record.text_bytes, &mut limits.text_bytes),
        ("short_bytes", record.short_bytes, &mut limits.short_bytes),
        ("columns", record.columns, &mut limits.columns),
        ("rows", record.rows, &mut limits.rows),
        ("items", record.items, &mut limits.items),
        ("series", record.series, &mut limits.series),
        ("points", record.points, &mut limits.points),
        ("pie_slices", record.pie_slices, &mut limits.pie_slices),
        ("diff_bytes", record.diff_bytes, &mut limits.diff_bytes),
        ("fields", record.fields, &mut limits.fields),
        (
            "schedule_rows",
            record.schedule_rows,
            &mut limits.schedule_rows,
        ),
        ("graph_nodes", record.graph_nodes, &mut limits.graph_nodes),
        ("graph_edges", record.graph_edges, &mut limits.graph_edges),
        ("svg_bytes", record.svg_bytes, &mut limits.svg_bytes),
        (
            "svg_elements",
            record.svg_elements,
            &mut limits.svg_elements,
        ),
        ("svg_depth", record.svg_depth, &mut limits.svg_depth),
        (
            "navigate_label_bytes",
            record.navigate_label_bytes,
            &mut limits.navigate_label_bytes,
        ),
        (
            "svg_id_bytes",
            record.svg_id_bytes,
            &mut limits.svg_id_bytes,
        ),
        ("components", record.components, &mut limits.components),
        ("messages", record.messages, &mut limits.messages),
        ("depth", record.depth, &mut limits.depth),
        ("layouts", record.layouts, &mut limits.layouts),
        (
            "identifier_bytes",
            record.identifier_bytes,
            &mut limits.identifier_bytes,
        ),
    ] {
        if let Some(value) = value {
            *limit = usize::try_from(value)
                .ok()
                .filter(|value| *value >= 1)
                .ok_or_else(|| format!("assistant.views.{key} must be at least 1"))?;
        }
    }
    Ok(limits)
}

/// What the gateway holds per use from `record`: the login counts, the token and lease lifetimes
/// and the Station token and origin bounds.
#[derive(Clone, PartialEq)]
struct GatewayLive {
    login: LoginLimits,
    lifetimes: (Duration, Duration),
    secrets: (usize, ai6::Limit),
}

fn gateway_live(
    record: &UnexRecord,
    proxy_secret: &Option<universal_exports::ProxySecret>,
) -> Result<GatewayLive, String> {
    Ok(GatewayLive {
        login: LoginLimits {
            proxy_secret: proxy_secret.clone(),
            ..login_limits(record)?
        },
        lifetimes: (
            record.gateway.attach_token_ttl.0,
            record.gateway.write_lease_ttl.0,
        ),
        secrets: (
            usize::try_from(record.gateway.station_token_min_bytes).unwrap_or(usize::MAX),
            record.gateway.origin_bytes,
        ),
    })
}

/// What to tell the operator when `client_address_header` is set, no `proxy_secret` is, and the
/// proxies trusted include loopback (the default): every process of this host is then believed
/// about a client's address, a Station's Run on the same host among them.
fn unproven_address_notice(record: &UnexRecord, secret_configured: bool) -> Option<String> {
    if secret_configured || record.client_address_header.is_none() {
        return None;
    }
    let proxies = universal_exports::TrustedProxies::new(&record.trusted_proxies).ok()?;
    let on_loopback = ["127.0.0.1", "::1"].iter().any(|address| {
        address
            .parse()
            .is_ok_and(|address| proxies.contains(address))
    });
    on_loopback.then(|| {
        "unex.client_address_header is believed from loopback with no [unex] proxy_secret: every \
         process on this host, a Run of a Station that runs here among them, can post to the \
         gateway's port with an address of its choosing, so the per-address sign-in limits do not \
         hold it and a sign-in rule that names networks is met by naming one. Set [unex] \
         proxy_secret and have the proxy send it in X-AI6-Proxy-Secret on every request: the \
         header is then believed only with it"
            .to_owned()
    })
}

/// What to tell the operator when `client_address_header` is set with no `trusted_proxies`: the
/// header is then believed from loopback connections only.
fn loopback_proxies_notice(record: &UnexRecord) -> Option<String> {
    (record.client_address_header.is_some() && record.trusted_proxies.is_empty()).then(|| {
        "unex.client_address_header is set and unex.trusted_proxies is not: the header is believed \
         only from connections on loopback (127.0.0.0/8, ::1); name the proxies' addresses or \
         networks in unex.trusted_proxies if the proxy connects from elsewhere"
            .to_owned()
    })
}

fn login_limits(record: &UnexRecord) -> Result<LoginLimits, String> {
    // The tries one address may make are the one count the record keeps as a flat key.
    let per_address = match record.login_tries_per_address {
        Some(0) => return Err("unex.login_tries_per_address must be at least 1".to_owned()),
        other => other,
    };
    let address_header = record
        .client_address_header
        .as_deref()
        .map(|header| {
            axum::http::HeaderName::from_bytes(header.as_bytes()).map_err(|_| {
                "unex.client_address_header is not a valid HTTP header name".to_owned()
            })
        })
        .transpose()?;
    let trusted_proxies = universal_exports::TrustedProxies::new(&record.trusted_proxies)
        .map_err(|error| format!("unex.trusted_proxies: {error}"))?;
    Ok(LoginLimits {
        address_header,
        trusted_proxies,
        ..LoginLimits::from_table(&record.login, per_address)
    })
}

/// What to tell the operator about the keys of the sign-in counts that no longer mean anything and
/// are still in the record: they are read and ignored, so that the gateway starts.
fn retired_login_keys_notice(record: &UnexRecord) -> Option<String> {
    universal_exports::retired_login_keys_notice(&record.login, record.login_tries_per_name)
}

/// The provider library policy, chosen as a Station chooses its own: the provider's `plugin`
/// records under `[unex.plugins] profile`.
fn plugin_policy(
    settings: &Settings,
    snapshot: &ai6::ConfigSnapshot,
) -> ai6::station::plugins::PluginPolicy {
    let mut policy = ai6::station::plugins::PluginPolicy::builder(snapshot.settings.pins.clone())
        .pin_origins(snapshot.settings.pin_origins.clone());
    if let Ok(state_dir) = settings.located.unex_state_dir() {
        policy = policy.work_dir(state_dir.join("plugins"));
    }
    match settings.located.value.unex.plugins.profile {
        Some(profile) => policy.profile(profile),
        None => policy,
    }
    .build()
}

/// How the loaded Directory and Authorizer keep their answers; a lifetime past the default is
/// reported, since it widens the window in which a revocation is not yet seen.
fn access_cache(record: &UnexRecord) -> Result<CacheOptions, String> {
    let seconds = |value: Option<f64>, key: &str| {
        value
            .map(|seconds| {
                Duration::try_from_secs_f64(seconds)
                    .map_err(|_| format!("unex.{key}: seconds must be finite and not negative"))
            })
            .transpose()
    };
    let mut cache = CacheOptions::default();
    if let Some(ttl) = seconds(record.access_cache_ttl, "access_cache_ttl")? {
        cache = cache.ttl(ttl);
    }
    if let Some(ttl) = seconds(
        record.access_cache_negative_ttl,
        "access_cache_negative_ttl",
    )? {
        cache = cache.negative_ttl(ttl);
    }
    if let Some(entries) = record.access_cache_entries {
        cache = cache.max_entries(entries);
    }
    let default = CacheOptions::default();
    for (key, value, default) in [
        ("unex.access_cache_ttl", cache.ttl, default.ttl),
        (
            "unex.access_cache_negative_ttl",
            cache.negative_ttl,
            default.negative_ttl,
        ),
    ] {
        if value > default {
            log(
                "universal-exports",
                SettingsNotice::non_default(
                    key,
                    format_args!("{value:?}"),
                    format_args!("{default:?}"),
                ),
            );
        }
    }
    Ok(cache)
}

/// Whether the `unex` record asks for user sign-in and access.
fn user_access_configured(record: &UnexRecord) -> bool {
    !record.authenticators.is_empty()
        || record.proxy_user_header.is_some()
        || record.directory.is_some()
        || record.authorizer.is_some()
}

/// The user access providers and the accounts provider, when there is one.
type Configured = (
    AccessProviders,
    Option<Arc<dyn ai6::Accounts>>,
    Vec<ai6::providers::ProviderEntry>,
    Arc<LiveSignIn>,
);

/// Builds a sign-in policy provider from the plugins the gateway loaded, its configuration
/// checked against the provider's own schema.
struct PluginPolicies {
    plugins: Arc<ai6::station::plugins::Plugins>,
    depth: ai6::Limit,
}

impl SignInLoader for PluginPolicies {
    fn load(
        &self,
        provider: &str,
        config: Option<&ai6::ProviderConfig>,
    ) -> Result<Arc<dyn ai6::directorates::m::access::SignInPolicy>, String> {
        let value = config
            .map(|object| {
                within_depth(object.value(), 0, self.depth).map(|()| object.value().clone())
            })
            .transpose()?;
        if let Some(value) = &value {
            self.plugins.check_settings(provider, value)?;
        }
        self.plugins
            .sign_in_policy(provider, value.as_ref())
            .map(Arc::from)
            .map_err(|error| error.to_string())
    }
}

/// The user access providers `snapshot` configures, with the accounts provider when there is
/// one; `None` without user access.
fn configured_access(
    settings: &Settings,
    snapshot: &ai6::ConfigSnapshot,
    live: &Arc<LiveAccess>,
    store: &Arc<dyn ConfigProvider>,
    registry: &Arc<dyn ai6::RegistryBackend>,
    left_out: &mut Vec<ai6::Degradation>,
) -> Result<Option<Configured>, String> {
    let record = &snapshot.settings.unex;
    let needs_directory = user_access_configured(record) || snapshot.settings.access.is_some();
    if !needs_directory {
        return Ok(None);
    }
    let directory_id = record
        .directory
        .as_deref()
        .ok_or("unex.directory is required when user access is configured")?;
    if snapshot.settings.access.is_some() && record.authorizer.is_some() {
        return Err("configure either the access record or unex.authorizer".to_owned());
    }
    let plugins = Arc::new(
        plugin_policy(settings, snapshot).scan(&settings.located.value.unex.plugins.scan_paths()),
    );
    ai6::station::plugins::log_scan(plugins.scan_summary());
    let config = |provider: &str, value: &Option<ai6::ProviderConfig>| {
        provider_config(
            &plugins,
            &snapshot.settings.loadouts,
            record,
            provider,
            value,
        )
    };
    let directory_config = config(directory_id, &record.directory_config)?;
    let authorizer_config = config(
        record.authorizer.as_deref().unwrap_or_default(),
        &record.authorizer_config,
    )?;
    let sealer = Arc::new(factor_sealer(settings)?);
    let SignIn {
        people,
        keys,
        accounts: first_accounts,
        second,
        negotiator,
    } = sign_in_providers(&plugins, record, &config, registry, &sealer, left_out)?;
    let passkeys = passkey_provider(settings, record, registry, &sealer)?;
    let cache = access_cache(record)?;
    let built = plugins.cached_directory(directory_id, directory_config.as_ref(), cache);
    let directory: Arc<dyn Directory> = match or_left_out("unex.directory", built, left_out)? {
        Some(directory) => directory,
        None => Arc::new(NoDirectory),
    };
    // A certificate's claims are tied to an account through the Registry's pins, never cached.
    let directory: Arc<dyn Directory> = Arc::new(
        ai6::directorates::m::access::CertificateDirectory::new(directory, registry.clone()),
    );
    let authorizer: Arc<dyn Authorizer> = match &record.authorizer {
        Some(provider) => Arc::new(EitherAuthorizer {
            live: live.clone(),
            plugin: plugins
                .cached_authorizer(provider, authorizer_config.as_ref(), cache)
                .map_err(|error| error.to_string())?,
        }),
        None => live.clone(),
    };
    let accounts: Option<Arc<dyn ai6::Accounts>> = match record.accounts.as_deref() {
        Some(id) => {
            let wanted = config(id, &record.accounts_config)?;
            Some(
                plugins
                    .accounts(id, wanted.as_ref())
                    .map(Arc::from)
                    .map_err(|error| error.to_string())?,
            )
        }
        None => first_accounts,
    };
    let header = |header: &str| {
        axum::http::HeaderName::from_bytes(header.as_bytes())
            .map_err(|_| "unex.proxy_user_header is not a valid HTTP header name".to_owned())
    };
    let mut people = people.into_iter();
    let access = match (people.next(), record.proxy_user_header.as_deref()) {
        (Some((id, first)), Some(name)) => AccessProviders::new(first, directory, authorizer)
            .named(id)
            .proxy_identity(header(name)?, record.proxy_lookup_by.clone())
            .proxy_secret(proxy_secret(settings)?, proxy_secret_min(settings))?,
        (Some((id, first)), None) => AccessProviders::new(first, directory, authorizer).named(id),
        (None, Some(name)) => AccessProviders::from_reverse_proxy(
            directory,
            authorizer,
            header(name)?,
            record.proxy_lookup_by.clone(),
        )
        .proxy_secret(proxy_secret(settings)?, proxy_secret_min(settings))?,
        (None, None)
            if keys.is_some()
                || passkeys.is_some()
                || negotiator.is_some()
                || !left_out.is_empty() =>
        {
            AccessProviders::keys_only(directory, authorizer)
        }
        (None, None) => {
            return Err("configure unex.authenticators or unex.proxy_user_header".to_owned());
        }
    };
    let access = people.fold(access, |access, (id, authenticator)| {
        access.authenticator(authenticator).named(id)
    });
    let access = access.factor_sealer(sealer);
    let access = second.into_iter().fold(access, |access, (id, totp)| {
        access.second_factor(id, totp.clone(), Some(totp))
    });
    let access = match keys {
        Some(keys) => access.keys(keys),
        None => access,
    };
    let access = match passkeys {
        Some(passkeys) => access.passkeys(universal_exports::PASSKEY_PROVIDER, passkeys),
        None => access,
    };
    let access = match negotiator {
        Some(tickets) => access.negotiator(tickets.id, tickets.negotiator, tickets.binding),
        None => access,
    };
    let access = match record.page_authenticator.as_deref() {
        Some(id) => {
            let page_config = config(id, &record.page_authenticator_config)?;
            let built = plugins.authenticator(id, page_config.as_ref());
            match or_left_out("unex.page_authenticator", built, left_out)
                .map_err(|error| format!("unex.page_authenticator: {error}"))?
            {
                Some(page_authenticator) => access
                    .page_authenticator(Arc::from(page_authenticator))
                    .page_authenticator_id(id),
                None => access,
            }
        }
        None => access,
    };
    let sign_in = Arc::new(
        LiveSignIn::new(
            store.clone(),
            Arc::new(PluginPolicies {
                plugins: plugins.clone(),
                depth: record.provider_config_depth,
            }),
        )
        .providers(access.provider_ids()),
    );
    // Checked now, as the authenticators are: a policy that does not build stops the start.
    sign_in
        .apply(record.sign_in_policy.as_ref())
        .map_err(|reason| {
            let provider = record
                .sign_in_policy
                .as_ref()
                .map_or("", |policy| policy.provider.as_str());
            format!("unex.sign_in_policy ({provider}): {reason}")
        })?;
    if sign_in.offers_nothing() {
        eprintln!("{}", nothing_offered(access.has_keys()));
    }
    if let Some(note) = record.enrols_nobody() {
        eprintln!("unex.sign_in_policy: {note}");
    }
    let access = access.sign_in(sign_in.clone());
    Ok(Some((access, accounts, plugins.catalog(), sign_in)))
}

/// What the `unex` record's sign-in providers come to.
struct SignIn {
    /// Those asked a name and a password, in order.
    people: Vec<(String, Arc<dyn Authenticator>)>,
    /// The one that answers bearer keys.
    keys: Option<KeyProvider>,
    /// The accounts provider of the first that offers accounts.
    accounts: Option<Arc<dyn ai6::Accounts>>,
    /// Those that check a one-time code.
    second: Vec<(String, Arc<coqui_access_totp::TotpAccounts>)>,
    /// The one that judges Kerberos tickets.
    negotiator: Option<TicketProvider>,
}

/// The provider that judges Kerberos tickets, by the ID it is listed under.
struct TicketProvider {
    id: String,
    negotiator: Arc<dyn Negotiator>,
    /// The channel binding of the certificate clients see, which it is told with each ticket.
    binding: Option<ChannelBinding>,
}

/// The channel binding of the certificate `path` names, for a provider configured by `config`.
/// `None` without a certificate, which only a provider told to ask for no binding can work with.
///
/// # Errors
///
/// The setting that is missing, or what is wrong with the file.
fn negotiate_binding(
    path: Option<&str>,
    config: Option<&Value>,
) -> Result<Option<ChannelBinding>, String> {
    let Some(path) = path else {
        let asks_none = config
            .and_then(ai6::guatiao::TryAsRef::<ai6::guatiao::Map>::try_as_ref)
            .and_then(|config| config.get("channel_binding"))
            .and_then(ai6::guatiao::TryAsRef::<str>::try_as_ref)
            == Some("off");
        return if asks_none {
            Ok(None)
        } else {
            Err(
                "[unex.negotiate] binding_certificate names no certificate: name the one clients \
                 see, or set the provider's channel_binding to \"off\""
                    .to_owned(),
            )
        };
    };
    ChannelBinding::of_certificate(path)
        .map(Some)
        .map_err(|error| format!("[unex.negotiate] binding_certificate {path}: {error}"))
}

/// Reads a provider's configuration from the record as a value.
type ConfigReader<'a> =
    dyn Fn(&str, &Option<ai6::ProviderConfig>) -> Result<Option<Value>, String> + 'a;

/// What `built` holds, or none when the provider refuses a value the record at `place` holds: that
/// way in stays closed, the reason is journaled and added to `left_out`, and the gateway serves
/// without it, so a record written before a provider refused the value is still one a person can
/// open Outer Office to change.
///
/// # Errors
///
/// Every other failure: a provider that is not loaded, or that could not do its work.
fn or_left_out<T>(
    place: &str,
    built: Result<T, ai6::station::plugins::PluginBuildError>,
    left_out: &mut Vec<ai6::Degradation>,
) -> Result<Option<T>, String> {
    match built {
        Ok(built) => Ok(Some(built)),
        Err(ai6::station::plugins::PluginBuildError::InvalidConfiguration { provider, reason }) => {
            eprintln!("universal-exports: {place} ({provider}) is left out: {reason}");
            left_out.push(ai6::Degradation::new(
                "access-provider",
                format!("{place} ({provider})"),
                format!("left out, its provider refuses what the record holds: {reason}"),
                vec![format!("signing in through {provider}")],
            ));
            Ok(None)
        }
        Err(error) => Err(error.to_string()),
    }
}

/// The directory in place of one that is left out: it knows nobody, so nothing that needs a person
/// is admitted until the record or the host is put right.
struct NoDirectory;

impl Directory for NoDirectory {
    fn lookup(
        &self,
        _: ai6::Lookup,
    ) -> Result<Option<ai6::Person>, ai6::guatiao::library::ProviderError> {
        Ok(None)
    }
}

/// Builds each of `record.authenticators`, its configuration checked against the provider's own
/// schema. One whose provider refuses a value of it is left out ([`or_left_out`]). A provider that takes keys is the key provider, and answers only bearer keys; one
/// that takes tickets answers only `POST /v1/auth/negotiate`; the rest answer a name and a password.
fn sign_in_providers(
    plugins: &ai6::station::plugins::Plugins,
    record: &UnexRecord,
    config: &ConfigReader<'_>,
    registry: &Arc<dyn ai6::RegistryBackend>,
    sealer: &Arc<universal_exports::FactorSealer>,
    left_out: &mut Vec<ai6::Degradation>,
) -> Result<SignIn, String> {
    let offered = plugins.account_managers();
    let mut second = Vec::new();
    let mut people: Vec<(String, Arc<dyn Authenticator>)> = Vec::new();
    let mut keys: Option<KeyProvider> = None;
    let mut accounts: Option<Arc<dyn ai6::Accounts>> = None;
    let mut negotiator = None;
    for (index, entry) in record.authenticators.iter().enumerate() {
        let id = entry.provider.as_str();
        let at = |reason: String| format!("unex.authenticators[{index}] ({id}): {reason}");
        if id == universal_exports::TOTP_PROVIDER {
            // Kept in the Registry so every gateway sharing it sees the same factors; never
            // asked for a first factor.
            let totp = universal_exports::totp_provider(registry, entry.config.as_ref(), sealer)
                .map_err(at)?;
            second.push((id.to_owned(), totp));
            continue;
        }
        let value = config(id, &entry.config).map_err(at)?;
        if let Some(value) = &value {
            plugins.check_settings(id, value).map_err(at)?;
        }
        let built = plugins.authenticator(id, value.as_ref());
        let place = format!("unex.authenticators[{index}]");
        let Some(authenticator) = or_left_out(&place, built, left_out).map_err(at)? else {
            continue;
        };
        let authenticator: Arc<dyn Authenticator> = Arc::from(authenticator);
        let takes = authenticator
            .describe()
            .ok()
            .and_then(|description| description.takes);
        if takes.as_deref() == Some(ai6::directorates::m::access::takes::NEGOTIATE) {
            if negotiator.is_some() {
                return Err(at("only one Negotiate provider may be listed".to_owned()));
            }
            let certificate = record.negotiate.binding_certificate.as_deref();
            let built = match negotiate_binding(certificate, value.as_ref()) {
                Ok(binding) => plugins
                    .negotiator(id, value.as_ref())
                    .map(|negotiator| (Arc::<dyn Negotiator>::from(negotiator), binding)),
                Err(reason) => Err(
                    ai6::station::plugins::PluginBuildError::InvalidConfiguration {
                        provider: id.to_owned(),
                        reason,
                    },
                ),
            };
            negotiator =
                or_left_out(&place, built, left_out)
                    .map_err(at)?
                    .map(|(negotiator, binding)| TicketProvider {
                        id: id.to_owned(),
                        negotiator,
                        binding,
                    });
            continue;
        }
        let kept = if offered.iter().any(|info| info.id == id) {
            Some(
                plugins
                    .accounts(id, value.as_ref())
                    .map(Arc::<dyn ai6::Accounts>::from)
                    .map_err(|error| at(error.to_string()))?,
            )
        } else {
            None
        };
        if takes.as_deref() == Some(ai6::directorates::m::access::takes::KEY) {
            if keys.is_some() {
                return Err(at("only one key provider may be listed".to_owned()));
            }
            let directory: Arc<dyn Directory> = plugins
                .directory(id, value.as_ref())
                .map(Arc::from)
                .map_err(|error| at(error.to_string()))?;
            let kept = kept.ok_or_else(|| at("a key provider must offer accounts".to_owned()))?;
            accounts = accounts.or_else(|| Some(kept.clone()));
            keys = Some(
                KeyProvider::new(authenticator, directory, kept)
                    .lifetime(record.key_ttl)
                    .use_precision(record.access_cache_ttl),
            );
        } else {
            accounts = accounts.or(kept);
            people.push((id.to_owned(), authenticator));
        }
    }
    Ok(SignIn {
        people,
        keys,
        accounts,
        second,
        negotiator,
    })
}

/// The passkey provider `[unex.passkey]` configures, over the Registry's tables; none unless it is
/// enabled. Passkeys are sealed with `[unex] factor_key`, so none without a usable one.
fn passkey_provider(
    settings: &Settings,
    record: &UnexRecord,
    registry: &Arc<dyn ai6::RegistryBackend>,
    sealer: &Arc<universal_exports::FactorSealer>,
) -> Result<Option<Arc<coqui_access_passkey::Passkeys>>, String> {
    if !record.passkey.enabled {
        return Ok(None);
    }
    if let Some(why) = sealer.refusal() {
        return Err(format!(
            "unex.passkey is enabled and passkeys cannot be kept: {why}"
        ));
    }
    let origin = settings
        .located
        .value
        .unex
        .public_origin
        .as_deref()
        .ok_or("[unex] public_origin is required for unex.passkey")?;
    universal_exports::passkey_provider(registry, &record.passkey, origin, sealer)
        .map(Some)
        .map_err(|reason| format!("unex.passkey: {reason}"))
}

/// The key `[unex] factor_key` names, which seals one-time code secrets; none seals nothing, and
/// no factor can then be set up or checked.
fn factor_sealer(settings: &Settings) -> Result<universal_exports::FactorSealer, String> {
    let key = settings
        .located
        .value
        .unex
        .factor_key
        .as_ref()
        .map(|secret| {
            secret
                .read()
                .map_err(|error| format!("[unex] factor_key: {error}"))
        })
        .transpose()?;
    let floor = usize::try_from(settings.located.factor_key_min_bytes()).unwrap_or(usize::MAX);
    let sealer = universal_exports::FactorSealer::new(key.as_ref().map(|key| key.as_str()), floor)
        .map_err(|error| format!("[unex] factor_key: {error}"))?;
    if let Some(why) = sealer.refusal()
        && key.is_some()
    {
        eprintln!("universal-exports: one-time codes cannot be set up: {why}");
    }
    Ok(sealer)
}

/// `[unex] proxy_secret_min_bytes`: the fewest bytes the proxy secret may hold.
fn proxy_secret_min(settings: &Settings) -> usize {
    usize::try_from(settings.located.proxy_secret_min_bytes()).unwrap_or(usize::MAX)
}

/// `[unex] proxy_secret` when one is configured, as the login counts hold it: with it, the client
/// address a proxy names is believed only from a request that carries it.
fn proxy_secret_of(settings: &Settings) -> Result<Option<universal_exports::ProxySecret>, String> {
    if settings.located.value.unex.proxy_secret.is_none() {
        return Ok(None);
    }
    let secret = proxy_secret(settings)?;
    let least = proxy_secret_min(settings);
    if secret.len() < least {
        return Err(format!(
            "[unex] proxy_secret: the proxy secret must be at least {least} characters"
        ));
    }
    Ok(Some(universal_exports::ProxySecret::new(secret)))
}

/// `[unex] proxy_secret`, which the reverse proxy sends in `X-AI6-Proxy-Secret`.
fn proxy_secret(settings: &Settings) -> Result<String, String> {
    let secret = settings
        .located
        .value
        .unex
        .proxy_secret
        .as_ref()
        .ok_or_else(|| {
            "a reverse-proxy identity needs [unex] proxy_secret, the secret the reverse proxy \
         sends in X-AI6-Proxy-Secret, so a client reaching the gateway's port directly cannot \
         assert an identity"
                .to_owned()
        })?;
    secret
        .read()
        .map(|value| value.as_str().to_owned())
        .map_err(|error| format!("[unex] proxy_secret: {error}"))
}

/// A provider's configuration from the record as a value, each credential field that holds a
/// secret reference replaced by what the reference reads. The literal exists in memory only,
/// wiped as the value is built. A field is a credential when the provider's schema marks it
/// sensitive or the record's `secret_fields` names it.
fn provider_config(
    plugins: &ai6::station::plugins::Plugins,
    catalog: &ai6::LoadoutCatalog,
    record: &UnexRecord,
    provider: &str,
    value: &Option<ai6::ProviderConfig>,
) -> Result<Option<Value>, String> {
    value
        .as_ref()
        .map(|settings| {
            let mut built = settings.value().clone();
            if let Some(map) = ai6::guatiao::TryAsMut::<ai6::guatiao::Map>::try_as_mut(&mut built) {
                ai6::directorates::m::provider_secrets::SecretBearing {
                    schemas: plugins.config_schema(provider).as_slice(),
                    listed: &record.secret_fields,
                    own: &[],
                }
                .resolve(map, &|reference| {
                    read_reference(plugins, catalog, reference)
                })?;
            }
            within_depth(&built, 0, record.provider_config_depth)?;
            Ok(built)
        })
        .transpose()
}

/// What a secret reference reads. The gateway holds no Station's sealing key, so a `registry`
/// secret is refused; the reason it cannot be read is the gateway's own text, never a provider's.
fn read_reference(
    plugins: &ai6::station::plugins::Plugins,
    catalog: &ai6::LoadoutCatalog,
    reference: &ai6::bootstrap::SecretRef,
) -> Result<ai6::directorates::m::provider_secrets::Zeroizing<String>, String> {
    let source = match reference {
        ai6::bootstrap::SecretRef::Provider(source) => source.clone(),
        ai6::bootstrap::SecretRef::Named(name) => catalog.secret(name).source().clone(),
        _ => return Err("this kind of secret reference is not one the gateway reads".to_owned()),
    };
    if source.provider == ai6::directorates::q::secret_kind::REGISTRY_PROVIDER {
        return Err(
            "a secret kept in the Registry is sealed to Stations, and the gateway is none; name \
             a file, an environment variable or a loaded provider"
                .to_owned(),
        );
    }
    let built = plugins
        .secret_provider(&source.provider, None)
        .map_err(|_| format!("secret provider {:?} could not be built", source.provider))?;
    let keeper = ai6::SecretKeeper::new(built)?;
    keeper.check_fields(&source.fields)?;
    keeper
        .read(&source.key, &source.fields)
        .map(|read| {
            ai6::directorates::m::provider_secrets::Zeroizing::new(read.value.expose().clone())
        })
        .map_err(|_| {
            format!(
                "it could not be read from {:?}; the provider's reason is withheld",
                source.provider
            )
        })
}

/// Whether `value` nests no deeper than `most` values; the error names the bound.
fn within_depth(value: &Value, depth: usize, most: ai6::Limit) -> Result<(), String> {
    if !most.allows(depth) {
        return Err(format!(
            "provider configuration exceeds {most} nested values"
        ));
    }
    if let Some(items) = ai6::guatiao::TryAsRef::<ai6::guatiao::List>::try_as_ref(value) {
        for item in items.iter() {
            within_depth(item, depth + 1, most)?;
        }
    } else if let Some(entries) = ai6::guatiao::TryAsRef::<ai6::guatiao::Map>::try_as_ref(value) {
        for entry in entries.iter() {
            within_depth(entry.value(), depth + 1, most)?;
        }
    }
    Ok(())
}

/// Resolves at Ctrl-C, or on unix at SIGTERM, which a service manager stops the gateway with.
async fn shutdown_signal() {
    #[cfg(unix)]
    {
        use tokio::signal::unix::{SignalKind, signal};
        match signal(SignalKind::terminate()) {
            Ok(mut terminate) => {
                tokio::select! {
                    interrupted = tokio::signal::ctrl_c() => {
                        if let Err(error) = interrupted {
                            eprintln!(
                                "universal-exports: could not install the Ctrl-C handler: {error}"
                            );
                            terminate.recv().await;
                        }
                    }
                    _ = terminate.recv() => {}
                }
                return;
            }
            Err(error) => {
                eprintln!("universal-exports: could not install the SIGTERM handler: {error}");
            }
        }
    }
    if let Err(error) = tokio::signal::ctrl_c().await {
        eprintln!("universal-exports: could not install the Ctrl-C handler: {error}");
    }
}

/// Refuses a `[unex.access] chief` entry that is not a named person, account or group.
fn check_host_chiefs(chiefs: &[String]) -> Result<(), String> {
    for subject in chiefs {
        if !matches!(
            subject.parse::<ai6::Subject>(),
            Ok(ai6::Subject::Account(_) | ai6::Subject::Person(_) | ai6::Subject::Group(_))
        ) {
            return Err(format!(
                "[unex.access] chief: {subject:?} must be a named person, account or group: account:<name>, person:<id> or group:<name>"
            ));
        }
    }
    Ok(())
}

/// Whether `listen` is a loopback address: where a gateway with none of its keys may make them
/// for itself, since only this host reaches it.
fn on_loopback(listen: std::net::SocketAddr) -> bool {
    listen.ip().is_loopback()
}

/// The public origin: `[unex] public_origin`, else on loopback `http://<listen>` (`https` when
/// the gateway has TLS of its own). Beyond loopback it is required.
fn gateway_origin(
    settings: &Settings,
    listen: std::net::SocketAddr,
    own_tls: bool,
) -> Result<String, String> {
    match &settings.located.value.unex.public_origin {
        Some(origin) => Ok(origin.clone()),
        None if on_loopback(listen) => {
            let origin = ai6::bootstrap::local_token::loopback_origin(listen);
            Ok(if own_tls {
                origin.replacen("http://", "https://", 1)
            } else {
                origin
            })
        }
        None => Err("[unex] public_origin is required (ai6.cfg or --public-origin)".to_owned()),
    }
}

/// The Stations' token: `[unex] station_token`, else on loopback the one kept in the state
/// directory, made there (owner-only) when `make` and there is none. `None` only when `make` is
/// false and none is kept yet. Beyond loopback it is required.
fn gateway_station_token(
    settings: &Settings,
    listen: std::net::SocketAddr,
    make: bool,
) -> Result<Option<String>, String> {
    if let Some(token) = &settings.located.value.unex.station_token {
        let token = token
            .read()
            .map_err(|error| format!("[unex] station_token: {error}"))?;
        return Ok(Some(token.as_str().to_owned()));
    }
    if !on_loopback(listen) {
        return Err("[unex] station_token is required in ai6.cfg".to_owned());
    }
    let state_dir = settings
        .located
        .unex_state_dir()
        .map_err(|error| error.to_string())?;
    if make {
        ai6::bootstrap::local_token::open_or_create_station_token(&state_dir)
            .map(|token| Some(token.as_str().to_owned()))
    } else {
        ai6::bootstrap::local_token::read_station_token(&state_dir)
            .map(|token| token.map(|token| token.as_str().to_owned()))
    }
}

/// The provider that signs people in when none is configured: the host's own accounts.
const SYSTEM_PROVIDER: &str = "coqui_access_system";

/// Makes the host's own accounts the sign-in on a loopback gateway whose `unex` record names no
/// way in. Answers whether it did; a record that names any is left as it is.
fn default_sign_in(record: &mut UnexRecord, listen: std::net::SocketAddr) -> bool {
    if !on_loopback(listen) || user_access_configured(record) {
        return false;
    }
    record.authenticators = vec![ai6::SignInProvider::new(SYSTEM_PROVIDER)];
    record.directory = Some(SYSTEM_PROVIDER.to_owned());
    true
}

/// The PAM service the host's own accounts are checked under: the provider's default.
const PAM_SERVICE: &str = "coqui-access";

/// The directories PAM reads a service's file from.
#[cfg(unix)]
const PAM_DIRECTORIES: [&str; 3] = ["/etc/pam.d", "/usr/lib/pam.d", "/usr/etc/pam.d"];

/// The PAM services a host has that check a password as its login does, tried in this order when
/// it has no file for [`PAM_SERVICE`]: the gateway then checks under the first of them instead of
/// `other`, which refuses everyone on most hosts. Both only name an `auth` and an `account` stack
/// of the host's own.
#[cfg(unix)]
const PAM_FALLBACK_SERVICES: [&str; 2] = ["login", "system-auth"];

/// The first of `fallbacks` that has a file in one of `directories`, when none has one for
/// `service`. `None` when `service` has its file, or no fallback has.
#[cfg_attr(
    not(unix),
    allow(dead_code, reason = "only a Unix host checks through PAM")
)]
fn pam_fallback<'a>(
    service: &str,
    fallbacks: &[&'a str],
    directories: &[std::path::PathBuf],
) -> Option<&'a str> {
    let has = |name: &str| {
        directories
            .iter()
            .any(|directory| directory.join(name).is_file())
    };
    if has(service) {
        return None;
    }
    fallbacks.iter().copied().find(|name| has(name))
}

/// What a start says, before anybody signs in, when `directories` hold no file for `service`
/// and no service of the host can stand in for it: the host's accounts then sign nobody in.
/// `None` when the service has a file in one of them. The notice is one command for the host's
/// administrator.
#[cfg_attr(
    not(unix),
    allow(dead_code, reason = "only a Unix host checks through PAM")
)]
fn pam_service_notice(service: &str, directories: &[std::path::PathBuf]) -> Option<String> {
    if directories
        .iter()
        .any(|directory| directory.join(service).is_file())
    {
        return None;
    }
    let looked: Vec<String> = directories
        .iter()
        .map(|directory| directory.display().to_string())
        .collect();
    let first = directories.first()?;
    let base = if directories
        .iter()
        .any(|directory| directory.join("common-auth").is_file())
    {
        "common-auth"
    } else {
        "system-auth"
    };
    let (auth, account) = if base == "common-auth" {
        ("@include common-auth", "@include common-account")
    } else {
        ("auth include system-auth", "account include system-auth")
    };
    Some(format!(
        "the host has no PAM service `{service}` (looked in {}), so its own accounts can sign \
         nobody in. As root, run: printf '{auth}\\n{account}\\n' > {}/{service}",
        looked.join(", "),
        first.display()
    ))
}

/// What a gateway does about its PAM service on this host: the service it checks under when it
/// is not the default (a service of the host's that stands in for it), and what it tells the
/// person, if anything.
#[derive(Debug, Default, PartialEq, Eq)]
struct HostPam {
    service: Option<String>,
    notice: Option<String>,
}

/// [`HostPam`] for `directories`.
#[cfg_attr(
    not(unix),
    allow(dead_code, reason = "only a Unix host checks through PAM")
)]
fn pam_for(fallbacks: &[&str], directories: &[std::path::PathBuf]) -> HostPam {
    match pam_fallback(PAM_SERVICE, fallbacks, directories) {
        Some(name) => HostPam {
            service: Some(name.to_owned()),
            notice: Some(format!(
                "the host has no PAM service `{PAM_SERVICE}`, so passwords are checked under the \
                 host's `{name}`, by its rules: an account that may log in at the host may sign in \
                 here, and may do what the access rules give it; make `{PAM_SERVICE}` in {} for a \
                 service of its own",
                directories
                    .first()
                    .map_or_else(String::new, |first| first.display().to_string())
            )),
        },
        None => HostPam {
            service: None,
            notice: pam_service_notice(PAM_SERVICE, directories),
        },
    }
}

/// [`pam_for`] this host: only a Unix host checks passwords through PAM.
fn host_pam() -> HostPam {
    #[cfg(unix)]
    {
        let directories: Vec<std::path::PathBuf> = PAM_DIRECTORIES
            .iter()
            .map(std::path::PathBuf::from)
            .collect();
        pam_for(&PAM_FALLBACK_SERVICES, &directories)
    }
    #[cfg(not(unix))]
    {
        let _ = PAM_SERVICE;
        HostPam::default()
    }
}

/// [`default_sign_in`] with the PAM service `pam` chose.
fn default_sign_in_on(record: &mut UnexRecord, listen: std::net::SocketAddr, pam: &HostPam) {
    if default_sign_in(record, listen)
        && let Some(service) = &pam.service
    {
        use_pam_service(record, service);
    }
}

/// The settings of the host's accounts that name `service`.
fn pam_settings(service: &str) -> Value {
    let mut settings = ai6::guatiao::Map::new();
    settings.set("pam_service", service.to_owned());
    settings.into()
}

/// Has the host's accounts check passwords and accounts under `service`, the one setting of that
/// provider the gateway chooses for itself.
fn use_pam_service(record: &mut UnexRecord, service: &str) {
    let Ok(config) = ai6::ProviderConfig::from_value(&pam_settings(service)) else {
        return;
    };
    if record.directory.as_deref() == Some(SYSTEM_PROVIDER) && record.directory_config.is_none() {
        record.directory_config = Some(config.clone());
    }
    for provider in &mut record.authenticators {
        if provider.provider == SYSTEM_PROVIDER && provider.config.is_none() {
            provider.config = Some(config.clone());
        }
    }
}
/// The name of the account this process runs as, as the other `ai6` commands take it.
fn os_account() -> Option<String> {
    std::env::var("USER")
        .or_else(|_| std::env::var("USERNAME"))
        .ok()
        .filter(|name| !name.is_empty())
}

/// `person:<id>` for the account `name` in `directory`: the subject the directory knows it by.
fn account_subject(directory: &dyn Directory, name: &str) -> Result<Option<String>, String> {
    directory
        .lookup(ai6::Lookup {
            by: "name".to_owned(),
            value: name.to_owned(),
            ..Default::default()
        })
        .map(|found| found.map(|person| format!("person:{}", person.id)))
        .map_err(|error| error.to_string())
}

/// What a loopback first start does with the host's own accounts.
enum FirstSignIn {
    /// The account that runs the gateway is chief.
    Chief(String),
    /// Sign-in is the host's accounts, and nobody is chief: no account name, or the directory
    /// does not know it.
    NoChief(String),
    /// The host's accounts refuse to be built on this host, as with no PAM service to check
    /// them by: nobody is looked up.
    Refused,
    /// The library of the host's accounts was not found: no sign-in.
    NoLibrary(String),
}

/// Loads the provider libraries and finds the subject of the OS account running the gateway.
fn first_sign_in(
    settings: &Settings,
    snapshot: &ai6::ConfigSnapshot,
    pam: &HostPam,
) -> FirstSignIn {
    let plugins =
        plugin_policy(settings, snapshot).scan(&settings.located.value.unex.plugins.scan_paths());
    let config = pam.service.as_deref().map(pam_settings);
    let directory = match plugins.directory(SYSTEM_PROVIDER, config.as_ref()) {
        Ok(directory) => directory,
        Err(ai6::station::plugins::PluginBuildError::InvalidConfiguration { .. }) => {
            return FirstSignIn::Refused;
        }
        Err(error) => return FirstSignIn::NoLibrary(error.to_string()),
    };
    let Some(name) = os_account() else {
        return FirstSignIn::NoChief("no USER or USERNAME names the account running it".to_owned());
    };
    match account_subject(directory.as_ref(), &name) {
        Ok(Some(subject)) => FirstSignIn::Chief(subject),
        Ok(None) => FirstSignIn::NoChief(format!("the host's accounts do not admit {name}")),
        Err(error) => FirstSignIn::NoChief(error),
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_host_chief_must_be_named_and_any_signed_in_is_refused_with_the_field() {
        let error = super::check_host_chiefs(&["any:signed-in".to_owned()]).unwrap_err();
        assert!(error.contains("[unex.access] chief"), "{error}");
        assert!(error.contains("named person"), "{error}");
        assert!(super::check_host_chiefs(&["person:ada".to_owned()]).is_ok());
    }

    use super::*;
    use clap::CommandFactory;
    use std::collections::BTreeMap;

    #[test]
    fn a_first_start_says_once_that_secrets_are_not_set_up_and_a_chosen_setup_is_told_each_gap() {
        let first = unset_secret_lines(true, false, false);
        assert_eq!(first.len(), 1, "{first:?}");
        assert!(first[0].contains("secrets are not set up on this first start"));
        assert!(first[0].contains("AI6_EXPORTS_SECRET_TRUST"));
        assert!(first[0].contains("AI6_EXPORTS_SECRET_REQUESTER"));

        // A deployment that chose its settings is told each one it left out, as before.
        let configured = unset_secret_lines(false, false, false);
        assert_eq!(configured.len(), 2, "{configured:?}");
        assert!(
            configured[0].starts_with("secret requests are refused: set AI6_EXPORTS_SECRET_TRUST")
        );
        assert!(
            configured[1]
                .starts_with("secret requests are left unsigned: set AI6_EXPORTS_SECRET_REQUESTER")
        );
        // A first start that set one of them chose a setup too.
        assert_eq!(unset_secret_lines(true, true, false).len(), 1);
        assert!(
            unset_secret_lines(true, true, false)[0]
                .starts_with("secret requests are left unsigned")
        );
        assert!(unset_secret_lines(false, true, true).is_empty());
        for line in first.iter().chain(&configured) {
            assert!(line.ends_with("certificate-trust/#step-4"), "{line}");
        }
    }

    #[test]
    fn only_a_first_start_on_loopback_with_no_key_named_gives_the_first_start_sign_in() {
        let keys = |named: bool| {
            let key = |name: &str| {
                if named {
                    ai6::bootstrap::GatewayKey::named(ai6::bootstrap::SecretRef::file(name))
                } else {
                    ai6::bootstrap::GatewayKey::unnamed_file(name)
                }
            };
            GatewayKeySettings {
                agent_link: key("a"),
                browser_link: key("b"),
                liaison: key("c"),
                pages: key("d"),
            }
        };
        let settings = || Settings {
            located: ai6::bootstrap::Located::default(),
        };
        let loopback: std::net::SocketAddr = "127.0.0.1:0".parse().unwrap();
        let beyond: std::net::SocketAddr = "0.0.0.0:0".parse().unwrap();
        assert!(first_start_sign_in(loopback, &settings(), &keys(false)));
        assert!(
            !first_start_sign_in(beyond, &settings(), &keys(false)),
            "a gateway that listens beyond loopback"
        );
        assert!(
            !first_start_sign_in(loopback, &settings(), &keys(true)),
            "a gateway whose keys the configuration names"
        );
        let mut with_token = settings();
        with_token.located.value.unex.station_token =
            Some(ai6::bootstrap::SecretRef::file("token"));
        assert!(
            !first_start_sign_in(loopback, &with_token, &keys(false)),
            "a gateway with a Station token of its own"
        );
        // A deployment behind a reverse proxy listens on loopback too: one name alone tells it.
        let mut proxied = settings();
        proxied.located.value.unex.public_origin = Some("https://ai6.example".to_owned());
        assert!(
            !first_start_sign_in(loopback, &proxied, &keys(false)),
            "a gateway reached through a proxy"
        );
    }

    #[test]
    fn a_first_start_uses_a_pages_key_kept_as_32_raw_bytes_as_it_is() {
        let dir = tempfile::tempdir().unwrap();
        let key = |name: &str| ai6::bootstrap::GatewayKey::unnamed_file(dir.path().join(name));
        let keys = GatewayKeySettings {
            agent_link: key("agent-link"),
            browser_link: key("browser-link"),
            liaison: key("liaison"),
            pages: key(".key"),
        };
        // Bytes that are no UTF-8, as a random key's are.
        let raw = [0xC3u8; 32];
        std::fs::write(dir.path().join(".key"), raw).unwrap();
        let settings = Settings {
            located: ai6::bootstrap::Located::default(),
        };
        let start = || {
            hold_gateway_keys(
                &universal_exports::gateway_keys::BuiltInSecrets,
                &settings,
                &keys,
                true,
            )
            .unwrap_or_else(|error| panic!("{error}"))
        };
        let first = start();
        assert_eq!(
            first.pages,
            universal_exports::PagesKey::from_bytes(&raw).unwrap()
        );
        assert_eq!(std::fs::read(dir.path().join(".key")).unwrap(), raw);
        // A key that was not there is still made, and the next start reads it.
        assert!(dir.path().join("agent-link").is_file());
        assert_eq!(start().agent_link.peer_id(), first.agent_link.peer_id());
    }

    #[test]
    fn a_host_with_no_pam_file_for_the_service_is_told_so_and_what_to_do() {
        let pam = tempfile::tempdir().unwrap();
        let directories = vec![pam.path().to_path_buf()];
        let notice = pam_service_notice("coqui-access", &directories).expect("no file, a notice");
        assert!(notice.contains("coqui-access"), "{notice}");
        assert!(notice.contains("nobody"), "{notice}");
        assert!(notice.contains("system-auth"), "what to do: {notice}");
        std::fs::write(
            pam.path().join("coqui-access"),
            "auth include system-auth\n",
        )
        .unwrap();
        assert_eq!(pam_service_notice("coqui-access", &directories), None);
    }

    #[test]
    fn a_host_with_no_file_for_the_service_checks_under_one_of_its_own_and_says_so() {
        let pam = tempfile::tempdir().unwrap();
        let directories = vec![pam.path().to_path_buf()];
        let fallbacks = ["login", "system-auth"];
        // Nothing to stand in: one command for the administrator, exact.
        let bare = pam_for(&fallbacks, &directories);
        assert_eq!(bare.service, None);
        let notice = bare.notice.expect("a notice");
        assert!(
            notice.contains(&format!(
                "As root, run: printf 'auth include system-auth\\naccount include system-auth\\n' > {}/coqui-access",
                pam.path().display()
            )),
            "{notice}"
        );
        // A host with a login service of its own is checked under it.
        std::fs::write(pam.path().join("login"), "auth include system-auth\n").unwrap();
        let stood_in = pam_for(&fallbacks, &directories);
        assert_eq!(stood_in.service.as_deref(), Some("login"));
        assert!(stood_in.notice.unwrap().contains("`login`"));
        let mut record = UnexRecord::default();
        assert!(default_sign_in(&mut record, loopback()));
        use_pam_service(&mut record, "login");
        let config = record.authenticators[0].config.as_ref().expect("a setting");
        let value = serde_json::to_string(config).unwrap();
        assert!(value == r#"{"pam_service":"login"}"#, "{value}");
        // A lookup asks PAM too, under the same service.
        let value = serde_json::to_string(&record.directory_config).unwrap();
        assert!(value == r#"{"pam_service":"login"}"#, "{value}");
        // The service's own file wins, and says nothing.
        std::fs::write(
            pam.path().join("coqui-access"),
            "auth include system-auth\n",
        )
        .unwrap();
        assert_eq!(pam_for(&fallbacks, &directories), HostPam::default());
    }
    #[test]
    fn a_stored_record_the_gateway_cannot_read_is_left_out_and_reported_degraded() {
        let root = tempfile::tempdir().unwrap();
        std::fs::write(
            root.path().join("operations.toml"),
            "[operation.G]\n[operation.H.workspace]\nmystery = 1\n",
        )
        .unwrap();
        let provider = ai6::FileProvider::new(root.path());
        assert!(
            provider.load("").is_err(),
            "a change is still checked whole"
        );
        let snapshot = provider
            .load_degraded("")
            .expect("the gateway starts without the record");
        assert!(snapshot.roster.operation("G").is_ok());

        let mut settings = Settings {
            located: ai6::bootstrap::Located::default(),
        };
        settings.located.refused.push(ai6::bootstrap::RefusedField {
            file: PathBuf::from("ai6.cfg"),
            field: "watch".to_owned(),
            reason: "is not read here: `[watch]` is now `[charge]`".to_owned(),
        });
        let degraded = degradations(&settings, &snapshot);
        let subjects: Vec<(&str, &str)> = degraded
            .iter()
            .map(|one| (one.kind.as_str(), one.subject.as_str()))
            .collect();
        assert_eq!(
            subjects,
            [
                ("bootstrap", "ai6.cfg: watch"),
                ("config-record", "operation H")
            ]
        );
        assert!(
            degraded[1].reason.contains("mystery"),
            "{}",
            degraded[1].reason
        );
    }

    #[tokio::test]
    async fn a_changed_unex_record_changes_a_running_gateways_limits_at_the_next_poll() {
        let root = tempfile::tempdir().unwrap();
        let provider: Arc<dyn ConfigProvider> = Arc::new(ai6::FileProvider::new(root.path()));
        let started = provider.load("").unwrap();
        let live = Arc::new(LiveAccess::new(provider.clone(), Vec::new(), None).unwrap());
        let registry: Arc<dyn ai6::RegistryBackend> =
            Arc::new(ai6::FileRegistry::open(root.path().join("registry")));
        let record = &started.settings.unex;
        let server = Gateway::with_registry(
            GatewayConfig::new(
                "https://gateway.test".to_owned(),
                "a station token of enough length".to_owned(),
                GatewayLimits::from(&record.gateway),
                record.gateway.attach_token_ttl.0,
                record.gateway.write_lease_ttl.0,
            )
            .unwrap()
            .unex_limits(record.limits()),
            registry.clone(),
        )
        .assistant_config(AssistantConfig::default());
        server.set_assistant(record.assistant, None);
        let gateway = server.config().clone();
        let default_page = gateway.unex().timeline.page;
        tokio::spawn(follow_policy(
            provider,
            live,
            None,
            false,
            Applied {
                proxy_secret: None,
                registry,
                gateway: gateway.clone(),
                server: server.clone(),
            },
            started,
            Duration::from_millis(50),
        ));

        std::fs::write(
            root.path().join("unex.toml"),
            "[timeline]\npage = 7\n[negotiate]\nheader_bytes = 5000\nbinding_certificate = \"front.pem\"\n\
             [gateway]\naccess_token_ttl = 90\nattach_token_ttl = 11\nruns = 3\n",
        )
        .unwrap();
        let mut waited = 0;
        while gateway.unex().timeline.page == default_page && waited < 200 {
            tokio::time::sleep(Duration::from_millis(50)).await;
            waited += 1;
        }
        let limits = gateway.unex();
        assert_eq!(limits.timeline.page, 7);
        assert_eq!(limits.negotiate.header_bytes, ai6::Limit::at(5000));
        assert_eq!(
            limits.negotiate.binding_certificate, None,
            "the certificate is read when the gateway starts"
        );
        assert_eq!(limits.gateway.access_token_ttl.0, Duration::from_secs(90));
        assert_eq!(gateway.attach_token_ttl(), Duration::from_secs(11));
        assert_eq!(
            limits.gateway.runs,
            ai6::UnexLimits::default().gateway.runs,
            "what the gateway sized when it started waits for a restart"
        );

        assert_eq!(server.assistant_agent().as_deref(), Some("moneypenny"));
        std::fs::write(
            root.path().join("unex.toml"),
            "assistant = true
assistant_agent = \"first\"
",
        )
        .unwrap();
        let mut waited = 0;
        while server.assistant_agent().as_deref() != Some("first") && waited < 200 {
            tokio::time::sleep(Duration::from_millis(50)).await;
            waited += 1;
        }
        assert_eq!(server.assistant_agent().as_deref(), Some("first"));
        std::fs::write(
            root.path().join("unex.toml"),
            "assistant = true
assistant_agent = \"second\"
",
        )
        .unwrap();
        let mut waited = 0;
        while server.assistant_agent().as_deref() != Some("second") && waited < 200 {
            tokio::time::sleep(Duration::from_millis(50)).await;
            waited += 1;
        }
        assert_eq!(server.assistant_agent().as_deref(), Some("second"));
        std::fs::write(
            root.path().join("unex.toml"),
            "assistant = false
",
        )
        .unwrap();
        let mut waited = 0;
        while server.assistant_agent().is_some() && waited < 200 {
            tokio::time::sleep(Duration::from_millis(50)).await;
            waited += 1;
        }
        assert_eq!(server.assistant_agent(), None);
    }

    #[test]
    fn command_definition_is_well_formed() {
        Cli::command().debug_assert();
    }

    #[test]
    fn the_access_cache_defaults_to_seconds_and_reads_fractions_or_none() {
        let record = |json: serde_json::Value| -> UnexRecord {
            ai6::directorates::m::records::from_json(&json).unwrap()
        };
        assert_eq!(
            access_cache(&record(serde_json::json!({}))).unwrap(),
            CacheOptions::default()
        );
        let tuned = access_cache(&record(serde_json::json!({
            "access_cache_ttl": 0.5,
            "access_cache_negative_ttl": 0,
            "access_cache_entries": 10,
        })))
        .unwrap();
        assert_eq!(
            (tuned.ttl, tuned.negative_ttl, tuned.max_entries),
            (Duration::from_millis(500), Duration::ZERO, 10)
        );
        assert!(
            access_cache(&record(serde_json::json!({"access_cache_ttl": 60})))
                .unwrap()
                .exceeds_default()
        );
        assert!(access_cache(&record(serde_json::json!({"access_cache_ttl": -1}))).is_err());
        assert!(login_limits(&record(serde_json::json!({"login_tries_per_address": 0}))).is_err());
        // A key that no longer counts anything is read, and named in a notice, so the gateway
        // starts on a record that still holds it.
        let old = record(serde_json::json!({
            "login_tries_per_name": 7,
            "login": {"address_window": 30, "name_window": 120}
        }));
        assert!(login_limits(&old).is_ok());
        let notice = retired_login_keys_notice(&old).unwrap();
        for key in ["login_tries_per_name", "address_window", "name_window"] {
            assert!(notice.contains(key), "{notice}");
        }
        assert!(retired_login_keys_notice(&record(serde_json::json!({}))).is_none());
    }

    #[test]
    fn trusted_proxies_are_read_and_a_list_that_trusts_everyone_is_refused() {
        let record = |json: serde_json::Value| -> UnexRecord {
            ai6::directorates::m::records::from_json(&json).unwrap()
        };
        let limits = login_limits(&record(serde_json::json!({
            "client_address_header": "x-forwarded-for",
            "trusted_proxies": ["10.0.0.0/8"]
        })))
        .unwrap();
        assert!(limits.trusted_proxies.contains("10.9.9.9".parse().unwrap()));
        assert!(
            !limits
                .trusted_proxies
                .contains("127.0.0.1".parse().unwrap())
        );
        for entry in ["any", "0.0.0.0/0", "::/0"] {
            let refused = login_limits(&record(serde_json::json!({"trusted_proxies": [entry]})));
            assert!(
                refused.is_err_and(|error| error.contains("unex.trusted_proxies")),
                "{entry}"
            );
        }
    }

    #[test]
    fn a_header_believed_from_loopback_with_no_proxy_secret_is_reported_with_the_fix() {
        let record = |json: serde_json::Value| -> UnexRecord {
            ai6::directorates::m::records::from_json(&json).unwrap()
        };
        let bare = record(serde_json::json!({"client_address_header": "x-forwarded-for"}));
        let notice = unproven_address_notice(&bare, false).unwrap();
        assert!(
            notice.contains("Run of a Station that runs here"),
            "{notice}"
        );
        assert!(notice.contains("proxy_secret"), "{notice}");
        assert!(notice.contains("X-AI6-Proxy-Secret"), "{notice}");
        // A secret, no header, or proxies that are not on loopback: nothing to say.
        assert!(unproven_address_notice(&bare, true).is_none());
        assert!(unproven_address_notice(&record(serde_json::json!({})), false).is_none());
        let remote = record(serde_json::json!({
            "client_address_header": "x-forwarded-for",
            "trusted_proxies": ["10.0.0.0/8"]
        }));
        assert!(unproven_address_notice(&remote, false).is_none());
        let both = record(serde_json::json!({
            "client_address_header": "x-forwarded-for",
            "trusted_proxies": ["10.0.0.0/8", "127.0.0.1"]
        }));
        assert!(unproven_address_notice(&both, false).is_some());
    }

    #[test]
    fn a_header_with_no_list_is_reported_as_loopback() {
        let record = |json: serde_json::Value| -> UnexRecord {
            ai6::directorates::m::records::from_json(&json).unwrap()
        };
        let bare = record(serde_json::json!({"client_address_header": "x-forwarded-for"}));
        assert!(loopback_proxies_notice(&bare).is_some_and(|text| text.contains("loopback")));
        let listed = record(serde_json::json!({
            "client_address_header": "x-forwarded-for",
            "trusted_proxies": ["10.0.0.0/8"]
        }));
        assert!(loopback_proxies_notice(&listed).is_none());
        assert!(loopback_proxies_notice(&record(serde_json::json!({}))).is_none());
    }

    #[test]
    fn view_limits_default_and_read_each_setting_of_the_record() {
        let record = |json: serde_json::Value| -> ai6::AssistantSettings {
            ai6::read_definition::<ai6::AssistantSettings>(&json).unwrap()
        };
        assert_eq!(
            view_limits(record(serde_json::json!({})).views()).unwrap(),
            ViewLimits::default()
        );
        let tuned = record(serde_json::json!({"views": {
            "svg_bytes": 65536, "graph_nodes": 100, "svg_id_bytes": 16, "navigate_label_bytes": 200,
            "components": 500, "messages": 8, "depth": 6, "identifier_bytes": 64, "layouts": 5
        }}));
        let tuned = view_limits(tuned.views()).unwrap();
        assert_eq!(
            (
                tuned.svg_bytes,
                tuned.graph_nodes,
                tuned.svg_id_bytes,
                tuned.navigate_label_bytes,
                tuned.components,
                tuned.messages,
                tuned.depth,
                tuned.identifier_bytes,
                tuned.layouts
            ),
            (65536, 100, 16, 200, 500, 8, 6, 64, 5)
        );
        assert_eq!(ViewLimits::default().navigate_label_bytes, 120);
        assert_eq!(tuned.blocks, ViewLimits::default().blocks);
        let zero = record(serde_json::json!({"views": {"rows": 0}}));
        assert!(
            view_limits(zero.views())
                .unwrap_err()
                .contains("assistant.views.rows")
        );
        let refused = zero.validate().unwrap_err();
        assert!(refused.contains("assistant.views.rows"), "{refused}");
        assert!(
            ai6::read_definition::<ai6::AssistantSettings>(
                &serde_json::json!({"views": {"pixels": 1}})
            )
            .is_err(),
            "an unknown bound is refused"
        );
    }

    #[test]
    fn provider_config_rejects_more_than_sixty_four_nested_values() {
        let mut nested = Value::null();
        for _ in 0..=64 {
            let mut list = ai6::guatiao::List::new();
            list.push(nested);
            nested = list.into();
        }
        let mut map = ai6::guatiao::Map::new();
        map.set("nested", nested);
        let value = Value::from(map);
        let error = within_depth(&value, 0, ai6::Limit::at(64)).unwrap_err();
        assert!(error.contains("64 nested values"), "{error}");
        assert!(within_depth(&value, 0, ai6::Limit::UNBOUNDED).is_ok());
    }

    #[test]
    fn a_secret_reference_in_a_directory_record_is_read_and_a_literal_still_works() {
        use ai6::guatiao::FromValue;

        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("ldap-bind");
        std::fs::write(&file, "from-the-file\n").unwrap();
        let record: UnexRecord = ai6::directorates::m::records::from_json(serde_json::json!({
            "secret_fields": ["bind_password", "token"],
            "directory_config": {
                "url": "ldaps://dc",
                "bind_password": {"provider": "file", "key": file.to_string_lossy()},
                "token": "a-literal-token",
            },
        }))
        .unwrap();
        let plugins = ai6::station::plugins::Plugins::scan(&[]);
        let catalog = ai6::LoadoutCatalog::default();
        let built = provider_config(
            &plugins,
            &catalog,
            &record,
            "ldap",
            &record.directory_config,
        )
        .unwrap()
        .unwrap();
        let fields = BTreeMap::<String, Value>::from_value(&built).unwrap();
        assert_eq!(
            String::from_value(&fields["bind_password"]).unwrap(),
            "from-the-file"
        );
        assert_eq!(
            String::from_value(&fields["token"]).unwrap(),
            "a-literal-token"
        );
        assert_eq!(String::from_value(&fields["url"]).unwrap(), "ldaps://dc");

        // A reference that cannot be read refuses, naming the field and no value.
        let missing: UnexRecord = ai6::directorates::m::records::from_json(serde_json::json!({
            "secret_fields": ["bind_password"],
            "directory_config": {
                "bind_password": {"provider": "file", "key": dir.path().join("none").to_string_lossy()},
            },
        }))
        .unwrap();
        let refused = provider_config(
            &plugins,
            &catalog,
            &missing,
            "ldap",
            &missing.directory_config,
        )
        .unwrap_err();
        assert!(refused.contains("bind_password"), "{refused}");
        // The Registry's own secrets are sealed to Stations; the gateway is none.
        let sealed: UnexRecord = ai6::directorates::m::records::from_json(serde_json::json!({
            "secret_fields": ["bind_password"],
            "directory_config": {"bind_password": {"provider": "registry", "key": "ldap"}},
        }))
        .unwrap();
        let refused = provider_config(
            &plugins,
            &catalog,
            &sealed,
            "ldap",
            &sealed.directory_config,
        )
        .unwrap_err();
        assert!(refused.contains("sealed to Stations"), "{refused}");
    }

    #[test]
    fn a_ticket_provider_needs_the_certificate_clients_see_unless_it_asks_for_no_binding() {
        let config = |key: &str, value: &str| {
            let record: UnexRecord = ai6::directorates::m::records::from_json(serde_json::json!({
                "directory_config": {key: value}
            }))
            .unwrap();
            record.directory_config.unwrap().value().clone()
        };
        for asks in [
            None,
            Some(config("keytab", "k")),
            Some(config("channel_binding", "when-sent")),
        ] {
            let refused = negotiate_binding(None, asks.as_ref()).unwrap_err();
            assert!(refused.contains("binding_certificate"), "{refused}");
        }
        let off = config("channel_binding", "off");
        assert!(negotiate_binding(None, Some(&off)).unwrap().is_none());

        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("front.pem");
        let named = path.to_str().unwrap();
        let refused = negotiate_binding(Some(named), None).unwrap_err();
        assert!(refused.contains("front.pem"), "{refused}");
        std::fs::write(&path, "no certificate").unwrap();
        let refused = negotiate_binding(Some(named), None).unwrap_err();
        assert!(refused.contains("holds no certificate"), "{refused}");
        let made = rcgen::generate_simple_self_signed(vec!["ai6.example.test".to_owned()]).unwrap();
        std::fs::write(&path, made.cert.pem()).unwrap();
        let binding = negotiate_binding(Some(named), None)
            .unwrap()
            .unwrap()
            .current();
        assert!(binding.starts_with(b"tls-server-end-point:"));
        assert_eq!(binding.len(), 21 + 32);
    }

    #[test]
    fn an_inline_credential_in_a_provider_config_is_reported() {
        let policy = ai6::directorates::m::policies::EffectivePolicy::shipped_default();
        let record: UnexRecord = ai6::directorates::m::records::from_json(serde_json::json!({
            "directory_config": {"url": "ldaps://dc", "bind_password": "hunter2",
                                 "ca_file": "ca.pem", "password_file": "/run/pw"},
        }))
        .unwrap();
        let facts = ai6::directorates::m::policies::StationFacts::default().with_unex(&record);
        assert_eq!(
            facts.unex.inline_credentials,
            ["directory_config.bind_password"]
        );
        let findings = policy.judge_facts(&facts).unwrap();
        assert_eq!(findings.len(), 1, "{findings:?}");
        assert_eq!(findings[0].key, "unex.inline_credentials");
        assert!(!findings[0].line().contains("hunter2"));
        // A reference is not reported, and a field the operator lists is reported whatever its name.
        let referenced: UnexRecord = ai6::directorates::m::records::from_json(serde_json::json!({
            "secret_fields": ["pin"],
            "directory_config": {"bind_password": {"provider": "file", "key": "ldap-bind"},
                                 "pin": "1234"},
        }))
        .unwrap();
        let facts = ai6::directorates::m::policies::StationFacts::default().with_unex(&referenced);
        assert_eq!(facts.unex.inline_credentials, ["directory_config.pin"]);
        let findings = policy.judge_facts(&facts).unwrap();
        assert_eq!(findings.len(), 1, "{findings:?}");
        assert_eq!(findings[0].key, "unex.inline_credentials");
    }

    fn loopback() -> std::net::SocketAddr {
        "127.0.0.1:7082".parse().unwrap()
    }

    fn keyless(state: &std::path::Path) -> Settings {
        let mut settings = Settings {
            located: ai6::bootstrap::Located::default(),
        };
        settings.located.value.unex.state_dir = Some(state.to_path_buf());
        settings
    }

    #[test]
    fn a_loopback_gateway_with_no_keys_takes_its_origin_from_its_listener() {
        let state = tempfile::tempdir().unwrap();
        let settings = keyless(state.path());
        assert_eq!(
            gateway_origin(&settings, loopback(), false).unwrap(),
            "http://127.0.0.1:7082"
        );
        assert_eq!(
            gateway_origin(&settings, loopback(), true).unwrap(),
            "https://127.0.0.1:7082"
        );
        let mut named = keyless(state.path());
        named.located.value.unex.public_origin = Some("https://ai6.example".to_owned());
        assert_eq!(
            gateway_origin(&named, loopback(), false).unwrap(),
            "https://ai6.example"
        );
    }

    #[test]
    fn a_listen_beyond_loopback_with_no_keys_is_refused_and_makes_nothing() {
        let state = tempfile::tempdir().unwrap();
        let settings = keyless(state.path());
        let beyond: std::net::SocketAddr = "10.1.2.3:7082".parse().unwrap();
        let origin = gateway_origin(&settings, beyond, true).unwrap_err();
        assert!(
            origin.contains("[unex] public_origin is required"),
            "{origin}"
        );
        let token = gateway_station_token(&settings, beyond, true).unwrap_err();
        assert!(
            token.contains("[unex] station_token is required"),
            "{token}"
        );
        assert!(
            ai6::bootstrap::local_token::read_station_token(state.path())
                .unwrap()
                .is_none(),
            "no token was made"
        );
        assert!(!default_sign_in(&mut UnexRecord::default(), beyond));
    }

    #[test]
    fn the_token_a_loopback_gateway_makes_is_for_its_owner_alone_and_is_made_once() {
        let state = tempfile::tempdir().unwrap();
        let settings = keyless(state.path());
        assert_eq!(
            gateway_station_token(&settings, loopback(), false).unwrap(),
            None,
            "a check changes nothing"
        );
        assert!(!state.path().join("station-token").exists());
        let made = gateway_station_token(&settings, loopback(), true)
            .unwrap()
            .unwrap();
        assert!(made.len() >= 32, "as long as the gateway's floor");
        let path = ai6::bootstrap::local_token::station_token_path(state.path());
        assert!(ai6::private_file::is_owner_only(&path).unwrap());
        assert_eq!(
            gateway_station_token(&settings, loopback(), true)
                .unwrap()
                .unwrap(),
            made
        );
    }

    #[test]
    fn a_named_token_is_never_replaced_by_a_made_one() {
        let state = tempfile::tempdir().unwrap();
        let mut settings = keyless(state.path());
        let named = state.path().join("named");
        std::fs::write(&named, "named-token-of-more-than-32-bytes-for-it").unwrap();
        settings.located.value.unex.station_token =
            Some(ai6::bootstrap::SecretRef::file(named.display().to_string()));
        assert_eq!(
            gateway_station_token(&settings, loopback(), true)
                .unwrap()
                .unwrap(),
            "named-token-of-more-than-32-bytes-for-it"
        );
        assert!(!state.path().join("station-token").exists());
    }

    #[test]
    fn a_provider_that_refuses_a_stored_value_is_left_out_and_any_other_failure_stands() {
        let mut left_out = Vec::new();
        let place = "unex.authenticators[0]";
        assert_eq!(or_left_out(place, Ok(1), &mut left_out), Ok(Some(1)));
        assert!(left_out.is_empty());
        let refused = ai6::station::plugins::PluginBuildError::InvalidConfiguration {
            provider: "coqui_access_proxy".to_owned(),
            reason: "`trusted`: `0.0.0.0/0`: every address".to_owned(),
        };
        assert_eq!(
            or_left_out::<u8>(place, Err(refused), &mut left_out),
            Ok(None)
        );
        assert_eq!(left_out[0].kind, "access-provider");
        assert!(left_out[0].subject.contains(place));
        assert!(left_out[0].reason.contains("0.0.0.0/0"));
        let missing = ai6::station::plugins::PluginBuildError::NotFound {
            provider: "coqui_access_proxy".to_owned(),
        };
        assert!(or_left_out::<u8>(place, Err(missing), &mut left_out).is_err());
        assert_eq!(left_out.len(), 1);
    }

    #[test]
    fn the_host_s_accounts_sign_in_a_loopback_gateway_that_names_no_way_in() {
        let mut record = UnexRecord::default();
        assert!(default_sign_in(&mut record, loopback()));
        assert_eq!(record.authenticators.len(), 1);
        assert_eq!(record.authenticators[0].provider, SYSTEM_PROVIDER);
        assert_eq!(record.directory.as_deref(), Some(SYSTEM_PROVIDER));
        let mut named = UnexRecord::default();
        named.proxy_user_header = Some("x-user".to_owned());
        assert!(!default_sign_in(&mut named, loopback()));
        assert!(named.authenticators.is_empty());
    }

    struct Accounts;

    impl Directory for Accounts {
        fn lookup(
            &self,
            lookup: ai6::Lookup,
        ) -> Result<Option<ai6::Person>, ai6::guatiao::library::ProviderError> {
            Ok(
                (lookup.by == "name" && lookup.value == "ada").then(|| ai6::Person {
                    id: "1000".to_owned(),
                    name: "ada".to_owned(),
                    ..Default::default()
                }),
            )
        }
    }

    #[test]
    fn the_account_running_the_gateway_is_chief_by_the_id_its_directory_knows_it_by() {
        assert_eq!(
            account_subject(&Accounts, "ada").unwrap().as_deref(),
            Some("person:1000")
        );
        assert_eq!(account_subject(&Accounts, "grace").unwrap(), None);
        assert!(check_host_chiefs(&["person:1000".to_owned()]).is_ok());
    }
}
