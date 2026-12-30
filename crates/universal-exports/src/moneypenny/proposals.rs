//! What an assistant outside AI6 proposed through `/v1/mcp`, kept for the person to confirm.
//!
//! A proposal is a Registry document (`assistant-proposal/<id>`), so any gateway on the Registry
//! lists it and confirms it. It records what the person was shown: the request, the card and a
//! digest of what the preview read. It is bound to the key or session token that made it and
//! goes with it: revoking the key, the session token ending or being withdrawn, the sign-in it
//! was made with ending, the person losing `assistant.external`, or its time running out takes it
//! away. A memory write is a Report proposal of its own kind; the same ends close it.
//!
//! Only the proposal's person confirms, signed in; a key or a session token never does. Confirm
//! carries the digest of the card the person was shown and reads the preview again as the person.
//! When either differs, nothing runs: the answer is `changed` with the current card, and a second
//! Confirm acts on that. `assistant.external.confirmed` is audited before the route runs.

use std::collections::BTreeMap;
use std::io;

use ai6::directorates::registry::backend::RegistryBackend;
use ai6::directorates::registry::factors::FactorChange;
use ai6::directorates::registry::reports::{ReportFiler, ReportFilter, ReportScope, ReportState};
use ai6::wire::OpaqueJson;
use ai6::wire::assistant_proposals::{
    AssistantProposal, AssistantProposalStatus, ProposalCancelled, ProposalConfirm,
    ProposalConfirmStatus, ProposalConfirmed, ProposalOrigin, ProposalOriginKind,
};
use axum::Json;
use axum::extract::{Path, State};
use axum::http::header::CACHE_CONTROL;
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use super::mcp::external::{ACTION, Credential, External, SESSIONS};
use super::stand::stand;
use super::tools::Outcome;
use super::{Assistant, actions, audit, digest, links, now, plan_proposal, show_proposal_to};
use crate::{ApiError, Gateway, authorize_resource_action, bearer};

/// The Registry family the documents are kept in.
pub(crate) const FAMILY: &str = "assistant-proposal";

/// The proposal tools whose route takes the person's own sign-in and refuses a key, whatever the
/// key is scoped to. A key may not propose them; a session token, which acts with the sign-in it
/// was made with, may.
pub(crate) const SIGN_IN_ONLY: &[&str] = &[
    "propose_key_revoke",
    "propose_agent_link_revoke",
    "propose_agent_link_accept",
    "propose_oo_preferences",
];

/// A proposal as the Registry keeps it.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Stored {
    /// The person whose act Confirm is.
    person: String,
    /// The key or session token that made it.
    origin: ProposalOrigin,
    /// When a session token stops being accepted: its proposals go with it, on any gateway.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    origin_expires_at: Option<f64>,
    /// The digest of the sign-in a session token was made with: its end ends the proposal, and
    /// any gateway can ask after it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    sign_in: Option<String>,
    /// The tool and its arguments, planned again at Confirm.
    tool: String,
    #[serde(default)]
    arguments: Option<coqui_acp_api::jsonrpc::Carried>,
    /// What the person was shown: the request, the summary (the label), who may and the page it
    /// opens.
    card: ai6::wire::assistant_events::ProposalCard,
    /// SHA-256 of what the card shows and the guard says must still hold.
    preview: String,
    /// SHA-256 of where the records the request acts on stood.
    reads: String,
    /// Whether Confirm reads those records again.
    rechecked: bool,
    created_at: f64,
    expires_at: f64,
    /// A newer version stored it with a field this one does not know: it is listed and can be
    /// turned down, and is not confirmed here.
    #[serde(skip)]
    newer: bool,
}

impl Stored {
    /// What Confirm carries back: the card and what it rests on.
    fn digest(&self) -> String {
        digest(&format!("{} {}", self.preview, self.reads))
    }

    fn view(&self, at: f64) -> AssistantProposal {
        let expired = self.expires_at <= at;
        let mut card = self.card.clone();
        card.status = if expired { "expired" } else { "pending" }.to_owned();
        AssistantProposal {
            id: self.card.id.clone(),
            origin: self.origin.clone(),
            card,
            // What an outside assistant read carries no marks, so all of it is exposed.
            exposed: true,
            status: if expired {
                AssistantProposalStatus::Expired
            } else {
                AssistantProposalStatus::Pending
            },
            digest: self.digest(),
            rechecked: self.rechecked,
            created_at: self.created_at,
            expires_at: self.expires_at,
        }
    }
}

/// The key or session token that made a proposal, as the audit names it.
fn reference(origin: &ProposalOrigin) -> String {
    match origin.kind {
        ProposalOriginKind::Key => format!("key={}", origin.id),
        ProposalOriginKind::Session => format!("session={}", origin.id),
    }
}

/// Runs `work` on the blocking pool against the Registry.
async fn on_registry<T: Send + 'static>(
    gateway: &Gateway,
    work: impl FnOnce(&dyn RegistryBackend) -> io::Result<T> + Send + 'static,
) -> Result<T, String> {
    let registry = gateway
        .registry
        .clone()
        .ok_or("this gateway keeps no Registry, so it keeps no proposal")?;
    tokio::task::spawn_blocking(move || work(registry.as_ref()))
        .await
        .map_err(|_| "the Registry could not be asked".to_owned())?
        .map_err(|error| format!("the Registry could not be asked: {error}"))
}

fn parse(text: &str) -> Option<Stored> {
    let (mut stored, newer) = ai6::directorates::registry::read_past::<Stored>(text)?;
    stored.newer = newer;
    Some(stored)
}

/// Records `action` for `person_id` on `config:assistant`. Not being able to is not a reason to
/// leave a withdrawal undone.
async fn note(gateway: &Gateway, person_id: &str, action: &str, target: &str) {
    if let Ok(person) = crate::person_by_id(gateway, person_id.to_owned()).await {
        let _ = audit(
            gateway,
            &person,
            action,
            String::new(),
            Some(links::RESOURCE.to_owned()),
            target,
        )
        .await;
    }
}

/// Every proposal of `person` as the Registry holds it, with no check of who made it.
async fn all_of(gateway: &Gateway, person: &str) -> Result<Vec<(String, Stored)>, String> {
    let person = person.to_owned();
    on_registry(gateway, move |registry| {
        Ok(registry
            .factor_documents(FAMILY)?
            .into_iter()
            .filter_map(|(key, text)| parse(&text).map(|stored| (key, stored)))
            .filter(|(_, stored)| stored.person == person)
            .collect())
    })
    .await
}

/// Removes the documents `which` picks, and answers them.
async fn remove_where(
    gateway: &Gateway,
    which: impl Fn(&Stored) -> bool + Send + 'static,
) -> Vec<Stored> {
    on_registry(gateway, move |registry| {
        let mut removed = Vec::new();
        for (key, text) in registry.factor_documents(FAMILY)? {
            let Some(stored) = parse(&text) else { continue };
            if which(&stored) {
                registry.factor_update(FAMILY, &key, &mut |_| Ok(FactorChange::Remove))?;
                removed.push(stored);
            }
        }
        Ok(removed)
    })
    .await
    .unwrap_or_default()
}

/// Closes the open Report proposals an outside assistant made for `person`: those of `origin`,
/// or all of them. Answers the person and the origin of each.
async fn close_reports(
    gateway: &Gateway,
    person: Option<String>,
    origin: Option<String>,
) -> Vec<(String, String)> {
    on_registry(gateway, move |registry| {
        let mut filter = ReportFilter::all().in_state(ReportState::Open);
        if let Some(origin) = &origin {
            filter = filter.from_source(format!("outside:{origin}"));
        }
        if let Some(person) = &person {
            filter = filter.in_scope(ReportScope::Person(person.clone()));
        }
        let mut closed = Vec::new();
        for report in registry.reports(&filter)? {
            let ReportFiler::Outside {
                person: filer,
                origin: from,
            } = &report.filer
            else {
                continue;
            };
            if person.as_ref().is_some_and(|person| person != filer)
                || origin.as_ref().is_some_and(|origin| origin != from)
            {
                continue;
            }
            registry.change_report(&report.id, &mut |report| {
                report.state = ReportState::Closed;
                Ok(())
            })?;
            closed.push((filer.clone(), from.clone()));
        }
        Ok(closed)
    })
    .await
    .unwrap_or_default()
}

/// Audits what a withdrawal took, once for each person and origin.
async fn note_withdrawn(
    gateway: &Gateway,
    kind: Option<ProposalOriginKind>,
    removed: &[Stored],
    closed: &[(String, String)],
) {
    let mut counts: BTreeMap<(String, String), (usize, usize)> = BTreeMap::new();
    for stored in removed {
        counts
            .entry((stored.person.clone(), reference(&stored.origin)))
            .or_default()
            .0 += 1;
    }
    for (person, origin) in closed {
        let kind = kind
            .or_else(|| {
                removed
                    .iter()
                    .find(|stored| stored.origin.id == *origin)
                    .map(|stored| stored.origin.kind)
            })
            .map_or("origin", |kind| match kind {
                ProposalOriginKind::Key => "key",
                ProposalOriginKind::Session => "session",
            });
        counts
            .entry((person.clone(), format!("{kind}={origin}")))
            .or_default()
            .1 += 1;
    }
    for ((person, origin), (proposals, reports)) in counts {
        note(
            gateway,
            &person,
            "assistant.external.withdrawn",
            &format!("{origin} proposals={proposals} reports={reports}"),
        )
        .await;
    }
}

/// Withdraws what the key or session tokens `ids` proposed: the documents and the open Report
/// proposals. Audited `assistant.external.withdrawn`.
async fn withdraw_origins(gateway: &Gateway, kind: ProposalOriginKind, ids: Vec<String>) -> usize {
    let wanted = ids.clone();
    let removed = remove_where(gateway, move |stored| {
        stored.origin.kind == kind && wanted.contains(&stored.origin.id)
    })
    .await;
    let mut closed = Vec::new();
    for id in ids {
        closed.extend(close_reports(gateway, None, Some(id)).await);
    }
    note_withdrawn(gateway, Some(kind), &removed, &closed).await;
    removed.len() + closed.len()
}

/// Removes the proposals of the key or session token `id`; how many went.
pub(crate) async fn withdraw(gateway: &Gateway, kind: ProposalOriginKind, id: &str) -> usize {
    withdraw_origins(gateway, kind, vec![id.to_owned()]).await
}

/// Whether the key or session token a proposal was made through still stands. A Registry that
/// cannot say is a no.
async fn origin_stands(gateway: &Gateway, assistant: &Assistant, stored: &Stored) -> bool {
    match stored.origin.kind {
        ProposalOriginKind::Key => {
            let (id, person, at) = (stored.origin.id.clone(), stored.person.clone(), now());
            on_registry(gateway, move |registry| {
                Ok(registry
                    .api_key(&id)?
                    .is_some_and(|key| key.owner == person && key.admits_at(at)))
            })
            .await
            .unwrap_or(false)
        }
        ProposalOriginKind::Session => {
            if stored.origin_expires_at.is_none_or(|end| end <= now()) {
                return false;
            }
            // The sign-in the token was made with, asked after in the Registry, which every
            // gateway shares.
            let (digest, person, key) = (
                stored.sign_in.clone(),
                stored.person.clone(),
                stored.origin.id.clone(),
            );
            let signed_in = on_registry(gateway, move |registry| {
                // The token itself, which a revoke at any gateway removes, and then its sign-in.
                if registry.factor_get(SESSIONS, &key)?.is_none() {
                    return Ok(false);
                }
                let Some(digest) = digest else {
                    return Ok(false);
                };
                Ok(registry
                    .find_access_token(&digest)?
                    .is_some_and(|token| token.person_id() == person))
            })
            .await
            .unwrap_or(false);
            if !signed_in {
                assistant
                    .end_session_by_id(gateway, &stored.origin.id)
                    .await;
            }
            signed_in
        }
    }
}

/// The proposals of `person` that still stand: those whose key or session token ended, or whose
/// person no longer holds `assistant.external`, are removed. Expired ones stay.
async fn standing(
    gateway: &Gateway,
    assistant: &Assistant,
    person: &ai6::Person,
) -> Result<Vec<(String, Stored)>, String> {
    let holds =
        authorize_resource_action(gateway, person.clone(), links::RESOURCE.to_owned(), ACTION)
            .await
            .is_ok();
    if !holds {
        let id = person.id.clone();
        let removed = remove_where(gateway, move |stored| stored.person == id).await;
        let closed = close_reports(gateway, Some(person.id.clone()), None).await;
        note_withdrawn(gateway, None, &removed, &closed).await;
        return Ok(Vec::new());
    }
    let mut kept = Vec::new();
    let mut gone = Vec::new();
    for (key, stored) in all_of(gateway, &person.id).await? {
        if origin_stands(gateway, assistant, &stored).await {
            kept.push((key, stored));
        } else {
            gone.push(stored);
        }
    }
    if !gone.is_empty() {
        let keys: Vec<String> = gone.iter().map(|stored| stored.card.id.clone()).collect();
        let removed = remove_where(gateway, move |stored| keys.contains(&stored.card.id)).await;
        let mut closed = Vec::new();
        for stored in &removed {
            closed.extend(close_reports(gateway, None, Some(stored.origin.id.clone())).await);
        }
        note_withdrawn(gateway, None, &removed, &closed).await;
    }
    Ok(kept)
}

/// Removes the expired proposals among `held` and audits each as `assistant.external.expired`.
async fn sweep_expired(gateway: &Gateway, held: &[(String, Stored)]) {
    let at = now();
    for (key, stored) in held.iter().filter(|(_, stored)| stored.expires_at <= at) {
        let key = key.clone();
        let _ = on_registry(gateway, move |registry| {
            registry.factor_update(FAMILY, &key, &mut |_| Ok(FactorChange::Remove))
        })
        .await;
        note(
            gateway,
            &stored.person,
            "assistant.external.expired",
            &format!("{} {}", reference(&stored.origin), stored.card.id),
        )
        .await;
    }
}

/// The proposals waiting for `person`, oldest first, for the list and for attention. With
/// `sweep`, the expired ones are shown this once and removed.
pub(crate) async fn waiting_for(
    gateway: &Gateway,
    assistant: &Assistant,
    person: &ai6::Person,
    sweep: bool,
) -> Result<Vec<AssistantProposal>, String> {
    let at = now();
    let mut held = standing(gateway, assistant, person).await?;
    held.sort_by(|a, b| a.1.created_at.total_cmp(&b.1.created_at));
    let views = held.iter().map(|(_, stored)| stored.view(at)).collect();
    if sweep {
        sweep_expired(gateway, &held).await;
    }
    Ok(views)
}

/// How many proposals wait for `person`, counting the memory changes an outside assistant left
/// as Report proposals: what one person holds against `[assistant.external] proposals`.
pub(crate) async fn waiting_count(
    gateway: &Gateway,
    assistant: &Assistant,
    person: &ai6::Person,
) -> Result<usize, String> {
    let at = now();
    let documents = standing(gateway, assistant, person)
        .await?
        .iter()
        .filter(|(_, stored)| stored.expires_at > at)
        .count();
    let id = person.id.clone();
    let reports = on_registry(gateway, move |registry| {
        let filter = ReportFilter::all()
            .in_state(ReportState::Open)
            .in_scope(ReportScope::Person(id.clone()));
        Ok(registry
            .reports(&filter)?
            .iter()
            .filter(|report| {
                matches!(&report.filer, ReportFiler::Outside { person, .. } if *person == id)
            })
            .count())
    })
    .await?;
    Ok(documents + reports)
}

/// SHA-256 of what a card shows: the request, the summary, what it needs and the guard's digest.
fn shown_digest(draft: &actions::Draft, guard: Option<&actions::Guard>) -> String {
    let body = draft
        .call
        .body
        .as_ref()
        .map_or_else(|| "null".to_owned(), OpaqueJson::canonical);
    let guard = match guard {
        Some(actions::Guard::GreenInk { digest, .. }) => digest.as_str(),
        None => "",
    };
    digest(&format!(
        "{} {} {body} {} {} {} {guard}",
        draft.call.method,
        draft.call.path,
        draft.summary,
        draft.action,
        draft.scope.resource()
    ))
}

/// The card a draft shows, as a proposal in `status`.
fn card_of(
    id: &str,
    tool: &'static str,
    draft: actions::Draft,
    guard: Option<actions::Guard>,
    status: &'static str,
) -> actions::Proposal {
    actions::Proposal {
        id: id.to_owned(),
        tool,
        draft,
        status,
        created_at: now(),
        run: String::new(),
        result: None,
        receipt: None,
        work: None,
        cable: None,
        own_cable: None,
        evidence: actions::Evidence::default(),
        guard,
    }
}

fn proposals_full(limit: ai6::Limit) -> String {
    format!(
        "{limit} proposals from assistants outside AI6 already wait for the person, so nothing \
         was proposed. Ask them to confirm or cancel some in Outer Office."
    )
}

impl Assistant {
    /// Whether one more proposal of an outside assistant fits for `person`.
    ///
    /// # Errors
    ///
    /// What to tell the assistant: the limit, or why the Registry could not say.
    pub(crate) async fn room_for_one_more(
        &self,
        gateway: &Gateway,
        person: &ai6::Person,
    ) -> Result<(), String> {
        let limit = self.config().external.proposals;
        let waiting = waiting_count(gateway, self, person).await?;
        if limit.allows(waiting + 1) {
            Ok(())
        } else {
            Err(proposals_full(limit))
        }
    }

    /// Runs the write tool `tool` for an assistant outside AI6: checks the input and that the
    /// person, narrowed to the credential's scopes, may do it, and keeps a proposal for the
    /// person to confirm. Nothing else happens.
    pub(crate) async fn propose_external(
        &self,
        gateway: &Gateway,
        external: &External,
        tool: &'static actions::WriteTool,
        call: &coqui_acp_api::mcp::ToolCall,
    ) -> Outcome {
        let refused = |why: String| Outcome::error(format!("Nothing was proposed: {why}"));
        if gateway.registry.is_none() {
            return refused("this gateway keeps no Registry to keep it in".to_owned());
        }
        if matches!(external.credential, Credential::Key(_)) && SIGN_IN_ONLY.contains(&tool.name) {
            return refused(
                "the route this reaches takes the person's own sign-in and refuses a key, so a \
                 key may not propose it; a session token may"
                    .to_owned(),
            );
        }
        let id = format!("proposal-{}", Uuid::new_v4().simple());
        let (preview, mut draft) = match plan_proposal(gateway, tool, call, &id).await {
            Ok(planned) => planned,
            Err(outcome) => return outcome,
        };
        let guard = match show_proposal_to(
            gateway,
            external.person.clone(),
            &external.bearer,
            &preview,
            &mut draft,
        )
        .await
        {
            Ok(guard) => guard,
            Err(outcome) => return outcome,
        };
        // A card is one line the person reads: a line break could pass one request for another.
        if draft.summary.chars().any(char::is_control) {
            return refused(
                "the summary holds a line break or another control character; write the text \
                 without one"
                    .to_owned(),
            );
        }
        let (reads, rechecked) = match stand(gateway, &external.bearer, &draft).await {
            Ok(stood) => stood,
            Err(why) => return refused(why),
        };
        let arguments = call.arguments.clone();
        let shown = shown_digest(&draft, guard.as_ref());
        let summary = draft.summary.clone();
        let body = draft
            .call
            .body
            .as_ref()
            .map_or_else(|| "null".to_owned(), OpaqueJson::canonical);
        let card = card_of(&id, tool.name, draft, guard, "pending").shown();
        let limits = self.config().external.clone();
        let at = now();
        let (kind, origin_id) = match &external.credential {
            Credential::Key(id) => (ProposalOriginKind::Key, id.clone()),
            Credential::Session(id) => (ProposalOriginKind::Session, id.clone()),
        };
        let origin = ProposalOrigin {
            kind,
            id: origin_id.clone(),
        };
        let stored = Stored {
            person: external.person.id.clone(),
            origin: origin.clone(),
            origin_expires_at: external.expires_at,
            sign_in: external.sign_in.clone(),
            tool: tool.name.to_owned(),
            arguments,
            card,
            preview: shown,
            reads,
            rechecked,
            created_at: at,
            expires_at: at + limits.proposal_ttl.0.as_secs_f64(),
            newer: false,
        };
        let Ok(text) = serde_json::to_string(&stored) else {
            return refused("it could not be kept".to_owned());
        };
        // Room is made by the proposals that ended; one that expired and was not decided leaves
        // with the next proposal.
        let held = match standing(gateway, self, &external.person).await {
            Ok(held) => held,
            Err(why) => return refused(why),
        };
        let (_, spent): (Vec<_>, Vec<_>) = held
            .into_iter()
            .partition(|(_, stored)| stored.expires_at > at);
        sweep_expired(gateway, &spent).await;
        if let Err(full) = self.room_for_one_more(gateway, &external.person).await {
            return Outcome::error(full);
        }
        // The proposal is audited before it is kept: one that cannot be audited is not made.
        let target = format!(
            "{} {id} {} body=sha256:{}",
            reference(&origin),
            tool.name,
            digest(&body)
        );
        if let Err(why) = audit(
            gateway,
            &external.person,
            "assistant.external.proposed",
            String::new(),
            Some(links::RESOURCE.to_owned()),
            &target,
        )
        .await
        {
            return refused(format!("it could not be audited: {why}"));
        }
        // Marked before it is written, so an end in between withdraws it.
        if kind == ProposalOriginKind::Session {
            self.note_session_proposed(gateway, &origin_id).await;
        }
        let key = id.clone();
        if let Err(why) = on_registry(gateway, move |registry| {
            registry.factor_update(FAMILY, &key, &mut |_| Ok(FactorChange::Put(text.clone())))
        })
        .await
        {
            return refused(why);
        }
        // Two gateways may each have counted room for the last place: the later one takes its
        // own back.
        let counted = waiting_count(gateway, self, &external.person)
            .await
            .unwrap_or(usize::MAX);
        if !limits.proposals.allows(counted) {
            let key = id.clone();
            let _ = on_registry(gateway, move |registry| {
                registry.factor_update(FAMILY, &key, &mut |_| Ok(FactorChange::Remove))
            })
            .await;
            return Outcome::error(proposals_full(limits.proposals));
        }
        Outcome {
            text: format!(
                "Proposed as {id}: {summary}. Nothing has changed. The person confirms or \
                 cancels it in Outer Office; it waits {} seconds.",
                limits.proposal_ttl.0.as_secs()
            ),
            is_error: false,
        }
    }
}

/// The person signed in with a sign-in token; a key or a session token is refused with 403, and a
/// conversation's or a page's token, which is no sign-in, with 401.
async fn signed_in(
    gateway: &Gateway,
    assistant: &Assistant,
    headers: &HeaderMap,
) -> Result<ai6::Person, ApiError> {
    let token = bearer(headers)?;
    if assistant.is_session_token(gateway, token).await {
        return Err(ApiError::forbidden());
    }
    links::signed_in(gateway, headers).await
}

/// `GET /v1/user/assistant/proposals`: what waits for the signed-in person, oldest first.
pub(crate) async fn list(
    State(gateway): State<Gateway>,
    headers: HeaderMap,
) -> Result<Json<Vec<AssistantProposal>>, ApiError> {
    let assistant = gateway.assistant().ok_or_else(ApiError::not_found)?;
    let person = signed_in(&gateway, &assistant, &headers).await?;
    waiting_for(&gateway, &assistant, &person, true)
        .await
        .map(Json)
        .map_err(|_| ApiError::unavailable())
}

/// `DELETE /v1/user/assistant/proposals/{id}`: the person turns it down. Another person's is
/// not found. Audited `assistant.external.cancelled`.
pub(crate) async fn cancel(
    State(gateway): State<Gateway>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> Result<Json<ProposalCancelled>, ApiError> {
    let assistant = gateway.assistant().ok_or_else(ApiError::not_found)?;
    let person = signed_in(&gateway, &assistant, &headers).await?;
    let (key, owner) = (id.clone(), person.id.clone());
    let removed = on_registry(&gateway, move |registry| {
        let mut removed = None;
        registry.factor_update(FAMILY, &key, &mut |held| match held
            .and_then(parse)
            .filter(|stored| stored.person == owner)
        {
            Some(stored) => {
                removed = Some(stored);
                Ok(FactorChange::Remove)
            }
            None => Ok(FactorChange::Keep),
        })?;
        Ok(removed)
    })
    .await
    .map_err(|_| ApiError::unavailable())?;
    let Some(stored) = removed else {
        return Err(ApiError::not_found());
    };
    let _ = audit(
        &gateway,
        &person,
        "assistant.external.cancelled",
        String::new(),
        Some(links::RESOURCE.to_owned()),
        &format!("{} {id} {}", reference(&stored.origin), stored.tool),
    )
    .await;
    Ok(Json(ProposalCancelled { id }))
}

/// The answer of a Confirm: never cached, for it may carry a password shown once.
fn answer(confirmed: ProposalConfirmed) -> Response {
    ([(CACHE_CONTROL, "no-store")], Json(confirmed)).into_response()
}

/// How a Confirm that ran nothing answers: the proposal as it stands, and why.
fn unchanged(stored: &Stored, why: String) -> Response {
    answer(ProposalConfirmed {
        status: ProposalConfirmStatus::Failed,
        proposal: stored.view(now()),
        result: Some(why),
        secret: None,
    })
}

/// `stored` with the card that it comes to now.
fn changed(stored: &Stored, why: &str) -> Response {
    answer(ProposalConfirmed {
        status: ProposalConfirmStatus::Changed,
        proposal: stored.view(now()),
        result: Some(why.to_owned()),
        secret: None,
    })
}

/// What a take of the document found.
enum Take {
    Done,
    Moved,
    OriginGone,
}

/// The person as the key `key` narrows them: what the proposal was allowed when it was made.
async fn narrowed_to_key(
    gateway: &Gateway,
    person: &ai6::Person,
    key: &str,
) -> Option<ai6::Person> {
    let id = key.to_owned();
    let record = on_registry(gateway, move |registry| registry.api_key(&id))
        .await
        .ok()??;
    if !record.admits_at(now()) {
        return None;
    }
    let scopes: Vec<ai6::KeyScope> = record
        .scopes
        .iter()
        .filter_map(|text| text.parse().ok())
        .collect();
    let mut narrowed = person.clone();
    ai6::narrow_to_key(&mut narrowed, &record.id, &scopes);
    Some(narrowed)
}

/// `POST /v1/user/assistant/proposals/{id}/confirm`: the signed-in person confirms what an
/// assistant proposed, naming the digest of the card they were shown.
///
/// The preview is read again as the person. If it, or the card, is not what the person was
/// shown, nothing runs: the answer is `changed` with the current card, which the next Confirm
/// acts on. Otherwise the confirmation is audited, and only then does the request run, once.
pub(crate) async fn confirm(
    State(gateway): State<Gateway>,
    headers: HeaderMap,
    Path(id): Path<String>,
    Json(shown_to_the_person): Json<ProposalConfirm>,
) -> Result<Response, ApiError> {
    let assistant = gateway.assistant().ok_or_else(ApiError::not_found)?;
    let person = signed_in(&gateway, &assistant, &headers).await?;
    let token = bearer(&headers)?;
    let (stored, key) = {
        let held = standing(&gateway, &assistant, &person)
            .await
            .map_err(|_| ApiError::unavailable())?;
        let found = held
            .into_iter()
            .find(|(key, _)| *key == id)
            .ok_or_else(ApiError::not_found)?;
        (found.1, found.0)
    };
    if stored.expires_at <= now() {
        return Err(ApiError::refused(
            StatusCode::CONFLICT,
            "the proposal has expired; ask the assistant to propose it again".to_owned(),
        ));
    }
    if stored.newer {
        return Err(ApiError::refused(
            StatusCode::CONFLICT,
            "a newer version of the gateway keeps this proposal; confirm it there, or turn it down"
                .to_owned(),
        ));
    }
    // The person confirms the card they were shown: another tab, or a Confirm that answered
    // `changed`, may have put another in its place.
    if shown_to_the_person.digest != stored.digest() {
        return Ok(changed(
            &stored,
            "The card is not the one you were shown. Nothing was run; read this one, then \
             confirm again.",
        ));
    }
    let Some(tool) = actions::write_tools()
        .iter()
        .find(|tool| tool.name == stored.tool)
    else {
        return Err(ApiError::not_found());
    };
    let call =
        super::mcp::call_with(tool.name, &stored.arguments).map_err(|_| ApiError::internal())?;

    // What confirming does is read again, as the person, and compared with what they were shown.
    let (preview, mut draft) = match plan_proposal(&gateway, tool, &call, &id).await {
        Ok(planned) => planned,
        Err(outcome) => return Ok(unchanged(&stored, outcome.text)),
    };
    let guard = match show_proposal_to(&gateway, person.clone(), token, &preview, &mut draft).await
    {
        Ok(guard) => guard,
        Err(outcome) => return Ok(unchanged(&stored, outcome.text)),
    };
    // A record that cannot be read now has moved on from the one that was shown.
    let (reads, _) = stand(&gateway, token, &draft)
        .await
        .unwrap_or_else(|why| (digest(&format!("unreadable: {why}")), true));
    // What the key was allowed to propose is judged again against what it now comes to.
    if stored.origin.kind == ProposalOriginKind::Key {
        let Some(narrowed) = narrowed_to_key(&gateway, &person, &stored.origin.id).await else {
            return Err(ApiError::not_found());
        };
        if draft.action != actions::ROUTE_DECIDES
            && authorize_resource_action(&gateway, narrowed, draft.scope.resource(), draft.action)
                .await
                .is_err()
        {
            return Ok(unchanged(
                &stored,
                "The key that proposed this is not scoped for what it comes to now. Nothing was \
                 run."
                    .to_owned(),
            ));
        }
    }
    let shown = shown_digest(&draft, guard.as_ref());
    let proposal = card_of(&id, tool.name, draft, guard, "pending");
    if shown != stored.preview || reads != stored.reads {
        let renewed = Stored {
            card: proposal.shown(),
            preview: shown,
            reads,
            ..stored.clone()
        };
        let text = serde_json::to_string(&renewed).map_err(|_| ApiError::internal())?;
        let (before, key) = (stored.preview.clone(), key.clone());
        let before_reads = stored.reads.clone();
        let kept = on_registry(&gateway, move |registry| {
            let mut kept = false;
            registry.factor_update(FAMILY, &key, &mut |held| {
                if held
                    .and_then(parse)
                    .is_some_and(|now| now.preview == before && now.reads == before_reads)
                {
                    kept = true;
                    Ok(FactorChange::Put(text.clone()))
                } else {
                    Ok(FactorChange::Keep)
                }
            })?;
            Ok(kept)
        })
        .await
        .map_err(|_| ApiError::unavailable())?;
        if !kept {
            return Err(ApiError::not_found());
        }
        return Ok(changed(
            &renewed,
            "What confirming does is not what the card showed any more. Nothing was run; read \
             the new card, then confirm again.",
        ));
    }

    // Taken by one Confirm only: the document goes, so a second one, on any gateway, finds none.
    // The key is asked after again in the same step: a key revoked meanwhile leaves nothing to
    // confirm.
    let taken = {
        let (key, preview) = (key.clone(), stored.preview.clone());
        let origin = stored.origin.clone();
        let owner = stored.person.clone();
        let at = now();
        on_registry(&gateway, move |registry| {
            if origin.kind == ProposalOriginKind::Key {
                let stands = registry
                    .api_key(&origin.id)?
                    .is_some_and(|record| record.owner == owner && record.admits_at(at));
                if !stands {
                    registry.factor_update(FAMILY, &key, &mut |_| Ok(FactorChange::Remove))?;
                    return Ok(Take::OriginGone);
                }
            }
            let mut taken = false;
            registry.factor_update(FAMILY, &key, &mut |held| {
                if held
                    .and_then(parse)
                    .is_some_and(|now| now.preview == preview)
                {
                    taken = true;
                    Ok(FactorChange::Remove)
                } else {
                    Ok(FactorChange::Keep)
                }
            })?;
            Ok(if taken { Take::Done } else { Take::Moved })
        })
        .await
        .map_err(|_| ApiError::unavailable())?
    };
    match taken {
        Take::Done => {}
        Take::Moved | Take::OriginGone => return Err(ApiError::not_found()),
    }
    let (operation, resource) = match &proposal.draft.scope {
        actions::Scope::Operation(operation) => (operation.clone(), None),
        actions::Scope::Resource(resource) => (String::new(), Some(resource.clone())),
    };
    let body = proposal
        .draft
        .call
        .body
        .as_ref()
        .map_or_else(|| "null".to_owned(), OpaqueJson::canonical);
    let target = format!(
        "{} {id} {} body=sha256:{} preview=sha256:{} reads=sha256:{} {}",
        reference(&stored.origin),
        stored.tool,
        digest(&body),
        stored.preview,
        stored.reads,
        proposal.draft.call.path,
    );
    // Recorded before it runs: a confirmation that cannot be audited is not carried out, and the
    // proposal goes back to wait.
    if let Err(why) = audit(
        &gateway,
        &person,
        "assistant.external.confirmed",
        operation,
        resource,
        &target,
    )
    .await
    {
        if let Ok(text) = serde_json::to_string(&stored) {
            let key = key.clone();
            let _ = on_registry(&gateway, move |registry| {
                registry.factor_update(FAMILY, &key, &mut |_| Ok(FactorChange::Put(text.clone())))
            })
            .await;
        }
        return Ok(unchanged(&stored, format!("Nothing was run: {why}")));
    }
    // A Mission it queues says so in its provenance, with the key or session that proposed it.
    let through = (stored.tool == "propose_mission")
        .then(|| crate::queued::QueuedThrough::assistant(&stored.origin.id, &id));
    let outcome = assistant
        .run_confirmed(&gateway, token, &proposal, through)
        .await;
    let (status, shown_status, result, secret, receipt) = match outcome {
        Ok(executed) if executed.held => (
            ProposalConfirmStatus::Held,
            AssistantProposalStatus::Held,
            executed.text,
            executed.secret,
            executed.receipt,
        ),
        Ok(executed) => (
            ProposalConfirmStatus::Done,
            AssistantProposalStatus::Done,
            executed.text,
            executed.secret,
            executed.receipt,
        ),
        Err(text) => (
            ProposalConfirmStatus::Failed,
            AssistantProposalStatus::Failed,
            text,
            None,
            None,
        ),
    };
    let mut settled = proposal;
    settled.status = match shown_status {
        AssistantProposalStatus::Done => "done",
        AssistantProposalStatus::Held => "held",
        _ => "failed",
    };
    settled.result = Some(result.clone());
    settled.receipt = receipt;
    let mut view = stored.view(now());
    view.card = settled.shown();
    view.status = shown_status;
    Ok(answer(ProposalConfirmed {
        status,
        proposal: view,
        result: Some(result),
        secret,
    }))
}
