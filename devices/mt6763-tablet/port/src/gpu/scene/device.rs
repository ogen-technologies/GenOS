//! OGEN compositor backend for the MT6763 scene address space.
//! The compositor owns output leases. The board owns MMIO, IRQ and RAM;
//! this device owns the ordering between rendering, scanout and erasure.
use super::{
    Plan,
    assets::Upload,
    layout::{Layout, Mapping, Use},
    packets::{Pass, Staging},
    run::{ChainFlags, Progress, Runner},
};
use crate::{
    gpu::{cache, dma, memory},
    scanout::{stream, update},
};
use gen_boot::Region;
use gen_graphics::{
    GlyphMap, GraphicsCapabilities, GraphicsError as Error, ImageId, ImagePixels, ImageUpload,
    SceneFrame, SubmissionCost,
    batch::{WHITE, texture_key},
    device::{Presenter, RenderDevice},
    submission::{FrameEvent, FrameLease, ScanoutEvent},
    supervisor::Recovery,
};

#[cfg(feature = "lab-pixel-readback")]
#[path = "public_probe.rs"]
mod public_probe;

pub const COUNTER_HZ: u64 = 13_000_000;
pub const PASSES: usize = 64;
const ERASE_BYTES: u64 = 256 * 1024;
const ASSETS: u16 =
    (1 << ImageId::WALLPAPER.0) | (1 << ImageId::FONT.0) | (1 << ImageId::LOGO.0) | (1 << WHITE.0);

/// Exclusive board transport. The writable CPU slices may only cover these
/// checked mappings and are borrowed with no GPU reader of either range.
/// The transport must order stores before the GPU can observe any job.
pub trait Hardware {
    type Gpu: cache::Access;
    type JobIrq: dma::Completion;
    type Display: update::Registers;

    fn now(&self) -> u64;
    fn gpu(&mut self, pass: Pass) -> (&mut Self::Gpu, &mut Self::JobIrq);
    fn display(&mut self) -> &mut Self::Display;
    fn frame_event(&mut self) -> Result<Option<(u32, u64)>, Error>;
    /// Idempotent while already armed. Re-arm a fresh window after consumption.
    fn frame_window(&mut self, armed: bool) -> Result<(), Error>;
    fn staging(
        &mut self,
        commands: Mapping,
        inputs: Mapping,
    ) -> Result<(&mut [u64], &mut [u32]), Error>;
    fn upload(&mut self, target: Mapping, upload: &Upload<'_>) -> Result<(), Error>;
    fn erase(&mut self, region: Region) -> Result<(), Error>;
    /// Pure main-context scheduling query. Keep every private range owned
    /// while a shorter device exchange excludes bulk CPU memory work. Display
    /// fences and GPU retirement still progress; no erasure is skipped.
    fn erasure_allowed(&self) -> bool {
        true
    }
    fn publish(&mut self);
    /// Called after all jobs and GPU caches are retired and display DMA
    /// stopped. Advance bounded address-space/IRQ retirement.
    fn retire_gpu(&mut self) -> Result<bool, Error>;
    fn retire_display_irq(&mut self) -> Result<bool, Error>;
    /// Advance bounded domain/rail retirement after DMA, AS and IRQ retirement.
    /// Pending and uncertain acknowledgements must never authorize CPU reuse.
    fn retire_power(&mut self) -> Result<bool, Error>;
    /// Final status check after verified recovery. Must not perform I/O or wait.
    fn finish_service(&mut self) -> Result<(), Error>;
    /// Retained public diagnostics only; this accessor performs no I/O.
    fn diagnostic(&self) -> (u32, u32) {
        (0, 0)
    }
    /// Available only in a storage/input-free public diagnostic build. The
    /// default denies readback; a BSP must additionally enforce that boot mode.
    #[cfg(feature = "lab-pixel-readback")]
    fn sample_public(
        &mut self,
        _mapping: Mapping,
        _offsets: &[usize],
        _pixels: &mut [u32],
    ) -> Result<(), Error> {
        Err(Error::Unsupported)
    }
}

#[derive(Default)]
struct Erase {
    index: usize,
    offset: u64,
}
impl Erase {
    fn step(&mut self, layout: &Layout, hw: &mut impl Hardware) -> Result<bool, Error> {
        let Some(map) = layout
            .mappings()
            .filter(|map| map.purpose.contains_scene_data())
            .nth(self.index)
        else {
            hw.publish();
            return Ok(true);
        };
        let bytes = (map.physical.size - self.offset).min(ERASE_BYTES);
        let region =
            Region::new(map.physical.start + self.offset, bytes).map_err(|_| Error::Invalid)?;
        hw.erase(region)?;
        self.offset += bytes;
        if self.offset == map.physical.size {
            self.index += 1;
            self.offset = 0;
        }
        Ok(false)
    }
}

enum Phase {
    Cold,
    Loading(Option<u64>),
    Active,
    Erasing(Erase),
    Retiring,
    Restoring,
    ReleasingIrq,
    ReleasingPower,
    Cpu,
    Lost,
}

/// CPU counter interval from an owned-output switch request to the confirmed
/// OVL address publication (or restart for the stopped path). Includes register
/// checks, the frame boundary wait and scheduling; not panel blackout or
/// presentation latency. No samples are taken for security erasure/restoration.
#[derive(Clone, Copy, Debug, Default)]
pub struct PublicationTiming {
    pub count: u64,
    pub total_ticks: u64,
    pub min_ticks: u64,
    pub max_ticks: u64,
}
impl PublicationTiming {
    fn record(&mut self, ticks: u64) {
        // A diagnostic counter must not interrupt a healthy lifetime renderer.
        // Freeze a complete, internally consistent summary at overflow.
        let Some(count) = self.count.checked_add(1) else {
            return;
        };
        let Some(total) = self.total_ticks.checked_add(ticks) else {
            return;
        };
        self.min_ticks = if self.count == 0 {
            ticks
        } else {
            self.min_ticks.min(ticks)
        };
        self.max_ticks = self.max_ticks.max(ticks);
        self.total_ticks = total;
        self.count = count;
    }
}

pub struct Device<H: Hardware> {
    layout: Layout,
    hw: H,
    stream: stream::Stream,
    passes: [Pass; PASSES],
    count: usize,
    flags: ChainFlags,
    runner: Option<Runner>,
    staged: Option<FrameLease>,
    scanning: Option<FrameLease>,
    // Render/cache publication finished, waiting for the preceding display
    // transaction. No second GPU runner or descriptor arena is introduced.
    rendered: Option<crate::gpu::frame::Published>,
    discarded: Option<FrameLease>,
    phase: Phase,
    recovering: bool,
    divisor: u8,
    assets: u16,
    font: Option<GlyphMap>,
    cost: SubmissionCost,
    accepted: u64,
    #[cfg(feature = "lab-pixel-readback")]
    observed: Option<FrameLease>,
    #[cfg(feature = "lab-pixel-readback")]
    public_flat_fragment: bool,
    #[cfg(feature = "lab-pixel-readback")]
    public_chain: super::packets::PublicChain,
    failed_at: u8,
    publication_started: Option<u64>,
    publication_timing: PublicationTiming,
}

fn gpu_error(error: memory::Error) -> Error {
    if error == memory::Error::Timeout {
        Error::Timeout
    } else {
        Error::DeviceLost
    }
}
fn display_error(error: update::Error) -> Error {
    if error == update::Error::Timeout {
        Error::Timeout
    } else {
        Error::DeviceLost
    }
}

impl<H: Hardware> Device<H> {
    pub fn new(layout: Layout, hw: H, stream: stream::Stream) -> Result<Self, Error> {
        if layout.demand().passes > PASSES {
            return Err(Error::Capacity);
        }
        Ok(Self {
            layout,
            hw,
            stream,
            passes: [Pass::default(); PASSES],
            count: 0,
            flags: ChainFlags::default(),
            runner: None,
            staged: None,
            scanning: None,
            rendered: None,
            discarded: None,
            phase: Phase::Cold,
            recovering: false,
            divisor: 4,
            assets: 0,
            font: None,
            cost: SubmissionCost::default(),
            accepted: 0,
            #[cfg(feature = "lab-pixel-readback")]
            observed: None,
            #[cfg(feature = "lab-pixel-readback")]
            public_flat_fragment: false,
            #[cfg(feature = "lab-pixel-readback")]
            public_chain: super::packets::PublicChain::Baseline,
            failed_at: 0,
            publication_started: None,
            publication_timing: PublicationTiming::default(),
        })
    }

    /// Called after cold hardware admission, with the panel dark. Sanitize
    /// inherited output and scene memory before the first frame can start.
    pub fn start(&mut self) -> Result<(), Error> {
        if !matches!(self.phase, Phase::Cold) {
            return Err(Error::Invalid);
        }
        let result = (|| {
            self.stream
                .adopt(self.hw.display())
                .map_err(display_error)?;
            // Uploads are CPU-only and may take longer than an OVL fence.
            // Keep inherited readers owned and the panel dark. Start their
            // bounded retirement only once every public asset is staged.
            self.phase = Phase::Loading(None);
            self.upload(ImageUpload {
                id: WHITE,
                width: 1,
                height: 1,
                logical_width: 1,
                logical_height: 1,
                pixels: ImagePixels::Rgba(&[255; 4]),
                glyphs: None,
            })
        })();
        self.latch(result)
    }

    fn latch<T>(&mut self, result: Result<T, Error>) -> Result<T, Error> {
        if result.is_err() {
            self.failed_at = self.phase_code();
            self.phase = Phase::Lost;
        }
        result
    }

    pub const fn accepted(&self) -> u64 {
        self.accepted
    }

    /// Bounded pixel evidence for a public laboratory scene, after every GPU
    /// writer and cache fence and its exact display acceptance. Does not grant
    /// access during production, recovery, staging or an epoch transition.
    #[cfg(feature = "lab-pixel-readback")]
    pub fn sample_public(
        &mut self,
        token: gen_graphics::FrameToken,
        points: &[[u32; 2]],
        pixels: &mut [u32],
    ) -> Result<(), Error> {
        let lease = self.observed.ok_or(Error::Invalid)?;
        if !self.available()
            || self.scanning.is_some()
            || lease.token != token
            || token.epoch != self.stream.epoch()
            || points.is_empty()
            || points.len() > 512
            || pixels.len() != points.len()
        {
            return Err(Error::Invalid);
        }
        let mapping = self
            .layout
            .mapping(Use::Output(lease.output))
            .ok_or(Error::Invalid)?;
        let surface = self.layout.bindings(lease.output)?[0]
            .ok_or(Error::Invalid)?
            .surface();
        let mut offsets = [0usize; 512];
        for (point, offset) in points.iter().zip(&mut offsets) {
            if point[0] >= surface.width || point[1] >= surface.height {
                return Err(Error::Invalid);
            }
            *offset = point[1] as usize * surface.stride_bytes + point[0] as usize * 4;
        }
        self.hw
            .sample_public(mapping, &offsets[..points.len()], pixels)
    }

    pub const fn publication_timing(&self) -> PublicationTiming {
        self.publication_timing
    }
    pub const fn boundary_publication(&self) -> bool {
        self.stream.boundary_publication()
    }

    fn phase_code(&self) -> u8 {
        match self.phase {
            Phase::Cold => 1,
            Phase::Loading(_) => 2,
            Phase::Active => 3,
            Phase::Erasing(_) => 4,
            Phase::Retiring => 5,
            Phase::Restoring => 6,
            Phase::ReleasingIrq => 7,
            Phase::ReleasingPower => 9,
            Phase::Cpu => 8,
            Phase::Lost => self.failed_at,
        }
    }
    pub fn diagnostic(&self) -> (u64, u64, u32, u32) {
        let (reg, value) = self.hw.diagnostic();
        (
            u64::from(self.phase_code()),
            (self.runner.as_ref().map_or(u32::MAX, |r| r.pass() as u32) as u64) << 32
                | self.count as u64,
            reg,
            value,
        )
    }

    pub fn finish_service(&mut self) -> Result<(), Error> {
        if !matches!(self.phase, Phase::Cpu) {
            return Err(Error::Busy);
        }
        let result = self.hw.finish_service();
        self.latch(result)
    }

    /// Deadline for pending fences and sanitation. An idle device needs no
    /// polling. Job and display interrupts can wake the owner earlier.
    pub fn next_service_us(&self) -> Option<u64> {
        if matches!(self.phase, Phase::Erasing(_))
            && self.stream.stopped()
            && self.runner.is_none()
            && !self.hw.erasure_allowed()
        {
            // The BSP's shorter exchange owns its own wake/deadline. Do not
            // turn a deferred CPU wipe into continuous presentation polling.
            return None;
        }
        let delay = if self.stream.awaiting_frames()
            && self.runner.is_none()
            && !matches!(self.phase, Phase::Lost)
        {
            // No polling for another frame end. The IRQ wakes us, or the
            // deadline expires independently of input and the UI pacer.
            return self.stream.deadline().map(|tick| tick.div_ceil(13));
        } else if self.stream.busy() && !matches!(self.phase, Phase::Lost)
            || matches!(
                self.phase,
                Phase::Erasing(_)
                    | Phase::Retiring
                    | Phase::Restoring
                    | Phase::ReleasingIrq
                    | Phase::ReleasingPower
            )
            || matches!(self.phase, Phase::Loading(_)) && self.assets == ASSETS
            || (self.runner.is_some() || self.rendered.is_some() || self.discarded.is_some())
                && matches!(self.phase, Phase::Active | Phase::Erasing(_))
        {
            50
        } else {
            return None;
        };
        Some((self.hw.now() / 13).saturating_add(delay))
    }

    fn begin_erase(&mut self, epoch: Option<u64>) -> Result<(), Error> {
        #[cfg(feature = "lab-pixel-readback")]
        {
            self.public_flat_fragment = false;
            self.public_chain = super::packets::PublicChain::Baseline;
        }
        self.staged = None;
        if let Some(rendered) = self.rendered.take() {
            self.discarded = Some(rendered.lease());
        }
        self.publication_started = None;
        if let Some(run) = &mut self.runner {
            run.revoke();
        }
        self.hw.frame_window(false)?;
        let now = self.hw.now();
        if let Some(epoch) = epoch {
            self.stream
                .invalidate(self.hw.display(), epoch, now)
                .map_err(display_error)?;
        } else if !matches!(self.phase, Phase::Erasing(_)) && !self.stream.stopped() {
            self.stream
                .stop(self.hw.display(), now)
                .map_err(display_error)?;
        }
        if !matches!(self.phase, Phase::Erasing(_)) {
            self.phase = Phase::Erasing(Erase::default());
        }
        Ok(())
    }

    fn available(&self) -> bool {
        matches!(self.phase, Phase::Active)
            && self.assets == ASSETS
            && self.runner.is_none()
            && self.staged.is_none()
            && self.rendered.is_none()
            && self.discarded.is_none()
            && self.stream.renderable_mask() != 0
    }

    fn discard(lease: FrameLease) -> FrameEvent {
        FrameEvent {
            token: lease.token,
            rendered: true,
            scanout: ScanoutEvent::Discarded,
        }
    }

    fn advance_display(&mut self) -> Result<Option<stream::Completion>, Error> {
        let mut completion = if let Some((raw, at)) = self.hw.frame_event()? {
            self.stream
                .frame(self.hw.display(), raw, at)
                .map_err(display_error)?
        } else {
            let now = self.hw.now();
            self.stream
                .poll(self.hw.display(), now)
                .map_err(display_error)?
        };
        // Two separate counter/MMIO samples can establish idle within this
        // turn. Never wait for the counter or hardware: if either is stalled,
        // yield at the existing deadline with every output still reserved.
        // This also preserves Stop (no restart) during revoke and recovery.
        if completion.is_none() && self.stream.busy() && !self.stream.awaiting_frames() {
            let now = self.hw.now();
            completion = self
                .stream
                .poll(self.hw.display(), now)
                .map_err(display_error)?;
        }
        if self.stream.awaiting_frames()
            && !self.stream.publication_pending()
            && let Some(started) = self.publication_started.take()
        {
            let ticks = self
                .hw
                .now()
                .checked_sub(started)
                .ok_or(Error::DeviceLost)?;
            self.publication_timing.record(ticks);
        }
        self.hw.frame_window(self.stream.awaiting_frames())?;
        Ok(completion)
    }

    fn step(&mut self) -> Result<Option<FrameEvent>, Error> {
        if let Some(lease) = self.discarded.take() {
            return Ok(Some(Self::discard(lease)));
        }
        if let Phase::Loading(epoch) = self.phase {
            if self.assets == ASSETS {
                self.begin_erase(epoch)?;
            }
            return Ok(None);
        }
        let now = self.hw.now();
        if self.stream.busy() {
            let completion = self.advance_display()?;
            match completion {
                Some(stream::Completion::Accepted { lease, .. }) => {
                    if self.scanning.take() != Some(lease) {
                        return Err(Error::DeviceLost);
                    }
                    self.accepted = self.accepted.saturating_add(1);
                    #[cfg(feature = "lab-pixel-readback")]
                    {
                        self.observed = Some(lease);
                    }
                    return Ok(Some(FrameEvent {
                        token: lease.token,
                        rendered: true,
                        scanout: ScanoutEvent::Accepted,
                    }));
                }
                Some(stream::Completion::Stopped) => {
                    if let Some(lease) = self.scanning.take() {
                        return Ok(Some(Self::discard(lease)));
                    }
                }
                Some(stream::Completion::Restored(_)) if matches!(self.phase, Phase::Restoring) => {
                    self.phase = Phase::ReleasingIrq;
                }
                Some(_) => return Err(Error::DeviceLost),
                None => {}
            }
        }
        if let Some(run) = &mut self.runner {
            let passes = &self.passes[..self.count];
            let (gpu, irq) = self.hw.gpu(passes[run.pass()]);
            match run
                .poll(passes, &mut self.flags, gpu, irq, now)
                .map_err(gpu_error)?
            {
                Progress::Working => {}
                Progress::Rendered => {
                    let frame = run.take_published().ok_or(Error::DeviceLost)?;
                    if self.rendered.is_some() {
                        return Err(Error::DeviceLost);
                    }
                    self.rendered = Some(frame);
                    self.runner = None;
                }
                Progress::Revoked => {
                    let lease = run.take_retired().ok_or(Error::DeviceLost)?;
                    self.runner = None;
                    return Ok(Some(Self::discard(lease)));
                }
            }
        }
        if matches!(self.phase, Phase::Active)
            && self.scanning.is_none()
            && self.stream.writable_mask() != 0
            && let Some(frame) = self.rendered.take()
        {
            self.scanning = Some(frame.lease());
            let started = self.hw.now();
            self.publication_started = Some(started);
            self.stream
                .submit_rendered(self.hw.display(), frame, started)
                .map_err(display_error)?;
            if self.advance_display()?.is_some() {
                return Err(Error::DeviceLost);
            }
        }
        match &mut self.phase {
            Phase::Erasing(erase)
                if self.stream.stopped() && self.runner.is_none() && self.hw.erasure_allowed() =>
            {
                if erase.step(&self.layout, &mut self.hw)? {
                    self.passes.fill(Pass::default());
                    self.count = 0;
                    self.phase = if self.recovering {
                        Phase::Retiring
                    } else {
                        Phase::Active
                    };
                }
            }
            Phase::Retiring if self.hw.retire_gpu()? => {
                self.stream
                    .restore_original(self.hw.display(), now)
                    .map_err(display_error)?;
                self.phase = Phase::Restoring;
            }
            Phase::ReleasingIrq if self.hw.retire_display_irq()? => {
                self.phase = Phase::ReleasingPower;
            }
            Phase::ReleasingPower if self.hw.retire_power()? => {
                self.phase = Phase::Cpu;
            }
            _ => {}
        }
        Ok(None)
    }

    pub fn recover(&mut self) -> Recovery {
        if self.recovering && !matches!(self.phase, Phase::Cpu | Phase::Lost) {
            let result = self.step();
            let _ = self.latch(result);
        }
        match self.phase {
            Phase::Cpu => Recovery::Ready,
            Phase::Lost => Recovery::Unavailable,
            _ if self.recovering => Recovery::Pending,
            _ => Recovery::Unavailable,
        }
    }
}

impl<H: Hardware> RenderDevice for Device<H> {
    type Prepared = FrameLease;

    fn stop(&mut self) -> Result<(), Error> {
        match self.begin_recovery() {
            Recovery::Ready => Ok(()),
            Recovery::Pending => Err(Error::Busy),
            Recovery::Unavailable => Err(Error::DeviceLost),
        }
    }
    fn begin_recovery(&mut self) -> Recovery {
        match self.phase {
            Phase::Cold | Phase::Lost => return Recovery::Unavailable,
            Phase::Cpu => return Recovery::Ready,
            _ => {}
        }
        if !self.recovering {
            self.recovering = true;
            // The compositor retains all leases after it shuts down. Obsolete
            // completions are consumed only by this device during recovery.
            let result = self.begin_erase(None);
            if self.latch(result).is_err() {
                return Recovery::Unavailable;
            }
        }
        Recovery::Pending
    }
    fn capabilities(&self) -> GraphicsCapabilities {
        GraphicsCapabilities {
            backend: "mali-g71",
            accelerated: true,
            width: 800,
            height: 1280,
            max_texture_size: 4096,
            presentation_feedback: false,
        }
    }
    fn submission_cost(&self) -> SubmissionCost {
        self.cost
    }
    fn writable_outputs(&self) -> u8 {
        if self.available() {
            self.stream.renderable_mask()
        } else {
            0
        }
    }
    fn upload(&mut self, image: ImageUpload<'_>) -> Result<(), Error> {
        let key = texture_key(image.id, 4)?;
        let bit = 1u16 << key;
        let vector = image.id == ImageId::VECTOR;
        let wallpaper = image.id == ImageId::WALLPAPER && self.assets & bit != 0;
        if (vector || wallpaper) && !self.available() {
            return Err(Error::Busy);
        }
        if (!vector && (ASSETS & bit == 0 || (self.assets & bit != 0 && !wallpaper)))
            || self.recovering
            || matches!(self.phase, Phase::Cold | Phase::Lost)
        {
            return Err(Error::Invalid);
        }
        let target = self
            .layout
            .mapping(Use::Texture(key))
            .ok_or(Error::Invalid)?;
        let binding = self.layout.bindings(0)?[key].ok_or(Error::Invalid)?;
        let upload = Upload::new(image, binding)?;
        self.hw.upload(target, &upload)?;
        self.hw.publish();
        if let Some(font) = upload.glyphs() {
            self.font = Some(font);
        }
        if !vector {
            self.assets |= bit;
        }
        Ok(())
    }
    fn prepare(&mut self, frame: &SceneFrame<'_>, lease: FrameLease) -> Result<FrameLease, Error> {
        if !self.available() {
            return Err(Error::Busy);
        }
        let epoch = self.stream.epoch();
        if lease.token.epoch != epoch
            || lease.output >= 3
            || self.stream.renderable_mask() & (1 << lease.output) == 0
        {
            return Err(Error::Invalid);
        }
        let began = self.hw.now();
        let bindings = self.layout.bindings_at(lease.output, epoch)?;
        let plan = Plan::validate(
            frame,
            &bindings,
            self.font.as_ref().ok_or(Error::Invalid)?,
            epoch,
            self.divisor,
            self.layout.demand(),
            Some(epoch),
        )?;
        let commands = self.layout.mapping(Use::Commands).ok_or(Error::Invalid)?;
        let inputs = self.layout.mapping(Use::Inputs).ok_or(Error::Invalid)?;
        let (commands, inputs) = self.hw.staging(commands, inputs)?;
        let library = self.layout.programs();
        #[cfg(feature = "lab-pixel-readback")]
        let library = &library.public_configuration(
            self.public_flat_fragment,
            self.public_chain.late_fragments(),
        );
        let arena = self.layout.arena();
        #[cfg(feature = "lab-pixel-readback")]
        let arena = &arena.public_configuration(self.public_chain);
        let encoded = arena.encode(
            &plan,
            library,
            Staging {
                commands,
                inputs,
                passes: &mut self.passes,
            },
        )?;
        self.count = encoded.usage().passes;
        self.divisor = plan.divisor();
        self.staged = Some(lease);
        self.cost = SubmissionCost {
            encode_us: self.hw.now().saturating_sub(began) / 13,
            ..Default::default()
        };
        Ok(lease)
    }
    fn invalidate(&mut self, epoch: u64) -> Result<(), Error> {
        if epoch <= self.stream.epoch()
            || self.recovering
            || !matches!(
                self.phase,
                Phase::Loading(_) | Phase::Active | Phase::Erasing(_)
            )
        {
            return Err(Error::Invalid);
        }
        if let Phase::Loading(pending) = &mut self.phase {
            if pending.is_some_and(|previous| epoch <= previous) {
                return Err(Error::Invalid);
            }
            *pending = Some(epoch);
            return Ok(());
        }
        let result = self.begin_erase(Some(epoch));
        self.latch(result)
    }
}

impl<H: Hardware> Presenter for Device<H> {
    fn present(&mut self, prepared: FrameLease) -> Result<(), Error> {
        if self.staged != Some(prepared) || self.runner.is_some() {
            return Err(Error::Invalid);
        }
        let now = self.hw.now();
        let runner = Runner::new(&self.passes[..self.count], prepared, &self.flags, now)
            .map_err(gpu_error)?;
        self.staged = None;
        self.runner = Some(runner);
        self.hw.publish();
        self.cost.queue_us = self.hw.now().saturating_sub(now) / 13;
        Ok(())
    }
    fn poll_event(&mut self) -> Result<Option<FrameEvent>, Error> {
        if self.recovering || matches!(self.phase, Phase::Cold | Phase::Lost | Phase::Cpu) {
            return Err(Error::DeviceLost);
        }
        let result = self.step();
        self.latch(result)
    }
    fn ready(&mut self) -> Result<bool, Error> {
        if self.recovering || matches!(self.phase, Phase::Cold | Phase::Lost | Phase::Cpu) {
            return Err(Error::DeviceLost);
        }
        Ok(self.available())
    }
}
