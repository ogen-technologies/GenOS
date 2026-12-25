//! Shared compositor lifecycle. Backend encoders own protocol and hardware only.
use crate::{
    FrameToken, GraphicsBackend, GraphicsCapabilities, GraphicsError as Error, ImageUpload,
    SceneFrame, SubmissionCost,
    submission::{FrameEvent, FrameLease, FrameQueue},
    supervisor::Recovery,
};

pub trait RenderDevice {
    type Prepared;
    fn cpu_composition_supported(&self) -> bool {
        false
    }
    /// May stage an exclusively owned private source after all its readers
    /// retire. Output publication remains exclusively Presenter's responsibility.
    fn prepare_cpu(
        &mut self,
        _frame: crate::CpuFrame<'_>,
        _lease: FrameLease,
    ) -> Result<Self::Prepared, Error> {
        Err(Error::Unsupported)
    }
    /// Establish stopped DMA/scanout before returning success. Never infer it
    /// from issuing reset; a failure leaves all memory quarantined.
    fn stop(&mut self) -> Result<(), Error>;
    fn begin_recovery(&mut self) -> Recovery {
        if self.stop().is_ok() {
            Recovery::Pending
        } else {
            Recovery::Unavailable
        }
    }
    fn capabilities(&self) -> GraphicsCapabilities;
    fn submission_cost(&self) -> SubmissionCost;
    /// Physical readers may own outputs before the first queued frame or
    /// during recovery. Exclusions only; FrameQueue remains the allocator.
    /// No I/O or progress here: ready/poll_event own bounded maintenance.
    fn writable_outputs(&self) -> u8 {
        crate::submission::ALL_OUTPUTS
    }
    fn upload(&mut self, image: ImageUpload<'_>) -> Result<(), Error>;
    /// Validate/encode only. No GPU work is visible before Presenter commits.
    fn prepare(
        &mut self,
        frame: &SceneFrame<'_>,
        lease: FrameLease,
    ) -> Result<Self::Prepared, Error>;
    fn invalidate(&mut self, epoch: u64) -> Result<(), Error>;
}
pub trait Presenter: RenderDevice {
    /// Atomic publication, including an ordered scanout switch dependent on
    /// rendering. Busy guarantees no publication; on uncertain partial
    /// submission return DeviceLost and retain every referenced resource.
    fn present(&mut self, prepared: Self::Prepared) -> Result<(), Error>;
    fn poll_event(&mut self) -> Result<Option<FrameEvent>, Error>;
    fn ready(&mut self) -> Result<bool, Error>;
}

pub struct Compositor<D: RenderDevice + Presenter> {
    device: D,
    queue: FrameQueue,
    stopped: bool,
}
impl<D: RenderDevice + Presenter> Compositor<D> {
    pub fn new(device: D, generation: u64) -> Result<Self, Error> {
        if generation == 0 {
            return Err(Error::Invalid);
        }
        Ok(Self {
            device,
            queue: FrameQueue::new(generation),
            stopped: false,
        })
    }
    /// Driver maintenance (IRQ wiring, explicit development capture) only.
    pub fn device_mut(&mut self) -> &mut D {
        &mut self.device
    }
    fn active(&self) -> Result<(), Error> {
        if self.stopped {
            Err(Error::DeviceLost)
        } else {
            Ok(())
        }
    }
    fn failed<T>(&mut self, error: Error) -> Result<T, Error> {
        // Quarantine ownership on uncertain submission/completion. Only an
        // explicit, verified stop allows the BSP to reuse this memory.
        self.stopped = true;
        Err(error)
    }
}
impl<D: RenderDevice + Presenter> GraphicsBackend for Compositor<D> {
    fn cpu_composition_supported(&self) -> bool {
        self.device.cpu_composition_supported()
    }
    fn submit_cpu(&mut self, frame: crate::CpuFrame<'_>) -> Result<FrameToken, Error> {
        self.active()?;
        frame.validate()?;
        if !self.device.cpu_composition_supported() {
            return Err(Error::Unsupported);
        }
        let lease = self
            .queue
            .reserve_in(frame.epoch, self.device.writable_outputs())?;
        let prepared = match self.device.prepare_cpu(frame, lease) {
            Ok(p) => p,
            Err(e) => {
                self.queue.cancel(lease)?;
                return if matches!(e, Error::Timeout | Error::DeviceLost) {
                    self.failed(e)
                } else {
                    Err(e)
                };
            }
        };
        if let Err(e) = self.device.present(prepared) {
            if e == Error::Busy {
                self.queue.cancel(lease)?;
                return Err(e);
            }
            return self.failed(e);
        }
        if let Err(e) = self.queue.publish(lease) {
            return self.failed(e);
        }
        Ok(lease.token)
    }
    fn capabilities(&self) -> GraphicsCapabilities {
        self.device.capabilities()
    }
    fn submission_cost(&self) -> SubmissionCost {
        self.device.submission_cost()
    }
    fn shutdown(&mut self) -> Result<(), Error> {
        self.stopped = true;
        self.device.stop()
    }
    fn begin_recovery(&mut self) -> Recovery {
        self.stopped = true;
        self.device.begin_recovery()
    }
    fn upload(&mut self, image: ImageUpload<'_>) -> Result<(), Error> {
        self.active()?;
        let result = self.device.upload(image);
        match result {
            Err(error @ (Error::Timeout | Error::DeviceLost)) => self.failed(error),
            _ => result,
        }
    }
    fn submit(&mut self, frame: &SceneFrame<'_>) -> Result<FrameToken, Error> {
        self.active()?;
        frame.commands()?;
        let lease = self
            .queue
            .reserve_in(frame.epoch, self.device.writable_outputs())?;
        let prepared = match self.device.prepare(frame, lease) {
            Ok(prepared) => prepared,
            Err(error) => {
                self.queue.cancel(lease)?;
                return if matches!(error, Error::Timeout | Error::DeviceLost) {
                    self.failed(error)
                } else {
                    Err(error)
                };
            }
        };
        if let Err(error) = self.device.present(prepared) {
            if error == Error::Busy {
                self.queue.cancel(lease)?;
                return Err(error);
            }
            return self.failed(error);
        }
        if let Err(error) = self.queue.publish(lease) {
            return self.failed(error);
        }
        Ok(lease.token)
    }
    fn completed(&mut self) -> Result<Option<FrameToken>, Error> {
        self.active()?;
        if let Some(token) = self.queue.completed() {
            return Ok(Some(token));
        }
        // A driver cannot monopolize the owner through an unbounded event stream.
        for _ in 0..8 {
            let event = match self.device.poll_event() {
                Ok(event) => event,
                Err(error) => return self.failed(error),
            };
            let Some(event) = event else {
                break;
            };
            if let Err(error) = self.queue.event(event) {
                return self.failed(error);
            }
            if let Some(token) = self.queue.completed() {
                return Ok(Some(token));
            }
        }
        Ok(None)
    }
    fn invalidate(&mut self, epoch: u64) -> Result<(), Error> {
        self.active()?;
        self.queue.invalidate(epoch)?;
        match self.device.invalidate(epoch) {
            Ok(()) => Ok(()),
            Err(error) => self.failed(error),
        }
    }
    fn available(&mut self) -> Result<bool, Error> {
        self.active()?;
        // Maintenance must progress even when no output can be reserved.
        match self.device.ready() {
            Ok(ready) => Ok(self.queue.available_in(self.device.writable_outputs()) && ready),
            Err(error) => self.failed(error),
        }
    }
}
