//! Exact inherited DISP_PWM0 handoff. Only duty, enable bit0 and commit pulse
//! are changed. No panel, pinmux, frequency, clock, supply or display reset.
use gen_hal::display::Power;
pub const ENABLE: u16 = 0;
pub const COMMIT: u16 = 0x0c;
pub const CONTROL: u16 = 0x1c;
const DUTY: u32 = 0x1fff0000;
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Error {
    InvalidHandoff,
    Transport,
}
pub trait Registers {
    fn read(&mut self, offset: u16) -> Result<u32, Error>;
    fn write(&mut self, offset: u16, value: u32) -> Result<(), Error>;
}
pub struct Backlight {
    ceiling: u32,
    applied: Option<Power>,
}
impl Backlight {
    pub fn capture(r: &mut impl Registers) -> Result<Self, Error> {
        let control = r.read(CONTROL)?;
        let enabled = r.read(ENABLE)?;
        let commit = r.read(COMMIT)?;
        let duty = (control & DUTY) >> 16;
        // The exact saved board programs a 1024-tick period. Unknown handoffs
        // are never reconfigured by guessing an address, polarity or frequency.
        if control & 0xfff != 1023 || duty > 1024 || enabled == u32::MAX || commit != 0 {
            return Err(Error::InvalidHandoff);
        }
        Ok(Self {
            ceiling: if duty == 0 { 600 } else { duty },
            applied: None,
        })
    }
    pub fn apply(&mut self, r: &mut impl Registers, power: Power) -> Result<bool, Error> {
        let power = Power {
            on: power.on,
            brightness: power.brightness.clamp(1, 100),
        };
        if self.applied == Some(power) {
            return Ok(false);
        }
        let control = r.read(CONTROL)?;
        if control & 0xfff != 1023 {
            return Err(Error::InvalidHandoff);
        }
        let enabled = r.read(ENABLE)?;
        let duty = if power.on {
            (self.ceiling * u32::from(power.brightness) / 100).max(1)
        } else {
            1
        };
        // Match the board's original zero-level path: a one-tick duty with
        // output disabled, then commit. The stored user level survives sleep.
        r.write(CONTROL, (control & !DUTY) | (duty << 16))?;
        r.write(ENABLE, (enabled & !1) | u32::from(power.on))?;
        r.write(COMMIT, 1)?;
        r.write(COMMIT, 0)?;
        if r.read(ENABLE)? & 1 != u32::from(power.on) || r.read(CONTROL)? & DUTY != duty << 16 {
            return Err(Error::Transport);
        }
        self.applied = Some(power);
        Ok(true)
    }
}
