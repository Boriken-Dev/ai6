//! The messages of the link a Station holds open to Universal Exports.
//!
//! One link per Station, proved by the key the Station enrolled. Every message on it is a
//! guatiao value in guatiao's wire form ([`encode`], [`decode`]); a terminal frame or a control
//! frame is a bytes field of its message, carried as it is. `diptel/1` carries what a Run
//! publishes, numbered as the HTTP routes number it, so a Station that falls back to HTTP, or
//! reconnects, replays the same events and the gateway tells a repeat by the same answers.
//! `orders/1`, opened by the gateway, carries what the gateway asks of the Station: each message
//! is a [`Handed`] order and each answer a [`Done`].
//!
//! A Station's Bohío node holds a link of its own, dialled on [`NODE_LINK_PATH`] and proved by the
//! node's key. On it the gateway opens [`BOHIO_NODE`] streams, each joined to one a Station or a
//! person opened with a [`Reach`]: the Bohío proof and everything after it run from end to end, so
//! the gateway carries sealed records it cannot read.

use ai6_diptel::station::{ControlReport, LifecycleReport, RunRegistered};
use guatiao::value::wire::{decode_as, to_bytes_of};
use guatiao::{Bytes, FromValue, FromWalk, Schema, ToValue, Walk};
use serde::{Deserialize, Serialize};

use super::RunRegistration;
use crate::directorates::registry::accounts::AccountRef;

/// The link stream token a Station opens to publish Runs.
pub const DIPTEL: &str = "diptel/1";

/// The link stream token the gateway opens to give a Station its controls and its Runs' terminal
/// input.
pub const ORDERS: &str = "orders/1";

/// The route a Station enrols its link key on (`POST`, under `/v1/station/`, so it is proved as
/// every Station route is), relative to the gateway's origin.
pub const ENROLMENT_PATH: &str = "v1/station/link";

/// The route the link itself is dialled on, relative to the gateway's origin. It carries its
/// own proof, so it is outside `/v1/station/`.
pub const LINK_PATH: &str = "v1/links/station";

/// The route that answers a [`LinkDocument`] (`GET`), relative to the gateway's origin.
pub const DOCUMENT_PATH: &str = "v1/links";

/// The link stream token a Station or a person opens, with a [`Reach`], to be joined to a Station's
/// node, and the gateway opens, with a [`Relayed`], on that node's link. What passes on it is a
/// Bohío link of its own.
pub const BOHIO_NODE: &str = "bohio-node/1";

/// The route a Station's node dials its link on, relative to the gateway's origin. The link is
/// proved by the node's key.
pub const NODE_LINK_PATH: &str = "v1/links/node";

/// The route that answers a node whom to expect on its link (`GET`): an [`Offer`] as a guatiao
/// value. A node's key is known from its Station's signed node record, so nothing is enrolled.
pub const NODE_OFFER_PATH: &str = "v1/links/node/offer";

/// The media type of a body that is a guatiao value in its wire form.
pub const GUATIAO_MEDIA_TYPE: &str = "application/vnd.ai6.guatiao";

/// What a Station says to enrol its link key: `peer` is the key's ID, `sha256:` and hex.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Enrolment {
    /// The Station the key is for.
    pub station: String,
    /// The link key's peer ID.
    pub peer: String,
}

/// What the gateway answers an enrolment, and a node that asks at [`NODE_OFFER_PATH`]: whom to dial
/// and whom to expect.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToValue, FromValue, Schema)]
#[serde(deny_unknown_fields)]
#[map(deny_unknown_fields)]
pub struct Offer {
    /// The gateway's link key, which the Station pins: the proof alone says who answers.
    pub peer: String,
    /// The path of the link, relative to the origin enrolled at.
    pub path: String,
    /// The longest message the link carries.
    pub max_message: usize,
}

/// One way to reach the gateway's link.
#[derive(Debug, Clone, PartialEq, Eq, ToValue, FromValue, Schema)]
#[map(tag = "kind", rename_all = "snake_case")]
pub enum Transport {
    /// A WebSocket on the origin the gateway is served at: always offered.
    WebSocket,
    /// WebTransport on the UDP `port` of the origin's host: offered when the gateway listens for it.
    WebTransport {
        /// The UDP port, on the host the origin names.
        port: u16,
    },
}

/// How a gateway's link can be dialled: the transports it offers, most preferred first. A
/// gateway answers it at [`DOCUMENT_PATH`] as a guatiao value.
#[derive(Debug, Clone, PartialEq, Eq, ToValue, FromValue, Schema)]
#[map(deny_unknown_fields)]
pub struct LinkDocument {
    /// What the gateway offers, most preferred first.
    pub transports: Vec<Transport>,
}

/// The first sealed message of a link: which Station this is.
#[derive(Debug, Clone, PartialEq, Eq, ToValue, FromValue, Schema)]
#[map(deny_unknown_fields)]
pub struct Hello {
    /// The Station. The gateway checks it against the key that proved the link.
    pub station: String,
    /// Whether this is the first link of this Station process: what the gateway handed it before
    /// and never heard about is handed to it again.
    pub fresh: bool,
}

/// The first sealed message of a node's link: whose node this is.
#[derive(Debug, Clone, PartialEq, Eq, ToValue, FromValue, Schema)]
#[map(deny_unknown_fields)]
pub struct NodeHello {
    /// The Station. The gateway checks its signed node record against the key that proved the link.
    pub station: String,
}

/// What a [`BOHIO_NODE`] stream is opened with by whoever asks for a node.
#[derive(Debug, Clone, PartialEq, Eq, ToValue, FromValue, Schema)]
#[map(deny_unknown_fields)]
pub struct Reach {
    /// The Station whose node is asked for.
    pub station: String,
}

/// What the gateway opens a [`BOHIO_NODE`] stream on a node's link with: who is at the other end, as
/// the gateway knows them. The node decides by the key its peer proves, never by this.
#[derive(Debug, Clone, PartialEq, Eq, ToValue, FromValue, Schema)]
#[map(deny_unknown_fields)]
pub struct Relayed {
    /// `station:<id>` or `person:<id>`.
    pub opener: String,
    /// The address the opener's link came from, as `ADDRESS:PORT`; the port is 0 when a front proxy
    /// named the address.
    pub address: Option<String>,
}

/// The gateway's answer to a [`Hello`] or a [`NodeHello`] it accepts; a gateway that refuses closes
/// the link instead.
#[derive(Debug, Clone, PartialEq, Eq, ToValue, FromValue, Schema)]
#[map(deny_unknown_fields)]
pub struct Welcome {
    /// The longest message the link carries.
    pub max_message: usize,
}

/// What a Station publishes on a `diptel/1` stream, one request at a time.
#[derive(Debug, Clone, PartialEq, ToValue, FromValue, Schema)]
#[map(tag = "op", rename_all = "snake_case")]
#[allow(clippy::large_enum_variant)]
pub enum Publish {
    /// Registers a Run, as `POST /v1/station/runs` does.
    Register(RunRegistration),
    /// A lifecycle event, as `POST /v1/station/runs/{run_id}/lifecycle/{sequence}` does.
    Lifecycle {
        /// The Run.
        run_id: String,
        /// The event's sequence.
        sequence: u64,
        /// The state.
        report: LifecycleReport,
    },
    /// Terminal output, as `POST /v1/station/runs/{run_id}/terminal/{sequence}` does.
    Terminal {
        /// The Run.
        run_id: String,
        /// The event's sequence.
        sequence: u64,
        /// The event's bytes, as the Run wrote them.
        frame: Bytes,
    },
    /// The size of a Run's terminal, as `POST /v1/station/runs/{run_id}/size/{columns}/{rows}`
    /// does. A gateway that does not know it answers 400 and keeps the link.
    Size {
        /// The Run.
        run_id: String,
        /// Its width, in characters.
        columns: u16,
        /// Its height, in lines.
        rows: u16,
    },
    /// The Station sealed a newer revision of an account's login: the gateway tells the other Stations that hold it
    /// ([`Order::LoginMoved`]). There is no HTTP route for it: a Station without a link leaves it to their polls. A
    /// gateway that does not know it answers 400 and keeps the link.
    LoginMoved(AccountRef),
}

/// The gateway's answer to one [`Publish`]. `status` is the status the HTTP route answers, so a
/// Station reads both paths one way: 201 or 202 took it, 404 the Run is unknown, 409 a sequence
/// at or past this one is held, 413 it is too large.
#[derive(Debug, Clone, PartialEq, Eq, ToValue, FromValue, Schema)]
#[map(deny_unknown_fields)]
pub struct Reply {
    /// The status the route would answer.
    pub status: u16,
    /// What a registration answers.
    pub registered: Option<RunRegistered>,
}

/// What the gateway orders a Station on `orders/1`.
#[derive(Debug, Clone, PartialEq, Eq, ToValue, FromValue, Schema)]
#[map(tag = "order", rename_all = "snake_case")]
pub enum Order {
    /// An operator's control for a Mission; the frame is its control frame.
    Control,
    /// Terminal input for a Run; the frame is its input frame.
    Input {
        /// The Operation that owns the Mission.
        operation_id: String,
        /// The Mission.
        mission_id: String,
        /// The Run.
        run_id: String,
    },
    /// Another Station sealed a newer revision of this account's login; the frame is empty. A Station that keeps homes
    /// of it takes the revision now and not at its next poll.
    LoginMoved(AccountRef),
}

/// One message of an `orders/1` stream: an [`Order`] and the guatiao frame it carries.
#[derive(Debug, Clone, PartialEq, Eq, ToValue, FromValue, Schema)]
#[map(deny_unknown_fields)]
pub struct Handed {
    /// What the Station is asked to do.
    pub order: Order,
    /// The control or input frame, as it is.
    pub frame: Bytes,
}

/// How a Station answers an [`Order`].
#[derive(Debug, Clone, PartialEq, Eq, ToValue, FromValue, Schema)]
#[map(tag = "done", rename_all = "snake_case")]
pub enum Done {
    /// What the Station did with a control.
    Control(ControlReport),
    /// An input the Station handed to its Run, or had no Run for.
    Input {
        /// Whether a terminal of the Station took it.
        taken: bool,
    },
    /// The Station looked at its homes for the login that moved.
    LoginMoved,
}

/// A message in guatiao's wire form, which is what every message of the link is sent as.
///
/// # Errors
///
/// The value cannot be written (it nests deeper than guatiao allows).
pub fn encode<T: Walk>(message: &T) -> Result<Vec<u8>, guatiao::ValueError> {
    to_bytes_of(message)
}

/// The message a guatiao wire body holds; `None` when it is not a `T`.
#[must_use]
pub fn decode<T: FromWalk>(bytes: &[u8]) -> Option<T> {
    decode_as(bytes).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn registration() -> RunRegistration {
        RunRegistration {
            operation_id: "G".to_owned(),
            mission_id: "m".to_owned(),
            run_id: "r".to_owned(),
            mission: None,
            station: Some("hq".to_owned()),
        }
    }

    fn round<T: Walk + FromWalk + PartialEq + std::fmt::Debug>(message: &T) {
        let bytes = encode(message).unwrap();
        assert_eq!(decode::<T>(&bytes).as_ref(), Some(message));
    }

    fn contains(haystack: &[u8], needle: &[u8]) -> bool {
        haystack
            .windows(needle.len())
            .any(|window| window == needle)
    }

    #[test]
    fn every_message_of_the_link_is_read_back_from_its_wire_form() {
        round(&Hello {
            station: "hq".to_owned(),
            fresh: true,
        });
        round(&Welcome {
            max_message: 1 << 20,
        });
        round(&Publish::Register(registration()));
        round(&Publish::Size {
            run_id: "run-a".to_owned(),
            columns: 100,
            rows: 30,
        });
        round(&Publish::Lifecycle {
            run_id: "r".to_owned(),
            sequence: 3,
            report: LifecycleReport::new("G", "m", "running", None),
        });
        round(&Publish::Terminal {
            run_id: "r".to_owned(),
            sequence: 4,
            frame: Bytes(vec![0, 255, 7]),
        });
        round(&Reply {
            status: 201,
            registered: Some(RunRegistered::new(5, Some(4096))),
        });
        round(&Reply {
            status: 409,
            registered: None,
        });
        round(&Handed {
            order: Order::Input {
                operation_id: "G".to_owned(),
                mission_id: "m".to_owned(),
                run_id: "r".to_owned(),
            },
            frame: Bytes(vec![1, 2, 3]),
        });
        round(&Done::Control(ControlReport::new(
            "hq",
            "rejected",
            None,
            Some("not now".to_owned()),
        )));
        round(&Done::Input { taken: true });
        round(&Publish::LoginMoved(AccountRef::new("claude", "work")));
        round(&Handed {
            order: Order::LoginMoved(AccountRef::new("claude", "work")),
            frame: Bytes(Vec::new()),
        });
        round(&Done::LoginMoved);
        round(&LinkDocument {
            transports: vec![Transport::WebTransport { port: 4433 }, Transport::WebSocket],
        });
        round(&Offer {
            peer: "sha256:00".to_owned(),
            path: NODE_LINK_PATH.to_owned(),
            max_message: 1 << 20,
        });
        round(&NodeHello {
            station: "worker".to_owned(),
        });
        round(&Reach {
            station: "worker".to_owned(),
        });
        round(&Relayed {
            opener: "station:hq".to_owned(),
            address: Some("192.0.2.7:0".to_owned()),
        });
        round(&Relayed {
            opener: "person:ada".to_owned(),
            address: None,
        });
    }

    #[test]
    fn a_terminal_frame_is_carried_as_its_own_bytes() {
        let frame: Vec<u8> = (0..=255).collect();
        let message = encode(&Publish::Terminal {
            run_id: "run-1".to_owned(),
            sequence: 7,
            frame: Bytes(frame.clone()),
        })
        .unwrap();
        assert!(
            contains(&message, &frame),
            "the frame is in the message as it is, not text made from it"
        );
        assert!(
            message.len() < frame.len() + 64,
            "and nothing is spent on a text form"
        );
        let Some(Publish::Terminal { frame: read, .. }) = decode(&message) else {
            panic!("a terminal publish")
        };
        assert_eq!(read.0, frame);
    }

    #[test]
    fn an_order_carries_its_frame_as_its_own_bytes() {
        let frame: Vec<u8> = (0..=255).rev().collect();
        let message = encode(&Handed {
            order: Order::Control,
            frame: Bytes(frame.clone()),
        })
        .unwrap();
        assert!(contains(&message, &frame));
        assert!(message.len() < frame.len() + 64);
    }

    #[test]
    fn bytes_that_are_not_a_message_are_not_read() {
        assert!(decode::<Publish>(b"").is_none());
        assert!(decode::<Publish>(br#"{"op":"terminal"}"#).is_none());
        let welcome = encode(&Welcome { max_message: 9 }).unwrap();
        assert!(
            decode::<Hello>(&welcome).is_none(),
            "a message of another kind is refused"
        );
        let node = encode(&NodeHello {
            station: "worker".to_owned(),
        })
        .unwrap();
        assert!(
            decode::<Hello>(&node).is_none(),
            "a node's hello is not a Station's"
        );
        let station = encode(&Hello {
            station: "worker".to_owned(),
            fresh: false,
        })
        .unwrap();
        assert!(
            decode::<NodeHello>(&station).is_none(),
            "a Station's hello is not a node's"
        );
    }
}
