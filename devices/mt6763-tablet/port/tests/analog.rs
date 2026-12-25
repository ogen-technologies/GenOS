use ogen_t40_port::pwrap::{
    self, Error, Registers,
    analog::{Adc, Channel, Sample},
};
struct Bus {
    reply: Option<u16>,
    request: u16,
    output: u16,
    identity: u16,
    calls: usize,
    fail: usize,
    writes: Vec<u16>,
}
impl Default for Bus {
    fn default() -> Self {
        Self {
            reply: None,
            request: 0x10,
            output: 0x8a00,
            identity: 0x5640,
            calls: 0,
            fail: usize::MAX,
            writes: Vec::new(),
        }
    }
}
impl Bus {
    fn access(&mut self) -> Result<(), Error> {
        self.calls += 1;
        if self.calls == self.fail {
            Err(Error::Transport)
        } else {
            Ok(())
        }
    }
}
impl Registers for Bus {
    fn read(&mut self, offset: u16) -> Result<u32, Error> {
        self.access()?;
        assert_eq!(offset, pwrap::STATUS);
        Ok(1 << 21 | self.reply.map_or(0, |v| 6 << 16 | u32::from(v)))
    }
    fn write(&mut self, offset: u16, value: u32) -> Result<(), Error> {
        self.access()?;
        if offset == pwrap::CLEAR_VALID {
            assert_eq!(value, 1);
            self.reply = None;
            return Ok(());
        }
        assert_eq!(offset, pwrap::COMMAND);
        assert!(self.reply.is_none());
        let address = (value >> 16 & 0x7fff) * 2;
        if value >> 31 == 0 {
            self.reply = Some(match address {
                8 => self.identity,
                0x7ec => self.request,
                0x7b8 | 0x78c | 0x79c => self.output,
                _ => panic!("unrelated ADC read"),
            });
        } else {
            assert_eq!(address, 0x7ec);
            self.writes.push(value as u16);
        }
        Ok(())
    }
}
fn finish(adc: &mut Adc, bus: &mut Bus, base: u64, increment: u64) -> Result<Sample, Error> {
    for i in 0..4200u64 {
        let calls = bus.calls;
        let result = adc.poll(bus, base.wrapping_add(i * increment));
        assert!(bus.calls - calls <= 2);
        match result {
            Ok(Some(v)) => return Ok(v),
            Err(e) => return Err(e),
            Ok(None) => {}
        }
    }
    panic!("unbounded ADC")
}
#[test]
fn only_the_selected_measurement_bit_is_requested_and_results_are_retained() {
    for (channel, bit) in [
        (Channel::Battery, 1),
        (Channel::Thermistor, 8),
        (Channel::ThermistorSupply, 1 << 11),
    ] {
        let mut adc = Adc::new(channel);
        let mut bus = Bus::default();
        let sample = finish(&mut adc, &mut bus, 0, 1300).unwrap();
        assert_eq!(
            sample,
            Sample {
                channel,
                raw: 0x8a00,
                request_before: 0x10
            }
        );
        assert_eq!(bus.writes, [0x10 | bit]);
        let calls = bus.calls;
        for _ in 0..10 {
            assert_eq!(adc.poll(&mut bus, 0), Ok(Some(sample)));
        }
        assert_eq!(bus.calls, calls);
    }
}
#[test]
fn every_failure_latches_without_further_io_and_identity_or_reserved_bits_never_pass() {
    let mut complete = Bus::default();
    finish(&mut Adc::new(Channel::Thermistor), &mut complete, 0, 1300).unwrap();
    for at in 1..=complete.calls {
        let mut adc = Adc::new(Channel::Thermistor);
        let mut bus = Bus {
            fail: at,
            ..Bus::default()
        };
        assert_eq!(finish(&mut adc, &mut bus, 0, 1300), Err(Error::Transport));
        let calls = bus.calls;
        assert_eq!(adc.poll(&mut bus, 999), Err(Error::Transport));
        assert_eq!(calls, bus.calls);
    }
    for (identity, request, output, error) in [
        (0x5630, 0x10, 0x8a00, Error::Identity),
        (0x5640, 0xffff, 0x8a00, Error::Unavailable),
        (0x5640, 0x10, 0xf123, Error::Unavailable),
    ] {
        let mut bus = Bus {
            identity,
            request,
            output,
            ..Bus::default()
        };
        assert_eq!(
            finish(&mut Adc::new(Channel::Thermistor), &mut bus, 0, 1300),
            Err(error)
        );
    }
}
#[test]
fn conversion_waits_have_deadlines_even_when_time_is_frozen_and_wrap_is_supported() {
    for increment in [0, 1300] {
        let mut bus = Bus {
            output: 0,
            ..Bus::default()
        };
        assert_eq!(
            finish(&mut Adc::new(Channel::Battery), &mut bus, 0, increment),
            Err(Error::Timeout)
        );
    }
    let mut adc = Adc::new(Channel::Battery);
    let mut bus = Bus::default();
    adc.poll(&mut bus, 100).unwrap();
    assert_eq!(adc.poll(&mut bus, 99), Err(Error::Invalid));
    assert!(
        finish(
            &mut Adc::new(Channel::Battery),
            &mut Bus::default(),
            u64::MAX - 4000,
            1300
        )
        .is_ok()
    );
}
#[test]
fn repeated_eight_ms_foreground_reads_exhaust_conversion_before_a_long_gap() {
    const HZ: u64 = 13_000_000;
    // Reproduce the physical cadence: every individual gap fits WACS's
    // 20ms bound, but several command/reply/ack turns exceed ADC's 50ms.
    let mut adc = Adc::new(Channel::Battery);
    let mut bus = Bus::default();
    assert_eq!(
        finish(&mut adc, &mut bus, 0, HZ * 8 / 1000),
        Err(Error::Timeout)
    );
    assert_eq!(
        adc.diagnostic().0,
        3,
        "timed out issuing the conversion trigger"
    );
    let calls = bus.calls;
    assert_eq!(adc.poll(&mut bus, HZ), Err(Error::Timeout));
    assert_eq!(bus.calls, calls, "failure cannot retry a PMIC command");
    // Defer the independent touch acquisition while this same transaction
    // owns WACS. Existing 50us maintenance wake, protocol and bounds remain.
    for channel in [
        Channel::Battery,
        Channel::Thermistor,
        Channel::ThermistorSupply,
    ] {
        let mut adc = Adc::new(channel);
        assert!(finish(&mut adc, &mut Bus::default(), 0, HZ / 20_000).is_ok());
    }
}
#[test]
fn raw_voltage_scaling_is_exact_for_every_value_without_inventing_temperature() {
    for raw in 0..=0x7fffu16 {
        let v = Sample {
            channel: Channel::Battery,
            raw: raw | 0x8000,
            request_before: 0,
        };
        assert_eq!(
            u32::from(v.reference_millivolts()),
            u32::from(raw) * 5400 / 32768
        );
    }
    for raw in 0..=0xfffu16 {
        for channel in [Channel::Thermistor, Channel::ThermistorSupply] {
            let v = Sample {
                channel,
                raw: raw | 0x8000,
                request_before: 0,
            };
            assert_eq!(
                u32::from(v.reference_millivolts()),
                u32::from(raw) * 3600 / 4096
            );
        }
    }
}
