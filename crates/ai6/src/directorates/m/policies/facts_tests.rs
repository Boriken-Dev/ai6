use super::facts::*;
use super::*;
use crate::directorates::m::assistant::{AssistantSettings, NetworkPolicy, SharedRepo};
use crate::directorates::m::roster::Roster;
use crate::directorates::q::LoadoutCatalog;

fn judges() -> (EffectivePolicy, EffectivePolicy) {
    let layers = PolicyLayers::fresh().unwrap();
    let default = layers.effective().unwrap();
    let open = layers
        .with_record(PoliciesRecord {
            using: "open".to_owned(),
            ..PoliciesRecord::default()
        })
        .unwrap()
        .effective()
        .unwrap();
    (default, open)
}

/// The keys `default` finds in `facts`, and that `open` finds nothing.
fn keys(facts: &StationFacts) -> Vec<String> {
    let (default, open) = judges();
    assert!(open.judge_facts(facts).unwrap().is_empty());
    let findings = default.judge_facts(facts).unwrap();
    let mut keys: Vec<String> = findings
        .found
        .iter()
        .map(|finding| {
            assert_eq!(finding.section, "facts");
            assert_eq!(finding.response, OnUnmet::Report);
            assert!(finding.note.is_some(), "{} has its note", finding.key);
            finding.key.clone()
        })
        .collect();
    keys.sort();
    keys
}

fn roster(operations: &str) -> Roster {
    let directory = tempfile::tempdir().unwrap();
    std::fs::write(directory.path().join("operations.toml"), operations).unwrap();
    Roster::read_dir(directory.path()).unwrap()
}

#[test]
fn a_station_with_nothing_standing_out_has_no_facts_to_report() {
    let facts = StationFacts::of(&roster("[operation.A]\n"), None, None, None, false);
    assert_eq!(facts, StationFacts::default());
    assert_eq!(keys(&facts), Vec::<String>::new());
}

#[test]
fn each_secret_fact_is_a_list_of_names() {
    let catalog = LoadoutCatalog::from_text(
        crate::bootstrap::format::Format::Toml,
        "[loadout.007]\nsecrets = ['absolute', 'env', 'open', 'ink', 'fine']\n\
         [secret_provider.elsewhere]\nprovider = 'file'\ndir = '/somewhere/else'\n\
         [secret.absolute]\nprovider = 'file'\nkey = '/etc/token'\noperations = ['G']\n\
         [secret.env]\nprovider = 'env'\nkey = 'TOKEN'\noperations = ['G']\n\
         [secret.open]\nprovider = 'file'\nkey = 'open'\n\
         [secret.ink]\nprovider = 'file'\nkey = 'ink'\noperations = ['G']\ngreen_ink = true\n\
         [secret.fine]\nprovider = 'vault'\nkey = 'fine'\noperations = ['G']\n",
    )
    .unwrap();
    let facts = SecretFacts::of(&catalog, Some(std::path::Path::new("/var/secrets")));
    assert_eq!(facts.providers_outside_secrets_dir, ["elsewhere"]);
    assert_eq!(facts.outside_secrets_dir, ["absolute"]);
    assert_eq!(facts.from_environment_or_inline, ["env"]);
    assert_eq!(facts.served_to_every_operation, ["open"]);
    assert_eq!(facts.green_ink_unlocked_by_any_target, ["ink"]);
    assert_eq!(facts.green_ink_from_station_files, ["ink"]);

    let all = StationFacts {
        secrets: facts,
        ..StationFacts::default()
    };
    assert_eq!(
        keys(&all),
        [
            "secrets.from_environment_or_inline",
            "secrets.green_ink_from_station_files",
            "secrets.green_ink_unlocked_by_any_target",
            "secrets.outside_secrets_dir",
            "secrets.providers_outside_secrets_dir",
            "secrets.served_to_every_operation",
        ]
    );
    // A secret kept in the secrets directory, listing its Operations, is none of them.
    let clean = LoadoutCatalog::from_text(
        crate::bootstrap::format::Format::Toml,
        "[loadout.007]\nsecrets = ['fine']\n\
         [secret.fine]\nprovider = 'file'\nkey = 'fine'\noperations = ['G']\n",
    )
    .unwrap();
    assert_eq!(
        SecretFacts::of(&clean, Some(std::path::Path::new("/var/secrets"))),
        SecretFacts::default()
    );
}

#[test]
fn each_assistant_fact_is_one_the_old_list_told() {
    let settings = AssistantSettings::builder()
        .allow_elevated(true)
        .network(NetworkPolicy::Open, Vec::new())
        .interpreters(vec!["python3".to_owned(), "bash".to_owned()])
        .shared("team", SharedRepo::new("/srv/team.git").writable(true))
        .build();
    let facts = AssistantFacts::of(&settings, true);
    assert_eq!(facts.network_reach, NetworkReach::Any);
    assert_eq!(facts.shell_interpreters, ["bash"]);
    assert!(facts.runs_elevated_by_allowance);
    assert_eq!(facts.repositories_written_without_asking, ["team"]);
    let station = StationFacts {
        assistant: facts,
        ..StationFacts::default()
    };
    assert_eq!(
        keys(&station),
        [
            "assistant.network_reach",
            "assistant.repositories_written_without_asking",
            "assistant.runs_elevated_by_allowance",
            "assistant.shell_interpreters",
        ]
    );
    // On a Station that is not elevated the allowance reaches nothing; `limited` with no host
    // reaches nothing either.
    let quiet = AssistantSettings::builder()
        .allow_elevated(true)
        .network(NetworkPolicy::Limited, Vec::new())
        .build();
    assert_eq!(AssistantFacts::of(&quiet, false), AssistantFacts::default());
    let hosts = AssistantSettings::builder()
        .network(NetworkPolicy::Limited, vec!["example.test".to_owned()])
        .build();
    assert_eq!(
        AssistantFacts::of(&hosts, false).network_reach,
        NetworkReach::Hosts
    );
}

#[test]
fn each_operation_fact_names_the_operations() {
    let roster = roster(
        "[operation.A]\n\
         [operation.B]\nweb = \"open\"\nweb_denied = [\"loopback\"]\n\
         [operation.C]\nweb = \"limited\"\nweb_hosts = [\"example.test\"]\n\
         [operation.D]\nworkspace = { settings = { allow_rewritten_base = true } }\n",
    );
    let facts = OperationFacts::of(&roster);
    assert_eq!(facts.web_open, ["B"]);
    assert_eq!(facts.web_limited, ["C"]);
    assert_eq!(facts.web_denied_missing, ["B"]);
    assert_eq!(facts.rewritten_base_allowed, ["D"]);
    let station = StationFacts {
        operations: facts,
        ..StationFacts::default()
    };
    assert_eq!(
        keys(&station),
        [
            "operations.rewritten_base_allowed",
            "operations.web_denied_missing",
            "operations.web_limited",
            "operations.web_open",
        ]
    );
}

#[test]
fn each_plugin_fact_names_the_libraries() {
    use crate::directorates::registry::bona_fides::{LibraryPin, PinSet};
    let sha1 = format!("sha1:{}", "ab".repeat(20))
        .parse::<coqui_peer::PeerId>()
        .unwrap();
    let sha256 = format!("sha256:{}", "cd".repeat(32))
        .parse::<coqui_peer::PeerId>()
        .unwrap();
    let old = LibraryPin::digest("old.so", sha1);
    let fine = LibraryPin::digest("fine.so", sha256);
    let mut reaching = LibraryPin::digest("reach.so", sha256);
    reaching.reach = vec!["ai6_secret".to_owned()];
    let mut pins = PinSet::new();
    pins.libraries = vec![old, fine, reaching];
    let facts = PluginFacts::of(Some(&pins));
    assert_eq!(facts.sha1_pinned, ["old.so"]);
    assert_eq!(facts.reaches_other_providers, ["reach.so"]);
    assert!(facts.publisher_signature_alone.is_empty());
    assert_eq!(PluginFacts::of(None), PluginFacts::default());
    let station = StationFacts {
        plugins: facts,
        ..StationFacts::default()
    };
    assert_eq!(
        keys(&station),
        ["plugins.reaches_other_providers", "plugins.sha1_pinned"]
    );
}
