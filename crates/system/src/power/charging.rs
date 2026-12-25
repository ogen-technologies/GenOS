//! Headless charging lifecycle. Electrical policy remains owned by the BSP.
//! No UI, storage, allocation, register access or fabricated battery values.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum BootMode {
    #[default]
    System,
    ChargeOnly,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Decision {
    Wait,
    Restart,
    Shutdown,
    Fault,
}
pub struct Session {
    last: u64,
    observed: u64,
    disconnected: Option<u64>,
    terminal: Option<Decision>,
}
impl Session {
    pub const fn new(now_us: u64) -> Self {
        Self {
            last: now_us,
            observed: now_us,
            disconnected: None,
            terminal: None,
        }
    }
    /// Supply observations must already be freshness-checked by their owner.
    /// Three seconds allow initial sampling; missing telemetry cannot keep
    /// charging alive indefinitely. A held power key requests a fresh boot,
    /// never resumes the retired service or opens a private session.
    pub fn poll(
        &mut self,
        now_us: u64,
        external_power: Option<bool>,
        power_held: bool,
    ) -> Decision {
        if let Some(result) = self.terminal {
            return result;
        }
        let result = if now_us < self.last {
            Decision::Fault
        } else {
            self.last = now_us;
            match external_power {
                None => {
                    self.disconnected = None;
                    if now_us - self.observed >= 3_000_000 {
                        Decision::Fault
                    } else {
                        Decision::Wait
                    }
                }
                Some(connected) => {
                    self.observed = now_us;
                    if connected {
                        self.disconnected = None;
                        if power_held {
                            Decision::Restart
                        } else {
                            Decision::Wait
                        }
                    } else {
                        let since = *self.disconnected.get_or_insert(now_us);
                        if now_us - since >= 500_000 {
                            Decision::Shutdown
                        } else {
                            Decision::Wait
                        }
                    }
                }
            }
        };
        if result != Decision::Wait {
            self.terminal = Some(result);
        }
        result
    }
}
const _: () = assert!(core::mem::size_of::<Session>() <= 40);
