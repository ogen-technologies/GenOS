use ogen_t40_port::charger_observation::{Error, Observation, Reader, Register, Snapshot};

struct Bus {
    values: [u8; 7],
    calls: Vec<Register>,
    fail: Option<usize>,
}

impl Default for Bus {
    fn default() -> Self {
        Self {
            values: [0x11, 0x2c, 0x08, 0x1b, 0x87, 0x2c, 0x11],
            calls: Vec::new(),
            fail: None,
        }
    }
}

impl Reader for Bus {
    fn read(&mut self, register: Register) -> Result<u8, Error> {
        let at = self.calls.len();
        self.calls.push(register);
        if self.fail == Some(at) {
            Err(Error::Timeout)
        } else {
            Ok(self.values[at])
        }
    }
}

fn complete(observation: &mut Observation, bus: &mut Bus) -> Result<Snapshot, Error> {
    for _ in 0..7 {
        if let Some(result) = observation.poll(bus) {
            return result;
        }
    }
    panic!("observation did not terminate within seven polls");
}

#[test]
fn service_polls_have_one_read_and_completed_observations_are_retained() {
    let mut bus = Bus::default();
    let mut observation = Observation::new();
    for expected in 1..=6 {
        assert_eq!(observation.poll(&mut bus), None);
        assert_eq!(bus.calls.len(), expected);
    }
    let result = observation.poll(&mut bus).unwrap().unwrap();
    assert_eq!(
        bus.calls,
        [
            Register::Identity,
            Register::Status,
            Register::Input,
            Register::Control,
            Register::Timer,
            Register::Status,
            Register::Identity
        ]
    );
    for _ in 0..20 {
        assert_eq!(observation.poll(&mut bus), Some(Ok(result)));
    }
    assert_eq!(bus.calls.len(), 7);
    assert_eq!(result.identity_raw, 0x11);
    assert!(result.power_good());
    assert!(result.charging_requested());
    assert!(!result.otg_requested());
    assert!(!result.high_impedance_requested());
}

#[test]
fn a_failure_at_any_read_ends_the_observation_without_partial_success_or_retries() {
    for failure in 0..7 {
        let mut bus = Bus {
            fail: Some(failure),
            ..Bus::default()
        };
        let mut observation = Observation::new();
        assert_eq!(complete(&mut observation, &mut bus), Err(Error::Timeout));
        for _ in 0..10 {
            assert_eq!(observation.poll(&mut bus), Some(Err(Error::Timeout)));
        }
        assert_eq!(bus.calls.len(), failure + 1);
    }
}

#[test]
fn absent_or_changed_identity_and_changing_status_are_rejected() {
    for value in [0, 0xff] {
        let mut bus = Bus::default();
        bus.values[0] = value;
        assert_eq!(
            complete(&mut Observation::new(), &mut bus),
            Err(Error::Unavailable)
        );
        assert_eq!(bus.calls.len(), 1);
    }
    for index in [5, 6] {
        let mut bus = Bus::default();
        bus.values[index] ^= 1;
        assert_eq!(
            complete(&mut Observation::new(), &mut bus),
            Err(Error::Changed)
        );
    }
}

#[test]
fn status_matches_all_reference_getters_without_claiming_current_or_chip_variant() {
    let fixture = include_str!("../../reference/charger-status.hex");
    assert_eq!(fixture.lines().count(), 256);
    for (index, line) in fixture.lines().enumerate() {
        let fields: Vec<_> = line
            .split_ascii_whitespace()
            .map(|word| u8::from_str_radix(word, 16).unwrap())
            .collect();
        assert_eq!(fields.len(), 7);
        let raw = fields[0];
        assert_eq!(usize::from(raw), index);
        let snapshot = Snapshot {
            identity_raw: raw,
            input_raw: raw,
            control_raw: raw,
            timer_raw: raw,
            status_raw: raw,
        };
        assert_eq!(snapshot.status_raw, fields[1]);
        assert_eq!(snapshot.vbus_code(), fields[2]);
        assert_eq!(snapshot.charge_code(), fields[3]);
        assert_eq!(snapshot.power_good(), fields[4] != 0);
        assert_eq!(snapshot.system_minimum_active(), fields[5] != 0);
        assert_eq!(snapshot.otg_requested(), fields[6] != 0);
    }
}

#[test]
fn deferred_reads_share_the_same_order_stability_and_terminal_contract() {
    let bus = Bus::default();
    let mut deferred = Observation::new();
    let expected = [
        Register::Identity,
        Register::Status,
        Register::Input,
        Register::Control,
        Register::Timer,
        Register::Status,
        Register::Identity,
    ];
    let mut result = None;
    for (index, reg) in expected.into_iter().enumerate() {
        assert_eq!(deferred.next(), Some(reg));
        // Asking for work twice never advances or performs a read.
        assert_eq!(deferred.next(), Some(reg));
        result = deferred.accept(Ok(bus.values[index]));
        assert_eq!(result.is_some(), index == 6);
    }
    assert_eq!(deferred.next(), None);
    assert_eq!(
        result,
        Some(complete(&mut Observation::new(), &mut Bus::default()))
    );
    assert_eq!(deferred.accept(Err(Error::Timeout)), result);
    for index in 0..7 {
        let mut failed = Observation::new();
        for value in &bus.values[..index] {
            assert_eq!(failed.accept(Ok(*value)), None);
        }
        assert_eq!(
            failed.accept(Err(Error::Transport)),
            Some(Err(Error::Transport))
        );
        assert_eq!(failed.next(), None);
        assert_eq!(failed.accept(Ok(0x3c)), Some(Err(Error::Transport)));
    }
}
