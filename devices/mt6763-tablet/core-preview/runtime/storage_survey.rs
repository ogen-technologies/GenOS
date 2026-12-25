//! MSDC0 snapshot, opt-in bounded reads and a separate file-sector write lease.
//! No DMA, clock/reset changes or production volume is exposed.
#[cfg(not(feature = "development-installation"))]
use core::sync::atomic::{AtomicBool, Ordering};
use gen_boot::{Region, fdt::Fdt, reg64};
use ogen_t40_port::msdc;
#[cfg(not(feature = "development-installation"))]
use ogen_t40_port::msdc::Snapshot;
use ogen_t40_port::msdc::pio;
const BASE: usize = 0x11230000;
#[cfg(not(feature = "development-installation"))]
static DONE: AtomicBool = AtomicBool::new(false);
pub fn validate(tree: &Fdt<'_>) -> Result<(), &'static str> {
    let path = "/msdc@11230000";
    if reg64(tree.required(path, "reg").map_err(|_| "eMMC resource")?).ok()
        != Region::new(BASE as u64, 0x10000).ok()
        || tree.required(path, "compatible").ok() != Some(b"mediatek,msdc\0")
        || tree.required(path, "bus-width").ok() != Some(&8u32.to_be_bytes()[..])
        || tree.required(path, "non-removable").ok() != Some(&[][..])
        || tree.required(path, "status").ok() != Some(b"okay\0")
        || tree.required(path, "clocks").ok()
            != Some(&[0, 0, 0, 5, 0, 0, 0, 32, 0, 0, 0, 5, 0, 0, 0, 29][..])
    {
        return Err("exact native boot eMMC host contract");
    }
    Ok(())
}
#[derive(Default)]
pub struct Registers {
    user_sector_limit: Option<u32>,
    argument: u32,
    write_window: Option<WriteWindow>,
}
struct WriteWindow {
    first: u32,
    count: u32,
    rca: u32,
    writes: u32,
    words: u16,
}
impl Registers {
    #[cfg(not(feature = "development-installation"))]
    pub(super) fn allow_fixture(
        &mut self,
        fixture: &ogen_device_lab_agent::storage_fixture::Fixture,
    ) -> Result<(), pio::Error> {
        if self.user_sector_limit != Some(fixture.capacity()) {
            return Err(pio::Error::Unsupported);
        }
        self.write_window = Some(WriteWindow {
            first: fixture.first_write() as u32,
            count: 2,
            rca: u32::from(fixture.rca()) << 16,
            writes: 3,
            words: 0,
        });
        Ok(())
    }
    #[cfg(any(
        not(feature = "development-installation"),
        feature = "device-enrollment"
    ))]
    pub(super) fn close_fixture(&mut self) {
        self.write_window = None;
    }
    #[cfg(not(feature = "development-installation"))]
    pub(super) fn allow_volume(
        &mut self,
        p: &ogen_device_lab_agent::storage_volume::VolumePlan,
    ) -> Result<(), pio::Error> {
        if self.user_sector_limit != Some(p.capacity()) || self.write_window.is_some() {
            return Err(pio::Error::Unsupported);
        }
        self.write_window = Some(WriteWindow {
            first: p.first_lba() as u32,
            count: ogen_device_lab_agent::storage_volume::VOLUME_SECTORS,
            rca: u32::from(p.rca()) << 16,
            writes: ogen_device_lab_agent::storage_volume::WRITE_LIMIT,
            words: 0,
        });
        Ok(())
    }
    pub(super) fn allow_user_reads(&mut self, info: &pio::CardInfo) -> Result<(), pio::Error> {
        if info.partition_access != 0 || info.sector_size_code != 0 || info.sectors <= 0x400000 {
            return Err(pio::Error::Unsupported);
        }
        self.user_sector_limit = Some(info.sectors);
        Ok(())
    }
    #[cfg(feature = "development-installation")]
    pub(super) fn allow_owned(
        &mut self,
        descriptor: &ogen_device_volume::Descriptor,
    ) -> Result<(), pio::Error> {
        if self.user_sector_limit.map(u64::from) != Some(descriptor.capacity())
            || self.write_window.is_some()
        {
            return Err(pio::Error::Unsupported);
        }
        let data = descriptor.data();
        self.write_window = Some(WriteWindow {
            first: data.first as u32,
            count: data.sectors as u32,
            rca: 1 << 16,
            writes: u32::MAX,
            words: 0,
        });
        Ok(())
    }
    #[cfg(feature = "device-enrollment")]
    pub(super) fn allow_enrollment(
        &mut self,
        descriptor: &ogen_device_volume::Descriptor,
    ) -> Result<(), pio::Error> {
        if self.user_sector_limit.map(u64::from) != Some(descriptor.capacity())
            || self.write_window.is_some()
        {
            return Err(pio::Error::Unsupported);
        }
        self.write_window = Some(WriteWindow {
            first: descriptor.partition().first as u32,
            count: pio::PROVISION_SECTORS,
            rca: 1 << 16,
            writes: pio::PROVISION_SECTORS,
            words: 0,
        });
        Ok(())
    }
}
impl msdc::Registers for Registers {
    fn read(&mut self, offset: u16) -> Result<u32, msdc::Error> {
        if !msdc::OFFSETS.contains(&offset) && !matches!(offset, 0x1c | 0x40 | 0x50) {
            return Err(msdc::Error::Transport);
        }
        Ok(unsafe { core::ptr::read_volatile((BASE + usize::from(offset)) as *const u32) })
    }
}
impl pio::Registers for Registers {
    fn write(&mut self, offset: u16, value: u32) -> Result<(), pio::Error> {
        let mut allowed = matches!(
            (offset, value),
            (0x34, pio::EXT_CSD_COMMAND) | (0x38, 0) | (0xc, 0x100 | 0x1000)
        ) || (offset == 0x50 && value <= 0xffff)
            || (offset == 0x38 && self.user_sector_limit.is_some_and(|limit| value < limit))
            || (offset == 0x34
                && value == pio::READ_SINGLE_BLOCK
                && self
                    .user_sector_limit
                    .is_some_and(|limit| self.argument < limit));
        if let Some(window) = self.write_window.as_mut() {
            if offset == 0x38 && value == window.rca {
                allowed = true;
            }
            if offset == 0x34
                && value == pio::SEND_STATUS
                && self.argument == window.rca
                && window.words == 0
            {
                allowed = true;
            }
            if offset == 0x34
                && value == pio::WRITE_SINGLE_BLOCK
                && window.writes > 0
                && window.words == 0
                && (window.first..window.first + window.count).contains(&self.argument)
            {
                allowed = true;
                window.writes -= 1;
                window.words = 128;
            }
            if offset == 0x18 && window.words > 0 {
                allowed = true;
                window.words -= 1;
            }
        }
        if !allowed {
            return Err(pio::Error::Transport);
        }
        if offset == 0x38 {
            self.argument = value;
        }
        unsafe {
            core::ptr::write_volatile((BASE + usize::from(offset)) as *mut u32, value);
        }
        crate::arch::aarch64::mmio::barrier();
        Ok(())
    }
}
#[cfg(not(feature = "development-installation"))]
struct Counter;
#[cfg(not(feature = "development-installation"))]
impl pio::Counter for Counter {
    fn now(&mut self) -> u64 {
        super::super::ticks()
    }
}
#[cfg(not(feature = "development-installation"))]
fn card_info() {
    super::trace::record(0x130, 0, 255);
    super::trace::record(0x134, 1, 512);
    let mut reader = pio::Reader::default();
    let mut registers = Registers::default();
    let result =
        reader.read_info_observed(&mut registers, &mut Counter, super::super::HZ, |bytes| {
            // Factory card configuration only: no sector data, RNG material,
            // credentials or application data can reach this callback.
            for (index, block) in bytes.chunks_exact(16).enumerate() {
                super::trace::record(
                    0x150 + index as u32,
                    u64::from_le_bytes(block[..8].try_into().unwrap()),
                    u64::from_le_bytes(block[8..].try_into().unwrap()),
                );
            }
            let info = pio::CardInfo::inspect(bytes);
            let fields = u64::from(info.revision)
                | (u64::from(info.bus_width) << 8)
                | (u64::from(info.timing) << 16)
                | (u64::from(info.partition_access) << 24)
                | (u64::from(info.sector_size_code) << 32);
            super::trace::record(0x133, u64::from(info.sectors), fields);
        });
    let state = reader.progress();
    super::trace::record(
        0x130,
        u64::from(state.phase),
        result.as_ref().err().map_or(0, |e| *e as u64),
    );
    super::trace::record(
        0x131,
        u64::from(state.response),
        u64::from(state.interrupts),
    );
    super::trace::record(
        0x132,
        u64::from(state.transferred),
        u64::from(state.fifo_status) | (u64::from(state.configuration_restored) << 32),
    );
    super::feed();
    if option_env!("OGEN_T40_STORAGE_LAYOUT") == Some("1") {
        match result.and_then(|info| {
            registers.allow_user_reads(&info)?;
            Ok(info)
        }) {
            Ok(info) => {
                let header = super::storage_layout::run(
                    &mut reader,
                    &mut registers,
                    &mut Counter,
                    info.sectors,
                );
                if option_env!("OGEN_T40_STORAGE_WRITE") == Some("1") {
                    if let Some(header) = header {
                        super::storage_write::run(
                            &mut reader,
                            &mut registers,
                            &mut Counter,
                            header,
                            info.sectors,
                        );
                    } else {
                        super::trace::record(0x170, 0, 0x301);
                    }
                } else if option_env!("OGEN_T40_STORAGE_VOLUME") == Some("1") {
                    if let Some(header) = header {
                        super::storage_volume::run(reader, registers, header, info.sectors);
                    } else {
                        super::trace::record(0x180, 0, 0x301);
                    }
                }
            }
            Err(error) => super::trace::record(0x140, 0, error as u64),
        }
    }
}
#[cfg(not(feature = "development-installation"))]
pub fn capture() {
    if DONE.swap(true, Ordering::AcqRel) {
        return;
    }
    super::feed();
    // The original gate descriptors bind IDs29/32 to CG1 bits2/6. Do not
    // access an unclocked slave or enable a possible inherited DMA engine.
    let gates = unsafe { core::ptr::read_volatile(0x10001094 as *const u32) };
    super::trace::record(0x123, u64::from(gates), 0);
    if gates == u32::MAX || gates & (1 << 2) != 0 {
        super::trace::record(0x124, 1, 0);
        return;
    }
    super::trace::record(0x124, 0, 0);
    match Snapshot::capture(&mut Registers::default()) {
        Ok(snapshot) => {
            let words = snapshot.words();
            for index in 0..3 {
                let value = |n: usize| words.get(n).copied().map_or(0, u64::from);
                super::trace::record(
                    0x120 + index as u32,
                    value(index * 4) | (value(index * 4 + 1) << 32),
                    value(index * 4 + 2) | (value(index * 4 + 3) << 32),
                );
            }
            if option_env!("OGEN_T40_STORAGE_INFO") == Some("1") {
                card_info();
            }
        }
        Err(_) => super::trace::record(0x12f, 1, 0),
    }
}
