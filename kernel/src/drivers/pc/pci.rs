//! PCI configuration mechanism #1 on the explicitly selected q35 reference.
//! Bus mastering remains disabled until a matching driver's DMA is admitted.
use crate::arch::cpu::{memory, mmio::*};
use gen_hal::Region;
#[derive(Clone, Copy)]
pub struct Function {
    pub bus: u8,
    pub slot: u8,
    pub function: u8,
    pub vendor: u16,
    pub device: u16,
    pub class: u32,
}
impl Function {
    fn address(self, offset: u8) -> u32 {
        0x80000000
            | u32::from(self.bus) << 16
            | u32::from(self.slot) << 11
            | u32::from(self.function) << 8
            | u32::from(offset & !3)
    }
    pub fn read(self, offset: u8) -> u32 {
        let _guard = crate::scheduler::InterruptGuard::new();
        unsafe {
            out32(0xcf8, self.address(offset));
            in32(0xcfc)
        }
    }
    pub fn write(self, offset: u8, value: u32) {
        let _guard = crate::scheduler::InterruptGuard::new();
        unsafe {
            out32(0xcf8, self.address(offset));
            out32(0xcfc, value);
        }
    }
    /// Update only Command. The adjacent Status half contains write-one-to-clear
    /// bits and must never be copied back by a read/modify/write operation.
    pub fn command(self, set: u16, clear: u16) {
        let command = self.read(4) as u16;
        self.write(4, u32::from((command | set) & !clear));
    }
    /// Route message interrupts to CPU0. The caller owns the device, keeps DMA
    /// stopped during setup, and publishes an IRQ-safe acknowledge route first.
    pub fn enable_message_interrupt(self, vector: u8) -> Result<(), &'static str> {
        if !(32..=254).contains(&vector) {
            return Err("PCI message vector");
        }
        let mut msix = None;
        let mut msi = None;
        self.capabilities(|at, id| {
            match id {
                0x11 if at <= 0xf4 => msix = Some(at),
                5 if at <= 0xf0 => msi = Some(at),
                5 | 0x11 => return Err("truncated PCI message capability"),
                _ => {}
            }
            Ok(())
        })?;
        if let Some(at) = msix {
            let control = self.read(at);
            self.write(at, control | (1 << 30));
            let table = self.read(at + 4);
            let address = self.map((table & 7) as u8, table & !7, 16)?;
            unsafe {
                write32(address + 12, 1);
                write32(address, 0xfee0_0000);
                write32(address + 4, 0);
                write32(address + 8, u32::from(vector));
                barrier();
                write32(address + 12, 0);
            }
            self.write(at, (control | (1 << 31)) & !(1 << 30));
        } else if let Some(at) = msi {
            let control = self.read(at);
            let wide = control & (1 << 23) != 0;
            self.write(at, control & !(1 << 16));
            self.write(at + 4, 0xfee0_0000);
            let data = if wide {
                self.write(at + 8, 0);
                at + 12
            } else {
                at + 8
            };
            // Select one message; do not enable multiple-message extensions.
            self.write(data, (self.read(data) & 0xffff_0000) | u32::from(vector));
            self.write(at, (control & !(7 << 20)) | (1 << 16));
        } else {
            return Err("PCI message interrupts unavailable");
        }
        self.command(1 << 10, 0);
        Ok(())
    }
    pub fn bar(self, index: u8) -> Result<u64, &'static str> {
        if index >= 6 {
            return Err("PCI BAR index");
        };
        let low = self.read(0x10 + index * 4);
        if low & 1 != 0 {
            return Err("I/O BAR not admitted");
        };
        let kind = (low >> 1) & 3;
        if kind != 0 && kind != 2 {
            return Err("reserved PCI BAR");
        };
        let high = if kind == 2 {
            if index == 5 {
                return Err("truncated PCI BAR64");
            };
            self.read(0x14 + index * 4)
        } else {
            0
        };
        let address = u64::from(low & !15) | u64::from(high) << 32;
        if address == 0 {
            return Err("unassigned PCI BAR");
        };
        Ok(address)
    }
    pub fn map(self, index: u8, offset: u32, length: u32) -> Result<usize, &'static str> {
        if length == 0 || length > 65536 {
            return Err("PCI capability mapping budget");
        };
        if self.read(4) & 4 != 0 {
            return Err("PCI BAR probing requires stopped DMA");
        }
        let size = self.bar_size(index)?;
        if u64::from(offset)
            .checked_add(u64::from(length))
            .is_none_or(|end| end > size)
        {
            return Err("PCI resource exceeds BAR aperture");
        }
        let start = self
            .bar(index)?
            .checked_add(u64::from(offset))
            .ok_or("PCI resource overflow")?;
        let end = start
            .checked_add(u64::from(length))
            .ok_or("PCI resource overflow")?;
        let a = (start & !4095) as usize;
        let bytes = (end as usize)
            .checked_add(4095)
            .ok_or("PCI mapping overflow")?
            & !4095;
        unsafe { memory::device(Region::new(a, bytes - a))? };
        Ok(start as usize)
    }
    fn bar_size(self, index: u8) -> Result<u64, &'static str> {
        // Configuration transactions are CPU0-only. Decode is disabled while
        // reading the standard sizing mask and restored before any return.
        let _guard = crate::scheduler::InterruptGuard::new();
        self.bar(index)?;
        let mut cursor = 0;
        while cursor < index {
            let low = self.read(0x10 + cursor * 4);
            let wide = low & 1 == 0 && low & 6 == 4;
            cursor += if wide { 2 } else { 1 };
        }
        if cursor != index {
            return Err("PCI BAR upper half");
        }
        let at = 0x10 + index * 4;
        let low = self.read(at);
        let wide = low & 6 == 4;
        let high = if wide { self.read(at + 4) } else { 0 };
        let command = self.read(4) as u16;
        self.command(0, 3);
        self.write(at, u32::MAX);
        if wide {
            self.write(at + 4, u32::MAX);
        }
        let mask_low = self.read(at) & !15;
        let mask_high = if wide { self.read(at + 4) } else { u32::MAX };
        self.write(at, low);
        if wide {
            self.write(at + 4, high);
        }
        self.write(4, u32::from(command));
        let mask = u64::from(mask_low) | (u64::from(mask_high) << 32);
        let size = (!mask).checked_add(1).ok_or("PCI BAR size overflow")?;
        if size < 16 || !size.is_power_of_two() {
            return Err("PCI BAR size invalid");
        }
        Ok(size)
    }
    pub fn capabilities(
        self,
        mut visit: impl FnMut(u8, u8) -> Result<(), &'static str>,
    ) -> Result<(), &'static str> {
        if self.read(4) & (1 << 20) == 0 {
            return Err("PCI capabilities missing");
        };
        let mut next = (self.read(0x34) & 255) as u8;
        let mut seen = [false; 64];
        for _ in 0..48 {
            if next == 0 {
                return Ok(());
            }
            if next < 0x40 || next & 3 != 0 || seen[(next / 4) as usize] {
                return Err("PCI capability cycle");
            };
            seen[(next / 4) as usize] = true;
            let cap = self.read(next);
            visit(next, cap as u8)?;
            next = (cap >> 8) as u8;
        }
        Err("PCI capability budget")
    }
}
pub fn find(mut matches: impl FnMut(Function) -> bool) -> Result<Function, &'static str> {
    let mut buses = [0u8; 64];
    let mut count = 1;
    let mut cursor = 0;
    while cursor < count {
        let bus = buses[cursor];
        cursor += 1;
        for slot in 0..32 {
            for function in 0..8 {
                let mut f = Function {
                    bus,
                    slot,
                    function,
                    vendor: 0,
                    device: 0,
                    class: 0,
                };
                let id = f.read(0);
                if id as u16 == 0xffff {
                    if function == 0 { break } else { continue }
                }
                f.vendor = id as u16;
                f.device = (id >> 16) as u16;
                f.class = f.read(8) >> 8;
                if function == 0 && f.class >> 8 == 0x0604 {
                    let secondary = (f.read(0x18) >> 8) as u8;
                    if secondary != 0 && !buses[..count].contains(&secondary) {
                        if count == 64 {
                            return Err("PCI bus budget");
                        };
                        buses[count] = secondary;
                        count += 1;
                    }
                }
                if matches(f) {
                    return Ok(f);
                }
                if function == 0 && f.read(0xc) & (1 << 23) == 0 {
                    break;
                }
            }
        }
    }
    Err("PCI device unavailable")
}
