//! Count allocations in the complete owner/driver progression, not only the
//! PCM copy. The fixture uses fixed storage exactly like an admitted BSP.
use gen_hal::audio::*;
use gen_media::audio::{Owner, Phase};
use std::cell::Cell;

thread_local! { static ALLOCATIONS: Cell<Option<usize>> = const { Cell::new(None) }; }
struct Counting;
unsafe impl std::alloc::GlobalAlloc for Counting {
    unsafe fn alloc(&self, layout: std::alloc::Layout) -> *mut u8 {
        ALLOCATIONS.with(|count| {
            if let Some(n) = count.get() {
                count.set(Some(n + 1));
            }
        });
        // SAFETY: forwards the unchanged allocator contract to System.
        unsafe { std::alloc::System.alloc(layout) }
    }
    unsafe fn dealloc(&self, pointer: *mut u8, layout: std::alloc::Layout) {
        // SAFETY: pointer and layout originate from System above.
        unsafe { std::alloc::System.dealloc(pointer, layout) }
    }
    unsafe fn realloc(&self, pointer: *mut u8, layout: std::alloc::Layout, n: usize) -> *mut u8 {
        ALLOCATIONS.with(|count| {
            if let Some(n) = count.get() {
                count.set(Some(n + 1));
            }
        });
        // SAFETY: forwards the unchanged allocator contract to System.
        unsafe { std::alloc::System.realloc(pointer, layout, n) }
    }
}
#[global_allocator]
static ALLOCATOR: Counting = Counting;

struct Driver {
    rate: SampleRate,
    event: Option<Event>,
    at: u64,
}
impl Device for Driver {
    fn capabilities(&self) -> Capabilities {
        Capabilities {
            rates: 7,
            routes: 3,
            capture: true,
        }
    }
    fn command(&mut self, operation: Operation, command: Command) -> Result<(), Failure> {
        if self.event.is_some() {
            return Err(Failure::Busy);
        }
        let observed = match command {
            Command::Start(config) => {
                self.rate = config.rate;
                Observed::Started(config)
            }
            Command::Stop => Observed::Stopped,
            Command::Route(route) => Observed::Routed(route),
            Command::CaptureMuted(muted) => Observed::CaptureMuted(muted),
        };
        self.event = Some(Event {
            operation,
            result: Ok(observed),
        });
        Ok(())
    }
    fn poll(&mut self, _: u64) -> Option<Event> {
        self.event.take()
    }
    fn revoke(&mut self, operation: Operation) -> Result<(), Failure> {
        self.event = Some(Event {
            operation,
            result: Ok(Observed::Stopped),
        });
        Ok(())
    }
    fn capture(&mut self, _: Session, out: &mut Frame) -> Result<(), Failure> {
        self.at += FRAME_MICROS;
        out.set(
            self.rate,
            self.at,
            &[31; MAX_SAMPLES][..self.rate.samples()],
        )
    }
    fn playback(&mut self, _: Session, _: &Frame) -> Result<(), Failure> {
        Ok(())
    }
}

#[test]
fn pcm_control_and_revocation_do_not_allocate_at_any_supported_rate() {
    for rate in [SampleRate::Narrow, SampleRate::Wide, SampleRate::Device] {
        let mut owner = Owner::new(
            Driver {
                rate,
                event: None,
                at: 0,
            },
            7,
        )
        .unwrap();
        let mut frame = Frame::new();
        ALLOCATIONS.with(|c| c.set(Some(0)));
        owner
            .start(
                Configuration {
                    rate,
                    route: Route::Earpiece,
                    capture: true,
                },
                0,
            )
            .unwrap();
        owner.poll(1).unwrap();
        for i in 1..=256u64 {
            let now = i * FRAME_MICROS;
            owner.capture(&mut frame, now).unwrap();
            owner.playback(&frame, now).unwrap();
        }
        owner.route(Route::Speaker, 6_000_000).unwrap();
        owner.poll(6_000_001).unwrap();
        owner.mute(true, 6_000_002).unwrap();
        owner.poll(6_000_003).unwrap();
        assert_eq!(owner.capture(&mut frame, 6_000_004), Err(Failure::Revoked));
        assert!(frame.samples().is_empty());
        owner.revoke(6_000_005).unwrap();
        owner.poll(6_000_006).unwrap();
        assert_eq!(owner.phase(), Phase::Idle);
        assert_eq!(owner.deadline(), None);
        let count = ALLOCATIONS.with(|c| c.replace(None)).unwrap();
        assert_eq!(count, 0);
    }
}
