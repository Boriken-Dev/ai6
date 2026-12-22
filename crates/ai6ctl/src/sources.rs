//! `ai6ctl sources`: what a person may do with a Source item through the gateway. A refusal prints
//! the gateway's reason.

use clap::Subcommand;
use reqwest::{Client, Method, Url};
use serde::Deserialize;

use crate::access::{exchange_typed, url};
use crate::plain;

#[derive(Debug, Subcommand)]
pub(crate) enum SourcesCommand {
    /// Queue follow-up work on an item whose Mission was deleted, as a Mission of its own under a
    /// new key; the deleted Mission is not revived, and the person is audited as having asked
    /// (`mission.followed_up`). Needs mission.create on the Operation, as making a Mission does.
    FollowUp {
        /// The Operation the item belongs to.
        #[arg(long)]
        operation: String,
        /// The item's Report ID, as `ai6ctl reports list` shows it.
        report: String,
    },
}

/// The gateway's answer to a follow-up.
#[derive(Debug, Deserialize)]
struct FollowedUp {
    mission_id: String,
}

pub(crate) async fn run(
    client: &Client,
    server: &Url,
    token: &str,
    command: SourcesCommand,
) -> Result<(), String> {
    match command {
        SourcesCommand::FollowUp { operation, report } => {
            let made: FollowedUp = exchange_typed(
                client,
                token,
                Method::POST,
                url(
                    server,
                    &[
                        "operations",
                        &operation,
                        "source-items",
                        &report,
                        "follow-up",
                    ],
                )?,
                None,
                None::<&()>,
            )
            .await?;
            println!("{}", plain(&made.mission_id));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use clap::Parser;

    use super::*;

    #[derive(Debug, Parser)]
    struct Cli {
        #[command(subcommand)]
        command: SourcesCommand,
    }

    #[test]
    fn a_follow_up_names_its_operation_and_its_item() {
        let cli =
            Cli::try_parse_from(["sources", "follow-up", "--operation", "G", "src-1"]).unwrap();
        let SourcesCommand::FollowUp { operation, report } = cli.command;
        assert_eq!((operation.as_str(), report.as_str()), ("G", "src-1"));
        assert!(Cli::try_parse_from(["sources", "follow-up", "src-1"]).is_err());
    }
}
