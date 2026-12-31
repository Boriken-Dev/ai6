//! Green ink: which irreversible steps need a person's approval, by Agent clearance.
//!
//! An Agent asks before an irreversible step (a push to a protected ref, a merge, a release,
//! a deletion, a change of clearance); an operator signs or refuses, and the decision is kept
//! in the Registry ([`crate::ApprovalStore::request_approval`]). An Operation's
//! [`GreenInkPolicy`] says which steps need that: the `strict` preset (the default) asks for
//! every built-in kind at every clearance and lets `desk` Agents ask for nothing, `licensed`
//! lets `00` Agents push and merge unattended, and every part can be chosen individually.
//!
//! An approval the Agent could ignore would be a log entry, so two things hold a step: a
//! harness gate that reads each shell command with [`classify`] and refuses a governed step no
//! live approval covers, and credentials for protected targets that Q leases only against an
//! approval.

mod classify;

pub use classify::{GitContext, Repository, classify};

use std::collections::{BTreeMap, BTreeSet};
use std::io;
use std::sync::LazyLock;
use std::time::Duration;

use globset::{Glob, GlobMatcher};
use serde::{Deserialize, Serialize};

use crate::directorates::m::roster::ClearanceLevel;

/// The kind of step that changes an Agent's clearance: an account change, which a person decides.
pub const CLEARANCE: &str = "clearance";
/// The kinds of step every Operation governs.
pub const BUILTIN_KINDS: [&str; 10] = [
    "push",
    "merge",
    "release",
    "delete",
    CLEARANCE,
    SAFE_HOUSE_DELETE,
    ISSUE_CLOSE,
    ISSUE_ASSIGN,
    ISSUE_COMMENT,
    SECRET_USE,
];
/// The kind of step that lets a secret a person gave an Agent be used: written to a file, put in
/// a command's environment, or read from a command or the Station's environment to be shown. Its
/// target is the whole action as the person is shown it, compared as exact text, and no class
/// authorisation approves it.
pub const SECRET_USE: &str = "secret-use";
/// The kind a class authorisation names to approve an Agent's proposal to create issues, from
/// an unexposed Run whose proposal has no findings; its target is the tracker instance.
/// A proposal waits for a person otherwise, not for green ink, so it is not a governed step.
pub const ISSUE_CREATE: &str = "issue-create";
/// The kind of step that closes or reopens an issue, or moves it into a done status; its
/// target names the issue as `TRACKER:ITEM`.
pub const ISSUE_CLOSE: &str = "issue-close";

/// What a Mission is linked to that a step may name, read from its active issue links and its
/// safe house.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct LinkedResources {
    /// The links as `TRACKER:ITEM`: issues and the pull or merge requests of the Mission's
    /// branch.
    pub items: Vec<String>,
    /// The Mission's branches: the links' and its safe house's.
    pub branches: Vec<String>,
}
/// The kind of step that changes an issue's assignees; its target names the issue.
pub const ISSUE_ASSIGN: &str = "issue-assign";
/// The kind of step that posts on an issue an exposed Run may not post on directly; its
/// target names the issue.
pub const ISSUE_COMMENT: &str = "issue-comment";
/// The kind of step that removes a kept safe house holding work that exists nowhere else; its
/// target names the safe house and is compared as exact text.
pub const SAFE_HOUSE_DELETE: &str = "safe-house-delete";
/// The refs a push needs green ink for unless the Operation lists others: the usual default
/// branches, release branches and tags.
pub const DEFAULT_PROTECTED: [&str; 4] = [
    "refs/heads/main",
    "refs/heads/master",
    "refs/heads/release/*",
    "refs/tags/*",
];
/// How long a request waits for a decision before it expires as refused.
pub const DEFAULT_REQUEST_TTL: Duration = Duration::from_secs(24 * 60 * 60);
/// How long an approval lasts when the signer does not choose.
pub const DEFAULT_APPROVAL_TTL: Duration = Duration::from_secs(60 * 60);
/// The `blocked_reason` of a Mission waiting for green ink.
pub const GREEN_INK_REASON: &str = "green-ink";

/// Why a Mission is held: its role requires a decided green ink request before `done`, and its
/// run ended with none.
pub const NO_APPROVAL_REASON: &str = "no approval was decided";

/// What an Agent asks to do: a kind of step and what it acts on.
///
/// `kind` is a built-in ([`BUILTIN_KINDS`]) or one the Operation adds. `target` is free text
/// naming the object, such as `origin:refs/heads/main`, `PR 42` or `tag v1.2.0`; a `push`
/// target is `[REMOTE:]REF`, where a bare branch name stands for `refs/heads/NAME`.
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ActionScope {
    /// Lowercase kind name of `a-z`, `0-9`, `-` and `_`.
    pub kind: String,
    /// What the step acts on, without control characters.
    pub target: String,
}

impl ActionScope {
    /// A validated scope.
    ///
    /// # Errors
    ///
    /// `InvalidInput` for an empty kind or target, or one with characters the fields above do
    /// not allow.
    pub fn try_new(kind: impl Into<String>, target: impl Into<String>) -> io::Result<Self> {
        let scope = Self {
            kind: kind.into(),
            target: target.into(),
        };
        scope.validate()?;
        Ok(scope)
    }

    /// Checks the characters of a scope read from storage or a request.
    ///
    /// # Errors
    ///
    /// `InvalidInput` naming the field that is not acceptable.
    pub fn validate(&self) -> io::Result<()> {
        if !valid_kind(&self.kind) {
            return Err(invalid(
                "the step kind must be 1 or more bytes of a-z, 0-9, '-' or '_'",
            ));
        }
        if self.target.trim().is_empty() || self.target.contains(char::is_control) {
            return Err(invalid(
                "the step target must be non-empty, without control characters",
            ));
        }
        Ok(())
    }

    /// Checks a scope an Agent asks about against the Station's `[approvals]` bounds.
    ///
    /// # Errors
    ///
    /// `InvalidInput` naming the field longer than `limits` allows.
    pub fn check_size(&self, limits: &crate::station::limits::ApprovalLimits) -> io::Result<()> {
        if !limits.kind_bytes.allows(self.kind.len()) {
            return Err(invalid(&format!(
                "the step kind must be at most {} bytes",
                limits.kind_bytes
            )));
        }
        if !limits.target_bytes.allows(self.target.len()) {
            return Err(invalid(&format!(
                "the step target must be at most {} bytes",
                limits.target_bytes
            )));
        }
        Ok(())
    }

    /// Checks that the target names something a person can decide on, from its shape alone (no
    /// tracker or remote is asked): `merge` a pull or merge request (`PR N`, `PR OWNER/REPO#N`, or
    /// the URL of one); `release`, `push` and `delete` a ref or tag name with no whitespace in it,
    /// not just the word `tag`; `issue-close`, `issue-assign` and `issue-comment` an issue as
    /// `TRACKER:ITEM`. Other kinds, including `clearance`, [`SAFE_HOUSE_DELETE`] and any kind an
    /// Operation adds, are not looked at.
    ///
    /// # Errors
    ///
    /// `InvalidInput` naming the kind and the shapes it accepts.
    pub fn check_target(&self) -> io::Result<()> {
        let refused = |shapes: &str| {
            Err(invalid(&format!(
                "a {} step names {shapes}, and {:?} is not one",
                self.kind, self.target
            )))
        };
        let target = self.target.trim();
        match self.kind.as_str() {
            "merge" => {
                let number =
                    |text: &str| !text.is_empty() && text.bytes().all(|b| b.is_ascii_digit());
                let is_url = target.starts_with("https://") || target.starts_with("http://");
                let shaped = if is_url {
                    let mut tail = target.trim_end_matches('/').rsplit('/');
                    let (id, word) = (tail.next().unwrap_or_default(), tail.next());
                    number(id) && matches!(word, Some("pull" | "merge_requests"))
                } else {
                    let rest = target
                        .strip_prefix("PR ")
                        .or_else(|| target.strip_prefix("pr "))
                        .map(str::trim);
                    rest.is_some_and(|rest| match rest.rsplit_once('#') {
                        Some((repository, id)) => {
                            number(id) && !repository.chars().any(char::is_whitespace)
                        }
                        None => number(rest),
                    })
                };
                if !shaped {
                    return refused(
                        "a pull or merge request as `PR N`, `PR OWNER/REPO#N` or its URL",
                    );
                }
            }
            "release" | "push" | "delete" => {
                let named = target
                    .rsplit_once(':')
                    .map_or(target, |(_, named)| named)
                    .trim();
                let named = if self.kind == "release" {
                    named
                        .strip_prefix("tag ")
                        .or_else(|| named.strip_prefix("release "))
                        .unwrap_or(named)
                        .trim()
                } else {
                    named
                };
                let bare_word = self.kind == "release" && matches!(named, "tag" | "release");
                if named.is_empty() || bare_word || named.chars().any(char::is_whitespace) {
                    return refused("a ref or tag name, with no whitespace in it");
                }
            }
            ISSUE_CLOSE | ISSUE_ASSIGN | ISSUE_COMMENT
                if !target.split_once(':').is_some_and(|(tracker, item)| {
                    !tracker.is_empty() && !item.trim().is_empty()
                }) =>
            {
                return refused("an issue as `TRACKER:ITEM`");
            }
            _ => {}
        }
        Ok(())
    }

    /// Checks that an issue step names one of the issues its Mission is linked to. `linked` holds
    /// each active link as `TRACKER:ITEM`. Kinds other than `issue-close`, `issue-assign` and
    /// `issue-comment` pass.
    ///
    /// # Errors
    ///
    /// `InvalidInput` naming the issue and the links it is not among.
    pub fn check_issue_link(&self, linked: &[String]) -> io::Result<()> {
        if !matches!(
            self.kind.as_str(),
            ISSUE_CLOSE | ISSUE_ASSIGN | ISSUE_COMMENT
        ) {
            return Ok(());
        }
        let target = self.target.trim();
        if linked.iter().any(|link| link == target) {
            return Ok(());
        }
        let links = if linked.is_empty() {
            "the Mission is linked to no issue".to_owned()
        } else {
            format!("the Mission is linked to {}", linked.join(", "))
        };
        Err(invalid(&format!(
            "a {} step names {target:?}, which is not among the Mission's issue links: {links}",
            self.kind
        )))
    }

    /// Checks that a `merge`, `push` or `delete` step names something its Mission is linked to,
    /// where the Mission is linked to anything of that kind: a `merge` a pull or merge request
    /// among `linked.items`, a `push` or `delete` a branch among `linked.branches`. A Mission
    /// linked to no such thing has nothing the target could contradict, and every other kind
    /// passes; a `release` names a tag, which no link holds.
    ///
    /// # Errors
    ///
    /// `InvalidInput` naming the target and what the Mission is linked to.
    pub fn check_resource_link(&self, linked: &LinkedResources) -> io::Result<()> {
        match self.kind.as_str() {
            "merge" if !linked.items.is_empty() => {
                if self.linked_pull(linked).is_some() {
                    return Ok(());
                }
                Err(invalid(&format!(
                    "a merge step names {:?}, which is not among the Mission's links: {}",
                    self.target.trim(),
                    linked.items.join(", ")
                )))
            }
            "push" | "delete" if !linked.branches.is_empty() => {
                let reference = self.pushed_ref();
                let held = linked.branches.iter().any(|branch| {
                    let branch = branch.trim();
                    reference == branch || reference == format!("refs/heads/{branch}")
                });
                if held {
                    return Ok(());
                }
                Err(invalid(&format!(
                    "a {} step names {reference:?}, which is not among the Mission's branches: {}",
                    self.kind,
                    linked.branches.join(", ")
                )))
            }
            _ => Ok(()),
        }
    }

    /// The one of `linked.items` (`TRACKER:ITEM`) a `merge` target names, by its number and, when
    /// both name a repository, by it. `None` for any other kind, a target that names no number
    /// and a pull request the Mission is not linked to.
    pub fn linked_pull<'a>(&self, linked: &'a LinkedResources) -> Option<&'a str> {
        if self.kind != "merge" {
            return None;
        }
        let target = self.target.trim();
        let (repository, id) = if target.starts_with("http://") || target.starts_with("https://") {
            let id = target.trim_end_matches('/').rsplit('/').next()?;
            (None, id)
        } else {
            let rest = target
                .strip_prefix("PR ")
                .or_else(|| target.strip_prefix("pr "))?
                .trim();
            match rest.rsplit_once('#') {
                Some((repository, id)) => ((!repository.is_empty()).then_some(repository), id),
                None => (None, rest),
            }
        };
        linked.items.iter().map(String::as_str).find(|item| {
            let held = item.split_once(':').map_or(*item, |(_, held)| held).trim();
            let (held_repository, held_id) = held.rsplit_once('#').unwrap_or(("", held));
            held_id == id
                && match (repository, held_repository.is_empty()) {
                    (Some(asked), false) => asked.eq_ignore_ascii_case(held_repository),
                    _ => true,
                }
        })
    }

    /// The ref a `push` target names: the part after `REMOTE:`, with a bare branch name
    /// expanded to `refs/heads/NAME`.
    pub fn pushed_ref(&self) -> String {
        let reference = self
            .target
            .rsplit_once(':')
            .map_or(self.target.as_str(), |(_, reference)| reference)
            .trim();
        if reference.starts_with("refs/") {
            reference.to_owned()
        } else {
            format!("refs/heads/{reference}")
        }
    }

    /// The remote a `push` or `delete` target names before its ref, if it names one.
    pub fn remote(&self) -> Option<&str> {
        self.target
            .rsplit_once(':')
            .map(|(remote, _)| remote.trim())
            .filter(|remote| !remote.is_empty())
    }

    /// Whether an approval of this scope covers the step `attempted`: the same kind and, for
    /// `push` and `delete`, the same ref on the same remote (an approval that names no remote
    /// covers every remote; a step that names none is covered only by such an approval); for
    /// [`SAFE_HOUSE_DELETE`], exactly the same target; for other kinds, the same target
    /// ignoring case, `#` and spacing, so `PR 42` does not cover `PR other/repo#42`.
    pub fn covers(&self, attempted: &ActionScope) -> bool {
        if self.kind != attempted.kind {
            return false;
        }
        if matches!(self.kind.as_str(), SAFE_HOUSE_DELETE | SECRET_USE) {
            return self.target == attempted.target;
        }
        if matches!(self.kind.as_str(), "push" | "delete") {
            let remotes = match (self.remote(), attempted.remote()) {
                (None, _) => true,
                (Some(approved), Some(attempted)) => approved == attempted,
                (Some(_), None) => false,
            };
            return remotes && self.pushed_ref() == attempted.pushed_ref();
        }
        let plain = |target: &str| {
            target
                .to_lowercase()
                .replace('#', " ")
                .split_whitespace()
                .collect::<Vec<_>>()
                .join(" ")
        };
        plain(&self.target) == plain(&attempted.target)
    }

    /// Whether `other` asks for the same step as this scope: the same kind and target however
    /// the target is written. A pushed or released ref is compared by its full name (`v1.2`,
    /// `tag v1.2`, `refs/tags/v1.2` and `origin:refs/tags/v1.2` are one tag), and a remote only
    /// when both name one; other targets as in [`ActionScope::covers`].
    pub fn same_step(&self, other: &Self) -> bool {
        if self.kind != other.kind {
            return false;
        }
        if matches!(self.kind.as_str(), "push" | "delete" | "release") {
            let remotes = match (self.remote(), other.remote()) {
                (Some(left), Some(right)) => left == right,
                _ => true,
            };
            return remotes && self.stepped_ref() == other.stepped_ref();
        }
        self.covers(other) && other.covers(self)
    }

    /// The full ref a `push`, `delete` or `release` target names; a release names a tag.
    fn stepped_ref(&self) -> String {
        if self.kind != "release" {
            return self.pushed_ref();
        }
        let named = self
            .target
            .rsplit_once(':')
            .map_or(self.target.as_str(), |(_, named)| named)
            .trim();
        let named = named
            .strip_prefix("tag ")
            .or_else(|| named.strip_prefix("release "))
            .unwrap_or(named)
            .trim();
        if named.starts_with("refs/") {
            named.to_owned()
        } else {
            format!("refs/tags/{named}")
        }
    }
}

/// What a policy says about one step.
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Requirement {
    /// The Agent may take the step without asking.
    NotRequired,
    /// The step waits for a person's approval.
    GreenInk,
    /// The Agent may not ask: its clearance may not request, or the Operation does not
    /// govern the kind.
    Refused,
}

/// Named green ink policies.
#[non_exhaustive]
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, guatiao::ToValue, guatiao::FromValue, guatiao::Schema,
)]
#[map(rename_all = "lowercase")]
pub enum GreenInkPreset {
    /// Every governed step needs green ink at every clearance; `desk` may not ask. The
    /// default.
    #[schema(label = "Strict: every step waits for a person")]
    Strict,
    /// As `strict`, except `00` Agents push, merge and close linked issues without asking.
    #[schema(
        label = "Licensed: as strict, but 00 Agents push, merge and close linked issues without asking"
    )]
    Licensed,
}

/// How an Operation coalesces repeated green ink requests.
#[non_exhaustive]
#[derive(
    Debug,
    Clone,
    Copy,
    PartialEq,
    Eq,
    guatiao::ToValue,
    guatiao::FromValue,
    guatiao::Schema,
    coqui_builder::Describe,
)]
#[map(rename_all = "lowercase")]
pub enum GreenInkCoalesce {
    /// One open request for the Mission's failure chain.
    #[schema(label = "Incident: one open decision per Mission")]
    Incident,
    /// Coalesce requests that name the same step.
    #[schema(label = "Step: coalesce requests for the same step")]
    Step,
}

/// An Operation's green ink policy.
#[derive(Debug, Clone)]
pub struct GreenInkPolicy {
    kinds: BTreeSet<String>,
    requesters: BTreeSet<String>,
    unattended: BTreeMap<String, BTreeSet<String>>,
    protected: Vec<String>,
    matchers: Vec<GlobMatcher>,
    request_ttl: Duration,
    approval_ttl: Duration,
    coalesce: GreenInkCoalesce,
    pause_lane: bool,
    check_issue_links: bool,
    deny: Vec<String>,
    park: Vec<String>,
    rules: Vec<StepEntry>,
    charge_decides: BTreeSet<String>,
    person: BTreeSet<String>,
}

/// One entry of a policy's `deny` or `park` list, compiled.
#[derive(Debug, Clone)]
struct StepEntry {
    rule: StepRule,
    kind: String,
    entry: String,
    matcher: GlobMatcher,
}

/// What a policy does with a step it names in `deny` or `park`.
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StepRule {
    /// The step is refused: no request is filed and no approval covers it.
    Deny,
    /// The step is filed and waits for a person, whatever the clearance, the unattended list
    /// or a class authorisation says.
    Park,
}

impl PartialEq for GreenInkPolicy {
    fn eq(&self, other: &Self) -> bool {
        (
            &self.kinds,
            &self.requesters,
            &self.unattended,
            &self.protected,
            self.request_ttl,
            self.approval_ttl,
            self.coalesce,
            self.pause_lane,
            self.check_issue_links,
            &self.deny,
            &self.park,
        ) == (
            &other.kinds,
            &other.requesters,
            &other.unattended,
            &other.protected,
            other.request_ttl,
            other.approval_ttl,
            other.coalesce,
            other.pause_lane,
            other.check_issue_links,
            &other.deny,
            &other.park,
        ) && (&self.charge_decides, &self.person) == (&other.charge_decides, &other.person)
    }
}

/// `DEFAULT_PROTECTED`, compiled once: every binding of the policy settings makes a default policy, and compiling a
/// pattern costs far more than the rest of it.
static DEFAULT_MATCHERS: LazyLock<Vec<GlobMatcher>> =
    LazyLock::new(|| compile(&DEFAULT_PROTECTED.map(str::to_owned)).unwrap_or_default());

fn default_preset() -> GreenInkPreset {
    GreenInkPreset::Strict
}

/// The lists [`GreenInkPolicy::default`] holds, named once for the schema.
/// Reading a record leaves an omitted key unset.
fn default_requesters() -> Vec<ClearanceLevel> {
    let policy = GreenInkPolicy::default();
    ClearanceLevel::ALL
        .into_iter()
        .filter(|level| policy.requesters.contains(&ai6_diptel::word_of(level)))
        .collect()
}

fn default_protected() -> Vec<String> {
    GreenInkPolicy::default().protected
}

fn default_deny() -> Vec<String> {
    GreenInkPolicy::default().deny
}

fn default_park() -> Vec<String> {
    GreenInkPolicy::default().park
}

fn default_charge_decides() -> Vec<String> {
    GreenInkPolicy::default()
        .charge_decides
        .into_iter()
        .collect()
}

fn default_person() -> Vec<String> {
    GreenInkPolicy::default().person.into_iter().collect()
}

impl Default for GreenInkPolicy {
    fn default() -> Self {
        Self::preset(default_preset())
    }
}

impl GreenInkPolicy {
    /// The policy of a named preset.
    pub fn preset(preset: GreenInkPreset) -> Self {
        let unattended = match preset {
            GreenInkPreset::Strict => BTreeMap::new(),
            GreenInkPreset::Licensed => BTreeMap::from([(
                "00".to_owned(),
                ["push", "merge", ISSUE_CLOSE].map(str::to_owned).into(),
            )]),
        };
        let protected = DEFAULT_PROTECTED.map(str::to_owned).to_vec();
        Self {
            kinds: BUILTIN_KINDS.map(str::to_owned).into(),
            requesters: ["field", "00"].map(str::to_owned).into(),
            unattended,
            matchers: DEFAULT_MATCHERS.clone(),
            protected,
            request_ttl: DEFAULT_REQUEST_TTL,
            approval_ttl: DEFAULT_APPROVAL_TTL,
            coalesce: GreenInkCoalesce::Incident,
            pause_lane: true,
            check_issue_links: true,
            deny: Vec::new(),
            park: Vec::new(),
            rules: Vec::new(),
            charge_decides: BUILTIN_KINDS
                .into_iter()
                .filter(|kind| ![CLEARANCE, SECRET_USE].contains(kind))
                .map(str::to_owned)
                .collect(),
            person: BTreeSet::new(),
        }
    }

    /// The kinds the Operation's charge decides: those it may decide, less the ones the
    /// Operation asks a person for.
    pub fn charge_kinds(&self) -> impl Iterator<Item = &str> {
        self.charge_decides
            .iter()
            .filter(|kind| !self.person.contains(*kind))
            .map(String::as_str)
    }

    /// The kinds the Operation asks a person for, in its own rules.
    pub fn person_kinds(&self) -> impl Iterator<Item = &str> {
        self.person.iter().map(String::as_str)
    }

    /// Whether a request of `kind` goes to the Operation's charge, as the Operation's own
    /// settings have it. The effective policy may still not accept it.
    pub fn charge_decides(&self, kind: &str) -> bool {
        self.charge_decides.contains(kind) && !self.person.contains(kind)
    }

    /// What an Agent of `clearance` must do before the step in `scope`.
    pub fn requirement(&self, clearance: &str, scope: &ActionScope) -> Requirement {
        if !self.requesters.contains(clearance) || !self.kinds.contains(&scope.kind) {
            return Requirement::Refused;
        }
        if scope.kind == "push" && !self.is_protected(&scope.pushed_ref()) {
            return Requirement::NotRequired;
        }
        if self
            .unattended
            .get(clearance)
            .is_some_and(|kinds| kinds.contains(&scope.kind))
        {
            return Requirement::NotRequired;
        }
        Requirement::GreenInk
    }

    /// What the Operation's `deny` and `park` lists say of `scope`: the rule and the entry that
    /// matched. A step on both lists is denied.
    pub fn rule(&self, scope: &ActionScope) -> Option<(StepRule, &str)> {
        let named = matches!(scope.kind.as_str(), "push" | "delete" | "release")
            .then(|| scope.stepped_ref());
        let listed = |wanted: StepRule| {
            self.rules.iter().find(|entry| {
                entry.rule == wanted
                    && entry.kind == scope.kind
                    && (entry.matcher.is_match(&scope.target)
                        || named
                            .as_deref()
                            .is_some_and(|named| entry.matcher.is_match(named)))
            })
        };
        listed(StepRule::Deny)
            .or_else(|| listed(StepRule::Park))
            .map(|entry| (entry.rule, entry.entry.as_str()))
    }

    /// Whether a push to `reference` (a full ref such as `refs/heads/main`) needs green ink. A
    /// reference with a pattern character (`*`, `?`, `[`), such as every branch or
    /// `refs/heads/*ain`, always does: it may reach a protected ref.
    pub fn is_protected(&self, reference: &str) -> bool {
        if reference.contains(['*', '?', '[']) {
            return true;
        }
        self.matchers
            .iter()
            .any(|matcher| matcher.is_match(reference))
    }

    /// The kinds the Operation governs, built-ins first in name order.
    pub fn kinds(&self) -> impl Iterator<Item = &str> {
        self.kinds.iter().map(String::as_str)
    }

    /// The clearances whose Agents may ask.
    pub fn requesters(&self) -> impl Iterator<Item = &str> {
        self.requesters.iter().map(String::as_str)
    }

    /// The ref patterns a push needs green ink for.
    pub fn protected(&self) -> &[String] {
        &self.protected
    }

    /// How long a request waits for a decision.
    pub fn request_ttl(&self) -> Duration {
        self.request_ttl
    }

    /// How long an approval covers its step when the signer does not choose.
    pub fn approval_ttl(&self) -> Duration {
        self.approval_ttl
    }

    /// How repeated requests are coalesced.
    pub fn coalesce(&self) -> GreenInkCoalesce {
        self.coalesce
    }

    /// Whether an open decision holds further attempts on its Mission's route.
    pub fn pause_lane(&self) -> bool {
        self.pause_lane
    }

    /// Whether an `issue-*` step must name an issue the Mission is linked to.
    pub fn check_issue_links(&self) -> bool {
        self.check_issue_links
    }

    /// Kinds permitted without green ink, by clearance.
    pub(crate) fn unattended(&self) -> &BTreeMap<String, BTreeSet<String>> {
        &self.unattended
    }
}

/// The green ink settings as written in configuration (`[operation.ID.green_ink]`).
#[derive(
    Debug,
    Clone,
    Default,
    guatiao::ToValue,
    guatiao::FromValue,
    guatiao::Schema,
    guatiao_intake::Form,
)]
#[map(deny_unknown_fields)]
pub struct GreenInkDefinition {
    /// A starting point the values below are laid over.
    #[schema(title = "Starting point", default = Some(default_preset()))]
    preset: Option<GreenInkPreset>,
    /// More kinds of step that wait for a person, beside the built-in ones.
    #[schema(title = "More kinds of step")]
    kinds: Option<Vec<String>>,
    /// The clearances whose Agents may ask.
    #[schema(title = "Who may ask", default = Some(default_requesters()))]
    requesters: Option<Vec<ClearanceLevel>>,
    /// For each clearance (desk, field or 00), the kinds of step it takes without asking.
    /// Default: the preset's. `strict` names none; `licensed` lets `00` push, merge and close
    /// linked issues.
    #[schema(title = "Without asking")]
    unattended: Option<BTreeMap<String, Vec<String>>>,
    /// Branch patterns a push to which always waits for a person, such as main.
    #[schema(title = "Protected branches", default = Some(default_protected()))]
    protected: Option<Vec<String>>,
    /// How long a request waits for a decision before it expires as refused.
    #[schema(
        title = "A request waits",
        format = "seconds",
        default = Some(GreenInkPolicy::default().request_ttl().as_secs())
    )]
    request_ttl_secs: Option<u64>,
    /// How long an approval covers its step when the signer does not choose. A standing Mission
    /// whose windows are further apart than this loses the approval before it can spend it.
    #[schema(
        title = "An approval lasts",
        format = "seconds",
        default = Some(GreenInkPolicy::default().approval_ttl().as_secs())
    )]
    approval_ttl_secs: Option<u64>,
    /// Group open requests by Mission incident or by exact step.
    #[schema(title = "Coalesce requests", default = Some(GreenInkPolicy::default().coalesce()))]
    coalesce: Option<GreenInkCoalesce>,
    /// Pause further attempts on the Mission's route while a decision waits for a person.
    #[schema(title = "Pause the Mission route", default = Some(GreenInkPolicy::default().pause_lane()))]
    pause_lane: Option<bool>,
    /// Refuse an `issue-close`, `issue-assign` or `issue-comment` request for an issue the
    /// Mission is not linked to. Off, any well-formed issue is filed, linked or not.
    #[schema(
        title = "Refuse issues the Mission is not linked to",
        default = Some(GreenInkPolicy::default().check_issue_links())
    )]
    check_issue_links: Option<bool>,
    /// Steps refused outright, each as `KIND PATTERN` (a glob on the target; a pushed or
    /// released ref is matched by its full name), such as `release refs/tags/v0.*`. No request
    /// is filed for one.
    #[schema(title = "Steps refused outright", default = Some(default_deny()))]
    deny: Option<Vec<String>>,
    /// Steps that always wait for a person, each as `KIND PATTERN`: no clearance, unattended
    /// list or class authorisation lets one through.
    #[schema(title = "Steps that always wait for a person", default = Some(default_park()))]
    park: Option<Vec<String>>,
    /// The kinds of step the Operation's charge decides, audited, without a person. `[]` leaves
    /// every request for a person.
    #[schema(title = "Kinds its charge decides", default = Some(default_charge_decides()))]
    charge_decides: Option<Vec<String>>,
    /// The kinds of step this Operation asks a person for although its charge could decide them,
    /// such as `release`. The Operation's rules say so, AI6 enforces it and the charge reads it.
    #[schema(title = "Kinds a person decides", default = Some(default_person()))]
    person: Option<Vec<String>>,
}

impl GreenInkDefinition {
    /// Validates the written values and applies them over the preset. `kinds` adds to the
    /// built-ins; `unattended` replaces the preset's list for each clearance it names.
    ///
    /// # Errors
    ///
    /// Returns a message naming the key for an invalid kind, an unknown clearance, an
    /// unattended kind the Operation does not govern, a pattern that is not a glob, or a zero
    /// request lifetime.
    pub fn resolve(&self) -> Result<GreenInkPolicy, String> {
        let mut policy = GreenInkPolicy::preset(self.preset.unwrap_or_else(default_preset));
        if let Some(coalesce) = self.coalesce {
            policy.coalesce = coalesce;
        }
        if let Some(pause_lane) = self.pause_lane {
            policy.pause_lane = pause_lane;
        }
        if let Some(check) = self.check_issue_links {
            policy.check_issue_links = check;
        }
        if let Some(kinds) = &self.kinds {
            for kind in kinds {
                if !valid_kind(kind) {
                    return Err(format!(
                        "green_ink kinds has invalid kind {kind:?}; use a-z, 0-9, '-' or '_'"
                    ));
                }
                policy.kinds.insert(kind.clone());
            }
        }
        if let Some(requesters) = &self.requesters {
            policy.requesters = requesters.iter().map(ai6_diptel::word_of).collect();
        }
        if let Some(unattended) = &self.unattended {
            for (clearance, kinds) in unattended {
                known_clearance(clearance, "unattended")?;
                if let Some(kind) = kinds.iter().find(|kind| !policy.kinds.contains(*kind)) {
                    return Err(format!(
                        "green_ink unattended names kind {kind:?}, which the Operation does not govern"
                    ));
                }
                policy
                    .unattended
                    .insert(clearance.clone(), kinds.iter().cloned().collect());
            }
            policy.unattended.retain(|_, kinds| !kinds.is_empty());
        }
        for (key, listed) in [
            ("charge_decides", &self.charge_decides),
            ("person", &self.person),
        ] {
            if let Some(kinds) = listed
                && let Some(kind) = kinds.iter().find(|kind| !policy.kinds.contains(*kind))
            {
                return Err(format!(
                    "green_ink {key} names kind {kind:?}, which the Operation does not govern"
                ));
            }
        }
        if let Some(kinds) = &self.charge_decides {
            policy.charge_decides = kinds.iter().cloned().collect();
        }
        if let Some(kinds) = &self.person {
            policy.person = kinds.iter().cloned().collect();
        }
        if let Some(protected) = &self.protected {
            policy.matchers = compile(protected)?;
            policy.protected.clone_from(protected);
        }
        if let Some(seconds) = self.request_ttl_secs {
            if seconds == 0 {
                return Err("green_ink request_ttl_secs must be at least 1".to_owned());
            }
            policy.request_ttl = Duration::from_secs(seconds);
        }
        if let Some(seconds) = self.approval_ttl_secs {
            if seconds == 0 {
                return Err("green_ink approval_ttl_secs must be at least 1".to_owned());
            }
            policy.approval_ttl = Duration::from_secs(seconds);
        }
        for (key, rule, listed) in [
            ("deny", StepRule::Deny, &self.deny),
            ("park", StepRule::Park, &self.park),
        ] {
            for entry in listed.iter().flatten() {
                let (kind, pattern) = entry.split_once(' ').ok_or_else(|| {
                    format!("green_ink {key} entry {entry:?} must read `KIND PATTERN`")
                })?;
                if !valid_kind(kind) {
                    return Err(format!(
                        "green_ink {key} entry {entry:?} has invalid kind {kind:?}"
                    ));
                }
                let matcher = Glob::new(pattern.trim())
                    .map_err(|error| format!("green_ink {key} pattern {pattern:?}: {error}"))?
                    .compile_matcher();
                policy.rules.push(StepEntry {
                    rule,
                    kind: kind.to_owned(),
                    entry: entry.clone(),
                    matcher,
                });
                match rule {
                    StepRule::Deny => policy.deny.push(entry.clone()),
                    StepRule::Park => policy.park.push(entry.clone()),
                }
            }
        }
        Ok(policy)
    }
}

/// Whether an Agent of clearance `have` meets a minimum of `min`; an unknown clearance on
/// either side does not.
pub fn clearance_at_least(have: &str, min: &str) -> bool {
    let rank = |clearance| ai6_diptel::from_word::<ClearanceLevel>(clearance);
    matches!((rank(have), rank(min)), (Some(have), Some(min)) if have >= min)
}

fn known_clearance(clearance: &str, key: &str) -> Result<String, String> {
    if ai6_diptel::from_word::<ClearanceLevel>(clearance).is_some() {
        Ok(clearance.to_owned())
    } else {
        Err(format!(
            "green_ink {key} has unknown clearance {clearance:?}; use desk, field or 00"
        ))
    }
}

fn compile(patterns: &[String]) -> Result<Vec<GlobMatcher>, String> {
    patterns
        .iter()
        .map(|pattern| {
            Glob::new(pattern)
                .map(|glob| glob.compile_matcher())
                .map_err(|error| format!("green_ink protected pattern {pattern:?}: {error}"))
        })
        .collect()
}

pub(crate) fn valid_kind(kind: &str) -> bool {
    !kind.is_empty()
        && kind
            .bytes()
            .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || b"-_".contains(&byte))
}

fn invalid(message: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidInput, message)
}

/// Why a request for a step that needs green ink may not ask to enact its recommendation on
/// expiry, or `None` when it may.
///
/// The Station's `[approvals] enact_on_expiry_for_green_ink` must be on, and the effective policy
/// must accept its value: the shipped `default` profile asks for `false`, so a Station with it on
/// is outside that profile and enacts nothing, and `open` accepts it. A step that needs no green
/// ink is not asked about. The answer is read again at expiry, with whatever policy is then in
/// force.
pub fn enact_on_expiry_refusal(
    policy: &crate::directorates::m::policies::EffectivePolicy,
    approvals: &crate::station::limits::ApprovalLimits,
) -> Option<String> {
    const KEY: &str = "approvals.enact_on_expiry_for_green_ink";
    if !approvals.enact_on_expiry_for_green_ink {
        return Some(format!(
            "this Station does not enact a recommendation on a green ink step when its request \
             expires ({KEY} is false)"
        ));
    }
    let runtime = crate::directorates::m::config::StationRuntime {
        approvals: approvals.clone(),
        ..Default::default()
    };
    match policy.judge_section("station", &runtime) {
        Ok(findings) => findings
            .found
            .iter()
            .find(|finding| finding.key == KEY)
            .map(|finding| finding.line()),
        Err(error) => Some(format!(
            "{KEY} could not be judged against the policy: {error}"
        )),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scope(kind: &str, target: &str) -> ActionScope {
        ActionScope::try_new(kind, target).unwrap()
    }

    #[test]
    fn an_expired_green_ink_step_enacts_a_recommendation_only_under_a_profile_that_accepts_it() {
        use crate::directorates::m::policies::{EffectivePolicy, PoliciesRecord, PolicyLayers};
        let open = PolicyLayers::fresh()
            .unwrap()
            .with_record(PoliciesRecord {
                using: "open".to_owned(),
                ..PoliciesRecord::default()
            })
            .unwrap()
            .effective()
            .unwrap();
        let default = EffectivePolicy::shipped_default();
        let mut limits = crate::station::limits::ApprovalLimits::default();

        // Left off, as it ships, no profile enacts.
        assert!(!limits.enact_on_expiry_for_green_ink);
        for policy in [default, &open] {
            let refusal = enact_on_expiry_refusal(policy, &limits).unwrap();
            assert!(refusal.contains("is false"), "{refusal}");
        }

        // Turned on, the profile the person chose decides.
        limits.enact_on_expiry_for_green_ink = true;
        let refusal = enact_on_expiry_refusal(default, &limits).unwrap();
        assert!(
            refusal.contains("approvals.enact_on_expiry_for_green_ink")
                && refusal.contains(default.name()),
            "the `default` profile names the setting and itself: {refusal}"
        );
        assert_eq!(enact_on_expiry_refusal(&open, &limits), None);
    }

    #[test]
    fn a_target_is_compared_with_what_its_mission_is_linked_to() {
        let linked = LinkedResources {
            items: vec!["gh:o/r#14".to_owned()],
            branches: vec!["G/work".to_owned()],
        };
        let nothing = LinkedResources::default();
        for (kind, target, accepted) in [
            ("merge", "PR 14", true),
            ("merge", "PR o/r#14", true),
            ("merge", "https://github.com/o/r/pull/14", true),
            ("merge", "PR 15", false),
            ("merge", "PR other/repo#14", false),
            ("push", "origin:refs/heads/G/work", true),
            ("push", "origin:G/work", true),
            ("push", "origin:refs/heads/main", false),
            ("delete", "origin:refs/heads/main", false),
            ("release", "tag v1.2", true),
            ("issue-close", "gh:o/r#9", true),
        ] {
            let scope = scope(kind, target);
            assert_eq!(
                scope.check_resource_link(&linked).is_ok(),
                accepted,
                "{kind} {target}"
            );
            assert!(
                scope.check_resource_link(&nothing).is_ok(),
                "nothing is linked, so nothing contradicts {kind} {target}"
            );
        }
        let refused = scope("push", "origin:refs/heads/main")
            .check_resource_link(&linked)
            .unwrap_err()
            .to_string();
        assert!(
            refused.contains("refs/heads/main") && refused.contains("G/work"),
            "{refused}"
        );
        assert_eq!(
            scope("merge", "PR 14").linked_pull(&linked),
            Some("gh:o/r#14")
        );
        assert_eq!(scope("push", "origin:G/work").linked_pull(&linked), None);
    }

    #[test]
    fn a_target_that_names_no_decidable_object_is_refused_per_kind() {
        let accepted = [
            ("merge", "PR 42"),
            ("merge", "PR other/repo#42"),
            ("merge", "PR #7"),
            ("merge", "https://github.com/o/r/pull/9"),
            ("merge", "https://gitlab.example/g/p/-/merge_requests/3"),
            ("release", "tag v1.2.0"),
            ("release", "origin:refs/tags/v1.2.0"),
            ("release", "v1.2.0"),
            ("push", "origin:refs/heads/main"),
            ("push", "origin:refs/heads/*"),
            ("push", "main"),
            ("delete", "origin:refs/heads/old"),
            ("issue-close", "gh:o/r#4"),
            ("issue-comment", "jira:OPS-12"),
            ("clearance", "anything at all"),
            (SAFE_HOUSE_DELETE, "a safe house"),
            ("deploy", "production now"),
        ];
        for (kind, target) in accepted {
            scope(kind, target)
                .check_target()
                .unwrap_or_else(|error| panic!("{kind} {target:?}: {error}"));
        }
        let refused = [
            ("merge", "PR banana"),
            ("merge", "PR"),
            ("merge", "42"),
            ("merge", "PR 4 2"),
            ("merge", "https://github.com/o/r/issues/9"),
            ("release", "tag "),
            ("release", "tag v1 v2"),
            ("release", "release"),
            ("push", "origin:two words"),
            ("delete", "origin: "),
            ("issue-close", "no-colon"),
            ("issue-assign", ":item"),
            ("issue-comment", "gh: "),
        ];
        for (kind, target) in refused {
            let error = scope(kind, target)
                .check_target()
                .expect_err(&format!("{kind} {target:?} names no decidable object"));
            assert_eq!(error.kind(), io::ErrorKind::InvalidInput);
            assert!(error.to_string().contains(kind), "{error}");
        }
    }

    #[test]
    fn strict_asks_for_every_governed_step_and_desk_may_not_ask() {
        let policy = GreenInkPolicy::default();
        let main = scope("push", "origin:refs/heads/main");
        assert_eq!(policy.requirement("field", &main), Requirement::GreenInk);
        assert_eq!(policy.requirement("00", &main), Requirement::GreenInk);
        assert_eq!(policy.requirement("desk", &main), Requirement::Refused);
        assert_eq!(
            policy.requirement("00", &scope("merge", "PR 42")),
            Requirement::GreenInk
        );
        assert_eq!(
            policy.requirement("field", &scope("deploy", "production")),
            Requirement::Refused,
            "a kind the Operation does not govern"
        );
        let op = crate::directorates::m::policies::OperationKeys {
            green_ink: crate::directorates::m::policies::views::GreenInkKeys::of(&policy),
            ..Default::default()
        };
        assert!(
            crate::directorates::m::policies::EffectivePolicy::shipped_default()
                .judge_operation(&op)
                .unwrap()
                .is_empty()
        );
    }

    #[test]
    fn only_protected_refs_need_green_ink_for_a_push() {
        let policy = GreenInkPolicy::default();
        for target in ["main", "origin:main", "refs/tags/v1.2.0", "release/2.0"] {
            assert_eq!(
                policy.requirement("field", &scope("push", target)),
                Requirement::GreenInk,
                "{target}"
            );
        }
        assert_eq!(
            policy.requirement("field", &scope("push", "origin:ai6/mission-7")),
            Requirement::NotRequired
        );
        assert_eq!(scope("push", "origin:main").pushed_ref(), "refs/heads/main");
    }

    #[test]
    fn licensed_lets_00_push_and_merge_unattended_and_says_so() {
        let policy = GreenInkPolicy::preset(GreenInkPreset::Licensed);
        assert_eq!(
            policy.requirement("00", &scope("push", "main")),
            Requirement::NotRequired
        );
        assert_eq!(
            policy.requirement("00", &scope("merge", "PR 1")),
            Requirement::NotRequired
        );
        assert_eq!(
            policy.requirement("00", &scope("release", "tag v1")),
            Requirement::GreenInk
        );
        assert_eq!(
            policy.requirement("field", &scope("push", "main")),
            Requirement::GreenInk
        );
        let op = crate::directorates::m::policies::OperationKeys {
            green_ink: crate::directorates::m::policies::views::GreenInkKeys::of(&policy),
            ..Default::default()
        };
        let findings = crate::directorates::m::policies::EffectivePolicy::shipped_default()
            .judge_operation(&op)
            .unwrap();
        assert_eq!(
            findings.len(),
            1,
            "unattended push, merge and issue-close: {findings:?}"
        );
        assert_eq!(findings[0].key, "green_ink.unattended");
        for step in ["00.push", "00.merge", "00.issue-close"] {
            assert!(
                findings[0].value.contains(step),
                "{step} in {:?}",
                findings[0]
            );
        }
    }

    #[test]
    fn configuration_picks_a_preset_then_overrides_each_part() {
        let strict: GreenInkDefinition = crate::directorates::m::records::from_toml("").unwrap();
        assert_eq!(strict.resolve().unwrap(), GreenInkPolicy::default());

        let custom: GreenInkDefinition = crate::directorates::m::records::from_toml(
            "preset = \"licensed\"\nkinds = [\"deploy\"]\nrequesters = [\"desk\", \"field\", \"00\"]\n\
             unattended = { \"00\" = [], field = [\"deploy\"] }\nprotected = [\"refs/heads/trunk\"]\n\
             request_ttl_secs = 600\n",
        )
        .unwrap();
        let policy = custom.resolve().unwrap();
        assert_eq!(
            policy.requirement("00", &scope("push", "trunk")),
            Requirement::GreenInk,
            "an empty list takes the preset's unattended kinds away"
        );
        assert_eq!(
            policy.requirement("field", &scope("deploy", "production")),
            Requirement::NotRequired
        );
        assert_eq!(
            policy.requirement("desk", &scope("merge", "PR 3")),
            Requirement::GreenInk
        );
        assert_eq!(
            policy.requirement("00", &scope("push", "main")),
            Requirement::NotRequired
        );
        assert_eq!(policy.request_ttl(), Duration::from_secs(600));
        let op = crate::directorates::m::policies::OperationKeys {
            green_ink: crate::directorates::m::policies::views::GreenInkKeys::of(&policy),
            ..Default::default()
        };
        let findings = crate::directorates::m::policies::EffectivePolicy::shipped_default()
            .judge_operation(&op)
            .unwrap();
        assert_eq!(findings.len(), 3, "{findings:?}");

        for bad in [
            "kinds = [\"Deploy\"]",
            "requesters = [\"admin\"]",
            "unattended = { \"00\" = [\"deploy\"] }",
            "protected = [\"refs/[\"]",
            "request_ttl_secs = 0",
        ] {
            let read = crate::directorates::m::records::from_toml::<GreenInkDefinition>(bad)
                .and_then(|definition| definition.resolve());
            assert!(read.is_err(), "{bad}");
        }
    }

    #[test]
    fn an_approval_covers_the_same_ref_however_it_was_written() {
        let approved = scope("push", "origin:main");
        assert!(approved.covers(&scope("push", "origin:refs/heads/main")));
        assert!(
            !approved.covers(&scope("push", "refs/heads/main")),
            "a step without a remote may go anywhere"
        );
        assert!(scope("push", "main").covers(&scope("push", "upstream:refs/heads/main")));
        assert!(scope("push", "main").covers(&scope("push", "refs/heads/main")));
        assert!(!scope("merge", "PR 42").covers(&scope("merge", "PR other/repo#42")));
        assert!(scope("merge", "PR o/r#42").covers(&scope("merge", "pr o/r #42")));
        assert!(!approved.covers(&scope("push", "upstream:refs/heads/main")));
        assert!(!approved.covers(&scope("push", "origin:refs/tags/main")));
        assert!(!approved.covers(&scope("delete", "origin:refs/heads/main")));
        assert!(scope("merge", "pr #42").covers(&scope("merge", "PR 42")));
        assert!(!scope("merge", "PR 42").covers(&scope("merge", "PR 421")));
        assert!(scope("release", "tag  v1.2.0").covers(&scope("release", "Tag v1.2.0")));
    }

    #[test]
    fn a_safe_house_delete_covers_exactly_its_own_target() {
        let approved = scope(SAFE_HOUSE_DELETE, "safe house m-1 on Station a:b");
        assert!(approved.covers(&scope(SAFE_HOUSE_DELETE, "safe house m-1 on Station a:b")));
        for other in [
            "safe house m-1 on Station x:b",
            "Safe House m-1 on Station a:b",
            "safe house  m-1 on Station a:b",
            "safe house m-1 on Station a:b2",
        ] {
            assert!(
                !approved.covers(&scope(SAFE_HOUSE_DELETE, other)),
                "{other:?}"
            );
        }
        assert!(!approved.covers(&scope("delete", "safe house m-1 on Station a:b")));
        assert_eq!(
            GreenInkPolicy::default().requirement("field", &approved),
            Requirement::GreenInk
        );
    }

    #[test]
    fn a_secret_use_covers_exactly_its_own_text_and_every_preset_asks() {
        let approved = scope(SECRET_USE, "write a file #0a1b2c3d4e5f6071");
        assert!(approved.covers(&scope(SECRET_USE, "write a file #0a1b2c3d4e5f6071")));
        assert!(!approved.covers(&scope(SECRET_USE, "Write a file #0a1b2c3d4e5f6071")));
        assert!(!approved.covers(&scope(SECRET_USE, "write a file #0a1b2c3d4e5f6072")));
        assert!(!approved.covers(&scope("delete", "write a file #0a1b2c3d4e5f6071")));
        for preset in [GreenInkPreset::Strict, GreenInkPreset::Licensed] {
            let policy = GreenInkPolicy::preset(preset);
            for clearance in ["field", "00"] {
                assert_eq!(
                    policy.requirement(clearance, &approved),
                    Requirement::GreenInk,
                    "{preset:?} {clearance}"
                );
            }
        }
    }

    #[test]
    fn scopes_are_bounded_and_clearances_rank() {
        assert!(ActionScope::try_new("push", "main").is_ok());
        for (kind, target) in [
            ("", "main"),
            ("Push", "main"),
            ("push", " "),
            ("push", "main\nrm"),
        ] {
            assert!(
                ActionScope::try_new(kind, target).is_err(),
                "{kind:?} {target:?}"
            );
        }
        let long = ActionScope::try_new("push", "x".repeat(257)).unwrap();
        let limits = crate::station::limits::ApprovalLimits::default();
        assert!(long.check_size(&limits).is_err());
        assert!(
            ActionScope::try_new("push", "x".repeat(256))
                .unwrap()
                .check_size(&limits)
                .is_ok()
        );
        assert!(clearance_at_least("00", "field"));
        assert!(clearance_at_least("field", "field"));
        assert!(!clearance_at_least("desk", "field"));
        assert!(!clearance_at_least("root", "desk"));
    }

    #[test]
    fn one_step_written_two_ways_is_one_step() {
        let same = |left: (&str, &str), right: (&str, &str)| {
            scope(left.0, left.1).same_step(&scope(right.0, right.1))
        };
        assert!(same(
            ("release", "tag v1.2.0"),
            ("release", "refs/tags/v1.2.0")
        ));
        assert!(same(
            ("release", "v1.2.0"),
            ("release", "origin:refs/tags/v1.2.0")
        ));
        assert!(!same(("release", "tag v1.2.0"), ("release", "tag v1.2.1")));
        assert!(!same(("release", "origin:v1"), ("release", "upstream:v1")));
        assert!(same(("push", "main"), ("push", "origin:refs/heads/main")));
        assert!(!same(("push", "main"), ("delete", "main")));
        assert!(same(("merge", "PR 42"), ("merge", "pr #42")));
        assert!(!same(("merge", "PR 42"), ("merge", "PR other/repo#42")));
    }

    #[test]
    fn deny_and_park_lists_name_steps_and_a_bad_entry_is_refused_by_name() {
        let definition: GreenInkDefinition = crate::directorates::m::records::from_toml(
            "deny = [\"release refs/tags/v0.*\"]\npark = [\"merge PR 7\"]\napproval_ttl_secs = 86400\n",
        )
        .unwrap();
        let policy = definition.resolve().unwrap();
        assert_eq!(
            policy.rule(&scope("release", "tag v0.4.0")),
            Some((StepRule::Deny, "release refs/tags/v0.*"))
        );
        assert_eq!(
            policy.rule(&scope("merge", "PR 7")),
            Some((StepRule::Park, "merge PR 7"))
        );
        assert_eq!(policy.rule(&scope("merge", "PR 8")), None);
        assert_eq!(policy.rule(&scope("release", "tag v1.0.0")), None);
        assert_eq!(policy.approval_ttl(), Duration::from_secs(86_400));
        assert_eq!(
            GreenInkPolicy::default().approval_ttl(),
            DEFAULT_APPROVAL_TTL
        );

        for (text, named) in [
            ("deny = [\"release\"]", "KIND PATTERN"),
            ("park = [\"Merge x\"]", "invalid kind"),
            ("approval_ttl_secs = 0", "approval_ttl_secs"),
        ] {
            let bad: GreenInkDefinition = crate::directorates::m::records::from_toml(text).unwrap();
            let message = bad.resolve().unwrap_err();
            assert!(message.contains(named), "{text}: {message}");
        }
    }

    fn schema_default(key: &str) -> Option<guatiao::Value> {
        let section = "record.operation.green_ink";
        let node = crate::settings::schema(section).unwrap_or_else(|| panic!("no {section}"));
        let fields =
            crate::settings::fields(&node).unwrap_or_else(|| panic!("{section} is not a table"));
        fields
            .into_iter()
            .find(|field| field.key() == key)
            .unwrap_or_else(|| panic!("{section} has no {key}"))
            .default()
            .cloned()
    }

    #[test]
    fn the_schema_defaults_are_the_policy_defaults() {
        use guatiao::{FromValue, ToValue};

        let policy = GreenInkPolicy::default();
        let preset =
            GreenInkPreset::from_value(schema_default("preset").as_ref().unwrap()).unwrap();
        assert_eq!(GreenInkPolicy::preset(preset), policy);
        let ordered: Vec<_> = ClearanceLevel::ALL
            .into_iter()
            .map(|level| ai6_diptel::word_of(&level))
            .filter(|word| policy.requesters.contains(word.as_str()))
            .collect();
        assert_eq!(
            default_requesters()
                .iter()
                .map(ai6_diptel::word_of)
                .collect::<Vec<_>>(),
            ordered
        );
        let same = |key: &str, value: guatiao::Value| {
            assert_eq!(schema_default(key).unwrap(), value, "{key}");
        };
        same("requesters", default_requesters().to_value().unwrap());
        same("protected", policy.protected.to_value().unwrap());
        same(
            "request_ttl_secs",
            policy.request_ttl().as_secs().to_value().unwrap(),
        );
        same(
            "approval_ttl_secs",
            policy.approval_ttl().as_secs().to_value().unwrap(),
        );
        same("coalesce", policy.coalesce().to_value().unwrap());
        same("pause_lane", policy.pause_lane().to_value().unwrap());
        same(
            "check_issue_links",
            policy.check_issue_links().to_value().unwrap(),
        );
        same("deny", policy.deny.to_value().unwrap());
        same("park", policy.park.to_value().unwrap());
        same(
            "charge_decides",
            policy
                .charge_decides
                .iter()
                .cloned()
                .collect::<Vec<_>>()
                .to_value()
                .unwrap(),
        );
        same(
            "person",
            policy
                .person
                .iter()
                .cloned()
                .collect::<Vec<_>>()
                .to_value()
                .unwrap(),
        );
        assert!(schema_default("kinds").is_none());
        assert!(schema_default("unattended").is_none());
    }

    #[test]
    fn a_record_that_names_one_value_keeps_the_policy_for_the_rest() {
        let definition: GreenInkDefinition =
            crate::directorates::m::records::from_toml("coalesce = \"step\"\n").unwrap();
        assert_eq!(definition.coalesce, Some(GreenInkCoalesce::Step));
        assert!(definition.preset.is_none());
        assert!(definition.kinds.is_none());
        assert!(definition.requesters.is_none());
        assert!(definition.unattended.is_none());
        assert!(definition.protected.is_none());
        assert!(definition.request_ttl_secs.is_none());
        assert!(definition.approval_ttl_secs.is_none());
        assert!(definition.pause_lane.is_none());
        assert!(definition.check_issue_links.is_none());
        assert!(definition.deny.is_none());
        assert!(definition.park.is_none());
        assert!(definition.charge_decides.is_none());
        assert!(definition.person.is_none());
        let mut expected = GreenInkPolicy::default();
        expected.coalesce = GreenInkCoalesce::Step;
        assert_eq!(definition.resolve().unwrap(), expected);
    }
}
