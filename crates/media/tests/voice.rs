//! Scripted codec and hardware owners exercise transport/lifetime composition;
//! this is not a conformance test for a production audio codec or radio.
use gen_hal::audio::*;
use gen_media::{rtp, voice::*};
use std::{
    cell::{Cell, RefCell},
    rc::Rc,
};

thread_local! { static ALLOCS: Cell<Option<usize>> = const { Cell::new(None) }; }
struct Counting;
unsafe impl std::alloc::GlobalAlloc for Counting {
    unsafe fn alloc(&self, layout: std::alloc::Layout) -> *mut u8 {
        ALLOCS.with(|v| {
            if let Some(n) = v.get() {
                v.set(Some(n + 1));
            }
        });
        // SAFETY: unchanged allocation contract forwarded to System.
        unsafe { std::alloc::System.alloc(layout) }
    }
    unsafe fn dealloc(&self, p: *mut u8, layout: std::alloc::Layout) {
        // SAFETY: allocation originates from System above.
        unsafe { std::alloc::System.dealloc(p, layout) }
    }
    unsafe fn realloc(&self, p: *mut u8, layout: std::alloc::Layout, size: usize) -> *mut u8 {
        ALLOCS.with(|v| {
            if let Some(n) = v.get() {
                v.set(Some(n + 1));
            }
        });
        // SAFETY: unchanged allocation contract forwarded to System.
        unsafe { std::alloc::System.realloc(p, layout, size) }
    }
}
#[global_allocator]
static ALLOCATOR: Counting = Counting;
#[derive(Default)]
struct AudioBus {
    event: Option<Event>,
    capture: usize,
    played: usize,
    last: i16,
    at: u64,
    revoked: bool,
    playback_busy: bool,
}
struct Audio(Rc<RefCell<AudioBus>>);
impl Device for Audio {
    fn capabilities(&self) -> Capabilities {
        Capabilities {
            rates: 3,
            routes: 3,
            capture: true,
        }
    }
    fn command(&mut self, operation: Operation, command: Command) -> Result<(), Failure> {
        let mut b = self.0.borrow_mut();
        if b.event.is_some() {
            return Err(Failure::Busy);
        }
        let result = Ok(match command {
            Command::Start(c) => Observed::Started(c),
            Command::Stop => Observed::Stopped,
            Command::Route(r) => Observed::Routed(r),
            Command::CaptureMuted(v) => Observed::CaptureMuted(v),
        });
        b.event = Some(Event { operation, result });
        Ok(())
    }
    fn revoke(&mut self, operation: Operation) -> Result<(), Failure> {
        let mut b = self.0.borrow_mut();
        b.revoked = true;
        b.event = Some(Event {
            operation,
            result: Ok(Observed::Stopped),
        });
        Ok(())
    }
    fn poll(&mut self, now: u64) -> Option<Event> {
        let mut b = self.0.borrow_mut();
        b.at = now;
        b.event.take()
    }
    fn capture(&mut self, _: Session, out: &mut Frame) -> Result<(), Failure> {
        let mut b = self.0.borrow_mut();
        b.capture += 1;
        out.set(SampleRate::Narrow, b.at, &[7; 160])
    }
    fn playback(&mut self, _: Session, frame: &Frame) -> Result<(), Failure> {
        let mut b = self.0.borrow_mut();
        if b.playback_busy {
            return Err(Failure::Busy);
        }
        b.played += 1;
        b.last = frame.samples()[0];
        Ok(())
    }
}
#[derive(Default)]
struct CodecBus {
    encode_busy: bool,
    decode_busy: bool,
    clears: usize,
    revoked: bool,
}
struct Worker(Rc<RefCell<CodecBus>>);
impl Codec for Worker {
    fn supports(&self, f: Format) -> bool {
        f == format() && !self.0.borrow().revoked
    }
    fn encode(&mut self, _: Format, frame: &Frame, out: &mut [u8]) -> Result<usize, Failure> {
        if self.0.borrow().encode_busy {
            out[0] = 0xff;
            return Err(Failure::Busy);
        }
        out[..2].copy_from_slice(&frame.samples()[0].to_be_bytes());
        Ok(2)
    }
    fn decode(&mut self, _: Format, input: &[u8], at: u64, out: &mut Frame) -> Result<(), Failure> {
        if self.0.borrow().decode_busy {
            return Err(Failure::Busy);
        }
        if input.len() != 2 {
            return Err(Failure::Invalid);
        }
        let n = i16::from_be_bytes([input[0], input[1]]);
        out.set(SampleRate::Narrow, at, &[n; 160])
    }
    fn conceal(&mut self, _: Format, at: u64, out: &mut Frame) -> Result<(), Failure> {
        out.set(SampleRate::Narrow, at, &[0; 160])
    }
    fn clear(&mut self) {
        self.0.borrow_mut().clears += 1;
    }
    fn revoke(&mut self) {
        self.0.borrow_mut().revoked = true;
    }
}
struct WireBus {
    input: [[u8; MAX_PACKET]; 4],
    lengths: [usize; 4],
    count: usize,
    output: [u8; MAX_PACKET],
    output_len: usize,
    sent: usize,
    busy: bool,
    revoked: bool,
    discarded: usize,
}
impl Default for WireBus {
    fn default() -> Self {
        Self {
            input: [[0; MAX_PACKET]; 4],
            lengths: [0; 4],
            count: 0,
            output: [0; MAX_PACKET],
            output_len: 0,
            sent: 0,
            busy: false,
            revoked: false,
            discarded: 0,
        }
    }
}
struct Wire(Rc<RefCell<WireBus>>);
impl Transport for Wire {
    fn send(&mut self, p: &[u8]) -> Result<(), Failure> {
        let mut b = self.0.borrow_mut();
        assert!(!b.revoked);
        if b.busy {
            return Err(Failure::Busy);
        }
        b.output[..p.len()].copy_from_slice(p);
        b.output_len = p.len();
        b.sent += 1;
        Ok(())
    }
    fn receive(&mut self, out: &mut [u8]) -> Result<Option<usize>, Failure> {
        let mut b = self.0.borrow_mut();
        assert!(!b.revoked);
        if b.count == 0 {
            return Ok(None);
        }
        let n = b.lengths[0];
        out[..n].copy_from_slice(&b.input[0][..n]);
        b.input.rotate_left(1);
        b.lengths.rotate_left(1);
        b.count -= 1;
        Ok(Some(n))
    }
    fn discard(&mut self) {
        let mut b = self.0.borrow_mut();
        b.count = 0;
        b.input.fill([0; MAX_PACKET]);
        b.discarded += 1;
    }
    fn revoke(&mut self) {
        self.discard();
        self.0.borrow_mut().revoked = true;
    }
}
impl PeerBinding for Wire {
    type Peer = ();
    fn bind_peer(&mut self, _: ()) -> Result<(), Failure> {
        if self.0.borrow().revoked {
            Err(Failure::Revoked)
        } else {
            Ok(())
        }
    }
}
type Pipe = Pipeline<Audio, Worker, Wire>;
struct Fixture {
    pipeline: Pipe,
    a: Rc<RefCell<AudioBus>>,
    c: Rc<RefCell<CodecBus>>,
    w: Rc<RefCell<WireBus>>,
}
fn format() -> Format {
    Format {
        encoding: Encoding::Pcmu,
        rate: SampleRate::Narrow,
        payload_type: 0,
    }
}
fn fixture() -> Fixture {
    let a = Rc::new(RefCell::new(AudioBus::default()));
    let c = Rc::new(RefCell::new(CodecBus::default()));
    let w = Rc::new(RefCell::new(WireBus::default()));
    let config = gen_media::voice::Configuration {
        format: format(),
        route: Route::Earpiece,
        local_ssrc: 17,
        sequence: u16::MAX,
        timestamp: u32::MAX - 10,
        remote_ssrc: Some(44),
        generation: 8,
    };
    let pipeline = Pipeline::new(
        Audio(a.clone()),
        Worker(c.clone()),
        Wire(w.clone()),
        config,
        0,
    )
    .unwrap();
    Fixture { pipeline, a, c, w }
}
fn active(f: &mut Fixture) {
    f.pipeline.poll(0).unwrap();
    f.pipeline.activate(0).unwrap();
}
fn packet(f: &Fixture, seq: u16, ssrc: u32, sample: i16) {
    let mut w = f.w.borrow_mut();
    let slot = w.count;
    let len = rtp::encode(
        rtp::Header {
            marker: false,
            payload_type: 0,
            sequence: seq,
            timestamp: u32::from(seq) * 160,
            ssrc,
        },
        &[],
        None,
        &sample.to_be_bytes(),
        &mut w.input[slot],
    )
    .unwrap();
    w.lengths[slot] = len;
    w.count += 1;
}

#[test]
fn preparation_is_observed_and_rtp_clock_survives_sequence_wrap_and_hold() {
    let mut f = fixture();
    assert_eq!(f.pipeline.phase(), Phase::Preparing);
    assert_eq!(f.pipeline.bind_peer(()), Err(Failure::Stale));
    assert_eq!(f.pipeline.activate(0), Err(Failure::Busy));
    assert!(f.pipeline.transport_mut().is_none());
    f.pipeline.poll(0).unwrap();
    f.pipeline.bind_peer(()).unwrap();
    assert_eq!(f.w.borrow().sent, 0);
    f.pipeline.activate(0).unwrap();
    assert_eq!(f.pipeline.bind_peer(()), Err(Failure::Stale));
    f.pipeline.poll(20_000).unwrap();
    {
        let w = f.w.borrow();
        let p = rtp::Packet::parse(&w.output[..w.output_len]).unwrap();
        assert_eq!(p.header.sequence, u16::MAX);
        assert_eq!(p.header.timestamp, u32::MAX - 10);
    }
    f.pipeline.hold(true, 30_000).unwrap();
    f.pipeline.poll(30_001).unwrap();
    let captures = f.a.borrow().capture;
    assert!(f.pipeline.deadline().is_none());
    f.pipeline.poll(60_000).unwrap();
    assert_eq!(f.a.borrow().capture, captures);
    f.pipeline.hold(false, 80_000).unwrap();
    f.pipeline.poll(80_000).unwrap();
    let w = f.w.borrow();
    let p = rtp::Packet::parse(&w.output[..w.output_len]).unwrap();
    assert_eq!(p.header.sequence, 0);
    assert_eq!(p.header.timestamp, (u32::MAX - 10).wrapping_add(480));
}

#[test]
fn receive_payload_survives_busy_decoder_and_simultaneous_transmit() {
    let mut f = fixture();
    active(&mut f);
    packet(&f, 10, 44, 93);
    f.pipeline.poll(20_000).unwrap();
    f.c.borrow_mut().decode_busy = true;
    f.pipeline.poll(60_000).unwrap();
    assert_eq!(f.a.borrow().played, 0);
    assert!(f.pipeline.deadline().is_some_and(|t| t > 60_000));
    f.c.borrow_mut().decode_busy = false;
    f.pipeline.poll(80_000).unwrap();
    assert_eq!(f.a.borrow().last, 93);
    assert_eq!(f.pipeline.statistics().played, 1);
    assert!(f.w.borrow().sent >= 3);
}

#[test]
fn held_or_revoked_session_cannot_publish_queued_private_frames() {
    let mut f = fixture();
    active(&mut f);
    f.w.borrow_mut().busy = true;
    packet(&f, 1, 44, 99);
    f.pipeline.poll(20_000).unwrap();
    assert_eq!(f.w.borrow().sent, 0);
    f.pipeline.hold(true, 21_000).unwrap();
    f.w.borrow_mut().busy = false;
    f.pipeline.poll(60_000).unwrap();
    assert_eq!(f.w.borrow().sent, 0);
    assert_eq!(f.a.borrow().played, 0);
    assert!(f.c.borrow().clears > 0);
    f.pipeline.revoke(70_000).unwrap();
    assert!(f.a.borrow().revoked && f.c.borrow().revoked && f.w.borrow().revoked);
    f.pipeline.poll(70_001).unwrap();
    assert_eq!(f.pipeline.phase(), Phase::Stopped);
    assert!(f.pipeline.deadline().is_none());
    assert!(f.pipeline.transport_mut().is_none());
    assert_eq!(f.pipeline.activate(80_000), Err(Failure::Revoked));
}

#[test]
fn congestion_expires_old_voice_and_cannot_create_an_immediate_wakeup_loop() {
    let mut f = fixture();
    active(&mut f);
    f.w.borrow_mut().busy = true;
    for t in [20_000, 40_000, 60_000, 80_000, 100_000] {
        f.pipeline.poll(t).unwrap();
        assert!(f.pipeline.deadline().is_some_and(|n| n > t));
    }
    assert!(f.pipeline.statistics().expired > 0);
    f.w.borrow_mut().busy = false;
    f.pipeline.poll(120_000).unwrap();
    assert_eq!(f.w.borrow().sent, 1);
}

#[test]
fn wrong_source_is_discarded_and_clock_rollback_revokes_every_owner() {
    let mut f = fixture();
    active(&mut f);
    packet(&f, 1, 77, 31);
    packet(&f, 1, 44, 31);
    f.pipeline.poll(20_000).unwrap();
    assert_eq!(f.pipeline.statistics().discarded, 1);
    assert_eq!(f.pipeline.statistics().received, 1);
    assert_eq!(f.pipeline.poll(19_999), Err(Failure::ClockRollback));
    assert_eq!(f.pipeline.phase(), Phase::Failed);
    assert!(f.w.borrow().revoked);
    assert!(f.a.borrow().revoked);
}

#[test]
fn voice_progression_and_teardown_have_fixed_memory_and_zero_allocations() {
    let mut f = fixture();
    assert!(size_of::<Pipe>() < 20 * 1024);
    ALLOCS.with(|v| v.set(Some(0)));
    active(&mut f);
    for i in 1..=256 {
        packet(&f, i, 44, 23);
        f.pipeline.poll(u64::from(i) * 20_000).unwrap();
    }
    f.pipeline.revoke(5_140_000).unwrap();
    f.pipeline.poll(5_140_001).unwrap();
    let allocations = ALLOCS.with(|v| v.replace(None).unwrap());
    assert_eq!(allocations, 0);
    assert_eq!(f.pipeline.statistics().sent, 256);
    assert!(f.pipeline.statistics().played > 250);
}

#[test]
fn telephone_events_share_rtp_sequence_and_do_not_retry_ambiguously() {
    let mut f = fixture();
    active(&mut f);
    f.pipeline.poll(20_000).unwrap();
    let stamp = f.pipeline.rtp_timestamp_at(30_000).unwrap();
    let event = gen_media::dtmf::Event {
        code: 3,
        end: true,
        volume: 10,
        duration: 800,
    };
    f.w.borrow_mut().busy = true;
    assert_eq!(
        f.pipeline
            .send_telephone_event(101, stamp, true, event, 30_000),
        Err(Failure::Busy)
    );
    f.w.borrow_mut().busy = false;
    f.pipeline
        .send_telephone_event(101, stamp, true, event, 32_000)
        .unwrap();
    {
        let w = f.w.borrow();
        let p = rtp::Packet::parse(&w.output[..w.output_len]).unwrap();
        assert_eq!(p.header.sequence, 0);
        assert_eq!(p.header.ssrc, 17);
        assert_eq!(p.header.payload_type, 101);
        assert_eq!(gen_media::dtmf::Event::parse(p.payload).unwrap(), event);
    }
    f.pipeline.poll(40_000).unwrap();
    {
        let w = f.w.borrow();
        assert_eq!(
            rtp::Packet::parse(&w.output[..w.output_len])
                .unwrap()
                .header
                .sequence,
            1
        );
    }
    f.pipeline.hold(true, 41_000).unwrap();
    assert_eq!(
        f.pipeline
            .send_telephone_event(101, stamp, false, event, 41_000),
        Err(Failure::Revoked)
    );
}
