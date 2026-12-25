//! Hardware contracts only: no QEMU, tablet, SoC, application or policy knowledge.
#![no_std]
#![deny(unsafe_op_in_unsafe_fn)]
pub mod audio;
pub mod connectivity;
pub mod dispatch;
pub mod display;
pub mod execution;
pub mod feedback;
pub mod input;
pub mod mapping;
pub mod power;
pub mod scale;
pub mod services;
pub mod status;
pub mod update;
pub mod viewport;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Region {
    pub start: usize,
    pub size: usize,
}
impl Region {
    pub const fn new(start: usize, size: usize) -> Self {
        Self { start, size }
    }
    pub fn end(self) -> Option<usize> {
        self.start.checked_add(self.size)
    }
    pub fn contains(self, other: Self) -> bool {
        matches!((self.end(), other.end()), (Some(end), Some(other_end))
            if other.size > 0 && other.start >= self.start && other_end <= end)
    }
    pub fn overlaps(self, other: Self) -> bool {
        matches!((self.end(), other.end()), (Some(end), Some(other_end))
            if self.start < other_end && other.start < end)
    }
}

#[derive(Clone, Copy)]
pub struct MemoryMap {
    pub ram: Region,
    pub kernel: Region,
    pub dma: Region,
    /// Additional device-owned buffers, separate from scanout and service queues.
    pub auxiliary_dma: &'static [Region],
    pub devices: &'static [Region],
}
/// Static capacity advertised by an architecture's actual page-table mapper.
/// These bounds validate reservations; they neither allocate nor map memory.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct MappingLimits {
    pub kernel_bytes: usize,
    pub physical_end: u64,
    pub kernel_alignment: usize,
}
impl MemoryMap {
    /// Current ARM64 mapper: low 4 GiB, exact 4 KiB device/DMA extents and an
    /// aligned kernel window of at most 32 MiB. Ownership is a BSP responsibility.
    pub fn validate(self, user_virtual: Region) -> Result<(), &'static str> {
        self.validate_with(
            user_virtual,
            MappingLimits {
                kernel_bytes: 32 * 1024 * 1024,
                physical_end: 0x1_0000_0000,
                kernel_alignment: 2 * 1024 * 1024,
            },
        )
    }
    pub fn validate_with(
        self,
        user_virtual: Region,
        limits: MappingLimits,
    ) -> Result<(), &'static str> {
        const PAGE: usize = 4096;
        if limits.kernel_bytes == 0
            || limits.kernel_alignment < PAGE
            || !limits.kernel_alignment.is_power_of_two()
            || limits.physical_end == 0
            || !limits.physical_end.is_multiple_of(PAGE as u64)
        {
            return Err("invalid mapper capacity");
        }
        if !self.ram.contains(self.kernel)
            || !self.ram.contains(self.dma)
            || self
                .ram
                .end()
                .is_none_or(|end| end as u64 > limits.physical_end)
            || self.kernel.size > limits.kernel_bytes
            || self.kernel.overlaps(self.dma)
            || !self.kernel.start.is_multiple_of(limits.kernel_alignment)
            || !self.kernel.size.is_multiple_of(limits.kernel_alignment)
        {
            return Err("invalid RAM reservations");
        }
        for region in [self.kernel, self.dma]
            .into_iter()
            .chain(self.auxiliary_dma.iter().copied())
            .chain(self.devices.iter().copied())
        {
            if region.size == 0
                || !region.start.is_multiple_of(PAGE)
                || !region.size.is_multiple_of(PAGE)
                || region
                    .end()
                    .is_none_or(|end| end as u64 > limits.physical_end)
                || region.overlaps(user_virtual)
            {
                return Err("unsupported mapping window");
            }
        }
        for (i, region) in self.auxiliary_dma.iter().enumerate() {
            if !self.ram.contains(*region)
                || region.overlaps(self.kernel)
                || region.overlaps(self.dma)
                || self.auxiliary_dma[..i].iter().any(|r| r.overlaps(*region))
            {
                return Err("overlapping auxiliary DMA reservations");
            }
        }
        for (i, device) in self.devices.iter().enumerate() {
            if self.ram.overlaps(*device) || self.devices[..i].iter().any(|r| r.overlaps(*device)) {
                return Err("overlapping MMIO windows");
            }
        }
        Ok(())
    }

    /// Capacity planning only. Does not grant ownership or establish mappings.
    pub fn fine_tables_required(self) -> Result<usize, &'static str> {
        let mut windows = [false; 2048];
        for region in core::iter::once(self.dma)
            .chain(self.auxiliary_dma.iter().copied())
            .chain(self.devices.iter().copied())
        {
            for chunk in mapping::Uniform::new(region)? {
                if chunk.bytes == mapping::PAGE {
                    windows[chunk.start / mapping::BLOCK] = true;
                }
            }
        }
        Ok(windows.into_iter().filter(|&used| used).count())
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum KeyCode {
    /// Physical position and modifier bits, interpreted by the selected input
    /// method, never by a device driver. Bits in order: left/right shift, caps, AltGr, left/right Ctrl, left Alt.
    Physical {
        code: u16,
        modifiers: u8,
    },
    Character(char),
    Backspace,
    Up,
    Down,
    Left,
    Right,
    Tab,
    One,
    Two,
    Three,
    D,
    X,
    Space,
    T,
    Enter,
    P,
    R,
    H,
    C,
    J,
    Escape,
}
impl KeyCode {
    pub fn character(self) -> Option<char> {
        match self {
            Self::Character(c) => Some(c),
            Self::One => Some('1'),
            Self::Two => Some('2'),
            Self::Three => Some('3'),
            Self::D => Some('d'),
            Self::X => Some('x'),
            Self::Space => Some(' '),
            Self::T => Some('t'),
            Self::P => Some('p'),
            Self::R => Some('r'),
            Self::H => Some('h'),
            Self::C => Some('c'),
            Self::J => Some('j'),
            _ => None,
        }
    }
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum TouchPhase {
    Down,
    Move,
    Up,
    Cancel,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum SystemButton {
    /// Trusted physical button edge, independent of keyboard layout or app focus.
    Power,
    /// A held physical button, recognized once independently of focus/layout.
    PowerMenu,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum InputEvent {
    KeyPress(KeyCode),
    SystemButton(SystemButton),
    /// Physical display coordinates; transformed to logical UI coordinates by
    /// the compositor, never interpreted as permission changes in a driver.
    Touch {
        x: u32,
        y: u32,
        phase: TouchPhase,
    },
}

/// Earliest trusted collection time, in the supervisor's monotonic microseconds.
/// None means unavailable, not zero. It must never drive security deadlines.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct InputSample {
    pub event: InputEvent,
    pub observed_at_us: Option<u64>,
}
impl InputSample {
    pub const fn unstamped(event: InputEvent) -> Self {
        Self {
            event,
            observed_at_us: None,
        }
    }
    pub const fn observed(event: InputEvent, at_us: u64) -> Self {
        Self {
            event,
            observed_at_us: Some(at_us),
        }
    }
}

pub trait ConsoleDevice {
    /// # Safety
    /// The board owns the declared MMIO, on the sole boot CPU before other users.
    unsafe fn init();
    fn put(byte: u8);
    fn get() -> Option<u8>;
}
pub trait InputDevice: Sized {
    /// # Safety
    /// Once per device, after its MMIO and exclusive DMA reservations are mapped.
    unsafe fn init() -> Result<Self, &'static str>;
    /// Enable wakeups after the interrupt controller has been initialized.
    fn enable_interrupts<C: InterruptController>(&mut self) -> Result<(), &'static str> {
        Ok(())
    }
    /// Acknowledge and harvest a bounded batch into driver-owned storage.
    /// Must not enter the UI, allocate or wait for a device completion.
    fn interrupt(_irq: u32) -> bool {
        false
    }
    fn poll(&mut self) -> Option<InputEvent>;
    fn poll_sample(&mut self) -> Option<InputSample> {
        self.poll().map(InputSample::unstamped)
    }
}
pub trait InterruptController {
    const NAME: &'static str;
    /// # Safety
    /// CPU0, interrupts masked, firmware handoff and MMIO validated by the board.
    unsafe fn init() -> Result<(), &'static str>;
    /// Route a validated shared peripheral interrupt to the boot CPU.
    fn enable_spi(irq: u32, edge: bool) -> Result<(), &'static str>;
    fn acknowledge() -> u32;
    fn finish(ack: u32);
}

/// A borrowed XRGB8888 render surface. Drivers own the mapping and cache policy.
pub struct Surface<'a> {
    pixels: &'a mut [u32],
    width: usize,
    height: usize,
    stride: usize,
}
/// Logical pixel region, independent of a renderer or display driver.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct PixelRect {
    pub x: usize,
    pub y: usize,
    pub width: usize,
    pub height: usize,
}
impl<'a> Surface<'a> {
    pub fn new(
        pixels: &'a mut [u32],
        width: usize,
        height: usize,
        stride: usize,
    ) -> Result<Self, &'static str> {
        if width == 0
            || height == 0
            || width > 8192
            || height > 8192
            || stride < width
            || height
                .checked_mul(stride)
                .is_none_or(|size| size > pixels.len())
        {
            return Err("invalid display geometry");
        }
        Ok(Self {
            pixels,
            width,
            height,
            stride,
        })
    }
    pub fn width(&self) -> usize {
        self.width
    }
    pub fn height(&self) -> usize {
        self.height
    }
    pub fn stride(&self) -> usize {
        self.stride
    }
    pub fn pixels(&mut self) -> &mut [u32] {
        self.pixels
    }
    /// Exact native footprint of a logical update, including bilinear neighbours.
    pub fn damage_region(&self, width: usize, height: usize, area: PixelRect) -> Option<PixelRect> {
        if width == 0
            || height == 0
            || width > 8192
            || height > 8192
            || area.width == 0
            || area.height == 0
            || area.x.checked_add(area.width)? > width
            || area.y.checked_add(area.height)? > height
        {
            return None;
        }
        let v = viewport::Viewport::fit(self.width, self.height, width, height)?;
        let padding = usize::from(v.width != width || v.height != height);
        let left = area.x.saturating_sub(padding) * v.width / width;
        let right = ((area.x + area.width + padding).min(width) * v.width).div_ceil(width);
        let top = area.y.saturating_sub(padding) * v.height / height;
        let bottom = ((area.y + area.height + padding).min(height) * v.height).div_ceil(height);
        Some(PixelRect {
            x: v.left + left,
            y: v.top + top,
            width: right - left,
            height: bottom - top,
        })
    }
    /// Aspect-preserving, bilinear RGB copy, with an exact path at native size.
    /// Row padding and trailing memory remain untouched; margins become black.
    pub fn blit(
        &mut self,
        source: &[u32],
        width: usize,
        height: usize,
    ) -> Result<(), &'static str> {
        self.blit_with_kernel(source, width, height, &scale::Portable)
    }
    pub fn blit_with_kernel(
        &mut self,
        source: &[u32],
        width: usize,
        height: usize,
        kernel: &impl scale::Kernel,
    ) -> Result<(), &'static str> {
        if width == 0
            || height == 0
            || width > 8192
            || height > 8192
            || width.checked_mul(height) != Some(source.len())
        {
            return Err("invalid source geometry");
        }
        if self.width == width && self.height == height && self.stride == width {
            self.pixels[..source.len()].copy_from_slice(source);
            return Ok(());
        }
        let viewport = viewport::Viewport::fit(self.width, self.height, width, height)
            .ok_or("invalid viewport")?;
        let (w, h, left, top) = (viewport.width, viewport.height, viewport.left, viewport.top);
        for y in 0..self.height {
            let row = &mut self.pixels[y * self.stride..y * self.stride + self.width];
            if (top..top + h).contains(&y) {
                row[..left].fill(0);
                row[left + w..].fill(0);
                if w == width && h == height {
                    row[left..left + w]
                        .copy_from_slice(&source[(y - top) * width..(y - top + 1) * width]);
                }
            } else {
                row.fill(0);
            }
        }
        if w != width || h != height {
            scale::blit(
                source,
                (width, height),
                self.pixels,
                self.stride,
                viewport,
                PixelRect {
                    x: 0,
                    y: 0,
                    width: w,
                    height: h,
                },
                kernel,
            );
        }
        Ok(())
    }
    /// Update native pixels affected by `area`, including filter neighbours.
    /// Requires an earlier full blit; preserves letterboxing, stride and guards.
    pub fn blit_region(
        &mut self,
        source: &[u32],
        width: usize,
        height: usize,
        area: PixelRect,
    ) -> Result<(), &'static str> {
        self.blit_region_with_kernel(source, width, height, area, &scale::Portable)
    }
    pub fn blit_region_with_kernel(
        &mut self,
        source: &[u32],
        width: usize,
        height: usize,
        area: PixelRect,
        kernel: &impl scale::Kernel,
    ) -> Result<(), &'static str> {
        if width == 0
            || height == 0
            || width > 8192
            || height > 8192
            || width.checked_mul(height) != Some(source.len())
            || area.width == 0
            || area.height == 0
            || area.x.checked_add(area.width).is_none_or(|end| end > width)
            || area
                .y
                .checked_add(area.height)
                .is_none_or(|end| end > height)
        {
            return Err("invalid damage geometry");
        }
        let v = viewport::Viewport::fit(self.width, self.height, width, height)
            .ok_or("invalid viewport")?;
        let native = v.width == width && v.height == height;
        // One source pixel covers the filter footprint. Global sample positions
        // make regional updates identical to a full redraw, without tile seams.
        let damage = self
            .damage_region(width, height, area)
            .ok_or("invalid damage geometry")?;
        let (left, right, top, bottom) = (
            damage.x - v.left,
            damage.x - v.left + damage.width,
            damage.y - v.top,
            damage.y - v.top + damage.height,
        );
        if native {
            for y in top..bottom {
                let target_row = (y + v.top) * self.stride + v.left;
                let row = &mut self.pixels[target_row + left..target_row + right];
                row.copy_from_slice(&source[y * width + left..y * width + right]);
            }
        } else {
            scale::blit(
                source,
                (width, height),
                self.pixels,
                self.stride,
                v,
                PixelRect {
                    x: left,
                    y: top,
                    width: right - left,
                    height: bottom - top,
                },
                kernel,
            );
        }
        Ok(())
    }
    pub fn compose_with_kernel(
        &mut self,
        source: &[u32],
        width: usize,
        height: usize,
        area: Option<PixelRect>,
        kernel: &impl scale::Kernel,
    ) -> Result<Option<PixelRect>, &'static str> {
        if let Some(area) = area {
            let damage = self
                .damage_region(width, height, area)
                .ok_or("invalid damage geometry")?;
            self.blit_region_with_kernel(source, width, height, area, kernel)?;
            Ok(Some(damage))
        } else {
            self.blit_with_kernel(source, width, height, kernel)?;
            Ok(None)
        }
    }
}
pub trait DisplayDevice: Sized {
    /// Maximum interactive CPU cadence the board can schedule.
    const CPU_MOTION_HZ: u32 = 60;
    /// Name of the initial CPU presenter in graphics diagnostics.
    const CPU_BACKEND_NAME: &'static str = "ramfb";
    /// Stable physical extent for a fixed panel. Configurable displays select
    /// their assets from the viewport measured at runtime.
    const FIXED_EXTENT: Option<[usize; 2]> = None;
    /// Nonblocking fallback after GraphicsBackend::begin_recovery. Return
    /// Ready only after DMA and scanout have been made safe for CPU rendering.
    /// Default denies recovery: a CPU buffer alone is not a working scanout.
    fn recover_graphics(&mut self) -> gen_graphics::supervisor::Recovery {
        gen_graphics::supervisor::Recovery::Unavailable
    }
    /// A CPU surface must not be written while a display/DMA reader owns it.
    fn cpu_available(&self) -> bool {
        true
    }
    /// Permanent scanout failure, distinct from bounded DMA backpressure.
    /// The driver must stop DMA or quarantine all of its buffers on failure.
    fn display_failed(&self) -> bool {
        false
    }
    /// Bounded driver-owned presentation maintenance, on the UI owner only.
    /// Allows development calibration overlays without injecting UI events.
    /// Must not change application state or wait for an input operation.
    fn service(&mut self) {}
    /// A deadline independent of application animation and service work.
    /// Idle display drivers return None and need no additional timer wake.
    fn next_presentation_us(&mut self) -> Option<u64> {
        None
    }
    fn interrupt(_irq: u32) -> bool {
        false
    }
    /// Optional development readback address, never an application mapping.
    fn capture_address(&self) -> Option<usize> {
        None
    }
    fn graphics(&mut self) -> Option<&mut dyn gen_graphics::GraphicsBackend> {
        None
    }
    fn enable_interrupts<C: InterruptController>(&mut self) -> Result<(), &'static str> {
        Ok(())
    }
    fn capture(&mut self) -> Result<(), &'static str> {
        Ok(())
    }
    /// # Safety
    /// Initialize once, with exclusive ownership of all declared framebuffer and DMA memory.
    unsafe fn init() -> Result<Self, &'static str>;
    fn surface(&mut self) -> Surface<'_>;
    /// CPU filtering can use a board-selected architecture kernel. All geometry,
    /// clipping, damage and memory bounds remain owned by Surface.
    fn compose(
        &mut self,
        source: &[u32],
        width: usize,
        height: usize,
        area: Option<PixelRect>,
        kernel: &impl scale::Kernel,
    ) -> Result<Option<PixelRect>, &'static str> {
        self.surface()
            .compose_with_kernel(source, width, height, area, kernel)
    }
    fn present(&mut self);
    /// Optional panel/backlight control. GPU illumination waits for an ordered
    /// scanout acknowledgement in the current security epoch. A physical
    /// presenter must retire the old scanout reader before acknowledging it.
    /// Asynchronous CPU drivers must also defer illumination until the queued
    /// cover is latched. Turning illumination off never needs a rendering wait.
    /// This controls the panel, not CPU suspend or GPU power domains.
    fn set_power(&mut self, _power: display::Power) {}
    fn native_brightness(&self) -> bool {
        false
    }
    /// Preserve pixels outside this native region. Drivers without a regional
    /// transfer use their existing full presentation; the first frame is full.
    fn present_region(&mut self, _area: PixelRect) {
        self.present();
    }
    /// Submit one frame after all the listed native damage has been composed.
    /// A single-transfer device keeps its latch/fence semantics.
    fn present_regions(&mut self, areas: &[PixelRect]) {
        let Some((&first, rest)) = areas.split_first() else {
            return;
        };
        let mut bounds = first;
        for area in rest {
            let right = bounds
                .x
                .saturating_add(bounds.width)
                .max(area.x.saturating_add(area.width));
            let bottom = bounds
                .y
                .saturating_add(bounds.height)
                .max(area.y.saturating_add(area.height));
            bounds.x = bounds.x.min(area.x);
            bounds.y = bounds.y.min(area.y);
            bounds.width = right - bounds.x;
            bounds.height = bottom - bounds.y;
        }
        self.present_region(bounds);
    }
    /// Public security boundary: sanitize any spare scanout buffers on the first
    /// covered frame and whenever the display turns black. `surface` already
    /// contains the public/black image. A driver must not reveal a stale app
    /// image if its inherited scanout changes buffers while locked.
    fn present_cover(&mut self, _display_off: bool) {
        self.present();
    }
}

/// Non-sensitive fatal evidence. A platform may retain numeric diagnostics;
/// panic messages and application data are deliberately absent.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Fault {
    BootContract,
    MappedBootContract,
    Panic {
        source: u64,
        line: u32,
        column: u32,
    },
    Exception {
        syndrome: u64,
        pc: u64,
        address: u64,
    },
}

impl Fault {
    /// Identify a static source location without exporting panic text, paths,
    /// formatting arguments or any application data.
    pub const fn panic_at(file: &str, line: u32, column: u32) -> Self {
        let mut source = 0xcbf29ce484222325u64;
        let bytes = file.as_bytes();
        let mut i = 0;
        while i < bytes.len() {
            // FNV-1a is an identifier, not an authentication primitive. Its
            // multiplication is explicitly defined modulo 2^64.
            source = (source ^ bytes[i] as u64).wrapping_mul(0x100000001b3);
            i += 1;
        }
        Self::Panic {
            source,
            line,
            column,
        }
    }
}

/// A compiled board support package is the only place that selects devices and
/// memory. Device discovery alone never makes an unknown phone bootable.
/// Exclusive radio/USB controller composition. Factories run once on their
/// service owner, never from a view or an interrupt. A failed initialization
/// cannot be interpreted as a simulated or connected peripheral.
pub trait ConnectivityPlatform {
    type Wifi: connectivity::WifiDevice;
    type Bluetooth: connectivity::BluetoothDevice;
    type Usb: connectivity::UsbDevice;
    fn init_wifi() -> Result<Self::Wifi, connectivity::Failure>;
    fn init_bluetooth() -> Result<Self::Bluetooth, connectivity::Failure>;
    fn init_usb() -> Result<Self::Usb, connectivity::Failure>;
}

pub trait Platform {
    /// Every future radio/audio/resident integration must declare its actual
    /// deadline reservations before the 30% ordinary CPU policy can be enabled.
    /// A BSP that has not reviewed those requirements conservatively refuses it.
    fn energy_required_reservations() -> dispatch::RequiredReservations {
        dispatch::RequiredReservations::Unspecified
    }
    /// Measured/admitted assistant resources. No engine, microphone or isolated
    /// executor is inferred from a CPU name or a graphics capability.
    fn assistant_budget() -> gen_system::assistant::Budget {
        gen_system::assistant::Budget::UNAVAILABLE
    }
    /// Explicit presentation capability selected by the BSP/host. A large
    /// framebuffer alone does not turn a touch device into a desktop.
    fn windowed_workspace() -> bool {
        false
    }
    /// Inputs actually provided by this BSP. A discovered device or a windowed
    /// layout does not establish that a controller has been initialized.
    fn application_input_capabilities() -> u8 {
        0
    }
    fn notification_feedback_capabilities() -> feedback::Capabilities {
        feedback::Capabilities {
            sound: false,
            vibration: false,
        }
    }
    /// Nonblocking service-owner operation. An implementation owns its device
    /// deadline; UI and IRQ code must never call this hook.
    fn notification_feedback(_cue: feedback::Cue) -> Result<(), services::DeviceError> {
        Err(services::DeviceError::Unavailable)
    }
    /// A firmware charge boot must not open user storage or start applications.
    fn boot_power_mode() -> gen_system::power::charging::BootMode {
        gen_system::power::charging::BootMode::System
    }
    /// Explicit resident-service capability; cable presence alone is not one.
    fn charge_only_supported() -> bool {
        false
    }
    /// Called after display retirement and irreversible service suspension.
    /// Disable optional producers without I/O, allocation or restoring a bus.
    fn enter_charge_only() {}
    /// Fresh, read-only projection from the resident charging owner. No I/O.
    fn charge_only_supply() -> Option<bool> {
        None
    }
    /// Main-context escape from failed headless maintenance. The BSP owns the
    /// independent firmware route; this never grants storage or USB authority.
    fn charge_only_fault() -> Result<core::convert::Infallible, gen_system::power::Failure> {
        Err(gen_system::power::Failure::Unavailable)
    }
    fn power_capabilities() -> gen_system::power::Capabilities {
        gen_system::power::Capabilities::NONE
    }
    /// Called by the supervisor only after storage synchronization, session
    /// revocation and presentation of the public shutdown cover. Success does
    /// not return; a failed firmware call must leave the OS usable and locked.
    fn power(
        _action: gen_system::power::Action,
    ) -> Result<core::convert::Infallible, gen_system::power::Failure> {
        Err(gen_system::power::Failure::Unavailable)
    }
    /// Stop resident peripheral work before graphics retirement. Preserve the
    /// independent rescue latch until prepare_power, after DMA has stopped.
    fn quiesce_power(_action: gen_system::power::Action, _now_us: u64) -> power::Preparation {
        power::Preparation::Ready
    }
    /// Deferred final maintenance retirement, after graphics DMA has stopped.
    /// Called with IRQs enabled after the session/storage shutdown handshake.
    /// Never wait or allocate here.
    /// Ready proves that a subsequent power() cannot interrupt a bus write.
    fn prepare_power(_action: gen_system::power::Action, _now_us: u64) -> power::Preparation {
        power::Preparation::Ready
    }
    /// A failed physical handoff may resume healthy, retired maintenance.
    /// This only requests resumption; actual I/O stays in progress().
    fn cancel_power() {}
    /// Explicit public laboratory episode. The ordinary OS returns false.
    /// Storage authority remains the independent boot/ownership contract.
    fn runtime_qualification() -> bool {
        false
    }
    /// Public phase counters only; called from the main context, never an IRQ.
    fn qualification_event(_event: u8, _elapsed_us: u64) {}
    /// Successful normal service shutdown barrier, without user content.
    /// Qualification telemetry only, after service keys/tasks/queues close.
    /// `durable` is false on a failed barrier; that must never authorize power
    /// removal or a successful qualification. The default grants no transport.
    fn qualification_storage_retired(_durable: bool) {}
    /// Numeric power-coordinator transitions, with no application content.
    fn qualification_power_phase(_phase: power::Phase, _now_us: u64) {}
    /// Negative diagnostic acknowledgement, after key/task/queue closure.
    /// This deliberately makes no storage durability or power-off claim.
    fn qualification_service_sealed() {}
    /// Public failure context copied by the supervisor before terminal cleanup.
    fn qualification_context(_power_stage: u8, _pending_frames: u8, _presentation_pending: bool) {}
    /// Focused lifecycle diagnostic; never a prolonged-runtime admission.
    fn qualification_fast() -> bool {
        false
    }
    /// Select the fixed extended episode; false for ordinary operation.
    fn qualification_extended() -> bool {
        false
    }
    fn qualification_charge_only_us() -> u64 {
        8_000_000
    }
    /// Public failure code owned by the laboratory protocol, without input
    /// coordinates, key contents or private application data. Main context only.
    fn qualification_failed(_code: u8, _elapsed_us: u64) {}
    /// Explicit storage-free campaign endpoint. Default keeps the restart
    /// episode; the optional tail exercises the normal shutdown/charge path.
    fn qualification_charge_only() -> bool {
        false
    }
    /// Called after eight seconds in the terminal charge-only loop. The BSP
    /// must retire its resident services before exporting numeric evidence.
    fn finish_charge_only_qualification(_display: &mut Self::Display, _elapsed_us: u64) {}
    /// Invoked after the normal session/presentation/device retirement, or to
    /// report a failed bounded episode. A board may export numeric evidence
    /// and return to its independent firmware. No private data is exposed.
    fn finish_qualification(_display: &mut Self::Display, _retired: bool) {}
    /// # Safety
    /// Sole boot CPU, IRQ and MMU disabled. Interpret the architecture's opaque
    /// firmware pointer and establish this BSP's resources before any drivers.
    unsafe fn prepare_boot(_firmware: usize) -> Result<(), &'static str> {
        Ok(())
    }
    /// # Safety
    /// The core mappings are active; CPU0 has IRQ masked and the heap allocator
    /// has not started. A BSP can sanitize its exclusively owned working RAM.
    unsafe fn mapped_boot() -> Result<(), &'static str> {
        Ok(())
    }
    /// Device maintenance after real main-loop progress; never invoked by IRQs.
    fn progress() {}
    /// An in-flight bounded device exchange must progress before another UI
    /// composition. Main context only; no I/O or allocation in this query.
    /// The BSP retains its own absolute timeout and next_maintenance_us wake;
    /// this cannot become an unbounded reason to postpone frames.
    fn maintenance_pending() -> bool {
        false
    }
    /// Terminal maintenance failure, queried on main without I/O/allocation.
    /// Reporting it never releases a quarantined device or clears a fault.
    fn maintenance_failed() -> bool {
        false
    }
    /// Earliest pending BSP maintenance in monotonic microseconds. This wakes
    /// the supervisor even with a sleeping display; it never requests a frame
    /// or replaces a service/presentation deadline. None adds no timer wake.
    /// Implementations return promptly, without I/O, allocation or polling.
    fn next_maintenance_us() -> Option<u64> {
        None
    }
    /// Called before console reporting, possibly during partial boot. Must be
    /// bounded, allocation-free and tolerate an unavailable diagnostic sink.
    fn fault(_fault: Fault) {}
    /// Extra 4 KiB table pages for precise MMIO/DMA edges. Zero costs no arena
    /// on aligned platforms; the core refuses insufficient capacity before MMU.
    const FINE_TABLE_PAGES: usize = 0;
    /// Only a dedicated OS volume may be initialized. Never an entire phone's
    /// raw flash. A physical BSP must explicitly establish this ownership.
    const OWNS_SYSTEM_VOLUME: bool = false;
    fn registration_identity() -> Option<gen_system::account::DeviceIdentity> {
        None
    }
    fn status() -> status::DeviceStatus {
        status::DeviceStatus::default()
    }
    /// Nonblocking cached observation from a separately qualified clock owner.
    /// DeviceStatus.utc_seconds alone is deliberately insufficient evidence.
    fn qualified_utc() -> Option<status::QualifiedUtc> {
        None
    }
    fn record_cpu_frame(_sample: status::FrameTiming) {}
    const NAME: &'static str;
    const MEMORY: MemoryMap;
    /// Privileged, nonexecutable heap reservation, disjoint from DMA and the image.
    const HEAP: Option<Region> = None;
    /// # Safety
    /// Called once by the sole UI owner after the BSP's private RAM is mapped.
    /// Returned memory is disjoint from the image, heap, DMA and all EL0 pages.
    unsafe fn compositor_memory() -> Option<&'static mut [u32]> {
        None
    }
    /// # Safety
    /// Exclusive UI allocator arena, disjoint from every other owner.
    unsafe fn presentation_memory() -> Option<Region> {
        None
    }

    type Console: ConsoleDevice;
    type Display: DisplayDevice;
    type Input: InputDevice;
    type Interrupts: InterruptController;
    type Block: services::BlockDevice;
    type Entropy: services::EntropySource;
    type Network: services::NetworkDevice;
    /// # Safety
    /// Initialize once after mapping this BSP's exclusive device/DMA reservations.
    unsafe fn init_block() -> Result<Self::Block, services::DeviceError>;
    /// # Safety
    /// Initialize once after mapping this BSP's exclusive device/DMA reservations.
    unsafe fn init_entropy() -> Result<Self::Entropy, services::DeviceError>;
    /// # Safety
    /// The caller owns the sole network instance until its reset on drop.
    unsafe fn init_network() -> Result<Self::Network, services::DeviceError>;
    fn network_route() -> Option<services::NetworkRoute> {
        None
    }
    /// Network IRQ acknowledgement is separate from presentation/input wakes.
    fn network_interrupt(irq: u32) -> bool {
        <Self::Network as services::NetworkDevice>::interrupt(irq)
    }
    fn network_interrupt_count() -> Option<u64> {
        <Self::Network as services::NetworkDevice>::interrupt_count()
    }
    /// IRQ acknowledgement belongs to drivers selected by the BSP, never to CPU code.
    fn interrupt(irq: u32) -> bool {
        Self::Input::interrupt(irq) || Self::Display::interrupt(irq)
    }
}
