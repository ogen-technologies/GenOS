use gen_graphics::{GraphicsBackend, GraphicsError, supervisor::Recovery};
use gen_hal::{
    DisplayDevice, Surface,
    display::{Drain, Power},
};
use std::collections::VecDeque;
use std::{cell::Cell, rc::Rc};

struct Graphics {
    begins: usize,
    result: Recovery,
    bus: Option<Rc<Cell<u8>>>,
}
impl GraphicsBackend for Graphics {
    fn shutdown(&mut self) -> Result<(), GraphicsError> {
        panic!("use bounded recovery")
    }
    fn begin_recovery(&mut self) -> Recovery {
        if let Some(bus) = &self.bus {
            assert_eq!(
                bus.replace(2),
                0,
                "charger must release the shared channel first"
            );
        }
        self.begins += 1;
        self.result
    }
    fn capabilities(&self) -> gen_graphics::GraphicsCapabilities {
        panic!("no new renderer")
    }
    fn submission_cost(&self) -> gen_graphics::SubmissionCost {
        panic!("no submission")
    }
    fn submit(
        &mut self,
        _: &gen_graphics::SceneFrame<'_>,
    ) -> Result<gen_graphics::FrameToken, GraphicsError> {
        panic!("no drawing during drain")
    }
    fn completed(&mut self) -> Result<Option<gen_graphics::FrameToken>, GraphicsError> {
        panic!("no presentation")
    }
    fn invalidate(&mut self, _: u64) -> Result<(), GraphicsError> {
        panic!("service already locked")
    }
    fn upload(&mut self, _: gen_graphics::ImageUpload<'_>) -> Result<(), GraphicsError> {
        panic!("no upload")
    }
    fn available(&mut self) -> Result<bool, GraphicsError> {
        panic!("no rendering")
    }
}
struct Display {
    graphics: Option<Graphics>,
    recovery: VecDeque<Recovery>,
    polls: usize,
    failed: bool,
    cpu: bool,
    power: Vec<Power>,
    serviced: bool,
}
impl Display {
    fn new(gpu: bool) -> Self {
        Self {
            graphics: gpu.then_some(Graphics {
                begins: 0,
                result: Recovery::Pending,
                bus: None,
            }),
            recovery: VecDeque::new(),
            polls: 0,
            failed: false,
            cpu: true,
            power: Vec::new(),
            serviced: false,
        }
    }
}
impl DisplayDevice for Display {
    unsafe fn init() -> Result<Self, &'static str> {
        Err("mock only")
    }
    fn surface(&mut self) -> Surface<'_> {
        panic!("no CPU pixels before power handoff")
    }
    fn present(&mut self) {
        panic!("no presentation during drain")
    }
    fn set_power(&mut self, power: Power) {
        self.power.push(power);
    }
    fn graphics(&mut self) -> Option<&mut dyn GraphicsBackend> {
        self.graphics
            .as_mut()
            .map(|g| g as &mut dyn GraphicsBackend)
    }
    fn display_failed(&self) -> bool {
        self.failed
    }
    fn cpu_available(&self) -> bool {
        self.cpu
    }
    fn recover_graphics(&mut self) -> Recovery {
        assert!(
            core::mem::take(&mut self.serviced),
            "pending driver must keep receiving service"
        );
        self.polls += 1;
        let result = self.recovery.pop_front().unwrap_or(Recovery::Pending);
        if result == Recovery::Ready
            && let Some(bus) = self.graphics.as_ref().and_then(|g| g.bus.as_ref())
        {
            assert_eq!(bus.replace(0), 2, "only the GPU may release its lease");
        }
        result
    }
    fn service(&mut self) {
        self.serviced = true;
    }
}

#[test]
fn power_handoff_does_not_start_the_rescue_deadline_while_gpu_owns_the_bus() {
    use gen_hal::power::{Handoff, Preparation};
    use gen_system::power::Action;
    let bus = Rc::new(Cell::new(0));
    let mut display = Display::new(true);
    display.graphics.as_mut().unwrap().bus = Some(bus.clone());
    // A healthy GPU retirement can exceed the RTC's 500 ms deadline while
    // remaining well inside its own two-second DMA/power contract.
    display.recovery = (0..10)
        .map(|_| Recovery::Pending)
        .chain([Recovery::Ready])
        .collect();
    let mut handoff = Handoff::default();
    let mut final_began = None;
    let mut quiesce_calls = 0;
    let mut final_calls = 0;
    let mut outcome = Preparation::Pending;
    for now in (0..2_000_000).step_by(100_000) {
        outcome = handoff.poll(
            Action::Shutdown,
            now,
            Some(&mut display),
            |_, _| {
                quiesce_calls += 1;
                assert_ne!(bus.get(), 2);
                bus.set(1);
                if now >= 300_000 {
                    bus.set(0);
                    Preparation::Ready
                } else {
                    Preparation::Pending
                }
            },
            |_, _| {
                final_calls += 1;
                assert_eq!(bus.get(), 0, "RTC must not race a live GPU transaction");
                let start = *final_began.get_or_insert(now);
                assert!(now - start < 500_000, "the RTC deadline was not widened");
                if now == start {
                    Preparation::Pending
                } else {
                    Preparation::Ready
                }
            },
        );
        if outcome != Preparation::Pending {
            break;
        }
    }
    assert_eq!(outcome, Preparation::Ready);
    assert_eq!(quiesce_calls, 4);
    assert_eq!(final_calls, 2);
    assert!(final_began.unwrap() > 1_000_000);
    assert_eq!(display.graphics.as_ref().unwrap().begins, 1);
    assert_eq!(
        handoff.poll(
            Action::Shutdown,
            2_000_000,
            Some(&mut display),
            |_, _| panic!("terminal quiescence"),
            |_, _| panic!("terminal finalization")
        ),
        Preparation::Ready
    );
}

#[test]
fn power_handoff_rejects_failed_graphics_and_clock_jumps_before_final_rtc_io() {
    use gen_hal::power::{Handoff, Preparation};
    use gen_system::power::Action;
    for reversed in [true, false] {
        let mut display = Display::new(true);
        display.graphics.as_mut().unwrap().result = Recovery::Unavailable;
        let mut handoff = Handoff::default();
        assert_eq!(
            handoff.poll(
                Action::Shutdown,
                100,
                Some(&mut display),
                |_, _| Preparation::Ready,
                |_, _| panic!("RTC before graphics")
            ),
            Preparation::Pending
        );
        assert_eq!(
            handoff.poll(
                Action::Shutdown,
                if reversed { 99 } else { 101 },
                Some(&mut display),
                |_, _| panic!("quiescence already done"),
                |_, _| panic!("unsafe RTC release")
            ),
            Preparation::Failed
        );
        assert_eq!(
            handoff.poll(
                Action::Shutdown,
                102,
                Some(&mut display),
                |_, _| panic!("terminal failure"),
                |_, _| panic!("terminal failure")
            ),
            Preparation::Failed
        );
    }
    let mut display = Display::new(false);
    let mut handoff = Handoff::default();
    assert_eq!(
        handoff.poll(
            Action::Shutdown,
            0,
            Some(&mut display),
            |_, _| Preparation::Ready,
            |_, _| panic!("not finalized")
        ),
        Preparation::Pending
    );
    assert_eq!(
        handoff.poll(
            Action::Shutdown,
            3_000_000,
            Some(&mut display),
            |_, _| panic!("already quiescent"),
            |_, _| panic!("not finalized")
        ),
        Preparation::Pending
    );
    assert_eq!(
        handoff.poll(
            Action::Shutdown,
            6_000_000,
            Some(&mut display),
            |_, _| panic!("expired"),
            |_, _| panic!("expired before final IO")
        ),
        Preparation::Failed
    );
}

#[test]
fn cpu_handoff_darkens_once_and_does_not_create_a_renderer() {
    let mut display = Display::new(false);
    let mut drain = Drain::default();
    assert_eq!(drain.poll(&mut display, 10), Recovery::Ready);
    assert_eq!(drain.poll(&mut display, 20), Recovery::Ready);
    assert_eq!(
        display.power,
        [Power {
            on: false,
            brightness: 0
        }]
    );
    assert_eq!(display.polls, 0);
    assert!(core::mem::size_of::<Drain>() <= 32);
}

#[test]
fn hardware_handoff_waits_for_the_driver_proof_without_drawing_or_restarting() {
    let mut display = Display::new(true);
    display.recovery = VecDeque::from([Recovery::Pending, Recovery::Pending, Recovery::Ready]);
    let mut drain = Drain::default();
    for now in 0..3 {
        assert_eq!(drain.poll(&mut display, now), Recovery::Pending);
    }
    assert_eq!(drain.poll(&mut display, 3), Recovery::Ready);
    assert_eq!(drain.poll(&mut display, 4), Recovery::Ready);
    assert_eq!(display.graphics.unwrap().begins, 1);
    assert_eq!(display.polls, 3);
    assert_eq!(display.power.len(), 1);
}

#[test]
fn uncertain_driver_and_expired_or_reversed_time_never_authorize_power_handoff() {
    for case in 0..6 {
        let mut display = Display::new(case >= 2);
        match case {
            0 => display.failed = true,
            1 => display.cpu = false,
            2 => display.graphics.as_mut().unwrap().result = Recovery::Unavailable,
            3 => display.recovery.push_back(Recovery::Unavailable),
            _ => {}
        }
        let mut drain = Drain::default();
        let first = drain.poll(&mut display, 10);
        if case < 3 {
            assert_eq!(first, Recovery::Unavailable);
        } else {
            assert_eq!(first, Recovery::Pending);
            let time = match case {
                4 => 9,
                5 => 2_000_010,
                _ => 11,
            };
            assert_eq!(drain.poll(&mut display, time), Recovery::Unavailable);
        }
        let polls = display.polls;
        display.failed = false;
        display.cpu = true;
        display.recovery.push_back(Recovery::Ready);
        assert_eq!(drain.poll(&mut display, 2_000_011), Recovery::Unavailable);
        assert_eq!(display.polls, polls);
        assert_eq!(display.power.len(), 1);
    }
}
