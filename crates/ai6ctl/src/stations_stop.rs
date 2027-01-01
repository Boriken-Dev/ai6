//! `ai6ctl stations off` and `on`: turn Stations off for a reason, until they are turned on or for a
//! time (they take no new Mission and nobody is woken for their silence), and on.
//!
//! Each Station is a call of its own to `/v1/user/stations/{id}/stopped`, which needs
//! `station.configure` on it; one refused does not hold back the others, and the exit is a failure
//! when any was.

use ai6::wire::{BoardStation, StationBoard, StationStopRequest, StationStopped};
use reqwest::{Client, Method, Url};

use crate::access::{exchange_typed, url};
use crate::plain;

/// What `off` and `on` name: Stations by ID, or every one the board shows.
#[derive(Debug, clap::Args)]
pub(crate) struct Which {
    /// The Stations, by ID.
    #[arg(required_unless_present = "all", conflicts_with = "all")]
    pub(crate) stations: Vec<String>,
    /// Every Station the board shows that checks in now: one that is silent already is named to be
    /// turned off. For `on`, each that is off.
    #[arg(long)]
    pub(crate) all: bool,
}

/// The Stations a call names: the IDs given, or those of the board that `wanted` picks.
fn chosen(
    which: &Which,
    board: Option<&StationBoard>,
    wanted: impl Fn(&BoardStation) -> bool,
) -> Vec<String> {
    if !which.all {
        return which.stations.clone();
    }
    board.map_or_else(Vec::new, |board| {
        board
            .stations
            .iter()
            .filter(|station| wanted(station))
            .map(|station| station.station_id.clone())
            .collect()
    })
}

/// `stations off NAME... [--for 15m] --reason TEXT`.
pub(crate) async fn run_off(
    client: &Client,
    server: &Url,
    token: &str,
    which: Which,
    length: Option<String>,
    reason: String,
    board: Option<StationBoard>,
) -> Result<(), String> {
    let seconds = length
        .as_deref()
        .map(ai6::parse_pairing_duration)
        .transpose()?
        .map(|length| length.as_secs());
    let names = chosen(&which, board.as_ref(), |station| station.healthy);
    // A Station that went silent before this is a fault nobody meant: `--all` does not hide it.
    for silent in chosen(&which, board.as_ref(), |station| !station.healthy)
        .iter()
        .filter(|_| which.all)
    {
        eprintln!(
            "Station {}: already silent, left on; name it to turn it off",
            plain(silent)
        );
    }
    if names.is_empty() {
        return Err("no Station is shown to turn off".to_owned());
    }
    let request = StationStopRequest { seconds, reason };
    let mut refused = 0;
    for name in &names {
        let target = url(server, &["stations", name, "stopped"])?;
        match exchange_typed::<StationStopped>(
            client,
            token,
            Method::PUT,
            target,
            None,
            Some(&request),
        )
        .await
        {
            Ok(stopped) => println!("Station {}: {}", plain(name), plain(&stopped.line())),
            Err(why) => {
                refused += 1;
                eprintln!("Station {}: {}", plain(name), plain(&why));
            }
        }
    }
    outcome(refused, names.len())
}

/// `stations on NAME...`.
pub(crate) async fn run_on(
    client: &Client,
    server: &Url,
    token: &str,
    which: Which,
    board: Option<StationBoard>,
) -> Result<(), String> {
    let names = chosen(&which, board.as_ref(), |station| station.stopped.is_some());
    if names.is_empty() {
        println!("no Station is off");
        return Ok(());
    }
    let mut refused = 0;
    for name in &names {
        let target = url(server, &["stations", name, "stopped"])?;
        match exchange_typed::<StationStopped>(
            client,
            token,
            Method::DELETE,
            target,
            None,
            None::<&()>,
        )
        .await
        {
            Ok(_) => println!("Station {}: on", plain(name)),
            Err(why) => {
                refused += 1;
                eprintln!("Station {}: {}", plain(name), plain(&why));
            }
        }
    }
    outcome(refused, names.len())
}

fn outcome(refused: usize, of: usize) -> Result<(), String> {
    if refused == 0 {
        Ok(())
    } else {
        Err(format!("{refused} of {of} Stations were refused"))
    }
}

#[cfg(test)]
mod tests {
    use clap::Parser;

    use super::*;
    use crate::stations_pairing::StationsCommand;
    use crate::{Cli, Command};

    fn parsed(arguments: &[&str]) -> Result<StationsCommand, clap::Error> {
        let mut all = vec!["ai6ctl", "stations"];
        all.extend_from_slice(arguments);
        Cli::try_parse_from(all).map(|cli| match cli.command {
            Command::Stations {
                command: Some(command),
            } => command,
            other => panic!("not a Stations command: {other:?}"),
        })
    }

    #[test]
    fn off_names_stations_or_all_with_a_time_and_a_reason() {
        let Ok(StationsCommand::Off {
            which,
            length,
            reason,
        }) = parsed(&[
            "off",
            "station-a",
            "station-b",
            "--for",
            "15m",
            "--reason",
            "deploy",
        ])
        else {
            panic!("did not parse");
        };
        assert_eq!(which.stations, ["station-a", "station-b"]);
        assert_eq!(
            (length.as_deref(), reason.as_str()),
            (Some("15m"), "deploy")
        );
        let Ok(StationsCommand::Off { which, length, .. }) =
            parsed(&["off", "--all", "--reason", "deploy"])
        else {
            panic!("did not parse");
        };
        assert!(which.all && which.stations.is_empty() && length.is_none());
        // A reason is always given; Stations or `--all`, not both and not neither.
        assert!(parsed(&["off", "station-a"]).is_err());
        assert!(parsed(&["off", "--reason", "x"]).is_err());
        assert!(parsed(&["off", "station-a", "--all", "--reason", "x"]).is_err());
        assert!(matches!(
            parsed(&["on", "--all"]),
            Ok(StationsCommand::On { .. })
        ));
    }

    #[test]
    fn all_means_the_stations_that_check_in_and_on_only_those_that_are_off() {
        let board: StationBoard = serde_json::from_value(serde_json::json!({
            "stations": [
                {"station_id": "a", "healthy": true, "headquarters": false, "seen": 1.0,
                 "roles": [], "running": 0, "capacity": 1, "operations": [],
                 "stopped": {"until": 2.0, "reason": "r", "by": "p", "at": 1.0}},
                {"station_id": "b", "healthy": false, "headquarters": false, "seen": 1.0,
                 "roles": [], "running": 0, "capacity": 1, "operations": []}
            ],
            "headquarters_station": null
        }))
        .unwrap();
        let all = Which {
            stations: Vec::new(),
            all: true,
        };
        assert_eq!(chosen(&all, Some(&board), |station| station.healthy), ["a"]);
        assert_eq!(
            chosen(&all, Some(&board), |station| station.stopped.is_some()),
            ["a"]
        );
        let named = Which {
            stations: vec!["b".to_owned()],
            all: false,
        };
        assert_eq!(chosen(&named, None, |_| false), ["b"], "a name is taken");
        assert!(
            board.stations[0]
                .stopped
                .as_ref()
                .unwrap()
                .line()
                .contains("by p: r")
        );
    }
}
