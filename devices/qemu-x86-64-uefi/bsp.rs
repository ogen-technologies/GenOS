//! q35 / OVMF / one CPU / 512 MiB, explicit disposable VirtIO system volume.
//! No address, driver or ownership here is inferred from a Linux inventory.
use crate::arch::cpu::mmio::*;
use core::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use gen_hal::{ConsoleDevice, DisplayDevice, MemoryMap, Platform, Region, Surface};
#[path = "boot_layout.rs"]
mod boot_layout;
const BOOT_LAYOUT: gen_boot::uefi::Layout = boot_layout::for_display(
    gen_hal::display::ACTIVE.width as u32,
    gen_hal::display::ACTIVE.height as u32,
);
const KERNEL_REGION: Region = Region::new(0x02000000, 64 * 1024 * 1024);
const HEAP_REGION: Region = Region::new(0x06000000, 112 * 1024 * 1024);
const DMA_REGION: Region = Region::new(0x0d000000, 64 * 1024 * 1024);
const GOP_REGION: Region = Region::new(
    0x0d000000,
    if gen_hal::display::ACTIVE.framebuffer_bytes() > 8 * 1024 * 1024 {
        20 * 1024 * 1024
    } else {
        8 * 1024 * 1024
    },
);
const VIRTIO_REGION: Region = Region::new(GOP_REGION.start + GOP_REGION.size, 16 * 1024 * 1024);
const USB_REGION: Region = Region::new(VIRTIO_REGION.start + VIRTIO_REGION.size, 16 * 1024 * 1024);
const ETHERNET_REGION: Region = Region::new(USB_REGION.start + USB_REGION.size, 4 * 1024 * 1024);
#[cfg(feature = "pc-nvme-selftest")]
const NVME_REGION: Region = Region::new(ETHERNET_REGION.start + ETHERNET_REGION.size, 5 * 4096);
const COMPOSITOR_REGION: Region =
    Region::new(0x11000000, gen_hal::display::ACTIVE.compositor_budget());
const PRESENTATION_REGION: Region = Region::new(
    COMPOSITOR_REGION.start + COMPOSITOR_REGION.size,
    8 * 1024 * 1024,
);
#[cfg(any(not(feature = "pc-external-selftest"), not(feature = "pc-rdseed")))]
const VIRTIO_IRQ: u8 = 64;
fn memory_plan_valid() -> bool {
    let private = [
        KERNEL_REGION,
        HEAP_REGION,
        DMA_REGION,
        COMPOSITOR_REGION,
        PRESENTATION_REGION,
    ];
    let children = [
        GOP_REGION,
        VIRTIO_REGION,
        USB_REGION,
        ETHERNET_REGION,
        #[cfg(feature = "pc-nvme-selftest")]
        NVME_REGION,
    ];
    for regions in [&private[..], &children[..]] {
        for (i, r) in regions.iter().enumerate() {
            let Some(end) = r.end() else {
                return false;
            };
            if !r.start.is_multiple_of(4096) || !r.size.is_multiple_of(4096) || r.size == 0 {
                return false;
            }
            if regions[..i]
                .iter()
                .any(|p| p.start < end && r.start < p.end().unwrap_or(usize::MAX))
            {
                return false;
            }
        }
    }
    private.iter().all(|r| {
        r.start as u64 >= BOOT_LAYOUT.owned_start
            && r.end()
                .is_some_and(|end| end as u64 <= BOOT_LAYOUT.owned_end)
    }) && children.iter().all(|r| DMA_REGION.contains(*r))
        && KERNEL_REGION.contains(Region::new(
            BOOT_LAYOUT.handoff as usize,
            core::mem::size_of::<gen_boot::uefi::Handoff>(),
        ))
}
pub struct Board;
static BOOT: AtomicUsize = AtomicUsize::new(0);
static ARENA: AtomicBool = AtomicBool::new(false);
impl Board {
    #[cfg(feature = "pc-nvme-selftest")]
    pub fn nvme_selftest() -> Result<(), &'static str> {
        use crate::drivers::pc::{nvme, pci};
        use core::fmt::Write;
        let function = pci::find(|f| {
            (f.bus, f.slot, f.function, f.vendor, f.device, f.class)
                == (0, 11, 0, 0x1b36, 0x0010, 0x010802)
        })?;
        // This detached media is a read-only FAT image generated from the guest ESP.
        // Never discover or claim a user's storage by class or first matching disk.
        let check = |reader: &mut nvme::Reader<'_>| {
            let count = reader.sectors();
            if count < 2 {
                return Err("fixture namespace too small");
            }
            // Cross ring wraps. Independent contents detect a stale PRP buffer.
            for _ in 0..5 {
                if reader.read_sector(0)?.get(510..512) != Some(&[0x55, 0xaa]) {
                    return Err("NVMe fixture boot sector");
                }
                if reader.read_sector(count - 1)?.iter().any(|&v| v != 0) {
                    return Err("NVMe fixture final sector");
                }
            }
            if reader.read_sector(count).is_ok() {
                return Err("NVMe bounds");
            }
            Ok(())
        };
        // SAFETY: prepare_boot validates the private DMA layout; this test is
        // invoked once on CPU0 before normal input, storage or interrupts start.
        unsafe {
            nvme::inspect(function, NVME_REGION, 1, check)?;
        }
        let _ = writeln!(
            crate::console::Console,
            "PC_NVME: identify / first and last LBA / queue wrap / DMA retired / PASS"
        );
        Ok(())
    }

    #[cfg(feature = "native-inference")]
    pub fn inference() -> Result<gen_boot::uefi::inference::Reservations, &'static str> {
        let extension = unsafe {
            &*(boot_layout::INFERENCE_EXTENSION as *const gen_boot::uefi::inference::Extension)
        };
        extension
            .validate(Self::boot(), boot_layout::inference())
            .map_err(|_| "inference reservation ownership")?;
        Ok(extension.reservations)
    }
    pub fn boot() -> &'static gen_boot::uefi::Handoff {
        let p = BOOT.load(Ordering::Acquire);
        assert_eq!(p, BOOT_LAYOUT.handoff as usize);
        unsafe { &*(p as *const gen_boot::uefi::Handoff) }
    }
}
pub struct Serial;
impl ConsoleDevice for Serial {
    unsafe fn init() {
        unsafe {
            out8(0x3f9, 0);
            out8(0x3fb, 0x80);
            out8(0x3f8, 1);
            out8(0x3f9, 0);
            out8(0x3fb, 3);
            out8(0x3fa, 0xc7);
            out8(0x3fc, 0x0b);
        }
    }
    fn put(byte: u8) {
        for _ in 0..100000 {
            if unsafe { in8(0x3fd) } & 32 != 0 {
                unsafe { out8(0x3f8, byte) }
                return;
            }
            core::hint::spin_loop();
        }
    }
    fn get() -> Option<u8> {
        (unsafe { in8(0x3fd) } & 1 != 0).then(|| unsafe { in8(0x3f8) })
    }
}
pub struct Gop {
    framebuffer: gen_boot::uefi::Framebuffer,
}
impl Gop {
    fn transfer(&mut self, area: Option<gen_hal::PixelRect>, cover: bool) {
        let f = self.framebuffer;
        let (x, y, w, h) = area.map_or((0, 0, f.width as usize, f.height as usize), |r| {
            (r.x, r.y, r.width, r.height)
        });
        if x.checked_add(w)
            .is_none_or(|right| right > f.width as usize)
            || y.checked_add(h)
                .is_none_or(|bottom| bottom > f.height as usize)
        {
            return;
        }
        for row in y..y + h {
            let source = (GOP_REGION.start + 4 * (row * f.width as usize + x)) as *const u32;
            let target = (f.start as usize + 4 * (row * f.stride as usize + x)) as *mut u32;
            if f.format == 1 {
                // Init validated the framebuffer and shadow extents. The
                // bounded row has distinct, aligned storage on each side.
                unsafe {
                    if cover || area.is_some() {
                        // The compositor already compared regional damage in ordinary RAM.
                        // A second pass over device memory stalls the virtual CPU.
                        crate::arch::cpu::framebuffer::copy_scanline(source, target, w);
                    } else {
                        // q35 VGA exposes readable, exclusively owned linear
                        // VRAM. Equality is exact; a security cover always
                        // writes the complete surface and keeps its barrier.
                        crate::arch::cpu::framebuffer::update_scanline(source, target, w);
                    }
                }
                continue;
            }
            for col in 0..w {
                unsafe {
                    let pixel = source.add(col).read();
                    target.add(col).write_volatile(
                        (pixel & 0x00ff00) | ((pixel & 255) << 16) | ((pixel >> 16) & 255),
                    );
                }
            }
        }
        barrier();
    }
}
impl DisplayDevice for Gop {
    const CPU_MOTION_HZ: u32 = 120;
    const CPU_BACKEND_NAME: &'static str = "gop";
    unsafe fn init() -> Result<Self, &'static str> {
        let f = Board::boot().framebuffer;
        f.validate().map_err(|_| "GOP geometry")?;
        if u64::from(f.width) * u64::from(f.height) * 4 > GOP_REGION.size as u64 {
            return Err("GOP shadow capacity");
        };
        unsafe {
            core::ptr::write_bytes(
                GOP_REGION.start as *mut u8,
                0,
                (f.width * f.height * 4) as usize,
            )
        }
        Ok(Self { framebuffer: f })
    }
    fn surface(&mut self) -> Surface<'_> {
        let f = self.framebuffer;
        let pixels = unsafe {
            core::slice::from_raw_parts_mut(
                GOP_REGION.start as *mut u32,
                (f.width * f.height) as usize,
            )
        };
        Surface::new(
            pixels,
            f.width as usize,
            f.height as usize,
            f.width as usize,
        )
        .expect("GOP shadow validated")
    }
    fn present(&mut self) {
        self.transfer(None, false)
    }
    fn present_region(&mut self, area: gen_hal::PixelRect) {
        self.transfer(Some(area), false)
    }
    fn present_regions(&mut self, areas: &[gen_hal::PixelRect]) {
        for &area in areas {
            self.transfer(Some(area), false);
        }
    }
    fn present_cover(&mut self, _display_off: bool) {
        self.transfer(None, true)
    }
    fn capture_address(&self) -> Option<usize> {
        Some(GOP_REGION.start)
    }
}
impl Platform for Board {
    const NAME: &'static str = "qemu-x86_64-uefi-q35";
    const MEMORY: MemoryMap = MemoryMap {
        ram: Region::new(0, 512 * 1024 * 1024),
        kernel: KERNEL_REGION,
        dma: DMA_REGION,
        auxiliary_dma: &[],
        devices: &[Region::new(0xfee00000, 4096), Region::new(0xfec00000, 4096)],
    };
    const HEAP: Option<Region> = Some(HEAP_REGION);
    const OWNS_SYSTEM_VOLUME: bool = true;
    type Console = Serial;
    type Display = Gop;
    #[cfg(not(feature = "pc-external-selftest"))]
    type Input = crate::drivers::pc::services::Inputs<{ VIRTIO_REGION.start }, VIRTIO_IRQ>;
    #[cfg(feature = "pc-external-selftest")]
    type Input = UsbInputs;
    type Interrupts = crate::arch::cpu::interrupts::Controller;
    #[cfg(not(feature = "pc-external-selftest"))]
    type Block = crate::drivers::pc::services::Block<{ VIRTIO_REGION.start }, VIRTIO_IRQ>;
    #[cfg(feature = "pc-external-selftest")]
    type Block = crate::drivers::pc::usb::Block;
    #[cfg(not(feature = "pc-rdseed"))]
    type Entropy = crate::drivers::pc::services::Entropy<{ VIRTIO_REGION.start }, VIRTIO_IRQ>;
    #[cfg(feature = "pc-rdseed")]
    type Entropy = crate::drivers::pc::entropy::RdSeed;
    #[cfg(not(feature = "pc-e1000e"))]
    type Network = crate::drivers::pc::services::Net<{ VIRTIO_REGION.start }, VIRTIO_IRQ>;
    #[cfg(feature = "pc-e1000e")]
    type Network = crate::drivers::pc::e1000e::Net<{ ETHERNET_REGION.start }, 81>;
    unsafe fn prepare_boot(pointer: usize) -> Result<(), &'static str> {
        // This executable BSP owns only the virtual q35 contract. It must not
        // accidentally program q35 reset/PCI resources on a physical machine.
        let flags = unsafe { core::arch::x86_64::__cpuid(1) };
        if flags.ecx & (1 << 31) == 0 {
            return Err("q35 reference requires a virtual CPU");
        }
        let vendor = unsafe { core::arch::x86_64::__cpuid(0x4000_0000) };
        let mut name = [0u8; 12];
        name[..4].copy_from_slice(&vendor.ebx.to_le_bytes());
        name[4..8].copy_from_slice(&vendor.ecx.to_le_bytes());
        name[8..].copy_from_slice(&vendor.edx.to_le_bytes());
        if name != *b"TCGTCGTCGTCG" && name != *b"KVMKVMKVM\0\0\0" {
            return Err("unqualified virtual CPU vendor");
        }
        if !memory_plan_valid() {
            return Err("private PC memory arenas overlap");
        }
        if pointer != BOOT_LAYOUT.handoff as usize {
            return Err("foreign UEFI handoff");
        };
        let h = unsafe { &*(pointer as *const gen_boot::uefi::Handoff) };
        h.validate_for(BOOT_LAYOUT)
            .map_err(|_| "UEFI ownership rejected")?;
        let topology = unsafe { crate::arch::cpu::memory::boot_topology(h) }
            .map_err(|_| "invalid ACPI topology before kernel mappings")?;
        if topology.cpus == 0
            || topology.local_apic_address != 0xfee0_0000
            || topology.gsi_zero_io_apic != Some(0xfec0_0000)
        {
            return Err("firmware interrupt controllers differ from the q35 BSP");
        }
        unsafe {
            crate::arch::cpu::memory::install_handoff(h);
        }
        BOOT.store(pointer, Ordering::Release);
        Ok(())
    }
    unsafe fn init_block() -> Result<Self::Block, gen_hal::services::DeviceError> {
        #[cfg(feature = "pc-external-selftest")]
        return Self::Block::init(USB_VOLUME);
        #[cfg(not(feature = "pc-external-selftest"))]
        Self::Block::init()
    }
    unsafe fn init_entropy() -> Result<Self::Entropy, gen_hal::services::DeviceError> {
        Self::Entropy::init()
    }
    unsafe fn init_network() -> Result<Self::Network, gen_hal::services::DeviceError> {
        #[cfg(feature = "pc-e1000e")]
        return Self::Network::init((0, 9, 0));
        #[cfg(not(feature = "pc-e1000e"))]
        Self::Network::init()
    }
    fn network_route() -> Option<gen_hal::services::NetworkRoute> {
        Some(gen_hal::services::NetworkRoute {
            address: [10, 0, 2, 15],
            prefix: 24,
            gateway: [10, 0, 2, 2],
        })
    }
    fn windowed_workspace() -> bool {
        true
    }
    fn application_input_capabilities() -> u8 {
        #[cfg(feature = "pc-external-selftest")]
        return crate::drivers::pc::usb::input_capabilities();
        #[cfg(not(feature = "pc-external-selftest"))]
        crate::drivers::pc::services::input_capabilities()
    }
    fn energy_required_reservations() -> gen_hal::dispatch::RequiredReservations {
        gen_hal::dispatch::RequiredReservations::NONE
    }
    unsafe fn compositor_memory() -> Option<&'static mut [u32]> {
        if ARENA.swap(true, Ordering::AcqRel) {
            return None;
        }
        Some(unsafe {
            core::slice::from_raw_parts_mut(
                COMPOSITOR_REGION.start as *mut u32,
                COMPOSITOR_REGION.size / 4,
            )
        })
    }
    unsafe fn presentation_memory() -> Option<Region> {
        Some(PRESENTATION_REGION)
    }
    fn power_capabilities() -> gen_system::power::Capabilities {
        gen_system::power::Capabilities::BOTH
    }
    fn power(
        action: gen_system::power::Action,
    ) -> Result<core::convert::Infallible, gen_system::power::Failure> {
        unsafe {
            match action {
                gen_system::power::Action::Restart => {
                    out8(0xcf9, 6);
                }
                gen_system::power::Action::Shutdown => {
                    core::arch::asm!("out dx, ax",in("dx")0x604u16,in("ax")0x2000u16,options(nostack,preserves_flags));
                }
            }
        }
        Err(gen_system::power::Failure::Firmware)
    }
    fn status() -> gen_hal::status::DeviceStatus {
        let utc = Self::boot().utc_seconds;
        gen_hal::status::DeviceStatus {
            utc_seconds: (utc != 0).then(|| utc.saturating_add(crate::timer::seconds())),
            ..Default::default()
        }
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
impl gen_hal::audio::Platform for Board {
    type Audio = gen_hal::audio::Unavailable;
    fn init_audio() -> Result<Self::Audio, gen_hal::audio::Failure> {
        Err(gen_hal::audio::Failure::Unavailable)
    }
}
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

#[cfg(feature = "pc-external-selftest")]
pub const USB_VOLUME: crate::drivers::pc::usb::VolumePolicy =
    crate::drivers::pc::usb::VolumePolicy {
        root_port: 1,
        route: 0,
        vendor: 0x46f4,
        product: 1,
        sectors: 131072,
        identity: [0x55; 16],
    };
#[cfg(feature = "pc-external-selftest")]
pub const USB_HOST: crate::drivers::pc::usb::HostPolicy = crate::drivers::pc::usb::HostPolicy {
    bus: 0,
    slot: 10,
    function: 0,
    vendor: 0x1b36,
    device: 0x000d,
    dma: USB_REGION,
    vector: 80,
};
#[cfg(feature = "pc-external-selftest")]
pub struct UsbInputs(crate::drivers::pc::usb::Inputs);
#[cfg(feature = "pc-external-selftest")]
impl gen_hal::InputDevice for UsbInputs {
    unsafe fn init() -> Result<Self, &'static str> {
        let f = Board::boot().framebuffer;
        let _inputs = crate::drivers::pc::usb::Inputs::new(USB_HOST, f.width, f.height)?;
        if let Err(reason) = crate::drivers::pc::usb::fixture::run(USB_VOLUME) {
            use core::fmt::Write;
            let _ = writeln!(crate::console::Console, "USB SELFTEST FAILED: {reason}");
        }
        // The fixture deliberately disconnects/retire its sole controller.
        // Do not publish a successful UI/runtime after that destructive test.
        crate::halt()
    }
    fn enable_interrupts<C: gen_hal::InterruptController>(&mut self) -> Result<(), &'static str> {
        self.0.enable_interrupts::<C>()
    }
    fn interrupt(irq: u32) -> bool {
        crate::drivers::pc::usb::interrupt(irq)
    }
    fn poll(&mut self) -> Option<gen_hal::InputEvent> {
        self.0.poll()
    }
    fn poll_sample(&mut self) -> Option<gen_hal::InputSample> {
        self.0.poll_sample()
    }
}
