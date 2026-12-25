//! One admitted 20 ms voice stream. All buffers are fixed and erased at hold,
//! revocation and failure. The codec and network endpoint remain injected
//! owners: an advertised format never creates hardware or codec capability.
use crate::{audio, jitter, rtp};
use gen_hal::audio::{self as hal, Device, Failure, Frame, Route, SampleRate};
use zeroize::Zeroize;

pub const MAX_ENCODED: usize = 1200;
pub const MAX_PACKET: usize = MAX_ENCODED + 12;
const FRAME_US: u64 = hal::FRAME_MICROS;
const MAX_AGE_US: u64 = FRAME_US * 3;
const RETRY_US: u64 = 2000;
const RX_BUDGET: usize = 2;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Encoding {
    Pcmu,
    Pcma,
    AmrNb,
    AmrWb,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Format {
    pub encoding: Encoding,
    pub rate: SampleRate,
    pub payload_type: u8,
}
impl Format {
    pub fn valid(self) -> bool {
        self.payload_type <= 127
            && self.rate
                == match self.encoding {
                    Encoding::AmrWb => SampleRate::Wide,
                    Encoding::Pcmu | Encoding::Pcma | Encoding::AmrNb => SampleRate::Narrow,
                }
    }
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Configuration {
    pub format: Format,
    pub route: Route,
    pub local_ssrc: u32,
    pub sequence: u16,
    pub timestamp: u32,
    pub remote_ssrc: Option<u32>,
    pub generation: u64,
}
/// An actually loaded, admitted codec worker, never a configuration boolean.
/// Each call is nonblocking and bounded to one frame. Busy leaves input
/// unconsumed and output unpublished. An isolated native adapter exchanges
/// bounded owned messages with its worker; it cannot call arbitrary native code
/// in an IRQ, SVC or UI callback. These methods provide no scheduling guarantee.
pub trait Codec {
    fn supports(&self, format: Format) -> bool;
    fn encode(&mut self, format: Format, frame: &Frame, out: &mut [u8]) -> Result<usize, Failure>;
    fn decode(
        &mut self,
        format: Format,
        input: &[u8],
        at: u64,
        out: &mut Frame,
    ) -> Result<(), Failure>;
    fn conceal(&mut self, format: Format, at: u64, out: &mut Frame) -> Result<(), Failure>;
    /// Erase queued PCM, encoded data and predictor state; keep format resources.
    fn clear(&mut self);
    /// Priority revocation closes publication even when a normal queue is full.
    fn revoke(&mut self);
}
/// A single peer admitted by the SIP/PDP/security owner. Receive validates the
/// peer and transport protection before handing RTP to this pipeline. A clear
/// fallback is not permitted. Busy guarantees no datagram was accepted.
pub trait Transport {
    fn send(&mut self, packet: &[u8]) -> Result<(), Failure>;
    fn receive(&mut self, out: &mut [u8]) -> Result<Option<usize>, Failure>;
    fn discard(&mut self);
    fn revoke(&mut self);
}
/// Optional endpoint binding after SDP negotiation. Binding only configures
/// an already admitted owner: it must not send, capture or release a queued
/// packet. The concrete peer type carries that owner's route/epoch admission.
pub trait PeerBinding: Transport {
    type Peer;
    fn bind_peer(&mut self, peer: Self::Peer) -> Result<(), Failure>;
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Phase {
    Preparing,
    Prepared,
    Active,
    Held,
    Stopping,
    Stopped,
    Failed,
}
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct Statistics {
    pub sent: u64,
    pub received: u64,
    pub discarded: u64,
    pub played: u64,
    pub concealed: u64,
    pub expired: u64,
}
pub struct Pipeline<A: Device, C: Codec, T: Transport> {
    audio: audio::Owner<A>,
    codec: C,
    transport: T,
    config: Configuration,
    phase: Phase,
    failure: Option<Failure>,
    jitter: Option<jitter::Buffer<4>>,
    capture: Frame,
    playback: Frame,
    tx: [u8; MAX_PACKET],
    rx: [u8; MAX_PACKET],
    encoded: [u8; MAX_ENCODED],
    tx_len: usize,
    tx_at: u64,
    encoded_len: usize,
    decode_pending: bool,
    conceal_pending: bool,
    decode_at: u64,
    next_capture: u64,
    retry: Option<u64>,
    last_now: u64,
    sequence: u16,
    capture_origin: Option<u64>,
    stats: Statistics,
}
impl<A: Device, C: Codec, T: Transport> Pipeline<A, C, T> {
    pub fn new(
        device: A,
        codec: C,
        transport: T,
        config: Configuration,
        now: u64,
    ) -> Result<Self, Failure> {
        if !config.format.valid() || config.generation == 0 || !codec.supports(config.format) {
            return Err(Failure::Unsupported);
        }
        let mut audio = audio::Owner::new(device, config.generation)?;
        audio.start(
            hal::Configuration {
                rate: config.format.rate,
                route: config.route,
                capture: true,
            },
            now,
        )?;
        Ok(Self {
            audio,
            codec,
            transport,
            config,
            phase: Phase::Preparing,
            failure: None,
            jitter: None,
            capture: Frame::new(),
            playback: Frame::new(),
            tx: [0; MAX_PACKET],
            rx: [0; MAX_PACKET],
            encoded: [0; MAX_ENCODED],
            tx_len: 0,
            tx_at: 0,
            encoded_len: 0,
            decode_pending: false,
            conceal_pending: false,
            decode_at: 0,
            next_capture: now,
            retry: None,
            last_now: now,
            sequence: config.sequence,
            capture_origin: None,
            stats: Statistics::default(),
        })
    }
    pub const fn phase(&self) -> Phase {
        self.phase
    }
    pub const fn failure(&self) -> Option<Failure> {
        self.failure
    }
    pub const fn configuration(&self) -> Configuration {
        self.config
    }
    pub const fn statistics(&self) -> Statistics {
        self.stats
    }
    pub fn hold_complete(&self, held: bool) -> bool {
        self.phase == if held { Phase::Held } else { Phase::Active }
            && !self.audio.control_pending()
            && self.audio.capture_muted() == held
    }
    /// Reserved for the trusted SIP adapter (e.g. negotiated telephone-event).
    /// It cannot emit through a held, stopped or revoked voice session.
    pub fn transport_mut(&mut self) -> Option<&mut T> {
        (self.phase == Phase::Active).then_some(&mut self.transport)
    }
    pub fn activate(&mut self, now: u64) -> Result<(), Failure> {
        self.clock(now)?;
        if self.phase != Phase::Prepared {
            return Err(if self.phase == Phase::Preparing {
                Failure::Busy
            } else {
                Failure::Revoked
            });
        }
        self.phase = Phase::Active;
        self.next_capture = now;
        Ok(())
    }
    /// RTP time for an event starting now. The trusted adapter has already
    /// negotiated telephone-event at this stream's clock rate.
    pub fn rtp_timestamp_at(&mut self, now: u64) -> Result<u32, Failure> {
        self.clock(now)?;
        if self.phase != Phase::Active {
            return Err(Failure::Revoked);
        }
        let origin = *self.capture_origin.get_or_insert(now);
        let elapsed = now.checked_sub(origin).ok_or(Failure::ClockRollback)?;
        let ticks = u128::from(elapsed) * u128::from(self.config.format.rate.hz()) / 1_000_000;
        // RFC 3550 RTP timestamps explicitly wrap modulo 2^32.
        Ok(self.config.timestamp.wrapping_add(ticks as u32))
    }
    /// Shares the audio SSRC and sequence space. Busy publishes nothing and
    /// leaves the sequence unchanged, so the bounded event sender can retry.
    pub fn send_telephone_event(
        &mut self,
        payload_type: u8,
        timestamp: u32,
        marker: bool,
        event: crate::dtmf::Event,
        now: u64,
    ) -> Result<(), Failure> {
        self.clock(now)?;
        if self.phase != Phase::Active {
            return Err(Failure::Revoked);
        }
        if payload_type > 127 || payload_type == self.config.format.payload_type {
            return Err(Failure::Invalid);
        }
        if self.tx_len != 0 {
            return Err(Failure::Busy);
        }
        let mut data = event.encode().map_err(|_| Failure::Invalid)?;
        let length = rtp::encode(
            rtp::Header {
                marker,
                payload_type,
                sequence: self.sequence,
                timestamp,
                ssrc: self.config.local_ssrc,
            },
            &[],
            None,
            &data,
            &mut self.tx,
        )
        .map_err(|_| Failure::Invalid);
        data.zeroize();
        let length = length?;
        let result = self.transport.send(&self.tx[..length]);
        self.tx.zeroize();
        match result {
            Ok(()) => {
                // RFC 3550 sequence space explicitly wraps modulo 2^16.
                self.sequence = self.sequence.wrapping_add(1);
                Ok(())
            }
            Err(Failure::Busy) => Err(Failure::Busy),
            Err(error) => self.fail(error, now),
        }
    }
    pub fn bind_peer(&mut self, peer: T::Peer) -> Result<(), Failure>
    where
        T: PeerBinding,
    {
        if self.phase != Phase::Prepared {
            return Err(Failure::Stale);
        }
        self.transport.bind_peer(peer)
    }
    pub fn hold(&mut self, held: bool, now: u64) -> Result<(), Failure> {
        self.clock(now)?;
        if !matches!(self.phase, Phase::Active | Phase::Held) {
            return Err(Failure::Stale);
        }
        if held == (self.phase == Phase::Held) {
            return Ok(());
        }
        self.erase();
        self.transport.discard();
        self.codec.clear();
        self.phase = if held { Phase::Held } else { Phase::Active };
        self.next_capture = now;
        match self.audio.mute(held, now) {
            Ok(()) => Ok(()),
            Err(Failure::Busy) => {
                self.retry = now.checked_add(RETRY_US);
                Ok(())
            }
            Err(error) => self.fail(error, now),
        }
    }
    pub fn revoke(&mut self, now: u64) -> Result<(), Failure> {
        self.phase = Phase::Stopping;
        self.erase();
        self.codec.revoke();
        self.transport.revoke();
        self.last_now = self.last_now.max(now);
        let result = self.audio.revoke(self.last_now);
        if let Err(error) = result {
            self.failure = Some(error);
            self.phase = Phase::Failed;
        }
        result
    }
    fn fail<R>(&mut self, error: Failure, now: u64) -> Result<R, Failure> {
        let _ = self.revoke(now);
        self.phase = Phase::Failed;
        self.failure = Some(error);
        Err(error)
    }
    fn clock(&mut self, now: u64) -> Result<(), Failure> {
        if now < self.last_now {
            return self.fail(Failure::ClockRollback, now);
        }
        self.last_now = now;
        Ok(())
    }
    fn erase(&mut self) {
        self.capture.clear();
        self.playback.clear();
        self.tx.zeroize();
        self.rx.zeroize();
        self.encoded.zeroize();
        self.tx_len = 0;
        self.encoded_len = 0;
        self.decode_pending = false;
        self.conceal_pending = false;
        self.retry = None;
        self.jitter = None;
    }
    pub fn deadline(&self) -> Option<u64> {
        let audio = self.audio.deadline();
        if self.phase != Phase::Active {
            return [audio, self.retry].into_iter().flatten().min();
        }
        let ready_for_playout = !self.decode_pending && self.playback.samples().is_empty();
        [
            audio,
            Some(self.next_capture),
            self.retry,
            ready_for_playout
                .then(|| self.jitter.as_ref().and_then(|j| j.deadline()))
                .flatten()
                .map(|d| d.saturating_mul(1000)),
        ]
        .into_iter()
        .flatten()
        .min()
    }
    pub fn poll(&mut self, now: u64) -> Result<(), Failure> {
        self.clock(now)?;
        self.retry = None;
        if self.phase == Phase::Failed {
            // Observe the existing stop without repeatedly reissuing it or
            // extending its timeout after a terminal transport/device failure.
            let _ = self.audio.poll(now);
            return Err(self.failure.unwrap_or(Failure::Revoked));
        }
        if let Err(error) = self.audio.poll(now) {
            return self.fail(error, now);
        }
        if self.phase == Phase::Preparing && self.audio.phase() == audio::Phase::Running {
            self.phase = Phase::Prepared;
        }
        if self.phase == Phase::Stopping && self.audio.phase() == audio::Phase::Idle {
            self.phase = Phase::Stopped;
        }
        if matches!(self.phase, Phase::Active | Phase::Held)
            && !self.audio.control_pending()
            && self.audio.capture_muted() != (self.phase == Phase::Held)
        {
            match self.audio.mute(self.phase == Phase::Held, now) {
                Ok(()) => {}
                Err(Failure::Busy) => {
                    self.retry = now.checked_add(RETRY_US);
                }
                Err(error) => return self.fail(error, now),
            }
        }
        if self.phase != Phase::Active {
            return Ok(());
        }
        if let Err(error) = self
            .transmit(now)
            .and_then(|_| self.receive(now))
            .and_then(|_| self.play(now))
        {
            return self.fail(error, now);
        }
        Ok(())
    }
    fn transmit(&mut self, now: u64) -> Result<(), Failure> {
        if self.tx_len != 0 && now.saturating_sub(self.tx_at) > MAX_AGE_US {
            self.tx.zeroize();
            self.tx_len = 0;
            self.stats.expired = self.stats.expired.saturating_add(1);
        }
        if !self.capture.samples().is_empty() && now.saturating_sub(self.capture.at()) > MAX_AGE_US
        {
            self.capture.clear();
            self.stats.expired = self.stats.expired.saturating_add(1);
        }
        let capture_due = now >= self.next_capture;
        if capture_due {
            self.next_capture = now.checked_add(FRAME_US).ok_or(Failure::Capacity)?;
        }
        if capture_due && self.tx_len == 0 && self.capture.samples().is_empty() {
            match self.audio.capture(&mut self.capture, now) {
                Ok(()) | Err(Failure::Busy | Failure::Revoked) => {}
                Err(error) => return Err(error),
            }
        }
        if self.tx_len == 0 && !self.capture.samples().is_empty() {
            let length =
                match self
                    .codec
                    .encode(self.config.format, &self.capture, &mut self.tx[12..])
                {
                    Ok(n) if n != 0 && n <= MAX_ENCODED => n,
                    Ok(_) => return Err(Failure::Invalid),
                    Err(Failure::Busy) => {
                        self.tx.zeroize();
                        self.retry = now.checked_add(RETRY_US);
                        return Ok(());
                    }
                    Err(error) => return Err(error),
                };
            let origin = *self.capture_origin.get_or_insert(self.capture.at());
            let elapsed = self
                .capture
                .at()
                .checked_sub(origin)
                .ok_or(Failure::ClockRollback)?;
            let ticks = u128::from(elapsed) * u128::from(self.config.format.rate.hz()) / 1_000_000;
            // RTP's clock is explicitly modulo 2^32; real capture time keeps
            // gaps caused by congestion/hold instead of compressing the audio.
            let timestamp = self.config.timestamp.wrapping_add(ticks as u32);
            rtp::encode(
                rtp::Header {
                    marker: self.stats.sent == 0,
                    payload_type: self.config.format.payload_type,
                    sequence: self.sequence,
                    timestamp,
                    ssrc: self.config.local_ssrc,
                },
                &[],
                None,
                &[],
                &mut self.tx[..12],
            )
            .map_err(|_| Failure::Invalid)?;
            self.tx_len = 12 + length;
            self.tx_at = self.capture.at();
            // RTP explicitly defines modulo 2^16 sequence counters.
            self.sequence = self.sequence.wrapping_add(1);
            self.capture.clear();
        }
        if self.tx_len != 0 {
            match self.transport.send(&self.tx[..self.tx_len]) {
                Ok(()) => {
                    self.tx.zeroize();
                    self.tx_len = 0;
                    self.stats.sent = self.stats.sent.saturating_add(1);
                }
                Err(Failure::Busy) => {
                    self.retry = now.checked_add(RETRY_US);
                }
                Err(error) => return Err(error),
            }
        }
        Ok(())
    }
    fn receive(&mut self, now: u64) -> Result<(), Failure> {
        for _ in 0..RX_BUDGET {
            let len = match self.transport.receive(&mut self.rx) {
                Ok(Some(n)) if n <= MAX_PACKET => n,
                Ok(Some(_)) => return Err(Failure::Invalid),
                Ok(None) | Err(Failure::Busy) => break,
                Err(error) => return Err(error),
            };
            let accepted = (|| {
                let packet = rtp::Packet::parse(&self.rx[..len]).ok()?;
                if packet.header.payload_type != self.config.format.payload_type
                    || packet.payload.is_empty()
                    || packet.payload.len() > MAX_ENCODED
                    || self
                        .config
                        .remote_ssrc
                        .is_some_and(|s| s != packet.header.ssrc)
                {
                    return None;
                }
                if self.jitter.is_none() {
                    self.jitter = Some(
                        jitter::Buffer::new(jitter::Configuration {
                            generation: self.config.generation,
                            ssrc: packet.header.ssrc,
                            payload_type: self.config.format.payload_type,
                            clock_hz: self.config.format.rate.hz(),
                            frame_ms: 20,
                            target_delay_ms: 40,
                        })
                        .ok()?,
                    );
                }
                self.jitter
                    .as_mut()?
                    .push(self.config.generation, now / 1000, packet)
                    .ok()
            })()
            .is_some();
            if accepted {
                self.stats.received = self.stats.received.saturating_add(1);
            } else {
                self.stats.discarded = self.stats.discarded.saturating_add(1);
            }
            self.rx.zeroize();
        }
        Ok(())
    }
    fn play(&mut self, now: u64) -> Result<(), Failure> {
        if !self.playback.samples().is_empty()
            && now.saturating_sub(self.playback.at()) > MAX_AGE_US
        {
            self.playback.clear();
            self.stats.expired = self.stats.expired.saturating_add(1);
        }
        if self.decode_pending && now.saturating_sub(self.decode_at) > MAX_AGE_US {
            self.decode_pending = false;
            self.encoded.zeroize();
            self.encoded_len = 0;
            self.stats.expired = self.stats.expired.saturating_add(1);
        }
        if self.playback.samples().is_empty()
            && !self.decode_pending
            && let Some(jitter) = &mut self.jitter
        {
            match jitter
                .pop(self.config.generation, now / 1000, &mut self.encoded)
                .map_err(|_| Failure::Invalid)?
            {
                jitter::Playout::Frame { length, .. } => {
                    self.encoded_len = length;
                    self.decode_pending = true;
                    self.conceal_pending = false;
                    self.decode_at = now;
                }
                jitter::Playout::Missing { .. } => {
                    self.encoded_len = 0;
                    self.decode_pending = true;
                    self.conceal_pending = true;
                    self.decode_at = now;
                }
                _ => {}
            }
        }
        if self.decode_pending && self.playback.samples().is_empty() {
            let result = if self.conceal_pending {
                self.codec
                    .conceal(self.config.format, self.decode_at, &mut self.playback)
            } else {
                self.codec.decode(
                    self.config.format,
                    &self.encoded[..self.encoded_len],
                    self.decode_at,
                    &mut self.playback,
                )
            };
            match result {
                Ok(()) => {
                    if self.playback.samples().len() != self.config.format.rate.samples()
                        || self.playback.at() != self.decode_at
                    {
                        return Err(Failure::Invalid);
                    }
                    if self.conceal_pending {
                        self.stats.concealed = self.stats.concealed.saturating_add(1);
                    }
                    self.decode_pending = false;
                    self.encoded.zeroize();
                    self.encoded_len = 0;
                }
                Err(Failure::Busy) => {
                    self.playback.clear();
                    self.retry = now.checked_add(RETRY_US);
                }
                Err(error) => return Err(error),
            }
        }
        if !self.playback.samples().is_empty() {
            match self.audio.playback(&self.playback, now) {
                Ok(()) => {
                    self.playback.clear();
                    self.stats.played = self.stats.played.saturating_add(1);
                }
                Err(Failure::Busy) => {
                    self.retry = now.checked_add(RETRY_US);
                }
                Err(error) => return Err(error),
            }
        }
        Ok(())
    }
}
impl<A: Device, C: Codec, T: Transport> Drop for Pipeline<A, C, T> {
    fn drop(&mut self) {
        let _ = self.revoke(self.last_now);
    }
}
