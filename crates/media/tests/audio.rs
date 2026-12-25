use gen_hal::audio::*;
use gen_media::audio::{Owner, Phase};
use std::{cell::RefCell, collections::VecDeque, rc::Rc};

#[derive(Default)]
struct Bus {
    commands: Vec<(Operation, Command)>,
    events: VecDeque<Event>,
    captures: usize,
    command_failure: Option<Failure>,
}
struct Driver(Rc<RefCell<Bus>>);
impl Device for Driver {
    fn capabilities(&self) -> Capabilities {
        Capabilities {
            rates: 7,
            routes: 3,
            capture: true,
        }
    }
    fn command(&mut self, op: Operation, command: Command) -> Result<(), Failure> {
        self.0.borrow_mut().commands.push((op, command));
        match self.0.borrow_mut().command_failure.take() {
            Some(error) => Err(error),
            None => Ok(()),
        }
    }
    fn poll(&mut self, _: u64) -> Option<Event> {
        self.0.borrow_mut().events.pop_front()
    }
    fn revoke(&mut self, operation: Operation) -> Result<(), Failure> {
        self.0
            .borrow_mut()
            .commands
            .push((operation, Command::Stop));
        Ok(())
    }
    fn capture(&mut self, _: Session, out: &mut Frame) -> Result<(), Failure> {
        self.0.borrow_mut().captures += 1;
        out.set(SampleRate::Wide, 100, &[12; 320])
    }
    fn playback(&mut self, _: Session, _: &Frame) -> Result<(), Failure> {
        Ok(())
    }
}
fn setup() -> (Owner<Driver>, Rc<RefCell<Bus>>) {
    let bus = Rc::new(RefCell::new(Bus::default()));
    (Owner::new(Driver(bus.clone()), 17).unwrap(), bus)
}
fn config() -> Configuration {
    Configuration {
        rate: SampleRate::Wide,
        route: Route::Earpiece,
        capture: true,
    }
}
fn complete(bus: &Rc<RefCell<Bus>>, value: Observed) {
    let operation = bus.borrow().commands.last().unwrap().0;
    bus.borrow_mut().events.push_back(Event {
        operation,
        result: Ok(value),
    });
}
fn start(owner: &mut Owner<Driver>, bus: &Rc<RefCell<Bus>>) {
    owner.start(config(), 1).unwrap();
    assert_eq!(owner.phase(), Phase::Starting);
    complete(bus, Observed::Started(config()));
    owner.poll(2).unwrap();
    assert_eq!(owner.phase(), Phase::Running);
}

#[test]
fn acceptance_is_not_ready_and_route_waits_for_observed_hardware() {
    let (mut owner, bus) = setup();
    owner.start(config(), 1).unwrap();
    let mut frame = Frame::new();
    assert_eq!(owner.capture(&mut frame, 2), Err(Failure::Revoked));
    assert_eq!(bus.borrow().captures, 0);
    assert!(owner.configuration().is_none());
    complete(&bus, Observed::Started(config()));
    owner.poll(3).unwrap();
    owner.route(Route::Speaker, 4).unwrap();
    assert_eq!(owner.configuration().unwrap().route, Route::Earpiece);
    complete(&bus, Observed::Routed(Route::Speaker));
    owner.poll(5).unwrap();
    assert_eq!(owner.configuration().unwrap().route, Route::Speaker);
    assert_eq!(owner.route(Route::Bluetooth, 6), Err(Failure::Unsupported));
}

#[test]
fn revoke_supersedes_pending_start_and_late_events_cannot_resume_capture() {
    let (mut owner, bus) = setup();
    owner.start(config(), 1).unwrap();
    let old = bus.borrow().commands.last().unwrap().0;
    owner.revoke(2).unwrap();
    bus.borrow_mut().events.push_back(Event {
        operation: old,
        result: Ok(Observed::Started(config())),
    });
    owner.poll(3).unwrap();
    assert_eq!(owner.phase(), Phase::Stopping);
    let mut frame = Frame::new();
    frame.set(SampleRate::Wide, 1, &[9; 320]).unwrap();
    assert_eq!(owner.capture(&mut frame, 4), Err(Failure::Revoked));
    assert!(frame.samples().is_empty());
    complete(&bus, Observed::Stopped);
    owner.poll(5).unwrap();
    assert_eq!(owner.phase(), Phase::Idle);
    let next = owner.start(config(), 6).unwrap();
    assert_ne!(next, old.session);
}

#[test]
fn mute_during_unmute_keeps_private_audio_blocked_after_old_ack() {
    let (mut owner, bus) = setup();
    start(&mut owner, &bus);
    owner.mute(true, 3).unwrap();
    complete(&bus, Observed::CaptureMuted(true));
    owner.poll(4).unwrap();
    owner.mute(false, 5).unwrap();
    assert_eq!(owner.mute(true, 6), Err(Failure::Busy));
    complete(&bus, Observed::CaptureMuted(false));
    owner.poll(7).unwrap();
    let mut frame = Frame::new();
    assert_eq!(owner.capture(&mut frame, 100), Err(Failure::Revoked));
    assert_eq!(bus.borrow().captures, 0);
}

#[test]
fn deadlines_clock_rollback_and_mismatched_completion_quarantine_hardware() {
    for case in 0..3 {
        let (mut owner, bus) = setup();
        owner.start(config(), 10).unwrap();
        let failure = match case {
            0 => owner.poll(2_000_010),
            1 => owner.poll(9),
            _ => {
                complete(&bus, Observed::Routed(Route::Speaker));
                owner.poll(11)
            }
        }
        .unwrap_err();
        assert!(matches!(
            failure,
            Failure::Timeout | Failure::ClockRollback | Failure::Invalid
        ));
        assert_eq!(owner.phase(), Phase::RecoveryRequired);
        assert!(matches!(
            bus.borrow().commands.last().unwrap().1,
            Command::Stop
        ));
        complete(&bus, Observed::Stopped);
        assert!(owner.poll(3_000_000).is_err());
        assert_eq!(owner.phase(), Phase::RecoveryRequired);
    }
}

#[test]
fn pcm_is_full_frame_monotonic_and_never_truncated_or_replayed() {
    let (mut owner, bus) = setup();
    start(&mut owner, &bus);
    let mut frame = Frame::new();
    owner.capture(&mut frame, 100).unwrap();
    assert_eq!(frame.samples(), &[12; 320]);
    owner.playback(&frame, 100).unwrap();
    assert_eq!(owner.playback(&frame, 101), Err(Failure::Invalid));
    assert_eq!(owner.capture(&mut frame, 102), Err(Failure::Invalid));
    assert!(frame.samples().is_empty());
    assert_eq!(owner.phase(), Phase::RecoveryRequired);
}

#[test]
fn ambiguous_submission_quarantines_even_before_start_acknowledgement() {
    let (mut owner, bus) = setup();
    bus.borrow_mut().command_failure = Some(Failure::Transport);
    assert_eq!(owner.start(config(), 1), Err(Failure::Transport));
    assert_eq!(owner.phase(), Phase::RecoveryRequired);
    assert_eq!(bus.borrow().commands.len(), 2);
    assert_eq!(bus.borrow().commands.last().unwrap().1, Command::Stop);
    let mut frame = Frame::new();
    assert_eq!(owner.capture(&mut frame, 2), Err(Failure::Revoked));
    assert_eq!(bus.borrow().captures, 0);
    assert_eq!(owner.start(config(), 3), Err(Failure::Busy));
}

#[test]
fn rejected_busy_submission_can_retry_with_a_new_operation_identity() {
    let (mut owner, bus) = setup();
    bus.borrow_mut().command_failure = Some(Failure::Busy);
    assert_eq!(owner.start(config(), 1), Err(Failure::Busy));
    assert_eq!(owner.phase(), Phase::Idle);
    let first = bus.borrow().commands[0].0;
    owner.start(config(), 2).unwrap();
    let second = bus.borrow().commands[1].0;
    assert_ne!(first, second);
    assert!(second.sequence > first.sequence);
}

#[test]
fn revocation_bypasses_busy_control_queue_and_drains_stop_after_fault() {
    let (mut owner, bus) = setup();
    owner.start(config(), 1).unwrap();
    bus.borrow_mut().command_failure = Some(Failure::Busy);
    owner.revoke(2).unwrap();
    assert_eq!(owner.phase(), Phase::Stopping);
    assert_eq!(bus.borrow().commands.last().unwrap().1, Command::Stop);
    complete(&bus, Observed::Stopped);
    owner.poll(3).unwrap();
    assert_eq!(owner.phase(), Phase::Idle);

    bus.borrow_mut().command_failure = None;
    owner.start(config(), 4).unwrap();
    assert_eq!(owner.poll(2_000_004), Err(Failure::Timeout));
    complete(&bus, Observed::Stopped);
    assert_eq!(owner.poll(2_000_005), Err(Failure::Timeout));
    assert_eq!(owner.session(), None);
    assert_eq!(owner.deadline(), None);
    assert_eq!(owner.phase(), Phase::RecoveryRequired);
}

#[test]
fn a_burst_of_stale_events_respects_the_poll_budget() {
    let (mut owner, bus) = setup();
    owner.start(config(), 1).unwrap();
    let stale = Operation {
        session: Session {
            id: 1,
            generation: 16,
        },
        sequence: 1,
    };
    for _ in 0..9 {
        bus.borrow_mut().events.push_back(Event {
            operation: stale,
            result: Ok(Observed::Started(config())),
        });
    }
    assert_eq!(owner.poll(2), Ok(4));
    assert_eq!(bus.borrow().events.len(), 5);
    assert_eq!(owner.phase(), Phase::Starting);
}
