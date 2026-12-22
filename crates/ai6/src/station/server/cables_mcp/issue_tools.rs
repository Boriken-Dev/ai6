//! The Agent's issue tools: read the issues its Mission is linked to, comment, ask a question
//! and wait for the answer, change labels or state, and propose another link.
//!
//! The tools exist only on an endpoint whose Station opened its [`IssueDesk`]. Every `issue`
//! argument is `TRACKER:ITEM` and must be an active link of the caller's own Mission; the desk
//! answers anything else "not linked to this Mission".
//!
//! `repo_ref` is the one read here that names no issue: it reads a ref of the Run's own
//! Operation's repository, as a read tool listed with the others (a `desk` Agent has it too).

use rmcp::handler::server::wrapper::Parameters;
use rmcp::{tool, tool_router};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use super::CableTools;
use crate::station::server::issues::{Caller, IssueDesk, NewIssue, UpdateRequest};
use crate::station::source_reads::RefCheck;

/// The tools a Run whose Mission is linked to no issue is not shown: each acts on a linked
/// issue, or files one, and the Mission has none to start from.
pub(super) const NAMES: [&str; 10] = [
    "issues",
    "repo_ref",
    "issue_read",
    "issue_comment",
    "issue_request_info",
    "issue_update",
    "issue_create",
    "issue_split",
    "issue_mirror",
    "issue_link",
];

#[derive(Deserialize, JsonSchema)]
struct IssueArgs {
    /// The linked issue, as `issues` lists it: `TRACKER:ITEM`.
    issue: String,
}

#[derive(Deserialize, JsonSchema)]
struct RefArgs {
    /// The Operation whose repository is asked: yours, which is the default. Another's is refused.
    #[serde(default)]
    operation: Option<String>,
    /// The ref by name: a branch (`main`), a tag (`v1.2`), or a pull or merge request head
    /// (`pull/12`, `merge-requests/12`). Never a URL, a remote or a path.
    #[serde(rename = "ref")]
    reference: String,
    /// An object ID, or its first 7 to 64 hex digits, to compare the ref with.
    #[serde(default)]
    expect: Option<String>,
}

#[derive(Deserialize, JsonSchema)]
struct CommentArgs {
    /// The linked issue: `TRACKER:ITEM`.
    issue: String,
    /// The comment, as Markdown. Do not include secrets; links go only to the tracker's and
    /// the repository's own hosts.
    body: String,
    /// Why, for the person who decides when green ink is needed: what the step is for.
    #[serde(default)]
    reason: Option<String>,
    /// Stable retry key; calling again with it returns the first answer and posts nothing.
    retry_key: String,
}

#[derive(Deserialize, JsonSchema)]
struct AskArgs {
    /// The linked issue: `TRACKER:ITEM`.
    issue: String,
    /// What you need to know to go on.
    question: String,
    /// Why, for the person who decides when green ink is needed: what the step is for.
    #[serde(default)]
    reason: Option<String>,
    /// Stable retry key, as for `issue_comment`.
    retry_key: String,
}

#[derive(Deserialize, JsonSchema)]
struct UpdateArgs {
    /// The linked issue: `TRACKER:ITEM`.
    issue: String,
    /// Labels to add; only the instance's `agent_labels` are accepted.
    #[serde(default)]
    add_labels: Vec<String>,
    /// Labels to remove; only the instance's `agent_labels` are accepted.
    #[serde(default)]
    remove_labels: Vec<String>,
    /// A workflow transition by name (Jira). One the instance does not list for Agents needs
    /// green ink.
    transition: Option<String>,
    /// Close the issue. Needs green ink.
    #[serde(default)]
    close: bool,
    /// Reopen the issue. Needs green ink.
    #[serde(default)]
    reopen: bool,
    /// Assignees to add. Needs green ink.
    #[serde(default)]
    assignees: Vec<String>,
    /// Why, for the person who decides when green ink is needed: what the step is for.
    #[serde(default)]
    reason: Option<String>,
    /// Stable retry key, as for `issue_comment`.
    retry_key: String,
}

#[derive(Deserialize, JsonSchema)]
struct LinkArgs {
    /// The issue to link: `TRACKER:ITEM`.
    issue: String,
    /// `related` or `parent`.
    relation: String,
    /// Why the Mission should be linked to it, for the person who accepts the link.
    reason: String,
}

#[derive(Deserialize, JsonSchema)]
struct NewIssueArgs {
    /// The title. It passes the same check as a comment.
    title: String,
    /// The body, as Markdown. It passes the same check as a comment.
    #[serde(default)]
    body: String,
    /// Labels to set. Intake labels are removed: a created issue never starts work by itself.
    #[serde(default)]
    labels: Vec<String>,
    /// The issue type, for a tracker that has them.
    issue_type: Option<String>,
    /// The priority, in the tracker's words.
    priority: Option<String>,
}

impl From<NewIssueArgs> for NewIssue {
    fn from(args: NewIssueArgs) -> Self {
        Self {
            title: args.title,
            body: args.body,
            labels: args.labels,
            issue_type: args.issue_type,
            priority: args.priority,
        }
    }
}

#[derive(Deserialize, JsonSchema)]
struct CreateArgs {
    /// The tracker instance to create it in, one of the Operation's.
    tracker: String,
    #[serde(flatten)]
    issue: NewIssueArgs,
    /// Stable retry key; calling again with it returns the first answer and proposes nothing.
    retry_key: String,
}

#[derive(Deserialize, JsonSchema)]
struct SplitArgs {
    /// The linked issue to split: `TRACKER:ITEM`.
    parent: String,
    /// The issues to split it into, at most 10.
    children: Vec<NewIssueArgs>,
    /// Stable retry key, as for `issue_create`.
    retry_key: String,
}

#[derive(Deserialize, JsonSchema)]
struct MirrorArgs {
    /// The linked issue to copy: `TRACKER:ITEM`.
    from: String,
    /// The tracker instance to copy it to, another of the Operation's.
    to_tracker: String,
    /// Stable retry key, as for `issue_create`.
    retry_key: String,
}

/// Whether `mission` is linked to an issue now, asked of the Station through `desk`; `false`
/// where the Run has no issue desk.
pub(super) async fn linked_issue(desk: Option<IssueDesk>, mission: Option<String>) -> bool {
    let (Some(desk), Some(mission)) = (desk, mission) else {
        return false;
    };
    tokio::task::spawn_blocking(move || desk.is_linked(&mission))
        .await
        .unwrap_or(false)
}

impl CableTools {
    /// Who is calling, as the Cable endpoint bound the Run.
    fn issue_caller(&self) -> Result<Caller, String> {
        let principal = self.principal().map_err(str::to_owned)?;
        let (Some(mission), Some(run)) = (principal.mission_id(), principal.run_id()) else {
            return Err("issues need a bound Run".to_owned());
        };
        Ok(Caller {
            operation: principal.operation().to_owned(),
            mission: mission.to_owned(),
            run: run.to_owned(),
            agent: principal.agent().to_owned(),
            exposure: self.exposure.clone(),
            reason: None,
        })
    }

    /// Whether the Run's Mission is linked to an issue now, asked of the Station at each listing.
    pub(super) async fn holds_a_linked_issue(&self) -> bool {
        linked_issue(
            self.issue_desk.get().cloned(),
            self.identity.mission_id().map(str::to_owned),
        )
        .await
    }

    /// Runs `work` on the blocking pool with the desk and the caller, and words the answer.
    async fn with_issues<F, R>(&self, work: F) -> String
    where
        F: FnOnce(&IssueDesk, &Caller) -> Result<R, String> + Send + 'static,
        R: Serialize,
    {
        let Some(desk) = self.issue_desk.get().cloned() else {
            return "Issue tools are unavailable to this Run".to_owned();
        };
        let caller = match self.issue_caller() {
            Ok(caller) => caller,
            Err(reason) => return format!("refused: {reason}"),
        };
        match tokio::task::spawn_blocking(move || desk.mask_reply(work(&desk, &caller))).await {
            Ok(answer) => answer,
            Err(_) => "the issue call failed".to_owned(),
        }
    }
}

#[tool_router(router = issue_router, vis = "pub(super)")]
impl CableTools {
    /// The issues the Mission is linked to.
    #[tool(
        description = "List the issues this Mission is linked to: TRACKER:ITEM, relation (source, related, child, parent, mirror), whether you may write to it, its title (untrusted text), the last status written and whether a question is open."
    )]
    async fn issues(&self) -> String {
        self.with_issues(|desk, caller| desk.issues(caller)).await
    }

    /// What a ref of the Operation's repository points at.
    #[tool(
        description = "Read what one ref of your Operation's repository points at, read-only: a branch, a tag or a pull or merge request head, by name (never a URL or a remote). Answers its object_id (a tag's is the commit it names) and observed_at, and with expect whether the object_id starts with it. A ref it cannot read or does not find is refused with the reason, never matches: false. The Station reads it with its own credentials and shows none."
    )]
    async fn repo_ref(&self, Parameters(args): Parameters<RefArgs>) -> String {
        self.with_issues(move |desk, caller| {
            desk.repo_ref(
                caller,
                RefCheck {
                    operation: args.operation.unwrap_or_default(),
                    name: args.reference,
                    expect: args.expect,
                },
            )
        })
        .await
    }

    /// One linked issue, with the replies stored for it.
    #[tool(
        description = "Read one linked issue: its title and the recent comments from people allowed to answer for it, each fenced as untrusted data written by others. Reading marks your Run exposed."
    )]
    async fn issue_read(&self, Parameters(args): Parameters<IssueArgs>) -> String {
        self.with_issues(move |desk, caller| desk.read(caller, &args.issue))
            .await
    }

    /// Comment on a linked issue.
    #[tool(
        description = "Comment on a linked issue you may write to (the source, an accepted related issue, a child you created). Returns queued, pending (publisher review or green ink first) or refused with the reason. No secrets."
    )]
    async fn issue_comment(&self, Parameters(args): Parameters<CommentArgs>) -> String {
        self.with_issues(move |desk, caller| {
            desk.comment(
                &caller.because(args.reason),
                &args.issue,
                &args.body,
                &args.retry_key,
            )
        })
        .await
    }

    /// Ask the people on an issue for what the Mission needs.
    #[tool(
        description = "Ask a question on a linked issue when you need more data; one per issue may be open. Once queued, end your turn: the Mission resumes with the author's or a maintainer's answer, or is told nobody answered."
    )]
    async fn issue_request_info(&self, Parameters(args): Parameters<AskArgs>) -> String {
        self.with_issues(move |desk, caller| {
            desk.request_info(
                &caller.because(args.reason),
                &args.issue,
                &args.question,
                &args.retry_key,
            )
        })
        .await
    }

    /// Change an issue's labels, state, assignees or workflow status.
    #[tool(
        description = "Change a linked issue: add or remove labels (only the instance's agent_labels), make a workflow transition, close or reopen it, or add assignees. Closing, reopening, assigning and an unlisted transition need green ink: the answer is pending until a person decides. Intake labels are never settable."
    )]
    async fn issue_update(&self, Parameters(args): Parameters<UpdateArgs>) -> String {
        self.with_issues(move |desk, caller| {
            let request = UpdateRequest {
                add_labels: args.add_labels,
                remove_labels: args.remove_labels,
                transition: args.transition,
                close: args.close,
                reopen: args.reopen,
                assignees: args.assignees,
            };
            desk.update(
                &caller.because(args.reason),
                &args.issue,
                &request,
                &args.retry_key,
            )
        })
        .await
    }

    /// Ask for a new issue.
    #[tool(
        description = "Ask for a new issue in one of the Operation's trackers. A person approves it unless the Operation says otherwise: the answer is proposed or queued, you carry on, and the new key arrives as a message. It never starts work by itself and counts against the Mission's and Operation's caps. No secrets."
    )]
    async fn issue_create(&self, Parameters(args): Parameters<CreateArgs>) -> String {
        self.with_issues(move |desk, caller| {
            desk.create(caller, &args.tracker, &args.issue.into(), &args.retry_key)
        })
        .await
    }

    /// Split a linked issue into smaller ones.
    #[tool(
        description = "Split a linked issue into actionable children in the same tracker, each attached to the parent where the tracker can and linked to this Mission. A person approves it unless the Operation says otherwise; the depth is capped."
    )]
    async fn issue_split(&self, Parameters(args): Parameters<SplitArgs>) -> String {
        self.with_issues(move |desk, caller| {
            let children: Vec<NewIssue> = args.children.into_iter().map(Into::into).collect();
            desk.split(caller, &args.parent, &children, &args.retry_key)
        })
        .await
    }

    /// Copy a linked issue to another tracker.
    #[tool(
        description = "Copy a linked issue to another of the Operation's trackers: title, body as quoted text, the labels the target has, the priority through its map. The answer lists what could not be carried over. The original gets a comment leading to the copy; both stay linked to this Mission and nothing is kept in sync."
    )]
    async fn issue_mirror(&self, Parameters(args): Parameters<MirrorArgs>) -> String {
        self.with_issues(move |desk, caller| {
            desk.mirror(caller, &args.from, &args.to_tracker, &args.retry_key)
        })
        .await
    }

    /// Propose linking another issue to the Mission.
    #[tool(
        description = "Propose linking another issue to this Mission as related or as its parent. A person accepts the link before you may write to it; until then it is only proposed."
    )]
    async fn issue_link(&self, Parameters(args): Parameters<LinkArgs>) -> String {
        self.with_issues(move |desk, caller| {
            desk.propose_link(caller, &args.issue, &args.relation, &args.reason)
        })
        .await
    }
}
