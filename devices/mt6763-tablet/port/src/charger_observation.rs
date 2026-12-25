//! Read-only ETA696x observation contract from this board's exact reference.
//!
//! Not a charger driver: there is no bus binding, register write, current/
//! voltage programming or identity qualification. A nonzero identification
//! byte must never select a charger variant or authorize power changes.
//! One bounded bus read per service poll, outside UI/IRQ paths; seven reads
//! at most. Errors and changing snapshots terminate the observation.

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub enum Register {
    Input = 0x00,
    Control = 0x01,
    ChargeCurrent = 0x02,
    Termination = 0x03,
    Regulation = 0x04,
    Timer = 0x05,
    InputVoltage = 0x06,
    Misc = 0x07,
    Status = 0x08,
    Fault = 0x09,
    InputStatus = 0x0a,
    Identity = 0x0b,
}

impl TryFrom<u8> for Register {
    type Error = Error;
    fn try_from(value: u8) -> Result<Self, Error> {
        Ok(match value {
            0 => Self::Input,
            1 => Self::Control,
            2 => Self::ChargeCurrent,
            3 => Self::Termination,
            4 => Self::Regulation,
            5 => Self::Timer,
            6 => Self::InputVoltage,
            7 => Self::Misc,
            8 => Self::Status,
            9 => Self::Fault,
            10 => Self::InputStatus,
            11 => Self::Identity,
            _ => return Err(Error::Unavailable),
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Error {
    Transport,
    Timeout,
    Unavailable,
    Changed,
}

pub trait Reader {
    /// Board implementation must bind an already-qualified bus/address and
    /// bound each transaction. Observation never requests fault/latched reads;
    /// the separate charge owner explicitly accounts for those side effects.
    fn read(&mut self, register: Register) -> Result<u8, Error>;
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Snapshot {
    pub identity_raw: u8,
    pub input_raw: u8,
    pub control_raw: u8,
    pub timer_raw: u8,
    pub status_raw: u8,
}

impl Snapshot {
    /// Reported controller state, not a measurement of current into the cell.
    pub const fn power_good(self) -> bool {
        self.status_raw & 4 != 0
    }

    pub const fn vbus_code(self) -> u8 {
        (self.status_raw >> 5) & 7
    }

    pub const fn charge_code(self) -> u8 {
        (self.status_raw >> 3) & 3
    }

    pub const fn system_minimum_active(self) -> bool {
        self.status_raw & 1 != 0
    }

    pub const fn high_impedance_requested(self) -> bool {
        self.input_raw & 0x80 != 0
    }

    pub const fn charging_requested(self) -> bool {
        self.control_raw & 0x10 != 0
    }

    pub const fn otg_requested(self) -> bool {
        self.control_raw & 0x20 != 0
    }

    pub const fn watchdog_code(self) -> u8 {
        (self.timer_raw >> 4) & 3
    }
}

const READS: [Register; 7] = [
    Register::Identity,
    Register::Status,
    Register::Input,
    Register::Control,
    Register::Timer,
    Register::Status,
    Register::Identity,
];

pub struct Observation {
    values: [u8; 7],
    cursor: usize,
    result: Option<Result<Snapshot, Error>>,
}

impl Default for Observation {
    fn default() -> Self {
        Self::new()
    }
}

impl Observation {
    pub const fn new() -> Self {
        Self {
            values: [0; 7],
            cursor: 0,
            result: None,
        }
    }

    /// At most one read. A finished/failed observation never accesses the bus
    /// again. The owner can explicitly discard it after its service deadline;
    /// this module does not retry or run a polling loop.
    pub fn poll(&mut self, reader: &mut impl Reader) -> Option<Result<Snapshot, Error>> {
        let Some(register) = self.next() else {
            return self.result;
        };
        self.accept(reader.read(register))
    }

    /// Deferred transports use the same snapshot validator and ordering.
    /// No read or partial snapshot is exposed after completion or failure.
    pub fn next(&self) -> Option<Register> {
        if self.result.is_some() {
            None
        } else {
            Some(READS[self.cursor])
        }
    }

    pub fn accept(&mut self, value: Result<u8, Error>) -> Option<Result<Snapshot, Error>> {
        if self.result.is_some() {
            return self.result;
        }
        let value = match value {
            Ok(value) => value,
            Err(error) => return self.finish(Err(error)),
        };
        if (self.cursor == 0 || self.cursor == 6) && (value == 0 || value == u8::MAX) {
            return self.finish(Err(Error::Unavailable));
        }
        self.values[self.cursor] = value;
        self.cursor += 1;
        if self.cursor != READS.len() {
            return None;
        }
        if self.values[0] != self.values[6] || self.values[1] != self.values[5] {
            return self.finish(Err(Error::Changed));
        }
        self.finish(Ok(Snapshot {
            identity_raw: self.values[0],
            input_raw: self.values[2],
            control_raw: self.values[3],
            timer_raw: self.values[4],
            status_raw: self.values[1],
        }))
    }

    fn finish(&mut self, result: Result<Snapshot, Error>) -> Option<Result<Snapshot, Error>> {
        // No partial result survives a failed observation.
        self.values.fill(0);
        self.result = Some(result);
        self.result
    }
}
