// q35/OVMF reference-owned pages; shared by its loader and BSP only.
pub const fn for_display(width: u32, height: u32) -> gen_boot::uefi::Layout {
    gen_boot::uefi::Layout {
        handoff: 0x05f0_0000,
        owned_start: 0x0200_0000,
        owned_end: if width == 3440 && height == 1440 {
            0x1480_0000
        } else {
            0x1380_0000
        },
    }
}
// Only the explicitly selected 8GiB inference profile owns these pages. The
// ordinary 512MiB reference and legacy user mappings retain their reservation.
#[cfg(any(feature = "native-inference", target_os = "uefi"))]
pub const INFERENCE_EXTENSION: u64 = 0x05f1_0000;
#[cfg(any(feature = "native-inference", target_os = "uefi"))]
pub const fn inference() -> gen_boot::uefi::inference::Reservations {
    gen_boot::uefi::inference::Reservations {
        image_start: 0x1_4400_0000,
        image_bytes: 36 * 1024 * 1024,
        private_start: 0x1_0000_0000,
        private_bytes: 1024 * 1024 * 1024,
        model_start: 0x1_8000_0000,
        model_bytes: (1_270_808_032u64 + 4095) & !4095,
    }
}
