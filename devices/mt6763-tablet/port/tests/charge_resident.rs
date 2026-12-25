use ogen_t40_port::eta6963::{
    Error, Operation, Scope,
    service::{Measurements, Reply, Request, Service, State},
};
const HZ: u64 = 13_000_000;
const INITIAL: [u8; 12] = [8, 11, 149, 130, 137, 135, 99, 76, 164, 0, 128, 60];
struct Model {
    chip: [u8; 12],
    now: u64,
    writes: usize,
    mv: u16,
    ntc: u16,
}
impl Model {
    fn step(&mut self, s: &mut Service) {
        if let Some(request) = s.next(self.now).unwrap() {
            let reply = match request {
                Request::Measure => Reply::Measurements(Measurements {
                    observed_at: self.now,
                    voltage_mv: self.mv,
                    thermistor_mv: self.ntc,
                    supply_mv: 2800,
                    current_ua: 100_000,
                }),
                Request::Charger(Operation::Read(r)) => Reply::Charger(Some(self.chip[r as usize])),
                Request::Charger(Operation::Write(c)) => {
                    self.writes += 1;
                    self.chip[c.register() as usize] =
                        c.value() & if c.register() == 1 { !64 } else { 255 };
                    Reply::Charger(None)
                }
            };
            s.accept(Ok(reply), self.now).unwrap();
        }
        self.now = s.next_deadline().unwrap_or(self.now + HZ);
    }
    fn until(&mut self, s: &mut Service, state: State) {
        for _ in 0..500 {
            self.step(s);
            if s.state() == state {
                return;
            }
        }
        panic!("unbounded resident transition");
    }
}
fn model() -> Model {
    Model {
        chip: INITIAL,
        now: 0,
        writes: 0,
        mv: 3500,
        ntc: 820,
    }
}
#[test]
fn resident_below_transfer_reserve_charges_but_trial_cannot() {
    let mut m = model();
    let mut s = Service::in_scope(0, Scope::Resident);
    m.until(&mut s, State::Idle);
    assert!(s.active());
    let mut m = model();
    let mut s = Service::new(0);
    m.until(&mut s, State::Complete);
    assert!(!s.active());
    assert_eq!(s.reason(), Some(Error::Voltage));
}
#[test]
fn unplugged_boot_observes_without_writes_and_reconnect_uses_same_owner() {
    let mut m = model();
    m.chip[8] = 0;
    m.chip[10] = 0;
    let mut s = Service::in_scope(0, Scope::Resident);
    for _ in 0..500 {
        m.step(&mut s);
    }
    assert!(s.samples() > 3);
    assert_eq!(m.writes, 0);
    assert!(!s.active());
    m.chip[8] = 164;
    m.chip[10] = 128;
    m.until(&mut s, State::Idle);
    assert!(s.active());
    m.chip[8] = 0;
    m.chip[10] = 0;
    m.until(&mut s, State::Parked);
    assert_eq!(&m.chip[..8], &INITIAL[..8]);
    assert!(!s.active());
    let writes = m.writes;
    for _ in 0..200 {
        m.step(&mut s);
    }
    assert_eq!(m.writes, writes);
    m.chip[8] = 164;
    m.chip[10] = 128;
    m.until(&mut s, State::Idle);
    assert!(s.active());
    s.stop();
    m.until(&mut s, State::Complete);
    assert_eq!(m.chip, INITIAL);
}
#[test]
fn thermal_pause_does_not_rewrite_or_feed_and_recovers_only_on_fresh_cool_sample() {
    let mut m = model();
    let mut s = Service::in_scope(0, Scope::Resident);
    m.until(&mut s, State::Idle);
    m.ntc = 220;
    m.until(&mut s, State::Parked);
    assert_eq!(s.reason(), Some(Error::Temperature));
    assert!(
        !s.terminal_failure(),
        "a thermal pause is not a fatal bus error"
    );
    let writes = m.writes;
    let feeds = s.feeds();
    for _ in 0..500 {
        m.step(&mut s);
    }
    assert_eq!(m.writes, writes);
    assert_eq!(s.feeds(), feeds);
    assert_eq!(&m.chip[..8], &INITIAL[..8]);
    m.ntc = 820;
    m.until(&mut s, State::Idle);
    assert!(s.active());
    assert_eq!(s.reason(), None);
    assert!(!s.terminal_failure());
    s.stop();
    m.until(&mut s, State::Complete);
}
#[test]
fn hardware_faults_and_unsafe_voltage_cannot_cycle_the_safety_timer() {
    let mut m = model();
    let mut s = Service::in_scope(0, Scope::Resident);
    m.until(&mut s, State::Idle);
    m.chip[9] = 0x30;
    m.until(&mut s, State::Complete);
    assert_eq!(s.reason(), Some(Error::Readback));
    let writes = m.writes;
    m.chip[9] = 0;
    for _ in 0..100 {
        m.step(&mut s);
    }
    assert_eq!(writes, m.writes);
    for mv in [3119, 4251] {
        let mut m = model();
        m.mv = mv;
        let mut s = Service::in_scope(0, Scope::Resident);
        m.until(&mut s, State::Parked);
        for _ in 0..200 {
            m.step(&mut s);
        }
        assert_eq!(m.writes, 0);
        s.stop();
        m.until(&mut s, State::Complete);
    }
}
