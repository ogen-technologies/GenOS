//! Scripted audio and codec for SIP/media ownership tests, not codec/radio
//! conformance. One event slot deliberately exercises observed completion.
use gen_hal::audio::*;
use gen_ims::host::{audio::Factory, contracts::*};
use gen_media::voice;
use std::{
    cell::{Cell, RefCell},
    rc::Rc,
};

thread_local! { static NOW: Cell<u64> = const { Cell::new(0) }; }
pub fn clock() -> u64 {
    NOW.with(Cell::get)
}
pub fn set_time(now: u64) {
    NOW.with(|v| v.set(now));
}

#[derive(Default)]
pub struct State {
    pub opens: usize,
    pub starts: usize,
    pub stops: usize,
    pub captures: usize,
    pub playbacks: usize,
    pub revokes: usize,
    pub codec_clears: usize,
    pub codec_revokes: usize,
    pub generation: u64,
    event: Option<Event>,
    stopped: bool,
    muted: bool,
}
#[derive(Clone)]
pub struct ScriptedFactory(pub Rc<RefCell<State>>);
impl ScriptedFactory {
    pub fn new() -> Self {
        Self(Rc::new(RefCell::new(State {
            generation: 17,
            ..State::default()
        })))
    }
}
pub const FORMAT: MediaFormat = MediaFormat {
    codec: Codec::Pcmu,
    clock_hz: 8000,
    payload: 0,
    packet_ms: 20,
};
impl Factory for ScriptedFactory {
    type Audio = Audio;
    type Codec = Worker;
    fn capabilities(&self) -> MediaCapabilities {
        MediaCapabilities {
            generation: self.0.borrow().generation,
            formats: [Some(FORMAT), None, None, None],
            telephone_events: Some(101),
            max_sessions: 1,
        }
    }
    fn open(
        &mut self,
        format: MediaFormat,
    ) -> Result<(Audio, Worker, Route), gen_telephony::Error> {
        if format != FORMAT {
            return Err(gen_telephony::Error::Unsupported);
        }
        self.0.borrow_mut().opens += 1;
        Ok((
            Audio(self.0.clone()),
            Worker(self.0.clone()),
            Route::Earpiece,
        ))
    }
    fn revoke(&mut self) {
        self.0.borrow_mut().revokes += 1;
    }
}
pub struct Audio(Rc<RefCell<State>>);
impl Device for Audio {
    fn capabilities(&self) -> Capabilities {
        Capabilities {
            rates: 1,
            routes: 1,
            capture: true,
        }
    }
    fn command(&mut self, operation: Operation, command: Command) -> Result<(), Failure> {
        let mut s = self.0.borrow_mut();
        if s.event.is_some() {
            return Err(Failure::Busy);
        }
        let observed = match command {
            Command::Start(c) => {
                s.starts += 1;
                s.stopped = false;
                s.muted = false;
                Observed::Started(c)
            }
            Command::Stop => {
                s.stops += 1;
                s.stopped = true;
                Observed::Stopped
            }
            Command::CaptureMuted(v) => {
                s.muted = v;
                Observed::CaptureMuted(v)
            }
            Command::Route(r) => Observed::Routed(r),
        };
        s.event = Some(Event {
            operation,
            result: Ok(observed),
        });
        Ok(())
    }
    fn revoke(&mut self, operation: Operation) -> Result<(), Failure> {
        let mut s = self.0.borrow_mut();
        s.stops += 1;
        s.stopped = true;
        s.event = Some(Event {
            operation,
            result: Ok(Observed::Stopped),
        });
        Ok(())
    }
    fn poll(&mut self, _: u64) -> Option<Event> {
        self.0.borrow_mut().event.take()
    }
    fn capture(&mut self, _: Session, out: &mut Frame) -> Result<(), Failure> {
        let mut s = self.0.borrow_mut();
        if s.stopped || s.muted {
            out.clear();
            return Err(Failure::Revoked);
        }
        s.captures += 1;
        out.set(SampleRate::Narrow, clock(), &[7; 160])
    }
    fn playback(&mut self, _: Session, frame: &Frame) -> Result<(), Failure> {
        let mut s = self.0.borrow_mut();
        if s.stopped {
            return Err(Failure::Revoked);
        }
        assert_eq!(frame.samples().len(), 160);
        s.playbacks += 1;
        Ok(())
    }
}
pub struct Worker(Rc<RefCell<State>>);
impl voice::Codec for Worker {
    fn supports(&self, f: voice::Format) -> bool {
        f == voice::Format {
            encoding: voice::Encoding::Pcmu,
            rate: SampleRate::Narrow,
            payload_type: 0,
        }
    }
    fn encode(
        &mut self,
        _: voice::Format,
        frame: &Frame,
        out: &mut [u8],
    ) -> Result<usize, Failure> {
        let out = out.get_mut(..160).ok_or(Failure::Capacity)?;
        if frame.samples().len() != out.len() {
            return Err(Failure::Invalid);
        }
        out.fill(7);
        Ok(out.len())
    }
    fn decode(
        &mut self,
        _: voice::Format,
        input: &[u8],
        at: u64,
        out: &mut Frame,
    ) -> Result<(), Failure> {
        if input.len() != 160 {
            return Err(Failure::Invalid);
        }
        out.set(SampleRate::Narrow, at, &[7; 160])
    }
    fn conceal(&mut self, _: voice::Format, at: u64, out: &mut Frame) -> Result<(), Failure> {
        out.set(SampleRate::Narrow, at, &[0; 160])
    }
    fn clear(&mut self) {
        self.0.borrow_mut().codec_clears += 1;
    }
    fn revoke(&mut self) {
        self.0.borrow_mut().codec_revokes += 1;
    }
}
