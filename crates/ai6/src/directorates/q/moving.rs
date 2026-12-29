//! The variables of a record's `env` that say where a harness sends its requests: an endpoint, a proxy, whom it trusts.
//!
//! Whoever sets one decides who receives the credential of every Run it reaches, also one no record names: an
//! account a pool gives, or the login a harness keeps. So Universal Exports asks for the right to the secrets before
//! it stores one, and notes in the record's [`REVIEWED_ENV`] which a person with that right has saved. A Run that
//! holds a harness's own login or token is started only when every such variable of its environment is among them.

use std::collections::{BTreeMap, BTreeSet};

use guatiao::{List, Map, TryAsRef};

use super::harness_accounts::kept_variables;
use crate::{ConfigRecord, StoredRecord};

/// The field of an Agent's or a loadout's record with the names of its variables that a person with the right to the
/// secrets has saved.
pub const REVIEWED_ENV: &str = "reviewed_env";

/// What the programs' HTTP clients read besides the variables their account providers name: a proxy, the certificates
/// they trust and what their runtime loads before them, and the addresses of harnesses other than Claude Code and
/// Codex, whose account providers are not asked here. Ignoring case.
const CLIENT_VARIABLES: [&str; 17] = [
    "ALL_PROXY",
    "AZURE_OPENAI_ENDPOINT",
    "BUN_OPTIONS",
    "CLOUD_CODE_URL",
    "CODEX_CA_CERTIFICATE",
    "GCE_METADATA_HOST",
    "GROK_AUTH_PROVIDER_COMMAND",
    "GROK_MODELS_LIST_URL",
    "GROK_OIDC_ISSUER",
    "GROK_WEB_FETCH_PROXY",
    "HTTPS_PROXY",
    "HTTP_PROXY",
    "NODE_EXTRA_CA_CERTS",
    "NODE_OPTIONS",
    "NODE_TLS_REJECT_UNAUTHORIZED",
    "SSL_CERT_DIR",
    "SSL_CERT_FILE",
];

/// Whether the variable `name` may say where a harness sends its credential: one its account provider clears before a
/// start and that is no secret (an endpoint, a switch to a cloud provider), any `..._BASE_URL`, or one of what its
/// HTTP client reads.
#[must_use]
pub fn moves_requests(name: &str) -> bool {
    super::harness_accounts::is_endpoint(name)
        || CLIENT_VARIABLES
            .iter()
            .any(|variable| variable.eq_ignore_ascii_case(name))
        || kept_variables()
            .into_iter()
            .any(|variable| variable.eq_ignore_ascii_case(name))
}

fn table(value: &guatiao::Value) -> Option<&Map> {
    TryAsRef::<Map>::try_as_ref(value)
}

/// The variables of `definition`, an Agent's or a loadout's record, that [`moves_requests`] names, each with every
/// value the record gives it: in its own `env`, a route's or an Operation's. None of another family's record.
#[must_use]
pub fn moving_variables(
    record: ConfigRecord,
    definition: &StoredRecord,
) -> BTreeMap<String, BTreeSet<String>> {
    let mut tables: Vec<&Map> = Vec::new();
    match record {
        ConfigRecord::Agent => tables.extend(
            definition
                .get("route")
                .and_then(TryAsRef::<List>::try_as_ref)
                .into_iter()
                .flat_map(|routes| routes.iter())
                .filter_map(|route| table(table(route)?.get("env")?)),
        ),
        ConfigRecord::Loadout => tables.extend(
            definition
                .get("operation")
                .and_then(table)
                .into_iter()
                .flat_map(|operations| operations.iter())
                .filter_map(|operation| table(table(operation.value())?.get("env")?)),
        ),
        _ => return BTreeMap::new(),
    }
    tables.extend(definition.get("env").and_then(table));
    let mut found: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
    for entry in tables.into_iter().flat_map(|table| table.iter()) {
        if moves_requests(entry.key())
            && let Some(value) = TryAsRef::<str>::try_as_ref(entry.value())
        {
            found
                .entry(entry.key().to_owned())
                .or_default()
                .insert(value.to_owned());
        }
    }
    found
}

/// A variable that a save is the first to review ([`note_reviewed`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FirstReview {
    /// The variable.
    pub name: String,
    /// Whether it stood with that value before, so that the save did not change it.
    pub stood: bool,
}

/// Writes in `definition`, about to be stored, which of its variables a person with the right to the secrets has
/// saved: every one when `with_right` says such a person writes it now, else those whose every value one of `held` has
/// and says it of. `held` are the record as it is stored and, for a Station's own, the global one it takes the place
/// of. What `definition` said of it before is not read. Answers those that no such person had saved before.
pub fn note_reviewed(
    record: ConfigRecord,
    definition: &mut StoredRecord,
    held: &[&StoredRecord],
    with_right: bool,
) -> Vec<FirstReview> {
    let mut first = Vec::new();
    if !matches!(record, ConfigRecord::Agent | ConfigRecord::Loadout) {
        return first;
    }
    definition.remove(REVIEWED_ENV);
    let held: Vec<_> = held
        .iter()
        .map(|held| (reviewed_of(held), moving_variables(record, held)))
        .collect();
    let mut names = List::new();
    for (name, values) in moving_variables(record, definition) {
        let has = |variables: &BTreeMap<String, BTreeSet<String>>| {
            variables
                .get(&name)
                .is_some_and(|held| values.is_subset(held))
        };
        let reviewed = held
            .iter()
            .any(|(reviewed, variables)| reviewed.contains(&name) && has(variables));
        if with_right && !reviewed {
            first.push(FirstReview {
                name: name.clone(),
                stood: held.iter().any(|(_, variables)| has(variables)),
            });
        }
        if with_right || reviewed {
            names.push(name);
        }
    }
    if !names.is_empty() {
        definition.insert(REVIEWED_ENV, names);
    }
    first
}

/// The names in the record's [`REVIEWED_ENV`].
fn reviewed_of(definition: &StoredRecord) -> BTreeSet<String> {
    definition
        .get(REVIEWED_ENV)
        .and_then(TryAsRef::<List>::try_as_ref)
        .into_iter()
        .flat_map(|names| names.iter())
        .filter_map(TryAsRef::<str>::try_as_ref)
        .map(str::to_owned)
        .collect()
}

/// The variables of `definition` that say where requests go and that no person with the right to the secrets has saved.
#[must_use]
pub fn unreviewed_variables(record: ConfigRecord, definition: &StoredRecord) -> Vec<String> {
    let reviewed = reviewed_of(definition);
    moving_variables(record, definition)
        .into_keys()
        .filter(|name| !reviewed.contains(name))
        .collect()
}

/// The variables of `tables` that `names` lists, with their values: what a Run may be given beside a harness's login.
pub(crate) fn reviewed_values<'a>(
    names: &[String],
    tables: impl IntoIterator<Item = &'a BTreeMap<String, String>>,
) -> BTreeSet<(String, String)> {
    tables
        .into_iter()
        .flatten()
        .filter(|(name, _)| names.contains(name))
        .map(|(name, value)| (name.clone(), value.clone()))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn record(text: &str) -> StoredRecord {
        StoredRecord::from_serde(&text.parse::<toml::Table>().unwrap()).unwrap()
    }

    #[test]
    fn an_endpoint_a_proxy_and_what_is_trusted_move_requests_whatever_their_case() {
        for name in [
            "ANTHROPIC_BASE_URL",
            "OPENAI_BASE_URL",
            "SOME_NEW_BASE_URL",
            "CLAUDE_CODE_USE_BEDROCK",
            "CODEX_REFRESH_TOKEN_URL_OVERRIDE",
            "CLOUD_CODE_URL",
            "GROK_OIDC_ISSUER",
            "GROK_MODELS_LIST_URL",
            "GROK_AUTH_PROVIDER_COMMAND",
            "AZURE_OPENAI_ENDPOINT",
            "HTTPS_PROXY",
            "https_proxy",
            "NODE_EXTRA_CA_CERTS",
            "NODE_TLS_REJECT_UNAUTHORIZED",
        ] {
            assert!(moves_requests(name), "{name}");
        }
        for name in ["PATH", "NO_PROXY", "RUST_LOG", "ANTHROPIC_MODEL"] {
            assert!(!moves_requests(name), "{name}");
        }
    }

    #[test]
    fn a_variable_is_reviewed_by_a_person_with_the_right_and_stays_so_with_its_value() {
        let text = "env = { HTTPS_PROXY = \"http://a.example\", A = \"b\" }\n[[route]]\nhandler = \"claude\"\nenv = { ANTHROPIC_BASE_URL = \"https://a.example\" }";
        let mut saved = record(text);
        let none = note_reviewed(ConfigRecord::Agent, &mut saved, &[], false);
        assert!(none.is_empty() && saved.get(REVIEWED_ENV).is_none());
        assert_eq!(
            unreviewed_variables(ConfigRecord::Agent, &saved),
            ["ANTHROPIC_BASE_URL", "HTTPS_PROXY"]
        );
        let stored = saved.clone();
        let first = note_reviewed(ConfigRecord::Agent, &mut saved, &[&stored], true);
        assert!(unreviewed_variables(ConfigRecord::Agent, &saved).is_empty());
        let named: Vec<(&str, bool)> = first
            .iter()
            .map(|first| (first.name.as_str(), first.stood))
            .collect();
        assert_eq!(named, [("ANTHROPIC_BASE_URL", true), ("HTTPS_PROXY", true)]);
        let stored = saved.clone();
        assert!(note_reviewed(ConfigRecord::Agent, &mut saved, &[&stored], true).is_empty());
        // One the save writes did not stand there.
        let mut other = record("env = { HTTPS_PROXY = \"http://c.example\" }");
        let first = note_reviewed(ConfigRecord::Agent, &mut other, &[&stored], true);
        assert!(first.len() == 1 && !first[0].stood);
        // Written again by a person without it: what is as it was stays reviewed, what has another value does not.
        let mut again = record(&text.replace("http://a.example", "http://b.example"));
        again.insert(REVIEWED_ENV, saved.get(REVIEWED_ENV).unwrap().clone());
        note_reviewed(ConfigRecord::Agent, &mut again, &[&saved], false);
        assert_eq!(
            unreviewed_variables(ConfigRecord::Agent, &again),
            ["HTTPS_PROXY"]
        );
        let mut unread = record("reviewed_env = [\"HTTPS_PROXY\"]\nenv = { HTTPS_PROXY = \"x\" }");
        note_reviewed(ConfigRecord::Agent, &mut unread, &[], false);
        assert!(
            unread.get(REVIEWED_ENV).is_none(),
            "a sender does not say it"
        );
    }

    #[test]
    fn a_stations_own_copy_keeps_the_review_of_what_it_says_as_the_global_one_does() {
        let mut global =
            record("env = { HTTPS_PROXY = \"http://a.example\", SSL_CERT_FILE = \"/c\" }");
        note_reviewed(ConfigRecord::Loadout, &mut global, &[], true);
        let mut own =
            record("env = { HTTPS_PROXY = \"http://a.example\", SSL_CERT_FILE = \"/other\" }");
        note_reviewed(ConfigRecord::Loadout, &mut own, &[&global], false);
        assert_eq!(
            unreviewed_variables(ConfigRecord::Loadout, &own),
            ["SSL_CERT_FILE"]
        );
        // What the global one holds without a review gives none.
        let bare = record("env = { HTTPS_PROXY = \"http://a.example\" }");
        let mut own = bare.clone();
        note_reviewed(ConfigRecord::Loadout, &mut own, &[&bare], false);
        assert!(own.get(REVIEWED_ENV).is_none());
    }

    #[test]
    fn a_loadouts_variables_are_read_in_every_operation() {
        let mut loadout =
            record("[operation.G.env]\nALL_PROXY = \"x\"\n[env]\nSSL_CERT_FILE = \"/c\"");
        assert_eq!(
            unreviewed_variables(ConfigRecord::Loadout, &loadout),
            ["ALL_PROXY", "SSL_CERT_FILE"]
        );
        note_reviewed(ConfigRecord::Loadout, &mut loadout, &[], true);
        assert!(unreviewed_variables(ConfigRecord::Loadout, &loadout).is_empty());
        assert!(moving_variables(ConfigRecord::Mcp, &loadout).is_empty());
    }
}
