//! The standing facts of a Station's configuration: what AI6 computes from several settings, or
//! from a setting and the machine, that no single key states. A policy judges them as the `facts`
//! section; a list is judged with `items_equal` against the names it should hold (none, in
//! `default`). Facts that only a moment knows (a job being placed, a charge being written, a peer
//! being pinned) are judged when that moment comes.

use std::collections::BTreeSet;
use std::path::{Component, Path};

use guatiao::{FromValue, Map, Schema, ToValue, TryAsRef, Value};

use crate::bounds::Seconds;
use crate::directorates::m::assistant::{AssistantSettings, NetworkPolicy};
use crate::directorates::m::config::{SignInProvider, UnexRecord};
use crate::directorates::m::provider_secrets::{SecretBearing, inline_places, is_inline};
use crate::directorates::m::roster::Roster;
use crate::directorates::m::source_instance::Reopen;
use crate::directorates::m::theaters::{TheaterAccess, Theaters};
use crate::directorates::m::web;
#[cfg(feature = "daemon")]
use crate::directorates::q::plain_http_beyond_loopback;
#[cfg(feature = "daemon")]
use crate::directorates::q::sealing::{DEFAULT_DEVICE_LIFETIME_MAX, Trust};
use crate::directorates::q::secret_kind::builtin::FileSecretsConfig;
use crate::directorates::q::secret_kind::{BUILT_IN, REGISTRY_PROVIDER};
use crate::directorates::q::{AccountKind, AccountPool, LoadoutCatalog};
use crate::directorates::registry::bona_fides::{PinSet, Require};
use crate::directorates::section_00::gate::GATE_PROGRAM_ENV;
use crate::provider_settings::ChosenSettings;
use crate::providers::{BOHIO_SOURCE_KIND, asked_at};

/// What an assistant's network setting reaches, `limited` with no host reaching nothing.
#[non_exhaustive]
#[derive(
    Clone, Copy, Debug, Default, PartialEq, Eq, ToValue, FromValue, Schema, coqui_builder::Describe,
)]
pub enum NetworkReach {
    /// No host.
    #[default]
    #[map(rename = "none")]
    None,
    /// The hosts it lists.
    #[map(rename = "hosts")]
    Hosts,
    /// Every host the Station reaches.
    #[map(rename = "any")]
    Any,
}

impl NetworkReach {
    /// The reach `policy` gives with `hosts`.
    #[must_use]
    pub fn of(policy: NetworkPolicy, hosts: &[String]) -> Self {
        match web::reach(policy, hosts) {
            NetworkPolicy::Denied => Self::None,
            NetworkPolicy::Limited => Self::Hosts,
            NetworkPolicy::Open => Self::Any,
        }
    }
}

/// The facts about the secrets a Station's loadouts and pools name. Each list holds names, in
/// order.
#[non_exhaustive]
#[derive(Clone, Debug, Default, PartialEq, Eq, coqui_builder::Describe)]
pub struct SecretFacts {
    /// Secret providers whose settings name a file or a folder outside the Station's secrets directory
    /// ([`asked_at`]).
    pub providers_outside_secrets_dir: Vec<String>,
    /// Secrets read from a file outside the Station's secrets directory.
    pub outside_secrets_dir: Vec<String>,
    /// Secrets read from the environment, which every process started from the Station inherits,
    /// or written inline in a configuration file.
    pub from_environment_or_inline: Vec<String>,
    /// Secret providers that ask the Station's own machine: `ask_this_machine` is on, or a setting is a pipe, a socket or a
    /// loopback address ([`asked_at`]).
    pub providers_asking_this_machine: Vec<String>,
    /// Secrets that list no `operations`, so a Run of any Operation may be leased them.
    pub served_to_every_operation: Vec<String>,
    /// Green ink secrets any approval target unlocks.
    pub green_ink_unlocked_by_any_target: Vec<String>,
    /// Green ink secrets served from the Station's own files, environment or configuration, whose
    /// lease cannot take the value back.
    pub green_ink_from_station_files: Vec<String>,
}

impl SecretFacts {
    /// [`described`](Self::described) where no provider is at hand to describe its settings: each is judged by how it is
    /// written.
    #[must_use]
    pub fn of(catalog: &LoadoutCatalog, secrets_dir: Option<&Path>) -> Self {
        Self::described(catalog, secrets_dir, |_| None)
    }

    /// The facts of `catalog`, read against the Station's `secrets_dir`, with the schema `schema_of` gives of a
    /// provider's settings by its ID.
    #[must_use]
    pub fn described<'s>(
        catalog: &LoadoutCatalog,
        secrets_dir: Option<&Path>,
        schema_of: impl Fn(&str) -> Option<&'s Value>,
    ) -> Self {
        let mut facts = Self::default();
        let files = FileSecretsConfig::schema();
        for (name, instance) in catalog.secret_providers() {
            let schema = match instance.provider() {
                "file" => files.as_ref().ok(),
                provider => schema_of(provider),
            };
            let asked = asked_at(
                instance.provider(),
                instance.asks_this_machine(),
                instance.settings().as_map(),
                schema.as_slice(),
            );
            if asked.leaves(secrets_dir) {
                facts.providers_outside_secrets_dir.push(name.clone());
            }
            if asked.this_machine {
                facts.providers_asking_this_machine.push(name.clone());
            }
        }
        for definition in catalog.secrets() {
            let name = definition.name().to_owned();
            let source = definition.source();
            let provider = catalog.provider_of(&source.provider);
            if matches!(provider, "env" | "inline") {
                facts.from_environment_or_inline.push(name.clone());
            }
            // On Windows a path with a root and no drive is not absolute, and leaves the folder as well.
            if provider == "file"
                && Path::new(&source.key).components().any(|part| {
                    matches!(
                        part,
                        Component::Prefix(_) | Component::RootDir | Component::ParentDir
                    )
                })
            {
                facts.outside_secrets_dir.push(name.clone());
            }
            if definition.green_ink() && definition.targets().is_empty() {
                facts.green_ink_unlocked_by_any_target.push(name.clone());
            }
            if definition.operations().is_empty() {
                facts.served_to_every_operation.push(name.clone());
            }
            if definition.green_ink()
                && (BUILT_IN.contains(&provider) || provider == REGISTRY_PROVIDER)
            {
                facts.green_ink_from_station_files.push(name);
            }
        }
        facts
    }
}

/// The facts about Moneypenny's settings and placement.
#[non_exhaustive]
#[derive(Clone, Debug, Default, PartialEq, Eq, coqui_builder::Describe)]
pub struct AssistantFacts {
    /// What her web tools and scripts reach.
    pub network_reach: NetworkReach,
    /// Script programs that are shells, which can launch any program the sandbox allows.
    pub shell_interpreters: Vec<String>,
    /// Whether this Station runs elevated while `allow_elevated` lets her harness run on it.
    pub runs_elevated_by_allowance: bool,
    /// The repositories she commits a member's change to without asking: a group's, and
    /// `organisation`.
    pub repositories_written_without_asking: Vec<String>,
    /// Whether Moneypenny is placed beside local Missions on this Station's own host.
    pub beside_local_missions: bool,
    /// The Agents of her conversations whose handler's own settings declare no limit on the tools the
    /// agent offers its model, each with what is missing.
    pub without_tool_limit: Vec<String>,
}

impl AssistantFacts {
    /// The facts of `settings`, on a Station that is `elevated` or not.
    #[must_use]
    pub fn of(settings: &AssistantSettings, elevated: bool) -> Self {
        let mut written: Vec<String> = settings
            .shared()
            .iter()
            .filter(|(_, repo)| repo.write())
            .map(|(group, _)| group.clone())
            .collect();
        if settings.org().is_some_and(|org| org.write()) {
            written.push("organisation".to_owned());
        }
        Self {
            network_reach: NetworkReach::of(settings.network(), settings.allowed_hosts()),
            shell_interpreters: settings
                .interpreters()
                .iter()
                .filter(|name| matches!(name.as_str(), "bash" | "sh" | "dash" | "zsh" | "env"))
                .cloned()
                .collect(),
            runs_elevated_by_allowance: settings.allow_elevated() && elevated,
            repositories_written_without_asking: written,
            beside_local_missions: false,
            without_tool_limit: Vec::new(),
        }
    }
}

/// The facts about the Operations of the roster. Each list holds Operation codenames or
/// `<operation>.<source>` entries, in order.
#[non_exhaustive]
#[derive(Clone, Debug, Default, PartialEq, Eq, coqui_builder::Describe)]
pub struct OperationFacts {
    /// Operations whose Missions' web tools reach the hosts a list names from the Station.
    pub web_limited: Vec<String>,
    /// Operations whose Missions' web tools reach every host the Station reaches.
    pub web_open: Vec<String>,
    /// Operations that reach the web and leave out an entry of the default `web_denied`.
    pub web_denied_missing: Vec<String>,
    /// Operations that reach the web and drop a `web_denied` entry their parent holds.
    pub web_denied_dropped_from_parent: Vec<String>,
    /// Operations whose safe houses publish work on a rewritten base.
    pub rewritten_base_allowed: Vec<String>,
    /// Operation source instances that name a custom `ca_file` (`<operation>.<source>`).
    pub sources_ca_file: Vec<String>,
    /// Operation source instances configured with `reopen = "comment"` (`<operation>.<source>`).
    pub sources_reopen_comment: Vec<String>,
    /// Operation source instances that enable comment green-ink decisions (`<operation>.<source>`).
    pub sources_decisions: Vec<String>,
    /// Operation source instances that settle unverified preflights (`<operation>.<source>`).
    pub sources_settle_unverified: Vec<String>,
}

impl OperationFacts {
    /// The facts of the roster's Operations.
    #[must_use]
    pub fn of(roster: &Roster) -> Self {
        let mut facts = Self::default();
        for operation in roster.operations() {
            if operation.workspace.allow_rewritten_base {
                facts.rewritten_base_allowed.push(operation.id.clone());
            }
            for (name, source) in &operation.sources {
                let entry = format!("{}.{name}", operation.id);
                if source.settings.get("ca_file").is_some() {
                    facts.sources_ca_file.push(entry.clone());
                }
                if source.keys.reopen == Reopen::Comment {
                    facts.sources_reopen_comment.push(entry.clone());
                }
                if !source.keys.decisions.approvers.is_empty() {
                    facts.sources_decisions.push(entry.clone());
                }
                if source.keys.preflight.settle_unverified {
                    facts.sources_settle_unverified.push(entry);
                }
            }
            match web::reach(operation.web, &operation.web_hosts) {
                NetworkPolicy::Denied => continue,
                NetworkPolicy::Limited => facts.web_limited.push(operation.id.clone()),
                NetworkPolicy::Open => facts.web_open.push(operation.id.clone()),
            }
            if web::DEFAULT_WEB_DENIED
                .iter()
                .any(|entry| !operation.web_denied.iter().any(|kept| kept == entry))
            {
                facts.web_denied_missing.push(operation.id.clone());
            }
            if let Some(parent) = operation
                .parent
                .as_deref()
                .and_then(|id| roster.operation(id).ok())
                && parent.web_denied.iter().any(|entry| {
                    !operation.web_denied.iter().any(|kept| kept == entry)
                        && !web::DEFAULT_WEB_DENIED.contains(&entry.as_str())
                })
            {
                facts
                    .web_denied_dropped_from_parent
                    .push(operation.id.clone());
            }
        }
        facts
    }
}

/// The facts about posted Agents' environments.
#[non_exhaustive]
#[derive(Clone, Debug, Default, PartialEq, Eq, coqui_builder::Describe)]
pub struct AgentFacts {
    /// Posted Agents whose roster environment overrides the green-ink hook gate program.
    pub green_ink_gate: Vec<String>,
}

impl AgentFacts {
    /// The facts of the roster's Agents.
    #[must_use]
    pub fn of(roster: &Roster) -> Self {
        let mut agents = BTreeSet::new();
        for operation in roster.operations() {
            for agent in roster
                .agents_for_operation(&operation.id)
                .unwrap_or_default()
            {
                if agent.env.contains_key(GATE_PROGRAM_ENV) {
                    agents.insert(agent.id.clone());
                }
            }
        }
        Self {
            green_ink_gate: agents.into_iter().collect(),
        }
    }
}

/// The facts about account pools and their accounts. Each list holds identifiers in order.
#[non_exhaustive]
#[derive(Clone, Debug, Default, PartialEq, Eq, coqui_builder::Describe)]
pub struct PoolFacts {
    /// Accounts keeping logins on disk (`<pool>/<account>`).
    pub login_on_disk: Vec<String>,
    /// Account endpoints using plain `http` beyond loopback (`<pool>.<account>` or `<pool>.<account>.<standard>`).
    pub plain_http_beyond_loopback: Vec<String>,
    /// Provided accounts holding an inline credential in their settings (`<pool>.<account>`).
    pub inline_credentials: Vec<String>,
}

impl PoolFacts {
    /// The static account facts of `catalog`'s pools.
    #[must_use]
    pub fn of(catalog: &LoadoutCatalog) -> Self {
        Self::of_pools(catalog.pools())
    }

    /// The static account facts of `pools`.
    #[must_use]
    pub fn of_pools<'a>(pools: impl IntoIterator<Item = &'a AccountPool>) -> Self {
        let mut facts = Self::default();
        for pool in pools {
            for account in pool.accounts() {
                let on_disk = match account.kind() {
                    AccountKind::ConfigDir | AccountKind::CodexAccessToken => true,
                    AccountKind::HarnessLogin => account.keeps_login_files(),
                    _ => false,
                };
                if on_disk {
                    facts
                        .login_on_disk
                        .push(format!("{}/{}", pool.id(), account.name()));
                }
                #[cfg(feature = "daemon")]
                if let Some(provided) = account.provided() {
                    if provided.base_url().is_some_and(plain_http_beyond_loopback) {
                        facts.plain_http_beyond_loopback.push(format!(
                            "{}.{}",
                            pool.id(),
                            account.name()
                        ));
                    }
                    if let Some(table) = provided
                        .chosen_settings()
                        .get("by_standard")
                        .and_then(TryAsRef::<Map>::try_as_ref)
                    {
                        for entry in table.iter() {
                            let Some(address) = TryAsRef::<Map>::try_as_ref(entry.value())
                                .and_then(|m| m.get("base_url"))
                                .and_then(TryAsRef::<str>::try_as_ref)
                            else {
                                continue;
                            };
                            if plain_http_beyond_loopback(address) {
                                facts.plain_http_beyond_loopback.push(format!(
                                    "{}.{}.{}",
                                    pool.id(),
                                    account.name(),
                                    entry.key()
                                ));
                            }
                        }
                    }
                }
            }
        }
        facts
    }
}

/// The texts under `value`, a provider's configuration, that hold a credential written as a value: a
/// setting named like one (or listed in `listed`) that is a text and not a reference to a secret, and any setting that
/// writes one with the `inline` provider. `path` leads to
/// `value`; each found is `path.key`, a name and never the text. `broad` also takes a setting called `key` or
/// ending `_key` for one (the `unex` record's), which a Source's or a transport's settings have for other things.
fn inline_texts(
    path: &str,
    value: &Value,
    listed: &[String],
    broad: bool,
    found: &mut Vec<String>,
) {
    let is_text = |value: &Value| TryAsRef::<str>::try_as_ref(value).is_some();
    if let Some(entries) = TryAsRef::<Map>::try_as_ref(value) {
        let text_at = |key: &str| entries.get(key).is_some_and(is_text);
        let reference = (entries.len() == 2 && text_at("provider") && text_at("key"))
            || (entries.len() == 1 && text_at("secret"));
        if reference {
            return;
        }
        if is_inline(entries) {
            found.push(path.to_owned());
            return;
        }
        for entry in entries.iter() {
            let (key, value) = (entry.key(), entry.value());
            let lower = key.to_ascii_lowercase();
            let credential = [
                "password",
                "passphrase",
                "secret",
                "token",
                "apikey",
                "api_key",
                "private_key",
            ]
            .iter()
            .any(|word| lower.contains(word))
                || (broad && (lower == "key" || lower.ends_with("_key")));
            let names_file = lower.ends_with("_file")
                || lower.ends_with("_path")
                || (!broad
                    && ["_env", "_name", "_ref", "_var"]
                        .iter()
                        .any(|end| lower.ends_with(end)));
            let named = listed.iter().any(|name| name == key);
            if (credential && !names_file || named) && is_text(value) {
                found.push(format!("{path}.{key}"));
            }
            inline_texts(&format!("{path}.{key}"), value, listed, broad, found);
        }
    }
}

/// The facts about `unex` provider configurations.
#[non_exhaustive]
#[derive(Clone, Debug, Default, PartialEq, Eq, coqui_builder::Describe)]
pub struct UnexFacts {
    /// Inline credential paths in `[unex]` provider configs (e.g. `directory_config.password`).
    pub inline_credentials: Vec<String>,
    /// The Negotiate sign-in providers whose `channel_binding` is something other than `required`,
    /// each as the entry of `authenticators` and the value.
    pub negotiate_binding: Vec<String>,
    /// The Negotiate sign-in providers that accept NTLM, by their entry of `authenticators`.
    pub negotiate_ntlm: Vec<String>,
}

impl UnexFacts {
    /// Walks `unex`'s provider configurations for inline credential keys.
    #[must_use]
    pub fn of(unex: &UnexRecord) -> Self {
        let mut found = Vec::new();
        if let Some(config) = unex
            .sign_in_policy
            .as_ref()
            .and_then(|policy| policy.config.as_ref())
        {
            inline_texts(
                "sign_in_policy.config",
                config.value(),
                &unex.secret_fields,
                true,
                &mut found,
            );
        }
        for (index, entry) in unex.authenticators.iter().enumerate() {
            if let Some(config) = &entry.config {
                inline_texts(
                    &format!("authenticators[{index}].config"),
                    config.value(),
                    &unex.secret_fields,
                    true,
                    &mut found,
                );
            }
        }
        for (name, config) in [
            ("directory_config", &unex.directory_config),
            ("authorizer_config", &unex.authorizer_config),
            ("accounts_config", &unex.accounts_config),
            ("page_authenticator_config", &unex.page_authenticator_config),
        ] {
            if let Some(config) = config {
                inline_texts(name, config.value(), &unex.secret_fields, true, &mut found);
            }
        }
        let mut negotiate_binding = Vec::new();
        let mut negotiate_ntlm = Vec::new();
        for (index, entry) in unex.authenticators.iter().enumerate() {
            let Some(config) = entry
                .config
                .as_ref()
                .filter(|_| entry.provider == SignInProvider::NEGOTIATE)
            else {
                continue;
            };
            if let Some(binding) = config
                .get("channel_binding")
                .and_then(TryAsRef::<str>::try_as_ref)
                .filter(|binding| *binding != "required")
            {
                negotiate_binding.push(format!("authenticators[{index}]: {binding}"));
            }
            if config.get("ntlm").and_then(TryAsRef::<bool>::try_as_ref) == Some(&true) {
                negotiate_ntlm.push(format!("authenticators[{index}]"));
            }
        }
        Self {
            inline_credentials: found,
            negotiate_binding,
            negotiate_ntlm,
        }
    }
}

/// The facts about the settings of the providers a record chose (the `secret_provider`, `operation`, `theater` and
/// `agent` records), where a credential belongs in a secret the record refers to.
#[non_exhaustive]
#[derive(Clone, Debug, Default, PartialEq, Eq, coqui_builder::Describe)]
pub struct RecordFacts {
    /// Settings that hold a credential written as a value, each as `family.record.setting`
    /// (`secret_provider.vault.token`, `operation.site.sources.tracker.api_key`, `theater.box.password`,
    /// `agent.coder.handler_settings.api_key`): the record is named, never the text.
    pub inline_credentials: Vec<String>,
}

impl RecordFacts {
    /// The credentials written as a value in the settings of `catalog`'s secret providers, where the provider's own
    /// schema (`schema_of`, by the provider's ID) marks the setting a secret, however it is called:
    /// `secret_provider.<record>.<setting>`, never the text.
    #[must_use]
    pub fn written_in_secret_providers<'s>(
        catalog: &LoadoutCatalog,
        schema_of: impl Fn(&str) -> Option<&'s Value>,
    ) -> Vec<String> {
        let mut found = Vec::new();
        for (name, instance) in catalog.secret_providers() {
            marked_texts(
                &format!("secret_provider.{name}"),
                schema_of(instance.provider()),
                Some(instance.settings().as_map()),
                &mut found,
            );
        }
        found
    }

    /// As [`written_in_secret_providers`](Self::written_in_secret_providers), those in the settings of the Operations'
    /// Sources, of the `theaters`' transports and sources and of the Agents' handlers and their routes', named as
    /// [`of`](Self::of) names them. `schema_of` is asked with the provider's kind, one of
    /// [`READS_SECRETS`](crate::providers::READS_SECRETS), and its ID.
    #[must_use]
    pub fn written_in_records<'s>(
        roster: &Roster,
        theaters: &Theaters,
        schema_of: impl Fn(&str, &str) -> Option<&'s Value>,
    ) -> Vec<String> {
        let handler_schema = |id: &str| schema_of("ai6_agent_handler", id);
        let mut found = Vec::new();
        for operation in roster.operations() {
            for (name, source) in &operation.sources {
                let place = format!("operation.{}.sources.{name}", operation.id);
                let schema = schema_of("ai6_source", source.provider.as_deref().unwrap_or(name));
                marked_texts(&place, schema, table(&source.settings), &mut found);
            }
        }
        for theater in theaters.reachable() {
            match &theater.access {
                TheaterAccess::Transport(access) => {
                    let place = format!("theater.{}", theater.id);
                    let schema = schema_of("host_exec", &access.provider);
                    marked_texts(&place, schema, table(&access.config), &mut found);
                }
                TheaterAccess::Sources(access) => {
                    for source in access.each() {
                        let place = format!("theater.{}.source.{}", theater.id, source.name);
                        let schema = schema_of(BOHIO_SOURCE_KIND, &source.provider);
                        marked_texts(&place, schema, Some(&source.settings), &mut found);
                    }
                }
                _ => {}
            }
        }
        let ids: Vec<String> = roster.agent_ids().map(str::to_owned).collect();
        for agent in ids.iter().filter_map(|id| roster.agent(None, id).ok()) {
            let own = format!("agent.{}.handler_settings", agent.id);
            for handler in agent
                .handler
                .iter()
                .chain(agent.routes.iter().map(|route| &route.handler))
            {
                marked_texts(
                    &own,
                    handler_schema(handler),
                    table(&agent.handler_settings),
                    &mut found,
                );
            }
            for (index, route) in agent.routes.iter().enumerate() {
                let place = format!("agent.{}.route[{index}].handler_settings", agent.id);
                let schema = handler_schema(&route.handler);
                marked_texts(&place, schema, table(&route.handler_settings), &mut found);
            }
        }
        found.sort_unstable();
        found.dedup();
        found
    }

    /// Walks the provider settings of `catalog`'s secret providers, the Operations' Sources, the `theaters`'
    /// transports and the Agents' handlers (and their routes') for a credential written as a value.
    #[must_use]
    pub fn of(roster: &Roster, theaters: &Theaters, catalog: Option<&LoadoutCatalog>) -> Self {
        let mut found = Vec::new();
        if let Some(catalog) = catalog {
            for (name, instance) in catalog.secret_providers() {
                inline_texts(
                    &format!("secret_provider.{name}"),
                    &Value::from(instance.settings().as_map().clone()),
                    &[],
                    false,
                    &mut found,
                );
            }
        }
        for operation in roster.operations() {
            for (name, source) in &operation.sources {
                inline_texts(
                    &format!("operation.{}.sources.{name}", operation.id),
                    source.settings.value(),
                    &[],
                    false,
                    &mut found,
                );
            }
        }
        for theater in theaters.reachable() {
            match &theater.access {
                TheaterAccess::Transport(access) => inline_texts(
                    &format!("theater.{}", theater.id),
                    access.config.value(),
                    &[],
                    false,
                    &mut found,
                ),
                TheaterAccess::Sources(access) => {
                    for source in access.each() {
                        inline_texts(
                            &format!("theater.{}.source.{}", theater.id, source.name),
                            &Value::from(source.settings),
                            &[],
                            false,
                            &mut found,
                        );
                    }
                }
                // No secret is read into these settings, so only one written with `inline` is looked for.
                TheaterAccess::Ephemeral(access) => found.extend(
                    table(&access.config)
                        .map(inline_places)
                        .unwrap_or_default()
                        .into_iter()
                        .map(|place| format!("theater.{}.{place}", theater.id)),
                ),
                _ => {}
            }
        }
        let ids: Vec<String> = roster.agent_ids().map(str::to_owned).collect();
        for id in ids {
            let Ok(agent) = roster.agent(None, &id) else {
                continue;
            };
            inline_texts(
                &format!("agent.{id}.handler_settings"),
                agent.handler_settings.value(),
                &[],
                false,
                &mut found,
            );
            for (index, route) in agent.routes.iter().enumerate() {
                inline_texts(
                    &format!("agent.{id}.route[{index}].handler_settings"),
                    route.handler_settings.value(),
                    &[],
                    false,
                    &mut found,
                );
            }
        }
        found.sort_unstable();
        found.dedup();
        Self {
            inline_credentials: found,
        }
    }
}

fn table(settings: &ChosenSettings) -> Option<&Map> {
    TryAsRef::<Map>::try_as_ref(settings.value())
}

/// Adds to `found` each setting of `settings`, those `place` holds, that `schema` marks a secret, or does not declare
/// and that is named as one, and that holds it as a text; of one whose declaration leads nowhere, with that.
fn marked_texts(
    place: &str,
    schema: Option<&Value>,
    settings: Option<&Map>,
    found: &mut Vec<String>,
) {
    let (Some(schema), Some(settings)) = (schema, settings) else {
        return;
    };
    let bearing = SecretBearing {
        schemas: &[schema],
        ..SecretBearing::default()
    };
    found.extend(bearing.told_places(place, settings));
}

/// The facts about Station sealing trust and identity status.
#[non_exhaustive]
#[derive(Clone, Debug, PartialEq, Eq, coqui_builder::Describe)]
pub struct SealingFacts {
    /// Station accepts scope-key records and secret requests unsigned.
    pub unsigned: bool,
    /// Station pins no root certificate (`!unsigned && roots.is_empty()`).
    pub pins_no_root: bool,
    /// Station accepts revoked certificates until expiry.
    pub ignore_revocations: bool,
    /// Longest accepted device certificate lifetime.
    #[builder(rank = "descending")]
    pub device_lifetime_max: Seconds,
    /// Station accepts published sealing keys with no certificate.
    pub uncertified_stations: bool,
    /// This Station lacks a valid certificate of its own while requiring certified Stations.
    pub station_not_certified: bool,
    /// M's signing key is held in the Registry rather than a local file or HSM.
    pub m_signer_in_registry: bool,
}

impl Default for SealingFacts {
    fn default() -> Self {
        #[cfg(feature = "daemon")]
        let device_lifetime_max = DEFAULT_DEVICE_LIFETIME_MAX as u64;
        #[cfg(not(feature = "daemon"))]
        let device_lifetime_max = 28_800;
        Self {
            unsigned: false,
            pins_no_root: false,
            ignore_revocations: false,
            device_lifetime_max: Seconds::new(device_lifetime_max),
            uncertified_stations: false,
            station_not_certified: false,
            m_signer_in_registry: false,
        }
    }
}

#[cfg(feature = "daemon")]
impl SealingFacts {
    /// Extracts sealing facts from `trust` alone.
    #[must_use]
    pub fn of_trust(trust: &Trust) -> Self {
        Self::of_trust_and_status(trust, false, false)
    }

    /// Extracts sealing facts from `trust` together with Station vault status.
    #[must_use]
    pub fn of_trust_and_status(
        trust: &Trust,
        station_not_certified: bool,
        m_signer_in_registry: bool,
    ) -> Self {
        let unsigned = trust.accepts_unsigned();
        Self {
            unsigned,
            pins_no_root: !unsigned && trust.roots().is_empty(),
            ignore_revocations: !unsigned && trust.ignores_revocations(),
            device_lifetime_max: Seconds::new(trust.device_lifetime_max() as u64),
            uncertified_stations: trust.accepts_uncertified_stations(),
            station_not_certified: !trust.accepts_uncertified_stations() && station_not_certified,
            m_signer_in_registry: !unsigned && m_signer_in_registry,
        }
    }
}

/// The facts about the Universal Exports gateway process.
#[non_exhaustive]
#[derive(Clone, Debug, Default, PartialEq, Eq, coqui_builder::Describe)]
pub struct GatewayFacts {
    /// Shared Station bearer token is accepted (explicitly or because no root is pinned).
    pub shared_station_token_accepted: bool,
    /// Agent-link per-address limits see only a proxy's address (`!own_tls && !address_header`).
    pub agent_link_sees_proxy_address: bool,
    /// `[assistant.pages] public` is enabled with no dedicated `[unex.pages] origin`.
    pub public_pages_on_api_origin: bool,
}

/// The facts about the accepted provider libraries. Each list holds library files or publisher
/// keys, in order.
#[non_exhaustive]
#[derive(Clone, Debug, Default, PartialEq, Eq, coqui_builder::Describe)]
pub struct PluginFacts {
    /// Libraries pinned by a SHA-1 digest.
    pub sha1_pinned: Vec<String>,
    /// Publishers whose signature alone admits a library, with no pin beside it.
    pub publisher_signature_alone: Vec<String>,
    /// Script libraries that may reach other providers through their host.
    pub reaches_other_providers: Vec<String>,
}

impl PluginFacts {
    /// The facts of `pins`.
    #[must_use]
    pub fn of(pins: Option<&PinSet>) -> Self {
        let mut facts = Self::default();
        for library in pins.map_or(&[][..], |pins| &pins.libraries[..]) {
            if library
                .pin
                .is_some_and(|pin| pin.digest() == coqui_peer::Digest::Sha1)
            {
                facts.sha1_pinned.push(library.file.clone());
            }
            if let (Some(publisher), Require::Either) = (library.publisher, library.require) {
                let publisher = publisher.to_string();
                if !facts.publisher_signature_alone.contains(&publisher) {
                    facts.publisher_signature_alone.push(publisher);
                }
            }
            if !library.reach.is_empty() {
                facts.reaches_other_providers.push(library.file.clone());
            }
        }
        facts.publisher_signature_alone.sort();
        facts
    }
}

/// Moment fact for an Operation charge's keeping Agent.
#[non_exhaustive]
#[derive(Clone, Debug, PartialEq, Eq, coqui_builder::Describe)]
pub struct ChargeFacts {
    /// Effective clearance of the Agent keeping an Operation's charge.
    pub keeper_clearance: String,
    /// Each Agent that keeps an Operation's charge at `00` without being posted to that Operation
    /// alone, as `AGENT (keeps operation:CODE, operation:CODE)`: its `00` holds on every Operation
    /// whose ceiling is `00`.
    pub keeper_holds_elsewhere: Vec<String>,
    /// The verification the Station takes up without being asked, as the moment names it: a probe
    /// of a Mission's deliverables when it enters `verifying`, the deliverables it derives, the
    /// claims in its report read against the evidence, and M verifying what no Operation charge
    /// covers.
    pub verifies: Vec<String>,
}

impl Default for ChargeFacts {
    fn default() -> Self {
        Self {
            keeper_clearance: "00".to_owned(),
            keeper_holds_elsewhere: Vec::new(),
            verifies: Vec::new(),
        }
    }
}

/// Moment fact about a runner on a Theater, judged when a Run goes to it.
#[non_exhaustive]
#[derive(Clone, Debug, Default, PartialEq, Eq, coqui_builder::Describe)]
pub struct RunnerFacts {
    /// The runner on a Theater is another build than this Station's own, on the same wire: what
    /// each is. A runner on another wire is refused whatever the policy says, since it cannot
    /// work with this Station.
    pub other_build: Vec<String>,
}

/// Moment fact about an Agent handler's provider, judged when a route is weighed.
#[non_exhaustive]
#[derive(Clone, Debug, Default, PartialEq, Eq, coqui_builder::Describe)]
pub struct HandlerFacts {
    /// A handler whose provider was built before it could be asked whether it holds a Run to a
    /// clearance: the handler and the clearance.
    pub clearance_unknown: Vec<String>,
}

/// Moment fact about the account a Run's route draws on.
#[non_exhaustive]
#[derive(Clone, Debug, Default, PartialEq, Eq, coqui_builder::Describe)]
pub struct RouteFacts {
    /// A route that names no account and holds no credential of its own runs on the login the
    /// harness keeps on the host: the file it reads, for each such route.
    pub ambient_login: Vec<String>,
}

/// Moment fact for a Source, account or sign-in address.
#[non_exhaustive]
#[derive(Clone, Debug, Default, PartialEq, Eq, coqui_builder::Describe)]
pub struct AddressFacts {
    /// Whether the URL embeds a username or password.
    pub has_login: bool,
}

/// Whether `address` carries a userinfo (`user` or `user:pass`) before `@` in its authority.
#[must_use]
pub fn url_has_login(address: &str) -> bool {
    let trimmed = address.trim();
    if let Some((_, rest)) = trimmed.split_once("://") {
        let authority = rest.split(['/', '?', '#']).next().unwrap_or_default();
        return authority.contains('@');
    }
    false
}

/// Moment fact for a grant to a Station's Bohío node: what the grant lets its subject do that
/// reaches beyond reading.
#[non_exhaustive]
#[derive(Clone, Debug, Default, PartialEq, Eq, coqui_builder::Describe)]
pub struct GrantFacts {
    /// The permissions the grant holds that run programs, open sessions, open ways to other
    /// hosts or power the host off (`exec`, `shell`, `session`, `forward.connect`,
    /// `forward.listen`, `power`), in that order.
    pub reaches: Vec<String>,
}

impl GrantFacts {
    /// The permissions that reach beyond reading, in the order the fact lists them.
    pub const REACHING: [&'static str; 6] = [
        "exec",
        "shell",
        "session",
        "forward.connect",
        "forward.listen",
        "power",
    ];

    /// The facts of a grant that allows `allow`.
    #[must_use]
    pub fn of(allow: &[String]) -> Self {
        Self {
            reaches: Self::REACHING
                .iter()
                .filter(|name| allow.iter().any(|held| held == *name))
                .map(|name| (*name).to_owned())
                .collect(),
        }
    }
}

/// Moment fact for a repair of a Station's host: the verb asked for. A profile names the verbs that
/// run without a person and the verbs it allows at all.
#[non_exhaustive]
#[derive(Clone, Debug, Default, PartialEq, Eq, coqui_builder::Describe)]
pub struct RepairFacts {
    /// The verb, as a one-item list, judged by the profile's list of verbs that run without a
    /// person's decision; a verb outside it waits for one.
    pub unattended: Vec<String>,
    /// The verb, as a one-item list, judged by the profile's list of verbs it allows; a verb
    /// outside it is refused.
    pub permitted: Vec<String>,
}

impl RepairFacts {
    /// The verbs a repair of a Station's host may name.
    pub const VERBS: [&'static str; 13] = [
        "status",
        "logs",
        "config-check",
        "restart",
        "exec",
        "read",
        "write",
        "list",
        "terminal",
        "install",
        "rollback",
        "power",
        "account",
    ];

    /// The facts of a repair that does `verb`.
    #[must_use]
    pub fn of(verb: &str) -> Self {
        Self {
            unattended: vec![verb.to_owned()],
            permitted: vec![verb.to_owned()],
        }
    }
}

/// Moment fact for an act of a Station's own charge on its host or on a Theater it manages: the
/// verb asked for. A profile names the verbs that run without a person and the verbs it allows at
/// all, as it does for a repair.
#[non_exhaustive]
#[derive(Clone, Debug, Default, PartialEq, Eq, coqui_builder::Describe)]
pub struct HostFacts {
    /// The verb, as a one-item list, judged by the profile's list of verbs that run without a
    /// person's decision; a verb outside it waits for one.
    pub unattended: Vec<String>,
    /// The verb, as a one-item list, judged by the profile's list of verbs it allows; a verb
    /// outside it is refused.
    pub permitted: Vec<String>,
}

impl HostFacts {
    /// The verbs a Station's charge may name on its host or a Theater.
    pub const VERBS: [&'static str; 5] = ["exec", "read", "write", "list", "terminal"];

    /// The facts of an act that does `verb`.
    #[must_use]
    pub fn of(verb: &str) -> Self {
        Self {
            unattended: vec![verb.to_owned()],
            permitted: vec![verb.to_owned()],
        }
    }
}

/// Moment facts for a Station peer's identity or certificate.
#[non_exhaustive]
#[derive(Clone, Debug, PartialEq, Eq, coqui_builder::Describe)]
pub struct PeerFacts {
    /// Digest algorithm used to pin the peer (`sha256`, `sha384`, `sha512`, `sha1`, `md5`).
    pub pin_digest: String,
    /// Whether the peer's certificate is within its validity dates.
    pub certificate_in_dates: bool,
}

impl Default for PeerFacts {
    fn default() -> Self {
        Self {
            pin_digest: "sha256".to_owned(),
            certificate_in_dates: true,
        }
    }
}

/// The standing facts of a Station: computed with each configuration, judged as the `facts`
/// section of the effective policy.
#[non_exhaustive]
#[derive(Clone, Debug, Default, PartialEq, Eq, coqui_builder::Describe)]
pub struct StationFacts {
    /// About the Agent handlers' providers.
    pub handler: HandlerFacts,
    /// About the secrets.
    pub secrets: SecretFacts,
    /// About Moneypenny.
    pub assistant: AssistantFacts,
    /// About the Operations.
    pub operations: OperationFacts,
    /// About posted Agents.
    pub agents: AgentFacts,
    /// About account pools.
    pub pools: PoolFacts,
    /// About `[unex]` provider configs.
    pub unex: UnexFacts,
    /// About the settings of the providers records chose.
    pub records: RecordFacts,
    /// About sealing trust.
    pub sealing: SealingFacts,
    /// About the Universal Exports gateway process.
    pub gateway: GatewayFacts,
    /// About the provider libraries.
    pub plugins: PluginFacts,
    /// Moment fact about an Operation charge's keeping Agent.
    pub charge: ChargeFacts,
    /// Moment fact about a Source, account or sign-in URL.
    pub address: AddressFacts,
    /// Moment facts about a pinned or connecting peer.
    pub peer: PeerFacts,
    /// Moment fact about a runner on a Theater.
    pub runner: RunnerFacts,
    /// Moment fact about the account a Run's route draws on.
    pub route: RouteFacts,
    /// Moment facts about a grant to a Station's Bohío node.
    pub grant: GrantFacts,
    /// Moment fact about a repair of a Station's host.
    pub repair: RepairFacts,
    /// Moment fact about an act of a Station's charge on its host or a Theater.
    pub host: HostFacts,
}

impl StationFacts {
    /// The facts of a Station running `roster` and `catalog` with `secrets_dir`, on a machine that
    /// is `elevated` or not.
    #[must_use]
    pub fn of(
        roster: &Roster,
        catalog: Option<&LoadoutCatalog>,
        pins: Option<&PinSet>,
        secrets_dir: Option<&Path>,
        elevated: bool,
    ) -> Self {
        Self {
            handler: HandlerFacts::default(),
            secrets: catalog.map_or_else(SecretFacts::default, |catalog| {
                SecretFacts::of(catalog, secrets_dir)
            }),
            assistant: AssistantFacts::of(roster.assistant(), elevated),
            operations: OperationFacts::of(roster),
            agents: AgentFacts::of(roster),
            pools: catalog.map_or_else(PoolFacts::default, PoolFacts::of),
            unex: UnexFacts::default(),
            records: RecordFacts::default(),
            sealing: SealingFacts::default(),
            gateway: GatewayFacts::default(),
            plugins: PluginFacts::of(pins),
            charge: ChargeFacts::default(),
            address: AddressFacts::default(),
            peer: PeerFacts::default(),
            runner: RunnerFacts::default(),
            route: RouteFacts::default(),
            grant: GrantFacts::default(),
            repair: RepairFacts::default(),
            host: HostFacts::default(),
        }
    }

    /// Sets the `secrets` facts, as [`SecretFacts::described`] reads them.
    #[must_use]
    pub fn with_secrets(mut self, secrets: SecretFacts) -> Self {
        self.secrets = secrets;
        self
    }

    /// Sets the `unex` inline-credential facts from `unex`.
    #[must_use]
    pub fn with_unex(mut self, unex: &UnexRecord) -> Self {
        self.unex = UnexFacts::of(unex);
        self
    }

    /// Sets the `records` facts from the provider settings of the records `roster`, `theaters` and `catalog` hold.
    #[must_use]
    pub fn with_record_credentials(
        mut self,
        roster: &Roster,
        theaters: &Theaters,
        catalog: Option<&LoadoutCatalog>,
    ) -> Self {
        self.records = RecordFacts::of(roster, theaters, catalog);
        self
    }

    /// Adds to the `records` facts the credentials `written` names
    /// ([`RecordFacts::written_in_secret_providers`], [`RecordFacts::written_in_records`]), each once.
    #[must_use]
    pub fn with_written_credentials(mut self, written: Vec<String>) -> Self {
        let found = &mut self.records.inline_credentials;
        found.extend(written);
        found.sort_unstable();
        found.dedup();
        self
    }

    /// Sets the `sealing` facts.
    #[must_use]
    pub fn with_sealing(mut self, sealing: SealingFacts) -> Self {
        self.sealing = sealing;
        self
    }

    /// Sets the `gateway` facts.
    #[must_use]
    pub fn with_gateway(mut self, gateway: GatewayFacts) -> Self {
        self.gateway = gateway;
        self
    }

    /// Sets the `pools.inline_credentials` list obtained from loaded account providers.
    #[must_use]
    pub fn with_inline_pool_credentials(mut self, inline: Vec<String>) -> Self {
        self.pools.inline_credentials = inline;
        self
    }
}
