//! The shared memory tools' contract at AI6's MCP edge: what the five tools `memory_search`,
//! `memory_read`, `memory_write`, `memory_forget` and `memory_versions` answer and how they
//! refuse, the hidden characters a write may not hold, and the block of summaries a new
//! conversation starts with.
//!
//! Every successful result is one value in canonical JSON (compact, members in the order of the
//! structs here, `<` as `<`) inside the host's fence, and a refusal is one unfenced JSON
//! object with an `error` code and a `message`. Who may do what, and where it is kept, is
//! [`ai6::directorates::m::knowledge`]: Reports are the store underneath.

use std::collections::BTreeMap;

use ai6::directorates::m::knowledge::{KnowledgeDiff, KnowledgeRefusal};
use ai6::directorates::registry::reports::{Report, ReportScope};
use icu_properties::CodePointSetData;
use icu_properties::props::ExtendedPictographic;
use serde::Serialize;

use super::tools::Outcome;

pub(crate) const SEARCH: &str = "memory_search";
pub(crate) const READ: &str = "memory_read";
pub(crate) const WRITE: &str = "memory_write";
pub(crate) const FORGET: &str = "memory_forget";
pub(crate) const VERSIONS: &str = "memory_versions";

/// What `<ai6-data>` says of a cut result.
const CUT_NOTE: &str = "\n... (cut: the result was longer; narrow the request)";

/// The host's choices: the fence's element name, the scope names it accepts, and where a new
/// memory goes.
#[derive(Debug, Clone)]
pub(crate) struct Host {
    /// The fence's element name.
    pub(crate) fence: String,
    /// Scope names that stand for another scope, as `person` stands for the person's own.
    pub(crate) aliases: BTreeMap<String, ReportScope>,
    /// Where a new memory goes when no scope is named.
    pub(crate) default_scope: ReportScope,
    /// Characters a result may hold before it is cut.
    pub(crate) result_chars: ai6::Limit,
    /// What the build ships and everyone reads (guides), searched with the stored memories.
    pub(crate) shipped: Vec<Report>,
}

impl Host {
    /// The host of the person `id`: `person` names their own memory, which is the default.
    pub(crate) fn of_person(id: &str, result_chars: ai6::Limit) -> Self {
        let own = ReportScope::Person(id.to_owned());
        Self {
            fence: "ai6-data".to_owned(),
            aliases: BTreeMap::from([("person".to_owned(), own.clone())]),
            default_scope: own,
            result_chars,
            shipped: ai6::directorates::m::guides::built_in().to_vec(),
        }
    }

    /// The scope `text` names, or why it names none.
    pub(crate) fn resolve(&self, text: &str) -> Result<ReportScope, String> {
        if let Some(scope) = self.aliases.get(text) {
            return Ok(scope.clone());
        }
        text.parse::<ReportScope>().map_err(|_| {
            format!("{text:?} is not a scope: person, person:ID, operation:ID or global")
        })
    }
}

/// `value` as canonical JSON: compact, and every `<` escaped so nothing in it can close the
/// fence.
pub(crate) fn canonical(value: &(impl Serialize + ?Sized)) -> String {
    serde_json::to_string(value)
        .unwrap_or_default()
        .replace('<', "\\u003c")
}

/// `value` fenced as data for the tool `tool`, cut past `chars` characters.
pub(crate) fn fence(
    name: &str,
    tool: &str,
    value: &(impl Serialize + ?Sized),
    chars: ai6::Limit,
) -> String {
    let mut body = canonical(value);
    if !chars.allows(body.chars().count()) {
        body = body.chars().take(chars.or_max()).collect();
        body.push_str(CUT_NOTE);
    }
    format!("<{name} tool=\"{tool}\">\n{body}\n</{name}>")
}

/// The Unix milliseconds of a time in seconds.
pub(crate) fn millis(seconds: f64) -> i64 {
    (seconds * 1000.0).round() as i64
}

/// A memory in a search: never its text.
#[derive(Serialize)]
pub(crate) struct Brief {
    id: String,
    scope: String,
    kind: String,
    title: String,
    summary: Option<String>,
    topics: Vec<String>,
    revision: u64,
    updated_ms: i64,
    exposed: bool,
}

impl Brief {
    pub(crate) fn of(report: &Report) -> Self {
        Self {
            id: report.id.clone(),
            scope: report.scope.to_string(),
            kind: report.kind.clone(),
            title: report.title.clone(),
            summary: report.summary.clone(),
            topics: report.topics.clone(),
            revision: report.revision,
            updated_ms: millis(report.updated),
            exposed: !report.exposures.is_empty(),
        }
    }
}

/// What `memory_search` answers.
#[derive(Serialize)]
pub(crate) struct Found {
    pub(crate) memories: Vec<Brief>,
    pub(crate) total: usize,
}

/// What `memory_read` answers: the whole record.
#[derive(Serialize)]
pub(crate) struct Record {
    id: String,
    scope: String,
    kind: String,
    title: String,
    summary: Option<String>,
    topics: Vec<String>,
    text: String,
    revision: u64,
    created_ms: i64,
    updated_ms: i64,
    updated_by: Option<String>,
    exposed: bool,
    exposures: Vec<String>,
}

impl Record {
    pub(crate) fn of(report: &Report) -> Self {
        Self {
            id: report.id.clone(),
            scope: report.scope.to_string(),
            kind: report.kind.clone(),
            title: report.title.clone(),
            summary: report.summary.clone(),
            topics: report.topics.clone(),
            text: report.text.clone(),
            revision: report.revision,
            created_ms: millis(report.created),
            updated_ms: millis(report.updated),
            updated_by: report.updated_by.clone(),
            exposed: !report.exposures.is_empty(),
            exposures: report.exposures.clone(),
        }
    }
}

/// One prior revision in `memory_versions`.
#[derive(Serialize)]
struct Prior {
    revision: u64,
    title: String,
    summary: Option<String>,
    topics: Vec<String>,
    text: String,
    updated_ms: i64,
    updated_by: Option<String>,
    exposed: bool,
    exposures: Vec<String>,
}

/// What `memory_versions` answers: the current revision and the kept prior ones, newest first.
#[derive(Serialize)]
pub(crate) struct Versions {
    id: String,
    revision: u64,
    versions: Vec<Prior>,
}

impl Versions {
    pub(crate) fn of(current: &Report, prior: &[Report]) -> Self {
        Self {
            id: current.id.clone(),
            revision: current.revision,
            versions: prior
                .iter()
                .map(|version| Prior {
                    revision: version.revision,
                    title: version.title.clone(),
                    summary: version.summary.clone(),
                    topics: version.topics.clone(),
                    text: version.text.clone(),
                    updated_ms: millis(version.updated),
                    updated_by: version.updated_by.clone(),
                    exposed: !version.exposures.is_empty(),
                    exposures: version.exposures.clone(),
                })
                .collect(),
        }
    }
}

/// What a write or forget answers.
#[derive(Serialize)]
#[serde(untagged)]
pub(crate) enum Changed {
    Kept {
        outcome: &'static str,
        id: String,
        scope: String,
        revision: u64,
    },
    Proposed {
        outcome: &'static str,
        proposal: String,
        id: Option<String>,
        scope: String,
    },
    Gone {
        outcome: &'static str,
        id: String,
    },
}

impl Changed {
    pub(crate) fn kept(report: &Report) -> Self {
        Self::Kept {
            outcome: "kept",
            id: report.id.clone(),
            scope: report.scope.to_string(),
            revision: report.revision,
        }
    }

    pub(crate) fn proposed(proposal: &Report) -> Self {
        Self::Proposed {
            outcome: "proposed",
            proposal: proposal.id.clone(),
            id: proposal
                .proposes
                .as_ref()
                .map(|target| target.target.clone()),
            scope: proposal.scope.to_string(),
        }
    }

    pub(crate) fn forgotten(report: &Report) -> Self {
        Self::Gone {
            outcome: "forgotten",
            id: report.id.clone(),
        }
    }

    pub(crate) fn retired(report: &Report) -> Self {
        Self::Gone {
            outcome: "retired",
            id: report.id.clone(),
        }
    }
}

/// A refusal: one JSON object, never fenced.
#[derive(Serialize)]
struct Refusal<'a> {
    error: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    at: Option<&'a str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    code_point: Option<&'a str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    revision: Option<u64>,
    message: &'a str,
}

fn refused(
    error: &'static str,
    at: Option<&str>,
    code_point: Option<&str>,
    revision: Option<u64>,
    message: &str,
) -> Outcome {
    Outcome::error(canonical(&Refusal {
        error,
        at,
        code_point,
        revision,
        message,
    }))
}

/// The refusal `invalid`, saying `message`.
pub(crate) fn invalid(message: &str) -> Outcome {
    refused("invalid", None, None, None, message)
}

/// The refusal `forbidden`, saying `message`.
pub(crate) fn forbidden(message: &str) -> Outcome {
    refused("forbidden", None, None, None, message)
}

/// The refusal `full`, saying `message`.
pub(crate) fn full(message: &str) -> Outcome {
    refused("full", None, None, None, message)
}

/// The refusal `failed`, saying `message`.
pub(crate) fn failed(message: &str) -> Outcome {
    refused("failed", None, None, None, message)
}

/// What a refused call answers. A memory the caller may not read answers as one that is not
/// there, whichever it is. `forgetting` words a stale refusal for a forget.
pub(crate) fn refusal(refusal: &KnowledgeRefusal, forgetting: bool) -> Outcome {
    match refusal {
        KnowledgeRefusal::Missing => {
            refused("not_found", None, None, None, "There is no such memory.")
        }
        KnowledgeRefusal::Forbidden(message) => forbidden(message),
        KnowledgeRefusal::Invalid(message) => invalid(message),
        KnowledgeRefusal::Full(message) => full(message),
        KnowledgeRefusal::Changed { revision } => {
            let done = if forgetting { "forgotten" } else { "saved" };
            let message = format!(
                "The memory changed since it was read, so nothing was {done}: it is at revision \
                 {revision}. Read it again and make the change from what it holds now."
            );
            refused("stale", None, None, Some(*revision), &message)
        }
        KnowledgeRefusal::Declined => refused(
            "declined",
            None,
            None,
            None,
            "The person declined the change; nothing was done.",
        ),
        KnowledgeRefusal::Failed(message) => failed(message),
        _ => failed("The memory could not be reached."),
    }
}

/// Every code point `memory_write` refuses, whatever surrounds it (before the emoji exceptions).
fn is_hidden(character: char) -> bool {
    matches!(
        u32::from(character),
        0x00AD
            | 0x061C
            | 0x115F..=0x1160
            | 0x180E
            | 0x200B..=0x200F
            | 0x202A..=0x202E
            | 0x2060..=0x2064
            | 0x2066..=0x2069
            | 0x20E3
            | 0x3164
            | 0xFE00..=0xFE0F
            | 0xFEFF
            | 0xFFA0
            | 0xE0000..=0xE007F
            | 0xE0100..=0xE01EF
    )
}

fn pictographic(character: char) -> bool {
    CodePointSetData::new::<ExtendedPictographic>().contains(character)
}

fn keycap_base(character: char) -> bool {
    character.is_ascii_digit() || matches!(character, '#' | '*')
}

/// Whether the character at `at` is refused: hidden, and none of the emoji exceptions (a
/// variation selector after a pictograph or in a keycap, U+20E3 in a keycap, and U+200D between
/// two pictographs with at most one selector or skin tone before it).
fn refused_at(text: &[char], at: usize) -> bool {
    let character = text[at];
    if !is_hidden(character) {
        return false;
    }
    let before = at.checked_sub(1).map(|index| text[index]);
    let after = text.get(at + 1).copied();
    match character {
        '\u{FE0E}' | '\u{FE0F}' => {
            if before.is_some_and(pictographic) {
                return false;
            }
            let keycap = character == '\u{FE0F}'
                && before.is_some_and(keycap_base)
                && after == Some('\u{20E3}');
            !keycap
        }
        '\u{20E3}' => {
            !(before == Some('\u{FE0F}')
                && at
                    .checked_sub(2)
                    .map(|index| text[index])
                    .is_some_and(keycap_base))
        }
        '\u{200D}' => {
            let (Some(before), Some(after)) = (before, after) else {
                return true;
            };
            if !pictographic(after) {
                return true;
            }
            if pictographic(before) {
                return false;
            }
            let between = before == '\u{FE0F}' || ('\u{1F3FB}'..='\u{1F3FF}').contains(&before);
            let first = at.checked_sub(2).map(|index| text[index]);
            !(between && first.is_some_and(pictographic))
        }
        _ => true,
    }
}

/// The first hidden character of the strings of a write, `(path, code point)`, in the order the
/// fields are listed, whatever order the input named them in.
pub(crate) fn hidden_in<'a>(
    fields: impl IntoIterator<Item = (String, &'a str)>,
) -> Option<(String, String)> {
    for (path, text) in fields {
        let characters: Vec<char> = text.chars().collect();
        if let Some(at) = (0..characters.len()).find(|&at| refused_at(&characters, at)) {
            return Some((path, format!("U+{:04X}", u32::from(characters[at]))));
        }
    }
    None
}

/// The refusal of a hidden character at `path`.
pub(crate) fn hidden_character(path: &str, code_point: &str) -> Outcome {
    let message = format!("{path} holds a hidden character ({code_point}); write it without one");
    refused(
        "hidden_character",
        Some(path),
        Some(code_point),
        None,
        &message,
    )
}

/// The text of a conversation's diff of a change as a unified diff, headed by the memory's own
/// path.
pub(crate) fn unified(diff: &KnowledgeDiff) -> String {
    let path = diff_path(&diff.scope, &diff.id);
    similar::TextDiff::from_lines(diff.old_text.as_deref().unwrap_or_default(), &diff.new_text)
        .unified_diff()
        .header(&path, &path)
        .to_string()
}

/// The absolute path a change of `id` in `scope` is shown at: AI6 keeps no files, so it names
/// the memory's own.
pub(crate) fn diff_path(scope: &ReportScope, id: &str) -> String {
    format!("/ai6/memory/{scope}/{id}.md")
}

/// What a block of starting summaries is, and what it leaves out.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Block {
    /// The block, or `None` when there is none.
    pub(crate) text: Option<String>,
    /// The IDs it lists, in order.
    pub(crate) shown: Vec<String>,
    /// How many unmarked memories did not fit.
    pub(crate) not_shown: usize,
    /// How many marked memories it leaves out, never saying which.
    pub(crate) marked_not_shown: usize,
}

#[derive(Serialize)]
struct Entry<'a> {
    id: &'a str,
    scope: String,
    kind: &'a str,
    title: &'a str,
    summary: Option<&'a str>,
    revision: u64,
}

#[derive(Serialize)]
struct Summaries<'a> {
    memories: Vec<Entry<'a>>,
    not_shown: usize,
    marked_not_shown: usize,
}

/// The block of summaries a new conversation starts with: the newest unmarked memories of the
/// scopes in `scopes`, in that order, as many as fit in `budget` bytes. A marked memory is left
/// out and counted, so a new conversation does not start exposed.
pub(crate) fn starting_block(
    memories: &[Report],
    scopes: &[ReportScope],
    lead: &str,
    fence_name: &str,
    budget: Option<usize>,
) -> Block {
    let none = Block {
        text: None,
        shown: Vec::new(),
        not_shown: 0,
        marked_not_shown: 0,
    };
    let listed: Vec<&Report> = memories
        .iter()
        .filter(|report| scopes.contains(&report.scope))
        .collect();
    let marked = listed
        .iter()
        .filter(|report| !report.exposures.is_empty())
        .count();
    let mut pool: Vec<&Report> = listed
        .into_iter()
        .filter(|report| report.exposures.is_empty())
        .collect();
    pool.sort_by(|left, right| {
        let place = |report: &Report| scopes.iter().position(|scope| *scope == report.scope);
        place(left)
            .cmp(&place(right))
            .then(millis(right.updated).cmp(&millis(left.updated)))
            .then_with(|| left.id.as_bytes().cmp(right.id.as_bytes()))
    });
    if (pool.is_empty() && marked == 0) || budget == Some(0) {
        return none;
    }
    let prefix = if lead.is_empty() {
        String::new()
    } else {
        format!("{lead}\n")
    };
    let block_of = |count: usize| -> Option<Block> {
        let value = Summaries {
            memories: pool[..count]
                .iter()
                .map(|report| Entry {
                    id: &report.id,
                    scope: report.scope.to_string(),
                    kind: &report.kind,
                    title: &report.title,
                    summary: report.summary.as_deref(),
                    revision: report.revision,
                })
                .collect(),
            not_shown: pool.len() - count,
            marked_not_shown: marked,
        };
        let text = format!(
            "{prefix}{}",
            fence(fence_name, SEARCH, &value, ai6::Limit::UNBOUNDED)
        );
        budget
            .is_none_or(|bytes| text.len() <= bytes)
            .then(|| Block {
                text: Some(text),
                shown: pool[..count]
                    .iter()
                    .map(|report| report.id.clone())
                    .collect(),
                not_shown: pool.len() - count,
                marked_not_shown: marked,
            })
    };
    if pool.is_empty() {
        return block_of(0).unwrap_or(none);
    }
    let mut best = none;
    for count in 1..=pool.len() {
        match block_of(count) {
            Some(block) => best = block,
            None => break,
        }
    }
    best
}
