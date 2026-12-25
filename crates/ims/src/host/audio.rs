//! SIP/media composition on the admitted PDP. Reserving an RTP endpoint never
//! opens a microphone. Only Start (after the caller's consent/SIP admission)
//! creates audio and codec owners; completion waits for observed audio readiness.
use super::{
    contracts::{
        Codec as Encoding, Media, MediaCapabilities, MediaEvent, MediaFormat, MediaOperation,
        MediaTicket, NetworkMedia,
    },
    media::{MediaAccess, RtpTransport},
};
use gen_hal::{
    audio::{Device, Failure, Route, SampleRate},
    services::{EntropySource, NetworkDevice},
};
use gen_media::voice::{self, Codec, PeerBinding, Pipeline};
use gen_network::resident::Endpoint;
use gen_telephony::Error;

/// Implementations describe already admitted resources. Native codecs, when
/// supplied, remain behind the isolated worker contract; no native library is
/// loaded by this adapter. open/revoke must return without waiting for hardware.
pub trait Factory {
    type Audio: Device;
    type Codec: Codec;
    fn capabilities(&self) -> MediaCapabilities;
    fn open(&mut self, format: MediaFormat) -> Result<(Self::Audio, Self::Codec, Route), Error>;
    fn revoke(&mut self);
}
type Voice<D, F> = Pipeline<<F as Factory>::Audio, <F as Factory>::Codec, RtpTransport<D>>;
struct Reserved<D: NetworkDevice> {
    transport: RtpTransport<D>,
    format: MediaFormat,
    ssrc: u32,
    sequence: u16,
    timestamp: u32,
}
#[derive(Clone, Copy)]
enum Action {
    Start,
    Hold(bool),
    Event {
        code: u8,
        start: u64,
        duration: u64,
        timestamp: u32,
        next: u64,
        sent: bool,
        ends: u8,
    },
}
#[derive(Clone, Copy)]
struct Pending {
    ticket: MediaTicket,
    action: Action,
    deadline: u64,
}

/// A single negotiated voice session. Owners are retained through Stop
/// acknowledgement; a subsequent call cannot reuse pending DMA/codec buffers.
pub struct Adapter<D: NetworkDevice, F: Factory, E: EntropySource> {
    factory: F,
    entropy: E,
    access: Option<MediaAccess<D>>,
    reserved: Option<Reserved<D>>,
    voice: Option<Voice<D, F>>,
    pending: Option<Pending>,
    event: Option<MediaEvent>,
    dialog: Option<u64>,
    generation: u64,
    operation: u64,
    last_now: u64,
    clock: fn() -> u64,
    quarantined: bool,
}
impl<D: NetworkDevice, F: Factory, E: EntropySource> Adapter<D, F, E> {
    pub fn new(factory: F, entropy: E, clock: fn() -> u64) -> Self {
        Self {
            factory,
            entropy,
            access: None,
            reserved: None,
            voice: None,
            pending: None,
            event: None,
            dialog: None,
            generation: 0,
            operation: 0,
            last_now: 0,
            clock,
            quarantined: false,
        }
    }
    fn now(&self) -> Result<u64, Error> {
        self.access.as_ref().ok_or(Error::Unavailable)?.now_us()?;
        Ok((self.clock)())
    }
    fn stop(&mut self) {
        self.pending = None;
        self.event = None;
        self.reserved = None;
        self.factory.revoke();
        if let Some(voice) = self.voice.as_mut() {
            if !matches!(
                voice.phase(),
                voice::Phase::Stopping | voice::Phase::Stopped | voice::Phase::Failed
            ) {
                let _ = voice.revoke(self.last_now);
            }
        } else {
            self.dialog = None;
        }
    }
    fn lost(&mut self) -> MediaEvent {
        let generation = self.generation;
        self.quarantined = true;
        self.stop();
        MediaEvent::Lost { generation }
    }
    fn prepare(&mut self, ticket: MediaTicket, format: MediaFormat) -> Result<(), Error> {
        let caps = self.capabilities();
        if self.dialog.is_some() || self.voice.is_some() || self.reserved.is_some() {
            return Err(Error::Busy);
        }
        if !caps.formats.contains(&Some(format)) || format.packet_ms != 20 {
            return Err(Error::Unsupported);
        }
        mapped(format)?;
        let access = self.access.as_ref().ok_or(Error::Unavailable)?;
        let mut random = [0; 12];
        self.entropy
            .fill(&mut random)
            .map_err(|_| Error::Unavailable)?;
        let port = 49_152 + u16::from_be_bytes([random[0], random[1]]) % 16_384;
        let transport = access.reserve(port, format, caps.telephone_events)?;
        let local = transport.local_endpoint();
        self.reserved = Some(Reserved {
            transport,
            format,
            ssrc: u32::from_be_bytes(random[2..6].try_into().map_err(|_| Error::Invalid)?),
            sequence: u16::from_be_bytes([random[6], random[7]]),
            timestamp: u32::from_be_bytes(random[8..12].try_into().map_err(|_| Error::Invalid)?),
        });
        self.dialog = Some(ticket.dialog);
        self.operation = ticket.operation;
        self.generation = ticket.generation;
        self.event = Some(MediaEvent::Prepared { ticket, local });
        Ok(())
    }
    fn start(&mut self, ticket: MediaTicket, peer: Endpoint, now: u64) -> Result<(), Error> {
        let r = self.reserved.as_mut().ok_or(Error::Stale)?;
        let format = mapped(r.format)?;
        match r.transport.peer_endpoint() {
            Some(bound) if bound != peer => return Err(Error::Stale),
            Some(_) => {}
            None => r.transport.bind_peer(peer).map_err(convert)?,
        }
        let (audio, codec, route) = self.factory.open(r.format)?;
        // The construction contract rejects before starting an unsupported
        // codec. Both capabilities and the opened worker must agree.
        if !codec.supports(format) {
            return Err(Error::Unsupported);
        }
        let r = self.reserved.take().ok_or(Error::Stale)?;
        let voice = Pipeline::new(
            audio,
            codec,
            r.transport,
            voice::Configuration {
                format,
                route,
                local_ssrc: r.ssrc,
                sequence: r.sequence,
                timestamp: r.timestamp,
                remote_ssrc: None,
                generation: self.generation,
            },
            now,
        )
        .map_err(convert)?;
        self.voice = Some(voice);
        self.pending = Some(Pending {
            ticket,
            action: Action::Start,
            deadline: now.checked_add(2_000_000).ok_or(Error::Exhausted)?,
        });
        Ok(())
    }
    fn progress(&mut self, mut p: Pending, now: u64) -> Result<Option<Pending>, Error> {
        if now >= p.deadline {
            return Err(Error::Timeout);
        }
        let v = self.voice.as_mut().ok_or(Error::Stale)?;
        match &mut p.action {
            Action::Start => {
                if v.phase() == voice::Phase::Prepared {
                    v.activate(now).map_err(convert)?;
                    return Ok(None);
                }
            }
            Action::Hold(held) => {
                if v.hold_complete(*held) {
                    return Ok(None);
                }
            }
            Action::Event {
                code,
                start,
                duration,
                timestamp,
                next,
                sent,
                ends,
            } => {
                if now < *next {
                    return Ok(Some(p));
                }
                let elapsed = now.saturating_sub(*start).min(*duration);
                let end = elapsed >= *duration;
                let ticks = elapsed * u64::from(v.configuration().format.rate.hz()) / 1_000_000;
                let event = gen_media::dtmf::Event {
                    code: *code,
                    end,
                    volume: 10,
                    duration: u16::try_from(ticks.max(1)).map_err(|_| Error::Invalid)?,
                };
                let payload = self
                    .factory
                    .capabilities()
                    .telephone_events
                    .ok_or(Error::Unsupported)?;
                match v.send_telephone_event(payload, *timestamp, !*sent, event, now) {
                    Ok(()) => {
                        *sent = true;
                        if end {
                            *ends += 1;
                        }
                        if *ends == 3 {
                            return Ok(None);
                        }
                        *next = now.checked_add(20_000).ok_or(Error::Exhausted)?;
                    }
                    Err(Failure::Busy) => *next = now.checked_add(2_000).ok_or(Error::Exhausted)?,
                    Err(e) => return Err(convert(e)),
                }
            }
        }
        Ok(Some(p))
    }
}
fn mapped(format: MediaFormat) -> Result<voice::Format, Error> {
    let (encoding, rate) = match format.codec {
        Encoding::Pcmu => (voice::Encoding::Pcmu, SampleRate::Narrow),
        Encoding::Pcma => (voice::Encoding::Pcma, SampleRate::Narrow),
        Encoding::AmrNb => (voice::Encoding::AmrNb, SampleRate::Narrow),
        Encoding::AmrWb => (voice::Encoding::AmrWb, SampleRate::Wide),
    };
    let value = voice::Format {
        encoding,
        rate,
        payload_type: format.payload,
    };
    if !value.valid() || format.clock_hz != rate.hz() || format.packet_ms != 20 {
        return Err(Error::Unsupported);
    }
    Ok(value)
}
fn convert(error: Failure) -> Error {
    match error {
        Failure::Busy => Error::Busy,
        Failure::Unsupported => Error::Unsupported,
        Failure::Invalid => Error::Invalid,
        Failure::Stale => Error::Stale,
        Failure::Timeout => Error::Timeout,
        Failure::Revoked => Error::Forbidden,
        Failure::ClockRollback => Error::Invalid,
        Failure::Capacity => Error::Exhausted,
        Failure::Transport => Error::OutcomeUnknown,
        Failure::Unavailable => Error::Unavailable,
    }
}
impl<D: NetworkDevice, F: Factory, E: EntropySource> Media for Adapter<D, F, E> {
    fn capabilities(&self) -> MediaCapabilities {
        let mut c = self.factory.capabilities();
        // Hardware/codec capability is discoverable before a PDP exists.
        // Actual Prepare/Start still require current MediaAccess and SDP.
        if c.generation == 0 || self.quarantined {
            c.max_sessions = 0;
            c.formats = [None; 4];
            c.telephone_events = None;
        }
        c.max_sessions = c.max_sessions.min(1);
        for f in &mut c.formats {
            if f.is_some_and(|f| mapped(f).is_err()) {
                *f = None;
            }
        }
        if c.formats.iter().all(Option::is_none) {
            c.max_sessions = 0;
            c.telephone_events = None;
        }
        c
    }
    fn submit(&mut self, ticket: MediaTicket, operation: MediaOperation) -> Result<(), Error> {
        let caps = self.capabilities();
        if ticket.dialog == 0
            || ticket.operation == 0
            || ticket.generation != caps.generation
            || caps.max_sessions == 0
        {
            return Err(Error::Stale);
        }
        if self.event.is_some() || self.pending.is_some() {
            return Err(Error::Busy);
        }
        let now = self.now()?;
        if now < self.last_now {
            self.quarantined = true;
            self.stop();
            return Err(Error::Stale);
        }
        self.last_now = now;
        if let MediaOperation::Prepare { format } = operation {
            return self.prepare(ticket, format);
        }
        if self.dialog != Some(ticket.dialog)
            || self.generation != ticket.generation
            || ticket.operation <= self.operation
        {
            return Err(Error::Stale);
        }
        match operation {
            MediaOperation::Prepare { .. } => return Err(Error::Invalid),
            MediaOperation::Start { peer } => self.start(ticket, peer, now)?,
            MediaOperation::Hold(held) => {
                self.voice
                    .as_mut()
                    .ok_or(Error::Stale)?
                    .hold(held, now)
                    .map_err(convert)?;
                self.pending = Some(Pending {
                    ticket,
                    action: Action::Hold(held),
                    deadline: now.checked_add(2_000_000).ok_or(Error::Exhausted)?,
                });
            }
            MediaOperation::TelephoneEvent { event, duration_ms } => {
                if event > 15
                    || !(40..=4000).contains(&duration_ms)
                    || caps.telephone_events.is_none()
                {
                    return Err(Error::Unsupported);
                }
                let v = self.voice.as_mut().ok_or(Error::Stale)?;
                let duration = u64::from(duration_ms) * 1000;
                let timestamp = v.rtp_timestamp_at(now).map_err(convert)?;
                self.pending = Some(Pending {
                    ticket,
                    action: Action::Event {
                        code: event,
                        start: now,
                        duration,
                        timestamp,
                        next: now,
                        sent: false,
                        ends: 0,
                    },
                    deadline: now
                        .checked_add(duration + 2_000_000)
                        .ok_or(Error::Exhausted)?,
                });
            }
        }
        self.operation = ticket.operation;
        Ok(())
    }
    fn poll(&mut self) -> Option<MediaEvent> {
        // Hardware teardown must keep progressing when the PDP clock/admission
        // has disappeared. This clock is the independent supervisor clock.
        let now = (self.clock)();
        if !self.quarantined
            && (now < self.last_now
                || (self.dialog.is_some()
                    && self.factory.capabilities().generation != self.generation))
        {
            return Some(self.lost());
        }
        // A fault has already closed publication. Continue observing the one
        // priority Stop even if the clock/generation that triggered it stays
        // invalid; never repeatedly emit Lost or restart its timeout.
        let now = now.max(self.last_now);
        self.last_now = now;
        if self.access.as_ref().is_some_and(|a| a.now_us().is_err()) {
            self.access = None;
            return self.dialog.map(|_| self.lost());
        }
        if let Some(e) = self.event.take() {
            return Some(e);
        }
        if let Some(v) = self.voice.as_mut() {
            if v.poll(now).is_err() {
                if self.quarantined {
                    return None;
                }
                self.quarantined = true;
                return Some(self.lost());
            }
            if v.phase() == voice::Phase::Stopped {
                self.voice = None;
                self.dialog = None;
                return None;
            }
        }
        if let Some(p) = self.pending.take() {
            match self.progress(p, now) {
                Ok(Some(next)) => self.pending = Some(next),
                Ok(None) => {
                    return Some(MediaEvent::Completed {
                        ticket: p.ticket,
                        result: Ok(()),
                    });
                }
                Err(e) => {
                    self.stop();
                    return Some(MediaEvent::Completed {
                        ticket: p.ticket,
                        result: Err(e),
                    });
                }
            }
        }
        None
    }
    fn revoke(&mut self, generation: u64) -> Result<(), Error> {
        if self.generation != 0 && self.generation != generation {
            return Err(Error::Stale);
        }
        self.stop();
        Ok(())
    }
    fn next_deadline_ms(&self) -> Option<u64> {
        if self.event.is_some() {
            return Some(self.last_now / 1000);
        }
        [
            self.voice.as_ref().and_then(|v| v.deadline()),
            self.pending.map(|p| p.deadline),
            self.pending.and_then(|p| match p.action {
                Action::Event { next, .. } => Some(next),
                _ => None,
            }),
        ]
        .into_iter()
        .flatten()
        .min()
        .map(|d| d.div_ceil(1000))
    }
}
impl<D: NetworkDevice, F: Factory, E: EntropySource> NetworkMedia<D> for Adapter<D, F, E> {
    fn attach(&mut self, access: MediaAccess<D>) -> Result<(), Error> {
        if self.quarantined
            || self.voice.is_some()
            || self.reserved.is_some()
            || self.pending.is_some()
        {
            return Err(Error::Busy);
        }
        access.now_us()?;
        let now = (self.clock)();
        if now < self.last_now {
            return Err(Error::Stale);
        }
        self.last_now = now;
        self.access = Some(access);
        Ok(())
    }
}
impl<D: NetworkDevice, F: Factory, E: EntropySource> Drop for Adapter<D, F, E> {
    fn drop(&mut self) {
        self.stop();
    }
}
