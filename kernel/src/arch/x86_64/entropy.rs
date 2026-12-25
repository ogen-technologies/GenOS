//! Explicit RDSEED backend. No timestamp, serial or RDRAND fallback. CPU0 must
//! advertise the architectural seed instruction; exhaustion is a hard failure.
use gen_hal::services::{DeviceError, EntropySource};
pub struct RdSeed {
    previous: Option<u64>,
}
impl RdSeed {
    pub fn init() -> Result<Self, DeviceError> {
        let highest = unsafe { core::arch::x86_64::__cpuid(0) }.eax;
        if highest < 7 || unsafe { core::arch::x86_64::__cpuid_count(7, 0) }.ebx & (1 << 18) == 0 {
            return Err(DeviceError::Unavailable);
        }
        Ok(Self { previous: None })
    }
    fn word(&mut self) -> Result<u64, DeviceError> {
        for _ in 0..128 {
            let value: u64;
            let ok: u8;
            unsafe {
                core::arch::asm!("rdseed {value}","setc {ok}",value=out(reg)value,ok=out(reg_byte)ok,options(nomem,nostack));
            }
            if ok != 0 {
                if self.previous == Some(value) {
                    return Err(DeviceError::Failed);
                }
                self.previous = Some(value);
                return Ok(value);
            }
            core::hint::spin_loop();
        }
        Err(DeviceError::Unavailable)
    }
}
impl EntropySource for RdSeed {
    fn fill(&mut self, out: &mut [u8]) -> Result<(), DeviceError> {
        for chunk in out.chunks_mut(8) {
            let value = match self.word() {
                Ok(v) => v,
                Err(e) => {
                    out.fill(0);
                    return Err(e);
                }
            };
            let mut bytes = zeroize::Zeroizing::new(value.to_le_bytes());
            chunk.copy_from_slice(&bytes[..chunk.len()]);
            zeroize::Zeroize::zeroize(bytes.as_mut());
        }
        Ok(())
    }
}
impl Drop for RdSeed {
    fn drop(&mut self) {
        if let Some(v) = self.previous.as_mut() {
            zeroize::Zeroize::zeroize(v);
        }
        self.previous = None;
    }
}
