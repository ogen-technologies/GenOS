use gen_graphics::{
    device::{Compositor, Presenter, RenderDevice},
    resources::{Budget, Content, Format, SurfaceDescriptor},
    submission::{FrameEvent, FrameLease, FrameQueue, ScanoutEvent},
    supervisor::{GraphicsSupervisor, Recovery, State},
    *,
};

fn submitted(queue: &mut FrameQueue, epoch: u64) -> FrameLease {
    let lease = queue.reserve(epoch).unwrap();
    queue.publish(lease).unwrap();
    lease
}
fn event(token: FrameToken, rendered: bool, scanout: ScanoutEvent) -> FrameEvent {
    FrameEvent {
        token,
        rendered,
        scanout,
    }
}

#[test]
fn obsolete_unshown_output_is_reclaimed_only_after_explicit_retirement() {
    let mut queue = FrameQueue::new(1);
    let front = queue.reserve(0).unwrap();
    queue.publish(front).unwrap();
    queue
        .event(event(front.token, true, ScanoutEvent::Accepted))
        .unwrap();
    assert_eq!(queue.completed(), Some(front.token));
    let pending = queue.reserve(0).unwrap();
    queue.publish(pending).unwrap();
    let discarded = event(pending.token, true, ScanoutEvent::Discarded);
    assert_eq!(queue.event(discarded), Err(GraphicsError::Invalid));
    queue.invalidate(1).unwrap();
    assert_eq!(
        queue.event(event(front.token, true, ScanoutEvent::Discarded)),
        Err(GraphicsError::Invalid)
    );
    assert_eq!(
        queue.event(event(pending.token, false, ScanoutEvent::Discarded)),
        Err(GraphicsError::Invalid)
    );
    assert!(!queue.available_in(1 << pending.output));
    queue.event(discarded).unwrap();
    assert!(queue.available_in(1 << pending.output));
    assert!(!queue.available_in(1 << front.output));
    assert!(queue.completed().is_none());
    assert_eq!(queue.event(discarded), Err(GraphicsError::Invalid));
}
#[test]
fn render_completion_alone_never_releases_a_scanout_surface() {
    let mut q = FrameQueue::new(1);
    let a = submitted(&mut q, 0);
    q.event(event(a.token, true, ScanoutEvent::None)).unwrap();
    assert_eq!(q.completed(), None);
    let b = submitted(&mut q, 0);
    assert_ne!(a.output, b.output);
    assert!(!q.available());
    q.event(event(a.token, false, ScanoutEvent::Accepted))
        .unwrap();
    assert_eq!(q.completed(), Some(a.token));
    let c = submitted(&mut q, 0);
    assert_ne!(a.output, c.output);
    q.event(event(b.token, true, ScanoutEvent::Accepted))
        .unwrap();
    assert_eq!(q.completed(), Some(b.token));
    let d = submitted(&mut q, 0);
    assert_eq!(a.output, d.output);
    assert_eq!(q.last_presented_us, None);
}
#[test]
fn out_of_order_completion_waits_for_both_reader_and_renderer() {
    let mut q = FrameQueue::new(2);
    let a = submitted(&mut q, 0);
    let b = submitted(&mut q, 0);
    q.event(event(b.token, true, ScanoutEvent::Presented { at_us: 100 }))
        .unwrap();
    assert_eq!(q.completed(), Some(b.token));
    let c = submitted(&mut q, 0);
    assert_ne!(c.output, a.output);
    q.event(event(a.token, false, ScanoutEvent::Accepted))
        .unwrap();
    assert_eq!(q.completed(), None);
    q.event(event(a.token, true, ScanoutEvent::None)).unwrap();
    assert_eq!(q.completed(), Some(a.token));
    assert_eq!(submitted(&mut q, 0).output, a.output);
    assert_eq!(q.last_presented_us, Some(100));
}
#[test]
fn invalidation_does_not_recycle_old_dma_and_foreign_generations_are_rejected() {
    let mut q = FrameQueue::new(3);
    let a = submitted(&mut q, 0);
    q.invalidate(1).unwrap();
    assert_eq!(q.reserve(0), Err(GraphicsError::Invalid));
    let b = submitted(&mut q, 1);
    assert_ne!(b.output, a.output);
    let mut old = a.token;
    old.generation = 2;
    assert_eq!(
        q.event(event(old, true, ScanoutEvent::Accepted)),
        Err(GraphicsError::Invalid)
    );
    assert_eq!(q.cancel(a), Err(GraphicsError::Invalid));
    q.event(event(a.token, true, ScanoutEvent::Accepted))
        .unwrap();
    assert_eq!(q.completed(), Some(a.token));
    assert_eq!(q.invalidate(1), Err(GraphicsError::Invalid));
}
#[test]
fn cancelled_encoding_and_memory_overflow_are_transactional() {
    let mut q = FrameQueue::new(1);
    let a = q.reserve(0).unwrap();
    q.cancel(a).unwrap();
    assert_eq!(q.reserve(0).unwrap().output, a.output);
    let mut budget = Budget::new(4096).unwrap();
    budget.reserve(4000).unwrap();
    assert_eq!(budget.reserve(usize::MAX), Err(GraphicsError::Capacity));
    assert_eq!(budget.used(), 4000);
    let descriptor = SurfaceDescriptor {
        width: 800,
        height: 1280,
        stride_bytes: 3200,
        format: Format::Xrgb8,
        content: Content::Private { epoch: 3 },
    };
    assert_eq!(descriptor.bytes(2048), Ok(4_096_000));
    assert_eq!(
        SurfaceDescriptor {
            stride_bytes: 3199,
            ..descriptor
        }
        .bytes(2048),
        Err(GraphicsError::Invalid)
    );
    assert_eq!(descriptor.bytes(1024), Err(GraphicsError::Invalid));
}
#[test]
fn recovery_requires_verified_stopped_dma_and_does_not_silently_restart_gpu() {
    let mut s = GraphicsSupervisor::new();
    s.activated(true);
    s.fault(GraphicsError::Timeout, false);
    s.recover(Recovery::Ready);
    s.activated(true);
    assert_eq!(s.state(), State::Unavailable);
    let mut s = GraphicsSupervisor::new();
    s.activated(true);
    s.fault(GraphicsError::Timeout, true);
    s.recover(Recovery::Pending);
    assert_eq!(s.state(), State::Recovering);
    s.recover(Recovery::Ready);
    assert_eq!(s.state(), State::Cpu);
    assert_eq!(s.reason(), Some(GraphicsError::Timeout));
}

#[derive(Default)]
struct Device {
    cpu_busy: bool,
    cpu_hash: u32,
    commits: usize,
    fail_prepare: bool,
    fail_publish: bool,
    pending: Option<FrameToken>,
    epoch: u64,
    writable: Option<u8>,
    prepared_output: Option<usize>,
}
impl RenderDevice for Device {
    type Prepared = FrameLease;
    fn cpu_composition_supported(&self) -> bool {
        true
    }
    fn prepare_cpu(
        &mut self,
        frame: CpuFrame<'_>,
        lease: FrameLease,
    ) -> Result<FrameLease, GraphicsError> {
        if self.cpu_busy {
            return Err(GraphicsError::Busy);
        }
        self.cpu_hash = frame
            .pixels
            .iter()
            .fold(0u32, |h, p| h.rotate_left(3).wrapping_add(*p));
        self.prepared_output = Some(lease.output);
        Ok(lease)
    }
    fn stop(&mut self) -> Result<(), GraphicsError> {
        self.pending = None;
        Ok(())
    }
    fn capabilities(&self) -> GraphicsCapabilities {
        GraphicsCapabilities {
            backend: "test",
            accelerated: true,
            width: 800,
            height: 1280,
            max_texture_size: 2048,
            presentation_feedback: false,
        }
    }
    fn submission_cost(&self) -> SubmissionCost {
        SubmissionCost::default()
    }
    fn writable_outputs(&self) -> u8 {
        self.writable.unwrap_or(submission::ALL_OUTPUTS)
    }
    fn upload(&mut self, _: ImageUpload<'_>) -> Result<(), GraphicsError> {
        Ok(())
    }
    fn prepare(
        &mut self,
        _: &SceneFrame<'_>,
        lease: FrameLease,
    ) -> Result<FrameLease, GraphicsError> {
        if self.fail_prepare {
            Err(GraphicsError::Capacity)
        } else {
            self.prepared_output = Some(lease.output);
            Ok(lease)
        }
    }
    fn invalidate(&mut self, epoch: u64) -> Result<(), GraphicsError> {
        self.epoch = epoch;
        Ok(())
    }
}

#[test]
fn software_composition_uses_the_same_output_lease_epoch_and_presenter() {
    let mut c = Compositor::new(Device::default(), 1).unwrap();
    let pixels = [1u32, 2, 3, 4];
    let frame = || CpuFrame {
        pixels: &pixels,
        width: 2,
        height: 2,
        epoch: 0,
    };
    assert!(c.cpu_composition_supported());
    c.device_mut().cpu_busy = true;
    assert_eq!(c.submit_cpu(frame()), Err(GraphicsError::Busy));
    assert_eq!(c.device_mut().commits, 0);
    c.device_mut().cpu_busy = false;
    assert!(c.available().unwrap());
    let token = c.submit_cpu(frame()).unwrap();
    assert_eq!(c.device_mut().commits, 1);
    assert_eq!(
        c.device_mut().cpu_hash,
        pixels
            .iter()
            .fold(0u32, |h, p| h.rotate_left(3).wrapping_add(*p))
    );
    assert_eq!(c.completed().unwrap(), Some(token));
    c.invalidate(1).unwrap();
    assert_eq!(c.submit_cpu(frame()), Err(GraphicsError::Invalid));
    assert_eq!(
        c.submit_cpu(CpuFrame {
            pixels: &pixels,
            width: 3,
            height: 2,
            epoch: 1
        }),
        Err(GraphicsError::Invalid)
    );
    assert_eq!(c.device_mut().commits, 1);
    let next = c
        .submit_cpu(CpuFrame {
            pixels: &pixels,
            width: 2,
            height: 2,
            epoch: 1,
        })
        .unwrap();
    assert_eq!(next.epoch, 1);
    assert_eq!(c.completed().unwrap(), Some(next));
}

#[test]
fn physical_exclusions_never_override_queue_ownership_or_security_epoch() {
    let mut q = FrameQueue::new(7);
    assert!(!q.available_in(0));
    assert!(!q.available_in(8));
    assert_eq!(q.reserve_in(0, 0), Err(GraphicsError::Busy));
    assert_eq!(q.reserve_in(0, 255), Err(GraphicsError::Invalid));
    let a = q.reserve_in(0, 4).unwrap();
    assert_eq!((a.output, a.token.sequence), (2, 1));
    q.publish(a).unwrap();
    assert_eq!(q.reserve_in(0, 4), Err(GraphicsError::Busy));
    q.invalidate(1).unwrap();
    assert_eq!(q.reserve_in(0, 3), Err(GraphicsError::Invalid));
    let b = q.reserve_in(1, 2).unwrap();
    assert_eq!(b.output, 1);
    assert!(!q.available_in(1)); // two owned frames, even with a free output
    q.cancel(b).unwrap();
    q.event(event(a.token, true, ScanoutEvent::Accepted))
        .unwrap();
    assert_eq!(q.completed(), Some(a.token));
    assert_eq!(q.reserve_in(1, 4), Err(GraphicsError::Busy)); // still displayed
}

#[test]
fn compositor_respects_a_boot_cover_and_temporary_reader_exclusions() {
    let mut c = Compositor::new(
        Device {
            writable: Some(2),
            ..Device::default()
        },
        1,
    )
    .unwrap();
    let mut storage = [Command::EMPTY; 1];
    let frame = SceneFrame::new(&mut storage, 0);
    assert!(c.available().unwrap());
    let token = c.submit(&frame).unwrap();
    assert_eq!(c.device_mut().prepared_output, Some(1));
    assert_eq!(c.completed().unwrap(), Some(token));
    c.device_mut().writable = Some(0);
    assert!(!c.available().unwrap());
    assert_eq!(c.submit(&frame), Err(GraphicsError::Busy));
    assert_eq!(c.device_mut().commits, 1);
    c.device_mut().writable = Some(4);
    assert!(c.available().unwrap());
    c.submit(&frame).unwrap();
    assert_eq!(c.device_mut().prepared_output, Some(2));
}
impl Presenter for Device {
    fn present(&mut self, prepared: FrameLease) -> Result<(), GraphicsError> {
        self.commits += 1;
        self.pending = Some(prepared.token);
        if self.fail_publish {
            return Err(GraphicsError::DeviceLost);
        }
        Ok(())
    }
    fn ready(&mut self) -> Result<bool, GraphicsError> {
        Ok(self.pending.is_none())
    }
    fn poll_event(&mut self) -> Result<Option<FrameEvent>, GraphicsError> {
        Ok(self
            .pending
            .take()
            .map(|t| event(t, true, ScanoutEvent::Accepted)))
    }
}

#[test]
fn uncertain_publication_quarantines_the_compositor_until_explicit_stop() {
    let mut c = Compositor::new(
        Device {
            fail_publish: true,
            ..Device::default()
        },
        1,
    )
    .unwrap();
    let mut commands = [Command::EMPTY; 1];
    let frame = SceneFrame::new(&mut commands, 0);
    assert_eq!(c.submit(&frame), Err(GraphicsError::DeviceLost));
    assert!(c.device_mut().pending.is_some());
    assert_eq!(c.submit(&frame), Err(GraphicsError::DeviceLost));
    assert_eq!(c.completed(), Err(GraphicsError::DeviceLost));
    assert_eq!(c.device_mut().commits, 1);
    c.shutdown().unwrap();
    assert!(c.device_mut().pending.is_none());
}

#[test]
fn malformed_presentation_never_releases_an_output_or_reports_a_completion() {
    let mut q = FrameQueue::new(1);
    let a = submitted(&mut q, 0);
    q.event(event(a.token, true, ScanoutEvent::Presented { at_us: 100 }))
        .unwrap();
    assert_eq!(q.completed(), Some(a.token));
    let b = submitted(&mut q, 0);
    assert_eq!(
        q.event(event(b.token, true, ScanoutEvent::Presented { at_us: 99 })),
        Err(GraphicsError::Invalid)
    );
    assert_eq!(q.completed(), None);
    assert_eq!(q.last_presented_us, Some(100));
    let c = submitted(&mut q, 0);
    assert_ne!(c.output, a.output);
    assert!(!q.available());
    q.event(event(b.token, true, ScanoutEvent::Presented { at_us: 101 }))
        .unwrap();
    assert_eq!(q.completed(), Some(b.token));
    assert_eq!(submitted(&mut q, 0).output, a.output);
}
#[test]
fn compositor_never_publishes_partial_frames_or_recovers_without_new_owner() {
    let mut c = Compositor::new(Device::default(), 1).unwrap();
    let mut commands = [Command::EMPTY; 1];
    let mut frame = SceneFrame::new(&mut commands, 0);
    frame.push(Command::EMPTY);
    frame.push(Command::EMPTY);
    assert_eq!(c.submit(&frame), Err(GraphicsError::Capacity));
    assert_eq!(c.device_mut().commits, 0);
    let frame = SceneFrame::new(&mut commands, 0);
    c.device_mut().fail_prepare = true;
    assert_eq!(c.submit(&frame), Err(GraphicsError::Capacity));
    assert!(c.available().unwrap());
    c.device_mut().fail_prepare = false;
    let token = c.submit(&frame).unwrap();
    assert_eq!(c.completed().unwrap(), Some(token));
    c.invalidate(1).unwrap();
    assert_eq!(c.submit(&frame), Err(GraphicsError::Invalid));
    c.shutdown().unwrap();
    assert_eq!(c.available(), Err(GraphicsError::DeviceLost));
}
