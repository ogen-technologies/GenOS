//! QEMU virt-8.2 / Cortex-A53 / one CPU / no secure world. Nothing here
//! describes MT6763 or any Samsung model. The linker script lives alongside it.
use crate::drivers::{pl011::Pl011, ramfb::Ramfb, virtio_input::InputHub};
use gen_hal::display::{ACTIVE, DmaLayout};
use gen_hal::{MemoryMap, Platform, Region};

pub struct Board;
const WIDTH: usize = ACTIVE.width;
const HEIGHT: usize = ACTIVE.height;
const FRAMEBUFFER: usize = 0x4800_0000;
// Keep all device queues/descriptors out of the pixel range and reserve a full
// 64 KiB scratch region. Neither UI caches nor cryptographic heap are DMA memory.
const DMA: DmaLayout = match DmaLayout::new(
    ACTIVE.framebuffer_bytes(),
    0x10000,
    0x200000,
    64 * 1024 * 1024,
) {
    Ok(layout) => layout,
    Err(reason) => panic!("{}", reason),
};
const SCRATCH: usize = FRAMEBUFFER + DMA.scratch_offset;
const _: () = assert!(FRAMEBUFFER + ACTIVE.framebuffer_bytes() <= SCRATCH);
#[cfg(feature = "fine-mapping-selftest")]
const MMIO: &[Region] = &[
    Region::new(0x0800_0000, 0x10000),
    Region::new(0x080a_0000, 0x20000),
    Region::new(0x0900_0000, 0x1000),
    Region::new(0x0901_0000, 0x1000),
    Region::new(0x0902_0000, 0x1000),
    Region::new(0x0a00_0000, 0x4000),
];
#[cfg(not(feature = "fine-mapping-selftest"))]
const MMIO: &[Region] = &[
    Region::new(0x0800_0000, 2 * 1024 * 1024),
    Region::new(0x0900_0000, 2 * 1024 * 1024),
    Region::new(0x0a00_0000, 2 * 1024 * 1024),
];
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
        gen_app_contract::INPUT_TOUCH | gen_app_contract::INPUT_KEYBOARD
    }
    fn energy_required_reservations() -> gen_hal::dispatch::RequiredReservations {
        // Current production BSP has no admitted optional resident radio/audio owner.
        gen_hal::dispatch::RequiredReservations::NONE
    }
    #[cfg(feature = "maintenance-selftest")]
    fn progress() {
        maintenance_selftest::progress();
    }
    #[cfg(feature = "maintenance-selftest")]
    fn maintenance_pending() -> bool {
        maintenance_selftest::pending()
    }
    #[cfg(feature = "maintenance-failure-selftest")]
    fn maintenance_failed() -> bool {
        maintenance_selftest::failed()
    }
    #[cfg(feature = "maintenance-selftest")]
    fn next_maintenance_us() -> Option<u64> {
        maintenance_selftest::deadline()
    }
    #[cfg(feature = "maintenance-selftest")]
    fn record_cpu_frame(_sample: gen_hal::status::FrameTiming) {
        maintenance_selftest::frame();
    }
    fn boot_power_mode() -> gen_system::power::charging::BootMode {
        if cfg!(feature = "charge-boot-selftest") {
            gen_system::power::charging::BootMode::ChargeOnly
        } else {
            gen_system::power::charging::BootMode::System
        }
    }
    fn charge_only_supported() -> bool {
        cfg!(feature = "charge-only-selftest")
    }
    fn charge_only_supply() -> Option<bool> {
        cfg!(feature = "charge-only-selftest").then(|| {
            !cfg!(feature = "charge-unplug-selftest") || crate::arch::aarch64::timer::seconds() < 5
        })
    }
    fn runtime_qualification() -> bool {
        cfg!(feature = "runtime-lab")
    }
    fn qualification_charge_only() -> bool {
        cfg!(all(
            feature = "runtime-lab",
            feature = "charge-only-selftest"
        ))
    }
    fn finish_charge_only_qualification(_display: &mut Self::Display, elapsed_us: u64) {
        if Self::qualification_charge_only() {
            use core::fmt::Write;
            assert!((8_000_000..=9_000_000).contains(&elapsed_us));
            let _ = writeln!(
                crate::console::Console,
                "CHARGE_ONLY_QUALIFICATION: complete"
            );
            let _ = Self::power(gen_system::power::Action::Restart);
        }
    }
    fn qualification_event(event: u8, elapsed_us: u64) {
        if cfg!(feature = "runtime-lab") {
            use core::fmt::Write;
            let _ = writeln!(
                crate::console::Console,
                "RUNTIME_EVENT: {event} elapsed_us={elapsed_us}"
            );
        }
    }
    fn qualification_failed(code: u8, elapsed_us: u64) {
        use core::fmt::Write;
        let _ = writeln!(
            crate::console::Console,
            "RUNTIME_FAILURE: {code} elapsed_us={elapsed_us}"
        );
    }
    fn finish_qualification(_display: &mut Self::Display, retired: bool) {
        if cfg!(feature = "runtime-lab") {
            use core::fmt::Write;
            let _ = writeln!(
                crate::console::Console,
                "RUNTIME_QUALIFICATION: retired={retired}"
            );
            if !retired {
                crate::halt();
            }
        }
    }
    fn power_capabilities() -> gen_system::power::Capabilities {
        if cfg!(feature = "runtime-seal-selftest") {
            gen_system::power::Capabilities::NONE
        } else {
            gen_system::power::Capabilities::BOTH
        }
    }
    fn qualification_service_sealed() {
        use core::fmt::Write;
        let _ = writeln!(
            crate::console::Console,
            "RUNTIME_SEALED: private service closed / durability unverified"
        );
    }
    fn power(
        action: gen_system::power::Action,
    ) -> Result<core::convert::Infallible, gen_system::power::Failure> {
        if action == gen_system::power::Action::Shutdown && Self::charge_only_supply() == Some(true)
        {
            return Err(gen_system::power::Failure::ExternalPower);
        }
        // The supported virt profile uses secure=off,virtualization=off: HVC is
        // its established PSCI conduit. No physical BSP inherits this choice.
        let function = match action {
            gen_system::power::Action::Shutdown => 0x84000008u64,
            gen_system::power::Action::Restart => 0x84000009u64,
        };
        let result: u64;
        unsafe {
            core::arch::asm!("dsb sy","hvc #0",inout("x0")function=>result,
            in("x1")0u64,in("x2")0u64,in("x3")0u64,options(nostack));
        }
        let _ = result;
        Err(gen_system::power::Failure::Firmware)
    }
    const FINE_TABLE_PAGES: usize = if cfg!(feature = "fine-mapping-selftest") {
        3
    } else {
        0
    };
    const OWNS_SYSTEM_VOLUME: bool =
        !cfg!(feature = "runtime-lab") || cfg!(feature = "runtime-store-selftest");
    const HEAP: Option<Region> = Some(Region::new(0x4220_0000, 48 * 1024 * 1024));
    fn status() -> gen_hal::status::DeviceStatus {
        gen_hal::status::DeviceStatus {
            // This test-only projection deliberately dirties the real UI once
            // per second, so idle FirstRun cannot make the deadline test vacuous.
            battery_percent: cfg!(feature = "maintenance-selftest")
                .then(|| (crate::arch::aarch64::timer::seconds() % 100) as u8),
            battery_estimated: cfg!(feature = "maintenance-selftest"),
            battery_millivolts: None,
            external_power: None,
            cpu_frame: None,
            // SAFETY: called after the platform's 0x09000000 MMIO window is mapped.
            utc_seconds: unsafe { crate::drivers::pl031::Pl031::<0x0901_0000>::unix_seconds() },
            clock_problem: None,
            clock_diagnostic: None,
        }
    }
    const NAME: &'static str = "qemu-virt-8.2";
    const MEMORY: MemoryMap = MemoryMap {
        ram: Region::new(0x4000_0000, 256 * 1024 * 1024),
        kernel: Region::new(0x4020_0000, 32 * 1024 * 1024),
        dma: Region::new(FRAMEBUFFER, DMA.reserved_bytes),
        auxiliary_dma: &[Region::new(GPU_DMA, 16 * 1024 * 1024)],
        devices: MMIO,
    };
    type Console = Pl011<0x0900_0000, 24_000_000, 115_200>;
    type Display = QemuDisplay;
    // QEMU virt maps transport 0 to SPI 16 (architectural interrupt ID 48).
    type Input =
        InputHub<0x0a00_0000, { SCRATCH + 0x2000 }, { WIDTH as u32 }, { HEIGHT as u32 }, 48>;
    #[cfg(feature = "gic-v3")]
    type Interrupts = crate::drivers::gic::GicV3<0x0800_0000, 0x080a_0000>;
    #[cfg(not(feature = "gic-v3"))]
    type Interrupts = crate::drivers::gic::GicV2<0x0800_0000, 0x0801_0000>;
    type Block = Block;
    type Entropy = Entropy;
    type Network = Network;
    unsafe fn init_block() -> Result<Self::Block, gen_hal::services::DeviceError> {
        if cfg!(all(
            feature = "runtime-lab",
            not(feature = "runtime-store-selftest")
        )) {
            return Err(gen_hal::services::DeviceError::Unavailable);
        }
        unsafe { Block::init() }
    }
    unsafe fn init_entropy() -> Result<Self::Entropy, gen_hal::services::DeviceError> {
        unsafe { Entropy::init() }
    }
    unsafe fn init_network() -> Result<Self::Network, gen_hal::services::DeviceError> {
        if cfg!(feature = "runtime-lab") {
            return Err(gen_hal::services::DeviceError::Unavailable);
        }
        let mut network = unsafe { Network::init() }?;
        <Network as gen_hal::services::NetworkDevice>::enable_interrupts::<Self::Interrupts>(
            &mut network,
        )?;
        Ok(network)
    }
    fn network_route() -> Option<gen_hal::services::NetworkRoute> {
        Some(gen_hal::services::NetworkRoute {
            address: [10, 0, 2, 15],
            prefix: 24,
            gateway: [10, 0, 2, 2],
        })
    }
}

pub type Block = crate::drivers::virtio_services::Block<0x0a00_0000, { SCRATCH + 0x4000 }>;
pub type Entropy = crate::drivers::virtio_services::Entropy<0x0a00_0000, { SCRATCH + 0x5000 }>;
pub type Network = crate::drivers::virtio_net::Net<0x0a00_0000, { SCRATCH + 0x6000 }, 48>;
#[cfg(any(feature = "update-selftest", feature = "update-health-selftest"))]
#[path = "update_selftest.rs"]
pub mod update_selftest;
const _: () = assert!(SCRATCH + 0x10000 <= FRAMEBUFFER + DMA.reserved_bytes);

/// Private graphics queues; never overlap crypto heap or other devices.
pub const GPU_DMA: usize = 0x4c00_0000;
pub const GPU_TRANSPORT: crate::drivers::virtio_gpu::Configuration =
    crate::drivers::virtio_gpu::Configuration {
        mmio: 0x0a00_0000,
        slots: 32,
        stride: 0x200,
        irq_base: 48,
        dma: GPU_DMA,
    };

type SoftwareDisplay =
    Ramfb<0x0902_0000, FRAMEBUFFER, SCRATCH, { SCRATCH + 0x1000 }, WIDTH, HEIGHT>;
#[cfg(not(feature = "maintenance-selftest"))]
type GpuDevice = crate::drivers::gpu_renderer::VirglDevice;
#[cfg(feature = "maintenance-selftest")]
type GpuDevice = maintenance_selftest::Observed<crate::drivers::gpu_renderer::VirglDevice>;
pub struct QemuDisplay {
    software: Option<SoftwareDisplay>,
    cpu: Option<crate::drivers::virtio_gpu_cpu::CpuPresenter>,
    recovery_failed: bool,
    gpu: Option<gen_graphics::device::Compositor<GpuDevice>>,
}
impl gen_hal::DisplayDevice for QemuDisplay {
    fn service(&mut self) {
        if let Some(cpu) = &mut self.cpu
            && cpu.poll().is_err()
        {
            self.recovery_failed = true;
        }
    }
    fn cpu_available(&self) -> bool {
        !self.recovery_failed && self.cpu.as_ref().is_none_or(|cpu| cpu.ready())
    }
    fn display_failed(&self) -> bool {
        self.recovery_failed
    }
    fn recover_graphics(&mut self) -> gen_graphics::supervisor::Recovery {
        use gen_graphics::supervisor::Recovery;
        if self.recovery_failed {
            return Recovery::Unavailable;
        }
        if self.cpu.is_none() {
            // Called only after the common supervisor verified stopped DMA.
            self.gpu = None;
            let result = unsafe {
                crate::drivers::virtio_gpu_cpu::CpuPresenter::init(
                    GPU_TRANSPORT,
                    FRAMEBUFFER,
                    WIDTH,
                    HEIGHT,
                )
            }
            .and_then(|mut cpu| {
                cpu.enable_interrupts::<<Board as gen_hal::Platform>::Interrupts>()?;
                Ok(cpu)
            });
            match result {
                Ok(cpu) => self.cpu = Some(cpu),
                Err(_) => {
                    self.recovery_failed = true;
                    return Recovery::Unavailable;
                }
            }
        }
        if self.cpu.as_ref().is_some_and(|cpu| cpu.ready()) {
            Recovery::Ready
        } else {
            Recovery::Pending
        }
    }
    fn interrupt(irq: u32) -> bool {
        crate::drivers::virtio_gpu::interrupt(irq)
    }
    fn capture_address(&self) -> Option<usize> {
        Some(FRAMEBUFFER)
    }
    unsafe fn init() -> Result<Self, &'static str> {
        if unsafe { crate::drivers::virtio_gpu::Transport::present(GPU_TRANSPORT) } {
            let gpu = unsafe {
                crate::drivers::gpu_renderer::VirglDevice::init(
                    GPU_TRANSPORT,
                    (WIDTH, HEIGHT),
                    (ACTIVE.logical_width, ACTIVE.logical_height),
                )
            }
            .map_err(|error| {
                use core::fmt::Write;
                let _ = writeln!(crate::console::Console, "GPU_INIT: {error:?}");
                "VirtIO-GPU initialization failed"
            })?;
            #[cfg(feature = "maintenance-selftest")]
            let gpu = maintenance_selftest::Observed::new(gpu);
            Ok(Self {
                software: None,
                cpu: None,
                recovery_failed: false,
                gpu: Some(
                    gen_graphics::device::Compositor::new(gpu, 1).map_err(|_| "GPU generation")?,
                ),
            })
        } else {
            Ok(Self {
                software: Some(unsafe { SoftwareDisplay::init()? }),
                cpu: None,
                recovery_failed: false,
                gpu: None,
            })
        }
    }
    fn surface(&mut self) -> gen_hal::Surface<'_> {
        if let Some(software) = &mut self.software {
            return software.surface();
        }
        // Private CPU capture buffer, not mapped into any application.
        let pixels =
            unsafe { core::slice::from_raw_parts_mut(FRAMEBUFFER as *mut u32, WIDTH * HEIGHT) };
        gen_hal::Surface::new(pixels, WIDTH, HEIGHT, WIDTH).expect("board surface")
    }
    fn present(&mut self) {
        if let Some(cpu) = &mut self.cpu
            && cpu.present(None).is_err()
        {
            self.recovery_failed = true;
        }
        if let Some(software) = &mut self.software {
            software.present();
        }
    }
    fn present_region(&mut self, area: gen_hal::PixelRect) {
        if let Some(cpu) = &mut self.cpu {
            if cpu.present(Some(area)).is_err() {
                self.recovery_failed = true;
            }
        } else {
            self.present();
        }
    }
    fn graphics(&mut self) -> Option<&mut dyn gen_graphics::GraphicsBackend> {
        self.gpu
            .as_mut()
            .map(|g| g as &mut dyn gen_graphics::GraphicsBackend)
    }
    fn enable_interrupts<C: gen_hal::InterruptController>(&mut self) -> Result<(), &'static str> {
        if let Some(gpu) = &mut self.gpu {
            let device = gpu.device_mut();
            #[cfg(feature = "maintenance-selftest")]
            let device = device.inner_mut();
            device
                .enable_interrupts::<C>()
                .map_err(|_| "GPU interrupt setup")?;
        }
        Ok(())
    }
    fn capture(&mut self) -> Result<(), &'static str> {
        if let Some(gpu) = &mut self.gpu {
            let pixels =
                unsafe { core::slice::from_raw_parts_mut(FRAMEBUFFER as *mut u32, WIDTH * HEIGHT) };
            let device = gpu.device_mut();
            #[cfg(feature = "maintenance-selftest")]
            let device = device.inner_mut();
            device.capture(pixels).map_err(|_| "GPU capture failed")?;
        }
        Ok(())
    }
}

#[cfg(feature = "graphics-selftest")]
#[path = "graphics_selftest.rs"]
mod graphics_selftest;
#[cfg(feature = "maintenance-selftest")]
#[path = "maintenance_selftest.rs"]
mod maintenance_selftest;
#[cfg(feature = "graphics-selftest")]
pub use graphics_selftest::graphics_probe;
