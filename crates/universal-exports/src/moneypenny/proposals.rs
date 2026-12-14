//! What an assistant outside AI6 proposed through `/v1/mcp`, kept for the person to confirm.
//!
//! A proposal is a Registry document (`assistant-proposal/<id>`), so any gateway on the Registry
//! lists it and confirms it. It records what the person was shown: the request, the card and a
//! digest of what the preview read. It is bound to the key or session token that made it and
//! goes with it: revoking the key, the session token ending or being withdrawn, or its time
//! running out takes it away.
//!
//! Only the proposal's person confirms, signed in; a key or a session token never does. Confirm
//! reads the preview again as the person. When it is not what the card showed, nothing runs: the
//! answer is `changed` with the new card, and a second Confirm acts on that. `assistant.external.confirmed`
//! is audited before the route runs.

use std::io;

use ai6::directorates::registry::backend::RegistryBackend;
use ai6::directorates::registry::factors::FactorChange;
use ai6::wire::OpaqueJson;
use ai6::wire::assistant_proposals::{
    AssistantProposal, AssistantProposalStatus, ProposalCancelled, ProposalConfirmStatus,
    ProposalConfirmed, ProposalOrigin, ProposalOriginKind,
};
use axum::Json;
use axum::extract::{Path, State};
use axum::http::{HeaderMap, Method, StatusCode};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use super::mcp::external::{Credential, External};
use super::tools::{self, Call, Outcome, read};
use super::{Assistant, actions, audit, digest, links, now, plan_proposal, show_proposal_to};
use crate::{ApiError, Gateway, bearer};

/// The Registry family the documents are kept in.
pub(crate) const FAMILY: &str = "assistant-proposal";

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
    /// The tool and its arguments, planned again at Confirm.
    tool: String,
    arguments: OpaqueJson,
    /// What the person was shown: the request, the summary (the label), who may and the page it
    /// opens.
    card: ai6::wire::assistant_events::ProposalCard,
    /// SHA-256 of what the card shows and the guard says must still hold.
    preview: String,
    /// SHA-256 of what the preview read of the Mission the request acts on.
    reads: String,
    created_at: f64,
    expires_at: f64,
}

impl Stored {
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
    serde_json::from_str(text).ok()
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

/// Removes the proposals of the key or session token `origin`; how many went.
pub(crate) async fn withdraw(gateway: &Gateway, kind: ProposalOriginKind, id: &str) -> usize {
    let id = id.to_owned();
    on_registry(gateway, move |registry| {
        registry.factor_retain(FAMILY, &mut |_, text| {
            !parse(text).is_some_and(|stored| stored.origin.kind == kind && stored.origin.id == id)
        })
    })
    .await
    .unwrap_or(0)
}

/// Withdraws the proposals of the session tokens that ended since the last call.
pub(crate) async fn withdraw_ended(gateway: &Gateway, assistant: &Assistant) {
    let ended = assistant.take_ended_sessions();
    if ended.is_empty() {
        return;
    }
    let _ = on_registry(gateway, move |registry| {
        registry.factor_retain(FAMILY, &mut |_, text| {
            !parse(text).is_some_and(|stored| {
                stored.origin.kind == ProposalOriginKind::Session
                    && ended.contains(&stored.origin.id)
            })
        })
    })
    .await;
}

/// Whether the key or session token a proposal was made through still stands.
async fn origin_stands(gateway: &Gateway, assistant: &Assistant, stored: &Stored) -> bool {
    match stored.origin.kind {
        ProposalOriginKind::Key => {
            let (id, person, at) = (stored.origin.id.clone(), stored.person.clone(), now());
            on_registry(gateway, move |registry| {
                Ok(registry
                    .api_key(&id)?
                    .is_some_and(|key| key.owner == person && !key.expired_at(at)))
            })
            .await
            .unwrap_or(true)
        }
        ProposalOriginKind::Session => {
            if stored.origin_expires_at.is_some_and(|end| end <= now()) {
                return false;
            }
            // Only the gateway that made the token can tell that its sign-in ended.
            let Some(session) = assistant.session_by_id(&stored.origin.id) else {
                return true;
            };
            let signed_in = session.expires_at > now()
                && crate::resolve_sign_in_token(gateway, &session.bearer)
                    .await
                    .is_ok_and(|person| person.id == session.person_id);
            if !signed_in {
                assistant.end_session_by_id(&session.id);
            }
            signed_in
        }
    }
}

/// The proposals of `person` that still stand: those whose key or session token ended are
/// removed, and expired ones stay, shown as expired, until the next proposal makes room.
async fn standing(
    gateway: &Gateway,
    assistant: &Assistant,
    person: &str,
) -> Result<Vec<(String, Stored)>, String> {
    withdraw_ended(gateway, assistant).await;
    let mut kept = Vec::new();
    let mut gone = Vec::new();
    for (key, stored) in all_of(gateway, person).await? {
        if origin_stands(gateway, assistant, &stored).await {
            kept.push((key, stored));
        } else {
            gone.push(key);
        }
    }
    if !gone.is_empty() {
        on_registry(gateway, move |registry| {
            registry.factor_retain(FAMILY, &mut |key, _| !gone.iter().any(|gone| gone == key))
        })
        .await?;
    }
    Ok(kept)
}

/// The proposals waiting for `person`, oldest first, for the list and for attention.
pub(crate) async fn waiting_for(
    gateway: &Gateway,
    assistant: &Assistant,
    person: &str,
) -> Result<Vec<AssistantProposal>, String> {
    let at = now();
    let mut held: Vec<Stored> = standing(gateway, assistant, person)
        .await?
        .into_iter()
        .map(|(_, stored)| stored)
        .collect();
    held.sort_by(|a, b| a.created_at.total_cmp(&b.created_at));
    Ok(held.iter().map(|stored| stored.view(at)).collect())
}

/// What the request names as the Mission it acts on: the Operation and the Mission.
fn mission_of(path: &str) -> Option<(String, String)> {
    let rest = path.strip_prefix("/v1/user/operations/")?;
    let mut parts = rest.split('?').next()?.split('/');
    let operation = parts.next()?;
    if parts.next()? != "missions" {
        return None;
    }
    let mission = parts
        .next()
        .filter(|mission| !matches!(*mission, "" | "delete" | "purge"))?;
    Some((operation.to_owned(), mission.to_owned()))
}

/// Where a Mission stands, as its route reports it: what a request acting on it rests on.
#[derive(Serialize, Deserialize)]
struct Stand {
    revision: Option<u64>,
    #[serde(default)]
    pending: Option<OpaqueJson>,
    #[serde(default)]
    runs: Vec<RunStand>,
}

#[derive(Serialize, Deserialize)]
struct RunStand {
    run_id: String,
    state: Option<String>,
    sequence: u64,
}

/// SHA-256 of where the Mission `draft` acts on stands now, read as the person who holds `bearer`;
/// empty for a request that acts on no one Mission.
async fn read_stand(
    gateway: &Gateway,
    bearer: &str,
    draft: &actions::Draft,
) -> Result<String, String> {
    let Some((operation, mission)) = mission_of(&draft.call.path) else {
        return Ok(String::new());
    };
    let call = Call {
        method: Method::GET,
        path: format!("/v1/operations/{operation}/missions/{mission}"),
        body: None,
    };
    let chars = super::gateway_limits(gateway).result_chars;
    let value = match tools::route(gateway, bearer, &call).await {
        Ok((status, value)) if status.is_success() => value,
        Ok((status, value)) => return Err(tools::refusal(status, &value, chars)),
        Err(error) => return Err(format!("The request to AI6 failed: {error}")),
    };
    let stand: Stand = read(&value).ok_or("AI6 returned an unreadable Mission")?;
    Ok(digest(&serde_json::to_string(&stand).unwrap_or_default()))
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
        let reads = match read_stand(gateway, &external.bearer, &draft).await {
            Ok(reads) => reads,
            Err(why) => return refused(why),
        };
        let Ok(arguments) = OpaqueJson::capture(&call.arguments) else {
            return refused("the arguments could not be kept".to_owned());
        };
        let shown = shown_digest(&draft, guard.as_ref());
        let summary = draft.summary.clone();
        let card = card_of(&id, tool.name, draft, guard, "pending").shown();
        let limits = self.config().external.clone();
        let at = now();
        let (kind, origin_id) = match &external.credential {
            Credential::Key(id) => (ProposalOriginKind::Key, id.clone()),
            Credential::Session(id) => (ProposalOriginKind::Session, id.clone()),
        };
        let origin_expires_at = match &external.credential {
            Credential::Session(id) => self.session_by_id(id).map(|session| session.expires_at),
            Credential::Key(_) => None,
        };
        let stored = Stored {
            person: external.person.id.clone(),
            origin: ProposalOrigin {
                kind,
                id: origin_id.clone(),
            },
            origin_expires_at,
            tool: tool.name.to_owned(),
            arguments,
            card,
            preview: shown,
            reads,
            created_at: at,
            expires_at: at + limits.proposal_ttl.0.as_secs_f64(),
        };
        let Ok(text) = serde_json::to_string(&stored) else {
            return refused("it could not be kept".to_owned());
        };
        // Room is made by the proposals that ended; one that expired and was not decided leaves
        // with the next proposal.
        let person = external.person.id.clone();
        let held = match standing(gateway, self, &person).await {
            Ok(held) => held,
            Err(why) => return refused(why),
        };
        let (live, spent): (Vec<_>, Vec<_>) = held
            .into_iter()
            .partition(|(_, stored)| stored.expires_at > at);
        if !spent.is_empty() {
            let spent: Vec<String> = spent.into_iter().map(|(key, _)| key).collect();
            if let Err(why) = on_registry(gateway, move |registry| {
                registry.factor_retain(FAMILY, &mut |key, _| !spent.iter().any(|gone| gone == key))
            })
            .await
            {
                return refused(why);
            }
        }
        if !limits.proposals.allows(live.len() + 1) {
            return Outcome::error(proposals_full(limits.proposals));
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
        let counted = on_registry(gateway, {
            let person = person.clone();
            move |registry| {
                Ok(registry
                    .factor_documents(FAMILY)?
                    .into_iter()
                    .filter_map(|(_, text)| parse(&text))
                    .filter(|other| other.person == person && other.expires_at > at)
                    .count())
            }
        })
        .await
        .unwrap_or(0);
        if !limits.proposals.allows(counted) {
            let key = id.clone();
            let _ = on_registry(gateway, move |registry| {
                registry.factor_update(FAMILY, &key, &mut |_| Ok(FactorChange::Remove))
            })
            .await;
            return Outcome::error(proposals_full(limits.proposals));
        }
        if kind == ProposalOriginKind::Session {
            self.note_session_proposed(&origin_id);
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

/// The person signed in with a sign-in token; a key or a session token is refused with 403.
async fn signed_in(
    gateway: &Gateway,
    assistant: &Assistant,
    headers: &HeaderMap,
) -> Result<ai6::Person, ApiError> {
    let token = bearer(headers)?;
    if assistant.is_session_token(token) {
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
    waiting_for(&gateway, &assistant, &person.id)
        .await
        .map(Json)
        .map_err(|_| ApiError::unavailable())
}

/// `DELETE /v1/user/assistant/proposals/{id}`: the person turns it down. Another person's is
/// not found.
pub(crate) async fn cancel(
    State(gateway): State<Gateway>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> Result<Json<ProposalCancelled>, ApiError> {
    let assistant = gateway.assistant().ok_or_else(ApiError::not_found)?;
    let person = signed_in(&gateway, &assistant, &headers).await?;
    let (key, owner) = (id.clone(), person.id.clone());
    let removed = on_registry(&gateway, move |registry| {
        let mut removed = false;
        registry.factor_update(FAMILY, &key, &mut |held| {
            if held
                .and_then(parse)
                .is_some_and(|stored| stored.person == owner)
            {
                removed = true;
                Ok(FactorChange::Remove)
            } else {
                Ok(FactorChange::Keep)
            }
        })?;
        Ok(removed)
    })
    .await
    .map_err(|_| ApiError::unavailable())?;
    if removed {
        Ok(Json(ProposalCancelled { id }))
    } else {
        Err(ApiError::not_found())
    }
}

/// How a Confirm that ran nothing answers: the proposal as it stands, and why.
fn unchanged(stored: &Stored, why: String) -> Json<ProposalConfirmed> {
    Json(ProposalConfirmed {
        status: ProposalConfirmStatus::Failed,
        proposal: stored.view(now()),
        result: Some(why),
        secret: None,
    })
}

/// `POST /v1/user/assistant/proposals/{id}/confirm`: the signed-in person confirms what an
/// assistant proposed.
///
/// The preview is read again as the person. If it is not what the card showed, nothing runs:
/// the answer is `changed` with the new card, which the next Confirm acts on. Otherwise the
/// confirmation is audited, and only then does the request run, once.
pub(crate) async fn confirm(
    State(gateway): State<Gateway>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> Result<Json<ProposalConfirmed>, ApiError> {
    let assistant = gateway.assistant().ok_or_else(ApiError::not_found)?;
    let person = signed_in(&gateway, &assistant, &headers).await?;
    let token = bearer(&headers)?;
    let (stored, key) = {
        let held = standing(&gateway, &assistant, &person.id)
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
    // A Mission that cannot be read now has moved on from the one that was shown.
    let reads = read_stand(&gateway, token, &draft)
        .await
        .unwrap_or_else(|why| digest(&format!("unreadable: {why}")));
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
        let kept = on_registry(&gateway, move |registry| {
            let mut kept = false;
            registry.factor_update(FAMILY, &key, &mut |held| {
                if held
                    .and_then(parse)
                    .is_some_and(|now| now.preview == before)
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
        return Ok(Json(ProposalConfirmed {
            status: ProposalConfirmStatus::Changed,
            proposal: renewed.view(now()),
            result: Some(
                "What confirming does is not what the card showed any more. Nothing was run; \
                 read the new card, then confirm again."
                    .to_owned(),
            ),
            secret: None,
        }));
    }

    // Taken by one Confirm only: the document goes, so a second one, on any gateway, finds none.
    let taken = {
        let (key, preview) = (key.clone(), stored.preview.clone());
        on_registry(&gateway, move |registry| {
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
            Ok(taken)
        })
        .await
        .map_err(|_| ApiError::unavailable())?
    };
    if !taken {
        return Err(ApiError::not_found());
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
    let outcome = assistant.run_confirmed(&gateway, token, &proposal).await;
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
    Ok(Json(ProposalConfirmed {
        status,
        proposal: view,
        result: Some(result),
        secret,
    }))
}
