//! Explicit bounded DMA checkpoint, after the empty AS and IRQ qualification.
use gen_boot::Region;
use ogen_t40_port::gpu::{
    clear_image,
    dma::{self, Report},
    dma_image::{self, Arena, Image},
    memory::{self, Register},
};
pub const ENABLED: bool = match option_env!("OGEN_T40_GPU_DMA") {
    Some(v) => v.len() == 1 && v.as_bytes()[0] == b'1',
    None => false,
};
pub const CLEAR_ENABLED: bool = match option_env!("OGEN_T40_GPU_CLEAR") {
    Some(v) => v.len() == 1 && v.as_bytes()[0] == b'1',
    None => false,
};
#[used]
static CLEAR_MODE: &[u8] = if CLEAR_ENABLED {
    b"OGEN_NATIVE_GPU_TILE_CLEAR_PROBE_V2"
} else {
    b"OGEN_NATIVE_GPU_CLEAR_DISABLED_V1"
};
#[used]
static MODE: &[u8] = if ENABLED {
    b"OGEN_NATIVE_GPU_PRIVATE_DMA_PROBE_V1"
} else {
    b"OGEN_NATIVE_GPU_DMA_DISABLED_V1"
};
static mut CLAIM: Option<Arena> = None;
static mut REPORT: Option<Report> = None;
static mut CLEAR_REPORT: Option<Report> = None;
pub fn marker() {
    super::gpu_job_irq::marker();
    super::gpu_fault::marker();
    super::gpu_shader::marker();
    super::gpu_scanout::marker();
    core::hint::black_box(MODE);
    core::hint::black_box(CLEAR_MODE);
}
pub fn reserve(
    owner: Region,
    occupied: impl IntoIterator<Item = Region>,
) -> Result<(), &'static str> {
    if ENABLED {
        let claim = Arena::claim(owner, occupied)
            .map_err(|_| "GPU DMA arena conflicts with firmware or OS")?;
        unsafe {
            CLAIM = Some(claim);
        }
    }
    Ok(())
}
struct Bus;
impl memory::Registers for Bus {
    fn read(&mut self, r: Register) -> Result<u32, memory::Error> {
        if !ENABLED {
            return Err(memory::Error::Precondition);
        }
        Ok(unsafe { crate::arch::aarch64::mmio::read32(r.address()) })
    }
    fn write(&mut self, r: Register, value: u32) -> Result<(), memory::Error> {
        if !ENABLED
            || !(if super::gpu_fault::ENABLED {
                r.permits_fault_write(value)
            } else if super::display_stream::ENABLED {
                r.permits_stream_write(value)
            } else if super::gpu_scanout::ENABLED {
                r.permits_scanout_write(value)
            } else if super::gpu_shader::RASTER {
                r.permits_raster_write(value)
            } else if super::gpu_shader::VERTEX {
                r.permits_vertex_write(value)
            } else {
                r.permits_dma_write(value)
            })
        {
            return Err(memory::Error::Precondition);
        }
        unsafe {
            crate::arch::aarch64::mmio::write32(r.address(), value);
        }
        crate::arch::aarch64::mmio::barrier();
        Ok(())
    }
}
pub fn run() -> bool {
    if !ENABLED {
        return true;
    }
    let mut report = Report::denied();
    let mut clear = None;
    if super::gpu_memory::snapshot().is_some_and(|r| r.code() == 0x207) {
        let claim = {
            let _guard = crate::scheduler::InterruptGuard::new();
            unsafe { core::ptr::replace(&raw mut CLAIM, None) }
        };
        if let Some(claim) = claim {
            let mut ram = super::gpu_memory::Ram::<{ dma_image::BASE }, { dma_image::WORDS }>;
            let nonce = u64::from_le_bytes(super::super::SESSION[16..24].try_into().unwrap());
            match Image::prepare(claim, &mut ram, nonce) {
                Ok(mut image) => {
                    if super::gpu_scanout::ENABLED {
                        (report, clear) = super::gpu_scanout::run(
                            &mut Bus,
                            &mut super::gpu_memory::Clock,
                            &mut image,
                            super::super::HZ,
                        );
                    } else if super::gpu_shader::ENABLED {
                        report = super::gpu_shader::run(
                            &mut Bus,
                            &mut super::gpu_memory::Clock,
                            &mut image,
                            super::super::HZ,
                        );
                    } else if super::gpu_fault::ENABLED {
                        report = super::gpu_fault::run(
                            &mut Bus,
                            &mut super::gpu_memory::Clock,
                            &mut image,
                            super::super::HZ,
                        );
                    } else if super::gpu_job_irq::ENABLED {
                        (report, clear) = super::gpu_job_irq::run(
                            &mut Bus,
                            &mut super::gpu_memory::Clock,
                            &mut image,
                            super::super::HZ,
                        );
                    } else if CLEAR_ENABLED {
                        (report, clear) = dma::run_with_clear(
                            &mut Bus,
                            &mut super::gpu_memory::Clock,
                            &mut image,
                            super::super::HZ,
                        );
                    } else {
                        report = dma::run(
                            &mut Bus,
                            &mut super::gpu_memory::Clock,
                            &mut image,
                            super::super::HZ,
                        );
                    }
                }
                Err(_) => report.error = Some(memory::Error::Memory),
            }
        }
    }
    record(0x280, 2, report);
    if let Some(pixels) = clear {
        record(0x290, 2, pixels);
        // Four u16 fields per surface keep both layouts in one trace record.
        // Preserve the 128-record journal's room for status and final reset.
        const LAYOUTS: [u64; 2] = {
            let mut encoded = [0; 2];
            let mut i = 0;
            while i < 2 {
                assert!(clear_image::WIDTHS[i] <= 0xffff);
                assert!(clear_image::HEIGHTS[i] <= 0xffff);
                assert!(clear_image::STRIDES[i] <= 0xffff);
                assert!(clear_image::OFFSETS[i] <= 0xffff);
                encoded[i] = ((clear_image::WIDTHS[i] as u64) << 48)
                    | ((clear_image::HEIGHTS[i] as u64) << 32)
                    | ((clear_image::STRIDES[i] as u64) << 16)
                    | clear_image::OFFSETS[i] as u64;
                i += 1;
            }
            encoded
        };
        super::trace::record(0x299, LAYOUTS[0], LAYOUTS[1]);
    }
    unsafe {
        REPORT = Some(report);
        CLEAR_REPORT = clear;
    }
    report.safe_to_close()
        && clear.is_none_or(Report::safe_to_close)
        && super::gpu_job_irq::safe_to_close()
        && super::gpu_fault::safe_to_close()
        && super::gpu_shader::safe_to_close()
        && super::gpu_scanout::status_safe()
        && super::display_stream::status_safe()
}
pub(super) fn record(base: u32, version: u64, report: Report) {
    super::trace::record(base, u64::from(report.code()), version);
    super::trace::record(
        base + 1,
        u64::from(report.last_register),
        u64::from(report.last_value),
    );
    super::trace::record(base + 2, dma_image::ROOT, dma_image::BYTES as u64);
    super::trace::record(base + 3, report.result[0], report.expected[0]);
    super::trace::record(base + 4, report.result[1], report.expected[1]);
    super::trace::record(
        base + 5,
        ((report.phase as u64) << 32) | u64::from(report.submitted),
        (u64::from(report.mmu_fault) << 32) | u64::from(report.job_status),
    );
    super::trace::record(base + 6, report.fault_address, 0);
    if let Some(m) = report.mismatch {
        super::trace::record(base + 7, u64::from(m.byte_offset), m.expected);
        super::trace::record(base + 8, m.observed, 1);
    } else {
        super::trace::record(base + 7, u64::MAX, 0);
        super::trace::record(base + 8, 0, 0);
    }
}
pub fn snapshot() -> Option<Report> {
    if !ENABLED {
        return None;
    }
    let _guard = crate::scheduler::InterruptGuard::new();
    unsafe { REPORT }
}
pub fn clear_snapshot() -> Option<Report> {
    if !CLEAR_ENABLED {
        return None;
    }
    let _guard = crate::scheduler::InterruptGuard::new();
    unsafe { CLEAR_REPORT }
}
