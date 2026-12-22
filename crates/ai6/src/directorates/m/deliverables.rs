//! What a Mission is to deliver, declared before the work so what a Run says it did can be
//! checked against something other than its own account.
//!
//! A deliverable is a kind and, for most kinds, a target, written `kind` or `kind:target`
//! (`branch`, `commit_on:main`, `file:docs/report.md`). A role declares the ones all its Missions
//! owe (`deliverables = [...]`) and a brief adds its own. The Station reads them back with the
//! probes in `station::probes`; it never judges whether they are enough.

use std::fmt;

use serde::{Deserialize, Deserializer, Serialize, Serializer};

use crate::directorates::registry::brief_data::BriefData;
use crate::directorates::registry::runs::{Evidence, ProbeResult, RunRecord};

/// What kind of thing a deliverable is, and so how it is read back.
#[non_exhaustive]
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, Hash, guatiao::ToValue, guatiao::FromValue, guatiao::Schema,
)]
#[map(rename_all = "snake_case")]
pub enum DeliverableKind {
    /// A branch on the remote. The target is its name; none means the Mission's own branch.
    Branch,
    /// A commit of the Mission on a branch of the remote. The target is `BRANCH`, or
    /// `BRANCH@COMMIT` for a commit named outright; without a commit, the Mission's own branch
    /// must be in that branch's history.
    CommitOn,
    /// A comment on a tracker item the Mission is linked to. The target, when given, is text the
    /// comment carries; without one, any comment will do.
    Comment,
    /// A page or file served over HTTP. The target is its URL.
    Artifact,
    /// A green ink request decided for the Mission. The target, when given, is the action it
    /// covers.
    Approval,
    /// A green ink request decided for the Mission and then used: a step ran under it
    /// (`used_at` or `spent_at` is set). The target, when given, is the action it covers. An
    /// approval granted and never used is no evidence of this one.
    ApprovalUsed,
    /// A file in the Mission's working directory. The target is its path, relative to it.
    File,
}

impl DeliverableKind {
    /// Every kind.
    pub const ALL: [Self; 7] = [
        Self::Branch,
        Self::CommitOn,
        Self::Comment,
        Self::Artifact,
        Self::Approval,
        Self::ApprovalUsed,
        Self::File,
    ];

    /// Whether a deliverable of this kind must name its target.
    const fn needs_target(self) -> bool {
        matches!(self, Self::CommitOn | Self::Artifact | Self::File)
    }
}

/// One thing a Mission is to deliver.
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Deliverable {
    /// What kind of thing it is.
    pub kind: DeliverableKind,
    /// What names it, for the kinds that take one.
    pub target: Option<String>,
    /// Whether evidence carried over from earlier work, marked prior, may count as its coverage.
    /// Written `accepts_prior:` before the rest (`accepts_prior:file:out.txt`); the default is
    /// that only evidence read for the Run counts.
    pub accepts_prior: bool,
}

/// What spells [`Deliverable::accepts_prior`] in front of the kind.
const ACCEPTS_PRIOR: &str = "accepts_prior:";

/// Why a deliverable could not be read.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InvalidDeliverable(String);

impl fmt::Display for InvalidDeliverable {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for InvalidDeliverable {}

impl Deliverable {
    /// A deliverable of `kind` naming `target`.
    pub fn new(kind: DeliverableKind, target: Option<String>) -> Self {
        Self {
            kind,
            target,
            accepts_prior: false,
        }
    }

    /// This deliverable, counting evidence marked prior as its coverage.
    #[must_use]
    pub fn accepting_prior(mut self) -> Self {
        self.accepts_prior = true;
        self
    }

    /// Reads `kind` or `kind:target`, with `accepts_prior:` in front when prior evidence counts.
    ///
    /// # Errors
    ///
    /// For an unknown kind, an empty target, a target with control characters, or a kind that
    /// needs a target and has none.
    pub fn parse(text: &str) -> Result<Self, InvalidDeliverable> {
        if let Some(rest) = text.trim_start().strip_prefix(ACCEPTS_PRIOR) {
            return Self::parse(rest).map(Self::accepting_prior);
        }
        let (name, target) = match text.split_once(':') {
            Some((name, target)) => (name, Some(target)),
            None => (text, None),
        };
        let kind = ai6_diptel::from_word::<DeliverableKind>(name.trim()).ok_or_else(|| {
            InvalidDeliverable(format!(
                "{text:?} is not a deliverable: a kind is one of {}",
                DeliverableKind::ALL
                    .iter()
                    .map(ai6_diptel::word_of)
                    .collect::<Vec<_>>()
                    .join(", ")
            ))
        })?;
        let target = target.map(str::trim);
        if target.is_some_and(|target| target.is_empty() || target.chars().any(char::is_control)) {
            return Err(InvalidDeliverable(format!(
                "{text:?} is not a deliverable: a target is text without control characters"
            )));
        }
        if kind.needs_target() && target.is_none() {
            let word = ai6_diptel::word_of(&kind);
            return Err(InvalidDeliverable(format!(
                "a {word} deliverable needs a target, as {word}:TARGET"
            )));
        }
        Ok(Self::new(kind, target.map(str::to_owned)))
    }
}

impl fmt::Display for Deliverable {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if self.accepts_prior {
            f.write_str(ACCEPTS_PRIOR)?;
        }
        match &self.target {
            Some(target) => write!(f, "{}:{target}", ai6_diptel::word_of(&self.kind)),
            None => f.write_str(&ai6_diptel::word_of(&self.kind)),
        }
    }
}

impl Serialize for Deliverable {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.collect_str(self)
    }
}

impl<'de> Deserialize<'de> for Deliverable {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let text = String::deserialize(deserializer)?;
        Self::parse(&text).map_err(serde::de::Error::custom)
    }
}

/// Reads every entry of `texts`.
///
/// # Errors
///
/// The first entry that is not a deliverable.
pub fn parse_all(texts: &[String]) -> Result<Vec<Deliverable>, InvalidDeliverable> {
    texts.iter().map(|text| Deliverable::parse(text)).collect()
}

/// What a Mission owes: its role's deliverables, then its brief's, each once.
///
/// # Errors
///
/// The first one that is not a deliverable, in the brief's `data` or the role.
pub fn declared(role: &[String], data: &BriefData) -> Result<Vec<Deliverable>, InvalidDeliverable> {
    let mut all = parse_all(role)?;
    if let Some(texts) = &data.deliverables {
        all.extend(parse_all(texts)?);
    }
    let mut seen = Vec::new();
    all.retain(|deliverable| {
        let fresh = !seen.contains(deliverable);
        if fresh {
            seen.push(deliverable.clone());
        }
        fresh
    });
    Ok(all)
}

/// Why one deliverable is not delivered.
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Why {
    /// No look has been made yet.
    NotRead,
    /// The latest look was not read for this Run (another Run's, carried over, or from before
    /// its window), so it is no coverage of it.
    NotFresh {
        /// What the look says about where it comes from.
        from: &'static str,
        /// What it found, as its word.
        found: String,
    },
    /// The place it should be was read, and it is not there.
    Missing(String),
    /// A green ink request was approved and no step ran under it.
    Unused(String),
    /// Nothing could read it, or the look failed: nothing is known.
    Unknown(String),
}

impl Why {
    /// The word for why, as the gateway tells it.
    pub const fn word(&self) -> &'static str {
        match self {
            Self::NotRead => "not-read",
            Self::NotFresh { .. } => "not-fresh",
            Self::Missing(_) => "missing",
            Self::Unused(_) => "approved-not-used",
            Self::Unknown(_) => "unknown",
        }
    }

    /// What was read, when a look says anything.
    pub fn detail(&self) -> &str {
        match self {
            Self::NotRead => "",
            Self::NotFresh { from, .. } => from,
            Self::Missing(detail) | Self::Unused(detail) | Self::Unknown(detail) => detail,
        }
    }
}

/// One deliverable the probes do not find, and why.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Open {
    /// What is owed.
    pub deliverable: Deliverable,
    /// Whether the Run's report claimed it, and no role or brief declared it.
    pub claimed: bool,
    /// Why it is open.
    pub why: Why,
}

impl fmt::Display for Open {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let says = if self.claimed {
            "claimed in its report"
        } else {
            "declared"
        };
        let wanted = &self.deliverable;
        match &self.why {
            Why::NotRead => write!(f, "{wanted}: not read back yet"),
            Why::NotFresh { from, found } => write!(
                f,
                "{wanted}: its finding was {from} ({found}), so it is not fresh coverage; read it \
                 back for this Run"
            ),
            Why::Missing(detail) => write!(f, "{wanted} ({says}): missing ({detail})"),
            Why::Unused(detail) => {
                write!(f, "{wanted} ({says}): approved but not used ({detail})")
            }
            Why::Unknown(detail) => write!(
                f,
                "{wanted} ({says}): unknown, nothing could read it ({detail})"
            ),
        }
    }
}

/// The deliverables of `record` that `evidence` (its findings) does not bear out: what was
/// declared, and what the Run's report claimed that was not. The one rule a charge's `done` and a
/// person's share.
///
/// A declared deliverable is open when no look was read for this Run, when its latest look is
/// missing, unused or could not be made (unknown); a claim is open for the first three, and a claim
/// whose look could not be made is unknown, looked at again, and not held against `done`.
pub fn open(record: &RunRecord, evidence: &[Evidence]) -> Vec<Open> {
    let claims = record
        .claimed
        .iter()
        .filter(|claim| !record.deliverables.contains(claim))
        .map(|claim| (claim, true));
    let owed = record
        .deliverables
        .iter()
        .map(|wanted| (wanted, false))
        .chain(claims);
    let mut open = Vec::new();
    for (wanted, claimed) in owed {
        let found = evidence
            .iter()
            .rev()
            .find(|look| &look.deliverable == wanted);
        let why = match found {
            None => Some(Why::NotRead),
            Some(look) => {
                let freshness = look.freshness(record);
                if !freshness.counts(wanted.accepts_prior) {
                    Some(Why::NotFresh {
                        from: freshness.says(),
                        found: ai6_diptel::word_of(&look.result),
                    })
                } else {
                    match look.result {
                        ProbeResult::Found => None,
                        ProbeResult::Missing => Some(Why::Missing(look.detail.clone())),
                        ProbeResult::Unused => Some(Why::Unused(look.detail.clone())),
                        ProbeResult::Failed | ProbeResult::Unprobed if !claimed => {
                            Some(Why::Unknown(look.detail.clone()))
                        }
                        _ => None,
                    }
                }
            }
        };
        if let Some(why) = why {
            open.push(Open {
                deliverable: wanted.clone(),
                claimed,
                why,
            });
        }
    }
    open
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_deliverable_is_a_kind_and_a_target() {
        for text in [
            "branch",
            "branch:fix-1",
            "comment",
            "comment:done",
            "commit_on:main@abc",
            "file:a/b.md",
            "approval",
        ] {
            assert_eq!(Deliverable::parse(text).unwrap().to_string(), text);
        }
        assert_eq!(
            Deliverable::parse("file: x.md ").unwrap().target.as_deref(),
            Some("x.md")
        );
    }

    #[test]
    fn prior_evidence_counts_only_for_a_deliverable_that_accepts_it() {
        let plain = Deliverable::parse("file:out.txt").unwrap();
        assert!(!plain.accepts_prior);
        let accepting = Deliverable::parse("accepts_prior:file:out.txt").unwrap();
        assert!(accepting.accepts_prior);
        assert_eq!(accepting.to_string(), "accepts_prior:file:out.txt");
        assert_eq!(accepting.clone(), plain.clone().accepting_prior());
        assert_ne!(accepting, plain);
        assert!(Deliverable::parse("accepts_prior:file").is_err());
    }

    #[test]
    fn a_malformed_deliverable_is_refused_by_name() {
        for text in ["", "tag:v1", "branch:", "file", "artifact", "file:a\nb"] {
            assert!(Deliverable::parse(text).is_err(), "{text:?}");
        }
        assert!(
            Deliverable::parse("tag:v1")
                .unwrap_err()
                .to_string()
                .contains("tag:v1")
        );
    }

    #[test]
    fn the_role_and_the_brief_both_declare_and_a_repeat_counts_once() {
        let data = BriefData {
            deliverables: Some(vec!["branch".to_owned(), "file:out.txt".to_owned()]),
            ..BriefData::default()
        };
        let all = declared(&["branch".to_owned(), "approval".to_owned()], &data).unwrap();
        assert_eq!(
            all.iter().map(ToString::to_string).collect::<Vec<_>>(),
            ["branch", "approval", "file:out.txt"]
        );
        let bad = BriefData {
            deliverables: Some(vec!["nope".to_owned()]),
            ..BriefData::default()
        };
        assert!(declared(&[], &bad).is_err());
        // A brief whose deliverables are not a list of text does not decode at all.
        assert!(serde_json::from_str::<BriefData>(r#"{"deliverables": "x"}"#).is_err());
    }

    #[test]
    fn it_is_text_in_json() {
        let json = serde_json::to_string(&Deliverable::parse("branch:x").unwrap()).unwrap();
        assert_eq!(json, "\"branch:x\"");
        assert!(serde_json::from_str::<Deliverable>("\"nope\"").is_err());
    }
}

#[cfg(test)]
mod vocabulary_tests {
    use super::*;
    use ai6_diptel::{from_word, word_of};

    #[test]
    fn deliverable_kind_vocabulary() {
        for (variant, word) in [
            (DeliverableKind::Branch, "branch"),
            (DeliverableKind::CommitOn, "commit_on"),
            (DeliverableKind::Comment, "comment"),
            (DeliverableKind::Artifact, "artifact"),
            (DeliverableKind::Approval, "approval"),
            (DeliverableKind::ApprovalUsed, "approval_used"),
            (DeliverableKind::File, "file"),
        ] {
            assert_eq!(word_of(&variant), word);
            assert_eq!(from_word::<DeliverableKind>(word), Some(variant));
        }
        assert_eq!(from_word::<DeliverableKind>("unknown-word"), None);
    }

    fn run_owing(declared: &[&str], claimed: &[&str]) -> RunRecord {
        let mut run = crate::directorates::registry::runs::opened_for_test("m-1", 1);
        run.deliverables = declared
            .iter()
            .map(|d| Deliverable::parse(d).unwrap())
            .collect();
        run.claimed = claimed
            .iter()
            .map(|d| Deliverable::parse(d).unwrap())
            .collect();
        run
    }

    fn look(run: &RunRecord, text: &str, result: ProbeResult) -> Evidence {
        Evidence::new(Deliverable::parse(text).unwrap(), result, "the detail", 1.0).produced_by(
            run.id.clone(),
            0.0,
            2.0,
        )
    }

    #[test]
    fn an_approval_that_must_have_been_used_is_a_kind_of_its_own() {
        let text = "approval_used:release";
        assert_eq!(Deliverable::parse(text).unwrap().to_string(), text);
        assert_eq!(
            Deliverable::parse("approval").unwrap().kind,
            DeliverableKind::Approval,
            "what is declared today keeps its meaning"
        );
        assert!(Deliverable::parse("approval_used").is_ok());
    }

    #[test]
    fn what_the_probes_do_not_find_is_open_with_the_reason_each_time() {
        let run = run_owing(
            &[
                "branch:a",
                "file:b.md",
                "approval_used",
                "artifact:http://x/y",
                "comment",
            ],
            &["file:c.md", "file:d.md"],
        );
        let evidence = vec![
            look(&run, "branch:a", ProbeResult::Found),
            look(&run, "file:b.md", ProbeResult::Missing),
            look(&run, "approval_used", ProbeResult::Unused),
            look(&run, "artifact:http://x/y", ProbeResult::Unprobed),
            look(&run, "file:c.md", ProbeResult::Failed),
        ];
        let owed = open(&run, &evidence);
        let said: Vec<(String, &str)> = owed
            .iter()
            .map(|found| (found.deliverable.to_string(), found.why.word()))
            .collect();
        assert_eq!(
            said,
            [
                ("file:b.md".to_owned(), "missing"),
                ("approval_used".to_owned(), "approved-not-used"),
                ("artifact:http://x/y".to_owned(), "unknown"),
                ("comment".to_owned(), "not-read"),
                // A claim whose look failed is unknown and not held against `done`; one never
                // read is.
                ("file:d.md".to_owned(), "not-read"),
            ]
        );
        assert!(owed[2].to_string().contains("nothing could read it"));
        assert!(owed[1].to_string().contains("approved but not used"));
    }

    #[test]
    fn a_finding_read_for_another_run_is_not_coverage() {
        let run = run_owing(&["branch:a"], &[]);
        let other = Evidence::new(
            Deliverable::parse("branch:a").unwrap(),
            ProbeResult::Found,
            "there",
            1.0,
        )
        .produced_by("another-run", 0.0, 2.0);
        let owed = open(&run, &[other]);
        assert_eq!(owed.len(), 1);
        assert_eq!(owed[0].why.word(), "not-fresh");
        assert!(open(&run, &[look(&run, "branch:a", ProbeResult::Found)]).is_empty());
    }
}
