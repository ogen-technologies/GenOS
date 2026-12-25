//! SIP client transactions over an admitted resident UDP channel.
//!
//! The caller exclusively polls the shared network owner. This adapter handles
//! one SIP response and at most one retransmission per invocation; it does not
//! drain network queues, poll hardware or keep a second network stack.

use crate::{
    Error,
    sip::{Message, StartLine, Transport},
    transaction::{Action, ClientTransaction, Key, State},
};
use gen_hal::services::NetworkDevice;
use gen_network::resident::{Channel, DATAGRAM_BYTES, DatagramOwner, Error as NetworkError};
use zeroize::Zeroize;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Failure {
    Signaling(Error),
    Network(NetworkError),
}

pub struct Exchange {
    channel: Channel,
    transaction: ClientTransaction,
    request: [u8; DATAGRAM_BYTES],
    length: usize,
    retry_pending: bool,
    fault: Option<NetworkError>,
    signaling_fault: Option<Error>,
}
impl Exchange {
    /// Only use an exclusively assigned channel whose peer and system authority
    /// were admitted by the trusted owner. Messages above the resident UDP limit
    /// require TCP. A shared SIP socket needs a dispatcher above this primitive.
    pub fn send<D: NetworkDevice>(
        owner: &mut DatagramOwner<D>,
        channel: Channel,
        generation: u64,
        key: Key,
        request: &[u8],
        now_ms: u64,
    ) -> Result<Self, Failure> {
        if request.len() > DATAGRAM_BYTES {
            return Err(Failure::Signaling(Error::Capacity));
        }
        let message = Message::datagram(request).map_err(Failure::Signaling)?;
        if !matches!(message.start, StartLine::Request { .. })
            || !key.matches(&message).map_err(Failure::Signaling)?
        {
            return Err(Failure::Signaling(Error::Syntax));
        }
        // Validate time/identity before handing a packet to the transport.
        let transaction = ClientTransaction::sent(key, generation, Transport::Datagram, now_ms)
            .map_err(Failure::Signaling)?;
        let mut exchange = Self {
            channel,
            transaction,
            request: [0; DATAGRAM_BYTES],
            length: request.len(),
            retry_pending: false,
            fault: None,
            signaling_fault: None,
        };
        exchange.request[..request.len()].copy_from_slice(request);
        owner
            .send(channel, request, now_ms)
            .map_err(Failure::Network)?;
        Ok(exchange)
    }
    pub const fn state(&self) -> State {
        self.transaction.state()
    }
    pub const fn transport_fault(&self) -> Option<NetworkError> {
        self.fault
    }
    pub const fn signaling_fault(&self) -> Option<Error> {
        self.signaling_fault
    }
    pub fn deadline(&self) -> Option<u64> {
        self.transaction.deadline()
    }
    pub fn cancel(&mut self) -> Result<crate::transaction::Cancel, Error> {
        self.transaction.cancel()
    }

    /// `scratch` belongs to the service and is scrubbed after each response.
    /// Malformed/unmatched responses do not complete or replay the operation.
    pub fn poll<D: NetworkDevice>(
        &mut self,
        owner: &mut DatagramOwner<D>,
        generation: u64,
        now_ms: u64,
        scratch: &mut [u8; DATAGRAM_BYTES],
    ) -> Result<Action, Failure> {
        if generation != self.transaction.generation() {
            return Err(Failure::Signaling(Error::Stale));
        }
        if self.transaction.state() == State::Terminated {
            return Ok(Action::None);
        }
        let received = match owner.receive(self.channel, scratch, now_ms) {
            Ok(received) => received,
            Err(error) => return Ok(self.lost(error)),
        };
        if let Some(length) = received {
            let result = (|| {
                let message = Message::datagram(&scratch[..length])?;
                self.transaction.response(&message, generation, now_ms)
            })();
            scratch[..length].zeroize();
            match result {
                Ok(action) => {
                    if matches!(
                        self.transaction.state(),
                        State::Completed | State::Accepted | State::Terminated
                    ) {
                        self.retry_pending = false;
                        self.request.zeroize();
                        self.length = 0;
                    }
                    return Ok(action);
                }
                Err(Error::Stale) => {} // unsolicited/unmatched packet
                // A corrupt peer must not starve deadlines by continuously
                // making the decoder return early. Retain a bounded diagnostic
                // and service the same transaction timers below.
                Err(error) => self.signaling_fault = Some(error),
            }
        }
        let action = self
            .transaction
            .poll(generation, now_ms)
            .map_err(Failure::Signaling)?;
        if action == Action::Retransmit {
            self.retry_pending = true;
        }
        if self.transaction.state() == State::Terminated {
            self.retry_pending = false;
            self.request.zeroize();
            self.length = 0;
        }
        if self.retry_pending {
            match owner.send(self.channel, &self.request[..self.length], now_ms) {
                Ok(()) => self.retry_pending = false,
                Err(NetworkError::Capacity) => {} // bounded backpressure, retain the same bytes
                Err(error) => return Ok(self.lost(error)),
            }
        }
        Ok(action)
    }
    /// Revokes this transaction. The owner must also close its exclusive channel
    /// to discard transport-queued packets and release the socket admission.
    pub fn revoke(&mut self) {
        self.transaction.revoke();
        self.request.zeroize();
        self.length = 0;
        self.retry_pending = false;
    }
    fn lost(&mut self, error: NetworkError) -> Action {
        self.fault = Some(error);
        let outcome = self.transaction.transport_lost();
        self.request.zeroize();
        self.length = 0;
        self.retry_pending = false;
        outcome
    }
}
impl Drop for Exchange {
    fn drop(&mut self) {
        self.revoke();
    }
}
