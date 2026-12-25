use crate::arch::aarch64::mmio::{read32, write32};
use gen_hal::ConsoleDevice;

pub struct Pl011<const UART: usize, const CLOCK: u32, const BAUD: u32>;
impl<const UART: usize, const CLOCK: u32, const BAUD: u32> ConsoleDevice
    for Pl011<UART, CLOCK, BAUD>
{
    unsafe fn init() {
        // SAFETY: fixed PL011 register map, single CPU, initialized before IRQs.
        unsafe {
            write32(UART + 0x30, 0);
            write32(UART + 0x44, 0x7ff);
            assert!(BAUD > 0, "invalid PL011 baud");
            let divisor = (u64::from(CLOCK) * 4 + u64::from(BAUD) / 2) / u64::from(BAUD);
            assert!(
                BAUD > 0 && (64..=0x3fffff).contains(&divisor),
                "invalid PL011 clock/baud"
            );
            write32(UART + 0x24, (divisor / 64) as u32);
            write32(UART + 0x28, (divisor % 64) as u32);
            write32(UART + 0x2c, (3 << 5) | (1 << 4)); // 8N1 + FIFO
            write32(UART + 0x38, 0); // UART IRQs disabled; bounded 32 Hz poll
            write32(UART + 0x30, 0x301);
        }
    }
    fn put(byte: u8) {
        // A broken console must not hang a security transition forever.
        for _ in 0..100_000 {
            // SAFETY: mapped PL011 flags/data registers; no concurrent writers.
            unsafe {
                if read32(UART + 0x18) & (1 << 5) == 0 {
                    write32(UART, u32::from(byte));
                    return;
                }
            }
            core::hint::spin_loop();
        }
    }
    fn get() -> Option<u8> {
        // SAFETY: only the foreground event loop reads this device.
        unsafe {
            if read32(UART + 0x18) & (1 << 4) != 0 {
                return None;
            }
            let data = read32(UART);
            if data & 0xf00 != 0 {
                write32(UART + 4, 0);
                return Some(0);
            }
            Some(data as u8)
        }
    }
}
