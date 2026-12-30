// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! A stream of a made node's link that keeps the node in use for as long as it is open.

use std::sync::Arc;
use std::time::Duration;

use cabuya::mux::{CloseReason, EndSignal, LinkStream, StreamEnd, StreamLife};
use coqui_transport::{Capabilities, Channel, Datagrams, Failure};

use super::Living;

/// A stream of `node`'s link. The one that carries the calls stays open between them, so it does not hold the node
/// itself: what passes over it does.
pub(super) struct Used {
    stream: Box<dyn LinkStream>,
    node: Arc<Living>,
    holds: bool,
}

impl Used {
    /// `stream` of `node`, which [`Living::taken`] has counted when it `holds` the node.
    pub(super) fn new(stream: Box<dyn LinkStream>, node: Arc<Living>, holds: bool) -> Self {
        Self {
            stream,
            node,
            holds,
        }
    }
}

impl Drop for Used {
    fn drop(&mut self) {
        if self.holds {
            self.node.given_back();
        }
    }
}

impl Channel for Used {
    fn send(&self, message: &[u8]) -> Result<(), Failure> {
        self.node.touch();
        self.stream.send(message)
    }

    fn receive(&self, timeout: Option<Duration>) -> Result<Option<Vec<u8>>, Failure> {
        let received = self.stream.receive(timeout);
        if matches!(received, Ok(Some(_))) {
            self.node.touch();
        }
        received
    }

    fn close(&self) {
        self.stream.close();
    }

    fn wake(&self) {
        self.stream.wake();
    }

    fn unwake(&self) {
        self.stream.unwake();
    }

    fn can_wake(&self) -> bool {
        self.stream.can_wake()
    }

    fn set_max_message(&self, bytes: usize) {
        self.stream.set_max_message(bytes);
    }

    fn set_max_receive(&self, bytes: usize) {
        self.stream.set_max_receive(bytes);
    }

    fn set_max_receive_after(&self, messages: usize, bytes: usize) -> Result<(), Failure> {
        self.stream.set_max_receive_after(messages, bytes)
    }

    fn set_pending(&self, messages: usize) -> Result<(), Failure> {
        self.stream.set_pending(messages)
    }

    fn set_max_send(&self, bytes: usize) {
        self.stream.set_max_send(bytes);
    }

    fn send_timeout(&self, message: &[u8], timeout: Option<Duration>) -> Result<(), Failure> {
        self.node.touch();
        self.stream.send_timeout(message, timeout)
    }

    fn datagrams(&self) -> Option<&dyn Datagrams> {
        self.stream.datagrams()
    }

    fn peer_certificates(&self) -> Option<&[Vec<u8>]> {
        self.stream.peer_certificates()
    }

    fn capabilities(&self) -> Capabilities {
        self.stream.capabilities()
    }

    fn is_closed(&self) -> bool {
        self.stream.is_closed()
    }
}

impl LinkStream for Used {
    fn life(&self) -> StreamLife {
        self.stream.life()
    }

    fn finish(&self) -> Result<(), Failure> {
        self.stream.finish()
    }

    fn finished_by_peer(&self) -> bool {
        self.stream.finished_by_peer()
    }

    fn grant(&self, bytes: u32) -> Result<u32, Failure> {
        self.stream.grant(bytes)
    }

    fn pack_from(&self, least: Option<usize>) {
        self.stream.pack_from(least);
    }

    fn close_with(&self, reason: CloseReason, text: &str) {
        self.stream.close_with(reason, text);
    }

    fn end(&self) -> Option<StreamEnd> {
        self.stream.end()
    }

    fn end_signal(&self) -> Result<EndSignal, Failure> {
        self.stream.end_signal()
    }

    fn closed_here(&self) -> Option<(CloseReason, String)> {
        self.stream.closed_here()
    }

    fn frame_over_limit(&self) -> Option<cabuya::Error> {
        self.stream.frame_over_limit()
    }

    fn send_within(&self, message: &[u8], wait: Duration) -> Result<(), Failure> {
        self.node.touch();
        self.stream.send_within(message, wait)
    }
}
