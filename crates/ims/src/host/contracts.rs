//! Injected, nonblocking hardware owners. Configuration is never an observation.
use super::Bearer;
use gen_hal::services::NetworkDevice;
use gen_telephony::service::{Command, Ticket};
use gen_telephony::uicc::Apdu;
use gen_telephony::{Error, SimKind, SimState, SubscriptionId, SubscriptionIdentity};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Card {
    pub subscription: SubscriptionId,
    pub modem_epoch: u64,
    /// Changes after removal, channel reset, selection or reassignment.
    pub card_epoch: u64,
    /// Logical channel already selected for the observed USIM/ISIM application.
    pub channel: u8,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct CardTicket {
    pub card: Card,
    pub operation: u64,
}
pub struct CardReply {
    pub ticket: CardTicket,
    pub length: usize,
}
/// All APDU responses, including status words, come from the selected card.
/// `Err` from begin guarantees no command was sent. Cancel invalidates queued
/// replies and erases buffers; a canceled operation must never be redelivered.
pub trait Uicc {
    fn begin(&mut self, ticket: CardTicket, apdu: &Apdu, deadline_ms: u64) -> Result<(), Error>;
    fn poll(&mut self, output: &mut [u8]) -> Result<Option<CardReply>, Error>;
    fn cancel(&mut self, ticket: CardTicket);
    fn revoke(&mut self, modem_epoch: u64) -> Result<(), Error>;
}
pub struct Observation {
    pub card: Card,
    pub kind: SimKind,
    pub sim: SimState,
    pub radio_enabled: bool,
    pub roaming: bool,
    pub identity: SubscriptionIdentity,
}
pub enum AccessEvent<D: NetworkDevice> {
    /// Result of actual PDP activation, address/PCSCF discovery and card query.
    Ready {
        ticket: Ticket,
        observation: Observation,
        bearer: Bearer<D>,
    },
    Completed {
        ticket: Ticket,
        result: Result<(), Error>,
    },
    Lost {
        subscription: SubscriptionId,
        modem_epoch: u64,
    },
}
/// Exclusive modem/PDP owner. Query requests observation and, when radio/SIM
/// allow it, an IMS bearer. SetRadio changes hardware through this owner. It
/// must reject unsupported commands before side effects, and report observed
/// results with the exact ticket. No UI or implicit synthetic registration.
pub trait Pdp {
    type Device: NetworkDevice;
    fn submit(&mut self, command: Command) -> Result<(), Error>;
    fn poll(&mut self) -> Option<AccessEvent<Self::Device>>;
    fn revoke(&mut self, modem_epoch: u64) -> Result<(), Error>;
    fn set_time(&mut self, now_ms: u64);
    fn next_deadline_ms(&self) -> Option<u64>;
    /// Physical SIM discovery before the telephony owner assigns its opaque ID.
    fn observed_kind(&mut self) -> Result<SimKind, Error>;
    fn bind_subscription(
        &mut self,
        kind: SimKind,
        id: SubscriptionId,
        epoch: u64,
    ) -> Result<(), Error>;
    fn begin_reinitialize(&mut self, _epoch: u64) -> Result<(), Error> {
        Err(Error::Unsupported)
    }
    fn poll_reinitialize(&mut self) -> Result<bool, Error> {
        Err(Error::Unsupported)
    }
}

/// Media admission describes actual negotiated, isolated codec resources. A
/// supported codec name in a carrier profile does not create this capability.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Codec {
    Pcmu,
    Pcma,
    AmrNb,
    AmrWb,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct MediaFormat {
    pub codec: Codec,
    pub clock_hz: u32,
    pub payload: u8,
    pub packet_ms: u16,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct MediaCapabilities {
    pub generation: u64,
    pub formats: [Option<MediaFormat>; 4],
    pub telephone_events: Option<u8>,
    pub max_sessions: u8,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct MediaTicket {
    pub generation: u64,
    pub dialog: u64,
    pub operation: u64,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum MediaOperation {
    Prepare {
        format: MediaFormat,
    },
    Start {
        peer: gen_network::resident::Endpoint,
    },
    Hold(bool),
    TelephoneEvent {
        event: u8,
        duration_ms: u16,
    },
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum MediaEvent {
    Prepared {
        ticket: MediaTicket,
        local: gen_network::resident::Endpoint,
    },
    Completed {
        ticket: MediaTicket,
        result: Result<(), Error>,
    },
    Lost {
        generation: u64,
    },
}
/// Must compose the HAL audio Owner and isolated codec worker. Revocation is
/// priority control and disables publication synchronously, even if teardown
/// completes later; it cannot depend on a congested ordinary command queue.
pub trait Media {
    fn capabilities(&self) -> MediaCapabilities;
    fn submit(&mut self, ticket: MediaTicket, operation: MediaOperation) -> Result<(), Error>;
    fn poll(&mut self) -> Option<MediaEvent>;
    fn revoke(&mut self, generation: u64) -> Result<(), Error>;
    /// Earliest required media wakeup (including priority teardown), in the
    /// same monotone millisecond domain as the admitted PDP owner.
    fn next_deadline_ms(&self) -> Option<u64> {
        None
    }
}

/// Explicit absent media adapter; it never advertises a working codec/device.
pub struct UnavailableMedia;
impl Media for UnavailableMedia {
    fn capabilities(&self) -> MediaCapabilities {
        MediaCapabilities {
            generation: 0,
            formats: [None; 4],
            telephone_events: None,
            max_sessions: 0,
        }
    }
    fn submit(&mut self, _: MediaTicket, _: MediaOperation) -> Result<(), Error> {
        Err(Error::Unsupported)
    }
    fn poll(&mut self) -> Option<MediaEvent> {
        None
    }
    fn revoke(&mut self, _: u64) -> Result<(), Error> {
        Ok(())
    }
}

/// Installs the actual PDP network handle. The supervisor calls this only for a
/// current Ready observation; the same handle is revoked with that bearer.
pub trait NetworkMedia<D: NetworkDevice>: Media {
    fn attach(&mut self, access: super::media::MediaAccess<D>) -> Result<(), Error>;
}
impl<D: NetworkDevice> NetworkMedia<D> for UnavailableMedia {
    fn attach(&mut self, _: super::media::MediaAccess<D>) -> Result<(), Error> {
        Ok(())
    }
}
