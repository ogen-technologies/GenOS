//! Fault injection at the terminal public-report boundary only. No storage,
//! new reset command, RTC write, watchdog reconfiguration or retry here.
pub const ENABLED: bool = matches!(option_env!("OGEN_T40_RECOVERY_TRIAL"),
    Some(v) if v.len() == 1 && v.as_bytes()[0] == b'1');
const _: () = assert!(
    !ENABLED
        || (super::runtime_trial::ENABLED
            && !cfg!(feature = "development-installation")
            && super::usb_diag::RUNTIME_TRIAL)
);
#[used]
static MODE: &[u8] = if ENABLED {
    b"OGEN_NATIVE_WATCHDOG_RECOVERY_TRIAL_V1"
} else {
    b"OGEN_NATIVE_WATCHDOG_RECOVERY_DISABLED_V1"
};

pub fn record() {
    core::hint::black_box(MODE);
    if !ENABLED && !super::runtime_trial::extended() {
        return;
    }
    if let Some(w) = super::watchdog_snapshot() {
        super::trace::record(0x4e3, u64::from(w.mode), u64::from(w.length));
        super::trace::record(
            0x4e4,
            u64::from(w.status),
            u64::from(w.recovery_trial_timer()) | u64::from(super::boot_guard::armed()) << 1,
        );
    }
}

/// Called after GPU retirement, charger restoration and public USB detach.
/// The inherited watchdog is the only source of the expected reset. Masking
/// interrupts also prevents an unrelated timer/service callback from feeding.
#[inline(never)]
pub fn stop_progress() -> ! {
    // Exercise the same masked halt as a real kernel fault. No parallel
    // architecture-specific stop/reset implementation in the board adapter.
    crate::halt()
}
