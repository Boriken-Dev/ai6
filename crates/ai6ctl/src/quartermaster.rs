//! `ai6ctl overlays` and `ai6ctl mcp`: the overlays and MCP servers loadouts issue, read through
//! the gateway's routes. The record lists are `/v1/user/roster/{overlays,mcps}`; what each
//! Station holds of the overlays is `/v1/user/overlays`; a server's tools are listed by
//! `POST /v1/user/mcp/{name}/tools`. What a server says of its tools is its author's text and is
//! printed with control characters replaced.

use ai6::McpToolsAnswer;
use ai6::guatiao::value::types::Tag;
use ai6::wire::quartermaster::{
    LoadoutEquipment, LoadoutPreview, LoadoutPreviewAsk, LoadoutUseKind, LoadoutsListing,
    McpDefinition, McpToolsAsk, OpenLoadouts, OverlayDefinition, OverlaysHeld, RosterListing,
};
use clap::Subcommand;
use reqwest::{Client, Method, Url};
use serde::Serialize;

use crate::access::{exchange_typed, joined, url};

#[derive(Debug, Subcommand)]
pub(crate) enum OverlaysCommand {
    /// List the overlay records, each with its pin and the Stations that hold it (needs
    /// config.read on config:overlay).
    List,
    /// Show one overlay record and what each Station holds of it: digest, skills, `bin/` and
    /// Python.
    Show {
        /// The overlay's name.
        name: String,
    },
}

#[derive(Debug, Subcommand)]
pub(crate) enum McpCommand {
    /// List the MCP servers: name and command (needs config.read on config:mcp).
    List,
    /// Show one MCP server record.
    Show {
        /// The server's name.
        name: String,
    },
    /// Start the server on a Station, list its tools and stop it: names, descriptions and
    /// input schemas. Needs config.read on config:mcp; the request is audited.
    Tools {
        /// The server's name.
        name: String,
        /// Ask this Station; any Station that has the server takes it otherwise.
        #[arg(long)]
        station: Option<String>,
    },
}

#[derive(Debug, Subcommand)]
pub(crate) enum LoadoutsCommand {
    /// List catalog entries and their equipment.
    List,
    /// List the loadouts a Mission filed in an Operation may name: names and descriptions.
    /// Needs mission.create on the Operation.
    Open {
        #[arg(long)]
        operation: String,
    },
    /// Show equipment and where a catalog entry is used.
    Show { id: String },
    /// Preview the equipment a proposed assignment would receive.
    Preview {
        #[arg(long)]
        agent: String,
        #[arg(long)]
        operation: String,
        #[arg(long = "loadout")]
        loadouts: Vec<String>,
        #[arg(long)]
        station: Option<String>,
        /// Preview work that has already read exposed input.
        #[arg(long)]
        exposed: bool,
    },
}

fn catalog_url(server: &Url, preview: bool) -> Result<Url, String> {
    let mut url = server.clone();
    {
        let mut path = url
            .path_segments_mut()
            .map_err(|_| "Universal Exports URL cannot contain path segments".to_owned())?;
        path.extend(["v1", "loadouts"]);
        if preview {
            path.push("preview");
        }
    }
    Ok(url)
}

fn equipment_lines(equipment: &LoadoutEquipment) {
    println!(
        "  sandbox\t{}",
        crate::plain(equipment.sandbox.as_deref().unwrap_or("none"))
    );
    for server in &equipment.mcp {
        println!(
            "  MCP\t{}\tdenied: {}",
            crate::plain(&server.name),
            joined(&server.deny)
        );
    }
    if equipment.mcp.is_empty() {
        println!("  MCP\tnone");
    }
    println!("  overlays\t{}", joined(&equipment.overlays));
    for secret in &equipment.secrets {
        let operations = if secret.operations.is_empty() {
            "all".to_owned()
        } else {
            joined(&secret.operations)
        };
        println!(
            "  secret\t{}\tOperations: {}",
            crate::plain(&secret.name),
            operations
        );
        if secret.green_ink {
            let kinds = if secret.kinds.is_empty() {
                "all".to_owned()
            } else {
                joined(&secret.kinds)
            };
            let targets = if secret.targets.is_empty() {
                "all".to_owned()
            } else {
                joined(&secret.targets)
            };
            println!("    approval kinds: {}\ttargets: {}", kinds, targets,);
        }
    }
}

pub(crate) async fn loadouts(
    client: &Client,
    server: &Url,
    token: &str,
    command: LoadoutsCommand,
) -> Result<(), String> {
    if let LoadoutsCommand::Preview {
        agent,
        operation,
        loadouts,
        station,
        exposed,
    } = command
    {
        let preview: LoadoutPreview = exchange_typed(
            client,
            token,
            Method::POST,
            catalog_url(server, true)?,
            None,
            Some(&LoadoutPreviewAsk {
                agent,
                operation,
                loadouts,
                station,
                exposed,
            }),
        )
        .await?;
        println!(
            "clearance\t{}\texposed: {}\tcatalog: {}",
            crate::plain(&preview.clearance),
            preview.exposed,
            crate::plain(preview.station.as_deref().unwrap_or("global"))
        );
        if !preview.restrictions.is_empty() {
            let restrictions: Vec<String> = preview
                .restrictions
                .iter()
                .map(ai6_diptel::word_of)
                .collect();
            println!("  exposure restrictions\t{}", joined(&restrictions));
        }
        equipment_lines(&preview.equipment);
        return Ok(());
    }
    if let LoadoutsCommand::Open { operation } = &command {
        let open: OpenLoadouts = exchange_typed(
            client,
            token,
            Method::GET,
            url(server, &["operations", operation, "loadouts"])?,
            None,
            None::<&()>,
        )
        .await?;
        for loadout in &open.loadouts {
            println!(
                "{}\t{}",
                crate::plain(&loadout.id),
                crate::plain(loadout.description.as_deref().unwrap_or("-"))
            );
        }
        if open.loadouts.is_empty() {
            eprintln!(
                "no loadout is open to {}: who may change the configuration opens one with its operations",
                crate::plain(&open.operation_id)
            );
        }
        return Ok(());
    }
    let listing: LoadoutsListing = exchange_typed(
        client,
        token,
        Method::GET,
        catalog_url(server, false)?,
        None,
        None::<&()>,
    )
    .await?;
    let asked = match &command {
        LoadoutsCommand::Show { id } => Some(id.as_str()),
        _ => None,
    };
    if asked.is_some_and(|id| !listing.loadouts.iter().any(|entry| entry.id == id)) {
        return Err(format!(
            "there is no loadout {}",
            crate::plain(asked.unwrap_or_default())
        ));
    }
    for entry in listing
        .loadouts
        .iter()
        .filter(|entry| asked.is_none_or(|id| entry.id == id))
    {
        let scope = entry.station.as_ref().map_or_else(
            || "global".to_owned(),
            |station| format!("station:{station}"),
        );
        println!("{}\t{}", crate::plain(&entry.id), crate::plain(&scope));
        equipment_lines(&entry.equipment);
    }
    if let Some(id) = asked {
        for usage in listing
            .uses
            .iter()
            .filter(|usage| usage.loadouts.iter().any(|loadout| loadout == id))
        {
            let kind = match usage.kind {
                LoadoutUseKind::Charge => "charge",
                LoadoutUseKind::Mission => "Mission",
                LoadoutUseKind::Role => "role",
                LoadoutUseKind::Assistant => "assistant",
            };
            println!("  used by {kind}\t{}", crate::plain(&usage.label));
        }
    }
    Ok(())
}

/// `value` as compact JSON.
fn json(value: &impl Serialize) -> String {
    serde_json::to_string(value).unwrap_or_default()
}

fn command_of(definition: &McpDefinition) -> String {
    definition
        .command
        .iter()
        .map(|argument| crate::plain(argument))
        .collect::<Vec<_>>()
        .join(" ")
}

/// What each Station holds of overlay `name`, one line each.
fn held_lines(held: &OverlaysHeld, name: &str) -> Vec<String> {
    let mut lines = Vec::new();
    for station in &held.stations {
        for overlay in station
            .overlays
            .iter()
            .filter(|overlay| overlay.name == name)
        {
            lines.push(format!(
                "  held by {}\t{}\tskills: {}\tbin: {}\tpython: {}",
                crate::plain(&station.station),
                crate::plain(&overlay.digest),
                joined(&overlay.skills),
                overlay.has_bin,
                overlay.has_python,
            ));
        }
    }
    lines
}

/// The tools of an answer, one block each, and the server's reason when it gave one.
pub(crate) fn tool_lines(answer: &McpToolsAnswer) -> Vec<String> {
    let mut lines = Vec::new();
    let name = crate::plain(&answer.server);
    let station = crate::plain(&answer.station_id);
    match &answer.server_info {
        Some(info) => match &info.version {
            Some(version) => lines.push(format!(
                "{name} on {station}: {} {}",
                crate::plain(&info.name),
                crate::plain(version)
            )),
            None => lines.push(format!("{name} on {station}: {}", crate::plain(&info.name))),
        },
        None => lines.push(format!("{name} on {station}")),
    }
    for tool in &answer.tools {
        lines.push(format!("  {}", crate::plain(&tool.name)));
        if let Some(description) = &tool.description {
            for line in crate::plain_text(description).lines() {
                lines.push(format!("      {line}"));
            }
        }
        if tool.input_schema.tag() != Ok(Tag::GUATIAO_NULL) {
            lines.push(format!(
                "      input: {}",
                crate::plain(&json(&tool.input_schema))
            ));
        }
    }
    if let Some(error) = &answer.error {
        lines.push(format!("error: {}", crate::plain_text(error)));
    }
    lines
}

async fn roster<D: serde::de::DeserializeOwned>(
    client: &Client,
    server: &Url,
    token: &str,
    kind: &str,
) -> Result<RosterListing<D>, String> {
    exchange_typed(
        client,
        token,
        Method::GET,
        url(server, &["roster", kind])?,
        None,
        None::<&()>,
    )
    .await
}

pub(crate) async fn overlays(
    client: &Client,
    server: &Url,
    token: &str,
    command: OverlaysCommand,
) -> Result<(), String> {
    let records: RosterListing<OverlayDefinition> =
        roster(client, server, token, "overlays").await?;
    let held: OverlaysHeld = exchange_typed(
        client,
        token,
        Method::GET,
        url(server, &["overlays"])?,
        None,
        None::<&()>,
    )
    .await?;
    match command {
        OverlaysCommand::List => {
            for record in &records.records {
                let name = crate::plain(&record.key);
                let pin = record.definition.pin.as_deref().unwrap_or("unpinned");
                println!("{name}\t{}", crate::plain(pin));
                for line in held_lines(&held, &name) {
                    println!("{line}");
                }
            }
        }
        OverlaysCommand::Show { name } => {
            let record = records
                .records
                .iter()
                .find(|record| record.key == name)
                .ok_or_else(|| format!("there is no overlay {}", crate::plain(&name)))?;
            println!("{}", crate::plain(&name));
            let definition = &record.definition;
            let fields = [
                ("source", definition.source.as_ref().map(json)),
                ("path", definition.path.as_ref().map(json)),
                ("pin", definition.pin.as_ref().map(json)),
                ("hooks", definition.hooks.as_ref().map(json)),
                ("secrets", definition.secrets.as_ref().map(json)),
                ("private", definition.private.as_ref().map(json)),
            ];
            for (field, value) in fields {
                if let Some(value) = value {
                    println!("  {field}\t{}", crate::plain(&value));
                }
            }
            for line in held_lines(&held, &name) {
                println!("{line}");
            }
        }
    }
    Ok(())
}

pub(crate) async fn mcp(
    client: &Client,
    server: &Url,
    token: &str,
    command: McpCommand,
) -> Result<(), String> {
    match command {
        McpCommand::List => {
            let records: RosterListing<McpDefinition> =
                roster(client, server, token, "mcps").await?;
            for record in &records.records {
                println!(
                    "{}\t{}",
                    crate::plain(&record.key),
                    command_of(&record.definition)
                );
            }
        }
        McpCommand::Show { name } => {
            let records: RosterListing<McpDefinition> =
                roster(client, server, token, "mcps").await?;
            let record = records
                .records
                .iter()
                .find(|record| record.key == name)
                .ok_or_else(|| format!("there is no MCP server {}", crate::plain(&name)))?;
            println!("{}", crate::plain(&name));
            println!("  command\t{}", command_of(&record.definition));
            println!("  deny\t{}", joined(&record.definition.deny));
        }
        McpCommand::Tools { name, station } => {
            let answer: McpToolsAnswer = exchange_typed(
                client,
                token,
                Method::POST,
                url(server, &["mcp", &name, "tools"])?,
                None,
                Some(&McpToolsAsk {
                    station_id: station,
                }),
            )
            .await?;
            for line in tool_lines(&answer) {
                println!("{line}");
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn answer(text: &str) -> McpToolsAnswer {
        serde_json::from_str(text).unwrap()
    }

    #[test]
    fn a_servers_words_are_shown_with_control_characters_replaced() {
        let lines = tool_lines(&answer(
            r#"{"server":"files","station_id":"worker","at":1.0,
                "server_info":{"name":"files","version":"2"},
                "tools":[{"name":"read","description":"Reads\u001b[31m a file",
                          "input_schema":{"type":"object"}}],
                "error":null}"#,
        ));
        assert_eq!(lines[0], "files on worker: files 2");
        assert_eq!(lines[1], "  read");
        assert_eq!(lines[2], "      Reads\u{fffd}[31m a file");
        assert_eq!(lines[3], "      input: {\"type\":\"object\"}");
        assert_eq!(lines.len(), 4);
    }

    #[test]
    fn a_failing_servers_reason_ends_the_listing() {
        let lines = tool_lines(&answer(
            r#"{"server":"files","station_id":"worker","at":1.0,"tools":[],
                "error":"refused: bad token"}"#,
        ));
        assert_eq!(lines, ["files on worker", "error: refused: bad token"]);
    }

    #[test]
    fn what_each_station_holds_of_an_overlay_is_one_line() {
        let held: OverlaysHeld = serde_json::from_str(
            r#"{"stations": [
                {"station": "a", "overlays": [
                    {"name": "tools", "digest": "sha256:1", "skills": ["x", "y"], "has_bin": true, "has_python": false, "at": 1.0},
                    {"name": "other", "digest": "sha256:2", "skills": [], "has_bin": false, "has_python": false, "at": 1.0}]},
                {"station": "b", "overlays": []}]}"#,
        )
        .unwrap();
        assert_eq!(
            held_lines(&held, "tools"),
            ["  held by a\tsha256:1\tskills: x,y\tbin: true\tpython: false"]
        );
        assert!(held_lines(&held, "missing").is_empty());
    }

    #[test]
    fn a_servers_command_is_its_arguments_joined() {
        let definition: McpDefinition =
            serde_json::from_str(r#"{"command": ["mcp-files", "--root", "."]}"#).unwrap();
        assert_eq!(command_of(&definition), "mcp-files --root .");
    }
}
