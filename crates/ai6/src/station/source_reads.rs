//! Live reads of an Operation's trackers for Universal Exports: the Headquarters Station, which
//! alone holds tracker tokens, answers each [`SourceRead`] through the Operation's own Source
//! and Tracker providers.

#[cfg(any(feature = "cables-mcp", test))]
use std::time::Duration;

#[cfg(any(feature = "cables-mcp", test))]
use guatiao::{FromValue, Schema, ToValue};
#[cfg(any(feature = "cables-mcp", test))]
use serde::{Deserialize, Serialize};

use crate::directorates::m::repository::Address;
use crate::directorates::m::roster::Roster;
use crate::directorates::registry::sources::SourcePoll;
use crate::directorates::registry::tracker::{
    ReplyPoll, SourceBoard, SourceRead, SourceReadAnswer, SourceReadComment, SourceReadItem,
    Tracker,
};
use crate::station::issues::TrackerBuilder;
use crate::station::limits::SourceLimits;
use crate::station::probes;
use crate::station::sources::{SourceBuilder, SourceSetup, source_setups};

/// Answers `read` through the Operation's providers, which `build` and `build_tracker` make
/// from each instance's settings. What cannot be read is the answer's `error`, never a panic.
pub(crate) fn answer(
    read: &SourceRead,
    roster: &Roster,
    limits: &SourceLimits,
    build: &SourceBuilder<'_>,
    build_tracker: &TrackerBuilder<'_>,
) -> SourceReadAnswer {
    let refused = |error: String| SourceReadAnswer {
        error: Some(error),
        ..SourceReadAnswer::default()
    };
    let Ok(operation) = roster.operation(&read.operation) else {
        return refused(format!("there is no Operation {}", read.operation));
    };
    let setups: Vec<_> = source_setups(operation, limits)
        .into_iter()
        .flatten()
        .filter(|setup| read.tracker.as_ref().is_none_or(|name| *name == setup.name))
        .collect();
    if setups.is_empty() {
        return refused(match &read.tracker {
            Some(name) => format!("Operation {} has no source {name}", read.operation),
            None => format!("Operation {} has no source", read.operation),
        });
    }
    if read.boards {
        return boards(&setups, build);
    }
    match &read.item {
        Some(item) => {
            let setup = &setups[0];
            match build_tracker(&setup.provider, &setup.settings) {
                Ok(tracker) => one(tracker.as_ref(), &setup.name, item, read.comments),
                Err(error) => refused(format!("source {}: {error}", setup.name)),
            }
        }
        None => {
            let mut answer = SourceReadAnswer::default();
            let wanted = read.query.as_deref().map(str::to_lowercase);
            for setup in setups.iter().filter(|setup| setup.intake) {
                let found = build(&setup.provider, &setup.settings).and_then(|source| {
                    source
                        .poll(SourcePoll { cursor: None })
                        .map_err(|error| error.to_string())
                });
                let batch = match found {
                    Ok(batch) => batch,
                    Err(error) => {
                        answer.error = Some(format!("source {}: {error}", setup.name));
                        continue;
                    }
                };
                for item in batch.items {
                    if answer.items.len() >= read.items as usize {
                        return answer;
                    }
                    if wanted
                        .as_ref()
                        .is_some_and(|wanted| !item.title.to_lowercase().contains(wanted))
                    {
                        continue;
                    }
                    answer.items.push(SourceReadItem {
                        tracker: setup.name.clone(),
                        id: item.id,
                        title: item.title,
                        labels: item.labels,
                        url: item.url,
                        updated: item.updated,
                        author: item.author,
                        ..SourceReadItem::default()
                    });
                }
            }
            answer
        }
    }
}

/// The board each of `setups` names. An instance whose provider names none has no entry; one
/// that cannot be built is the answer's `error`, and the others are still answered.
fn boards(setups: &[SourceSetup], build: &SourceBuilder<'_>) -> SourceReadAnswer {
    let mut answer = SourceReadAnswer::default();
    for setup in setups {
        let named = build(&setup.provider, &setup.settings)
            .and_then(|source| source.board_url().map_err(|error| error.to_string()));
        match named {
            Ok(Some(url)) => answer.boards.push(SourceBoard {
                tracker: setup.name.clone(),
                provider: setup.provider.clone(),
                url,
            }),
            Ok(None) => {}
            Err(error) => answer.error = Some(format!("source {}: {error}", setup.name)),
        }
    }
    answer
}

/// One item of instance `name` and its latest `most` comments.
fn one(tracker: &dyn Tracker, name: &str, item: &str, most: u32) -> SourceReadAnswer {
    let issue = match tracker.issue(item.to_owned()) {
        Ok(issue) => issue,
        Err(error) => {
            return SourceReadAnswer {
                error: Some(format!("{name}:{item}: {error}")),
                ..SourceReadAnswer::default()
            };
        }
    };
    let mut comments: Vec<SourceReadComment> = Vec::new();
    let mut error = None;
    if most > 0 {
        match tracker.replies(ReplyPoll {
            items: vec![item.to_owned()],
            since: None,
        }) {
            Ok(batch) => {
                let skip = batch.replies.len().saturating_sub(most as usize);
                comments = batch
                    .replies
                    .into_iter()
                    .skip(skip)
                    .map(SourceReadComment::of)
                    .collect();
            }
            Err(error_read) => {
                error = Some(format!("its comments could not be read: {error_read}"))
            }
        }
    }
    SourceReadAnswer {
        item: Some(SourceReadItem {
            tracker: name.to_owned(),
            id: issue.id,
            title: issue.title,
            state: Some(issue.state),
            labels: issue.labels,
            assignees: issue.assignees,
            url: issue.url,
            updated: issue.updated,
            author: issue.author_id,
            body: Some(issue.body),
        }),
        comments,
        items: Vec::new(),
        boards: Vec::new(),
        error,
    }
}

/// The address of the repository `operation` works on, from its own record: the `https` page its
/// first repository Source names (`build` makes the provider, which answers from its settings
/// with no request). Never read from a checkout: a Run can write a checkout's configuration.
///
/// # Errors
///
/// That the Operation's record names no address, or one that is not read (`https` and `ssh` only).
pub(crate) fn operation_address(
    operation: &crate::directorates::m::roster::Operation,
    build: &SourceBuilder<'_>,
) -> Result<Address, String> {
    #[cfg(test)]
    if let Some(address) = on_disk::address_of(operation) {
        return Ok(address);
    }
    // The record's own `repository` wins over any Source's page.
    if let Some(address) = &operation.repository {
        if let Some(station) = crate::station::made_address::station_named(address) {
            return Err(format!(
                "Operation {} takes its repository from Station {station}'s own checkout, which \
                 no server address names",
                operation.id
            ));
        }
        return Address::parse_setting(address);
    }
    let web = source_setups(operation, &SourceLimits::default())
        .into_iter()
        .flatten()
        .map(|setup| crate::station::sources::source_facts(build, &setup.provider, &setup.settings))
        // A project (Jira's) has a site, not a repository.
        .find_map(|facts| facts.web.filter(|_| facts.project.is_none()));
    let web = web.ok_or_else(|| {
        format!(
            "Operation {} names no repository address: set its `repository`, or give one of its \
             Sources an https repository page",
            operation.id
        )
    })?;
    Address::parse(&web)
}

/// The address a Mission's work is saved to and fetched from, which the Station keeps and the
/// copy never says: `remote` as an address (a URL or a path) is used as written; a bare remote
/// name (`origin`), which the copy's own configuration would resolve to whatever a Run wrote
/// there, is the address the Operation's record names instead ([`operation_address`]).
///
/// # Errors
///
/// That `remote` is a name and the Operation's record names no address that is read.
pub(crate) fn checkpoint_address(
    operation: &crate::directorates::m::roster::Operation,
    remote: &str,
    build: &SourceBuilder<'_>,
) -> Result<String, String> {
    if is_address(remote) {
        return Ok(remote.to_owned());
    }
    operation_address(operation, build)
        .map(|address| address.as_str().to_owned())
        .map_err(|why| {
            format!(
                "`checkpoint_remote` is the name {remote:?}, which only the copy resolves: {why}"
            )
        })
}

/// The address to fetch a checkpoint from that was recorded as saved to `recorded`: the
/// Operation's `checkpoint_remote` when that is what was recorded (a record keeps no password,
/// which the setting may hold), else as [`checkpoint_address`] reads it, so a name an older build
/// recorded is the address of the Operation's record.
///
/// # Errors
///
/// As [`checkpoint_address`].
pub(crate) fn recorded_address(
    operation: &crate::directorates::m::roster::Operation,
    recorded: &str,
    build: &SourceBuilder<'_>,
) -> Result<String, String> {
    match &operation.workspace.checkpoint_remote {
        Some(set)
            if is_address(set)
                && crate::directorates::m::repository::without_secret(set) == recorded =>
        {
            Ok(set.clone())
        }
        _ => checkpoint_address(operation, recorded, build),
    }
}

/// Whether `remote` is an address, a URL or a path, and no bare remote name.
pub(crate) fn is_address(remote: &str) -> bool {
    remote.contains(['/', '\\', ':'])
}

/// Repositories a test stands up on disk, which a record cannot name (`https` and `ssh` only), each
/// by the checkout path of the Operation it is the remote of.
#[cfg(test)]
pub(crate) mod on_disk {
    use std::collections::BTreeMap;
    use std::path::{Path, PathBuf};
    use std::sync::Mutex;

    use crate::directorates::m::repository::Address;

    static REMOTES: Mutex<BTreeMap<PathBuf, PathBuf>> = Mutex::new(BTreeMap::new());

    /// The Operation whose checkout is `checkout` has its repository at `remote`.
    pub(crate) fn stands_at(checkout: &Path, remote: &Path) {
        REMOTES
            .lock()
            .unwrap()
            .insert(checkout.to_owned(), remote.to_owned());
    }

    pub(super) fn address_of(
        operation: &crate::directorates::m::roster::Operation,
    ) -> Option<Address> {
        let remotes = REMOTES.lock().unwrap();
        remotes
            .get(operation.path.as_deref()?)
            .map(|path| Address::local(path))
    }
}

/// What a person is told of an Operation whose branches cannot be checked: it has a checkout path
/// and no address to read.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct RepositoryNote {
    /// That branches cannot be checked, what to set, and the `origin` of the checkout (redacted)
    /// for a person to confirm. Shown, never used.
    pub(crate) message: String,
}

impl RepositoryNote {
    /// The note for `operation`, or `None` when it has no checkout path or an address is known
    /// (`address_known`: its `repository`, or a Source's page where the providers are loaded).
    pub(crate) fn of(
        operation: &crate::directorates::m::roster::Operation,
        address_known: bool,
    ) -> Option<Self> {
        let path = operation.path.as_deref()?;
        if address_known || operation.repository.is_some() {
            return None;
        }
        let suggestion = probes::suggested_origin(path);
        let unsaved = operation
            .workspace
            .checkpoint_remote
            .as_deref()
            .filter(|remote| !is_address(remote))
            .map_or(String::new(), |remote| {
                format!(
                    ", and running work is not checkpointed (`checkpoint_remote` is the name \
                     {remote:?}),"
                )
            });
        Some(Self {
            message: format!(
                "Operation {} has a checkout and no `repository` address: a branch deliverable \
                 reads as unprobed and `repo_ref` is refused{unsaved} until one is set{}",
                operation.id,
                suggestion
                    .as_deref()
                    .map_or(String::new(), |origin| format!(
                        "; the checkout's origin is {origin}, to confirm and set as `repository` \
                     (it is not used until then)"
                    )),
            ),
        })
    }
}

/// What kind of ref a [`RefCheck`] named.
#[cfg(any(feature = "cables-mcp", test))]
#[derive(Clone, Copy, Debug, PartialEq, Eq, ToValue, FromValue, Schema, Serialize, Deserialize)]
#[map(rename_all = "snake_case")]
#[serde(rename_all = "snake_case")]
pub enum RefKind {
    /// A branch of the repository.
    Branch,
    /// A tag of the repository.
    Tag,
    /// The head of a pull request (`pull/N`) or merge request (`merge-requests/N`).
    Pull,
}

/// A question of what a ref of an Operation's configured repository points at. It names a ref and
/// nothing else: no remote, path or address, so it can reach no repository but the Operation's.
#[cfg(any(feature = "cables-mcp", test))]
#[derive(
    Clone, Debug, Default, PartialEq, Eq, ToValue, FromValue, Schema, Serialize, Deserialize,
)]
#[map(deny_unknown_fields)]
pub struct RefCheck {
    /// The Operation whose configured repository is asked.
    pub operation: String,
    /// The ref by name: a branch (`main`), a tag (`v1.2`), or a pull or merge request head
    /// (`pull/12`, `merge-requests/12`).
    pub name: String,
    /// An object ID, or its first 7 to 64 hex digits, to compare the ref with; left out, the ref
    /// is only read.
    #[serde(default)]
    pub expect: Option<String>,
}

/// What a ref of the Operation's repository pointed at when the Station read it.
#[cfg(any(feature = "cables-mcp", test))]
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, ToValue, FromValue, Schema)]
#[map(deny_unknown_fields)]
pub struct RefAnswer {
    /// The ref as asked.
    pub name: String,
    /// What it is.
    pub kind: RefKind,
    /// The object it pointed at: for a tag, the commit it names.
    pub object_id: String,
    /// When the Station read it, as Unix seconds.
    pub observed_at: f64,
    /// Whether `object_id` starts with the `expect` asked; `None` when none was asked.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub matches: Option<bool>,
}

/// The ref names `name` can be, each with its kind and full ref. `Err` for a name that is not one
/// a provider or `git` may be handed.
#[cfg(any(feature = "cables-mcp", test))]
fn ref_candidates(name: &str) -> Result<Vec<(RefKind, String)>, String> {
    let bad = |why: &str| {
        Err(format!(
            "{name:?} is not a branch, tag or pull request name: {why}"
        ))
    };
    if !probes::is_ref_name(name) {
        return bad(
            "it has a leading -, .., a control or space character, or one of ~ ^ : ? * [ \\",
        );
    }
    if name.starts_with("refs/") || name.starts_with('/') || name.ends_with('/') {
        return bad("name the branch, tag or pull request, not its full ref");
    }
    if name.contains("//") || name.contains("@{") || name.ends_with(".lock") || name == "@" {
        return bad("git does not allow it in a ref");
    }
    for prefix in ["pull", "merge-requests"] {
        let Some(rest) = name
            .strip_prefix(prefix)
            .and_then(|rest| rest.strip_prefix('/'))
        else {
            continue;
        };
        let number = rest.strip_suffix("/head").unwrap_or(rest);
        if number.is_empty() || !number.bytes().all(|byte| byte.is_ascii_digit()) {
            return bad("a pull request is pull/N and a merge request merge-requests/N");
        }
        return Ok(vec![(
            RefKind::Pull,
            format!("refs/{prefix}/{number}/head"),
        )]);
    }
    Ok(vec![
        (RefKind::Branch, format!("refs/heads/{name}")),
        (RefKind::Tag, format!("refs/tags/{name}")),
    ])
}

/// Reads one ref of `check.operation`'s configured repository at the address `address_of` takes
/// from the Operation's own record (never from a checkout), with the reading the deliverable probes
/// make of a branch and the credentials the Station's `git` already holds. It writes nothing, takes
/// no remote of its own, and says what it cannot tell as a refusal with the reason, never as
/// `matches: false`.
///
/// # Errors
///
/// Why it cannot answer: no such Operation, an Operation whose record names no address, a name that is not a ref, a remote that
/// did not answer, no ref of that name, or a name that is both a branch and a tag. The text holds
/// no credential.
#[cfg(any(feature = "cables-mcp", test))]
pub(crate) fn ref_check(
    check: &RefCheck,
    roster: &Roster,
    address_of: &dyn Fn(&crate::directorates::m::roster::Operation) -> Result<Address, String>,
    (now, wait): (f64, Duration),
) -> Result<RefAnswer, String> {
    let operation = roster
        .operation(&check.operation)
        .map_err(|_| format!("there is no Operation {}", check.operation))?;
    let expect = check
        .expect
        .as_deref()
        .map(|expect| {
            let digits = expect.len();
            if (7..=64).contains(&digits) && expect.bytes().all(|byte| byte.is_ascii_hexdigit()) {
                Ok(expect.to_ascii_lowercase())
            } else {
                Err(format!(
                    "{expect:?} is not an object ID: 7 to 64 hex digits"
                ))
            }
        })
        .transpose()?;
    let candidates = ref_candidates(&check.name)?;
    let address = address_of(operation)?;
    let wanted: Vec<String> = candidates.iter().map(|(_, full)| full.clone()).collect();
    let listed = probes::remote_refs(&address, &wanted, wait)
        .map_err(|error| format!("the repository's remote could not be read: {error}"))?;
    let mut found = Vec::new();
    for (kind, full) in &candidates {
        // An annotated tag is listed twice: the tag, and the commit it names, which is the one a
        // review is bound to.
        let peeled = format!("{full}^{{}}");
        let object = [&peeled, full].into_iter().find_map(|name| {
            listed
                .iter()
                .find(|(_, listed)| listed == name)
                .map(|(object, _)| object.clone())
        });
        if let Some(object) = object {
            found.push((*kind, object));
        }
    }
    let (kind, object_id) = match found.as_slice() {
        [] => {
            return Err(format!(
                "the repository has no branch, tag or pull request head named {}",
                check.name
            ));
        }
        [one] => one.clone(),
        _ => {
            return Err(format!(
                "{} is both a branch and a tag of the repository: ask for it once it is not",
                check.name
            ));
        }
    };
    let matches = expect.map(|expect| object_id.to_ascii_lowercase().starts_with(&expect));
    Ok(RefAnswer {
        name: check.name.clone(),
        kind,
        object_id,
        observed_at: now,
        matches,
    })
}

#[cfg(test)]
mod tests;
