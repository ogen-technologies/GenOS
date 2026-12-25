//! Optional fixed diagnostic of the retained charger's register state.
//! The only write is a one-byte sysfs READ selector, never a charger setting.
use crate::{MISSING, call, exit, install_filter};
use ogen_t40_reference_probe::{CHARGER_PATH, Filter, SELECTOR_FLAGS, SELECTORS, number};

pub fn initial_filter(fd: u32) -> Option<Filter> {
    Filter::charger(
        fd,
        CHARGER_PATH.as_ptr() as u64,
        SELECTORS.as_ptr() as u64,
        true,
    )
}

pub struct Reader {
    available: bool,
    stage: i64,
    error: i64,
}

impl Reader {
    pub fn open(output: u32) -> Self {
        // guard() closed all descriptors other than the output pipe. The one
        // writable-open capability points to read-only ELF data, not user input.
        let fd = call(
            56,
            (-100isize) as usize,
            CHARGER_PATH.as_ptr() as usize,
            SELECTOR_FLAGS as usize,
            0,
        );
        let mut statfs = [0u64; 15];
        let inspected = if fd == 0 {
            call(44, 0, statfs.as_mut_ptr() as usize, 0, 0)
        } else {
            -1
        };
        let (stage, error) = if fd != 0 {
            (1, fd as i64)
        } else if inspected != 0 {
            (2, inspected as i64)
        } else if statfs[0] != 0x6265_6572 {
            (3, statfs[0] as i64)
        } else {
            (9, 0)
        }; // SYSFS_MAGIC: no block/regular storage
        let available = stage == 9;
        if !available && fd >= 0 {
            call(57, fd as usize, 0, 0, 0);
        }
        let filter = if available {
            Filter::charger(
                output,
                CHARGER_PATH.as_ptr() as u64,
                SELECTORS.as_ptr() as u64,
                false,
            )
        } else {
            Filter::new(output)
        };
        if !filter.as_ref().is_some_and(install_filter) {
            exit(84);
        }
        Self {
            available,
            stage,
            error,
        }
    }

    fn failure(&mut self, stage: i64, error: isize) -> i64 {
        if self.stage == 9 {
            self.stage = stage;
            self.error = error as i64;
        }
        MISSING
    }

    fn read(&mut self, index: usize) -> i64 {
        if !self.available {
            return MISSING;
        }
        let before = call(62, 0, 0, 0, 0);
        if before != 0 {
            return self.failure(4, before);
        }
        let selected = call(64, 0, SELECTORS[index..].as_ptr() as usize, 1, 0);
        if selected != 1 {
            return self.failure(5, selected);
        }
        let after = call(62, 0, 0, 0, 0);
        if after != 0 {
            return self.failure(6, after);
        }
        let mut buf = [0u8; 16];
        let n = call(63, 0, buf.as_mut_ptr() as usize, buf.len(), 0);
        if n <= 0 || n as usize >= buf.len() {
            return self.failure(7, n);
        }
        number(&buf[..n as usize])
            .filter(|n| (0..=255).contains(n))
            .unwrap_or_else(|| self.failure(8, -22))
    }

    pub fn sample(&mut self) -> [i64; 9] {
        // Non-latched fields only. No fault-register read or register scan.
        // Identity and voltage repeated around the other reads; no retries.
        if self.available {
            self.stage = 9;
            self.error = 0;
        }
        [
            self.read(0),
            self.read(1),
            self.read(2),
            self.read(3),
            self.read(4),
            self.read(1),
            self.read(0),
            self.stage,
            self.error,
        ]
    }
}
