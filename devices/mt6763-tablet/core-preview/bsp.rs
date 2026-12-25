//! Experimental native composition. The production catalogue remains research.
//! Preview and explicit installation variants share only proven board drivers.
use core::{
    arch::asm,
    sync::atomic::{AtomicU64, Ordering},
};
use gen_boot::fdt::Fdt;
use gen_hal::{
    Fault, MemoryMap, Platform, Region,
    services::{DeviceError, Unavailable},
};
use ogen_t40_port::{boot::Resources, handoff, memory::Inventory, watchdog};

#[cfg(not(feature = "development-preview"))]
compile_error!("The T40 core preview requires its explicit development build contract");
#[path = "../firmware_rng.rs"]
mod firmware_rng;
mod runtime;
include!(concat!(env!("OUT_DIR"), "/development_session.rs"));

pub struct Board;
// A physical claim alone does not make RAM accessible to the CPU. Keep the
// extra walk tables in the same NC/XN mapping policy as the qualified DMA
// arena; a future composition change must fail the native build if omitted.
const _: () = {
    if runtime::gpu_scanout::ENABLED {
        use ogen_t40_port::gpu::scanout_image as s;
        let map = <Board as Platform>::MEMORY;
        let mut found = false;
        let mut i = 0;
        while i < map.auxiliary_dma.len() {
            let r = map.auxiliary_dma[i];
            let bytes = if runtime::display_stream::ENABLED {
                ogen_t40_port::gpu::stream_image::BYTES
            } else {
                s::BYTES
            };
            found |= r.start == s::BASE as usize && r.size == bytes;
            i += 1;
        }
        assert!(found, "GPU scanout tables require the CPU NC/XN mapping");
        assert!(s::PIXEL_BASE as usize >= map.dma.start);
        assert!(s::PIXEL_BASE as usize + s::PIXEL_BYTES <= map.dma.start + map.dma.size);
    }
};
static START: AtomicU64 = AtomicU64::new(0);
pub const PREVIEW_SECONDS: u64 = if runtime::usb_diag::SHORT { 20 } else { 45 };
pub const HZ: u64 = 13_000_000;
const DEVICES: [Region; 11] = [
    Region::new(0xc000000, 0x40000),
    Region::new(0xc100000, 0x20000),
    Region::new(0x10007000, 0x1000),
    Region::new(0x11002000, 0x1000),
    Region::new(0x11007000, 0x1000),
    Region::new(0x10001000, 0x1000),
    Region::new(0x10005000, 0x1000),
    Region::new(0x14008000, 0x1000),
    Region::new(0x1100e000, 0x1000),
    Region::new(0x1000d000, 0x1000),
    Region::new(0x11230000, 0x10000),
];
const CHARGER_DEVICES: [Region; 12] = {
    let mut regions = [Region::new(0, 0); 12];
    let mut i = 0;
    while i < DEVICES.len() {
        regions[i] = DEVICES[i];
        i += 1;
    }
    regions[11] = Region::new(0x11014000, 4096);
    regions
};
const GPU_CHECKPOINT_DEVICES: [Region; 14] = {
    let mut regions = [Region::new(0, 0); 14];
    let mut i = 0;
    while i < DEVICES.len() {
        regions[i] = DEVICES[i];
        i += 1;
    }
    regions[11] = Region::new(0x10000000, 0x1000);
    regions[12] = Region::new(0x10006000, 0x1000);
    regions[13] = Region::new(0x1000c000, 0x1000);
    regions
};
const GPU_IDENTITY_DEVICES: [Region; 17] = {
    let mut regions = [Region::new(0, 0); 17];
    let mut i = 0;
    while i < GPU_CHECKPOINT_DEVICES.len() {
        regions[i] = GPU_CHECKPOINT_DEVICES[i];
        i += 1;
    }
    regions[14] = Region::new(0x1020e000, 4096);
    regions[15] = Region::new(0x13000000, 4096);
    // Property/control page only. Job/MMU pages are never mapped by these probes.
    regions[16] = Region::new(0x13040000, 4096);
    regions
};
const GPU_IRQ_DEVICES: [Region; 18] = {
    let mut regions = [Region::new(0, 0); 18];
    let mut i = 0;
    while i < GPU_IDENTITY_DEVICES.len() {
        regions[i] = GPU_IDENTITY_DEVICES[i];
        i += 1;
    }
    regions[17] = Region::new(0x0c530000, 4096);
    regions
};
const GPU_MEMORY_DEVICES: [Region; 20] = {
    let mut regions = [Region::new(0, 0); 20];
    let mut i = 0;
    while i < GPU_IRQ_DEVICES.len() {
        regions[i] = GPU_IRQ_DEVICES[i];
        i += 1;
    }
    // Job page is read only through the typed transport: idle-state checks.
    // The MMU writer can address AS0 only, with the fixed private empty root.
    regions[18] = Region::new(0x13041000, 4096);
    regions[19] = Region::new(0x13042000, 4096);
    regions
};
const DISPLAY_PATH_DEVICES: [Region; 24] = {
    let mut regions = [Region::new(0, 0); 24];
    let mut i = 0;
    while i < GPU_MEMORY_DEVICES.len() {
        regions[i] = GPU_MEMORY_DEVICES[i];
        i += 1;
    }
    // Only the isolated display survey/update diagnostics map these blocks;
    // the ordinary OS still has no permission to reconfigure this path.
    regions[20] = Region::new(0x14017000, 4096);
    regions[21] = Region::new(0x1400b000, 4096);
    regions[22] = Region::new(0x14014000, 4096);
    regions[23] = Region::new(0x14016000, 4096);
    regions
};
const SYSTEM_DEVICES: [Region; 25] = {
    let mut regions = [Region::new(0, 0); 25];
    let mut i = 0;
    while i < DISPLAY_PATH_DEVICES.len() {
        regions[i] = DISPLAY_PATH_DEVICES[i];
        i += 1;
    }
    regions[24] = Region::new(0x11014000, 4096);
    regions
};
pub fn ticks() -> u64 {
    let value;
    unsafe {
        asm!("mrs {}, cntpct_el0",out(reg)value,options(nomem,nostack));
    }
    value
}
// Only the explicit USB diagnostic gains these two exact pages. No USB MMIO
// appears in the installed OS or another BSP. EP0 uses no DMA reservation.
const USB_SOURCE_DEVICES: &[Region] = if runtime::system_charge::ENABLED {
    &SYSTEM_DEVICES
} else if runtime::usb_diag::CHARGER {
    &CHARGER_DEVICES
} else if runtime::display_path::ENABLED || runtime::native_scene::ENABLED {
    &DISPLAY_PATH_DEVICES
} else if runtime::gpu_memory::ENABLED {
    &GPU_MEMORY_DEVICES
} else if runtime::gpu_irq::ENABLED {
    &GPU_IRQ_DEVICES
} else if runtime::gpu_identity::ENABLED {
    &GPU_IDENTITY_DEVICES
} else {
    &GPU_CHECKPOINT_DEVICES
};
const USB_DEVICES: [Region; USB_SOURCE_DEVICES.len() + 2] = {
    let source = USB_SOURCE_DEVICES;
    let mut result = [Region::new(0, 0); USB_SOURCE_DEVICES.len() + 2];
    let mut i = 0;
    while i < source.len() {
        result[i] = source[i];
        i += 1;
    }
    result[i] = Region::new(ogen_t40_port::usb_diag::MAC, 4096);
    result[i + 1] = Region::new(ogen_t40_port::usb_diag::PHY, 4096);
    result
};

// The native diagnostic EP0 transport is not a user USB, Wi-Fi or Bluetooth
// driver. Production capabilities stay unavailable until their BSP is qualified.
impl gen_telephony::Platform for Board {
    type Modem = gen_telephony::Unavailable;
    fn init_modem() -> Result<Self::Modem, gen_telephony::Error> {
        Err(gen_telephony::Error::Unavailable)
    }
}

impl gen_telephony::esim::service::DevicePlatform for Board {
    type Euicc = gen_telephony::esim::service::Unavailable;
    fn init_euicc() -> Result<Self::Euicc, gen_telephony::Error> {
        Err(gen_telephony::Error::Unavailable)
    }
}

impl gen_hal::audio::Platform for Board {
    type Audio = gen_hal::audio::Unavailable;
    fn init_audio() -> Result<Self::Audio, gen_hal::audio::Failure> {
        Err(gen_hal::audio::Failure::Unavailable)
    }
}

impl gen_hal::ConnectivityPlatform for Board {
    type Wifi = gen_hal::services::Unavailable;
    type Bluetooth = gen_hal::services::Unavailable;
    type Usb = gen_hal::services::Unavailable;
    fn init_wifi() -> Result<Self::Wifi, gen_hal::connectivity::Failure> {
        Err(gen_hal::connectivity::Failure::Unavailable)
    }
    fn init_bluetooth() -> Result<Self::Bluetooth, gen_hal::connectivity::Failure> {
        Err(gen_hal::connectivity::Failure::Unavailable)
    }
    fn init_usb() -> Result<Self::Usb, gen_hal::connectivity::Failure> {
        Err(gen_hal::connectivity::Failure::Unavailable)
    }
}

impl Platform for Board {
    fn application_input_capabilities() -> u8 {
        gen_app_contract::INPUT_TOUCH
    }
    fn energy_required_reservations() -> gen_hal::dispatch::RequiredReservations {
        // PMIC/display maintenance keeps its separate absolute main-loop deadlines.
        // No optional resident radio/audio service is currently admitted by this BSP.
        gen_hal::dispatch::RequiredReservations::NONE
    }
    fn boot_power_mode() -> gen_system::power::charging::BootMode {
        if runtime::boot_mode::charge_only() {
            gen_system::power::charging::BootMode::ChargeOnly
        } else {
            gen_system::power::charging::BootMode::System
        }
    }
    fn charge_only_supported() -> bool {
        runtime::system_charge::ENABLED
    }
    fn enter_charge_only() {
        runtime::boot_mode::enter_charge_only();
        runtime::runtime_trial::enter_charge_only();
    }
    fn charge_only_supply() -> Option<bool> {
        runtime::system_charge::sample(ticks()).map(|s| s.input_status & 0x80 != 0)
    }
    fn charge_only_fault() -> Result<core::convert::Infallible, gen_system::power::Failure> {
        runtime::boot_mode::prepare_fault_return();
        runtime::reset_to_fastboot()
    }
    fn qualification_charge_only() -> bool {
        runtime::runtime_trial::enabled()
    }
    fn qualification_extended() -> bool {
        runtime::runtime_trial::extended()
    }
    fn qualification_fast() -> bool {
        runtime::runtime_trial::closure()
    }
    fn qualification_charge_only_us() -> u64 {
        if runtime::runtime_trial::extended() && !runtime::runtime_trial::closure() {
            60_000_000
        } else {
            8_000_000
        }
    }
    fn finish_charge_only_qualification(display: &mut Self::Display, elapsed_us: u64) {
        runtime::runtime_trial::finish_charge_only(display, elapsed_us);
    }
    fn interrupt(irq: u32) -> bool {
        runtime::gpu_irq::interrupt(irq)
            || runtime::gpu_job_irq::interrupt(irq)
            || runtime::gpu_fault::interrupt(irq)
            || runtime::gpu_shader::interrupt(irq)
            || runtime::display_irq::interrupt(irq)
            || <Self::Input as gen_hal::InputDevice>::interrupt(irq)
            || <Self::Display as gen_hal::DisplayDevice>::interrupt(irq)
    }
    fn status() -> gen_hal::status::DeviceStatus {
        runtime::status::snapshot()
    }
    fn record_cpu_frame(sample: gen_hal::status::FrameTiming) {
        runtime::display::record_timing(sample);
    }
    fn power_capabilities() -> gen_system::power::Capabilities {
        if runtime::runtime_trial::enabled()
            || cfg!(all(
                feature = "development-installation",
                not(feature = "device-enrollment")
            ))
        {
            gen_system::power::Capabilities::BOTH
        } else {
            gen_system::power::Capabilities::NONE
        }
    }
    fn power(
        action: gen_system::power::Action,
    ) -> Result<core::convert::Infallible, gen_system::power::Failure> {
        if Self::power_capabilities().supports(action) {
            runtime::power::transition(action)
        } else {
            Err(gen_system::power::Failure::Unavailable)
        }
    }
    fn quiesce_power(
        _action: gen_system::power::Action,
        _now_us: u64,
    ) -> gen_hal::power::Preparation {
        runtime::system_charge::prepare()
    }
    fn prepare_power(
        _action: gen_system::power::Action,
        _now_us: u64,
    ) -> gen_hal::power::Preparation {
        match runtime::system_charge::prepare() {
            gen_hal::power::Preparation::Ready => runtime::boot_guard::prepare(),
            state => state,
        }
    }
    fn cancel_power() {
        runtime::boot_guard::cancel();
        runtime::system_charge::cancel();
    }
    fn next_maintenance_us() -> Option<u64> {
        [
            runtime::system_charge::next_deadline_us(),
            runtime::boot_guard::next_deadline_us(),
        ]
        .into_iter()
        .flatten()
        .min()
    }
    fn maintenance_pending() -> bool {
        runtime::system_charge::in_flight()
    }
    fn maintenance_failed() -> bool {
        runtime::system_charge::failed()
    }
    fn runtime_qualification() -> bool {
        runtime::runtime_trial::enabled()
    }
    fn qualification_event(event: u8, elapsed_us: u64) {
        runtime::runtime_trial::event(event, elapsed_us);
    }
    fn qualification_storage_retired(durable: bool) {
        runtime::runtime_trial::service_closed(durable);
    }
    fn qualification_power_phase(phase: gen_hal::power::Phase, now_us: u64) {
        if runtime::runtime_trial::enabled() {
            runtime::trace::record(0x4f6, phase as u64, now_us);
        }
    }
    fn qualification_service_sealed() {
        runtime::runtime_trial::service_sealed();
    }
    fn qualification_context(power_stage: u8, pending_frames: u8, presentation_pending: bool) {
        if runtime::runtime_trial::enabled() {
            runtime::trace::record(
                0x4f5,
                u64::from(power_stage),
                u64::from(pending_frames) | u64::from(presentation_pending) << 8,
            );
        }
    }
    fn qualification_failed(code: u8, elapsed_us: u64) {
        runtime::runtime_trial::failed(code, elapsed_us);
    }
    fn finish_qualification(display: &mut Self::Display, retired: bool) {
        if runtime::runtime_trial::enabled() {
            runtime::runtime_trial::finish(display, retired);
        }
    }
    const NAME: &'static str = "T40 / native OGEN core / development preview";
    const FINE_TABLE_PAGES: usize = (if runtime::native_scene::ENABLED {
        13
    } else if runtime::gpu_memory::ENABLED {
        12
    } else if runtime::gpu_irq::ENABLED {
        11
    } else if runtime::gpu_identity::ENABLED {
        10
    } else {
        8
    }) + if runtime::usb_diag::CAPABLE { 2 } else { 0 };
    const OWNS_SYSTEM_VOLUME: bool = cfg!(feature = "development-installation");
    const HEAP: Option<Region> = Some(Region::new(0x42200000, 48 * 1024 * 1024));
    const MEMORY: MemoryMap = MemoryMap {
        ram: Region::new(0x40000000, 0xc0000000),
        kernel: Region::new(0x40200000, 0x2000000),
        dma: Region::new(0x7f140000, 0xdb0000),
        auxiliary_dma: if runtime::native_scene::ENABLED {
            &[
                Region::new(0x5449f000, 0x40000),
                Region::new(runtime::native_scene::START, runtime::native_scene::BYTES),
            ]
        } else if runtime::gpu_scanout::ENABLED {
            &[
                Region::new(0x5449f000, 0x40000),
                Region::new(
                    ogen_t40_port::gpu::arena::BASE as usize,
                    ogen_t40_port::gpu::arena::BYTES,
                ),
                Region::new(
                    ogen_t40_port::gpu::dma_image::BASE as usize,
                    ogen_t40_port::gpu::dma_image::BYTES,
                ),
                Region::new(
                    ogen_t40_port::gpu::scanout_image::BASE as usize,
                    if runtime::display_stream::ENABLED {
                        ogen_t40_port::gpu::stream_image::BYTES
                    } else {
                        ogen_t40_port::gpu::scanout_image::BYTES
                    },
                ),
            ]
        } else if runtime::gpu_shader::ENABLED {
            &[
                Region::new(0x5449f000, 0x40000),
                Region::new(
                    ogen_t40_port::gpu::arena::BASE as usize,
                    ogen_t40_port::gpu::arena::BYTES,
                ),
                Region::new(
                    ogen_t40_port::gpu::dma_image::BASE as usize,
                    ogen_t40_port::gpu::dma_image::BYTES,
                ),
                Region::new(
                    ogen_t40_port::gpu::shader_code::BASE as usize,
                    runtime::gpu_shader::BYTES,
                ),
            ]
        } else if runtime::gpu_dma::ENABLED {
            &[
                Region::new(0x5449f000, 0x40000),
                Region::new(
                    ogen_t40_port::gpu::arena::BASE as usize,
                    ogen_t40_port::gpu::arena::BYTES,
                ),
                Region::new(
                    ogen_t40_port::gpu::dma_image::BASE as usize,
                    ogen_t40_port::gpu::dma_image::BYTES,
                ),
            ]
        } else if runtime::gpu_memory::ENABLED {
            &[
                Region::new(0x5449f000, 0x40000),
                Region::new(
                    ogen_t40_port::gpu::arena::BASE as usize,
                    ogen_t40_port::gpu::arena::BYTES,
                ),
            ]
        } else {
            &[Region::new(0x5449f000, 0x40000)]
        },
        devices: if runtime::usb_diag::CAPABLE {
            &USB_DEVICES
        } else if runtime::system_charge::ENABLED {
            &SYSTEM_DEVICES
        } else if runtime::native_scene::ENABLED {
            &DISPLAY_PATH_DEVICES
        } else if runtime::gpu_memory::ENABLED {
            &GPU_MEMORY_DEVICES
        } else if runtime::gpu_irq::ENABLED {
            &GPU_IRQ_DEVICES
        } else if runtime::gpu_identity::ENABLED {
            &GPU_IDENTITY_DEVICES
        } else if runtime::gpu::ENABLED {
            &GPU_CHECKPOINT_DEVICES
        } else {
            &DEVICES
        },
    };
    type Console = runtime::Console;
    type Display = runtime::display::Display;
    type Input = runtime::input::Input;
    type Interrupts = runtime::gic::Gic;
    #[cfg(not(feature = "development-installation"))]
    type Block = Unavailable;
    #[cfg(feature = "development-installation")]
    type Block = runtime::owned_volume::Device;
    type Entropy = runtime::entropy::Source;
    type Network = Unavailable;

    unsafe fn prepare_boot(address: usize) -> Result<(), &'static str> {
        if address != 0x54000000 {
            return Err("native firmware DTB address");
        }
        let header = unsafe { core::slice::from_raw_parts(address as *const u8, 40) };
        let length = Fdt::size(header).map_err(|_| "firmware DTB header")?;
        if length > 0x80000 {
            return Err("firmware DTB bounds");
        }
        let bytes = unsafe { core::slice::from_raw_parts(address as *const u8, length) };
        let tree = Fdt::new(bytes).map_err(|_| "firmware DTB")?;
        let resources = Resources::inspect(&tree).map_err(|_| "board resources")?;
        let console = handoff::trace_console(&tree).map_err(|_| "trace ownership")?;
        if console.start != 0x5449f000 || console.size != 0x40000 {
            return Err("trace extent");
        }
        runtime::trace::init(&SESSION);
        runtime::boot_mode::capture(&tree)?;
        runtime::gpu::validate(&tree)?;
        runtime::usb_diag::validate(&tree)?;
        runtime::charger_read::validate(&tree)?;
        runtime::power_read::validate(&tree)?;
        runtime::display_irq::validate(&tree)?;
        runtime::display_path::validate(&tree)?;
        if Self::MEMORY
            .fine_tables_required()
            .map_err(|_| "BSP mapping shape")?
            > Self::FINE_TABLE_PAGES
        {
            return Err("BSP fine mapping capacity");
        }
        runtime::trace::record(0x8a, address as u64, length as u64);
        let hz: u64;
        let control: u64;
        unsafe {
            asm!("mrs {}, cntfrq_el0",out(reg)hz,options(nomem,nostack));
            asm!("mrs {}, sctlr_el1",out(reg)control,options(nomem,nostack));
        }
        runtime::trace::record(0x8b, hz, control);
        if hz != HZ
            || control & 5 != 0
            || resources.ram.start != Self::MEMORY.ram.start as u64
            || resources.ram.size != Self::MEMORY.ram.size as u64
        {
            return Err("native CPU/memory handoff");
        }
        let framebuffer = handoff::framebuffer(&tree).map_err(|_| "scanout handoff")?;
        if tree
            .required("/disp_pwm0@1100e000", "compatible")
            .map_err(|_| "backlight identity")?
            != b"mediatek,disp_pwm0\0"
            || gen_boot::reg64(
                tree.required("/disp_pwm0@1100e000", "reg")
                    .map_err(|_| "backlight registers")?,
            )
            .map_err(|_| "backlight extent")?
                != gen_boot::Region::new(0x1100e000, 0x1000).map_err(|_| "backlight bounds")?
            || tree
                .required("/odm/led@6", "compatible")
                .map_err(|_| "backlight binding")?
                != b"mediatek,lcd-backlight\0"
            || tree
                .required("/odm/led@6", "led_mode")
                .map_err(|_| "backlight mode")?
                != 5u32.to_be_bytes()
        {
            return Err("exact inherited backlight");
        }
        if tree
            .required("/disp_ovl0@14008000", "compatible")
            .map_err(|_| "overlay identity")?
            != b"mediatek,disp_ovl0\0"
            || gen_boot::reg64(
                tree.required("/disp_ovl0@14008000", "reg")
                    .map_err(|_| "overlay registers")?,
            )
            .map_err(|_| "overlay extent")?
                != gen_boot::Region::new(0x14008000, 0x1000).map_err(|_| "overlay bounds")?
        {
            return Err("exact inherited overlay");
        }
        if framebuffer.address != Self::MEMORY.dma.start
            || framebuffer.reserved_bytes != Self::MEMORY.dma.size
            || framebuffer.width != 800
            || framebuffer.height != 1280
            || framebuffer.stride != 800
            || framebuffer.buffers != 3
        {
            return Err("exact inherited scanout");
        }
        let inventory = Inventory::inspect(bytes).map_err(|_| "reservation inventory")?;
        // Only LK's dedicated kernel reservation is considered for core/heap.
        // No unresolved alloc-ranges request becomes a general free-RAM pool.
        let owner = gen_boot::Region::new(0x40080000, 0xc800000).unwrap();
        let occupied = || {
            [
                Self::MEMORY.kernel,
                Self::HEAP.unwrap(),
                Self::MEMORY.dma,
                Region::new(0x5449f000, 0x40000),
                Region::new(gen_abi::IMAGE_BASE, 0x200000),
                Region::new(address, length),
            ]
            .into_iter()
            .map(|r| gen_boot::Region::new(r.start as u64, r.size as u64).unwrap())
            .chain(inventory.reservations().filter_map(|r| r.region))
        };
        runtime::native_scene::reserve(
            owner,
            gen_boot::Region::new(
                framebuffer.address as u64,
                framebuffer.reserved_bytes as u64,
            )
            .map_err(|_| "scene inherited scanout")?,
            occupied(),
        )?;
        runtime::gpu_memory::reserve(owner, occupied())?;
        runtime::gpu_dma::reserve(
            owner,
            occupied().chain(core::iter::once(
                gen_boot::Region::new(
                    ogen_t40_port::gpu::arena::BASE,
                    ogen_t40_port::gpu::arena::BYTES as u64,
                )
                .unwrap(),
            )),
        )?;
        runtime::gpu_shader::reserve(
            owner,
            occupied().chain([
                gen_boot::Region::new(
                    ogen_t40_port::gpu::arena::BASE,
                    ogen_t40_port::gpu::arena::BYTES as u64,
                )
                .unwrap(),
                gen_boot::Region::new(
                    ogen_t40_port::gpu::dma_image::BASE,
                    ogen_t40_port::gpu::dma_image::BYTES as u64,
                )
                .unwrap(),
            ]),
        )?;
        runtime::gpu_scanout::reserve(
            owner,
            occupied().chain([
                gen_boot::Region::new(
                    ogen_t40_port::gpu::arena::BASE,
                    ogen_t40_port::gpu::arena::BYTES as u64,
                )
                .unwrap(),
                gen_boot::Region::new(
                    ogen_t40_port::gpu::dma_image::BASE,
                    ogen_t40_port::gpu::dma_image::BYTES as u64,
                )
                .unwrap(),
                gen_boot::Region::new(
                    ogen_t40_port::gpu::shader_code::BASE,
                    ogen_t40_port::gpu::shader_code::BYTES as u64,
                )
                .unwrap(),
            ]),
            gen_boot::Region::new(
                framebuffer.address as u64,
                framebuffer.reserved_bytes as u64,
            )
            .map_err(|_| "scanout reservation")?,
        )?;
        // Sequential successor of the 16 KiB public scanout claim. Its cold
        // preparation occurs only after that probe fully retires the GPU AS.
        runtime::display_stream::reserve(
            owner,
            occupied().chain([
                gen_boot::Region::new(0x48000000, 0x4000).unwrap(),
                gen_boot::Region::new(0x48010000, 0x8000).unwrap(),
                gen_boot::Region::new(
                    ogen_t40_port::gpu::shader_code::BASE,
                    ogen_t40_port::gpu::shader_code::BYTES as u64,
                )
                .unwrap(),
            ]),
            gen_boot::Region::new(
                framebuffer.address as u64,
                framebuffer.reserved_bytes as u64,
            )
            .map_err(|_| "stream reservation")?,
        )?;
        for claim in [Self::MEMORY.kernel, Self::HEAP.unwrap()] {
            let area = gen_boot::Region::new(claim.start as u64, claim.size as u64)
                .map_err(|_| "claim bounds")?;
            if !owner.contains(area)
                || inventory.reservations().any(|entry| {
                    entry.region.is_some_and(|r| {
                        r.start < area.start + area.size && area.start < r.start + r.size
                    })
                })
            {
                return Err("core claim conflicts with firmware");
            }
        }
        inventory
            .check_retained_mapping(
                gen_boot::Region::new(
                    framebuffer.address as u64,
                    framebuffer.reserved_bytes as u64,
                )
                .unwrap(),
            )
            .map_err(|_| "scanout mapping crosses firmware")?;
        runtime::trace::record(
            0x8c,
            framebuffer.address as u64,
            framebuffer.reserved_bytes as u64,
        );
        ogen_t40_port::entropy::validate(&tree).map_err(|_| "firmware RNG resources")?;
        if ogen_t40_port::interrupts::timer_frequency(&tree) != Ok(HZ) {
            return Err("physical timer contract");
        }
        watchdog::resource(&tree).map_err(|_| "watchdog resources")?;
        runtime::input_survey::validate(&tree)?;
        runtime::dependencies::validate(&tree)?;
        runtime::storage_survey::validate(&tree)?;
        START.store(ticks(), Ordering::Relaxed);
        runtime::trace::record(
            0x90,
            Self::MEMORY.kernel.start as u64,
            Self::HEAP.unwrap().end().unwrap() as u64,
        );
        runtime::start_watchdog()?;
        Ok(())
    }
    fn progress() {
        runtime::progress(ticks().wrapping_sub(START.load(Ordering::Relaxed)));
        // Touch acquisition uses a synchronous, bounded I2C frame read. A
        // repeated ~8ms read between WACS steps can exhaust the ADC's 50ms
        // absolute conversion budget even without a single long pause.
        // Keep the sample owner running first; queued input and GPU fences
        // still progress through their existing paths during this short burst.
        if !runtime::boot_mode::charge_only() && !runtime::system_charge::in_flight() {
            runtime::input_survey::poll();
        }
        #[cfg(not(feature = "development-installation"))]
        runtime::storage_survey::capture();
    }
    fn fault(fault: Fault) {
        static ENTERED: core::sync::atomic::AtomicBool = core::sync::atomic::AtomicBool::new(false);
        if ENTERED.swap(true, Ordering::AcqRel) {
            return;
        }
        runtime::usb_diag::fault_report(fault);
        match fault {
            Fault::BootContract => runtime::trace::record(0xe0, 1, 0),
            Fault::MappedBootContract => runtime::trace::record(0xe0, 2, 0),
            Fault::Panic {
                source,
                line,
                column,
            } => runtime::trace::record(0xe3, source, u64::from(line) << 32 | u64::from(column)),
            Fault::Exception {
                syndrome,
                pc,
                address,
            } => {
                runtime::trace::record(0xe1, syndrome, pc);
                runtime::trace::record(0xe2, address, 0);
            }
        }
    }
    unsafe fn mapped_boot() -> Result<(), &'static str> {
        runtime::boot_guard::capture()?;
        #[cfg(feature = "release-qualification")]
        {
            crate::supervision::capture()?;
            if crate::supervision::boot_fault() {
                crate::halt();
            }
            if crate::supervision::active() {
                runtime::trace::record(
                    0x4f0,
                    if crate::supervision::closure() { 3 } else { 1 },
                    runtime::runtime_trial::boot_limit_seconds(),
                );
            }
        }
        if option_env!("OGEN_T40_ARM_FASTBOOT_EARLY") == Some("1") {
            runtime::boot_mode::prepare_return();
        }
        let heap = Self::HEAP.unwrap();
        // Clear inherited bytes before creating any allocator objects. Chunked
        // normal-WB stores keep the inherited watchdog live during sanitation.
        for address in (heap.start..heap.end().unwrap()).step_by(1024 * 1024) {
            unsafe {
                core::ptr::write_bytes(address as *mut u8, 0, 1024 * 1024);
            }
            runtime::feed();
        }
        runtime::trace::record(0x96, heap.start as u64, heap.size as u64);
        runtime::system_charge::capture()?;
        if !runtime::boot_mode::charge_only()
            && (!runtime::usb_diag::ENABLED || runtime::native_scene::ENABLED)
        {
            runtime::gpu::capture()?;
        }
        Ok(())
    }
    unsafe fn init_block() -> Result<Self::Block, DeviceError> {
        #[cfg(not(feature = "development-installation"))]
        {
            Err(DeviceError::Unavailable)
        }
        #[cfg(feature = "development-installation")]
        {
            runtime::owned_volume::open()
        }
    }
    unsafe fn init_network() -> Result<Self::Network, DeviceError> {
        Err(DeviceError::Unavailable)
    }
    unsafe fn init_entropy() -> Result<Self::Entropy, DeviceError> {
        runtime::entropy::Source::init()
    }
}
