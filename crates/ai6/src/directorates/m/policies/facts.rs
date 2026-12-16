//! The standing facts of a Station's configuration: what AI6 computes from several settings, or
//! from a setting and the machine, that no single key states. A policy judges them as the `facts`
//! section; a list is judged with `items_equal` against the names it should hold (none, in
//! `default`). Facts that only a moment knows (a job being placed, a charge being written, a peer
//! being pinned) are judged when that moment comes.

use std::path::Path;

use crate::directorates::m::assistant::{AssistantSettings, NetworkPolicy};
use crate::directorates::m::roster::Roster;
use crate::directorates::m::web;
use crate::directorates::q::LoadoutCatalog;
use crate::directorates::q::secret_kind::{BUILT_IN, REGISTRY_PROVIDER};
use crate::directorates::registry::bona_fides::{PinSet, Require};

/// What an assistant's network setting reaches, `limited` with no host reaching nothing.
#[non_exhaustive]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, coqui_builder::Describe)]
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
    /// Secret providers that read files from a directory other than the Station's secrets
    /// directory.
    pub providers_outside_secrets_dir: Vec<String>,
    /// Secrets read from a file outside the Station's secrets directory.
    pub outside_secrets_dir: Vec<String>,
    /// Secrets read from the environment, which every process started from the Station inherits,
    /// or written inline in a configuration file.
    pub from_environment_or_inline: Vec<String>,
    /// Secrets that list no `operations`, so a Run of any Operation may be leased them.
    pub served_to_every_operation: Vec<String>,
    /// Green ink secrets any approval target unlocks.
    pub green_ink_unlocked_by_any_target: Vec<String>,
    /// Green ink secrets served from the Station's own files, environment or configuration, whose
    /// lease cannot take the value back.
    pub green_ink_from_station_files: Vec<String>,
}

impl SecretFacts {
    /// The facts of `catalog`, read against the Station's `secrets_dir`.
    #[must_use]
    pub fn of(catalog: &LoadoutCatalog, secrets_dir: Option<&Path>) -> Self {
        let mut facts = Self::default();
        for (name, instance) in catalog.secret_providers() {
            if instance.provider() == "file"
                && let Some(dir) = instance.settings().get_str("dir")
                && secrets_dir.is_none_or(|own| Path::new(dir) != own)
            {
                facts.providers_outside_secrets_dir.push(name.clone());
            }
        }
        for definition in catalog.secrets() {
            let name = definition.name().to_owned();
            let source = definition.source();
            let provider = catalog.provider_of(&source.provider);
            let reference = crate::bootstrap::SecretRef::Provider(
                crate::directorates::q::SecretSource::new(provider, source.key.clone()),
            );
            if reference.weakening().is_some() {
                facts.from_environment_or_inline.push(name.clone());
            }
            let key = Path::new(&source.key);
            if provider == "file"
                && (key.is_absolute()
                    || key
                        .components()
                        .any(|part| matches!(part, std::path::Component::ParentDir)))
            {
                facts.outside_secrets_dir.push(name.clone());
            }
            if definition.green_ink_weakening().is_some() {
                facts.green_ink_unlocked_by_any_target.push(name.clone());
            }
            if definition.operations_weakening().is_some() {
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

/// The facts about Moneypenny's settings.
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
        }
    }
}

/// The facts about the Operations of the roster. Each list holds Operation codenames, in order.
#[non_exhaustive]
#[derive(Clone, Debug, Default, PartialEq, Eq, coqui_builder::Describe)]
pub struct OperationFacts {
    /// Operations whose Missions' web tools reach the hosts a list names from the Station.
    pub web_limited: Vec<String>,
    /// Operations whose Missions' web tools reach every host the Station reaches.
    pub web_open: Vec<String>,
    /// Operations that reach the web and leave out an entry of the default `web_denied`.
    pub web_denied_missing: Vec<String>,
    /// Operations whose safe houses publish work on a rewritten base.
    pub rewritten_base_allowed: Vec<String>,
}

impl OperationFacts {
    /// The facts of the roster's Operations.
    #[must_use]
    pub fn of(roster: &Roster) -> Self {
        let mut facts = Self::default();
        for operation in roster.operations() {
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
        }
        facts.rewritten_base_allowed = roster
            .operations()
            .filter(|operation| operation.workspace.allow_rewritten_base)
            .map(|operation| operation.id.clone())
            .collect();
        facts
    }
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

/// The standing facts of a Station: computed with each configuration, judged as the `facts`
/// section of the effective policy.
#[non_exhaustive]
#[derive(Clone, Debug, Default, PartialEq, Eq, coqui_builder::Describe)]
pub struct StationFacts {
    /// About the secrets.
    pub secrets: SecretFacts,
    /// About Moneypenny.
    pub assistant: AssistantFacts,
    /// About the Operations.
    pub operations: OperationFacts,
    /// About the provider libraries.
    pub plugins: PluginFacts,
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
            secrets: catalog.map_or_else(SecretFacts::default, |catalog| {
                SecretFacts::of(catalog, secrets_dir)
            }),
            assistant: AssistantFacts::of(roster.assistant(), elevated),
            operations: OperationFacts::of(roster),
            plugins: PluginFacts::of(pins),
        }
    }
}
