//! A node reached through another: the link to the far node is a stream the carrying node opens to
//! its endpoint, proved from end to end, so the carrying node reads nothing of it and cannot stand in
//! for the far one.

use std::sync::Arc;
use std::time::Duration;

use bohio_client::connect::Connection;
use bohio_client::dial::Address;
use bohio_client::forward::ForwardSettings;
use bohio_client::link::Settings as LinkSettings;
use bohio_client::{Error, Open};
use cabuya::auth::Identity;
use coqui_peer::PeerId;
use coqui_transport::Failure;

use super::gateway::{Unlinked, accepts, proof_of};

/// A link to the node `node` at `endpoint`, carried by the node of Theater `theater` over
/// `carrier` and proved as `identity`.
///
/// # Errors
///
/// The carrying node does not carry it, nothing at `endpoint` proves `node`, or that node does not
/// accept `identity`.
pub(super) fn connect(
    theater: &str,
    carrier: Arc<dyn Open>,
    endpoint: &str,
    identity: Identity,
    node: PeerId,
    timeout: Duration,
) -> Result<Arc<Connection>, Unlinked> {
    let proof = proof_of(identity, node)?;
    let far = Address::parse(endpoint).map_err(|error| {
        Unlinked::NoWay(format!("the node's endpoint is not an address: {error}"))
    })?;
    // The carrying node's refusal of this Station's key is told apart from the far node's.
    if !accepts(&*carrier, timeout) {
        return Err(Unlinked::NoWay(format!(
            "the node of Theater {theater:?}, which carries the link, does not accept this Station's key"
        )));
    }
    let mut settings = LinkSettings::default();
    settings.proof_timeout = timeout;
    let mut forward = ForwardSettings::default();
    forward.answer_timeout = timeout;
    let connection =
        Connection::through(carrier, &far, &proof, &settings, &forward).map_err(|error| {
            match error {
                Error::Transport(Failure::Permission) => Unlinked::NoWay(format!(
                    "the node of Theater {theater:?} does not let this Station reach {far}: its grant needs `forward.connect` and a rule for that address"
                )),
                Error::Remote(why) => Unlinked::NoWay(format!(
                    "the node of Theater {theater:?} does not reach {far}: {why}"
                )),
                Error::Unreached(_) | Error::Timeout | Error::Transport(Failure::Timeout) => {
                    Unlinked::NoWay(format!(
                        "{far} does not answer through the node of Theater {theater:?}: {error}"
                    ))
                }
                // Ended before the proof was done, as a node may end the link of a key it does not know.
                Error::Transport(_) => Unlinked::NotAccepted,
                error => Unlinked::NoWay(format!(
                    "{far}, through the node of Theater {theater:?}, does not prove the id {node}: {error}"
                )),
            }
        })?;
    if accepts(&connection, timeout) {
        Ok(Arc::new(connection))
    } else {
        Err(Unlinked::NotAccepted)
    }
}
