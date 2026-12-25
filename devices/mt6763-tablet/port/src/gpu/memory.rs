//! Cold AS0 lifecycle: two empty legacy roots, L2 and bounded revocation.
//! No leaf PTE, job command, GPU executable or physical-address input from apps.
use super::{
    arena::{EmptyRoot, Memory},
    fault_case::Case,
    power::Counter,
    scene::packets::Pass,
};
pub const MEMATTR: u64 = 0x008d884d4f48;
const DEADLINE: u64 = 6_500_000; // 500 ms, independent of UI quality
const POLLS: usize = 100_000;
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub enum Error {
    Precondition = 1,
    Clock,
    Transport,
    Timeout,
    Fault,
    Readback,
    Memory,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub enum Phase {
    Admission,
    L2On,
    Activate,
    Revoke,
    Flush,
    L2Off,
    Guards,
    Complete,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Register(u16);
impl Register {
    pub(super) const fn named(offset: u16) -> Self {
        Self(offset)
    }
    pub const fn offset(self) -> u16 {
        self.0
    }
    pub const fn address(self) -> usize {
        0x13040000 + self.0 as usize
    }
    pub fn permits_write(self, value: u32) -> bool {
        matches!(
            (self.0, value),
            (0x24, 0x600 | 0x20000)
                | (0x30, 8)
                | (0x1a0 | 0x1e0, 1)
                | (0x2400, 0 | 0x48001007)
                | (0x2404, 0)
                | (0x2408, 0x884d4f48)
                | (0x240c, 0x8d)
                | (0x2418, 1)
        )
    }
    /// Separate capability: an empty-AS adapter never accepts these writes.
    pub fn permits_dma_write(self, value: u32) -> bool {
        self.permits_write(value)
            || matches!(
                (self.0, value),
                (0x2400, 0x48011007)
                    | (0x180 | 0x1c0, 3)
                    | (0x1004, 1)
                    | (0x1840, 0x100000 | 0x100040 | 0x100080)
                    | (0x1844 | 0x1854, 0)
                    | (0x1850, 3)
                    | (0x1858, 0x83300 | 0x83b00)
                    | (0x1870, 0)
                    | (0x1860, 1)
                    | (0x2410, 0x10000d)
                    | (0x2414, 0)
                    | (0x2418, 2 | 5)
            )
    }
    /// Negative-test scope only: stop JS0 and acknowledge its terminal fault.
    /// This does not enable other jobs, address spaces or arbitrary addresses.
    pub fn permits_fault_write(self, value: u32) -> bool {
        self.permits_dma_write(value)
            || matches!(
                (self.0, value),
                (0x1820, 5 | 7) | (0x2004, 1) | (0x1004, 0x10000)
            )
    }
    /// Boot-only vertex fixture. Distinct from fragment/fault authority: exactly
    /// two JS1 descriptors in the existing command page; no new GPU leaf.
    pub fn permits_vertex_write(self, value: u32) -> bool {
        self.permits_dma_write(value)
            || matches!(
                (self.0, value),
                (0x18c0, 0x100040 | 0x100100)
                    | (0x18c4 | 0x18d4 | 0x18f0, 0)
                    | (0x18d0, 3)
                    | (0x18d8, 0x83300 | 0x83b00)
                    | (0x18e0, 1)
                    | (0x1004, 2)
            )
    }
    /// Distinct boot-only raster capability: two fixed JS1 jobs, one fragment,
    /// one tiler core and a 1 MiB locked VA range. No arbitrary physical map.
    pub fn permits_raster_write(self, value: u32) -> bool {
        self.permits_dma_write(value)
            || matches!(
                (self.0, value),
                (0x18c0, 0x100000 | 0x1000c0)
                    | (0x1840, 0x1001c0)
                    | (0x18c4 | 0x18d4 | 0x18f0, 0)
                    | (0x18d0, 3)
                    | (0x18d8, 0x83300 | 0x83b00)
                    | (0x18e0, 1)
                    | (0x1004, 2)
                    | (0x190 | 0x1d0, 1)
                    | (0x2410, super::raster_image::LOCK_ADDRESS)
            )
    }
    /// Only the fixed public-scanout diagnostic may drain this sparse VA span.
    /// It adds no job head, AS, MMIO block or physical address authority.
    pub fn permits_scanout_write(self, value: u32) -> bool {
        self.permits_dma_write(value)
            || (self.0 == 0x2410 && value == super::scanout_image::LOCK_ADDRESS)
    }
    /// Separate persistent public scope; six fixed L3 pages map only the
    /// existing outputs. The 16 MiB lock does not map its holes or guard pages.
    pub fn permits_stream_write(self, value: u32) -> bool {
        self.permits_scanout_write(value)
            || (self.0 == 0x2410 && value == super::stream_image::LOCK_ADDRESS)
    }
    pub(super) fn permits_scene_write(self, value: u32, root: u32, pass: Option<Pass>) -> bool {
        match self.0 {
            0x2400 => value == 0 || value == root,
            0x1840 => pass.is_some_and(|pass| pass.fragment_head() == value),
            0x18c0 => pass.and_then(Pass::geometry_head) == Some(value),
            0x2410 => value == (super::cache::SCENE_ADDRESS_BYTES.ilog2() - 1),
            _ => {
                self.permits_write(value)
                    || matches!(
                        (self.0, value),
                        (0x180 | 0x1c0, 3)
                            | (0x190 | 0x1d0, 1)
                            | (0x1004, 1 | 2)
                            | (0x1844 | 0x1854 | 0x1870 | 0x18c4 | 0x18d4 | 0x18f0, 0)
                            | (0x1850 | 0x18d0, 3)
                            | (0x1858 | 0x18d8, 0x83300 | 0x83b00)
                            | (0x1860 | 0x18e0, 1)
                            | (0x2414, 0)
                            | (0x2418, 2 | 5)
                    )
            }
        }
    }
}
pub trait Registers {
    fn read(&mut self, register: Register) -> Result<u32, Error>;
    fn write(&mut self, register: Register, value: u32) -> Result<(), Error>;
}
#[derive(Clone, Copy, Debug)]
pub struct Report {
    pub error: Option<Error>,
    pub phase: Phase,
    pub close_error: Option<Error>,
    pub close_phase: Phase,
    pub cycles: u8,
    pub root_retired: bool,
    pub l2_off: bool,
    pub guards_ok: bool,
    pub coherency_features: u32,
    pub coherency_enable: u32,
    pub initial_transtab: u32,
    pub initial_transcfg: u32,
    pub last_register: Option<Register>,
    pub last_value: u32,
}
impl Report {
    pub fn denied() -> Self {
        Self {
            error: Some(Error::Precondition),
            phase: Phase::Admission,
            close_error: None,
            close_phase: Phase::Admission,
            cycles: 0,
            root_retired: false,
            l2_off: false,
            guards_ok: false,
            coherency_features: 0,
            coherency_enable: 0,
            initial_transtab: 0,
            initial_transcfg: 0,
            last_register: None,
            last_value: 0,
        }
    }
    pub fn safe_to_close(self) -> bool {
        self.root_retired && self.l2_off && self.guards_ok
    }
    pub fn code(self) -> u32 {
        (self.error.map_or(0, |e| e as u32) << 24)
            | (self.close_error.map_or(0, |e| e as u32) << 16)
            | (u32::from(self.cycles) << 8)
            | (u32::from(self.root_retired) << 2)
            | (u32::from(self.l2_off) << 1)
            | u32::from(self.guards_ok)
    }
}
/// Single-use, internal evidence for JS0's last acknowledged terminal status.
/// Never construct this from a report or an untrusted caller. It only crosses
/// batches after the owner also verifies retirement, power-off and arena bytes.
pub(super) struct RetiredJob {
    exception: u32,
}
impl RetiredJob {
    pub(super) fn exception(&self) -> u32 {
        self.exception
    }
}
pub(super) struct Run<'a, B, C> {
    bus: &'a mut B,
    clock: &'a mut C,
    pub(super) report: Report,
    pub(super) touched: bool,
    root_live: bool,
    pub(super) last: Option<Register>,
    pub(super) value: u32,
    dma: bool,
    vertex: bool,
    raster: bool,
    scanout: bool,
    stream: bool,
    scene_root: Option<u32>,
    fault_case: Option<Case>,
    terminating: bool,
    prior_job: Option<RetiredJob>,
}
impl<B: Registers, C: Counter> Registers for Run<'_, B, C> {
    fn read(&mut self, register: Register) -> Result<u32, Error> {
        Run::read(self, register.offset())
    }
    fn write(&mut self, register: Register, value: u32) -> Result<(), Error> {
        Run::write(self, register.offset(), value)
    }
}
impl<B: Registers, C: Counter> super::cache::Access for Run<'_, B, C> {
    fn check_faults(&mut self) -> Result<(), Error> {
        self.faults()
    }
}
impl<'a, B: Registers, C: Counter> Run<'a, B, C> {
    pub(super) fn now(&mut self) -> u64 {
        self.clock.now()
    }
    pub(super) fn for_dma(bus: &'a mut B, clock: &'a mut C) -> Self {
        Self {
            bus,
            clock,
            report: Report::denied(),
            touched: false,
            root_live: false,
            last: None,
            value: 0,
            dma: true,
            vertex: false,
            raster: false,
            scanout: false,
            stream: false,
            scene_root: None,
            fault_case: None,
            terminating: false,
            prior_job: None,
        }
    }
    pub(super) fn for_fault(bus: &'a mut B, clock: &'a mut C, case: Case) -> Self {
        let mut run = Self::for_dma(bus, clock);
        run.fault_case = Some(case);
        run
    }
    pub(super) fn for_vertex(bus: &'a mut B, clock: &'a mut C) -> Self {
        let mut run = Self::for_dma(bus, clock);
        run.vertex = true;
        run
    }
    pub(super) fn for_raster(bus: &'a mut B, clock: &'a mut C) -> Self {
        let mut run = Self::for_dma(bus, clock);
        run.vertex = true;
        run.raster = true;
        run
    }
    pub(super) fn for_scanout(bus: &'a mut B, clock: &'a mut C) -> Self {
        let mut run = Self::for_dma(bus, clock);
        run.scanout = true;
        run
    }
    pub(super) fn for_stream(bus: &'a mut B, clock: &'a mut C) -> Self {
        let mut run = Self::for_scanout(bus, clock);
        run.stream = true;
        run
    }
    pub(super) fn for_scene(bus: &'a mut B, clock: &'a mut C, root: u32) -> Self {
        let mut run = Self::for_raster(bus, clock);
        run.scene_root = Some(root);
        run
    }
    pub(super) fn power_tiler(&mut self) -> Result<(), Error> {
        if !self.raster {
            return Err(Error::Precondition);
        }
        self.expect(0x110, 1)?;
        self.expect(0x114, 0)?;
        self.write(0x190, 1)?;
        self.wait(0x210, u32::MAX, 0)?;
        self.wait(0x150, u32::MAX, 1)?;
        self.expect(0x154, 0)
    }
    pub(super) fn close_tiler(&mut self) -> Result<(), Error> {
        if !self.raster {
            return Ok(());
        }
        self.wait(0x210, u32::MAX, 0)?;
        match self.read(0x150)? {
            0 => (),
            1 => self.write(0x1d0, 1)?,
            _ => return Err(Error::Precondition),
        }
        self.wait(0x210, u32::MAX, 0)?;
        self.wait(0x150, u32::MAX, 0)?;
        self.expect(0x154, 0)
    }
    pub(super) fn stop_faulting_job(&mut self) -> Result<(), Error> {
        let case = self.fault_case.ok_or(Error::Precondition)?;
        self.terminating = true;
        self.write(0x1820, case.stop_command())
    }
    pub(super) fn after_retirement(mut self, prior_job: Option<RetiredJob>) -> Self {
        self.prior_job = prior_job;
        self
    }
    pub(super) fn retire_faulted_job(&mut self) -> Result<RetiredJob, Error> {
        if self.fault_case.is_none()
            || !self.terminating
            || self.root_live
            || !self.report.root_retired
        {
            return Err(Error::Precondition);
        }
        self.wait(0x1000, u32::MAX, 0x10000)?;
        self.expect(0x1860, 0)?;
        let exception = self.read(0x1824)?;
        if !matches!(exception, 4 | 0x43) {
            return Err(Error::Readback);
        }
        self.write(0x1004, 0x10000)?;
        // ACK samples JS_STATE; it does not reset JS_STATUS on this GPU.
        // The latter may remain TERMINATED. Prove inactivity independently.
        for offset in [0x1000, 0x1010, 0x1860, 0x2000, 0x2400, 0x2404, 0x2428] {
            self.expect(offset, 0)?;
        }
        let status = self.read(0x1824)?;
        if status != 0 && status != exception {
            return Err(Error::Readback);
        }
        self.faults()?;
        Ok(RetiredJob { exception })
    }
    pub(super) fn read(&mut self, offset: u16) -> Result<u32, Error> {
        let r = Register(offset);
        self.last = Some(r);
        self.value = u32::MAX;
        let value = self.bus.read(r)?;
        self.value = value;
        if value == u32::MAX {
            return Err(Error::Transport);
        }
        Ok(value)
    }
    pub(super) fn write(&mut self, offset: u16, value: u32) -> Result<(), Error> {
        let r = Register(offset);
        self.last = Some(r);
        self.value = value;
        if !(if self.fault_case.is_some() {
            r.permits_fault_write(value)
        } else if let Some(root) = self.scene_root {
            r.permits_scene_write(value, root, None)
        } else if self.stream {
            r.permits_stream_write(value)
        } else if self.scanout {
            r.permits_scanout_write(value)
        } else if self.raster {
            r.permits_raster_write(value)
        } else if self.vertex {
            r.permits_vertex_write(value)
        } else if self.dma {
            r.permits_dma_write(value)
        } else {
            r.permits_write(value)
        }) {
            return Err(Error::Precondition);
        }
        self.bus.write(r, value)
    }
    pub(super) fn expect(&mut self, offset: u16, value: u32) -> Result<(), Error> {
        if self.read(offset)? != value {
            return Err(Error::Readback);
        }
        Ok(())
    }
    pub(super) fn faults(&mut self) -> Result<(), Error> {
        if self.read(0x20)? & 0x81 != 0 {
            return Err(Error::Fault);
        }
        let mmu = self.read(0x2000)?;
        if mmu != 0 {
            let case = self.fault_case.ok_or(Error::Fault)?;
            let status = self.read(0x241c)?;
            let address = u64::from(self.read(0x2420)?) | (u64::from(self.read(0x2424)?) << 32);
            if mmu != 1 || !case.matches(status, address) {
                return Err(Error::Fault);
            }
        }
        if self.dma {
            let failed = self.read(0x1000)? & 0x70000;
            if failed != 0 && !(self.fault_case.is_some() && self.terminating && failed == 0x10000)
            {
                return Err(Error::Fault);
            }
        }
        Ok(())
    }
    pub(super) fn wait(&mut self, offset: u16, mask: u32, expected: u32) -> Result<(), Error> {
        let start = self.clock.now();
        for _ in 0..POLLS {
            self.faults()?;
            if self.read(offset)? & mask == expected {
                return Ok(());
            }
            if self.clock.now().wrapping_sub(start) >= DEADLINE {
                break;
            }
        }
        Err(Error::Timeout)
    }
    pub(super) fn wait_condition(
        &mut self,
        mut ready: impl FnMut() -> Result<bool, Error>,
    ) -> Result<(), Error> {
        let start = self.clock.now();
        for _ in 0..POLLS {
            self.faults()?;
            if ready()? {
                return Ok(());
            }
            if self.clock.now().wrapping_sub(start) >= DEADLINE {
                break;
            }
            core::hint::spin_loop();
        }
        Err(Error::Timeout)
    }
    pub(super) fn admission(&mut self) -> Result<(), Error> {
        for (reg, value) in [
            (0, 0x60a00002),
            (0x14, 0x2830),
            (0x18, 0xff),
            (0x1c, 7),
            (0x120, 1),
            (0x124, 0),
            (0x28, 0),
            (0x2c, 0),
            (0x68, 0),
            (0x1000, 0),
            (0x1008, 0),
            (0x1010, 0),
            (0x2000, 0),
            (0x2008, 0),
        ] {
            self.expect(reg, value)?;
        }
        // Cold admission still requires all statuses to be zero. Only the
        // immediately preceding, fully verified fault batch can carry JS0's
        // acknowledged exception forward, and every live-state check remains.
        let prior_job = self.prior_job.take();
        for slot in 0..3 {
            let status = self.read(0x1824 + slot * 0x80)?;
            if status != 0
                && !(slot == 0
                    && prior_job
                        .as_ref()
                        .is_some_and(|job| status == job.exception))
            {
                return Err(Error::Readback);
            }
            self.expect(0x1860 + slot * 0x80, 0)?;
        }
        for slot in 0..8 {
            for offset in [0, 4, 0x28, 0x30, 0x34] {
                self.expect(0x2400 + slot * 0x40 + offset, 0)?;
            }
        }
        self.report.initial_transtab = self.read(0x2400)?;
        self.report.initial_transcfg = self.read(0x2430)?;
        self.report.coherency_features = self.read(0x300)?;
        self.report.coherency_enable = self.read(0x304)?;
        for reg in [
            0x140, 0x144, 0x150, 0x154, 0x160, 0x164, 0x200, 0x204, 0x210, 0x214, 0x220, 0x224,
        ] {
            self.expect(reg, 0)?;
        }
        self.faults()
    }
    pub(super) fn program(&mut self, table: u32) -> Result<(), Error> {
        self.wait(0x2428, 1, 0)?;
        self.root_live = true; // retain intent BEFORE even the first TTBR write
        self.write(0x2400, table)?;
        self.write(0x2404, 0)?;
        self.write(0x2408, MEMATTR as u32)?;
        self.write(0x240c, (MEMATTR >> 32) as u32)?;
        self.write(0x2418, 1)?;
        self.wait(0x2428, 1, 0)?;
        for (reg, value) in [
            (0x2400, table),
            (0x2404, 0),
            (0x2408, MEMATTR as u32),
            (0x240c, (MEMATTR >> 32) as u32),
            (0x2430, 0),
            (0x2434, 0),
        ] {
            self.expect(reg, value)?;
        }
        self.faults()?;
        self.root_live = table != 0;
        self.report.root_retired = table == 0;
        Ok(())
    }
    fn execute(&mut self, address: u64) -> Result<(), Error> {
        self.admission()?;
        self.power_l2()?;
        for _ in 0..2 {
            self.report.phase = Phase::Activate;
            self.report.root_retired = false;
            self.program(address as u32 | 7)?;
            self.report.phase = Phase::Revoke;
            self.program(0)?;
            self.report.cycles += 1;
        }
        Ok(())
    }
    pub(super) fn power_l2(&mut self) -> Result<(), Error> {
        self.report.root_retired = true;
        self.report.phase = Phase::L2On;
        self.touched = true;
        self.write(0x1a0, 1)?;
        self.wait(0x220, u32::MAX, 0)?;
        self.wait(0x160, u32::MAX, 1)?;
        self.expect(0x164, 0)?;
        Ok(())
    }
    pub(super) fn flush(&mut self) -> Result<(), Error> {
        let operation = super::cache::Sync::clean(self.clock.now());
        self.finish_cache(operation)
    }
    pub(super) fn drain_mapped_range(&mut self) -> Result<(), Error> {
        if !self.dma || !self.root_live {
            return Err(Error::Precondition);
        }
        let range = if self.scene_root.is_some() {
            super::cache::Range::Scene
        } else if self.stream {
            super::cache::Range::Stream
        } else if self.scanout {
            super::cache::Range::Scanout
        } else if self.raster {
            super::cache::Range::Raster
        } else {
            super::cache::Range::Commands
        };
        let operation = super::cache::Sync::drain(range, self.clock.now());
        self.finish_cache(operation)
    }
    fn finish_cache(&mut self, mut operation: super::cache::Sync) -> Result<(), Error> {
        // The boot/fault harness waits; runtime owners use the same operation's
        // single bounded poll directly, outside drawing/IRQ/critical sections.
        for _ in 0..POLLS {
            let now = self.clock.now();
            if operation.poll(self, now)? {
                return Ok(());
            }
            core::hint::spin_loop();
        }
        Err(Error::Timeout)
    }
    pub(super) fn close(&mut self) -> Result<(), Error> {
        if self.root_live {
            self.report.close_phase = Phase::Revoke;
            self.program(0)?;
        }
        // Empty-AS probes have no work; job probes must already have drained
        // their work and powered down shaders. Require a fresh cache-clean
        // completion in either case before shutting down L2.
        self.report.close_phase = Phase::Flush;
        self.wait(0x220, u32::MAX, 0)?;
        let ready = self.read(0x160)?;
        if ready == 1 {
            self.flush()?;
            self.report.close_phase = Phase::L2Off;
            self.write(0x1e0, 1)?;
        } else if ready != 0 {
            return Err(Error::Precondition);
        }
        self.wait(0x220, u32::MAX, 0)?;
        self.wait(0x160, u32::MAX, 0)?;
        for reg in [
            0x140, 0x144, 0x150, 0x154, 0x164, 0x200, 0x204, 0x210, 0x214, 0x224,
        ] {
            self.expect(reg, 0)?;
        }
        self.write(0x24, 0x600)?;
        self.faults()?;
        self.report.l2_off = true;
        Ok(())
    }
}
pub fn run(
    bus: &mut impl Registers,
    clock: &mut impl Counter,
    root: &mut EmptyRoot<'_, impl Memory>,
    hz: u64,
) -> Report {
    let mut r = Run {
        bus,
        clock,
        report: Report::denied(),
        touched: false,
        root_live: false,
        last: None,
        value: 0,
        dma: false,
        vertex: false,
        raster: false,
        scanout: false,
        stream: false,
        scene_root: None,
        fault_case: None,
        terminating: false,
        prior_job: None,
    };
    if hz != 13_000_000 {
        r.report.error = Some(Error::Clock);
        return r.report;
    }
    if root.verify().is_err() {
        r.report.error = Some(Error::Memory);
        return r.report;
    }
    r.report.error = r.execute(root.address()).err();
    r.report.last_register = r.last;
    r.report.last_value = r.value;
    if r.touched {
        r.report.close_error = r.close().err();
        if r.report.close_error.is_some() {
            r.report.last_register = r.last;
            r.report.last_value = r.value;
        }
    }
    r.report.guards_ok = root.verify().is_ok();
    if !r.report.guards_ok && r.report.error.is_none() {
        r.report.error = Some(Error::Memory);
        r.report.phase = Phase::Guards;
    }
    if r.report.error.is_none() && r.report.close_error.is_none() {
        r.report.phase = Phase::Complete;
    }
    r.report
}
