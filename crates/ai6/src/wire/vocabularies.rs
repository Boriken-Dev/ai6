//! The words Outer Office offers and names, each list declared once: `GET /v1/user/schemas` serves
//! them as guatiao enum schemas, and the app carries the lists of the version it was built with
//! (`clients/outer-office/lib/wire/vocabularies.g.dart`) for a gateway that serves none.
//!
//! A list whose words are an enum's is read from that enum's schema, so a new variant is in it.

use guatiao::schema::{DocError, KindBuilder, SchemaDoc};
use guatiao::{Schema, Value};
use serde::Serialize;

use super::app_routes::STATES;
use super::station_host::REPAIR_VERBS;
use crate::BriefState;
use crate::directorates::m::access::{ACTIONS, OPERATION_ACTIONS, STATION_ACTIONS};
use crate::directorates::m::config::ConfigRecord;
use crate::directorates::m::mission::MissionState;
use crate::directorates::m::records::schema_as_json;
use crate::directorates::m::roster::ClearanceLevel;
use crate::directorates::m::scorecard::Judgment;
use crate::directorates::q::harness_kinds;
use crate::directorates::registry::assessments::{Confidence, Likelihood, OUTCOMES};
use crate::directorates::registry::reports::{FILERS, KNOWN_KINDS, ReportState};

/// The record route kinds gated by `config.read` and `config.manage` on `config:<family>`, and the
/// family each names.
pub const CONFIG_KINDS: [(&str, ConfigRecord); 17] = [
    ("station", ConfigRecord::Station),
    ("plugins", ConfigRecord::Plugin),
    ("tls", ConfigRecord::Tls),
    ("cables", ConfigRecord::Cables),
    ("unex", ConfigRecord::Unex),
    ("charges", ConfigRecord::Charge),
    ("registry", ConfigRecord::Registry),
    ("cache", ConfigRecord::Cache),
    ("theaters", ConfigRecord::Theater),
    ("loadouts", ConfigRecord::Loadout),
    ("sandboxes", ConfigRecord::Sandbox),
    ("mcps", ConfigRecord::Mcp),
    ("overlays", ConfigRecord::Overlay),
    ("secrets", ConfigRecord::Secret),
    ("secret_providers", ConfigRecord::SecretProvider),
    ("pools", ConfigRecord::Pool),
    ("policies", ConfigRecord::Policies),
];

/// The record route kinds gated by `roster.read` and `roster.manage` on `config:roster`.
pub const ROSTER_KINDS: [(&str, ConfigRecord); 8] = [
    ("operations", ConfigRecord::Operation),
    ("agents", ConfigRecord::Agent),
    ("roles", ConfigRecord::Role),
    ("fragments", ConfigRecord::Fragment),
    ("covers", ConfigRecord::Cover),
    ("reviews", ConfigRecord::Review),
    ("assistant", ConfigRecord::Assistant),
    ("roster", ConfigRecord::Roster),
];

/// The states a filed brief can be in, in the order a person is offered them.
const BRIEF_STATES: [&str; 5] = [
    BriefState::New.as_str(),
    BriefState::Held.as_str(),
    BriefState::Claimed.as_str(),
    BriefState::Done.as_str(),
    BriefState::Failed.as_str(),
];

/// What a Report can be assessed as, in the order a person is offered them.
const VERDICTS: [(&str, &str); 8] = [
    ("mission", "Mission"),
    ("duplicate", "Duplicate"),
    ("related", "Related"),
    ("no_action", "No action"),
    ("awaiting", "Awaiting an answer"),
    ("later", "Later"),
    ("decision", "Decision"),
    ("accepted", "Accepted"),
];

/// The kinds of subject a compartment reads in.
const READ_IN_SUBJECTS: [(&str, &str); 6] = [
    ("operation", "An Operation"),
    ("mission", "A Mission"),
    ("agent", "An Agent"),
    ("group", "A group of people"),
    ("person", "A person"),
    ("account", "An account"),
];

/// A person's word for one record of a family.
fn record_name(record: ConfigRecord) -> &'static str {
    match record {
        ConfigRecord::Operation => "Operation",
        ConfigRecord::Agent => "Agent",
        ConfigRecord::Role => "Role",
        ConfigRecord::Fragment => "Policy text",
        ConfigRecord::Assistant => "Moneypenny's settings",
        ConfigRecord::Cover => "Cover policy",
        ConfigRecord::Theater => "Theater",
        ConfigRecord::Loadout => "Loadout",
        ConfigRecord::Sandbox => "Sandbox profile",
        ConfigRecord::Mcp => "MCP server",
        ConfigRecord::Overlay => "Overlay",
        ConfigRecord::Secret => "Secret",
        ConfigRecord::SecretProvider => "Secret provider",
        ConfigRecord::Pool => "Account pool",
        ConfigRecord::Cables => "Cable relay",
        ConfigRecord::Plugin => "Provider library",
        ConfigRecord::Station => "Station settings",
        ConfigRecord::Tls => "TLS policy",
        ConfigRecord::Access => "Access policy",
        ConfigRecord::OperationAccess => "Operation's access policy",
        ConfigRecord::Unex => "Universal Exports settings",
        ConfigRecord::Roster => "Roster settings",
        ConfigRecord::Compartment => "Compartment",
        ConfigRecord::Review => "Review policy",
        ConfigRecord::Charge => "Charge",
        ConfigRecord::Registry => "Registry limits",
        ConfigRecord::Cache => "Prompt cache lifetimes",
        ConfigRecord::Policies => "Settings policies",
    }
}

/// A person's words for what one run came to, after a count of them.
fn judgment_words(word: &str) -> String {
    match word {
        "budget_stop" => "budget stops",
        "parked" => "parked by a limit",
        "lost" => "lost with a Station",
        "handed_off" => "handed to another",
        "withdrawn" => "withdrawn by a person",
        "unrecorded" => "no outcome recorded",
        _ => return word.replace('_', " "),
    }
    .to_owned()
}

/// Whether a Mission in `state` may have a live Run to attach to.
fn live(state: MissionState) -> bool {
    use MissionState::{Blocked, Stalled, Working};
    matches!(state, Working | Blocked | Stalled)
}

/// Whether a Mission in `state` has stopped short of an end and is for a person to look at.
fn wants_a_person(state: MissionState) -> bool {
    use MissionState::{Blocked, Held, Quarantined, Stalled, Verifying};
    matches!(state, Blocked | Stalled | Quarantined | Held | Verifying)
}

/// `word` as a label: its underscores are spaces and its first letter is a capital.
fn spelled(word: &str) -> String {
    let words = word.replace('_', " ");
    let mut letters = words.chars();
    letters
        .next()
        .map(|first| first.to_ascii_uppercase().to_string() + letters.as_str())
        .unwrap_or_default()
}

/// The words of an enum, in its order, as its schema declares them.
pub(crate) fn words_of<T: Schema>() -> Result<Vec<String>, DocError> {
    let schema = SchemaDoc::of::<T>()?;
    let listed = schema.extra("enum").map(<&[Value]>::try_from);
    Ok(listed
        .and_then(Result::ok)
        .unwrap_or_default()
        .iter()
        .filter_map(|word| <&str>::try_from(word).ok().map(str::to_owned))
        .collect())
}

/// Words with a label each; a label that is the word is left out of the schema.
type Labelled = Vec<(String, String)>;

fn plain<S: AsRef<str>>(words: impl IntoIterator<Item = S>) -> Labelled {
    labelled(words, str::to_owned)
}

fn labelled<S: AsRef<str>>(
    words: impl IntoIterator<Item = S>,
    label: impl Fn(&str) -> String,
) -> Labelled {
    words
        .into_iter()
        .map(|word| (word.as_ref().to_owned(), label(word.as_ref())))
        .collect()
}

fn pairs(words: &[(&str, &str)]) -> Labelled {
    words
        .iter()
        .map(|(word, label)| ((*word).to_owned(), (*label).to_owned()))
        .collect()
}

fn records(
    kinds: impl IntoIterator<Item = (&'static str, ConfigRecord)>,
    label: fn(ConfigRecord) -> &'static str,
) -> Labelled {
    kinds
        .into_iter()
        .map(|(kind, record)| (kind.to_owned(), label(record).to_owned()))
        .collect()
}

/// The clearances with the labels a person chooses them by.
fn clearances() -> Result<Labelled, DocError> {
    let schema = SchemaDoc::of::<ClearanceLevel>()?;
    let labels = schema
        .extra("x-enum-labels")
        .and_then(guatiao::TryAsRef::<guatiao::Map>::try_as_ref);
    Ok(labelled(words_of::<ClearanceLevel>()?, |word| {
        labels
            .and_then(|labels| labels.get(word))
            .and_then(|label| <&str>::try_from(label).ok())
            .unwrap_or(word)
            .to_owned()
    }))
}

/// One list of words: its name, what it is, and its words with their labels.
struct Vocabulary {
    name: &'static str,
    about: &'static str,
    words: Labelled,
}

impl Vocabulary {
    fn schema(&self) -> Result<SchemaDoc, DocError> {
        let choices: Vec<(&str, &str)> = self
            .words
            .iter()
            .map(|(word, label)| (word.as_str(), label.as_str()))
            .collect();
        let mut schema = SchemaDoc::from_kind(KindBuilder::enumeration(&choices))?;
        schema.set_description(Some(self.about));
        Ok(schema)
    }
}

fn all() -> Result<Vec<Vocabulary>, DocError> {
    let served = || ROSTER_KINDS.into_iter().chain(CONFIG_KINDS);
    let states = words_of::<MissionState>()?;
    let of_states = |holds: fn(MissionState) -> bool| {
        plain(
            states
                .iter()
                .filter(|word| ai6_diptel::from_word(word).is_some_and(holds)),
        )
    };
    let list = |name, about, words| Vocabulary { name, about, words };
    Ok(vec![
        list(
            "actions",
            "Every action an access role can hold.",
            plain(ACTIONS),
        ),
        list(
            "operation_actions",
            "The actions that mean something on an Operation: what a role bound there can hold.",
            plain(OPERATION_ACTIONS),
        ),
        list(
            "station_actions",
            "The actions that mean something on a Station.",
            plain(STATION_ACTIONS),
        ),
        list(
            "board_states",
            "The states of a Mission or Run on the board, in the board's order.",
            plain(STATES),
        ),
        list(
            "mission_states",
            "Every state a Mission can be in.",
            plain(&states),
        ),
        list(
            "ended_states",
            "The states in which a Mission is over.",
            of_states(MissionState::is_over),
        ),
        list(
            "live_states",
            "The states in which a Mission may have a live Run to attach to.",
            of_states(live),
        ),
        list(
            "attention_states",
            "The states in which a Mission has not ended and is for a person to look at.",
            of_states(wants_a_person),
        ),
        list(
            "retry_states",
            "The states from which a retry queues a Mission's next Run.",
            of_states(MissionState::takes_retry),
        ),
        list(
            "resume_states",
            "The states in which a Mission's Run can be resumed.",
            of_states(MissionState::takes_resume),
        ),
        list(
            "interrupt_states",
            "The states in which a Mission's Run can be interrupted.",
            of_states(MissionState::takes_interrupt),
        ),
        list(
            "verdict_states",
            "The states of a Run with an outcome to check and to give a verdict on.",
            of_states(MissionState::takes_verdict),
        ),
        list(
            "open_brief_states",
            "The states of a filed brief whose work has not ended.",
            plain(
                BRIEF_STATES
                    .into_iter()
                    .filter(|state| !matches!(*state, "done" | "failed")),
            ),
        ),
        list(
            "brief_states",
            "The states of a filed brief, which the search of Missions takes.",
            labelled(BRIEF_STATES, |state| {
                if state == "new" {
                    "Queued".to_owned()
                } else {
                    spelled(state)
                }
            }),
        ),
        list(
            "scorecard_judgments",
            "What a scorecard says a run came to, in the order it lists them.",
            labelled(words_of::<Judgment>()?, judgment_words),
        ),
        list(
            "account_kinds",
            "The kinds of account a harness keeps itself, which take no provider and no settings.",
            plain(harness_kinds()),
        ),
        list(
            "report_states",
            "Where a Report stands, in the order it moves through them.",
            labelled(words_of::<ReportState>()?, spelled),
        ),
        list(
            "report_likelihoods",
            "The probability yardstick, least to most likely, each with its band.",
            labelled(words_of::<Likelihood>()?, |word| {
                word.parse::<Likelihood>().map_or_else(
                    |_| word.to_owned(),
                    |likelihood| format!("{} ({})", likelihood.words(), likelihood.band()),
                )
            }),
        ),
        list(
            "report_confidences",
            "How sure an assessor is of its own judgement.",
            plain(words_of::<Confidence>()?),
        ),
        list(
            "report_verdicts",
            "What a Report can be assessed as.",
            pairs(&VERDICTS),
        ),
        list(
            "report_outcomes",
            "How a Report closes.",
            labelled(OUTCOMES, spelled),
        ),
        list(
            "report_kinds",
            "The kinds of Report that hold what AI6 knows.",
            labelled(KNOWN_KINDS, spelled),
        ),
        list(
            "station_repair_verbs",
            "What a person can ask of a Station's host, in order.",
            plain(REPAIR_VERBS),
        ),
        list(
            "report_filers",
            "Who or what can file a Report.",
            pairs(&FILERS),
        ),
        list(
            "clearances",
            "How far an Agent may act, lowest first.",
            clearances()?,
        ),
        list(
            "record_kinds",
            "The kinds of configuration record the record routes serve, and what one is called.",
            records(served(), record_name),
        ),
        list(
            "station_record_kinds",
            "The kinds of record a Station may have of its own.",
            plain(
                served()
                    .filter(|(_, record)| record.station_scoped())
                    .map(|(kind, _)| kind),
            ),
        ),
        list(
            "config_record_kinds",
            "The kinds of record whose rights are config.read and config.manage on their family.",
            plain(CONFIG_KINDS.into_iter().map(|(kind, _)| kind)),
        ),
        list(
            "record_tables",
            "The kinds of record, each with the table a configuration file holds it in.",
            records(
                served().chain([("compartments", ConfigRecord::Compartment)]),
                ConfigRecord::name,
            ),
        ),
        list(
            "read_in_subjects",
            "Who or what a compartment reads in.",
            pairs(&READ_IN_SUBJECTS),
        ),
    ])
}

/// A vocabulary's schema, or that of all of them, as the gateway answers it.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(transparent)]
pub struct VocabularySchema(#[serde(serialize_with = "schema_as_json")] SchemaDoc);

/// Every vocabulary, as one object schema with a property for each.
///
/// # Errors
///
/// When a list does not make a schema.
pub fn vocabularies() -> Result<VocabularySchema, DocError> {
    let mut object = SchemaDoc::new();
    object.set_extra("type", "object")?;
    for vocabulary in all()? {
        object.insert_property(vocabulary.name, vocabulary.schema()?, false);
    }
    Ok(VocabularySchema(object))
}

/// The vocabulary named `name`, as an enum schema; `None` when there is none.
///
/// # Errors
///
/// When the list does not make a schema.
pub fn vocabulary(name: &str) -> Result<Option<VocabularySchema>, DocError> {
    all()?
        .into_iter()
        .find(|vocabulary| vocabulary.name == name)
        .map(|vocabulary| vocabulary.schema().map(VocabularySchema))
        .transpose()
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;
    use crate::directorates::registry::assessments::{Verdict, VerdictParts};

    fn words(name: &str) -> Vec<String> {
        all()
            .unwrap()
            .into_iter()
            .find(|vocabulary| vocabulary.name == name)
            .unwrap()
            .words
            .into_iter()
            .map(|(word, _)| word)
            .collect()
    }

    fn served(name: &str) -> serde_json::Value {
        serde_json::to_value(vocabulary(name).unwrap().unwrap()).unwrap()
    }

    #[test]
    fn each_vocabulary_is_a_list_of_distinct_words_under_its_own_name() {
        let together = serde_json::to_value(vocabularies().unwrap()).unwrap();
        let lists = all().unwrap();
        assert_eq!(
            together["properties"].as_object().unwrap().len(),
            lists.len()
        );
        for list in lists {
            let name = list.name;
            assert!(!list.words.is_empty(), "{name}");
            let mut distinct = words(name);
            distinct.sort();
            distinct.dedup();
            assert_eq!(distinct.len(), list.words.len(), "{name}");
            let one = served(name);
            assert_eq!(one, together["properties"][name], "{name}");
            assert_eq!(one["type"], "string", "{name}");
            assert_eq!(one["enum"], json!(words(name)), "{name}");
        }
        assert!(vocabulary("nothing").unwrap().is_none());
    }

    #[test]
    fn a_label_is_beside_its_word_and_left_out_when_it_is_the_word() {
        assert_eq!(
            served("report_likelihoods")["x-enum-labels"]["remote_chance"],
            "remote chance (under 5%)"
        );
        let clearances = served("clearances");
        assert_eq!(clearances["enum"], json!(["desk", "field", "00"]));
        assert_eq!(
            clearances["x-enum-labels"]["desk"],
            "Desk: reads and reports"
        );
        let actions = served("actions");
        assert!(actions.get("x-enum-labels").is_none(), "{actions}");
    }

    #[test]
    fn the_states_of_each_list_are_states_of_a_mission() {
        let known = words("mission_states");
        for name in [
            "board_states",
            "ended_states",
            "live_states",
            "attention_states",
            "retry_states",
            "resume_states",
            "interrupt_states",
            "verdict_states",
        ] {
            for state in words(name) {
                assert!(known.contains(&state), "{name}: {state}");
            }
        }
        let board = words("board_states");
        let missing: Vec<&String> = known
            .iter()
            .filter(|state| !board.contains(state))
            .collect();
        assert_eq!(missing, ["blown"]);
    }

    #[test]
    fn the_words_of_a_verdict_and_of_a_subject_are_those_that_parse() {
        for (word, _) in VERDICTS {
            let refused = Verdict::parse(word, &VerdictParts::default(), 0.0).err();
            assert!(
                refused.is_none_or(|why| !why.starts_with("an assessment is")),
                "{word}"
            );
        }
        for (kind, _) in READ_IN_SUBJECTS {
            assert!(
                crate::ReadInSubject::parse(&format!("{kind}:x")).is_some(),
                "{kind}"
            );
        }
    }

    #[test]
    fn a_record_kind_is_the_family_its_route_names() {
        for (kind, record) in ROSTER_KINDS.into_iter().chain(CONFIG_KINDS) {
            assert_eq!(
                crate::directorates::m::config::family_of_kind(kind),
                Some(record),
                "{kind}"
            );
        }
    }
}
