//! The Station's side of sharing a project's source with the other Stations: the checkouts its
//! node lends, and the addresses it asks them for.

use std::collections::BTreeMap;
use std::time::Duration;

use crate::directorates::q::safehouse::SafeHouseCheckpoint;
use crate::station::made_address::station_named;
use crate::station::share::{Asked, Lend, Share, Sharing, repository_of};

use super::DaemonState;

/// Tells the node which Operations' checkouts this Station lends, as its roster stands now.
pub(super) fn keep(state: &DaemonState) {
    state.station.shares.make_kept();
    let lent = state
        .roster
        .operations()
        .filter_map(|operation| {
            Some(Share {
                operation: operation.id.clone(),
                path: operation.path.clone()?,
                stations: operation.stations.clone(),
            })
        })
        .collect();
    state.station.shares.set(lent);
}

/// What makes the addresses of calls to other Stations: the nodes this Station reaches them by
/// and the `ai6` Git starts.
///
/// # Errors
///
/// That this Station reaches no other Station's node, or does not know its own program.
pub(super) fn sharing(state: &DaemonState) -> Result<Sharing, String> {
    let nodes = state.plugins.share_nodes()?;
    let program = match &state.station.share_program {
        Some(program) => program.clone(),
        None => std::env::current_exe()
            .map_err(|error| format!("the path of this program is not known: {error}"))?,
    };
    Ok(Sharing::new(
        nodes,
        program.to_string_lossy().into_owned(),
        state.station.shares.clone(),
    ))
}

/// Where the repository of each Operation's checkout is on this host, for the check-in.
pub(super) fn lent(state: &DaemonState) -> BTreeMap<String, String> {
    state
        .roster
        .operations()
        .filter_map(|operation| {
            let repository = repository_of(operation.path.as_deref()?)?;
            Some((operation.id.clone(), repository))
        })
        .collect()
}

/// What asks Station `station` for its own checkout of `operation`, at the path that Station's
/// last check-in names.
///
/// # Errors
///
/// A reason, naming the Station, why there is nothing to ask for.
pub(super) fn checkout_of(
    state: &DaemonState,
    station: &str,
    operation: &str,
) -> Result<Asked, String> {
    let known = state
        .intake
        .stations(Duration::MAX)
        .map_err(|error| format!("the Stations' check-ins cannot be read: {error}"))?;
    let record = known
        .iter()
        .find(|record| record.station() == station)
        .ok_or_else(|| format!("Station {station} has never checked in"))?;
    record
        .check_in()
        .lent_checkouts
        .get(operation)
        .map(|path| Asked::Checkout { path: path.clone() })
        .ok_or_else(|| {
            format!("Station {station} has no checkout of Operation {operation} of its own")
        })
}

/// The address of `asked` on Station `station`, for one call.
///
/// # Errors
///
/// A reason, naming the Station, why there is none now.
pub(super) fn lend(state: &DaemonState, station: &str, asked: &Asked) -> Result<Lend, String> {
    sharing(state)?.lend(station, asked)
}

/// `checkpoint` as a safe house opens from it: one saved at `station:ID` is fetched through a
/// pipe to that Station's node, made for this one fetch and held by the returned [`Lend`] until
/// it is dropped. Any other checkpoint is returned as it is.
///
/// # Errors
///
/// A reason, naming the Station, why it cannot be reached now; the Mission tries again.
pub(super) fn fetchable(
    state: &DaemonState,
    operation: Option<&str>,
    checkpoint: Option<SafeHouseCheckpoint>,
) -> Result<(Option<SafeHouseCheckpoint>, Option<Lend>), String> {
    let (Some(operation), Some(mut checkpoint)) = (operation, checkpoint.clone()) else {
        return Ok((checkpoint, None));
    };
    let Some(station) = station_named(&checkpoint.remote).map(str::to_owned) else {
        return Ok((Some(checkpoint), None));
    };
    let asked = Asked::Kept {
        operation: operation.to_owned(),
        push: false,
    };
    let lend = lend(state, &station, &asked)?;
    checkpoint.remote = lend.address().to_owned();
    Ok((Some(checkpoint), Some(lend)))
}

#[cfg(test)]
mod tests;
