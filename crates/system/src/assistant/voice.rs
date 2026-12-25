//! Optional voice ports. No driver, engine, capture or wake-word is invented.
//! Actual owners run outside UI/IRQ and account ASR/TTS CPU through WorkLease.
use super::{Budget, Environment, Requirements, Ticket, WorkLease, intent::Text};
use crate::Error;
use zeroize::Zeroize;
pub const SAMPLE_RATE: u32 = 16_000;
pub const CHUNK_SAMPLES: usize = 320;
pub const AUDIO_CHUNKS: usize = 8;
pub const MAX_SAMPLES: u32 = 30 * SAMPLE_RATE;
pub const TRANSCRIPT_BYTES: usize = 512;
pub const CANCEL_MS: u64 = 10_000;
pub type Transcript = Text<TRANSCRIPT_BYTES>;
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Format {
    pub rate: u32,
    pub channels: u8,
    pub bits: u8,
}
impl Format {
    pub const PCM16_MONO: Self = Self {
        rate: SAMPLE_RATE,
        channels: 1,
        bits: 16,
    };
}
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct Capabilities {
    pub generation: u64,
    pub capture: bool,
    pub playback: bool,
    pub asr: bool,
    pub tts: bool,
    pub cancellable: bool,
    pub format: Option<Format>,
}
impl Capabilities {
    pub const NONE: Self = Self {
        generation: 0,
        capture: false,
        playback: false,
        asr: false,
        tts: false,
        cancellable: false,
        format: None,
    };
}
/// There is deliberately no enabled state or background listening command.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum WakeWord {
    Disabled,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Operation {
    Listen,
    Speak,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Cancellation {
    Complete,
    Pending,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum AudioPoll {
    Pending,
    Samples { count: usize, last: bool },
}
/// The hardware owner retains DMA buffers until cancellation really completes.
/// It copies validated chunks to the service; IRQs publish metadata/wakes only.
pub trait AudioPort {
    fn capabilities(&self) -> Capabilities;
    fn capture(&mut self, ticket: Ticket, format: Format, max_samples: u32) -> Result<(), Error>;
    fn poll_capture(
        &mut self,
        ticket: Ticket,
        output: &mut [i16; CHUNK_SAMPLES],
    ) -> Result<AudioPoll, Error>;
    fn play(&mut self, ticket: Ticket, samples: &[i16], last: bool) -> Result<(), Error>;
    fn cancel(&mut self, ticket: Ticket) -> Result<Cancellation, Error>;
    fn poll_cancel(&mut self, ticket: Ticket) -> Result<Cancellation, Error>;
    fn next_deadline_ms(&self) -> Option<u64> {
        None
    }
}
/// A real isolated ASR owner. submit/push only move bounded input; decoding and
/// initialization work consume independently preempted, single-use leases.
pub trait RecognitionPort {
    fn requirements(&self) -> Option<Requirements>;
    fn submit(
        &mut self,
        ticket: Ticket,
        format: Format,
        max_samples: u32,
        lease: WorkLease,
    ) -> Result<(), Error>;
    fn push(&mut self, ticket: Ticket, samples: &[i16], last: bool) -> Result<(), Error>;
    fn poll(
        &mut self,
        ticket: Ticket,
        lease: WorkLease,
        output: &mut [u8; TRANSCRIPT_BYTES],
    ) -> Result<Option<usize>, Error>;
    fn cancel(&mut self, ticket: Ticket) -> Result<Cancellation, Error>;
    fn poll_cancel(&mut self, ticket: Ticket) -> Result<Cancellation, Error>;
    fn next_deadline_ms(&self) -> Option<u64> {
        None
    }
}
pub trait SynthesisPort {
    fn requirements(&self) -> Option<Requirements>;
    fn submit(&mut self, ticket: Ticket, text: &str, lease: WorkLease) -> Result<(), Error>;
    fn poll(
        &mut self,
        ticket: Ticket,
        lease: WorkLease,
        output: &mut [i16; CHUNK_SAMPLES],
    ) -> Result<AudioPoll, Error>;
    fn cancel(&mut self, ticket: Ticket) -> Result<Cancellation, Error>;
    fn poll_cancel(&mut self, ticket: Ticket) -> Result<Cancellation, Error>;
    fn next_deadline_ms(&self) -> Option<u64> {
        None
    }
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Phase {
    Idle,
    Listening,
    Transcribing,
    Speaking,
    Retiring,
    Failed,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Projection {
    pub listen: bool,
    pub speak: bool,
    pub wake_word: WakeWord,
    pub phase: Phase,
}
#[derive(Clone, Copy)]
struct Chunk {
    samples: [i16; CHUNK_SAMPLES],
    len: u16,
    last: bool,
}
impl Chunk {
    const EMPTY: Self = Self {
        samples: [0; CHUNK_SAMPLES],
        len: 0,
        last: false,
    };
    fn clear(&mut self) {
        self.samples.zeroize();
        self.len = 0;
        self.last = false;
    }
}
/// Single service-owner gate and bounded staging, not a model implementation or
/// a claim of CPU admission. The actual CPU ports also require WorkLease above.
pub struct Gate {
    ticket: Option<Ticket>,
    next: u64,
    operation: Operation,
    phase: Phase,
    deadline: u64,
    capabilities: u64,
    requirements: Option<Requirements>,
    last_time: u64,
    retire_at: u64,
    samples: u32,
    ended: bool,
    head: usize,
    len: usize,
    chunks: [Chunk; AUDIO_CHUNKS],
    transcript: Transcript,
}
impl Default for Gate {
    fn default() -> Self {
        Self::new()
    }
}
impl Gate {
    pub const fn new() -> Self {
        Self {
            ticket: None,
            next: 0,
            operation: Operation::Listen,
            phase: Phase::Idle,
            deadline: 0,
            capabilities: 0,
            requirements: None,
            last_time: 0,
            retire_at: 0,
            samples: 0,
            ended: false,
            head: 0,
            len: 0,
            chunks: [Chunk::EMPTY; AUDIO_CHUNKS],
            transcript: Transcript::empty(),
        }
    }
    pub fn projection(
        &self,
        caps: Capabilities,
        asr: Option<Requirements>,
        tts: Option<Requirements>,
        env: Environment,
    ) -> Projection {
        let valid = env.unlocked
            && env.consent.enabled
            && env.security_epoch != 0
            && env.now_ms >= self.last_time
            && self.phase != Phase::Failed
            && self.phase != Phase::Retiring
            && self.ticket.is_none();
        let audio =
            caps.generation != 0 && caps.cancellable && caps.format == Some(Format::PCM16_MONO);
        Projection {
            listen: valid
                && audio
                && caps.capture
                && caps.asr
                && env.consent.microphone
                && env.budget.microphone
                && asr.is_some_and(|requirements| {
                    requirements.voice && fits_staging(requirements, env.budget)
                }),
            speak: valid
                && audio
                && caps.playback
                && caps.tts
                && tts.is_some_and(|requirements| {
                    !requirements.voice && fits_staging(requirements, env.budget)
                }),
            wake_word: WakeWord::Disabled,
            phase: self.phase,
        }
    }
    pub fn begin(
        &mut self,
        operation: Operation,
        caps: Capabilities,
        requirements: Option<Requirements>,
        env: Environment,
    ) -> Result<Ticket, Error> {
        let projection = self.projection(
            caps,
            if operation == Operation::Listen {
                requirements
            } else {
                None
            },
            if operation == Operation::Speak {
                requirements
            } else {
                None
            },
            env,
        );
        if !(if operation == Operation::Listen {
            projection.listen
        } else {
            projection.speak
        }) {
            return Err(if self.ticket.is_some() {
                Error::Busy
            } else {
                Error::Unavailable
            });
        }
        let generation = self.next.checked_add(1).ok_or(Error::Capacity)?;
        let deadline = env.now_ms.checked_add(60_000).ok_or(Error::Capacity)?;
        self.clear_private();
        self.next = generation;
        self.operation = operation;
        self.capabilities = caps.generation;
        self.requirements = requirements;
        self.last_time = env.now_ms;
        self.deadline = deadline;
        let ticket = Ticket {
            generation,
            security_epoch: env.security_epoch,
        };
        self.ticket = Some(ticket);
        self.phase = if operation == Operation::Listen {
            Phase::Listening
        } else {
            Phase::Speaking
        };
        Ok(ticket)
    }
    fn current(&self, ticket: Ticket, caps: Capabilities, env: Environment) -> bool {
        self.ticket == Some(ticket)
            && caps.generation == self.capabilities
            && caps.cancellable
            && caps.format == Some(Format::PCM16_MONO)
            && self
                .requirements
                .is_some_and(|requirements| fits_staging(requirements, env.budget))
            && (if self.operation == Operation::Listen {
                caps.capture && caps.asr && env.budget.microphone
            } else {
                caps.playback && caps.tts
            })
            && env.security_epoch == ticket.security_epoch
            && env.now_ms >= self.last_time
            && env.now_ms < self.deadline
            && env.unlocked
            && env.consent.enabled
            && (self.operation != Operation::Listen || env.consent.microphone)
            && !matches!(self.phase, Phase::Retiring | Phase::Failed)
    }
    /// A permission/clock/epoch change starts private retirement immediately.
    /// The hardware and CPU owners must then cancel before finish_retirement.
    pub fn observe(
        &mut self,
        ticket: Ticket,
        caps: Capabilities,
        env: Environment,
    ) -> Result<(), Error> {
        if self.ticket != Some(ticket) {
            return Err(Error::Denied);
        }
        if !self.current(ticket, caps, env) {
            self.retire(env.now_ms)?;
            return Err(Error::Denied);
        }
        self.last_time = env.now_ms;
        Ok(())
    }
    pub fn push(
        &mut self,
        ticket: Ticket,
        samples: &[i16],
        last: bool,
        caps: Capabilities,
        env: Environment,
    ) -> Result<(), Error> {
        self.observe(ticket, caps, env)?;
        if self.ended || samples.len() > CHUNK_SAMPLES || samples.is_empty() && !last {
            return Err(Error::Invalid);
        }
        let total = self
            .samples
            .checked_add(samples.len() as u32)
            .filter(|total| *total <= MAX_SAMPLES)
            .ok_or(Error::Capacity)?;
        if self.len == AUDIO_CHUNKS {
            return Err(Error::Busy);
        }
        let index = (self.head + self.len) % AUDIO_CHUNKS;
        let chunk = &mut self.chunks[index];
        chunk.samples[..samples.len()].copy_from_slice(samples);
        chunk.len = samples.len() as u16;
        chunk.last = last;
        self.len += 1;
        self.samples = total;
        self.ended = last;
        if last && self.operation == Operation::Listen {
            self.phase = Phase::Transcribing;
        }
        Ok(())
    }
    /// Copies at most 20ms of PCM and erases the staging slot. The caller owns
    /// and erases its scratch after bounded RecognitionPort::push accepts it.
    pub fn take(
        &mut self,
        ticket: Ticket,
        output: &mut [i16; CHUNK_SAMPLES],
        caps: Capabilities,
        env: Environment,
    ) -> Result<Option<(usize, bool)>, Error> {
        output.zeroize();
        self.observe(ticket, caps, env)?;
        if self.len == 0 {
            return Ok(None);
        }
        let chunk = &mut self.chunks[self.head];
        let count = usize::from(chunk.len);
        output[..count].copy_from_slice(&chunk.samples[..count]);
        let last = chunk.last;
        chunk.clear();
        self.head = (self.head + 1) % AUDIO_CHUNKS;
        self.len -= 1;
        Ok(Some((count, last)))
    }
    /// Capture and ASR must already be quiescent; this transcript grants no OS
    /// action. The UI/user-selected purpose and ordinary tool review still apply.
    pub fn transcript(
        &mut self,
        ticket: Ticket,
        text: &str,
        caps: Capabilities,
        env: Environment,
    ) -> Result<Transcript, Error> {
        self.observe(ticket, caps, env)?;
        if self.operation != Operation::Listen || !self.ended || self.len != 0 {
            return Err(Error::Busy);
        }
        let text = Transcript::new(text)?;
        self.clear_private();
        self.ticket = None;
        self.phase = Phase::Idle;
        Ok(text)
    }
    /// The output and synthesizer must already be drained/cancelled. A text
    /// proposal alone cannot acknowledge physical playback completion.
    pub fn spoken(
        &mut self,
        ticket: Ticket,
        caps: Capabilities,
        env: Environment,
    ) -> Result<(), Error> {
        self.observe(ticket, caps, env)?;
        if self.operation != Operation::Speak || !self.ended || self.len != 0 {
            return Err(Error::Busy);
        }
        self.clear_private();
        self.ticket = None;
        self.phase = Phase::Idle;
        Ok(())
    }
    pub fn retire(&mut self, now_ms: u64) -> Result<(), Error> {
        self.clear_private();
        if self.phase == Phase::Failed {
            return Err(Error::Unavailable);
        }
        if self.ticket.is_none() {
            return Ok(());
        }
        if self.phase != Phase::Retiring {
            self.retire_at = match now_ms.checked_add(CANCEL_MS) {
                Some(at) => at,
                None => {
                    self.phase = Phase::Failed;
                    return Err(Error::Capacity);
                }
            };
            self.phase = Phase::Retiring;
        }
        Ok(())
    }
    pub fn finish_retirement(
        &mut self,
        ticket: Ticket,
        audio: Cancellation,
        engine: Cancellation,
        now_ms: u64,
    ) -> Result<bool, Error> {
        if self.ticket != Some(ticket) || self.phase != Phase::Retiring {
            return Err(Error::Denied);
        }
        if now_ms < self.last_time || now_ms >= self.retire_at {
            self.phase = Phase::Failed;
            return Err(Error::Unavailable);
        }
        self.last_time = now_ms;
        if audio == Cancellation::Pending || engine == Cancellation::Pending {
            return Ok(false);
        }
        self.ticket = None;
        self.phase = Phase::Idle;
        Ok(true)
    }
    pub fn deadline_ms(&self) -> Option<u64> {
        if self.phase == Phase::Failed {
            return None;
        }
        self.ticket.map(|_| {
            if self.phase == Phase::Retiring {
                self.retire_at
            } else {
                self.deadline
            }
        })
    }
    pub fn pending_chunks(&self) -> usize {
        self.len
    }
    fn clear_private(&mut self) {
        for chunk in &mut self.chunks {
            chunk.clear();
        }
        self.transcript.clear();
        self.samples = 0;
        self.ended = false;
        self.head = 0;
        self.len = 0;
    }
}
impl Drop for Gate {
    fn drop(&mut self) {
        self.clear_private();
    }
}
const _: () = assert!(core::mem::size_of::<Gate>() <= 8 * 1024);
/// Additive memory bill for admission; no full 30-second PCM allocation.
pub const fn staging_bytes() -> u64 {
    core::mem::size_of::<Gate>() as u64
}
pub fn fits_staging(requirements: Requirements, budget: Budget) -> bool {
    requirements
        .memory_bytes
        .checked_add(staging_bytes())
        .is_some_and(|memory| memory <= budget.memory_bytes)
        && requirements.fits(budget)
}
