use ogen_t40_port::scanout::update::{Error, ORIGINAL, Register, Registers};

pub const IDLE: u32 = 0x000f0001;
pub const RUNNING: u32 = 0x08063020;
pub struct Bus {
    pub enable: u32,
    pub addresses: [u32; 2],
    pub flow: u32,
    pub irq: u32,
    pub status: u32,
    pub running: bool,
    pub writes: Vec<(Register, u32)>,
    pub reads: usize,
    pub fail_at: Option<usize>,
    pub fail_before: bool,
    pub ignore_at: Option<usize>,
    pub bad_config: bool,
    /// Explicit video-latch fixture; legacy stop/idle tests keep this false.
    pub live_addresses: bool,
}
impl Default for Bus {
    fn default() -> Self {
        Self {
            enable: 1,
            addresses: ORIGINAL,
            flow: RUNNING,
            irq: 0,
            status: 0,
            running: true,
            writes: vec![],
            reads: 0,
            fail_at: None,
            fail_before: false,
            ignore_at: None,
            bad_config: false,
            live_addresses: false,
        }
    }
}
impl Registers for Bus {
    fn read(&mut self, r: Register) -> Result<u32, Error> {
        self.reads += 1;
        Ok(match r {
            Register::DisplayEnable => self.enable,
            Register::InterruptEnable => self.irq,
            Register::InterruptStatus => self.status,
            Register::ClockConfiguration => 1,
            Register::Enable => u32::from(!self.bad_config),
            Register::Request | Register::Reset => 0,
            Register::Sof => 0x41,
            Register::Modules => 0xfe601,
            Register::Sources => 9,
            Register::Flow => self.flow,
            Register::Layer0 => self.addresses[0],
            Register::Layer3 => self.addresses[1],
        })
    }
    fn write(&mut self, r: Register, v: u32) -> Result<(), Error> {
        assert!(r.writable(v));
        self.writes.push((r, v));
        let failed = self.fail_at == Some(self.writes.len());
        if failed && self.fail_before {
            return Err(Error::Transport);
        }
        if self.ignore_at != Some(self.writes.len()) {
            match r {
                Register::DisplayEnable => {
                    self.enable = v;
                    if v == 1 {
                        self.running = true;
                        self.flow = RUNNING;
                    }
                }
                Register::InterruptStatus => self.status = 0,
                Register::Layer0 | Register::Layer3 => {
                    assert!(
                        (!self.running && self.enable == 0)
                            || (self.live_addresses && self.running && self.enable == 1),
                        "address changed while DMA may read"
                    );
                    self.addresses[usize::from(r == Register::Layer3)] = v;
                }
                _ => panic!("immutable display configuration"),
            }
        }
        if failed {
            Err(Error::Transport)
        } else {
            Ok(())
        }
    }
}
