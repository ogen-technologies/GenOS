//! Non-blocking PCM device boundary. Policy grants belong to the supervisor;
//! registers, DMA buffers and hardware clock recovery belong to the BSP.
use zeroize::Zeroize;

pub const MAX_SAMPLES: usize = 960;
pub const FRAME_MICROS: u64 = 20_000;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum SampleRate {
    Narrow,
    Wide,
    Device,
}
impl SampleRate {
    pub const fn hz(self) -> u32 {
        match self {
            Self::Narrow => 8_000,
            Self::Wide => 16_000,
            Self::Device => 48_000,
        }
    }
    pub const fn samples(self) -> usize {
        self.hz() as usize / 50
    }
    const fn bit(self) -> u8 {
        match self {
            Self::Narrow => 1,
            Self::Wide => 2,
            Self::Device => 4,
        }
    }
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Route {
    Earpiece,
    Speaker,
    Wired,
    Bluetooth,
}
impl Route {
    const fn bit(self) -> u8 {
        match self {
            Self::Earpiece => 1,
            Self::Speaker => 2,
            Self::Wired => 4,
            Self::Bluetooth => 8,
        }
    }
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Capabilities {
    pub rates: u8,
    pub routes: u8,
    pub capture: bool,
}
impl Capabilities {
    pub const NONE: Self = Self {
        rates: 0,
        routes: 0,
        capture: false,
    };
    pub fn supports(self, config: Configuration) -> bool {
        self.rates & config.rate.bit() != 0
            && self.routes & config.route.bit() != 0
            && (!config.capture || self.capture)
    }
    pub fn route(self, route: Route) -> bool {
        self.routes & route.bit() != 0
    }
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Configuration {
    pub rate: SampleRate,
    pub route: Route,
    pub capture: bool,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Session {
    pub id: u64,
    pub generation: u64,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Operation {
    pub session: Session,
    pub sequence: u64,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Failure {
    Unavailable,
    Unsupported,
    Busy,
    Invalid,
    Stale,
    Transport,
    Timeout,
    Revoked,
    ClockRollback,
    Capacity,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Command {
    Start(Configuration),
    Stop,
    Route(Route),
    CaptureMuted(bool),
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Observed {
    Started(Configuration),
    Stopped,
    Routed(Route),
    CaptureMuted(bool),
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Event {
    pub operation: Operation,
    pub result: Result<Observed, Failure>,
}

/// Private mono s16 PCM, at most 20 ms. No implicit cloning or diagnostic dump.
pub struct Frame {
    samples: [i16; MAX_SAMPLES],
    len: usize,
    at: u64,
}
const _: () = assert!(core::mem::size_of::<Frame>() <= 2 * 1024);
impl Default for Frame {
    fn default() -> Self {
        Self::new()
    }
}
impl Frame {
    pub const fn new() -> Self {
        Self {
            samples: [0; MAX_SAMPLES],
            len: 0,
            at: 0,
        }
    }
    pub fn set(&mut self, rate: SampleRate, at: u64, samples: &[i16]) -> Result<(), Failure> {
        self.clear();
        if samples.len() != rate.samples() {
            return Err(Failure::Invalid);
        }
        self.samples[..samples.len()].copy_from_slice(samples);
        self.len = samples.len();
        self.at = at;
        Ok(())
    }
    pub fn samples(&self) -> &[i16] {
        &self.samples[..self.len]
    }
    pub const fn at(&self) -> u64 {
        self.at
    }
    pub fn clear(&mut self) {
        self.samples.zeroize();
        self.len = 0;
        self.at = 0;
    }
}
impl Drop for Frame {
    fn drop(&mut self) {
        self.clear();
    }
}

/// A successful command submission is not completion. All methods must return
/// without sleeping, allocating or polling until success. IRQ handlers only
/// make owned queues ready. A Stop completion guarantees DMA quiescence and
/// erasure of driver-owned private PCM before the device can be reused.
/// Busy/Unsupported/Invalid/Capacity reject a command before any side effect.
/// Other failures leave its hardware outcome uncertain and require quarantine.
pub trait Device {
    fn capabilities(&self) -> Capabilities;
    fn command(&mut self, operation: Operation, command: Command) -> Result<(), Failure>;
    /// Priority revocation, independent of the ordinary control queue. Close
    /// capture publication immediately, cancel prior controls, and request
    /// DMA stop/erasure. Busy is not an admissible result. A hardware failure
    /// still keeps private buffers owned and inaccessible until recovery;
    /// success is admission, only Observed::Stopped establishes quiescence.
    fn revoke(&mut self, operation: Operation) -> Result<(), Failure>;
    fn poll(&mut self, now: u64) -> Option<Event>;
    fn capture(&mut self, session: Session, out: &mut Frame) -> Result<(), Failure>;
    fn playback(&mut self, session: Session, frame: &Frame) -> Result<(), Failure>;
}

/// BSP construction is explicit; a supported software owner does not imply
/// that a board has an admitted clock, DMA or physical audio route.
pub trait Platform {
    type Audio: Device;
    fn init_audio() -> Result<Self::Audio, Failure>;
}

pub struct Unavailable;
impl Device for Unavailable {
    fn capabilities(&self) -> Capabilities {
        Capabilities::NONE
    }
    fn command(&mut self, _: Operation, _: Command) -> Result<(), Failure> {
        Err(Failure::Unavailable)
    }
    fn revoke(&mut self, _: Operation) -> Result<(), Failure> {
        Err(Failure::Unavailable)
    }
    fn poll(&mut self, _: u64) -> Option<Event> {
        None
    }
    fn capture(&mut self, _: Session, out: &mut Frame) -> Result<(), Failure> {
        out.clear();
        Err(Failure::Unavailable)
    }
    fn playback(&mut self, _: Session, _: &Frame) -> Result<(), Failure> {
        Err(Failure::Unavailable)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn invalid_capture_erases_entire_previous_private_frame() {
        let mut frame = Frame::new();
        frame
            .set(SampleRate::Device, 42, &[123; MAX_SAMPLES])
            .unwrap();
        assert_eq!(
            frame.set(SampleRate::Wide, 43, &[9; 3]),
            Err(Failure::Invalid)
        );
        assert_eq!(frame.len, 0);
        assert_eq!(frame.at, 0);
        assert!(frame.samples.iter().all(|s| *s == 0));
        frame.set(SampleRate::Narrow, 44, &[8; 160]).unwrap();
        assert!(frame.samples[160..].iter().all(|s| *s == 0));
    }
}
