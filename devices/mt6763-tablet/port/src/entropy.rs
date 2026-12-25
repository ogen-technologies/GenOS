//! Board-specific firmware RNG ABI and diagnostic health gate, not a CSPRNG.
//! Passing finite health checks cannot attest unpredictability or entropy rate.
//! Constants are recouped against the exact installed kernel's call instructions.
use gen_boot::{Region, fdt::Fdt, reg64};
use zeroize::Zeroize;
pub const COMMAND: u64 = 0xc200_0238;
pub const MAGIC: u64 = 0x7472_6e67;
pub const STARTUP_BLOCKS: usize = 32;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub enum Error {
    Identity = 1,
    Stuck,
    Repeated,
    Distribution,
    Latched,
    Timeout,
    StuckLane,
}

pub fn validate(tree: &Fdt<'_>) -> Result<(), Error> {
    if tree.required("/", "compatible").ok() != Some(b"mediatek,mt6763\0")
        || tree.required("/psci", "method").ok() != Some(b"smc\0")
        || tree.required("/trng@1020f000", "compatible").ok() != Some(b"mediatek,trng\0")
        || tree
            .required("/trng@1020f000", "reg")
            .ok()
            .and_then(|b| reg64(b).ok())
            != Some(Region {
                start: 0x1020f000,
                size: 4096,
            })
    {
        return Err(Error::Identity);
    }
    Ok(())
}

pub struct Health {
    history: [[u32; 4]; STARTUP_BLOCKS],
    filled: usize,
    cursor: usize,
    samples: u64,
    ones: u64,
    window_ones: u32,
    window: usize,
    ready: bool,
    failed: bool,
}
pub struct Report {
    pub samples: u64,
    pub ones: u64,
    pub ready: bool,
}
impl Default for Health {
    fn default() -> Self {
        Self::new()
    }
}
impl Health {
    pub const fn new() -> Self {
        Self {
            history: [[0; 4]; STARTUP_BLOCKS],
            filled: 0,
            cursor: 0,
            samples: 0,
            ones: 0,
            window_ones: 0,
            window: 0,
            ready: false,
            failed: false,
        }
    }
    pub fn push(&mut self, block: [u32; 4]) -> Result<(), Error> {
        if self.failed {
            return Err(Error::Latched);
        }
        let error = if block == [0; 4] || block == [u32::MAX; 4] {
            Some(Error::Stuck)
        } else if self.history[..self.filled].contains(&block) {
            Some(Error::Repeated)
        } else {
            None
        };
        if let Some(error) = error {
            self.failed = true;
            return Err(error);
        }
        self.history[self.cursor] = block;
        self.cursor = (self.cursor + 1) % STARTUP_BLOCKS;
        self.filled = (self.filled + 1).min(STARTUP_BLOCKS);
        let ones: u32 = block.into_iter().map(u32::count_ones).sum();
        self.ones = self.ones.saturating_add(u64::from(ones));
        self.samples = self.samples.saturating_add(1);
        self.window_ones += ones;
        self.window += 1;
        if self.window == STARTUP_BLOCKS {
            for lane in 0..4 {
                let unique = (0..STARTUP_BLOCKS)
                    .filter(|&index| {
                        !self.history[..index]
                            .iter()
                            .any(|block| block[lane] == self.history[index][lane])
                    })
                    .count();
                if unique < STARTUP_BLOCKS / 2 {
                    self.failed = true;
                    return Err(Error::StuckLane);
                }
            }
            // Gross stuck/bias detection only; deliberately no claim of a
            // certified statistical test or a measured min-entropy estimate.
            let bits = STARTUP_BLOCKS as u32 * 128;
            if self.window_ones < bits / 4 || self.window_ones > bits * 3 / 4 {
                self.failed = true;
                return Err(Error::Distribution);
            }
            self.ready = true;
            self.window = 0;
            self.window_ones = 0;
        }
        Ok(())
    }
    /// Only counts can leave the diagnostic. Raw samples have no public getter
    /// or Debug implementation and must never be reused as production keys.
    pub fn report(&self) -> Report {
        Report {
            samples: self.samples,
            ones: self.ones,
            ready: self.ready && !self.failed,
        }
    }
}
impl Drop for Health {
    fn drop(&mut self) {
        self.history.zeroize();
    }
}
