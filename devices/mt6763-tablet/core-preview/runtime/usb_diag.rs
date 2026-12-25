//! Opt-in laboratory export before any application or encrypted volume opens.
//! Polling is confined to this bounded diagnostic boot, never an OS frame/IRQ.
use gen_ui::{Canvas, Font};
use ogen_t40_port::usb_diag::{self, Control, Error, Milestone, Registers};
pub const ENABLED: bool = match option_env!("OGEN_T40_LAB_USB") {
    Some(v) => {
        v.len() == 1
            && matches!(
                v.as_bytes()[0],
                b'1' | b'2' | b'3' | b'4' | b'5' | b'6' | b'7' | b'8'
            )
    }
    None => false,
};
/// Mapping/validation capacity is identical in the supervised release pair.
/// The launch policy can only activate public export after service retirement.
pub const CAPABLE: bool = ENABLED || super::runtime_trial::RELEASE_CAPABLE;
pub const SHORT: bool = match option_env!("OGEN_T40_LAB_USB") {
    Some(v) => v.len() == 1 && matches!(v.as_bytes()[0], b'2' | b'4' | b'5' | b'6' | b'7'),
    None => false,
};
pub const NATIVE_TAIL: bool = match option_env!("OGEN_T40_LAB_USB") {
    Some(v) => v.len() == 1 && matches!(v.as_bytes()[0], b'3' | b'4'),
    None => false,
};
pub const CHARGER: bool = matches!(option_env!("OGEN_T40_LAB_USB"), Some(v) if v.len()==1 && matches!(v.as_bytes()[0],b'5'|b'6'|b'7'));
pub const POWER_READ: bool =
    matches!(option_env!("OGEN_T40_LAB_USB"), Some(v) if v.len()==1 && v.as_bytes()[0]==b'6');
pub const CHARGE_TRIAL: bool =
    matches!(option_env!("OGEN_T40_LAB_USB"), Some(v) if v.len()==1 && v.as_bytes()[0]==b'7');
pub const RUNTIME_TRIAL: bool =
    matches!(option_env!("OGEN_T40_LAB_USB"), Some(v) if v.len()==1 && v.as_bytes()[0]==b'8');
#[used]
static MODE: &[u8] = if RUNTIME_TRIAL {
    b"OGEN_NATIVE_LAB_USB_RUNTIME_REPORT_V1"
} else if CHARGE_TRIAL {
    b"OGEN_NATIVE_LAB_USB_CHARGE_REPORT_SHORT_V1"
} else if POWER_READ {
    b"OGEN_NATIVE_LAB_USB_POWER_REPORT_SHORT_V1"
} else if CHARGER {
    b"OGEN_NATIVE_LAB_USB_CHARGER_REPORT_SHORT_V1"
} else if NATIVE_TAIL && SHORT {
    b"OGEN_NATIVE_LAB_USB_SCENE_REPORT_SHORT_V1"
} else if NATIVE_TAIL {
    b"OGEN_NATIVE_LAB_USB_SCENE_REPORT_V1"
} else if SHORT {
    b"OGEN_NATIVE_LAB_USB_REPORT_SHORT_V1"
} else if ENABLED {
    b"OGEN_NATIVE_LAB_USB_REPORT_V1"
} else {
    b"OGEN_NATIVE_LAB_USB_DISABLED_V1"
};
const _: () = assert!(!ENABLED || !cfg!(feature = "development-installation"));
const _: () = assert!(
    !ENABLED
        || if CHARGER {
            !super::native_scene::ENABLED && !super::gpu::ENABLED
        } else if NATIVE_TAIL || RUNTIME_TRIAL {
            super::native_scene::ENABLED && !super::gpu::ENABLED
        } else {
            super::gpu::ENABLED
        }
);

pub fn validate(tree: &gen_boot::fdt::Fdt<'_>) -> Result<(), &'static str> {
    core::hint::black_box(MODE);
    if !CAPABLE {
        return Ok(());
    }
    if tree
        .required("/usb0@11200000", "compatible")
        .map_err(|_| "USB identity")?
        != b"mediatek,mt6763-usb20\0"
    {
        return Err("USB controller differs");
    }
    let reg = tree
        .required("/usb0@11200000", "reg")
        .map_err(|_| "USB resources")?;
    if reg.len() != 32
        || gen_boot::reg64(&reg[..16]).map_err(|_| "USB MAC")?
            != gen_boot::Region::new(usb_diag::MAC as u64, 0x10000).unwrap()
        || gen_boot::reg64(&reg[16..]).map_err(|_| "USB PHY")?
            != gen_boot::Region::new(usb_diag::PHY as u64, 0x10000).unwrap()
    {
        return Err("USB register extents differ");
    }
    Ok(())
}
#[derive(Clone, Copy, Default)]
pub(super) struct Status {
    phase: u32,
    register: u16,
    value: u32,
    error: u32,
    resets: u32,
    setups: u32,
    packets: u32,
}
struct Bus<'a> {
    display: Option<&'a mut super::display::Display>,
    status: Status,
}
impl Bus<'_> {
    fn show(&mut self) {
        if let Some(display) = self.display.as_deref_mut() {
            display.lab_usb_status(self.status);
        }
    }
    fn phase(&mut self, phase: u32) {
        self.status.phase = phase;
        self.show();
    }
}
impl Registers for Bus<'_> {
    fn read8(&mut self, r: u16) -> Result<u8, Error> {
        if !matches!(r, 0x01 | 0x0a | 0x20 | 0x60) {
            return Err(Error::Transport);
        }
        Ok(unsafe { core::ptr::read_volatile((usb_diag::MAC + usize::from(r)) as *const u8) })
    }
    fn write8(&mut self, r: u16, v: u8) -> Result<(), Error> {
        if !match r {
            0x00 => v < 128,
            0x01 => v & 0x40 == 0 || v == 0x40,
            0x0a | 0x20 => true,
            0x0b | 0x0e => v == 0,
            _ => false,
        } {
            return Err(Error::Transport);
        }
        unsafe {
            core::ptr::write_volatile((usb_diag::MAC + usize::from(r)) as *mut u8, v);
        }
        crate::arch::aarch64::mmio::barrier();
        Ok(())
    }
    fn read16(&mut self, r: u16) -> Result<u16, Error> {
        let known = matches!(r, 0x12 | 0x18 | 0x6c)
            || ((0x204..=0x274).contains(&r) && (r - 0x204).is_multiple_of(16));
        if !known {
            return Err(Error::Transport);
        }
        Ok(unsafe { core::ptr::read_volatile((usb_diag::MAC + usize::from(r)) as *const u16) })
    }
    fn write16(&mut self, r: u16, v: u16) -> Result<(), Error> {
        if !match r {
            6 | 8 => v == 0,
            0x12 => matches!(v, 0 | 2 | 10 | 0x40 | 0x48 | 0x60 | 0x80 | 0x100),
            _ => false,
        } {
            return Err(Error::Transport);
        }
        unsafe {
            core::ptr::write_volatile((usb_diag::MAC + usize::from(r)) as *mut u16, v);
        }
        crate::arch::aarch64::mmio::barrier();
        Ok(())
    }
    fn read32(&mut self, r: u16) -> Result<u32, Error> {
        if !matches!(r, 0x810 | 0xa00 | 0xb00) {
            return Err(Error::Transport);
        }
        Ok(unsafe { crate::arch::aarch64::mmio::read32(usb_diag::MAC + usize::from(r)) })
    }
    fn write32(&mut self, r: u16, v: u32) -> Result<(), Error> {
        let permitted = if r == usb_diag::QMU_GLOBAL {
            // Revalidate the inherited field at the actual write boundary.
            // No caller can set a queue-enable bit or alter any other field.
            v == usb_diag::disabled_qmu_global(self.read32(r)?)?
        } else {
            matches!((r, v), (0x810 | 0xa00, 4) | (0xa4, 0))
        };
        if !permitted {
            return Err(Error::Transport);
        }
        unsafe {
            crate::arch::aarch64::mmio::write32(usb_diag::MAC + usize::from(r), v);
        }
        crate::arch::aarch64::mmio::barrier();
        Ok(())
    }
    fn phy(&mut self, r: u16) -> Result<u32, Error> {
        if !usb_diag::PHY_REGS.contains(&r) {
            return Err(Error::Transport);
        }
        Ok(unsafe { crate::arch::aarch64::mmio::read32(usb_diag::PHY + usize::from(r)) })
    }
    fn set_phy(&mut self, r: u16, v: u32) -> Result<(), Error> {
        if !usb_diag::PHY_REGS.contains(&r) {
            return Err(Error::Transport);
        }
        unsafe {
            crate::arch::aarch64::mmio::write32(usb_diag::PHY + usize::from(r), v);
        }
        crate::arch::aarch64::mmio::barrier();
        Ok(())
    }
    fn delay_us(&mut self, micros: u32) {
        let begin = super::super::ticks();
        while super::super::ticks().wrapping_sub(begin) < u64::from(micros) * 13 {
            core::hint::spin_loop();
        }
    }
    fn checkpoint(&mut self, stage: Milestone, register: u16, value: u32) {
        self.status.phase = stage as u32;
        self.status.register = register;
        self.status.value = value;
        self.show();
    }
}
pub fn export(display: &mut super::display::Display) -> ! {
    let mut bus = Bus {
        display: Some(display),
        status: Status::default(),
    };
    bus.phase(1);
    if !super::boot_mode::return_armed() {
        bus.status.error = 0x100;
        bus.show();
        super::reset_to_fastboot();
    }
    bus.phase(2);
    if CHARGER {
        super::charger_read::run();
        super::power_read::run();
        super::charge_trial::run(bus.display.as_deref_mut().unwrap());
        serve(bus);
    }
    if super::gpu::capture().is_err() {
        bus.status.error = 0x101;
        bus.show();
        super::reset_to_fastboot();
    }
    // The regular UI boot starts these probes at Display::enable_interrupts.
    // This isolated path never reaches the UI: initialize the same IRQ/timer
    // owner once, then finish the deferred GPU work before freezing evidence.
    // Only the existing display buffer has been allocated. No input, app or
    // service exists yet, and polling never holds an IRQ guard.
    if super::gpu_irq::ENABLED {
        bus.phase(3);
        if crate::arch::aarch64::timer::init().is_err() {
            super::trace::record(0x300, 1, u64::MAX);
            super::reset_to_fastboot();
        }
        super::gpu::interrupts_ready();
    }
    // A status redraw seals all three public buffers. Preserve the GPU output
    // until its display transaction has completed and restored both layers.
    if super::gpu_scanout::ENABLED {
        bus.status.phase = 4;
    } else {
        bus.phase(4);
    }
    if !super::display_stream::ENABLED {
        let observation = super::scanout_observation::record();
        let path = super::display_path::record();
        super::display_irq::run(observation, path);
    }
    serve(bus)
}

/// Export only after the native scene campaign has retired its owners. Even
/// failed/quarantined trials can return numeric evidence without CPU scanout.
pub(super) fn scene_report(display: &mut super::display::Display) -> ! {
    if !NATIVE_TAIL || !super::boot_mode::return_armed() {
        super::reset_to_fastboot();
    }
    serve(Bus {
        display: Some(display),
        status: Status::default(),
    })
}

/// Public evidence only, after the real kernel has closed display and charger.
pub(super) fn runtime_report(display: &mut super::display::Display) -> ! {
    if !(RUNTIME_TRIAL || super::runtime_trial::extended()) || !super::boot_guard::armed() {
        super::reset_to_fastboot();
    }
    serve(Bus {
        display: Some(display),
        status: Status::default(),
    })
}

/// Terminal fault transport for the supervised complete-system diagnostic.
/// The CPU never resumes services, frames or storage after a fatal fault.
/// Export only a fresh fixed numeric record; never inspect their live state.
/// No watchdog feed, RTC/PMIC transaction, allocation or display access is
/// allowed here. The inherited reset deadline is neither extended nor renewed.
pub(in super::super) fn fault_report(fault: gen_hal::Fault) {
    if !begin_terminal_report() {
        return;
    }
    let session = super::super::SESSION[16..32].try_into().unwrap();
    terminal_report(ogen_t40_port::diagnostic::Log::fatal(session, fault).encode());
}

/// A deliberate defensive return is not a panic. Preserve its public numeric
/// trace before PSCI/reset, including the actual charger/RTC error. The same
/// inherited <=20s reset remains live with no feed; its worst-case deadline is
/// unchanged, including when an uncertain charger still requires recovery.
pub(super) fn reset_report() {
    if !begin_terminal_report() {
        return;
    }
    super::trace::record(0x4fe, 1, super::super::ticks());
    terminal_report(super::trace::snapshot());
}

fn begin_terminal_report() -> bool {
    use core::sync::atomic::{AtomicBool, Ordering};
    static ENTERED: AtomicBool = AtomicBool::new(false);
    if !super::runtime_trial::fault_export_ready() || ENTERED.swap(true, Ordering::AcqRel) {
        return false;
    }
    // Terminal path only. Keep the potentially faulted service stack and
    // graphics owners suspended; the original caller proceeds to halt.
    unsafe {
        core::arch::asm!("msr daifset, #0xf", options(nostack, preserves_flags));
    }
    true
}

fn terminal_report(report: ogen_t40_port::diagnostic::Console) {
    let session = super::super::SESSION[16..32].try_into().unwrap();
    let mut bus = Bus {
        display: None,
        status: Status::default(),
    };
    let begin = super::super::ticks();
    if let Ok(mut control) = Control::start(&mut bus, report.bytes(), session) {
        // PIO only, same bounded controller handoff as ordinary lab reports.
        // If USB is unavailable or this path faults again, halt/reset wins.
        while super::super::ticks().wrapping_sub(begin) < super::super::HZ {
            if control.poll(&mut bus).is_err() {
                break;
            }
            bus.delay_us(50);
        }
        let _ = Control::disconnect(&mut bus);
    }
}

fn serve(mut bus: Bus<'_>) -> ! {
    let report = super::trace::snapshot();
    let session = super::super::SESSION[16..32].try_into().unwrap();
    let result = Control::start(&mut bus, report.bytes(), session);
    if let Ok(mut control) = result {
        // Use the selected boot budget, including GPU work and USB setup.
        let start = super::super::START.load(core::sync::atomic::Ordering::Relaxed);
        let mut second = u64::MAX;
        while super::super::ticks().wrapping_sub(start)
            < super::super::HZ
                * if super::runtime_trial::extended() {
                    super::runtime_trial::boot_limit_seconds()
                } else {
                    super::super::PREVIEW_SECONDS
                }
        {
            super::feed();
            if let Err(error) = control.poll(&mut bus) {
                bus.status.error = error as u32 + 1;
                break;
            }
            // At most one public progress presentation per second. This is
            // outside packet handling, with the same framebuffer owner.
            let elapsed = super::super::ticks().wrapping_sub(start) / super::super::HZ;
            if elapsed != second {
                second = elapsed;
                bus.status.resets = control.resets;
                bus.status.setups = control.setups;
                bus.status.packets = control.packets;
                bus.show();
            }
            bus.delay_us(50);
        }
        let _ = Control::disconnect(&mut bus);
        super::trace::record(0x300, u64::from(control.resets), u64::from(control.setups));
    } else if let Err(error) = result {
        bus.status.error = error as u32 + 1;
        super::trace::record(
            0x300,
            u64::from(bus.status.phase),
            u64::from(bus.status.error),
        );
    }
    bus.show();
    // Keep a startup failure readable within the selected boot budget.
    // No retry, new register access, volume open or additional lifetime.
    let start = super::super::START.load(core::sync::atomic::Ordering::Relaxed);
    while super::super::ticks().wrapping_sub(start)
        < super::super::HZ
            * if super::runtime_trial::extended() {
                super::runtime_trial::boot_limit_seconds()
            } else {
                super::super::PREVIEW_SECONDS
            }
    {
        super::feed();
        bus.delay_us(1000);
    }
    if super::recovery_trial::ENABLED || super::runtime_trial::extended() {
        super::recovery_trial::stop_progress();
    }
    super::reset_to_fastboot();
}

pub(super) fn render(pixels: &mut [u32], status: Status) {
    pixels.fill(0xff10191e);
    let Some(mut canvas) = Canvas::new(pixels, 800, 1280) else {
        return;
    };
    canvas.text(64, 80, "OGEN Device Lab", Font::Title, 0xa0ead8);
    canvas.text(64, 138, "Transport USB natif", Font::Title, 0xffffff);
    canvas.text(
        64,
        194,
        "Diagnostic public - coffre inaccessible",
        Font::Body,
        0xb9c5c3,
    );
    let session = &super::super::SESSION[16..20];
    let code = u32::from_be_bytes(session.try_into().unwrap());
    let fields = [
        ("Session", code),
        ("Etape", status.phase),
        ("Registre", u32::from(status.register)),
        ("Valeur", status.value),
        ("Erreur (0 = aucune)", status.error),
        ("Resets USB", status.resets),
        ("Requetes", status.setups),
        ("Paquets", status.packets),
    ];
    for (i, (name, value)) in fields.into_iter().enumerate() {
        let y = 290 + i as i32 * 72;
        let mut text = [0; 8];
        for (n, byte) in text.iter_mut().enumerate() {
            *byte = b"0123456789ABCDEF"[((value >> (28 - n * 4)) & 15) as usize];
        }
        canvas.text(64, y, name, Font::Heading, 0xb9c5c3);
        canvas.text(
            470,
            y,
            core::str::from_utf8(&text).unwrap_or("????????"),
            Font::Heading,
            0xa0ead8,
        );
    }
    canvas.text(
        64,
        1050,
        "Garder le cable USB branche",
        Font::Body,
        0xffffff,
    );
    canvas.text(
        64,
        1100,
        if super::runtime_trial::closure() {
            "Secours Recovery par watchdog avant 90 s"
        } else if super::runtime_trial::extended() {
            "Secours Recovery par watchdog avant 660 s"
        } else if super::recovery_trial::ENABLED {
            "Secours Recovery par watchdog avant 65 s"
        } else if SHORT {
            "Retour automatique en Fastboot apres 20 s"
        } else {
            "Retour automatique en Fastboot apres 45 s"
        },
        Font::Body,
        0xb9c5c3,
    );
}
