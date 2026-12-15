//! How a Mission was queued: typed by the person, or through Moneypenny or an assistant outside
//! AI6.
//!
//! The gateway records it in the brief's provenance when the person confirms a `propose_mission`:
//! `reference` is `moneypenny:<conversation>:<proposal>` or `assistant:<key or session>:<proposal>`.
//! Only the gateway's own in-process request can carry the mark ([`QueuedThrough`] is a request
//! extension, which no client request has), the create body takes no such field, and a brief
//! counts as queued this way only when it is the gateway's own operator brief and no trial.
//! Reads are as the caller's: nothing is indexed or kept.

use std::collections::HashMap;

use ai6::{Brief, Origin, Person};
use serde::{Deserialize, Serialize};

use crate::{ApiError, BoardMission, Gateway};

/// Through which of an assistant's two doors a Mission was queued.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Via {
    /// A proposal Moneypenny made in a conversation, which the person confirmed.
    Moneypenny,
    /// A proposal an assistant outside AI6 made through `/v1/mcp`, which the person confirmed.
    Assistant,
}

impl Via {
    /// The prefix of a provenance reference.
    const fn prefix(self) -> &'static str {
        match self {
            Self::Moneypenny => "moneypenny:",
            Self::Assistant => "assistant:",
        }
    }
}

/// What a confirmed `propose_mission` carries to the create route, as a request extension: the
/// provenance `reference` of the Mission it queues. A client's request has no extensions, so
/// no client can send it.
#[derive(Debug, Clone)]
pub(crate) struct QueuedThrough(String);

impl QueuedThrough {
    /// A proposal of Moneypenny's in `conversation`.
    pub(crate) fn moneypenny(conversation: &str, proposal: &str) -> Self {
        Self(format!(
            "{}{conversation}:{proposal}",
            Via::Moneypenny.prefix()
        ))
    }

    /// A proposal of an outside assistant that came through the key or session token
    /// `credential`.
    pub(crate) fn assistant(credential: &str, proposal: &str) -> Self {
        Self(format!(
            "{}{credential}:{proposal}",
            Via::Assistant.prefix()
        ))
    }

    /// The provenance reference.
    pub(crate) fn reference(&self) -> &str {
        &self.0
    }
}

/// How a brief was queued, from the provenance the gateway recorded: `None` for one typed, and
/// for anything that did not enter at the gateway's operator door (a Source item, a Sleeper, a
/// trial whose case is named as it pleases).
pub(crate) fn via_of(brief: &Brief) -> Option<Via> {
    let provenance = brief.provenance.as_ref()?;
    if provenance.origin != Origin::Operator
        || provenance.received_by != crate::GATEWAY_RECEIVER
        || brief.source != crate::GATEWAY_RECEIVER
        || brief.data.trial.is_some()
    {
        return None;
    }
    let reference = provenance.reference.as_deref()?;
    [Via::Moneypenny, Via::Assistant]
        .into_iter()
        .find(|via| reference.starts_with(via.prefix()))
}

/// What the Registry recorded of how a Mission came in.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Entry {
    /// Through which door it was queued, when through one of the two.
    pub(crate) via: Option<Via>,
    /// Whether the person it was asked for is the caller.
    pub(crate) mine: bool,
    /// When the gateway accepted it, as Unix seconds.
    pub(crate) received_at: Option<f64>,
}

/// What reading the briefs of some Missions found.
pub(crate) struct Entries {
    /// The entry of each Mission whose brief was read, by Mission ID. A Mission whose brief is
    /// gone has none.
    pub(crate) found: HashMap<String, Entry>,
    /// Reads that failed: a brief or the queue that could not be read. The Mission is not
    /// known to be anything, so the answer says it is incomplete.
    pub(crate) failed: usize,
}

/// The entry of each Mission in `missions`, read from the briefs the Registry keeps.
pub(crate) async fn entries(
    gateway: &Gateway,
    person: &Person,
    missions: &[BoardMission],
) -> Result<Entries, ApiError> {
    let Some(registry) = gateway.registry.clone() else {
        return Ok(Entries {
            found: HashMap::new(),
            failed: 0,
        });
    };
    let keys: Vec<String> = missions
        .iter()
        .map(|mission| mission.mission_id.clone())
        .collect();
    let caller = person.id.clone();
    tokio::task::spawn_blocking(move || {
        // A directory Registry reads a queued or claimed brief's provenance with the queue, not
        // with the filed brief: ask the queue for those, once.
        let mut queue: Option<HashMap<String, Brief>> = None;
        let (mut found, mut failed) = (HashMap::new(), 0);
        for key in keys {
            let filed = match registry.filed_brief(&key) {
                Ok(Some(filed)) => filed,
                Ok(None) => continue,
                Err(_) => {
                    failed += 1;
                    continue;
                }
            };
            let mut brief = filed.brief;
            if brief.provenance.is_none() {
                match filed.state.as_str() {
                    "new" => {
                        if queue.is_none() {
                            queue = Some(match registry.list_new() {
                                Ok(briefs) => briefs
                                    .into_iter()
                                    .map(|brief| (brief.key(), brief))
                                    .collect(),
                                Err(_) => {
                                    failed += 1;
                                    HashMap::new()
                                }
                            });
                        }
                        if let Some(found) = queue.as_ref().and_then(|queue| queue.get(&key)) {
                            brief = found.clone();
                        }
                    }
                    "claimed" => match registry.read_claimed(&key) {
                        Ok(Some(claimed)) => brief = claimed,
                        Ok(None) => {}
                        Err(_) => failed += 1,
                    },
                    _ => {}
                }
            }
            let provenance = brief.provenance.as_ref();
            found.insert(
                key,
                Entry {
                    via: via_of(&brief),
                    received_at: provenance.map(|provenance| provenance.received_at as f64),
                    mine: provenance.is_some_and(|provenance| {
                        provenance.origin == Origin::Operator
                            && provenance.principal.as_deref() == Some(caller.as_str())
                    }),
                },
            );
        }
        Entries { found, failed }
    })
    .await
    .map_err(|_| ApiError::internal())
}

/// Keeps of a provenance reference that names a credential or a conversation only the
/// principal's part: another person with `mission.read` sees which door it came through, and
/// not the key, token or conversation behind it.
pub(crate) fn redact_reference(provenance: &mut ai6::Provenance, caller: &str) {
    if provenance.principal.as_deref() == Some(caller) {
        return;
    }
    if let Some(reference) = provenance.reference.as_mut()
        && let Some(via) = [Via::Moneypenny, Via::Assistant]
            .into_iter()
            .find(|via| reference.starts_with(via.prefix()))
    {
        *reference = via.prefix().to_owned();
    }
}

/// [`redact_reference`] for what a Mission's published brief says of where it came from.
pub(crate) fn redact_missions(missions: &mut [BoardMission], caller: &str) {
    for mission in missions {
        if let Some(provenance) = mission
            .brief
            .as_mut()
            .and_then(|brief| brief.provenance.as_mut())
        {
            redact_reference(provenance, caller);
        }
    }
}

/// `missions` narrowed to the caller's own (`mine`) and to those queued through `via`, with
/// every Mission's entry.
pub(crate) async fn narrow(
    gateway: &Gateway,
    person: &Person,
    missions: Vec<BoardMission>,
    mine: bool,
    via: Option<Via>,
) -> Result<(Vec<BoardMission>, HashMap<String, Entry>), ApiError> {
    let found = entries(gateway, person, &missions).await?.found;
    let kept = missions
        .into_iter()
        .filter(|mission| {
            let entry = found.get(&mission.mission_id);
            (!mine || entry.is_some_and(|entry| entry.mine))
                && via.is_none_or(|via| entry.is_some_and(|entry| entry.via == Some(via)))
        })
        .collect();
    Ok((kept, found))
}

#[cfg(test)]
mod tests {
    use super::*;
    use ai6::Provenance;

    fn brief_with(reference: Option<&str>, origin: Origin, source: &str) -> Brief {
        let mut brief: Brief = serde_json::from_value(serde_json::json!({
            "title": "t", "id": "m1", "operation": "G", "source": source
        }))
        .unwrap();
        let mut provenance = Provenance::new(origin, &brief, crate::GATEWAY_RECEIVER, 1);
        if let Some(reference) = reference {
            provenance = provenance.reference(reference);
        }
        brief.provenance = Some(provenance);
        brief
    }

    #[test]
    fn only_the_gateways_operator_brief_with_the_marker_counts() {
        let gateway = crate::GATEWAY_RECEIVER;
        let mark = |brief: &Brief| via_of(brief);
        assert_eq!(
            mark(&brief_with(
                Some("assistant:k:p"),
                Origin::Operator,
                gateway
            )),
            Some(Via::Assistant)
        );
        assert_eq!(
            mark(&brief_with(
                Some("moneypenny:c:p"),
                Origin::Operator,
                gateway
            )),
            Some(Via::Moneypenny)
        );
        assert_eq!(mark(&brief_with(None, Origin::Operator, gateway)), None);
        // A Source item, a Sleeper and a trial case are named by others, however they spell it.
        assert_eq!(
            mark(&brief_with(Some("assistant:k:p"), Origin::Source, gateway)),
            None
        );
        assert_eq!(
            mark(&brief_with(
                Some("assistant:k:p"),
                Origin::Operator,
                "ai6-trial"
            )),
            None
        );
    }
}
