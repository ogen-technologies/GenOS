//! Release qualification is selected before services by immutable boot data.
use core::sync::atomic::{AtomicU8, Ordering};
use gen_boot::supervision::{BYTES, Mode, decode, encode};

// The host must locate this one symbol inside a read-only, non-executable ELF
// segment. The image pair verifier permits changes only to its mode bytes.
#[used]
#[unsafe(no_mangle)]
pub static OGEN_RELEASE_SUPERVISION: [u8; BYTES] = encode(Mode::Permanent);
static SELECTED: AtomicU8 = AtomicU8::new(255);

pub fn capture() -> Result<(), &'static str> {
    if SELECTED.load(Ordering::Acquire) != 255 {
        return Err("release policy already captured");
    }
    // SAFETY: immutable, aligned Rust object in the kernel read-only mapping.
    // Volatile prevents constant folding of the post-link launch policy.
    let bytes = unsafe { core::ptr::read_volatile(&OGEN_RELEASE_SUPERVISION) };
    let mode = decode(&bytes).map_err(|_| "invalid release supervision policy")?;
    SELECTED.store(
        match mode {
            Mode::Permanent => 0,
            Mode::Qualification => 1,
            Mode::BootFault => 2,
            Mode::Closure => 3,
        },
        Ordering::Release,
    );
    Ok(())
}

pub fn active() -> bool {
    matches!(SELECTED.load(Ordering::Acquire), 1 | 3)
}
pub fn closure() -> bool {
    SELECTED.load(Ordering::Acquire) == 3
}
pub fn boot_fault() -> bool {
    SELECTED.load(Ordering::Acquire) == 2
}
