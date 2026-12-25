//! Development-only HAL bridge. Five explicit calibration contacts precede
//! all neutral input. No keyboard text, trajectories or general coordinates log.
use gen_hal::{InputDevice, InputEvent, TouchPhase, input::EventQueue};
use ogen_device_lab_agent::{
    calibration::{Guide, Point, View},
    pointer::{Phase, Pointer},
};
use ogen_t40_port::touch;

pub struct Input;
struct Bridge {
    guide: Guide,
    pointer: Pointer,
    queue: EventQueue<16>,
    available: bool,
    failed: bool,
    last_frame: u64,
    delivered: [u32; 4],
    rejected: u32,
}
static mut BRIDGE: Option<Bridge> = None;
const PROFILE: &[u8] = include_bytes!(env!("GEN_OS_TOUCH_CALIBRATION"));
fn with<R>(f: impl FnOnce(&mut Bridge) -> R) -> Option<R> {
    let _guard = crate::scheduler::InterruptGuard::new();
    // Only the supervisor owns this object. IRQ/service tasks never access it;
    // the short guard also excludes preemption during presentation snapshots.
    let pointer = &raw mut BRIDGE;
    unsafe { (&mut *pointer).as_mut().map(f) }
}
fn now() -> u64 {
    super::super::ticks() / (super::super::HZ / 1000)
}
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct Overlay {
    pub view: View,
    pub target: Option<Point>,
    pub available: bool,
    pub failed: bool,
}
pub fn overlay() -> Option<Overlay> {
    with(|b| {
        (!b.guide.view().ready).then(|| Overlay {
            view: b.guide.view(),
            target: b.guide.target(),
            available: b.available,
            failed: b.failed,
        })
    })
    .flatten()
}
pub fn transport_ready() {
    with(|b| {
        b.available = true;
        b.failed = false;
        b.last_frame = now();
    });
}
pub fn unavailable() {
    with(|b| {
        b.available = false;
        b.failed = true;
        b.cancel();
    });
}
pub fn sample(frame: &touch::Frame) {
    let mut points = [Point::new(0, 0); touch::MAX_CONTACTS];
    let mut count = 0;
    let mut rejected = 0;
    for contact in frame.contacts() {
        if let Some((x, y)) = contact.sensor_coordinates() {
            points[count] = Point::new(x, y);
            count += 1;
        } else {
            rejected += 1;
        }
    }
    with(|b| {
        b.rejected = b.rejected.saturating_add(rejected);
        if rejected > 0 {
            super::trace::record(0x104, u64::from(b.rejected), 0);
        }
        if count == 0 && !frame.contacts().is_empty() {
            b.last_frame = now();
            b.cancel();
            return;
        }
        b.sample(&points[..count], now());
    });
}
impl Bridge {
    fn enqueue(&mut self, event: ogen_device_lab_agent::pointer::Event) {
        let phase = match event.phase {
            Phase::Down => TouchPhase::Down,
            Phase::Move => TouchPhase::Move,
            Phase::Up => TouchPhase::Up,
            Phase::Cancel => TouchPhase::Cancel,
        };
        self.queue.push_at(
            InputEvent::Touch {
                x: u32::from(event.position.x),
                y: u32::from(event.position.y),
                phase,
            },
            crate::timer::microseconds(),
        );
    }
    fn cancel(&mut self) {
        self.guide.invalidate();
        if let Some(event) = self.pointer.cancel() {
            self.enqueue(event);
        }
    }
    fn sample(&mut self, points: &[Point], now: u64) {
        self.last_frame = now;
        if !self.available {
            return;
        }
        if let Some(mapping) = self.guide.mapping() {
            if let Some(event) = self.pointer.feed(points, mapping, 800, 1280) {
                self.enqueue(event);
            }
            return;
        }
        let before = self.guide.view();
        self.guide.feed(points, now);
        let after = self.guide.view();
        if before.index != after.index || before.retries != after.retries {
            super::trace::record(0x100, after.index as u64, u64::from(after.retries));
            if after.index > before.index {
                let (raw, target) = self.guide.anchor(before.index).unwrap();
                super::trace::record(
                    0x110 + before.index as u32,
                    (u64::from(raw.x) << 32) | u64::from(raw.y),
                    (u64::from(target.x) << 32) | u64::from(target.y),
                );
            }
            if after.ready {
                super::trace::record(
                    0x101,
                    (800u64 << 32) | 1280,
                    u64::from(self.guide.residual_sq()),
                );
            }
        }
    }
}
impl InputDevice for Input {
    unsafe fn init() -> Result<Self, &'static str> {
        if super::usb_diag::ENABLED && !super::runtime_trial::enabled() {
            return Err("public laboratory boot has no input capability");
        }
        let _guard = crate::scheduler::InterruptGuard::new();
        super::power::initialize();
        if super::boot_mode::charge_only() {
            // The power key is sufficient to leave headless charging. Do not
            // load touch firmware or let its controller gate this boot path.
            return Ok(Self);
        }
        let pointer = &raw mut BRIDGE;
        if unsafe { (&*pointer).is_some() } {
            return Err("native input already owned");
        }
        let mut pointer_state = Pointer::default();
        let _ = pointer_state.cancel();
        unsafe {
            *pointer = Some(Bridge {
                guide: Guide::from_profile(PROFILE, 800, 1280)
                    .unwrap_or_else(|| Guide::new(800, 1280).unwrap()),
                pointer: pointer_state,
                queue: EventQueue::new(),
                available: false,
                failed: false,
                last_frame: 0,
                delivered: [0; 4],
                rejected: 0,
            });
        }
        with(|b| {
            if b.guide.view().ready {
                super::trace::record(0x105, 1, 0);
                super::trace::record(0x100, 5, 0);
                for index in 0..5 {
                    let (raw, target) = b.guide.anchor(index).unwrap();
                    super::trace::record(
                        0x110 + index as u32,
                        (u64::from(raw.x) << 32) | u64::from(raw.y),
                        (u64::from(target.x) << 32) | u64::from(target.y),
                    );
                }
                super::trace::record(
                    0x101,
                    (800u64 << 32) | 1280,
                    u64::from(b.guide.residual_sq()),
                );
            }
        });
        // Complete reset/firmware loading before timer initialization and the
        // resident maintenance loop can start a deferred charger transaction.
        // Cold preparation must never be hidden inside a warm progress turn.
        drop(_guard);
        super::input_survey::capture();
        Ok(Self)
    }
    fn poll(&mut self) -> Option<InputEvent> {
        self.poll_sample().map(|sample| sample.event)
    }
    fn poll_sample(&mut self) -> Option<gen_hal::InputSample> {
        if super::boot_mode::charge_only() {
            return super::power::poll_button().map(|b| {
                gen_hal::InputSample::observed(
                    InputEvent::SystemButton(b),
                    crate::timer::microseconds(),
                )
            });
        }
        if let Some(button) = super::power::poll_button() {
            with(|b| {
                b.queue.push_at(
                    InputEvent::SystemButton(button),
                    crate::timer::microseconds(),
                )
            });
        }
        with(|b| {
            if b.available && now().saturating_sub(b.last_frame) > 150 {
                b.cancel();
            }
            let sample = b.queue.pop_sample()?;
            let event = sample.event;
            super::runtime_trial::input(event);
            if let InputEvent::Touch { phase, .. } = event {
                let index = match phase {
                    TouchPhase::Down => 0,
                    TouchPhase::Up => 1,
                    TouchPhase::Move => 2,
                    TouchPhase::Cancel => 3,
                };
                b.delivered[index] = b.delivered[index].saturating_add(1);
                if phase != TouchPhase::Move {
                    super::trace::record(
                        0x103,
                        (u64::from(b.delivered[0]) << 32) | u64::from(b.delivered[1]),
                        (u64::from(b.delivered[2]) << 32) | u64::from(b.delivered[3]),
                    );
                }
            }
            Some(sample)
        })
        .flatten()
    }
}
