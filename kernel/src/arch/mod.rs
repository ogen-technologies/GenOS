#[cfg(target_arch = "aarch64")]
pub mod aarch64;
#[cfg(target_arch = "x86_64")]
pub mod x86_64;
#[cfg(target_arch = "aarch64")]
pub use aarch64 as cpu;
pub use cpu::{disable_interrupts, enable_interrupts, restore_interrupts};
#[cfg(target_arch = "x86_64")]
pub use x86_64 as cpu;
