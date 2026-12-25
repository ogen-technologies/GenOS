//! Board composition for the storage-free OGEN scene preview.
mod campaign;
pub(super) use campaign::run as campaign;
use gen_boot::Region;
use gen_graphics::GraphicsError as Error;
use ogen_t40_port::{
    gpu::{
        arena,
        dma::Polled,
        memory::{self, Register, Registers},
        power::Counter,
        scene::{
            Demand, MAX_INSTANCES,
            assets::Upload,
            device::{Device, Hardware, PASSES},
            layout::{Configuration, Layout, Mapping, Use},
            packets::Pass,
            space::Space,
        },
    },
    scanout::{stream::Stream, update::Topology},
};

const fn enabled(value: Option<&str>) -> bool {
    matches!(value, Some(value) if value.len() == 1 && value.as_bytes()[0] == b'1')
}
pub const PREVIEW: bool = enabled(option_env!("OGEN_T40_NATIVE_SCENE"));
pub const SYSTEM: bool = matches!(option_env!("OGEN_T40_NATIVE_SCENE"),
    Some(value) if value.len()==1 && value.as_bytes()[0]==b'2');
pub const TRIAL: bool = matches!(option_env!("OGEN_T40_NATIVE_SCENE"),
    Some(value) if value.len()==1 && value.as_bytes()[0]==b'3');
pub const ENABLED: bool = PREVIEW || SYSTEM || TRIAL;
const _: () = assert!(!cfg!(feature = "lab-pixel-readback") || PREVIEW);
const _: () = assert!(
    !ENABLED
        || (((PREVIEW
            && cfg!(feature = "development-preview")
            && !cfg!(feature = "development-installation")
            && (!super::usb_diag::ENABLED || super::usb_diag::NATIVE_TAIL))
            || (SYSTEM
                && cfg!(feature = "development-installation")
                && !cfg!(feature = "device-enrollment")
                && !super::usb_diag::ENABLED)
            || (TRIAL
                && cfg!(feature = "runtime-lab")
                && cfg!(feature = "development-preview")
                && !cfg!(feature = "development-installation")
                && super::usb_diag::RUNTIME_TRIAL))
            && !super::gpu::ENABLED
            && !super::display_irq::ENABLED
            && !enabled(option_env!("OGEN_T40_STORAGE_INFO"))
            && !enabled(option_env!("OGEN_T40_STORAGE_LAYOUT"))
            && !enabled(option_env!("OGEN_T40_STORAGE_WRITE"))
            && !enabled(option_env!("OGEN_T40_STORAGE_VOLUME")))
);

#[used]
static MODE: &[u8] = if TRIAL {
    b"OGEN_NATIVE_RUNTIME_COMPOSITOR_TRIAL_V1"
} else if SYSTEM {
    b"OGEN_NATIVE_SYSTEM_COMPOSITOR_V1"
} else if PREVIEW {
    b"OGEN_NATIVE_SCENE_PREVIEW_V1"
} else {
    b"OGEN_NATIVE_SCENE_DISABLED_V1"
};

pub const START: usize = 0x48200000;
// SVG system masks: +1,409,024 bytes in the 3x font atlas; one private
// vector atlas: +131,072 bytes; page tables: +4,096 bytes. No new scanout.
// The exact claim is independently checked by port::gpu::scene::verification.
pub const BYTES: usize = 43_708_416;
const OWNED: Region = Region {
    start: START as u64,
    size: BYTES as u64,
};
const OUTPUTS: Region = Region {
    start: ogen_t40_port::scanout::update::BASE as u64,
    size: ogen_t40_port::scanout::update::FRAME_BYTES as u64 * 3,
};
static mut CLAIM: Option<Layout> = None;

/// Called only at cold boot, before the CPU mapping or any GPU access.
pub fn reserve(
    owner: Region,
    inherited: Region,
    occupied: impl IntoIterator<Item = Region>,
) -> Result<(), &'static str> {
    core::hint::black_box(MODE);
    if !ENABLED {
        return Ok(());
    }
    let (font, (logo, _)) = const { gen_ui::gpu_assets::for_extent(super::display::EXTENT) };
    let layout = Layout::claim_public(
        owner,
        OWNED,
        occupied,
        inherited,
        Configuration {
            logical: [gen_ui::WIDTH as u32, gen_ui::HEIGHT as u32],
            atlas: [font.width, font.height],
            logo,
            demand: Demand {
                passes: PASSES,
                draw_batches: MAX_INSTANCES,
                instances: MAX_INSTANCES,
                instance_bytes: MAX_INSTANCES * 128,
                vertex_bytes: MAX_INSTANCES * 576,
            },
            tiler_heap_bytes: 4 * 1024 * 1024,
        },
    )
    .map_err(|_| "scene reservation")?;
    if layout.owned() != OWNED {
        return Err("scene NC mapping extent");
    }
    // SAFETY: called by the sole boot CPU before timers and allocation.
    unsafe { CLAIM = Some(layout) };
    Ok(())
}

struct TableRam(Region);
impl arena::Memory for TableRam {
    fn base(&self) -> u64 {
        self.0.start
    }
    fn words(&self) -> usize {
        self.0.size as usize / 8
    }
    fn read(&mut self, index: usize) -> Result<u64, arena::Error> {
        if index >= self.words() {
            return Err(arena::Error::Bounds);
        }
        // SAFETY: claimed NC table RAM. Used exclusively before AS activation.
        Ok(unsafe { (self.0.start as *const u64).add(index).read_volatile() })
    }
    fn write(&mut self, index: usize, value: u64) -> Result<(), arena::Error> {
        if index >= self.words() {
            return Err(arena::Error::Bounds);
        }
        // SAFETY: same validated table extent, only this owner can write.
        unsafe { (self.0.start as *mut u64).add(index).write_volatile(value) };
        Ok(())
    }
    fn publish(&mut self) {
        crate::arch::aarch64::mmio::barrier();
    }
}

pub(super) struct GpuBus;
impl Registers for GpuBus {
    fn read(&mut self, reg: Register) -> Result<u32, memory::Error> {
        if !ENABLED || reg.offset() >= 0x3000 {
            return Err(memory::Error::Transport);
        }
        // Register is constructed only by the typed port owner.
        Ok(unsafe { crate::arch::aarch64::mmio::read32(reg.address()) })
    }
    fn write(&mut self, reg: Register, value: u32) -> Result<(), memory::Error> {
        if !ENABLED || reg.offset() >= 0x3000 {
            return Err(memory::Error::Transport);
        }
        // Both the cold and warm owners have already checked the value.
        unsafe { crate::arch::aarch64::mmio::write32(reg.address(), value) };
        crate::arch::aarch64::mmio::barrier();
        Ok(())
    }
}
struct Clock;
impl Counter for Clock {
    fn now(&mut self) -> u64 {
        super::feed();
        super::super::ticks()
    }
}

pub(super) struct BoardHardware {
    gpu: Space<GpuBus>,
    jobs: Polled,
    display: super::display_update::Bus,
    frame_irq: super::display_irq::Active,
    power: super::gpu_identity::ScenePower,
}
type Native = Device<BoardHardware>;
pub(super) type Compositor = gen_graphics::device::Compositor<Native>;

/// Public numeric startup evidence, shared by the resident and trial path.
#[derive(Clone, Copy, Debug)]
#[repr(u8)]
pub(super) enum OpenError {
    Scope = 1,
    Claim,
    Observation,
    Path,
    Topology,
    Stream,
    Tables,
    CodeMapping,
    Code,
    Snapshot,
    Power,
    AddressSpace,
    Irq,
    Budget,
    Start,
    Compositor,
    Backlight,
    BacklightOff,
}

pub(super) fn open() -> Result<Compositor, OpenError> {
    if !ENABLED || !super::boot_mode::protected_boot_armed() {
        return Err(OpenError::Scope);
    }
    let layout = {
        let _guard = crate::scheduler::InterruptGuard::new();
        // SAFETY: one display owner, a previously validated cold claim.
        unsafe { core::ptr::replace(&raw mut CLAIM, None) }
    }
    .ok_or(OpenError::Claim)?;
    let observed = super::scanout_observation::capture().ok_or(OpenError::Observation)?;
    let path = super::display_path::capture().ok_or(OpenError::Path)?;
    let topology = Topology::validate(&observed, &path).map_err(|_| OpenError::Topology)?;
    let stream =
        Stream::new_live(topology, super::super::HZ / 10, 1).map_err(|_| OpenError::Stream)?;
    let tables = layout
        .stage_tables(&mut TableRam(layout.tables()))
        .map_err(|_| OpenError::Tables)?;
    let code = layout
        .mapping(Use::Code)
        .ok_or(OpenError::CodeMapping)?
        .physical;
    // SAFETY: cold CPU-only staging in the checked RX GPU code reservation.
    let code =
        unsafe { core::slice::from_raw_parts_mut(code.start as *mut u8, code.size as usize) };
    layout.programs().stage(code).map_err(|_| OpenError::Code)?;
    crate::arch::aarch64::mmio::barrier();
    let snapshot = super::gpu::scene_snapshot().ok_or(OpenError::Snapshot)?;
    let power = super::gpu_identity::ScenePower::open(snapshot).map_err(|_| OpenError::Power)?;
    let mut gpu = Space::new(GpuBus, tables);
    gpu.open(&mut Clock, super::super::HZ)
        .map_err(|_| OpenError::AddressSpace)?;
    let hw = BoardHardware {
        gpu,
        jobs: Polled,
        display: super::display_update::Bus::default(),
        frame_irq: super::display_irq::Active::open().map_err(|_| OpenError::Irq)?,
        power,
    };
    let mut device = Device::new(layout, hw, stream).map_err(|_| OpenError::Budget)?;
    device.start().map_err(|_| OpenError::Start)?;
    gen_graphics::device::Compositor::new(device, 1).map_err(|_| OpenError::Compositor)
}

impl Hardware for BoardHardware {
    type Gpu = Space<GpuBus>;
    type JobIrq = Polled;
    type Display = super::display_update::Bus;

    fn now(&self) -> u64 {
        super::super::ticks()
    }
    fn gpu(&mut self, pass: Pass) -> (&mut Self::Gpu, &mut Self::JobIrq) {
        self.gpu.select(pass);
        (&mut self.gpu, &mut self.jobs)
    }
    fn display(&mut self) -> &mut Self::Display {
        &mut self.display
    }
    fn frame_event(&mut self) -> Result<Option<(u32, u64)>, Error> {
        self.frame_irq.event().map_err(|_| Error::DeviceLost)
    }
    fn frame_window(&mut self, armed: bool) -> Result<(), Error> {
        self.frame_irq.window(armed).map_err(|_| Error::DeviceLost)
    }
    fn staging(
        &mut self,
        commands: Mapping,
        inputs: Mapping,
    ) -> Result<(&mut [u64], &mut [u32]), Error> {
        let (commands, inputs) = (commands.physical, inputs.physical);
        if !OWNED.contains(commands)
            || !OWNED.contains(inputs)
            || commands.start + commands.size > inputs.start
            || !commands.start.is_multiple_of(4096)
            || !inputs.start.is_multiple_of(4096)
        {
            return Err(Error::Invalid);
        }
        // SAFETY: the checked, disjoint NC ranges are exclusively borrowed
        // during preparation. The owner retires GPU readers before reuse and
        // drops these slices before the publication barrier and START.
        Ok(unsafe {
            (
                core::slice::from_raw_parts_mut(
                    commands.start as *mut u64,
                    commands.size as usize / 8,
                ),
                core::slice::from_raw_parts_mut(inputs.start as *mut u32, inputs.size as usize / 4),
            )
        })
    }
    fn upload(&mut self, map: Mapping, upload: &Upload<'_>) -> Result<(), Error> {
        let region = map.physical;
        if map.purpose.contains_scene_data() || !OWNED.contains(region) {
            return Err(Error::Invalid);
        }
        // SAFETY: the layout authorizes this cold asset mapping. Uploads
        // complete before any job can read a system texture.
        let out = unsafe {
            core::slice::from_raw_parts_mut(region.start as *mut u8, region.size as usize)
        };
        upload.stage(out)?;
        Ok(())
    }
    fn erase(&mut self, region: Region) -> Result<(), Error> {
        if !(OWNED.contains(region) || OUTPUTS.contains(region)) {
            return Err(Error::Invalid);
        }
        // SAFETY: the device retires every GPU writer/cache and the display
        // reader before handing these exact chunks to the BSP.
        unsafe { core::ptr::write_bytes(region.start as *mut u8, 0, region.size as usize) };
        Ok(())
    }
    fn erasure_allowed(&self) -> bool {
        !super::system_charge::in_flight()
    }
    #[cfg(feature = "lab-pixel-readback")]
    fn sample_public(
        &mut self,
        mapping: Mapping,
        offsets: &[usize],
        pixels: &mut [u32],
    ) -> Result<(), Error> {
        if !PREVIEW
            || SYSTEM
            || TRIAL
            || !match mapping.purpose {
                Use::Output(0..=2) => OUTPUTS.contains(mapping.physical),
                Use::Commands | Use::Inputs | Use::Varyings => OWNED.contains(mapping.physical),
                _ => false,
            }
            || offsets.is_empty()
            || offsets.len() > 512
            || pixels.len() != offsets.len()
            || offsets.iter().any(|n| {
                !n.is_multiple_of(4)
                    || n.checked_add(4)
                        .is_none_or(|end| end > mapping.physical.size as usize)
            })
        {
            return Err(Error::Invalid);
        }
        crate::arch::aarch64::mmio::barrier();
        for (&offset, pixel) in offsets.iter().zip(pixels) {
            // SAFETY: storage-free preview only. The device has retired all
            // writers/caches and retained this exact accepted public scene. The
            // bounded aligned NC reads do not race a new frame or an erasure.
            *pixel = unsafe {
                ((mapping.physical.start as usize + offset) as *const u32).read_volatile()
            };
        }
        Ok(())
    }
    fn publish(&mut self) {
        crate::arch::aarch64::mmio::barrier();
    }
    fn retire_gpu(&mut self) -> Result<bool, Error> {
        self.gpu.retire(self.now()).map_err(|_| Error::DeviceLost)
    }
    fn retire_display_irq(&mut self) -> Result<bool, Error> {
        self.frame_irq.retire().map_err(|_| Error::DeviceLost)
    }
    fn retire_power(&mut self) -> Result<bool, Error> {
        if !self.gpu.retired() {
            return Err(Error::DeviceLost);
        }
        self.power.poll_close().map_err(|_| Error::DeviceLost)
    }
    fn finish_service(&mut self) -> Result<(), Error> {
        if !self.gpu.retired() || !self.power.restored() {
            return Err(Error::DeviceLost);
        }
        Ok(())
    }
    fn diagnostic(&self) -> (u32, u32) {
        let (offset, value) = self.gpu.observation();
        (0x13000000 + u32::from(offset), value)
    }
}
