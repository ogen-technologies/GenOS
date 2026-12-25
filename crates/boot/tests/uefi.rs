use gen_boot::{Error, uefi::*};
const LAYOUT: Layout = Layout {
    handoff: 0x05f00000,
    owned_start: 0x02000000,
    owned_end: 0x13800000,
};
const OWNED_START: u64 = LAYOUT.owned_start;
const OWNED_END: u64 = LAYOUT.owned_end;
fn valid() -> Box<Handoff> {
    let mut h = Box::new(Handoff::empty(LAYOUT));
    h.framebuffer = Framebuffer {
        start: 0x8000_0000,
        bytes: 8 * 1024 * 1024,
        width: 1280,
        height: 800,
        stride: 1280,
        format: 1,
    };
    h.memory_count = 1;
    h.memory[0] = Memory {
        kind: 2,
        reserved: 0,
        start: OWNED_START,
        pages: (OWNED_END - OWNED_START) / 4096,
        attributes: 8,
    };
    h
}
#[test]
fn owned_memory_is_complete_nonruntime_and_does_not_alias_scanout() {
    let mut h = valid();
    assert_eq!(h.validate(), Ok(()));
    h.memory[0].kind = 10;
    assert_eq!(h.validate(), Err(Error::Conflict));
    h.memory[0].kind = 2;
    h.memory[0].attributes |= 1 << 63;
    assert_eq!(h.validate(), Err(Error::Conflict));
    h.memory[0].attributes = 8;
    h.framebuffer.start = OWNED_START;
    assert_eq!(h.validate(), Err(Error::Conflict));
}
#[test]
fn missing_overlapping_or_unbounded_firmware_descriptors_are_rejected() {
    let mut h = valid();
    h.memory[0].pages -= 1;
    assert_eq!(h.validate(), Err(Error::Missing));
    h.memory[0].pages += 1;
    h.memory_count = 2;
    h.memory[1] = h.memory[0];
    assert_eq!(h.validate(), Err(Error::Conflict));
    h.memory_count = MEMORY_CAPACITY as u32 + 1;
    assert_eq!(h.validate(), Err(Error::Invalid));
}
#[test]
fn framebuffer_stride_extent_format_and_boot_security_flags_are_checked() {
    let mut h = valid();
    h.framebuffer.start = 0;
    assert_eq!(h.validate(), Err(Error::Invalid));
    h.framebuffer.start = 0x8000_0000;
    h.framebuffer.stride = 1279;
    assert!(h.validate().is_err());
    h.framebuffer.stride = 1280;
    h.framebuffer.bytes = 1;
    assert!(h.validate().is_err());
    h.framebuffer.bytes = 8 * 1024 * 1024;
    h.framebuffer.format = 3;
    assert!(h.validate().is_err());
    h.framebuffer.format = 1;
    h.secure_boot = 1;
    h.setup_mode = 1;
    assert!(h.validate().is_err());
    h.setup_mode = 0;
    assert!(h.validate().is_ok());
}
#[test]
fn signed_transcript_binds_isa_length_and_every_digest_byte() {
    let m = transcript(123, [0x42; 32]);
    assert_eq!(u64::from_le_bytes(m[..8].try_into().unwrap()), 62);
    assert_ne!(m, transcript(124, [0x42; 32]));
    for i in 0..32 {
        let mut digest = [0x42; 32];
        digest[i] ^= 1;
        assert_ne!(m, transcript(123, digest));
    }
}

#[test]
fn bsp_layout_is_injected_and_rejected_on_overflow_or_foreign_reservations() {
    let h = valid();
    assert!(h.validate_for(LAYOUT).is_ok());
    let wrong = Layout {
        owned_start: LAYOUT.owned_start + 4096,
        ..LAYOUT
    };
    assert_eq!(h.validate_for(wrong), Err(Error::Conflict));
    assert!(
        Layout {
            handoff: u64::MAX - 4095,
            ..LAYOUT
        }
        .validate()
        .is_err()
    );
    assert!(
        Layout {
            owned_end: 0,
            ..LAYOUT
        }
        .validate()
        .is_err()
    );
}
