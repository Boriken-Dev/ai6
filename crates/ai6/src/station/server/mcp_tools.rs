//! Listing an MCP server's tools on request.
//!
//! Universal Exports holds a person's request until a Station takes it (`GET
//! /v1/station/mcp-tools/next`). The Station starts the `[mcp.<name>]` command as a Run would, with
//! the private environment a model look gets ([`models::base`]) and the secrets of the loadouts
//! that issue the server leased for this listing alone and revoked after it. It speaks MCP over
//! the server's standard input and output (`initialize`, `notifications/initialized`, then
//! `tools/list` for as many pages as the server has), stops the server, and answers. A server that
//! cannot be listed is the answer's `error`, in its own words where it gave any. What the server
//! says is data: no leased value stays in the answer, which is masked before it leaves.
//!
//! `[harness] mcp_tools_timeout` bounds the whole listing and `mcp_tools_bytes` each line the
//! server sends and the listing together; each refusal names its setting.

use std::borrow::Cow;
use std::collections::BTreeMap;
use std::path::Path;
use std::sync::Arc;

use coqui_acp_api::jsonrpc::Carried;
use guatiao::value::convert::TryAsRef;
use guatiao::value::types::{List, Map, Text, Value as Node};

use super::mcp_server::Server;
use super::{DaemonState, credentials, models};
use crate::bounds::{Limit, TimeLimit};
use crate::directorates::q::SecretLease;
use crate::directorates::q::SecretLeaseRequest;
use crate::directorates::q::mcp_listing::{
    McpServerInfo, McpTool, McpToolsAnswer, McpToolsRequest,
};
use crate::directorates::q::outbound::{self, SecretSet};

/// What a listing found: whatever the server gave before it stopped, and why it stopped early.
#[derive(Debug, Default, PartialEq)]
pub(super) struct Listed {
    pub(super) info: Option<McpServerInfo>,
    pub(super) tools: Vec<McpTool>,
    pub(super) error: Option<String>,
}

/// Starts `command`, lists its tools and stops it. Never fails: a server that cannot be started,
/// that refuses, that stops, or whose listing is too long is the `error`, with the tools it gave
/// first.
pub(super) fn list_tools(
    command: &[String],
    environment: &BTreeMap<String, String>,
    timeout: TimeLimit,
    bytes: Limit,
) -> Listed {
    let mut listed = Listed::default();
    let home = environment.get("HOME").map(Path::new);
    let listing = crate::http::block_on(async {
        let (mut server, hello) = Server::start(command, environment, home, timeout, bytes).await?;
        listed.info = hello.server_info.as_ref().map(|info| McpServerInfo {
            name: info.name.clone(),
            version: Some(info.version.clone()),
        });
        let collected = collect(&mut server, &mut listed.tools, bytes).await;
        server.stop().await;
        collected
    });
    if let Err(error) = listing.and_then(|collected| collected) {
        listed.error = Some(error);
    }
    listed
}

/// Every page of the server's tools into `listed`, which keeps what came before a failure.
async fn collect(
    server: &mut Server,
    listed: &mut Vec<McpTool>,
    bytes: Limit,
) -> Result<(), String> {
    let mut cursor: Option<String> = None;
    let mut held = 0_usize;
    loop {
        let page = server.tools(cursor.clone()).await?;
        for tool in page.tools {
            held = held.saturating_add(serde_json::to_string(&tool).map_or(0, |text| text.len()));
            if !bytes.allows(held) {
                return Err(format!(
                    "the listing is longer than {} bytes ([harness] mcp_tools_bytes); the tools \
                     before it are shown",
                    bytes.get().unwrap_or(u64::MAX)
                ));
            }
            let input_schema =
                serde_json::from_value(Arc::unwrap_or_clone(tool.input_schema).into())
                    .map_err(|error| format!("a tool's inputSchema could not be read: {error}"))?;
            listed.push(McpTool {
                name: tool.name.into_owned(),
                description: tool
                    .description
                    .map(Cow::into_owned)
                    .filter(|description| !description.is_empty()),
                input_schema,
            });
        }
        match page.next_cursor {
            Some(next) if cursor.as_deref() != Some(next.as_str()) => cursor = Some(next),
            Some(_) => {
                return Err("the server repeated a page cursor, so its list has no end".into());
            }
            None => return Ok(()),
        }
    }
}

/// `text` with every leased value, and anything shaped like a credential, replaced.
fn masked(text: &str, set: &SecretSet) -> String {
    outbound::mask(text, set)
}

/// `value` with every text and every key masked.
fn mask_schema(value: &Node, set: &SecretSet) -> Node {
    if let Some(text) = TryAsRef::<str>::try_as_ref(value) {
        return Node::from(Text::new(&masked(text, set)));
    }
    if let Some(items) = TryAsRef::<List>::try_as_ref(value) {
        let mut out = List::new();
        for item in items.iter() {
            out.push(mask_schema(item, set));
        }
        return Node::from(out);
    }
    if let Some(members) = TryAsRef::<Map>::try_as_ref(value) {
        let mut out = Map::new();
        for member in members.iter() {
            out.set(&masked(member.key(), set), mask_schema(member.value(), set));
        }
        return Node::from(out);
    }
    value.clone()
}

/// `answer` with nothing the set holds left in it.
pub(super) fn mask_answer(answer: &mut McpToolsAnswer, set: &SecretSet) {
    if let Some(error) = &mut answer.error {
        *error = masked(error, set);
    }
    if let Some(info) = &mut answer.server_info {
        info.name = masked(&info.name, set);
        info.version = info.version.as_deref().map(|version| masked(version, set));
    }
    for tool in &mut answer.tools {
        tool.name = masked(&tool.name, set);
        tool.description = tool
            .description
            .as_deref()
            .map(|description| masked(description, set));
        tool.input_schema = Carried::new(mask_schema(&tool.input_schema, set));
    }
}

/// Leases revoked when dropped.
struct Held(Vec<SecretLease>);

impl Drop for Held {
    fn drop(&mut self) {
        for lease in self.0.drain(..) {
            if let Err(error) = lease.revoke() {
                tracing::error!(%error, "a credential lease for an MCP tool listing was not revoked");
            }
        }
    }
}

/// Answers `request` from this Station: what the server lists, or why it cannot be listed here.
pub(super) fn answer(state: &DaemonState, request: &McpToolsRequest) -> McpToolsAnswer {
    let mut answer = McpToolsAnswer {
        server: request.server.clone(),
        station_id: state.station_id.clone(),
        at: state.clock.now() as f64,
        server_info: None,
        tools: Vec::new(),
        error: None,
    };
    let mut values: Vec<String> = Vec::new();
    // Leases are revoked when `held` drops, after the listing and before the answer is masked.
    let mut held = Held(Vec::new());
    match list_here(state, request, &mut held, &mut values) {
        Ok(listed) => {
            answer.server_info = listed.info;
            answer.tools = listed.tools;
            answer.error = listed.error;
        }
        Err(error) => answer.error = Some(error),
    }
    drop(held);
    let set = SecretSet::new(values, state.station.limits().secrets.min_matched_bytes);
    mask_answer(&mut answer, &set);
    answer
}

fn list_here(
    state: &DaemonState,
    request: &McpToolsRequest,
    held: &mut Held,
    values: &mut Vec<String>,
) -> Result<Listed, String> {
    let Some((catalog, broker)) = credentials::listing_broker(state) else {
        return Err("this Station has no loadouts, so it has no MCP servers to start".to_owned());
    };
    let server = catalog
        .mcp_servers()
        .find(|server| server.name() == request.server)
        .ok_or_else(|| format!("this Station has no [mcp.{}]", request.server))?;
    let limits = state.station.limits();
    let mut environment = models::base(state);
    for loadout in catalog
        .loadouts()
        .filter(|loadout| loadout.mcp_names().iter().any(|name| name == server.name()))
    {
        // A secret that waits on green ink is leased to a Run under an approval, never to a look.
        let names: Vec<String> = loadout
            .secret_names()
            .iter()
            .filter(|name| !catalog.secret(name).green_ink())
            .cloned()
            .collect();
        if names.is_empty() {
            continue;
        }
        let lease = SecretLeaseRequest::with_ttl(
            state.station_id.clone(),
            format!("mcp-tools-{}", request.id),
            limits.secrets.lease_ttl.0,
        )
        .map_err(|error| error.to_string())?;
        let lease = broker
            .lease_names(loadout, &names, lease)
            .map_err(|error| {
                format!(
                    "the secrets of loadout {:?} could not be leased: {error}",
                    loadout.id()
                )
            })?;
        for name in &names {
            let definition = catalog.secret(name);
            lease
                .expose(name, |value| {
                    values.push(value.to_owned());
                    environment.insert(definition.env().to_owned(), value.to_owned());
                })
                .map_err(|error| error.to_string())?;
        }
        held.0.push(lease);
    }
    Ok(list_tools(
        server.command(),
        &environment,
        limits.harness.mcp_tools_timeout,
        limits.harness.mcp_tools_bytes,
    ))
}

/// Starts taking requests from Universal Exports when the Station publishes to it. Any Station
/// takes a request that names none, and only the one named takes one that does.
#[cfg(feature = "publisher")]
pub(super) fn spawn(state: &DaemonState) -> std::io::Result<()> {
    use std::sync::atomic::Ordering;

    use crate::station::publisher::Agents;

    let Some(publisher) = &state.publisher else {
        return Ok(());
    };
    let (origin, token, tls) = publisher.link();
    let agents = Agents::new(tls);
    let base = state.clone();
    std::thread::Builder::new()
        .name("ai6-mcp-tools-poll".to_owned())
        .spawn(move || {
            while !base.stopping.load(Ordering::Acquire) {
                let state = base.current();
                let limits = state.station.limits();
                let wait = limits.sources.read_wait.0;
                let agent = agents.get(wait + wait);
                let Some(request) = next(&agent, &origin, &token, &state, wait) else {
                    continue;
                };
                let answered = answer(&state, &request);
                give(
                    &agent,
                    &origin,
                    &token,
                    &state.station_id,
                    &request.id,
                    &answered,
                );
            }
        })?;
    Ok(())
}

/// The next request Universal Exports holds for this Station, waiting up to `wait`; `None` when
/// there is none or it could not be asked, after a pause.
#[cfg(feature = "publisher")]
fn next(
    agent: &ureq::Agent,
    origin: &url::Url,
    token: &str,
    state: &DaemonState,
    wait: std::time::Duration,
) -> Option<McpToolsRequest> {
    let pause = || std::thread::sleep(state.station.limits().scheduler.interval.0);
    let mut endpoint = origin.join("v1/station/mcp-tools/next").ok()?;
    endpoint
        .query_pairs_mut()
        .append_pair("station", &state.station_id)
        .append_pair("wait_ms", &wait.as_millis().to_string());
    let response = agent
        .get(endpoint.as_str())
        .header("Authorization", &format!("Bearer {token}"))
        .call();
    let mut response = match response {
        Ok(response) if response.status().as_u16() == 200 => response,
        Ok(response) if response.status().as_u16() == 204 => return None,
        _ => {
            pause();
            return None;
        }
    };
    let body = response
        .body_mut()
        .with_config()
        .limit(
            state
                .station
                .limits()
                .sources
                .read_bytes
                .get()
                .unwrap_or(u64::MAX),
        )
        .read_to_vec()
        .ok()?;
    serde_json::from_slice(&body).ok()
}

/// Sends the answer to request `id`.
#[cfg(feature = "publisher")]
fn give(
    agent: &ureq::Agent,
    origin: &url::Url,
    token: &str,
    station: &str,
    id: &str,
    answered: &McpToolsAnswer,
) {
    let Ok(mut endpoint) = origin.join("v1/station/mcp-tools/") else {
        return;
    };
    if let Ok(mut segments) = endpoint.path_segments_mut() {
        segments.pop_if_empty().push(id).push("result");
    }
    endpoint.query_pairs_mut().append_pair("station", station);
    if let Err(error) = agent
        .post(endpoint.as_str())
        .header("Authorization", &format!("Bearer {token}"))
        .send_json(answered)
    {
        tracing::warn!(%error, "an MCP tool listing could not be answered");
    }
}

#[cfg(test)]
mod tests;
