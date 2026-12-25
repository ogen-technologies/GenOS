//! Development entropy adapter: actual firmware only, startup/continuous health
//! gating and conservative 2:1 conditioning through the common SHA3-256 service.
//! Raw samples stay privileged and are erased; failure clears the entire output.
use alloc::boxed::Box;
use gen_hal::services::{DeviceError, EntropySource};
use ogen_t40_port::entropy::{Health, STARTUP_BLOCKS};
use zeroize::{Zeroize, Zeroizing};
pub struct Source {
    health: Box<Health>,
    counter: u64,
}
impl Source {
    pub fn init() -> Result<Self, DeviceError> {
        let mut result = Self {
            health: Box::new(Health::new()),
            counter: 0,
        };
        for _ in 0..STARTUP_BLOCKS {
            super::feed();
            let mut sample = unsafe { super::super::firmware_rng::sample() };
            let status = result.health.push(sample);
            sample.zeroize();
            if status.is_err() {
                super::trace::record(0x92, 0, 0);
                return Err(DeviceError::Failed);
            }
        }
        if !result.health.report().ready {
            return Err(DeviceError::Failed);
        }
        super::trace::record(0x92, 1, 64);
        Ok(result)
    }
    fn conditioned(&mut self) -> Result<Zeroizing<[u8; 32]>, DeviceError> {
        let mut input = Zeroizing::new([0u8; 88]);
        input[..16].copy_from_slice(b"OGEN/TRNG/v1\0\0\0\0");
        for block in 0..4 {
            super::feed();
            let mut words = unsafe { super::super::firmware_rng::sample() };
            let status = self.health.push(words);
            if status.is_err() {
                words.zeroize();
                return Err(DeviceError::Failed);
            }
            for (index, &word) in words.iter().enumerate() {
                let at = 16 + block * 16 + index * 4;
                input[at..at + 4].copy_from_slice(&word.to_le_bytes());
            }
            words.zeroize();
        }
        self.counter = self.counter.checked_add(1).ok_or(DeviceError::Failed)?;
        input[80..].copy_from_slice(&self.counter.to_le_bytes());
        Ok(Zeroizing::new(gen_crypto::digest(input.as_ref())))
    }
}
impl EntropySource for Source {
    fn fill(&mut self, output: &mut [u8]) -> Result<(), DeviceError> {
        for chunk in output.chunks_mut(32) {
            let block = match self.conditioned() {
                Ok(block) => block,
                Err(error) => {
                    output.zeroize();
                    return Err(error);
                }
            };
            chunk.copy_from_slice(&block[..chunk.len()]);
        }
        Ok(())
    }
}
