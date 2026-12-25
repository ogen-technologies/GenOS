//! Damage-aware presentation into validated inherited scanout buffers.
//! The BSP owns optional PWM illumination; no DSI or scanout reprogramming.
use crate::arch::aarch64::copy::opaque_copy;
use alloc::{boxed::Box, vec, vec::Vec};
use core::{
    arch::asm,
    sync::atomic::{AtomicU64, Ordering},
};
use gen_hal::{DisplayDevice, PixelRect, Surface};
use ogen_t40_port::{
    handoff::Framebuffer,
    scanout::{Layer, Scanout},
};
const BASE: usize = 0x7f140000;
pub(super) const EXTENT: [usize; 2] = [800, 1280];
static PRESENTATIONS: AtomicU64 = AtomicU64::new(0);
static mut TIMING: (u64, u64, u64, u64, u64, bool) = (0, 0, 0, 0, 0, false);
pub fn record_timing(sample: gen_hal::status::FrameTiming) {
    let _guard = crate::scheduler::InterruptGuard::new();
    let slot = &raw mut TIMING;
    let s = unsafe { &mut *slot };
    if s.5 {
        return;
    }
    let now = super::super::ticks();
    if s.0 == 0 {
        s.0 = now;
    }
    s.1 += 1;
    s.2 = s.2.saturating_add(sample.render_us);
    s.3 = s.3.saturating_add(sample.scale_us);
    s.4 = s.4.saturating_add(sample.present_us);
    if s.1 >= 120 || (s.1 >= 2 && now.saturating_sub(s.0) >= super::super::HZ * 5) {
        super::trace::record(0x1b2, s.1, (now - s.0) / 13);
        super::trace::record(0x1b3, s.2 / s.1, s.3 / s.1);
        super::trace::record(0x1b4, s.4 / s.1, presentations());
        s.5 = true;
    }
}
pub fn presentations() -> u64 {
    PRESENTATIONS.load(Ordering::Relaxed)
}
pub struct Display {
    words: Vec<u64>,
    overlay: Vec<u64>,
    overlay_state: Option<Overlay>,
    targets: u8,
    uploaded_pixels: u64,
    cover: Option<bool>,
    backlight: Option<ogen_t40_port::backlight::Backlight>,
    native: Option<Box<super::native_scene::Compositor>>,
    native_cpu: bool,
    native_failed: bool,
    native_accepted: u64,
}
#[derive(Clone, Copy, PartialEq, Eq)]
enum Overlay {
    Input(super::input::Overlay),
    Gpu(ogen_t40_port::gpu::Snapshot),
}
impl Display {
    pub(super) fn trial_evidence(&mut self) {
        if !super::runtime_trial::enabled() {
            return;
        }
        if let Some(gpu) = self.native.as_deref_mut() {
            let device = gpu.device_mut();
            let d = device.diagnostic();
            super::trace::record(0x495, device.accepted(), d.0);
            super::trace::record(0x496, d.1, u64::from(d.2) << 32 | u64::from(d.3));
            let timing = device.publication_timing();
            super::trace::record(0x4d3, timing.count, timing.total_ticks);
            super::trace::record(0x4d4, timing.min_ticks, timing.max_ticks);
            super::trace::record(0x4d5, u64::from(device.boundary_publication()), 2);
        }
        super::trace::record(
            0x497,
            u64::from(self.cpu_available()),
            u64::from(self.native_failed),
        );
    }
    /// Public charging diagnostic only, through the same checked PWM owner as
    /// the OS. No application/private scene exists on this boot path.
    pub(super) fn lab_charge_power(&mut self, on: bool) -> Result<(), &'static str> {
        if !super::charge_trial::ENABLED {
            return Err("charge display scope");
        }
        self.backlight
            .as_mut()
            .ok_or("charge backlight absent")?
            .apply(
                &mut super::backlight::Bus,
                gen_hal::display::Power {
                    on,
                    brightness: 100,
                },
            )
            .map_err(|_| "charge backlight transition")?;
        Ok(())
    }
    /// Public lab-only boot progress. Reuses the owned presentation buffer;
    /// neither a second surface nor the application UI is initialized.
    pub(super) fn lab_usb_status(&mut self, status: super::usb_diag::Status) {
        // Preserve USB evidence even if the diagnostic cannot prove scanout
        // restoration. No CPU writes into uncertain display surfaces then.
        if !super::display_update::status_safe() || !self.cpu_available() {
            return;
        }
        let pixels = unsafe {
            core::slice::from_raw_parts_mut(
                self.words.as_mut_ptr().cast::<u32>(),
                self.words.len() * 2,
            )
        };
        super::usb_diag::render(pixels, status);
        self.transfer(None, true);
    }
    fn active_targets() -> u8 {
        let read = |offset| unsafe { crate::arch::aarch64::mmio::read32(0x14008000 + offset) };
        let enabled = read(0x2c) & 15;
        let mut layers = [Layer {
            enabled: false,
            address: 0,
            width: 0,
            height: 0,
            pitch_bytes: 0,
        }; 4];
        for (index, layer) in layers.iter_mut().enumerate() {
            if enabled & (1 << index) == 0 {
                continue;
            }
            let size = read(0x38 + index * 32);
            *layer = Layer {
                enabled: true,
                address: read(0xf40 + index * 32) as usize,
                width: (size & 0xfff) as usize,
                height: ((size >> 16) & 0xfff) as usize,
                pitch_bytes: (read(0x44 + index * 32) & 0xffff) as usize,
            };
        }
        let scanout = Scanout::from_handoff(Framebuffer {
            address: BASE,
            reserved_bytes: 0xdb0000,
            width: 800,
            height: 1280,
            stride: 800,
            buffers: 3,
        })
        .expect("qualified scanout");
        scanout.active_buffers(BASE, &layers).unwrap_or(7)
    }
    fn transfer(&mut self, damage: Option<PixelRect>, seal: bool) {
        if !self.cpu_available() {
            return;
        }
        let targets = if seal { 7 } else { Self::active_targets() };
        let changed = targets != self.targets;
        if changed {
            super::trace::record(0x1b0, u64::from(targets), self.uploaded_pixels);
        }
        self.targets = targets;
        let area = damage
            .filter(|_| !changed && self.overlay_state.is_none())
            .unwrap_or(PixelRect {
                x: 0,
                y: 0,
                width: 800,
                height: 1280,
            });
        // Expand to four-pixel groups for bounded paired GPR stores. The full
        // cached shadow is valid, including filter neighbours and letterboxing.
        let left = area.x / 4 * 4;
        let right = (area.x + area.width).div_ceil(4).min(200) * 4;
        let source = if self.overlay_state.is_some() {
            &self.overlay
        } else {
            &self.words
        };
        for buffer in 0..3 {
            if targets & (1 << buffer) == 0 {
                continue;
            }
            if left == 0 && right == 800 && area.y == 0 && area.height == 1280 {
                unsafe {
                    opaque_copy(
                        source.as_ptr(),
                        (BASE + buffer * 800 * 1280 * 4) as *mut u64,
                        source.len(),
                    );
                }
            } else {
                for y in area.y..area.y + area.height {
                    let offset = (y * 800 + left) / 2;
                    unsafe {
                        opaque_copy(
                            source.as_ptr().add(offset),
                            (BASE + buffer * 800 * 1280 * 4 + offset * 8) as *mut u64,
                            (right - left) / 2,
                        );
                    }
                }
            }
            self.uploaded_pixels += ((right - left) * area.height) as u64;
            super::feed();
        }
        unsafe {
            asm!("dsb sy", options(nostack));
        }
    }
    fn refresh_overlay(&mut self, force: bool) -> bool {
        let state = super::gpu::snapshot()
            .map(Overlay::Gpu)
            .or_else(|| super::input::overlay().map(Overlay::Input));
        if (!force || matches!(state, Some(Overlay::Gpu(_)))) && state == self.overlay_state {
            return false;
        }
        if let Some(view) = state {
            if self.overlay.is_empty() {
                self.overlay.resize(800 * 1280 / 2, 0);
            }
            let pixels = unsafe {
                core::slice::from_raw_parts_mut(self.overlay.as_mut_ptr().cast::<u32>(), 800 * 1280)
            };
            let source = unsafe {
                core::slice::from_raw_parts(self.words.as_ptr().cast::<u32>(), 800 * 1280)
            };
            match view {
                Overlay::Input(view) => super::calibration_view::render(pixels, source, view),
                Overlay::Gpu(report) => super::gpu::render(pixels, report),
            }
        } else if !self.overlay.is_empty() {
            self.overlay.fill(0);
            self.overlay = Vec::new();
        }
        let changed = state != self.overlay_state;
        self.overlay_state = state;
        changed
    }
}

impl DisplayDevice for Display {
    const FIXED_EXTENT: Option<[usize; 2]> = Some(EXTENT);
    fn enable_interrupts<C: gen_hal::InterruptController>(&mut self) -> Result<(), &'static str> {
        super::gpu::interrupts_ready();
        if super::native_scene::ENABLED {
            use super::native_scene::OpenError;
            let result = (|| {
                self.backlight
                    .as_mut()
                    .ok_or(OpenError::Backlight)?
                    .apply(
                        &mut super::backlight::Bus,
                        gen_hal::display::Power {
                            on: false,
                            brightness: 0,
                        },
                    )
                    .map_err(|_| OpenError::BacklightOff)?;
                super::native_scene::open()
            })();
            match result {
                Ok(compositor) => {
                    self.native = Some(Box::new(compositor));
                    super::trace::record(0x370, 1, super::super::ticks());
                }
                Err(stage) => {
                    use core::fmt::Write;
                    let _ = writeln!(crate::console::Console, "NATIVE_GRAPHICS: {stage:?}");
                    self.native_failed = true;
                    super::trace::record(0x372, stage as u64, 0);
                    super::trace::record(0x370, 0, super::super::ticks());
                }
            }
        }
        if super::usb_diag::NATIVE_TAIL {
            if let Some(gpu) = &mut self.native {
                let backlight = &mut self.backlight;
                let closed = super::native_scene::campaign(gpu, |on| {
                    backlight
                        .as_mut()
                        .ok_or(gen_graphics::GraphicsError::DeviceLost)?
                        .apply(
                            &mut super::backlight::Bus,
                            gen_hal::display::Power {
                                on,
                                brightness: if on { 40 } else { 0 },
                            },
                        )
                        .map(|_| ())
                        .map_err(|_| gen_graphics::GraphicsError::DeviceLost)
                });
                self.native_cpu = closed;
                self.native_failed = !closed;
            }
            super::usb_diag::scene_report(self);
        }
        Ok(())
    }
    unsafe fn init() -> Result<Self, &'static str> {
        let control: u64;
        unsafe {
            asm!("mrs {}, sctlr_el1",out(reg)control,options(nomem,nostack));
        }
        super::trace::record(0x91, control, 0x40200000);
        let mut display = Self {
            words: vec![0; 800 * 1280 / 2],
            overlay: Vec::new(),
            overlay_state: None,
            targets: 0,
            uploaded_pixels: 0,
            cover: None,
            backlight: super::backlight::capture(),
            native: None,
            native_cpu: false,
            native_failed: false,
            native_accepted: 0,
        };
        if super::system_charge::ENABLED && display.backlight.is_none() {
            return Err("resident mode requires backlight control");
        }
        if super::usb_diag::ENABLED
            && !super::usb_diag::NATIVE_TAIL
            && !super::runtime_trial::enabled()
        {
            // Diverges before input, services, the application UI or any volume
            // opens. The normal installed OS does not enter this diagnostic.
            super::usb_diag::export(&mut display);
        }
        Ok(display)
    }
    fn surface(&mut self) -> Surface<'_> {
        let pixels = unsafe {
            core::slice::from_raw_parts_mut(
                self.words.as_mut_ptr().cast::<u32>(),
                self.words.len() * 2,
            )
        };
        Surface::new(pixels, 800, 1280, 800).expect("validated native surface")
    }
    fn set_power(&mut self, power: gen_hal::display::Power) {
        if let Some(b) = self.backlight.as_mut() {
            match b.apply(&mut super::backlight::Bus, power) {
                Ok(changed) => {
                    super::runtime_trial::illumination(power.on, super::super::ticks());
                    if changed {
                        super::trace::record(
                            0x1c2,
                            (u64::from(power.on) << 8) | u64::from(power.brightness),
                            0,
                        );
                    }
                }
                Err(e) => {
                    super::trace::record(0x1c2, 0, e as u64 + 1);
                    if super::native_scene::ENABLED {
                        self.native_failed = true;
                    }
                    self.backlight = None;
                }
            }
        }
    }
    fn native_brightness(&self) -> bool {
        self.backlight.is_some()
    }
    fn present(&mut self) {
        self.cover = None;
        super::feed();
        self.refresh_overlay(true);
        self.transfer(None, false);
        if PRESENTATIONS.fetch_add(1, Ordering::Relaxed) == 0 {
            super::trace::record(0x95, 800, 1280);
        }
    }
    fn present_region(&mut self, area: PixelRect) {
        self.cover = None;
        if area.width == 0
            || area.height == 0
            || area.x.checked_add(area.width).is_none_or(|x| x > 800)
            || area.y.checked_add(area.height).is_none_or(|y| y > 1280)
        {
            self.present();
            return;
        }
        super::feed();
        self.refresh_overlay(true);
        self.transfer(Some(area), false);
        PRESENTATIONS.fetch_add(1, Ordering::Relaxed);
    }
    fn present_cover(&mut self, display_off: bool) {
        let seal = self.cover != Some(display_off);
        self.cover = Some(display_off);
        super::feed();
        if display_off {
            self.overlay_state = None;
        } else {
            self.refresh_overlay(true);
        }
        self.transfer(None, seal);
        if PRESENTATIONS.fetch_add(1, Ordering::Relaxed) == 0 {
            super::trace::record(0x95, 800, 1280);
        }
    }
    fn service(&mut self) {
        if self.cover == Some(true) || !self.cpu_available() {
            return;
        }
        if self.refresh_overlay(false) {
            self.transfer(None, false);
        }
    }
    fn graphics(&mut self) -> Option<&mut dyn gen_graphics::GraphicsBackend> {
        if self.native_cpu || self.native_failed {
            return None;
        }
        self.native
            .as_deref_mut()
            .map(|gpu| gpu as &mut dyn gen_graphics::GraphicsBackend)
    }
    fn recover_graphics(&mut self) -> gen_graphics::supervisor::Recovery {
        use gen_graphics::supervisor::Recovery;
        let Some(gpu) = &mut self.native else {
            return Recovery::Unavailable;
        };
        let result = gpu.device_mut().recover();
        if result == Recovery::Ready {
            self.native_cpu = true;
            self.words.fill(0);
            self.overlay.fill(0);
            self.overlay_state = None;
            self.targets = 0;
        }
        result
    }
    fn display_failed(&self) -> bool {
        self.native_failed
    }
    fn cpu_available(&self) -> bool {
        !self.native_failed && (self.native.is_none() || self.native_cpu)
    }
    fn next_presentation_us(&mut self) -> Option<u64> {
        if self.native_cpu || self.native_failed {
            return None;
        }
        let device = self.native.as_deref_mut()?.device_mut();
        let accepted = device.accepted();
        if accepted > self.native_accepted {
            PRESENTATIONS.fetch_add(accepted - self.native_accepted, Ordering::Relaxed);
            self.native_accepted = accepted;
            if accepted == 1 {
                super::trace::record(0x371, 1, super::super::ticks());
                super::trace::record(0x95, 800, 1280);
            }
        }
        device.next_service_us()
    }
}
