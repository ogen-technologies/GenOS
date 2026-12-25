//! Boot-only JM read/write and pixel qualification. No shader or storage.
use super::{
    arena::Memory,
    dma_image::{self, Image},
    job_event::Slot,
    memory::{Error, Registers, RetiredJob, Run},
    power::Counter,
};
/// Optional CPU-delivery proof, separate from the GPU's DONE latch. The default
/// observer preserves the qualified polling path. An IRQ observer must be
/// claimed before the batch and must mask its source even after an error.
pub trait Completion {
    fn arm(&mut self) -> Result<(), Error>;
    fn arm_slot(&mut self, slot: Slot) -> Result<(), Error> {
        if slot != Slot::Fragment {
            return Err(Error::Precondition);
        }
        self.arm()
    }
    fn ready(&mut self) -> Result<bool, Error>;
    fn retire(&mut self) -> Result<(), Error>;
    fn cancel(&mut self) -> Result<(), Error>;
}
/// For a scheduler-driven owner that checks the hardware job state directly.
/// No independent CPU IRQ witness is claimed with this adapter.
pub struct Polled;
impl Completion for Polled {
    fn arm_slot(&mut self, _slot: Slot) -> Result<(), Error> {
        Ok(())
    }
    fn arm(&mut self) -> Result<(), Error> {
        Ok(())
    }
    fn ready(&mut self) -> Result<bool, Error> {
        Ok(true)
    }
    fn retire(&mut self) -> Result<(), Error> {
        Ok(())
    }
    fn cancel(&mut self) -> Result<(), Error> {
        Ok(())
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub enum Phase {
    Admission,
    L2,
    Shaders,
    Tables,
    Submit,
    CompleteJob,
    Flush,
    Retire,
    Verify,
    Complete,
}
#[derive(Clone, Copy, Debug)]
pub struct Report {
    pub error: Option<Error>,
    pub cleanup_error: Option<Error>,
    pub phase: Phase,
    pub submitted: u8,
    pub completed: u8,
    pub quiescent: bool,
    pub retired: bool,
    pub powered_off: bool,
    pub verified: bool,
    pub last_register: u32,
    pub last_value: u32,
    pub job_status: u32,
    pub mmu_fault: u32,
    pub fault_address: u64,
    pub result: [u64; 2],
    pub expected: [u64; 2],
    pub mismatch: Option<dma_image::Mismatch>,
    pub slot: Slot,
}
impl Report {
    pub fn denied() -> Self {
        Self {
            error: Some(Error::Precondition),
            cleanup_error: None,
            phase: Phase::Admission,
            submitted: 0,
            completed: 0,
            quiescent: false,
            retired: false,
            powered_off: false,
            verified: false,
            last_register: 0,
            last_value: 0,
            job_status: 0,
            mmu_fault: 0,
            fault_address: 0,
            result: [0; 2],
            expected: [0; 2],
            mismatch: None,
            slot: Slot::Fragment,
        }
    }
    pub fn safe_to_close(self) -> bool {
        self.quiescent && self.retired && self.powered_off
    }
    pub fn code(self) -> u32 {
        (self.error.map_or(0, |e| e as u32) << 24)
            | (self.cleanup_error.map_or(0, |e| e as u32) << 16)
            | (u32::from(self.completed) << 8)
            | u32::from(self.verified)
            | (u32::from(self.retired) << 1)
            | (u32::from(self.powered_off) << 2)
            | (u32::from(self.quiescent) << 3)
    }
}
pub(super) fn activate<B: Registers, C: Counter>(
    r: &mut Run<'_, B, C>,
    report: &mut Report,
) -> Result<(), Error> {
    activate_at(r, report, dma_image::ROOT as u32 | 7)
}

pub(super) fn activate_at<B: Registers, C: Counter>(
    r: &mut Run<'_, B, C>,
    report: &mut Report,
    root: u32,
) -> Result<(), Error> {
    r.admission()?;
    r.expect(0xc0, 0x20e)?; // JS0 must support Null and Write Value on this revision.
    r.expect(0x100, 3)?;
    r.expect(0x104, 0)?;
    r.expect(0x300, 0)?;
    r.expect(0x304, 0)?; // observed, no assumed CPU coherency
    report.quiescent = true;
    report.phase = Phase::L2;
    r.power_l2()?;
    report.phase = Phase::Shaders;
    r.write(0x180, 3)?;
    r.wait(0x200, u32::MAX, 0)?;
    r.wait(0x140, u32::MAX, 3)?;
    r.expect(0x144, 0)?;
    report.phase = Phase::Tables;
    r.program(root)?;
    Ok(())
}
pub(super) fn prepare_job<B: Registers, C: Counter>(
    r: &mut Run<'_, B, C>,
    report: &mut Report,
    index: usize,
    first_chain: bool,
) -> Result<(), Error> {
    prepare_slot(
        r,
        report,
        index,
        first_chain,
        Slot::Fragment,
        dma_image::JOB_VA + index as u64 * 64,
    )
}
fn prepare_slot<B: Registers, C: Counter>(
    r: &mut Run<'_, B, C>,
    report: &mut Report,
    index: usize,
    first_chain: bool,
    slot: Slot,
    head: u64,
) -> Result<(), Error> {
    report.phase = Phase::Submit;
    report.slot = slot;
    super::job::Job::new(slot, head, index, first_chain)?.prepare(r)?;
    Ok(())
}
fn execute<B: Registers, C: Counter>(
    r: &mut Run<'_, B, C>,
    report: &mut Report,
    first_chain: bool,
    completion: &mut impl Completion,
    image: &Image<'_, impl Memory>,
) -> Result<(), Error> {
    if image.vertex() {
        r.expect(0xc4, 0x4fe)?;
    }
    activate(r, report)?;
    if image.raster() {
        r.power_tiler()?;
    }
    let mut batch = super::batch::Batch::new(core::array::from_fn(|i| image.job(i)), first_chain)?;
    // Only this boot harness waits. The reusable batch yields after each
    // bounded step; the frozen-clock budget remains 100,000 checks per job.
    let mut polls = 0;
    loop {
        let preparing = batch.preparing();
        if preparing {
            polls = 0;
        } else if polls >= 100_000 {
            return Err(Error::Timeout);
        }
        report.phase = if batch.preparing() {
            Phase::Submit
        } else {
            Phase::CompleteJob
        };
        report.slot = batch.slot();
        let now = r.now();
        let result = batch.poll(r, completion, now);
        report.quiescent = batch.quiescent();
        report.submitted = batch.submitted();
        report.completed = batch.completed();
        if result? {
            return Ok(());
        }
        if !preparing {
            polls += 1;
        }
        core::hint::spin_loop();
    }
}
pub(super) fn close<B: Registers, C: Counter>(
    r: &mut Run<'_, B, C>,
    report: &mut Report,
) -> Result<(), Error> {
    if !report.quiescent {
        return Err(Error::Precondition);
    }
    // Draining real memory transactions precedes revocation and any power cut.
    report.phase = Phase::Flush;
    if report.completed > 0 {
        r.drain_mapped_range()?;
    }
    r.wait(0x220, u32::MAX, 0)?;
    if r.read(0x160)? == 1 {
        r.flush()?;
    }
    r.wait(0x200, u32::MAX, 0)?;
    let ready = r.read(0x140)?;
    if ready & !3 != 0 {
        return Err(Error::Precondition);
    }
    if ready != 0 {
        r.write(0x1c0, 3)?;
    }
    r.wait(0x200, u32::MAX, 0)?;
    r.wait(0x140, u32::MAX, 0)?;
    r.expect(0x144, 0)?;
    r.close_tiler()?;
    report.phase = Phase::Retire;
    r.close()?;
    report.retired = r.report.root_retired;
    report.powered_off = r.report.l2_off;
    Ok(())
}
pub fn run(
    bus: &mut impl Registers,
    clock: &mut impl Counter,
    image: &mut Image<'_, impl Memory>,
    hz: u64,
) -> Report {
    run_batch(bus, clock, image, hz, true, None, &mut Polled)
}
/// Both batches share one exclusive arena; only proven retirement permits
/// republishing its contents. Failed/uncertain DMA never reaches pixel work.
pub fn run_with_clear(
    bus: &mut impl Registers,
    clock: &mut impl Counter,
    image: &mut Image<'_, impl Memory>,
    hz: u64,
) -> (Report, Option<Report>) {
    run_with_completion(bus, clock, image, hz, &mut Polled)
}
/// The same validated descriptors, cache protocol and retirement for both
/// modes; interrupts cannot bypass the GPU state and exact memory checks.
pub fn run_with_completion(
    bus: &mut impl Registers,
    clock: &mut impl Counter,
    image: &mut Image<'_, impl Memory>,
    hz: u64,
    completion: &mut impl Completion,
) -> (Report, Option<Report>) {
    let memory = run_batch(bus, clock, image, hz, true, None, completion);
    if memory.code() != 0x30f {
        return (memory, None);
    }
    if image.prepare_clear().is_err() {
        let mut pixels = Report::denied();
        pixels.error = Some(Error::Memory);
        return (memory, Some(pixels));
    }
    (
        memory,
        Some(run_batch(bus, clock, image, hz, false, None, completion)),
    )
}
pub(super) fn run_batch(
    bus: &mut impl Registers,
    clock: &mut impl Counter,
    image: &mut Image<'_, impl Memory>,
    hz: u64,
    first_chain: bool,
    prior_job: Option<RetiredJob>,
    completion: &mut impl Completion,
) -> Report {
    let mut report = Report::denied();
    report.expected = image.expected_results();
    if hz != 13_000_000 {
        report.error = Some(Error::Clock);
        return report;
    }
    if image.verify(0).is_err() {
        report.error = Some(Error::Memory);
        return report;
    }
    let mut r = if image.scanout() {
        Run::for_scanout(bus, clock)
    } else if image.raster() {
        Run::for_raster(bus, clock)
    } else if image.vertex() {
        Run::for_vertex(bus, clock)
    } else {
        Run::for_dma(bus, clock)
    }
    .after_retirement(prior_job);
    report.error = execute(&mut r, &mut report, first_chain, completion, image).err();
    let phase = report.phase;
    let last = (r.last, r.value);
    if report.error.is_some() {
        report.job_status = r.read(0x1824 + report.slot.offset()).unwrap_or(u32::MAX);
        report.mmu_fault = r.read(0x241c).unwrap_or(u32::MAX);
        report.fault_address = u64::from(r.read(0x2420).unwrap_or(u32::MAX))
            | (u64::from(r.read(0x2424).unwrap_or(u32::MAX)) << 32);
    }
    report.cleanup_error = completion.cancel().err();
    if r.touched && report.cleanup_error.is_none() {
        report.cleanup_error = close(&mut r, &mut report).err();
    }
    let final_register = if report.cleanup_error.is_some() && report.quiescent {
        (r.last, r.value)
    } else {
        last
    };
    report.last_register = final_register.0.map_or(0, |r| r.address() as u32);
    report.last_value = final_register.1;
    if report.error.is_some() {
        report.phase = phase;
    }
    if report.safe_to_close() {
        // Only after GPU retirement may the CPU inspect or reuse device-written data.
        report.result = image.results().unwrap_or([u64::MAX; 2]);
        if let Ok(mismatch) = image.inspect(usize::from(report.completed)) {
            report.mismatch = mismatch;
            report.verified = mismatch.is_none()
                && report.completed == dma_image::JOBS as u8
                && image.results_match(report.result);
        }
        if report.error.is_none() && !report.verified {
            report.error = Some(Error::Memory);
            report.phase = Phase::Verify;
        }
    }
    if report.error.is_none() && report.cleanup_error.is_none() && report.verified {
        report.phase = Phase::Complete;
    }
    report
}
