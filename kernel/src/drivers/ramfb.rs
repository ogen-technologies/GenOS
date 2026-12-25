//! QEMU RAMFB protocol implemented in Rust. All DMA buffers live in the mapped
//! noncacheable board window, outside the pixel area; no stack pointer escapes.
use crate::arch::aarch64::mmio::{barrier, read32, write32};
use gen_hal::{DisplayDevice, Surface};

pub struct Ramfb<
    const FW_CFG: usize,
    const FRAMEBUFFER: usize,
    const DMA_CONFIG: usize,
    const DMA_DESCRIPTOR: usize,
    const WIDTH: usize,
    const HEIGHT: usize,
> {
    _private: (),
}
impl<
    const FW_CFG: usize,
    const FRAMEBUFFER: usize,
    const DMA_CONFIG: usize,
    const DMA_DESCRIPTOR: usize,
    const WIDTH: usize,
    const HEIGHT: usize,
> Ramfb<FW_CFG, FRAMEBUFFER, DMA_CONFIG, DMA_DESCRIPTOR, WIDTH, HEIGHT>
{
    fn select(key: u16) {
        // SAFETY: 16-bit big-endian fw_cfg MMIO selector.
        unsafe {
            core::ptr::write_volatile((FW_CFG + 8) as *mut u16, key.to_be());
        }
        barrier();
    }
    fn read_byte() -> u8 {
        // SAFETY: byte-width read from the fw_cfg streaming register.
        unsafe { core::ptr::read_volatile(FW_CFG as *const u8) }
    }
    fn read_be32() -> u32 {
        u32::from_be_bytes([
            Self::read_byte(),
            Self::read_byte(),
            Self::read_byte(),
            Self::read_byte(),
        ])
    }

    fn initialize() -> Result<(), &'static str> {
        if WIDTH == 0 || HEIGHT == 0 || WIDTH > 8192 || HEIGHT > 8192 {
            return Err("invalid ramfb geometry");
        }
        Self::select(0);
        if [
            Self::read_byte(),
            Self::read_byte(),
            Self::read_byte(),
            Self::read_byte(),
        ] != *b"QEMU"
        {
            return Err("fw_cfg signature");
        }
        Self::select(1);
        let features = u32::from_le_bytes([
            Self::read_byte(),
            Self::read_byte(),
            Self::read_byte(),
            Self::read_byte(),
        ]);
        if features & 2 == 0 {
            return Err("fw_cfg DMA missing");
        }
        Self::select(0x19);
        let count = Self::read_be32();
        if count > 256 {
            return Err("fw_cfg directory too large");
        }
        let mut key = None;
        for _ in 0..count {
            let size = Self::read_be32();
            let selector = u16::from_be_bytes([Self::read_byte(), Self::read_byte()]);
            let _reserved = [Self::read_byte(), Self::read_byte()];
            let mut name = [0; 56];
            for byte in &mut name {
                *byte = Self::read_byte();
            }
            if &name[..10] == b"etc/ramfb\0" {
                if size != 28 {
                    return Err("ramfb config size");
                }
                key = Some(selector);
            }
        }
        let key = key.ok_or("ramfb not installed")?;
        // SAFETY: noncacheable DMA scratch space is exclusively owned by this
        // driver and is disjoint from [FRAMEBUFFER, FRAMEBUFFER + PIXELS * 4).
        unsafe {
            core::ptr::write_volatile(DMA_CONFIG as *mut u64, (FRAMEBUFFER as u64).to_be());
            write32(DMA_CONFIG + 8, u32::from_le_bytes(*b"XR24").to_be());
            write32(DMA_CONFIG + 12, 0);
            write32(DMA_CONFIG + 16, (WIDTH as u32).to_be());
            write32(DMA_CONFIG + 20, (HEIGHT as u32).to_be());
            write32(DMA_CONFIG + 24, (WIDTH as u32 * 4).to_be());
            write32(DMA_DESCRIPTOR, ((u32::from(key) << 16) | 0x18).to_be());
            write32(DMA_DESCRIPTOR + 4, 28u32.to_be());
            core::ptr::write_volatile(
                (DMA_DESCRIPTOR + 8) as *mut u64,
                (DMA_CONFIG as u64).to_be(),
            );
            barrier();
            core::ptr::write_volatile((FW_CFG + 16) as *mut u64, (DMA_DESCRIPTOR as u64).to_be());
            barrier();
            for _ in 0..100_000 {
                let control = u32::from_be(read32(DMA_DESCRIPTOR));
                if control & 1 != 0 {
                    return Err("ramfb DMA error");
                }
                if control == 0 {
                    return Ok(());
                }
                core::hint::spin_loop();
            }
        }
        Err("ramfb DMA timeout")
    }
}
impl<
    const FW_CFG: usize,
    const FRAMEBUFFER: usize,
    const DMA_CONFIG: usize,
    const DMA_DESCRIPTOR: usize,
    const WIDTH: usize,
    const HEIGHT: usize,
> DisplayDevice for Ramfb<FW_CFG, FRAMEBUFFER, DMA_CONFIG, DMA_DESCRIPTOR, WIDTH, HEIGHT>
{
    unsafe fn init() -> Result<Self, &'static str> {
        Self::initialize()?;
        Ok(Self { _private: () })
    }
    fn surface(&mut self) -> Surface<'_> {
        // SAFETY: unsafe init established unique, mapped storage. The returned
        // borrow cannot outlive or alias this driver's exclusive mutable borrow.
        let pixels =
            unsafe { core::slice::from_raw_parts_mut(FRAMEBUFFER as *mut u32, WIDTH * HEIGHT) };
        Surface::new(pixels, WIDTH, HEIGHT, WIDTH).expect("validated RAMFB geometry")
    }
    fn present(&mut self) {
        barrier();
    }
}
