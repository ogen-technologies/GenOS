//! Two closed negative cases followed by a positive control. No app commands.
//! An uncertain job/AS retains the arena until the already armed system reset.
use super::{
    arena::Memory,
    dma::{self, Completion, Phase},
    dma_image::Image,
    fault_case::Case,
    memory::{Error, Registers, RetiredJob, Run},
    power::Counter,
};

#[derive(Clone, Copy, Debug)]
pub struct Report {
    pub lifecycle: dma::Report,
    pub observed: bool,
    pub delivered: bool,
    pub header: [u64; 2],
}
impl Report {
    pub fn denied() -> Self {
        Self {
            lifecycle: dma::Report::denied(),
            observed: false,
            delivered: false,
            header: [0; 2],
        }
    }
    pub fn code(self) -> u32 {
        self.lifecycle.code() | (u32::from(self.observed) << 8) | (u32::from(self.delivered) << 9)
    }
}
pub struct Batch {
    pub before: dma::Report,
    pub faults: [Option<Report>; 2],
    pub after: Option<dma::Report>,
}
impl Batch {
    pub fn safe_to_close(&self) -> bool {
        self.before.safe_to_close()
            && self
                .faults
                .iter()
                .all(|r| r.is_none_or(|r| r.lifecycle.safe_to_close()))
            && self.after.is_none_or(|r| r.safe_to_close())
    }
    pub fn verified(&self) -> bool {
        self.before.code() == 0x30f
            && self
                .faults
                .iter()
                .all(|r| r.is_some_and(|r| r.code() == 0x30f))
            && self.after.is_some_and(|r| r.code() == 0x30f)
    }
}

fn execute(
    r: &mut Run<'_, impl Registers, impl Counter>,
    report: &mut Report,
    case: Case,
    witness: &mut impl Completion,
) -> Result<RetiredJob, Error> {
    dma::activate(r, &mut report.lifecycle)?;
    dma::prepare_job(r, &mut report.lifecycle, 0, case.chain())?;
    witness.arm()?;
    report.lifecycle.quiescent = false;
    report.lifecycle.submitted = 1;
    r.write(0x1860, 1)?;
    report.lifecycle.phase = Phase::CompleteJob;
    r.wait(0x2000, u32::MAX, 1)?;
    r.wait_condition(|| witness.ready())?;
    report.delivered = true;
    r.expect(0x2008, 0)?;
    report.lifecycle.mmu_fault = r.read(0x241c)?;
    report.lifecycle.fault_address =
        u64::from(r.read(0x2420)?) | (u64::from(r.read(0x2424)?) << 32);
    if !case.matches(report.lifecycle.mmu_fault, report.lifecycle.fault_address) {
        return Err(Error::Fault);
    }
    report.observed = true;
    witness.retire()?; // event consumed; source remains masked and fault latched
    // Exact saved-kernel order: chain-specific HARD_STOP, memory drain, AS
    // disable, page-fault ACK. No reset/rail cut is used to fabricate retirement.
    r.stop_faulting_job()?;
    r.drain_mapped_range()?;
    r.program(0)?;
    r.write(0x2004, 1)?;
    r.expect(0x2000, 0)?;
    let retired = r.retire_faulted_job()?;
    report.lifecycle.job_status = retired.exception();
    report.lifecycle.quiescent = true;
    Ok(retired)
}
fn one(
    bus: &mut impl Registers,
    clock: &mut impl Counter,
    image: &mut Image<'_, impl Memory>,
    case: Case,
    prior_job: Option<RetiredJob>,
    witness: &mut impl Completion,
) -> (Report, Option<RetiredJob>) {
    let mut report = Report::denied();
    if image.prepare_fault(case).is_err() {
        report.lifecycle.error = Some(Error::Memory);
        return (report, None);
    }
    let mut r = Run::for_fault(bus, clock, case).after_retirement(prior_job);
    let retired = match execute(&mut r, &mut report, case, witness) {
        Ok(retired) => {
            report.lifecycle.error = None;
            Some(retired)
        }
        Err(error) => {
            report.lifecycle.error = Some(error);
            None
        }
    };
    let phase = report.lifecycle.phase;
    let last = (r.last, r.value);
    if report.lifecycle.error.is_some() {
        report.lifecycle.mmu_fault = r.read(0x241c).unwrap_or(u32::MAX);
        report.lifecycle.fault_address = u64::from(r.read(0x2420).unwrap_or(u32::MAX))
            | (u64::from(r.read(0x2424).unwrap_or(u32::MAX)) << 32);
        report.lifecycle.job_status = r.read(0x1824).unwrap_or(u32::MAX);
    }
    report.lifecycle.cleanup_error = witness.cancel().err();
    if r.touched && report.lifecycle.cleanup_error.is_none() {
        report.lifecycle.cleanup_error = dma::close(&mut r, &mut report.lifecycle).err();
    }
    let last = if report.lifecycle.cleanup_error.is_some() && report.lifecycle.quiescent {
        (r.last, r.value)
    } else {
        last
    };
    report.lifecycle.last_register = last.0.map_or(0, |r| r.address() as u32);
    report.lifecycle.last_value = last.1;
    if report.lifecycle.error.is_some() {
        report.lifecycle.phase = phase;
    }
    if report.lifecycle.safe_to_close() {
        report.header = image.fault_header().unwrap_or([u64::MAX; 2]);
        if let Ok(mismatch) = image.inspect_fault() {
            report.lifecycle.mismatch = mismatch;
            report.lifecycle.verified = mismatch.is_none() && report.observed && report.delivered;
        }
        if !report.lifecycle.verified && report.lifecycle.error.is_none() {
            report.lifecycle.error = Some(Error::Memory);
            report.lifecycle.phase = Phase::Verify;
        }
    }
    if report.code() == 0x30f {
        report.lifecycle.phase = Phase::Complete;
        (report, retired)
    } else {
        (report, None)
    }
}
pub fn run(
    bus: &mut impl Registers,
    clock: &mut impl Counter,
    image: &mut Image<'_, impl Memory>,
    hz: u64,
    witness: &mut impl Completion,
) -> Batch {
    let mut batch = Batch {
        before: dma::run(bus, clock, image, hz),
        faults: [None; 2],
        after: None,
    };
    if batch.before.code() != 0x30f {
        return batch;
    }
    let mut prior_job = None;
    for (index, case) in [Case::Unmapped, Case::ReadOnly].into_iter().enumerate() {
        let (report, retired) = one(bus, clock, image, case, prior_job.take(), witness);
        batch.faults[index] = Some(report);
        if report.code() != 0x30f {
            return batch;
        }
        prior_job = retired;
    }
    if image.prepare_dma_after_fault().is_err() {
        return batch;
    }
    // The next submission is number six, so its chain flag is zero.
    batch.after = Some(dma::run_batch(
        bus,
        clock,
        image,
        hz,
        false,
        prior_job,
        &mut dma::Polled,
    ));
    batch
}
