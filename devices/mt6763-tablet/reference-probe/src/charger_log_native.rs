//! No register requests: read the existing kernel log without consuming it.
use crate::{MISSING, call};
use ogen_t40_reference_probe::charger_log::{CAPACITY, latest};

pub struct Reader {
    scratch: [u8; CAPACITY],
    renewal_seconds_left: u8,
    registers: [i64; 12],
}
const _: () = assert!(core::mem::size_of::<Reader>() <= CAPACITY + 128);

impl Reader {
    pub fn new() -> Self {
        Self {
            scratch: [0; CAPACITY],
            renewal_seconds_left: 40,
            registers: [MISSING; 12],
        }
    }
    pub fn sample(&mut self) -> [i64; 8] {
        // The retained driver can publish every ~20 s at charge termination.
        // Do not ask the operator to repeat a whole sideload because a sample
        // falls in the old half of that interval. Keep the <10 s evidence age
        // and share a 40 s renewal budget across all three samples, rather
        // than failing the first group after 10 s. With the two fixed 10 s
        // intervals this leaves 15 s for I/O under the unchanged 75 s timer.
        // Never skip a malformed newest group or reuse an older good group.
        loop {
            let mut result = self.snapshot();
            let renewing = (result[6] == 9 && result[7] == 0 && result[5] >= 10_000)
                || (result[6] == 3 && result[7] == -116)
                // printk publishes the group in several records. Never fall
                // back to the previous group; read a new snapshot instead.
                || (result[6] == 2 && result[7] == -74);
            if !renewing || self.renewal_seconds_left == 0 {
                return result;
            }
            self.renewal_seconds_left -= 1;
            let delay = [1i64, 0];
            let error = call(101, delay.as_ptr() as usize, 0, 0, 0);
            if error != 0 {
                result = [MISSING; 8];
                result[6] = 4;
                result[7] = error as i64;
                self.registers.fill(MISSING);
                return result;
            }
        }
    }
    pub fn registers(&self) -> [i64; 12] {
        self.registers
    }
    fn snapshot(&mut self) -> [i64; 8] {
        let mut result = [MISSING; 8];
        self.registers.fill(MISSING);
        let n = call(116, 3, self.scratch.as_mut_ptr() as usize, CAPACITY, 0);
        let mut time = [0i64; 2];
        let clock = call(113, 1, time.as_mut_ptr() as usize, 0, 0);
        let stamp = u64::try_from(time[0])
            .ok()
            .and_then(|s| s.checked_mul(1_000_000))
            .zip(u64::try_from(time[1]).ok().filter(|ns| *ns < 1_000_000_000))
            .and_then(|(s, ns)| s.checked_add(ns / 1000));
        let (stage, error) = if n < 0 || n as usize > CAPACITY {
            (1, n as i64)
        } else if clock != 0 || stamp.is_none() {
            (3, if clock == 0 { -74 } else { clock as i64 })
        } else {
            match latest(&self.scratch[..n as usize], stamp.unwrap()) {
                Ok(s) => {
                    for (out, value) in self.registers.iter_mut().zip(s.registers) {
                        *out = i64::from(value);
                    }
                    for (i, at) in [11, 4, 8, 1, 5].into_iter().enumerate() {
                        result[i] = i64::from(s.registers[at]);
                    }
                    result[5] = s.age_ms as i64;
                    (9, 0)
                }
                Err(error) => (if error == -116 { 3 } else { 2 }, error),
            }
        };
        // Never expose unrelated kernel messages in the public observation.
        for byte in &mut self.scratch {
            // Do not let an optimizer retain potentially private log text.
            unsafe { core::ptr::write_volatile(byte, 0) };
        }
        result[6] = stage;
        result[7] = error;
        result
    }
}
